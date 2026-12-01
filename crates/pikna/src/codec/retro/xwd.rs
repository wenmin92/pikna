//! XWD：X Window System 的屏幕截图（`xwd` 命令写的），Linux 与各种 Unix 上的老牌截图格式。
//!
//! 头是 25 个 32 位整数（版本 7），后面是窗口名、颜色表（每项 12 字节：像素值、红、绿、蓝各 16 位、两个标志字节）、
//! 像素。头里的整数按文件自己的字节序存（几乎都是大端，用第二个整数“版本 7”来判断），像素的字节序另由 `byte_order`
//! 说了算（X 服务器写出来的常是小端）。
//!
//! 认得的：ZPixmap（每像素 1、4、8、16、24、32 位）与 XYBitmap / XYPixmap（一个个位平面，`xwd -xy` 写的）。
//! 视觉类别是 StaticGray、GrayScale、StaticColor、PseudoColor 的，像素值要去颜色表里查；
//! TrueColor 与 DirectColor 的，按头里的三个掩码从像素值里取出红、绿、蓝。

use std::collections::HashMap;

use super::{bad, finish, truncated};
use crate::codec::{check_size, Decoded, Error};
use crate::i18n::{tr, tr_fmt};

const NAME: &str = "XWD";

/// 版本 7 的头：25 个 32 位整数。
const HEADER: usize = 100;

/// 文件头里的整数是不是小端：第二个整数是版本 7，写成哪种字节序一看便知；都不是就不是 XWD。
fn little_endian(data: &[u8]) -> Option<bool> {
    match data.get(4..8)? {
        [0, 0, 0, 7] => Some(false),
        [7, 0, 0, 0] => Some(true),
        _ => None,
    }
}

/// 头里第 `index` 个 32 位整数。
fn field(data: &[u8], little: bool, index: usize) -> Option<usize> {
    let bytes: [u8; 4] = data.get(index * 4..index * 4 + 4)?.try_into().ok()?;
    let value = if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    };
    usize::try_from(value).ok()
}

/// 头的长度够、像素格式在 0 到 2 之内、色深在 1 到 32 之内，才当作 XWD。
pub fn is_xwd(data: &[u8]) -> bool {
    let Some(little) = little_endian(data) else {
        return false;
    };
    let f = |index| field(data, little, index);
    data.len() >= HEADER
        && f(0).is_some_and(|size| size >= HEADER)
        && f(2).is_some_and(|format| format <= 2)
        && f(3).is_some_and(|depth| (1..=32).contains(&depth))
}

/// 一个掩码取出来的通道，换算成 0 到 255。
fn channel(pixel: usize, mask: usize) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = (mask >> shift).count_ones();
    let value = (pixel & mask) >> shift;
    let top = (1usize << bits) - 1;
    if bits >= 8 {
        (value >> (bits - 8)) as u8
    } else {
        (value * 255 / top) as u8
    }
}

/// 头里与取像素有关的字段。
struct Layout {
    w: usize,
    h: usize,
    depth: usize,
    bits_per_pixel: usize,
    bytes_per_line: usize,
    /// 字节序与位序：真表示高位在前。
    msb_bytes: bool,
    msb_bits: bool,
    /// XYBitmap 与 XYPixmap 里一个单元的位数。
    unit: usize,
}

impl Layout {
    /// ZPixmap 里第 `x` 个像素的值：一行 `row` 字节。
    fn chunky(&self, row: &[u8], x: usize) -> usize {
        let bpp = self.bits_per_pixel;
        if bpp < 8 {
            // 同一个字节里先出场的像素在高位还是低位：1 位的看位序，4 位的看字节序（Xlib 的 XGetPixel 就是这样取的）
            let high_first = if bpp == 1 {
                self.msb_bits
            } else {
                self.msb_bytes
            };
            let bit = x * bpp;
            let shift = if high_first {
                8 - bpp - bit % 8
            } else {
                bit % 8
            };
            return usize::from(row[bit / 8] >> shift) & ((1 << bpp) - 1);
        }
        let bytes = &row[x * bpp / 8..][..bpp / 8];
        if self.msb_bytes {
            bytes.iter().fold(0, |v, &b| v << 8 | usize::from(b))
        } else {
            bytes.iter().rev().fold(0, |v, &b| v << 8 | usize::from(b))
        }
    }

    /// 位平面里第 `x` 位：先找到它在哪个单元里，再按字节序与位序找到那个字节与那一位。
    fn plane_bit(&self, row: &[u8], x: usize) -> usize {
        let unit_bytes = self.unit / 8;
        let unit_start = x / self.unit * unit_bytes;
        let in_unit = x % self.unit;
        let from_low = if self.msb_bits {
            self.unit - 1 - in_unit
        } else {
            in_unit
        };
        let byte = if self.msb_bytes {
            unit_bytes - 1 - from_low / 8
        } else {
            from_low / 8
        };
        usize::from(row[unit_start + byte] >> (from_low % 8)) & 1
    }
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let little = little_endian(data).ok_or(Error::Unrecognized)?;
    let f = |index| field(data, little, index).ok_or_else(|| truncated(NAME));
    let (header_size, format) = (f(0)?, f(2)?);
    let layout = Layout {
        depth: f(3)?,
        w: f(4)?,
        h: f(5)?,
        msb_bytes: f(7)? == 1,
        unit: f(8)?,
        msb_bits: f(9)? == 1,
        bits_per_pixel: f(11)?,
        bytes_per_line: f(12)?,
    };
    let (class, masks, ncolors) = (f(13)?, [f(14)?, f(15)?, f(16)?], f(19)?);
    let (w, h) = (layout.w, layout.h);
    check_size(w, h)?;

    // 颜色表在头（连同窗口名）之后，像素在颜色表之后
    let table_end = ncolors
        .checked_mul(12)
        .and_then(|n| n.checked_add(header_size))
        .ok_or_else(|| bad(NAME, tr("头里的数太大")))?;
    let table = data
        .get(header_size.min(table_end)..table_end)
        .ok_or_else(|| truncated(NAME))?;
    let body = data.get(table_end..).ok_or_else(|| truncated(NAME))?;

    let bpl = layout.bytes_per_line;
    // 位平面的数目，以及一行至少要有多少字节
    let (planes, row_needed) = match format {
        2 => {
            if !matches!(layout.bits_per_pixel, 1 | 4 | 8 | 16 | 24 | 32) {
                return Err(bad(
                    NAME,
                    tr_fmt!("不支持每像素 {} 位", layout.bits_per_pixel),
                ));
            }
            (1, (w * layout.bits_per_pixel).div_ceil(8))
        }
        _ => {
            if !matches!(layout.unit, 8 | 16 | 32) {
                return Err(bad(NAME, tr_fmt!("不认识的位图单元 {} 位", layout.unit)));
            }
            let planes = if format == 0 { 1 } else { layout.depth };
            (planes, w.div_ceil(layout.unit) * (layout.unit / 8))
        }
    };
    if bpl < row_needed {
        return Err(bad(NAME, tr("每行的字节数不对")));
    }
    let plane_bytes = bpl
        .checked_mul(h)
        .ok_or_else(|| bad(NAME, tr("尺寸太大")))?;
    let total = plane_bytes
        .checked_mul(planes)
        .ok_or_else(|| bad(NAME, tr("尺寸太大")))?;
    let pixels = body.get(..total).ok_or_else(|| truncated(NAME))?;

    // 像素值怎么变成颜色
    let palette: HashMap<usize, [u8; 3]> = table
        .chunks_exact(12)
        .map(|entry| {
            let pair = |at: usize| [entry[at], entry[at + 1]];
            let word = |at: usize| {
                usize::from(if little {
                    u16::from_le_bytes(pair(at))
                } else {
                    u16::from_be_bytes(pair(at))
                }) >> 8
            };
            let pixel = usize::try_from(if little {
                u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]])
            } else {
                u32::from_be_bytes([entry[0], entry[1], entry[2], entry[3]])
            })
            .unwrap_or(usize::MAX);
            (pixel, [word(4) as u8, word(6) as u8, word(8) as u8])
        })
        .collect();
    let direct = matches!(class, 4 | 5);
    if direct && masks.iter().all(|&m| m == 0) {
        return Err(bad(NAME, tr("TrueColor 的图没有颜色掩码")));
    }
    let top = (1usize << layout.depth.min(16)) - 1;
    let color = |value: usize| -> [u8; 3] {
        if direct {
            [
                channel(value, masks[0]),
                channel(value, masks[1]),
                channel(value, masks[2]),
            ]
        } else if let Some(&rgb) = palette.get(&value) {
            rgb
        } else {
            // 颜色表里没有的像素值：当作灰度
            let gray = (value.min(top) * 255 / top.max(1)) as u8;
            [gray, gray, gray]
        }
    };

    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let value = if format == 2 {
                layout.chunky(&pixels[y * bpl..(y + 1) * bpl], x)
            } else {
                // 最高位的平面排在最前面
                (0..planes).fold(0, |v, p| {
                    let row = &pixels[p * plane_bytes + y * bpl..][..bpl];
                    v << 1 | layout.plane_bit(row, x)
                })
            };
            let [r, g, b] = color(value);
            rgba.extend([r, g, b, 255]);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}
