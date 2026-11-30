use std::time::Duration;

use pikna_raster::{draw, Bitmap, Fill, Filter, Quality};

use super::*;
use crate::codec::{Decoded, Frame};
use crate::edit::{CORNERS_IN_PLACE, CORNER_UNIT};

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

/// 右上角往里拉、左下角往右拉的四个角：一个歪的四边形。
fn slanted() -> [(i32, i32); 4] {
    [
        (CORNER_UNIT / 10, CORNER_UNIT / 20),
        (CORNER_UNIT * 9 / 10, 0),
        (CORNER_UNIT, CORNER_UNIT),
        (CORNER_UNIT / 8, CORNER_UNIT * 9 / 10),
    ]
}

fn warp(corners: [(i32, i32); 4]) -> Warp {
    Warp {
        corners,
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
fn the_picture_stays_where_it_is_at_every_level() {
    let pyr = Pyramid::new(pattern(1000, 800));
    for zoom in [0.1, 0.5, 1.0, 3.0] {
        let v = view(zoom, -37.0, 21.0);
        for level in 0..pyr.levels() {
            let s = spot(&pyr, v, level);
            // 校正不改画布：左上角就是原图的左上角，一个像素占 zoom·2^level
            assert_eq!((s.left, s.top), (v.ox, v.oy));
            assert_eq!(s.size, zoom * (1u64 << level) as f64);
            assert_eq!(s.canvas, (pyr.level(level).w, pyr.level(level).h));
        }
    }
}

#[test]
fn placement_puts_the_block_where_the_picture_would_be_drawn() {
    let pic = picture_of(vec![pattern(300, 200)]);
    let win = (200, 150);
    let mut preview = Preview::default();
    let v = view(2.0, -250.0, -160.0);
    let (_, place) = preview
        .render_warp(&pic, 0, v, win, warp(slanted()))
        .unwrap();
    let pyr = &pic.frames[0].pyr;
    let p = plan(pyr, v, win).unwrap();
    assert_eq!(p.level, 0);
    assert_eq!(place.zoom, 2.0);
    assert_eq!(place.ox, v.ox + 2.0 * p.x as f64);
    assert_eq!(place.oy, v.oy + 2.0 * p.y as f64);
    // 缩小到第 1 级：块上一个像素是原图两个像素；窗口放得下整张图，块就是整张
    let big = (400, 300);
    let v = centred(0.5, (300, 200), big);
    let (proxy, place) = preview
        .render_warp(&pic, 0, v, big, warp(slanted()))
        .unwrap();
    assert_eq!(place.zoom, 1.0);
    assert_eq!((proxy.base().w, proxy.base().h), (150, 100));
    assert_eq!((place.ox, place.oy), (v.ox, v.oy));
}

// ---------- 取框 ----------

#[test]
fn at_100_percent_the_block_is_the_part_of_the_picture_that_shows() {
    let pyr = Pyramid::new(pattern(1000, 800));
    let win = (400, 300);
    let v = centred(1.0, (1000, 800), win);
    let p = plan(&pyr, v, win).unwrap();
    assert_eq!(p.level, 0);
    // 窗口只露出图当中的一块：比窗口大不了一个像素
    assert!(
        p.w >= 400 && p.w <= 401 && p.h >= 300 && p.h <= 301,
        "{p:?}"
    );
    assert!(p.x > 0 && p.x + p.w < 1000 && p.y > 0 && p.y + p.h < 800);
    // 图比窗口小：整张取走
    let small = Pyramid::new(pattern(100, 80));
    let v = centred(1.0, (100, 80), win);
    let p = plan(&small, v, win).unwrap();
    assert_eq!((p.level, p.x, p.y, p.w, p.h), (0, 0, 0, 100, 80));
}

#[test]
fn zoomed_out_the_plan_uses_the_level_that_draw_would() {
    let pyr = Pyramid::new(pattern(1000, 800));
    let win = (800, 600);
    let level = |zoom| plan(&pyr, centred(zoom, (1000, 800), win), win).map(|p| p.level);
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
    let whole = plan_within(&pyr, v, win, usize::MAX).unwrap();
    assert_eq!(whole.level, 0);
    let area = whole.w * whole.h;
    assert_eq!(plan_within(&pyr, v, win, area).unwrap(), whole);
    let smaller = plan_within(&pyr, v, win, area - 1).unwrap();
    assert_eq!(smaller.level, 1);
    assert!(smaller.w * smaller.h <= area / 4 + smaller.w + smaller.h);
    // 小到最后一级还是超了：就用最后一级，不是出错
    let last = plan_within(&pyr, v, win, 1).unwrap();
    assert_eq!(last.level, pyr.levels() - 1);
}

#[test]
fn a_picture_wholly_outside_the_window_has_nothing_to_show() {
    let pic = picture_of(vec![pattern(100, 80)]);
    let mut preview = Preview::default();
    for (ox, oy) in [(5000.0, 0.0), (0.0, 5000.0), (-5000.0, -5000.0)] {
        let v = view(1.0, ox, oy);
        assert!(plan(&pic.frames[0].pyr, v, (200, 150)).is_none());
        assert!(preview
            .render_warp(&pic, 0, v, (200, 150), warp(slanted()))
            .is_none());
    }
}

#[test]
fn plans_stay_inside_the_picture_and_cover_what_shows() {
    let pyr = Pyramid::new(pattern(777, 531));
    let win = (320usize, 240usize);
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
            let tag = format!("缩放 {zoom} 偏移 {fx},{fy}");
            let p = plan_within(&pyr, v, win, 200_000)
                .unwrap_or_else(|| panic!("{tag}：图露在窗口里，应当有取框"));
            let s = spot(&pyr, v, p.level);
            assert!(p.w >= 1 && p.h >= 1, "{tag}");
            assert!(p.x + p.w <= s.canvas.0 && p.y + p.h <= s.canvas.1, "{tag}");
            // 取框盖住窗口里露出来的那部分（容许浮点误差）
            let (bx0, bx1) = (
                s.left + s.size * p.x as f64,
                s.left + s.size * (p.x + p.w) as f64,
            );
            let (by0, by1) = (
                s.top + s.size * p.y as f64,
                s.top + s.size * (p.y + p.h) as f64,
            );
            let shown_x = (
                s.left.max(0.0),
                (s.left + s.size * s.canvas.0 as f64).min(320.0),
            );
            let shown_y = (
                s.top.max(0.0),
                (s.top + s.size * s.canvas.1 as f64).min(240.0),
            );
            assert!(
                bx0 <= shown_x.0 + 1e-6 && bx1 >= shown_x.1 - 1e-6,
                "{tag}：横向"
            );
            assert!(
                by0 <= shown_y.0 + 1e-6 && by1 >= shown_y.1 - 1e-6,
                "{tag}：纵向"
            );
        }
    }
}

// ---------- 算出预览块 ----------

#[test]
fn at_100_percent_the_preview_is_the_warped_picture_pixel_for_pixel() {
    let pic = picture_of(vec![pattern(240, 160)]);
    let win = (200usize, 150usize);
    let v = centred(1.0, (240, 160), win);
    let mut preview = Preview::default();
    let shapes = [
        slanted(),
        CORNERS_IN_PLACE,
        [
            (0, 0),
            (CORNER_UNIT, CORNER_UNIT / 6),
            (CORNER_UNIT, CORNER_UNIT * 5 / 6),
            (0, CORNER_UNIT),
        ],
    ];
    for corners in shapes {
        for filter in [Filter::Nearest, Filter::Bicubic] {
            let w = Warp {
                corners,
                fill: Fill::Color(0xFF20_40C0),
                filter,
            };
            let (proxy, place) = preview.render_warp(&pic, 0, v, win, w).expect("图在窗口里");
            let got = screen(proxy, place, win);
            // 整张图校正完，摆在原来的位置，再画
            let whole = pic.frames[0]
                .pyr
                .base()
                .warped(&corner_fractions(corners), w.fill, filter);
            let place = Placement {
                ox: v.ox,
                oy: v.oy,
                zoom: 1.0,
            };
            let want = screen(&Pyramid::flat(whole), place, win);
            assert_eq!(got, want, "{corners:?} {filter:?}");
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
    let id = |p: &mut Preview, pic: &Arc<Picture>, frame, v, w| -> usize {
        p.render_warp(pic, frame, v, win, w)
            .unwrap()
            .0
            .base()
            .px
            .as_ptr() as usize
    };
    let w = warp(slanted());
    let first = id(&mut preview, &pic, 0, v, w);
    assert_eq!(first, id(&mut preview, &pic, 0, v, w), "条件相同：不重算");
    // 平移了一点，窗口里露出的还是同一块：不重算，只是摆放变了
    let nudge = view(1.0, v.ox + 0.1, v.oy + 0.1);
    assert_eq!(first, id(&mut preview, &pic, 0, nudge, w));
    let mut place = |view| {
        let (_, place) = preview.render_warp(&pic, 0, view, win, w).unwrap();
        (place.ox, place.oy)
    };
    let (before, after) = (place(v), place(nudge));
    assert!((after.0 - before.0 - 0.1).abs() < 1e-9 && (after.1 - before.1 - 0.1).abs() < 1e-9);
    // 平移了一整个像素：露出的那一块不同了，重算
    assert_ne!(
        first,
        id(&mut preview, &pic, 0, view(1.0, v.ox + 1.0, v.oy), w)
    );
    let first = id(&mut preview, &pic, 0, v, w);
    // 拖了角、空白处换了色、算法换了
    let mut moved = slanted();
    moved[0].0 += 2000;
    let mut last = first;
    for changed in [
        warp(moved),
        Warp {
            fill: Fill::BLACK,
            ..w
        },
        Warp {
            filter: Filter::Lanczos,
            ..w
        },
    ] {
        let at = id(&mut preview, &pic, 0, v, changed);
        assert_ne!(at, last, "{changed:?} 应当重算");
        // 改回来也是重算（只留着最近一次）
        last = id(&mut preview, &pic, 0, v, w);
        assert_ne!(last, at, "改回 {w:?} 应当重算");
    }
    // 换了一帧
    id(&mut preview, &pic, 1, v, w);
    assert_eq!(preview.warped.as_ref().map(|c| c.frame), Some(1));
    // 换了图（哪怕内容一样）
    let other = picture_of(vec![pattern(120, 90)]);
    id(&mut preview, &other, 0, v, w);
    assert!(preview
        .warped
        .as_ref()
        .is_some_and(|c| Arc::ptr_eq(&c.pic, &other)));
    // 清掉之后不再占着图
    preview.clear();
    assert!(preview.warped.is_none());
    assert_eq!(Arc::strong_count(&other), 1);
}

#[test]
fn an_out_of_range_frame_is_clamped_to_the_last_one() {
    let pic = picture_of(vec![pattern(40, 30), pattern(40, 30)]);
    let mut preview = Preview::default();
    let v = centred(1.0, (40, 30), (60, 45));
    assert!(preview
        .render_warp(&pic, 7, v, (60, 45), warp(slanted()))
        .is_some());
    assert_eq!(preview.warped.as_ref().map(|c| c.frame), Some(1));
}

#[test]
fn a_clear_fill_keeps_the_outside_clear_so_the_checkerboard_shows_through() {
    let pic = picture_of(vec![pattern(60, 40)]);
    let mut preview = Preview::default();
    let w = Warp {
        fill: Fill::TRANSPARENT,
        ..warp(slanted())
    };
    let v = centred(1.0, (60, 40), (100, 100));
    let (proxy, _) = preview.render_warp(&pic, 0, v, (100, 100), w).unwrap();
    assert!(!proxy.base().opaque);
    assert_eq!(proxy.base().px[0] >> 24, 0, "左上角被拉进去，露出的是空白");
}

#[test]
fn corners_in_place_preview_is_the_picture_itself() {
    // 四个角没挪：预览块就是原图（切下来的一块），摆在原处
    let pic = picture_of(vec![pattern(90, 60)]);
    let win = (120usize, 80usize);
    let v = centred(1.0, (90, 60), win);
    let mut preview = Preview::default();
    let (proxy, place) = preview
        .render_warp(&pic, 0, v, win, warp(CORNERS_IN_PLACE))
        .unwrap();
    let got = screen(proxy, place, win);
    let here = Placement {
        ox: v.ox,
        oy: v.oy,
        zoom: 1.0,
    };
    assert_eq!(got, screen(&pic.frames[0].pyr, here, win));
}
