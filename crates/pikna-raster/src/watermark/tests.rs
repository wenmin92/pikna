use super::*;

fn base() -> Bitmap {
    Bitmap::from_argb(2, 2, vec![0xFF00_0000; 4], true)
}

#[test]
fn an_opaque_mark_replaces_what_is_under_it() {
    let mark = Bitmap::from_argb(1, 1, vec![0xFFFF_0000], true);
    let out = base().overlaid(&mark, 1, 1, 255);
    assert_eq!(out.px[3], 0xFFFF_0000);
    assert_eq!(out.px[0], 0xFF00_0000);
}

#[test]
fn translucency_and_opacity_compose_without_losing_premultiplied_alpha() {
    // 半透明红（已预乘：alpha 与红都是 128）；不透明度 128 再减半。
    let mark = Bitmap::from_argb(1, 1, vec![0x8080_0000], false);
    let out = base().overlaid(&mark, 0, 0, 128);
    assert_eq!(out.px[0], 0xFF40_0000, "黑底上剩下约四分之一红");
    let translucent_base = Bitmap::from_argb(1, 1, vec![0x6400_3200], false);
    let out = translucent_base.overlaid(&mark, 0, 0, 200);
    for p in out.px {
        let a = p >> 24;
        assert!((p >> 16 & 0xFF) <= a && (p >> 8 & 0xFF) <= a && (p & 0xFF) <= a);
    }
}

#[test]
fn zero_opacity_and_outside_marks_change_nothing() {
    let mark = Bitmap::from_argb(1, 1, vec![0xFFFF_0000], true);
    assert_eq!(base().overlaid(&mark, 0, 0, 0).px, base().px);
    assert_eq!(base().overlaid(&mark, 5, 5, 255).px, base().px);
}

#[test]
fn marks_are_clipped_at_negative_coordinates() {
    let mark = Bitmap::from_argb(2, 2, vec![0xFF00_FF00; 4], true);
    let out = base().overlaid(&mark, -1, -1, 255);
    assert_eq!(out.px[0], 0xFF00_FF00);
    assert_eq!(out.px[1], 0xFF00_0000);
}

#[test]
fn nine_grid_positions_use_the_margin_from_their_own_side() {
    let base = (100, 50);
    let mark = (20, 10);
    let want = [
        (WatermarkPos::TopLeft, (5, 5)),
        (WatermarkPos::Top, (40, 5)),
        (WatermarkPos::TopRight, (75, 5)),
        (WatermarkPos::Left, (5, 20)),
        (WatermarkPos::Center, (40, 20)),
        (WatermarkPos::Right, (75, 20)),
        (WatermarkPos::BottomLeft, (5, 35)),
        (WatermarkPos::Bottom, (40, 35)),
        (WatermarkPos::BottomRight, (75, 35)),
    ];
    for (pos, xy) in want {
        assert_eq!(watermark_offset(base, mark, pos, 5), xy, "{pos:?}");
    }
    assert_eq!(
        watermark_offset(base, mark, WatermarkPos::TopRight, -3),
        (80, 0)
    );
}

#[test]
fn oversized_marks_may_start_outside_so_they_stay_centered() {
    assert_eq!(
        watermark_offset((10, 10), (30, 20), WatermarkPos::Center, 2),
        (-10, -5)
    );
}

fn text_mark(pos: WatermarkPos, margin: i32) -> TextWatermark {
    TextWatermark {
        w: 2,
        h: 2,
        coverage: vec![255; 4],
        color: 0xFFFF_0000,
        opacity: 100,
        pos,
        margin,
    }
}

#[test]
fn a_text_watermark_uses_its_grid_position_and_margin() {
    let base = Bitmap::from_argb(10, 5, vec![0xFF00_0000; 50], true);
    let out = base.text_watermarked(&text_mark(WatermarkPos::BottomRight, 1));
    assert_eq!(out.px[2 * 10 + 7], 0xFFFF_0000);
    assert_eq!(out.px[3 * 10 + 8], 0xFFFF_0000);
    assert_eq!(out.px[0], 0xFF00_0000, "其余像素不动");
}

#[test]
fn every_grid_position_is_honored_when_compositing_text() {
    let base = (10, 6);
    let want = [
        (WatermarkPos::TopLeft, (1, 1)),
        (WatermarkPos::Top, (4, 1)),
        (WatermarkPos::TopRight, (7, 1)),
        (WatermarkPos::Left, (1, 2)),
        (WatermarkPos::Center, (4, 2)),
        (WatermarkPos::Right, (7, 2)),
        (WatermarkPos::BottomLeft, (1, 3)),
        (WatermarkPos::Bottom, (4, 3)),
        (WatermarkPos::BottomRight, (7, 3)),
    ];
    for (pos, (x, y)) in want {
        let mut one = text_mark(pos, 1);
        one.coverage = vec![0; 4];
        one.coverage[0] = 255;
        let out = Bitmap::from_argb(base.0, base.1, vec![0xFF00_0000; base.0 * base.1], true)
            .text_watermarked(&one);
        assert_eq!(out.px[y * base.0 + x], 0xFFFF_0000, "{pos:?}");
    }
}

#[test]
fn text_watermark_opacity_scales_the_color() {
    let mut mark = text_mark(WatermarkPos::TopLeft, 0);
    mark.opacity = 50;
    let out = Bitmap::from_argb(4, 4, vec![0xFF00_0000; 16], true).text_watermarked(&mark);
    assert_eq!(out.px[0], 0xFF80_0000, "50% 的红落在黑底上是一半红");
    mark.opacity = 0;
    let out = Bitmap::from_argb(4, 4, vec![0xFF00_0000; 16], true).text_watermarked(&mark);
    assert_eq!(out.px[0], 0xFF00_0000, "不透明度为 0 什么也不画");
}

#[test]
fn empty_or_oversized_text_watermarks_are_safe() {
    let base = Bitmap::from_argb(4, 4, vec![0xFF00_0000; 16], true);
    let mut empty = text_mark(WatermarkPos::Center, 0);
    empty.coverage.clear();
    assert_eq!(base.text_watermarked(&empty).px, base.px, "空蒙版不动图");

    let mut big = text_mark(WatermarkPos::Center, 2);
    big.w = 6;
    big.h = 6;
    big.coverage = vec![255; 36];
    let out = base.text_watermarked(&big);
    assert!(
        out.px.iter().all(|&p| p == 0xFFFF_0000),
        "超大水印居中裁切后盖满小图"
    );
}
