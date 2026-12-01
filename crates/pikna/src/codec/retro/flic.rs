//! FLI 与 FLC：Autodesk 的 Animator（FLI，固定 320×200）与 Animator Pro（FLC，尺寸不限）存的动画，
//! DOS 时代的游戏过场与三维渲染演示常用它。
//!
//! 8 位索引色。文件头 128 个字节：魔数（FLI 是 0xAF11，FLC 是 0xAF12，小端）、帧数、宽、高、位深（8）、帧间隔，
//! FLC 的头里还写着第一帧在哪。后面是一帧接一帧：帧头 16 个字节（长度、魔数 0xF1FA、块数），帧里是若干块
//! （长度、类型、内容）：
//!
//! - 4 与 11：调色板（11 是 6 位的老式写法，4 是 8 位的）；
//! - 15：整幅的行程压缩；16：整幅原样；13：整幅涂成 0 号色；
//! - 12：按行的字节差分（FLI）；7：按行的字差分（FLC）；
//! - 18（缩略图）与不认识的块：跳过。
//!
//! 除第一帧外，每一帧都只是在上一帧的画面上改几处，所以得从头一帧一帧往下解。
//! 帧数之外还有一帧“回环帧”（从最后一帧改回第一帧的差分，循环播放才用得上），这里只解头里说的那么多帧，不解它。
//! 帧间隔：FLI 以 1/70 秒计，FLC 以毫秒计。

use super::{bad, truncated};
use crate::codec::anim::{check_canvas, Sink};
use crate::codec::{Decoded, Error};
use crate::i18n::tr;
use pikna_raster::Bitmap;

const NAME: &str = "FLIC";

/// 文件头的长度。
const HEADER: usize = 128;

/// 帧头与块头的长度。
const FRAME_HEADER: usize = 16;
const CHUNK_HEADER: usize = 6;

/// 魔数：FLI、FLC，以及帧与前缀块。
const FLI_MAGIC: u16 = 0xAF11;
const FLC_MAGIC: u16 = 0xAF12;
const FRAME_MAGIC: u16 = 0xF1FA;
/// 前缀块：Animator Pro 放设置用的，画面里没有东西，跳过。
const PREFIX_MAGIC: u16 = 0xF100;

/// 块的类型。
const COLOR_256: u16 = 4;
const DELTA_FLC: u16 = 7;
const COLOR_64: u16 = 11;
const DELTA_FLI: u16 = 12;
const BLACK: u16 = 13;
const BYTE_RUN: u16 = 15;
const LITERAL: u16 = 16;

fn le16(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn le32(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
}

/// 文件头里用得上的几项。
struct Header {
    /// FLI（老的）：帧间隔以 1/70 秒计；FLC 以毫秒计。
    old: bool,
    /// 帧数，不含回环帧；0 是没写，解到文件尾为止。
    frames: usize,
    w: usize,
    h: usize,
    speed: u32,
    /// 第一帧的位置。
    first: usize,
}

impl Header {
    fn parse(data: &[u8]) -> Option<Header> {
        let head = data.get(..HEADER)?;
        let old = match le16(head, 4)? {
            FLI_MAGIC => true,
            FLC_MAGIC => false,
            _ => return None,
        };
        let (w, h) = (usize::from(le16(head, 8)?), usize::from(le16(head, 10)?));
        // 位深只有 8（这里不管 Animator Pro 后来扩出来的 15 位与 24 位变种）
        if w == 0 || h == 0 || le16(head, 12)? != 8 {
            return None;
        }
        // FLI 的第一帧紧跟着头；FLC 的头里写着它的位置（0 或不合理的当没写），中间可能隔着前缀块
        let first = match le32(head, 80)? {
            at if !old && (HEADER..data.len()).contains(&at) => at,
            _ => HEADER,
        };
        Some(Header {
            old,
            frames: usize::from(le16(head, 6)?),
            w,
            h,
            speed: u32::from(le16(head, 16)?),
            first,
        })
    }

    /// 一帧停留多久（毫秒）。
    fn delay_ms(&self) -> u32 {
        if self.old {
            self.speed * 1000 / 70
        } else {
            self.speed
        }
    }
}

/// 是 FLI / FLC：头合理，而且第一帧（或前缀块）的魔数对得上。
pub fn is_flic(data: &[u8]) -> bool {
    Header::parse(data)
        .is_some_and(|head| matches!(le16(data, head.first + 4), Some(FRAME_MAGIC | PREFIX_MAGIC)))
}

/// 按顺序读字节的小工具：读不出来（超出末尾）就是 `None`，由调用方当作“块损坏”。
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let bytes = self.data.get(self.at..end)?;
        self.at = end;
        Some(bytes)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    /// 有符号的字节：FLIC 用它的正负区分“重复”与“照抄”。
    fn i8(&mut self) -> Option<i8> {
        self.u8().map(|b| b as i8)
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
}

/// 6 位的调色板分量（VGA 的 DAC 只有 6 位）拉到 8 位：63 要正好是 255。
fn widen(c: u8) -> u8 {
    (c << 2) | (c >> 4)
}

/// 调色板里的一个颜色 `[红, 绿, 蓝]`。4 号块按规格就是 8 位的，原样用，不猜；
/// 11 号块是 6 位的，要拉到 8 位。但见过 11 号块里有超过 63 的分量（6 位的数据不会有）：
/// 那个颜色是按 8 位写的，原样用。逐个颜色判断，不是整块一起判断——这种块里多半只有几个没人用的颜色是这样，
/// 其余仍是 6 位的（FFmpeg 样本站的 test2.fli 就是：256 个颜色里 14 个超过 63，都是没有像素用到的 236 号以后的色，
/// 整块当 8 位的话，整幅画面会暗得认不出来）。
fn entry(rgb: &[u8], six_bit: bool) -> [u8; 3] {
    let raw = [rgb[0], rgb[1], rgb[2]];
    if six_bit && raw.iter().all(|&c| c <= 63) {
        raw.map(widen)
    } else {
        raw
    }
}

/// 调色板块里的一个包：跳过几个色，然后是若干个颜色（0 个是 256 个）。
fn packet<'a>(r: &mut Reader<'a>) -> Option<(usize, &'a [u8])> {
    let skip = usize::from(r.u8()?);
    let count = match r.u8()? {
        0 => 256,
        n => usize::from(n),
    };
    Some((skip, r.take(count * 3)?))
}

/// 正在解的画面：索引色的像素与当前的调色板。
struct Canvas {
    w: usize,
    h: usize,
    /// 每个像素的调色板编号。
    px: Vec<u8>,
    pal: [[u8; 3]; 256],
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        // 调色板没说话之前用灰阶，总比一片漆黑强
        let mut pal = [[0u8; 3]; 256];
        for (i, rgb) in (0..=255u8).zip(pal.iter_mut()) {
            *rgb = [i; 3];
        }
        Self {
            w,
            h,
            px: vec![0; w * h],
            pal,
        }
    }

    /// 第 `y` 行。
    fn row(&mut self, y: usize) -> Option<&mut [u8]> {
        let start = y.checked_mul(self.w)?;
        self.px.get_mut(start..start.checked_add(self.w)?)
    }

    /// 一帧里的一个块；`None` 是块的内容不对。
    fn apply(&mut self, kind: u16, chunk: &[u8]) -> Option<()> {
        match kind {
            COLOR_256 => self.palette(chunk, false),
            COLOR_64 => self.palette(chunk, true),
            BLACK => {
                self.px.fill(0);
                Some(())
            }
            LITERAL => {
                let raw = chunk.get(..self.px.len())?;
                self.px.copy_from_slice(raw);
                Some(())
            }
            BYTE_RUN => self.byte_run(chunk),
            DELTA_FLI => self.delta_fli(chunk),
            DELTA_FLC => self.delta_flc(chunk),
            _ => Some(()),
        }
    }

    /// 调色板块：先是包数，每个包是“跳过几个色、改几个色、改成什么”。
    /// 11 号块的颜色是 6 位的、4 号块的是 8 位的（见 [`entry`]）。
    fn palette(&mut self, chunk: &[u8], six_bit: bool) -> Option<()> {
        let mut r = Reader::new(chunk);
        let packets = r.u16()?;
        let mut at = 0usize;
        for _ in 0..packets {
            let (skip, colors) = packet(&mut r)?;
            at += skip;
            for rgb in colors.chunks_exact(3) {
                // 跑到 256 号以后的色没处放，丢掉（宁可少改几个色，也不让整张图打不开）
                if let Some(slot) = self.pal.get_mut(at) {
                    *slot = entry(rgb, six_bit);
                }
                at += 1;
            }
        }
        Some(())
    }

    /// 15 号块：整幅画面按行行程压缩。每行先有一个“包数”（FLC 里已经不用，按宽度数就行），
    /// 然后是若干包：控制字节为正是“把后面那个字节重复这么多次”，为负是“照抄后面这么多个字节”。
    fn byte_run(&mut self, chunk: &[u8]) -> Option<()> {
        let mut r = Reader::new(chunk);
        for y in 0..self.h {
            r.u8()?;
            let row = self.row(y)?;
            let mut x = 0;
            while x < row.len() {
                let control = r.i8()?;
                let n = usize::from(control.unsigned_abs());
                if control >= 0 {
                    row.get_mut(x..x + n)?.fill(r.u8()?);
                } else {
                    row.get_mut(x..x + n)?.copy_from_slice(r.take(n)?);
                }
                x += n;
            }
        }
        Some(())
    }

    /// 12 号块（FLI 的差分）：先是“跳过几行”与“改几行”，每行有若干包：
    /// 跳过几列、控制字节（为正是“照抄后面这么多个字节”，为负是“把后面那个字节重复这么多次”，与 15 号块相反）。
    fn delta_fli(&mut self, chunk: &[u8]) -> Option<()> {
        let mut r = Reader::new(chunk);
        let first = usize::from(r.u16()?);
        let lines = usize::from(r.u16()?);
        for y in first..first + lines {
            let packets = r.u8()?;
            let row = self.row(y)?;
            let mut x = 0usize;
            for _ in 0..packets {
                x += usize::from(r.u8()?);
                let control = r.i8()?;
                let n = usize::from(control.unsigned_abs());
                if control >= 0 {
                    row.get_mut(x..x + n)?.copy_from_slice(r.take(n)?);
                } else {
                    row.get_mut(x..x + n)?.fill(r.u8()?);
                }
                x += n;
            }
        }
        Some(())
    }

    /// 7 号块（FLC 的差分）：按“字”（两个字节）来改。先是“有几行要改”，然后每行从若干个字开始，
    /// 字的高两位说这个字是什么：
    /// - 00：低 14 位是这一行的包数，后面跟着这么多包，这一行就算完了；
    /// - 10：低 8 位是这一行最后一个字节的新值（宽度是奇数时，最后一个字节凑不成字），后面还有这一行的包数；
    /// - 11：这是个负数，取反就是要跳过的行数；
    /// - 01：规格里没有。
    ///
    /// 包是“跳过几列、控制字节”：为正是“照抄后面这么多个字”，为负是“把后面那个字重复这么多次”。
    fn delta_flc(&mut self, chunk: &[u8]) -> Option<()> {
        let mut r = Reader::new(chunk);
        let lines = usize::from(r.u16()?);
        let mut y = 0usize;
        let mut done = 0;
        while done < lines {
            let word = r.u16()?;
            match word >> 14 {
                0b00 => {
                    let row = self.row(y)?;
                    let mut x = 0usize;
                    for _ in 0..word & 0x3FFF {
                        x += usize::from(r.u8()?);
                        let control = r.i8()?;
                        let words = usize::from(control.unsigned_abs());
                        if control >= 0 {
                            row.get_mut(x..x + 2 * words)?
                                .copy_from_slice(r.take(2 * words)?);
                        } else {
                            let pair = r.take(2)?;
                            for dst in row.get_mut(x..x + 2 * words)?.chunks_exact_mut(2) {
                                dst.copy_from_slice(pair);
                            }
                        }
                        x += 2 * words;
                    }
                    y += 1;
                    done += 1;
                }
                0b10 => *self.row(y)?.last_mut()? = word.to_le_bytes()[0],
                0b11 => y = y.checked_add(usize::from(word.wrapping_neg()))?,
                _ => {}
            }
        }
        Some(())
    }

    /// 按当前的调色板把画面变成位图。
    fn bitmap(&self) -> Bitmap {
        let lut: Vec<u32> = self
            .pal
            .iter()
            .map(|&[r, g, b]| {
                0xFF00_0000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
            })
            .collect();
        let px = self.px.iter().map(|&i| lut[usize::from(i)]).collect();
        Bitmap::from_argb(self.w, self.h, px, true)
    }
}

/// 一帧里的各个块依次作用到画面上。`body` 是帧头之后、这一帧结束之前的内容。
fn apply_frame(body: &[u8], chunks: usize, canvas: &mut Canvas) -> Option<()> {
    let mut at = 0usize;
    for _ in 0..chunks {
        // 块数写大了（后面没有块头可读）不算坏：帧已经结束
        let Some(head) = body.get(at..at + CHUNK_HEADER) else {
            break;
        };
        let size = le32(head, 0)?;
        if size < CHUNK_HEADER {
            return None;
        }
        let content = body.get(at + CHUNK_HEADER..at.checked_add(size)?)?;
        canvas.apply(le16(head, 4)?, content)?;
        at += size;
    }
    Some(())
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let head = Header::parse(data).ok_or_else(|| bad(NAME, tr("文件头不对")))?;
    check_canvas(head.w, head.h)?;
    let mut canvas = Canvas::new(head.w, head.h);
    let delay = head.delay_ms();
    let mut sink = Sink::new();
    // 头里的帧数是假的也无妨：解不出来就停下，已经解出的帧照样给
    let wanted = if head.frames == 0 {
        usize::MAX
    } else {
        head.frames
    };
    let mut pos = head.first;
    let mut decoded = 0usize;
    let mut broken = false;
    let mut over_budget = false;
    while decoded < wanted && pos < data.len() {
        let Some(frame) = data.get(pos..pos + FRAME_HEADER) else {
            broken = true;
            break;
        };
        let (Some(size), Some(magic), Some(chunks)) =
            (le32(frame, 0), le16(frame, 4), le16(frame, 6))
        else {
            broken = true;
            break;
        };
        let end = pos.saturating_add(size);
        if size < FRAME_HEADER || end > data.len() {
            broken = true;
            break;
        }
        if magic == PREFIX_MAGIC {
            pos = end;
            continue;
        }
        if magic != FRAME_MAGIC
            || apply_frame(
                &data[pos + FRAME_HEADER..end],
                usize::from(chunks),
                &mut canvas,
            )
            .is_none()
        {
            broken = true;
            break;
        }
        if !sink.push(canvas.bitmap(), delay) {
            over_budget = true;
            break;
        }
        decoded += 1;
        pos = end;
    }
    if sink.is_empty() {
        return Err(if broken {
            bad(NAME, tr("第一帧损坏"))
        } else {
            truncated(NAME)
        });
    }
    // 文件里的帧不够头里说的数目，或者中途坏了：留下前面的并说明
    let short = head.frames != 0 && decoded < head.frames;
    if (broken || short) && !over_budget {
        sink.mark_incomplete();
    }
    let format = if head.old { "FLI" } else { "FLC" };
    sink.finish(format)
        .ok_or_else(|| bad(NAME, tr("没有解出任何一帧")))
}

#[cfg(test)]
mod tests;
