//! 电影行业的静帧：DPX（SMPTE 268M）与 Cineon（柯达的胶片扫描格式，DPX 的前身）。
//!
//! 自写的解码，没有额外依赖。只做见得到的变体：
//! - DPX：一个图像元素；RGB、RGBA、ABGR 或灰度（亮度）；每样本 8、10、12 或 16 位，
//!   10 与 12 位按“填充”排列（方法 A、B）；不压缩；大小端都认。
//! - Cineon：像素交错；三通道或单通道；8、10、12 或 16 位，10 位按 32 位字的左端或右端对齐排列。
//!
//! 样本的数值怎么看，由文件里写的传递特性定：对数（Cineon 一律如此，DPX 里标着“打印密度”或“对数”的）
//! 按柯达的默认曲线（黑点 95、白点 685、胶片 γ 0.6，数值是 10 位的码值）还原成线性光，再编码成 sRGB，
//! 与 Nuke 里把 Cineon 转成屏幕色的做法一致；标着“线性”的直接编码成 sRGB；
//! 其余的（用户定义、视频……）当作已经是屏幕上的值，不做改动。透明度从来不转。
//!
//! 不支持：RLE 压缩、有符号的样本、紧密排列（packed）的 10 与 12 位、32 位浮点、分平面存的（每个通道一个元素）、
//! YCbCr 色彩的 DPX，以及 Cineon 的行交错与通道交错。

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt, trn};

/// 认得的格式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Dpx,
    Cineon,
}

const DPX_BIG: &[u8; 4] = b"SDPX";
const DPX_LITTLE: &[u8; 4] = b"XPDS";
const CINEON_MAGIC: &[u8; 4] = &[0x80, 0x2A, 0x5F, 0xD7];

/// 按文件头认格式。
pub fn sniff(data: &[u8]) -> Option<Format> {
    if data.starts_with(DPX_BIG) || data.starts_with(DPX_LITTLE) {
        Some(Format::Dpx)
    } else if data.starts_with(CINEON_MAGIC) {
        Some(Format::Cineon)
    } else {
        None
    }
}

pub fn decode(data: &[u8], format: Format) -> Result<Decoded, Error> {
    match format {
        Format::Dpx => dpx(data),
        Format::Cineon => cineon(data),
    }
}

fn bad(name: &str, why: impl Display) -> Error {
    Error::Failed(format!("{name}: {why}"))
}

fn truncated(name: &str) -> Error {
    bad(name, tr("文件被截断"))
}

// ───────────────────────────── 样本的排列 ─────────────────────────────

/// 样本怎么装进字节。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Packing {
    /// 8 位或 16 位：一个样本一个或两个字节。
    Plain,
    /// 填充，空位在低端（方法 A）：10 位的样本三个一组放在 32 位字的高 30 位里，12 位的放在 16 位的高 12 位里。
    FilledA,
    /// 填充，空位在高端（方法 B）：10 位的三个一组放在 32 位字的低 30 位里，12 位的放在 16 位的低 12 位里。
    FilledB,
}

/// 一行样本的位数、排列与字节序。
#[derive(Clone, Copy, Debug)]
struct Samples {
    bits: u32,
    packing: Packing,
    big: bool,
}

impl Samples {
    /// 位数与排列对不对得上（8 位与 16 位只有“一个样本一个单元”一种排法，10 位与 12 位只有填充两种）。
    fn new(name: &str, bits: u32, packing: Packing, big: bool) -> Result<Self, Error> {
        let fits = match bits {
            8 | 16 => true,
            10 | 12 => packing != Packing::Plain,
            _ => return Err(bad(name, tr_fmt!("不支持 {bits} 位的样本", bits = bits))),
        };
        if !fits {
            return Err(bad(
                name,
                tr_fmt!("不支持紧密排列（packed）的 {bits} 位样本", bits = bits),
            ));
        }
        let packing = if matches!(bits, 8 | 16) {
            Packing::Plain
        } else {
            packing
        };
        Ok(Self { bits, packing, big })
    }

    /// 样本的最大值。
    fn max(self) -> u32 {
        (1 << self.bits) - 1
    }

    /// `count` 个样本占的字节数。8 位与 16 位的一行不一定落在 32 位字的边界上：
    /// 有的写入程序补齐（按标准），有的不补，`aligned` 说的是补不补。10 位的本来就是整字。
    fn row_len(self, count: usize, aligned: bool) -> Option<usize> {
        let bytes = match self.bits {
            10 => count.div_ceil(3).checked_mul(4)?,
            12 | 16 => count.checked_mul(2)?,
            _ => count,
        };
        Some(if aligned {
            bytes.next_multiple_of(4)
        } else {
            bytes
        })
    }

    /// 把一行里的 `count` 个样本取出来。`row` 至少有 `row_len(count, false)` 个字节。
    fn unpack(self, row: &[u8], count: usize, out: &mut Vec<u16>) {
        out.clear();
        let u16_at = |pair: &[u8]| {
            let pair = [pair[0], pair[1]];
            if self.big {
                u16::from_be_bytes(pair)
            } else {
                u16::from_le_bytes(pair)
            }
        };
        match self.bits {
            8 => out.extend(row[..count].iter().map(|&b| u16::from(b))),
            16 => out.extend(row.chunks_exact(2).take(count).map(u16_at)),
            12 => out.extend(row.chunks_exact(2).take(count).map(|pair| {
                let v = u16_at(pair);
                if self.packing == Packing::FilledA {
                    v >> 4
                } else {
                    v & 0xFFF
                }
            })),
            _ => {
                let shifts: [u32; 3] = if self.packing == Packing::FilledA {
                    [22, 12, 2]
                } else {
                    [20, 10, 0]
                };
                for word in row.chunks_exact(4) {
                    let word = [word[0], word[1], word[2], word[3]];
                    let word = if self.big {
                        u32::from_be_bytes(word)
                    } else {
                        u32::from_le_bytes(word)
                    };
                    for shift in shifts {
                        if out.len() == count {
                            return;
                        }
                        out.push(((word >> shift) & 0x3FF) as u16);
                    }
                }
            }
        }
    }
}

// ───────────────────────────── 样本的数值 ─────────────────────────────

/// 样本的数值怎么变成屏幕上的颜色。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Transfer {
    /// 已经是屏幕上的值（用户定义、视频等）：只把位数变成 8 位。
    Plain,
    /// 线性光：编码成 sRGB。
    Linear,
    /// 对数（柯达的打印密度）：先还原成线性光，再编码成 sRGB。
    Log,
}

/// sRGB 的传递函数：线性光 → 编码值（0..=1）。
fn srgb_encode(linear: f64) -> f64 {
    if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

/// 柯达的默认参数：10 位码值里黑点 95、白点 685，胶片 γ 0.6，每个码值 0.002 的密度。
const BLACK_CODE: f64 = 95.0;
const WHITE_CODE: f64 = 685.0;
const FILM_GAMMA: f64 = 0.6;
const DENSITY_STEP: f64 = 0.002;

/// Cineon 的 10 位对数码值 → 线性光（黑点 0、白点 1，两端之外截断）。
fn cineon_linear(code: f64) -> f64 {
    let gain = DENSITY_STEP / FILM_GAMMA;
    let black = 10f64.powf((BLACK_CODE - WHITE_CODE) * gain);
    ((10f64.powf((code - WHITE_CODE) * gain) - black) / (1.0 - black)).clamp(0.0, 1.0)
}

/// 每个样本值对应的 8 位输出。
fn table(max: u32, transfer: Transfer) -> Vec<u8> {
    (0..=max)
        .map(|v| match transfer {
            // 四舍五入的整数写法：floor(v × 255 / max + 1/2)
            Transfer::Plain => ((v * 510 + max) / (2 * max)) as u8,
            Transfer::Linear | Transfer::Log => {
                let t = f64::from(v) / f64::from(max);
                let linear = if transfer == Transfer::Log {
                    cineon_linear(t * 1023.0)
                } else {
                    t
                };
                (srgb_encode(linear) * 255.0 + 0.5) as u8
            }
        })
        .collect()
}

// ───────────────────────────── 像素 ─────────────────────────────

/// 一个像素里各个样本的顺序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    Gray,
    Rgb,
    Rgba,
    Abgr,
}

impl Order {
    fn count(self) -> usize {
        match self {
            Order::Gray => 1,
            Order::Rgb => 3,
            Order::Rgba | Order::Abgr => 4,
        }
    }
}

/// 一幅图的像素在文件里的位置与排列。
struct Raster<'a> {
    data: &'a [u8],
    /// 第一行从哪里开始。
    offset: usize,
    w: usize,
    h: usize,
    order: Order,
    samples: Samples,
    /// 每行末尾额外跳过的字节数。
    line_padding: usize,
    transfer: Transfer,
}

impl Raster<'_> {
    /// 读出所有像素，交出 RGBA（非预乘）。
    fn read(&self, name: &str) -> Result<Vec<u8>, Error> {
        let count = self
            .w
            .checked_mul(self.order.count())
            .ok_or_else(|| bad(name, tr("图像尺寸过大")))?;
        let avail = self.data.len().saturating_sub(self.offset);
        // 一行补不补到字边界要看写入程序：先按标准补齐的算，装不下再按不补的算
        let needs = |row: usize| {
            row.checked_add(self.line_padding)?
                .checked_mul(self.h - 1)?
                .checked_add(row)
        };
        let row = [true, false]
            .into_iter()
            .filter_map(|aligned| self.samples.row_len(count, aligned))
            .find(|&row| needs(row).is_some_and(|n| n <= avail))
            .ok_or_else(|| truncated(name))?;
        let stride = row + self.line_padding;

        let max = self.samples.max();
        let color = table(max, self.transfer);
        let alpha = table(max, Transfer::Plain);
        let mut rgba = Vec::with_capacity(self.w * self.h * 4);
        let mut samples = Vec::with_capacity(count);
        for y in 0..self.h {
            let start = self.offset + y * stride;
            self.samples
                .unpack(&self.data[start..start + row], count, &mut samples);
            for px in samples.chunks_exact(self.order.count()) {
                let c = |i: usize| color[usize::from(px[i])];
                let (r, g, b, a) = match self.order {
                    Order::Gray => (c(0), c(0), c(0), 255),
                    Order::Rgb => (c(0), c(1), c(2), 255),
                    Order::Rgba => (c(0), c(1), c(2), alpha[usize::from(px[3])]),
                    Order::Abgr => (c(3), c(2), c(1), alpha[usize::from(px[0])]),
                };
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
        Ok(rgba)
    }
}

/// 把解出来的像素与说明装成结果。
fn finish(name: &'static str, w: usize, h: usize, rgba: &[u8], notes: Vec<String>) -> Decoded {
    let mut decoded = Decoded::still(name, Bitmap::from_rgba8(w, h, rgba));
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    decoded
}

// ───────────────────────────── DPX ─────────────────────────────

/// 文件信息头占 768 字节，随后是图像信息头：朝向、元素个数、宽、高，再是至多 8 个、每个 72 字节的图像元素。
const DPX_IMAGE_INFO: usize = 768;
const DPX_ELEMENTS: usize = 780;
const DPX_ELEMENT_LEN: usize = 72;

fn dpx(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "DPX";
    let big = data.starts_with(DPX_BIG);
    let u16_at = |at: usize| -> Result<u16, Error> {
        let bytes: [u8; 2] = data
            .get(at..at + 2)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| truncated(NAME))?;
        Ok(if big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        })
    };
    let u32_at = |at: usize| -> Result<usize, Error> {
        let bytes: [u8; 4] = data
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| truncated(NAME))?;
        let v = if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        };
        usize::try_from(v).map_err(|_| bad(NAME, tr("数值太大")))
    };

    let orientation = u16_at(DPX_IMAGE_INFO)?;
    let elements = usize::from(u16_at(DPX_IMAGE_INFO + 2)?);
    let (w, h) = (u32_at(DPX_IMAGE_INFO + 4)?, u32_at(DPX_IMAGE_INFO + 8)?);
    if !(1..=8).contains(&elements) {
        return Err(bad(
            NAME,
            tr_fmt!("图像元素的个数不对：{elements}", elements = elements),
        ));
    }
    check_size(w, h)?;

    // 第一个图像元素
    let e = DPX_ELEMENTS;
    if data.len() < e + DPX_ELEMENT_LEN {
        return Err(truncated(NAME));
    }
    let (sign, descriptor, transfer, bits) = (u32_at(e)?, data[e + 20], data[e + 21], data[e + 23]);
    let (packing, encoding) = (u16_at(e + 24)?, u16_at(e + 26)?);
    let (element_offset, line_padding) = (u32_at(e + 28)?, u32_at(e + 32)?);

    let order = match descriptor {
        // 亮度，或“用户定义”的单个分量
        0 | 6 => Order::Gray,
        50 => Order::Rgb,
        51 => Order::Rgba,
        52 => Order::Abgr,
        1..=4 => return Err(bad(NAME, tr("分平面存的（每个通道一个图像元素）暂不支持"))),
        100..=103 => return Err(bad(NAME, tr("YCbCr 色彩的暂不支持"))),
        other => {
            return Err(bad(
                NAME,
                tr_fmt!("不支持的像素类型（{other}）", other = other),
            ))
        }
    };
    if sign != 0 {
        return Err(bad(NAME, tr("不支持有符号的样本")));
    }
    if encoding != 0 {
        return Err(bad(NAME, tr("不支持 RLE 压缩的")));
    }
    let packing = match packing {
        0 => Packing::Plain,
        1 => Packing::FilledA,
        2 => Packing::FilledB,
        other => {
            return Err(bad(
                NAME,
                tr_fmt!("不认识的排列方式（{other}）", other = other),
            ))
        }
    };
    let samples = Samples::new(NAME, u32::from(bits), packing, big)?;
    let transfer = match transfer {
        1 | 3 => Transfer::Log,
        2 => Transfer::Linear,
        _ => Transfer::Plain,
    };
    // 元素自己的偏移没填（0 或全 1）就用文件头里的
    let offset = match element_offset {
        0 | 0xFFFF_FFFF => u32_at(4)?,
        at => at,
    };

    let rgba = Raster {
        data,
        offset,
        w,
        h,
        order,
        samples,
        line_padding,
        transfer,
    }
    .read(NAME)?;

    let mut notes = transfer_note(transfer);
    if elements > 1 {
        notes.push(trn!(
            elements - 1,
            "文件里还有 {count} 个图像元素，只显示了第一个",
            count = elements - 1
        ));
    }
    if orientation != 0 {
        notes.push(tr_fmt!(
            "文件头标着朝向 {orientation}，没有按它摆正",
            orientation = orientation
        ));
    }
    Ok(finish(NAME, w, h, &rgba, notes))
}

/// 数值被转换过的，要告诉用户。
fn transfer_note(transfer: Transfer) -> Vec<String> {
    match transfer {
        Transfer::Plain => Vec::new(),
        Transfer::Linear => vec![tr("线性光，已转成屏幕色").to_string()],
        Transfer::Log => vec![tr("对数编码，已转成屏幕色").to_string()],
    }
}

// ───────────────────────────── Cineon ─────────────────────────────

/// Cineon 的头：文件信息 192 字节；随后的图像信息里，朝向与通道数各一个字节，
/// 通道信息每个 28 字节（位数在第 2 个字节，宽、高紧跟在后面各四个字节）；
/// 图像数据格式信息从 680 起：交错方式、排列方式、有无符号、正负片各一个字节，然后是行尾填充。
const CINEON_CHANNELS: usize = 196;
const CINEON_CHANNEL_LEN: usize = 28;
const CINEON_FORMAT: usize = 680;

fn cineon(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "Cineon";
    if data.len() < CINEON_FORMAT + 8 {
        return Err(truncated(NAME));
    }
    let u32_at = |at: usize| -> Result<usize, Error> {
        let bytes: [u8; 4] = data
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| truncated(NAME))?;
        usize::try_from(u32::from_be_bytes(bytes)).map_err(|_| bad(NAME, tr("数值太大")))
    };

    let (orientation, channels) = (data[192], usize::from(data[193]));
    // 单通道是灰度；三通道按红绿蓝：有的写入程序不填通道的编号，所以不看编号
    let order = match channels {
        1 => Order::Gray,
        3 => Order::Rgb,
        other => return Err(bad(NAME, tr_fmt!("不支持 {other} 个通道的", other = other))),
    };
    let channel = |i: usize| -> Result<(u32, usize, usize), Error> {
        let at = CINEON_CHANNELS + CINEON_CHANNEL_LEN * i;
        Ok((u32::from(data[at + 2]), u32_at(at + 4)?, u32_at(at + 8)?))
    };
    let (bits, w, h) = channel(0)?;
    for i in 1..channels {
        if channel(i)? != (bits, w, h) {
            return Err(bad(NAME, tr("各通道的位数或尺寸不一样")));
        }
    }
    check_size(w, h)?;

    let (interleave, packing, sign) = (
        data[CINEON_FORMAT],
        data[CINEON_FORMAT + 1],
        data[CINEON_FORMAT + 2],
    );
    if interleave != 0 {
        return Err(bad(NAME, tr("不支持行交错与通道交错的，只认像素交错的")));
    }
    if sign != 0 {
        return Err(bad(NAME, tr("不支持有符号的样本")));
    }
    // 排列方式：5 与 6 是 32 位字的左端、右端对齐，3 与 4 是 16 位的左端、右端对齐
    let packing = match (bits, packing) {
        (8 | 16, _) => Packing::Plain,
        (10, 5) | (12, 3) => Packing::FilledA,
        (10, 6) | (12, 4) => Packing::FilledB,
        (10 | 12, other) => {
            return Err(bad(
                NAME,
                tr_fmt!("不支持这种排列方式（{other}）", other = other),
            ))
        }
        _ => Packing::Plain,
    };
    let samples = Samples::new(NAME, bits, packing, true)?;

    let rgba = Raster {
        data,
        offset: u32_at(4)?,
        w,
        h,
        order,
        samples,
        line_padding: u32_at(CINEON_FORMAT + 4)?,
        transfer: Transfer::Log,
    }
    .read(NAME)?;

    let mut notes = transfer_note(Transfer::Log);
    if orientation != 0 {
        notes.push(tr_fmt!(
            "文件头标着朝向 {orientation}，没有按它摆正",
            orientation = orientation
        ));
    }
    Ok(finish(NAME, w, h, &rgba, notes))
}

#[cfg(test)]
mod real;
#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;
