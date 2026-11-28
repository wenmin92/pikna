use pikna_raster::Bitmap;

use super::*;

fn pin_of(w: usize, h: usize) -> Pin {
    Pin::new(
        Bitmap::from_argb(w, h, vec![0xFF33_6699; w * h], true),
        "图",
    )
}

#[test]
fn a_region_inside_the_picture_is_kept_and_anything_else_means_the_whole_picture() {
    assert_eq!(
        region_in(Some((10, 20, 30, 40)), (100, 100)),
        (10, 20, 30, 40)
    );
    assert_eq!(
        region_in(Some((70, 60, 30, 40)), (100, 100)),
        (70, 60, 30, 40),
        "刚好贴着右下边"
    );
    for bad in [
        (0, 0, 0, 5),
        (0, 0, 5, 0),
        (71, 0, 30, 5),
        (0, 61, 5, 40),
        (usize::MAX, 0, 2, 2),
        (0, 0, usize::MAX, 1),
    ] {
        assert_eq!(
            region_in(Some(bad), (100, 100)),
            (0, 0, 100, 100),
            "{bad:?}"
        );
    }
    assert_eq!(region_in(None, (100, 50)), (0, 0, 100, 50));
}

#[test]
fn the_screen_position_of_a_region_follows_the_window_the_view_and_the_zoom() {
    let view = View {
        zoom: 2.0,
        ox: 15.0,
        oy: -5.0,
    };
    // 整张图：窗口客户区的左上角 + 图在窗口里的偏移
    assert_eq!(
        screen_origin((100, 200), &view, (0, 0, 10, 10)),
        (115.0, 195.0)
    );
    // 图里偏 (10, 20) 的一块：图上的像素按显示的倍率放大
    assert_eq!(
        screen_origin((100, 200), &view, (10, 20, 5, 5)),
        (135.0, 235.0)
    );
    // 副屏在主屏左边时，窗口的坐标是负的
    let actual = View {
        zoom: 1.0,
        ox: 0.0,
        oy: 0.0,
    };
    assert_eq!(
        screen_origin((-1920, 0), &actual, (3, 4, 1, 1)),
        (-1917.0, 4.0)
    );
}

#[test]
fn the_message_counts_the_pins_and_names_the_first_problem() {
    let one = Loaded {
        pins: vec![pin_of(800, 600)],
        problems: Vec::new(),
    };
    assert_eq!(summary(&one), "已贴图（800×600）");

    let two = Loaded {
        pins: vec![pin_of(1, 1), pin_of(2, 2)],
        problems: Vec::new(),
    };
    assert_eq!(summary(&two), "已贴出 2 张");

    let partly = Loaded {
        pins: vec![pin_of(1, 1), pin_of(2, 2)],
        problems: vec!["a.png：坏了".to_string(), "b.png：也坏了".to_string()],
    };
    assert_eq!(summary(&partly), "已贴出 2 张；2 个没能贴：a.png：坏了");
}

#[test]
fn nothing_to_pin_is_an_error_naming_the_first_reason() {
    assert_eq!(
        launch(Loaded::default(), pin::Options::default()).unwrap_err(),
        "没有可贴的图"
    );
    let failed = Loaded {
        pins: Vec::new(),
        problems: vec!["a：坏了".to_string(), "b：也坏了".to_string()],
    };
    assert_eq!(
        launch(failed, pin::Options::default()).unwrap_err(),
        "a：坏了"
    );
}
