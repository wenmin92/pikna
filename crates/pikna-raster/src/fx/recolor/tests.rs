use super::{hsv_to_rgb, hue_of, lum, pure, recolor, tint};
use crate::fx::tests::{assert_premultiplied, noise, rgb_at};
use crate::Bitmap;

fn one(r: u8, g: u8, b: u8) -> Bitmap {
    Bitmap::from_rgb8(1, 1, &[r, g, b])
}

fn rgb(b: &Bitmap) -> (u32, u32, u32) {
    rgb_at(b, 0, 0)
}

/// 颜色的色相（度，0..360）；灰色没有色相，返回 None。
fn hue_deg((r, g, b): (u32, u32, u32)) -> Option<f64> {
    let [r, g, b] = [r, g, b].map(f64::from);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max == min {
        return None;
    }
    let d = max - min;
    let sector = if max == r {
        (g - b) / d
    } else if max == g {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    };
    Some((sector * 60.0).rem_euclid(360.0))
}

fn hue_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs();
    d.min(360.0 - d)
}

// ---------- 颜色滤镜 ----------

#[test]
fn pure_colors_sit_on_the_hue_wheel() {
    assert_eq!(pure(0), [255, 0, 0]);
    assert_eq!(pure(60), [255, 255, 0]);
    assert_eq!(pure(120), [0, 255, 0]);
    assert_eq!(pure(180), [0, 255, 255]);
    assert_eq!(pure(240), [0, 0, 255]);
    assert_eq!(pure(300), [255, 0, 255]);
    assert_eq!(pure(30), [255, 128, 0]);
    assert_eq!(pure(360), pure(0), "转一圈回到原处");
    assert_eq!(pure(725), pure(5));
}

#[test]
fn tint_with_no_density_changes_nothing() {
    let img = noise(13, 9, 1, true);
    assert_eq!(tint(&img, 200, 0).px, img.px);
}

#[test]
fn tint_keeps_the_brightness_of_every_pixel() {
    let img = noise(64, 48, 2, false);
    for (hue, density) in [(30, 25), (210, 60), (120, 100)] {
        let out = tint(&img, hue, density);
        for (a, b) in img.px.iter().zip(&out.px) {
            let l = |p: u32| {
                lum([
                    ((p >> 16) & 0xFF) as i32,
                    ((p >> 8) & 0xFF) as i32,
                    (p & 0xFF) as i32,
                ])
            };
            assert!(
                (l(*a) - l(*b)).abs() <= 2,
                "色相 {hue} 浓度 {density}：{a:#x} → {b:#x}"
            );
        }
    }
}

#[test]
fn tint_warms_gray_leaves_black_and_white_and_goes_single_hue_at_full_density() {
    // 橙色滤镜下的中灰：偏红偏黄、蓝最少
    let (r, g, b) = rgb(&tint(&one(128, 128, 128), 30, 100));
    assert!(r > g && g > b, "{r},{g},{b}");
    assert!(hue_distance(hue_deg((r, g, b)).expect("有色相"), 30.0) <= 2.0);
    // 亮度不变，所以纯黑纯白无从着色
    for hue in [0, 90, 200] {
        assert_eq!(rgb(&tint(&one(255, 255, 255), hue, 100)), (255, 255, 255));
        assert_eq!(rgb(&tint(&one(0, 0, 0), hue, 100)), (0, 0, 0));
    }
    // 浓度拉满：不管原来是什么颜色，中等亮度的像素都落在滤镜色相上
    for hue in [0, 60, 150, 240, 300] {
        for src in [(120, 140, 90), (60, 60, 200), (200, 100, 100)] {
            let out = rgb(&tint(&one(src.0, src.1, src.2), hue, 100));
            let h = hue_deg(out).expect("有色相");
            assert!(
                hue_distance(h, f64::from(hue)) <= 3.0,
                "{src:?} → {out:?} 色相 {h} 要 {hue}"
            );
        }
    }
}

#[test]
fn tint_density_is_a_linear_mix() {
    let src = one(100, 150, 200);
    let full = rgb(&tint(&src, 10, 100));
    let half = rgb(&tint(&src, 10, 50));
    for (h, (f, o)) in
        [half.0, half.1, half.2]
            .into_iter()
            .zip([(full.0, 100u32), (full.1, 150), (full.2, 200)])
    {
        let want = (f + o) / 2;
        assert!(
            h.abs_diff(want) <= 1,
            "一半浓度应在原色与满浓度的中间：{h} 与 {want}"
        );
    }
}

// ---------- 替换颜色 ----------

#[test]
fn replacing_the_hue_turns_the_selected_colors() {
    // 红 → 转 120° → 绿
    assert_eq!(
        rgb(&recolor(&one(255, 0, 0), 0, 30, 120, 0, 0)),
        (0, 255, 0)
    );
    // 蓝 → 转 −120° → 绿
    assert_eq!(
        rgb(&recolor(&one(0, 0, 255), 240, 30, -120, 0, 0)),
        (0, 255, 0)
    );
    // 目标色相跨过 0°（350° 到 10°）也要选得到：色相 5° 的红偏橙，转 60° 后在 65° 上下
    let out = rgb(&recolor(&one(255, 21, 0), 350, 40, 60, 0, 0));
    let h = hue_deg(out).expect("有色相");
    assert!(hue_distance(h, 65.0) <= 2.0, "{out:?} 色相 {h}");
}

#[test]
fn colors_outside_the_range_and_grays_are_left_exactly_alone() {
    // 目标红色、范围 30°：绿、蓝、青都不在其中
    for p in [(0, 255, 0), (0, 0, 255), (0, 200, 200), (90, 160, 40)] {
        assert_eq!(
            rgb(&recolor(&one(p.0, p.1, p.2), 0, 30, 100, 50, 50)),
            (p.0 as u32, p.1 as u32, p.2 as u32)
        );
    }
    // 灰色与近乎灰色的没有稳定的色相，不选
    for p in [(0, 0, 0), (128, 128, 128), (255, 255, 255), (130, 128, 128)] {
        assert_eq!(
            rgb(&recolor(&one(p.0, p.1, p.2), 0, 180, 100, 50, 50)),
            (p.0 as u32, p.1 as u32, p.2 as u32)
        );
    }
}

#[test]
fn the_inner_half_of_the_range_is_fully_replaced_and_the_rest_fades() {
    // 范围 60°：色相离目标 30° 以内整个转 60°；再往外渐渐变少，到 60° 外就不动了
    let at = |hue: f64| {
        let rgb = hsv_to_rgb(hue as f32, 1.0, 1.0).map(|c| (c * 255.0).round() as u8);
        recolor(&one(rgb[0], rgb[1], rgb[2]), 120, 60, 60, 0, 0)
    };
    let shifted = |hue: f64| {
        let out = rgb(&at(hue));
        hue_distance(hue_deg(out).expect("有色相"), hue)
    };
    for h in [100.0, 120.0, 140.0] {
        assert!(
            (shifted(h) - 60.0).abs() <= 2.0,
            "{h}° 在里面一半，要整个转 60°，实际 {}",
            shifted(h)
        );
    }
    let (a, b, c) = (shifted(155.0), shifted(170.0), shifted(179.0));
    assert!(a > b && b > c && c > 0.0, "越靠外转得越少：{a} {b} {c}");
    assert!(shifted(185.0) < 1.0, "超出范围不动");
}

#[test]
fn saturation_and_lightness_adjust_only_what_is_selected() {
    let red = one(255, 0, 0);
    let near = |got: (u32, u32, u32), want: (u32, u32, u32)| {
        got.0.abs_diff(want.0) <= 1 && got.1.abs_diff(want.1) <= 1 && got.2.abs_diff(want.2) <= 1
    };
    // 饱和度降到底：同亮度的灰（红的亮度是 0.30·255 ≈ 77）
    let got = rgb(&recolor(&red, 0, 30, 0, -100, 0));
    assert!(
        got.0 == got.1 && got.1 == got.2 && near(got, (77, 77, 77)),
        "{got:?}"
    );
    // 减一半：灰与红各占一半
    let got = rgb(&recolor(&red, 0, 30, 0, -50, 0));
    assert!(near(got, (166, 38, 38)), "{got:?}");
    // 亮度加满是白，减满是黑，加一半是粉
    assert_eq!(rgb(&recolor(&red, 0, 30, 0, 0, 100)), (255, 255, 255));
    assert_eq!(rgb(&recolor(&red, 0, 30, 0, 0, -100)), (0, 0, 0));
    let got = rgb(&recolor(&red, 0, 30, 0, 0, 50));
    assert!(near(got, (255, 128, 128)), "{got:?}");
    // 饱和度加满：比原来更鲜艳（暗红 → 更红、更暗的另外两路被压低），且不越界
    let dull = rgb(&recolor(&one(160, 100, 100), 0, 30, 0, 100, 0));
    assert!(dull.0 > 160 && dull.1 < 100 && dull.2 < 100, "{dull:?}");
    // 没选中的绿不受影响
    assert_eq!(
        rgb(&recolor(&one(0, 255, 0), 0, 30, 0, -100, -100)),
        (0, 255, 0)
    );
}

#[test]
fn replace_keeps_alpha_and_the_premultiplied_invariant() {
    let img = noise(37, 23, 3, true);
    let out = recolor(&img, 40, 90, 70, 30, 20);
    assert_premultiplied(&out);
    for (a, b) in img.px.iter().zip(&out.px) {
        assert_eq!(a >> 24, b >> 24);
    }
    assert_premultiplied(&tint(&img, 40, 70));
}

#[test]
fn a_pixel_gives_the_hue_to_pick() {
    assert_eq!(hue_of(0xFFFF0000), Some(0));
    assert_eq!(hue_of(0xFFFFFF00), Some(60));
    assert_eq!(hue_of(0xFF00FF00), Some(120));
    assert_eq!(hue_of(0xFF00FFFF), Some(180));
    assert_eq!(hue_of(0xFF0000FF), Some(240));
    assert_eq!(hue_of(0xFFFF00FF), Some(300));
    // 359.8° 四舍五入成 360°，要回到 0°
    assert_eq!(hue_of(0xFFFF0001), Some(0));
    // 灰色、近乎灰色（饱和度不到 10%）、全透明：没有可靠的色相
    assert_eq!(hue_of(0xFF808080), None);
    assert_eq!(hue_of(0xFF858080), None);
    assert_eq!(hue_of(0xFF000000), None);
    assert_eq!(hue_of(0), None);
    // 半透明的像素是预乘的：(128,0,0) 在 alpha 128 下其实是纯红
    assert_eq!(hue_of(0x80800000), Some(0));
    // 取到的色相就是替换颜色认得出的：拿它当目标，这个像素必被选中
    let p = 0xFF3366CC;
    let hue = hue_of(p).expect("有色相");
    let img = Bitmap::from_argb(1, 1, vec![p], true);
    assert_ne!(recolor(&img, hue, 10, 90, 0, 0).px, img.px);
}

#[test]
fn out_of_range_parameters_are_clamped_not_trusted() {
    let img = noise(16, 16, 4, false);
    assert_eq!(
        recolor(&img, 360 + 40, 5000, 4000, 900, -900).px,
        recolor(&img, 40, 180, 180, 100, -100).px
    );
    assert_eq!(tint(&img, 40, 5000).px, tint(&img, 40, 100).px);
    // 范围 0 当作 1，不会除以零
    assert_eq!(
        recolor(&img, 40, 0, 90, 0, 0).px,
        recolor(&img, 40, 1, 90, 0, 0).px
    );
}
