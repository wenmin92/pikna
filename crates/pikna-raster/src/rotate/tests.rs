use super::*;

/// 每个像素颜色都不同的 `w`×`h` 不透明小图，方便认出谁到了哪里。
fn pattern(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | ((i as u32 * 0x0001_0305 + 0x0010_2030) & 0x00FF_FFFF))
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn solid(w: usize, h: usize, argb: u32) -> Bitmap {
    Bitmap::from_argb(w, h, vec![argb; w * h], argb >> 24 == 255)
}

/// 从左到右、从上到下平滑变化的不透明图。
fn gradient(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            0xFF00_0000 | (x * 255 / w as u32) << 16 | (y * 255 / h as u32) << 8 | 100
        })
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

const ALL: [Filter; 4] = Filter::ALL;
const COLOR: u32 = 0xFF20_40C0;

// ---------- 画布大小 ----------

#[test]
fn the_expanded_canvas_just_holds_the_turned_picture() {
    let size = |w, h, deg| rotated_size((w, h), deg, Extent::Expand);
    for deg in [0.0, 180.0, -180.0, 360.0] {
        assert_eq!(size(100, 50, deg), (100, 50), "{deg}°");
    }
    for deg in [90.0, 270.0, -90.0, -270.0, 450.0] {
        assert_eq!(size(100, 50, deg), (50, 100), "{deg}°");
    }
    // 45°：边长 100 的方块转过去，对角线 141.42 取整向上
    assert_eq!(size(100, 100, 45.0), (142, 142));
    // 30°：200·cos30 + 100·sin30 = 223.2，200·sin30 + 100·cos30 = 186.6
    assert_eq!(size(200, 100, 30.0), (224, 187));
    // 正负角度大小一样
    assert_eq!(size(200, 100, -30.0), size(200, 100, 30.0));
}

#[test]
fn the_same_canvas_stays_the_same() {
    for deg in [0.0, 12.5, 90.0, -45.0, 200.0] {
        assert_eq!(rotated_size((200, 100), deg, Extent::Keep), (200, 100));
    }
}

#[test]
fn the_cropped_canvas_is_the_biggest_same_shaped_rectangle_inside() {
    let size = |w, h, deg| rotated_size((w, h), deg, Extent::Crop);
    assert_eq!(size(200, 100, 0.0), (200, 100));
    assert_eq!(size(200, 100, 180.0), (200, 100));
    // 转 90°：200×100 转成 100×200，里面最大的 2:1 的矩形是 100×50
    assert_eq!(size(200, 100, 90.0), (100, 50));
    // 1°：1 / (cos1° + sin1°) = 0.98285
    assert_eq!(size(1000, 1000, 1.0), (982, 982));
    // 比例不变（取整之内），而且只会变小
    for deg in [3.0, 10.0, 33.0, 44.0, 77.0, 120.0, -5.5] {
        let (w, h) = size(640, 480, deg);
        assert!(w <= 640 && h <= 480, "{deg}° → {w}×{h}");
        assert!(
            (w as f64 / h as f64 - 640.0 / 480.0).abs() < 0.02,
            "{deg}° → {w}×{h}"
        );
    }
    // 瘦长条转 45° 里面几乎放不下东西：至少还有一个像素
    assert_eq!(size(1, 1000, 45.0), (1, 1));
}

#[test]
fn an_empty_picture_has_no_canvas_and_comes_back_unchanged() {
    for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
        assert_eq!(rotated_size((0, 5), 33.0, extent), (0, 5));
        let empty = Bitmap::from_argb(0, 5, Vec::new(), true);
        let out = empty.rotated_by(33.0, extent, Fill::WHITE, Filter::Bicubic);
        assert_eq!((out.w, out.h, out.px.len()), (0, 5, 0));
    }
}

// ---------- 方向与精确的几种 ----------

#[test]
fn quarter_turns_that_resize_the_canvas_only_move_pixels() {
    let src = pattern(5, 3);
    for filter in ALL {
        let turn = |deg| src.rotated_by(deg, Extent::Expand, Fill::BLACK, filter);
        for deg in [90.0, -270.0, 450.0] {
            assert_eq!(turn(deg).px, src.rotated_cw().px, "{deg}°");
        }
        for deg in [180.0, -180.0, 540.0] {
            assert_eq!(turn(deg).px, src.transformed(3).px, "{deg}°");
        }
        for deg in [270.0, -90.0, -450.0] {
            assert_eq!(turn(deg).px, src.rotated_ccw().px, "{deg}°");
        }
        for deg in [0.0, 360.0, -720.0] {
            assert_eq!(turn(deg).px, src.px, "{deg}°");
        }
    }
}

#[test]
fn sampling_lands_on_the_pixels_exactly_at_the_quarter_turns() {
    // 方形的图转整 90° 的倍数，画布不变：取样点正好落在像素中心，结果与精确的变换一模一样
    let src = pattern(7, 7);
    for filter in ALL {
        for (deg, want) in [
            (90.0, src.rotated_cw()),
            (180.0, src.transformed(3)),
            (270.0, src.rotated_ccw()),
        ] {
            let out = src.rotated_by(deg, Extent::Keep, Fill::BLACK, filter);
            assert_eq!(out.px, want.px, "{filter:?} {deg}°");
        }
    }
}

#[test]
fn positive_angles_turn_clockwise() {
    // 21×21 的黑底，顶边中间有一个亮点
    let mut src = solid(21, 21, 0xFF00_0000);
    src.px[2 * 21 + 10] = 0xFFFF_FFFF;
    for filter in [Filter::Nearest, Filter::Bilinear, Filter::Bicubic] {
        let out = src.rotated_by(20.0, Extent::Keep, Fill::BLACK, filter);
        let (mut sum, mut sum_x, mut sum_y) = (0.0, 0.0, 0.0);
        for (i, &p) in out.px.iter().enumerate() {
            let light = f64::from(p & 0xFF);
            sum += light;
            sum_x += light * (i % 21) as f64;
            sum_y += light * (i / 21) as f64;
        }
        let (cx, cy) = (sum_x / sum, sum_y / sum);
        // 点在中心的正上方：顺时针转 20°，向右移、略向下
        assert!(cx > 10.0 + 2.0, "{filter:?}: x = {cx}");
        assert!(cy > 2.0 && cy < 5.0, "{filter:?}: y = {cy}");
    }
}

// ---------- 画面质量 ----------

#[test]
fn the_inside_is_the_picture_and_the_corners_are_the_fill() {
    let src = solid(40, 30, COLOR);
    for filter in ALL {
        let out = src.rotated_by(30.0, Extent::Expand, Fill::WHITE, filter);
        let (w, h) = rotated_size((40, 30), 30.0, Extent::Expand);
        assert_eq!((out.w, out.h), (w, h), "{filter:?}");
        assert_eq!(out.px[0], 0xFFFF_FFFF, "{filter:?}：左上角是底色");
        assert_eq!(out.px[w * h - 1], 0xFFFF_FFFF, "{filter:?}：右下角是底色");
        assert_eq!(out.px[(h / 2) * w + w / 2], COLOR, "{filter:?}：中心是图");
        // 每个像素不是图色、就是底色、或介于两者之间（图边上的抗锯齿），不会冒出别的颜色
        let (lo, hi) = ((0x20, 0x40, 0xC0), (0xFF, 0xFF, 0xFF));
        let mut inside = 0;
        for &p in &out.px {
            let ch = [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF];
            assert_eq!(p >> 24, 0xFF);
            assert!(
                (lo.0..=hi.0).contains(&ch[0])
                    && (lo.1..=hi.1).contains(&ch[1])
                    && (lo.2..=hi.2).contains(&ch[2]),
                "{filter:?} {p:08X}"
            );
            inside += usize::from(p == COLOR);
        }
        // 图自己的面积是 1200：被图边吃掉的只有一圈
        assert!((1000..=1200).contains(&inside), "{filter:?}：{inside}");
    }
}

#[test]
fn edge_fill_never_shows_a_fill_color_and_keeps_an_opaque_picture_opaque() {
    let src = solid(33, 21, COLOR);
    for filter in ALL {
        let out = src.rotated_by(37.0, Extent::Expand, Fill::Edge, filter);
        assert!(out.px.iter().all(|&p| p == COLOR), "{filter:?}");
        assert!(out.opaque, "{filter:?}");
    }
}

#[test]
fn edge_fill_stretches_the_border_pixels_outwards() {
    // 左半黑、右半白的图转 10°：画布放大后四角取到的是最近的边缘，不会冒出别的颜色
    let mut src = solid(20, 20, 0xFF00_0000);
    for y in 0..20 {
        for x in 10..20 {
            src.px[y * 20 + x] = 0xFFFF_FFFF;
        }
    }
    let out = src.rotated_by(10.0, Extent::Expand, Fill::Edge, Filter::Nearest);
    assert!(out.px.iter().all(|&p| p == 0xFF00_0000 || p == 0xFFFF_FFFF));
    assert_eq!(out.px[0], 0xFF00_0000, "左上角取左边缘的黑");
    assert_eq!(out.px[out.w - 1], 0xFFFF_FFFF, "右上角取右边缘的白");
}

#[test]
fn a_clear_fill_leaves_clear_corners_and_every_pixel_stays_valid() {
    // 对比强烈的花纹：双三次与 Lanczos 的负瓣会冲出范围，要被收回
    let px = (0..32 * 24)
        .map(|i: u32| {
            if (i / 3 + i / 32) & 1 == 0 {
                0xFFFF_FFFF
            } else {
                0xFF00_0000
            }
        })
        .collect();
    let src = Bitmap::from_argb(32, 24, px, true);
    for filter in ALL {
        let out = src.rotated_by(17.3, Extent::Expand, Fill::TRANSPARENT, filter);
        assert_eq!(out.px[0], 0, "{filter:?}：左上角全透明");
        assert!(!out.opaque, "{filter:?}");
        for &p in &out.px {
            let a = p >> 24;
            assert!(
                (p >> 16) & 0xFF <= a && (p >> 8) & 0xFF <= a && p & 0xFF <= a,
                "{filter:?} {p:08X}：预乘的颜色不能超过 alpha"
            );
        }
    }
}

#[test]
fn a_half_clear_picture_keeps_its_transparency_while_turning() {
    // 左半不透明红、右半全透明
    let mut src = solid(20, 20, 0);
    for y in 0..20 {
        for x in 0..10 {
            src.px[y * 20 + x] = 0xFFFF_0000;
        }
    }
    src.opaque = false;
    let out = src.rotated_by(25.0, Extent::Keep, Fill::TRANSPARENT, Filter::Bilinear);
    assert!(!out.opaque);
    assert!(out.px.contains(&0xFFFF_0000), "还有纯红的像素");
    assert!(out.px.contains(&0), "也有全透明的像素");
}

#[test]
fn the_cropped_canvas_has_no_fill_in_it() {
    // 底色是透明的：裁出来的画面里只要有一个像素混进了底色，就不再是不透明的纯色
    // （一个像素宽的细条转了之后，里面连一个像素的矩形都放不下，不在此列）
    for (w, h) in [(100, 60), (61, 97), (200, 30), (8, 40)] {
        let src = solid(w, h, COLOR);
        for deg in [3.7, 17.0, 44.9, 89.0, 133.0, -12.3, 270.5, 0.2] {
            for filter in [Filter::Nearest, Filter::Bilinear, Filter::Bicubic] {
                let out = src.rotated_by(deg, Extent::Crop, Fill::TRANSPARENT, filter);
                assert!(out.opaque, "{w}×{h} {deg}° {filter:?}");
                assert!(
                    out.px.iter().all(|&p| p == COLOR),
                    "{w}×{h} {deg}° {filter:?}：混进了底色"
                );
            }
        }
    }
}

#[test]
fn nearest_never_invents_a_color() {
    let src = pattern(9, 9);
    let out = src.rotated_by(25.0, Extent::Keep, Fill::BLACK, Filter::Nearest);
    assert_eq!((out.w, out.h), (9, 9));
    for &p in &out.px {
        assert!(p == 0xFF00_0000 || src.px.contains(&p), "{p:08X}");
    }
}

#[test]
fn turning_there_and_back_nearly_restores_a_smooth_picture() {
    let src = gradient(64, 48);
    for filter in [Filter::Bilinear, Filter::Bicubic, Filter::Lanczos] {
        let there = src.rotated_by(12.0, Extent::Keep, Fill::Edge, filter);
        let back = there.rotated_by(-12.0, Extent::Keep, Fill::Edge, filter);
        // 四周被转出去又转回来的那一圈不比：只比中间
        let mut worst = 0;
        for y in 12..36 {
            for x in 16..48 {
                let (a, b) = (src.px[y * 64 + x], back.px[y * 64 + x]);
                for shift in [16, 8, 0] {
                    let d = ((a >> shift) & 0xFF).abs_diff((b >> shift) & 0xFF);
                    worst = worst.max(d);
                }
            }
        }
        assert!(worst <= 4, "{filter:?}：最大差 {worst}");
    }
}

#[test]
fn turning_by_a_full_circle_or_a_negative_angle_is_the_same_as_the_equivalent() {
    let src = pattern(23, 17);
    for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
        let turn = |deg| src.rotated_by(deg, extent, Fill::WHITE, Filter::Bicubic);
        let base = turn(10.0);
        assert_eq!(turn(370.0).px, base.px, "{extent:?}");
        assert_eq!(turn(-350.0).px, base.px, "{extent:?}");
        assert_eq!(turn(-720.0 + 10.0).px, base.px, "{extent:?}");
    }
}

#[test]
fn the_opaque_flag_tells_the_truth() {
    let src = pattern(30, 20);
    let opaque = |fill, extent| src.rotated_by(30.0, extent, fill, Filter::Bilinear).opaque;
    assert!(opaque(Fill::WHITE, Extent::Expand));
    assert!(opaque(Fill::Edge, Extent::Expand));
    assert!(!opaque(Fill::TRANSPARENT, Extent::Expand));
    assert!(!opaque(Fill::TRANSPARENT, Extent::Keep));
    // 裁掉空角之后没有底色了
    assert!(opaque(Fill::TRANSPARENT, Extent::Crop));
}

#[test]
fn a_region_is_the_same_block_cut_out_of_the_whole_turn() {
    let src = pattern(37, 23);
    let fill = Fill::Color(COLOR);
    for filter in ALL {
        for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
            for degrees in [0.0, 13.7, -41.2, 90.0, 180.0, 287.5] {
                let whole = src.rotated_by(degrees, extent, fill, filter);
                let (last_x, last_y) = (whole.w - 1, whole.h - 1);
                for (x, y, w, h) in [
                    (0, 0, whole.w, whole.h),
                    (3.min(last_x), 2.min(last_y), 10, 7),
                    (last_x, last_y, 1, 1),
                    (5.min(last_x), 0, whole.w, 4),
                    // 伸出整张图的部分被截掉
                    (last_x, last_y, 50, 50),
                ] {
                    let part = src.rotated_region(degrees, extent, fill, filter, (x, y, w, h));
                    let tag = format!("{filter:?} {extent:?} {degrees}° 取 {x},{y} {w}×{h}");
                    let (w, h) = (w.min(whole.w - x), h.min(whole.h - y));
                    assert_eq!((part.w, part.h), (w, h), "{tag}");
                    for j in 0..h {
                        for i in 0..w {
                            let want = whole.px[(y + j) * whole.w + x + i];
                            assert_eq!(part.px[j * w + i], want, "{tag} 在 {i},{j}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_region_outside_the_turned_picture_is_empty() {
    let src = pattern(20, 10);
    for (x, y) in [(500, 500), (0, 500), (500, 0)] {
        let part = src.rotated_region(
            10.0,
            Extent::Keep,
            Fill::WHITE,
            Filter::Bilinear,
            (x, y, 5, 5),
        );
        assert!(
            part.px.is_empty() && (part.w == 0 || part.h == 0),
            "{x},{y}"
        );
    }
    let none = src.rotated_region(
        10.0,
        Extent::Keep,
        Fill::WHITE,
        Filter::Bilinear,
        (0, 0, 0, 5),
    );
    assert!(none.px.is_empty());
}

#[test]
fn a_region_of_an_empty_picture_is_the_empty_picture() {
    let empty = Bitmap::from_argb(0, 0, vec![], true);
    let part = empty.rotated_region(
        30.0,
        Extent::Expand,
        Fill::WHITE,
        Filter::Bicubic,
        (0, 0, 9, 9),
    );
    assert_eq!((part.w, part.h), (0, 0));
}
