use std::time::Duration;

use imago_raster::Bitmap;

use super::*;
use crate::codec::{Decoded, Frame};
use crate::picture;
use crate::ui::form::{Key, Mods};

fn open_for(w: usize, h: usize) -> Tool {
    open(&picture::blank(w, h))
}

/// 按一个键，并把表单给出的事件交给工具。
fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods { shift: false });
    tool.on_event(ev)
}

fn type_in(tool: &mut Tool, text: &str) {
    for c in text.chars() {
        press(tool, Key::Char(c));
    }
}

fn click(tool: &mut Tool, id: &'static str) -> Outcome {
    tool.on_event(Event::Button(id))
}

/// 直接把一条边设成 `v`，并通知工具。
fn set_side(tool: &mut Tool, side: usize, v: i64) {
    tool.form.set_number(side, v);
    tool.on_event(Event::Changed(side));
}

fn sides(tool: &Tool) -> [i64; 4] {
    [TOP, BOTTOM, LEFT, RIGHT].map(|s| tool.form.number(s))
}

fn result_text(tool: &Tool) -> String {
    match tool.form.field(RESULT) {
        Some(Field::Text(t)) => t.clone(),
        _ => panic!("结果行丢了"),
    }
}

fn ok_enabled(tool: &mut Tool) -> bool {
    // 按钮停用时点它什么也不会发生，用 Enter 试：能执行就是 Apply
    matches!(press(tool, Key::Enter), Outcome::Apply(_))
}

/// 带一个半透明像素的图。
fn translucent() -> Picture {
    Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(2, 1, vec![0xFF808080, 0x40101010], false),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    ))
}

#[test]
fn opens_with_no_margins_and_nothing_to_apply() {
    let mut tool = open_for(600, 400);
    assert_eq!(sides(&tool), [0, 0, 0, 0]);
    assert!(!tool.form.checked(EVEN));
    assert!(
        result_text(&tool).contains("上面填"),
        "{}",
        result_text(&tool)
    );
    assert!(!ok_enabled(&mut tool));
    assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
}

#[test]
fn the_default_fill_is_white_unless_the_picture_has_transparency() {
    let opaque = open_for(4, 4);
    assert_eq!(FILLS[opaque.form.selected(FILL)].1, Fill::WHITE);
    let glass = open(&translucent());
    assert_eq!(FILLS[glass.form.selected(FILL)].1, Fill::TRANSPARENT);
}

#[test]
fn typing_a_margin_gives_the_new_size_and_enables_the_button() {
    let mut tool = open_for(600, 400);
    type_in(&mut tool, "10");
    assert_eq!(sides(&tool), [10, 0, 0, 0]);
    assert_eq!(result_text(&tool), "结果  600 × 410 像素");
    match click(&mut tool, "ok") {
        Outcome::Apply(EditOp::Expand {
            left: 0,
            top: 10,
            right: 0,
            bottom: 0,
            fill: Fill::WHITE,
        }) => {}
        _ => panic!("应当按上边 10 像素、白色执行"),
    }
}

#[test]
fn the_four_sides_add_up_on_both_axes() {
    let mut tool = open_for(600, 400);
    for (side, v) in [(TOP, 1), (BOTTOM, 2), (LEFT, 30), (RIGHT, 40)] {
        set_side(&mut tool, side, v);
    }
    assert_eq!(result_text(&tool), "结果  670 × 403 像素");
    match click(&mut tool, "ok") {
        Outcome::Apply(EditOp::Expand {
            left,
            top,
            right,
            bottom,
            ..
        }) => assert_eq!((left, top, right, bottom), (30, 1, 40, 2)),
        _ => panic!("应当执行扩展"),
    }
}

#[test]
fn all_four_sides_follow_one_another_only_while_the_box_is_ticked() {
    let mut tool = open_for(100, 100);
    set_side(&mut tool, TOP, 5);
    set_side(&mut tool, LEFT, 12);
    assert_eq!(sides(&tool), [5, 0, 12, 0], "没勾的时候各改各的");
    // 刚勾上：都取目前最大的那条
    tool.form.set_checked(EVEN, true);
    tool.on_event(Event::Changed(EVEN));
    assert_eq!(sides(&tool), [12, 12, 12, 12]);
    // 之后改哪一条，另外三条都跟着变
    set_side(&mut tool, RIGHT, 3);
    assert_eq!(sides(&tool), [3, 3, 3, 3]);
    set_side(&mut tool, TOP, 0);
    assert_eq!(sides(&tool), [0, 0, 0, 0]);
    assert!(!ok_enabled(&mut tool), "全是 0 没有可加的");
    // 取消勾选之后又各改各的
    tool.form.set_checked(EVEN, false);
    tool.on_event(Event::Changed(EVEN));
    set_side(&mut tool, BOTTOM, 7);
    assert_eq!(sides(&tool), [0, 7, 0, 0]);
}

#[test]
fn a_ratio_button_pads_the_short_side_evenly_and_unticks_the_even_box() {
    let mut tool = open_for(600, 400);
    tool.form.set_checked(EVEN, true);
    click(&mut tool, "r11");
    assert_eq!(sides(&tool), [100, 100, 0, 0], "横图补成正方形：上下各加");
    assert!(!tool.form.checked(EVEN));
    assert_eq!(result_text(&tool), "结果  600 × 600 像素");
    // 竖图按竖的算：4:3 就是 3:4
    let mut tall = open_for(400, 600);
    click(&mut tall, "r43");
    assert_eq!(sides(&tall), [0, 0, 25, 25]);
    assert_eq!(result_text(&tall), "结果  450 × 600 像素");
    // 再点另一个比例，是从原图重新算，而不是在上次的基础上加
    let mut again = open_for(600, 400);
    click(&mut again, "r11");
    click(&mut again, "r169");
    assert_eq!(sides(&again), [0, 0, 56, 56]);
    assert_eq!(result_text(&again), "结果  712 × 400 像素");
    click(&mut again, "r32");
    assert_eq!(sides(&again), [0, 0, 0, 0], "600×400 本来就是 3:2");
}

#[test]
fn a_picture_that_already_has_the_ratio_says_so_until_something_changes() {
    let mut tool = open_for(800, 600);
    click(&mut tool, "r43");
    assert_eq!(result_text(&tool), "已经是 4:3，不用再加");
    assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
    // 点了别的比例：有可加的了
    click(&mut tool, "r11");
    assert!(result_text(&tool).starts_with("结果"));
    // 说明只属于刚才那一下：改了边距、清零之后不再提它
    click(&mut tool, "r43");
    assert!(result_text(&tool).contains("已经是"));
    set_side(&mut tool, TOP, 1);
    set_side(&mut tool, TOP, 0);
    assert!(
        result_text(&tool).contains("上面填"),
        "{}",
        result_text(&tool)
    );
}

#[test]
fn the_fill_choice_decides_how_the_new_area_is_filled() {
    for (i, (_, fill)) in FILLS.iter().enumerate() {
        let mut tool = open_for(10, 10);
        set_side(&mut tool, LEFT, 4);
        tool.form.set_selected(FILL, i);
        tool.on_event(Event::Changed(FILL));
        match click(&mut tool, "ok") {
            Outcome::Apply(EditOp::Expand { fill: chosen, .. }) => assert_eq!(chosen, *fill),
            _ => panic!("应当执行扩展"),
        }
    }
}

#[test]
fn oversized_results_are_refused_and_say_which_limit_was_hit() {
    // 边长超限
    let mut tool = open_for(32_000, 10);
    set_side(&mut tool, LEFT, 1_000);
    assert!(
        result_text(&tool).contains("边长"),
        "{}",
        result_text(&tool)
    );
    assert!(!ok_enabled(&mut tool));
    set_side(&mut tool, LEFT, 700);
    assert!(ok_enabled(&mut tool), "32700 还在限度之内");
    // 像素数超限
    let mut tool = open_for(20_000, 20_000);
    set_side(&mut tool, TOP, 1);
    assert!(
        result_text(&tool).contains("百万像素"),
        "{}",
        result_text(&tool)
    );
    assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
    set_side(&mut tool, TOP, 0);
    assert!(!ok_enabled(&mut tool));
}

#[test]
fn enter_applies_when_possible_and_cancel_and_escape_close_the_panel() {
    let mut tool = open_for(60, 40);
    assert!(matches!(press(&mut tool, Key::Enter), Outcome::Stay));
    type_in(&mut tool, "5");
    assert!(matches!(
        press(&mut tool, Key::Enter),
        Outcome::Apply(EditOp::Expand { top: 5, .. })
    ));
    assert!(matches!(click(&mut tool, "cancel"), Outcome::Close));
    assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
}

#[test]
fn a_margin_typed_beyond_the_longest_allowed_side_is_pressed_into_range() {
    let mut tool = open_for(10, 10);
    type_in(&mut tool, "99999999");
    // 输入到一半的数还没定下来；离开这个框时压到上限
    press(&mut tool, Key::Tab);
    assert_eq!(tool.form.number(TOP), MAX_SIDE as i64);
    assert!(
        result_text(&tool).contains("边长"),
        "{}",
        result_text(&tool)
    );
}
