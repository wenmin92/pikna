//! ETC1、ETC2 与 EAC：移动 GPU 常用的块压缩，每块 4×4 像素、64 或 128 位（OpenGL ES 3.0 与 Vulkan 都要求支持）。
//!
//! 位布局与公式见 Khronos《Data Format Specification》第 22 章，这里照着写，没有参考别人的解码器代码。
//!
//! * **RGB 块**（ETC1，ETC2 的 RGB，ETC2 的 RGB 加 1 位透明度），8 字节：块切成两个 2×4（左右）或 4×2（上下）的半块，
//!   各有一个基色与一张 8 选 1 的亮度修正表，每个像素用 2 位下标选一个修正值，同时加到基色的三个通道上。
//!   ETC1 的两个基色有两种写法：各 4 位；或第一个 5 位、第二个是它加一个 3 位有符号差。ETC2 把差分写法里
//!   本来“溢出”（基色加差落到 0 到 31 之外）的组合借来表示另外三种模式：T 与 H（每块一个四色的调色板）、
//!   planar（三个角的颜色做双线性渐变）。
//! * **EAC**（单通道，11 位，或 RGBA 块里透明度的 8 位），8 字节：基值加上“修正值 × 倍数”，
//!   16 个像素各有 3 位下标选修正值。双通道（RG11）是两个单通道块。
//!
//! 一块里的像素下标按列排（先竖着数），所以第 `i` 个像素（按行排，`x = i % 4`，`y = i / 4`）的下标序号是 `x * 4 + y`。

use super::super::dds::{normal_z, quad_rgba};

/// 一种 ETC 或 EAC 格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Etc {
    /// ETC1 与 ETC2 的 RGB（不透明）。
    Rgb,
    /// ETC2 的 RGB 加 1 位透明度：每个像素要么不透明，要么全透明。
    Rgba1,
    /// ETC2 的 RGB 加 EAC 的 8 位透明度（16 字节：透明度块在前，颜色块在后）。
    Rgba8,
    /// EAC 的单通道，当作灰度显示。
    R11 { signed: bool },
    /// EAC 的双通道（法线贴图）：第三个通道由单位长度还原。
    Rg11 { signed: bool },
}

impl Etc {
    /// 一块占几个字节。
    pub(super) fn bytes(self) -> usize {
        match self {
            Etc::Rgb | Etc::Rgba1 | Etc::R11 { .. } => 8,
            Etc::Rgba8 | Etc::Rg11 { .. } => 16,
        }
    }

    /// 整张图，摆成直通透明度的 RGBA8；数据不够就是 `None`。
    pub(super) fn rgba(self, w: usize, h: usize, body: &[u8]) -> Option<Vec<u8>> {
        quad_rgba(w, h, self.bytes(), body, |block| self.texels(block))
    }

    /// 一块解出来的 16 个像素（按行排）。
    fn texels(self, block: &[u8]) -> [[u8; 4]; 16] {
        match self {
            Etc::Rgb => rgb(block, false),
            Etc::Rgba1 => rgb(block, true),
            Etc::Rgba8 => {
                let alpha = eac(block, Eac::Alpha);
                let mut texels = rgb(&block[8..], false);
                for (t, a) in texels.iter_mut().zip(alpha) {
                    t[3] = a as u8;
                }
                texels
            }
            Etc::R11 { signed } => eac(block, Eac::eleven(signed)).map(|v| {
                let g = byte(v, signed);
                [g, g, g, 255]
            }),
            Etc::Rg11 { signed } => {
                let mode = Eac::eleven(signed);
                let (x, y) = (eac(block, mode), eac(&block[8..], mode));
                std::array::from_fn(|i| {
                    let (x, y) = (byte(x[i], signed), byte(y[i], signed));
                    [x, y, normal_z(x, y), 255]
                })
            }
        }
    }
}

/// ETC1/ETC2 的亮度修正表：每行是 `[小, 大]`，下标 `msb lsb` 为 `00`、`01`、`10`、`11` 的像素依次加
/// `+小`、`+大`、`−小`、`−大`。
const MODIFIERS: [[i32; 2]; 8] = [
    [2, 8],
    [5, 17],
    [9, 29],
    [13, 42],
    [18, 60],
    [24, 80],
    [33, 106],
    [47, 183],
];

/// T 与 H 模式里，调色板上的颜色离基色的距离。
const DISTANCES: [i32; 8] = [3, 6, 11, 16, 23, 32, 41, 64];

/// 4 位的颜色通道放大到 8 位（高低位重复，满值恰好是 255）。
fn four(v: u8) -> i32 {
    i32::from(v) * 17
}

/// 5 位放大到 8 位。
fn five(v: i32) -> i32 {
    v << 3 | v >> 2
}

/// 3 位的有符号数（补码）。
fn signed3(v: u8) -> i32 {
    i32::from(v & 7 ^ 4) - 4
}

fn clamp(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// 基色加上同一个修正量，三个通道各自夹在 0 到 255 之间。
fn shifted(color: [i32; 3], by: i32) -> [u8; 4] {
    [
        clamp(color[0] + by),
        clamp(color[1] + by),
        clamp(color[2] + by),
        255,
    ]
}

/// ETC1、ETC2 的 RGB 块（8 字节）的 16 个像素。`punch` 是带 1 位透明度的版本。
fn rgb(block: &[u8], punch: bool) -> [[u8; 4]; 16] {
    let indices = u32::from_be_bytes([block[4], block[5], block[6], block[7]]);
    // 第 i 个像素（按行排）的 2 位下标：高位在 indices 的高半，低位在低半
    let index = |i: usize| {
        let k = i % 4 * 4 + i / 4;
        ((indices >> (k + 16) & 1) << 1 | indices >> k & 1) as usize
    };
    let flip = block[3] & 1 != 0;
    // 第 33 位：ETC1 里是“差分”，带透明度的版本里是“不透明”
    let flag = block[3] & 2 != 0;
    let opaque = !punch || flag;
    // 不透明时，所有像素都有颜色；带透明度的版本里，下标 2（`10`）是全透明
    let hole = |n: usize| !opaque && n == 2;

    if !punch && !flag {
        // 个别模式：两个 4 位基色
        let first = [0, 1, 2].map(|c| four(block[c] >> 4));
        let second = [0, 1, 2].map(|c| four(block[c] & 15));
        return halves(block, flip, [first, second], opaque, index);
    }
    // 差分模式：第一个基色 5 位，第二个是它加上有符号差；加出界的组合在 ETC2 里另有用途
    let base = [0, 1, 2].map(|c| i32::from(block[c] >> 3));
    let sum = [0, 1, 2].map(|c| base[c] + signed3(block[c]));
    let outside = |c: usize| !(0..32).contains(&sum[c]);
    if outside(0) {
        t_mode(block, hole, index)
    } else if outside(1) {
        h_mode(block, hole, index)
    } else if outside(2) {
        planar(block)
    } else {
        let first = base.map(five);
        let second = sum.map(five);
        halves(block, flip, [first, second], opaque, index)
    }
}

/// 两个半块（个别与差分模式）：各用各的基色与修正表。
fn halves(
    block: &[u8],
    flip: bool,
    base: [[i32; 3]; 2],
    opaque: bool,
    index: impl Fn(usize) -> usize,
) -> [[u8; 4]; 16] {
    let tables = [usize::from(block[3] >> 5), usize::from(block[3] >> 2 & 7)];
    std::array::from_fn(|i| {
        let (x, y) = (i % 4, i / 4);
        // 翻转位为 0 时左右分，为 1 时上下分
        let half = usize::from(if flip { y >= 2 } else { x >= 2 });
        let [small, large] = MODIFIERS[tables[half]];
        let n = index(i);
        if !opaque && n == 2 {
            return [0; 4];
        }
        let modifier = match n {
            0 if opaque => small,
            0 => 0,
            1 => large,
            2 => -small,
            _ => -large,
        };
        shifted(base[half], modifier)
    })
}

/// T 模式：一个基色，加上另一个基色及它加减一个距离，共四种颜色，像素的下标直接选其中一种。
fn t_mode(
    block: &[u8],
    hole: impl Fn(usize) -> bool,
    index: impl Fn(usize) -> usize,
) -> [[u8; 4]; 16] {
    let (b0, b1, b2, b3) = (block[0], block[1], block[2], block[3]);
    let first = [
        four((b0 >> 3 & 3) << 2 | b0 & 3),
        four(b1 >> 4),
        four(b1 & 15),
    ];
    let second = [four(b2 >> 4), four(b2 & 15), four(b3 >> 4)];
    let distance = DISTANCES[usize::from((b3 >> 2 & 3) << 1 | b3 & 1)];
    let paint = [
        shifted(first, 0),
        shifted(second, distance),
        shifted(second, 0),
        shifted(second, -distance),
    ];
    std::array::from_fn(|i| {
        let n = index(i);
        if hole(n) {
            [0; 4]
        } else {
            paint[n]
        }
    })
}

/// H 模式：两个基色各加减一个距离，共四种颜色。距离的最低位由两个基色谁大来定（省下一个位）。
fn h_mode(
    block: &[u8],
    hole: impl Fn(usize) -> bool,
    index: impl Fn(usize) -> usize,
) -> [[u8; 4]; 16] {
    let (b0, b1, b2, b3) = (block[0], block[1], block[2], block[3]);
    let first = [
        four(b0 >> 3 & 15),
        four((b0 & 7) << 1 | b1 >> 4 & 1),
        four(b1 & 8 | (b1 & 3) << 1 | b2 >> 7),
    ];
    let second = [
        four(b2 >> 3 & 15),
        four((b2 & 7) << 1 | b3 >> 7),
        four(b3 >> 3 & 15),
    ];
    let value = |c: [i32; 3]| c[0] << 16 | c[1] << 8 | c[2];
    let order = usize::from(value(first) >= value(second));
    let distance = DISTANCES[usize::from(b3 >> 2 & 1) << 2 | usize::from(b3 & 1) << 1 | order];
    let paint = [
        shifted(first, distance),
        shifted(first, -distance),
        shifted(second, distance),
        shifted(second, -distance),
    ];
    std::array::from_fn(|i| {
        let n = index(i);
        if hole(n) {
            [0; 4]
        } else {
            paint[n]
        }
    })
}

/// planar 模式：左上角 O、右上角 H、左下角 V 三个颜色（R 与 B 六位，G 七位），其余像素按位置线性外推。
fn planar(block: &[u8]) -> [[u8; 4]; 16] {
    let b: [i32; 8] = std::array::from_fn(|i| i32::from(block[i]));
    let six = |v: i32| v << 2 | v >> 4;
    let seven = |v: i32| v << 1 | v >> 6;
    let o = [
        six(b[0] >> 1 & 0x3F),
        seven((b[0] & 1) << 6 | b[1] >> 1 & 0x3F),
        six((b[1] & 1) << 5 | b[2] & 0x18 | (b[2] & 3) << 1 | b[3] >> 7),
    ];
    let h = [
        six((b[3] >> 2 & 0x1F) << 1 | b[3] & 1),
        seven(b[4] >> 1),
        six((b[4] & 1) << 5 | b[5] >> 3),
    ];
    let v = [
        six((b[5] & 7) << 3 | b[6] >> 5),
        seven((b[6] & 0x1F) << 2 | b[7] >> 6),
        six(b[7] & 0x3F),
    ];
    std::array::from_fn(|i| {
        let (x, y) = (i as i32 % 4, i as i32 / 4);
        let c = |k: usize| clamp((x * (h[k] - o[k]) + y * (v[k] - o[k]) + 4 * o[k] + 2) >> 2);
        [c(0), c(1), c(2), 255]
    })
}

/// EAC 块里的值怎么算。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Eac {
    /// RGBA ETC2 里的透明度：0 到 255。
    Alpha,
    /// 无符号 11 位：0 到 2047。
    Unsigned,
    /// 有符号 11 位：−1023 到 1023。
    Signed,
}

impl Eac {
    fn eleven(signed: bool) -> Eac {
        if signed {
            Eac::Signed
        } else {
            Eac::Unsigned
        }
    }
}

/// EAC 的修正表：块里 4 位选一行，像素的 3 位下标选一列。
const EAC_MODIFIERS: [[i32; 8]; 16] = [
    [-3, -6, -9, -15, 2, 5, 8, 14],
    [-3, -7, -10, -13, 2, 6, 9, 12],
    [-2, -5, -8, -13, 1, 4, 7, 12],
    [-2, -4, -6, -13, 1, 3, 5, 12],
    [-3, -6, -8, -12, 2, 5, 7, 11],
    [-3, -7, -9, -11, 2, 6, 8, 10],
    [-4, -7, -8, -11, 3, 6, 7, 10],
    [-3, -5, -8, -11, 2, 4, 7, 10],
    [-2, -6, -8, -10, 1, 5, 7, 9],
    [-2, -5, -8, -10, 1, 4, 7, 9],
    [-2, -4, -8, -10, 1, 3, 7, 9],
    [-2, -5, -7, -10, 1, 4, 6, 9],
    [-3, -4, -7, -10, 2, 3, 6, 9],
    [-1, -2, -3, -10, 0, 1, 2, 9],
    [-4, -6, -8, -9, 3, 5, 7, 8],
    [-3, -5, -7, -9, 2, 4, 6, 8],
];

/// 一个 EAC 块（8 字节）的 16 个值（按行排）。第一个字节是基值，第二个字节高 4 位是倍数、低 4 位选修正表，
/// 后面 48 位是 16 个 3 位的下标。
fn eac(block: &[u8], mode: Eac) -> [i32; 16] {
    let table = &EAC_MODIFIERS[usize::from(block[1] & 15)];
    let multiplier = i32::from(block[1] >> 4);
    let indices = block[2..8]
        .iter()
        .fold(0u64, |bits, &b| bits << 8 | u64::from(b));
    // 11 位的版本里，倍数为 0 当作 1/8（即修正值不放大）；8 位的透明度里倍数为 0 就是不修正
    let step = if multiplier == 0 { 1 } else { multiplier * 8 };
    std::array::from_fn(|i| {
        let k = i % 4 * 4 + i / 4;
        let modifier = table[(indices >> (45 - 3 * k) & 7) as usize];
        match mode {
            Eac::Alpha => (i32::from(block[0]) + modifier * multiplier).clamp(0, 255),
            Eac::Unsigned => (i32::from(block[0]) * 8 + 4 + modifier * step).clamp(0, 2047),
            // 基值是补码，−128 不允许，遇到了当 −127
            Eac::Signed => {
                let base = i32::from(i8::from_ne_bytes([block[0]])).max(-127);
                (base * 8 + modifier * step).clamp(-1023, 1023)
            }
        }
    })
}

/// 11 位的值摆进 0 到 255：无符号的按比例；有符号的 −1 到 1 摆进 0 到 255（0 是中灰）。
fn byte(v: i32, signed: bool) -> u8 {
    if signed {
        (((v + 1023) * 255 + 1023) / 2046) as u8
    } else {
        ((v * 255 + 1023) / 2047) as u8
    }
}

#[cfg(test)]
mod tests;
