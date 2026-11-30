use super::*;

#[test]
fn the_thumbnail_size_follows_the_display_scale() {
    assert_eq!(side_px(96, 1.0), 96);
    assert_eq!(side_px(96, 1.5), 144);
    assert_eq!(side_px(96, 2.0), 192);
    // 取整：四舍五入
    assert_eq!(side_px(97, 1.25), 121);
}

#[test]
fn the_thumbnail_size_stays_within_what_the_engine_can_make() {
    // 设置里最小的 48，缩放比很小也不低于引擎的下限
    assert_eq!(side_px(48, 0.25), thumbs::MIN_SIDE);
    // 设置里最大的 256，缩放比很大也不高于引擎的上限
    assert_eq!(side_px(256, 8.0), thumbs::MAX_SIDE);
    // 离谱的缩放比也不越界、不出错
    assert_eq!(side_px(96, 0.0), thumbs::MIN_SIDE);
    assert_eq!(side_px(96, f64::MAX), thumbs::MAX_SIDE);
}

#[test]
fn the_strip_sits_on_the_bottom_edge_or_just_above_the_status_bar() {
    // 平时：窗口高 600，条高 120，贴着窗口底边
    assert_eq!(rows_in(600.0, 0, 120), (480.0, 600.0));
    // 编辑视图里状态栏（28）在最底下，条在它上面
    assert_eq!(rows_in(600.0, 28, 120), (452.0, 572.0));
}

#[test]
fn a_point_is_on_the_strip_inside_its_rows_and_the_window_width() {
    let rows = (480.0, 600.0);
    let win = (800.0, 600.0);
    // 上沿含、下沿不含
    assert!(inside(rows, win, (10.0, 480.0)));
    assert!(inside(rows, win, (799.5, 599.5)));
    assert!(!inside(rows, win, (10.0, 479.9)));
    assert!(!inside(rows, win, (10.0, 600.0)));
    // 左右都在窗口里才算
    assert!(inside(rows, win, (0.0, 500.0)));
    assert!(!inside(rows, win, (-0.5, 500.0)));
    assert!(!inside(rows, win, (800.0, 500.0)));
}

#[test]
fn the_row_above_the_status_bar_is_not_the_strip_and_the_status_bar_is_not_either() {
    let win = (800.0, 600.0);
    let rows = rows_in(win.1, 28, 120);
    assert!(inside(rows, win, (100.0, 452.0)));
    assert!(inside(rows, win, (100.0, 571.0)));
    assert!(!inside(rows, win, (100.0, 451.0)), "再往上是画面");
    assert!(!inside(rows, win, (100.0, 572.0)), "再往下是状态栏");
}

#[test]
fn a_new_strip_is_off_and_remembers_nothing() {
    let strip = Strip::new(96);
    assert!(!strip.on);
    assert!(!strip.config);
    assert_eq!(strip.size, 96);
    assert!(strip.scroll.is_none() && strip.held.is_none() && strip.hover.is_none());
}

#[test]
fn restarting_forgets_where_the_strip_was_scrolled_to_but_keeps_the_settings() {
    let mut strip = Strip::new(120);
    strip.on = true;
    strip.config = true;
    strip.scroll = Some((-340, 108));
    strip.held = Some(7);
    strip.hover = Some(3);
    strip.restart();
    assert!(strip.scroll.is_none() && strip.held.is_none() && strip.hover.is_none());
    assert!(strip.on && strip.config);
    assert_eq!(strip.size, 120);
}
