use super::*;

const AREA: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1920.0,
    h: 1040.0,
};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_zoom_range_keeps_the_short_side_readable_and_the_window_bounded() {
    // 普通的图：短边最小 24 像素；放大到长边或面积碰到上限为止
    let (lo, hi) = zoom_limits((1000, 500));
    assert!(close(lo, 24.0 / 500.0), "{lo}");
    assert!(close(hi, (48_000_000.0f64 / 500_000.0).sqrt()), "{hi}");
    // 比 24 像素还小的图不缩得比自己更小
    assert_eq!(zoom_limits((16, 16)).0, 1.0);
    // 很大的图：下限是全局的最小倍率，上限是面积
    let (lo, hi) = zoom_limits((8000, 8000));
    assert_eq!(lo, MIN_ZOOM);
    assert!(close(hi, (48_000_000.0f64 / 64_000_000.0).sqrt()), "{hi}");
    // 又细又长的图：上限先碰到边长，而且范围永远不会倒挂
    let (lo, hi) = zoom_limits((40_000, 10));
    assert!(lo <= hi && hi <= 16_384.0 / 40_000.0 + 1e-12, "{lo} {hi}");
    // 空图也不出岔子
    let (lo, hi) = zoom_limits((0, 0));
    assert!(lo <= hi);
}

#[test]
fn a_zoom_is_always_brought_into_the_range() {
    let natural = (800, 600);
    let (lo, hi) = zoom_limits(natural);
    assert_eq!(clamp_zoom(natural, 1.0), 1.0);
    assert_eq!(clamp_zoom(natural, 1e-9), lo);
    assert_eq!(clamp_zoom(natural, 1e9), hi);
    assert_eq!(clamp_zoom(natural, -3.0), lo);
    // 不是数的倍率退回 100%
    assert_eq!(clamp_zoom(natural, f64::NAN), 1.0);
    assert_eq!(clamp_zoom(natural, f64::INFINITY), hi);
}

#[test]
fn a_thumbnail_is_the_image_shrunk_until_its_long_side_is_160_pixels() {
    // 1600×1000 原大小：长边 1600 缩到 160，倍率 0.1
    let z = thumbnail_zoom((1600, 1000), 1.0);
    assert!(close(z, 0.1), "{z}");
    assert_eq!(window_size((1600, 1000), z), (160, 100));
    // 竖着的图一样看长边
    let z = thumbnail_zoom((1000, 2000), 1.0);
    assert_eq!(window_size((1000, 2000), z), (80, 160));
    // 已经放大着或缩小着的：缩略图的大小只跟图有关，跟现在的倍率无关
    assert_eq!(thumbnail_zoom((1600, 1000), 3.0), z_of((1600, 1000)));
    assert_eq!(thumbnail_zoom((1600, 1000), 0.5), z_of((1600, 1000)));
}

fn z_of(natural: (usize, usize)) -> f64 {
    thumbnail_zoom(natural, 1.0)
}

#[test]
fn a_window_already_smaller_than_a_thumbnail_is_left_alone() {
    // 100×100 的图自己就比缩略图小：不放大它
    assert_eq!(thumbnail_zoom((100, 100), 1.0), 1.0);
    // 缩小着的更不动：缩略图只会更小
    let z = thumbnail_zoom((1600, 1000), 0.05);
    assert!(close(z, 0.05), "{z}");
    // 不是数的倍率不出岔子，也在范围里
    let (lo, hi) = zoom_limits((1600, 1000));
    let z = thumbnail_zoom((1600, 1000), f64::NAN);
    assert!((lo..=hi).contains(&z), "{z}");
}

#[test]
fn a_very_long_picture_cannot_be_shrunk_below_the_short_side_limit() {
    // 4000×40：长边缩到 160 时短边只有 1.6 像素，窗口的短边下限（24 像素）说了算
    let natural = (4000, 40);
    let z = thumbnail_zoom(natural, 1.0);
    let (lo, _) = zoom_limits(natural);
    assert!(close(z, lo), "{z} {lo}");
    assert_eq!(window_size(natural, z).1, 24);
}

#[test]
fn the_window_is_the_image_times_the_zoom_in_whole_pixels() {
    assert_eq!(window_size((800, 600), 1.0), (800, 600));
    assert_eq!(window_size((800, 600), 0.5), (400, 300));
    // 半个像素进位
    assert_eq!(window_size((101, 50), 0.5), (51, 25));
    assert_eq!(window_size((3, 3), 0.1), (1, 1));
    // 再长也不超过上限
    assert_eq!(window_size((100_000, 10), 1.0), (16_384, 10));
}

#[test]
fn a_picture_too_big_for_the_screen_is_shrunk_with_a_margin() {
    // 2000×1000 放进 1000×1000：宽的那边先到，留 10%
    assert!(close(
        fit_zoom(
            (2000, 1000),
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1000.0,
                h: 1000.0
            }
        ),
        0.45
    ));
    // 小图可以放大到这么多（由调用方决定要不要）
    assert!(fit_zoom((100, 100), AREA) > 1.0);
}

#[test]
fn the_first_zoom_is_the_one_asked_for_or_actual_size_or_whatever_fits() {
    // 没指定：放得下就原大小
    assert_eq!(first_zoom((800, 600), None, AREA), 1.0);
    // 放不下就缩到放得下
    let fitted = first_zoom((6000, 4000), None, AREA);
    assert!(close(fitted, 1040.0 * SCREEN_SHARE / 4000.0), "{fitted}");
    // 指定了就照指定的，哪怕比屏幕还大
    assert_eq!(first_zoom((800, 600), Some(2.0), AREA), 2.0);
    assert!(close(first_zoom((6000, 4000), Some(0.9), AREA), 0.9));
    // 指定的倍率不合理：回到没指定时的样子
    assert_eq!(first_zoom((800, 600), Some(f64::NAN), AREA), 1.0);
    assert_eq!(first_zoom((800, 600), Some(-1.0), AREA), 1.0);
    // 超出范围的压进范围
    let (lo, hi) = zoom_limits((800, 600));
    assert_eq!(first_zoom((800, 600), Some(1e9), AREA), hi);
    assert_eq!(first_zoom((800, 600), Some(1e-9), AREA), lo);
}

#[test]
fn zooming_keeps_the_point_under_the_pointer_where_it_was() {
    // 放大一倍，指针在窗口的四分之一处
    assert_eq!(
        anchored((100, 100), (200, 100), (400, 200), (50.0, 25.0)),
        (50, 75)
    );
    // 指针在左上角：窗口左上角不动
    assert_eq!(
        anchored((100, 100), (200, 100), (400, 200), (0.0, 0.0)),
        (100, 100)
    );
    // 指针在右下角：右下角不动
    assert_eq!(
        anchored((100, 100), (200, 100), (400, 200), (200.0, 100.0)),
        (-100, 0)
    );
    // 任意的缩放：指针下那一点的屏幕位置前后相差不到一个像素
    for (old, new, anchor) in [
        ((301u32, 207u32), (331u32, 228u32), (120.5, 77.0)),
        ((1000, 600), (333, 200), (999.0, 1.0)),
        ((40, 40), (4000, 4000), (13.0, 39.0)),
    ] {
        let pos = (-37, 410);
        let moved = anchored(pos, old, new, anchor);
        let before = (f64::from(pos.0) + anchor.0, f64::from(pos.1) + anchor.1);
        let after = (
            f64::from(moved.0) + anchor.0 / f64::from(old.0) * f64::from(new.0),
            f64::from(moved.1) + anchor.1 / f64::from(old.1) * f64::from(new.1),
        );
        assert!((before.0 - after.0).abs() <= 0.5 + 1e-9, "{old:?}→{new:?}");
        assert!((before.1 - after.1).abs() <= 0.5 + 1e-9, "{old:?}→{new:?}");
    }
    // 旧窗口没有大小（不会发生，但不能除以零）
    assert_eq!(
        anchored((10, 10), (0, 0), (100, 100), (0.0, 0.0)),
        (-40, -40)
    );
}

#[test]
fn a_new_window_goes_to_the_middle_of_the_work_area() {
    assert_eq!(centered(AREA, (800, 600)), (560, 220));
    // 第二块屏幕：以它自己的位置为准
    let second = Rect {
        x: 1920.0,
        y: -200.0,
        w: 2560.0,
        h: 1440.0,
    };
    assert_eq!(centered(second, (800, 600)), (2800, 220));
    // 放不下：贴着左上角，不要把窗口的一半放到屏幕外面去
    assert_eq!(centered(AREA, (3000, 2000)), (0, 0));
}

#[test]
fn several_pins_without_a_position_are_staggered_and_then_start_over() {
    let first = (100, 50);
    assert_eq!(cascaded(first, 0), first);
    assert_eq!(cascaded(first, 1), (132, 82));
    assert_eq!(cascaded(first, 7), (324, 274));
    assert_eq!(cascaded(first, 8), first);
    assert_eq!(cascaded((i32::MAX, 0), 1).0, i32::MAX);
}

#[test]
fn a_window_is_moved_back_inside_the_area_only_as_far_as_needed() {
    let size = (400, 300);
    assert_eq!(keep_inside((100, 100), size, AREA), (100, 100));
    assert_eq!(keep_inside((1800, 900), size, AREA), (1520, 740));
    assert_eq!(keep_inside((-50, -60), size, AREA), (0, 0));
    // 比工作区还大：贴着左上角
    assert_eq!(keep_inside((300, 300), (3000, 2000), AREA), (0, 0));
    // 工作区不在原点
    let second = Rect {
        x: 1920.0,
        y: 0.0,
        w: 1280.0,
        h: 720.0,
    };
    assert_eq!(keep_inside((0, 0), size, second), (1920, 0));
}

#[test]
fn opacity_moves_in_steps_and_never_leaves_its_range() {
    assert_eq!(step_opacity(100, 1), 100);
    assert_eq!(step_opacity(100, -1), 95);
    assert_eq!(step_opacity(95, -3), 80);
    assert_eq!(step_opacity(MIN_OPACITY, -1), MIN_OPACITY);
    assert_eq!(step_opacity(50, i32::MIN), MIN_OPACITY);
    assert_eq!(step_opacity(50, i32::MAX), 100);
}

#[test]
fn a_picture_is_pinned_where_and_as_big_as_it_was_shown() {
    // 放得下：原处、原大小
    let placed = place_over((400, 300), 1.0, (500.0, 200.0), AREA);
    assert_eq!(
        placed,
        Placed {
            zoom: 1.0,
            at: (500, 200)
        }
    );
    // 放大着看的小图：大小跟着显示的倍率
    let placed = place_over((100, 100), 3.0, (600.0, 300.0), AREA);
    assert_eq!(
        placed,
        Placed {
            zoom: 3.0,
            at: (600, 300)
        }
    );
    // 越出屏幕的挪回来
    let placed = place_over((400, 300), 1.0, (1800.0, 900.0), AREA);
    assert_eq!(placed.at, (1520, 740));
    let placed = place_over((400, 300), 1.0, (-100.0, -20.0), AREA);
    assert_eq!(placed.at, (0, 0));
}

#[test]
fn a_picture_shown_bigger_than_the_screen_is_shrunk_around_its_centre() {
    // 4000×3000 显示成 100%，左上角在屏幕外：缩到放得下，中心还在原来的中心附近
    let placed = place_over((4000, 3000), 1.0, (-1000.0, -500.0), AREA);
    let expected = 1040.0 * SCREEN_SHARE / 3000.0;
    assert!(close(placed.zoom, expected), "{}", placed.zoom);
    let size = window_size((4000, 3000), placed.zoom);
    assert!(f64::from(size.0) <= AREA.w && f64::from(size.1) <= AREA.h);
    // 水平方向上，原来的中心在 x=1000，缩小后窗口的中心就在那附近（没有被挪到屏幕边上）
    let centre = f64::from(placed.at.0) + f64::from(size.0) / 2.0;
    assert!((centre - 1000.0).abs() < 1.0, "{centre}");
    // 垂直方向居中后放不进工作区的上沿，被挪回来
    assert_eq!(placed.at.1, (AREA.h - f64::from(size.1)) as i32);
    // 整个窗口都在工作区里
    assert!(placed.at.0 >= 0 && placed.at.1 >= 0);
}

#[test]
fn nonsense_in_means_a_sane_placement_out() {
    for zoom in [f64::NAN, f64::INFINITY, -2.0, 0.0] {
        let placed = place_over((400, 300), zoom, (10.0, 10.0), AREA);
        let (lo, hi) = zoom_limits((400, 300));
        assert!((lo..=hi).contains(&placed.zoom), "{zoom}: {}", placed.zoom);
    }
    // 工作区没有大小
    let nothing = Rect {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    };
    let placed = place_over((400, 300), 1.0, (10.0, 10.0), nothing);
    assert_eq!(placed.zoom, zoom_limits((400, 300)).0);
}
