use super::*;
use crate::app::MIN_WIN;
use crate::view::Rect;

const IMG: (f64, f64) = (1000.0, 500.0);
const MIN_PX: f64 = 8.0;

/// 100%，图的左上角在窗口的 (50, 20)。
fn at_100() -> View {
    View {
        zoom: 1.0,
        ox: 50.0,
        oy: 20.0,
    }
}

// ---------- 框的两个角 ----------

#[test]
fn a_corner_inside_the_window_stays_put() {
    assert_eq!(clamp_to((10.0, 20.0), (100.0, 50.0)), (10.0, 20.0));
    assert_eq!(clamp_to((100.0, 50.0), (100.0, 50.0)), (100.0, 50.0));
}

#[test]
fn a_corner_dragged_out_of_the_window_stops_at_its_edge() {
    assert_eq!(clamp_to((-5.0, 70.0), (100.0, 50.0)), (0.0, 50.0));
    assert_eq!(clamp_to((500.0, -1.0), (100.0, 50.0)), (100.0, 0.0));
}

#[test]
fn a_window_with_no_size_does_not_panic() {
    assert_eq!(clamp_to((5.0, 5.0), (0.0, 0.0)), (0.0, 0.0));
    assert_eq!(clamp_to((5.0, 5.0), (-3.0, -3.0)), (0.0, 0.0));
}

#[test]
fn the_rect_does_not_care_which_corner_came_first() {
    let a = (30.4, 40.6);
    let b = (10.2, 10.2);
    assert_eq!(band_rect(a, b), (10, 10, 20, 31));
    assert_eq!(band_rect(b, a), (10, 10, 20, 31));
    assert_eq!(band_rect((a.0, b.1), (b.0, a.1)), (10, 10, 20, 31));
}

#[test]
fn a_band_with_no_area_has_no_size() {
    assert_eq!(band_rect((20.0, 20.0), (20.0, 20.0)), (20, 20, 0, 0));
}

// ---------- 框在图里圈出的一块 ----------

#[test]
fn a_band_maps_to_the_picture_under_it() {
    // 图的左上角在窗口 (50, 20)：窗口 (150, 70)–(350, 170) 就是图里 (100, 50)–(300, 150)
    let region = region_in_image(at_100(), IMG, (150.0, 70.0), (350.0, 170.0), MIN_PX);
    assert_eq!(region, Some([100.0, 50.0, 300.0, 150.0]));
}

#[test]
fn the_corners_may_come_in_any_order() {
    let a = (150.0, 70.0);
    let b = (350.0, 170.0);
    let want = region_in_image(at_100(), IMG, a, b, MIN_PX);
    assert!(want.is_some());
    assert_eq!(region_in_image(at_100(), IMG, b, a, MIN_PX), want);
    assert_eq!(
        region_in_image(at_100(), IMG, (a.0, b.1), (b.0, a.1), MIN_PX),
        want
    );
}

#[test]
fn the_zoom_of_the_view_is_taken_into_account() {
    let view = View {
        zoom: 2.0,
        ox: -100.0,
        oy: -40.0,
    };
    // 窗口 (100, 60) 是图里 ((100+100)/2, (60+40)/2) = (100, 50)；(300, 160) 是 (200, 100)
    let region = region_in_image(view, IMG, (100.0, 60.0), (300.0, 160.0), MIN_PX);
    assert_eq!(region, Some([100.0, 50.0, 200.0, 100.0]));
}

#[test]
fn the_part_outside_the_picture_is_cut_off() {
    // 从图的左上角外面（窗口里的空白）拖进图里
    let region = region_in_image(at_100(), IMG, (0.0, 0.0), (150.0, 70.0), MIN_PX);
    assert_eq!(region, Some([0.0, 0.0, 100.0, 50.0]));
    // 越过右下角
    let region = region_in_image(at_100(), IMG, (900.0, 400.0), (1200.0, 700.0), MIN_PX);
    assert_eq!(region, Some([850.0, 380.0, 1000.0, 500.0]));
}

#[test]
fn a_band_wholly_off_the_picture_is_nothing() {
    // 图在窗口 (50, 20) 起；框在它左边的空白里
    assert_eq!(
        region_in_image(at_100(), IMG, (5.0, 100.0), (40.0, 200.0), MIN_PX),
        None
    );
    // 在它下面的空白里
    assert_eq!(
        region_in_image(at_100(), IMG, (100.0, 600.0), (300.0, 700.0), MIN_PX),
        None
    );
}

#[test]
fn a_tiny_band_is_a_slip_of_the_hand() {
    // 宽 5、高 6：任何一边不够都不算
    assert_eq!(
        region_in_image(at_100(), IMG, (100.0, 100.0), (105.0, 300.0), MIN_PX),
        None
    );
    assert_eq!(
        region_in_image(at_100(), IMG, (100.0, 100.0), (300.0, 106.0), MIN_PX),
        None
    );
    // 正好够
    assert!(region_in_image(at_100(), IMG, (100.0, 100.0), (108.0, 108.0), MIN_PX).is_some());
}

#[test]
fn a_band_that_only_grazes_the_picture_is_nothing() {
    // 框有 43 宽，但大半在图外，落在图里的只有 3 宽
    assert_eq!(
        region_in_image(at_100(), IMG, (10.0, 100.0), (53.0, 300.0), MIN_PX),
        None
    );
}

#[test]
fn the_size_floor_counts_screen_pixels_not_picture_pixels() {
    // 缩小到 50%：窗口里 10 个像素是图里 20 个；框够大，圈出的一块在窗口里也够大
    let view = View {
        zoom: 0.5,
        ox: 0.0,
        oy: 0.0,
    };
    let region = region_in_image(view, IMG, (10.0, 10.0), (20.0, 20.0), MIN_PX);
    assert_eq!(region, Some([20.0, 20.0, 40.0, 40.0]));
    // 放大到 8 倍：窗口里 4 个像素不够，哪怕只是图里的半个像素
    let view = View {
        zoom: 8.0,
        ox: 0.0,
        oy: 0.0,
    };
    assert_eq!(
        region_in_image(view, IMG, (10.0, 10.0), (14.0, 14.0), MIN_PX),
        None
    );
}

// ---------- 放大成多少 ----------

#[test]
fn the_region_just_fits_the_area() {
    // 200×100 放进 1000×400：宽能放大 5 倍，高能放大 4 倍，取小的
    let (zoom, center) = zoom_for([100.0, 50.0, 300.0, 150.0], (1000.0, 400.0));
    assert_eq!(zoom, 4.0);
    assert_eq!(center, (200.0, 100.0));
}

#[test]
fn a_tiny_region_is_not_blown_up_past_the_zoom_limit() {
    let (zoom, _) = zoom_for([10.0, 10.0, 12.0, 12.0], (1920.0, 1040.0));
    assert_eq!(zoom, view::MAX_ZOOM);
}

#[test]
fn a_region_as_big_as_the_area_is_exactly_one_to_one() {
    // 差一丁点的 100% 修成正好的，免得误差一直带着走
    let (zoom, _) = zoom_for([0.0, 0.0, 1920.0 + 1e-8, 1040.0], (1920.0, 1040.0));
    assert_eq!(zoom, 1.0);
}

#[test]
fn a_region_bigger_than_the_area_zooms_out() {
    let (zoom, _) = zoom_for([0.0, 0.0, 4000.0, 2000.0], (2000.0, 1000.0));
    assert_eq!(zoom, 0.5);
}

// ---------- 窗口随图时，框的中心落在工作区正中 ----------

#[test]
fn the_region_ends_up_in_the_middle_of_the_work_area() {
    let wa = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1040.0,
    };
    let img = (4000.0, 3000.0);
    let region = [1000.0, 1000.0, 1400.0, 1300.0];
    let (zoom, center) = zoom_for(region, (wa.w, wa.h));
    let plan = view::plan_window(
        img,
        zoom,
        center,
        (wa.x + wa.w / 2.0, wa.y + wa.h / 2.0),
        wa,
        MIN_WIN,
    );
    // 放大后的图远大于工作区：窗口占满它
    assert_eq!(plan.size, (1920, 1040));
    assert_eq!(plan.pos, (0, 0));
    // 框的中心在窗口正中
    let shown = (
        plan.view.ox + center.0 * zoom,
        plan.view.oy + center.1 * zoom,
    );
    assert!((shown.0 - 960.0).abs() < 1.0, "{shown:?}");
    assert!((shown.1 - 520.0).abs() < 1.0, "{shown:?}");
    // 整个框都看得见：框放大之后比窗口小
    let (w, h) = (
        (region[2] - region[0]) * zoom,
        (region[3] - region[1]) * zoom,
    );
    assert!(w <= 1920.0 + 1e-6 && h <= 1040.0 + 1e-6, "{w} × {h}");
}

#[test]
fn a_region_of_a_small_picture_may_leave_the_window_smaller_than_the_work_area() {
    let wa = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1040.0,
    };
    // 窄长的图：500 高，放大到 1.92 倍后只有 960 高，窗口不必占满工作区的高
    let img = (4000.0, 500.0);
    let region = [0.0, 0.0, 1000.0, 500.0];
    let (zoom, center) = zoom_for(region, (wa.w, wa.h));
    let plan = view::plan_window(
        img,
        zoom,
        center,
        (wa.x + wa.w / 2.0, wa.y + wa.h / 2.0),
        wa,
        MIN_WIN,
    );
    assert_eq!(plan.size, (1920, 960));
    // 窗口在工作区里上下居中
    assert_eq!(plan.pos, (0, 40));
}
