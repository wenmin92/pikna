//! 铺满窗口的停靠布局：面板就是整个窗口、顶栏侧栏正文各在其位、伸缩的列表跟着窗口高度、
//! 窗口最小能多小、没有可拖动的标题栏，以及树形（缩进）与无框的列表画出来的样子。

use super::layout::{list_body, list_item, scroll_track};
use super::*;
use crate::ui::canvas::Canvas;
use crate::ui::text::Text;

/// 各字段在 [`form_of`] 里是第几个。
const SEARCH: usize = 0;
const NAV: usize = 1;
const NOTE: usize = 2;
const LIST: usize = 3;
const BUTTONS: usize = 4;

/// 窗口宽高，字号。
const W: i32 = 1000;
const H: i32 = 700;
const EM: u32 = 14;

fn items(n: usize) -> Vec<Item> {
    (0..n)
        .map(|i| Item::new(&format!("项目{i}"), &format!("值{i}")))
        .collect()
}

/// 导航：4 个顶层，各带两个子项。
fn nav() -> Vec<Item> {
    (0..4)
        .flat_map(|i| {
            [
                Item::new(&format!("第{i}类"), ""),
                Item::new(&format!("子项{i}a"), "2").nested(1),
                Item::new(&format!("子项{i}b"), "").nested(1),
            ]
        })
        .collect()
}

/// 顶栏一个搜索框，侧栏一个导航列表（至少 4 行），正文一段说明、一个列表（至少 5 行）与一行按钮。
fn form_of() -> Form {
    let mut f = Form::new(
        "设置",
        vec![
            Field::input("搜索", "", 40),
            Field::list_of(nav(), 0, 6).with_flex(4).with_plain(),
            Field::text("说明"),
            Field::list_of(items(40), 0, 8).with_flex(5),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.set_slot(SEARCH, Slot::Top);
    f.set_slot(NAV, Slot::Side);
    f.set_dock(11.0);
    f.set_width(30.0);
    f.layout(W, H, EM);
    f
}

fn list(f: &Form, i: usize) -> &List {
    match f.field(i) {
        Some(Field::List(l)) => l,
        other => panic!("第 {i} 项不是列表：{other:?}"),
    }
}

/// 列表里露出的第 `k` 行的中心。
fn at_row(f: &Form, i: usize, k: usize) -> (i32, i32) {
    let body = list_body(f.rows[i], list(f, i).scrollable(), &f.m);
    let r = list_item(body, k, &f.m);
    (r.x + r.w / 2, r.y + r.h / 2)
}

#[test]
fn a_docked_form_is_the_whole_window() {
    let f = form_of();
    assert_eq!(f.rect(), Rect::new(0, 0, W, H));
    assert_eq!(f.title_rect().h, 0, "没有标题栏");
    for (i, r) in f.rows.iter().enumerate() {
        assert!(
            r.x >= 0 && r.y >= 0 && r.right() <= W && r.bottom() <= H,
            "第 {i} 个字段排出了窗口：{r:?}"
        );
    }
    // 窗口里随便哪一点都算面板里的
    assert!(f.contains(0, 0) && f.contains(W - 1, H - 1));
    assert!(!f.contains(W, H));
}

#[test]
fn the_top_side_and_body_each_have_their_place() {
    let f = form_of();
    let (pad, gap) = (f.m.pad, f.m.gap);
    let side_w = (11.0 * f.m.em as f32).round() as i32;
    let (search, nav, note, body, buttons) = (
        f.rows[SEARCH],
        f.rows[NAV],
        f.rows[NOTE],
        f.rows[LIST],
        f.rows[BUTTONS],
    );
    assert_eq!(
        search,
        Rect::new(pad, pad, W - 2 * pad, f.m.row),
        "顶栏通栏"
    );
    assert_eq!(nav.x, pad);
    assert_eq!(nav.w, side_w);
    assert_eq!(nav.y, search.bottom() + gap, "侧栏在顶栏之下");
    assert_eq!(note.x, nav.right() + pad, "正文在侧栏之右");
    assert_eq!(note.y, nav.y, "两栏同高起笔");
    assert_eq!(note.right(), W - pad, "正文一直排到右边");
    assert_eq!(body.y, note.bottom());
    assert_eq!(buttons.y, body.bottom());
    assert_eq!(body.x, note.x);
    assert_eq!(buttons.x, note.x);
}

#[test]
fn without_a_side_column_the_body_takes_the_full_width() {
    let mut f = Form::new(
        "设置",
        vec![
            Field::text("说明"),
            Field::list_of(items(30), 0, 6).with_flex(3),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.set_dock(11.0);
    f.layout(W, H, EM);
    let pad = f.m.pad;
    for r in &f.rows {
        assert_eq!((r.x, r.w), (pad, W - 2 * pad), "{r:?}");
    }
    assert!(f.side_back.is_none() && f.top_rule.is_none());
}

#[test]
fn flexible_lists_take_what_the_other_fields_leave() {
    let f = form_of();
    let item = f.m.item;
    let body = list(&f, LIST);
    // 正文这一栏：说明与按钮之外剩下的高度全是列表的
    assert_eq!(f.rows[LIST].h, item * body.shown() as i32);
    let left = H - f.m.pad - f.rows[BUTTONS].bottom();
    assert!(
        (0..item).contains(&left),
        "窗口底部只剩不足一行的零头：{left}"
    );
    // 侧栏同理：导航列表占满它那一栏
    let nav = list(&f, NAV);
    let spare = H - f.m.pad - f.rows[NAV].y;
    assert_eq!(nav.shown() as i32, spare / item);
}

#[test]
fn the_lists_follow_the_window_height_but_never_get_shorter_than_their_minimum() {
    let mut f = form_of();
    let before = list(&f, LIST).shown();
    f.layout(W, H + 300, EM);
    let taller = list(&f, LIST).shown();
    assert!(taller > before, "窗口高了，列表多露行：{before} → {taller}");
    f.layout(W, H - 300, EM);
    let shorter = list(&f, LIST).shown();
    assert!(
        shorter < before,
        "窗口矮了，列表少露行：{before} → {shorter}"
    );
    // 矮到放不下也不低于最少行数（多出来的部分被窗口裁掉）
    f.layout(W, 50, EM);
    assert_eq!(list(&f, LIST).shown(), 5);
    assert_eq!(list(&f, NAV).shown(), 4);
    // 回到原来的高度，行数也回到原样（排布不留“记忆”）
    f.layout(W, H, EM);
    assert_eq!(list(&f, LIST).shown(), before);
}

#[test]
fn the_minimum_window_fits_every_column_at_its_fewest_rows() {
    let mut f = form_of();
    let (min_w, min_h) = f.min_window();
    f.layout(min_w, min_h, EM);
    assert_eq!(list(&f, LIST).shown(), 5, "正文列表恰好是最少的行数");
    assert!(list(&f, NAV).shown() >= 4);
    for (i, r) in f.rows.iter().enumerate() {
        assert!(
            r.right() <= min_w && r.bottom() <= min_h,
            "最小的窗口也要放得下第 {i} 个字段：{r:?}"
        );
    }
    // 宽度由 `set_width` 管：正文至少这么宽
    assert!(f.rows[LIST].w >= (30.0 * f.m.em as f32).round() as i32);
    // 字号一大，最小窗口也跟着大
    f.layout(W, H, 20);
    let (big_w, big_h) = f.min_window();
    assert!(big_w > min_w && big_h > min_h);
}

#[test]
fn the_selection_stays_in_view_while_the_window_is_resized() {
    let mut f = form_of();
    f.set_selected(LIST, 30);
    for height in [H, 900, 420, 260, H] {
        f.layout(W, height, EM);
        let l = list(&f, LIST);
        assert!(
            (l.top()..l.top() + l.shown()).contains(&l.selected),
            "高 {height}：选中第 {} 项，露出的是 {}..{}",
            l.selected,
            l.top(),
            l.top() + l.shown()
        );
    }
}

#[test]
fn a_list_scrolled_away_from_the_selection_stays_there_through_every_repaint() {
    // 窗口每重绘一次就重新排布一次：滚轮、拖滚动条把列表滚离选中项之后，不能在下一帧又被拉回来
    let mut f = form_of();
    f.set_selected(LIST, 1);
    let (x, y) = at_row(&f, LIST, 2);
    f.wheel(x, y, -3.0);
    let wheeled = list(&f, LIST).top();
    assert!(wheeled > 1, "选中的第 1 项滚出了视野");
    f.layout(W, H, EM);
    assert_eq!(
        list(&f, LIST).top(),
        wheeled,
        "滚轮滚到的位置，重新排布不动"
    );

    // 拖滚动条也一样：按在轨道最下面，露出的第一项到末尾
    let track = scroll_track(f.rows[LIST], &f.m);
    f.mouse_down(track.x + track.w / 2, track.bottom() - 1);
    f.mouse_up(track.x + track.w / 2, track.bottom() - 1);
    let dragged = list(&f, LIST).top();
    assert!(dragged > wheeled);
    f.layout(W, H, EM);
    assert_eq!(
        list(&f, LIST).top(),
        dragged,
        "拖滚动条滚到的位置，重新排布不动"
    );
    assert_eq!(list(&f, LIST).selected, 1, "滚动不改选中项");
}

#[test]
fn clearing_the_dock_returns_the_form_to_a_floating_panel() {
    let mut f = form_of();
    f.clear_dock();
    f.layout(W, H, EM);
    assert_ne!(f.rect(), Rect::new(0, 0, W, H));
    assert!(
        f.title_rect().h > 0,
        "the floating panel has its title bar again"
    );
    assert!(
        !f.contains(0, 0),
        "the panel no longer covers the whole window"
    );
    // Re-docking with no side column is how an independent tool window uses the form:
    // the system title bar replaces the panel's internal one, while the body takes the width.
    let mut plain = Form::new(
        "裁剪",
        vec![
            Field::text("说明"),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    plain.set_dock(0.0);
    plain.layout(W, H, EM);
    assert_eq!(plain.rect(), Rect::new(0, 0, W, H));
    assert_eq!(plain.title_rect().h, 0);
    assert!(plain.side_back.is_none() && plain.top_rule.is_none());
}

#[test]
fn the_window_has_no_handle_to_drag_the_panel_by() {
    let mut f = form_of();
    // 左上角、窗口顶边：停靠布局里没有标题栏，按下去什么也不会被拖起来
    for (x, y) in [(1, 1), (W / 2, 1), (W - 2, 2)] {
        f.mouse_down(x, y);
        assert!(!f.captures_mouse(), "({x}, {y}) 不该抓住面板");
        f.mouse_up(x, y);
    }
    let before = f.rows.clone();
    f.mouse_move(300, 300);
    f.relayout();
    assert_eq!(f.rows, before);
}

#[test]
fn clicks_reach_the_column_they_land_in() {
    let mut f = form_of();
    let (x, y) = at_row(&f, NAV, 2);
    assert_eq!(f.mouse_down(x, y), Event::Changed(NAV));
    f.mouse_up(x, y);
    assert_eq!(f.selected(NAV), 2);
    let (x, y) = at_row(&f, LIST, 3);
    assert_eq!(f.mouse_down(x, y), Event::Changed(LIST));
    f.mouse_up(x, y);
    assert_eq!(f.selected(LIST), 3);
    assert_eq!(f.selected(NAV), 2, "两栏各管各的");
    // 滚轮落在哪栏的列表上，滚的就是哪栏
    let (x, y) = at_row(&f, LIST, 1);
    f.wheel(x, y, -1.0);
    assert!(list(&f, LIST).top() > 0);
    assert_eq!(list(&f, NAV).top(), 0);
}

#[test]
fn replacing_the_fields_puts_everything_back_into_the_body() {
    let mut f = form_of();
    f.replace(
        "换了",
        vec![Field::text("一"), Field::text("二"), Field::text("三")],
    );
    let x = f.rows[0].x;
    assert!(f.rows.iter().all(|r| r.x == x), "没有谁还留在侧栏里");
    assert_eq!(f.rows[0].y, f.m.pad, "没有顶栏了，从顶上排起");
}

/// 把 `f` 画到一块 `w`×`h`、预先刷成一种扎眼颜色的底上。
fn paint(f: &Form, text: &mut Text) -> Vec<u32> {
    let (w, h) = (W as usize, H as usize);
    let mut buf = vec![0xFF00_FF00u32; w * h];
    f.draw(&mut Canvas::new(&mut buf, w, h), text, EM);
    buf
}

#[test]
fn a_docked_form_paints_every_pixel_of_the_window() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let picture = paint(&form_of(), &mut text);
    assert!(
        picture.iter().all(|&p| p != 0xFF00_FF00),
        "窗口后面没有图可透，整个窗口都要涂上底色"
    );
    assert!(
        picture.iter().all(|&p| p >> 24 == 0xFF),
        "底色不透明，画出来的每个像素也都不透明"
    );
}

#[test]
fn the_side_column_is_shaded_apart_from_the_body() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let f = form_of();
    let picture = paint(&f, &mut text);
    let at = |x: i32, y: i32| picture[y as usize * W as usize + x as usize];
    let low = H - 3;
    assert_ne!(at(2, low), at(W - 3, low), "侧栏与正文的底色不同");
    // 顶栏之下有一道细线，横贯窗口
    let rule = f.top_rule.expect("有顶栏就有这道线");
    assert_ne!(at(W - 3, rule), at(W - 3, rule + 3));
}

#[test]
fn nested_items_are_indented_and_a_plain_list_has_no_frame() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let f = form_of();
    let tree = paint(&f, &mut text);
    // 同样的导航，一律不缩进：画面不同
    let mut flat = form_of();
    let mut flattened = nav();
    for item in &mut flattened {
        item.depth = 0;
    }
    flat.replace(
        "设置",
        vec![
            Field::input("搜索", "", 40),
            Field::list_of(flattened, 0, 6).with_flex(4).with_plain(),
            Field::text("说明"),
            Field::list_of(items(40), 0, 8).with_flex(5),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    flat.set_slot(SEARCH, Slot::Top);
    flat.set_slot(NAV, Slot::Side);
    flat.layout(W, H, EM);
    assert_ne!(tree, paint(&flat, &mut text), "缩进了的树与平铺的画面不同");

    // 无框的列表：它上沿之外一点，和侧栏别处的底色一样（有框的话这里是凹下去的框）
    let at = |pic: &[u32], x: i32, y: i32| pic[y as usize * W as usize + x as usize];
    let nav_rect = f.rows[NAV];
    let probe_y = nav_rect.y - 1;
    assert_eq!(
        at(&tree, nav_rect.x + 4, probe_y),
        at(&tree, 1, probe_y),
        "无框的列表不该在底上留下框"
    );
    let mut framed = form_of();
    framed.replace(
        "设置",
        vec![
            Field::input("搜索", "", 40),
            Field::list_of(nav(), 0, 6).with_flex(4),
            Field::text("说明"),
            Field::list_of(items(40), 0, 8).with_flex(5),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    framed.set_slot(SEARCH, Slot::Top);
    framed.set_slot(NAV, Slot::Side);
    framed.layout(W, H, EM);
    let framed_pic = paint(&framed, &mut text);
    assert_ne!(
        at(&framed_pic, nav_rect.x + 4, probe_y),
        at(&framed_pic, 1, probe_y),
        "有框的列表上沿外三像素是框"
    );
}

/// 换正文：搜索框、导航树连同它们的位置、字、选中与滚动都留着，焦点在它们身上也不动。
#[test]
fn replacing_only_the_body_leaves_the_top_and_the_side_alone() {
    let mut f = form_of();
    f.set_text(SEARCH, "缩放");
    f.set_selected(NAV, 4);
    f.focus_on(NAV);
    let slots = (f.slot_of(SEARCH), f.slot_of(NAV));
    let nav_rect = f.rows[NAV];
    f.replace_after(
        2,
        vec![
            Field::list_of(items(3), 1, 8).with_flex(5),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    assert_eq!(f.input(SEARCH), "缩放", "搜索框里的字还在");
    assert_eq!(f.selected(NAV), 4, "树里选中的还是那一项");
    assert_eq!(f.focused(), Some(NAV), "焦点在树上，没被挪走");
    assert_eq!((f.slot_of(SEARCH), f.slot_of(NAV)), slots);
    assert_eq!(f.rows[NAV], nav_rect, "树的位置也没变");
    // 正文换成了新的：第 2 个是列表，选中的是新列表里的第 1 项
    assert_eq!(f.selected(2), 1);
    assert_eq!(list(&f, 2).items.len(), 3);
    assert_eq!(f.slot_of(2), Slot::Body);
    assert_eq!(f.slot_of(3), Slot::Body);
}

/// 焦点原本在被换掉的正文里：换完按新内容重新落位；被换掉的字段的停用也一并作废。
#[test]
fn replacing_the_body_reseats_a_focus_that_was_in_it() {
    let mut f = form_of();
    f.focus_on(LIST);
    f.set_field_enabled(LIST, false);
    f.replace_after(
        2,
        vec![
            Field::list_of(items(3), 0, 8).with_flex(5),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    assert!(f.field_enabled(2), "新内容里的字段全部启用");
    assert!(f.focused().is_some(), "总有个地方可落");
    // 在顶栏与侧栏上停用的字段，换正文不碰它
    let mut f = form_of();
    f.set_field_enabled(SEARCH, false);
    f.replace_after(2, vec![Field::text("空")]);
    assert!(!f.field_enabled(SEARCH));
    assert!(
        f.field(2).is_some() && f.field(3).is_none(),
        "字段数正好是 2 + 新的"
    );
}

/// 新正文比旧的多或少，伸缩的列表照样占满剩下的高度，窗口最小尺寸跟着新内容算。
#[test]
fn a_new_body_is_laid_out_straight_away() {
    let mut f = form_of();
    let tall = f.min_window().1;
    f.replace_after(
        2,
        vec![
            Field::list_of(items(40), 0, 8).with_flex(5),
            Field::Gap,
            Field::text("很多\n行\n说明\n文字\n堆在\n列表下面"),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    assert!(f.min_window().1 >= tall, "正文多出几行，最小高度不会更矮");
    let list_rect = f.rows[2];
    let button_rect = f.rows[5];
    assert!(list_rect.y + list_rect.h <= button_rect.y, "列表不压着按钮");
    assert!(button_rect.y + button_rect.h <= H, "按钮在窗口里");
}

/// 按钮条贴着窗口下缘，不管正文有多少内容；正文里伸缩的列表只占到它之上。
#[test]
fn the_foot_sticks_to_the_bottom_whatever_the_body_holds() {
    let mut f = form_of();
    f.set_slot(BUTTONS, Slot::Foot);
    f.layout(W, H, EM);
    let foot = f.rows[BUTTONS];
    let list = f.rows[LIST];
    assert_eq!(foot.x, list.x, "与正文同宽同位");
    assert_eq!(foot.w, list.w);
    assert_eq!(foot.y + foot.h + f.m.pad, H, "贴着窗口下缘，只留一个边距");
    assert!(list.y + list.h <= foot.y, "伸缩的列表只占到按钮条之上");
    // 列表占满了正文剩下的地方：露出的是整数行，与按钮条之间至多差不到一行的零头
    assert!(
        foot.y - (list.y + list.h) < 40,
        "列表没占满：差 {}",
        foot.y - (list.y + list.h)
    );

    // 窗口矮到最小：照样不重叠
    let (min_w, min_h) = f.min_window();
    f.layout(min_w, min_h, EM);
    let (foot, list) = (f.rows[BUTTONS], f.rows[LIST]);
    assert!(list.y + list.h <= foot.y);
    assert!(foot.y + foot.h <= min_h);
    // 比最小还矮：按钮条顺着正文往下排，不压在正文上
    f.layout(min_w, min_h - 60, EM);
    let (foot, list) = (f.rows[BUTTONS], f.rows[LIST]);
    assert!(list.y + list.h <= foot.y, "矮得放不下也不重叠");
}

/// 正文里没有伸缩的列表（只有几行说明）：按钮条还在窗口底部，中间空着。
#[test]
fn a_short_body_leaves_a_gap_above_the_foot() {
    let mut f = form_of();
    f.replace_after(
        2,
        vec![
            Field::text("只有两行\n说明"),
            Field::Rule,
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.set_slot(3, Slot::Foot);
    f.set_slot(4, Slot::Foot);
    f.layout(W, H, EM);
    let text = f.rows[2];
    let (rule, buttons) = (f.rows[3], f.rows[4]);
    assert!(rule.y > text.y + text.h + 100, "中间空出一大块");
    assert!(rule.y + rule.h <= buttons.y, "分隔线在按钮之上");
    assert_eq!(buttons.y + buttons.h + f.m.pad, H);
    // 最小窗口只算内容的高度加按钮条：比这矮就放不下了
    let (_, min_h) = f.min_window();
    assert!(min_h < H / 2, "几行说明用不着那么高的窗口：{min_h}");
}
