//! PVRTC（第一代）：PowerVR 显卡（iPhone、iPad 与不少安卓机）的贴图压缩，每像素 4 位或 2 位，有损。
//!
//! 数据是一串“字”，每个 8 字节：32 位的调制数据，加 32 位的颜色数据（都是小端）。4 位的字管 4×4 个像素，
//! 2 位的字管 8×4 个。字不是各自独立解的：
//!
//! * 颜色数据里只有两种颜色，A 与 B（红绿蓝各五位，透明度四位；每种有“不透明”与“半透明”两种写法，
//!   标志位说了算）。它们是整张图里的低分辨率图像，每个字出一个点，落在这个字中央的那个像素上，
//!   其余像素的 A、B 靠周围四个字的颜色双线性放大得来。所以一个像素的颜色要看四个字，
//!   最外面一圈的字与对边的字相邻（图像是环绕的）。
//! * 调制数据说每个像素在 A 与 B 之间取多少，从 0（全是 A）到 8（全是 B）。4 位的字每像素两位；
//!   2 位的字有两种写法，一种每像素一位（只取 A 或 B），一种是棋盘格——只存一半像素，另一半由左右上下的邻居取平均。
//!   4 位的字里还有一种“透明穿透”的写法，那样的像素透明度归零。
//! * 字在文件里不是按行排的，而是按 Morton 序（Z 序），所以边长得是 2 的幂；不到最小尺寸
//!   （4 位的 8×8、2 位的 16×8，也就是每个方向两个字）的图，数据按补到最小尺寸排，解完再裁。
//!
//! 算法照 PowerVR SDK 的参考解码器（`PVRTDecompress.cpp`，MIT 许可）。

use crate::i18n::tr_fmt;

/// 一个字的字节数。
const WORD: usize = 8;

/// 调制值超过它，就是“透明穿透”的像素：减去它再用，透明度为 0。
const PUNCH: i32 = 10;

/// 存下来的两位值对应的调制值。
const STEPS: [u8; 4] = [0, 3, 5, 8];

/// 4 位的字的另一种写法里，两位值对应的调制值：有一个是透明穿透的（14 就是 4 加上穿透的标记）。
const STEPS_PUNCH: [u8; 4] = [0, 4, 14, 8];

/// 2 位的字里，没存的像素（棋盘格的另一半）怎么由邻居算。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Blend {
    /// 每个像素的值都是存下来的。
    Stored,
    /// 左右上下四个邻居取平均。
    Both,
    /// 只取左右。
    Horizontal,
    /// 只取上下。
    Vertical,
}

/// 解开的一个字。
struct Word {
    /// 颜色 A 与 B：红、绿、蓝各 5 位，透明度 4 位。
    a: [u8; 4],
    b: [u8; 4],
    /// 每个像素的调制值，先排一行再排下一行；4 位的字只用前 16 个。
    /// 棋盘格里没存的像素，这里是空的，要由 [`Blend`] 说的邻居算。
    mods: [u8; 32],
    blend: Blend,
}

/// 颜色 A（颜色数据的低 16 位）：最高位为 1 是不透明的 RGB 5-5-4（最低位被调制模式占了），
/// 否则是半透明的 ARGB 3-4-4-3。
fn color_a(color: u32) -> [u8; 4] {
    // 把 4 位的值放大到 5 位：高位补在最低位上
    let five = |v: u32| (v << 1 | v >> 3) as u8;
    if color & 0x8000 != 0 {
        [
            (color >> 10 & 0x1F) as u8,
            (color >> 5 & 0x1F) as u8,
            five(color >> 1 & 0xF),
            15,
        ]
    } else {
        let b = color >> 1 & 0x7;
        [
            five(color >> 8 & 0xF),
            five(color >> 4 & 0xF),
            (b << 2 | b >> 1) as u8,
            // 三位的透明度放大到四位，最低位补 0
            (color >> 12 & 0x7) as u8 * 2,
        ]
    }
}

/// 颜色 B（颜色数据的高 16 位）：最高位为 1 是不透明的 RGB 5-5-5，否则是半透明的 ARGB 3-4-4-4。
fn color_b(color: u32) -> [u8; 4] {
    let five = |v: u32| (v << 1 | v >> 3) as u8;
    if color & 0x8000_0000 != 0 {
        [
            (color >> 26 & 0x1F) as u8,
            (color >> 21 & 0x1F) as u8,
            (color >> 16 & 0x1F) as u8,
            15,
        ]
    } else {
        [
            five(color >> 24 & 0xF),
            five(color >> 20 & 0xF),
            five(color >> 16 & 0xF),
            (color >> 28 & 0x7) as u8 * 2,
        ]
    }
}

impl Word {
    /// 从文件里的 8 个字节读一个字。
    fn read(bytes: &[u8], two_bpp: bool) -> Word {
        let bits = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let color = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        // 颜色数据的最低位：调制数据用哪种写法
        let alternate = color & 1 != 0;
        let mut mods = [0; 32];
        let mut blend = Blend::Stored;
        if !two_bpp {
            let steps = if alternate { STEPS_PUNCH } else { STEPS };
            for (n, m) in mods.iter_mut().take(16).enumerate() {
                *m = steps[(bits >> (2 * n) & 3) as usize];
            }
        } else if !alternate {
            // 每个像素一位：0 取 A，1 取 B
            for (n, m) in mods.iter_mut().enumerate() {
                *m = if bits >> n & 1 != 0 { 8 } else { 0 };
            }
        } else {
            let mut bits = bits;
            // 最低位为 1：只用左右或只用上下，由中间那个存下来的值（第十一个）的低位定；
            // 那一位被占了，它的两位就按“高位复制到低位”处理
            if bits & 1 != 0 {
                blend = if bits & 1 << 20 != 0 {
                    Blend::Vertical
                } else {
                    Blend::Horizontal
                };
                if bits & 1 << 21 != 0 {
                    bits |= 1 << 20;
                } else {
                    bits &= !(1 << 20);
                }
            } else {
                blend = Blend::Both;
            }
            // 第一个存下来的值的低位被模式标志占了，同样按高位复制到低位处理
            if bits & 2 != 0 {
                bits |= 1;
            } else {
                bits &= !1;
            }
            // 只存了一半像素：横纵坐标之和为偶数的那些，先排的是上面的行
            let mut stored = 0;
            for y in 0..4 {
                for x in 0..8 {
                    if (x ^ y) & 1 == 0 {
                        mods[y * 8 + x] = STEPS[(bits >> (2 * stored) & 3) as usize];
                        stored += 1;
                    }
                }
            }
        }
        Word {
            a: color_a(color),
            b: color_b(color),
            mods,
            blend,
        }
    }
}

/// 字的序号：Morton 序，纵坐标的第 i 位放在第 2i 位，横坐标的第 i 位放在第 2i+1 位，
/// 短的那条边用完之后，长的那条边剩下的高位接在后面。`cols` 与 `rows` 都是 2 的幂。
fn morton(cols: usize, rows: usize, x: usize, y: usize) -> usize {
    let low = cols.min(rows).trailing_zeros();
    let mut index = 0;
    for i in 0..low {
        index |= (y >> i & 1) << (2 * i);
        index |= (x >> i & 1) << (2 * i + 1);
    }
    let rest = if rows < cols { x } else { y };
    index | (rest >> low) << (2 * low)
}

/// 数据里实际的图像尺寸：不到最小尺寸的，补到最小尺寸。
pub(super) fn stored(w: usize, h: usize, two_bpp: bool) -> (usize, usize) {
    (w.max(if two_bpp { 16 } else { 8 }), h.max(8))
}

/// 一张 `w`×`h` 的图的数据有多少字节。
pub(super) fn data_len(w: usize, h: usize, two_bpp: bool) -> usize {
    let (w, h) = stored(w, h, two_bpp);
    w * h / if two_bpp { 4 } else { 2 }
}

/// 字是按 Morton 序排的，补齐之后的边长必须是 2 的幂，否则没法定位。
pub(super) fn check(w: usize, h: usize, two_bpp: bool) -> Result<(), String> {
    let (sw, sh) = stored(w, h, two_bpp);
    if sw.is_power_of_two() && sh.is_power_of_two() {
        Ok(())
    } else {
        Err(tr_fmt!(
            "PVRTC 的边长必须是 2 的幂（这张是 {w}×{h}），暂不支持",
            w = w,
            h = h
        ))
    }
}

/// 整张图的字。
struct Grid {
    words: Vec<Word>,
    cols: usize,
    rows: usize,
    two_bpp: bool,
}

impl Grid {
    /// 一个字管几个像素宽。
    fn word_w(&self) -> usize {
        if self.two_bpp {
            8
        } else {
            4
        }
    }

    /// 第 (x, y) 个字，超出的环绕回去。
    fn word(&self, x: usize, y: usize) -> &Word {
        &self.words[y % self.rows * self.cols + x % self.cols]
    }

    /// 四个字的同一个通道，按 `xa`、`ya` 双线性放大后的值（放大到 0..=255）。
    /// `xa` 是像素离左边那个字的中心有几个像素（0 到字宽减 1），`ya` 同理；通道 3 是透明度，只有 4 位。
    fn upscale(&self, corners: [[u8; 4]; 4], xa: usize, ya: usize) -> [i32; 4] {
        let width = self.word_w() as i32;
        let (xa, ya) = (xa as i32, ya as i32);
        let mut out = [0; 4];
        for (c, value) in out.iter_mut().enumerate() {
            let [p, q, r, s] = corners.map(|corner| i32::from(corner[c]));
            let top = width * p + xa * (q - p);
            let bottom = width * r + xa * (s - r);
            // 乘上总权重（字宽乘 4）之后的值，再除回去，顺便把 5 位（透明度是 4 位）放大到 8 位
            let v = 4 * top + ya * (bottom - top);
            *value = match (c, self.two_bpp) {
                (3, true) => (v >> 5) + (v >> 1),
                (3, false) => (v >> 4) + v,
                (_, true) => (v >> 7) + (v >> 2),
                (_, false) => (v >> 6) + (v >> 1),
            };
        }
        out
    }

    /// 图像里 (x, y) 这个像素的调制值（0..=8，或者加了 10 的“透明穿透”）。
    fn modulation(&self, x: usize, y: usize) -> i32 {
        let w = self.word_w();
        let word = self.word(x / w, y / 4);
        let (u, v) = (x % w, y % 4);
        // 没存的像素（棋盘格的另一半）：邻居一定是存了的（横纵坐标之和是偶数）；字与字之间连续，图像边上环绕
        let missing = (u ^ v) & 1 != 0;
        let (full_w, full_h) = (self.cols * w, self.rows * 4);
        let at = |x: usize, y: usize| {
            let word = self.word(x / w, y / 4);
            i32::from(word.mods[y % 4 * w + x % w])
        };
        let (left, right) = ((x + full_w - 1) % full_w, (x + 1) % full_w);
        let (up, down) = ((y + full_h - 1) % full_h, (y + 1) % full_h);
        match word.blend {
            Blend::Both if missing => {
                (at(x, up) + at(x, down) + at(left, y) + at(right, y) + 2) / 4
            }
            Blend::Horizontal if missing => (at(left, y) + at(right, y) + 1) / 2,
            Blend::Vertical if missing => (at(x, up) + at(x, down) + 1) / 2,
            Blend::Stored | Blend::Both | Blend::Horizontal | Blend::Vertical => at(x, y),
        }
    }

    /// 图像里 (x, y) 这个像素：直通透明度的 RGBA。
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let w = self.word_w();
        let (wx, u) = (x / w, x % w);
        let (wy, v) = (y / 4, y % 4);
        // 字中心是字里第 w/2 列、第 2 行的像素。像素在中心的右（下）边，就夹在这个字与下一个字之间，
        // 否则夹在上一个字与这个字之间
        let (left, xa) = if u >= w / 2 {
            (wx, u - w / 2)
        } else {
            (wx + self.cols - 1, u + w / 2)
        };
        let (top, ya) = if v >= 2 {
            (wy, v - 2)
        } else {
            (wy + self.rows - 1, v + 2)
        };
        let corners = [
            self.word(left, top),
            self.word(left + 1, top),
            self.word(left, top + 1),
            self.word(left + 1, top + 1),
        ];
        let a = self.upscale(corners.map(|word| word.a), xa, ya);
        let b = self.upscale(corners.map(|word| word.b), xa, ya);
        let m = self.modulation(x, y);
        let (m, punch) = if m > PUNCH {
            (m - PUNCH, true)
        } else {
            (m, false)
        };
        let mix = |c: usize| ((a[c] * (8 - m) + b[c] * m) / 8) as u8;
        [mix(0), mix(1), mix(2), if punch { 0 } else { mix(3) }]
    }
}

/// 整张图，摆成直通透明度的 RGBA8；数据不够，或者补齐后的边长不是 2 的幂，就是 `None`。
pub(super) fn rgba(w: usize, h: usize, two_bpp: bool, body: &[u8]) -> Option<Vec<u8>> {
    let (sw, sh) = stored(w, h, two_bpp);
    if !(sw.is_power_of_two() && sh.is_power_of_two()) {
        return None;
    }
    let word_w = if two_bpp { 8 } else { 4 };
    let (cols, rows) = (sw / word_w, sh / 4);
    let data = body.get(..cols * rows * WORD)?;
    let words = (0..cols * rows)
        .map(|n| {
            let at = morton(cols, rows, n % cols, n / cols) * WORD;
            Word::read(&data[at..at + WORD], two_bpp)
        })
        .collect();
    let grid = Grid {
        words,
        cols,
        rows,
        two_bpp,
    };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            rgba.extend(grid.pixel(x, y));
        }
    }
    Some(rgba)
}

#[cfg(test)]
mod tests;
