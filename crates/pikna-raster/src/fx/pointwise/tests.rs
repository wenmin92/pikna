use super::equalize;
use crate::fx::tests::{assert_premultiplied, noise, rgb_at, solid};
use crate::Bitmap;

/// 灰度横条：第 `i` 列的灰度是 `f(i)`，高 `h` 行。
fn gray_strip(w: usize, h: usize, f: impl Fn(usize) -> u8) -> Bitmap {
    let row: Vec<u8> = (0..w).map(f).collect();
    Bitmap::from_gray8(w, h, &row.repeat(h))
}

fn grays(b: &Bitmap) -> Vec<u32> {
    b.px.iter().map(|p| p & 0xFF).collect()
}

#[test]
fn an_even_spread_of_levels_is_already_equalized() {
    // 256 个色阶各出现同样多次：累积分布就是一条直线，映射是恒等
    let img = gray_strip(256, 4, |i| i as u8);
    assert_eq!(equalize(&img).px, img.px);
}

#[test]
fn a_dull_image_is_stretched_to_the_full_range() {
    // 40 个色阶（100..=139）各出现同样多次
    let img = gray_strip(40, 5, |i| 100 + i as u8);
    // 每行都一样，看第一行就够
    let out = grays(&equalize(&img))[..40].to_vec();
    assert_eq!(out[0], 0, "最暗的落到 0");
    assert_eq!(out[39], 255, "最亮的落到 255");
    assert!(
        out.windows(2).all(|w| w[0] < w[1]),
        "次序不变，且每档都分开了：{out:?}"
    );
    // 均匀地铺开：相邻两档的间隔都在 255/39 ≈ 6.5 上下
    for w in out.windows(2) {
        assert!((6..=7).contains(&(w[1] - w[0])), "{out:?}");
    }
}

#[test]
fn equalizing_never_reorders_brightness() {
    let img = noise(60, 40, 5, false);
    let out = equalize(&img);
    let v = |p: u32| ((p >> 16) & 0xFF).max((p >> 8) & 0xFF).max(p & 0xFF);
    // 明度大的像素，结果的明度不会更小
    let mut pairs: Vec<(u32, u32)> = img
        .px
        .iter()
        .zip(&out.px)
        .map(|(&a, &b)| (v(a), v(b)))
        .collect();
    pairs.sort_unstable();
    assert!(pairs.windows(2).all(|w| w[0].1 <= w[1].1));
    assert_eq!(pairs[0].1, 0);
    assert_eq!(pairs[pairs.len() - 1].1, 255);
}

#[test]
fn flat_images_and_images_with_nothing_to_count_stay_as_they_are() {
    let flat = solid(8, 8, 0xFF336699);
    assert_eq!(equalize(&flat).px, flat.px);
    let black = solid(4, 4, 0xFF000000);
    assert_eq!(equalize(&black).px, black.px);
    let glass = Bitmap::from_argb(5, 5, vec![0; 25], false);
    assert_eq!(equalize(&glass).px, glass.px);
    let empty = Bitmap::from_argb(0, 0, vec![], true);
    assert!(equalize(&empty).px.is_empty());
}

#[test]
fn colors_are_scaled_in_proportion_so_hue_and_saturation_survive() {
    // 三种色调，明度（最大分量）分别是 80、120、160，色相相同的像素比例不变
    let img = Bitmap::from_rgb8(3, 1, &[80, 40, 20, 120, 60, 30, 160, 80, 40]);
    let out = equalize(&img);
    let (a, b, c) = (rgb_at(&out, 0, 0), rgb_at(&out, 1, 0), rgb_at(&out, 2, 0));
    assert_eq!(a.0, 0, "最暗的明度落到 0，整个像素变黑");
    assert_eq!(c.0, 255, "最亮的明度落到 255");
    // 中间那个：红、绿、蓝仍是 4 : 2 : 1
    assert_eq!(b.0, b.1 * 2);
    assert!(b.1.abs_diff(b.2 * 2) <= 1, "{b:?}");
    assert!(c.1.abs_diff(128) <= 1 && c.2.abs_diff(64) <= 1, "{c:?}");
}

#[test]
fn fully_transparent_pixels_take_no_part_in_the_count() {
    // 左半是一段 100..=139 的渐变，右半全透明
    let strip = gray_strip(40, 2, |i| 100 + i as u8);
    let mut wide = Bitmap::from_argb(80, 2, vec![0; 160], false);
    for y in 0..2 {
        wide.px[y * 80..y * 80 + 40].copy_from_slice(&strip.px[y * 40..(y + 1) * 40]);
    }
    let out = equalize(&wide);
    let alone = equalize(&strip);
    for y in 0..2 {
        assert_eq!(
            &out.px[y * 80..y * 80 + 40],
            &alone.px[y * 40..(y + 1) * 40]
        );
        assert!(out.px[y * 80 + 40..(y + 1) * 80].iter().all(|&p| p == 0));
    }
}

#[test]
fn translucent_images_keep_alpha_and_the_premultiplied_invariant() {
    let img = noise(40, 30, 6, true);
    let out = equalize(&img);
    assert_premultiplied(&out);
    for (a, b) in img.px.iter().zip(&out.px) {
        assert_eq!(a >> 24, b >> 24);
    }
}
