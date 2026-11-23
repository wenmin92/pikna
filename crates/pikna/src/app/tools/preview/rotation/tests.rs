use std::time::Duration;

use pikna_raster::{draw, Bitmap, Extent, Fill, Filter, Quality};

use super::*;
use crate::codec::{Decoded, Frame};

fn view(zoom: f64, ox: f64, oy: f64) -> View {
    View { zoom, ox, oy }
}

/// 带花纹的不透明图，每个像素都不一样。
fn pattern(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(2_654_435_761) >> 8)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn picture_of(frames: Vec<Bitmap>) -> Arc<Picture> {
    let frames = frames
        .into_iter()
        .map(|bmp| Frame {
            bmp,
            delay: Duration::from_millis(40),
        })
        .collect();
    Arc::new(Picture::from_decoded(Decoded::of(frames, "TEST", None)))
}

/// 双线性、扩大画布、白底：预览测试的默认旋转。
fn turn(centi: i32) -> Rotation {
    Rotation {
        centi,
        extent: Extent::Expand,
        fill: Fill::WHITE,
        filter: Filter::Bilinear,
    }
}

/// 窗口 `win` 的像素缓冲，把 `proxy` 摆在 `place` 画上去。
fn screen(proxy: &Pyramid, place: Placement, win: (usize, usize)) -> Vec<u32> {
    let mut buf = vec![0xFF1B_1B1Bu32; win.0 * win.1];
    draw(&mut buf, win.0, win.1, proxy, place, Quality::Good);
    buf
}

/// 图居中放在窗口里的视图。
fn centred(zoom: f64, (w, h): (usize, usize), win: (usize, usize)) -> View {
    view(
        zoom,
        (win.0 as f64 - w as f64 * zoom) / 2.0,
        (win.1 as f64 - h as f64 * zoom) / 2.0,
    )
}

// ---------- 摆放 ----------

#[test]
fn the_turned_picture_shares_the_centre_of_the_original_at_every_level() {
    let pyr = Pyramid::new(pattern(1000, 800));
    for zoom in [0.1, 0.5, 1.0, 3.0] {
        let v = view(zoom, -37.0, 21.0);
        let (cx, cy) = (v.ox + 1000.0 * zoom / 2.0, v.oy + 800.0 * zoom / 2.0);
        for level in 0..pyr.levels() {
            for centi in [0, 1234, -4500, 9000, 17000] {
                let s = spot(&pyr, v, turn(centi), level);
                let mid_x = s.left + s.canvas.0 as f64 * s.size / 2.0;
                let mid_y = s.top + s.canvas.1 as f64 * s.size / 2.0;
                assert!((mid_x - cx).abs() < 1e-9 && (mid_y - cy).abs() < 1e-9);
                assert_eq!(s.size, zoom * (1u64 << level) as f64);
            }
        }
    }
}

#[test]
fn placement_puts_the_block_where_the_turned_picture_would_be_drawn() {
    let pic = picture_of(vec![pattern(300, 200)]);
    let win = (200, 150);
    let mut preview = Preview::default();
    let v = view(2.0, -250.0, -160.0);
    let t = turn(3000);
    let (_, place) = preview.render_rotation(&pic, 0, v, win, t).unwrap();
    let pyr = &pic.frames[0].pyr;
    let plan = plan(pyr, v, win, t).unwrap();
    let s = spot(pyr, v, t, 0);
    assert_eq!(plan.level, 0);
    assert_eq!(place.zoom, 2.0);
    assert_eq!(place.ox, s.left + 2.0 * plan.x as f64);
    assert_eq!(place.oy, s.top + 2.0 * plan.y as f64);
    // 缩小到第 1 级：块上一个像素是原图两个像素；窗口放得下整张转过的图，块就是整张
    let big = (400, 300);
    let v = centred(0.5, (300, 200), big);
    let (proxy, place) = preview.render_rotation(&pic, 0, v, big, t).unwrap();
    assert_eq!(place.zoom, 1.0);
    let canvas = turn(3000).canvas((150, 100));
    assert_eq!((proxy.base().w, proxy.base().h), canvas);
    // 块的左上角就是转过的整张图的左上角：中心与原图的中心重合
    let (mid_x, mid_y) = (v.ox + 300.0 * 0.5 / 2.0, v.oy + 200.0 * 0.5 / 2.0);
    assert!((place.ox + canvas.0 as f64 / 2.0 - mid_x).abs() < 1e-9);
    assert!((place.oy + canvas.1 as f64 / 2.0 - mid_y).abs() < 1e-9);
}

// ---------- 取框 ----------

#[test]
fn at_100_percent_the_block_is_the_part_of_the_turned_picture_that_shows() {
    let pyr = Pyramid::new(pattern(1000, 800));
    let win = (400, 300);
    let v = centred(1.0, (1000, 800), win);
    let p = plan(&pyr, v, win, turn(3000)).unwrap();
    assert_eq!(p.level, 0);
    let canvas = turn(3000).canvas((1000, 800));
    // 窗口只露出转过的图当中的一块：比窗口大不了一个像素
    assert!(
        p.w >= 400 && p.w <= 401 && p.h >= 300 && p.h <= 301,
        "{p:?}"
    );
    assert!(p.x > 0 && p.x + p.w < canvas.0 && p.y > 0 && p.y + p.h < canvas.1);
    // 图比窗口小：整张取走
    let small = Pyramid::new(pattern(100, 80));
    let v = centred(1.0, (100, 80), win);
    let p = plan(&small, v, win, turn(3000)).unwrap();
    assert_eq!((p.level, p.x, p.y), (0, 0, 0));
    assert_eq!((p.w, p.h), turn(3000).canvas((100, 80)));
}

#[test]
fn zoomed_out_the_plan_uses_the_level_that_draw_would() {
    let pyr = Pyramid::new(pattern(1000, 800));
    let win = (800, 600);
    let level =
        |zoom| plan(&pyr, centred(zoom, (1000, 800), win), win, turn(3000)).map(|p| p.level);
    assert_eq!(level(2.0), Some(0));
    assert_eq!(level(1.0), Some(0));
    // 50%：取第 1 级；26%：第 1 级（0.26·2 = 0.52）；12%：第 3 级
    assert_eq!(level(0.5), Some(1));
    assert_eq!(level(0.26), Some(1));
    assert_eq!(level(0.12), Some(3));
}

#[test]
fn a_block_that_is_too_big_falls_back_to_a_smaller_level() {
    let pyr = Pyramid::new(pattern(1000, 800));
    let win = (400, 300);
    let v = centred(1.0, (1000, 800), win);
    let whole = plan_within(&pyr, v, win, turn(3000), usize::MAX).unwrap();
    assert_eq!(whole.level, 0);
    let area = whole.w * whole.h;
    let fits = plan_within(&pyr, v, win, turn(3000), area).unwrap();
    assert_eq!(fits, whole);
    let smaller = plan_within(&pyr, v, win, turn(3000), area - 1).unwrap();
    assert_eq!(smaller.level, 1);
    assert!(smaller.w * smaller.h <= area / 4 + smaller.w + smaller.h);
    // 小到最后一级还是超了：就用最后一级，不是出错
    let last = plan_within(&pyr, v, win, turn(3000), 1).unwrap();
    assert_eq!(last.level, pyr.levels() - 1);
}

#[test]
fn a_picture_wholly_outside_the_window_has_nothing_to_show() {
    let pic = picture_of(vec![pattern(100, 80)]);
    let mut preview = Preview::default();
    for (ox, oy) in [(5000.0, 0.0), (0.0, 5000.0), (-5000.0, -5000.0)] {
        let v = view(1.0, ox, oy);
        assert!(plan(&pic.frames[0].pyr, v, (200, 150), turn(1000)).is_none());
        assert!(preview
            .render_rotation(&pic, 0, v, (200, 150), turn(1000))
            .is_none());
    }
}

#[test]
fn plans_stay_inside_the_canvas_and_cover_what_shows() {
    let pyr = Pyramid::new(pattern(777, 531));
    let win = (320usize, 240usize);
    for centi in [1, 3000, -4500, 9000, 12345, 17999] {
        for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
            for zoom in [0.03, 0.1, 0.26, 0.5, 0.77, 1.0, 1.7, 5.0, 32.0] {
                for (fx, fy) in [(0.0, 0.0), (0.3, 0.8), (1.0, 1.0), (0.5, 0.0)] {
                    // 图比窗口大的轴随便挪到某个合法位置，小的轴居中
                    let axis = |len: f64, win: f64, f: f64| {
                        let size = len * zoom;
                        if size <= win {
                            (win - size) / 2.0
                        } else {
                            (win - size) * f
                        }
                    };
                    let v = view(zoom, axis(777.0, 320.0, fx), axis(531.0, 240.0, fy));
                    let t = Rotation {
                        extent,
                        ..turn(centi)
                    };
                    let tag = format!("{centi} {extent:?} 缩放 {zoom} 偏移 {fx},{fy}");
                    let Some(p) = plan_within(&pyr, v, win, t, 200_000) else {
                        // 没有取框，只可能是整张转过的图都在窗口之外：转过的图占的地方与原图不是一块，
                        // 放大了看原图的边角时，那里可能已经没有图了（留几个像素的余地给各级取整的差别）
                        let c = t.canvas((777, 531));
                        let (cx, cy) = (v.ox + 777.0 * zoom / 2.0, v.oy + 531.0 * zoom / 2.0);
                        let (half_w, half_h) = (c.0 as f64 * zoom / 2.0, c.1 as f64 * zoom / 2.0);
                        let outside = cx + half_w <= 8.0
                            || cx - half_w >= 312.0
                            || cy + half_h <= 8.0
                            || cy - half_h >= 232.0;
                        assert!(outside, "{tag}：图露在窗口里，应当有取框");
                        continue;
                    };
                    let s = spot(&pyr, v, t, p.level);
                    assert!(p.w >= 1 && p.h >= 1, "{tag}");
                    assert!(p.x + p.w <= s.canvas.0 && p.y + p.h <= s.canvas.1, "{tag}");
                    // 取框盖住窗口里露出来的那部分（容许浮点误差）
                    let edge = |origin: f64, start: usize, len: usize| {
                        (
                            origin + s.size * start as f64,
                            origin + s.size * (start + len) as f64,
                        )
                    };
                    let (bx0, bx1) = edge(s.left, p.x, p.w);
                    let (by0, by1) = edge(s.top, p.y, p.h);
                    let (shown_x0, shown_x1) = (
                        s.left.max(0.0),
                        (s.left + s.size * s.canvas.0 as f64).min(320.0),
                    );
                    let (shown_y0, shown_y1) = (
                        s.top.max(0.0),
                        (s.top + s.size * s.canvas.1 as f64).min(240.0),
                    );
                    assert!(
                        bx0 <= shown_x0 + 1e-6 && bx1 >= shown_x1 - 1e-6,
                        "{tag}：横向"
                    );
                    assert!(
                        by0 <= shown_y0 + 1e-6 && by1 >= shown_y1 - 1e-6,
                        "{tag}：纵向"
                    );
                }
            }
        }
    }
}

// ---------- 算出预览块 ----------

#[test]
fn at_100_percent_the_preview_is_the_turned_picture_pixel_for_pixel() {
    let pic = picture_of(vec![pattern(240, 160)]);
    let win = (200usize, 150usize);
    let v = centred(1.0, (240, 160), win);
    let mut preview = Preview::default();
    for centi in [3000, -1275, 9000, 4500, 17999] {
        for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
            for filter in [Filter::Nearest, Filter::Bicubic] {
                let t = Rotation {
                    centi,
                    extent,
                    fill: Fill::Color(0xFF20_40C0),
                    filter,
                };
                let (proxy, place) = preview
                    .render_rotation(&pic, 0, v, win, t)
                    .expect("图在窗口里");
                let got = screen(proxy, place, win);
                // 整张图转完，按同一个中心摆好，再画
                let whole =
                    pic.frames[0]
                        .pyr
                        .base()
                        .rotated_by(t.degrees(), extent, t.fill, filter);
                let place = Placement {
                    ox: v.ox + 120.0 - whole.w as f64 / 2.0,
                    oy: v.oy + 80.0 - whole.h as f64 / 2.0,
                    zoom: 1.0,
                };
                let want = screen(&Pyramid::flat(whole), place, win);
                // 块的边上多半圈取样的差别只会落在窗口的最外两圈：只比里面
                for y in 2..win.1 - 2 {
                    for x in 2..win.0 - 2 {
                        let i = y * win.0 + x;
                        assert_eq!(got[i], want[i], "{centi}° {extent:?} {filter:?} 在 {x},{y}");
                    }
                }
            }
        }
    }
}

#[test]
fn unchanged_conditions_reuse_the_block_and_any_change_recomputes_it() {
    let pic = picture_of(vec![pattern(120, 90), pattern(120, 90)]);
    let win = (80usize, 60usize);
    // 不在整数像素上，免得挪一点点就多露出一列
    let v = view(1.0, -20.3, -15.3);
    let mut preview = Preview::default();
    // 算好的块的像素缓冲的地址：重算会换新缓冲（旧的这时还没放掉），所以地址相同就是没重算
    let id = |p: &mut Preview, pic: &Arc<Picture>, frame, v, t| -> usize {
        p.render_rotation(pic, frame, v, win, t)
            .unwrap()
            .0
            .base()
            .px
            .as_ptr() as usize
    };
    let t = turn(2000);
    let first = id(&mut preview, &pic, 0, v, t);
    assert_eq!(first, id(&mut preview, &pic, 0, v, t), "条件相同：不重算");
    // 平移了一点，窗口里露出的还是同一块：不重算，只是摆放变了
    let nudge = view(1.0, v.ox + 0.1, v.oy + 0.1);
    assert_eq!(first, id(&mut preview, &pic, 0, nudge, t));
    let mut place = |view| {
        let (_, place) = preview.render_rotation(&pic, 0, view, win, t).unwrap();
        (place.ox, place.oy)
    };
    let (before, after) = (place(v), place(nudge));
    assert!((after.0 - before.0 - 0.1).abs() < 1e-9 && (after.1 - before.1 - 0.1).abs() < 1e-9);
    // 平移了一整个像素：露出的那一块不同了，重算
    assert_ne!(
        first,
        id(&mut preview, &pic, 0, view(1.0, v.ox + 1.0, v.oy), t)
    );
    let first = id(&mut preview, &pic, 0, v, t);
    // 滑块动了、画布变了、空白处换了色、算法换了
    let mut last = first;
    for changed in [
        turn(2010),
        Rotation {
            extent: Extent::Keep,
            ..t
        },
        Rotation {
            fill: Fill::BLACK,
            ..t
        },
        Rotation {
            filter: Filter::Lanczos,
            ..t
        },
    ] {
        let at = id(&mut preview, &pic, 0, v, changed);
        assert_ne!(at, last, "{changed:?} 应当重算");
        // 改回来也是重算（只留着最近一次）
        last = id(&mut preview, &pic, 0, v, t);
        assert_ne!(last, at, "改回 {t:?} 应当重算");
    }
    // 换了一帧
    id(&mut preview, &pic, 1, v, t);
    assert_eq!(preview.turned.as_ref().map(|c| c.frame), Some(1));
    // 换了图（哪怕内容一样）
    let other = picture_of(vec![pattern(120, 90)]);
    id(&mut preview, &other, 0, v, t);
    assert!(preview
        .turned
        .as_ref()
        .is_some_and(|c| Arc::ptr_eq(&c.pic, &other)));
    // 清掉之后不再占着图
    preview.clear();
    assert!(preview.turned.is_none());
    assert_eq!(Arc::strong_count(&other), 1);
}

#[test]
fn an_out_of_range_frame_is_clamped_to_the_last_one() {
    let pic = picture_of(vec![pattern(40, 30), pattern(40, 30)]);
    let mut preview = Preview::default();
    let v = centred(1.0, (40, 30), (60, 45));
    assert!(preview
        .render_rotation(&pic, 7, v, (60, 45), turn(500))
        .is_some());
    assert_eq!(preview.turned.as_ref().map(|c| c.frame), Some(1));
}

#[test]
fn a_clear_fill_keeps_the_corners_clear_so_the_checkerboard_shows_through() {
    let pic = picture_of(vec![pattern(60, 40)]);
    let mut preview = Preview::default();
    let t = Rotation {
        fill: Fill::TRANSPARENT,
        ..turn(3000)
    };
    let v = centred(1.0, (60, 40), (100, 100));
    let (proxy, _) = preview.render_rotation(&pic, 0, v, (100, 100), t).unwrap();
    assert!(!proxy.base().opaque);
    assert_eq!(proxy.base().px[0] >> 24, 0, "左上角是转出来的空白");
}
