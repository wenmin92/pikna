use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::picture;
use pikna_raster::{
    Adjust, Annotation, Channel, ImageWatermark, TextWatermark, WatermarkPos, WatermarkScale,
    UPRIGHT,
};

fn pic(tag: u32) -> Arc<Picture> {
    // 用宽度区分不同的图
    Arc::new(picture::blank(tag as usize, 2))
}

fn width(p: &Arc<Picture>) -> u32 {
    p.w as u32
}

#[test]
fn ops_move_pixels_as_named() {
    // 2×1：[A B]
    let ab = Bitmap::from_argb(2, 1, vec![0xFF00_00AA, 0xFF00_00BB], true);
    let right = EditOp::RotateRight.apply(&ab);
    assert_eq!((right.w, right.h, right.px[0]), (1, 2, 0xFF00_00AA));
    let left = EditOp::RotateLeft.apply(&ab);
    assert_eq!((left.w, left.h, left.px[0]), (1, 2, 0xFF00_00BB));
    assert_eq!(EditOp::FlipH.apply(&ab).px, vec![0xFF00_00BB, 0xFF00_00AA]);
    assert_eq!(EditOp::FlipV.apply(&ab).px, ab.px);
}

#[test]
fn annotations_change_pixels_without_changing_the_canvas() {
    let bmp = Bitmap::from_argb(4, 4, vec![0xFF00_0000; 16], true);
    let op = EditOp::Annotate(Annotation::Line {
        from: (0.0, 1.0),
        to: (3.0, 1.0),
        width: 1,
        color: 0xFFFF_0000,
    });
    let out = op.apply(&bmp);
    assert_eq!((out.w, out.h), (4, 4));
    assert_eq!(out.px[4], 0xFFFF_0000, "线中心那一行被画上");
    assert_eq!(out.px[0], 0xFF00_0000, "线外面不动");
    assert_eq!(op.result_area(20, 10), 200, "标注不改变画布大小");
}

#[test]
fn annotations_apply_to_the_whole_picture_as_one_undoable_edit() {
    let p = picture::blank(4, 4);
    let out = EditOp::Annotate(Annotation::Rectangle {
        x: 1.0,
        y: 1.0,
        w: 2.0,
        h: 2.0,
        width: 1,
        color: 0xFFFF_0000,
    })
    .apply_to(&p);
    assert_eq!((out.w, out.h), (4.0, 4.0));
    let bmp = out.frames[0].pyr.base();
    assert_eq!(bmp.px[5], 0xFFFF_0000);
    assert!(out.info.ends_with("已编辑"));
}

fn watermark() -> TextWatermark {
    TextWatermark {
        w: 2,
        h: 2,
        coverage: vec![255; 4],
        color: 0xFFFF_0000,
        opacity: 100,
        pos: WatermarkPos::BottomRight,
        margin: 1,
    }
}

#[test]
fn watermark_positions_are_computed_for_each_frame_at_apply_time() {
    use std::time::Duration;

    let frame = |w, h| crate::codec::Frame {
        bmp: Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true),
        delay: Duration::ZERO,
    };
    let pic = Picture::from_decoded(crate::codec::Decoded::of(
        vec![frame(10, 5), frame(4, 4)],
        "TEST",
        None,
    ));
    let out = EditOp::Watermark(watermark()).apply_to(&pic);
    let first = out.frames[0].pyr.base();
    let second = out.frames[1].pyr.base();
    assert_eq!(first.px[2 * 10 + 7], 0xFFFF_0000, "10×5 帧的右下角");
    assert_eq!(second.px[4 + 1], 0xFFFF_0000, "4×4 帧按自己的尺寸定位");
    assert_eq!(EditOp::Watermark(watermark()).result_area(20, 10), 200);
}

#[test]
fn a_watermark_is_an_ordinary_undoable_edit_step() {
    let before = Arc::new(picture::blank(5, 4));
    let after = Arc::new(EditOp::Watermark(watermark()).apply_to(&before));
    assert_ne!(
        after.frames[0].pyr.base().px,
        before.frames[0].pyr.base().px
    );

    let mut history = History::default();
    history.push(before.clone());
    assert!(history.can_undo() && history.dirty());
    let undone = history.undo(after.clone()).unwrap();
    assert_eq!(
        undone.frames[0].pyr.base().px,
        before.frames[0].pyr.base().px
    );
    let redone = history.redo(undone).unwrap();
    assert_eq!(
        redone.frames[0].pyr.base().px,
        after.frames[0].pyr.base().px
    );
}

#[test]
fn watermark_has_its_own_confirmation_text() {
    assert_eq!(EditOp::Watermark(watermark()).done_text(), "已加水印");
    crate::i18n::with_lang(crate::i18n::Lang::En, || {
        assert_eq!(
            EditOp::Watermark(watermark()).done_text(),
            "Watermark added"
        );
    });
}

fn image_watermark() -> ImageWatermark {
    ImageWatermark {
        mark: Bitmap::from_argb(4, 2, vec![0xFFFF_0000; 8], true),
        scale: WatermarkScale::WidthPercent(50),
        opacity: 100,
        pos: WatermarkPos::BottomRight,
        margin: 0,
    }
}

#[test]
fn image_watermarks_scale_and_position_for_each_frame_at_apply_time() {
    use std::time::Duration;

    let frame = |w, h| crate::codec::Frame {
        bmp: Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true),
        delay: Duration::ZERO,
    };
    let pic = Picture::from_decoded(crate::codec::Decoded::of(
        vec![frame(20, 10), frame(8, 8)],
        "TEST",
        None,
    ));
    let out = EditOp::ImageWatermark(image_watermark()).apply_to(&pic);
    let first = out.frames[0].pyr.base();
    let second = out.frames[1].pyr.base();
    // 20×10 帧：宽 50% → 10×5，右下无距 → (10,5)；8×8 帧：→ 4×2 → (4,6)
    assert_eq!(first.px[5 * 20 + 10], 0xFFFF_0000, "20 宽的帧缩到 10 宽");
    assert_eq!(first.px[4 * 20 + 10], 0xFF00_0000, "上面一行还没有");
    assert_eq!(second.px[6 * 8 + 4], 0xFFFF_0000, "8 宽的帧缩到 4 宽");
    assert_eq!(second.px[5 * 8 + 4], 0xFF00_0000, "小帧同样上面一行没有");
    assert_eq!(
        EditOp::ImageWatermark(image_watermark()).result_area(20, 10),
        200
    );
}

#[test]
fn an_image_watermark_is_an_ordinary_undoable_edit_step() {
    let before = Arc::new(picture::blank(8, 8));
    let after = Arc::new(EditOp::ImageWatermark(image_watermark()).apply_to(&before));
    assert_ne!(
        after.frames[0].pyr.base().px,
        before.frames[0].pyr.base().px
    );

    let mut history = History::default();
    history.push(before.clone());
    let undone = history.undo(after.clone()).unwrap();
    assert_eq!(
        undone.frames[0].pyr.base().px,
        before.frames[0].pyr.base().px
    );
    let redone = history.redo(undone).unwrap();
    assert_eq!(
        redone.frames[0].pyr.base().px,
        after.frames[0].pyr.base().px
    );
}

#[test]
fn image_watermark_shares_the_watermark_confirmation_text() {
    assert_eq!(
        EditOp::ImageWatermark(image_watermark()).done_text(),
        "已加水印"
    );
}

#[test]
fn the_memory_an_edit_needs_follows_the_size_of_the_result() {
    let p = picture::blank(1000, 500); // 一帧 50 万像素
                                       // 结果与原图一样大：每像素 6 + 4 字节
    for op in [
        EditOp::RotateLeft,
        EditOp::FlipH,
        EditOp::Crop {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        },
        EditOp::Effect(Fx::Invert),
        EditOp::Annotate(Annotation::Line {
            from: (0.0, 0.0),
            to: (1.0, 1.0),
            width: 1,
            color: 0xFFFF_0000,
        }),
    ] {
        assert_eq!(op.memory_needed(&p), 500_000 * 10, "{op:?}");
    }
    // 缩放、扩展画布：按结果的尺寸算
    let up = EditOp::Resize {
        w: 2000,
        h: 1000,
        filter: Filter::Lanczos,
    };
    assert_eq!(up.memory_needed(&p), 2_000_000 * 10);
    let wider = EditOp::Expand {
        left: 100,
        top: 0,
        right: 100,
        bottom: 50,
        fill: Fill::TRANSPARENT,
    };
    assert_eq!(wider.memory_needed(&p), 1200 * 550 * 10);
    // 任意角度旋转：按外接的最大范围（宽加高见方）
    let spin = EditOp::Rotate {
        centi: 1250,
        extent: Extent::Expand,
        fill: Fill::TRANSPARENT,
        filter: Filter::Bilinear,
    };
    assert_eq!(spin.memory_needed(&p), 1500 * 1500 * 10);
    // 离谱的数值只会算出一个很大的数，不会溢出
    let absurd = EditOp::Resize {
        w: usize::MAX,
        h: usize::MAX,
        filter: Filter::Lanczos,
    };
    assert_eq!(absurd.memory_needed(&p), u64::MAX);
}

#[test]
fn resize_and_crop_change_the_size_of_every_frame() {
    let p = picture::blank(40, 20);
    let small = EditOp::Resize {
        w: 10,
        h: 5,
        filter: Filter::Lanczos,
    }
    .apply_to(&p);
    assert_eq!((small.w, small.h), (10.0, 5.0));
    assert!(
        small.info.contains("10×5") && small.info.ends_with("已编辑"),
        "{}",
        small.info
    );
    let cut = EditOp::Crop {
        x: 30,
        y: 5,
        w: 100,
        h: 100,
    }
    .apply_to(&p);
    assert_eq!((cut.w, cut.h), (10.0, 15.0), "超出边界的部分被截掉");
    // 框落在图外：保持原样而不是 panic
    let same = EditOp::Crop {
        x: 99,
        y: 0,
        w: 3,
        h: 3,
    }
    .apply_to(&p);
    assert_eq!((same.w, same.h), (40.0, 20.0));
}

#[test]
fn expanding_grows_the_picture_and_fills_only_the_new_area() {
    let p = picture::blank(4, 2);
    let out = EditOp::Expand {
        left: 1,
        top: 2,
        right: 3,
        bottom: 0,
        fill: Fill::WHITE,
    }
    .apply_to(&p);
    assert_eq!((out.w, out.h), (8.0, 4.0));
    assert!(
        out.info.contains("8×4") && out.info.ends_with("已编辑"),
        "{}",
        out.info
    );
    let bmp = out.frames[0].pyr.base();
    assert_eq!((bmp.w, bmp.h), (8, 4));
    assert_eq!(bmp.px[0], 0xFFFF_FFFF, "左上角是新增的");
    assert_eq!(bmp.px[2 * 8 + 1], 0xFF80_8080, "原图落在 (左, 上) 处");
    assert_eq!(bmp.px[3 * 8 + 4], 0xFF80_8080);
    assert_eq!(bmp.px[2 * 8 + 5], 0xFFFF_FFFF, "右边新增的 3 列");
    assert!(bmp.opaque);
    assert_eq!((p.w, p.h), (4.0, 2.0), "原图不受影响");
    // 用透明填：结果带透明
    let clear = EditOp::Expand {
        left: 0,
        top: 0,
        right: 1,
        bottom: 0,
        fill: Fill::TRANSPARENT,
    }
    .apply_to(&p);
    assert!(clear.translucent());
}

#[test]
fn margins_for_a_ratio_pad_the_short_side_and_keep_the_picture_centred() {
    // 横图补成正方形：加高
    assert_eq!(ratio_margins((600, 400), (1, 1)), (0, 100, 0, 100));
    // 横图补成 16:9：加宽，向上取整（400×16/9 = 711.1 → 712）
    assert_eq!(ratio_margins((600, 400), (16, 9)), (56, 0, 56, 0));
    // 竖图按竖的算：4:3 就是 3:4
    assert_eq!(ratio_margins((400, 600), (4, 3)), (25, 0, 25, 0));
    assert_eq!(ratio_margins((400, 600), (3, 4)), (25, 0, 25, 0));
    // 正方形按横的算
    assert_eq!(ratio_margins((500, 500), (4, 3)), (83, 0, 84, 0));
    assert_eq!(ratio_margins((500, 500), (3, 4)), (83, 0, 84, 0));
    // 已经是这个比例：什么也不加
    assert_eq!(ratio_margins((800, 600), (4, 3)), (0, 0, 0, 0));
    assert_eq!(ratio_margins((600, 800), (4, 3)), (0, 0, 0, 0));
    assert_eq!(ratio_margins((7, 7), (1, 1)), (0, 0, 0, 0));
    // 奇数个像素：多的一个给右边、下边
    assert_eq!(ratio_margins((6, 3), (1, 1)), (0, 1, 0, 2));
    assert_eq!(ratio_margins((3, 6), (1, 1)), (1, 0, 2, 0));
    // 比例里的 0 当 1 用，不会除零
    assert_eq!(ratio_margins((6, 3), (0, 0)), (0, 1, 0, 2));
}

#[test]
fn padding_to_a_ratio_never_cuts_the_picture_and_lands_within_a_pixel_of_it() {
    for (w, h) in [
        (1, 1),
        (1, 9),
        (9, 1),
        (5, 3),
        (101, 37),
        (640, 480),
        (37, 101),
    ] {
        for ratio in [(1, 1), (4, 3), (3, 2), (16, 9), (2, 1), (5, 4), (21, 9)] {
            let (l, t, r, b) = ratio_margins((w, h), ratio);
            let (nw, nh) = (w + l + r, h + t + b);
            // 只加一个方向
            assert!((l + r == 0) || (t + b == 0), "{w}×{h} → {ratio:?}");
            // 居中：两边相差至多 1，多的在右、下
            assert!(r >= l && r - l <= 1 && b >= t && b - t <= 1);
            // 结果的比例与目标只差不到一个像素
            let (long, short) = (ratio.0.max(ratio.1), ratio.0.min(ratio.1));
            let (a, bb) = if h > w { (short, long) } else { (long, short) };
            let ideal_h = nw as f64 * bb as f64 / a as f64;
            let ideal_w = nh as f64 * a as f64 / bb as f64;
            assert!(
                (ideal_h - nh as f64).abs() < 1.0 || (ideal_w - nw as f64).abs() < 1.0,
                "{w}×{h} → {ratio:?} 得到 {nw}×{nh}"
            );
        }
    }
}

#[test]
fn applying_to_a_picture_edits_every_frame_and_marks_it_edited() {
    let p = picture::blank(6, 2);
    let out = EditOp::RotateLeft.apply_to(&p);
    assert_eq!((out.w, out.h), (2.0, 6.0));
    assert!(out.info.ends_with("已编辑"), "{}", out.info);
    assert!(!p.info.contains("已编辑"), "原图不受影响");
}

#[test]
fn every_op_has_a_distinct_confirmation_text() {
    let all = [
        EditOp::RotateLeft,
        EditOp::RotateRight,
        EditOp::FlipH,
        EditOp::FlipV,
        EditOp::Resize {
            w: 3,
            h: 4,
            filter: Filter::Nearest,
        },
        EditOp::Crop {
            x: 0,
            y: 0,
            w: 3,
            h: 4,
        },
        EditOp::Effect(Fx::Adjust(Adjust::NEUTRAL)),
        EditOp::Effect(Fx::Levels {
            channel: Channel::All,
            black: 10,
            white: 240,
            gamma: 100,
        }),
        EditOp::Effect(Fx::AutoLevels),
        EditOp::Effect(Fx::Tone {
            shadows: 20,
            highlights: -20,
        }),
        EditOp::Effect(Fx::Balance {
            red: 5,
            green: 0,
            blue: -5,
        }),
        EditOp::Effect(Fx::Blur { radius: 10 }),
        EditOp::Effect(Fx::Sharpen {
            amount: 100,
            radius: 10,
            threshold: 0,
        }),
        EditOp::Effect(Fx::Grayscale),
        EditOp::Effect(Fx::Sepia),
        EditOp::Effect(Fx::Invert),
        EditOp::Effect(Fx::Emboss),
        EditOp::Effect(Fx::Edges),
        EditOp::Effect(Fx::Pixelate { block: 8 }),
        EditOp::Effect(Fx::Posterize { levels: 4 }),
        EditOp::Effect(Fx::Equalize),
        EditOp::Effect(Fx::Denoise {
            radius: 2,
            amount: 100,
        }),
        EditOp::Effect(Fx::SoftFocus {
            radius: 60,
            amount: 60,
        }),
        EditOp::Effect(Fx::Diffuse { distance: 4 }),
        EditOp::Effect(Fx::OilPaint {
            radius: 3,
            levels: 24,
        }),
        EditOp::Effect(Fx::Tint {
            hue: 30,
            density: 25,
        }),
        EditOp::Effect(Fx::Recolor {
            hue: 0,
            range: 30,
            shift: 60,
            saturation: 0,
            lightness: 0,
        }),
        EditOp::Expand {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
            fill: Fill::WHITE,
        },
        EditOp::Rotate {
            centi: 1250,
            extent: Extent::Expand,
            fill: Fill::WHITE,
            filter: Filter::Bicubic,
        },
        EditOp::Rotate {
            centi: -300,
            extent: Extent::Crop,
            fill: Fill::WHITE,
            filter: Filter::Bicubic,
        },
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(a.done_text().starts_with('已'));
        for b in &all[i + 1..] {
            assert_ne!(a.done_text(), b.done_text());
        }
    }
    // 英文界面：每一句都没有汉字，也互不相同
    with_lang(Lang::En, || {
        for (i, a) in all.iter().enumerate() {
            assert!(!has_cjk(&a.done_text()), "{}", a.done_text());
            for b in &all[i + 1..] {
                assert_ne!(a.done_text(), b.done_text());
            }
        }
    });
}

#[test]
fn the_confirmations_read_in_english() {
    with_lang(Lang::En, || {
        assert_eq!(EditOp::RotateLeft.done_text(), "Rotated left");
        assert_eq!(EditOp::FlipV.done_text(), "Flipped vertically");
        assert_eq!(
            EditOp::Resize {
                w: 3,
                h: 4,
                filter: Filter::Nearest
            }
            .done_text(),
            "Resized to 3×4"
        );
        assert_eq!(
            EditOp::Crop {
                x: 0,
                y: 0,
                w: 5,
                h: 6
            }
            .done_text(),
            "Cropped to 5×6"
        );
        assert_eq!(
            EditOp::Effect(Fx::Pixelate { block: 8 }).done_text(),
            "Mosaic applied"
        );
        assert_eq!(
            EditOp::Effect(Fx::Grayscale).done_text(),
            "Converted to black and white"
        );
        assert_eq!(
            EditOp::Annotate(Annotation::Line {
                from: (0.0, 0.0),
                to: (1.0, 1.0),
                width: 1,
                color: 0xFFFF_0000,
            })
            .done_text(),
            "Annotated"
        );
        let turned = |centi| {
            EditOp::Rotate {
                centi,
                extent: Extent::Keep,
                fill: Fill::WHITE,
                filter: Filter::Nearest,
            }
            .done_text()
        };
        assert_eq!(turned(1250), "Rotated right 12.5°");
        assert_eq!(turned(-300), "Rotated left 3°");
        // 画布限度的两句也是英文
        let side = canvas_too_big((MAX_SIDE + 1, 1)).unwrap();
        assert_eq!(side, "Too large: each side can be at most 32768 pixels");
        let area = canvas_too_big((MAX_SIDE, MAX_SIDE)).unwrap();
        assert_eq!(area, "Too large: at most 120 megapixels");
    });
}

#[test]
fn degrees_read_naturally_with_only_the_digits_that_matter() {
    for (centi, text) in [
        (0, "0"),
        (5, "0.05"),
        (10, "0.1"),
        (50, "0.5"),
        (99, "0.99"),
        (100, "1"),
        (101, "1.01"),
        (1250, "12.5"),
        (4500, "45"),
        (36_000, "360"),
    ] {
        assert_eq!(degrees_text(centi), text, "{centi}");
    }
    let turned = |centi| {
        EditOp::Rotate {
            centi,
            extent: Extent::Keep,
            fill: Fill::WHITE,
            filter: Filter::Nearest,
        }
        .done_text()
    };
    assert_eq!(turned(1250), "已向右旋转 12.5°");
    assert_eq!(turned(-300), "已向左旋转 3°");
    assert_eq!(turned(-5), "已向左旋转 0.05°");
}

#[test]
fn rotating_by_a_slanted_angle_resamples_every_frame_and_drops_the_lossless_origin() {
    let p = picture::blank(40, 20);
    let spin = |extent| EditOp::Rotate {
        centi: 4500,
        extent,
        fill: Fill::WHITE,
        filter: Filter::Bilinear,
    };
    let big = spin(Extent::Expand).apply_to(&p);
    assert_eq!((big.w, big.h), (43.0, 43.0), "(40+20)/√2 ≈ 42.4，向上取整");
    assert!(big.info.ends_with("已编辑"), "{}", big.info);
    let same = spin(Extent::Keep).apply_to(&p);
    assert_eq!((same.w, same.h), (40.0, 20.0));
    let inner = spin(Extent::Crop).apply_to(&p);
    assert_eq!((inner.w, inner.h), (18.0, 9.0), "里面最大的同比例矩形");
    assert_eq!((p.w, p.h), (40.0, 20.0), "原图不受影响");
    assert!(Orient::of_edit(&spin(Extent::Expand)).is_none());
    // 画布限度：与扩展画布共用
    assert!(canvas_too_big((100, 100)).is_none());
    assert!(canvas_too_big((MAX_SIDE + 1, 1)).unwrap().contains("边长"));
    assert!(canvas_too_big((MAX_SIDE, MAX_SIDE))
        .unwrap()
        .contains("百万像素"));
}

/// 右上角往左拉了一截的四个角：梯形。
fn trapezoid() -> [(i32, i32); 4] {
    [
        (0, 0),
        (CORNER_UNIT * 3 / 4, CORNER_UNIT / 8),
        (CORNER_UNIT, CORNER_UNIT),
        (0, CORNER_UNIT),
    ]
}

fn warp_of(corners: [(i32, i32); 4]) -> EditOp {
    EditOp::Perspective {
        corners,
        fill: Fill::WHITE,
        filter: Filter::Bilinear,
    }
}

#[test]
fn corners_are_stored_as_fractions_of_the_picture_and_convert_exactly() {
    assert_eq!(corner_fractions(CORNERS_IN_PLACE), UPRIGHT);
    let half = corner_fractions([(CORNER_UNIT / 2, CORNER_UNIT / 4); 4]);
    assert_eq!(half, [(0.5, 0.25); 4]);
    // 单位是 2 的幂：整数与小数来回换不丢精度
    assert_eq!(CORNER_UNIT, 65_536);
}

#[test]
fn a_perspective_edit_warps_with_the_raster_warp_and_keeps_the_canvas() {
    let p = picture::blank(40, 20);
    let corners = trapezoid();
    let out = warp_of(corners).apply_to(&p);
    assert_eq!((out.w, out.h), (40.0, 20.0), "画布不变");
    assert!(out.info.ends_with("已编辑"), "{}", out.info);
    assert_eq!((p.w, p.h), (40.0, 20.0), "原图不受影响");
    // 与光栅库直接做的一样
    let bmp = Bitmap::from_argb(
        4,
        3,
        (0..12).map(|i| 0xFF00_0000 | (i * 0x0001_0101)).collect(),
        true,
    );
    let direct = bmp.warped(&corner_fractions(corners), Fill::WHITE, Filter::Bilinear);
    let done = warp_of(corners).apply(&bmp);
    assert_eq!((done.w, done.h, &done.px), (direct.w, direct.h, &direct.px));
    // 四个角都在原处：原样
    assert_eq!(warp_of(CORNERS_IN_PLACE).apply(&bmp).px, bmp.px);
    // 梯形之外补白：右上角（原图右上角那一点）已经被拉进去了
    let top_right = warp_of(corners).apply(&picture_bitmap(40, 20));
    assert_eq!(top_right.px[39], 0xFFFF_FFFF);
}

/// 全是同一个灰色的不透明图。
fn picture_bitmap(w: usize, h: usize) -> Bitmap {
    Bitmap::from_argb(w, h, vec![0xFF80_8080; w * h], true)
}

#[test]
fn a_perspective_edit_resamples_so_it_is_no_lossless_orientation() {
    assert!(Orient::of_edit(&warp_of(trapezoid())).is_none());
    assert!(Orient::of_edit(&warp_of(CORNERS_IN_PLACE)).is_none());
    assert_eq!(warp_of(trapezoid()).done_text(), "已校正透视");
}

#[test]
fn the_memory_a_perspective_edit_needs_is_that_of_the_same_size_picture() {
    let p = picture::blank(1000, 500);
    assert_eq!(warp_of(trapezoid()).memory_needed(&p), 500_000 * 10);
}

#[test]
fn effects_filter_every_frame_without_changing_the_size() {
    let p = picture::blank(12, 8);
    let out = EditOp::Effect(Fx::Invert).apply_to(&p);
    assert_eq!((out.w, out.h), (12.0, 8.0));
    assert!(out.info.ends_with("已编辑"), "{}", out.info);
    let dark = Bitmap::from_argb(1, 1, vec![0xFF10_2030], true);
    assert_eq!(
        EditOp::Effect(Fx::Invert).apply(&dark).px,
        vec![0xFFEF_DFCF]
    );
}

#[test]
fn undo_and_redo_walk_the_stack_in_order() {
    let mut h = History::default();
    let (p0, p1, p2) = (pic(10), pic(11), pic(12));
    assert!(!h.can_undo() && !h.can_redo() && !h.dirty());
    // p0 --编辑--> p1 --编辑--> p2
    h.push(p0.clone());
    h.push(p1.clone());
    assert!(h.can_undo() && !h.can_redo() && h.dirty());
    let back = h.undo(p2.clone()).unwrap();
    assert_eq!(width(&back), 11);
    let back = h.undo(back).unwrap();
    assert_eq!(width(&back), 10);
    assert!(!h.can_undo() && h.can_redo());
    assert!(h.undo(back.clone()).is_none(), "到头了");
    let fwd = h.redo(back).unwrap();
    assert_eq!(width(&fwd), 11);
    let fwd = h.redo(fwd).unwrap();
    assert_eq!(width(&fwd), 12);
    assert!(h.redo(fwd).is_none());
}

#[test]
fn a_new_edit_discards_the_redo_stack() {
    let mut h = History::default();
    h.push(pic(10));
    let back = h.undo(pic(11)).unwrap();
    assert!(h.can_redo());
    h.push(back);
    assert!(!h.can_redo());
}

#[test]
fn the_stacks_say_how_many_steps_can_be_undone_and_redone() {
    let mut h = History::default();
    assert_eq!((h.undo_steps(), h.redo_steps()), (0, 0));
    h.push(pic(10));
    h.push(pic(11));
    assert_eq!((h.undo_steps(), h.redo_steps()), (2, 0));
    let back = h.undo(pic(12)).unwrap();
    assert_eq!((h.undo_steps(), h.redo_steps()), (1, 1));
    // 新的编辑让重做作废，撤销的步数照常往上加
    h.push(back);
    assert_eq!((h.undo_steps(), h.redo_steps()), (2, 0));
    h.reset();
    assert_eq!((h.undo_steps(), h.redo_steps()), (0, 0));
}

#[test]
fn the_pictures_of_both_stacks_can_be_listed() {
    let mut h = History::default();
    assert_eq!(h.pictures().count(), 0);
    h.push(pic(10));
    h.push(pic(11));
    let back = h.undo(pic(12)).unwrap();
    assert_eq!(width(&back), 11);
    // 撤销栈里还剩 10，重做栈里是 12（11 已经交回当前）
    let mut widths: Vec<u32> = h.pictures().map(width).collect();
    widths.sort_unstable();
    assert_eq!(widths, [10, 12]);
}

#[test]
fn the_original_is_the_oldest_picture_still_on_the_undo_stack() {
    let mut h = History::default();
    assert!(h.original().is_none(), "一步也没改过：没有可对比的");
    // 10 --编辑--> 11 --编辑--> 12（当前）
    h.push(pic(10));
    h.push(pic(11));
    assert_eq!(width(h.original().unwrap()), 10);
    // 撤销一步：当前是 11，原图仍是 10
    let back = h.undo(pic(12)).unwrap();
    assert_eq!(width(h.original().unwrap()), 10);
    // 全撤销回去：当前就是原图，没有可对比的（重做栈里的是改过的版本，不是原图）
    let first = h.undo(back).unwrap();
    assert_eq!(width(&first), 10);
    assert!(h.original().is_none());
    assert!(h.can_redo());
    // 重做回来又有了
    let again = h.redo(first).unwrap();
    assert_eq!(width(&again), 11);
    assert_eq!(width(h.original().unwrap()), 10);
    // 换了一张图：从头来
    h.reset();
    assert!(h.original().is_none());
}

#[test]
fn the_original_is_the_oldest_one_that_survived_trimming() {
    let mut h = History::default();
    for i in 0..(MAX_STEPS as u32 + 5) {
        h.push(pic(10 + i));
    }
    // 最老的几步被丢了：留得住的最老的一版当原图
    assert_eq!(width(h.original().unwrap()), 10 + 5);
}

#[test]
fn dirty_follows_the_saved_content_through_undo_and_redo() {
    let mut h = History::default();
    assert!(!h.dirty(), "刚载入的图没有修改");
    h.push(pic(10));
    assert!(h.dirty());
    // 存盘：记下存盘时的内容编号，之后又改了一次
    let saved_id = h.current_id();
    h.push(pic(11));
    h.mark_saved(saved_id);
    assert!(h.dirty(), "存盘之后又编辑了");
    // 撤销回到存盘时的内容：干净
    let cur = pic(12);
    let back = h.undo(cur).unwrap();
    assert!(!h.dirty());
    // 再撤销到原图：又和磁盘上存的那份不同了
    let orig = h.undo(back.clone()).unwrap();
    assert!(h.dirty());
    // 重做回去又干净
    h.redo(orig).unwrap();
    assert!(!h.dirty());
    h.reset();
    assert!(!h.dirty() && !h.can_undo() && !h.can_redo());
}

#[test]
fn a_late_save_of_the_previous_picture_does_not_touch_the_new_one() {
    let mut h = History::default();
    h.push(pic(10));
    let old_id = h.current_id();
    // 保存还在后台时，用户翻到了下一张图
    h.reset();
    assert!(!h.dirty());
    h.mark_saved(old_id);
    assert!(!h.dirty(), "旧图的保存结果不能让新图变成“有修改”");
    // 新图自己的编辑与保存照常
    h.push(pic(11));
    assert!(h.dirty());
    let id = h.current_id();
    h.mark_saved(id);
    assert!(!h.dirty());
    // 连续两次翻图也不会撞上编号
    let again = h.current_id();
    h.reset();
    h.reset();
    h.mark_saved(again);
    assert!(!h.dirty());
}

#[test]
fn history_keeps_at_most_max_steps_and_always_the_latest() {
    let mut h = History::default();
    for i in 0..(MAX_STEPS as u32 + 10) {
        h.push(pic(10 + i));
    }
    assert_eq!(h.undo.len(), MAX_STEPS);
    // 留下的是最近的那些
    let last = h.undo.last().unwrap();
    assert_eq!(width(&last.pic), 10 + MAX_STEPS as u32 + 9);
    assert_eq!(width(&h.undo[0].pic), 10 + 10);
}

#[test]
fn history_drops_the_oldest_when_over_the_memory_budget_but_keeps_one() {
    let mut h = History::default();
    // 假装每张图都占 HISTORY_BUDGET 的 40%：三张就超了预算
    let fat = |w: u32| {
        let mut p = picture::blank(w as usize, 2);
        p.bytes = HISTORY_BUDGET * 2 / 5;
        Arc::new(p)
    };
    h.push(fat(10));
    h.push(fat(11));
    assert_eq!(h.undo.len(), 2);
    h.push(fat(12));
    assert_eq!(h.undo.len(), 2, "最老的被丢掉");
    assert_eq!(width(&h.undo[0].pic), 11);
    // 单张就超预算也至少留下最近一步，不会连一步撤销都没有
    let mut h = History::default();
    let mut huge = picture::blank(3, 2);
    huge.bytes = HISTORY_BUDGET * 2;
    h.push(Arc::new(huge));
    assert_eq!(h.undo.len(), 1);
}

#[test]
fn the_defaults_are_what_the_settings_say_they_are() {
    let (steps, bytes) = crate::config::Config::default().undo_limits();
    assert_eq!((steps, bytes), (MAX_STEPS, HISTORY_BUDGET));
    let h = History::default();
    assert_eq!((h.max_steps, h.budget), (MAX_STEPS, HISTORY_BUDGET));
}

#[test]
fn the_step_limit_from_settings_applies_at_once_and_survives_a_new_picture() {
    let mut h = History::default();
    h.set_limits(3, usize::MAX);
    for i in 0..10u32 {
        h.push(pic(10 + i));
    }
    assert_eq!(h.undo.len(), 3, "只留最近三步");
    assert_eq!(width(&h.undo[0].pic), 10 + 7);
    assert_eq!(width(&h.undo[2].pic), 10 + 9);
    // 换了一张图：限额还在，历史是新的
    h.reset();
    assert_eq!(h.undo.len(), 0);
    for i in 0..10u32 {
        h.push(pic(i + 1));
    }
    assert_eq!(h.undo.len(), 3);
    // 调小：马上丢掉多出的老步骤；调大：丢掉的找不回来，只是以后能留得多些
    h.set_limits(2, usize::MAX);
    assert_eq!(h.undo.len(), 2);
    assert_eq!(width(&h.undo[1].pic), 10);
    h.set_limits(50, usize::MAX);
    assert_eq!(h.undo.len(), 2);
    h.push(pic(99));
    assert_eq!(h.undo.len(), 3);
    // 步数至少留一步
    h.set_limits(0, usize::MAX);
    assert_eq!(h.undo.len(), 1);
    assert_eq!(width(&h.undo[0].pic), 99);
}

#[test]
fn the_memory_limit_from_settings_applies_at_once_and_still_keeps_the_latest_step() {
    let mut h = History::default();
    let fat = |w: u32| {
        let mut p = picture::blank(w as usize, 2);
        p.bytes = 100;
        Arc::new(p)
    };
    for w in 10..15 {
        h.push(fat(w));
    }
    assert_eq!(h.undo.len(), 5, "默认的限额远没到");
    // 限额收到只放得下两张
    h.set_limits(32, 250);
    assert_eq!(h.undo.len(), 2);
    assert_eq!(width(&h.undo[0].pic), 13);
    // 收到比一张还小：最近的一步总是留着
    h.set_limits(32, 1);
    assert_eq!(h.undo.len(), 1);
    assert_eq!(width(&h.undo[0].pic), 14);
    // 限额跟着换了图也还在
    h.reset();
    h.push(fat(20));
    h.push(fat(21));
    assert_eq!(h.undo.len(), 1);
    assert_eq!(width(&h.undo[0].pic), 21);
}
