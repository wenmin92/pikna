//! 7z / CB7 压缩包。
//!
//! 自写的容器读取器：认 7-Zip、p7zip、libarchive 等写出来的 7z（压缩过的文件头、固实块、空文件与目录都行）。
//! 解码用 `lzma-rust2`，只认 LZMA、LZMA2（图片压缩包基本都是它们）和不压缩的 Copy；
//! BZip2、Deflate、PPMd、BCJ / Delta 过滤器、BCJ2 与 AES 加密都不认——
//! 用了它们的那个固实块里的图像读的时候会说清楚“暂不支持”，别的固实块里的图像照常。
//!
//! 7z 把文件按顺序塞进若干“固实块”（folder）：一个块是一条解码链（压缩数据 → 解码器 → 原始字节），
//! 里面连着放好几个文件，条目只是解码之后的流里的一段。读其中一个要把块从头解到它所在的位置——
//! 这与 RAR 的固实压缩、压缩过的 TAR 是同一回事，共用 [`seq`](super::seq) 里的游标。
//!
//! 文件头在文件末尾，开头 32 字节的“签名头”指向它；它自己通常也是压缩过的（先解出来再解析）。
//! 解析时一切都带上限、不预先按声称的个数分配内存，坏数据只会得到错误，不会 panic 或吃光内存。
//!
//! 代码分三处：本文件是骨架（常量、固实块与它的解码链、对外的 `open`）；`header.rs` 解析文件头，
//! 读出压缩数据的分布与文件清单；`bytes.rs` 是读文件头用的字节游标。

mod bytes;
mod header;

use std::io;
use std::path::Path;
use std::sync::Arc;

use lzma_rust2::{Lzma2Reader, LzmaReader};

use self::header::parse;
use super::seq::{explain, Archive, Opened, Packed, Sequential, Source, Streams};
use super::xz::lzma2_dict_size;
use crate::i18n::{tr, tr_fmt};

/// 文件开头的签名：`7z` 加 `BC AF 27 1C`。
pub const SIGNATURE: [u8; 6] = [b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C];

/// 签名头的长度：签名 6、版本 2、它自己的校验 4、文件头的位置 8、长度 8、校验 4。
/// 压缩数据的位置都是从它之后算起的。
const START_HEADER: u64 = 32;
/// 文件头（解压之后）的上限；再大一定是坏数据。
const MAX_HEADER: u64 = 128 << 20;
/// 文件头里最多写这么多个文件（压缩数据的路数也不会比它多）、这么多个固实块。
const MAX_FILES: usize = 1 << 21;
const MAX_FOLDERS: usize = 1 << 20;
/// 清单最多列这么多条图像，免得一个满是小文件的压缩包把内存吃光。
const MAX_ITEMS: usize = 1 << 20;
/// 一个固实块里最多几个解码器，一个解码器最多几路输入输出。
const MAX_CODERS: usize = 64;
const MAX_STREAMS: usize = 64;
/// 文件头自己最多套几层压缩（实际只有一层）。
const MAX_ENCODED: usize = 4;
/// LZMA 字典的上限：窗口按解出来的量逐步长大，但声称的大小再大也没必要认。
const MAX_DICT: u32 = 1 << 30;

/// 文件头里的属性编号。
mod id {
    pub const END: u8 = 0x00;
    pub const HEADER: u8 = 0x01;
    pub const ARCHIVE_PROPERTIES: u8 = 0x02;
    pub const ADDITIONAL_STREAMS: u8 = 0x03;
    pub const MAIN_STREAMS: u8 = 0x04;
    pub const FILES_INFO: u8 = 0x05;
    pub const PACK_INFO: u8 = 0x06;
    pub const UNPACK_INFO: u8 = 0x07;
    pub const SUBSTREAMS: u8 = 0x08;
    pub const SIZE: u8 = 0x09;
    pub const CRC: u8 = 0x0A;
    pub const FOLDER: u8 = 0x0B;
    pub const CODERS_UNPACK_SIZE: u8 = 0x0C;
    pub const NUM_UNPACK_STREAM: u8 = 0x0D;
    pub const EMPTY_STREAM: u8 = 0x0E;
    pub const NAMES: u8 = 0x11;
    pub const WIN_ATTRIBUTES: u8 = 0x15;
    pub const ENCODED_HEADER: u8 = 0x17;
}

/// 压缩方法编号（文件头里按大端写成一串字节）。
mod method {
    pub const COPY: u64 = 0x00;
    pub const LZMA2: u64 = 0x21;
    pub const LZMA: u64 = 0x03_01_01;
    pub const AES: u64 = 0x06_F1_07_01;
}

fn not_7z() -> String {
    tr("不是有效的 7z 文件").into()
}

fn corrupt() -> String {
    tr("压缩包已损坏").into()
}

fn truncated() -> String {
    explain(&io::ErrorKind::UnexpectedEof.into())
}

fn unsupported_layout() -> String {
    tr("这个 7z 压缩包用了暂不支持的结构").into()
}

/// 打开压缩包：读文件头，清单只留下 `keep` 认可的名字。
pub fn open(path: &Path, keep: fn(&str) -> bool) -> Result<Opened, String> {
    open_archive(Archive::open(path)?, keep)
}

fn open_archive(file: Arc<Archive>, keep: fn(&str) -> bool) -> Result<Opened, String> {
    let (items, folders) = parse(&file, keep)?;
    Ok(Opened::new(file, items, Box::new(SevenZ { folders })))
}

/// 7z 的流就是固实块。
struct SevenZ {
    folders: Vec<Folder>,
}

impl Streams for SevenZ {
    fn open(&self, stream: usize, file: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
        self.folders.get(stream).ok_or_else(corrupt)?.open(file)
    }
}

/// 一个固实块。
struct Folder {
    /// 解码链：从压缩数据这一头起，一级一级的解码器。
    /// 链里有不认的方法（或者结构不成立）时是 `Err`，里面是要告诉用户的话。
    stages: Result<Vec<Stage>, String>,
    /// 压缩数据在文件里的起点与长度。
    pack: (u64, u64),
    /// 解码之后的总长度。
    unpack: u64,
    crc: Option<u32>,
}

impl Folder {
    /// 把整条链搭起来，返回出口（从头读出解码之后的字节）。
    fn open(&self, file: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
        let stages = self.stages.as_ref().map_err(Clone::clone)?;
        let end = self.pack.0.checked_add(self.pack.1).ok_or_else(corrupt)?;
        let mut reader: Box<dyn Source> = Box::new(Packed::new(file.clone(), self.pack.0, end));
        for stage in stages {
            reader = stage.wrap(reader)?;
        }
        Ok(reader)
    }
}

/// 文件头里写的解码器。
struct Coder {
    method: u64,
    props: Vec<u8>,
    /// 输入、输出的路数（从解码的方向看：输入是压缩的一侧）。
    ins: usize,
    outs: usize,
}

/// 解码链上的一级。
struct Stage {
    method: Method,
    props: Vec<u8>,
    /// 这一级解码出来的长度。
    size: u64,
}

#[derive(Clone, Copy)]
enum Method {
    Copy,
    Lzma,
    Lzma2,
}

impl Stage {
    fn new(coder: &Coder, size: u64) -> Result<Self, String> {
        let method = match coder.method {
            method::COPY => Method::Copy,
            method::LZMA => Method::Lzma,
            method::LZMA2 => Method::Lzma2,
            other => return Err(refuse(other)),
        };
        Ok(Self {
            method,
            props: coder.props.clone(),
            size,
        })
    }

    /// 在 `input`（上一级的出口）后面接上这一级的解码器。
    fn wrap(&self, input: Box<dyn Source>) -> Result<Box<dyn Source>, String> {
        match self.method {
            Method::Copy => Ok(input),
            Method::Lzma => {
                // 属性：lc/lp/pb 编成的 1 字节，加 4 字节字典大小
                let &[props, d0, d1, d2, d3, ..] = self.props.as_slice() else {
                    return Err(corrupt());
                };
                let dict = u32::from_le_bytes([d0, d1, d2, d3]);
                check_dict(dict)?;
                let reader = LzmaReader::new_with_props(input, self.size, props, dict, None)
                    .map_err(|e| explain(&e))?;
                Ok(Box::new(Sequential(reader)))
            }
            Method::Lzma2 => {
                let &[props, ..] = self.props.as_slice() else {
                    return Err(corrupt());
                };
                let dict = lzma2_dict_size(props).map_err(|_| corrupt())?;
                check_dict(dict)?;
                Ok(Box::new(Sequential(Lzma2Reader::new(input, dict, None))))
            }
        }
    }
}

fn check_dict(dict: u32) -> Result<(), String> {
    if dict > MAX_DICT {
        return Err(tr("压缩包的字典太大，暂不支持").into());
    }
    Ok(())
}

/// 不认的压缩方法：说清楚是哪一种；加密单独说。
fn refuse(id: u64) -> String {
    let name = match id {
        method::AES => return tr("压缩包有密码保护，暂不支持").into(),
        0x03 => "Delta",
        0x04..=0x0B
        | 0x03_03_01_03
        | 0x03_03_02_05
        | 0x03_03_04_01
        | 0x03_03_05_01
        | 0x03_03_07_01
        | 0x03_03_08_05 => "BCJ",
        0x03_03_01_1B => "BCJ2",
        0x03_04_01 => "PPMd",
        0x04_01_08 => "Deflate",
        0x04_01_09 => "Deflate64",
        0x04_02_02 => "BZip2",
        other => {
            return tr_fmt!(
                "压缩包用了暂不支持的压缩方式（{other}）",
                other = format!("{:X}", other)
            )
        }
    };
    tr_fmt!("压缩包用了暂不支持的压缩方式（{name}）", name = name)
}

#[cfg(test)]
mod tests;
