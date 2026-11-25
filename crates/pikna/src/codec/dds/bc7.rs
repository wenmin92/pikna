//! BC7（BPTC）块解码。
//!
//! 一块 4×4 像素占 16 字节，共 8 种模式，模式号就是低位连续 0 的个数。
//! 模式决定子集数（1 到 3 个，各有一对端点）、端点精度、有没有透明度，
//! 以及每个像素用几位下标在端点之间插值。下面的分区表与锚点表来自 BPTC 规范，
//! 并用 Pillow 的解码结果逐项核对过。

/// 端点的 p 位（额外的最低位）怎么给。
#[derive(PartialEq)]
enum PBits {
    None,
    /// 每个端点各一位。
    Each,
    /// 每个子集的两个端点共用一位。
    Shared,
}

/// 一种模式的参数。
struct Mode {
    /// 子集数。
    sets: usize,
    /// 分区编号的位数。
    part: u32,
    /// 通道旋转的位数。
    rot: u32,
    /// 有没有“下标选择”位：决定颜色与透明度各用哪一组下标。
    sel: u32,
    /// 颜色端点每个通道的位数（不含 p 位）。
    color: u32,
    /// 透明度端点的位数；0 表示没有透明度。
    alpha: u32,
    p: PBits,
    /// 下标的位数。
    idx: u32,
    /// 透明度独立下标的位数；0 表示与颜色共用。
    idx2: u32,
}

#[rustfmt::skip]
const MODES: [Mode; 8] = [
    Mode { sets: 3, part: 4, rot: 0, sel: 0, color: 4, alpha: 0, p: PBits::Each,   idx: 3, idx2: 0 },
    Mode { sets: 2, part: 6, rot: 0, sel: 0, color: 6, alpha: 0, p: PBits::Shared, idx: 3, idx2: 0 },
    Mode { sets: 3, part: 6, rot: 0, sel: 0, color: 5, alpha: 0, p: PBits::None,   idx: 2, idx2: 0 },
    Mode { sets: 2, part: 6, rot: 0, sel: 0, color: 7, alpha: 0, p: PBits::Each,   idx: 2, idx2: 0 },
    Mode { sets: 1, part: 0, rot: 2, sel: 1, color: 5, alpha: 6, p: PBits::None,   idx: 2, idx2: 3 },
    Mode { sets: 1, part: 0, rot: 2, sel: 0, color: 7, alpha: 8, p: PBits::None,   idx: 2, idx2: 2 },
    Mode { sets: 1, part: 0, rot: 0, sel: 0, color: 7, alpha: 7, p: PBits::Each,   idx: 4, idx2: 0 },
    Mode { sets: 2, part: 6, rot: 0, sel: 0, color: 5, alpha: 5, p: PBits::Each,   idx: 2, idx2: 0 },
];

/// 两个子集的分区：每个像素一位（第 i 位对应第 i 个像素），1 表示属于第二个子集。
/// 前 32 项也是 BC6H 的分区。
pub(super) const PARTITION2: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800,
    0xFFE8, 0xFF00, 0xFFF0, 0xF000, 0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE,
    0x088C, 0x3110, 0x6666, 0x366C, 0x17E8, 0x0FF0, 0x718E, 0x399C, 0xAAAA, 0xF0F0, 0x5A5A, 0x33CC,
    0x3C3C, 0x55AA, 0x9696, 0xA55A, 0x73CE, 0x13C8, 0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660,
    0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C, 0x9336, 0x9CC6, 0x817E, 0xE718,
    0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];

/// 三个子集的分区：每个像素两位（0、1、2 表示所属子集）。
const PARTITION3: [u32; 64] = [
    0xAA685050, 0x6A5A5040, 0x5A5A4200, 0x5450A0A8, 0xA5A50000, 0xA0A05050, 0x5555A0A0, 0x5A5A5050,
    0xAA550000, 0xAA555500, 0xAAAA5500, 0x90909090, 0x94949494, 0xA4A4A4A4, 0xA9A59450, 0x2A0A4250,
    0xA5945040, 0x0A425054, 0xA5A5A500, 0x55A0A0A0, 0xA8A85454, 0x6A6A4040, 0xA4A45000, 0x1A1A0500,
    0x0050A4A4, 0xAAA59090, 0x14696914, 0x69691400, 0xA08585A0, 0xAA821414, 0x50A4A450, 0x6A5A0200,
    0xA9A58000, 0x5090A0A8, 0xA8A09050, 0x24242424, 0x00AA5500, 0x24924924, 0x24499224, 0x50A50A50,
    0x500AA550, 0xAAAA4444, 0x66660000, 0xA5A0A5A0, 0x50A050A0, 0x69286928, 0x44AAAA44, 0x66666600,
    0xAA444444, 0x54A854A8, 0x95809580, 0x96969600, 0xA85454A8, 0x80959580, 0xAA141414, 0x96960000,
    0xAAAA1414, 0xA05050A0, 0xA0A5A5A0, 0x96000000, 0x40804080, 0xA9A8A9A8, 0xAAAAAA44, 0x2A4A5254,
];

/// 两个子集时，子集 1 的锚点像素（子集 0 的锚点永远是第 0 个像素）。
pub(super) const ANCHOR2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// 三个子集时，子集 1 的锚点像素。
const ANCHOR3_1: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];

/// 三个子集时，子集 2 的锚点像素。
const ANCHOR3_2: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

/// 下标插值的权重（BC6H 也用）。
pub(super) fn weight(bits: u32, index: usize) -> u32 {
    match bits {
        2 => [0, 21, 43, 64][index],
        3 => [0, 9, 18, 27, 37, 46, 55, 64][index],
        _ => [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64][index],
    }
}

/// 把 `bits` 位的值扩成 8 位（高位补到低位）。
fn widen(v: u32, bits: u32) -> u32 {
    (v << (8 - bits)) | (v >> (2 * bits - 8))
}

/// 解一块（16 字节）；返回 16 个像素的 RGBA，按行排列。
pub fn texels(block: &[u8]) -> [[u8; 4]; 16] {
    let mut raw = [0u8; 16];
    raw.copy_from_slice(&block[..16]);
    let bits = u128::from_le_bytes(raw);
    let mode = bits.trailing_zeros() as usize;
    // 第一个字节为 0 的块属于保留模式，规范规定解成全 0。
    let Some(m) = MODES.get(mode) else {
        return [[0; 4]; 16];
    };
    let mut at = mode as u32 + 1;
    let mut take = |n: u32| -> u32 {
        let v = ((bits >> at) & ((1u128 << n) - 1)) as u32;
        at += n;
        v
    };
    let partition = take(m.part) as usize;
    let rotation = take(m.rot);
    let select = take(m.sel);

    // 端点：先按通道排（R 的各端点、G 的各端点……），每个子集两个。
    let ends = m.sets * 2;
    let mut end = [[0u32; 4]; 6];
    for c in 0..3 {
        for e in end.iter_mut().take(ends) {
            e[c] = take(m.color);
        }
    }
    if m.alpha > 0 {
        for e in end.iter_mut().take(ends) {
            e[3] = take(m.alpha);
        }
    }
    let mut extra = [0u32; 6];
    match m.p {
        PBits::None => {}
        PBits::Each => {
            for v in extra.iter_mut().take(ends) {
                *v = take(1);
            }
        }
        PBits::Shared => {
            for pair in extra.chunks_mut(2).take(m.sets) {
                pair.fill(take(1));
            }
        }
    }
    for (e, p) in end.iter_mut().zip(extra).take(ends) {
        for (c, v) in e.iter_mut().enumerate() {
            let width = if c < 3 { m.color } else { m.alpha };
            *v = if width == 0 {
                255
            } else if m.p == PBits::None {
                widen(*v, width)
            } else {
                widen((*v << 1) | p, width + 1)
            };
        }
    }

    // 下标：每个子集的锚点少一位（最高位固定为 0）。
    let subset = |i: usize| match m.sets {
        1 => 0,
        2 => usize::from(PARTITION2[partition] >> i & 1),
        _ => (PARTITION3[partition] >> (2 * i) & 3) as usize,
    };
    let anchor = |i: usize| {
        i == 0
            || match m.sets {
                1 => false,
                2 => i == usize::from(ANCHOR2[partition]),
                _ => {
                    i == usize::from(ANCHOR3_1[partition]) || i == usize::from(ANCHOR3_2[partition])
                }
            }
    };
    let mut first = [0usize; 16];
    for (i, v) in first.iter_mut().enumerate() {
        *v = take(m.idx - u32::from(anchor(i))) as usize;
    }
    let mut second = [0usize; 16];
    if m.idx2 > 0 {
        for (i, v) in second.iter_mut().enumerate() {
            *v = take(m.idx2 - u32::from(i == 0)) as usize;
        }
    }
    // 颜色与透明度各用哪一组下标。
    let (color_idx, color_width, alpha_idx, alpha_width) = if m.idx2 == 0 {
        (&first, m.idx, &first, m.idx)
    } else if select == 0 {
        (&first, m.idx, &second, m.idx2)
    } else {
        (&second, m.idx2, &first, m.idx)
    };

    std::array::from_fn(|i| {
        let s = subset(i);
        let (lo, hi) = (&end[2 * s], &end[2 * s + 1]);
        let (wc, wa) = (
            weight(color_width, color_idx[i]),
            weight(alpha_width, alpha_idx[i]),
        );
        let mix = |c: usize, w: u32| ((64 - w) * lo[c] + w * hi[c] + 32) >> 6;
        let mut px = [mix(0, wc), mix(1, wc), mix(2, wc), mix(3, wa)].map(|v| v as u8);
        match rotation {
            1 => px.swap(0, 3),
            2 => px.swap(1, 3),
            3 => px.swap(2, 3),
            _ => {}
        }
        px
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按位拼块的小工具（低位在前）。
    struct Writer {
        v: u128,
        n: u32,
    }

    impl Writer {
        fn new() -> Self {
            Writer { v: 0, n: 0 }
        }

        fn put(&mut self, value: u32, bits: u32) -> &mut Self {
            self.v |= (u128::from(value) & ((1u128 << bits) - 1)) << self.n;
            self.n += bits;
            self
        }

        fn block(&self) -> [u8; 16] {
            assert_eq!(self.n, 128, "一块必须正好 128 位");
            self.v.to_le_bytes()
        }
    }

    #[test]
    fn every_mode_fills_exactly_one_block() {
        for (mode, m) in MODES.iter().enumerate() {
            let ends = 2 * m.sets as u32;
            let extra = match m.p {
                PBits::None => 0,
                PBits::Each => ends,
                PBits::Shared => m.sets as u32,
            };
            let mut total = mode as u32 + 1 + m.part + m.rot + m.sel;
            total += 3 * ends * m.color + ends * m.alpha + extra;
            total += 16 * m.idx - m.sets as u32;
            if m.idx2 > 0 {
                total += 16 * m.idx2 - 1;
            }
            assert_eq!(total, 128, "模式 {mode}");
        }
    }

    #[test]
    fn the_partition_tables_agree_with_their_anchors() {
        for p in 0..64 {
            // 两个子集：第一个像素永远在子集 0，子集 1 的锚点在子集 1 里。
            let two = PARTITION2[p];
            assert_eq!(two & 1, 0, "分区 {p}");
            assert_ne!(two, 0, "分区 {p}");
            assert_eq!(two >> ANCHOR2[p] & 1, 1, "分区 {p}");
            // 三个子集：同理，子集 1、2 的锚点各在自己的子集里，且三个子集都不空。
            let three = PARTITION3[p];
            let of = |i: u8| three >> (2 * u32::from(i)) & 3;
            assert_eq!(of(0), 0, "分区 {p}");
            assert_eq!(of(ANCHOR3_1[p]), 1, "分区 {p}");
            assert_eq!(of(ANCHOR3_2[p]), 2, "分区 {p}");
        }
    }

    #[test]
    fn a_reserved_mode_decodes_to_nothing() {
        assert_eq!(texels(&[0; 16]), [[0; 4]; 16]);
    }

    #[test]
    fn mode_6_interpolates_between_two_colors() {
        // 模式 6：单子集，7 位端点加 p 位，4 位下标。
        let mut w = Writer::new();
        w.put(1 << 6, 7);
        for pair in [(100, 0), (50, 0), (25, 0), (127, 0)] {
            w.put(pair.0, 7).put(pair.1, 7);
        }
        w.put(1, 1).put(0, 1); // p 位
        w.put(0, 3); // 第一个像素的下标只有 3 位（锚点）
        w.put(0xF, 4); // 第二个像素用满端点 1
        for _ in 2..16 {
            w.put(0, 4);
        }
        let px = texels(&w.block());
        // 端点 0 = (100,50,25,127) 加 p 位 1 → 8 位 (201,101,51,255)，端点 1 全 0。
        assert_eq!(px[0], [201, 101, 51, 255]);
        assert_eq!(px[1], [0, 0, 0, 0]);
        assert_eq!(px[2], [201, 101, 51, 255]);
    }

    #[test]
    fn mode_1_cuts_the_block_in_two() {
        // 分区 0：右半边属于第二个子集。左边黑，右边白。
        let mut w = Writer::new();
        w.put(0b10, 2).put(0, 6);
        for _ in 0..3 {
            w.put(0, 6).put(0, 6).put(63, 6).put(63, 6);
        }
        w.put(0, 1).put(1, 1);
        w.put(0, 46);
        let px = texels(&w.block());
        for (i, p) in px.iter().enumerate() {
            let expected = if i % 4 < 2 {
                [0, 0, 0, 255]
            } else {
                [255, 255, 255, 255]
            };
            assert_eq!(*p, expected, "像素 {i}");
        }
    }

    #[test]
    fn rotation_swaps_alpha_with_a_color() {
        // 模式 5：颜色 (255, 0, 0)、透明度 128；旋转 1/2/3 分别把透明度与红/绿/蓝对调。
        let build = |rotation: u32| {
            let mut w = Writer::new();
            w.put(1 << 5, 6).put(rotation, 2);
            w.put(127, 7).put(127, 7); // R
            w.put(0, 7).put(0, 7); // G
            w.put(0, 7).put(0, 7); // B
            w.put(128, 8).put(128, 8); // A
            w.put(0, 31).put(0, 31);
            w.block()
        };
        assert_eq!(texels(&build(0))[5], [255, 0, 0, 128]);
        assert_eq!(texels(&build(1))[5], [128, 0, 0, 255]);
        assert_eq!(texels(&build(2))[5], [255, 128, 0, 0]);
        assert_eq!(texels(&build(3))[5], [255, 0, 128, 0]);
    }
}
