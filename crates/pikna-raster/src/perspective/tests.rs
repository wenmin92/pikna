use super::*;

const ALL: [Filter; 4] = Filter::ALL;
const RED: u32 = 0xFFC0_2010;

/// 红通道是列、绿通道是行的 `w`×`h` 不透明图（`w`、`h` 不超过 256）：
/// 一个像素的颜色就说明它来自源图的哪里。
fn coords(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | ((i % w) as u32) << 16 | ((i / w) as u32) << 8 | 0x40)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn solid(w: usize, h: usize, argb: u32) -> Bitmap {
    Bitmap::from_argb(w, h, vec![argb; w * h], argb >> 24 == 255)
}

/// 各种形状的四边形：梯形、一边长一边短、任意凸四边形、平行四边形、只拉了一个角。
fn quads() -> Vec<Corners> {
    vec![
        [(0.2, 0.0), (0.8, 0.0), (1.0, 1.0), (0.0, 1.0)],
        [(0.0, 0.0), (1.0, 0.1), (1.0, 0.9), (0.0, 1.0)],
        [(0.1, 0.05), (0.9, 0.2), (0.8, 0.95), (0.05, 0.7)],
        [(0.1, 0.0), (1.0, 0.0), (0.9, 1.0), (0.0, 1.0)],
        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.3, 0.8)],
    ]
}

/// 四边形的面积（像素）。
fn area(q: &Corners, (w, h): (usize, usize)) -> f64 {
    let p = pixels(q, (w, h));
    (0..4)
        .map(|i| p[i].0 * p[(i + 1) % 4].1 - p[(i + 1) % 4].0 * p[i].1)
        .sum::<f64>()
        / 2.0
}

fn alpha(p: u32) -> f64 {
    f64::from(p >> 24)
}

// ---------- 变换本身 ----------

#[test]
fn the_inverse_sends_each_corner_back_to_where_it_started() {
    let size = (200, 120);
    for q in quads() {
        assert!(is_valid_quad(&q, size), "{q:?}");
        let warp = Warp::new(&q, size).expect("能做出变换");
        for (i, &(x, y)) in pixels(&q, size).iter().enumerate() {
            let (u, v) = warp.back.at(x, y).expect("角上有对应的位置");
            assert!(
                (u - UPRIGHT[i].0).abs() < 1e-9 && (v - UPRIGHT[i].1).abs() < 1e-9,
                "{q:?} 的第 {i} 个角回到了 ({u}, {v})"
            );
        }
    }
}

#[test]
fn the_crossing_of_the_diagonals_is_the_middle_of_the_picture() {
    // 透视变换保持直线：四边形两条对角线的交点，对着原图两条对角线的交点（正中）
    let size = (200, 120);
    for q in quads() {
        let p = pixels(&q, size);
        let (a, b) = (p[0], p[2]);
        let (c, d) = (p[1], p[3]);
        // a + t·(b − a) = c + s·(d − c)
        let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
        let den = r.0 * s.1 - r.1 * s.0;
        let t = ((c.0 - a.0) * s.1 - (c.1 - a.1) * s.0) / den;
        let (x, y) = (a.0 + t * r.0, a.1 + t * r.1);
        let (u, v) = Warp::new(&q, size).unwrap().back.at(x, y).unwrap();
        assert!(
            (u - 0.5).abs() < 1e-9 && (v - 0.5).abs() < 1e-9,
            "{q:?}：({u}, {v})"
        );
    }
}

#[test]
fn points_along_an_edge_stay_on_that_edge_of_the_picture() {
    let size = (200, 120);
    for q in quads() {
        let p = pixels(&q, size);
        let warp = Warp::new(&q, size).unwrap();
        // 上、右、下、左边：四边形上的点回到图的同一条边上（上边 v = 0，右边 u = 1，下边 v = 1，左边 u = 0）
        let on_v_axis = [true, false, true, false];
        let want = [0.0, 1.0, 1.0, 0.0];
        for i in 0..4 {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            for k in 1..10 {
                let t = f64::from(k) / 10.0;
                let (x, y) = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                let (u, v) = warp.back.at(x, y).unwrap();
                let got = if on_v_axis[i] { v } else { u };
                assert!(
                    (got - want[i]).abs() < 1e-9,
                    "{q:?} 第 {i} 条边 t={t}：{got}"
                );
            }
        }
    }
}

#[test]
fn a_parallelogram_is_a_plain_shear_with_no_perspective() {
    // 平行四边形：图上等距的点在结果里仍然等距
    let q: Corners = [(0.1, 0.0), (1.0, 0.0), (0.9, 1.0), (0.0, 1.0)];
    let size = (100, 100);
    let warp = Warp::new(&q, size).unwrap();
    let at = |x: f64, y: f64| warp.back.at(x, y).unwrap();
    let (u0, v0) = at(30.0, 50.0);
    let (u1, v1) = at(40.0, 50.0);
    let (u2, v2) = at(50.0, 50.0);
    assert!(
        ((u1 - u0) - (u2 - u1)).abs() < 1e-12 && (v0 - v1).abs() < 1e-12 && (v1 - v2).abs() < 1e-12
    );
}

#[test]
fn a_point_beyond_the_horizon_has_no_place_in_the_picture() {
    // 两条腿在画布里的 (0.5, 0.257) 附近相交：它上面的画布落在“地平线”的另一侧
    let q: Corners = [(0.45, 0.4), (0.55, 0.4), (0.9, 0.9), (0.1, 0.9)];
    let size = (200, 200);
    assert!(is_valid_quad(&q, size));
    let warp = Warp::new(&q, size).unwrap();
    assert!(warp.back.at(100.0, 100.0).is_some(), "四边形里面有对应");
    assert!(warp.back.at(100.0, 10.0).is_none(), "地平线上面没有");
}

// ---------- 取出来的图 ----------

#[test]
fn corners_in_place_give_a_plain_copy_for_every_filter_and_fill() {
    let src = coords(37, 29);
    for filter in ALL {
        for fill in [Fill::WHITE, Fill::TRANSPARENT, Fill::Edge] {
            let out = src.warped(&UPRIGHT, fill, filter);
            assert_eq!((out.w, out.h), (37, 29));
            assert_eq!(out.px, src.px, "{filter:?} {fill:?}");
            assert!(out.opaque);
        }
    }
}

#[test]
fn the_picture_lands_on_the_quad_and_the_rest_is_fill() {
    // 上窄下宽的梯形：左上角还在画布的空白里，中间与底边都是图
    let src = coords(200, 120);
    let q: Corners = [(0.2, 0.0), (0.8, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let out = src.warped(&q, Fill::BLACK, Filter::Nearest);
    assert_eq!((out.w, out.h), (200, 120));
    assert_eq!(out.px[0], 0xFF00_0000, "左上角在四边形之外");
    assert_eq!(out.px[199], 0xFF00_0000, "右上角在四边形之外");
    // 原图正中（100, 60）去了对角线的交点：宽度的一半、高度的 0.375 处，即 (100, 45)
    let mid = out.px[45 * 200 + 100];
    let (col, row) = ((mid >> 16) & 0xFF, (mid >> 8) & 0xFF);
    assert!(
        col.abs_diff(100) <= 2 && row.abs_diff(60) <= 2,
        "({col}, {row})"
    );
    // 下边没有动：底下一行仍是图的底下一行，左下角与右下角都在
    let bottom = &out.px[119 * 200..];
    let want_row = (bottom[100] >> 8) & 0xFF;
    assert!(want_row >= 117, "底边来自原图的底部：{want_row}");
    assert_eq!((bottom[0] >> 16) & 0xFF, 0, "左下角来自原图的左边");
    assert!(((bottom[199] >> 16) & 0xFF) >= 198, "右下角来自原图的右边");
}

#[test]
fn the_result_covers_exactly_the_area_of_the_quad() {
    // 纯色的图、全透明的空白：每个像素的 alpha 就是它被四边形盖住的部分，加起来就是面积
    let src = solid(160, 120, RED);
    for q in quads() {
        for filter in [
            Filter::Nearest,
            Filter::Bilinear,
            Filter::Bicubic,
            Filter::Lanczos,
        ] {
            let out = src.warped(&q, Fill::TRANSPARENT, filter);
            let covered: f64 = out.px.iter().map(|&p| alpha(p)).sum::<f64>() / 255.0;
            let want = area(&q, (160, 120));
            assert!(
                (covered - want).abs() < want * 0.01,
                "{q:?} {filter:?}：盖住 {covered}，面积 {want}"
            );
            assert!(!out.opaque);
            // 预乘：每个像素的颜色不超过 alpha，纯色的图混出来的仍是同一个颜色
            for &p in &out.px {
                let a = p >> 24;
                assert!(((p >> 16) & 0xFF) <= a && ((p >> 8) & 0xFF) <= a && (p & 0xFF) <= a);
            }
        }
    }
}

#[test]
fn nearest_makes_hard_edges_and_the_others_smooth_ones() {
    let src = solid(120, 90, RED);
    let q: Corners = [(0.2, 0.0), (0.8, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let hard = src.warped(&q, Fill::TRANSPARENT, Filter::Nearest);
    assert!(
        hard.px.iter().all(|&p| p == 0 || p == RED),
        "最近邻只有图与空白"
    );
    let soft = src.warped(&q, Fill::TRANSPARENT, Filter::Bilinear);
    let partial = soft.px.iter().filter(|&&p| p != 0 && p != RED).count();
    assert!(partial > 100, "斜着的边上有半透明的过渡：{partial}");
}

#[test]
fn nearest_agrees_with_a_direct_inside_test() {
    let src = solid(90, 70, RED);
    for q in quads() {
        let out = src.warped(&q, Fill::TRANSPARENT, Filter::Nearest);
        let p = pixels(&q, (90, 70));
        for y in 0..70 {
            for x in 0..90 {
                let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
                let cross = |i: usize| {
                    let (a, b) = (p[i], p[(i + 1) % 4]);
                    (b.0 - a.0) * (cy - a.1) - (b.1 - a.1) * (cx - a.0)
                };
                // 中心正好压在边上的，在里面还是外面都行
                if (0..4).any(|i| cross(i).abs() < 1e-6) {
                    continue;
                }
                // 与四条边的叉积都是正的，就在里面
                let inside = (0..4).all(|i| cross(i) > 0.0);
                assert_eq!(out.px[y * 90 + x] != 0, inside, "{q:?} ({x}, {y})");
            }
        }
    }
}

#[test]
fn a_region_is_the_same_cut_out_of_the_whole_for_every_filter_and_fill() {
    let src = coords(120, 80);
    for q in quads() {
        for filter in ALL {
            for fill in [Fill::WHITE, Fill::TRANSPARENT, Fill::Edge] {
                let whole = src.warped(&q, fill, filter);
                let part = src.warped_region(&q, fill, filter, (13, 7, 50, 40));
                assert_eq!((part.w, part.h), (50, 40));
                for y in 0..40 {
                    for x in 0..50 {
                        assert_eq!(
                            part.px[y * 50 + x],
                            whole.px[(7 + y) * 120 + 13 + x],
                            "{q:?} {filter:?} {fill:?} ({x}, {y})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_region_is_clipped_to_the_picture() {
    let src = coords(40, 30);
    let q = quads()[0];
    let part = src.warped_region(&q, Fill::WHITE, Filter::Bilinear, (30, 20, 100, 100));
    assert_eq!((part.w, part.h, part.px.len()), (10, 10, 100));
    let out = src.warped_region(&q, Fill::WHITE, Filter::Bilinear, (500, 500, 10, 10));
    assert_eq!((out.w, out.h, out.px.len()), (0, 0, 0));
    // 角在原处的区域就是原图的这一块
    let plain = src.warped_region(&UPRIGHT, Fill::WHITE, Filter::Bilinear, (5, 4, 6, 3));
    assert_eq!((plain.w, plain.h), (6, 3));
    assert_eq!(plain.px[0], src.px[4 * 40 + 5]);
    assert_eq!(plain.px[2 * 6 + 5], src.px[6 * 40 + 10]);
}

#[test]
fn fills_are_white_transparent_or_the_edge_pixels() {
    // 左一列红、其余蓝的图；上窄下宽的梯形，左上角在四边形之外
    let (w, h) = (60, 40);
    let mut px = vec![0xFF00_00FF; w * h];
    for y in 0..h {
        px[y * w] = 0xFFFF_0000;
    }
    let src = Bitmap::from_argb(w, h, px, true);
    let q: Corners = [(0.3, 0.0), (0.7, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let white = src.warped(&q, Fill::WHITE, Filter::Bilinear);
    assert_eq!(white.px[0], 0xFFFF_FFFF);
    assert!(white.opaque, "不透明的图配白色的空白仍是不透明的");
    let clear = src.warped(&q, Fill::TRANSPARENT, Filter::Bilinear);
    assert_eq!(clear.px[0], 0);
    assert!(!clear.opaque);
    // 边缘延伸：左上角的空白取四边形左边外面的那一列，即图最左的一列（红）
    let edge = src.warped(&q, Fill::Edge, Filter::Bilinear);
    assert_eq!(edge.px[0], 0xFFFF_0000, "左上角延伸出图的左边缘");
    assert_eq!(edge.px[w - 1], 0xFF00_00FF, "右上角延伸出图的右边缘");
    assert!(edge.opaque);
}

#[test]
fn edge_fill_leaves_the_far_side_of_the_horizon_empty() {
    // 地平线在画布里：它上面没有对应的位置，延伸不出东西，是全透明的
    let src = solid(100, 100, RED);
    let q: Corners = [(0.45, 0.4), (0.55, 0.4), (0.9, 0.9), (0.1, 0.9)];
    let out = src.warped(&q, Fill::Edge, Filter::Bilinear);
    assert_eq!(out.px[5 * 100 + 50], 0, "地平线以上");
    assert_eq!(out.px[60 * 100 + 50], RED, "四边形里面");
    assert_eq!(out.px[95 * 100 + 5], RED, "四边形下面的空白延伸出图的边缘");
}

#[test]
fn corners_are_fractions_so_a_smaller_copy_has_the_same_shape() {
    let q = quads()[2];
    let big = solid(200, 160, RED).warped(&q, Fill::TRANSPARENT, Filter::Bilinear);
    let small = solid(100, 80, RED).warped(&q, Fill::TRANSPARENT, Filter::Bilinear);
    let share =
        |b: &Bitmap| b.px.iter().map(|&p| alpha(p)).sum::<f64>() / 255.0 / (b.w * b.h) as f64;
    assert!(
        (share(&big) - share(&small)).abs() < 0.005,
        "{} {}",
        share(&big),
        share(&small)
    );
    // 逐处也对得上：缩小一半的像素 (x, y) 对着大图的 (2x+1, 2y+1) 附近
    for (x, y) in [(5, 5), (50, 40), (30, 70), (90, 10), (2, 2)] {
        let (a, b) = (
            alpha(small.px[y * 100 + x]),
            alpha(big.px[(2 * y) * 200 + 2 * x]),
        );
        assert!((a - b).abs() <= 255.0 * 0.6, "({x}, {y})：{a} {b}");
    }
}

#[test]
fn translucent_pictures_stay_valid_premultiplied_pixels() {
    let px: Vec<u32> = (0..64 * 48)
        .map(|i: u32| {
            let a = (i * 37 % 256).max(1);
            let c = |k: u32| (i * k % 256).min(a);
            a << 24 | c(11) << 16 | c(7) << 8 | c(13)
        })
        .collect();
    let src = Bitmap::from_argb(64, 48, px, false);
    for q in quads() {
        for filter in ALL {
            for fill in [Fill::WHITE, Fill::TRANSPARENT, Fill::Edge] {
                let out = src.warped(&q, fill, filter);
                for &p in &out.px {
                    let a = p >> 24;
                    assert!(
                        ((p >> 16) & 0xFF) <= a && ((p >> 8) & 0xFF) <= a && (p & 0xFF) <= a,
                        "{q:?} {filter:?} {fill:?}：{p:08X}"
                    );
                }
            }
        }
    }
}

#[test]
fn quads_that_cannot_be_made_leave_the_picture_as_it_was() {
    let src = coords(30, 20);
    let same = |q: Corners| {
        let out = src.warped(&q, Fill::BLACK, Filter::Bilinear);
        assert_eq!(out.px, src.px, "{q:?}");
    };
    // 四个角重合、三个角排成一条直线、不是数
    same([(0.5, 0.5); 4]);
    same([(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (1.0, 1.0)]);
    same([(f64::NAN, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    same([(0.0, 0.0), (f64::INFINITY, 0.0), (1.0, 1.0), (0.0, 1.0)]);
    // 空图：原样返回
    let empty = Bitmap::from_argb(0, 7, Vec::new(), true);
    let out = empty.warped(&quads()[0], Fill::WHITE, Filter::Bicubic);
    assert_eq!((out.w, out.h, out.px.len()), (0, 7, 0));
}

// ---------- 能不能用 ----------

#[test]
fn the_four_corners_in_place_and_ordinary_quads_are_valid() {
    let size = (640, 480);
    assert!(is_valid_quad(&UPRIGHT, size));
    for q in quads() {
        assert!(is_valid_quad(&q, size), "{q:?}");
    }
}

#[test]
fn flipped_knotted_and_dented_quads_are_refused() {
    let size = (640, 480);
    // 上下两排对调（翻过去了）
    assert!(!is_valid_quad(
        &[(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)],
        size
    ));
    // 左右两个角对调（打了结）
    assert!(!is_valid_quad(
        &[(1.0, 0.0), (0.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
        size
    ));
    // 右下角推进了对角线以内（凹的）
    assert!(!is_valid_quad(
        &[(0.0, 0.0), (1.0, 0.0), (0.3, 0.3), (0.0, 1.0)],
        size
    ));
}

#[test]
fn nearly_flat_corners_and_tiny_quads_are_refused() {
    let size = (640, 480);
    // 右下角几乎落在右上与左下两个角的连线上：夹角平得快成了直线
    assert!(!is_valid_quad(
        &[(0.0, 0.0), (1.0, 0.0), (0.5, 0.52), (0.0, 1.0)],
        size
    ));
    // 离开连线远一些就行
    assert!(is_valid_quad(
        &[(0.0, 0.0), (1.0, 0.0), (0.7, 0.7), (0.0, 1.0)],
        size
    ));
    // 三个角排成一条直线
    assert!(!is_valid_quad(
        &[(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 1.0)],
        size
    ));
    // 不到整张图的 0.5%
    assert!(!is_valid_quad(
        &[(0.5, 0.5), (0.55, 0.5), (0.55, 0.55), (0.5, 0.55)],
        size
    ));
    // 刚好够大的（面积 1%）可以
    assert!(is_valid_quad(
        &[(0.5, 0.5), (0.6, 0.5), (0.6, 0.6), (0.5, 0.6)],
        size
    ));
}

#[test]
fn nothing_that_is_not_a_number_or_without_a_picture_is_valid() {
    let ok = quads()[0];
    assert!(!is_valid_quad(&ok, (0, 100)));
    assert!(!is_valid_quad(&ok, (100, 0)));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut q = ok;
        q[2].1 = bad;
        assert!(!is_valid_quad(&q, (100, 100)), "{bad}");
    }
}
