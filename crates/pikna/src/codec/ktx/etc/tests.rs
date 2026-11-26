use std::collections::HashMap;

use texture2ddecoder as reference;

use super::super::samples::noise;
use super::*;

/// 把 `texture2ddecoder` 解出的一块（BGRA 的 32 位字、按行排）转成 RGBA 字节。
fn reference_block(block: &[u8], decode: fn(&[u8], &mut [u32])) -> [[u8; 4]; 16] {
    let mut out = [0u32; 16];
    decode(block, &mut out);
    out.map(|word| {
        let [b, g, r, a] = word.to_le_bytes();
        [r, g, b, a]
    })
}

/// 一块 ETC1/ETC2 的 RGB 用的是哪种模式（照规范里的判定顺序）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Mode {
    Individual,
    Differential,
    T,
    H,
    Planar,
}

fn mode(block: &[u8]) -> Mode {
    if block[3] & 2 == 0 {
        return Mode::Individual;
    }
    let sum = |c: usize| i32::from(block[c] >> 3) + signed3(block[c]);
    if !(0..32).contains(&sum(0)) {
        Mode::T
    } else if !(0..32).contains(&sum(1)) {
        Mode::H
    } else if !(0..32).contains(&sum(2)) {
        Mode::Planar
    } else {
        Mode::Differential
    }
}

/// 个别模式，两个基色都是 (8, 8, 8) → 136，两个表都是 0 号 (2, 8)，下标全 0。
const GRAY_BLOCK: [u8; 8] = [0x88, 0x88, 0x88, 0, 0, 0, 0, 0];

/// 一块里第 `x` 列，从上到下。
fn column(texels: &[[u8; 4]; 16], x: usize) -> [[u8; 4]; 4] {
    std::array::from_fn(|y| texels[y * 4 + x])
}

#[test]
fn the_tables_are_the_ones_in_the_specification() {
    // Khronos Data Format Specification 的 ETC1 修正表与表 133（EAC）
    for [small, large] in MODIFIERS {
        assert!(0 < small && small < large);
    }
    assert_eq!(MODIFIERS[0], [2, 8]);
    assert_eq!(MODIFIERS[7], [47, 183]);
    assert_eq!(DISTANCES, [3, 6, 11, 16, 23, 32, 41, 64]);
    // 规范里的例子：13 号表是 [-1, -2, -3, -10, 0, 1, 2, 9]
    assert_eq!(EAC_MODIFIERS[13], [-1, -2, -3, -10, 0, 1, 2, 9]);
    assert_eq!(EAC_MODIFIERS[15], [-3, -5, -7, -9, 2, 4, 6, 8]);
    // 每张表：负的四个递减，非负的四个递增，两端的幅度差不多
    for row in EAC_MODIFIERS {
        assert!(row[..4].windows(2).all(|p| p[0] > p[1]), "{row:?}");
        assert!(row[4..].windows(2).all(|p| p[0] < p[1]), "{row:?}");
        assert!(row[3] <= -9 && row[7] >= 8, "{row:?}");
    }
}

#[test]
fn the_individual_mode_gives_each_half_its_own_base_color_and_table() {
    // 第一个基色 (8, 8, 8) → 136，第二个 (4, 4, 4) → 68；
    // 第一半用 0 号表 (2, 8)，第二半用 1 号表 (5, 17)；下标全 0，即各加“小”的那个
    let mut block = [0x84, 0x84, 0x84, 0b0000_0100, 0, 0, 0, 0];
    let texels = Etc::Rgb.texels(&block);
    for (i, t) in texels.iter().enumerate() {
        let expect = if i % 4 < 2 { 138 } else { 73 };
        assert_eq!(*t, [expect, expect, expect, 255], "像素 {i}");
    }
    // 翻转位：改成上下两半
    block[3] |= 1;
    let texels = Etc::Rgb.texels(&block);
    for (i, t) in texels.iter().enumerate() {
        let expect = if i / 4 < 2 { 138 } else { 73 };
        assert_eq!(*t, [expect, expect, expect, 255], "像素 {i}");
    }
}

#[test]
fn the_two_index_bits_pick_plus_small_plus_large_minus_small_minus_large() {
    // 第 k 号像素（按列数）的下标：低位在后 16 位的第 k 位，高位在前 16 位的第 k 位。
    // 第一列从上到下：00、01、10、11
    let mut block = GRAY_BLOCK;
    block[4..].copy_from_slice(&[0x00, 0x0C, 0x00, 0x0A]);
    let texels = Etc::Rgb.texels(&block);
    let grays: Vec<u8> = column(&texels, 0).iter().map(|t| t[0]).collect();
    // 基色 136；0 号表 (2, 8)：+2、+8、−2、−8
    assert_eq!(grays, [138, 144, 134, 128]);
    // 别的像素下标是 00：+2
    assert_eq!(column(&texels, 3), [[138, 138, 138, 255]; 4]);
}

#[test]
fn the_differential_mode_adds_a_signed_difference_to_the_second_base_color() {
    // R：16 加 +3，G：8 加 −1（补码 111），B：31 加 0；差分位为 1，两个表都是 0 号 (2, 8)，下标全 0
    let block = [16 << 3 | 3, 8 << 3 | 7, 31 << 3, 0b0000_0010, 0, 0, 0, 0];
    let texels = Etc::Rgb.texels(&block);
    // 5 位放大：16 → 132，8 → 66，31 → 255，19 → 156，7 → 57；再各加 2（夹在 255 以内）
    assert_eq!(texels[0], [134, 68, 255, 255]);
    assert_eq!(texels[3], [158, 59, 255, 255]);
}

#[test]
fn punchthrough_makes_index_two_transparent_unless_the_opaque_bit_is_set() {
    // 差分写法的基色 (16, 16, 16) 加 0，→ 132
    let mut block = [0x80, 0x80, 0x80, 0b0000_0000, 0x00, 0x0C, 0x00, 0x0A];
    let texels = Etc::Rgba1.texels(&block);
    let first = column(&texels, 0);
    // 不透明位为 0：00 → 不变，01 → +大，10 → 全透明，11 → −大
    assert_eq!(first[0], [132, 132, 132, 255]);
    assert_eq!(first[1], [140, 140, 140, 255]);
    assert_eq!(first[2], [0, 0, 0, 0]);
    assert_eq!(first[3], [124, 124, 124, 255]);
    // 不透明位为 1：和普通的 RGB 块一样，没有透明的像素
    block[3] |= 0b10;
    let texels = Etc::Rgba1.texels(&block);
    assert_eq!(texels, Etc::Rgb.texels(&block));
    assert!(texels.iter().all(|t| t[3] == 255));
}

#[test]
fn eac_follows_the_examples_in_the_specification() {
    // 规范里的透明度例子：基值 103，13 号表，下标 3，倍数 2：103 − 10 × 2 = 83
    let block = [103, 2 << 4 | 13, 0x60, 0, 0, 0, 0, 0];
    assert_eq!(eac(&block, Eac::Alpha)[0], 83);
    // 第 4 号（按行排）像素的下标是 0：−1 × 2
    assert_eq!(eac(&block, Eac::Alpha)[1], 101);
    // 11 位的例子：基值 255，倍数 1，15 号表 [−3, −5, −7, −9, 2, 4, 6, 8]：
    // 下标 0 → 255 × 8 + 4 − 3 × 8 = 2020；下标 4 → 2060，夹到 2047
    let block = [255, 1 << 4 | 15, 0x10, 0, 0, 0, 0, 0];
    let values = eac(&block, Eac::Unsigned);
    assert_eq!(values[0], 2020);
    // 按列数的第 1 号像素，在按行排的第 4 个位置
    assert_eq!(values[4], 2047);
}

#[test]
fn a_multiplier_of_zero_means_no_scaling_for_alpha_and_one_eighth_for_eleven_bits() {
    // 13 号表，下标 3 是 −10
    let block = [100, 13, 0x60, 0, 0, 0, 0, 0];
    assert_eq!(eac(&block, Eac::Alpha)[0], 100);
    assert_eq!(eac(&block, Eac::Unsigned)[0], 100 * 8 + 4 - 10);
    assert_eq!(eac(&block, Eac::Signed)[0], 100 * 8 - 10);
}

#[test]
fn a_signed_base_of_minus_128_is_read_as_minus_127() {
    let a = [0x80, 1 << 4 | 13, 0x10, 0, 0, 0, 0, 0];
    let b = [0x81, 1 << 4 | 13, 0x10, 0, 0, 0, 0, 0];
    assert_eq!(eac(&a, Eac::Signed), eac(&b, Eac::Signed));
    assert_eq!(eac(&a, Eac::Signed)[4], -127 * 8);
    // 夹在 ±1023 之内：下标 7（+9）乘以倍数 15
    let high = [0x7F, 15 << 4 | 13, 0xE0, 0, 0, 0, 0, 0];
    assert_eq!(eac(&high, Eac::Signed)[0], 1023);
    // 下标 3（−10）
    let low = [0x81, 15 << 4 | 13, 0x60, 0, 0, 0, 0, 0];
    assert_eq!(eac(&low, Eac::Signed)[0], -1023);
}

#[test]
fn eleven_bits_are_shown_on_the_byte_range() {
    assert_eq!(byte(0, false), 0);
    assert_eq!(byte(2047, false), 255);
    assert_eq!(byte(1024, false), 128);
    // 有符号的：−1 到 1 摆进 0 到 255，0 是中灰
    assert_eq!(byte(-1023, true), 0);
    assert_eq!(byte(1023, true), 255);
    assert_eq!(byte(0, true), 128);
}

#[test]
fn single_channel_formats_are_gray_and_two_channel_ones_get_a_normal_z() {
    // 基值 128，13 号表，倍数 0，全部像素的下标设成 4（修正值 0）：无符号是 128 × 8 + 4 = 1028
    let mut block = [128, 13, 0, 0, 0, 0, 0, 0];
    let pattern: u64 = (0..16).fold(0, |bits, _| bits << 3 | 4);
    block[2..].copy_from_slice(&pattern.to_be_bytes()[2..]);
    let gray = Etc::R11 { signed: false }.texels(&block);
    assert!(gray.iter().all(|t| *t == [128, 128, 128, 255]), "{gray:?}");
    // 有符号：128 是 −128，按 −127 算，很暗
    let dark = Etc::R11 { signed: true }.texels(&block);
    assert!(dark
        .iter()
        .all(|t| t[0] == t[1] && t[0] == t[2] && t[3] == 255 && t[0] < 8));

    // 两个通道：都在中间附近，z 几乎是满的
    let mut pair = [0u8; 16];
    pair[..8].copy_from_slice(&block);
    pair[8..].copy_from_slice(&block);
    let texels = Etc::Rg11 { signed: false }.texels(&pair);
    assert!(texels
        .iter()
        .all(|t| t[0] == 128 && t[1] == 128 && t[3] == 255));
    assert!(texels.iter().all(|t| t[2] > 250), "{texels:?}");
}

#[test]
fn a_whole_picture_is_laid_out_block_by_block_and_clipped_at_the_edges() {
    // 5×3：2×1 块；第一块是 136 加 2，第二块是 68 加 2
    let mut data = Vec::new();
    data.extend(GRAY_BLOCK);
    data.extend([0x44, 0x44, 0x44, 0, 0, 0, 0, 0]);
    let rgba = Etc::Rgb.rgba(5, 3, &data).unwrap();
    assert_eq!(rgba.len(), 5 * 3 * 4);
    for y in 0..3 {
        for x in 0..5 {
            let at = (y * 5 + x) * 4;
            let expect = if x < 4 { 138 } else { 70 };
            assert_eq!(
                rgba[at..at + 4],
                [expect, expect, expect, 255],
                "({x}, {y})"
            );
        }
    }
    // 数据不够，就是 None
    assert!(Etc::Rgb.rgba(5, 3, &data[..15]).is_none());
    assert!(Etc::Rgba8.rgba(4, 4, &[0; 15]).is_none());
}

/// 随机块的个数：够多，每种模式都碰得到几千次。
const BLOCKS: usize = 60_000;

#[test]
fn random_rgb_blocks_match_an_independent_decoder() {
    let data = noise(BLOCKS * 8, 11);
    let mut seen = HashMap::new();
    for block in data.chunks_exact(8) {
        *seen.entry(mode(block)).or_insert(0) += 1;
        assert_eq!(
            Etc::Rgb.texels(block),
            reference_block(block, reference::decode_etc2_rgb_block),
            "{block:02X?}（{:?}）",
            mode(block)
        );
    }
    // 每种模式都真的比对过
    for m in [
        Mode::Individual,
        Mode::Differential,
        Mode::T,
        Mode::H,
        Mode::Planar,
    ] {
        assert!(
            seen.get(&m).copied().unwrap_or(0) > 500,
            "{m:?} 太少：{seen:?}"
        );
    }
}

#[test]
fn random_punchthrough_blocks_match_an_independent_decoder() {
    let data = noise(BLOCKS * 8, 12);
    let mut transparent = 0;
    for block in data.chunks_exact(8) {
        let mine = Etc::Rgba1.texels(block);
        let theirs = reference_block(block, reference::decode_etc2_rgba1_block);
        for (i, (a, b)) in mine.iter().zip(&theirs).enumerate() {
            // 全透明的像素，颜色没有意义（对方留着基色，这里清成 0）
            if b[3] == 0 {
                transparent += 1;
                assert_eq!(a[3], 0, "像素 {i}：{block:02X?}");
            } else {
                assert_eq!(a, b, "像素 {i}：{block:02X?}（{:?}）", mode(block));
            }
        }
    }
    assert!(transparent > 10_000, "全透明的像素太少：{transparent}");
}

#[test]
fn random_rgba_blocks_match_an_independent_decoder() {
    let data = noise(BLOCKS * 16, 13);
    for block in data.chunks_exact(16) {
        assert_eq!(
            Etc::Rgba8.texels(block),
            reference_block(block, reference::decode_etc2_rgba8_block),
            "{block:02X?}"
        );
    }
}

/// 按规范的字面意思把 11 位的 EAC 重写一遍，与 `eac` 的写法完全不同：下标是一个 48 位的大端整数，
/// 第 k 号像素（按列数）占从高位数起的第 k 个 3 位；结果按行排。
///
/// 为什么不用 `texture2ddecoder`：它解 R11、RG11 时把这 48 位当小端读（从整块的第 0 字节读起，
/// 连基值和倍数都算进去了），既不合规范，也与它自己解 RGBA8 里的透明度（大端、正确）不一致，
/// 所以那一半只拿来比 ETC2 与 RGBA8（见上面三个测试），11 位的这条路与这份逐字重写比。
fn literal_eleven(block: &[u8], signed: bool) -> [i32; 16] {
    let indices = block[2..8]
        .iter()
        .fold(0u64, |all, &b| all << 8 | u64::from(b));
    let multiplier = i32::from(block[1] >> 4);
    let table = EAC_MODIFIERS[usize::from(block[1] & 15)];
    // 倍数为 0 时按 1 算，否则是 倍数 × 8
    let step = if multiplier == 0 { 1 } else { multiplier * 8 };
    let mut out = [0; 16];
    for k in 0..16 {
        let modifier = table[(indices >> (45 - 3 * k) & 7) as usize];
        out[k % 4 * 4 + k / 4] = if signed {
            // −128 当 −127
            let base = i32::from(block[0] as i8).max(-127);
            (base * 8 + modifier * step).clamp(-1023, 1023)
        } else {
            (i32::from(block[0]) * 8 + 4 + modifier * step).clamp(0, 2047)
        };
    }
    out
}

#[test]
fn random_eleven_bit_blocks_match_a_literal_rewrite_of_the_specification() {
    let data = noise(BLOCKS * 16, 14);
    for block in data.chunks_exact(8) {
        for signed in [false, true] {
            let mode = Eac::eleven(signed);
            assert_eq!(
                eac(block, mode),
                literal_eleven(block, signed),
                "{block:02X?} signed={signed}"
            );
        }
    }
}

#[test]
fn eleven_bit_blocks_land_in_the_right_pixels_of_a_whole_block() {
    // 用 R11 与 RG11 的整块走一遍：每个像素的灰度或两个通道，与逐字重写的一致
    let data = noise(2_000 * 16, 15);
    for block in data.chunks_exact(16) {
        for signed in [false, true] {
            let (first, second) = (
                literal_eleven(&block[..8], signed),
                literal_eleven(&block[8..], signed),
            );
            let gray = Etc::R11 { signed }.texels(&block[..8]);
            let pair = Etc::Rg11 { signed }.texels(block);
            for (i, (x, y)) in first.into_iter().zip(second).enumerate() {
                let g = byte(x, signed);
                assert_eq!(gray[i], [g, g, g, 255], "{block:02X?}");
                assert_eq!(pair[i][..2], [g, byte(y, signed)], "{block:02X?}");
            }
        }
    }
}
