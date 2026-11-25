//! BC6H（BPTC 的浮点版，HDR 贴图）块解码。
//!
//! 一块 4×4 像素占 16 字节，没有透明度，解出来是半精度浮点的 RGB。共 14 种模式，模式号由低位的 2 位或 5 位决定：
//! 模式 1 到 10 把块分成两个区域（32 种分区，就是 BC7 两子集分区表的前 32 种），模式 11 到 14 只有一个区域。
//! 每个区域有一对端点，其余模式把第二个端点（以及第二个区域的两个端点）存成对第一个端点的差值
//! （模式 10 与 11 例外，直接存原值），精度从 6 位到 16 位不等；每个像素在端点之间按下标插值，
//! 两区域用 3 位下标，一区域用 4 位。
//!
//! 难点在端点的各个位并不连着放：同一个端点的位散落在块的各处，每种模式的散法都不同。
//! 下面的 [`MODES`] 用微软规范里的写法逐段记下它们：`gy4` 是绿色 y 端点的第 4 位，`rw9:0` 是红色 w 端点的第 9 到第 0 位，
//! 存放顺序是从冒号右边的下标走到左边的（所以 `rw9:0` 低位在前，`rw10:15` 则是第 15 位最先存、第 10 位最后存）。
//! 字母 `w x y z` 依次是第一个区域的两个端点与第二个区域的两个端点（一区域的模式只有 `w`、`x`），
//! `d` 是分区号。端点与差值的位数不另外列出，而是从这些位数得出（某个字段最高位的下标加一）。
//!
//! 解码流程与反量化公式照微软规范，并用独立的解码器（bcdec 的 Rust 移植）逐块比对过，见测试。

use std::sync::OnceLock;

use super::bc7::{weight, ANCHOR2, PARTITION2};
use super::half;
use crate::codec::tonemap::Survey;

/// 一种模式。
struct Mode {
    /// 模式位的取值与位数（块的最低几位）。
    code: u32,
    len: u32,
    /// 其余位的排布，见模块文档。
    layout: &'static str,
}

#[rustfmt::skip]
const MODES: [Mode; 14] = [
    Mode { code: 0b00,    len: 2, layout: "gy4 by4 bz4 rw9:0 gw9:0 bw9:0 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Mode { code: 0b01,    len: 2, layout: "gy5 gz4 gz5 rw6:0 bz0 bz1 by4 gw6:0 by5 bz2 gy4 bw6:0 bz3 bz5 bz4 rx5:0 gy3:0 gx5:0 gz3:0 bx5:0 by3:0 ry5:0 rz5:0 d4:0" },
    Mode { code: 0b00010, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx4:0 rw10 gy3:0 gx3:0 gw10 bz0 gz3:0 bx3:0 bw10 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Mode { code: 0b00110, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx3:0 rw10 gz4 gy3:0 gx4:0 gw10 gz3:0 bx3:0 bw10 bz1 by3:0 ry3:0 bz0 bz2 rz3:0 gy4 bz3 d4:0" },
    Mode { code: 0b01010, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx3:0 rw10 by4 gy3:0 gx3:0 gw10 bz0 gz3:0 bx4:0 bw10 by3:0 ry3:0 bz1 bz2 rz3:0 bz4 bz3 d4:0" },
    Mode { code: 0b01110, len: 5, layout: "rw8:0 by4 gw8:0 gy4 bw8:0 bz4 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Mode { code: 0b10010, len: 5, layout: "rw7:0 gz4 by4 gw7:0 bz2 gy4 bw7:0 bz3 bz4 rx5:0 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry5:0 rz5:0 d4:0" },
    Mode { code: 0b10110, len: 5, layout: "rw7:0 bz0 by4 gw7:0 gy5 gy4 bw7:0 gz5 bz4 rx4:0 gz4 gy3:0 gx5:0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Mode { code: 0b11010, len: 5, layout: "rw7:0 bz1 by4 gw7:0 by5 gy4 bw7:0 bz5 bz4 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx5:0 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Mode { code: 0b11110, len: 5, layout: "rw5:0 gz4 bz0 bz1 by4 gw5:0 gy5 by5 bz2 gy4 bw5:0 gz5 bz3 bz5 bz4 rx5:0 gy3:0 gx5:0 gz3:0 bx5:0 by3:0 ry5:0 rz5:0 d4:0" },
    Mode { code: 0b00011, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx9:0 gx9:0 bx9:0" },
    Mode { code: 0b00111, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx8:0 rw10 gx8:0 gw10 bx8:0 bw10" },
    Mode { code: 0b01011, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx7:0 rw10:11 gx7:0 gw10:11 bx7:0 bw10:11" },
    Mode { code: 0b01111, len: 5, layout: "rw9:0 gw9:0 bw9:0 rx3:0 rw10:15 gx3:0 gw10:15 bx3:0 bw10:15" },
];

/// 字段的编号：通道（红绿蓝）乘 4 加端点（w x y z）；分区号排在最后。
const PARTITION: usize = 12;
/// 每个像素存一个下标，两区域的模式里有两个像素（各区域的锚点）的下标少一位，一区域的模式里有一个。
const INDEX_BITS_TWO: u32 = 46;
const INDEX_BITS_ONE: u32 = 63;

/// 解析好的模式。
struct Layout {
    code: u32,
    len: u32,
    /// 按存放顺序：这一位属于哪个字段，是该字段值的第几位。
    bits: Vec<(usize, u32)>,
    /// 各通道第一个端点（w）的位数，与第二个端点（x）的位数。
    base: [u32; 3],
    delta: [u32; 3],
    /// 一个区域还是两个（有分区号的是两个）。
    regions: usize,
    /// 第二个端点是对第一个端点的差值：差值的位数比基准的少。只有模式 10 与 11 两者一样多，端点是原值。
    transformed: bool,
}

impl Layout {
    fn parse(mode: &Mode) -> Layout {
        let mut bits = Vec::new();
        let mut widest = [0u32; 13];
        for token in mode.layout.split_whitespace() {
            let (name, range) = token.split_at(if token.starts_with('d') { 1 } else { 2 });
            let letters = name.as_bytes();
            let field = if letters[0] == b'd' {
                PARTITION
            } else {
                let channel = b"rgb".iter().position(|&c| c == letters[0]).unwrap();
                let end = b"wxyz".iter().position(|&c| c == letters[1]).unwrap();
                channel * 4 + end
            };
            let (hi, lo): (u32, u32) = match range.split_once(':') {
                Some((hi, lo)) => (hi.parse().unwrap(), lo.parse().unwrap()),
                None => (range.parse().unwrap(), range.parse().unwrap()),
            };
            let run: Vec<u32> = if lo <= hi {
                (lo..=hi).collect()
            } else {
                (hi..=lo).rev().collect()
            };
            for bit in run {
                bits.push((field, bit));
                widest[field] = widest[field].max(bit + 1);
            }
        }
        let base = [widest[0], widest[4], widest[8]];
        let delta = [widest[1], widest[5], widest[9]];
        Layout {
            code: mode.code,
            len: mode.len,
            regions: if widest[PARTITION] > 0 { 2 } else { 1 },
            transformed: delta.iter().zip(base).all(|(d, b)| *d < b),
            bits,
            base,
            delta,
        }
    }
}

fn layouts() -> &'static [Layout] {
    static LAYOUTS: OnceLock<Vec<Layout>> = OnceLock::new();
    LAYOUTS.get_or_init(|| MODES.iter().map(Layout::parse).collect())
}

/// 低 `bits` 位当作有符号数。
fn sign_extend(v: i32, bits: u32) -> i32 {
    (v << (32 - bits)) >> (32 - bits)
}

/// 端点放大到 16 位的范围（有符号的是 15 位加符号）。
fn unquantize(v: i32, bits: u32, signed: bool) -> i32 {
    if !signed {
        if bits >= 15 {
            v
        } else if v == 0 {
            0
        } else if v == (1 << bits) - 1 {
            0xFFFF
        } else {
            ((v << 16) + 0x8000) >> bits
        }
    } else if bits >= 16 {
        v
    } else {
        let magnitude = v.abs();
        let unq = if magnitude == 0 {
            0
        } else if magnitude >= (1 << (bits - 1)) - 1 {
            0x7FFF
        } else {
            ((magnitude << 15) + 0x4000) >> (bits - 1)
        };
        if v < 0 {
            -unq
        } else {
            unq
        }
    }
}

/// 插值之后换成半精度浮点的位：无符号的把 16 位范围缩到 31/64（即 0x7BFF 封顶，正好是半精度的最大有限值），
/// 有符号的符号与幅度分开存，幅度缩到 31/32。
fn finish(v: i32, signed: bool) -> u16 {
    if !signed {
        return ((v * 31) >> 6) as u16;
    }
    let magnitude = ((v.abs() * 31) >> 5) as u16;
    if v < 0 && magnitude > 0 {
        0x8000 | magnitude
    } else {
        magnitude
    }
}

/// 解一块（16 字节）：16 个像素的 RGB，每个分量是半精度浮点的位，按行排列。
/// 保留的模式（规范要求的）与不足 16 字节的块给全 0。
pub fn halves(block: &[u8], signed: bool) -> [[u16; 3]; 16] {
    let Some(block) = block.first_chunk::<16>() else {
        return [[0; 3]; 16];
    };
    let bits = u128::from_le_bytes(*block);
    let Some(mode) = layouts()
        .iter()
        .find(|m| bits as u32 & ((1 << m.len) - 1) == m.code)
    else {
        return [[0; 3]; 16];
    };

    let mut field = [0i32; 13];
    for (n, &(f, bit)) in mode.bits.iter().enumerate() {
        field[f] |= ((bits >> (mode.len as usize + n)) as i32 & 1) << bit;
    }

    // 端点：w、x 属于第一个区域，y、z 属于第二个。先把差值还原成端点（有符号的先做符号扩展），再放大到 16 位的范围
    let regions = mode.regions;
    let ends = 2 * regions;
    let mut end = [[0i32; 3]; 4];
    for c in 0..3 {
        let (base, delta) = (mode.base[c], mode.delta[c]);
        let mut e: [i32; 4] = std::array::from_fn(|k| field[c * 4 + k]);
        if signed {
            e[0] = sign_extend(e[0], base);
        }
        if signed || mode.transformed {
            for v in &mut e[1..ends] {
                *v = sign_extend(*v, delta);
            }
        }
        if mode.transformed {
            let (keep, first) = ((1 << base) - 1, e[0]);
            for v in &mut e[1..ends] {
                *v = (*v + first) & keep;
                if signed {
                    *v = sign_extend(*v, base);
                }
            }
        }
        for (k, v) in e.iter().take(ends).enumerate() {
            end[k][c] = unquantize(*v, base, signed);
        }
    }

    // 下标：每个区域的锚点像素（第一个区域永远是第 0 个像素）少一位
    let partition = field[PARTITION] as usize;
    let region = |i: usize| {
        if regions == 1 {
            0
        } else {
            usize::from(PARTITION2[partition] >> i & 1)
        }
    };
    let anchor = |i: usize| i == 0 || (regions == 2 && i == usize::from(ANCHOR2[partition]));
    let width = if regions == 1 { 4 } else { 3 };
    let mut at = mode.len + mode.bits.len() as u32;
    debug_assert_eq!(
        128 - at,
        if regions == 1 {
            INDEX_BITS_ONE
        } else {
            INDEX_BITS_TWO
        }
    );
    let mut out = [[0u16; 3]; 16];
    for (i, texel) in out.iter_mut().enumerate() {
        let n = width - u32::from(anchor(i));
        let index = (bits >> at) as usize & ((1 << n) - 1);
        at += n;
        let w = weight(width, index) as i32;
        let (lo, hi) = (&end[2 * region(i)], &end[2 * region(i) + 1]);
        for (c, v) in texel.iter_mut().enumerate() {
            *v = finish((lo[c] * (64 - w) + hi[c] * w + 32) >> 6, signed);
        }
    }
    out
}

/// 把一整幅 BC6H 图（`blocks` 是按行排列的块）的每个像素交给 `visit(下标, 线性光 RGB)`。
fn each_texel(
    blocks: &[u8],
    w: usize,
    h: usize,
    signed: bool,
    mut visit: impl FnMut(usize, [f32; 3]),
) {
    let cols = w.div_ceil(4);
    for (n, block) in blocks.chunks_exact(16).enumerate() {
        let (x0, y0) = (n % cols * 4, n / cols * 4);
        for (i, texel) in halves(block, signed).into_iter().enumerate() {
            let (x, y) = (x0 + i % 4, y0 + i / 4);
            if x < w && y < h {
                visit(y * w + x, texel.map(half));
            }
        }
    }
}

/// 整幅图按两遍处理（与 `tonemap::render` 一样，只是像素来自块）：先扫一遍亮度分布，再逐块重新解出来映射成不透明的 ARGB。
/// 第二个返回值说明亮度范围是否超出普通图像、已被压缩。多解一遍块，换来不必另存一份每像素 6 字节的浮点图。
pub fn render(blocks: &[u8], w: usize, h: usize, signed: bool) -> (Vec<u32>, bool) {
    let mut survey = Survey::default();
    each_texel(blocks, w, h, signed, |_, rgb| survey.add(rgb));
    let tone = survey.finish();
    let mut px = vec![0; w * h];
    each_texel(blocks, w, h, signed, |i, rgb| {
        let [r, g, b] = tone.rgb(rgb);
        px[i] = 0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
    });
    (px, tone.compresses())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 红、绿、蓝第一个端点（w）的字段编号；第二个端点（x）加 1，y 加 2，z 加 3。
    const R: usize = 0;
    const G: usize = 4;
    const B: usize = 8;
    /// 10 位无符号端点 495 恰好放大成半精度的 1.0（0x3C00）：((495 << 16) + 0x8000) >> 10 = 31712，31712 × 31 >> 6 = 15360。
    const ONE: u32 = 495;

    /// 各字段的值（编号见 `R`、`G`、`B` 与 `PARTITION`），没写的是 0。
    fn fields(set: &[(usize, u32)]) -> [u32; 13] {
        let mut f = [0; 13];
        for &(i, v) in set {
            f[i] = v;
        }
        f
    }

    /// 按模式（0 起算的下标）的排布把各字段的值写成一块；`indices` 是各像素的下标依次排列（锚点像素少一位）。
    fn build(mode: usize, values: [u32; 13], indices: u128) -> [u8; 16] {
        let layout = &layouts()[mode];
        let mut bits = u128::from(layout.code);
        for (n, &(f, bit)) in layout.bits.iter().enumerate() {
            bits |= u128::from(values[f] >> bit & 1) << (layout.len as usize + n);
        }
        bits |= indices << (layout.len as usize + layout.bits.len());
        bits.to_le_bytes()
    }

    #[test]
    fn a_one_region_block_interpolates_between_its_endpoints() {
        // 模式 11（下标 10）：不转换的 10 位端点。纯红的块：第一个端点 = 1.0，下标全 0
        let red = build(10, fields(&[(R, ONE)]), 0);
        assert_eq!(halves(&red, false), [[0x3C00, 0, 0]; 16]);
        assert_eq!(half(0x3C00), 1.0);
        // 第一个端点 0、第二个端点 1.0：像素 0 是锚点（3 位下标）= 0，像素 1 下标 15（权重 64），像素 2 下标 8（权重 34）
        let ramp = build(
            10,
            fields(&[(R + 1, ONE), (G + 1, ONE), (B + 1, ONE)]),
            15 << 3 | 8 << 7,
        );
        let px = halves(&ramp, false);
        assert_eq!(px[0], [0; 3]);
        assert_eq!(px[1], [0x3C00; 3]);
        // (31712 × 34 + 32) >> 6 = 16847，缩到 31/64：8160
        assert_eq!(px[2], [0x1FE0; 3]);
        assert!(px[3..].iter().all(|p| *p == [0; 3]));
    }

    #[test]
    fn signed_extremes_are_the_largest_finite_halves() {
        // 模式 11 有符号：10 位补码，511 与 −512 都放大到满幅，缩小后是 ±65504（半精度的最大有限值）
        let block = build(10, fields(&[(R, 0x1FF), (G, 0x200)]), 0);
        let px = halves(&block, true)[0];
        assert_eq!(px, [0x7BFF, 0xFBFF, 0]);
        assert_eq!(half(px[0]), 65504.0);
        assert_eq!(half(px[1]), -65504.0);
    }

    #[test]
    fn deltas_wrap_around_in_the_precision_of_the_base() {
        // 模式 2（下标 1）：红色基准 7 位（127，放大后是满幅），差值 6 位，y、z 的差值同样是对 w 的。
        // x、z 的差值是 1，端点 = (127 + 1) & 127 = 0；y 的差值是 0，仍是 127。
        // 分区 0：每行右边两个像素属于第二个区域，那个区域的锚点是像素 15。
        // 下标：像素 1（第一个区域）与像素 3（第二个区域）取各自的第二个端点
        let values = fields(&[(R, 127), (R + 1, 1), (R + 3, 1)]);
        let px = halves(&build(1, values, 7 << 2 | 7 << 8), false);
        for (i, p) in px.iter().enumerate() {
            let expect = if i == 1 || i == 3 { 0 } else { 0x7BFF };
            assert_eq!(p, &[expect, 0, 0], "像素 {i}");
        }
    }

    #[test]
    fn reserved_modes_and_short_blocks_are_black() {
        for code in [0b10011u8, 0b10111, 0b11011, 0b11111] {
            let mut block = [0xFF; 16];
            block[0] = block[0] & !0x1F | code;
            for signed in [false, true] {
                assert_eq!(halves(&block, signed), [[0; 3]; 16], "{code:#07b}");
            }
        }
        assert_eq!(halves(&[0xFF; 15], false), [[0; 3]; 16]);
    }

    /// 规范里的精度表：（第一个端点的位数，红、绿、蓝的第二个端点或差值的位数）。
    const PRECISION: [(u32, [u32; 3]); 14] = [
        (10, [5, 5, 5]),
        (7, [6, 6, 6]),
        (11, [5, 4, 4]),
        (11, [4, 5, 4]),
        (11, [4, 4, 5]),
        (9, [5, 5, 5]),
        (8, [6, 5, 5]),
        (8, [5, 6, 5]),
        (8, [5, 5, 6]),
        (6, [6, 6, 6]),
        (10, [10, 10, 10]),
        (11, [9, 9, 9]),
        (12, [8, 8, 8]),
        (16, [4, 4, 4]),
    ];

    #[test]
    fn the_mode_table_has_the_published_precisions_and_no_gaps() {
        let layouts = layouts();
        assert_eq!(layouts.len(), 14);
        for (n, layout) in layouts.iter().enumerate() {
            let mode = n + 1;
            let (base, delta) = PRECISION[n];
            assert_eq!(layout.base, [base; 3], "模式 {mode}");
            assert_eq!(layout.delta, delta, "模式 {mode}");
            assert_eq!(
                layout.regions,
                if mode <= 10 { 2 } else { 1 },
                "模式 {mode}"
            );
            assert_eq!(layout.transformed, mode != 10 && mode != 11, "模式 {mode}");
            let index_bits = if layout.regions == 2 {
                INDEX_BITS_TWO
            } else {
                INDEX_BITS_ONE
            };
            let stored = layout.bits.len() as u32;
            assert_eq!(
                layout.len + stored + index_bits,
                128,
                "模式 {mode} 要正好 128 位"
            );
            // 每个字段的各位恰好是 0 到 n−1，一位不缺、一位不重
            for f in 0..13 {
                let mut got: Vec<u32> = layout
                    .bits
                    .iter()
                    .filter(|b| b.0 == f)
                    .map(|b| b.1)
                    .collect();
                got.sort_unstable();
                let count = got.len() as u32;
                assert_eq!(got, (0..count).collect::<Vec<_>>(), "模式 {mode} 字段 {f}");
            }
            let width = |f: usize| layout.bits.iter().filter(|b| b.0 == f).count() as u32;
            for c in 0..3 {
                assert_eq!(width(c * 4), layout.base[c], "模式 {mode}");
                assert_eq!(width(c * 4 + 1), layout.delta[c], "模式 {mode}");
                let second = if layout.regions == 2 {
                    layout.delta[c]
                } else {
                    0
                };
                assert_eq!(width(c * 4 + 2), second, "模式 {mode}");
                assert_eq!(width(c * 4 + 3), second, "模式 {mode}");
            }
            assert_eq!(width(PARTITION), if layout.regions == 2 { 5 } else { 0 });
        }
        // 模式位前缀不重叠：任何一块只对得上一种模式
        for (a, x) in layouts.iter().enumerate() {
            for y in &layouts[a + 1..] {
                let len = x.len.min(y.len);
                let mask = (1 << len) - 1;
                assert_ne!(x.code & mask, y.code & mask);
            }
        }
    }

    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

    /// 把一块的 48 个半精度分量（小端字节）接着算进 FNV-1a。
    fn fnv(mut h: u64, px: &[[u16; 3]; 16]) -> u64 {
        for c in px.iter().flatten() {
            for byte in c.to_le_bytes() {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    fn unhex(s: &str) -> [u8; 16] {
        std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
    }

    /// 每种模式的四个块（全 0、全 1 与两个随机的）：块的十六进制，无符号与有符号解码结果的摘要。
    /// 摘要来自独立的解码器（bcdec 的 Rust 移植，并与 texture-compressor 自带的解码器核对过）。
    #[rustfmt::skip]
    const GOLDEN: [(&str, u64, u64); 56] = [
        ("00000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("fcffffffffffffffffffffffffffffff", 0x25b7940fc2f16500, 0x7583ff141179c519),
        ("60b1aef830f8079efa7e54f7b117a324", 0xb89fb8c6c96560bd, 0x58f0367e5cfb168d),
        ("48394d956a779177c19e83f2397238e9", 0xfd8c652adf5c5445, 0xfd74990390993a37),
        ("01000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("fdffffffffffffffffffffffffffffff", 0x6ca491ce04405014, 0x3b32107d8528c6a9),
        ("a1a5c46481243bcbb1dd95b4058f1f35", 0xd47d6fbf34304b26, 0xdbce5536bdd4ad24),
        ("61237a06f98a6f91a826665f5400dd95", 0x8974a6bd395864f8, 0xb7e4f4eca3c0ab9f),
        ("02000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("e2ffffffffffffffffffffffffffffff", 0xa1ae7b03fe96df40, 0x751bffbfafe57463),
        ("221850f1378b65a10097632097c60557", 0xfc1355090b2fe13a, 0x1e6592d76d1afcd4),
        ("0278efa401922fcd692e4f6b11072a80", 0x83a086c9833c5975, 0xa632084234ecf985),
        ("06000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("e6ffffffffffffffffffffffffffffff", 0xa1ae7b03fe96df40, 0x751bffbfafe57463),
        ("861eb1dd35322797da8de8020b4e8588", 0x3ba27e671f4c4aaf, 0x5f2a810654dfbf0f),
        ("c6f2a0e1e049e1c7805276620008ab32", 0xe4b57069f73714ad, 0xd5bf0c47582bbbc1),
        ("0a000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("eaffffffffffffffffffffffffffffff", 0xa1ae7b03fe96df40, 0x751bffbfafe57463),
        ("eaf92555433fea817c80006f1be5f697", 0x5d935e425e0592cc, 0x574af38fad010b07),
        ("6a85e465b9bd48d8e76a7aa9fbf2d034", 0xb6b18f17b97f0d65, 0x900e4bd58dfebda7),
        ("0e000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("eeffffffffffffffffffffffffffffff", 0x0ee0dd6bdedf928a, 0x8cff8af9264344d2),
        ("0e6b130682c557904e739063478a68c7", 0x63353deaf9f3c3de, 0x83a8178eaca4e0c8),
        ("8e1cc4704a2b690beb2e1b3827bd17f9", 0xf41617624b2055d0, 0xf9c75721b9bbb061),
        ("12000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("f2ffffffffffffffffffffffffffffff", 0x02c0b160e5cb24be, 0x8b79e7245e880b4c),
        ("f2a010bf8029c2d3a1eea28378d038bb", 0xfc2f250adf45aa55, 0x3f6164c6c180b883),
        ("f27564e841bb9bfe5affd9ad8938b878", 0x40d4ac1d9a81d5cd, 0x52aada67cf611b06),
        ("16000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("f6ffffffffffffffffffffffffffffff", 0x02c0b160e5cb24be, 0x8b79e7245e880b4c),
        ("16ee7fcaf3116b37aca1840f0e56c9fe", 0x9e4a3e95f500edaf, 0x1d8da4af9a9f08b3),
        ("363d3f1e7670eaa2b6c756216863197b", 0x7af0375c2ead1821, 0x4fc93606d076191a),
        ("1a000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("faffffffffffffffffffffffffffffff", 0x02c0b160e5cb24be, 0x8b79e7245e880b4c),
        ("da370d697beda9dfbf88dcd01044359d", 0x53a7cc3aee3f446b, 0xdc354b39fdfed1f7),
        ("7a204d151c13ff50a1cc1817f2757f96", 0xa88386c349f17fc5, 0xb84ef2e629a97d62),
        ("1e000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("feffffffffffffffffffffffffffffff", 0x4092cce1fa8ce845, 0xb71ec636af2c44e5),
        ("5e92ce77500e47813221e12ffc87d38f", 0x5d47b2b2318a1ad8, 0xd1b8b53636da7d60),
        ("bee94154774489e785f11ee79f175d4e", 0x9533d4c1decc84a8, 0xed57597311ff29e9),
        ("03000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("e3ffffffffffffffffffffffffffffff", 0x4092cce1fa8ce845, 0xa7b48cc1cb7195e5),
        ("a3021d9f66d63e0d99b47256f28177c6", 0xa80bd19f56f25210, 0xa559d2acca65317d),
        ("a3db98bb19385418294b6fabe127c0db", 0xcea308d6e4a91843, 0x9257580d2595effa),
        ("07000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("e7ffffffffffffffffffffffffffffff", 0xf1ed8cf7a7241ff9, 0x9d82ee74ad100e15),
        ("07433539745af44ab574f64a795ce7cd", 0x03f9f1d65c68affd, 0x2dd0cd8694ba937d),
        ("47f7957cf640cdf6ee915318bad9b561", 0xefa2041989cb00b7, 0x5fd258c248ac1765),
        ("0b000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("ebffffffffffffffffffffffffffffff", 0xe8adc19aefe1bcc7, 0xe89b856c9f1ecccd),
        ("eb96d317da115b452fdec2f113d1a714", 0x9e841c9d8b2a4090, 0x7e1fb8816589908b),
        ("0b4d84ac8d9a8fedb97e38705911eb60", 0x05a6e2a900668de0, 0x4acdbdfebafe2dc5),
        ("0f000000000000000000000000000000", 0x0243cfa845185aa5, 0x0243cfa845185aa5),
        ("efffffffffffffffffffffffffffffff", 0x4092cce1fa8ce845, 0x76ef7d9ae913780c),
        ("0f2fd2982488ea09e7364b96ca36f941", 0xd3ea5e483eaeb72c, 0xab26fe72fddb4217),
        ("6f7ba58f9afac041066e053c0fc7de08", 0x9e4f47e38f17743d, 0xa85c921832690fbc),
    ];

    #[test]
    fn every_mode_decodes_like_an_independent_decoder() {
        for (hex, unsigned, signed) in GOLDEN {
            let block = unhex(hex);
            assert_eq!(
                fnv(FNV_OFFSET, &halves(&block, false)),
                unsigned,
                "无符号 {hex}"
            );
            assert_eq!(
                fnv(FNV_OFFSET, &halves(&block, true)),
                signed,
                "有符号 {hex}"
            );
        }
    }

    #[test]
    fn a_real_encoders_output_decodes_like_an_independent_decoder() {
        // 38×18（不是 4 的倍数）的指数渐变加一条斜边，texture-compressor 编码；有符号与无符号各一份，
        // 用到了模式 1、2、6、7、11、12、13。头是 128 字节加 20 字节的 DX10 扩展头；
        // 摘要是独立解码器（bcdec）对每个块解码的结果，不经过本模块
        let digest = |file: &[u8], signed: bool| {
            file[148..]
                .chunks_exact(16)
                .fold(FNV_OFFSET, |h, block| fnv(h, &halves(block, signed)))
        };
        let unsigned = include_bytes!("../../../tests/fixtures/ramp-bc6h.dds");
        let signed = include_bytes!("../../../tests/fixtures/ramp-bc6h-s.dds");
        assert_eq!(digest(unsigned, false), 0x1ef2963133742901);
        assert_eq!(digest(signed, true), 0xe4360ecc8428cdc8);
    }

    #[test]
    fn rendering_crops_to_the_image_and_compresses_only_when_needed() {
        // 5×3 的图占 2×1 块，超出图像的像素丢掉；普通范围的红不压缩
        let red = build(10, fields(&[(R, ONE)]), 0);
        let (px, compressed) = render(&[red, red].concat(), 5, 3, false);
        assert_eq!(px, vec![0xFFFF_0000; 15]);
        assert!(!compressed);
        // 满幅的白（65504）远超普通范围：压缩，且整幅一个颜色
        let white = build(10, fields(&[(R, 1023), (G, 1023), (B, 1023)]), 0);
        let (px, compressed) = render(&[white, white].concat(), 5, 3, false);
        assert!(compressed);
        assert!(px.iter().all(|p| *p == px[0]));
        assert!(px[0] & 0xFF > 0x80, "{:#010X}", px[0]);
        // 有符号的负值显示成黑，不算压缩
        let negative = build(10, fields(&[(R, 0x200), (G, 0x200), (B, 0x200)]), 0);
        let (px, compressed) = render(&negative, 4, 4, true);
        assert_eq!(px, vec![0xFF00_0000; 16]);
        assert!(!compressed);
    }
}
