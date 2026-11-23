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

use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use lzma_rust2::{Lzma2Reader, LzmaReader};

use super::names;
use super::seq::{crc32, explain, Archive, Item, Opened, Packed, Sequential, Source, Streams};
use super::xz::lzma2_dict_size;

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
    "不是有效的 7z 文件".into()
}

fn corrupt() -> String {
    "压缩包已损坏".into()
}

fn truncated() -> String {
    explain(&io::ErrorKind::UnexpectedEof.into())
}

fn unsupported_layout() -> String {
    "这个 7z 压缩包用了暂不支持的结构".into()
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
        return Err("压缩包的字典太大，暂不支持".into());
    }
    Ok(())
}

/// 不认的压缩方法：说清楚是哪一种；加密单独说。
fn refuse(id: u64) -> String {
    let name = match id {
        method::AES => return "压缩包有密码保护，暂不支持".into(),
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
        other => return format!("压缩包用了暂不支持的压缩方式（{other:X}）"),
    };
    format!("压缩包用了暂不支持的压缩方式（{name}）")
}

// ---------------------------------------------------------------------------------------------
// 文件头
// ---------------------------------------------------------------------------------------------

/// 读签名头与文件头，列出清单。返回清单与所有固实块。
fn parse(file: &Arc<Archive>, keep: fn(&str) -> bool) -> Result<(Vec<Item>, Vec<Folder>), String> {
    let mut head = [0u8; START_HEADER as usize];
    Packed::new(file.clone(), 0, START_HEADER)
        .read_exact(&mut head)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                not_7z()
            } else {
                explain(&e)
            }
        })?;
    if head[..6] != SIGNATURE {
        return Err(not_7z());
    }
    // 7-Zip 写压缩包是先留出签名头、写完才回头填：中途断了就剩全零
    if head[8..].iter().all(|&b| b == 0) {
        return Err(truncated());
    }
    if head[6] != 0 {
        return Err("这个 7z 压缩包的版本太新，暂不支持".into());
    }
    if crc32(&head[12..]) != le32(&head[8..]) {
        return Err(corrupt());
    }
    let (offset, size, crc) = (le64(&head[12..]), le64(&head[20..]), le32(&head[28..]));
    if size == 0 {
        // 空压缩包
        return Ok((Vec::new(), Vec::new()));
    }
    if size > MAX_HEADER {
        return Err(corrupt());
    }
    let at = START_HEADER.checked_add(offset).ok_or_else(corrupt)?;
    let mut data = read_range(file, at, size)?;
    if crc32(&data) != crc {
        return Err(corrupt());
    }
    for _ in 0..MAX_ENCODED {
        let decoded = {
            let mut r = Bytes::new(&data);
            match r.u8()? {
                id::HEADER => return header(&mut r, keep),
                id::ENCODED_HEADER => decode_header(file, &streams_info(&mut r)?)?,
                _ => return Err(corrupt()),
            }
        };
        data = decoded;
    }
    Err(corrupt())
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn le64(bytes: &[u8]) -> u64 {
    let mut eight = [0u8; 8];
    eight.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(eight)
}

/// 读文件里的一段；够不着就是文件不完整。
fn read_range(file: &Arc<Archive>, at: u64, len: u64) -> Result<Vec<u8>, String> {
    let end = at.checked_add(len).ok_or_else(corrupt)?;
    if end > file.size() {
        return Err(truncated());
    }
    let mut data = vec![0u8; usize::try_from(len).map_err(|_| corrupt())?];
    Packed::new(file.clone(), at, end)
        .read_exact(&mut data)
        .map_err(|e| explain(&e))?;
    Ok(data)
}

/// 压缩过的文件头：第一个固实块解出来就是真正的文件头。
fn decode_header(file: &Arc<Archive>, layout: &Layout) -> Result<Vec<u8>, String> {
    let folder = layout.folders.first().ok_or_else(corrupt)?;
    if folder.unpack > MAX_HEADER {
        return Err(corrupt());
    }
    let mut data = Vec::new();
    folder
        .open(file)?
        .take(folder.unpack)
        .read_to_end(&mut data)
        .map_err(|e| explain(&e))?;
    if data.len() as u64 != folder.unpack {
        return Err(truncated());
    }
    if folder.crc.is_some_and(|want| crc32(&data) != want) {
        return Err(corrupt());
    }
    Ok(data)
}

/// 固实块，和每个文件在块里的位置。
#[derive(Default)]
struct Layout {
    folders: Vec<Folder>,
    /// 所有带数据的文件的数据段，按文件头里排的顺序（先第一个块里的，再第二个块里的……）。
    subs: Vec<Sub>,
}

/// 一个文件的数据段。
struct Sub {
    folder: usize,
    /// 在块解码之后的流里的起点与长度。
    offset: u64,
    size: u64,
    crc: Option<u32>,
}

/// 真正的文件头：压缩数据的分布，加上文件清单。
fn header(r: &mut Bytes, keep: fn(&str) -> bool) -> Result<(Vec<Item>, Vec<Folder>), String> {
    let mut layout = Layout::default();
    let mut files = None;
    loop {
        match r.u8()? {
            id::END => break,
            id::ARCHIVE_PROPERTIES => loop {
                if r.u8()? == id::END {
                    break;
                }
                r.skip_property()?;
            },
            // 额外的数据流：只有“外部数据”才会引用，而我们不认外部数据
            id::ADDITIONAL_STREAMS => {
                streams_info(r)?;
            }
            id::MAIN_STREAMS => layout = streams_info(r)?,
            id::FILES_INFO => files = Some(files_info(r)?),
            _ => return Err(corrupt()),
        }
    }
    let items = match files {
        Some(files) => items(files, &layout.subs, keep)?,
        None => Vec::new(),
    };
    Ok((items, layout.folders))
}

/// 压缩数据在文件里的分布。
struct Packs {
    /// 第一路压缩数据的位置，从签名头之后算起。
    pos: u64,
    sizes: Vec<u64>,
}

fn streams_info(r: &mut Bytes) -> Result<Layout, String> {
    let mut packs = Packs {
        pos: 0,
        sizes: Vec::new(),
    };
    let mut folders = Vec::new();
    let mut subs = None;
    loop {
        match r.u8()? {
            id::END => break,
            id::PACK_INFO => packs = pack_info(r)?,
            id::UNPACK_INFO => folders = unpack_info(r, &packs)?,
            id::SUBSTREAMS => subs = Some(substreams(r, &folders)?),
            _ => return Err(corrupt()),
        }
    }
    // 没写“每块里有几个文件”就是每块一个
    let subs = subs.unwrap_or_else(|| whole_folders(&folders));
    Ok(Layout { folders, subs })
}

fn pack_info(r: &mut Bytes) -> Result<Packs, String> {
    let pos = r.number()?;
    let count = r.count()?;
    if count > MAX_FILES {
        return Err(corrupt());
    }
    let mut sizes = Vec::new();
    loop {
        match r.u8()? {
            id::END => break,
            id::SIZE => {
                sizes = (0..count).map(|_| r.number()).collect::<Result<_, _>>()?;
            }
            // 压缩数据自己的校验和：解码之后文件有校验，这个用不上
            id::CRC => {
                r.digests(count)?;
            }
            _ => r.skip_property()?,
        }
    }
    if sizes.len() != count {
        return Err(corrupt());
    }
    Ok(Packs { pos, sizes })
}

/// 一直读到 `wanted` 为止，途中不认的属性跳过去。
fn wait_for(r: &mut Bytes, wanted: u8) -> Result<(), String> {
    loop {
        match r.u8()? {
            n if n == wanted => return Ok(()),
            id::END => return Err(corrupt()),
            _ => r.skip_property()?,
        }
    }
}

fn unpack_info(r: &mut Bytes, packs: &Packs) -> Result<Vec<Folder>, String> {
    wait_for(r, id::FOLDER)?;
    let count = r.count()?;
    if count > MAX_FOLDERS {
        return Err(corrupt());
    }
    // 外部数据：固实块的描述放在别的流里
    if r.u8()? != 0 {
        return Err(unsupported_layout());
    }
    let mut raws = (0..count)
        .map(|_| raw_folder(r))
        .collect::<Result<Vec<_>, _>>()?;
    wait_for(r, id::CODERS_UNPACK_SIZE)?;
    for raw in &mut raws {
        raw.sizes = (0..raw.outs())
            .map(|_| r.number())
            .collect::<Result<_, _>>()?;
    }
    loop {
        match r.u8()? {
            id::END => break,
            id::CRC => {
                for (raw, crc) in raws.iter_mut().zip(r.digests(count)?) {
                    raw.crc = crc;
                }
            }
            _ => r.skip_property()?,
        }
    }

    // 每个块用到几路压缩数据，就从压缩数据区里依次取几路
    let mut offset = START_HEADER.checked_add(packs.pos).ok_or_else(corrupt)?;
    let mut next = 0usize;
    let mut folders = Vec::with_capacity(raws.len());
    for raw in raws {
        let first = next;
        next = next.checked_add(raw.packed.len()).ok_or_else(corrupt)?;
        let sizes = packs.sizes.get(first..next).ok_or_else(corrupt)?;
        let start = offset;
        for &size in sizes {
            offset = offset.checked_add(size).ok_or_else(corrupt)?;
        }
        let size = *sizes.first().ok_or_else(corrupt)?;
        folders.push(raw.finish(start, size)?);
    }
    Ok(folders)
}

/// 文件头里写的解码器。
struct Coder {
    method: u64,
    props: Vec<u8>,
    /// 输入、输出的路数（从解码的方向看：输入是压缩的一侧）。
    ins: usize,
    outs: usize,
}

/// 刚解析出来、还没搭成链的固实块。
struct RawFolder {
    coders: Vec<Coder>,
    /// 把某一路输入接到某一路输出上：`(输入, 输出)`，编号是把所有解码器的输入（输出）连起来排的。
    binds: Vec<(usize, usize)>,
    /// 直接取自压缩数据区的输入。
    packed: Vec<usize>,
    /// 每一路输出解码出来的长度。
    sizes: Vec<u64>,
    crc: Option<u32>,
}

fn raw_folder(r: &mut Bytes) -> Result<RawFolder, String> {
    let count = r.count()?;
    if count == 0 || count > MAX_CODERS {
        return Err(corrupt());
    }
    let mut coders = Vec::with_capacity(count);
    for _ in 0..count {
        let flags = r.u8()?;
        // 最高位是“还有备选方法”，早就不用了
        if flags & 0x80 != 0 {
            return Err(unsupported_layout());
        }
        let id = r.take(usize::from(flags & 0x0F))?;
        if id.len() > 8 {
            return Err(corrupt());
        }
        let method = id.iter().fold(0u64, |acc, &b| acc << 8 | u64::from(b));
        // 带 0x10 的是多路输入输出的解码器（BCJ2 有四路输入）
        let (ins, outs) = if flags & 0x10 != 0 {
            (stream_count(r)?, stream_count(r)?)
        } else {
            (1, 1)
        };
        let props = if flags & 0x20 != 0 {
            let len = r.count()?;
            r.take(len)?.to_vec()
        } else {
            Vec::new()
        };
        coders.push(Coder {
            method,
            props,
            ins,
            outs,
        });
    }
    let total_in: usize = coders.iter().map(|c| c.ins).sum();
    let total_out: usize = coders.iter().map(|c| c.outs).sum();
    // 每个解码器的输出，除了最后的成品，都要接到别的解码器的输入上
    let bound = total_out - 1;
    if bound >= total_in {
        return Err(corrupt());
    }
    let mut binds = Vec::with_capacity(bound);
    let (mut used_in, mut used_out) = (vec![false; total_in], vec![false; total_out]);
    for _ in 0..bound {
        let (input, output) = (r.index(total_in)?, r.index(total_out)?);
        if std::mem::replace(&mut used_in[input], true)
            || std::mem::replace(&mut used_out[output], true)
        {
            return Err(corrupt());
        }
        binds.push((input, output));
    }
    let packed = if total_in - bound == 1 {
        // 只有一路的话不写，剩下的那个没接上的输入就是
        vec![used_in.iter().position(|&used| !used).ok_or_else(corrupt)?]
    } else {
        (0..total_in - bound)
            .map(|_| r.index(total_in))
            .collect::<Result<_, _>>()?
    };
    Ok(RawFolder {
        coders,
        binds,
        packed,
        sizes: Vec::new(),
        crc: None,
    })
}

fn stream_count(r: &mut Bytes) -> Result<usize, String> {
    match r.index(MAX_STREAMS + 1)? {
        0 => Err(corrupt()),
        n => Ok(n),
    }
}

impl RawFolder {
    fn outs(&self) -> usize {
        self.coders.iter().map(|c| c.outs).sum()
    }

    /// 成品是哪一路输出：没有被接到别处去的那个。
    fn main_out(&self) -> Result<usize, String> {
        (0..self.outs())
            .find(|out| self.binds.iter().all(|&(_, bound)| bound != *out))
            .ok_or_else(corrupt)
    }

    fn finish(self, start: u64, size: u64) -> Result<Folder, String> {
        let main = self.main_out()?;
        let unpack = *self.sizes.get(main).ok_or_else(corrupt)?;
        Ok(Folder {
            stages: self.stages(main),
            pack: (start, size),
            unpack,
            crc: self.crc,
        })
    }

    /// 从成品往回追，把解码器一级一级排出来（最后翻成从压缩数据往外的顺序）。
    /// 只认每级都是一进一出的单链；多路输入的（BCJ2）连同不认的方法一起拒绝。
    fn stages(&self, main: usize) -> Result<Vec<Stage>, String> {
        let mut stages = Vec::new();
        let mut output = main;
        let input = loop {
            // 产出 `output` 的解码器，以及它的输入从第几路起算
            let (mut first_in, mut first_out) = (0, 0);
            let mut found = None;
            for coder in &self.coders {
                if (first_out..first_out + coder.outs).contains(&output) {
                    found = Some((coder, first_in));
                    break;
                }
                first_in += coder.ins;
                first_out += coder.outs;
            }
            let (coder, input) = found.ok_or_else(corrupt)?;
            if coder.ins != 1 || coder.outs != 1 {
                return Err(refuse(coder.method));
            }
            let size = *self.sizes.get(output).ok_or_else(corrupt)?;
            stages.push(Stage::new(coder, size)?);
            match self.binds.iter().find(|&&(bound, _)| bound == input) {
                Some(&(_, next)) if stages.len() <= self.coders.len() => output = next,
                Some(_) => return Err(corrupt()),
                None => break input,
            }
        };
        if stages.len() != self.coders.len() || self.packed != [input] {
            return Err(corrupt());
        }
        stages.reverse();
        Ok(stages)
    }
}

/// 没写“每块里有几个文件”：每块就是一个文件。
fn whole_folders(folders: &[Folder]) -> Vec<Sub> {
    folders
        .iter()
        .enumerate()
        .map(|(folder, f)| Sub {
            folder,
            offset: 0,
            size: f.unpack,
            crc: f.crc,
        })
        .collect()
}

fn substreams(r: &mut Bytes, folders: &[Folder]) -> Result<Vec<Sub>, String> {
    let mut counts = vec![1usize; folders.len()];
    let mut kind;
    loop {
        kind = r.u8()?;
        match kind {
            id::NUM_UNPACK_STREAM => {
                for count in &mut counts {
                    *count = r.count()?;
                }
            }
            id::SIZE | id::CRC | id::END => break,
            _ => r.skip_property()?,
        }
    }
    let total = counts
        .iter()
        .try_fold(0usize, |sum, &n| sum.checked_add(n))
        .filter(|&total| total <= MAX_FILES)
        .ok_or_else(corrupt)?;

    // 每块里除最后一个文件之外的长度写在这里；最后一个是块的总长减去前面的
    let mut subs = Vec::new();
    for (folder, f) in folders.iter().enumerate() {
        let n = counts[folder];
        if n == 0 {
            continue;
        }
        let mut offset = 0u64;
        if n > 1 && kind != id::SIZE {
            return Err(corrupt());
        }
        for _ in 1..n {
            let size = r.number()?;
            subs.push(Sub {
                folder,
                offset,
                size,
                crc: None,
            });
            offset = offset.checked_add(size).ok_or_else(corrupt)?;
        }
        let size = f.unpack.checked_sub(offset).ok_or_else(corrupt)?;
        subs.push(Sub {
            folder,
            offset,
            size,
            crc: None,
        });
    }
    debug_assert_eq!(subs.len(), total);
    if kind == id::SIZE {
        kind = r.u8()?;
    }

    // 校验和：只有一个文件而且块自己有校验的，沿用块的；其余的在这里按顺序给出
    let inherits = |folder: usize| counts[folder] == 1 && folders[folder].crc.is_some();
    let needed: usize = (0..folders.len())
        .filter(|&folder| !inherits(folder))
        .map(|folder| counts[folder])
        .sum();
    let mut given = Vec::new();
    loop {
        match kind {
            id::END => break,
            id::CRC => given = r.digests(needed)?,
            _ => r.skip_property()?,
        }
        kind = r.u8()?;
    }
    let mut given = given.into_iter();
    let mut at = 0;
    for (folder, f) in folders.iter().enumerate() {
        for _ in 0..counts[folder] {
            subs[at].crc = if inherits(folder) {
                f.crc
            } else {
                given.next().flatten()
            };
            at += 1;
        }
    }
    Ok(subs)
}

/// 文件清单里我们用得到的几项（别的——时间、空文件标记、删除标记……——都不需要）。
struct Files {
    names: Vec<String>,
    /// 不带数据的条目：目录、空文件。
    empty: Vec<bool>,
    attrs: Vec<Option<u32>>,
}

fn files_info(r: &mut Bytes) -> Result<Files, String> {
    let count = usize::try_from(r.number()?)
        .ok()
        .filter(|&n| n <= MAX_FILES)
        .ok_or_else(corrupt)?;
    let mut files = Files {
        names: Vec::new(),
        empty: vec![false; count],
        attrs: vec![None; count],
    };
    loop {
        let kind = r.number()?;
        if kind == u64::from(id::END) {
            break;
        }
        let len = r.count()?;
        let mut data = Bytes::new(r.take(len)?);
        match u8::try_from(kind) {
            Ok(id::EMPTY_STREAM) => files.empty = data.bits(count)?,
            Ok(id::NAMES) => files.names = names_of(&mut data, count)?,
            Ok(id::WIN_ATTRIBUTES) => files.attrs = attributes(&mut data, count)?,
            _ => {}
        }
    }
    if files.names.len() != count {
        return Err(corrupt());
    }
    Ok(files)
}

/// 文件名：UTF-16 小端，各以一个 0 结尾。
fn names_of(data: &mut Bytes, count: usize) -> Result<Vec<String>, String> {
    // 外部数据：名字放在别的流里
    if data.u8()? != 0 {
        return Err(unsupported_layout());
    }
    let mut names = Vec::new();
    let mut units = Vec::new();
    let mut pairs = data.rest().chunks_exact(2);
    while names.len() < count {
        let pair = pairs.next().ok_or_else(corrupt)?;
        match u16::from_le_bytes([pair[0], pair[1]]) {
            0 => {
                names.push(String::from_utf16_lossy(&units));
                units.clear();
            }
            unit => units.push(unit),
        }
    }
    Ok(names)
}

/// Windows 文件属性；7-Zip 在 Unix 上把 `st_mode` 放在高 16 位，并置 0x8000。
fn attributes(data: &mut Bytes, count: usize) -> Result<Vec<Option<u32>>, String> {
    let defined = data.defined(count)?;
    if data.u8()? != 0 {
        return Err(unsupported_layout());
    }
    defined
        .into_iter()
        .map(|has| if has { data.u32().map(Some) } else { Ok(None) })
        .collect()
}

/// 是不是普通文件：目录、符号链接（链接的“内容”是目标路径）不是。
fn is_data_file(attrs: Option<u32>) -> bool {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    const UNIX_EXTENSION: u32 = 0x8000;
    let Some(attrs) = attrs else {
        return true;
    };
    if attrs & (DIRECTORY | REPARSE_POINT) != 0 {
        return false;
    }
    if attrs & UNIX_EXTENSION != 0 {
        let kind = (attrs >> 16) & 0o170_000;
        return kind == 0 || kind == 0o100_000;
    }
    true
}

/// 清单：带数据的、`keep` 认可的普通文件。
fn items(files: Files, subs: &[Sub], keep: fn(&str) -> bool) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    let mut data = subs.iter();
    for (i, name) in files.names.into_iter().enumerate() {
        // 目录和空文件没有数据，也没有什么可看的
        if files.empty[i] {
            continue;
        }
        let sub = data.next().ok_or_else(corrupt)?;
        let name = names::normalize(&name);
        if is_data_file(files.attrs[i]) && keep(&name) && items.len() < MAX_ITEMS {
            items.push(Item {
                name,
                stream: sub.folder,
                offset: sub.offset,
                size: sub.size,
                crc: sub.crc,
            });
        }
    }
    Ok(items)
}

/// 文件头的字节游标：读不出来（越界）一律算数据损坏。
struct Bytes<'a> {
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn rest(&self) -> &'a [u8] {
        self.data
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.data.len() {
            return Err(corrupt());
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(le32(self.take(4)?))
    }

    /// 7z 的变长整数：第一个字节里从最高位起连续的 1，有几个后面就跟几个字节；
    /// 第一个字节剩下的低位是结果的最高部分，后面的字节由低到高排列。
    fn number(&mut self) -> Result<u64, String> {
        let first = self.u8()?;
        let mut mask = 0x80u8;
        let mut value = 0u64;
        for i in 0..8 {
            if first & mask == 0 {
                return Ok(value | u64::from(first & (mask - 1)) << (8 * i));
            }
            value |= u64::from(self.u8()?) << (8 * i);
            mask >>= 1;
        }
        Ok(value)
    }

    /// 一个“个数”：后面每个元素至少占一个字节，所以不会比剩下的字节还多。
    fn count(&mut self) -> Result<usize, String> {
        usize::try_from(self.number()?)
            .ok()
            .filter(|&n| n <= self.data.len())
            .ok_or_else(corrupt)
    }

    /// 一个小于 `below` 的编号。
    fn index(&mut self, below: usize) -> Result<usize, String> {
        usize::try_from(self.number()?)
            .ok()
            .filter(|&i| i < below)
            .ok_or_else(corrupt)
    }

    /// 带长度的属性：不认的整个跳过去。
    fn skip_property(&mut self) -> Result<(), String> {
        let len = self.count()?;
        self.take(len).map(|_| ())
    }

    /// 位向量：高位在前，`n` 位占 ⌈n/8⌉ 个字节。
    fn bits(&mut self, n: usize) -> Result<Vec<bool>, String> {
        let bytes = self.take(n.div_ceil(8))?;
        Ok((0..n)
            .map(|i| bytes[i / 8] & (0x80 >> (i % 8)) != 0)
            .collect())
    }

    /// “全都有”的标志字节；不是全都有的话，后面跟一个位向量说哪些有。
    fn defined(&mut self, n: usize) -> Result<Vec<bool>, String> {
        if self.u8()? != 0 {
            Ok(vec![true; n])
        } else {
            self.bits(n)
        }
    }

    /// 一串可能缺的 CRC32。
    fn digests(&mut self, n: usize) -> Result<Vec<Option<u32>>, String> {
        let defined = self.defined(n)?;
        defined
            .into_iter()
            .map(|has| if has { self.u32().map(Some) } else { Ok(None) })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::{check_opened, fixture_images, TempFile};
    use super::*;

    // 真实工具做的样本，内容是几张很小的 BMP（含中文名、深层目录、超过 100 字节的路径、空目录）。
    // 官方 7-Zip 26.05：LZMA2（默认，固实）、LZMA、存储、非固实、每 2 个文件一个固实块、不压缩文件头；
    // libarchive（bsdtar）的 7zip 写入器：另一份独立实现，存储与 Deflate。
    const LZMA2: &[u8] = include_bytes!("testdata/7z-lzma2.7z");
    const LZMA: &[u8] = include_bytes!("testdata/7z-lzma.7z");
    const STORE: &[u8] = include_bytes!("testdata/7z-store.7z");
    const NONSOLID: &[u8] = include_bytes!("testdata/7z-nonsolid.7z");
    const SOLID_2F: &[u8] = include_bytes!("testdata/7z-solid-2f.7z");
    const PLAIN_HEADER: &[u8] = include_bytes!("testdata/7z-plain-header.7z");
    const BSD_COPY: &[u8] = include_bytes!("testdata/7z-bsd-copy.7z");
    const BSD_DEFLATE: &[u8] = include_bytes!("testdata/7z-bsd-deflate.7z");
    // 三张 0.9 MB 的 BMP，固实在一个 LZMA2 块里（字典 1 MiB，比解出来的总量小）。
    const BIG: &[u8] = include_bytes!("testdata/7z-big.7z");
    // 带空文件与空目录。
    const WITH_EMPTIES: &[u8] = include_bytes!("testdata/7z-empty.7z");
    // 不认的：过滤器、别的压缩方法、多路输入的 BCJ2、加密（文件头明文 / 文件头也加密）。
    const BCJ: &[u8] = include_bytes!("testdata/7z-bcj.7z");
    const DELTA: &[u8] = include_bytes!("testdata/7z-delta.7z");
    const PPMD: &[u8] = include_bytes!("testdata/7z-ppmd.7z");
    const BZIP2: &[u8] = include_bytes!("testdata/7z-bzip2.7z");
    const BCJ2: &[u8] = include_bytes!("testdata/7z-bcj2.7z");
    const AES: &[u8] = include_bytes!("testdata/7z-aes.7z");
    const AES_HEADERS: &[u8] = include_bytes!("testdata/7z-aes-headers.7z");

    fn is_image(name: &str) -> bool {
        super::super::is_image_entry(name)
    }

    /// 写成真实文件再打开（文件要活得比 `Opened` 久：读的时候还要用）。
    fn sample(bytes: &[u8]) -> (TempFile, Result<Opened, String>) {
        let file = TempFile::new("sample.7z", bytes);
        let opened = open(file.path(), is_image);
        (file, opened)
    }

    /// 不经过文件：成千上万次的扫荡式测试用它（写那么多文件太慢）。
    fn open_bytes(bytes: &[u8]) -> Result<Opened, String> {
        open_archive(Archive::in_memory(bytes), is_image)
    }

    fn names_of(opened: &Opened) -> Vec<String> {
        let mut names: Vec<String> = opened.names().map(str::to_owned).collect();
        names.sort();
        names
    }

    fn fixture_names(with_long: bool) -> Vec<String> {
        fixture_images(with_long)
            .into_iter()
            .map(|(name, ..)| name)
            .collect()
    }

    // ---- 手工拼 7z：真实工具做不出来的各种怪结构 ----

    /// 7z 的变长整数（`Bytes::number` 的反面）。
    fn put_number(out: &mut Vec<u8>, value: u64) {
        let mut first = 0u8;
        let mut mask = 0x80u8;
        for extra in 0..8usize {
            if value < 1u64 << (7 * (extra + 1)) {
                out.push(first | (value >> (8 * extra)) as u8);
                out.extend_from_slice(&value.to_le_bytes()[..extra]);
                return;
            }
            first |= mask;
            mask >>= 1;
        }
        out.push(0xFF);
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_len(out: &mut Vec<u8>, len: usize) {
        put_number(out, len as u64);
    }

    fn property(out: &mut Vec<u8>, kind: u8, data: &[u8]) {
        out.push(kind);
        put_len(out, data.len());
        out.extend_from_slice(data);
    }

    fn bits(flags: &[bool]) -> Vec<u8> {
        let mut out = vec![0u8; flags.len().div_ceil(8)];
        for (i, _) in flags.iter().enumerate().filter(|(_, &set)| set) {
            out[i / 8] |= 0x80 >> (i % 8);
        }
        out
    }

    enum Entry<'a> {
        File(&'a str, &'a [u8]),
        /// 带数据，但属性（Windows 属性，高 16 位放 Unix 的 `st_mode`）是指定的。
        Attr(&'a str, &'a [u8], u32),
        Empty(&'a str),
        Dir(&'a str),
    }

    impl Entry<'_> {
        fn name(&self) -> &str {
            match self {
                Entry::File(name, _) | Entry::Attr(name, _, _) => name,
                Entry::Empty(name) | Entry::Dir(name) => name,
            }
        }

        fn data(&self) -> Option<&[u8]> {
            match self {
                Entry::File(_, data) | Entry::Attr(_, data, _) => Some(data),
                Entry::Empty(_) | Entry::Dir(_) => None,
            }
        }
    }

    const ARCHIVE: u32 = 0x20;
    const SYMLINK: u32 = 0o120_777 << 16 | 0x8000 | ARCHIVE;
    const UNIX_FILE: u32 = 0o100_644 << 16 | 0x8000 | ARCHIVE;

    #[derive(Clone, Copy, PartialEq)]
    enum Layout {
        /// 每个文件一个固实块，不写“每块里有几个文件”。
        PerFile,
        /// 所有文件在一个块里，写明每个文件的长度与校验和。
        Solid,
    }

    /// 签名头 + 压缩数据 + 文件头（文件头不压缩）。
    fn raw_archive(header: &[u8], packed: &[u8]) -> Vec<u8> {
        let mut rest = Vec::new();
        rest.extend((packed.len() as u64).to_le_bytes());
        rest.extend((header.len() as u64).to_le_bytes());
        rest.extend(crc32(header).to_le_bytes());
        let mut out = Vec::new();
        out.extend(SIGNATURE);
        out.extend([0, 4]);
        out.extend(crc32(&rest).to_le_bytes());
        out.extend(rest);
        out.extend(packed);
        out.extend(header);
        out
    }

    fn build(entries: &[Entry], layout: Layout) -> Vec<u8> {
        build_with(entries, layout, &[0x00], &[])
    }

    /// 用指定的解码器编号与属性造压缩包；数据照原样放进去，所以只有 Copy 能读出东西，
    /// 别的用来造“不认的方法”“坏属性”。
    fn build_with(entries: &[Entry], layout: Layout, coder: &[u8], props: &[u8]) -> Vec<u8> {
        let files: Vec<&[u8]> = entries.iter().filter_map(Entry::data).collect();
        let packed: Vec<u8> = files.concat();
        let groups: Vec<&[&[u8]]> = match layout {
            Layout::PerFile => files.chunks(1).collect(),
            Layout::Solid if files.is_empty() => Vec::new(),
            Layout::Solid => vec![&files[..]],
        };
        let total = |group: &[&[u8]]| group.iter().map(|d| d.len() as u64).sum::<u64>();

        let mut h = vec![id::HEADER];
        if !files.is_empty() {
            h.push(id::MAIN_STREAMS);
            h.push(id::PACK_INFO);
            put_number(&mut h, 0);
            put_len(&mut h, groups.len());
            h.push(id::SIZE);
            for group in &groups {
                put_number(&mut h, total(group));
            }
            h.push(id::END);

            h.push(id::UNPACK_INFO);
            h.push(id::FOLDER);
            put_len(&mut h, groups.len());
            h.push(0);
            for _ in &groups {
                put_number(&mut h, 1);
                h.push(coder.len() as u8 | if props.is_empty() { 0 } else { 0x20 });
                h.extend_from_slice(coder);
                if !props.is_empty() {
                    put_len(&mut h, props.len());
                    h.extend_from_slice(props);
                }
            }
            h.push(id::CODERS_UNPACK_SIZE);
            for group in &groups {
                put_number(&mut h, total(group));
            }
            if layout == Layout::PerFile {
                h.extend([id::CRC, 1]);
                for group in &groups {
                    h.extend(crc32(group[0]).to_le_bytes());
                }
            }
            h.push(id::END);

            if layout == Layout::Solid {
                h.push(id::SUBSTREAMS);
                h.push(id::NUM_UNPACK_STREAM);
                put_len(&mut h, files.len());
                if files.len() > 1 {
                    h.push(id::SIZE);
                    for data in &files[..files.len() - 1] {
                        put_len(&mut h, data.len());
                    }
                }
                h.extend([id::CRC, 1]);
                for data in &files {
                    h.extend(crc32(data).to_le_bytes());
                }
                h.push(id::END);
            }
            h.push(id::END);
        }

        h.push(id::FILES_INFO);
        put_len(&mut h, entries.len());
        let empty: Vec<bool> = entries.iter().map(|e| e.data().is_none()).collect();
        if empty.contains(&true) {
            property(&mut h, id::EMPTY_STREAM, &bits(&empty));
            let is_file: Vec<bool> = entries
                .iter()
                .filter(|e| e.data().is_none())
                .map(|e| matches!(e, Entry::Empty(_)))
                .collect();
            property(&mut h, 0x0F, &bits(&is_file));
        }
        let mut names = vec![0u8];
        for entry in entries {
            for unit in entry.name().encode_utf16() {
                names.extend(unit.to_le_bytes());
            }
            names.extend([0, 0]);
        }
        property(&mut h, id::NAMES, &names);
        let attrs: Vec<Option<u32>> = entries
            .iter()
            .map(|e| match e {
                Entry::Attr(_, _, attrs) => Some(*attrs),
                Entry::Dir(_) => Some(0x10),
                Entry::File(..) | Entry::Empty(_) => None,
            })
            .collect();
        if attrs.iter().any(Option::is_some) {
            let defined: Vec<bool> = attrs.iter().map(Option::is_some).collect();
            let mut data = vec![0u8];
            data.extend(bits(&defined));
            data.push(0);
            for attrs in attrs.iter().flatten() {
                data.extend(attrs.to_le_bytes());
            }
            property(&mut h, id::WIN_ATTRIBUTES, &data);
        }
        h.extend([id::END, id::END]);
        raw_archive(&h, &packed)
    }

    /// 改过文件头的字节之后，把两处校验和重新算对（不然一个字节都进不了解析）。
    fn refresh_crcs(bytes: &mut [u8]) {
        let at = START_HEADER as usize + le64(&bytes[12..]) as usize;
        let size = le64(&bytes[20..]) as usize;
        if let Some(header) = bytes.get(at..at + size) {
            let crc = crc32(header);
            bytes[28..32].copy_from_slice(&crc.to_le_bytes());
        }
        let crc = crc32(&bytes[12..32]);
        bytes[8..12].copy_from_slice(&crc.to_le_bytes());
    }

    /// 文件头从哪里开始（压缩数据在它前面）。
    fn header_start(bytes: &[u8]) -> usize {
        START_HEADER as usize + le64(&bytes[12..]) as usize
    }

    /// 把能读的都读一遍：可以失败，不可以 panic。
    fn exercise(opened: &Opened) {
        let names: Vec<String> = opened.names().map(str::to_owned).collect();
        for name in &names {
            let _ = opened.size_of(name);
            let _ = opened.read(name);
        }
        opened.release();
    }

    /// 解析 `header` 这段文件头，必须报错（不是 panic、不是卡死）。
    fn refuses(label: &str, header: &[u8], packed: &[u8]) -> String {
        open_bytes(&raw_archive(header, packed)).expect_err(label)
    }

    // ---- 基本编码 ----

    #[test]
    fn numbers_use_the_seven_zip_variable_length_encoding() {
        let cases: [(&[u8], u64); 8] = [
            (&[0x00], 0),
            (&[0x7F], 127),
            (&[0x80, 0x80], 128),
            (&[0xBF, 0xFF], 0x3FFF),
            (&[0xC0, 0x00, 0x40], 0x4000),
            (&[0xE1, 0x01, 0x02, 0x03], 0x0103_0201),
            (&[0xFF, 1, 2, 3, 4, 5, 6, 7, 8], 0x0807_0605_0403_0201),
            (&[0xFE, 1, 2, 3, 4, 5, 6, 7], 0x0007_0605_0403_0201),
        ];
        for (bytes, value) in cases {
            let mut r = Bytes::new(bytes);
            assert_eq!(r.number().unwrap(), value, "{bytes:?}");
            assert!(r.rest().is_empty(), "{bytes:?}");
        }
        // 缺字节
        assert!(Bytes::new(&[0x80]).number().is_err());
        assert!(Bytes::new(&[0xFF, 1, 2]).number().is_err());
        assert!(Bytes::new(&[]).number().is_err());
        // 编码器与解码器互为反面，每个字节数的边界都走一遍
        for shift in 0..64 {
            for value in [1u64 << shift, (1u64 << shift) - 1, (1u64 << shift) + 1] {
                let mut out = Vec::new();
                put_number(&mut out, value);
                assert_eq!(Bytes::new(&out).number().unwrap(), value, "{value}");
            }
        }
        let mut out = Vec::new();
        put_number(&mut out, u64::MAX);
        assert_eq!(Bytes::new(&out).number().unwrap(), u64::MAX);
    }

    #[test]
    fn counts_indexes_and_properties_are_bounded_by_the_data() {
        // 说有 100 个，后面只剩 3 个字节
        assert!(Bytes::new(&[100, 1, 2, 3]).count().is_err());
        assert_eq!(Bytes::new(&[2, 1, 2, 3]).count().unwrap(), 2);
        assert!(Bytes::new(&[3]).index(3).is_err());
        assert_eq!(Bytes::new(&[2]).index(3).unwrap(), 2);
        // 带长度的属性：整个跳过；长度超出就是坏的
        let mut r = Bytes::new(&[2, 9, 9, 7]);
        r.skip_property().unwrap();
        assert_eq!(r.u8().unwrap(), 7);
        assert!(Bytes::new(&[5, 1]).skip_property().is_err());
    }

    #[test]
    fn bit_vectors_defined_flags_and_digests_read_in_order() {
        // 高位在前：1010 0000 1100 0000 -> 位 0、2、8、9
        let mut r = Bytes::new(&[0b1010_0000, 0b1100_0000]);
        let flags = r.bits(10).unwrap();
        let set: Vec<usize> = (0..10).filter(|&i| flags[i]).collect();
        assert_eq!(set, [0, 2, 8, 9]);
        assert!(Bytes::new(&[0xFF]).bits(9).is_err());

        // “全都有”标志：1 就是全有，不跟位向量
        assert_eq!(Bytes::new(&[1]).defined(3).unwrap(), [true; 3]);
        assert_eq!(
            Bytes::new(&[0, 0b0100_0000]).defined(3).unwrap(),
            [false, true, false]
        );

        // 校验和：位向量之后，只有“有”的才有 4 个字节
        let mut data = vec![0, 0b1010_0000];
        data.extend(0xAABB_CCDDu32.to_le_bytes());
        data.extend(0x1122_3344u32.to_le_bytes());
        assert_eq!(
            Bytes::new(&data).digests(3).unwrap(),
            [Some(0xAABB_CCDD), None, Some(0x1122_3344)]
        );
        assert!(Bytes::new(&data[..8]).digests(3).is_err());
    }

    #[test]
    fn refusals_name_the_method_and_encryption_is_called_what_it_is() {
        assert!(refuse(method::AES).contains("密码"));
        for (id, name) in [
            (0x03, "Delta"),
            (0x03_03_01_03, "BCJ"),
            (0x04, "BCJ"),
            (0x0A, "BCJ"),
            (0x03_03_01_1B, "BCJ2"),
            (0x03_04_01, "PPMd"),
            (0x04_01_08, "Deflate"),
            (0x04_01_09, "Deflate64"),
            (0x04_02_02, "BZip2"),
        ] {
            let message = refuse(id);
            assert!(
                message.contains(name) && message.contains("暂不支持"),
                "{message}"
            );
        }
        // 没见过的方法：给出编号，方便用户去查
        assert!(refuse(0x04_F7_11_01).contains("4F71101"));
    }

    // ---- 真实工具做的样本 ----

    #[test]
    fn real_archives_list_and_decode_to_real_images() {
        for (label, bytes) in [
            ("lzma2", LZMA2),
            ("lzma", LZMA),
            ("store", STORE),
            ("nonsolid", NONSOLID),
            ("solid-2f", SOLID_2F),
            ("plain-header", PLAIN_HEADER),
            ("bsdtar-copy", BSD_COPY),
        ] {
            let (_file, opened) = sample(bytes);
            let opened = opened.unwrap_or_else(|e| panic!("{label}: {e}"));
            check_opened(label, &opened, true);
        }
    }

    #[test]
    fn a_big_solid_block_reads_in_any_order_and_keeps_going_after_release() {
        let (_file, opened) = sample(BIG);
        let opened = opened.unwrap();
        assert_eq!(names_of(&opened), ["big1.bmp", "big2.bmp", "big3.bmp"]);
        let mut first = None;
        // 往前、往后、重复、跨过去又回来：游标该续的续，该重来的重来
        for (turn, name) in [
            "big3.bmp", "big1.bmp", "big2.bmp", "big2.bmp", "big1.bmp", "big3.bmp",
        ]
        .into_iter()
        .enumerate()
        {
            let data = opened.read(name).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(data.len(), 921_654, "{name}");
            assert_eq!(opened.size_of(name), Some(921_654));
            assert_eq!(&data[..2], b"BM");
            if name == "big1.bmp" {
                match &first {
                    None => first = Some(data),
                    Some(before) => assert_eq!(&data, before, "同一张图两次读出来不一样"),
                }
            }
            if turn % 2 == 1 {
                // 句柄放掉了也无所谓：下一次读自己重新打开
                opened.release();
            }
        }
        let decoded = crate::codec::load_bytes(&first.unwrap(), "big1.bmp").unwrap();
        assert_eq!(
            (decoded.frames[0].bmp.w, decoded.frames[0].bmp.h),
            (640, 480)
        );
    }

    #[test]
    fn empty_files_and_directories_are_not_listed() {
        let (_file, opened) = sample(WITH_EMPTIES);
        let opened = opened.unwrap();
        assert_eq!(names_of(&opened), ["real.bmp", "sub/second.bmp"]);
        assert!(opened.read("real.bmp").is_ok() && opened.read("sub/second.bmp").is_ok());
        // 不筛选的话也只有带数据的两张：空文件没有数据，不进清单
        let file = TempFile::new("all.7z", WITH_EMPTIES);
        let all = open(file.path(), |_| true).unwrap();
        assert_eq!(names_of(&all), ["real.bmp", "sub/second.bmp"]);
    }

    #[test]
    fn methods_we_do_not_have_are_listed_but_say_why_when_read() {
        for (label, bytes, method) in [
            ("bcj", BCJ, "BCJ"),
            ("delta", DELTA, "Delta"),
            ("ppmd", PPMD, "PPMd"),
            ("bzip2", BZIP2, "BZip2"),
            ("bcj2", BCJ2, "BCJ2"),
            ("bsd-deflate", BSD_DEFLATE, "Deflate"),
        ] {
            let (_file, opened) = sample(bytes);
            let opened = opened.unwrap_or_else(|e| panic!("{label}: {e}"));
            assert_eq!(names_of(&opened), fixture_names(true), "{label}");
            for name in names_of(&opened) {
                let error = opened.read(&name).unwrap_err();
                assert!(
                    error.contains("暂不支持") && error.contains(method),
                    "{label} {name}: {error}"
                );
            }
        }
    }

    #[test]
    fn encrypted_data_is_listed_and_encrypted_headers_refuse_the_archive() {
        let (_file, opened) = sample(AES);
        let opened = opened.unwrap();
        assert_eq!(names_of(&opened), fixture_names(true));
        assert!(opened.read("p1.bmp").unwrap_err().contains("密码"));

        let (_file, opened) = sample(AES_HEADERS);
        assert!(opened.unwrap_err().contains("密码"));
    }

    // ---- 不是 7z、被截断、被改坏 ----

    #[test]
    fn files_that_are_not_7z_say_so_and_unfinished_ones_say_incomplete() {
        for bytes in [&b"plain text, not an archive at all......."[..], b"7z", b""] {
            let (_file, opened) = sample(bytes);
            assert!(opened.unwrap_err().contains("不是有效的 7z"), "{bytes:?}");
        }
        // 签名对，但签名头还是全零：7-Zip 写到一半断了
        let mut unfinished = LZMA2.to_vec();
        unfinished[8..32].fill(0);
        let (_file, opened) = sample(&unfinished);
        assert!(opened.unwrap_err().contains("不完整"));
        // 起始头的校验和不对
        let mut bad = LZMA2.to_vec();
        bad[9] ^= 0xFF;
        let (_file, opened) = sample(&bad);
        assert!(opened.unwrap_err().contains("损坏"));
        // 主版本号不是 0
        let mut future = LZMA2.to_vec();
        future[6] = 1;
        let (_file, opened) = sample(&future);
        assert!(opened.unwrap_err().contains("版本"));
        // 文件头的校验和不对
        let mut bad_header = LZMA2.to_vec();
        let last = bad_header.len() - 1;
        bad_header[last] ^= 1;
        let (_file, opened) = sample(&bad_header);
        assert!(opened.unwrap_err().contains("损坏"));
    }

    #[test]
    fn an_archive_missing_its_tail_is_incomplete_whatever_the_cut() {
        // 文件头在最后：缺一个字节也就没有文件头了
        for len in 0..LZMA2.len() {
            let error = open_bytes(&LZMA2[..len]).expect_err(&format!("{len}"));
            assert!(
                error.contains("不完整") || error.contains("不是有效"),
                "{len}: {error}"
            );
        }
    }

    #[test]
    fn damaged_bytes_never_panic_or_hang() {
        for bytes in [LZMA2, NONSOLID, PLAIN_HEADER, BSD_COPY, AES] {
            for pos in 0..bytes.len() {
                for flip in [0xFFu8, 0x01, 0x80] {
                    let mut damaged = bytes.to_vec();
                    damaged[pos] ^= flip;
                    // 报错也行，只要读得出来的东西不 panic
                    if let Ok(opened) = open_bytes(&damaged) {
                        exercise(&opened);
                    }
                }
            }
        }
    }

    #[test]
    fn nonsense_behind_valid_checksums_is_refused_or_harmless() {
        // 真正的坏数据不会替自己把校验和算对：这里算对，才能让解析器的每一条检查都有机会碰上
        let entries = [
            Entry::File("a.png", b"AAAA"),
            Entry::Dir("d"),
            Entry::File("d/b.png", b"BBBBBB"),
            Entry::Empty("e.png"),
            Entry::Attr("link.png", b"a.png", SYMLINK),
            Entry::File("图/c.png", b"CC"),
        ];
        let bases = [
            build(&entries, Layout::PerFile),
            build(&entries, Layout::Solid),
            PLAIN_HEADER.to_vec(),
            BSD_COPY.to_vec(),
            SOLID_2F.to_vec(),
        ];
        for base in bases {
            for pos in header_start(&base)..base.len() {
                for value in [
                    0x00u8,
                    0x01,
                    0x02,
                    0x7F,
                    0x80,
                    0xFF,
                    base[pos].wrapping_add(1),
                ] {
                    let mut bytes = base.clone();
                    bytes[pos] = value;
                    refresh_crcs(&mut bytes);
                    if let Ok(opened) = open_bytes(&bytes) {
                        exercise(&opened);
                    }
                }
            }
        }
    }

    // ---- 手工拼的怪结构 ----

    #[test]
    fn per_file_and_solid_folders_list_and_read_the_same() {
        let entries = [
            Entry::File("a.png", b"AAAA"),
            Entry::Dir("d"),
            Entry::File("d/b.png", b"BBBBBB"),
            Entry::Empty("d/empty.png"),
            Entry::File("notes.txt", b"text"),
            Entry::File("图/ç.png", b"CC"),
        ];
        for layout in [Layout::PerFile, Layout::Solid] {
            let (_file, opened) = sample(&build(&entries, layout));
            let opened = opened.unwrap();
            assert_eq!(names_of(&opened), ["a.png", "d/b.png", "图/ç.png"]);
            let order: [(&str, &[u8]); 4] = [
                ("图/ç.png", b"CC"),
                ("a.png", b"AAAA"),
                ("d/b.png", b"BBBBBB"),
                ("a.png", b"AAAA"),
            ];
            for (name, want) in order {
                assert_eq!(opened.read(name).unwrap(), want, "{name}");
            }
            assert_eq!(opened.size_of("d/b.png"), Some(6));
            assert!(opened.read("notes.txt").unwrap_err().contains("找不到"));
        }
    }

    #[test]
    fn links_and_directory_marks_are_not_images_but_unix_regular_files_are() {
        let entries = [
            Entry::File("real.png", b"R"),
            Entry::Attr("link.png", b"real.png", SYMLINK),
            Entry::Attr("dir.png", b"x", 0x10),
            Entry::Attr("reparse.png", b"x", 0x400 | ARCHIVE),
            Entry::Attr("unix.png", b"U", UNIX_FILE),
            Entry::Attr("windows.png", b"W", ARCHIVE),
        ];
        for layout in [Layout::PerFile, Layout::Solid] {
            let (_file, opened) = sample(&build(&entries, layout));
            let opened = opened.unwrap();
            assert_eq!(names_of(&opened), ["real.png", "unix.png", "windows.png"]);
            assert_eq!(opened.read("unix.png").unwrap(), b"U");
            assert_eq!(opened.read("windows.png").unwrap(), b"W");
        }
    }

    #[test]
    fn names_are_tidied_and_duplicates_resolve_to_the_later_entry() {
        let entries = [
            Entry::File("./x/a.png", b"1"),
            Entry::File("/abs/b.png", b"2"),
            Entry::File("dup.png", b"old"),
            Entry::File("dup.png", b"new"),
        ];
        let (_file, opened) = sample(&build(&entries, Layout::Solid));
        let opened = opened.unwrap();
        assert_eq!(
            names_of(&opened),
            ["abs/b.png", "dup.png", "dup.png", "x/a.png"]
        );
        assert_eq!(opened.read("dup.png").unwrap(), b"new");
        assert_eq!(opened.read("x/a.png").unwrap(), b"1");
    }

    #[test]
    fn an_archive_with_nothing_in_it_is_empty_not_broken() {
        let (_file, opened) = sample(&build(&[], Layout::Solid));
        assert!(opened.unwrap().names().next().is_none());
        // 签名头里文件头长度为 0（7-Zip 对空压缩包就是这么写的）
        let mut rest = Vec::new();
        rest.extend(0u64.to_le_bytes());
        rest.extend(0u64.to_le_bytes());
        rest.extend(0u32.to_le_bytes());
        let mut bytes = Vec::from(SIGNATURE);
        bytes.extend([0, 4]);
        bytes.extend(crc32(&rest).to_le_bytes());
        bytes.extend(rest);
        let (_file, opened) = sample(&bytes);
        assert!(opened.unwrap().names().next().is_none());
    }

    #[test]
    fn a_flipped_data_byte_fails_the_file_checksum_and_only_that_file() {
        let entries = [
            Entry::File("a.png", b"AAAAAAAA"),
            Entry::File("b.png", b"BBBBBBBB"),
        ];
        for layout in [Layout::PerFile, Layout::Solid] {
            let mut bytes = build(&entries, layout);
            // 压缩数据区从第 32 字节起：第一个文件的第三个字节
            bytes[START_HEADER as usize + 2] ^= 0x40;
            let (_file, opened) = sample(&bytes);
            let opened = opened.unwrap();
            assert!(opened.read("a.png").unwrap_err().contains("校验"));
            assert_eq!(opened.read("b.png").unwrap(), b"BBBBBBBB");
            // 出过错之后还能再读
            assert!(opened.read("a.png").is_err());
        }
    }

    #[test]
    fn bad_decoder_properties_and_huge_dictionaries_are_refused_on_read() {
        let entries = [Entry::File("a.png", b"AAAA")];
        // LZMA2：属性是 1 字节的字典大小，40 是 4 GiB 减 1，超过上限；41 以上不合法；缺属性
        for (coder, props, expect) in [
            (&[0x21][..], &[40u8][..], "字典"),
            (&[0x21], &[41], "损坏"),
            (&[0x21], &[], "损坏"),
            // LZMA：属性 5 字节（lc/lp/pb + 字典大小）：字典 2 GiB；太短；lc/lp/pb 编码不合法
            (&[0x03, 0x01, 0x01], &[0x5D, 0, 0, 0, 0x80], "字典"),
            (&[0x03, 0x01, 0x01], &[0x5D, 0, 0], "损坏"),
            (&[0x03, 0x01, 0x01], &[0xFF, 0, 0, 1, 0], "损坏"),
        ] {
            let bytes = build_with(&entries, Layout::PerFile, coder, props);
            let (_file, opened) = sample(&bytes);
            let opened = opened.unwrap();
            let error = opened.read("a.png").unwrap_err();
            assert!(error.contains(expect), "{coder:?} {props:?}: {error}");
        }
    }

    #[test]
    fn a_header_that_lies_about_counts_sizes_or_structure_is_refused() {
        let main = |body: &[u8]| {
            let mut header = vec![id::HEADER, id::MAIN_STREAMS];
            header.extend_from_slice(body);
            header
        };
        let corrupt_ok = |label: &str, header: &[u8], packed: &[u8]| {
            let error = refuses(label, header, packed);
            assert!(
                error.contains("损坏") || error.contains("暂不支持"),
                "{label}: {error}"
            );
        };

        // 声称有 2^40 个固实块
        let mut body = vec![id::UNPACK_INFO, id::FOLDER];
        put_number(&mut body, 1 << 40);
        corrupt_ok("folder count", &main(&body), b"");

        // 一个固实块里声称有 1000 个解码器（上限 64），数据也够
        let mut body = vec![id::UNPACK_INFO, id::FOLDER, 1, 0];
        put_number(&mut body, 1000);
        body.extend([0u8; 3000]);
        corrupt_ok("coder count", &main(&body), b"");

        // 压缩数据的路数比文件头剩下的字节还多
        let mut body = vec![id::PACK_INFO, 0];
        put_number(&mut body, 5000);
        body.extend([id::SIZE, 1]);
        corrupt_ok("pack count", &main(&body), b"");

        // 外部数据标记：固实块的描述放在别的流里
        let body = vec![id::UNPACK_INFO, id::FOLDER, 1, 1];
        corrupt_ok("external folders", &main(&body), b"");

        // 一个块里的文件长度加起来溢出 u64
        let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
        body.extend([
            id::UNPACK_INFO,
            id::FOLDER,
            1,
            0,
            1,
            1,
            0,
            id::CODERS_UNPACK_SIZE,
            4,
            id::END,
        ]);
        body.extend([id::SUBSTREAMS, id::NUM_UNPACK_STREAM, 3, id::SIZE]);
        put_number(&mut body, u64::MAX);
        put_number(&mut body, 2);
        body.extend([id::END, id::END]);
        corrupt_ok("size overflow", &main(&body), b"abcd");

        // 各文件长度的和超过块的总长
        let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
        body.extend([
            id::UNPACK_INFO,
            id::FOLDER,
            1,
            0,
            1,
            1,
            0,
            id::CODERS_UNPACK_SIZE,
            4,
            id::END,
        ]);
        body.extend([
            id::SUBSTREAMS,
            id::NUM_UNPACK_STREAM,
            2,
            id::SIZE,
            9,
            id::END,
            id::END,
        ]);
        corrupt_ok("sizes beyond the folder", &main(&body), b"abcd");

        // 声称有几十亿个文件，后面什么也没有
        let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
        body.extend([
            id::UNPACK_INFO,
            id::FOLDER,
            1,
            0,
            1,
            1,
            0,
            id::CODERS_UNPACK_SIZE,
            4,
            id::END,
        ]);
        body.extend([id::SUBSTREAMS, id::NUM_UNPACK_STREAM]);
        put_number(&mut body, 3_000_000_000);
        body.extend([id::END, id::END]);
        corrupt_ok("file count in substreams", &main(&body), b"abcd");

        // 文件清单里声称有 2^21 个文件，却只给了一个名字
        let mut header = vec![id::HEADER, id::FILES_INFO];
        put_number(&mut header, 1 << 21);
        header.extend([id::NAMES, 5, 0, b'a', 0, 0, 0, id::END, id::END]);
        corrupt_ok("file count", &header, b"");

        // 文件比数据段多（名字都有，数据段没有）
        let mut header = vec![id::HEADER, id::FILES_INFO, 2];
        let mut names = vec![0u8];
        for name in ["a.png", "b.png"] {
            for unit in name.encode_utf16() {
                names.extend(unit.to_le_bytes());
            }
            names.extend([0, 0]);
        }
        property(&mut header, id::NAMES, &names);
        header.extend([id::END, id::END]);
        corrupt_ok("files without data", &header, b"");

        // 名字放在外部数据里
        let header = vec![
            id::HEADER,
            id::FILES_INFO,
            1,
            id::NAMES,
            3,
            1,
            0,
            0,
            id::END,
            id::END,
        ];
        corrupt_ok("external names", &header, b"");

        // 文件头不是文件头；文件头开了个头就没了
        corrupt_ok("unknown top-level property", &[0x42], b"");
        corrupt_ok("header without an end", &[id::HEADER], b"");
        corrupt_ok("encoded header nowhere", &[id::ENCODED_HEADER], b"");
    }

    #[test]
    fn decoder_chains_that_make_no_sense_are_refused_when_read_not_trusted() {
        // 三个解码器、两条接线：第三个自己接自己，从成品追不到它——链上少了一级
        let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
        body.extend([id::UNPACK_INFO, id::FOLDER, 1, 0]);
        body.push(3);
        for _ in 0..3 {
            body.extend([0x01, 0x00]);
        }
        // 接线：输入 0 接输出 1；输入 2 接输出 2
        body.extend([0, 1, 2, 2]);
        body.push(id::CODERS_UNPACK_SIZE);
        body.extend([4, 4, 4]);
        body.extend([id::END, id::END]);
        let mut header = vec![id::HEADER, id::MAIN_STREAMS];
        header.extend(body);
        header.extend([id::FILES_INFO, 1]);
        let mut names = vec![0u8];
        for unit in "a.png".encode_utf16() {
            names.extend(unit.to_le_bytes());
        }
        names.extend([0, 0]);
        property(&mut header, id::NAMES, &names);
        header.extend([id::END, id::END]);
        let (_file, opened) = sample(&raw_archive(&header, b"abcd"));
        let opened = opened.unwrap();
        assert!(opened.read("a.png").unwrap_err().contains("损坏"));
    }
}
