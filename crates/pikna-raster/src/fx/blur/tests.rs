use super::{gaussian, soft_focus};
use crate::fx::tests::{assert_premultiplied, noise, rgb_at, solid};
use crate::Bitmap;

/// 左半白、右半黑。
fn white_then_black(w: usize, h: usize) -> Bitmap {
    let mut img = solid(w, h, 0xFF000000);
    for y in 0..h {
        img.px[y * w..y * w + w / 2].fill(0xFFFFFFFF);
    }
    img
}

#[test]
fn soft_focus_leaves_flat_areas_and_zero_amount_alone() {
    let flat = solid(20, 12, 0xFF6699CC);
    assert_eq!(
        soft_focus(&flat, 3.0, 100).px,
        flat.px,
        "平坦处不会被整体提亮"
    );
    let img = noise(20, 12, 1, true);
    assert_eq!(soft_focus(&img, 3.0, 0).px, img.px);
}

#[test]
fn soft_focus_lights_up_the_dark_side_of_an_edge_only() {
    let img = white_then_black(40, 9);
    let out = soft_focus(&img, 2.0, 100);
    // 白的一侧分毫不动（模糊版不会比白更亮）
    for y in 0..9 {
        for x in 0..20 {
            assert_eq!(out.px[y * 40 + x], 0xFFFFFFFF, "({x},{y})");
        }
    }
    // 黑的一侧紧挨着边的地方被照亮，越远越暗，远处还是黑的
    let near = rgb_at(&out, 20, 4).0;
    let mid = rgb_at(&out, 22, 4).0;
    let far = rgb_at(&out, 36, 4).0;
    assert!(near > 60 && near > mid && mid > far, "{near} {mid} {far}");
    assert_eq!(far, 0);
}

#[test]
fn soft_focus_amount_scales_the_glow_and_never_darkens() {
    let img = noise(48, 32, 2, false);
    let lite = soft_focus(&img, 3.0, 40);
    let full = soft_focus(&img, 3.0, 100);
    let blurred = gaussian(&img, 3.0);
    for i in 0..img.px.len() {
        for s in [16u32, 8, 0] {
            let c = (img.px[i] >> s) & 0xFF;
            let (l, f, q) = (
                (lite.px[i] >> s) & 0xFF,
                (full.px[i] >> s) & 0xFF,
                (blurred.px[i] >> s) & 0xFF,
            );
            assert!(c <= l && l <= f, "像素 {i} 通道 {s}：{c} {l} {f}");
            // 浓度拉满就是“取较亮的”
            assert_eq!(f, c.max(q), "像素 {i} 通道 {s}");
        }
    }
}

#[test]
fn soft_focus_glow_does_not_leak_into_transparent_pixels() {
    // 一块不透明的白漂在透明里：光晕不会晕到透明的像素上，alpha 一个也不动
    let mut img = Bitmap::from_argb(21, 21, vec![0; 441], false);
    for y in 8..13 {
        for x in 8..13 {
            img.px[y * 21 + x] = 0xFFFFFFFF;
        }
    }
    let out = soft_focus(&img, 3.0, 100);
    assert_premultiplied(&out);
    for (a, b) in img.px.iter().zip(&out.px) {
        assert_eq!(a >> 24, b >> 24);
        if a >> 24 == 0 {
            assert_eq!(*b, 0);
        }
    }
    // 半透明的邻居也不会超过它自己的 alpha
    let faint = noise(30, 20, 3, true);
    assert_premultiplied(&soft_focus(&faint, 2.0, 100));
}
