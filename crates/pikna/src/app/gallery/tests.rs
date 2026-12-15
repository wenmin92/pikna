use std::sync::Arc;
use std::time::{Duration, SystemTime};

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
    let bar = footer("风景.jpg".into(), "4000×3000".into(), 0, 340, 1);
    assert_eq!(bar.left, "风景.jpg");
    assert_eq!(bar.detail, "4000×3000");
    assert!(bar.right.starts_with("1 / 340"), "{}", bar.right);
    assert!(bar.right.contains("Enter") && bar.right.contains("Esc"));
    let last = footer(String::new(), String::new(), 339, 340, 1);
    assert!(last.right.starts_with("340 / 340"), "{}", last.right);
}

fn about(w: usize, h: usize, stamp: Option<(SystemTime, u64)>) -> Option<About> {
    Some(About {
        from: (w, h),
        stamp,
        badge: None,
    })
}

#[test]
fn the_details_are_the_pixel_size_the_bytes_and_the_minute_it_was_saved() {
    let saved = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let src = Source::file("trip/a.jpg");
    let detail = detail_of(&src, about(4000, 3000, Some((saved, 2_411_724))));
    let minute = local_civil(saved).expect("本机能给出本地时间").to_minute();
    assert_eq!(detail, format!("4000×3000 · 2.3 MB · {minute}"));
    // 三段用 “ · ” 隔开，和信息条里一样
    assert_eq!(detail.matches(" · ").count(), 2);
}

#[test]
fn nothing_is_written_until_the_thumbnail_has_told_the_pixel_size() {
    let src = Source::file("trip/a.jpg");
    assert_eq!(detail_of(&src, None), "");
}

#[test]
fn a_picture_inside_an_archive_gets_its_pixel_size_only_because_the_stamp_is_the_archives() {
    let saved = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let entry = Source::Entry {
        archive: "trip.zip".into(),
        name: "day1/a.jpg".into(),
    };
    assert_eq!(
        detail_of(&entry, about(640, 427, Some((saved, 9_999_999)))),
        "640×427"
    );
}

#[test]
fn a_file_whose_stamp_could_not_be_read_still_gets_its_pixel_size() {
    let src = Source::file("trip/a.jpg");
    assert_eq!(detail_of(&src, about(1, 2, None)), "1×2");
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
    let gallery = Gallery::new(3, Some(src.clone()), Some(src.clone()), None, view());
    assert_eq!(gallery.sel, 3);
    assert_eq!(gallery.sel_src, Some(src.clone()));
    // 记着打开时窗口里摆的是哪一张：游标挪走之后也还是它
    assert_eq!(gallery.opened_on, Some(src));
    assert_eq!(gallery.top, 0);
    assert_eq!(gallery.follow, Follow::Center);
    assert!(gallery.hover.is_none() && gallery.held.is_none() && gallery.grown.is_none());
}

#[test]
fn selecting_follows_the_cursor_and_scrolling_lets_go_of_it() {
    let mut gallery = Gallery::new(0, None, Some(Source::file("a.png")), None, view());
    gallery.follow = Follow::Stay;
    gallery.move_cursor(5, Some(Source::file("b.png")));
    assert_eq!(gallery.sel, 5);
    assert_eq!(gallery.sel_src, Some(Source::file("b.png")));
    assert_eq!(gallery.opened_on, Some(Source::file("a.png")));
    assert_eq!(gallery.follow, Follow::Reveal);
    // 滚轮滚了：停在滚到的地方，选中的那一格不把它拉回去
    gallery.scroll_to(420);
    assert_eq!(gallery.top, 420);
    assert_eq!(gallery.follow, Follow::Stay);
    assert_eq!(gallery.sel, 5);
}

#[test]
fn a_notch_changes_the_thumbnails_by_sixteen_pixels_and_stays_inside_the_range() {
    // 一格 16 像素；往上滚（正）放大，往下滚（负）缩小
    assert_eq!(resized(160, 0.0, 1.0), (176, 0.0));
    assert_eq!(resized(160, 0.0, -1.0), (144, 0.0));
    assert_eq!(resized(160, 0.0, 3.0), (208, 0.0));
    assert_eq!(resized(160, 0.0, 0.0), (160, 0.0));
    // 夹在设置允许的范围里，顶到头不攒零头
    let (min, max) = (
        *crate::config::GALLERY_SIZE.start() as u32,
        *crate::config::GALLERY_SIZE.end() as u32,
    );
    assert_eq!(resized(max - 8, 0.0, 1.0), (max, 0.0));
    assert_eq!(resized(max, 0.5, 4.0), (max, 0.0));
    assert_eq!(resized(min + 8, 0.0, -1.0), (min, 0.0));
    assert_eq!(resized(min, -0.5, -4.0), (min, 0.0));
    // 再大的（有限的）滚动量也不溢出，顶到头为止
    assert_eq!(resized(160, 0.0, f64::from(f32::MAX)), (max, 0.0));
    assert_eq!(resized(160, 0.0, f64::from(f32::MIN)), (min, 0.0));
    // 乘上一格的像素数就溢出成无穷的、非数：当没滚，也不留下非数的零头把以后的都带坏
    assert_eq!(resized(160, 0.0, f64::MAX), (160, 0.0));
    assert_eq!(resized(160, 0.0, f64::NAN), (160, 0.0));
    assert_eq!(resized(160, f64::NAN, 1.0), (160, 0.0));
    assert_eq!(resized(160, 0.0, f64::INFINITY), (160, 0.0));
}

#[test]
fn a_touchpad_nudge_adds_up_until_it_is_a_whole_pixel() {
    // 每次只滚 0.03 格 = 0.48 像素：前两次攒着，第三次凑够一像素才变
    let (size, carry) = resized(160, 0.0, 0.03);
    assert_eq!(size, 160);
    assert!((carry - 0.48).abs() < 1e-9, "{carry}");
    let (size, carry) = resized(size, carry, 0.03);
    assert_eq!(size, 160);
    assert!((carry - 0.96).abs() < 1e-9, "{carry}");
    let (size, carry) = resized(size, carry, 0.03);
    assert_eq!(size, 161);
    assert!((carry - 0.44).abs() < 1e-9, "{carry}");
    // 往回滚同理，零头带着符号
    let (size, carry) = resized(160, 0.0, -0.03);
    assert_eq!(size, 160);
    assert!((carry + 0.48).abs() < 1e-9, "{carry}");
    let (size, carry) = resized(size, carry, -0.06);
    assert_eq!(size, 159);
    assert!((carry + 0.44).abs() < 1e-9, "{carry}");
}

#[test]
fn only_a_wheel_with_a_modifier_that_is_bound_to_zoom_resizes_the_thumbnails() {
    let ctrl = Mods {
        ctrl: true,
        ..Mods::NONE
    };
    // 默认：Ctrl+滚轮往上是放大、往下是缩小（滚的格数取绝对值，正负由绑的命令定）
    assert_eq!(zoom_of_wheel(ctrl, Some(Action::ZoomIn), 2.0), Some(2.0));
    assert_eq!(zoom_of_wheel(ctrl, Some(Action::ZoomOut), -3.0), Some(-3.0));
    // 改绑成反的（往上滚是缩小）：跟着绑的命令走
    assert_eq!(zoom_of_wheel(ctrl, Some(Action::ZoomOut), 1.5), Some(-1.5));
    assert_eq!(zoom_of_wheel(ctrl, Some(Action::ZoomIn), -1.5), Some(1.5));
    // 不带修饰键的滚轮是滚墙，哪怕默认它也绑着“放大”
    assert_eq!(zoom_of_wheel(Mods::NONE, Some(Action::ZoomIn), 1.0), None);
    assert_eq!(zoom_of_wheel(Mods::NONE, Some(Action::ZoomOut), -1.0), None);
    // 带着修饰键但没绑给缩放（没绑，或绑了别的）：也是滚墙
    assert_eq!(zoom_of_wheel(ctrl, None, 1.0), None);
    assert_eq!(zoom_of_wheel(ctrl, Some(Action::Next), 1.0), None);
    let shift = Mods {
        shift: true,
        ..Mods::NONE
    };
    assert_eq!(zoom_of_wheel(shift, Some(Action::Prev), -1.0), None);
}

#[test]
fn the_configured_size_only_wins_when_the_config_changed() {
    // 配置里的值没动：沿用画廊里临时调的
    assert_eq!(adopted_size(160, 160, 208), 208);
    assert_eq!(adopted_size(200, 200, 96), 96);
    // 配置里改了：用新的，把临时调的盖掉
    assert_eq!(adopted_size(200, 160, 208), 200);
    assert_eq!(adopted_size(64, 160, 64), 64);
    // 临时调的和配置一样：怎么算都是它
    assert_eq!(adopted_size(160, 160, 160), 160);
}

#[test]
fn hitting_either_end_says_so_and_only_in_the_direction_that_is_stuck() {
    let (min, max) = (
        *crate::config::GALLERY_SIZE.start() as u32,
        *crate::config::GALLERY_SIZE.end() as u32,
    );
    let big = at_limit(max, 1.0).unwrap();
    assert!(
        big.contains("最大") && big.contains(&max.to_string()),
        "{big}"
    );
    let small = at_limit(min, -1.0).unwrap();
    assert!(
        small.contains("最小") && small.contains(&min.to_string()),
        "{small}"
    );
    // 在最大处往小调、在最小处往大调：没卡住
    assert_eq!(at_limit(max, -1.0), None);
    assert_eq!(at_limit(min, 1.0), None);
    // 中间的、或者没滚动：不说
    assert_eq!(at_limit(160, 1.0), None);
    assert_eq!(at_limit(160, -1.0), None);
    assert_eq!(at_limit(max, 0.0), None);
}

#[test]
fn the_cell_that_stays_put_is_the_one_under_the_pointer_then_the_selected_then_the_top() {
    // 指针压在格子上：就是它（哪怕选中的在别处）
    assert_eq!(anchor_for(Some(14), 3, &(0..30)), Some(14));
    // 指针不在格子上：选中的那一张（看得见才算）
    assert_eq!(anchor_for(None, 7, &(0..30)), Some(7));
    // 选中的在屏幕外：最上面看得见的那一张
    assert_eq!(anchor_for(None, 90, &(12..30)), Some(12));
    assert_eq!(anchor_for(None, 3, &(12..30)), Some(12));
    // 看得见的范围是半开的：末端那一个不算
    assert_eq!(anchor_for(None, 30, &(12..30)), Some(12));
    // 一张也看不见：没有哪一张可留
    assert_eq!(anchor_for(None, 0, &(0..0)), None);
}

#[test]
fn a_stand_in_is_the_old_size_scaled_to_the_new_one() {
    let thumb = |w: usize, h: usize| {
        Slot::Ready(Arc::new(Bitmap::from_argb(
            w,
            h,
            vec![0xFF33_6699; w * h],
            true,
        )))
    };
    let size_of = |face: Face| match face {
        Face::Ready(bmp) => Some((bmp.w, bmp.h)),
        Face::Pending | Face::Failed => None,
    };
    // 96 的缩略图（96×64）顶 160 的：最长边放到 160，比例不变
    assert_eq!(
        size_of(stand_in(Some((96, &thumb(96, 64))), 160)),
        Some((160, 107))
    );
    // 反过来 160 的顶 96 的：缩小
    assert_eq!(
        size_of(stand_in(Some((160, &thumb(160, 120))), 96)),
        Some((96, 72))
    );
    // 竖的也一样：最长边是高
    assert_eq!(
        size_of(stand_in(Some((96, &thumb(48, 96))), 192)),
        Some((96, 192))
    );
    // 大小正好一样：原样给，不再缩放（同一块内存）
    let same = Slot::Ready(Arc::new(Bitmap::from_argb(
        96,
        64,
        vec![0xFF00_0000; 96 * 64],
        true,
    )));
    let Slot::Ready(original) = &same else {
        unreachable!()
    };
    match stand_in(Some((96, &same)), 96) {
        Face::Ready(shown) => assert!(Arc::ptr_eq(&shown, original)),
        other => panic!("该原样给：{:?}", size_of(other)),
    }
}

#[test]
fn a_picture_smaller_than_its_thumbnail_size_is_never_stood_in_bigger_than_itself() {
    let icon = Slot::Ready(Arc::new(Bitmap::from_argb(
        40,
        30,
        vec![0xFF33_6699; 40 * 30],
        true,
    )));
    let size_of = |face: Face| match face {
        Face::Ready(bmp) => Some((bmp.w, bmp.h)),
        Face::Pending | Face::Failed => None,
    };
    // 它按 96 做的时候就没缩（40 < 96）：到 160 还是 40，真的做出来也是这样
    assert_eq!(size_of(stand_in(Some((96, &icon)), 160)), Some((40, 30)));
    // 缩到比它自己还小的大小就缩（做出来也会缩）
    assert_eq!(size_of(stand_in(Some((96, &icon)), 20)), Some((20, 15)));
}

#[test]
fn nothing_to_stand_in_with_is_still_pending() {
    assert!(matches!(stand_in(None, 160), Face::Pending));
    // 别的大小也没做成：没得顶
    let failed = Slot::Failed("坏了".into());
    assert!(matches!(stand_in(Some((96, &failed)), 160), Face::Pending));
    // 空图（宽或高为 0）：没得顶，也不除零
    let empty = Slot::Ready(Arc::new(Bitmap::from_argb(0, 0, Vec::new(), true)));
    assert!(matches!(stand_in(Some((96, &empty)), 160), Face::Pending));
    // 要的边长是 0 之类离谱的值：不出错
    let thumb = Slot::Ready(Arc::new(Bitmap::from_argb(
        8,
        8,
        vec![0xFF00_0000; 64],
        true,
    )));
    assert!(matches!(stand_in(Some((96, &thumb)), 0), Face::Ready(_)));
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

// ---- 多选的选区语义（#27 第二片）----

/// 一份假文件列表：`f0`…`f{n-1}`。
fn fake_sources(n: usize) -> Vec<Source> {
    (0..n).map(|i| Source::file(format!("f{i}.png"))).collect()
}

/// 游标在 3、十张图的画廊（选中集合与锚点都按开规矩初始化）。
fn gallery_ten() -> Gallery {
    Gallery::new(3, Some(Source::file("f3.png")), None, None, view())
}

/// 选中的下标，按从小到大排好。
fn marked(g: &Gallery) -> Vec<usize> {
    g.marks.iter().copied().collect()
}

#[test]
fn opening_marks_only_the_cursor_cell() {
    let g = gallery_ten();
    assert_eq!(marked(&g), vec![3]);
    assert_eq!(g.anchor, 3);
}

#[test]
fn a_plain_click_collapses_the_selection_to_that_cell() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(6, &sources);
    assert_eq!(marked(&g), vec![3, 4, 5, 6]);
    g.collapse_to(5, &sources);
    assert_eq!(marked(&g), vec![5]);
    assert_eq!(g.sel, 5);
    assert_eq!(g.anchor, 5, "塌缩后锚点跟着游标");
}

#[test]
fn ctrl_click_toggles_one_cell_and_moves_the_anchor() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.toggle(5, &sources);
    assert_eq!(marked(&g), vec![3, 5]);
    assert_eq!(g.anchor, 5);
    // 再点一次取消它；游标（与锚点）在没选中的格上是允许的
    g.toggle(5, &sources);
    assert_eq!(marked(&g), vec![3]);
    assert_eq!(g.sel, 5);
    // 只剩一格时再点它：选区可以全空
    g.toggle(3, &sources);
    assert_eq!(marked(&g), Vec::<usize>::new());
}

#[test]
fn shift_click_replaces_the_selection_with_the_range_from_the_anchor() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(6, &sources);
    assert_eq!(marked(&g), vec![3, 4, 5, 6]);
    assert_eq!(g.sel, 6);
    assert_eq!(g.anchor, 3, "扩选不动锚点");
    // 反方向也一样：区间与方向无关；游标先单独挪走（Ctrl+移动），再扩还从原锚点算
    g.move_cursor(0, sources.first().cloned());
    assert_eq!(marked(&g), vec![3, 4, 5, 6], "只挪游标不动选区");
    g.extend_to(1, &sources);
    assert_eq!(
        marked(&g),
        vec![1, 2, 3],
        "游标挪走不动锚点的话，扩选从旧锚点算"
    );
}

#[test]
fn ctrl_shift_click_adds_the_range_to_the_selection() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.toggle(7, &sources);
    g.union_extend_to(5, &sources);
    assert_eq!(
        marked(&g),
        vec![3, 5, 6, 7],
        "锚点是 7，并入 5..7，已有的 3 留着"
    );
}

#[test]
fn select_all_marks_everything() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.select_all(&sources);
    assert_eq!(marked(&g), (0..10).collect::<Vec<_>>());
    assert_eq!(g.sel, 3, "全选不动游标");
}

#[test]
fn resync_follows_the_files_and_drops_the_gone() {
    let mut sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(5, &sources); // 选中 3,4,5，锚点 3，游标 5
                              // f4 没了，剩下的重排
    sources.remove(4);
    g.resync(&sources);
    assert_eq!(marked(&g), vec![3, 4], "f4 从选区里去掉，f5 跟着文件到 4");
    assert_eq!(g.sel, 4, "游标跟着 f5");
    assert_eq!(g.anchor, 3, "锚点跟着 f3");
    assert_eq!(g.anchor_src, Some(Source::file("f3.png")));
}

#[test]
fn resync_without_the_anchor_file_falls_back_to_the_cursor() {
    let mut sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(5, &sources);
    sources.remove(3); // 锚点的 f3 没了；游标的 f5 到了 4
    g.resync(&sources);
    assert_eq!(marked(&g), vec![3, 4], "f4、f5 跟着文件到 3、4");
    assert_eq!(g.sel, 4);
    assert_eq!(g.anchor, 4, "锚点的文件没了，退到游标");
    assert_eq!(g.anchor_src, Some(Source::file("f5.png")));
}

#[test]
fn resync_with_everything_gone_leaves_an_empty_selection() {
    let mut sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(5, &sources);
    sources.retain(|s| !matches!(s, Source::File(p) if p.display().to_string().starts_with("f")));
    // 全没了的情况下列表本身不会空（画廊会收起），这里只测选区本身不崩
    sources.push(Source::file("other.png"));
    g.resync(&sources);
    assert_eq!(marked(&g), Vec::<usize>::new());
}

#[test]
fn rename_keeps_the_file_in_the_selection_and_the_anchor() {
    let mut sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(5, &sources); // 选中 3,4,5，锚点 f3，游标 f5
                              // f4 改名成 z4：选区里的它、锚点与游标都不能丢
    let renamed = |src: &Source| {
        if *src == Source::file("f4.png") {
            Some(Source::file("z4.png"))
        } else {
            None
        }
    };
    g.rename_followed(renamed);
    // 磁盘重扫：f4 的位置换成了 z4（按名字排序挪到了最后）
    sources.remove(4);
    sources.push(Source::file("z4.png"));
    g.resync(&sources);
    assert_eq!(marked(&g), vec![3, 4, 9], "z4 还在选区里，跟着到最后");
    assert_eq!(g.sel, 4, "游标跟着 f5");
    assert_eq!(g.anchor_src, Some(Source::file("f3.png")), "锚点没动");
}

#[test]
fn rename_of_the_anchor_and_cursor_follows_them() {
    let mut sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(5, &sources); // 锚点 f3，游标 f5
                              // 锚点的 f3 与游标的 f5 一起改了名（批量改名）：两个都得跟着
    let renamed = |src: &Source| match src {
        s if *s == Source::file("f3.png") => Some(Source::file("z3.png")),
        s if *s == Source::file("f5.png") => Some(Source::file("z5.png")),
        _ => None,
    };
    g.rename_followed(renamed);
    sources.remove(5);
    sources.remove(3);
    sources.push(Source::file("z3.png"));
    sources.push(Source::file("z5.png"));
    g.resync(&sources);
    assert_eq!(
        marked(&g),
        vec![3, 8, 9],
        "z3、z5 都还在选区里（f4 挪到了 3）"
    );
    assert_eq!(g.sel_src, Some(Source::file("z5.png")), "游标记着新名字");
    assert_eq!(g.anchor_src, Some(Source::file("z3.png")), "锚点记着新名字");
}

// ---- 框选（#27 第二片提交 2）----

#[test]
fn a_replace_band_marks_exactly_what_it_hits() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.band_begin(false, &sources);
    g.band_apply(vec![1, 2, 3], &sources);
    assert_eq!(marked(&g), vec![1, 2, 3], "替换：框到什么就是什么");
    // 框缩回去，多出来的又掉出去
    g.band_apply(vec![2], &sources);
    assert_eq!(marked(&g), vec![2]);
    // 框空了：选区就是空的
    g.band_apply(vec![], &sources);
    assert_eq!(marked(&g), Vec::<usize>::new());
}

#[test]
fn a_union_band_keeps_what_was_marked_at_the_start() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(4, &sources); // 起手前选着 3,4
    g.band_begin(true, &sources);
    g.band_apply(vec![7, 8], &sources);
    assert_eq!(marked(&g), vec![3, 4, 7, 8], "并入：起手时的 3,4 留着");
    // 框缩回去：并入的掉出去，起手时的底子不动
    g.band_apply(vec![], &sources);
    assert_eq!(marked(&g), vec![3, 4]);
}

#[test]
fn a_cancelled_band_restores_the_starting_selection() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(4, &sources); // 起手前选着 3,4
    g.band_begin(false, &sources);
    g.band_apply(vec![7, 8, 9], &sources);
    assert_eq!(marked(&g), vec![7, 8, 9]);
    g.band_cancel(&sources);
    assert_eq!(marked(&g), vec![3, 4], "取消回到起手那一刻的选区");
}

#[test]
fn ending_a_band_lands_the_cursor_on_the_first_marked_cell() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.band_begin(false, &sources);
    g.band_apply(vec![5, 6, 7], &sources);
    g.band_end(&sources);
    assert_eq!(g.sel, 5, "游标落在选区里最靠前的一格");
    assert_eq!(g.anchor, 5, "锚点跟着游标");
    assert!(g.band.is_none(), "框结束了");
}

#[test]
fn ending_a_band_does_not_drag_the_wall_back_to_the_cursor() {
    // 自动滚动滚到深处之后松手：游标落在最靠前的一格（在墙的高处），但墙不该跟着跳回去——
    // 框选是鼠标的手势，跟滚轮一样不拖着视野走；下次按方向键再露出来不迟
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.band_begin(false, &sources);
    g.band_apply(vec![5, 6, 7], &sources);
    g.follow = Follow::Stay; // 自动滚动滚到深处（滚轮、自动滚动都一样是 Stay）
    g.band_end(&sources);
    assert_eq!(g.sel, 5);
    assert!(
        matches!(g.follow, Follow::Stay),
        "落位之后墙不该被拉回游标处"
    );
}

#[test]
fn ending_an_empty_band_leaves_the_cursor_where_it_is() {
    let sources = fake_sources(10);
    let mut g = gallery_ten();
    g.band_begin(false, &sources);
    g.band_apply(vec![], &sources);
    g.band_end(&sources);
    assert_eq!(g.sel, 3, "什么也没框到：游标不动");
}

#[test]
fn a_union_band_survives_a_rescan() {
    let mut sources = fake_sources(10);
    let mut g = gallery_ten();
    g.extend_to(4, &sources); // 起手前选着 3,4（f3、f4）
    g.band_begin(true, &sources);
    // 框的过程中磁盘上少了 f0：剩下的重排，f3、f4 挪到 2、3
    sources.remove(0);
    g.resync(&sources);
    g.band_apply(vec![7], &sources);
    assert_eq!(marked(&g), vec![2, 3, 7], "底子凭文件找回来，不看死下标");
}
