//! 调色板：图像不超过 256 种颜色时，PNG / GIF / BMP 可以改用索引色，体积小得多
//! （截图、图标、插画尤其明显），而且一个像素都不会变；颜色更多、或者用户要求减到更少时，
//! 先减色（见 [`Bitmap::quantize`]），再照样索引。
//!
//! 调色板项数不多时下标不必占满一个字节：PNG 可以每像素 1、2、4 位，BMP 可以 1、4 位，
//! 见 [`bits_for`] 与 [`pack`]。

use std::borrow::Cow;

use imago_raster::Bitmap;

/// 索引色图像。
pub struct Indexed {
    /// 调色板：预乘 ARGB；精确索引时按首次出现的顺序排列，全透明统一记作 0；
    /// 减色得来的全是不透明色，有全透明像素时它排在最后。
    pub colors: Vec<u32>,
    /// 每个像素的调色板下标，行优先。
    pub pixels: Vec<u8>,
}

/// 哈希表槽数：2 的幂，且远大于 256，保证探测很短。
const SLOTS: usize = 1024;
const EMPTY: u16 = u16::MAX;

fn slot_of(p: u32) -> usize {
    (p.wrapping_mul(0x9E37_79B1) >> 22) as usize
}

/// 颜色种类不超过 `limit`（至多 256）时返回索引色图像，否则 `None`。
///
/// 照片几百个像素之内就会超过上限，提前退出，所以对大图也很便宜。
pub fn index(bmp: &Bitmap, limit: usize) -> Option<Indexed> {
    assert!(limit <= 256, "索引色最多 256 种颜色");
    let mut table = [EMPTY; SLOTS];
    let mut colors: Vec<u32> = Vec::new();
    let mut pixels = Vec::with_capacity(bmp.px.len());
    for &raw in &bmp.px {
        // 全透明像素的颜色分量没有意义，归并成同一种
        let p = if raw >> 24 == 0 { 0 } else { raw };
        let mut slot = slot_of(p);
        let found = loop {
            let at = table[slot];
            if at == EMPTY {
                if colors.len() == limit {
                    return None;
                }
                table[slot] = colors.len() as u16;
                colors.push(p);
                break colors.len() - 1;
            }
            if colors[at as usize] == p {
                break at as usize;
            }
            slot = (slot + 1) % SLOTS;
        };
        pixels.push(found as u8);
    }
    Some(Indexed { colors, pixels })
}

/// 调色板颜色的非预乘 `(r, g, b, a)`。
pub fn straight(color: u32) -> [u8; 4] {
    Bitmap::from_argb(1, 1, vec![color], color >> 24 == 255).to_rgba8()[..4]
        .try_into()
        .expect("一个像素就是 4 个字节")
}

/// 去掉半透明：完全透明的保持透明，其余叠到 `bg`（`0xRRGGBB`）上，
/// 得到只有“透明 / 不透明”两种像素的位图。
pub fn binary_alpha(bmp: &Bitmap, bg: u32) -> Bitmap {
    let mut flat = bmp.flattened(bg);
    for (f, o) in flat.px.iter_mut().zip(&bmp.px) {
        if o >> 24 == 0 {
            *f = 0;
        }
    }
    flat.opaque = bmp.opaque;
    flat
}

/// 索引色图像，调色板至多 `limit` 项（2..=256）：颜色不超过它就原样索引，一个像素都不变；
/// 超过就减色，`dither` 说要不要抖动。
///
/// `keep_alpha` 说调色板里能不能有半透明的项（PNG 的 tRNS 能，GIF 与 BMP 不能）。
/// 不能、或者精确索引不下而得减色时，半透明的像素先叠到 `background` 上，只有全透明的保持透明。
pub fn fit(bmp: &Bitmap, limit: usize, dither: bool, background: u32, keep_alpha: bool) -> Indexed {
    let limit = limit.clamp(2, 256);
    if keep_alpha {
        if let Some(exact) = index(bmp, limit) {
            return exact;
        }
    }
    let flat;
    let bmp = if bmp.opaque {
        bmp
    } else {
        flat = binary_alpha(bmp, background);
        &flat
    };
    if let Some(exact) = index(bmp, limit) {
        return exact;
    }
    let reduced = bmp.quantize(limit, dither);
    Indexed {
        colors: reduced.colors,
        pixels: reduced.pixels,
    }
}

/// `colors` 项的调色板，下标最少要几位：1、2、4 或 8。
pub fn bits_for(colors: usize) -> u8 {
    match colors {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    }
}

/// 把每像素一字节的下标装成每像素 `bits`（1、2、4、8）位：高位在前，每行各自补齐到整字节
/// （PNG 与 BMP 都这么放）。下标得小于 `1 << bits`。8 位不用装，原样借出。
pub fn pack(pixels: &[u8], width: usize, bits: u8) -> Cow<'_, [u8]> {
    if bits >= 8 || width == 0 {
        return Cow::Borrowed(pixels);
    }
    let bits = usize::from(bits);
    let per_byte = 8 / bits;
    let stride = width.div_ceil(per_byte);
    let mut packed = vec![0u8; stride * (pixels.len() / width)];
    for (row, line) in pixels.chunks(width).zip(packed.chunks_mut(stride)) {
        for (i, &index) in row.iter().enumerate() {
            debug_assert!(
                usize::from(index) < 1 << bits,
                "下标 {index} 装不进 {bits} 位"
            );
            line[i / per_byte] |= index << (8 - bits * (i % per_byte + 1));
        }
    }
    Cow::Owned(packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_palettes_are_exact_and_in_first_seen_order() {
        let px = vec![
            0xFF0000FF, 0xFF00FF00, 0xFF0000FF, 0, 0x00123456, 0xFF00FF00,
        ];
        let b = Bitmap::from_argb(6, 1, px, false);
        let ix = index(&b, 256).unwrap();
        // 全透明的两种写法归成一种
        assert_eq!(ix.colors, vec![0xFF0000FF, 0xFF00FF00, 0]);
        assert_eq!(ix.pixels, vec![0, 1, 0, 2, 2, 1]);
    }

    #[test]
    fn too_many_colors_give_up_early() {
        let px: Vec<u32> = (0..300u32).map(|i| 0xFF00_0000 | i).collect();
        let b = Bitmap::from_argb(300, 1, px, true);
        assert!(index(&b, 256).is_none());
    }

    #[test]
    fn exactly_the_limit_still_fits() {
        let px: Vec<u32> = (0..256u32).map(|i| 0xFF00_0000 | (i * 0x010101)).collect();
        let b = Bitmap::from_argb(256, 1, px.clone(), true);
        let ix = index(&b, 256).unwrap();
        assert_eq!(ix.colors, px);
        assert_eq!(ix.pixels, (0..=255u8).collect::<Vec<_>>());
        assert!(index(&b, 255).is_none());
    }

    #[test]
    fn straight_colors_undo_premultiplication() {
        assert_eq!(straight(0xFF102030), [0x10, 0x20, 0x30, 255]);
        assert_eq!(straight(0), [0, 0, 0, 0]);
        assert_eq!(straight(0x80402000), [128, 64, 0, 128]);
    }

    #[test]
    fn semi_transparent_pixels_are_matted_but_empty_ones_stay_empty() {
        let b = Bitmap::from_rgba8(3, 1, &[255, 0, 0, 255, 0, 0, 255, 128, 9, 9, 9, 0]);
        let bin = binary_alpha(&b, 0xFFFFFF);
        assert_eq!(bin.px[0], 0xFFFF0000);
        assert_eq!(bin.px[1] >> 24, 255, "半透明变成不透明");
        assert!(
            bin.px[1] & 0xFF == 255 && (bin.px[1] >> 16) & 0xFF >= 126,
            "叠在白色上"
        );
        assert_eq!(bin.px[2], 0, "全透明保持透明");
        assert!(!bin.opaque);
    }

    #[test]
    fn indexes_take_as_few_bits_as_the_palette_allows() {
        let bits: Vec<u8> = [1, 2, 3, 4, 5, 16, 17, 255, 256]
            .iter()
            .map(|&n| bits_for(n))
            .collect();
        assert_eq!(bits, vec![1, 1, 2, 2, 4, 4, 8, 8, 8]);
        // 刚好装得下：下标最大是 n - 1
        for n in 1..=256usize {
            assert!(n <= 1 << bits_for(n), "{n} 项装进 {} 位", bits_for(n));
        }
    }

    #[test]
    fn packed_indexes_go_high_bit_first_and_every_row_ends_on_a_byte() {
        // 一位：10110010 | 1 + 补齐
        let one = [1, 0, 1, 1, 0, 0, 1, 0, 1];
        assert_eq!(&*pack(&one, 9, 1), &[0b1011_0010, 0b1000_0000]);
        // 两行，各 3 个像素，每个 2 位：每行一个字节
        assert_eq!(
            &*pack(&[3, 0, 2, 1, 1, 3], 3, 2),
            &[0b1100_1000, 0b0101_1100]
        );
        // 四位：奇数宽度，末尾补零
        assert_eq!(&*pack(&[0xA, 0x5, 0xF], 3, 4), &[0xA5, 0xF0]);
        // 八位原样借出，不复制
        let bytes = [7u8, 8, 9];
        assert!(matches!(pack(&bytes, 3, 8), Cow::Borrowed(b) if b == bytes));
    }

    #[test]
    fn packing_loses_nothing() {
        for bits in [1u8, 2, 4] {
            for width in [1usize, 2, 3, 7, 8, 9, 31] {
                let height = 3;
                let max = 1u8 << bits;
                let pixels: Vec<u8> = (0..width * height)
                    .map(|i| (i as u8).wrapping_mul(5).wrapping_add(1) % max)
                    .collect();
                let packed = pack(&pixels, width, bits);
                let per = 8 / usize::from(bits);
                let stride = width.div_ceil(per);
                assert_eq!(packed.len(), stride * height, "{bits} 位，宽 {width}");
                let back: Vec<u8> = (0..height)
                    .flat_map(|y| {
                        let line = packed[y * stride..(y + 1) * stride].to_vec();
                        (0..width).map(move |x| {
                            let shift = 8 - usize::from(bits) * (x % per + 1);
                            (line[x / per] >> shift) & (max - 1)
                        })
                    })
                    .collect();
                assert_eq!(back, pixels, "{bits} 位，宽 {width}");
            }
        }
    }

    /// 红绿蓝的细微渐变：没有两个像素颜色相同。
    fn gradient(w: usize, h: usize, alpha: bool) -> Bitmap {
        let px: Vec<u32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as u32, (i / w) as u32);
                let a = if alpha && i % 5 == 0 { 0 } else { 255 };
                if a == 0 {
                    0
                } else {
                    0xFF00_0000
                        | (x * 255 / w as u32) << 16
                        | (y * 255 / h as u32) << 8
                        | ((x + y) & 0xFF)
                }
            })
            .collect();
        Bitmap::from_argb(w, h, px, !alpha)
    }

    #[test]
    fn fitting_keeps_an_image_that_already_fits_exactly() {
        let px = vec![0xFF0000FF, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF];
        let b = Bitmap::from_argb(4, 1, px, true);
        for dither in [false, true] {
            let ix = fit(&b, 4, dither, 0xFFFFFF, false);
            assert_eq!(ix.colors, vec![0xFF0000FF, 0xFF00FF00, 0xFFFFFFFF]);
            assert_eq!(ix.pixels, vec![0, 1, 0, 2]);
        }
    }

    #[test]
    fn fitting_reduces_an_image_with_too_many_colours_to_the_limit() {
        let b = gradient(64, 48, false);
        for limit in [2, 16, 100, 256] {
            let ix = fit(&b, limit, false, 0xFFFFFF, true);
            assert!(ix.colors.len() <= limit, "{limit}：{}", ix.colors.len());
            assert_eq!(ix.pixels.len(), 64 * 48);
            assert!(ix.pixels.iter().all(|&k| usize::from(k) < ix.colors.len()));
        }
        // 限制小于 2 当 2 用
        assert!(fit(&b, 0, false, 0xFFFFFF, true).colors.len() <= 2);
    }

    #[test]
    fn a_translucent_palette_entry_is_kept_only_where_the_format_can_hold_it() {
        let half = 0x80_40_20_00;
        let b = Bitmap::from_argb(3, 1, vec![half, 0xFF112233, 0], false);
        let kept = fit(&b, 8, false, 0xFFFFFF, true);
        assert!(kept.colors.contains(&half), "PNG：半透明的项原样留着");
        let matted = fit(&b, 8, false, 0xFFFFFF, false);
        assert!(
            matted.colors.iter().all(|&c| c >> 24 == 255 || c == 0),
            "GIF 与 BMP：半透明的叠到背景上，只剩全透明与不透明"
        );
        assert!(matted.colors.contains(&0));
    }

    #[test]
    fn matting_happens_before_reducing_so_the_palette_has_no_translucent_colour() {
        let mut px = gradient(40, 40, true).px;
        // 再掺进一批半透明的
        for p in px.iter_mut().skip(1).step_by(9) {
            *p = 0x80_30_20_10;
        }
        let b = Bitmap::from_argb(40, 40, px, false);
        for keep_alpha in [false, true] {
            let ix = fit(&b, 16, true, 0xFFFFFF, keep_alpha);
            assert!(ix.colors.len() <= 16);
            assert!(
                ix.colors.iter().all(|&c| c >> 24 == 255 || c == 0),
                "{keep_alpha}"
            );
            let clear = ix.colors.iter().position(|&c| c == 0);
            assert_eq!(clear, Some(ix.colors.len() - 1), "全透明的那一项排在最后");
        }
    }
}
