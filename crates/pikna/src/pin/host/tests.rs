use winit::dpi::Size;

use super::*;
use crate::i18n::{with_lang, Lang};

#[test]
fn the_outline_is_one_pixel_wide_and_touches_only_the_edge() {
    let (w, h) = (6, 5);
    let mut px = vec![0u32; w * h];
    outline(&mut px, w, h, 7);
    for y in 0..h {
        for x in 0..w {
            let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1;
            assert_eq!(px[y * w + x], if edge { 7 } else { 0 }, "({x}, {y})");
        }
    }
}

#[test]
fn a_picture_too_small_to_have_an_inside_gets_no_outline() {
    for (w, h) in [(2, 9), (9, 2), (1, 1), (0, 0)] {
        let mut px = vec![0u32; w * h];
        outline(&mut px, w, h, 7);
        assert!(px.iter().all(|&p| p == 0), "{w}×{h}");
    }
    // 缓冲区比宽高给的短（不该发生）：什么也不画，更不越界
    let mut short = vec![0u32; 5];
    outline(&mut short, 6, 5, 7);
    assert!(short.iter().all(|&p| p == 0));
}

#[test]
fn the_distance_between_two_points_is_the_straight_line() {
    assert_eq!(dist((0.0, 0.0), (3.0, 4.0)), 5.0);
    assert_eq!(dist((1.0, 1.0), (1.0, 1.0)), 0.0);
}

#[test]
fn a_pin_window_is_borderless_fixed_in_size_and_never_takes_the_focus() {
    let attrs = attributes("截图.png", (320, 200), (40, 50), true, None);
    assert_eq!(attrs.title, "截图.png");
    assert!(!attrs.decorations);
    assert!(!attrs.resizable);
    // Windows 上一创建就显示（见 `SHOW_AT_CREATION`），其他系统先藏着等第一帧
    assert_eq!(attrs.visible, SHOW_AT_CREATION);
    assert!(!attrs.active);
    assert_eq!(attrs.window_level, WindowLevel::AlwaysOnTop);
    assert!(matches!(
        attrs.inner_size,
        Some(Size::Physical(size)) if size == PhysicalSize::new(320, 200)
    ));
    assert!(attrs.position.is_some());
}

#[test]
fn a_pin_that_may_not_stay_on_top_is_a_normal_window_and_a_nameless_one_gets_a_title() {
    let attrs = attributes("", (10, 10), (0, 0), false, None);
    assert_eq!(attrs.window_level, WindowLevel::Normal);
    assert_eq!(attrs.title, "pikna 贴图");
    // 有名字的照用，不随界面语言变；没名字的才按界面语言取个名字
    with_lang(Lang::En, || {
        assert_eq!(
            attributes("", (10, 10), (0, 0), false, None).title,
            "pikna pin"
        );
        assert_eq!(
            attributes("截图.png", (10, 10), (0, 0), false, None).title,
            "截图.png"
        );
    });
}

#[test]
fn only_the_hidden_helper_argument_makes_this_process_a_pin_host() {
    let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
    assert!(serve(&args(&[])).is_none());
    assert!(serve(&args(&["photo.png"])).is_none());
    assert!(serve(&args(&["pin", "photo.png"])).is_none());
    assert!(serve(&args(&["convert", HOST])).is_none());
}
