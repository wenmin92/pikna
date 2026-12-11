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

fn image_mark(w: usize, h: usize, px: u32) -> ImageWatermark {
    ImageWatermark {
        mark: Bitmap::from_argb(w, h, vec![px; w * h], px >> 24 == 0xFF),
        scale: WatermarkScale::Original,
        opacity: 100,
        pos: WatermarkPos::BottomRight,
        margin: 0,
    }
}

#[test]
fn original_size_image_watermark_composites_with_alpha() {
    // 2×2 底图全黑；1×1 半透明红（预乘）原始尺寸叠在右下
    let out = base().image_watermarked(&image_mark(1, 1, 0x8080_0000));
    assert_eq!(out.px[3], 0xFF80_0000, "半透明红盖在黑上还是红");
    assert_eq!(out.px[0], 0xFF00_0000, "别的像素不动");
}

#[test]
fn width_percent_is_measured_against_the_base_and_keeps_aspect_ratio() {
    let mark = image_mark(10, 4, 0xFFFF_0000);
    assert_eq!(mark.scaled_size((100, 50)), (10, 4), "原始尺寸不变");
    let scaled = ImageWatermark {
        scale: WatermarkScale::WidthPercent(50),
        ..image_mark(10, 4, 0xFFFF_0000)
    };
    assert_eq!(
        scaled.scaled_size((100, 50)),
        (50, 20),
        "宽取底图的一半，高等比"
    );
    assert_eq!(scaled.scaled_size((8, 8)), (4, 2), "换一张底图重新算");
    let tiny = ImageWatermark {
        scale: WatermarkScale::WidthPercent(1),
        ..image_mark(10, 10, 0xFFFF_0000)
    };
    assert_eq!(tiny.scaled_size((10, 10)), (1, 1), "再小也至少有 1×1");
}

#[test]
fn a_percent_image_watermark_is_drawn_scaled_and_positioned_per_base() {
    // 底图 10×10；水印原始 8×4，按 50% 缩到 5×3（高 4*5/8=2.5 四舍五入 3），右下无距 → 左上角 (5,7)
    let base = Bitmap::from_argb(10, 10, vec![0xFF00_0000; 100], true);
    let mark = ImageWatermark {
        scale: WatermarkScale::WidthPercent(50),
        ..image_mark(8, 4, 0xFFFF_0000)
    };
    let out = base.image_watermarked(&mark);
    assert_eq!(out.px[7 * 10 + 5], 0xFFFF_0000, "缩放后的左上角");
    assert_eq!(out.px[9 * 10 + 9], 0xFFFF_0000, "缩放后的右下角");
    assert_eq!(out.px[6 * 10 + 5], 0xFF00_0000, "上面一行还没有");
}

#[test]
fn image_watermark_opacity_scales_the_whole_mark() {
    let mark = ImageWatermark {
        opacity: 50,
        ..image_mark(1, 1, 0xFFFF_0000)
    };
    let out = base().image_watermarked(&mark);
    let r = (out.px[3] >> 16) & 0xFF;
    assert!((120..=135).contains(&r), "黑底上 50% 的红：{r}");
    let zero = ImageWatermark {
        opacity: 0,
        ..image_mark(1, 1, 0xFFFF_0000)
    };
    assert_eq!(
        base().image_watermarked(&zero).px,
        base().px,
        "不透明度 0 不动图"
    );
}

#[test]
fn oversized_image_watermarks_are_centered_and_clipped() {
    // 4×4 水印居中叠到 2×2 底图上：中心那块（第 1..3 行/列里的右下 2×2）落进来
    let mut px = vec![0xFF00_0000; 16];
    px[4 + 1] = 0xFFFF_0000;
    px[4 + 2] = 0xFF00_FF00;
    px[2 * 4 + 1] = 0xFF00_00FF;
    px[2 * 4 + 2] = 0xFFFF_FFFF;
    let mark = ImageWatermark {
        mark: Bitmap::from_argb(4, 4, px, true),
        scale: WatermarkScale::Original,
        opacity: 100,
        pos: WatermarkPos::Center,
        margin: 0,
    };
    let out = base().image_watermarked(&mark);
    assert_eq!(out.px[0], 0xFFFF_0000);
    assert_eq!(out.px[1], 0xFF00_FF00);
    assert_eq!(out.px[2], 0xFF00_00FF);
    assert_eq!(out.px[3], 0xFFFF_FFFF);
}

#[test]
fn image_watermark_margin_pushes_it_off_the_edge() {
    let base = Bitmap::from_argb(10, 10, vec![0xFF00_0000; 100], true);
    let mark = ImageWatermark {
        margin: 3,
        ..image_mark(2, 2, 0xFFFF_0000)
    };
    let out = base.image_watermarked(&mark);
    assert_eq!(
        out.px[5 * 10 + 5],
        0xFFFF_0000,
        "左上角在 (5,5)：右下往里 3 像素"
    );
    assert_eq!(out.px[6 * 10 + 6], 0xFFFF_0000, "2×2 的右下角");
    assert_eq!(out.px[7 * 10 + 5], 0xFF00_0000, "下面一行已经没有了");
    assert_eq!(out.px[9 * 10 + 9], 0xFF00_0000, "角落空着");
}

#[test]
fn scaling_a_mark_keeps_the_premultiplied_alpha_invariant() {
    let mut px = vec![0xFFFF_0000; 16];
    px[0] = 0x8080_0000; // 半透明角
    let mark = ImageWatermark {
        mark: Bitmap::from_argb(4, 4, px, false),
        scale: WatermarkScale::WidthPercent(200),
        opacity: 100,
        pos: WatermarkPos::Center,
        margin: 0,
    };
    let out = Bitmap::from_argb(4, 4, vec![0xFF00_0000; 16], true).image_watermarked(&mark);
    for p in out.px {
        let a = p >> 24;
        assert!(
            (p >> 16 & 0xFF) <= a && (p >> 8 & 0xFF) <= a && (p & 0xFF) <= a,
            "预乘不变量：{p:08X}"
        );
    }
}
