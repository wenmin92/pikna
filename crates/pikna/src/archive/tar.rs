//! TAR / CBT 压缩包：纯 TAR，以及 gzip（`.tar.gz`、`.tgz`）、xz（`.tar.xz`、`.txz`）
//! 与 zstd（`.tar.zst`、`.tzst`）压缩过的。
//!
//! 自写的读取器：认 V7、POSIX ustar、GNU（长名字、大于 8 GiB 的二进制长度）与 pax（扩展头里的路径与长度）。
//! 链接、目录、设备文件这些不是图像，列清单时直接略过。
//!
//! TAR 头与数据交错存放，没有集中的目录，所以要列清单就得把整个流扫一遍：纯 TAR 是在头与头之间“跳”过去，
//! 很快；压缩过的则只能整个解压出来扫，压缩包越大等得越久（解出来的内容当场丢掉，不占内存）。
//! 条目表记下每个图像在“解压之后的流”里的位置，之后读图走与 7z 相同的游标（见 [`super::seq`]）。
//!
//! 清单只在“扫到头”或“遇到损坏”时才算完：压缩包下载了一半或尾部损坏时，列出前面完整的条目；
//! 一个都没有才报错。

use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use flate2::bufread::MultiGzDecoder;

use super::names;
use super::seq::{explain, Archive, Item, Opened, Packed, Sequential, Source, Streams};
#[cfg(feature = "sevenz")]
use super::xz;
#[cfg(feature = "zstd")]
use crate::codec::zstd;
use crate::i18n::tr;

/// TAR 的块大小：头占一块，数据补零到块的整数倍。
const BLOCK: usize = 512;
/// 扩展头（长名字、pax 记录）的上限：路径最长也就几 KiB，再大一定是坏数据。
const META_MAX: u64 = 1 << 20;
/// 清单最多列这么多条图像，免得一个满是小文件的压缩包把内存吃光。
const MAX_ITEMS: usize = 1 << 20;

/// 外层的压缩方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Packing {
    Plain,
    Gzip,
    Xz,
    Bzip2,
    Zstd,
}

/// 按文件开头认压缩方式；纯 TAR 要看头的校验和对不对（`head` 至少得有一整块）。
pub fn packing_of(head: &[u8]) -> Option<Packing> {
    if head.starts_with(&[0x1F, 0x8B]) {
        Some(Packing::Gzip)
    } else if head.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0x00]) {
        Some(Packing::Xz)
    } else if head.starts_with(b"BZh") && head.get(3).is_some_and(|d| (b'1'..=b'9').contains(d)) {
        Some(Packing::Bzip2)
    } else if head.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        Some(Packing::Zstd)
    } else if head.len() >= BLOCK && parse_header(&head[..BLOCK]).is_some() {
        Some(Packing::Plain)
    } else {
        None
    }
}

/// 打开压缩包并扫一遍，清单只留下 `keep` 认可的名字。
pub fn open(path: &Path, keep: fn(&str) -> bool) -> Result<Opened, String> {
    let file = Archive::open(path)?;
    let mut head = [0u8; BLOCK];
    let got = Packed::new(file.clone(), 0, u64::MAX)
        .read(&mut head)
        .map_err(|e| explain(&e))?;
    let packing = packing_of(&head[..got]).ok_or_else(not_tar)?;
    let streams = Tar { packing };
    let items = {
        let mut stream = streams.open(0, &file)?;
        scan(&mut *stream, keep)?
    };
    Ok(Opened::new(file, items, Box::new(streams)))
}

fn not_tar() -> String {
    tr("不是有效的 TAR 文件，或文件不完整").into()
}

/// TAR 只有一条流：整个文件（解压之后）。
struct Tar {
    packing: Packing,
}

impl Streams for Tar {
    fn open(&self, _stream: usize, file: &Arc<Archive>) -> Result<Box<dyn Source>, String> {
        let packed = Packed::new(file.clone(), 0, u64::MAX);
        match self.packing {
            Packing::Plain => Ok(Box::new(packed)),
            Packing::Gzip => Ok(Box::new(Sequential(MultiGzDecoder::new(packed)))),
            #[cfg(feature = "sevenz")]
            Packing::Xz => Ok(Box::new(Sequential(xz::Reader::new(packed)))),
            #[cfg(not(feature = "sevenz"))]
            Packing::Xz => Err(tr("这个版本不支持 xz 压缩的 TAR").into()),
            Packing::Bzip2 => Err(tr("暂不支持 bzip2 压缩的 TAR，可以先解压成 .tar 再打开").into()),
            #[cfg(feature = "zstd")]
            Packing::Zstd => Ok(Box::new(Sequential(zstd::Frames::new(packed)))),
            #[cfg(not(feature = "zstd"))]
            Packing::Zstd => Err(tr("这个版本不支持 zstd 压缩的 TAR").into()),
        }
    }
}

/// 扫描为什么停下。
enum Stop {
    /// 遇到的不是 TAR 头（开头就不对：不是 TAR；中途：后面是垃圾）。
    Garbage,
    /// 读不下去了：下载不完整、压缩数据损坏。
    Io(io::Error),
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Stop::Io(error)
    }
}

/// 把整条流从头扫一遍，列出 `keep` 认可的普通文件。
fn scan(stream: &mut dyn Source, keep: fn(&str) -> bool) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    let mut seen = false;
    match walk(stream, keep, &mut items, &mut seen) {
        Ok(()) => Ok(items),
        Err(Stop::Garbage) if !seen => Err(not_tar()),
        Err(Stop::Garbage) => Ok(items),
        Err(Stop::Io(e)) if items.is_empty() => Err(explain(&e)),
        Err(Stop::Io(_)) => Ok(items),
    }
}

/// 一个条目带的附加信息（pax 扩展头里的路径与长度）。
#[derive(Default)]
struct Pax {
    path: Option<String>,
    size: Option<u64>,
}

fn walk(
    stream: &mut dyn Source,
    keep: fn(&str) -> bool,
    items: &mut Vec<Item>,
    seen: &mut bool,
) -> Result<(), Stop> {
    // 流里下一块的位置
    let mut pos = 0u64;
    let mut long_name: Option<Vec<u8>> = None;
    let mut pax = Pax::default();
    let mut block = [0u8; BLOCK];
    loop {
        if !read_block(stream, &mut block)? {
            return Ok(());
        }
        pos += BLOCK as u64;
        // 全零的块是结束标记（规范要两块，只见到一块就停也无妨）
        if block.iter().all(|&b| b == 0) {
            return Ok(());
        }
        let header = parse_header(&block).ok_or(Stop::Garbage)?;
        *seen = true;
        match header.kind {
            // GNU 长名字、pax 扩展头：内容是给下一个条目的
            b'L' | b'x' => {
                let data = take_meta(stream, header.size, &mut pos)?;
                if header.kind == b'L' {
                    long_name = Some(cstr(&data).to_vec());
                } else {
                    pax = parse_pax(&data);
                }
            }
            // GNU 长链接名、pax 全局头：用不上
            b'K' | b'g' => skip_data(stream, header.size, &mut pos)?,
            b'0' | 0 | b'7' => {
                let size = pax.size.unwrap_or(header.size);
                let raw = long_name.take().unwrap_or(header.name);
                let name = match pax.path.take() {
                    Some(path) => path,
                    None => names::decode(&raw, false),
                };
                pax = Pax::default();
                let name = names::normalize(&name);
                let listed = !name.ends_with('/') && keep(&name) && items.len() < MAX_ITEMS;
                if listed {
                    items.push(Item {
                        name,
                        stream: 0,
                        offset: pos,
                        size,
                        crc: None,
                    });
                }
                if let Err(stop) = skip_data(stream, size, &mut pos) {
                    // 数据不全的条目不算
                    if listed {
                        items.pop();
                    }
                    return Err(stop);
                }
            }
            // 硬链接、符号链接、设备、目录、命名管道：不带数据（有的老工具会在长度里写目标文件的大小）
            b'1'..=b'6' => {
                long_name = None;
                pax = Pax::default();
            }
            // 稀疏文件、卷标之类认不得的：带着数据，但不当作普通文件
            _ => {
                long_name = None;
                pax = Pax::default();
                skip_data(stream, header.size, &mut pos)?;
            }
        }
    }
}

/// 读一整块；流恰好在块的边界上结束返回 `false`，块读到一半就没了是不完整。
fn read_block(stream: &mut dyn Source, block: &mut [u8; BLOCK]) -> Result<bool, Stop> {
    let mut filled = 0;
    while filled < BLOCK {
        match stream.read(&mut block[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(Stop::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Stop::Io(e)),
        }
    }
    Ok(true)
}

/// 跳过 `size` 字节的数据和补到整块的零。数据本身不全是错；最后一块的补零缺了不算。
fn skip_data(stream: &mut dyn Source, size: u64, pos: &mut u64) -> Result<(), Stop> {
    let padded = size
        .checked_add(BLOCK as u64 - 1)
        .map(|n| n / BLOCK as u64 * BLOCK as u64)
        .ok_or(Stop::Garbage)?;
    let skipped = stream.skip(padded)?;
    *pos += skipped;
    if skipped < size {
        return Err(Stop::Io(io::ErrorKind::UnexpectedEof.into()));
    }
    Ok(())
}

/// 读出扩展头的内容，并跳过补零。
fn take_meta(stream: &mut dyn Source, size: u64, pos: &mut u64) -> Result<Vec<u8>, Stop> {
    if size > META_MAX {
        return Err(Stop::Garbage);
    }
    let mut data = vec![0u8; size as usize];
    stream.read_exact(&mut data)?;
    *pos += size;
    let pad = (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64;
    *pos += stream.skip(pad)?;
    Ok(data)
}

/// 一个头里我们要的几项。
struct Header {
    /// 路径的原始字节（POSIX 的前缀已经接上）。
    name: Vec<u8>,
    size: u64,
    kind: u8,
}

/// 解析并校验一个头；校验和对不上（不是头）、数字字段不合法都返回 `None`。
fn parse_header(block: &[u8]) -> Option<Header> {
    let block = block.get(..BLOCK)?;
    // 校验和：整个头的字节和，校验和字段本身按空格（0x20）算；个别老工具用有符号字节求和
    let stored = number(&block[148..156])?;
    let mut unsigned = 0u64;
    let mut signed = 0i64;
    for (i, &b) in block.iter().enumerate() {
        let b = if (148..156).contains(&i) { b' ' } else { b };
        unsigned += u64::from(b);
        signed += i64::from(b as i8);
    }
    if stored != unsigned && i64::try_from(stored).ok() != Some(signed) {
        return None;
    }
    let size = number(&block[124..136])?;
    let mut name = cstr(&block[..100]).to_vec();
    // POSIX 把长路径拆成“前缀 + 名字”；GNU 的格式（魔数后面是空格）这块地方另有用途，不能当前缀
    if &block[257..263] == b"ustar\0" {
        let prefix = cstr(&block[345..500]);
        if !prefix.is_empty() {
            let mut joined = prefix.to_vec();
            joined.push(b'/');
            joined.extend_from_slice(&name);
            name = joined;
        }
    }
    Some(Header {
        name,
        size,
        kind: block[156],
    })
}

/// 到第一个 NUL 为止的部分。
fn cstr(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

/// 数字字段：八进制文本；GNU 在放不下时改用二进制（首字节最高位置位，其余是大端整数）。
fn number(field: &[u8]) -> Option<u64> {
    let first = *field.first()?;
    if first & 0x80 != 0 {
        // 第二高位表示负数，长度与校验和都不会是负的
        if first & 0x40 != 0 {
            return None;
        }
        let mut value = u64::from(first & 0x7F);
        for &b in &field[1..] {
            value = value.checked_mul(256)?.checked_add(u64::from(b))?;
        }
        return Some(value);
    }
    let mut value = 0u64;
    let mut digits = false;
    let mut ended = false;
    for &b in field {
        match b {
            b'0'..=b'7' if !ended => {
                value = value.checked_mul(8)?.checked_add(u64::from(b - b'0'))?;
                digits = true;
            }
            // 前导空格跳过；数字之后的空格与 NUL 是结尾
            b' ' if !digits => {}
            b' ' | 0 => ended = true,
            _ => return None,
        }
    }
    Some(value)
}

/// pax 扩展头：一串 `长度 键=值\n`，长度是整条记录（含长度本身与换行）的字节数。
fn parse_pax(data: &[u8]) -> Pax {
    let mut pax = Pax::default();
    let mut rest = data;
    while !rest.is_empty() {
        let Some(space) = rest.iter().position(|&b| b == b' ') else {
            break;
        };
        let Some(len) = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|digits| digits.parse::<usize>().ok())
        else {
            break;
        };
        if len <= space + 1 || len > rest.len() {
            break;
        }
        let record = &rest[space + 1..len];
        rest = &rest[len..];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        let Some(eq) = record.iter().position(|&b| b == b'=') else {
            continue;
        };
        let value = &record[eq + 1..];
        match &record[..eq] {
            b"path" => pax.path = Some(String::from_utf8_lossy(value).into_owned()),
            b"size" => {
                pax.size = std::str::from_utf8(value)
                    .ok()
                    .and_then(|digits| digits.parse().ok());
            }
            _ => {}
        }
    }
    pax
}

#[cfg(test)]
mod tests;
