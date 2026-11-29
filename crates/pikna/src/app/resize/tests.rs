use super::*;

const WA: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1920.0,
    h: 1040.0,
};
const MIN: (f64, f64) = (160.0, 120.0);
const REACH: f64 = 14.0;

#[test]
fn each_corner_is_recognized() {
    let win = (800.0, 600.0);
    assert_eq!(corner_at((2.0, 3.0), win, REACH), Some(Corner::NorthWest));
    assert_eq!(corner_at((797.0, 3.0), win, REACH), Some(Corner::NorthEast));
    assert_eq!(corner_at((2.0, 597.0), win, REACH), Some(Corner::SouthWest));
    assert_eq!(
        corner_at((797.0, 597.0), win, REACH),
        Some(Corner::SouthEast)
    );
}

#[test]
fn the_zone_is_a_square_of_reach_pixels() {
    let win = (800.0, 600.0);
    assert_eq!(corner_at((0.0, 0.0), win, REACH), Some(Corner::NorthWest));
    assert_eq!(corner_at((13.9, 13.9), win, REACH), Some(Corner::NorthWest));
    // 差一点点就出了方块：只挨着一条边，不算角
    assert_eq!(corner_at((14.0, 13.9), win, REACH), None);
    assert_eq!(corner_at((13.9, 14.0), win, REACH), None);
    assert_eq!(
        corner_at((786.0, 586.0), win, REACH),
        Some(Corner::SouthEast)
    );
    assert_eq!(corner_at((785.9, 586.0), win, REACH), None);
}

#[test]
fn edges_middle_and_outside_are_not_corners() {
    let win = (800.0, 600.0);
    // 四条边的中段
    assert_eq!(corner_at((400.0, 2.0), win, REACH), None);
    assert_eq!(corner_at((400.0, 598.0), win, REACH), None);
    assert_eq!(corner_at((2.0, 300.0), win, REACH), None);
    assert_eq!(corner_at((798.0, 300.0), win, REACH), None);
    // 正中
    assert_eq!(corner_at((400.0, 300.0), win, REACH), None);
    // 窗口外面（拖动时指针可能出了窗口）
    assert_eq!(corner_at((-1.0, -1.0), win, REACH), None);
    assert_eq!(corner_at((800.0, 600.0), win, REACH), None);
}

#[test]
fn a_tiny_window_has_no_corners() {
    // 四个角的地方快要连成一片，点哪都像是角：干脆一个也不认
    assert_eq!(corner_at((2.0, 2.0), (50.0, 50.0), REACH), None);
    assert_eq!(corner_at((2.0, 2.0), (800.0, 50.0), REACH), None);
    assert_eq!(corner_at((2.0, 2.0), (50.0, 800.0), REACH), None);
    // 刚好够大时认
    assert_eq!(
        corner_at((2.0, 2.0), (56.0, 56.0), REACH),
        Some(Corner::NorthWest)
    );
}

#[test]
fn diagonal_cursors_follow_the_corner() {
    assert_eq!(Corner::NorthWest.cursor(), CursorIcon::NwseResize);
    assert_eq!(Corner::SouthEast.cursor(), CursorIcon::NwseResize);
    assert_eq!(Corner::NorthEast.cursor(), CursorIcon::NeswResize);
    assert_eq!(Corner::SouthWest.cursor(), CursorIcon::NeswResize);
}

#[test]
fn live_view_fits_the_whole_picture_and_centers_it() {
    // 窗口比图窄：按宽缩，上下露出底色
    let v = live_view((800.0, 600.0), (400.0, 500.0));
    assert!((v.zoom - 0.5).abs() < 1e-12);
    assert_eq!((v.ox, v.oy), (0.0, 100.0));
    // 窗口比图宽：按高缩，左右露出底色
    let v = live_view((800.0, 600.0), (1200.0, 300.0));
    assert!((v.zoom - 0.5).abs() < 1e-12);
    assert_eq!((v.ox, v.oy), (400.0, 0.0));
}

#[test]
fn snap_shrinks_the_window_to_the_picture_shape() {
    // 图 800×600，窗口拖成 1000×500：按高适应（500/600），窗口收成 667×500
    let plan = snap(
        (800.0, 600.0),
        (1000.0, 500.0),
        (100.0, 100.0),
        Corner::SouthEast,
        WA,
        MIN,
    );
    assert_eq!(plan.size, (667, 500));
    assert!((plan.view.zoom - 500.0 / 600.0).abs() < 1e-12);
    // 收完以后图基本铺满窗口（取整留下的不到一个像素的缝，居中摆）
    assert!(plan.view.ox.abs() < 0.5 && plan.view.oy.abs() < 0.5);
}

#[test]
fn snap_keeps_the_opposite_corner_in_place() {
    // 拖完时窗口 1000×500，左上角在 (100,100)，所以右下角在 (1100,600)
    let snap_at = |corner| {
        snap(
            (800.0, 600.0),
            (1000.0, 500.0),
            (100.0, 100.0),
            corner,
            WA,
            MIN,
        )
    };
    // 拖右下角：左上角不动
    assert_eq!(snap_at(Corner::SouthEast).pos, (100, 100));
    // 拖左上角：右下角不动（右边 1100，下边 600）
    let plan = snap_at(Corner::NorthWest);
    assert_eq!(plan.size, (667, 500));
    assert_eq!(plan.pos, (433, 100));
    assert_eq!(plan.pos.0 + plan.size.0 as i32, 1100);
    // 拖右上角：左下角不动
    assert_eq!(snap_at(Corner::NorthEast).pos, (100, 100));
    // 拖左下角：右上角不动
    assert_eq!(snap_at(Corner::SouthWest).pos, (433, 100));
}

#[test]
fn snap_moves_a_north_corner_down_when_the_window_gets_shorter() {
    // 图 800×600，窗口拖成 400×500（左上角 (50,200)）：按宽适应 0.5，收成 400×300，
    // 拖的是上边的角，下边（700）不动，所以窗口顶边落在 400
    let plan = snap(
        (800.0, 600.0),
        (400.0, 500.0),
        (50.0, 200.0),
        Corner::NorthEast,
        WA,
        MIN,
    );
    assert_eq!(plan.size, (400, 300));
    assert_eq!(plan.pos, (50, 400));
    assert_eq!(plan.pos.1 + plan.size.1 as i32, 700);
}

#[test]
fn snap_never_exceeds_the_work_area() {
    // 窗口被拖得比工作区还大：先收回工作区里，再按收回来的大小定缩放
    let plan = snap(
        (800.0, 600.0),
        (3000.0, 2000.0),
        (-500.0, -300.0),
        Corner::SouthEast,
        WA,
        MIN,
    );
    assert!(plan.size.0 as f64 <= WA.w && plan.size.1 as f64 <= WA.h);
    assert_eq!(plan.size, (1387, 1040));
    // 位置也挪回工作区里
    assert_eq!(plan.pos, (0, 0));
    assert!((plan.view.zoom - 1040.0 / 600.0).abs() < 1e-12);
}

#[test]
fn snap_pulls_a_window_back_from_beyond_the_right_and_bottom_edges() {
    let plan = snap(
        (800.0, 600.0),
        (800.0, 600.0),
        (1500.0, 800.0),
        Corner::SouthEast,
        WA,
        MIN,
    );
    assert_eq!(plan.size, (800, 600));
    assert_eq!(plan.pos, (1120, 440));
}

#[test]
fn snap_respects_the_minimum_window() {
    let plan = snap(
        (800.0, 600.0),
        (100.0, 80.0),
        (300.0, 300.0),
        Corner::SouthEast,
        WA,
        MIN,
    );
    assert_eq!(plan.size, (160, 120));
    // 比窗口小的图居中，不会偏
    assert!(plan.view.ox >= 0.0 && plan.view.oy >= 0.0);
}

#[test]
fn snap_stops_enlarging_at_the_maximum_zoom() {
    // 很小的图：放大到头（32 倍）就不再放，窗口也就不再跟着变大
    let plan = snap(
        (10.0, 10.0),
        (1000.0, 800.0),
        (0.0, 0.0),
        Corner::SouthEast,
        WA,
        MIN,
    );
    assert_eq!(plan.size, (320, 320));
    assert!((plan.view.zoom - view::MAX_ZOOM).abs() < 1e-12);
}

#[test]
fn snap_of_an_untouched_window_changes_nothing() {
    // 窗口本来就是图的宽高比：吸附后大小、位置、缩放都不变
    let plan = snap(
        (800.0, 600.0),
        (400.0, 300.0),
        (200.0, 150.0),
        Corner::SouthWest,
        WA,
        MIN,
    );
    assert_eq!(plan.size, (400, 300));
    assert_eq!(plan.pos, (200, 150));
    assert!((plan.view.zoom - 0.5).abs() < 1e-12);
}
