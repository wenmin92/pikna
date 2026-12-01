//! Zstandard 解压（ruzstd，纯 Rust；只管解码，不查校验和）：Blender 3.0 起的压缩 .blend、
//! KTX2 里的超压缩与 `.tar.zst` 压缩包共用。
//!
//! 一个 zstd 文件可以是好几帧接在一起——Blender 的压缩文件就是，末尾还跟着一个存各帧位置的“跳过帧”，
//! pzstd 也是一段一帧。ruzstd 的流式解码器一次只管一帧，这里把各帧接成一个字节流。读到哪算哪，不必读完：
//! 只要文件头部那一点数据时，后面的帧碰都不碰，几 GiB 的文件也不会被解开。

use std::error::Error;
use std::io::{self, BufRead, Read};
use std::mem;

use crate::i18n::{tr, tr_fmt};
use ruzstd::decoding::errors::FrameDecoderError;
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};

/// zstd 帧的魔数（0xFD2FB528，小端）。Blender 要靠它认出压缩的 .blend；KTX2 里的 zstd 是哪一种由头部的字段说了算，用不着。
#[cfg(feature = "blend")]
pub(super) const MAGIC: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD];

/// 一帧的窗口（解码时要留着的历史）至多这么大：常见的压缩工具用几 MiB，更大的多半是损坏的数据，
/// 或者存心要人去申请内存的，不依它（ruzstd 自己的上限是 128 MiB）。
const MAX_WINDOW: u64 = 64 << 20;

/// 现在读到了哪儿。
enum State<R: Read> {
    /// 站在两帧之间（或者还没开始）：`R` 的位置正是下一帧的开头。
    Between(R),
    /// 正在解一帧（解码器自己有几百字节，装箱后三种状态大小相近）。
    Inside(Box<StreamingDecoder<R, FrameDecoder>>),
    /// 读完了，或者出了错：不再读。
    Finished,
}

/// 把 `source` 里接连的 zstd 帧当成一个字节流来读（跳过帧里的数据与解压无关，直接略过）。
pub(crate) struct Frames<R: BufRead> {
    state: State<R>,
}

impl<R: BufRead> Frames<R> {
    pub(crate) fn new(source: R) -> Self {
        Self {
            state: State::Between(source),
        }
    }
}

/// 跳过帧的魔数是 0x184D2A50 到 0x184D2A5F（小端）。
fn is_skippable(head: &[u8]) -> bool {
    matches!(head, [0x50..=0x5F, 0x2A, 0x4D, 0x18, ..])
}

/// 开一帧失败：窗口太大与要字典是“不支持”（话说清楚），其余是数据坏了。
fn refuse(error: FrameDecoderError) -> io::Error {
    match error {
        // 压缩时用了 --long 之类的选项，或者帧头已经坏了：两种情形没法分，话里都带上
        FrameDecoderError::WindowSizeTooBig { requested, .. } => io::Error::new(
            io::ErrorKind::Unsupported,
            tr_fmt!("zstd 数据要的窗口有 {requested} MiB，超过了 {limit} MiB 的上限，不支持（压缩时用了 --long 之类的选项，或数据已损坏）", requested = requested >> 20, limit = MAX_WINDOW >> 20),
        ),
        FrameDecoderError::DictNotProvided { .. } => io::Error::new(
            io::ErrorKind::Unsupported,
            tr("zstd 数据是用字典压缩的，不支持"),
        ),
        other => damaged(other),
    }
}

/// 解一帧时出错：ruzstd 的错误一律是 `Other`，认不出是哪一种。
fn classify(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::Other {
        damaged(error)
    } else {
        error
    }
}

/// ruzstd 的错误分两种：数据到头了还没读完（下载不完整，`UnexpectedEof`），与其余的数据损坏（`InvalidData`）。
/// 种类放进 `ErrorKind`，上面一层才说得出人话。
fn damaged(error: impl Error + Send + Sync + 'static) -> io::Error {
    let mut cut = false;
    let mut cause: Option<&(dyn Error + 'static)> = Some(&error);
    while let Some(current) = cause {
        cut |= current
            .downcast_ref::<io::Error>()
            .is_some_and(|inner| inner.kind() == io::ErrorKind::UnexpectedEof);
        cause = current.source();
    }
    let kind = if cut {
        io::ErrorKind::UnexpectedEof
    } else {
        io::ErrorKind::InvalidData
    };
    io::Error::new(kind, error)
}

/// 略过一个跳过帧：魔数之后是 4 字节的数据长度，再往后就是那么多字节的数据。
fn skip<R: Read>(source: &mut R) -> io::Result<()> {
    let mut head = [0u8; 8];
    source.read_exact(&mut head)?;
    let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
    let skipped = io::copy(&mut source.by_ref().take(size), &mut io::sink())?;
    if skipped < size {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

impl<R: BufRead> Read for Frames<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match mem::replace(&mut self.state, State::Finished) {
                State::Between(mut source) => {
                    let head = source.fill_buf()?;
                    if head.is_empty() {
                        return Ok(0);
                    }
                    if is_skippable(head) {
                        skip(&mut source)?;
                        self.state = State::Between(source);
                        continue;
                    }
                    let frame = StreamingDecoder::new_with_max_window_size(source, MAX_WINDOW)
                        .map_err(refuse)?;
                    self.state = State::Inside(Box::new(frame));
                }
                State::Inside(mut frame) => {
                    let read = frame.read(buf).map_err(classify)?;
                    if read > 0 || buf.is_empty() {
                        self.state = State::Inside(frame);
                        return Ok(read);
                    }
                    // 这一帧到头了：它读到的位置正是下一帧的开头
                    self.state = State::Between(frame.into_inner());
                }
                State::Finished => return Ok(0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ruzstd::encoding::{compress_to_vec, CompressionLevel};

    use super::*;

    /// 一串看不出规律的字节，压得动也压不完。
    fn bytes(len: usize, seed: u32) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                // 一半是随机的，一半是重复的：两种块都会出现
                if i % 7 < 3 {
                    (x >> 24) as u8
                } else {
                    b"pikna"[i % 5]
                }
            })
            .collect()
    }

    fn frame(data: &[u8], level: CompressionLevel) -> Vec<u8> {
        compress_to_vec(data, level)
    }

    fn skippable(payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x5E, 0x2A, 0x4D, 0x18];
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
        out
    }

    fn all(source: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        Frames::new(source).read_to_end(&mut out)?;
        Ok(out)
    }

    #[test]
    fn one_frame_comes_out_whole() {
        let data = bytes(100_000, 1);
        for level in [CompressionLevel::Uncompressed, CompressionLevel::Fastest] {
            assert_eq!(all(&frame(&data, level)).unwrap(), data);
        }
    }

    #[test]
    fn several_frames_read_as_one_stream() {
        let parts = [bytes(40_000, 2), bytes(1, 3), bytes(70_000, 4), Vec::new()];
        let mut packed = Vec::new();
        let mut expect = Vec::new();
        for part in &parts {
            packed.extend(frame(part, CompressionLevel::Fastest));
            expect.extend(part);
        }
        assert_eq!(all(&packed).unwrap(), expect);
    }

    #[test]
    fn skippable_frames_are_stepped_over() {
        let (a, b) = (bytes(5_000, 5), bytes(9_000, 6));
        let mut packed = skippable(b"an index of frames");
        packed.extend(frame(&a, CompressionLevel::Fastest));
        packed.extend(skippable(&[]));
        packed.extend(frame(&b, CompressionLevel::Fastest));
        // Blender 的文件末尾就是一个这样的帧
        packed.extend(skippable(&[7; 41]));
        let mut expect = a;
        expect.extend(b);
        assert_eq!(all(&packed).unwrap(), expect);
    }

    #[test]
    fn reading_only_the_start_never_touches_the_rest() {
        // 第二帧是坏的：只读第一帧里的东西，就不该知道
        let first = bytes(3_000, 7);
        let mut packed = frame(&first, CompressionLevel::Fastest);
        packed.extend_from_slice(&[0x28, 0xB5, 0x2F, 0xFD, 0xFF, 0xFF, 0xFF]);
        let mut head = vec![0u8; first.len()];
        Frames::new(&packed[..]).read_exact(&mut head).unwrap();
        assert_eq!(head, first);
        // 要读到第二帧里去，才会撞上它
        assert!(all(&packed).is_err());
    }

    #[test]
    fn a_cut_stream_is_an_error_not_a_short_read() {
        let data = bytes(60_000, 8);
        let packed = frame(&data, CompressionLevel::Fastest);
        for cut in [5, packed.len() / 2, packed.len() - 1] {
            // 切在帧里面：出错，而且出错之前读出来的是真数据的一段前缀，绝不会多出别的东西
            let mut out = Vec::new();
            let outcome = Frames::new(&packed[..cut]).read_to_end(&mut out);
            assert!(outcome.is_err(), "切在 {cut} 处没有报错");
            assert!(
                data.starts_with(&out),
                "切在 {cut} 处读出了不属于数据的字节"
            );
        }
        // 开头就不对
        assert!(all(&[0x28, 0xB5, 0x2F]).is_err());
        assert!(all(b"not zstd at all").is_err());
    }

    #[test]
    fn errors_are_told_apart_by_their_kind() {
        let data = bytes(60_000, 10);
        let packed = frame(&data, CompressionLevel::Fastest);
        // 数据到头了：不完整，不是损坏（下载了一半的压缩包就该这么说）
        for cut in [10, packed.len() / 2, packed.len() - 1] {
            let outcome = all(&packed[..cut]).unwrap_err();
            assert_eq!(
                outcome.kind(),
                io::ErrorKind::UnexpectedEof,
                "{cut}: {outcome}"
            );
        }
        // 第二帧才开头就断了
        let mut two = packed.clone();
        two.extend(&packed[..4]);
        assert_eq!(all(&two).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        // 数据不对：损坏（魔数不对；块头用了保留的类型）
        assert_eq!(
            all(b"not zstd at all").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let reserved_block = [0x28, 0xB5, 0x2F, 0xFD, 0x20, 0x05, 0x07, 0x00, 0x00];
        assert_eq!(
            all(&reserved_block).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        // 窗口太大：不支持，而且说出了数字
        let window = [0x28, 0xB5, 0x2F, 0xFD, 0x00, 0xF8, 0x01, 0x00, 0x00];
        let outcome = all(&window).unwrap_err();
        assert_eq!(outcome.kind(), io::ErrorKind::Unsupported);
        assert!(outcome.to_string().contains("MiB"), "{outcome}");
    }

    #[test]
    fn a_cut_skippable_frame_is_an_error() {
        let mut packed = frame(&bytes(100, 9), CompressionLevel::Fastest);
        packed.extend(&skippable(&[1; 20])[..15]);
        assert!(all(&packed).is_err());
        // 魔数之后连长度都没有
        let mut packed = frame(&bytes(100, 9), CompressionLevel::Fastest);
        packed.extend([0x5F, 0x2A, 0x4D, 0x18, 1]);
        assert!(all(&packed).is_err());
    }

    #[test]
    fn an_absurd_window_is_refused_before_anything_is_allocated() {
        // 帧头：魔数；描述符 0x00（窗口描述符在，没有字典、没有内容长度）；窗口描述符 0xF8（指数 31，约 2 GiB）
        let packed = [0x28, 0xB5, 0x2F, 0xFD, 0x00, 0xF8, 0x01, 0x00, 0x00];
        let outcome = all(&packed);
        assert!(outcome.is_err(), "{outcome:?}");
    }

    #[test]
    fn nothing_at_all_is_an_empty_stream() {
        assert_eq!(all(&[]).unwrap(), Vec::<u8>::new());
    }
}
