use super::layout::{
    button_rects, choice_cells, input_box, input_text, list_item, number_box, slider_parts,
    slider_span,
};
use super::*;
use crate::i18n::{with_lang, Lang};
use crate::ui::canvas::Canvas;
use crate::ui::text::Text;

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
fn a_centered_panel_sits_in_the_middle_of_the_window_until_it_is_dragged() {
    let mut f = sample();
    f.set_centered(true);
    f.layout(900, 700, 14);
    let r = f.rect();
    assert_eq!(r.x, (900 - r.w) / 2, "水平居中：{r:?}");
    assert_eq!(r.y, (700 - r.h) / 2, "垂直居中：{r:?}");
    // 窗口的大小变了，仍在正中
    f.layout(1400, 900, 14);
    assert_eq!(f.rect().x, (1400 - f.rect().w) / 2);
    assert_eq!(f.rect().y, (900 - f.rect().h) / 2);
    // 窗口比面板小：贴着左上角，不出现负坐标
    f.layout(100, 100, 14);
    assert_eq!((f.rect().x, f.rect().y), (0, 0));
    // 拖过之后保持用户放的位置，换成居中也不再回去
    f.layout(900, 700, 14);
    let before = f.rect();
    let (tx, ty) = (before.x + 20, before.y + 4);
    f.mouse_down(tx, ty);
    f.mouse_move(tx - 100, ty + 30);
    f.mouse_up(tx - 100, ty + 30);
    f.layout(900, 700, 14);
    assert_eq!(f.rect().x, before.x - 100);
    f.set_centered(false);
    assert_eq!(f.rect().x, before.x - 100, "拖过的位置不受居中与否影响");
    // 没拖过的：居中与靠右只差在水平方向
    let mut a = sample();
    a.set_centered(true);
    a.layout(900, 700, 14);
    let mut b = sample();
    b.set_centered(false);
    b.layout(900, 700, 14);
    assert!(a.rect().x < b.rect().x);
    assert_eq!(a.rect().y, b.rect().y);
    assert_eq!(a.rect().w, b.rect().w);
}

#[test]
fn a_compact_form_has_smaller_type_and_tighter_rows() {
    let normal = Metrics::new(14);
    let compact = Metrics::compact(14);
    assert!(compact.em < normal.em, "字小一些");
    for (name, tight, loose) in [
        ("pad", compact.pad, normal.pad),
        ("title_h", compact.title_h, normal.title_h),
        ("row", compact.row, normal.row),
        ("line", compact.line, normal.line),
        ("item", compact.item, normal.item),
        ("button_h", compact.button_h, normal.button_h),
        ("gap", compact.gap, normal.gap),
        ("label_w", compact.label_w, normal.label_w),
        ("margin", compact.margin, normal.margin),
    ] {
        assert!(
            tight < loose,
            "{name}：紧凑的 {tight} 该比普通的 {loose} 小"
        );
    }
    // 小到不能再小：字号 10 像素封底，行高仍装得下一行字
    let tiny = Metrics::compact(8);
    assert_eq!(tiny.em, 10);
    assert!(tiny.item >= tiny.em && tiny.row >= tiny.em && tiny.line >= tiny.em);
    // 字号加倍，各项也加倍
    let big = Metrics::compact(28);
    assert!((big.row - 2 * compact.row).abs() <= 2);

    // 同样的字段，紧凑的面板更矮；宽度按紧凑之后的字号算
    let mut a = sample();
    a.layout(1200, 900, 14);
    let mut b = sample();
    b.set_compact(true);
    b.layout(1200, 900, 14);
    assert!(b.rect().h < a.rect().h);
    b.set_width(40.0);
    assert_eq!(b.rect().w, compact.em * 40);
    // 换回普通排布：恢复原样
    b.set_compact(false);
    b.set_width(layout::PANEL_EM);
    assert_eq!(b.rect(), a.rect());
}

#[test]
fn a_compact_form_still_works_with_keys_and_the_pointer() {
    let mut f = sample();
    f.set_compact(true);
    f.layout(900, 700, 14);
    // 指针在滑块那一行上滚一下：值跟着变
    let (x, y) = center(&f, BRIGHT);
    assert_eq!(f.wheel(x, y, 1.0), Event::Changed(BRIGHT));
    assert_eq!(f.slider(BRIGHT), 1.0);
    // 行都在面板里，从上到下互不重叠
    let r = f.rect();
    for w in f.rows.windows(2) {
        assert_eq!(w[0].bottom(), w[1].y);
    }
    assert!(f
        .rows
        .iter()
        .all(|row| row.x >= r.x && row.right() <= r.right() && row.bottom() <= r.bottom()));
    // 键盘照旧
    assert_eq!(press(&mut f, Key::Tab), Event::None);
}

#[test]
fn a_compact_form_paints_inside_its_panel() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = sample();
    f.set_compact(true);
    f.layout(900, 700, 14);
    let mut buf = vec![0xFF00_0000u32; 900 * 700];
    f.draw(&mut Canvas::new(&mut buf, 900, 700), &mut text, 14);
    assert!(buf.iter().any(|&px| px != 0xFF00_0000), "画出了东西");
    let panel = f.rect();
    let stray = buf
        .iter()
        .enumerate()
        .filter(|(i, px)| {
            !panel.contains((i % 900) as i32, (i / 900) as i32) && **px != 0xFF00_0000
        })
        .count();
    assert_eq!(stray, 0, "面板外画了东西");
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
    f.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.focus.map(|x| x.field), Some(W));
    f.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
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
    assert_eq!(
        f.key(
            Key::Up,
            Mods {
                shift: true,
                ..Mods::default()
            }
        ),
        Event::Changed(W)
    );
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
    f.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    f.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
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
fn a_hidden_field_takes_no_room_and_focus_and_the_mouse_pass_over_it() {
    let mut f = sample();
    let before = f.rect();
    let height = f.rows[H].h;
    assert!(height > 0);
    f.set_field_hidden(H, true);
    assert!(f.is_hidden(H) && !f.is_hidden(W));
    // 它的行高是 0：面板矮了一行，后面的行挤上来，各行之间没有空隙
    assert_eq!(f.rows[H].h, 0);
    assert_eq!(f.rect().h, before.h - height);
    assert_eq!(f.rows[KEEP].y, f.rows[W].bottom());
    for pair in f.rows.windows(2) {
        assert_eq!(pair[0].bottom(), pair[1].y);
    }
    // 面板变矮，左上角留在原处：不按窗口重新居中，点着的那一行才不会跟着跳
    assert_eq!((f.rect().x, f.rect().y), (before.x, before.y));
    // Tab 绕开它，往回走也绕开
    press(&mut f, Key::Tab);
    assert_eq!(f.focus.map(|k| k.field), Some(KEEP));
    f.key(
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.focus.map(|k| k.field), Some(W));
    // 它原来的位置现在是下一行：点下去点到的是下一行，不是它
    let (x, y) = (f.rows[KEEP].x + 4, f.rows[KEEP].y + f.rows[KEEP].h / 2);
    f.mouse_move(x, y);
    assert_eq!(f.hover.map(|k| k.field), Some(KEEP));
    // 值照旧留着，从外面也改得动
    assert_eq!(f.number(H), 600);
    f.set_number(H, 700);
    assert_eq!(f.number(H), 700);
    // 再显示出来：一切回到原样
    f.set_field_hidden(H, false);
    assert!(!f.is_hidden(H));
    assert_eq!(f.rows[H].h, height);
    assert_eq!(f.rect().h, before.h);
    assert_eq!(f.number(H), 700);
    press(&mut f, Key::Tab);
    assert_eq!(f.focus.map(|k| k.field), Some(H));
}

#[test]
fn hiding_the_field_under_the_keyboard_moves_the_focus_on_and_changes_nothing_twice() {
    let mut f = sample();
    press(&mut f, Key::Tab);
    assert_eq!(f.focus.map(|k| k.field), Some(H));
    f.set_field_hidden(H, true);
    assert_ne!(f.focus.map(|k| k.field), Some(H));
    assert!(f.focus.is_some(), "焦点落到了别的可操作的东西上");
    // 同样的状态再设一次：不动面板，也不再钉位置
    let rect = f.rect();
    f.set_field_hidden(H, true);
    assert_eq!(f.rect(), rect);
    f.set_field_hidden(H, false);
    f.set_field_hidden(H, false);
    // 越界的编号不留下痕迹
    f.set_field_hidden(99, true);
    assert!(f.hidden.is_empty());
}

#[test]
fn a_form_not_laid_out_yet_has_no_place_to_hold_on_to() {
    let mut f = Form::new(
        "刚建好",
        vec![
            Field::number("宽度", 1, 9999, 800, "px"),
            Field::number("高度", 1, 9999, 600, "px"),
            Field::buttons(vec![Button::new("ok", "应用", Role::Primary)]),
        ],
    );
    f.set_field_hidden(1, true);
    assert_eq!(f.moved, None, "还没按窗口排过版，没有原处可言");
    // 排版时照常摆：窗口里上下居中
    f.layout(900, 700, 14);
    assert_eq!(f.rect().y, (700 - f.rect().h) / 2);
    // 拖过的、钉在一列里的、停靠的，不另外钉
    let mut docked = sample();
    docked.set_dock(10.0);
    docked.set_field_hidden(H, true);
    assert_eq!(docked.moved, None);
    let mut column = sample();
    column.set_column(Some(Rect::new(500, 0, 300, 700)));
    column.set_field_hidden(H, true);
    assert_eq!(column.moved, None);
}

#[test]
fn replacing_the_content_shows_everything_again_and_replacing_the_tail_keeps_the_front() {
    let mut f = sample();
    f.set_field_hidden(H, true);
    f.set_field_hidden(EFFECT, true);
    // 只换后半截：前面的隐藏照旧，换掉的部分里的不留
    f.replace_after(EFFECT, vec![Field::check("新的", false)]);
    assert!(f.is_hidden(H) && !f.is_hidden(EFFECT));
    // 整个换掉：都回来
    f.replace("新", vec![Field::number("宽度", 1, 9999, 5, "px")]);
    assert!(f.hidden.is_empty());
}

#[test]
fn a_hidden_field_is_drawn_exactly_like_a_missing_one() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let fields = |with_slider: bool| {
        let mut fields = vec![Field::text("说明")];
        if with_slider {
            fields.push(Field::slider("亮度", -100.0, 100.0, 1.0, 20.0, Fmt::Signed));
        }
        fields.push(Field::check("保持比例", true));
        fields.push(Field::buttons(vec![
            Button::new("ok", "应用", Role::Primary),
            Button::new("cancel", "取消", Role::Cancel),
        ]));
        fields
    };
    let mut hidden = Form::new("缩放", fields(true));
    hidden.set_field_hidden(1, true);
    hidden.layout(900, 700, 14);
    let mut missing = Form::new("缩放", fields(false));
    missing.layout(900, 700, 14);
    assert_eq!(hidden.rect(), missing.rect());
    assert!(
        paint(&hidden, &mut text, 900, 700) == paint(&missing, &mut text, 900, 700),
        "藏起来的字段连一个像素也不该画"
    );
}

/// 一个复选框、一块说明文字、一排按钮：说明文字是第 1 个字段。
fn with_a_note() -> Form {
    let mut f = Form::new(
        "说明",
        vec![
            Field::check("保持比例", true),
            Field::text(""),
            Field::buttons(vec![Button::new("ok", "应用", Role::Primary)]),
        ],
    );
    f.layout(900, 700, 14);
    f
}

#[test]
fn reserved_lines_stop_a_note_from_shrinking_but_never_cut_it() {
    let mut f = with_a_note();
    let line = f.rows[1].h;
    assert!(line > 0, "空着的说明也占一行");
    let small = f.rect().h;
    f.reserve_lines(1, 3);
    assert_eq!(f.rows[1].h, 3 * line);
    let reserved = f.rect().h;
    assert_eq!(reserved, small + 2 * line);
    // 说明写多少，高度都不变（写得下的话）
    for note in ["", "一句话", "第一行\n第二行", "一\n二\n三"] {
        f.set_text(1, note);
        f.relayout();
        assert_eq!(f.rect().h, reserved, "{note:?}");
    }
    // 写得超出预留的行数：照常撑高，一行不截
    f.set_text(1, "一\n二\n三\n四\n五");
    f.relayout();
    assert_eq!(f.rows[1].h, 5 * line);
    // 预留可以改；越界的编号不留下痕迹
    f.reserve_lines(1, 1);
    f.set_text(1, "");
    f.relayout();
    assert_eq!(f.rect().h, small);
    f.reserve_lines(99, 4);
    assert_eq!(f.reserved, vec![(1, 1)]);
    // 隐藏的字段不占地方，预留也不例外
    f.reserve_lines(1, 3);
    f.set_field_hidden(1, true);
    assert_eq!(f.rows[1].h, 0);
}

#[test]
fn replacing_the_content_drops_the_reserved_lines_and_replacing_the_tail_keeps_the_front() {
    let mut f = with_a_note();
    f.reserve_lines(0, 2);
    f.reserve_lines(1, 3);
    f.replace_after(1, vec![Field::text("新的")]);
    assert_eq!(
        f.reserved,
        vec![(0, 2)],
        "前面的预留留着，换掉的部分里的不留"
    );
    f.replace("新", vec![Field::text("新的")]);
    assert!(f.reserved.is_empty());
}

#[test]
fn the_pointer_is_followed_over_every_field_even_one_that_is_off() {
    let mut f = sample();
    assert_eq!(f.pointed(), None);
    // 压在哪一行，就是哪一行
    let (x, y) = center(&f, BRIGHT);
    f.mouse_move(x, y);
    assert_eq!(f.pointed(), Some(BRIGHT));
    // 停用的字段没有悬停高亮，指针照样落在它上面
    f.set_field_enabled(H, false);
    let (x, y) = center(&f, H);
    f.mouse_move(x, y);
    assert_eq!(f.hover, None);
    assert_eq!(f.pointed(), Some(H));
    // 隐藏的字段高是 0，压不着；它让出来的地方是下一行
    f.set_field_hidden(H, true);
    f.mouse_move(x, y);
    assert_eq!(f.pointed(), Some(KEEP));
    // 面板的标题、面板之外都不是字段
    f.mouse_move(f.rect().x + 4, f.rect().y + 2);
    assert_eq!(f.pointed(), None);
    f.mouse_move(5, 5);
    assert_eq!(f.pointed(), None);
    // 指针离开
    let (x, y) = center(&f, BRIGHT);
    f.mouse_move(x, y);
    assert_eq!(f.pointed(), Some(BRIGHT));
    f.mouse_leave();
    assert_eq!(f.pointed(), None);
    // 换内容就忘掉
    f.mouse_move(x, y);
    f.replace("新", vec![Field::number("宽度", 1, 9999, 5, "px")]);
    assert_eq!(f.pointed(), None);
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
    assert_eq!(Fmt::Angle.format(12.5), "12.5°");
    assert_eq!(Fmt::Angle.format(-3.0), "-3.0°");
    assert_eq!(Fmt::Angle.format(0.0), "0.0°");
    assert_eq!(Fmt::Angle.format(-0.01), "0.0°", "不显示 -0.0°");
    assert_eq!(Fmt::Angle.format(45.04), "45.0°");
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
fn colour_steps_read_in_english_as_bare_numbers_because_the_label_says_colors() {
    with_lang(Lang::En, || {
        let said: Vec<String> = (1..=9).map(|v| Fmt::Colors.format(f64::from(v))).collect();
        assert_eq!(
            said,
            ["2", "4", "8", "16", "32", "64", "128", "256", "Full"]
        );
        assert_eq!(Fmt::Colors.format(40.0), "Full");
    });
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

// ───────────── 文字框 ─────────────

const NOTE: usize = 0;
const SWITCH: usize = 1;

/// 一个文字框（至多 12 个字符）加一个复选框、两个按钮。
fn note_form(text: &str) -> Form {
    let mut f = Form::new(
        "另存为",
        vec![
            Field::input("注释", text, 12).with_hint("没有注释"),
            Field::check("保留", true),
            Field::buttons(vec![
                Button::new("ok", "保存", Role::Primary),
                Button::new("cancel", "取消", Role::Cancel),
            ]),
        ],
    );
    f.layout(900, 700, 14);
    f
}

/// 文字框里的（文字，光标位置）。
fn note_state(f: &Form) -> (String, usize) {
    match f.field(NOTE) {
        Some(Field::Input(t)) => (t.text().to_string(), t.caret()),
        _ => panic!("第 {NOTE} 项不是文字框"),
    }
}

fn chord(ctrl: bool, alt: bool) -> Mods {
    Mods {
        ctrl,
        alt,
        ..Mods::default()
    }
}

#[test]
fn a_text_box_takes_typing_and_reports_every_change() {
    let mut f = note_form("");
    assert!(f.wants_text(), "文字框排在最前，焦点一开始就在它上面");
    assert_eq!(type_str(&mut f, "ab"), Event::Changed(NOTE));
    assert_eq!(press(&mut f, Key::Space), Event::Changed(NOTE));
    assert_eq!(press(&mut f, Key::Char('好')), Event::Changed(NOTE));
    assert_eq!(note_state(&f), ("ab 好".to_string(), 4));
    assert_eq!(f.input(NOTE), "ab 好");
    // 光标走来走去不算改了文字，一行文字也没有上下
    for key in [
        Key::Left,
        Key::Home,
        Key::Right,
        Key::End,
        Key::Up,
        Key::Down,
        Key::PageUp,
        Key::PageDown,
    ] {
        assert_eq!(press(&mut f, key), Event::None, "{key:?}");
    }
    assert_eq!(note_state(&f).1, 4);
    // 在中间改：先 Delete 再退格
    press(&mut f, Key::Home);
    press(&mut f, Key::Right);
    assert_eq!(press(&mut f, Key::Delete), Event::Changed(NOTE));
    assert_eq!(press(&mut f, Key::Backspace), Event::Changed(NOTE));
    assert_eq!(note_state(&f), (" 好".to_string(), 0));
    // 到头了再删：什么也没变，也就没有事件
    assert_eq!(press(&mut f, Key::Backspace), Event::None);
    press(&mut f, Key::End);
    assert_eq!(press(&mut f, Key::Delete), Event::None);
}

#[test]
fn enter_and_escape_still_apply_and_cancel_from_inside_a_text_box() {
    let mut f = note_form("原来的");
    assert_eq!(press(&mut f, Key::Enter), Event::Button("ok"));
    assert_eq!(press(&mut f, Key::Escape), Event::Button("cancel"));
    assert_eq!(f.input(NOTE), "原来的", "按键不改文字");
    // Tab 离开文字框：这时不再要输入法
    assert!(f.wants_text());
    press(&mut f, Key::Tab);
    assert!(!f.wants_text());
    assert_eq!(f.focus.map(|x| x.field), Some(SWITCH));
    // 打的字落不进别的控件，输入法交来的字也一样
    assert_eq!(press(&mut f, Key::Char('x')), Event::None);
    assert_eq!(f.insert_text("字"), Event::None);
    assert_eq!(f.input(NOTE), "原来的");
}

#[test]
fn ctrl_a_selects_everything_but_other_shortcuts_type_nothing() {
    let mut f = note_form("海边");
    assert_eq!(f.key(Key::Char('a'), chord(true, false)), Event::None);
    assert_eq!(press(&mut f, Key::Char('x')), Event::Changed(NOTE));
    assert_eq!(f.input(NOTE), "x", "全选之后打字，顶掉所有的字");
    // 带着 Ctrl 或 Alt 的字母与空格是快捷键，不是在打字
    for mods in [chord(true, false), chord(false, true)] {
        assert_eq!(f.key(Key::Char('b'), mods), Event::None);
        assert_eq!(f.key(Key::Space, mods), Event::None);
    }
    assert_eq!(f.input(NOTE), "x");
    // 大写的 A 也算
    assert_eq!(f.key(Key::Char('A'), chord(true, false)), Event::None);
    press(&mut f, Key::Backspace);
    assert_eq!(f.input(NOTE), "");
    // Alt+A 不是全选
    press(&mut f, Key::Char('k'));
    f.key(Key::Char('a'), chord(false, true));
    press(&mut f, Key::Char('m'));
    assert_eq!(f.input(NOTE), "km");
}

#[test]
fn shift_selects_and_typing_replaces_the_selection() {
    let mut f = note_form("海边的日落");
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    f.key(Key::Left, shift);
    f.key(Key::Left, shift);
    assert_eq!(press(&mut f, Key::Char('晚')), Event::Changed(NOTE));
    assert_eq!(note_state(&f), ("海边的晚".to_string(), 4));
    f.key(Key::Home, shift);
    assert_eq!(press(&mut f, Key::Delete), Event::Changed(NOTE));
    assert_eq!(note_state(&f), (String::new(), 0));
}

#[test]
fn a_text_box_never_holds_more_than_its_capacity() {
    let mut f = note_form("");
    assert_eq!(type_str(&mut f, "0123456789abcdef"), Event::Changed(NOTE));
    assert_eq!(f.input(NOTE), "0123456789ab");
    assert_eq!(
        press(&mut f, Key::Char('z')),
        Event::None,
        "满了，再打不算改动"
    );
    // 起始内容与整段贴进来的也一样截断
    assert_eq!(
        note_form("一二三四五六七八九十十一十二十三")
            .input(NOTE)
            .chars()
            .count(),
        12
    );
    press(&mut f, Key::Home);
    assert_eq!(f.insert_text("甲乙"), Event::None);
    press(&mut f, Key::End);
    press(&mut f, Key::Backspace);
    assert_eq!(f.insert_text("甲乙丙"), Event::Changed(NOTE));
    assert_eq!(f.input(NOTE), "0123456789a甲");
}

#[test]
fn the_input_method_composes_apart_and_commits_into_the_text() {
    let preedit = |f: &Form| match f.field(NOTE) {
        Some(Field::Input(t)) => t.preedit().to_string(),
        _ => panic!(),
    };
    let mut f = note_form("日落");
    // 打拼音的时候：显示在光标处，还不算正文
    assert_eq!(f.set_preedit("hai"), Event::None);
    assert_eq!(preedit(&f), "hai");
    assert_eq!(f.input(NOTE), "日落");
    assert_eq!(f.set_preedit("haibian"), Event::None);
    // 选定了词：定稿的写进正文，没定稿的收起
    assert_eq!(f.insert_text("海边"), Event::Changed(NOTE));
    assert_eq!(note_state(&f), ("日落海边".to_string(), 4));
    assert_eq!(preedit(&f), "");
    // 打到一半取消
    f.set_preedit("x");
    assert_eq!(f.set_preedit(""), Event::None);
    assert_eq!(preedit(&f), "");
    assert_eq!(f.input(NOTE), "日落海边");
    // 空的定稿什么也不改
    assert_eq!(f.insert_text(""), Event::None);
}

#[test]
fn composing_over_a_selection_replaces_it_from_the_first_keystroke() {
    let mut f = note_form("海边的日落");
    f.key(Key::Char('a'), chord(true, false));
    // 一开始打字，选中的字就让位了（正文变了，要报事件让面板重算）
    assert_eq!(f.set_preedit("r"), Event::Changed(NOTE));
    assert_eq!(f.input(NOTE), "");
    // 接着打不再有选区可顶
    assert_eq!(f.set_preedit("ri"), Event::None);
    assert_eq!(f.insert_text("日"), Event::Changed(NOTE));
    assert_eq!(f.input(NOTE), "日");
}

#[test]
fn input_method_text_goes_nowhere_unless_a_text_box_has_the_keyboard() {
    let mut f = Form::new(
        "缩放",
        vec![
            Field::number("宽度", 1, 9999, 800, "px"),
            Field::buttons(vec![Button::new("ok", "应用", Role::Primary)]),
        ],
    );
    f.layout(900, 700, 14);
    assert!(!f.wants_text());
    assert_eq!(f.insert_text("字"), Event::None);
    assert_eq!(f.set_preedit("zi"), Event::None);
    assert_eq!(f.number(0), 800);
    assert!(f.caret_rect().is_none());
}

#[test]
fn setting_a_text_box_from_outside_keeps_it_on_one_line() {
    let mut f = note_form("");
    f.set_text(NOTE, "第一行\n第二行\t完");
    assert_eq!(f.input(NOTE), "第一行 第二行 完");
    // 摆上去的字，光标在末尾
    assert_eq!(note_state(&f).1, 9);
    f.set_text(SWITCH, "改个名");
    assert_eq!(f.input(SWITCH), "", "别的字段不是文字框");
    assert_eq!(f.input(99), "");
}

#[test]
fn a_disabled_text_box_keeps_the_keyboard_and_the_input_method_away() {
    let mut f = note_form("");
    f.set_field_enabled(NOTE, false);
    assert!(!f.wants_text(), "停用的字段拿不到焦点");
    assert_eq!(f.insert_text("字"), Event::None);
    let (x, y) = center(&f, NOTE);
    assert_eq!(f.mouse_down(x, y), Event::None);
    assert!(!f.wants_text(), "点也点不进去");
    assert_eq!(f.input(NOTE), "");
    f.set_field_enabled(NOTE, true);
    f.mouse_down(x, y);
    assert!(f.wants_text());
}

/// 把 `f` 画到一块 `w`×`h` 的黑底上。
fn paint(f: &Form, text: &mut Text, w: usize, h: usize) -> Vec<u32> {
    let mut buf = vec![0xFF000000u32; w * h];
    f.draw(&mut Canvas::new(&mut buf, w, h), text, 14);
    buf
}

#[test]
fn clicking_in_the_box_puts_the_caret_between_the_characters_it_was_drawn_with() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = note_form("abcdef");
    // 没画过就不知道字在哪：点一下光标落到末尾，但文字框拿到了焦点
    f.focus = None;
    let box_ = input_box(f.rows[NOTE], &f.m);
    f.mouse_down(box_.x + 40, box_.y + 3);
    assert!(f.wants_text());
    assert_eq!(note_state(&f).1, 6);
    // 画一遍之后，点在哪光标就落在哪个字符边界上
    paint(&f, &mut text, 900, 700);
    let left = box_.x + f.m.em * 6 / 10;
    let mut edge = |k: usize| left + text.width(&"abcdef"[..k], 14);
    for k in [0, 1, 3, 5, 6] {
        f.mouse_down(edge(k), box_.y + box_.h / 2);
        assert_eq!(note_state(&f).1, k, "点在第 {k} 个字符边界上");
    }
    // 偏一点点，落到更近的那一边
    f.mouse_down(edge(3) + 1, box_.y + 3);
    assert_eq!(note_state(&f).1, 3);
    f.mouse_down(edge(3) - 1, box_.y + 3);
    assert_eq!(note_state(&f).1, 3);
    // 光标放到 1；焦点离开后点一下标签：只是把焦点要回来，光标不动
    f.mouse_down(edge(1), box_.y + 3);
    assert_eq!(note_state(&f).1, 1);
    f.focus = None;
    f.mouse_down(f.rows[NOTE].x + 2, box_.y + 3);
    assert!(f.wants_text());
    assert_eq!(note_state(&f).1, 1);
}

#[test]
fn the_caret_stays_inside_the_box_however_long_the_text_gets() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = Form::new("另存为", vec![Field::input("注释", &"海".repeat(80), 200)]);
    f.layout(900, 700, 14);
    let box_ = input_box(f.rows[0], &f.m);
    let inside = |f: &Form| {
        let r = f
            .caret_rect()
            .expect("焦点在文字框上，画过之后就有光标的位置");
        assert!(
            r.x >= box_.x
                && r.right() <= box_.right()
                && r.y >= box_.y
                && r.bottom() <= box_.bottom(),
            "光标 {r:?} 跑出了框 {box_:?}"
        );
        r.x
    };
    assert!(f.caret_rect().is_none(), "还没画过，不知道光标在哪");
    paint(&f, &mut text, 900, 700);
    let at_end = inside(&f);
    f.key(Key::Home, Mods::default());
    paint(&f, &mut text, 900, 700);
    let at_start = inside(&f);
    assert!(
        at_start < at_end,
        "从末尾回到开头，光标向左：{at_end} → {at_start}"
    );
    // 一步一步走过去，每一步光标都在框里
    for _ in 0..80 {
        f.key(Key::Right, Mods::default());
        paint(&f, &mut text, 900, 700);
        inside(&f);
    }
    // 输入法编辑中的一长串也一样，光标跟在它后面
    f.set_preedit(&"zhong wen ".repeat(10));
    paint(&f, &mut text, 900, 700);
    inside(&f);
}

#[test]
fn an_empty_box_shows_its_hint_until_there_is_something_to_show() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let plain = |content: &str| {
        let mut f = Form::new("t", vec![Field::input("注释", content, 12)]);
        f.layout(400, 300, 14);
        f
    };
    let hinted = |content: &str| {
        let mut f = Form::new(
            "t",
            vec![Field::input("注释", content, 12).with_hint("没有注释")],
        );
        f.layout(400, 300, 14);
        f
    };
    let draw = |f: &Form, text: &mut Text| paint(f, text, 400, 300);
    assert_ne!(
        draw(&plain(""), &mut text),
        draw(&hinted(""), &mut text),
        "空着的框里要有提示"
    );
    assert_eq!(
        draw(&plain("x"), &mut text),
        draw(&hinted("x"), &mut text),
        "有字了就不再提示"
    );
    // 提示只画在框里
    let (a, b) = (draw(&plain(""), &mut text), draw(&hinted(""), &mut text));
    let f = hinted("");
    let inner = input_box(f.rows[0], &f.m);
    for y in 0..300 {
        for x in 0..400 {
            if a[y as usize * 400 + x as usize] != b[y as usize * 400 + x as usize] {
                assert!(inner.contains(x, y), "({x},{y}) 在框外");
            }
        }
    }
}

#[test]
fn the_selection_and_the_composition_are_visible_in_the_picture() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = note_form("海边的日落");
    let plain = paint(&f, &mut text, 900, 700);
    f.key(Key::Char('a'), chord(true, false));
    let selected = paint(&f, &mut text, 900, 700);
    assert_ne!(plain, selected, "选中了，画面要变");
    f.key(Key::End, Mods::default());
    f.set_preedit("wan");
    let composing = paint(&f, &mut text, 900, 700);
    assert_ne!(plain, composing, "输入法里的字要画出来");
    f.insert_text("晚");
    let committed = paint(&f, &mut text, 900, 700);
    assert_ne!(composing, committed);
    // 画完这一遍，光标位置是焦点在文字框上时才有的
    assert!(f.caret_rect().is_some());
    press(&mut f, Key::Tab);
    paint(&f, &mut text, 900, 700);
    assert!(f.caret_rect().is_none(), "焦点离开了，候选框不该再跟着它");
}

// ───────────── 文字框里的剪贴板与拖选 ─────────────

/// 假的剪贴板：只存一段文字，也可以让它出岔子。
#[derive(Default)]
struct FakeClip {
    text: Option<String>,
    broken: bool,
    puts: usize,
    gets: usize,
}

impl Clipboard for FakeClip {
    fn put(&mut self, text: &str) -> Result<(), String> {
        self.puts += 1;
        if self.broken {
            return Err("剪贴板坏了".into());
        }
        self.text = Some(text.to_string());
        Ok(())
    }

    fn get(&mut self) -> Result<Option<String>, String> {
        self.gets += 1;
        if self.broken {
            return Err("剪贴板坏了".into());
        }
        Ok(self.text.clone())
    }
}

fn ctrl_key(f: &mut Form, c: char, clip: &mut FakeClip) -> Result<Event, String> {
    f.key_with(Key::Char(c), chord(true, false), clip)
}

fn with_clip(text: &str) -> FakeClip {
    FakeClip {
        text: Some(text.to_string()),
        ..FakeClip::default()
    }
}

/// 从光标起往左选 `n` 个字符（按着 Shift 连按 Left）。
fn select_left(f: &mut Form, n: usize) {
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    for _ in 0..n {
        f.key(Key::Left, shift);
    }
}

fn note_selection(f: &Form) -> Option<(usize, usize)> {
    match f.field(NOTE) {
        Some(Field::Input(t)) => t.selection(),
        _ => panic!("第 {NOTE} 项不是文字框"),
    }
}

#[test]
fn ctrl_c_copies_the_selection_and_leaves_the_text_alone() {
    let mut f = note_form("海边的日落");
    let mut clip = with_clip("旧的");
    // 没有选区：什么也不放，剪贴板里原来的还在
    assert_eq!(ctrl_key(&mut f, 'c', &mut clip), Ok(Event::None));
    assert_eq!((clip.puts, clip.text.as_deref()), (0, Some("旧的")));
    // 选中“日落”
    select_left(&mut f, 2);
    assert_eq!(ctrl_key(&mut f, 'c', &mut clip), Ok(Event::None));
    assert_eq!(clip.text.as_deref(), Some("日落"));
    assert_eq!(f.input(NOTE), "海边的日落", "复制不改文字");
    assert_eq!(note_selection(&f), Some((3, 5)), "选区也还在");
    // 大写字母与 Shift 一起按也一样
    clip.text = None;
    let mods = Mods {
        shift: true,
        ctrl: true,
        alt: false,
    };
    assert_eq!(f.key_with(Key::Char('C'), mods, &mut clip), Ok(Event::None));
    assert_eq!(clip.text.as_deref(), Some("日落"));
}

#[test]
fn ctrl_x_cuts_the_selection_out_and_reports_the_change() {
    let mut f = note_form("海边的日落");
    let mut clip = with_clip("旧的");
    assert_eq!(ctrl_key(&mut f, 'x', &mut clip), Ok(Event::None));
    assert_eq!(
        (clip.puts, f.input(NOTE)),
        (0, "海边的日落"),
        "没有选区：什么也不做"
    );
    select_left(&mut f, 2);
    assert_eq!(ctrl_key(&mut f, 'x', &mut clip), Ok(Event::Changed(NOTE)));
    assert_eq!(clip.text.as_deref(), Some("日落"));
    assert_eq!(note_state(&f), ("海边的".to_string(), 3));
    assert_eq!(note_selection(&f), None);
    // 全选再剪：框空了，剪出来的是全部
    f.key(Key::Char('a'), chord(true, false));
    assert_eq!(ctrl_key(&mut f, 'x', &mut clip), Ok(Event::Changed(NOTE)));
    assert_eq!(clip.text.as_deref(), Some("海边的"));
    assert_eq!(note_state(&f), (String::new(), 0));
}

#[test]
fn ctrl_v_pastes_at_the_caret_over_the_selection_and_within_the_capacity() {
    let mut f = note_form("海边");
    // 光标在末尾：接在后面；换行与制表符按空格算
    let mut clip = with_clip("拍于\n日落\t好");
    assert_eq!(ctrl_key(&mut f, 'v', &mut clip), Ok(Event::Changed(NOTE)));
    assert_eq!(note_state(&f), ("海边拍于 日落 好".to_string(), 9));
    assert_eq!(
        clip.text.as_deref(),
        Some("拍于\n日落\t好"),
        "粘贴不动剪贴板"
    );
    // 选中“海边”再粘贴：顶替它
    f.key(Key::Home, Mods::default());
    for _ in 0..2 {
        f.key(
            Key::Right,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
    }
    clip.text = Some("A".into());
    assert_eq!(ctrl_key(&mut f, 'v', &mut clip), Ok(Event::Changed(NOTE)));
    assert_eq!(note_state(&f), ("A拍于 日落 好".to_string(), 1));
    // 框里最多 12 个字符：装不下的尾巴丢掉
    f.key(Key::End, Mods::default());
    clip.text = Some("0123456789ABCDEF".into());
    assert_eq!(ctrl_key(&mut f, 'v', &mut clip), Ok(Event::Changed(NOTE)));
    assert_eq!(f.input(NOTE), "A拍于 日落 好0123");
    // 满了再粘：文字没变，也就没有事件
    assert_eq!(ctrl_key(&mut f, 'v', &mut clip), Ok(Event::None));
    // 大写字母与 Shift 一起按也是粘贴
    f.key(Key::Char('a'), chord(true, false));
    clip.text = Some("好".into());
    let mods = Mods {
        shift: true,
        ctrl: true,
        alt: false,
    };
    assert_eq!(
        f.key_with(Key::Char('V'), mods, &mut clip),
        Ok(Event::Changed(NOTE))
    );
    assert_eq!(f.input(NOTE), "好");
}

#[test]
fn pasting_nothing_changes_nothing() {
    let mut f = note_form("海边");
    // 剪贴板里没有文字、或者是空的
    for text in [None, Some(String::new()), Some("\u{1}\u{2}".to_string())] {
        let mut clip = FakeClip {
            text,
            ..FakeClip::default()
        };
        assert_eq!(ctrl_key(&mut f, 'v', &mut clip), Ok(Event::None));
        assert_eq!(clip.gets, 1);
        assert_eq!(f.input(NOTE), "海边");
    }
}

#[test]
fn a_broken_clipboard_is_reported_and_the_text_stays() {
    let mut f = note_form("海边");
    let mut clip = FakeClip {
        broken: true,
        text: Some("别的".into()),
        ..FakeClip::default()
    };
    f.key(Key::Char('a'), chord(true, false));
    let why = Err("剪贴板坏了".to_string());
    assert_eq!(ctrl_key(&mut f, 'c', &mut clip), why);
    assert_eq!(ctrl_key(&mut f, 'x', &mut clip), why);
    assert_eq!(ctrl_key(&mut f, 'v', &mut clip), why);
    assert_eq!(f.input(NOTE), "海边", "放不进剪贴板就不剪，读不出来就不粘");
    assert_eq!(note_selection(&f), Some((0, 2)));
}

#[test]
fn only_ctrl_alone_makes_a_clipboard_shortcut_and_only_inside_a_text_box() {
    let mut f = note_form("海边");
    let mut clip = with_clip("X");
    // Alt+V、Ctrl+Alt+V（AltGr）都不是粘贴；没有修饰键的 v 是在打字
    for mods in [chord(false, true), chord(true, true)] {
        assert_eq!(f.key_with(Key::Char('v'), mods, &mut clip), Ok(Event::None));
    }
    assert_eq!((clip.gets, f.input(NOTE)), (0, "海边"));
    assert_eq!(
        f.key_with(Key::Char('v'), Mods::default(), &mut clip),
        Ok(Event::Changed(NOTE))
    );
    assert_eq!(f.input(NOTE), "海边v");
    // Ctrl 加别的字母不碰剪贴板（Ctrl+A 照旧是全选）
    assert_eq!(ctrl_key(&mut f, 'z', &mut clip), Ok(Event::None));
    assert_eq!(ctrl_key(&mut f, 'a', &mut clip), Ok(Event::None));
    assert_eq!(note_selection(&f), Some((0, 3)));
    assert_eq!((clip.puts, clip.gets), (0, 0));
    // 焦点不在文字框上：Ctrl+C / X / V 都不做事，也不去读写剪贴板
    press(&mut f, Key::Tab);
    assert!(!f.wants_text());
    for c in ['c', 'x', 'v'] {
        assert_eq!(ctrl_key(&mut f, c, &mut clip), Ok(Event::None));
    }
    assert_eq!((clip.puts, clip.gets), (0, 0));
    assert_eq!(f.input(NOTE), "海边v");
    // 别的按键照常交给表单：Esc 取消
    assert_eq!(
        f.key_with(Key::Escape, Mods::default(), &mut clip),
        Ok(Event::Button("cancel"))
    );
}

#[test]
fn dragging_in_the_box_selects_what_the_pointer_passes_over() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = note_form("abcdef");
    paint(&f, &mut text, 900, 700);
    let box_ = input_box(f.rows[NOTE], &f.m);
    let left = box_.x + f.m.em * 6 / 10;
    let mut edge = |k: usize| left + text.width(&"abcdef"[..k], 14);
    let y = box_.y + box_.h / 2;
    f.mouse_down(edge(1), y);
    assert_eq!(note_selection(&f), None, "按下去只是放光标");
    assert!(f.captures_mouse(), "拖着选字时，指针移出面板也还归表单");
    f.mouse_move(edge(4), y);
    assert_eq!(note_selection(&f), Some((1, 4)));
    f.mouse_move(edge(2), y);
    assert_eq!(note_selection(&f), Some((1, 2)));
    // 拖到框的左边之外：一路选到开头，竖着偏多远都不影响
    f.mouse_move(left - 60, y + 200);
    assert_eq!(note_selection(&f), Some((0, 1)));
    f.mouse_up(left - 60, y + 200);
    assert!(!f.captures_mouse());
    // 松开之后鼠标再动，选区不变
    f.mouse_move(edge(5), y);
    assert_eq!(note_selection(&f), Some((0, 1)));
    // 选好的字可以复制
    let mut clip = FakeClip::default();
    assert_eq!(ctrl_key(&mut f, 'c', &mut clip), Ok(Event::None));
    assert_eq!(clip.text.as_deref(), Some("a"));
    // 按在标签上只是拿到焦点，不进入选字
    f.mouse_down(f.rows[NOTE].x + 2, y);
    assert!(!f.captures_mouse());
}

// ───────────── 老式剪贴板键、双击选词、拖选时自动滚动 ─────────────

fn shift_only() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

#[test]
fn the_old_style_clipboard_keys_copy_cut_and_paste() {
    let mut f = note_form("海边的日落");
    let mut clip = with_clip("旧的");
    let ctrl = chord(true, false);
    // Ctrl+Insert 复制选中的字，文字不动
    select_left(&mut f, 2);
    assert_eq!(f.key_with(Key::Insert, ctrl, &mut clip), Ok(Event::None));
    assert_eq!(clip.text.as_deref(), Some("日落"));
    assert_eq!(f.input(NOTE), "海边的日落");
    // Shift+Delete 剪切
    assert_eq!(
        f.key_with(Key::Delete, shift_only(), &mut clip),
        Ok(Event::Changed(NOTE))
    );
    assert_eq!(note_state(&f), ("海边的".to_string(), 3));
    // Shift+Insert 粘贴在光标处
    clip.text = Some("晚霞".into());
    assert_eq!(
        f.key_with(Key::Insert, shift_only(), &mut clip),
        Ok(Event::Changed(NOTE))
    );
    assert_eq!(note_state(&f), ("海边的晚霞".to_string(), 5));
    // 没有选区时 Ctrl+Insert、Shift+Delete 什么也不做（Shift+Delete 不是向后删一个字）
    clip.puts = 0;
    assert_eq!(f.key_with(Key::Insert, ctrl, &mut clip), Ok(Event::None));
    assert_eq!(
        f.key_with(Key::Delete, shift_only(), &mut clip),
        Ok(Event::None)
    );
    f.key(Key::Home, Mods::default());
    assert_eq!(
        f.key_with(Key::Delete, shift_only(), &mut clip),
        Ok(Event::None)
    );
    assert_eq!((clip.puts, f.input(NOTE)), (0, "海边的晚霞"));
}

#[test]
fn only_the_exact_old_style_chords_reach_the_clipboard() {
    let mut f = note_form("海边");
    let mut clip = with_clip("X");
    f.key(Key::Char('a'), chord(true, false));
    let both = Mods {
        shift: true,
        ctrl: true,
        alt: false,
    };
    let alt_shift = Mods {
        shift: true,
        ctrl: false,
        alt: true,
    };
    // 单按 Insert、Ctrl+Shift+Insert、Alt+Insert、Ctrl+Alt+Insert（AltGr）、Shift+Alt+Insert 都不碰剪贴板
    for mods in [
        Mods::default(),
        both,
        chord(false, true),
        chord(true, true),
        alt_shift,
    ] {
        assert_eq!(f.key_with(Key::Insert, mods, &mut clip), Ok(Event::None));
    }
    assert_eq!((clip.puts, clip.gets), (0, 0));
    assert_eq!(f.input(NOTE), "海边");
    assert_eq!(note_selection(&f), Some((0, 2)), "选区也没动");
    // 焦点不在文字框上：Shift+Insert 不去读剪贴板
    press(&mut f, Key::Tab);
    assert!(!f.wants_text());
    assert_eq!(
        f.key_with(Key::Insert, shift_only(), &mut clip),
        Ok(Event::None)
    );
    assert_eq!((clip.puts, clip.gets), (0, 0));
}

#[test]
fn the_insert_key_does_nothing_on_the_other_controls() {
    // 滑块、数字框、选项、复选框、列表、按钮：单按 Insert 都不起作用，也不出岔子
    let mut f = sample();
    let before: Vec<_> = (0..7).map(|i| f.field(i).cloned()).collect();
    for _ in 0..12 {
        assert_eq!(press(&mut f, Key::Insert), Event::None);
        press(&mut f, Key::Tab);
    }
    let after: Vec<_> = (0..7).map(|i| f.field(i).cloned()).collect();
    assert_eq!(before, after);
    // 带着 Shift 或 Ctrl 也一样（只有文字框里才是复制粘贴）
    let mut clip = FakeClip::default();
    for _ in 0..12 {
        for mods in [shift_only(), chord(true, false)] {
            assert_eq!(f.key_with(Key::Insert, mods, &mut clip), Ok(Event::None));
        }
        press(&mut f, Key::Tab);
    }
    assert_eq!((clip.puts, clip.gets), (0, 0));
}

#[test]
fn a_double_click_in_the_box_selects_a_word_and_a_triple_click_the_whole_line() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = note_form("hello world");
    paint(&f, &mut text, 900, 700);
    let box_ = input_box(f.rows[NOTE], &f.m);
    let left = box_.x + f.m.em * 6 / 10;
    let y = box_.y + box_.h / 2;
    // 第 k 个字符的中间
    let mut mid = |k: usize| {
        let s = "hello world";
        left + (text.width(&s[..k], 14) + text.width(&s[..=k], 14)) / 2
    };
    f.mouse_down_n(mid(7), y, 1);
    assert_eq!(note_state(&f).1, 7, "单击：放光标");
    assert_eq!(note_selection(&f), None);
    f.mouse_up(mid(7), y);
    f.mouse_down_n(mid(7), y, 2);
    assert_eq!(note_selection(&f), Some((6, 11)), "双击：选中 world");
    assert!(f.captures_mouse(), "双击的第二下按着不放还能拖");
    f.mouse_up(mid(7), y);
    let mut clip = FakeClip::default();
    assert_eq!(ctrl_key(&mut f, 'c', &mut clip), Ok(Event::None));
    assert_eq!(clip.text.as_deref(), Some("world"));
    f.mouse_down_n(mid(2), y, 2);
    assert_eq!(note_selection(&f), Some((0, 5)), "换个词：选中 hello");
    f.mouse_up(mid(2), y);
    f.mouse_down_n(mid(2), y, 3);
    assert_eq!(note_selection(&f), Some((0, 11)), "三击：整行");
    f.mouse_up(mid(2), y);
    // 数得再大也是整行（连数多少下由窗口那边定，这里不设上限）
    f.mouse_down_n(mid(7), y, 9);
    assert_eq!(note_selection(&f), Some((0, 11)));
    f.mouse_up(mid(7), y);
    // 在标签上连点：只是拿到焦点，不选字
    f.mouse_down_n(mid(7), y, 1);
    f.mouse_up(mid(7), y);
    f.mouse_down_n(f.rows[NOTE].x + 2, y, 2);
    assert!(!f.captures_mouse());
    assert_eq!(note_selection(&f), None);
}

#[test]
fn clicks_count_does_not_matter_to_the_other_controls() {
    let mut f = note_form("海边");
    let (x, y) = center(&f, SWITCH);
    assert!(f.checked(SWITCH));
    // 复选框每按一下切换一次，不管是连着的第几下
    f.mouse_down_n(x, y, 2);
    assert!(!f.checked(SWITCH));
    f.mouse_up(x, y);
    f.mouse_down_n(x, y, 3);
    assert!(f.checked(SWITCH));
    f.mouse_up(x, y);
}

#[test]
fn holding_the_pointer_outside_the_box_keeps_extending_the_selection() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = Form::new("另存为", vec![Field::input("注释", &"w".repeat(80), 200)]);
    f.layout(900, 700, 14);
    let inner = input_text(f.rows[0], &f.m);
    let y = inner.y + inner.h / 2;
    let em = f.m.em;
    let selection = |f: &Form| match f.field(0) {
        Some(Field::Input(t)) => t.selection(),
        _ => panic!("第 0 项不是文字框"),
    };
    let caret = |f: &Form| match f.field(0) {
        Some(Field::Input(t)) => t.caret(),
        _ => panic!("第 0 项不是文字框"),
    };
    f.key(Key::Home, Mods::default());
    paint(&f, &mut text, 900, 700);
    assert!(!f.autoscrolling(), "没在拖选");
    assert!(!f.autoscroll());
    // 在第 3 个字符边界按下，拖到框的右边缘：先选到框边，指针还在框里，不自动滚动
    let one = text.width("w", 14);
    f.mouse_down(inner.x + 3 * one, y);
    assert_eq!(caret(&f), 3);
    f.mouse_move(inner.right() - 1, y);
    let edge = caret(&f);
    assert!(edge > 3 && edge < 80, "选到了框的右边缘：{edge}");
    assert!(!f.autoscrolling());
    // 指针出了右边缘：选区先到框边，之后每一步往外多走几个字符（贴着边一步一个，远了更快）
    f.mouse_move(inner.right() + 1, y);
    assert!(f.autoscrolling());
    let mut last = caret(&f);
    assert!(f.autoscroll());
    paint(&f, &mut text, 900, 700);
    assert_eq!(caret(&f), last + 1, "贴着框边：一步一个字符");
    // 鼠标一动，选区先回到框边（框边那个字符边界），之后才数步子
    f.mouse_move(inner.right() + 3 * em, y + 500);
    last = caret(&f);
    assert!(f.autoscroll());
    assert_eq!(caret(&f), last + 4, "远出三个字号：一步四个");
    paint(&f, &mut text, 900, 700);
    f.mouse_move(inner.right() + 100 * em, y);
    last = caret(&f);
    assert!(f.autoscroll());
    assert_eq!(caret(&f), last + 8, "再远也是一步八个");
    paint(&f, &mut text, 900, 700);
    // 另一端始终留在按下的地方
    assert_eq!(selection(&f).map(|s| s.0), Some(3));
    // 一路走到末尾：走到头就不再要定时器了
    let mut steps = 0;
    while f.autoscrolling() {
        assert!(f.autoscroll());
        paint(&f, &mut text, 900, 700);
        steps += 1;
        assert!(steps < 100, "走不到头");
    }
    assert_eq!(caret(&f), 80);
    assert_eq!(selection(&f), Some((3, 80)));
    assert!(!f.autoscroll());
    // 指针拖到左边之外：选区先回到框的左边缘，再一步八个字符往回走，缩短选区，
    // 越过按下的地方后翻到另一边
    f.mouse_move(inner.x - 100 * em, y);
    assert!(f.autoscrolling());
    let start = caret(&f);
    assert!(start < 80 && start > 3 + 24, "回到了框的左边缘：{start}");
    for k in 1..=3 {
        assert!(f.autoscroll());
        paint(&f, &mut text, 900, 700);
        assert_eq!(caret(&f), start - 8 * k);
    }
    // 回到框里：不再自动滚动
    f.mouse_move(inner.x + 2 * one, y);
    assert!(!f.autoscrolling());
    assert!(!f.autoscroll());
    // 松手以后就算指针在框外也不滚了
    f.mouse_move(inner.right() + 50, y);
    assert!(f.autoscrolling());
    f.mouse_up(inner.right() + 50, y);
    assert!(!f.autoscrolling());
    assert!(!f.autoscroll());
}

#[test]
fn autoscrolling_towards_the_left_selects_back_to_the_beginning() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = Form::new("另存为", vec![Field::input("注释", &"w".repeat(80), 200)]);
    f.layout(900, 700, 14);
    let inner = input_text(f.rows[0], &f.m);
    let y = inner.y + inner.h / 2;
    let caret = |f: &Form| match f.field(0) {
        Some(Field::Input(t)) => (t.caret(), t.selection()),
        _ => panic!("第 0 项不是文字框"),
    };
    // 光标在末尾：文字滚过去了，框里是靠后的那一段
    paint(&f, &mut text, 900, 700);
    let one = text.width("w", 14);
    f.mouse_down(inner.x + 2 * one, y);
    let (start, _) = caret(&f);
    assert!(start > 30, "框里画的是靠后的一段，点在 {start}");
    f.mouse_move(inner.x - 1, y);
    assert!(f.autoscrolling());
    let mut steps = 0;
    while f.autoscrolling() {
        assert!(f.autoscroll());
        paint(&f, &mut text, 900, 700);
        steps += 1;
        assert!(steps < 100, "走不到头");
    }
    assert_eq!(caret(&f), (0, Some((0, start))));
    // 到了开头：指针还在框外，也不再有定时的活
    assert!(!f.autoscrolling());
}

#[test]
fn a_text_box_scrolls_only_when_the_caret_leaves_the_box() {
    let mut text = Text::new();
    if !text.available() {
        return;
    }
    let mut f = Form::new("另存为", vec![Field::input("注释", &"w".repeat(80), 200)]);
    f.layout(900, 700, 14);
    let first = |f: &Form| match f.field(0) {
        Some(Field::Input(t)) => t.first_shown(),
        _ => panic!("第 0 项不是文字框"),
    };
    let caret_x = |f: &Form| f.caret_rect().map(|r| r.x);
    paint(&f, &mut text, 900, 700);
    let at_end = first(&f);
    assert!(at_end > 0, "光标在末尾，文字滚过去了");
    // 光标往回走，只要还在框里，文字就不动、光标一格一格往左
    let mut x = caret_x(&f).unwrap();
    for _ in 0..5 {
        f.key(Key::Left, Mods::default());
        paint(&f, &mut text, 900, 700);
        assert_eq!(first(&f), at_end, "光标还在框里，文字不该动");
        let now = caret_x(&f).unwrap();
        assert!(now < x, "光标左移了：{x} → {now}");
        x = now;
    }
    // 一直走到出了左边缘：文字开始往右滚，光标停在左边缘
    let mut scrolled = false;
    for _ in 0..80 {
        f.key(Key::Left, Mods::default());
        paint(&f, &mut text, 900, 700);
        if first(&f) < at_end {
            scrolled = true;
            break;
        }
    }
    assert!(scrolled);
    let inner = input_text(f.rows[0], &f.m);
    assert!(
        caret_x(&f).unwrap() - inner.x < text.width("w", 14),
        "光标贴着左边缘"
    );
    // 回到开头再点一下框里：光标放在点的地方，文字不跟着跳
    f.key(Key::Home, Mods::default());
    paint(&f, &mut text, 900, 700);
    assert_eq!(first(&f), 0);
    let y = inner.y + inner.h / 2;
    f.mouse_down(inner.x + 4 * text.width("w", 14), y);
    paint(&f, &mut text, 900, 700);
    assert_eq!(first(&f), 0);
}

#[test]
fn a_rule_takes_room_and_never_takes_focus_or_clicks() {
    let mut f = Form::new(
        "t",
        vec![
            Field::check("上", false),
            Field::Rule,
            Field::check("下", false),
        ],
    );
    f.layout(900, 700, 14);
    // 两倍的空隙那么高，上下各留一点空，线画在正中
    assert_eq!(f.rows[1].h, f.m.gap * 2);
    assert_eq!(f.rows[0].bottom(), f.rows[1].y);
    assert_eq!(f.rows[1].bottom(), f.rows[2].y);
    // Tab 从上面的复选框直接到下面的，不停在分隔线上
    f.focus = Some(Focus { field: 0, sub: 0 });
    press(&mut f, Key::Tab);
    assert_eq!(f.focus.map(|x| x.field), Some(2));
    // 点在分隔线上什么也不发生：焦点不动、不触发事件
    let (x, y) = center(&f, 1);
    assert_eq!(f.mouse_down(x, y), Event::None);
    assert_eq!(f.focus.map(|x| x.field), Some(2));
    assert_eq!(f.mouse_up(x, y), Event::None);
}

/// 横条在真实窗口尺寸下的命中与事件：格子的几何、动作格的按住-松开触发。
/// （无边框条的空白拖动依赖 part_at 报对格子，这测试就是那个契约。）
#[test]
fn segments_strip_hit_and_activation() {
    use crate::ui::form::{Field, Seg};
    use crate::ui::icons::Icon;
    let icons = vec![
        Icon::Pen,
        Icon::Marker,
        Icon::LineArrow,
        Icon::ShapeGroup,
        Icon::Counter,
        Icon::Magnifier,
        Icon::Ellipse,
        Icon::Mosaic,
        Icon::TextT,
        Icon::Eraser,
    ];
    let names: Vec<String> = (0..10).map(|i| format!("t{i}")).collect();
    let main = Field::segments(
        "",
        vec![
            Seg::Icons {
                icons,
                names,
                selected: Some(0),
            },
            Seg::Sep,
            Seg::Actions {
                icons: vec![Icon::Undo, Icon::Redo],
                ids: vec!["undo", "redo"],
                names: vec!["u".into(), "r".into()],
                enabled: vec![true, false],
            },
            Seg::Sep,
            Seg::Actions {
                icons: vec![Icon::Close],
                ids: vec!["close"],
                names: vec!["c".into()],
                enabled: vec![true],
            },
        ],
    );
    let param = Field::segments(
        "",
        vec![
            Seg::SizeDots {
                values: vec![2, 4, 6, 10, 16],
                max_val: 64,
                selected: Some(1),
                names: (0..5).map(|i| format!("w{i}")).collect(),
            },
            Seg::Sep,
            Seg::Palette {
                current: 0xFFFF0000,
                current_name: "cur".into(),
                picker_open: false,
                colors: vec![0xFFFF0000; 6],
                names: (0..6).map(|i| format!("c{i}")).collect(),
                selected: Some(0),
            },
        ],
    );
    let mut form = crate::ui::form::Form::new("t", vec![main, param]);
    form.set_dock(0.0);
    let mut size = (200, 100);
    for _ in 0..8 {
        form.layout(size.0, size.1, 14);
        let (w, h) = form.min_window();
        if (w, h) == size {
            break;
        }
        size = (w, h);
    }
    // 动作格在平坦序号 10（撤销）：几何上找得到,按下-松开触发按钮事件
    let undo_at = (0..size.0)
        .flat_map(|x| (0..size.1 / 2).map(move |y| (x, y)))
        .find(|&(x, y)| form.part_at(x, y) == Some((0, 10)));
    let (x, y) = undo_at.expect("撤销格在几何上找得到");
    assert_eq!(form.mouse_down(x, y), crate::ui::form::Event::None);
    assert_eq!(form.mouse_up(x, y), crate::ui::form::Event::Button("undo"));
    // 灰着的重做格（11）：按了也没事发生
    let redo_at = (0..size.0)
        .flat_map(|x| (0..size.1 / 2).map(move |y2| (x, y2)))
        .find(|&(x, y)| form.part_at(x, y) == Some((0, 11)));
    let (x, y) = redo_at.expect("重做格在几何上找得到");
    form.mouse_down(x, y);
    assert_eq!(form.mouse_up(x, y), crate::ui::form::Event::None);
    // 互斥格（色板在第二排：5 个 SizeDots + 1 个 Current Color + 第 1 格以后是色块）：按下即选中,报 Changed
    let chip_at = (0..size.0)
        .flat_map(|x| (size.1 / 2..size.1).map(move |y3| (x, y3)))
        .find(|&(x, y)| form.part_at(x, y) == Some((1, 7)));
    let (x, y) = chip_at.expect("色板格在几何上找得到");
    assert_eq!(form.mouse_down(x, y), crate::ui::form::Event::Changed(1));
}

#[test]
fn segments_strip_keyboard_enter_wheel_and_set_field_persistence() {
    use crate::ui::form::{Event, Field, Form, Key, Mods, Seg};
    use crate::ui::icons::Icon;

    let make_main = |sel: usize| {
        Field::segments(
            "",
            vec![
                Seg::Icons {
                    icons: vec![Icon::Pen, Icon::Marker, Icon::LineArrow],
                    names: vec!["pen".into(), "marker".into(), "line".into()],
                    selected: Some(sel),
                },
                Seg::Sep,
                Seg::Actions {
                    icons: vec![Icon::Undo],
                    ids: vec!["undo"],
                    names: vec!["undo".into()],
                    enabled: vec![true],
                },
            ],
        )
    };
    let make_param = |rung: usize| {
        Field::segments(
            "",
            vec![
                Seg::SizeDots {
                    values: vec![2, 4, 6, 10, 16],
                    max_val: 64,
                    selected: Some(rung),
                    names: (0..5).map(|i| format!("width {i}")).collect(),
                },
                Seg::Sep,
                Seg::Palette {
                    current: 0xFFFF_0000,
                    current_name: "current".into(),
                    picker_open: false,
                    colors: vec![0xFFFF_0000, 0xFF00_FF00],
                    names: vec!["red".into(), "green".into()],
                    selected: Some(0),
                },
            ],
        )
    };

    let mut form = Form::new("t", vec![make_main(0), make_param(1)]);
    form.set_dock(0.0);
    let mut size = (200, 100);
    for _ in 0..8 {
        form.layout(size.0, size.1, 14);
        let (w, h) = form.min_window();
        if (w, h) == size {
            break;
        }
        size = (w, h);
    }

    // Enter activates the focused segment cell (both exclusive icons and actions).
    assert_eq!(form.key(Key::Right, Mods::default()), Event::None);
    assert_eq!(form.key(Key::Enter, Mods::default()), Event::Changed(0));
    // Rebuilding the strip via set_field preserves the keyboard cursor.
    form.set_field(0, make_main(1));
    assert_eq!(form.segments(0).unwrap().cursor, 1);
    assert_eq!(form.key(Key::Right, Mods::default()), Event::None);
    assert_eq!(form.key(Key::Right, Mods::default()), Event::None);
    assert_eq!(
        form.key(Key::Enter, Mods::default()),
        Event::Button("undo"),
        "Enter on an enabled action cell fires its button event"
    );

    // Clicking a cell on row 1 keeps focus on row 1 after set_field rebuilds it.
    let dot_at = (0..size.0)
        .flat_map(|x| (size.1 / 2..size.1).map(move |y| (x, y)))
        .find(|&(x, y)| form.part_at(x, y) == Some((1, 3)))
        .expect("dot cell exists");
    assert_eq!(form.mouse_down(dot_at.0, dot_at.1), Event::Changed(1));
    form.set_field(1, make_param(3));
    assert_eq!(form.focused(), Some(1));
    assert_eq!(form.segments(1).unwrap().cursor, 3);

    // Consecutive wheel notches over a SizeDot emit Event::Wheel targeting that exact slot.
    form.mouse_leave();
    assert_eq!(
        form.wheel(dot_at.0, dot_at.1, 1.0),
        Event::Wheel {
            field: 1,
            sub: 3,
            delta: 1,
        }
    );
    assert_eq!(
        form.wheel(dot_at.0, dot_at.1, -1.0),
        Event::Wheel {
            field: 1,
            sub: 3,
            delta: -1,
        }
    );

    // Hovering a segment cell exposes its anchor rect and localized tooltip label.
    form.mouse_move(dot_at.0, dot_at.1);
    let (tip_rect, tip_label) = form.hover_tip().expect("hovered dot exposes tooltip");
    assert!(tip_rect.contains(dot_at.0, dot_at.1));
    assert!(tip_label.contains("width"));
}
