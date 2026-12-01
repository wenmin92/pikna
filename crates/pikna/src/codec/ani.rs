//! ANI（Windows 的动画光标）：RIFF 容器（`ACON`），里面是一串 ICO / CUR 文件当各帧，
//! 外加每一步显示多久（`rate`，单位是 1/60 秒）、按什么顺序显示哪一帧（`seq `）。
//! 解成动画：每一步一帧，取各帧里最大的那张图（解法与 `.ico` 一样）。
//!
//! 按不可信的数据对待：块的长度只用来限定范围；头里的帧数、步数不拿来预留内存，
//! 步数封顶，总的帧数还受动画的内存预算约束（见 [`Sink`]）。

use pikna_raster::Bitmap;

use super::anim::Sink;
use super::legacy::decode_icon;
use super::{Decoded, Error};
use crate::i18n::{tr, tr_fmt};

const NAME: &str = "ANI";

/// 头块 `anih` 的长度。
const HEADER_LEN: usize = 36;
/// 头里的标志：帧是图标数据（不是原始位图）；有 `seq ` 块给出播放顺序。
const FLAG_ICON: u32 = 1;
const FLAG_SEQUENCE: u32 = 2;
/// 播放步数的上限：真实的动画光标一般十几到几十步。
const MAX_STEPS: usize = 1 << 14;
/// 文字信息（标题、作者）取多长为止（字节）。
const MAX_TEXT: usize = 256;

pub fn is_ani(data: &[u8]) -> bool {
    data.starts_with(b"RIFF") && data.get(8..12) == Some(b"ACON")
}

struct Chunk<'a> {
    id: [u8; 4],
    body: &'a [u8],
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// 一串 RIFF 块（小端的长度，奇数长度的后面补一个字节）。声称的长度超出范围的，只取到范围末尾。
fn chunks(data: &[u8]) -> impl Iterator<Item = Chunk<'_>> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let head = data.get(at..at.checked_add(8)?)?;
        let size = le32(&head[4..]) as usize;
        let start = at + 8;
        let end = start.saturating_add(size).min(data.len());
        let chunk = Chunk {
            id: [head[0], head[1], head[2], head[3]],
            body: &data[start..end],
        };
        at = end.saturating_add(size & 1);
        Some(chunk)
    })
}

/// 一串小端的 32 位整数（`rate`、`seq ` 块的内容）。
fn words(body: &[u8]) -> Vec<u32> {
    body.chunks_exact(4).take(MAX_STEPS).map(le32).collect()
}

/// 头块里用得上的三项。
#[derive(Clone, Copy)]
struct Header {
    flags: u32,
    /// 步数；没有 `seq ` 块时，它说明播放前面几帧。
    steps: u32,
    /// 默认的显示时长（1/60 秒）。
    rate: u32,
}

#[derive(Default)]
struct Parts<'a> {
    header: Option<Header>,
    rates: Vec<u32>,
    sequence: Vec<u32>,
    frames: Vec<&'a [u8]>,
    notes: Vec<(String, String)>,
}

fn parse(data: &[u8]) -> Parts<'_> {
    let mut parts = Parts::default();
    for chunk in chunks(data.get(12..).unwrap_or_default()) {
        match &chunk.id {
            b"anih" if chunk.body.len() >= HEADER_LEN => {
                parts.header = Some(Header {
                    flags: le32(&chunk.body[32..]),
                    steps: le32(&chunk.body[8..]),
                    rate: le32(&chunk.body[28..]),
                });
            }
            b"rate" => parts.rates = words(chunk.body),
            b"seq " => parts.sequence = words(chunk.body),
            b"LIST" => match chunk.body.get(..4) {
                Some(b"fram") => {
                    parts.frames = chunks(&chunk.body[4..])
                        .filter(|c| &c.id == b"icon")
                        .map(|c| c.body)
                        .take(MAX_STEPS)
                        .collect();
                }
                Some(b"INFO") => {
                    for item in chunks(&chunk.body[4..]) {
                        let label = match &item.id {
                            b"INAM" => tr("标题"),
                            b"IART" => tr("作者"),
                            _ => continue,
                        };
                        let text = text_of(item.body);
                        if !text.is_empty() {
                            parts.notes.push((label.to_owned(), text));
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    parts
}

/// 以零结尾的文字（取到第一个零为止），按 UTF-8 读，读不懂的字节换成替代符；太长的截短。
fn text_of(body: &[u8]) -> String {
    let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
    let text = String::from_utf8_lossy(&body[..end.min(MAX_TEXT)]);
    text.trim().to_owned()
}

/// 一个 jiffy 是 1/60 秒。
fn jiffies_to_ms(jiffies: u32) -> u32 {
    (u64::from(jiffies) * 50 / 3).min(u64::from(u32::MAX)) as u32
}

/// 把 `bmp` 放到 `w`×`h` 的画布左上角：小了补透明，大了裁掉。
fn fit(bmp: Bitmap, w: usize, h: usize) -> Bitmap {
    if (bmp.w, bmp.h) == (w, h) {
        return bmp;
    }
    let mut px = vec![0u32; w * h];
    let (copy_w, copy_h) = (bmp.w.min(w), bmp.h.min(h));
    for y in 0..copy_h {
        px[y * w..y * w + copy_w].copy_from_slice(&bmp.px[y * bmp.w..y * bmp.w + copy_w]);
    }
    // 只是裁小的话，不透明还是不透明；补了边就有透明的像素了
    Bitmap::from_argb(w, h, px, bmp.opaque && bmp.w >= w && bmp.h >= h)
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let fail = |why: &str| Error::Failed(format!("{NAME}: {why}"));
    let parts = parse(data);
    let header = parts.header.ok_or_else(|| fail(tr("缺少文件头")))?;
    if header.flags & FLAG_ICON == 0 {
        return Err(fail(tr("帧是原始位图，不是图标数据，不支持")));
    }
    if parts.frames.is_empty() {
        return Err(fail(tr("里面没有帧")));
    }
    let has_sequence = header.flags & FLAG_SEQUENCE != 0 && !parts.sequence.is_empty();
    let steps = if has_sequence {
        parts.sequence.len()
    } else {
        // 没有顺序表：按帧的先后播，头里的步数比帧数少的话只播那么多步
        match usize::try_from(header.steps) {
            Ok(n) if (1..parts.frames.len()).contains(&n) => n,
            _ => parts.frames.len(),
        }
    };

    let mut sink = Sink::new();
    let mut canvas: Option<(usize, usize)> = None;
    for step in 0..steps {
        let index = if has_sequence {
            parts.sequence[step] as usize
        } else {
            step
        };
        // 指向不存在的帧：这一步跳过
        let Some(icon) = parts.frames.get(index) else {
            continue;
        };
        let bmp = match decode_icon(icon) {
            Ok(decoded) => decoded.frames.into_iter().next().map(|f| f.bmp),
            Err(e) => {
                if sink.is_empty() {
                    return Err(fail(&tr_fmt!(
                        "第 {step} 步的帧解不开（{reason}）",
                        step = step + 1,
                        reason = e.reason()
                    )));
                }
                sink.mark_incomplete();
                break;
            }
        };
        let Some(bmp) = bmp else { continue };
        let (w, h) = *canvas.get_or_insert((bmp.w, bmp.h));
        let jiffies = parts.rates.get(step).copied().unwrap_or(header.rate);
        if !sink.push(fit(bmp, w, h), jiffies_to_ms(jiffies)) {
            break;
        }
    }
    let mut decoded = sink
        .finish(NAME)
        .ok_or_else(|| fail(tr("没有一步指向能显示的帧")))?;
    decoded.meta.notes = parts.notes;
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// 单色的 PNG。
    fn solid_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = ::png::Encoder::new(&mut out, w, h);
        encoder.set_color(::png::ColorType::Rgba);
        encoder.set_depth(::png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&rgba.repeat((w * h) as usize))
            .unwrap();
        writer.finish().unwrap();
        out
    }

    /// 只有一项（PNG）的光标文件。
    fn cursor(images: &[(u32, [u8; 4])]) -> Vec<u8> {
        let pngs: Vec<Vec<u8>> = images
            .iter()
            .map(|&(edge, color)| solid_png(edge, edge, color))
            .collect();
        let mut out = vec![0, 0, 2, 0];
        out.extend((pngs.len() as u16).to_le_bytes());
        let mut at = 6 + pngs.len() * 16;
        for (png, &(edge, _)) in pngs.iter().zip(images) {
            let side = if edge >= 256 { 0 } else { edge as u8 };
            out.extend([side, side, 0, 0, 1, 0, 32, 0]);
            out.extend((png.len() as u32).to_le_bytes());
            out.extend((at as u32).to_le_bytes());
            at += png.len();
        }
        for png in &pngs {
            out.extend(png);
        }
        out
    }

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn list(kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"LIST", &[kind.as_slice(), &chunks.concat()].concat())
    }

    fn header(frames: u32, steps: u32, jiffies: u32, flags: u32) -> Vec<u8> {
        let words = [
            HEADER_LEN as u32,
            frames,
            steps,
            0,
            0,
            32,
            1,
            jiffies,
            flags,
        ];
        chunk(
            b"anih",
            &words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        )
    }

    fn le_words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn ani(parts: &[Vec<u8>]) -> Vec<u8> {
        let body = [b"ACON".as_slice(), &parts.concat()].concat();
        chunk(b"RIFF", &body)
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn frames_of(colors: &[[u8; 4]]) -> Vec<u8> {
        let icons: Vec<Vec<u8>> = colors
            .iter()
            .map(|&c| chunk(b"icon", &cursor(&[(4, c)])))
            .collect();
        list(b"fram", &icons)
    }

    fn first_pixels(decoded: &Decoded) -> Vec<u32> {
        decoded.frames.iter().map(|f| f.bmp.px[0]).collect()
    }

    #[test]
    fn steps_follow_the_sequence_and_the_rates() {
        let file = ani(&[
            header(3, 4, 6, FLAG_ICON | FLAG_SEQUENCE),
            chunk(b"rate", &le_words(&[6, 12, 3, 60])),
            chunk(b"seq ", &le_words(&[0, 1, 2, 1])),
            frames_of(&[RED, GREEN, BLUE]),
        ]);
        let d = decode(&file).unwrap();
        assert_eq!(d.format, "ANI");
        assert!(!d.paged);
        assert_eq!(
            first_pixels(&d),
            [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFF00_FF00]
        );
        let delays: Vec<Duration> = d.frames.iter().map(|f| f.delay).collect();
        assert_eq!(delays, [100, 200, 50, 1000].map(Duration::from_millis));
    }

    #[test]
    fn without_a_sequence_the_frames_play_in_order_at_the_default_rate() {
        let file = ani(&[header(3, 3, 3, FLAG_ICON), frames_of(&[RED, GREEN, BLUE])]);
        let d = decode(&file).unwrap();
        assert_eq!(first_pixels(&d), [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF]);
        assert!(d
            .frames
            .iter()
            .all(|f| f.delay == Duration::from_millis(50)));
        // 有 rate 块、没有 seq 块：每一步用自己的时长
        let file = ani(&[
            header(2, 2, 3, FLAG_ICON),
            chunk(b"rate", &le_words(&[6, 30])),
            frames_of(&[RED, GREEN]),
        ]);
        let delays: Vec<Duration> = decode(&file)
            .unwrap()
            .frames
            .iter()
            .map(|f| f.delay)
            .collect();
        assert_eq!(delays, [100, 500].map(Duration::from_millis));
    }

    #[test]
    fn without_a_sequence_the_header_can_cut_the_play_short() {
        let frames = frames_of(&[RED, GREEN, BLUE]);
        let steps = |n| {
            let file = ani(&[header(3, n, 3, FLAG_ICON), frames.clone()]);
            first_pixels(&decode(&file).unwrap()).len()
        };
        assert_eq!(steps(2), 2);
        assert_eq!(steps(1), 1);
        // 0、等于帧数、多于帧数：都播全部帧
        assert_eq!([steps(0), steps(3), steps(9)], [3, 3, 3]);
    }

    #[test]
    fn the_largest_image_of_each_frame_is_shown() {
        let icon = chunk(b"icon", &cursor(&[(4, RED), (8, GREEN)]));
        let file = ani(&[header(1, 1, 3, FLAG_ICON), list(b"fram", &[icon])]);
        let d = decode(&file).unwrap();
        assert_eq!(d.frames.len(), 1);
        let b = &d.frames[0].bmp;
        assert_eq!((b.w, b.h, b.px[0]), (8, 8, 0xFF00_FF00));
    }

    #[test]
    fn later_frames_are_fitted_to_the_first_ones_canvas() {
        let small = chunk(b"icon", &cursor(&[(2, RED)]));
        let big = chunk(b"icon", &cursor(&[(6, GREEN)]));
        let file = ani(&[header(2, 2, 3, FLAG_ICON), list(b"fram", &[small, big])]);
        let d = decode(&file).unwrap();
        for f in &d.frames {
            assert_eq!((f.bmp.w, f.bmp.h), (2, 2));
        }
        assert_eq!(d.frames[1].bmp.px[0], 0xFF00_FF00);
        // 反过来：小的补在左上角，其余透明
        let file = ani(&[
            header(2, 2, 3, FLAG_ICON),
            list(
                b"fram",
                &[
                    chunk(b"icon", &cursor(&[(4, RED)])),
                    chunk(b"icon", &cursor(&[(2, GREEN)])),
                ],
            ),
        ]);
        let b = &decode(&file).unwrap().frames[1].bmp;
        assert_eq!((b.w, b.h), (4, 4));
        assert_eq!((b.px[0], b.px[3], b.px[12]), (0xFF00_FF00, 0, 0));
        assert!(!b.opaque);
    }

    #[test]
    fn steps_pointing_nowhere_are_skipped() {
        let file = ani(&[
            header(2, 3, 3, FLAG_ICON | FLAG_SEQUENCE),
            chunk(b"seq ", &le_words(&[0, 99, 1])),
            frames_of(&[RED, GREEN]),
        ]);
        assert_eq!(
            first_pixels(&decode(&file).unwrap()),
            [0xFFFF_0000, 0xFF00_FF00]
        );
        let file = ani(&[
            header(1, 1, 3, FLAG_ICON | FLAG_SEQUENCE),
            chunk(b"seq ", &le_words(&[7])),
            frames_of(&[RED]),
        ]);
        assert!(decode(&file).is_err());
    }

    #[test]
    fn a_broken_first_frame_is_an_error_a_broken_later_one_keeps_the_rest() {
        let good = chunk(b"icon", &cursor(&[(4, RED)]));
        let broken = chunk(b"icon", b"not an icon");
        let file = ani(&[
            header(2, 2, 3, FLAG_ICON),
            list(b"fram", &[broken.clone(), good.clone()]),
        ]);
        match decode(&file) {
            Err(Error::Failed(text)) => {
                assert!(text.starts_with("ANI: 第 1 步的帧解不开"), "{text}");
            }
            _ => panic!("本该失败"),
        }
        let file = ani(&[
            header(3, 3, 3, FLAG_ICON),
            list(b"fram", &[good.clone(), broken, good]),
        ]);
        let d = decode(&file).unwrap();
        assert_eq!(d.frames.len(), 1);
        assert!(d.note.as_deref().is_some_and(|n| n.contains("不完整")));
    }

    #[test]
    fn raw_bitmap_frames_and_missing_parts_are_refused_with_a_reason() {
        let frames = frames_of(&[RED]);
        let why = |file: Vec<u8>| match decode(&file) {
            Err(Error::Failed(text)) => text,
            _ => panic!("本该失败"),
        };
        assert!(why(ani(&[header(1, 1, 3, 0), frames.clone()])).contains("原始位图"));
        assert!(why(ani(std::slice::from_ref(&frames))).contains("缺少文件头"));
        assert!(why(ani(&[header(1, 1, 3, FLAG_ICON)])).contains("没有帧"));
        // 头块太短等于没有
        assert!(why(ani(&[chunk(b"anih", &[0; 8]), frames])).contains("缺少文件头"));
    }

    #[test]
    fn title_and_author_are_shown() {
        let info = list(
            b"INFO",
            &[
                chunk(b"INAM", b"Busy\0"),
                chunk(b"IART", "设计师".as_bytes()),
                chunk(b"ICOP", b"ignored"),
            ],
        );
        let file = ani(&[header(1, 1, 3, FLAG_ICON), info, frames_of(&[RED])]);
        let d = decode(&file).unwrap();
        assert_eq!(
            d.meta.notes,
            [
                ("标题".to_owned(), "Busy".to_owned()),
                ("作者".to_owned(), "设计师".to_owned())
            ]
        );
    }

    #[test]
    fn absurd_step_counts_are_bounded() {
        let steps = vec![0u32; 100_000];
        let file = ani(&[
            header(1, steps.len() as u32, 1, FLAG_ICON | FLAG_SEQUENCE),
            chunk(b"seq ", &le_words(&steps)),
            frames_of(&[RED]),
        ]);
        let d = decode(&file).unwrap();
        assert!(d.frames.len() <= MAX_STEPS);
    }

    #[test]
    fn every_truncation_is_an_error_or_an_animation_never_a_panic() {
        let file = ani(&[
            header(2, 3, 3, FLAG_ICON | FLAG_SEQUENCE),
            chunk(b"rate", &le_words(&[3, 3, 3])),
            chunk(b"seq ", &le_words(&[0, 1, 0])),
            frames_of(&[RED, GREEN]),
        ]);
        for n in 0..file.len() {
            let _ = decode(&file[..n]);
        }
    }

    #[test]
    fn the_sniffer_wants_riff_and_acon() {
        assert!(is_ani(b"RIFF\x10\0\0\0ACON"));
        assert!(!is_ani(b"RIFF\x10\0\0\0WEBP"));
        assert!(!is_ani(b"RIFF"));
    }
}
