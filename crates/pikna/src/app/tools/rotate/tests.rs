use std::time::Duration;

use pikna_raster::Bitmap;

use super::*;
use crate::codec::{Decoded, Frame};
use crate::lossless::Orient;
use crate::picture;
use crate::ui::form::{Key, Mods};

fn open_for(w: usize, h: usize) -> Tool {
    open(&picture::blank(w, h))
}

/// 按一个键，并把表单给出的事件交给工具。
fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods::default());
    tool.on_event(ev)
}

fn click(tool: &mut Tool, id: &'static str) -> Outcome {
    tool.on_event(Event::Button(id))
}

/// 把滑块设成 `v` 度，并通知工具。
fn set_angle(tool: &mut Tool, v: f64) {
    tool.form.set_slider(ANGLE, v);
    tool.on_event(Event::Changed(ANGLE));
}

/// 选中某一行里的第 `k` 个选项，并通知工具。
fn choose(tool: &mut Tool, field: usize, k: usize) {
    tool.form.set_selected(field, k);
    tool.on_event(Event::Changed(field));
}

/// “先转”里文字为 `label` 的那一项的序号。
fn turn_index(label: &str) -> usize {
    TURNS.iter().position(|&(l, _)| l == label).expect(label)
}

fn canvas_index(extent: Extent) -> usize {
    CANVASES.iter().position(|&(_, e)| e == extent).unwrap()
}

fn result_text(tool: &Tool) -> String {
    match tool.form.field(RESULT) {
        Some(Field::Text(t)) => t.clone(),
        _ => panic!("结果行丢了"),
    }
}

/// 点“旋转”：能执行就返回那步编辑。
fn applied(tool: &mut Tool) -> Option<EditOp> {
    match click(tool, "ok") {
        Outcome::Apply(op) => Some(op),
        Outcome::Stay => None,
        _ => panic!("点“旋转”只会执行或留着"),
    }
}

fn rotate(centi: i32, extent: Extent, fill: Fill, filter: Filter) -> EditOp {
    EditOp::Rotate {
        centi,
        extent,
        fill,
        filter,
    }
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
fn opens_with_nothing_turned_and_nothing_to_apply() {
    let mut tool = open_for(600, 400);
    assert_eq!(tool.form.selected(TURN), 0);
    assert_eq!(tool.form.slider(ANGLE), 0.0);
    assert!(
        result_text(&tool).contains("拖动角度"),
        "{}",
        result_text(&tool)
    );
    assert_eq!(applied(&mut tool), None);
    assert_eq!(tool.preview_rotation(), None, "没转就不必预览");
    // 默认：扩大画布、白底（图没有透明）、双三次
    assert_eq!(CANVASES[tool.form.selected(CANVAS)].1, Extent::Expand);
    assert_eq!(FILLS[tool.form.selected(FILL)].1, Fill::WHITE);
    assert_eq!(Filter::ALL[tool.form.selected(FILTER)], Filter::Bicubic);
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(tool.form.button_enabled("reset"), Some(false));
}

#[test]
fn the_default_fill_is_white_unless_the_picture_has_transparency() {
    let opaque = open_for(4, 4);
    assert_eq!(FILLS[opaque.form.selected(FILL)].1, Fill::WHITE);
    let glass = open(&translucent());
    assert_eq!(FILLS[glass.form.selected(FILL)].1, Fill::TRANSPARENT);
}

#[test]
fn the_slider_turns_clockwise_and_gives_the_size_of_the_result() {
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 10.0);
    let (w, h) = rotated_size((600, 400), 10.0, Extent::Expand);
    assert!(w > 600 && h > 400);
    assert_eq!(result_text(&tool), format!("结果  {w} × {h} 像素"));
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    assert_eq!(
        applied(&mut tool),
        Some(rotate(1000, Extent::Expand, Fill::WHITE, Filter::Bicubic))
    );
    // 往负的方向拉就是逆时针
    set_angle(&mut tool, -12.5);
    assert_eq!(
        applied(&mut tool),
        Some(rotate(-1250, Extent::Expand, Fill::WHITE, Filter::Bicubic))
    );
}

#[test]
fn the_slider_moves_in_tenths_of_a_degree_from_the_keyboard() {
    let mut tool = open_for(600, 400);
    // 焦点从第一行（先转）走到滑块
    press(&mut tool, Key::Tab);
    press(&mut tool, Key::Right);
    assert_eq!(tool.form.slider(ANGLE), 0.1);
    assert_eq!(
        applied(&mut tool),
        Some(rotate(10, Extent::Expand, Fill::WHITE, Filter::Bicubic))
    );
    press(&mut tool, Key::PageDown);
    assert_eq!(tool.form.slider(ANGLE), -0.9, "PageDown 是十格");
    press(&mut tool, Key::End);
    assert_eq!(tool.form.slider(ANGLE), 45.0);
    press(&mut tool, Key::Home);
    assert_eq!(tool.form.slider(ANGLE), -45.0);
}

#[test]
fn a_quarter_turn_alone_is_the_toolbar_rotation() {
    let mut tool = open_for(600, 400);
    choose(&mut tool, TURN, turn_index("右 90°"));
    assert_eq!(result_text(&tool), "结果  400 × 600 像素");
    assert_eq!(applied(&mut tool), Some(EditOp::RotateRight));
    choose(&mut tool, TURN, turn_index("左 90°"));
    assert_eq!(applied(&mut tool), Some(EditOp::RotateLeft));
    // 半圈没有对应的单步旋转：走任意角度，照样是不取样的挪动，JPEG 也仍能无损保存
    choose(&mut tool, TURN, turn_index("180°"));
    assert_eq!(result_text(&tool), "结果  600 × 400 像素");
    let half = rotate(18000, Extent::Expand, Fill::WHITE, Filter::Bicubic);
    assert_eq!(applied(&mut tool), Some(half));
    assert_eq!(Orient::of_edit(half), Some(Orient::from_exif(3)));
    // 画布不是“扩大”，就不再是工具栏上那个旋转（它会截掉或补出边角），无损的链也就断了
    choose(&mut tool, TURN, turn_index("右 90°"));
    choose(&mut tool, CANVAS, canvas_index(Extent::Keep));
    let cut = rotate(9000, Extent::Keep, Fill::WHITE, Filter::Bicubic);
    assert_eq!(applied(&mut tool), Some(cut));
    assert_eq!(Orient::of_edit(cut), None);
}

#[test]
fn the_turn_and_the_slider_add_up_and_wrap_to_the_shorter_way_round() {
    let mut tool = open_for(600, 400);
    let total = |tool: &mut Tool, label: &str, fine: f64| {
        choose(tool, TURN, turn_index(label));
        set_angle(tool, fine);
        match applied(tool) {
            Some(EditOp::Rotate { centi, .. }) => centi,
            Some(EditOp::RotateRight) => 9000,
            Some(EditOp::RotateLeft) => -9000,
            other => panic!("{label} {fine}：{other:?}"),
        }
    };
    assert_eq!(total(&mut tool, "右 90°", -45.0), 4500);
    assert_eq!(total(&mut tool, "右 90°", 45.0), 13500);
    assert_eq!(
        total(&mut tool, "左 90°", 30.0),
        -6000,
        "270° + 30° 就是向左 60°"
    );
    assert_eq!(total(&mut tool, "左 90°", -45.0), -13500);
    assert_eq!(total(&mut tool, "180°", 10.0), -17000, "190° 就是向左 170°");
    assert_eq!(total(&mut tool, "180°", -10.0), 17000);
    assert_eq!(total(&mut tool, "180°", 0.0), 18000, "正好半圈留作正的");
    assert_eq!(total(&mut tool, "不转", 7.5), 750);
    // 转了一整圈：什么也没变，不能执行
    choose(&mut tool, TURN, turn_index("左 90°"));
    set_angle(&mut tool, 45.0);
    set_angle(&mut tool, 0.0);
    choose(&mut tool, TURN, turn_index("不转"));
    assert_eq!(applied(&mut tool), None);
}

#[test]
fn the_canvas_fill_and_algorithm_go_into_the_edit() {
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 3.0);
    choose(&mut tool, CANVAS, canvas_index(Extent::Crop));
    let black = FILLS.iter().position(|&(_, f)| f == Fill::BLACK).unwrap();
    choose(&mut tool, FILL, black);
    let nearest = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Nearest)
        .unwrap();
    choose(&mut tool, FILTER, nearest);
    assert_eq!(
        applied(&mut tool),
        Some(rotate(300, Extent::Crop, Fill::BLACK, Filter::Nearest))
    );
}

#[test]
fn the_result_follows_the_canvas_choice() {
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 20.0);
    for extent in [Extent::Expand, Extent::Keep, Extent::Crop] {
        choose(&mut tool, CANVAS, canvas_index(extent));
        let (w, h) = rotated_size((600, 400), 20.0, extent);
        assert_eq!(
            result_text(&tool),
            format!("结果  {w} × {h} 像素"),
            "{extent:?}"
        );
    }
}

#[test]
fn the_fill_row_is_off_while_the_empty_corners_are_cropped_away() {
    let mut tool = open_for(600, 400);
    assert!(tool.form.field_enabled(FILL));
    choose(&mut tool, CANVAS, canvas_index(Extent::Crop));
    assert!(!tool.form.field_enabled(FILL));
    choose(&mut tool, CANVAS, canvas_index(Extent::Keep));
    assert!(tool.form.field_enabled(FILL));
}

#[test]
fn a_result_beyond_the_limits_is_refused_with_the_reason() {
    // 3000 万像素的窄条，转 45° 之后画布超出面积限度
    let mut tool = open_for(30_000, 100);
    set_angle(&mut tool, 45.0);
    assert!(
        result_text(&tool).contains("太大"),
        "{}",
        result_text(&tool)
    );
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(applied(&mut tool), None);
    // 不扩大画布就放得下了
    choose(&mut tool, CANVAS, canvas_index(Extent::Keep));
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    assert!(applied(&mut tool).is_some());
}

#[test]
fn the_preview_follows_the_switch_and_only_shows_a_real_turn() {
    let mut tool = open_for(600, 400);
    assert!(tool.form.checked(PREVIEW), "默认开着预览");
    assert_eq!(tool.preview_rotation(), None);
    set_angle(&mut tool, 3.0);
    assert_eq!(
        tool.preview_rotation(),
        Some(Rotation {
            centi: 300,
            extent: Extent::Expand,
            fill: Fill::WHITE,
            filter: Filter::Bicubic,
        })
    );
    tool.form.set_checked(PREVIEW, false);
    tool.on_event(Event::Changed(PREVIEW));
    assert_eq!(tool.preview_rotation(), None);
    tool.form.set_checked(PREVIEW, true);
    tool.on_event(Event::Changed(PREVIEW));
    assert!(tool.preview_rotation().is_some());
    // 画布、空白处跟着预览；角度回到 0 就不预览了
    choose(&mut tool, CANVAS, canvas_index(Extent::Keep));
    assert_eq!(
        tool.preview_rotation().map(|r| r.extent),
        Some(Extent::Keep)
    );
    set_angle(&mut tool, 0.0);
    assert_eq!(tool.preview_rotation(), None);
    // 先转 90° 也是转
    choose(&mut tool, TURN, turn_index("右 90°"));
    assert_eq!(tool.preview_rotation().map(|r| r.centi), Some(9000));
}

#[test]
fn reset_puts_back_the_turn_and_the_angle_and_leaves_the_other_choices_alone() {
    let mut tool = open_for(600, 400);
    choose(&mut tool, TURN, turn_index("180°"));
    set_angle(&mut tool, 7.5);
    choose(&mut tool, CANVAS, canvas_index(Extent::Crop));
    let nearest = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Nearest)
        .unwrap();
    choose(&mut tool, FILTER, nearest);
    tool.form.set_checked(PREVIEW, false);
    assert_eq!(tool.form.button_enabled("reset"), Some(true));
    assert!(matches!(click(&mut tool, "reset"), Outcome::Stay));
    assert_eq!(tool.form.selected(TURN), 0);
    assert_eq!(tool.form.slider(ANGLE), 0.0);
    assert_eq!(CANVASES[tool.form.selected(CANVAS)].1, Extent::Crop);
    assert_eq!(Filter::ALL[tool.form.selected(FILTER)], Filter::Nearest);
    assert!(!tool.form.checked(PREVIEW));
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert_eq!(tool.form.button_enabled("reset"), Some(false));
}

#[test]
fn only_a_nonzero_turn_makes_reset_available() {
    let mut tool = open_for(600, 400);
    assert_eq!(tool.form.button_enabled("reset"), Some(false));
    set_angle(&mut tool, 0.1);
    assert_eq!(tool.form.button_enabled("reset"), Some(true));
    set_angle(&mut tool, 0.0);
    assert_eq!(tool.form.button_enabled("reset"), Some(false));
    choose(&mut tool, TURN, turn_index("右 90°"));
    assert_eq!(tool.form.button_enabled("reset"), Some(true));
}

#[test]
fn cancel_and_escape_close_the_panel() {
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 5.0);
    assert!(matches!(click(&mut tool, "cancel"), Outcome::Close));
    let mut tool = open_for(600, 400);
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
}

#[test]
fn the_panel_wants_the_picture_to_stay_in_view_beside_it() {
    assert!(open_for(10, 10).needs_picture());
}
