//! Blender（`.blend`）：整个场景是 Blender 自己的数据库，别处画不出来；能看的只有保存时存在文件最前面的
//! 缩略图（文件管理器里认出 .blend 文件，显示的就是它），所以这里只取它。
//!
//! 文件头（12 或 17 字节：`BLENDER`、指针大小、字节序、版本）之后是一个个数据块。缩略图是名叫 `TEST` 的那一块，
//! 前面最多隔着几块 `REND`（场景名与起止帧）：宽、高（各 4 字节）与 RGBA 像素，一行行从下往上排。
//! 2.5 以前的老文件，以及存盘时没带缩略图的文件，没有这一块。
//!
//! 整个文件还可能压缩过：2.x 用 gzip，3.0 起可以用 zstd（好几帧接在一起，见 [`super::zstd`]）。
//! 缩略图在最前面，所以只解开头一小段，也不把文件整个读进内存：几 GiB 的场景也一眼就开。
//!
//! 照 Blender 自己的缩略图提取程序（blendthumb）的规矩读：块头的三种样子、`REND` 跳过、`TEST` 的尺寸上限
//! 4096、上下颠倒；格式只用了事实，代码是自己写的。

#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use pikna_raster::Bitmap;

use super::{check_size, gzip, zstd, Decoded, Error};
use crate::i18n::{tr, tr_fmt};

/// 文件头开头的七个字符。
const MAGIC: &[u8] = b"BLENDER";
/// 缩略图块与渲染信息块的类型。
const THUMBNAIL: &[u8] = b"TEST";
const RENDER_INFO: &[u8] = b"REND";
/// 缩略图一边至多这么多像素（Blender 自己也认到这里为止；它存的是 128 上下）。
const MAX_EDGE: usize = 4096;
/// 缩略图前面最多跳过几块渲染信息，每块至多多少字节（本来只有一块，七十来字节）。
const MAX_SKIPPED_BLOCKS: usize = 4;
const MAX_SKIPPED_BYTES: u64 = 1 << 20;
/// 2.5 起的文件才有缩略图（版本号是 250 的写法）。
const FIRST_VERSION_WITH_THUMBNAIL: u32 = 250;

fn bad(why: impl std::fmt::Display) -> Error {
    Error::Failed(format!("Blender: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断了"))
}

/// 读数据时出的错：读到头了是文件被截断，其余（压缩的数据坏了）带上原话。
fn failure(error: io::Error) -> Error {
    if error.kind() == ErrorKind::UnexpectedEof {
        truncated()
    } else {
        bad(tr_fmt!(
            "读不下去，数据可能已损坏（{error}）",
            error = error
        ))
    }
}

fn read_exactly(source: &mut dyn Read, buf: &mut [u8]) -> Result<(), Error> {
    source.read_exact(buf).map_err(failure)
}

/// 是 Blender 文件吗：看开头的 `BLENDER`；压缩过的外面是 gzip 或 zstd，看不出里面是什么，扩展名是 `blend` 才认。
pub(super) fn is_blend(data: &[u8], ext: Option<&str>) -> bool {
    data.starts_with(MAGIC)
        || (ext == Some("blend")
            && (data.starts_with(gzip::MAGIC) || data.starts_with(zstd::MAGIC)))
}

/// 数据块头的三种样子（Blender 源码里的 `BHead`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// 32 位指针的老文件：块类型、长度（i32）、旧地址（u32）、SDNA 序号、个数，共 20 字节。
    Pointer4,
    /// 64 位指针的文件（2.5 到 4.x）：同上，旧地址是 u64，共 24 字节。
    Pointer8,
    /// 5.0 起的 17 字节文件头配的：块类型、SDNA 序号、旧地址（u64）、长度（i64）、个数（i64），共 32 字节。
    Large,
}

impl Layout {
    fn size(self) -> usize {
        match self {
            Layout::Pointer4 => 20,
            Layout::Pointer8 => 24,
            Layout::Large => 32,
        }
    }

    /// 块头里写的数据长度；负的不是长度。`head` 是整个块头（至少 [`Layout::size`] 字节）。
    fn data_len(self, head: &[u8]) -> Option<u64> {
        let len = match self {
            Layout::Pointer4 | Layout::Pointer8 => {
                i64::from(i32::from_le_bytes(head.get(4..8)?.try_into().ok()?))
            }
            Layout::Large => i64::from_le_bytes(head.get(16..24)?.try_into().ok()?),
        };
        u64::try_from(len).ok()
    }
}

struct Header {
    layout: Layout,
    /// 写这个文件的 Blender 的版本：大版本乘一百加小版本，293 是 2.93，303 是 3.3，0500 是 5.0。
    version: u32,
}

/// 十进制数字（文件头里的版本号是文本）。
fn digits(text: &[u8]) -> Option<u32> {
    text.iter().try_fold(0u32, |sum, &c| {
        c.is_ascii_digit().then(|| sum * 10 + u32::from(c - b'0'))
    })
}

/// 读文件头。旧的是 12 字节：`BLENDER`、`_`（32 位指针）或 `-`（64 位）、`v`（小端）或 `V`（大端）、三位版本；
/// 新的是 17 字节：`BLENDER`、`17`（头的长度）、`-`、`01`（块头的格式版本）、`v`、四位版本。
fn header(source: &mut dyn Read) -> Result<Header, Error> {
    let mut head = [0u8; 12];
    read_exactly(source, &mut head)?;
    if !head.starts_with(MAGIC) {
        return Err(bad(tr("解开后不是 Blender 文件")));
    }
    match head[7] {
        pointer @ (b'_' | b'-') => {
            match head[8] {
                b'v' => {}
                b'V' => {
                    return Err(bad(tr(
                        "是大端字节序的文件（很老的 PowerPC 版 Blender 存的），读不了",
                    )))
                }
                _ => return Err(bad(tr("文件头不对"))),
            }
            let version = digits(&head[9..12]).ok_or_else(|| bad(tr("文件头里的版本号不对")))?;
            let layout = if pointer == b'_' {
                Layout::Pointer4
            } else {
                Layout::Pointer8
            };
            Ok(Header { layout, version })
        }
        b'0'..=b'9' => {
            let mut more = [0u8; 5];
            read_exactly(source, &mut more)?;
            let version = digits(&more[1..]).ok_or_else(|| bad(tr("文件头里的版本号不对")))?;
            if &head[7..12] != b"17-01" || more[0] != b'v' {
                return Err(bad(tr_fmt!(
                    "文件格式比 Pikna 认得的新（Blender {}），读不了",
                    show_version(version)
                )));
            }
            Ok(Header {
                layout: Layout::Large,
                version,
            })
        }
        _ => Err(bad(tr("文件头不对"))),
    }
}

/// 版本号写给人看：293 → 2.93，303 → 3.3，500 → 5.0（小版本不补零，和 Blender 自己的叫法一样）。
fn show_version(version: u32) -> String {
    format!("{}.{}", version / 100, version % 100)
}

/// 略过 `len` 字节。
fn skip(source: &mut dyn Read, len: u64) -> Result<(), Error> {
    let skipped = io::copy(&mut source.take(len), &mut io::sink()).map_err(failure)?;
    if skipped < len {
        return Err(truncated());
    }
    Ok(())
}

/// 缩略图的像素，已经摆正（文件里是从下往上排的）。
struct Thumbnail {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

/// 往后一块块找 `TEST`：路上只放过 `REND`，遇到别的块就是没有缩略图（不去扫描整个文件，那可能很慢）。
fn thumbnail(source: &mut dyn Read, header: &Header) -> Result<Thumbnail, Error> {
    let mut skipped = 0;
    loop {
        let mut block = [0u8; 32];
        let block = &mut block[..header.layout.size()];
        read_exactly(source, block)?;
        let len = header
            .layout
            .data_len(block)
            .ok_or_else(|| bad(tr("有一块的长度不对")))?;
        let code = &block[..4];
        if code == THUMBNAIL {
            return pixels(source, len);
        }
        if code == RENDER_INFO && skipped < MAX_SKIPPED_BLOCKS && len <= MAX_SKIPPED_BYTES {
            skip(source, len)?;
            skipped += 1;
            continue;
        }
        return Err(no_thumbnail(header.version));
    }
}

fn no_thumbnail(version: u32) -> Error {
    let reason = if version < FIRST_VERSION_WITH_THUMBNAIL {
        tr("2.5 以前的老文件没有缩略图")
    } else {
        tr("存盘时没有带缩略图")
    };
    bad(tr_fmt!(
        "文件里没有缩略图（{reason}），场景本身 Pikna 画不出来",
        reason = reason
    ))
}

/// `TEST` 块的内容：宽、高各 4 字节（小端），然后是 宽×高×4 字节的 RGBA（不预乘），从最下面一行排起。
fn pixels(source: &mut dyn Read, len: u64) -> Result<Thumbnail, Error> {
    if len < 8 {
        return Err(bad(tr("缩略图的数据块太短")));
    }
    let mut shape = [0u8; 8];
    read_exactly(source, &mut shape)?;
    let edge = |bytes: &[u8]| {
        let value = i32::from_le_bytes(bytes.try_into().ok()?);
        usize::try_from(value)
            .ok()
            .filter(|edge| (1..=MAX_EDGE).contains(edge))
    };
    let (Some(w), Some(h)) = (edge(&shape[..4]), edge(&shape[4..])) else {
        return Err(bad(tr("缩略图的尺寸不对")));
    };
    let size = w * h * 4;
    if len - 8 != size as u64 {
        return Err(bad(tr("缩略图的尺寸与数据块的长度对不上")));
    }
    check_size(w, h)?;
    // 不按声称的大小先备好内存：数据真有多少就长到多少
    let mut rgba = Vec::new();
    source
        .take(size as u64)
        .read_to_end(&mut rgba)
        .map_err(failure)?;
    if rgba.len() < size {
        return Err(truncated());
    }
    flip_vertically(&mut rgba, w * 4);
    Ok(Thumbnail { w, h, rgba })
}

/// 上下颠倒：第一行与最后一行对调，依此类推。
fn flip_vertically(rgba: &mut [u8], stride: usize) {
    let rows = rgba.len() / stride;
    for top in 0..rows / 2 {
        let (head, tail) = rgba.split_at_mut((rows - 1 - top) * stride);
        head[top * stride..(top + 1) * stride].swap_with_slice(&mut tail[..stride]);
    }
}

pub(super) fn decode(data: &[u8]) -> Result<Decoded, Error> {
    read(data)
}

/// 直接从文件里读：不把几 GiB 的场景都读进内存。开头不是 .blend 的几种样子（改了扩展名的别的文件）
/// 就是 [`Error::Unrecognized`]，调用方照常往下处理。
pub(super) fn load(path: &Path) -> Result<Decoded, Error> {
    let file = File::open(path).map_err(|e| Error::Failed(tr_fmt!("读取失败: {e}", e = e)))?;
    read(BufReader::with_capacity(1 << 16, file))
}

fn read<'a>(mut source: impl BufRead + 'a) -> Result<Decoded, Error> {
    let head = source.fill_buf().map_err(failure)?;
    let (gzipped, zstded, plain) = (
        head.starts_with(gzip::MAGIC),
        head.starts_with(zstd::MAGIC),
        head.starts_with(MAGIC),
    );
    let mut stream: Box<dyn Read + 'a> = if gzipped {
        Box::new(GzDecoder::new(source))
    } else if zstded {
        Box::new(zstd::Frames::new(source))
    } else if plain {
        Box::new(source)
    } else {
        return Err(Error::Unrecognized);
    };
    let header = header(&mut *stream)?;
    let Thumbnail { w, h, rgba } = thumbnail(&mut *stream, &header)?;
    let mut decoded = Decoded::still("Blender", Bitmap::from_rgba8(w, h, &rgba));
    decoded.note = Some(tr_fmt!(
        "显示的是 Blender {header} 存在文件里的缩略图（{w}×{h}），不是场景本身",
        header = show_version(header.version),
        w = w,
        h = h
    ));
    Ok(decoded)
}
