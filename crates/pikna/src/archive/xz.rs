//! `.xz` 容器：把一串只用 LZMA2 的块接成一条流，给 `.tar.xz` 用。
//!
//! 认 `xz` 命令打出来的样子（含多线程分块、各种校验码）；块头里有别的过滤器（BCJ、Delta）的不认——
//! 那是给可执行文件用的，打包图片不会用。解码交给 `lzma-rust2` 的 LZMA2。
//! 块头的 CRC32 会校验；每块数据后面的校验码（CRC32 / CRC64 / SHA-256）只跳过不验：
//! TAR 头自带校验和，图像解码器也会挑出坏数据。

use std::io::{self, Read};

use lzma_rust2::Lzma2Reader;

use super::seq::{crc32, Packed, Source};
use crate::i18n::tr;

/// 流头：魔数 6 字节、流标志 2 字节、标志的 CRC32 4 字节。
const MAGIC: [u8; 6] = [0xFD, b'7', b'z', b'X', b'Z', 0x00];
/// 块里唯一认的过滤器：LZMA2。
const FILTER_LZMA2: u64 = 0x21;

pub struct Reader {
    state: State,
}

enum State {
    /// 流头还没读。
    Start(Packed),
    /// 下一个要读的是块头（或者表示块都读完了的索引记录）；`usize` 是每块之后校验码的长度。
    Header(Packed, usize),
    /// 正在解一个块。
    Block {
        // 解码器自带 4 KB 的状态，装箱以免拖大整个枚举
        lzma: Box<Lzma2Reader<Packed>>,
        check: usize,
        header_len: u64,
        data_start: u64,
    },
    Done,
    /// 出过错：不许再当作正常读下去。
    Failed,
}

impl Reader {
    pub fn new(input: Packed) -> Self {
        Self {
            state: State::Start(input),
        }
    }
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            match std::mem::replace(&mut self.state, State::Failed) {
                State::Start(mut input) => {
                    let check = stream_header(&mut input)?;
                    self.state = State::Header(input, check);
                }
                State::Header(mut input, check) => match block_header(&mut input)? {
                    // 索引记录开始了：后面没有数据块了
                    None => self.state = State::Done,
                    Some(block) => {
                        let data_start = input.position();
                        self.state = State::Block {
                            lzma: Box::new(Lzma2Reader::new(input, block.dict_size, None)),
                            check,
                            header_len: block.len,
                            data_start,
                        };
                    }
                },
                State::Block {
                    mut lzma,
                    check,
                    header_len,
                    data_start,
                } => {
                    let got = lzma.read(buf)?;
                    if got > 0 {
                        self.state = State::Block {
                            lzma,
                            check,
                            header_len,
                            data_start,
                        };
                        return Ok(got);
                    }
                    // 这一块完了：块头加数据要补到 4 的整数倍，再跟着校验码
                    let mut input = lzma.into_inner();
                    let data_len = input.position() - data_start;
                    let padding = (4 - (header_len + data_len) % 4) % 4;
                    let skip = padding + check as u64;
                    if input.skip(skip)? < skip {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    self.state = State::Header(input, check);
                }
                State::Done => {
                    self.state = State::Done;
                    return Ok(0);
                }
                State::Failed => {
                    return Err(invalid(tr("xz 数据在前面已经出错")));
                }
            }
        }
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// 读流头，返回每块之后校验码的长度。
fn stream_header(input: &mut Packed) -> io::Result<usize> {
    let mut head = [0u8; 12];
    input.read_exact(&mut head)?;
    if head[..6] != MAGIC {
        return Err(invalid(tr("不是 xz 数据")));
    }
    if crc32(&head[6..8]) != u32::from_le_bytes([head[8], head[9], head[10], head[11]]) {
        return Err(invalid(tr("xz 流头校验失败")));
    }
    // 流标志：第一字节保留为 0，第二字节的低 4 位是校验类型
    if head[6] != 0 {
        return Err(invalid(tr("xz 流标志不对")));
    }
    let kind = usize::from(head[7] & 0x0F);
    Ok(if kind == 0 { 0 } else { 4 << ((kind - 1) / 3) })
}

struct Block {
    /// 块头的字节数。
    len: u64,
    dict_size: u32,
}

/// 读块头；第一个字节是 0 说明块已经读完（那是索引记录的标志）。
fn block_header(input: &mut Packed) -> io::Result<Option<Block>> {
    let mut first = [0u8; 1];
    input.read_exact(&mut first)?;
    if first[0] == 0 {
        return Ok(None);
    }
    let len = (usize::from(first[0]) + 1) * 4;
    let mut head = vec![0u8; len];
    head[0] = first[0];
    input.read_exact(&mut head[1..])?;
    let (body, crc) = head.split_at(len - 4);
    if crc32(body) != u32::from_le_bytes([crc[0], crc[1], crc[2], crc[3]]) {
        return Err(invalid(tr("xz 块头校验失败")));
    }

    let flags = body[1];
    // 低 2 位：过滤器个数减 1；第 2~5 位保留；第 6、7 位：后面带不带压缩后/压缩前的大小
    if flags & 0x3C != 0 {
        return Err(invalid(tr("xz 块标志不对")));
    }
    let mut at = 2;
    for present in [flags & 0x40 != 0, flags & 0x80 != 0] {
        if present {
            varint(body, &mut at)?;
        }
    }
    let filters = usize::from(flags & 0x03) + 1;
    if filters != 1 {
        return Err(unsupported());
    }
    let id = varint(body, &mut at)?;
    let props = usize::try_from(varint(body, &mut at)?).map_err(|_| invalid(tr("xz 块头不对")))?;
    if id != FILTER_LZMA2 {
        return Err(unsupported());
    }
    if props != 1 {
        return Err(invalid(tr("xz 块头不对")));
    }
    let dict = *body.get(at).ok_or_else(|| invalid(tr("xz 块头不对")))?;
    Ok(Some(Block {
        len: len as u64,
        dict_size: lzma2_dict_size(dict)?,
    }))
}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        tr("这个 xz 压缩包用了暂不支持的过滤器"),
    )
}

/// LZMA2 字典大小的 1 字节写法：`(2 | 低位) << (值 / 2 + 11)`，40 表示 4 GiB 减 1（7z 里也是这么写的）。
pub fn lzma2_dict_size(byte: u8) -> io::Result<u32> {
    match byte {
        0..=39 => Ok((2 | u32::from(byte & 1)) << (byte / 2 + 11)),
        40 => Ok(u32::MAX),
        _ => Err(invalid(tr("xz 字典大小不对"))),
    }
}

/// xz 的变长整数：每字节低 7 位，最高位表示后面还有；最多 9 字节。
fn varint(data: &[u8], at: &mut usize) -> io::Result<u64> {
    let mut value = 0u64;
    for shift in 0..9 {
        let byte = *data.get(*at).ok_or_else(|| invalid(tr("xz 块头不对")))?;
        *at += 1;
        value |= u64::from(byte & 0x7F) << (7 * shift);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(invalid(tr("xz 块头不对")))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::seq::Archive;
    use super::super::testkit::TempFile;
    use super::*;
    use crate::i18n::{with_lang, Lang};

    // `xz` 命令（WSL 里的 Ubuntu）做的，内容见 `sample()`：
    // 单块（默认设置，CRC64）、四块（`--block-size=3000`，CRC32）、不带校验码、SHA-256。
    const SINGLE: &[u8] = include_bytes!("testdata/sample.xz");
    const MULTI: &[u8] = include_bytes!("testdata/sample-blocks.xz");
    const NO_CHECK: &[u8] = include_bytes!("testdata/sample-nocheck.xz");
    const SHA256: &[u8] = include_bytes!("testdata/sample-sha256.xz");

    /// 与生成这些样本时用的内容一致：一小段带点随机的文本，重复得到约 10 KB。
    fn sample() -> Vec<u8> {
        let mut x = 12345u32;
        let seed: Vec<u8> = (0..1500)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345) & 0x7FFF_FFFF;
                b'a' + ((x >> 16) % 26) as u8
            })
            .collect();
        let mut out = Vec::new();
        while out.len() < 10_000 {
            out.extend_from_slice(&seed);
            out.extend_from_slice(b"\n--\n");
        }
        out.truncate(10_000);
        out
    }

    fn decode(bytes: &[u8]) -> io::Result<Vec<u8>> {
        let file = TempFile::new("sample.xz", bytes);
        let archive = Archive::open(file.path()).unwrap();
        let mut out = Vec::new();
        Reader::new(Packed::new(Arc::clone(&archive), 0, u64::MAX)).read_to_end(&mut out)?;
        Ok(out)
    }

    #[test]
    fn single_and_multi_block_streams_decode_to_the_original() {
        let want = sample();
        for (label, bytes) in [
            ("单块", SINGLE),
            ("多块", MULTI),
            ("无校验码", NO_CHECK),
            ("SHA-256", SHA256),
        ] {
            assert_eq!(decode(bytes).unwrap(), want, "{label}");
        }
    }

    #[test]
    fn the_reasons_are_given_in_english_when_asked_to() {
        with_lang(Lang::En, || {
            assert_eq!(decode(&[0x42; 64]).unwrap_err().to_string(), "not xz data");
            // 流头的校验码对不上
            let mut head = SINGLE.to_vec();
            head[8] ^= 0xFF;
            assert_eq!(
                decode(&head).unwrap_err().to_string(),
                "the xz stream header checksum failed"
            );
            assert_eq!(
                unsupported().to_string(),
                "This xz archive uses a filter that isn’t supported yet"
            );
        });
    }

    #[test]
    fn dictionary_sizes_follow_the_one_byte_encoding() {
        assert_eq!(lzma2_dict_size(0).unwrap(), 4096);
        assert_eq!(lzma2_dict_size(1).unwrap(), 6144);
        assert_eq!(lzma2_dict_size(18).unwrap(), 2 << 20);
        assert_eq!(lzma2_dict_size(22).unwrap(), 8 << 20);
        assert_eq!(lzma2_dict_size(39).unwrap(), 3 << 30);
        assert_eq!(lzma2_dict_size(40).unwrap(), u32::MAX);
        assert!(lzma2_dict_size(41).is_err());
    }

    #[test]
    fn variable_length_integers_round_trip() {
        let mut at = 0;
        assert_eq!(varint(&[0x05], &mut at).unwrap(), 5);
        let mut at = 0;
        assert_eq!(varint(&[0xE5, 0x8E, 0x26], &mut at).unwrap(), 624_485);
        assert_eq!(at, 3);
        // 到末尾还在继续、超过 9 字节都是坏数据
        assert!(varint(&[0x80], &mut 0).is_err());
        assert!(varint(&[0xFF; 10], &mut 0).is_err());
    }

    #[test]
    fn check_sizes_follow_the_stream_flags() {
        let mut data = Vec::new();
        for (kind, expect) in [(0u8, 0), (1, 4), (4, 8), (10, 32), (15, 64)] {
            let flags = [0u8, kind];
            data.clear();
            data.extend_from_slice(&MAGIC);
            data.extend_from_slice(&flags);
            data.extend_from_slice(&crc32(&flags).to_le_bytes());
            let file = TempFile::new("flags.xz", &data);
            let archive = Archive::open(file.path()).unwrap();
            let mut input = Packed::new(archive, 0, u64::MAX);
            assert_eq!(stream_header(&mut input).unwrap(), expect, "类型 {kind}");
        }
    }

    #[test]
    fn damaged_headers_are_rejected() {
        // 魔数不对
        let mut bad = SINGLE.to_vec();
        bad[0] ^= 1;
        assert!(decode(&bad).is_err());
        // 流头的校验码不对
        let mut bad = SINGLE.to_vec();
        bad[8] ^= 1;
        assert!(decode(&bad).is_err());
        // 块头的校验码不对（块头从第 12 字节起）
        let mut bad = SINGLE.to_vec();
        let header_len = (usize::from(bad[12]) + 1) * 4;
        bad[12 + header_len - 1] ^= 1;
        assert!(decode(&bad).is_err());
        // 块头里写了两个过滤器（Delta + LZMA2）：不认，而且要说清楚是“不支持”
        let mut block = vec![0x02u8, 0x01, 0x03, 0x01, 0x00, 0x21, 0x01, 0x16];
        block.extend(crc32(&block).to_le_bytes());
        let mut bad = SINGLE[..12].to_vec();
        bad.extend(block);
        let error = decode(&bad).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn a_cut_stream_is_an_error_or_a_prefix_never_garbage() {
        let want = sample();
        for (label, whole) in [("单块", SINGLE), ("多块", MULTI)] {
            for len in [
                0,
                5,
                12,
                20,
                whole.len() / 3,
                whole.len() / 2,
                whole.len() - 40,
            ] {
                match decode(&whole[..len]) {
                    Ok(out) => assert!(want.starts_with(&out), "{label} 截到 {len}"),
                    Err(e) => assert!(
                        matches!(
                            e.kind(),
                            io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
                        ),
                        "{label} 截到 {len}: {e}"
                    ),
                }
            }
        }
        // 砍掉的是校验码、索引、流尾而不是数据时，读出的是完整内容；砍进数据里一定出错
        assert!(decode(&SINGLE[..SINGLE.len() / 2]).is_err());
    }

    #[test]
    fn data_after_the_blocks_is_ignored() {
        // 索引与流尾之后的东西（比如另一条流）不管
        let mut joined = SINGLE.to_vec();
        joined.extend_from_slice(SINGLE);
        assert_eq!(decode(&joined).unwrap(), sample());
    }
}
