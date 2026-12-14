//! 列表（`Field::List`）：露出几行、键盘与滚轮、滚动条的按下与拖动、换了内容之后位置不丢。

use super::layout::{list_body, list_item, scroll_top_at, scroll_track};
use super::*;
use crate::ui::canvas::Canvas;
use crate::ui::text::Text;

/// 列表在 [`form_of`] 里是第几个字段。
const LIST: usize = 1;
const BUTTONS: usize = 2;

fn items(n: usize) -> Vec<Item> {
    (0..n)
        .map(|i| Item::new(&format!("命令{i}"), &format!("键{i}")))
        .collect()
}

/// 一段说明、一个列表（`n` 项、最多露 `rows` 行）、一个按钮。
fn form_of(n: usize, rows: usize) -> Form {
    let mut f = Form::new(
        "列表",
        vec![
            Field::text("说明"),
            Field::list_of(items(n), 0, rows),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.layout(900, 700, 14);
    f
}

fn list(f: &Form) -> &List {
    match f.field(LIST) {
        Some(Field::List(l)) => l,
        other => panic!("第 {LIST} 项不是列表：{other:?}"),
    }
}

fn press(f: &mut Form, key: Key) -> Event {
    f.key(key, Mods::default())
}

/// 露出的第 `k` 行（从上数起）的中心。
fn at_row(f: &Form, k: usize) -> (i32, i32) {
    let body = list_body(f.rows[LIST], list(f).scrollable(), &f.m);
    let r = list_item(body, k, &f.m);
    (r.x + r.w / 2, r.y + r.h / 2)
}

/// 选中的是第几项，露出的第一项是第几项。
fn state(f: &Form) -> (usize, usize) {
    (f.selected(LIST), list(f).top())
}

#[test]
fn a_list_shows_only_as_many_rows_as_it_has_room_for() {
    let short = form_of(3, 7);
    assert_eq!(list(&short).shown(), 3);
    assert!(!list(&short).scrollable());
    assert_eq!(short.rows[LIST].h, short.m.item * 3);
    let long = form_of(20, 7);
    assert_eq!(list(&long).shown(), 7);
    assert!(list(&long).scrollable());
    assert_eq!(long.rows[LIST].h, long.m.item * 7);
    // 刚好放满：用不着滚动条
    assert!(!list(&form_of(7, 7)).scrollable());
    assert!(list(&form_of(8, 7)).scrollable());
}

#[test]
fn an_empty_list_keeps_one_row_of_room_and_every_key_is_harmless() {
    let mut f = form_of(0, 7);
    assert_eq!(f.rows[LIST].h, f.m.item);
    for key in [
        Key::Down,
        Key::Up,
        Key::PageDown,
        Key::PageUp,
        Key::Home,
        Key::End,
    ] {
        assert_eq!(press(&mut f, key), Event::None);
    }
    assert_eq!(state(&f), (0, 0));
    assert_eq!(
        f.wheel(f.rows[LIST].x + 3, f.rows[LIST].y + 3, -1.0),
        Event::None
    );
}

#[test]
fn the_keyboard_moves_the_selection_and_the_window_follows_it() {
    let mut f = form_of(20, 7);
    assert_eq!(f.focused(), Some(LIST), "列表是第一个能停的地方");
    for _ in 0..6 {
        press(&mut f, Key::Down);
    }
    assert_eq!(state(&f), (6, 0), "还在露出的行里，窗口不动");
    assert_eq!(press(&mut f, Key::Down), Event::Changed(LIST));
    assert_eq!(state(&f), (7, 1), "选中项走出了最后一行，窗口往下挪一行");
    for _ in 0..6 {
        press(&mut f, Key::Up);
    }
    assert_eq!(state(&f), (1, 1));
    press(&mut f, Key::Up);
    assert_eq!(state(&f), (0, 0), "走出了第一行，窗口往回挪");
    assert_eq!(press(&mut f, Key::Up), Event::None, "到头了");
    // 首尾
    press(&mut f, Key::End);
    assert_eq!(state(&f), (19, 13));
    assert_eq!(press(&mut f, Key::Down), Event::None);
    press(&mut f, Key::Home);
    assert_eq!(state(&f), (0, 0));
}

#[test]
fn page_keys_move_by_the_rows_that_are_shown() {
    let mut f = form_of(20, 7);
    press(&mut f, Key::PageDown);
    assert_eq!(state(&f), (7, 1));
    press(&mut f, Key::PageDown);
    assert_eq!(state(&f), (14, 8));
    press(&mut f, Key::PageDown);
    assert_eq!(state(&f), (19, 13), "最后一页不够就停在最后一项");
    press(&mut f, Key::PageUp);
    assert_eq!(state(&f), (12, 12));
    for _ in 0..5 {
        press(&mut f, Key::PageUp);
    }
    assert_eq!(state(&f), (0, 0));
}

#[test]
fn the_wheel_scrolls_a_long_list_without_touching_the_selection() {
    let mut f = form_of(20, 7);
    let (x, y) = at_row(&f, 2);
    assert_eq!(f.wheel(x, y, -1.0), Event::None, "向下滚：只是露出的行挪了");
    assert_eq!(state(&f), (0, 3));
    f.wheel(x, y, 1.0);
    assert_eq!(state(&f), (0, 0));
    f.wheel(x, y, 1.0);
    assert_eq!(state(&f), (0, 0), "已经在顶上");
    for _ in 0..10 {
        f.wheel(x, y, -1.0);
    }
    assert_eq!(state(&f), (0, 13), "滚到底为止");
    // 指针压在滚动条上也算
    let track = scroll_track(f.rows[LIST], &f.m);
    f.wheel(track.x + 1, track.y + 1, 1.0);
    assert_eq!(state(&f), (0, 10));
    // 指针在列表之外：不归列表
    f.wheel(f.rows[0].x + 3, f.rows[0].y + 3, -1.0);
    assert_eq!(state(&f), (0, 10));
}

#[test]
fn the_wheel_moves_the_selection_of_a_list_that_has_nothing_to_scroll() {
    let mut f = form_of(3, 7);
    let (x, y) = at_row(&f, 0);
    assert_eq!(f.wheel(x, y, -1.0), Event::Changed(LIST));
    assert_eq!(f.selected(LIST), 1);
    assert_eq!(f.wheel(x, y, 1.0), Event::Changed(LIST));
    assert_eq!(f.selected(LIST), 0);
}

#[test]
fn a_click_picks_the_item_under_the_pointer_wherever_the_list_is_scrolled_to() {
    let mut f = form_of(20, 7);
    let (x, y) = at_row(&f, 1);
    f.wheel(x, y, -1.0);
    assert_eq!(list(&f).top(), 3);
    let (x, y) = at_row(&f, 1);
    assert_eq!(f.mouse_down(x, y), Event::Changed(LIST));
    assert_eq!(f.selected(LIST), 4, "露出的第二行是第 5 项");
    f.mouse_up(x, y);
    // 点已经选中的：没有变化
    assert_eq!(f.mouse_down(x, y), Event::None);
    f.mouse_up(x, y);
    // 滚动条旁边那条缝不是项目
    let body = list_body(f.rows[LIST], true, &f.m);
    assert_eq!(f.mouse_down(body.right() + 1, y), Event::None);
    assert_eq!(f.selected(LIST), 4);
    f.mouse_up(0, 0);
}

#[test]
fn part_at_names_the_row_under_the_pointer_and_nothing_for_the_bar_or_plain_text() {
    let mut f = form_of(20, 7);
    let (x, y) = at_row(&f, 2);
    assert_eq!(f.part_at(x, y), Some((LIST, 2)));
    // 滚动之后，露出的第三行是第 6 项
    f.wheel(x, y, -1.0);
    let (x, y) = at_row(&f, 2);
    assert_eq!(f.part_at(x, y), Some((LIST, 5)));
    // 滚动条不是哪一项，说明文字更不是
    let track = scroll_track(f.rows[LIST], &f.m);
    assert_eq!(
        f.part_at(track.x + track.w / 2, track.y + track.h / 2),
        None
    );
    let text = f.rows[0];
    assert_eq!(f.part_at(text.x + 2, text.y + 2), None);
    // 面板之外
    assert_eq!(f.part_at(-5, -5), None);
    // 只看不动：问过之后选中的还是原来那一项
    assert_eq!(f.selected(LIST), 0);
}

#[test]
fn a_list_built_to_repeat_clicks_also_reports_a_click_on_the_selected_item() {
    let mut f = Form::new(
        "列表",
        vec![
            Field::text("说明"),
            Field::list_of(items(5), 0, 7).with_repeat_clicks(),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.layout(900, 700, 14);
    let (x, y) = at_row(&f, 0);
    assert_eq!(
        f.mouse_down(x, y),
        Event::Changed(LIST),
        "第一项本来就选着，点它也报"
    );
    f.mouse_up(x, y);
    assert_eq!(f.selected(LIST), 0);
    // 键盘照旧：没动就不报
    assert_eq!(press(&mut f, Key::Up), Event::None);
    // 点别的项：照常报，只报这一次
    let (x, y) = at_row(&f, 2);
    assert_eq!(f.mouse_down(x, y), Event::Changed(LIST));
    f.mouse_up(x, y);
    assert_eq!(f.selected(LIST), 2);
}

#[test]
fn the_one_empty_row_of_an_empty_list_cannot_be_picked() {
    let mut f = form_of(0, 7);
    let r = f.rows[LIST];
    assert_eq!(f.mouse_down(r.x + 5, r.y + 3), Event::None);
    f.mouse_up(r.x + 5, r.y + 3);
    assert_eq!(f.selected(LIST), 0);
}

#[test]
fn the_scroll_bar_can_be_pressed_and_dragged_and_never_selects_anything() {
    let mut f = form_of(20, 7);
    f.focus_on(BUTTONS);
    assert_eq!(f.focused(), Some(BUTTONS));
    let track = scroll_track(f.rows[LIST], &f.m);
    // 按在轨道正中：露出的第一项跟着到中间
    let (x, mid) = (track.x + track.w / 2, track.y + track.h / 2);
    assert_eq!(f.mouse_down(x, mid), Event::None);
    assert!(
        f.captures_mouse(),
        "按住滚动条拖动时，指针出了面板也还归表单"
    );
    assert_eq!(list(&f).top(), scroll_top_at(track, 20, 7, mid));
    assert!(list(&f).top() > 0 && list(&f).top() < 13);
    assert_eq!(f.selected(LIST), 0, "滚动条不改选中项");
    assert_eq!(f.focused(), Some(LIST), "点滚动条把键盘焦点带到这个列表");
    // 拖到最下面，再拖到轨道外面也不越界
    f.mouse_move(x, track.bottom() + 300);
    assert_eq!(list(&f).top(), 13);
    f.mouse_move(x - 200, track.y - 300);
    assert_eq!(list(&f).top(), 0);
    f.mouse_move(x, mid);
    assert_eq!(list(&f).top(), scroll_top_at(track, 20, 7, mid));
    assert_eq!(f.mouse_up(x, mid), Event::None);
    assert!(!f.captures_mouse());
}

#[test]
fn a_list_with_nothing_to_scroll_has_no_scroll_bar_to_press() {
    let mut f = form_of(5, 7);
    // 本该是滚动条的那一条，在这里是项目自己：点下去选中的是它
    let x = scroll_track(f.rows[LIST], &f.m).x + 1;
    let y = at_row(&f, 3).1;
    assert_eq!(f.mouse_down(x, y), Event::Changed(LIST));
    assert!(!f.captures_mouse());
    assert_eq!(f.selected(LIST), 3);
}

#[test]
fn replacing_the_items_keeps_the_selection_and_the_scroll_where_they_still_make_sense() {
    let mut f = form_of(20, 7);
    f.set_selected(LIST, 10);
    assert_eq!(state(&f), (10, 4), "选中项被带进露出的行里");
    // 只是补充文字变了：选中项和位置都不动
    let changed = (0..20)
        .map(|i| Item::new(&format!("命令{i}"), "新"))
        .collect();
    f.set_items(LIST, changed);
    assert_eq!(state(&f), (10, 4));
    assert_eq!(list(&f).items[3].hint, "新");
    // 变短了：选中项压回最后一项，位置跟着收回来，面板也跟着矮了
    let tall = f.rect().h;
    f.set_items(LIST, items(5));
    assert_eq!(state(&f), (4, 0));
    assert!(!list(&f).scrollable());
    assert_eq!(f.rows[LIST].h, f.m.item * 5);
    assert!(f.rect().h < tall);
    // 清空
    f.set_items(LIST, Vec::new());
    assert_eq!(state(&f), (0, 0));
    assert_eq!(f.rows[LIST].h, f.m.item);
}

#[test]
fn selecting_by_code_scrolls_the_item_into_view_and_clamps() {
    let mut f = form_of(20, 7);
    f.set_selected(LIST, 15);
    assert_eq!(state(&f), (15, 9));
    f.set_selected(LIST, 2);
    assert_eq!(state(&f), (2, 2));
    f.set_selected(LIST, 99);
    assert_eq!(state(&f), (19, 13));
}

#[test]
fn the_panel_width_can_be_set_and_the_rows_follow() {
    let mut f = form_of(3, 7);
    assert_eq!(f.rect().w, 14 * 24);
    f.set_width(36.0);
    assert_eq!(f.rect().w, 14 * 36);
    assert_eq!(f.rows[LIST].w, f.m.content_w());
    // 换了字号、重新排布之后还是这个宽度
    f.layout(1200, 900, 28);
    assert_eq!(f.rect().w, 28 * 36);
}

#[test]
fn the_focus_can_be_put_back_on_a_field_after_the_content_was_swapped() {
    let mut f = form_of(3, 7);
    assert_eq!(f.focused(), Some(LIST));
    f.focus_on(BUTTONS);
    assert_eq!(f.focused(), Some(BUTTONS));
    // 说明文字不是能停的地方：不动
    f.focus_on(0);
    assert_eq!(f.focused(), Some(BUTTONS));
    // 换了内容，焦点按新面板重新落位，位置也还在
    f.replace("新", vec![Field::text("x"), Field::list_of(items(4), 1, 7)]);
    assert_eq!(f.focused(), Some(LIST));
    assert_eq!(f.selected(LIST), 1);
}

#[test]
fn a_disabled_list_ignores_the_wheel_and_the_scroll_bar() {
    let mut f = form_of(20, 7);
    f.set_field_enabled(LIST, false);
    let (x, y) = at_row(&f, 1);
    f.wheel(x, y, -1.0);
    assert_eq!(state(&f), (0, 0));
    let track = scroll_track(f.rows[LIST], &f.m);
    f.mouse_down(track.x + 1, track.y + track.h - 2);
    assert!(!f.captures_mouse());
    assert_eq!(state(&f), (0, 0));
}

/// 把 `f` 画到一块 `w`×`h` 的黑底上。
fn paint(f: &Form, text: &mut Text, w: usize, h: usize) -> Vec<u32> {
    let mut buf = vec![0xFF00_0000u32; w * h];
    f.draw(&mut Canvas::new(&mut buf, w, h), text, 14);
    buf
}

#[test]
fn the_picture_follows_the_scroll_and_never_leaves_the_panel() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = form_of(30, 7);
    let top = paint(&f, &mut text, 900, 700);
    let (x, y) = at_row(&f, 3);
    f.wheel(x, y, -1.0);
    let scrolled = paint(&f, &mut text, 900, 700);
    assert_ne!(top, scrolled, "滚了，画面要变");
    f.set_selected(LIST, 8);
    let moved = paint(&f, &mut text, 900, 700);
    assert_ne!(scrolled, moved, "选中项变了，画面要变");
    // 面板之外一个像素也没碰
    let panel = f.rect();
    for picture in [&top, &scrolled, &moved] {
        let stray = picture
            .iter()
            .enumerate()
            .filter(|(i, px)| {
                !panel.contains((i % 900) as i32, (i / 900) as i32) && **px != 0xFF00_0000
            })
            .count();
        assert_eq!(stray, 0, "面板外画了东西");
    }
}

#[test]
fn a_scrollable_list_draws_a_bar_and_a_short_one_does_not() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let long = form_of(30, 7);
    let track = scroll_track(long.rows[LIST], &long.m);
    let picture = paint(&long, &mut text, 900, 700);
    let at = |x: i32, y: i32| picture[y as usize * 900 + x as usize];
    let (cx, cy) = (track.x + track.w / 2, track.y + track.h / 2);
    assert_ne!(
        at(cx, track.y + 1),
        at(cx, cy),
        "拇指与轨道颜色不同，或者至少画出了轨道"
    );
    // 项目少的列表，同一条上两个没选中的项是一个颜色，没有轨道
    let short = form_of(3, 7);
    let flat = paint(&short, &mut text, 900, 700);
    let x = scroll_track(short.rows[LIST], &short.m).x + 3;
    let probe = |k: usize| {
        let y = list_item(short.rows[LIST], k, &short.m).y + 1;
        flat[y as usize * 900 + x as usize]
    };
    assert_eq!(probe(1), probe(2));
}

#[test]
fn an_item_swatch_draws_four_colors_and_the_system_split() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let colors = [0xFFFF_0000, 0xFF00_8000, 0xFF00_00FF, 0xFFFF_FFFF];
    let alternate = [0xFF00_0000, 0xFF40_4040, 0xFF80_8080, 0xFFC0_C0C0];
    let mut f = Form::new(
        "色板",
        vec![
            Field::text("说明"),
            Field::list_of(
                vec![
                    Item::new("固定", "").with_swatch(colors, None),
                    Item::new("跟随系统", "").with_swatch(colors, Some(alternate)),
                ],
                0,
                4,
            ),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.layout(900, 700, 14);
    let picture = paint(&f, &mut text, 900, 700);
    let at = |x: i32, y: i32| picture[y as usize * 900 + x as usize];
    let body = list_body(f.rows[LIST], list(&f).scrollable(), &f.m);
    let strip_w = f.m.em * 4;
    let cell = strip_w / 4;
    for row in [0, 1] {
        let item = list_item(body, row, &f.m);
        let inner_right = item.right() - f.m.em / 2;
        let left = inner_right - strip_w;
        let y = item.y + item.h / 2;
        for k in 0..4 {
            let x0 = left + k as i32 * cell;
            assert_eq!(at(x0 + cell / 4, y), colors[k], "第 {row} 行第 {k} 格左半");
            let want = if row == 0 { colors[k] } else { alternate[k] };
            assert_eq!(at(x0 + cell * 3 / 4, y), want, "第 {row} 行第 {k} 格右半");
        }
    }
}

// ───────────── 标题行（列表分组） ─────────────

/// 三组：0 是标题，1～3 甲组；4 是标题，5、6 乙组；7 是标题，8 丙组。
fn grouped() -> Vec<Item> {
    vec![
        Item::heading("甲"),
        Item::new("a1", "1"),
        Item::new("a2", "2"),
        Item::new("a3", "3"),
        Item::heading("乙"),
        Item::new("b1", "4"),
        Item::new("b2", "5"),
        Item::heading("丙"),
        Item::new("c1", "6"),
    ]
}

/// 一个放着 [`grouped`] 的列表（最多露 `rows` 行）。
fn grouped_form(rows: usize) -> Form {
    let mut f = Form::new(
        "分组",
        vec![
            Field::text("说明"),
            Field::list_of(grouped(), 0, rows),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    f.layout(900, 700, 14);
    f
}

#[test]
fn the_selection_never_rests_on_a_heading() {
    let mut f = grouped_form(9);
    assert_eq!(f.selected(LIST), 1, "起初选的是 0 号标题：挪到第一项");
    for (ask, got) in [(4, 5), (7, 8), (0, 1), (99, 8), (6, 6), (8, 8)] {
        f.set_selected(LIST, ask);
        assert_eq!(f.selected(LIST), got, "要选 {ask}");
    }
    // 换了内容：选中项落在标题上，也挪到最近的一项
    f.set_selected(LIST, 6);
    let mut items = grouped();
    items.insert(5, Item::heading("加"));
    f.set_items(LIST, items);
    assert!(!list(&f).items[f.selected(LIST)].heading);
    // 一项都选不中（全是标题）：不出错，选中的留在原处
    f.set_items(LIST, vec![Item::heading("没有匹配的设置")]);
    assert_eq!(f.selected(LIST), 0);
    for key in [
        Key::Down,
        Key::Up,
        Key::PageDown,
        Key::PageUp,
        Key::Home,
        Key::End,
    ] {
        assert_eq!(press(&mut f, key), Event::None);
    }
    f.set_items(LIST, Vec::new());
    assert_eq!(f.selected(LIST), 0);
}

#[test]
fn the_arrow_keys_step_over_the_headings_and_stop_at_both_ends() {
    let mut f = grouped_form(9);
    let mut path = vec![f.selected(LIST)];
    loop {
        match press(&mut f, Key::Down) {
            Event::Changed(LIST) => path.push(f.selected(LIST)),
            Event::None => break,
            other => panic!("不该有 {other:?}"),
        }
    }
    assert_eq!(path, [1, 2, 3, 5, 6, 8], "标题 4 与 7 被跨过去");
    let mut back = vec![f.selected(LIST)];
    while press(&mut f, Key::Up) == Event::Changed(LIST) {
        back.push(f.selected(LIST));
    }
    assert_eq!(
        back,
        [8, 6, 5, 3, 2, 1],
        "到第一项就停，不会停在 0 号标题上"
    );
    // 首尾也是项，不是标题
    press(&mut f, Key::End);
    assert_eq!(f.selected(LIST), 8);
    press(&mut f, Key::Home);
    assert_eq!(f.selected(LIST), 1);
}

#[test]
fn page_keys_land_on_an_item_when_the_jump_ends_on_a_heading() {
    // 一页 4 行：1 → 5 → 8，再回来 8 → 5 → 1
    let mut f = grouped_form(4);
    assert_eq!(f.selected(LIST), 1);
    press(&mut f, Key::PageDown);
    assert_eq!(f.selected(LIST), 5);
    press(&mut f, Key::PageDown);
    assert_eq!(f.selected(LIST), 8);
    press(&mut f, Key::PageUp);
    assert_eq!(f.selected(LIST), 5);
    press(&mut f, Key::PageUp);
    assert_eq!(f.selected(LIST), 1);
    // 一页 3 行：1 往下 3 行是 4 号标题，改落在它前面的 3 号
    let mut f = grouped_form(3);
    press(&mut f, Key::PageDown);
    assert_eq!(f.selected(LIST), 3);
    // 从 5 往上一页（3 行）是 2
    f.set_selected(LIST, 5);
    press(&mut f, Key::PageUp);
    assert_eq!(f.selected(LIST), 2);
}

#[test]
fn a_click_on_a_heading_does_nothing_and_a_click_on_an_item_picks_it() {
    let mut f = grouped_form(9);
    let (x, y) = at_row(&f, 4);
    assert_eq!(f.mouse_down(x, y), Event::None, "4 号是标题");
    f.mouse_up(x, y);
    assert_eq!(f.selected(LIST), 1);
    let (x, y) = at_row(&f, 6);
    assert_eq!(f.mouse_down(x, y), Event::Changed(LIST));
    f.mouse_up(x, y);
    assert_eq!(f.selected(LIST), 6);
    // 另一个标题也一样
    let (x, y) = at_row(&f, 7);
    assert_eq!(f.mouse_down(x, y), Event::None);
    f.mouse_up(x, y);
    assert_eq!(f.selected(LIST), 6);
}

#[test]
fn the_wheel_of_a_list_with_nothing_to_scroll_steps_over_the_headings() {
    let mut f = grouped_form(9);
    assert!(!list(&f).scrollable());
    f.set_selected(LIST, 3);
    let (x, y) = at_row(&f, 2);
    assert_eq!(f.wheel(x, y, -1.0), Event::Changed(LIST));
    assert_eq!(f.selected(LIST), 5, "下一项隔着标题");
    assert_eq!(f.wheel(x, y, 1.0), Event::Changed(LIST));
    assert_eq!(f.selected(LIST), 3);
    // 两头到了就不动
    f.set_selected(LIST, 1);
    assert_eq!(f.wheel(x, y, 1.0), Event::None);
}

/// 三组各六项：0、7、14 是标题。
fn long_groups() -> Vec<Item> {
    let mut items = Vec::new();
    for g in 0..3 {
        items.push(Item::heading(&format!("组{g}")));
        for k in 0..6 {
            items.push(Item::new(&format!("项{g}.{k}"), ""));
        }
    }
    items
}

#[test]
fn the_first_item_of_a_group_is_shown_together_with_its_heading() {
    let mut f = Form::new(
        "分组",
        vec![Field::text("说明"), Field::list_of(long_groups(), 0, 5)],
    );
    f.layout(900, 700, 14);
    // 起初顶上就是第一组的标题
    assert_eq!(state(&f), (1, 0));
    f.set_selected(LIST, 20);
    assert_eq!(state(&f), (20, 16), "往下走：选中的是最后一行");
    // 往上回到一组的第一项：连标题一起露出来
    f.set_selected(LIST, 15);
    assert_eq!(state(&f), (15, 14), "14 号标题在最上面一行");
    f.set_selected(LIST, 8);
    f.set_selected(LIST, 1);
    assert_eq!(state(&f), (1, 0));
    // 一组中间的项：不必露出标题
    f.set_selected(LIST, 20);
    f.set_selected(LIST, 17);
    assert_eq!(state(&f), (17, 16));
}

#[test]
fn a_list_can_ask_to_keep_its_full_height_however_few_items_it_has() {
    let mut f = Form::new(
        "分组",
        vec![
            Field::text("说明"),
            Field::list_of(items(3), 0, 7).with_full_height(),
        ],
    );
    f.layout(900, 700, 14);
    assert_eq!(list(&f).shown(), 7);
    assert_eq!(f.rows[LIST].h, f.m.item * 7);
    assert!(!list(&f).scrollable());
    // 少了也不缩，多了才滚
    f.set_items(LIST, items(1));
    assert_eq!(f.rows[LIST].h, f.m.item * 7);
    f.set_items(LIST, items(30));
    assert_eq!(f.rows[LIST].h, f.m.item * 7);
    assert!(list(&f).scrollable());
    f.set_items(LIST, Vec::new());
    assert_eq!(f.rows[LIST].h, f.m.item * 7, "空了也占着，面板不跳");
    // 不要求占满的列表照旧只占需要的行
    let mut g = form_of(3, 7);
    g.set_items(LIST, items(1));
    assert_eq!(g.rows[LIST].h, g.m.item);
}

#[test]
fn a_heading_row_is_drawn_apart_from_the_items() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let with_headings = paint(&grouped_form(9), &mut text, 900, 700);
    // 同样多的行，标题换成普通项：画面不同
    let mut plain_items = grouped();
    for item in &mut plain_items {
        item.heading = false;
    }
    let mut plain = Form::new(
        "分组",
        vec![
            Field::text("说明"),
            Field::list_of(plain_items, 0, 9),
            Field::buttons(vec![Button::new("ok", "好", Role::Primary)]),
        ],
    );
    plain.layout(900, 700, 14);
    assert_ne!(with_headings, paint(&plain, &mut text, 900, 700));
}
