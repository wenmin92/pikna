use super::*;

/// 每个像素颜色都不同的 `w`×`h` 不透明小图，方便认出谁到了哪里。
fn pattern(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | ((i as u32 * 0x0001_0305 + 0x0010_2030) & 0x00FF_FFFF))
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn at(b: &Bitmap, x: usize, y: usize) -> u32 {
    b.px[y * b.w + x]
}

#[test]
fn the_picture_sits_at_left_top_and_the_size_adds_up() {
    let src = pattern(5, 3);
    let out = src.expanded(2, 4, 1, 3, Fill::WHITE);
    assert_eq!((out.w, out.h), (8, 10));
    assert_eq!(out.px.len(), 80);
    for y in 0..3 {
        for x in 0..5 {
            assert_eq!(at(&out, x + 2, y + 4), at(&src, x, y), "({x},{y})");
        }
    }
}

#[test]
fn no_margins_is_a_plain_copy_whatever_the_fill() {
    let src = pattern(4, 3);
    for fill in [Fill::WHITE, Fill::TRANSPARENT, Fill::Edge] {
        let out = src.expanded(0, 0, 0, 0, fill);
        assert_eq!((out.w, out.h, out.opaque), (4, 3, true));
        assert_eq!(out.px, src.px);
    }
}

#[test]
fn a_color_fill_covers_exactly_the_new_area() {
    let src = pattern(3, 2);
    let out = src.expanded(1, 2, 3, 1, Fill::BLACK);
    let inside = |x: usize, y: usize| (1..4).contains(&x) && (2..4).contains(&y);
    for y in 0..out.h {
        for x in 0..out.w {
            if !inside(x, y) {
                assert_eq!(at(&out, x, y), 0xFF00_0000, "({x},{y})");
            }
        }
    }
    assert_eq!(at(&out, 1, 2), at(&src, 0, 0));
    assert_eq!(at(&out, 3, 3), at(&src, 2, 1));
}

#[test]
fn an_opaque_fill_keeps_an_opaque_picture_opaque_and_a_clear_one_does_not() {
    let src = pattern(3, 3);
    assert!(src.expanded(1, 1, 1, 1, Fill::WHITE).opaque);
    assert!(src.expanded(1, 1, 1, 1, Fill::GRAY).opaque);
    assert!(src.expanded(1, 1, 1, 1, Fill::Edge).opaque);
    let clear = src.expanded(0, 1, 0, 0, Fill::TRANSPARENT);
    assert!(!clear.opaque);
    assert_eq!(&clear.px[..3], &[0, 0, 0], "新增的一行全是透明");
    assert_eq!(&clear.px[3..6], &src.px[..3], "原图的第一行紧跟其后");
    // 半透明的颜色也不算不透明
    assert!(!src.expanded(1, 1, 1, 1, Fill::Color(0xFE12_3456)).opaque);
    // 图本来就带透明，用不透明的颜色填也还是带透明
    let mut glass = pattern(3, 3);
    glass.px[4] = 0x8040_2010;
    glass.opaque = false;
    assert!(!glass.expanded(1, 1, 1, 1, Fill::WHITE).opaque);
}

#[test]
fn a_translucent_fill_is_premultiplied() {
    let src = pattern(1, 1);
    let out = src.expanded(1, 0, 0, 0, Fill::Color(0x80FF_8000));
    // 128/255 的不透明度：255→128，128→64，0→0
    assert_eq!(at(&out, 0, 0), 0x80_80_40_00);
    for p in &out.px {
        let a = p >> 24;
        assert!((p >> 16) & 0xFF <= a && (p >> 8) & 0xFF <= a && p & 0xFF <= a);
    }
    // 全透明的颜色不管写的是什么，存下来都是 0
    let clear = src.expanded(1, 0, 0, 0, Fill::Color(0x00AB_CDEF));
    assert_eq!(at(&clear, 0, 0), 0);
    // 不透明的颜色原样
    let solid = src.expanded(1, 0, 0, 0, Fill::Color(0xFF12_3456));
    assert_eq!(at(&solid, 0, 0), 0xFF12_3456);
}

#[test]
fn edge_fill_stretches_the_outermost_pixels_outwards() {
    let src = pattern(3, 2);
    let out = src.expanded(2, 1, 2, 3, Fill::Edge);
    assert_eq!((out.w, out.h), (7, 6));
    for y in 0..out.h {
        for x in 0..out.w {
            let sx = x.saturating_sub(2).min(2);
            let sy = y.saturating_sub(1).min(1);
            assert_eq!(at(&out, x, y), at(&src, sx, sy), "({x},{y})");
        }
    }
    // 四角取角上的像素
    assert_eq!(at(&out, 0, 0), at(&src, 0, 0));
    assert_eq!(at(&out, 6, 0), at(&src, 2, 0));
    assert_eq!(at(&out, 0, 5), at(&src, 0, 1));
    assert_eq!(at(&out, 6, 5), at(&src, 2, 1));
}

#[test]
fn edge_fill_works_one_side_at_a_time() {
    let src = pattern(4, 4);
    let left = src.expanded(3, 0, 0, 0, Fill::Edge);
    for y in 0..4 {
        for x in 0..3 {
            assert_eq!(at(&left, x, y), at(&src, 0, y));
        }
    }
    let bottom = src.expanded(0, 0, 0, 2, Fill::Edge);
    for y in 4..6 {
        for x in 0..4 {
            assert_eq!(at(&bottom, x, y), at(&src, x, 3));
        }
    }
}

#[test]
fn edge_fill_copies_alpha_too_and_a_single_pixel_spreads_everywhere() {
    let ghost = Bitmap::from_argb(1, 1, vec![0x4020_1008], false);
    let out = ghost.expanded(2, 1, 3, 2, Fill::Edge);
    assert_eq!((out.w, out.h), (6, 4));
    assert!(out.px.iter().all(|&p| p == 0x4020_1008));
    assert!(!out.opaque);
}

#[test]
fn edge_fill_matches_the_definition_on_every_margin_combination() {
    let src = pattern(4, 3);
    for left in 0..3 {
        for top in 0..3 {
            for right in 0..3 {
                for bottom in 0..3 {
                    let out = src.expanded(left, top, right, bottom, Fill::Edge);
                    assert_eq!((out.w, out.h), (4 + left + right, 3 + top + bottom));
                    for y in 0..out.h {
                        for x in 0..out.w {
                            let sx = x.saturating_sub(left).min(3);
                            let sy = y.saturating_sub(top).min(2);
                            assert_eq!(
                                at(&out, x, y),
                                at(&src, sx, sy),
                                "边距 {left},{top},{right},{bottom} 处 ({x},{y})"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_thin_picture_and_a_huge_margin_do_not_panic() {
    let row = pattern(7, 1);
    let out = row.expanded(0, 500, 0, 0, Fill::Edge);
    assert_eq!((out.w, out.h), (7, 501));
    assert!(out.px.chunks(7).all(|r| r == &row.px[..]));
    let column = pattern(1, 7);
    let out = column.expanded(300, 0, 300, 0, Fill::BLACK);
    assert_eq!((out.w, out.h), (601, 7));
}

#[test]
fn an_empty_picture_has_no_edge_to_stretch_and_is_filled_with_clear_pixels() {
    let nothing = Bitmap::from_argb(0, 0, Vec::new(), true);
    let out = nothing.expanded(2, 1, 2, 1, Fill::Edge);
    assert_eq!((out.w, out.h), (4, 2));
    assert!(out.px.iter().all(|&p| p == 0));
    assert!(!out.opaque);
    let out = nothing.expanded(1, 1, 1, 1, Fill::WHITE);
    assert_eq!((out.w, out.h), (2, 2));
    assert!(out.px.iter().all(|&p| p == 0xFFFF_FFFF));
    // 只有一个方向是空的也一样
    let zero_wide = Bitmap::from_argb(0, 3, Vec::new(), true);
    let out = zero_wide.expanded(0, 2, 0, 0, Fill::Edge);
    assert_eq!((out.w, out.h, out.px.len()), (0, 5, 0));
}
