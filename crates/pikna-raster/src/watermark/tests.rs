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
