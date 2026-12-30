use crate::{
    dilated, Annotation, Bitmap, CapStyle, CounterStyle, LineStyle, OutputFrame, PatchEffect,
    PatchMask,
};

fn img(w: usize, h: usize) -> Bitmap {
    Bitmap::from_rgb8(w, h, &vec![32u8; w * h * 3])
}

fn assert_premultiplied(b: &Bitmap) {
    for &p in &b.px {
        let a = p >> 24;
        assert!((p >> 16) & 255 <= a, "{p:#010x}");
        assert!((p >> 8) & 255 <= a, "{p:#010x}");
        assert!(p & 255 <= a, "{p:#010x}");
    }
}

#[test]
fn a_line_paints_its_center_and_leaves_the_rest_untouched() {
    let out = img(9, 5).annotated(&Annotation::Line {
        from: (1.0, 2.0),
        to: (7.0, 2.0),
        width: 1,
        color: 0xFFFF0000,
    });
    assert_eq!(out.px[2 * 9 + 1], 0xFFFF0000);
    assert_eq!(out.px[2 * 9 + 4], 0xFFFF0000);
    assert_eq!(out.px[2 * 9 + 7], 0xFFFF0000);
    assert_eq!(out.px[9 + 4], 0xFF202020, "上下一行不受影响");
    assert_eq!(out.px[3 * 9 + 4], 0xFF202020);
}

#[test]
fn a_line_is_clipped_instead_of_panicking_outside_the_bitmap() {
    let out = img(4, 4).annotated(&Annotation::Line {
        from: (-20.0, 1.0),
        to: (20.0, 1.0),
        width: 3,
        color: 0xFF00FF00,
    });
    assert_premultiplied(&out);
}

#[test]
fn a_rectangle_draws_only_its_outline() {
    let out = img(8, 8).annotated(&Annotation::Rectangle {
        x: 2.0,
        y: 2.0,
        w: 4.0,
        h: 4.0,
        width: 1,
        color: 0xFF0000FF,
    });
    assert_eq!(out.px[2 * 8 + 2], 0xFF0000FF);
    assert_eq!(out.px[2 * 8 + 5], 0xFF0000FF);
    assert_eq!(out.px[5 * 8 + 5], 0xFF0000FF);
    assert_eq!(out.px[4 * 8 + 4], 0xFF202020, "中间不填");
}

#[test]
fn an_arrow_has_a_head_near_its_end() {
    let out = img(20, 10).annotated(&Annotation::Arrow {
        from: (2.0, 5.0),
        to: (17.0, 5.0),
        width: 1,
        color: 0xFFFFFF00,
    });
    assert_eq!(out.px[5 * 20 + 15], 0xFFFFFF00, "箭头杆");
    assert_eq!(out.px[4 * 20 + 14], 0xFFFFFF00, "上侧翼");
    assert_eq!(out.px[6 * 20 + 14], 0xFFFFFF00, "下侧翼");
}

#[test]
fn an_ellipse_has_a_hollow_center_and_pixels_on_its_edge() {
    let out = img(21, 21).annotated(&Annotation::Ellipse {
        x: 2.0,
        y: 2.0,
        w: 16.0,
        h: 16.0,
        width: 1,
        color: 0xFFFF00FF,
    });
    assert_eq!(out.px[10 * 21 + 10], 0xFF202020, "中间是空的");
    let painted = out
        .px
        .iter()
        .filter(|&&p| (p >> 16) & 255 > 100 && p & 255 > 100)
        .count();
    assert!(painted > 20, "椭圆边缘应画出来，只有 {painted} 个像素");
}

#[test]
fn a_pen_stroke_connects_its_points() {
    let out = img(10, 10).annotated(&Annotation::Pen {
        points: vec![(1.0, 1.0), (8.0, 1.0), (8.0, 8.0)],
        width: 1,
        color: 0xFF00FFFF,
    });
    assert_eq!(out.px[10 + 4], 0xFF00FFFF);
    assert_eq!(out.px[4 * 10 + 8], 0xFF00FFFF);
}

#[test]
fn mosaic_changes_only_the_requested_region() {
    let mut raw = Vec::new();
    for y in 0..12 {
        for x in 0..12 {
            raw.extend_from_slice(&[(x * 20) as u8, (y * 20) as u8, 0]);
        }
    }
    let before = Bitmap::from_rgb8(12, 12, &raw);
    let out = before.annotated(&Annotation::Mosaic {
        x: 2,
        y: 2,
        w: 8,
        h: 8,
        block: 4,
    });
    assert_eq!(out.px[0], before.px[0], "选区外不变");
    assert_eq!(out.px[11 * 12 + 11], before.px[11 * 12 + 11]);
    assert_eq!(out.px[2 * 12 + 2], out.px[2 * 12 + 5], "同一块内颜色一致");
    assert_eq!(out.px[2 * 12 + 2], out.px[5 * 12 + 2]);
}

#[test]
fn annotations_keep_the_premultiplied_alpha_invariant() {
    let mut out = Bitmap::from_rgba8(8, 8, &[10, 20, 30, 100, 200, 150, 100, 50].repeat(64));
    for ann in [
        Annotation::Line {
            from: (0.0, 0.0),
            to: (7.0, 7.0),
            width: 3,
            color: 0xFFFF0000,
        },
        Annotation::Ellipse {
            x: 1.0,
            y: 1.0,
            w: 6.0,
            h: 6.0,
            width: 2,
            color: 0xFF00FF00,
        },
    ] {
        out = out.annotated(&ann);
    }
    assert_premultiplied(&out);
}

#[test]
fn a_mask_paints_according_to_its_coverage_and_color() {
    let out = img(4, 2).annotated(&Annotation::Mask {
        x: 1,
        y: 0,
        w: 2,
        h: 2,
        coverage: vec![255, 128, 0, 255],
        color: 0xFFFF0000,
        outline: None,
    });
    assert_eq!(out.px[1], 0xFFFF0000, "全覆盖");
    assert_eq!(out.px[2], 0xFF901010, "半透明覆盖与底色合成");
    assert_eq!(out.px[4], 0xFF202020, "零覆盖不动");
    assert_eq!(out.px[6], 0xFFFF0000);
}

#[test]
fn a_mask_is_clipped_and_keeps_the_premultiplied_alpha_invariant() {
    let before = Bitmap::from_rgba8(4, 4, &[200, 150, 100, 50].repeat(16));
    let out = before.annotated(&Annotation::Mask {
        x: -1,
        y: -1,
        w: 3,
        h: 3,
        coverage: vec![255; 9],
        color: 0x80FF0000,
        outline: None,
    });
    assert_premultiplied(&out);
    assert_ne!(out.px[0], before.px[0], "落在图内的那一角画上了");
}

#[test]
fn a_short_mask_is_ignored_instead_of_reading_out_of_bounds() {
    let before = img(2, 2);
    let out = before.annotated(&Annotation::Mask {
        x: 0,
        y: 0,
        w: 2,
        h: 2,
        coverage: vec![255, 255],
        color: 0xFFFF0000,
        outline: None,
    });
    assert_eq!(out.px, before.px);
}

#[test]
#[allow(clippy::identity_op)] // 下标按 行*宽+列 写，坐标一眼可读
fn dilation_spreads_coverage_by_the_chebyshev_radius() {
    // 中心一个点：半径 1 膨胀成 3×3，半径 2 膨胀成 5×5
    let mut cov = vec![0u8; 25];
    cov[2 * 5 + 2] = 200;
    let one = dilated(&cov, 5, 5, 1);
    assert_eq!(one[2 * 5 + 2], 200, "中心不动");
    assert_eq!(one[1 * 5 + 1], 200, "斜角也到（切比雪夫）");
    assert_eq!(one[0], 0, "半径外还是 0");
    let two = dilated(&cov, 5, 5, 2);
    assert_eq!(two[0], 200, "半径 2 到了角上");
    // 较弱邻居不盖过较强的
    cov[2 * 5 + 3] = 90;
    let mixed = dilated(&cov, 5, 5, 1);
    assert_eq!(mixed[2 * 5 + 3], 200, "强邻域的覆盖率赢");
}

#[test]
fn dilation_edge_and_radius_zero_behave() {
    let cov = vec![255, 0, 0, 0];
    assert_eq!(dilated(&cov, 2, 2, 0), cov, "半径 0 原样");
    let spread = dilated(&cov, 2, 2, 1);
    assert_eq!(spread, vec![255, 255, 255, 255], "角上的一个点涨满 2×2");
    assert!(dilated(&[1, 2], 4, 4, 1).is_empty(), "长度不够不敢猜");
}

#[test]
#[allow(clippy::identity_op)] // 下标按 行*宽+列 写，坐标一眼可读
fn an_outlined_mask_paints_the_edge_first_and_the_text_over_it() {
    // 3×3 蒙版只有中心一个点：半径 1 的膨胀（切比雪夫）涂满整个 3×3，正文最后盖回中心
    let mut coverage = vec![0u8; 9];
    coverage[4] = 255;
    let out = img(5, 5).annotated(&Annotation::Mask {
        x: 1,
        y: 1,
        w: 3,
        h: 3,
        coverage,
        color: 0xFFFF0000,
        outline: Some((0xFF000000, 1)),
    });
    assert_eq!(out.px[2 * 5 + 2], 0xFFFF0000, "中心是正文色");
    assert_eq!(out.px[2 * 5 + 3], 0xFF000000, "中心旁边是描边色");
    assert_eq!(out.px[1 * 5 + 1], 0xFF000000, "膨胀到的斜角也是描边色");
    assert_eq!(out.px[0], 0xFF202020, "远处不动（底色）");
}

#[test]
fn no_outline_paints_nothing_extra() {
    let mut coverage = vec![0u8; 9];
    coverage[4] = 255;
    let out = img(5, 5).annotated(&Annotation::Mask {
        x: 1,
        y: 1,
        w: 3,
        h: 3,
        coverage,
        color: 0xFFFF0000,
        outline: None,
    });
    assert_eq!(out.px[2 * 5 + 3], 0xFF202020, "没有描边，中心外不动");
}

#[test]
fn auto_outline_contrasts_the_text() {
    use crate::auto_outline;
    // 亮字（白、亮黄）描黑，暗字（黑、深蓝）描白——分水岭在感知亮度 128
    assert_eq!(auto_outline(0xFFFF_FFFF), 0xFF00_0000, "白字描黑");
    assert_eq!(auto_outline(0xFFFF_E000), 0xFF00_0000, "亮黄描黑");
    assert_eq!(auto_outline(0xFF00_0000), 0xFFFF_FFFF, "黑字描白");
    assert_eq!(auto_outline(0xFF00_3080), 0xFFFF_FFFF, "深蓝描白");
}

#[test]
fn outline_radius_scales_with_size() {
    use crate::outline_radius;
    assert_eq!(outline_radius(12), 1, "小字至少 1");
    assert_eq!(outline_radius(16), 1);
    assert_eq!(outline_radius(32), 2, "32 像素的字配 2");
    assert_eq!(outline_radius(64), 4);
}

#[test]
fn drawing_into_a_transparent_overlay_keeps_alpha_and_color() {
    let mut layer = Bitmap::transparent(9, 5);
    layer.draw_annotation(&Annotation::Line {
        from: (1.0, 2.0),
        to: (7.0, 2.0),
        width: 1,
        color: 0xFFFF0000,
    });
    assert_eq!(layer.px[2 * 9 + 4], 0xFFFF0000, "笔画处是不透明的红");
    assert_eq!(layer.px[0], 0x00000000, "没画到的地方保持全透明");
    assert!(!layer.opaque);
    assert_premultiplied(&layer);
}

#[test]
fn translucent_marker_ink_blends_over_transparency() {
    // 记号笔的半透明墨（alpha 128）画进透明覆盖层： alpha 与预乘颜色都按比例落地
    let mut layer = Bitmap::transparent(5, 5);
    layer.draw_annotation(&Annotation::Line {
        from: (0.0, 2.0),
        to: (4.0, 2.0),
        width: 1,
        color: 0x80FF0000,
    });
    let p = layer.px[2 * 5 + 2];
    let a = p >> 24;
    assert!(
        (100..=160).contains(&a),
        "半透明墨的 alpha 在半路：{p:#010x}"
    );
    assert_premultiplied(&layer);
}

#[test]
fn alpha_over_composites_overlay_onto_base() {
    let mut base = img(5, 5);
    let mut layer = Bitmap::transparent(5, 5);
    layer.draw_annotation(&Annotation::Line {
        from: (0.0, 2.0),
        to: (4.0, 2.0),
        width: 1,
        color: 0xFFFF0000,
    });
    base.alpha_over(&layer);
    assert_eq!(base.px[2 * 5 + 2], 0xFFFF0000, "墨水盖掉底图");
    assert_eq!(base.px[0], 0xFF202020, "透明处底图不变");
    assert_premultiplied(&base);
}

#[test]
fn alpha_over_respects_translucent_ink() {
    let mut base = Bitmap::transparent(3, 3);
    base.px.fill(0xFF000000u32);
    let mut layer = Bitmap::transparent(3, 3);
    layer.draw_annotation(&Annotation::Line {
        from: (0.0, 1.0),
        to: (2.0, 1.0),
        width: 1,
        color: 0x80FF0000,
    });
    base.alpha_over(&layer);
    let p = base.px[3 + 1];
    assert_eq!(p >> 24, 0xFF, "底不透明合成后仍不透明");
    let r = (p >> 16) & 255;
    assert!(r > 100 && r < 255, "红与黑各出一部分：{p:#010x}");
}

#[test]
fn erasing_punches_holes_through_ink_but_not_the_base() {
    let mut layer = Bitmap::transparent(9, 5);
    layer.draw_annotation(&Annotation::Line {
        from: (1.0, 2.0),
        to: (7.0, 2.0),
        width: 3,
        color: 0xFFFF0000,
    });
    crate::erase_line(&mut layer, (4.0, 2.0), (4.0, 2.0), 3);
    assert_eq!(layer.px[2 * 9 + 4], 0x00000000, "刷心处墨水归零");
    assert_eq!(layer.px[2 * 9 + 1], 0xFFFF0000, "刷子没碰到的地方还在");
    assert_premultiplied(&layer);
}

#[test]
fn erasing_a_segment_covers_its_whole_path() {
    let mut layer = Bitmap::transparent(12, 6);
    layer.draw_annotation(&Annotation::Pen {
        points: vec![(1.0, 3.0), (10.0, 3.0)],
        width: 3,
        color: 0xFF00FF00,
    });
    crate::erase_line(&mut layer, (3.0, 3.0), (8.0, 3.0), 3);
    for x in 4..=7 {
        assert_eq!(layer.px[3 * 12 + x], 0, "路径中段({x})应被擦净");
    }
    assert_ne!(layer.px[3 * 12 + 1] >> 24, 0, "路径外的端头还在");
}

#[test]
fn alpha_over_with_mismatched_size_does_nothing() {
    let mut base = img(4, 4);
    let layer = Bitmap::transparent(3, 3);
    let before = base.px.clone();
    base.alpha_over(&layer);
    assert_eq!(base.px, before);
}

#[test]
fn all_line_styles_and_caps_render_valid_premultiplied_pixels() {
    for style in LineStyle::ALL {
        let mut layer = Bitmap::transparent(120, 40);
        layer.draw_annotation(&Annotation::StyledPath {
            points: vec![(8.0, 20.0), (112.0, 20.0)],
            width: 3,
            color: 0xFFE5_3935,
            style,
            start_cap: CapStyle::None,
            end_cap: CapStyle::None,
            square_tip: false,
        });
        assert_premultiplied(&layer);
        let lit = (10..110).filter(|&x| layer.px[20 * 120 + x] != 0).count();
        if style == LineStyle::Solid {
            assert_eq!(lit, 100);
        } else {
            assert!(lit > 10 && lit < 95, "style {style:?} has gaps: lit={lit}");
        }
    }
    for cap in CapStyle::ALL {
        let mut layer = Bitmap::transparent(80, 40);
        layer.draw_annotation(&Annotation::StyledPath {
            points: vec![(16.0, 20.0), (64.0, 20.0)],
            width: 2,
            color: 0xFF1E_88E5,
            style: LineStyle::Solid,
            start_cap: cap,
            end_cap: cap,
            square_tip: false,
        });
        assert_premultiplied(&layer);
        let lit = layer.px.iter().filter(|&&p| p != 0).count();
        assert!(lit > 40, "cap {cap:?} rendered");
    }
}

#[test]
fn styled_rect_and_ellipse_support_fill_and_corner_radius() {
    let mut filled_rect = Bitmap::transparent(60, 60);
    filled_rect.draw_annotation(&Annotation::StyledRect {
        x: 10.0,
        y: 10.0,
        w: 40.0,
        h: 40.0,
        width: 2,
        color: 0xFF43_A047,
        radius: 12.0,
        filled: true,
        style: LineStyle::Solid,
        angle: 0.0,
    });
    assert_premultiplied(&filled_rect);
    // Center is filled, sharp corner (10, 10) is rounded away.
    assert_eq!(filled_rect.px[30 * 60 + 30], 0xFF43_A047);
    assert_eq!(filled_rect.px[10 * 60 + 10], 0);

    let mut filled_ellipse = Bitmap::transparent(60, 60);
    filled_ellipse.draw_annotation(&Annotation::StyledEllipse {
        x: 10.0,
        y: 10.0,
        w: 40.0,
        h: 30.0,
        width: 2,
        color: 0xFFFD_D835,
        filled: true,
        style: LineStyle::Dashed,
        angle: 0.0,
    });
    assert_premultiplied(&filled_ellipse);
    assert_eq!(filled_ellipse.px[25 * 60 + 30], 0xFFFD_D835);
    assert_eq!(filled_ellipse.px[10 * 60 + 10], 0);
}

#[test]
fn text_box_counter_and_area_erasers_work_cleanly() {
    let cov = vec![255u8; 8 * 10];
    let mut layer = Bitmap::transparent(60, 40);
    layer.draw_annotation(&Annotation::TextBox {
        x: 12,
        y: 10,
        w: 8,
        h: 10,
        coverage: cov.clone(),
        color: 0xFFE5_3935,
        outline: Some((0xFFFF_FFFF, 1)),
        bg_box: Some((0xFFE5_3935, 4)),
        bold: true,
        italic: true,
        angle: 0.0,
    });
    assert_premultiplied(&layer);
    assert!(layer.px.iter().filter(|&&p| p != 0).count() > 120);

    for style in CounterStyle::ALL {
        let mut c_layer = Bitmap::transparent(60, 60);
        c_layer.draw_annotation(&Annotation::Counter {
            cx: 30.0,
            cy: 30.0,
            radius: 14.0,
            color: 0xFFE5_3935,
            style,
            label_cov: cov.clone(),
            label_w: 8,
            label_h: 10,
            tail: None,
        });
        assert_premultiplied(&c_layer);
        assert!(c_layer.px.iter().filter(|&&p| p != 0).count() > 200);
    }

    // Rect and ellipse erasers punch clean holes.
    let mut ink = Bitmap::transparent(40, 40);
    ink.draw_annotation(&Annotation::StyledRect {
        x: 4.0,
        y: 4.0,
        w: 32.0,
        h: 32.0,
        width: 1,
        color: 0xFFFF_0000,
        radius: 0.0,
        filled: true,
        style: LineStyle::Solid,
        angle: 0.0,
    });
    crate::erase_rect(&mut ink, 10.0, 10.0, 10.0, 10.0);
    assert_eq!(ink.px[15 * 40 + 15], 0);
    assert_ne!(ink.px[6 * 40 + 6], 0);
    crate::erase_ellipse(&mut ink, 22.0, 22.0, 10.0, 10.0);
    assert_eq!(ink.px[27 * 40 + 27], 0);
    assert_premultiplied(&ink);
}

#[test]
fn masked_blur_magnifier_and_output_frame_produce_valid_bitmaps() {
    let mut base = Bitmap::transparent(80, 80);
    for y in 0..80 {
        for x in 0..80 {
            let color = if (x / 8 + y / 8) % 2 == 0 {
                0xFFFF_0000
            } else {
                0xFF00_00FF
            };
            base.px[y * 80 + x] = color;
        }
    }
    base.opaque = true;

    let (_, _, blur_patch) = crate::masked_patch(
        &base,
        (10, 10, 40, 40),
        PatchEffect::Blur(30),
        PatchMask::Ellipse,
    )
    .expect("blur ellipse patch");
    assert!(!blur_patch.opaque);
    assert_eq!(blur_patch.px[0], 0, "outside ellipse is transparent");
    assert_ne!(blur_patch.px[20 * 40 + 20], 0, "inside ellipse is opaque");
    assert_premultiplied(&blur_patch);

    let (_, _, stroke_patch) = crate::masked_patch(
        &base,
        (10, 10, 40, 40),
        PatchEffect::Mosaic(6),
        PatchMask::Stroke {
            points: &[(16.0, 20.0), (42.0, 35.0)],
            width: 10,
        },
    )
    .expect("freehand mosaic patch");
    assert!(!stroke_patch.opaque);
    assert_premultiplied(&stroke_patch);

    let (_, _, mag) = crate::magnifier_patch(
        &base,
        (40.0, 40.0),
        (10.0, 10.0, 40.0, 40.0),
        2.0,
        true,
        0.0,
        false,
        0.0,
    )
    .expect("magnifier patch");
    assert_eq!(mag.px[0], 0);
    assert_ne!(mag.px[20 * 40 + 20], 0);
    assert_premultiplied(&mag);

    let framed = crate::apply_output_frame(
        &base,
        OutputFrame {
            border: Some((2, 0xFF00_0000)),
            shadow: Some((8, 0xCC00_0000)),
        },
    );
    assert!(framed.w > base.w && framed.h > base.h);
    assert_premultiplied(&framed);
}

#[test]
fn tapered_arrow_widens_from_tail_to_neck_to_wings_and_hollow_arrow_stays_hollow() {
    // 2-point horizontal Snipaste tapered wedge arrow from x=20 to x=260, y=60, width=14.
    let mut layer = Bitmap::transparent(300, 120);
    layer.draw_annotation(&Annotation::StyledPath {
        points: vec![(20.0, 60.0), (260.0, 60.0)],
        width: 14,
        color: 0xFFE5_3935,
        style: LineStyle::Solid,
        start_cap: CapStyle::None,
        end_cap: CapStyle::TaperedArrow,
        square_tip: false,
    });
    assert_premultiplied(&layer);
    let col_span = |x: usize| -> usize {
        (0..120)
            .filter(|&y| (layer.px[y * 300 + x] >> 24) > 128)
            .count()
    };
    let tail_w = col_span(25);
    let mid_w = col_span(120);
    let neck_w = col_span(195);
    let wing_w = col_span(202);
    assert!(
        tail_w > 0 && tail_w < mid_w && mid_w < neck_w && neck_w < wing_w,
        "tapered arrow spans must grow monotonically: tail={tail_w}, mid={mid_w}, neck={neck_w}, wing={wing_w}"
    );

    // Multi-segment tapered polyline.
    let mut poly = Bitmap::transparent(240, 160);
    poly.draw_annotation(&Annotation::StyledPath {
        points: vec![(20.0, 120.0), (110.0, 40.0), (210.0, 90.0)],
        width: 10,
        color: 0xFF1E_88E5,
        style: LineStyle::Solid,
        start_cap: CapStyle::None,
        end_cap: CapStyle::TaperedArrow,
        square_tip: false,
    });
    assert_premultiplied(&poly);
    assert!(poly.px.iter().filter(|&&p| p != 0).count() > 800);

    // Hollow arrow trims shaft cleanly at triangle base so its interior stays transparent.
    let mut hollow = Bitmap::transparent(160, 80);
    hollow.draw_annotation(&Annotation::StyledPath {
        points: vec![(20.0, 40.0), (140.0, 40.0)],
        width: 4,
        color: 0xFF00_0000,
        style: LineStyle::Solid,
        start_cap: CapStyle::None,
        end_cap: CapStyle::HollowArrow,
        square_tip: false,
    });
    assert_premultiplied(&hollow);
    // Interior of hollow arrowhead (just behind tip at x=128, y=40) must remain empty!
    assert_eq!(
        hollow.px[40 * 160 + 128] >> 24,
        0,
        "hollow arrowhead interior must be transparent"
    );
    // Shaft well before the head (x=60, y=40) must be opaque!
    assert_eq!(hollow.px[40 * 160 + 60] >> 24, 255);
}

#[test]
fn tapered_arrow_handles_short_drags_without_panicking() {
    let mut layer = Bitmap::transparent(120, 120);
    for width in [1usize, 2, 4, 8, 16, 40] {
        for &len in &[0.0, 0.5, 1.5, 3.0, 8.0, 15.0, 30.0, 60.0] {
            layer.draw_annotation(&Annotation::StyledPath {
                points: vec![(30.0, 60.0), (30.0 + len, 60.0 - len * 0.3)],
                width,
                color: 0xFFED_1C24,
                style: LineStyle::Solid,
                start_cap: CapStyle::None,
                end_cap: CapStyle::TaperedArrow,
                square_tip: false,
            });
            layer.draw_annotation(&Annotation::StyledPath {
                points: vec![
                    (30.0, 60.0),
                    (30.0 + len * 0.5, 58.0),
                    (30.0 + len, 60.0 - len * 0.2),
                ],
                width,
                color: 0xFFED_1C24,
                style: LineStyle::Solid,
                start_cap: CapStyle::None,
                end_cap: CapStyle::TaperedArrow,
                square_tip: false,
            });
        }
    }
    assert_premultiplied(&layer);
}

#[test]
fn rotated_shapes_text_counter_tail_and_nearest_vs_smooth_magnifier() {
    let mut rot = Bitmap::transparent(100, 100);
    rot.draw_annotation(&Annotation::StyledRect {
        x: 20.0,
        y: 40.0,
        w: 60.0,
        h: 20.0,
        width: 2,
        color: 0xFF1A_73E8,
        radius: 4.0,
        filled: true,
        style: LineStyle::Solid,
        angle: std::f64::consts::FRAC_PI_4,
    });
    assert_premultiplied(&rot);
    // At 45 degrees the rotated bar reaches far above y=40 and below y=60.
    assert!(rot.px[32 * 100 + 32] >> 24 > 0 || rot.px[68 * 100 + 68] >> 24 > 0);
    crate::erase_rect_rotated(
        &mut rot,
        20.0,
        40.0,
        60.0,
        20.0,
        std::f64::consts::FRAC_PI_4,
    );
    assert_eq!(rot.px[50 * 100 + 50], 0, "rotated erase clears center");

    // Rotated ellipse.
    let mut rell = Bitmap::transparent(100, 100);
    rell.draw_annotation(&Annotation::StyledEllipse {
        x: 20.0,
        y: 40.0,
        w: 60.0,
        h: 20.0,
        width: 2,
        color: 0xFF43_A047,
        filled: true,
        style: LineStyle::Solid,
        angle: std::f64::consts::FRAC_PI_2,
    });
    assert_premultiplied(&rell);
    assert_ne!(
        rell.px[25 * 100 + 50],
        0,
        "90-deg ellipse extends vertically"
    );

    // Rotated TextBox with simultaneous outline and custom background box.
    let cov = vec![255u8; 10 * 10];
    let mut tbuf = Bitmap::transparent(100, 100);
    tbuf.draw_annotation(&Annotation::TextBox {
        x: 45,
        y: 45,
        w: 10,
        h: 10,
        coverage: cov.clone(),
        color: 0xFFED_1C24,
        outline: Some((0xFF00_0000, 2)),
        bg_box: Some((0xFFFF_F200, 6)),
        bold: false,
        italic: false,
        angle: std::f64::consts::FRAC_PI_6,
    });
    assert_premultiplied(&tbuf);
    assert!(tbuf.px.iter().filter(|&&p| p != 0).count() > 250);

    // Counter callout tail reaches out to target tip.
    let mut cbuf = Bitmap::transparent(100, 100);
    cbuf.draw_annotation(&Annotation::Counter {
        cx: 30.0,
        cy: 30.0,
        radius: 12.0,
        color: 0xFFED_1C24,
        style: CounterStyle::Filled,
        label_cov: cov,
        label_w: 10,
        label_h: 10,
        tail: Some((75.0, 30.0)),
    });
    assert_premultiplied(&cbuf);
    assert_ne!(
        cbuf.px[30 * 100 + 68] >> 24,
        0,
        "callout tail fills toward tip"
    );

    // Magnifier nearest (smooth=false) keeps sharp hard edge colors; smooth=true blends intermediate colors.
    let mut checker = Bitmap::transparent(40, 40);
    for y in 0..40 {
        for x in 0..40 {
            checker.px[y * 40 + x] = if x < 20 { 0xFFFF_0000 } else { 0xFF00_00FF };
        }
    }
    checker.opaque = true;
    let (_, _, sharp) = crate::magnifier_patch(
        &checker,
        (20.0, 20.0),
        (0.0, 0.0, 40.0, 40.0),
        4.0,
        false,
        0.0,
        false,
        0.0,
    )
    .expect("sharp mag");
    let interior_sharp_ok = (2..38).all(|y| {
        (2..38).all(|x| {
            let p = sharp.px[y * sharp.w + x];
            p == 0xFFFF_0000 || p == 0xFF00_00FF
        })
    });
    assert!(
        interior_sharp_ok,
        "nearest magnifier interior must not invent blended edge colors"
    );
    let (_, _, smooth) = crate::magnifier_patch(
        &checker,
        (20.0, 20.0),
        (0.0, 0.0, 40.0, 40.0),
        4.0,
        false,
        0.0,
        true,
        0.0,
    )
    .expect("smooth mag");
    assert!(
        smooth
            .px
            .iter()
            .any(|&p| p != 0xFFFF_0000 && p != 0xFF00_00FF && p != 0),
        "smooth magnifier blends across color boundary"
    );
}

#[test]
fn v8_smooth_freehand_hollow_caps_and_unoutlined_text_drop_shadow() {
    let raw = [(10.0_f32, 10.0), (20.0, 22.0), (35.0, 14.0), (50.0, 24.0)];
    let sm = crate::smooth_freehand(&raw);
    assert!(sm.len() > raw.len());
    assert_eq!(sm.first().copied(), Some(raw[0]));
    assert_eq!(sm.last().copied(), Some(*raw.last().unwrap()));
    assert_eq!(crate::smooth_freehand(&raw[..2]), raw[..2]);

    // HollowDot & HollowDiamond render clean non-empty ink without panicking.
    let mut b = Bitmap::transparent(100, 50);
    for cap in [CapStyle::HollowDot, CapStyle::HollowDiamond] {
        b.draw_annotation(&Annotation::StyledPath {
            points: vec![(15.0, 25.0), (80.0, 25.0)],
            width: 3,
            color: 0xFFFF_0000,
            style: LineStyle::Solid,
            start_cap: CapStyle::None,
            end_cap: cap,
            square_tip: false,
        });
    }
    assert!(b.px.iter().any(|&p| p >> 24 > 0));

    // Un-outlined opaque text draws a subtle +1,+1 drop shadow pixel.
    let mut tb = Bitmap::transparent(20, 20);
    let cov = vec![255u8; 4 * 4];
    tb.draw_annotation(&Annotation::TextBox {
        x: 4,
        y: 4,
        w: 4,
        h: 4,
        coverage: cov,
        color: 0xFFFF_FFFF,
        outline: None,
        bg_box: None,
        bold: false,
        italic: false,
        angle: 0.0,
    });
    // Bottom-right neighbor of the 4x4 white glyph block should hold the dark drop shadow.
    assert!(tb.px[8 * 20 + 8] >> 24 > 0, "expected drop shadow pixel");
    assert_eq!(tb.px[8 * 20 + 8] & 0x00FF_FFFF, 0);
}
