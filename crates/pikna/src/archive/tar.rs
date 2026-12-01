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
mod tests {
    #[cfg(feature = "zstd")]
    use super::super::testkit::zstd_frame;
    use super::super::testkit::{
        check_opened, gzip, padded, refresh_checksum, tar, tar_block, TempFile,
    };
    use super::*;
    use crate::i18n::{with_lang, Lang};

    // 真实工具现做的，内容是几张很小的 BMP（含中文名、深层目录、超过 100 字节的路径）：
    // GNU tar 1.35（`--format=gnu`、`--format=posix`、`--format=ustar`、`--format=v7`）、
    // bsdtar（Windows 自带的 tar.exe）、Python 的 tarfile；gzip 与 xz（`xz -9`，
    // 以及 `--block-size=1024 --check=crc32` 的多块）压缩过的几份；
    // zstd（libzstd 1.5.7）的三份：`-19` 的单帧（帧头里有内容长度）、pzstd 那样每 10 KiB 一帧并带校验和、
    // 以及 Python 的 tarfile 边压边写（帧头里没有内容长度）。
    const GNU_TAR: &[u8] = include_bytes!("testdata/tar-gnu.tar");
    const PAX_TAR: &[u8] = include_bytes!("testdata/tar-pax.tar");
    const USTAR_TAR: &[u8] = include_bytes!("testdata/tar-ustar.tar");
    const V7_TAR: &[u8] = include_bytes!("testdata/tar-v7.tar");
    const BSD_TAR: &[u8] = include_bytes!("testdata/tar-bsd.tar");
    const PYTHON_TAR: &[u8] = include_bytes!("testdata/tar-python.tar");
    const GNU_TGZ: &[u8] = include_bytes!("testdata/tar-gnu.tar.gz");
    const PAX_TGZ: &[u8] = include_bytes!("testdata/tar-pax.tar.gz");
    const GNU_TXZ: &[u8] = include_bytes!("testdata/tar-gnu.tar.xz");
    #[cfg(feature = "sevenz")]
    const PAX_TXZ_BLOCKS: &[u8] = include_bytes!("testdata/tar-pax-blocks.tar.xz");
    const GNU_TZST: &[u8] = include_bytes!("testdata/tar-gnu.tar.zst");
    #[cfg(feature = "zstd")]
    const PAX_TZST_FRAMES: &[u8] = include_bytes!("testdata/tar-pax-frames.tar.zst");
    #[cfg(feature = "zstd")]
    const PYTHON_TZST: &[u8] = include_bytes!("testdata/tar-python.tar.zst");

    fn any(_: &str) -> bool {
        true
    }

    fn open_all(file: &TempFile) -> Result<Opened, String> {
        open(file.path(), any)
    }

    fn names_of(opened: &Opened) -> Vec<String> {
        let mut names: Vec<String> = opened.names().map(str::to_owned).collect();
        names.sort();
        names
    }

    #[test]
    fn numbers_are_octal_text_or_gnu_binary() {
        assert_eq!(number(b"0000644\0"), Some(0o644));
        assert_eq!(number(b"00000000017\0"), Some(15));
        assert_eq!(number(b"   17 \0\0\0"), Some(15));
        assert_eq!(number(b"\0\0\0\0\0\0\0\0"), Some(0));
        assert_eq!(number(b"        "), Some(0));
        assert_eq!(number(b"12 x"), None);
        assert_eq!(number(b"0000089\0"), None);
        // GNU 二进制：0x80 开头，后面是大端整数（这里是 12 字节的长度字段）
        let mut big = [0u8; 12];
        big[0] = 0x80;
        big[4..12].copy_from_slice(&0x0000_0002_0000_0000u64.to_be_bytes());
        assert_eq!(number(&big), Some(0x2_0000_0000));
        // 负数与放不进 u64 的都拒绝
        big[0] = 0xFF;
        assert_eq!(number(&big), None);
        let mut huge = [0xFFu8; 12];
        huge[0] = 0x80;
        assert_eq!(number(&huge), None);
        assert_eq!(number(b""), None);
    }

    #[test]
    fn headers_need_a_matching_checksum() {
        let good = tar_block("a.png", 5, b'0');
        assert_eq!(parse_header(&good).unwrap().size, 5);
        let mut bad = good.clone();
        bad[0] ^= 1;
        assert!(parse_header(&bad).is_none());
        // 全零不是头（它是结束标记，由调用方先判断）
        assert!(parse_header(&[0u8; BLOCK]).is_none());
        assert!(parse_header(&good[..100]).is_none());
    }

    #[test]
    fn old_tools_that_summed_signed_bytes_are_accepted() {
        // 名字里有高位字节时，有符号求和与无符号求和不同
        let mut block = tar_block("x.png", 0, b'0');
        block[0] = 0xE9;
        let signed: i64 = block
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    i64::from(b as i8)
                }
            })
            .sum();
        block[148..155].copy_from_slice(format!("{signed:06o}\0").as_bytes());
        block[155] = b' ';
        assert!(parse_header(&block).is_some());
    }

    #[test]
    fn the_compression_comes_from_the_first_bytes() {
        assert_eq!(packing_of(&[0x1F, 0x8B, 8, 0]), Some(Packing::Gzip));
        assert_eq!(
            packing_of(&[0xFD, b'7', b'z', b'X', b'Z', 0, 0, 4]),
            Some(Packing::Xz)
        );
        assert_eq!(packing_of(b"BZh91AY&SY"), Some(Packing::Bzip2));
        assert_eq!(
            packing_of(&[0x28, 0xB5, 0x2F, 0xFD, 0]),
            Some(Packing::Zstd)
        );
        let header = tar_block("a.png", 0, b'0');
        assert_eq!(packing_of(&header), Some(Packing::Plain));
        assert_eq!(packing_of(&header[..511]), None);
        assert_eq!(packing_of(b"BZx"), None);
        assert_eq!(packing_of(b""), None);
        assert_eq!(packing_of(&[b'a'; 600]), None);
    }

    #[test]
    fn plain_archives_list_and_read_regular_files_only() {
        let bytes = tar(&[
            ("ch2/p10.png", b'0', b"ten"),
            ("ch2/", b'5', b""),
            ("ch2/p2.png", b'0', b"two!"),
            ("link.png", b'2', b""),
            ("notes.txt", b'0', b"text"),
            ("p1.jpg", b'0', &[7u8; 700]),
        ]);
        let file = TempFile::new("plain.tar", &bytes);
        let opened = open(file.path(), super::super::is_image_entry).unwrap();
        assert_eq!(names_of(&opened), ["ch2/p10.png", "ch2/p2.png", "p1.jpg"]);
        assert_eq!(opened.read("ch2/p2.png").unwrap(), b"two!");
        assert_eq!(opened.read("p1.jpg").unwrap(), [7u8; 700]);
        assert_eq!(opened.read("ch2/p10.png").unwrap(), b"ten");
        assert_eq!(opened.size_of("p1.jpg"), Some(700));
        assert!(opened.read("link.png").unwrap_err().contains("找不到"));

        // 各种文件类型都认：链接、目录、设备不列出来
        let all = open_all(&file).unwrap();
        assert_eq!(
            names_of(&all),
            ["ch2/p10.png", "ch2/p2.png", "notes.txt", "p1.jpg"]
        );
    }

    #[test]
    fn leading_dot_slash_and_slash_are_dropped_from_names() {
        let bytes = tar(&[
            ("./a.png", b'0', b"1"),
            ("././dir/b.png", b'0', b"2"),
            ("/abs/c.png", b'0', b"3"),
            ("..hidden/d.png", b'0', b"4"),
        ]);
        let file = TempFile::new("dots.tar", &bytes);
        assert_eq!(
            names_of(&open_all(&file).unwrap()),
            ["..hidden/d.png", "a.png", "abs/c.png", "dir/b.png"]
        );
    }

    #[test]
    fn ustar_prefix_is_joined_but_gnu_padding_is_not() {
        let mut block = tar_block("file.png", 3, b'0');
        block[345..345 + 7].copy_from_slice(b"deep/in");
        refresh_checksum(&mut block);
        let mut bytes = block;
        bytes.extend(padded(b"abc"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("prefix.tar", &bytes);
        assert_eq!(names_of(&open_all(&file).unwrap()), ["deep/in/file.png"]);

        // GNU 格式：魔数是 "ustar  "，同一块地方放的是时间戳之类，不是前缀
        let mut block = tar_block("file.png", 3, b'0');
        block[257..265].copy_from_slice(b"ustar  \0");
        block[345..345 + 7].copy_from_slice(b"garbage");
        refresh_checksum(&mut block);
        let mut bytes = block;
        bytes.extend(padded(b"abc"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("gnu-prefix.tar", &bytes);
        assert_eq!(names_of(&open_all(&file).unwrap()), ["file.png"]);
    }

    #[test]
    fn gnu_long_names_apply_to_the_next_entry_only() {
        let long = format!("{}/p1.png", "d".repeat(150));
        let mut bytes = Vec::new();
        let mut name_data = long.clone().into_bytes();
        name_data.push(0);
        bytes.extend(tar_block("././@LongLink", name_data.len(), b'L'));
        bytes.extend(padded(&name_data));
        bytes.extend(tar_block("truncated-name", 3, b'0'));
        bytes.extend(padded(b"one"));
        bytes.extend(tar_block("short.png", 3, b'0'));
        bytes.extend(padded(b"two"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("longname.tar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), [long.as_str(), "short.png"]);
        assert_eq!(opened.read(&long).unwrap(), b"one");
        assert_eq!(opened.read("short.png").unwrap(), b"two");
    }

    #[test]
    fn pax_headers_override_the_path_and_size() {
        fn record(key: &str, value: &str) -> Vec<u8> {
            // 长度包含它自己的位数：先猜位数再校正
            let body = format!(" {key}={value}\n");
            let mut digits = 1;
            loop {
                let total = body.len() + digits;
                if total.to_string().len() == digits {
                    return format!("{total}{body}").into_bytes();
                }
                digits += 1;
            }
        }
        let mut pax = record("path", "图集/第 1 页.png");
        pax.extend(record("size", "5"));
        pax.extend(record("mtime", "1700000000.5"));
        let mut bytes = Vec::new();
        bytes.extend(tar_block("PaxHeader/x", pax.len(), b'x'));
        bytes.extend(padded(&pax));
        // 头里写的长度是 0：以扩展头里的 5 为准
        bytes.extend(tar_block("fallback.png", 0, b'0'));
        bytes.extend(padded(b"12345"));
        bytes.extend(tar_block("next.png", 2, b'0'));
        bytes.extend(padded(b"ok"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("pax.tar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["next.png", "图集/第 1 页.png"]);
        assert_eq!(opened.read("图集/第 1 页.png").unwrap(), b"12345");
        // 扩展头只管紧跟着的那个条目
        assert_eq!(opened.read("next.png").unwrap(), b"ok");
    }

    #[test]
    fn pax_records_stop_at_the_first_malformed_one() {
        let pax = parse_pax(b"16 path=a/b.png\n5 x\nxx");
        assert_eq!(pax.path.as_deref(), Some("a/b.png"));
        let pax = parse_pax(b"999 path=never\n");
        assert!(pax.path.is_none());
        let pax = parse_pax(b"12 size=abc\n");
        assert!(pax.size.is_none());
        let pax = parse_pax(b"");
        assert!(pax.path.is_none() && pax.size.is_none());
        assert!(parse_pax(b"0 path=x\n").path.is_none());
    }

    #[test]
    fn global_pax_headers_and_gnu_long_links_are_skipped() {
        let mut bytes = Vec::new();
        bytes.extend(tar_block("pax_global_header", 17, b'g'));
        bytes.extend(padded(b"17 comment=hello\n"));
        bytes.extend(tar_block("././@LongLink", 6, b'K'));
        bytes.extend(padded(b"target"));
        bytes.extend(tar_block("a.png", 1, b'0'));
        bytes.extend(padded(b"A"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("meta.tar", &bytes);
        assert_eq!(names_of(&open_all(&file).unwrap()), ["a.png"]);
    }

    #[test]
    fn links_carry_no_data_even_when_an_old_tool_wrote_a_length() {
        // 硬链接的头里写着目标文件的大小，但后面没有数据
        let mut bytes = Vec::new();
        bytes.extend(tar_block("orig.png", 3, b'0'));
        bytes.extend(padded(b"abc"));
        bytes.extend(tar_block("hard.png", 3, b'1'));
        bytes.extend(tar_block("after.png", 2, b'0'));
        bytes.extend(padded(b"ok"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("hardlink.tar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["after.png", "orig.png"]);
        assert_eq!(opened.read("after.png").unwrap(), b"ok");
    }

    #[test]
    fn unknown_entry_types_are_skipped_with_their_data() {
        let mut bytes = Vec::new();
        bytes.extend(tar_block("sparse.png", 1000, b'S'));
        bytes.extend(padded(&[9u8; 1000]));
        bytes.extend(tar_block("odd.png", 4, b'Z'));
        bytes.extend(padded(b"data"));
        bytes.extend(tar_block("real.png", 2, b'0'));
        bytes.extend(padded(b"ok"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("unknown.tar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["real.png"]);
        assert_eq!(opened.read("real.png").unwrap(), b"ok");
    }

    #[test]
    fn contiguous_files_count_as_regular_ones() {
        let bytes = tar(&[("c.png", b'7', b"contiguous"), ("n.png", 0, b"nul-typed")]);
        let file = TempFile::new("contig.tar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["c.png", "n.png"]);
        assert_eq!(opened.read("n.png").unwrap(), b"nul-typed");
    }

    #[test]
    fn a_gnu_binary_length_is_understood() {
        let mut block = tar_block("big.png", 0, b'0');
        block[124..136].fill(0);
        block[124] = 0x80;
        block[128..136].copy_from_slice(&3u64.to_be_bytes());
        refresh_checksum(&mut block);
        let mut bytes = block;
        bytes.extend(padded(b"xyz"));
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("binary-size.tar", &bytes);
        let opened = open_all(&file).unwrap();
        assert_eq!(opened.read("big.png").unwrap(), b"xyz");
    }

    #[test]
    fn a_missing_end_marker_and_missing_final_padding_are_tolerated() {
        // 没有结束标记
        let mut bytes = tar(&[("a.png", b'0', b"AAAA")]);
        bytes.truncate(bytes.len() - 1024);
        let file = TempFile::new("no-end.tar", &bytes);
        assert_eq!(open_all(&file).unwrap().read("a.png").unwrap(), b"AAAA");
        // 最后一个条目的补零也没有：数据是完整的
        bytes.truncate(512 + 4);
        let file = TempFile::new("no-pad.tar", &bytes);
        assert_eq!(open_all(&file).unwrap().read("a.png").unwrap(), b"AAAA");
    }

    #[test]
    fn an_archive_cut_through_an_entry_lists_the_complete_ones() {
        let bytes = tar(&[
            ("a.png", b'0', &[1u8; 600]),
            ("b.png", b'0', &[2u8; 600]),
            ("c.png", b'0', &[3u8; 600]),
        ]);
        // 头(512) + 600 字节补到 1024 = 1536 一个条目；砍在第三个条目的数据中间
        let cut = &bytes[..1536 * 2 + 512 + 300];
        let file = TempFile::new("cut.tar", cut);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "b.png"]);
        assert_eq!(opened.read("b.png").unwrap(), [2u8; 600]);

        // 砍在头的中间
        let cut = &bytes[..1536 + 200];
        let file = TempFile::new("cut-header.tar", cut);
        assert_eq!(names_of(&open_all(&file).unwrap()), ["a.png"]);

        // 第一个条目就不全：没有什么可列的，报不完整
        let file = TempFile::new("cut-first.tar", &bytes[..512 + 100]);
        assert!(open_all(&file).unwrap_err().contains("不完整"));
    }

    #[test]
    fn garbage_after_valid_entries_ends_the_listing_quietly() {
        let mut bytes = tar(&[("a.png", b'0', b"AAAA")]);
        bytes.truncate(1024);
        bytes.extend([0x55u8; 512]);
        let file = TempFile::new("trailing-garbage.tar", &bytes);
        assert_eq!(names_of(&open_all(&file).unwrap()), ["a.png"]);
    }

    #[test]
    fn files_that_are_not_tar_say_so() {
        let text = TempFile::new("not-a.tar", &[b'x'; 2000]);
        assert!(open_all(&text).unwrap_err().contains("不是有效的 TAR"));
        let empty = TempFile::new("empty.tar", b"");
        assert!(open_all(&empty).unwrap_err().contains("不是有效的 TAR"));
        let tiny = TempFile::new("tiny.tar", b"x");
        assert!(open_all(&tiny).unwrap_err().contains("不是有效的 TAR"));
        let missing = std::env::temp_dir().join("pikna-no-such-archive.tar");
        assert!(open(&missing, any).unwrap_err().contains("无法打开"));
    }

    #[test]
    fn absurd_lengths_are_never_allocated_or_listed() {
        // 声称有 1 GiB 的 GNU 长名字：当作垃圾，不会去读
        let mut bytes = tar_block("././@LongLink", 1 << 30, b'L');
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("huge-meta.tar", &bytes);
        assert!(names_of(&open_all(&file).unwrap()).is_empty());

        // 长度大到补整块时溢出
        let mut block = tar_block("x.png", 0, b'0');
        block[124..136].fill(0);
        block[124] = 0x80;
        block[128..136].copy_from_slice(&u64::MAX.to_be_bytes());
        refresh_checksum(&mut block);
        let file = TempFile::new("huge-size.tar", &block);
        assert!(names_of(&open_all(&file).unwrap()).is_empty());

        // 声称 2 GiB 而数据只有一点点：数据不全，不列，也就没有可看的了
        let mut block = tar_block("big.png", 0, b'0');
        block[124..136].fill(0);
        block[124] = 0x80;
        block[128..136].copy_from_slice(&(2u64 << 30).to_be_bytes());
        refresh_checksum(&mut block);
        let mut bytes = block;
        bytes.extend([0u8; 1024]);
        let file = TempFile::new("big-entry.tar", &bytes);
        assert!(open_all(&file).unwrap_err().contains("不完整"));
    }

    #[test]
    fn many_tiny_entries_keep_their_order_and_offsets() {
        let items: Vec<(String, Vec<u8>)> = (0..300)
            .map(|i| (format!("img/{i:04}.png"), vec![(i % 251) as u8; i % 40 + 1]))
            .collect();
        let refs: Vec<(&str, u8, &[u8])> = items
            .iter()
            .map(|(n, d)| (n.as_str(), b'0', d.as_slice()))
            .collect();
        let file = TempFile::new("many.tar", &tar(&refs));
        let opened = open_all(&file).unwrap();
        for (name, data) in items.iter().rev().step_by(7) {
            assert_eq!(&opened.read(name).unwrap(), data, "{name}");
        }
        for (name, data) in items.iter().step_by(11) {
            assert_eq!(&opened.read(name).unwrap(), data, "{name}");
        }
    }

    #[test]
    fn bzip2_compressed_streams_say_they_are_unsupported() {
        let file = TempFile::new("a.tar.bz2", b"BZh91AY&SY");
        let error = open_all(&file).unwrap_err();
        assert!(
            error.contains("bzip2") && error.contains("暂不支持"),
            "{error}"
        );
        let error = with_lang(Lang::En, || open_all(&file).unwrap_err());
        assert_eq!(
            error,
            "bzip2-compressed TAR files aren’t supported yet; decompress to a .tar file first and open that"
        );
    }

    #[test]
    fn gzip_archives_list_read_in_any_order_and_survive_release() {
        let bytes = tar(&[
            ("a.png", b'0', &[1u8; 5000]),
            ("b.png", b'0', &[2u8; 5000]),
            ("dir/c.png", b'0', b"cc"),
        ]);
        let file = TempFile::new("a.tar.gz", &gzip(&bytes));
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "b.png", "dir/c.png"]);
        for name in ["a.png", "dir/c.png", "b.png", "a.png", "b.png"] {
            let want: &[u8] = match name {
                "a.png" => &[1u8; 5000],
                "b.png" => &[2u8; 5000],
                _ => b"cc",
            };
            assert_eq!(opened.read(name).unwrap(), want, "{name}");
            opened.release();
        }
    }

    #[test]
    fn concatenated_gzip_members_read_as_one_stream() {
        let bytes = tar(&[("a.png", b'0', b"AAAA"), ("b.png", b'0', b"BBBB")]);
        let (first, second) = bytes.split_at(1024);
        let mut joined = gzip(first);
        joined.extend(gzip(second));
        let file = TempFile::new("multi.tar.gz", &joined);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "b.png"]);
        assert_eq!(opened.read("b.png").unwrap(), b"BBBB");
    }

    #[test]
    fn a_truncated_gzip_lists_what_arrived_and_a_hopeless_one_errors() {
        let mut entries = Vec::new();
        for i in 0..40 {
            // 不可压缩的内容，截断时压缩流里才有足够多的完整条目
            let data: Vec<u8> = (0..2000u32)
                .map(|k| (k.wrapping_mul(2_654_435_761).wrapping_add(i * 7919) >> 13) as u8)
                .collect();
            entries.push((format!("p{i:02}.png"), data));
        }
        let refs: Vec<(&str, u8, &[u8])> = entries
            .iter()
            .map(|(n, d)| (n.as_str(), b'0', d.as_slice()))
            .collect();
        let packed = gzip(&tar(&refs));
        let file = TempFile::new("cut.tar.gz", &packed[..packed.len() / 2]);
        let opened = open_all(&file).unwrap();
        let listed = names_of(&opened);
        assert!(!listed.is_empty() && listed.len() < 40, "{}", listed.len());
        assert_eq!(opened.read(&listed[0]).unwrap(), entries[0].1);

        // 开头就坏了
        let file = TempFile::new("hopeless.tar.gz", &packed[..12]);
        assert!(open_all(&file).is_err());
        let mut broken = packed.clone();
        for b in &mut broken[20..60] {
            *b ^= 0xFF;
        }
        let file = TempFile::new("broken.tar.gz", &broken);
        assert!(open_all(&file).is_err());
    }

    #[test]
    fn gzip_that_is_not_a_tar_says_so() {
        let file = TempFile::new("text.tar.gz", &gzip(&[b'x'; 5000]));
        assert!(open_all(&file).unwrap_err().contains("不是有效的 TAR"));
    }

    /// 打开样本，核对清单与每张图的内容。
    fn check_fixture(label: &str, bytes: &[u8], with_long: bool) {
        let file = TempFile::new(label, bytes);
        let opened = open(file.path(), super::super::is_image_entry)
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        check_opened(label, &opened, with_long);
    }

    #[test]
    fn real_tools_produce_archives_that_decode_to_real_images() {
        for (label, bytes, with_long) in [
            ("gnu.tar", GNU_TAR, true),
            ("pax.tar", PAX_TAR, true),
            ("ustar.tar", USTAR_TAR, true),
            ("v7.tar", V7_TAR, false),
            ("bsdtar.tar", BSD_TAR, true),
            ("python.tar", PYTHON_TAR, true),
            ("gnu.tar.gz", GNU_TGZ, true),
            ("pax.tar.gz", PAX_TGZ, true),
        ] {
            check_fixture(label, bytes, with_long);
        }
    }

    #[cfg(feature = "sevenz")]
    #[test]
    fn real_xz_compressed_archives_decode_too() {
        // 默认设置的单块，和 1 KiB 一块、每块 CRC32 的多块
        check_fixture("gnu.tar.xz", GNU_TXZ, true);
        check_fixture("pax-blocks.tar.xz", PAX_TXZ_BLOCKS, true);
    }

    #[cfg(not(feature = "sevenz"))]
    #[test]
    fn xz_compressed_archives_need_the_sevenz_feature() {
        let file = TempFile::new("gnu.tar.xz", GNU_TXZ);
        assert!(open_all(&file).unwrap_err().contains("不支持 xz"));
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn real_zstd_compressed_archives_decode_too() {
        check_fixture("gnu.tar.zst", GNU_TZST, true);
        check_fixture("pax-frames.tar.zst", PAX_TZST_FRAMES, true);
        check_fixture("python.tar.zst", PYTHON_TZST, true);
    }

    #[cfg(not(feature = "zstd"))]
    #[test]
    fn zstd_compressed_archives_need_the_zstd_feature() {
        let file = TempFile::new("gnu.tar.zst", GNU_TZST);
        assert!(open_all(&file).unwrap_err().contains("不支持 zstd"));
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn zstd_archives_list_read_in_any_order_and_survive_release() {
        let bytes = tar(&[
            ("a.png", b'0', &[1u8; 5000]),
            ("b.png", b'0', &[2u8; 5000]),
            ("dir/c.png", b'0', b"cc"),
        ]);
        let file = TempFile::new("a.tar.zst", &zstd_frame(&bytes));
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "b.png", "dir/c.png"]);
        for name in ["a.png", "dir/c.png", "b.png", "a.png", "b.png"] {
            let want: &[u8] = match name {
                "a.png" => &[1u8; 5000],
                "b.png" => &[2u8; 5000],
                _ => b"cc",
            };
            assert_eq!(opened.read(name).unwrap(), want, "{name}");
            opened.release();
        }
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn zstd_frames_one_after_another_read_as_one_stream() {
        let bytes = tar(&[("a.png", b'0', b"AAAA"), ("b.png", b'0', b"BBBB")]);
        let (first, second) = bytes.split_at(1024);
        let mut joined = zstd_frame(first);
        joined.extend(zstd_frame(second));
        // 末尾带一个跳过帧（存各帧位置的索引之类）也不碍事
        joined.extend([0x50, 0x2A, 0x4D, 0x18, 3, 0, 0, 0, 1, 2, 3]);
        let file = TempFile::new("multi.tar.zst", &joined);
        let opened = open_all(&file).unwrap();
        assert_eq!(names_of(&opened), ["a.png", "b.png"]);
        assert_eq!(opened.read("b.png").unwrap(), b"BBBB");
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn a_truncated_zstd_lists_what_arrived_and_a_hopeless_one_errors() {
        let mut entries = Vec::new();
        for i in 0..40 {
            // 不可压缩的内容，而且总量要有好几个块（zstd 一块最多 128 KiB，整块到齐才解得出来）
            let data: Vec<u8> = (0..20_000u32)
                .map(|k| (k.wrapping_mul(2_654_435_761).wrapping_add(i * 7919) >> 13) as u8)
                .collect();
            entries.push((format!("p{i:02}.png"), data));
        }
        let refs: Vec<(&str, u8, &[u8])> = entries
            .iter()
            .map(|(n, d)| (n.as_str(), b'0', d.as_slice()))
            .collect();
        let packed = zstd_frame(&tar(&refs));
        let file = TempFile::new("cut.tar.zst", &packed[..packed.len() / 2]);
        let opened = open_all(&file).unwrap();
        let listed = names_of(&opened);
        assert!(!listed.is_empty() && listed.len() < 40, "{}", listed.len());
        assert_eq!(opened.read(&listed[0]).unwrap(), entries[0].1);

        // 开头就断了：是下载不完整，不是数据坏了
        let file = TempFile::new("hopeless.tar.zst", &packed[..12]);
        let error = open_all(&file).unwrap_err();
        assert!(error.contains("不完整"), "{error}");
        // 数据坏了：压缩流中间改了一段，不报错也行（改到了没压缩的字节上，那是 TAR 头坏了），但不能 panic
        let mut broken = packed.clone();
        for b in &mut broken[20..60] {
            *b ^= 0xFF;
        }
        let file = TempFile::new("broken.tar.zst", &broken);
        assert!(open_all(&file).is_err());
        // 帧头就不对：说是数据损坏
        let mut header = vec![0x28, 0xB5, 0x2F, 0xFD];
        header.extend([0xFF; 24]);
        let file = TempFile::new("bad-header.tar.zst", &header);
        let error = open_all(&file).unwrap_err();
        assert!(error.contains("已损坏"), "{error}");
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn zstd_that_is_not_a_tar_says_so() {
        let file = TempFile::new("text.tar.zst", &zstd_frame(&[b'x'; 5000]));
        assert!(open_all(&file).unwrap_err().contains("不是有效的 TAR"));
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn a_zstd_window_beyond_the_limit_is_refused_with_a_reason() {
        // 帧头：魔数；描述符 0x00（窗口描述符在，没有字典、没有内容长度）；窗口描述符 0xF8（约 2 GiB）
        let file = TempFile::new(
            "greedy.tar.zst",
            &[0x28, 0xB5, 0x2F, 0xFD, 0x00, 0xF8, 0x01, 0x00, 0x00],
        );
        let error = open_all(&file).unwrap_err();
        assert!(
            error.contains("窗口") && error.contains("不支持"),
            "{error}"
        );
    }
}
