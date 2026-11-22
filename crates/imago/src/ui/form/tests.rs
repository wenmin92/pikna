use super::layout::{button_rects, choice_cells, list_item, number_box, slider_parts, slider_span};
use super::*;

const W: usize = 0;
const H: usize = 1;
const KEEP: usize = 2;
const SIZE: usize = 3;
const BRIGHT: usize = 4;
const EFFECT: usize = 5;
const BUTTONS: usize = 6;
const SIZE_OPTIONS: [&str; 4] = ["最近邻", "双线性", "双三次", "Lanczos"];

fn sample() -> Form {
    let mut f = Form::new(
        "缩放",
        vec![
            Field::number("宽度", 1, 9999, 800, "px"),
            Field::number("高度", 1, 9999, 600, "px"),
            Field::check("保持比例", true),
            Field::choice("算法", &SIZE_OPTIONS, 3),
            Field::slider("亮度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
            Field::list(&["灰度", "反相", "浮雕"], 0),
            Field::buttons(vec![
                Button::new("ok", "应用", Role::Primary),
                Button::new("cancel", "取消", Role::Cancel),
            ]),
        ],
    );
    f.layout(900, 700, 14);
    f
}

fn press(f: &mut Form, k: Key) -> Event {
    f.key(k, Mods::default())
}

fn type_str(f: &mut Form, s: &str) -> Event {
    let mut last = Event::None;
    for c in s.chars() {
        let ev = press(f, Key::Char(c));
        if ev != Event::None {
            last = ev;
        }
    }
    last
}

/// 第 `i` 个字段所在行的中心。
fn center(f: &Form, i: usize) -> (i32, i32) {
    let r = f.rows[i];
    (r.x + r.w / 2, r.y + r.h / 2)
}

#[test]
fn layout_puts_the_panel_on_the_right_and_keeps_it_inside_small_windows() {
    let mut f = sample();
    let r = f.rect();
    assert!(r.right() <= 900 && r.x > 900 / 2, "默认靠右：{r:?}");
    assert!(r.y >= 0 && r.bottom() <= 700);
    // 行从上到下依次排开，互不重叠，都在面板里
    for w in f.rows.windows(2) {
        assert_eq!(w[0].bottom(), w[1].y);
    }
    assert!(f
        .rows
        .iter()
        .all(|row| row.x >= r.x && row.right() <= r.right()));
    assert!(f.rows.last().unwrap().bottom() <= r.bottom());
    // 窗口比面板小：贴着左上角，不出现负坐标
    f.layout(100, 100, 14);
    assert_eq!((f.rect().x, f.rect().y), (0, 0));
    let (mw, mh) = f.min_window();
    assert!(mw > f.rect().w && mh > f.rect().h);
    // 字号加倍，面板也加倍
    f.layout(2000, 2000, 28);
    assert!(f.rect().w >= 2 * 24 * 14 - 2);
}

#[test]
fn tab_walks_every_control_and_wraps_around() {
    let mut f = sample();
    let mut seen = Vec::new();
    for _ in 0..9 {
        seen.push(f.focus.map(|x| (x.field, x.sub)));
        press(&mut f, Key::Tab);
    }
    // 宽、高、复选、算法、亮度、效果列表、应用、取消，然后回到宽
    assert_eq!(
        seen,
        [
            Some((W, 0)),
            Some((H, 0)),
            Some((KEEP, 0)),
            Some((SIZE, 0)),
            Some((BRIGHT, 0)),
            Some((EFFECT, 0)),
            Some((BUTTONS, 0)),
            Some((BUTTONS, 1)),
            Some((W, 0)),
        ]
    );
    // 走完一圈又多按了一下，现在在第二个字段上；Shift+Tab 倒着走，越过开头绕到最后一个
    assert_eq!(f.focus.map(|x| x.field), Some(H));
    f.key(Key::Tab, Mods { shift: true });
    assert_eq!(f.focus.map(|x| x.field), Some(W));
    f.key(Key::Tab, Mods { shift: true });
    assert_eq!(f.focus.map(|x| (x.field, x.sub)), Some((BUTTONS, 1)));
}

#[test]
fn typing_digits_replaces_the_number_and_reports_each_valid_value() {
    let mut f = sample();
    assert_eq!(press(&mut f, Key::Char('1')), Event::Changed(W));
    assert_eq!(f.number(W), 1);
    assert_eq!(press(&mut f, Key::Char('2')), Event::Changed(W));
    assert_eq!(f.number(W), 12);
    assert_eq!(press(&mut f, Key::Char('0')), Event::Changed(W));
    assert_eq!(f.number(W), 120);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert_eq!(n.shown(), "120");
    assert!(n.editing());
    // 非数字被忽略
    assert_eq!(press(&mut f, Key::Char('x')), Event::None);
    assert_eq!(f.number(W), 120);
    // 退格删一位，值随之变化
    assert_eq!(press(&mut f, Key::Backspace), Event::Changed(W));
    assert_eq!(f.number(W), 12);
    // 提交（Tab）后不再是输入状态，并移到下一个字段
    assert_eq!(press(&mut f, Key::Tab), Event::None);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert!(!n.editing());
    assert_eq!(f.focus.map(|x| x.field), Some(H));
}

#[test]
fn out_of_range_input_is_kept_while_typing_and_clamped_on_commit() {
    let mut f = sample();
    // 上限 9999：输入 99999 过程中最后一个有效值是 9999
    type_str(&mut f, "99999");
    assert_eq!(f.number(W), 9999);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert_eq!(n.shown(), "99999", "输入过程中不改写用户键入的内容");
    // 提交时压到范围内；值本来就是 9999，所以没有新的变化
    assert_eq!(press(&mut f, Key::Tab), Event::None);
    assert_eq!(f.number(W), 9999);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert_eq!(n.shown(), "9999");
    // 低于下限：先输入 0，值不变；提交后压到 1
    f.focus = Some(Focus { field: H, sub: 0 });
    assert_eq!(press(&mut f, Key::Char('0')), Event::None);
    assert_eq!(f.number(H), 600);
    assert_eq!(press(&mut f, Key::Tab), Event::Changed(H));
    assert_eq!(f.number(H), 1);
}

#[test]
fn clearing_a_number_and_pressing_escape_restores_the_old_value() {
    let mut f = sample();
    type_str(&mut f, "55");
    assert_eq!(f.number(W), 55);
    assert_eq!(
        press(&mut f, Key::Escape),
        Event::Changed(W),
        "Esc 先退回输入前的值"
    );
    assert_eq!(f.number(W), 800);
    // 再按一次才是取消面板
    assert_eq!(press(&mut f, Key::Escape), Event::Button("cancel"));
    // 删光再提交：退回原值而不是变成 0
    press(&mut f, Key::Delete);
    assert_eq!(f.number(W), 800);
    press(&mut f, Key::Tab);
    assert_eq!(f.number(W), 800);
}

#[test]
fn arrows_step_numbers_and_shift_steps_by_ten() {
    let mut f = sample();
    assert_eq!(press(&mut f, Key::Up), Event::Changed(W));
    assert_eq!(f.number(W), 801);
    assert_eq!(f.key(Key::Up, Mods { shift: true }), Event::Changed(W));
    assert_eq!(f.number(W), 811);
    assert_eq!(press(&mut f, Key::Down), Event::Changed(W));
    assert_eq!(f.number(W), 810);
    // 上限处不再变化
    f.set_number(W, 9999);
    assert_eq!(press(&mut f, Key::Up), Event::None);
    // 输入到一半按方向键：先定下输入的数再加减
    f.set_number(W, 800);
    type_str(&mut f, "40");
    assert_eq!(press(&mut f, Key::Up), Event::Changed(W));
    assert_eq!(f.number(W), 41);
}

#[test]
fn slider_keys_step_jump_and_reset() {
    let mut f = sample();
    f.focus = Some(Focus {
        field: BRIGHT,
        sub: 0,
    });
    assert_eq!(press(&mut f, Key::Right), Event::Changed(BRIGHT));
    assert_eq!(f.slider(BRIGHT), 1.0);
    press(&mut f, Key::PageUp);
    assert_eq!(f.slider(BRIGHT), 11.0);
    press(&mut f, Key::Down);
    assert_eq!(f.slider(BRIGHT), 10.0);
    press(&mut f, Key::End);
    assert_eq!(f.slider(BRIGHT), 100.0);
    assert_eq!(press(&mut f, Key::Right), Event::None, "到头了不再有事件");
    press(&mut f, Key::Home);
    assert_eq!(f.slider(BRIGHT), -100.0);
    assert_eq!(press(&mut f, Key::Backspace), Event::Changed(BRIGHT));
    assert_eq!(f.slider(BRIGHT), 0.0, "退格回到默认值");
    assert_eq!(press(&mut f, Key::Delete), Event::None, "已经是默认值");
}

#[test]
fn slider_values_snap_to_the_step_without_float_tails() {
    let mut f = Form::new(
        "t",
        vec![Field::slider("伽马", 0.1, 3.0, 0.1, 1.0, Fmt::Fixed(1))],
    );
    f.layout(800, 600, 14);
    for _ in 0..7 {
        press(&mut f, Key::Right);
    }
    assert_eq!(
        f.slider(0),
        1.7,
        "1.0 加七个 0.1 不应出现 1.7000000000000002"
    );
    f.set_slider(0, 0.04);
    assert_eq!(f.slider(0), 0.1, "低于下限压到下限");
    f.set_slider(0, 1.234);
    assert_eq!(f.slider(0), 1.2);
}

#[test]
fn choice_and_list_move_with_arrows_and_clamp_at_the_ends() {
    let mut f = sample();
    f.focus = Some(Focus {
        field: SIZE,
        sub: 0,
    });
    assert_eq!(f.selected(SIZE), 3);
    assert_eq!(
        press(&mut f, Key::Right),
        Event::None,
        "最后一项再往右没有变化"
    );
    assert_eq!(press(&mut f, Key::Left), Event::Changed(SIZE));
    assert_eq!(f.selected(SIZE), 2);
    press(&mut f, Key::Home);
    assert_eq!(f.selected(SIZE), 0);
    f.focus = Some(Focus {
        field: EFFECT,
        sub: 0,
    });
    press(&mut f, Key::Down);
    press(&mut f, Key::Down);
    press(&mut f, Key::Down);
    assert_eq!(f.selected(EFFECT), 2);
    press(&mut f, Key::Up);
    assert_eq!(f.selected(EFFECT), 1);
}

#[test]
fn space_toggles_a_check_and_buttons_fire_on_space_and_enter() {
    let mut f = sample();
    f.focus = Some(Focus {
        field: KEEP,
        sub: 0,
    });
    assert_eq!(press(&mut f, Key::Space), Event::Changed(KEEP));
    assert!(!f.checked(KEEP));
    press(&mut f, Key::Space);
    assert!(f.checked(KEEP));
    // 焦点在“取消”上：Enter 触发的是它，不是主按钮
    f.focus = Some(Focus {
        field: BUTTONS,
        sub: 1,
    });
    assert_eq!(press(&mut f, Key::Enter), Event::Button("cancel"));
    assert_eq!(press(&mut f, Key::Space), Event::Button("cancel"));
    // 焦点在别处：Enter 触发主按钮，Esc 触发取消按钮
    f.focus = Some(Focus {
        field: BRIGHT,
        sub: 0,
    });
    assert_eq!(press(&mut f, Key::Enter), Event::Button("ok"));
    assert_eq!(press(&mut f, Key::Escape), Event::Button("cancel"));
    // 左右键在按钮之间挪动焦点
    f.focus = Some(Focus {
        field: BUTTONS,
        sub: 0,
    });
    press(&mut f, Key::Right);
    assert_eq!(f.focus.map(|x| x.sub), Some(1));
    press(&mut f, Key::Right);
    assert_eq!(f.focus.map(|x| x.sub), Some(1), "到头了不循环");
}

#[test]
fn enter_commits_a_half_typed_number_before_applying() {
    let mut f = sample();
    type_str(&mut f, "1234");
    assert_eq!(press(&mut f, Key::Enter), Event::Button("ok"));
    assert_eq!(f.number(W), 1234);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert!(!n.editing());
}

#[test]
fn a_form_without_buttons_reports_plain_cancel() {
    let mut f = Form::new("t", vec![Field::text("你好"), Field::check("x", false)]);
    f.layout(800, 600, 14);
    assert_eq!(press(&mut f, Key::Escape), Event::Cancel);
    assert_eq!(press(&mut f, Key::Enter), Event::None);
}

#[test]
fn disabled_buttons_are_skipped_by_focus_and_keys() {
    let mut f = sample();
    f.set_enabled("ok", false);
    f.focus = Some(Focus {
        field: BRIGHT,
        sub: 0,
    });
    assert_eq!(
        press(&mut f, Key::Enter),
        Event::None,
        "主按钮停用后 Enter 不触发"
    );
    // 焦点正好在被停用的按钮上：挪到别处
    f.focus = Some(Focus {
        field: BUTTONS,
        sub: 0,
    });
    f.set_enabled("ok", false);
    assert_ne!(
        f.focus,
        Some(Focus {
            field: BUTTONS,
            sub: 0
        })
    );
    f.set_enabled("ok", true);
    assert_eq!(f.stops().len(), 8);
}

#[test]
fn clicking_and_dragging_a_slider_sets_values_across_the_track() {
    let mut f = sample();
    let row = f.rows[BRIGHT];
    let (_, track, _) = slider_parts(row, &f.m);
    let (lo, hi) = slider_span(track, &f.m);
    let y = row.y + row.h / 2;
    // 点在轨道最左端 = 最小值；按住拖到最右端 = 最大值
    assert_eq!(f.mouse_down(lo, y), Event::Changed(BRIGHT));
    assert_eq!(f.slider(BRIGHT), -100.0);
    assert!(f.captures_mouse());
    assert_eq!(
        f.mouse_move(hi, y + 300),
        Event::Changed(BRIGHT),
        "拖动时纵向不限"
    );
    assert_eq!(f.slider(BRIGHT), 100.0);
    // 拖到轨道之外也不越界
    f.mouse_move(hi + 500, y);
    assert_eq!(f.slider(BRIGHT), 100.0);
    f.mouse_move((lo + hi) / 2, y);
    assert!(f.slider(BRIGHT).abs() <= 2.0, "{}", f.slider(BRIGHT));
    assert_eq!(f.mouse_up(0, 0), Event::None);
    assert!(!f.captures_mouse());
    assert_eq!(f.focus.map(|x| x.field), Some(BRIGHT), "点击会把焦点带过来");
}

#[test]
fn clicking_choices_lists_checks_and_buttons() {
    let mut f = sample();
    // 分段选项：点第二格
    let cells = choice_cells(f.rows[SIZE], true, &SIZE_OPTIONS, &f.m);
    let (x, y) = (cells[1].x + 2, cells[1].y + 2);
    assert_eq!(f.mouse_down(x, y), Event::Changed(SIZE));
    assert_eq!(f.selected(SIZE), 1);
    f.mouse_up(x, y);
    // 点已选中的那格没有变化
    assert_eq!(f.mouse_down(x, y), Event::None);
    f.mouse_up(x, y);
    // 竖排列表：点第三项
    let item = list_item(f.rows[EFFECT], 2, &f.m);
    assert_eq!(f.mouse_down(item.x + 5, item.y + 3), Event::Changed(EFFECT));
    assert_eq!(f.selected(EFFECT), 2);
    f.mouse_up(0, 0);
    // 复选框：点行内任何地方都翻转
    let (cx, cy) = center(&f, KEEP);
    assert_eq!(f.mouse_down(cx, cy), Event::Changed(KEEP));
    assert!(!f.checked(KEEP));
    f.mouse_up(cx, cy);
    // 按钮：按下不触发，在上面松开才触发
    let labels = ["应用", "取消"];
    let rects = button_rects(f.rows[BUTTONS], &labels, &f.m);
    let (bx, by) = (rects[1].x + 3, rects[1].y + 3);
    assert_eq!(f.mouse_down(bx, by), Event::None);
    assert_eq!(f.mouse_up(bx, by), Event::Button("cancel"));
    // 按下后挪到别处再松开：取消点击
    f.mouse_down(bx, by);
    assert_eq!(f.mouse_up(rects[0].x + 3, rects[0].y + 3), Event::None);
    assert!(!f.captures_mouse());
}

#[test]
fn clicking_elsewhere_commits_the_number_being_typed() {
    let mut f = sample();
    type_str(&mut f, "99999");
    // 点在同一个框里：继续输入，不提交
    let b = number_box(f.rows[W], &f.m);
    f.mouse_down(b.x + 3, b.y + 3);
    f.mouse_up(0, 0);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert!(n.editing());
    // 点到别的控件上：提交（压回 9999 并报告），焦点转走
    let (x, y) = center(&f, KEEP);
    f.mouse_down(x, y);
    f.mouse_up(x, y);
    let Some(Field::Number(n)) = f.field(W) else {
        panic!()
    };
    assert!(!n.editing());
    assert_eq!(n.shown(), "9999");
}

#[test]
fn dragging_the_title_moves_the_panel_and_it_stays_inside_the_window() {
    let mut f = sample();
    let before = f.rect();
    let (tx, ty) = (before.x + 20, before.y + 4);
    assert_eq!(f.mouse_down(tx, ty), Event::None);
    assert!(f.captures_mouse());
    f.mouse_move(tx - 300, ty + 50);
    f.layout(900, 700, 14);
    assert_eq!(f.rect().x, before.x - 300);
    assert_eq!(f.rect().y, before.y + 50);
    // 拖出窗口：被夹回窗口内
    f.mouse_move(-5000, -5000);
    f.layout(900, 700, 14);
    assert_eq!((f.rect().x, f.rect().y), (0, 0));
    f.mouse_up(0, 0);
    // 之后重排也保持用户放的位置
    f.layout(900, 700, 14);
    assert_eq!((f.rect().x, f.rect().y), (0, 0));
    // 面板外的点击不归表单管
    assert!(!f.contains(899, 699) || f.rect().right() > 899);
    assert_eq!(f.mouse_down(899, 699), Event::None);
}

#[test]
fn wheel_adjusts_the_control_under_the_pointer() {
    let mut f = sample();
    let (x, y) = center(&f, BRIGHT);
    assert_eq!(f.wheel(x, y, 1.0), Event::Changed(BRIGHT));
    assert_eq!(f.slider(BRIGHT), 1.0);
    f.wheel(x, y, -3.0);
    assert_eq!(f.slider(BRIGHT), 0.0, "只看方向，不看格数");
    let (x, y) = center(&f, W);
    assert_eq!(f.wheel(x, y, 1.0), Event::Changed(W));
    assert_eq!(f.number(W), 801);
    // 单选：向下滚 = 下一项
    let cells = choice_cells(f.rows[SIZE], true, &SIZE_OPTIONS, &f.m);
    f.wheel(cells[0].x + 2, cells[0].y + 2, 1.0);
    assert_eq!(f.selected(SIZE), 2, "向上滚 = 上一项");
    f.wheel(cells[0].x + 2, cells[0].y + 2, -1.0);
    assert_eq!(f.selected(SIZE), 3);
    // 空白处与说明文字上什么也不做
    assert_eq!(f.wheel(0, 0, 1.0), Event::None);
}

#[test]
fn hover_follows_the_pointer_and_clears_on_leave() {
    let mut f = sample();
    let (x, y) = center(&f, BRIGHT);
    f.mouse_move(x, y);
    assert_eq!(f.hover.map(|h| h.field), Some(BRIGHT));
    f.mouse_leave();
    assert_eq!(f.hover, None);
    f.mouse_move(0, 0);
    assert_eq!(f.hover, None);
}

#[test]
fn setters_ignore_wrong_indices_and_clamp_values() {
    let mut f = sample();
    f.set_number(W, 100_000);
    assert_eq!(f.number(W), 9999);
    f.set_selected(SIZE, 99);
    assert_eq!(f.selected(SIZE), 3);
    f.set_slider(BRIGHT, 1000.0);
    assert_eq!(f.slider(BRIGHT), 100.0);
    // 类型对不上、下标越界：不 panic，取到默认值
    f.set_number(BRIGHT, 5);
    f.set_checked(W, true);
    f.set_text(99, "x");
    assert_eq!(f.number(99), 0);
    assert_eq!(f.slider(W), 0.0);
    assert!(!f.checked(99));
}

#[test]
fn replacing_the_content_keeps_the_dragged_position_and_resets_focus_and_hover() {
    let mut f = sample();
    let before = f.rect();
    let (tx, ty) = (before.x + 20, before.y + 4);
    f.mouse_down(tx, ty);
    f.mouse_move(tx - 200, ty + 30);
    f.mouse_up(tx - 200, ty + 30);
    f.layout(900, 700, 14);
    let at = (f.rect().x, f.rect().y);
    // 指针停在某个控件上，键盘焦点也不在第一个控件上
    let (x, y) = center(&f, BRIGHT);
    f.mouse_move(x, y);
    press(&mut f, Key::Tab);
    assert!(f.hover.is_some());

    f.replace(
        "进行中",
        vec![
            Field::text("正在做"),
            Field::progress("0%"),
            Field::buttons(vec![Button::new("cancel", "取消", Role::Cancel)]),
        ],
    );
    assert_eq!((f.title.as_str(), f.fields.len()), ("进行中", 3));
    assert_eq!(f.rows.len(), 3, "马上重排，不必等下一次绘制");
    assert_eq!((f.rect().x, f.rect().y), at, "用户放的位置还在");
    assert_eq!(f.hover, None);
    assert!(!f.captures_mouse());
    // 新内容里没有可编辑的控件，也没有主按钮：焦点先不落，Esc 照样能取消
    assert_eq!(f.focus, None);
    assert_eq!(press(&mut f, Key::Escape), Event::Button("cancel"));
    // 之后换个字号重排也不出岔子
    f.layout(900, 700, 20);
    assert!(f.rect().bottom() <= 700);
}

#[test]
fn a_disabled_field_is_skipped_by_focus_and_ignores_mouse_wheel_and_keys() {
    let mut f = sample();
    // 焦点在“宽度”上；停用“高度”后，Tab 直接跳到“保持比例”
    f.set_field_enabled(H, false);
    press(&mut f, Key::Tab);
    assert_eq!(
        f.focus,
        Some(Focus {
            field: KEEP,
            sub: 0
        })
    );
    // 往回走也绕开它
    press(&mut f, Key::Tab);
    f.key(Key::Tab, Mods { shift: true });
    f.key(Key::Tab, Mods { shift: true });
    assert_eq!(f.focus, Some(Focus { field: W, sub: 0 }));
    // 点它、悬停、滚轮都当它不存在
    let (x, y) = center(&f, H);
    f.mouse_move(x, y);
    assert_eq!(f.hover, None);
    assert_eq!(f.mouse_down(x, y), Event::None);
    assert_eq!(f.wheel(x, y, 1.0), Event::None);
    assert_eq!(f.number(H), 600);
    assert_eq!(f.focus, Some(Focus { field: W, sub: 0 }), "点它不抢焦点");
    // 焦点正在它上面时被停用：挪到别处
    f.set_field_enabled(H, true);
    press(&mut f, Key::Tab);
    assert_eq!(f.focus, Some(Focus { field: H, sub: 0 }));
    f.set_field_enabled(H, false);
    assert_ne!(f.focus.map(|k| k.field), Some(H));
    // 重新启用后一切照旧
    f.set_field_enabled(H, true);
    assert_eq!(f.wheel(x, y, 1.0), Event::Changed(H));
    assert_eq!(f.number(H), 601);
    // 越界的编号不留下痕迹；换内容时全部恢复启用
    f.set_field_enabled(99, false);
    assert!(f.off.is_empty());
    f.set_field_enabled(W, false);
    f.replace("新", vec![Field::number("宽度", 1, 9999, 5, "px")]);
    assert!(f.off.is_empty());
}

#[test]
fn focus_starts_on_something_to_edit_else_on_the_primary_button_and_never_on_cancel() {
    // 有可编辑的控件：落在第一个上，按钮不抢先
    let f = sample();
    assert_eq!(f.focus, Some(Focus { field: W, sub: 0 }));

    // 只有按钮：落在主按钮上，Enter 就是“确定”，而不是排在前面的次要按钮
    let mut done = Form::new(
        "完成",
        vec![
            Field::text("成功 3 张"),
            Field::buttons(vec![
                Button::new("reveal", "打开输出位置", Role::Normal),
                Button::new("close", "关闭", Role::Primary),
            ]),
        ],
    );
    assert_eq!(done.focus, Some(Focus { field: 1, sub: 1 }));
    assert_eq!(press(&mut done, Key::Enter), Event::Button("close"));
    // 主按钮暂时用不了：焦点不会改落到次要按钮上
    done.set_enabled("close", false);
    assert_eq!(done.focus, None);
    assert_eq!(press(&mut done, Key::Enter), Event::None);

    // 只有“取消”：焦点先不落，不会因为多按了一下 Enter（或按键重复）就取消；Tab 之后才落上去
    let mut busy = Form::new(
        "进行中",
        vec![
            Field::progress("0%"),
            Field::buttons(vec![Button::new("cancel", "取消转换", Role::Cancel)]),
        ],
    );
    assert_eq!(busy.focus, None);
    assert_eq!(press(&mut busy, Key::Enter), Event::None);
    assert_eq!(press(&mut busy, Key::Tab), Event::None);
    assert_eq!(busy.focus, Some(Focus { field: 1, sub: 0 }));
    assert_eq!(press(&mut busy, Key::Enter), Event::Button("cancel"));
}

#[test]
fn formats_read_naturally() {
    assert_eq!(Fmt::Signed.format(0.0), "0");
    assert_eq!(Fmt::Signed.format(12.4), "+12");
    assert_eq!(Fmt::Signed.format(-3.0), "-3");
    assert_eq!(Fmt::Fixed(2).format(1.0), "1.00");
    assert_eq!(Fmt::Fixed(2).format(-0.001), "0.00", "不显示 -0.00");
    assert_eq!(Fmt::Percent.format(49.6), "50%");
    assert_eq!(Fmt::Degrees.format(-90.0), "-90°");
    assert_eq!(Fmt::Int.format(2.5), "3");
}

#[test]
fn a_hue_reads_in_degrees_like_any_other_angle() {
    assert_eq!(Fmt::Hue.format(0.0), "0°");
    assert_eq!(Fmt::Hue.format(119.6), "120°");
    assert_eq!(Fmt::Hue.format(360.0), "360°");
}

#[test]
fn colour_steps_read_as_powers_of_two_with_everything_above_as_full_colour() {
    let said: Vec<String> = (1..=9).map(|v| Fmt::Colors.format(f64::from(v))).collect();
    assert_eq!(
        said,
        ["2 色", "4 色", "8 色", "16 色", "32 色", "64 色", "128 色", "256 色", "全彩"]
    );
    // 越界也有个说法，不会溢出
    assert_eq!(Fmt::Colors.format(0.0), "全彩");
    assert_eq!(Fmt::Colors.format(40.0), "全彩");
}

#[test]
fn a_number_box_can_say_something_instead_of_zero() {
    let limit = || {
        Form::new(
            "上限",
            vec![
                Field::number("大小上限", 0, 5000, 0, "KB").with_zero("不限"),
                Field::number("宽度", 0, 5000, 0, "px"),
            ],
        )
    };
    let shown = |f: &Form, i: usize| match f.field(i) {
        Some(Field::Number(n)) => (n.shown(), n.shows_zero()),
        _ => panic!("第 {i} 项不是数字框"),
    };
    let mut f = limit();
    assert_eq!(shown(&f, 0), ("不限".to_string(), true));
    assert_eq!(
        shown(&f, 1),
        ("0".to_string(), false),
        "没要求改写的照常写 0"
    );
    // 输入时是真的数字；输入完又变回话（值是 0 时）
    assert_eq!(press(&mut f, Key::Char('2')), Event::Changed(0));
    assert_eq!(shown(&f, 0), ("2".to_string(), false));
    assert_eq!(press(&mut f, Key::Char('0')), Event::Changed(0));
    assert_eq!(press(&mut f, Key::Char('0')), Event::Changed(0));
    assert_eq!(f.number(0), 200);
    press(&mut f, Key::Tab);
    assert_eq!(shown(&f, 0), ("200".to_string(), false));
    // 方向键把它调回 0：又写成“不限”
    f.focus = Some(Focus { field: 0, sub: 0 });
    f.set_number(0, 1);
    assert_eq!(press(&mut f, Key::Down), Event::Changed(0));
    assert_eq!(f.number(0), 0);
    assert_eq!(shown(&f, 0), ("不限".to_string(), true));
    // 框里写着“不限”时按退格：改的是数字 0，而不是把“不限”二字当成要删的内容
    press(&mut f, Key::Backspace);
    assert_eq!(f.number(0), 0);
    assert_eq!(shown(&f, 0).0, "", "删空了，等着输入");
    // 什么也没输就离开：回到“不限”
    press(&mut f, Key::Tab);
    assert_eq!(shown(&f, 0), ("不限".to_string(), true));
    // 别的字段不受影响
    assert!(Field::text("x").with_zero("不限") == Field::text("x"));
}
