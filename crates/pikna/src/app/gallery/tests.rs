use std::sync::Arc;

use pikna_raster::Bitmap;

use super::*;
use crate::thumbs::Slot;
use crate::ui::strip::Face;

const WA: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1920.0,
    h: 1040.0,
};

fn view() -> View {
    View {
        zoom: 1.0,
        ox: 0.0,
        oy: 0.0,
    }
}

fn named(key: NamedKey) -> Key {
    Key::Named(key)
}

#[test]
fn the_gallery_wants_eighty_percent_of_the_work_area() {
    assert_eq!(target_size(WA), (1536, 832));
    assert_eq!(
        target_size(Rect {
            x: 1920.0,
            y: 0.0,
            w: 1280.0,
            h: 1024.0
        }),
        (1024, 819)
    );
    // 工作区问不出来（0 或负数）也不出错
    assert_eq!(target_size(Rect::of((0.0, 0.0))), (0, 0));
    let odd = Rect {
        x: 0.0,
        y: 0.0,
        w: -5.0,
        h: f64::NAN,
    };
    assert_eq!(target_size(odd), (0, 0));
}

#[test]
fn a_small_window_grows_around_its_center_to_the_wanted_size() {
    let now = ((800, 600), (560, 220));
    let ((w, h), (x, y)) = grown_for(now, WA);
    assert_eq!((w, h), (1536, 832));
    // 窗口围着自己的中心长大：中心差不超过 1 像素的取整
    let before = (560 + 800 / 2, 220 + 600 / 2);
    let after = (x + w as i32 / 2, y + h as i32 / 2);
    assert!((before.0 - after.0).abs() <= 1 && (before.1 - after.1).abs() <= 1);
    // 整个窗口没伸出工作区
    assert!(x >= 0 && y >= 0);
    assert!(x + w as i32 <= 1920 && y + h as i32 <= 1040);
}

#[test]
fn a_window_already_big_enough_is_left_alone() {
    let now = ((1700, 900), (100, 50));
    assert_eq!(grown_for(now, WA), now);
    // 只有一个方向不够：只撑那个方向，另一个不缩小
    let ((w, h), _) = grown_for(((1800, 400), (60, 100)), WA);
    assert_eq!((w, h), (1800, 832));
}

#[test]
fn a_window_in_a_corner_is_pulled_back_inside_the_work_area() {
    let ((w, h), (x, y)) = grown_for(((300, 200), (1700, 900)), WA);
    assert_eq!((w, h), (1536, 832));
    assert_eq!((x, y), (1920 - 1536, 1040 - 832));
}

#[test]
fn closing_puts_the_window_back_only_if_it_is_where_the_gallery_left_it() {
    let now = ((800, 600), (560, 220));
    let to = grown_for(now, WA);
    let grown = Grown { from: now, to };
    assert_eq!(
        room::undo(grown, to.0, Some(to.1)),
        Some(room::Undo {
            size: now.0,
            at: Some(now.1)
        })
    );
    // 用户在画廊里改过窗口大小：不去缩
    assert_eq!(room::undo(grown, (1000, 700), Some(to.1)), None);
}

#[test]
fn the_wheel_scrolls_half_a_row_per_notch_and_up_goes_back() {
    // 一行 134 像素：一格 67
    assert_eq!(wheel_px(-1.0, 134), 67);
    assert_eq!(wheel_px(-3.0, 134), 201);
    assert_eq!(wheel_px(1.0, 134), -67);
    // 触摸板的小幅滚动也跟着走，不丢
    assert_eq!(wheel_px(-0.25, 134), 17);
    assert_eq!(wheel_px(0.0, 134), 0);
    // 行距异常（0、负数）也不出错
    assert_eq!(wheel_px(-2.0, 0), 1);
    assert_eq!(wheel_px(-2.0, -9), 1);
    // 离谱的滚动量不溢出
    assert!(wheel_px(f64::MAX, 134) < 0);
    assert_eq!(wheel_px(f64::NAN, 134), 0);
}

#[test]
fn arrow_page_home_and_end_keys_move_the_cursor_and_the_others_do_not() {
    assert_eq!(move_of(&named(NamedKey::ArrowLeft)), Some(Move::Left));
    assert_eq!(move_of(&named(NamedKey::ArrowRight)), Some(Move::Right));
    assert_eq!(move_of(&named(NamedKey::ArrowUp)), Some(Move::Up));
    assert_eq!(move_of(&named(NamedKey::ArrowDown)), Some(Move::Down));
    assert_eq!(move_of(&named(NamedKey::PageUp)), Some(Move::PageUp));
    assert_eq!(move_of(&named(NamedKey::PageDown)), Some(Move::PageDown));
    assert_eq!(move_of(&named(NamedKey::Home)), Some(Move::Home));
    assert_eq!(move_of(&named(NamedKey::End)), Some(Move::End));
    // 回车是打开，不是挪；别的键（空格、字母、Esc）更不是
    assert_eq!(move_of(&named(NamedKey::Enter)), None);
    assert_eq!(move_of(&named(NamedKey::Space)), None);
    assert_eq!(move_of(&named(NamedKey::Escape)), None);
    assert_eq!(move_of(&Key::Character("g".into())), None);
}

#[test]
fn the_cursor_follows_its_file_when_the_list_changes() {
    // 文件还在：不管挪到了哪儿都跟着它
    assert_eq!(resynced(Some(7), 2, 10), 7);
    assert_eq!(resynced(Some(0), 9, 10), 0);
    // 文件没了：落在原来的位置上（顶替它的那一张）
    assert_eq!(resynced(None, 4, 10), 4);
    // 没了的是末尾几张：不越过新的末尾
    assert_eq!(resynced(None, 9, 6), 5);
    // 只剩一张
    assert_eq!(resynced(None, 3, 1), 0);
}

#[test]
fn the_footer_names_the_file_and_counts_from_one() {
    let bar = footer("风景.jpg".into(), 0, 340);
    assert_eq!(bar.left, "风景.jpg");
    assert!(bar.right.starts_with("1 / 340"), "{}", bar.right);
    assert!(bar.right.contains("Enter") && bar.right.contains("Esc"));
    let last = footer(String::new(), 339, 340);
    assert!(last.right.starts_with("340 / 340"), "{}", last.right);
}

#[test]
fn dragging_in_the_gallery_only_moves_the_window() {
    assert_eq!(drag_role(false), DragRole::MoveWindow);
    // 全屏时窗口动不了，也没有画面可滚：什么也不做
    assert_eq!(drag_role(true), DragRole::Nothing);
}

#[test]
fn the_default_options_are_the_ones_in_the_config() {
    let prefs = Prefs::default();
    assert_eq!(prefs.size, DEFAULT_GALLERY_SIZE);
    assert_eq!(prefs.names, DEFAULT_GALLERY_NAMES);
    // 默认的缩略图大小在设置允许的范围里，而且比缩略图条的大（墙是用来挑图的）
    assert!(crate::config::GALLERY_SIZE.contains(&i64::from(prefs.size)));
    assert!(prefs.size > crate::config::DEFAULT_STRIP_SIZE);
}

#[test]
fn a_new_gallery_starts_centered_on_the_current_picture_with_nothing_pressed() {
    let src = Source::file("a.png");
    let gallery = Gallery::new(3, Some(src.clone()), None, view());
    assert_eq!(gallery.sel, 3);
    assert_eq!(gallery.sel_src, Some(src));
    assert_eq!(gallery.top, 0);
    assert_eq!(gallery.follow, Follow::Center);
    assert!(gallery.hover.is_none() && gallery.held.is_none() && gallery.grown.is_none());
}

#[test]
fn selecting_follows_the_cursor_and_scrolling_lets_go_of_it() {
    let mut gallery = Gallery::new(0, None, None, view());
    gallery.follow = Follow::Stay;
    gallery.select(5, Some(Source::file("b.png")));
    assert_eq!(gallery.sel, 5);
    assert_eq!(gallery.sel_src, Some(Source::file("b.png")));
    assert_eq!(gallery.follow, Follow::Reveal);
    // 滚轮滚了：停在滚到的地方，选中的那一格不把它拉回去
    gallery.scroll_to(420);
    assert_eq!(gallery.top, 420);
    assert_eq!(gallery.follow, Follow::Stay);
    assert_eq!(gallery.sel, 5);
}

#[test]
fn a_cell_shows_the_thumbnail_the_failure_or_nothing_yet() {
    let ready = Arc::new(Bitmap::from_argb(1, 1, vec![0xFF00_0000], true));
    assert!(matches!(face_of(Some(&Slot::Ready(ready))), Face::Ready(_)));
    assert!(matches!(
        face_of(Some(&Slot::Failed("坏了".into()))),
        Face::Failed
    ));
    assert!(matches!(face_of(None), Face::Pending));
}
