use std::time::Duration;

use pikna_raster::Bitmap;
use winit::window::CursorIcon;

use super::*;
use crate::codec::{Decoded, Frame};
use crate::i18n::tr_fmt;
use crate::i18n::{with_lang, Lang};
use crate::lossless::Orient;
use crate::picture;
use crate::ui::form::layout::fits_a_note_line;
use crate::ui::form::{Key, Mods};
use crate::view::View;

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
    TURNS
        .iter()
        .position(|&(l, _)| l.tr() == label)
        .expect(label)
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
    assert_eq!(applied(&mut tool), Some(half.clone()));
    assert_eq!(Orient::of_edit(&half), Some(Orient::from_exif(3)));
    // 画布不是“扩大”，就不再是工具栏上那个旋转（它会截掉或补出边角），无损的链也就断了
    choose(&mut tool, TURN, turn_index("右 90°"));
    choose(&mut tool, CANVAS, canvas_index(Extent::Keep));
    let cut = rotate(9000, Extent::Keep, Fill::WHITE, Filter::Bicubic);
    assert_eq!(applied(&mut tool), Some(cut.clone()));
    assert_eq!(Orient::of_edit(&cut), None);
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

// ---------- 拉线校正 ----------

const VIEW: View = View {
    zoom: 1.0,
    ox: 0.0,
    oy: 0.0,
};

/// 在画面上从 `from` 按下、拉到 `to`、松手。
fn drag_line(tool: &mut Tool, from: (f64, f64), to: (f64, f64)) {
    assert!(
        tool.canvas_press(from, &VIEW, 14, 1, false),
        "旋转面板接手画面上的按下"
    );
    assert!(tool.canvas_dragging());
    assert!(tool.canvas_drag(to, &VIEW));
    assert!(tool.canvas_release(), "松手时结束拉线");
    assert!(!tool.canvas_dragging());
}

fn rotate_state(tool: &Tool) -> &State {
    match &tool.state {
        super::super::State::Rotate(s) => s,
        _ => panic!("不是旋转工具"),
    }
}

/// 滑块与“先转”合起来现在转多少度（带符号，不归一）。
fn total_degrees(tool: &Tool) -> f64 {
    f64::from(TURNS[tool.form.selected(TURN)].1) + tool.form.slider(ANGLE)
}

#[test]
fn a_line_along_a_tilted_horizon_turns_it_level() {
    let mut tool = open_for(600, 400);
    // 地平线向右升高：线的右端更高（y 更小），要顺时针转才平
    drag_line(&mut tool, (100.0, 300.0), (400.0, 285.0));
    assert_eq!(tool.form.slider(ANGLE), 2.9);
    assert_eq!(tool.form.selected(TURN), 0);
    assert_eq!(
        applied(&mut tool),
        Some(rotate(290, Extent::Expand, Fill::WHITE, Filter::Bicubic))
    );
    // 向右降低：逆时针
    let mut tool = open_for(600, 400);
    drag_line(&mut tool, (100.0, 200.0), (400.0, 215.0));
    assert_eq!(tool.form.slider(ANGLE), -2.9);
    // 从哪头拉起都一样
    let mut tool = open_for(600, 400);
    drag_line(&mut tool, (400.0, 285.0), (100.0, 300.0));
    assert_eq!(tool.form.slider(ANGLE), 2.9);
}

#[test]
fn a_line_along_a_leaning_edge_turns_it_upright() {
    // 楼的边向右歪（上端在右）：逆时针转才直
    let mut tool = open_for(600, 400);
    drag_line(&mut tool, (200.0, 500.0), (220.0, 100.0));
    assert_eq!(tool.form.slider(ANGLE), -2.9);
    // 向左歪：顺时针；反着拉一样
    let mut tool = open_for(600, 400);
    drag_line(&mut tool, (220.0, 100.0), (200.0, 500.0));
    assert_eq!(tool.form.slider(ANGLE), -2.9);
    let mut tool = open_for(600, 400);
    drag_line(&mut tool, (200.0, 100.0), (220.0, 500.0));
    assert_eq!(tool.form.slider(ANGLE), 2.9);
    // 已经端正的线：什么也不用转
    let mut tool = open_for(600, 400);
    drag_line(&mut tool, (100.0, 100.0), (100.0, 300.0));
    assert_eq!(total_degrees(&tool), 0.0);
    drag_line(&mut tool, (100.0, 300.0), (400.0, 300.0));
    assert_eq!(total_degrees(&tool), 0.0);
    assert_eq!(applied(&mut tool), None);
}

#[test]
fn the_angle_always_makes_the_line_horizontal_or_vertical_and_stays_within_45_degrees() {
    for tenths in -1800..=1800 {
        let theta = f64::from(tenths) / 10.0;
        let (s, c) = theta.to_radians().sin_cos();
        let turn = straighten((50.0, 50.0), (50.0 + 100.0 * c, 50.0 + 100.0 * s))
            .unwrap_or_else(|| panic!("{theta}° 的线够长"));
        assert!((-45.0..=45.0).contains(&turn), "{theta}° → {turn}");
        // 转完以后线的方向是 90° 的整数倍
        let after = (theta + turn) / 90.0;
        assert!((after - after.round()).abs() < 1e-9, "{theta}° → {turn}");
    }
}

#[test]
fn a_line_too_short_to_measure_is_just_a_click() {
    assert_eq!(straighten((10.0, 10.0), (10.0, 10.0)), None);
    assert_eq!(straighten((10.0, 10.0), (15.0, 13.0)), None);
    assert!(straighten((10.0, 10.0), (10.0 + MIN_LINE, 10.0)).is_some());
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 8.0);
    drag_line(&mut tool, (100.0, 100.0), (104.0, 103.0));
    assert_eq!(tool.form.slider(ANGLE), 8.0, "点一下不改角度");
    assert!(
        result_text(&tool).starts_with("结果"),
        "{}",
        result_text(&tool)
    );
}

#[test]
fn the_line_adds_to_what_the_preview_shows_and_starts_over_without_it() {
    // 预览开着：眼前是已经转了 10° 的画面，量出的 3° 加在上面
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 10.0);
    drag_line(&mut tool, (100.0, 300.0), (400.0, 291.0));
    assert!(
        (tool.form.slider(ANGLE) - 11.7).abs() < 1e-9,
        "{}",
        tool.form.slider(ANGLE)
    );
    // 预览关着：眼前是原图，从头算
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 10.0);
    tool.form.set_checked(PREVIEW, false);
    tool.on_event(Event::Changed(PREVIEW));
    drag_line(&mut tool, (100.0, 300.0), (400.0, 291.0));
    assert!((tool.form.slider(ANGLE) - 1.7).abs() < 1e-9);
    // “先转”也算进眼前已经转的：右 90° 的画面上再补 3°，仍是右 90° 加 3°
    let mut tool = open_for(600, 400);
    choose(&mut tool, TURN, turn_index("右 90°"));
    drag_line(&mut tool, (100.0, 300.0), (400.0, 291.0));
    assert_eq!(tool.form.selected(TURN), turn_index("右 90°"));
    assert!((tool.form.slider(ANGLE) - 1.7).abs() < 1e-9);
}

#[test]
fn a_correction_that_goes_past_45_degrees_moves_to_the_next_quarter_turn() {
    let mut tool = open_for(600, 400);
    set_angle(&mut tool, 40.0);
    // 再补 10°：一共 50°，也就是右 90° 再往回 40°
    let deg = 10.0_f64;
    let (s, c) = (-deg).to_radians().sin_cos();
    drag_line(
        &mut tool,
        (100.0, 300.0),
        (100.0 + 300.0 * c, 300.0 + 300.0 * s),
    );
    assert_eq!(tool.form.selected(TURN), turn_index("右 90°"));
    assert!((tool.form.slider(ANGLE) + 40.0).abs() < 1e-9);
    assert!((total_degrees(&tool) - 50.0).abs() < 1e-9);
    assert_eq!(tool.preview_rotation().map(|r| r.centi), Some(5000));
}

#[test]
fn splitting_a_total_into_a_quarter_turn_and_a_fine_angle() {
    for (total, want) in [
        (0, (0, 0.0)),
        (300, (0, 3.0)),
        (-300, (0, -3.0)),
        (4_499, (0, 44.99)),
        (4_500, (1, -45.0)),
        (9_000, (1, 0.0)),
        (9_500, (1, 5.0)),
        (13_500, (2, -45.0)),
        (18_000, (2, 0.0)),
        (-17_000, (2, 10.0)),
        (-9_000, (3, 0.0)),
        (-4_501, (3, 44.99)),
        (35_999, (0, -0.01)),
        (36_000, (0, 0.0)),
        (-36_000, (0, 0.0)),
    ] {
        let (turn, fine) = split(total);
        assert_eq!(turn, want.0, "{total}");
        assert!((fine - want.1).abs() < 1e-9, "{total}：{fine}");
    }
    // 序号就是“先转”里第几档：右 90° 是第 1 档……
    for (i, &(_, deg)) in TURNS.iter().enumerate() {
        assert_eq!(deg, i as i32 * 90);
    }
    // 拆开再加起来还是原来的角度（差整圈），微调总在 ±45° 里
    for total in (-80_000..80_000).step_by(37) {
        let (turn, fine) = split(total);
        assert!(fine.abs() <= 45.0, "{total}");
        let back = TURNS[turn].1 * 100 + (fine * 100.0).round() as i32;
        assert_eq!((back - total).rem_euclid(36_000), 0, "{total}");
    }
}

#[test]
fn the_result_line_says_what_letting_go_will_do_while_the_line_is_dragged() {
    let mut tool = open_for(600, 400);
    assert!(tool.canvas_press((100.0, 300.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag((400.0, 285.0), &VIEW));
    assert_eq!(result_text(&tool), "松手：向右转 2.9°");
    assert!(tool.canvas_drag((400.0, 315.0), &VIEW));
    assert_eq!(result_text(&tool), "松手：向左转 2.9°");
    assert!(tool.canvas_drag((400.0, 300.0), &VIEW));
    assert_eq!(result_text(&tool), "松手：这条线已经是端正的");
    assert!(tool.canvas_drag((103.0, 301.0), &VIEW));
    assert_eq!(result_text(&tool), HINT.tr(), "还太短，量不准");
    // 画面已经转过的话说“再”
    assert!(tool.canvas_release());
    set_angle(&mut tool, 10.0);
    assert!(tool.canvas_press((100.0, 300.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag((400.0, 285.0), &VIEW));
    assert_eq!(result_text(&tool), "松手：再向右转 2.9°");
    assert!(tool.canvas_release());
}

#[test]
fn the_result_line_always_fits_on_one_line_of_the_panel() {
    // 说明文字自己不换行，写长了会被从中间省略掉；各句都只占一行，面板的高度也就不会跟着跳。
    // 英文比中文长，两种语言都得放得下
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, result_lines_fit_one_line);
    }
}

fn result_lines_fit_one_line() {
    let mut tool = open_for(600, 400);
    let mut seen = vec![result_text(&tool)];
    assert!(tool.canvas_press((100.0, 300.0), &VIEW, 14, 1, false));
    for to in [
        (400.0, 285.0),
        (400.0, 315.0),
        (400.0, 300.0),
        (103.0, 301.0),
        (100.0, 700.0),
    ] {
        assert!(tool.canvas_drag(to, &VIEW));
        seen.push(result_text(&tool));
    }
    assert!(tool.canvas_release());
    set_angle(&mut tool, 10.0);
    seen.push(result_text(&tool));
    // 最宽的结果行：边长顶到上限
    seen.push(tr_fmt!(
        "结果  {w} × {h} 像素",
        w = crate::edit::MAX_SIDE,
        h = crate::edit::MAX_SIDE
    ));
    assert!(seen.len() >= 7 && seen.contains(&HINT.tr().to_string()));
    let too_long: Vec<&String> = seen
        .iter()
        .filter(|s| !fits_a_note_line(s) || s.lines().count() != 1)
        .collect();
    assert!(too_long.is_empty(), "一行放不下：{too_long:#?}");
}

#[test]
fn letting_go_refreshes_the_result_and_the_buttons() {
    let mut tool = open_for(600, 400);
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    drag_line(&mut tool, (100.0, 300.0), (400.0, 285.0));
    let (w, h) = rotated_size((600, 400), 2.9, Extent::Expand);
    assert_eq!(result_text(&tool), format!("结果  {w} × {h} 像素"));
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    assert_eq!(tool.form.button_enabled("reset"), Some(true));
    assert!(tool.preview_rotation().is_some());
    // 重置：角度回零，线也不在了
    click(&mut tool, "reset");
    assert_eq!(total_degrees(&tool), 0.0);
    assert!(!tool.canvas_dragging());
}

#[test]
fn only_a_press_starts_a_line_and_the_cursor_is_a_crosshair() {
    let mut tool = open_for(600, 400);
    assert!(!tool.canvas_dragging());
    assert!(
        !tool.canvas_drag((50.0, 50.0), &VIEW),
        "没按着，移动不算拉线"
    );
    assert!(!tool.canvas_release(), "没按着，松开没什么可结束的");
    assert_eq!(tool.form.slider(ANGLE), 0.0);
    assert_eq!(tool.cursor((10.0, 10.0), &VIEW, 14), CursorIcon::Crosshair);
    // 按在图外也能开始（线本来就可以从任何地方起笔）
    assert!(tool.canvas_press((-30.0, -30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_release());
}

#[test]
fn painting_the_line_marks_both_ends_and_survives_extreme_input() {
    const BG: u32 = 0xFF204060;
    let (w, h) = (120, 80);
    let mut tool = open_for(600, 400);
    let mut buf = vec![BG; w * h];
    // 没在拉线：什么也不画
    rotate_state(&tool).paint(&mut Canvas::new(&mut buf, w, h), 14);
    assert!(buf.iter().all(|&px| px == BG));
    // 拉着：中间有白线，两头有标记，外面一圈深色
    assert!(tool.canvas_press((20.0, 60.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag((100.0, 20.0), &VIEW));
    rotate_state(&tool).paint(&mut Canvas::new(&mut buf, w, h), 14);
    let at = |x: usize, y: usize| buf[y * w + x];
    assert_eq!(at(20, 60), 0xFFFFFFFF, "起点的标记中心是白的");
    assert_eq!(at(100, 20), 0xFFFFFFFF, "终点的标记中心是白的");
    assert_eq!(at(60, 40), 0xFFFFFFFF, "线的中点是白的");
    assert!(buf.contains(&0xFF000000), "外面有一圈深色");
    assert_eq!(at(0, 0), BG, "别的地方不动");
    // 画布比线小、坐标在天边、画布是空的：都不 panic
    assert!(tool.canvas_drag((9.0e15, -9.0e15), &VIEW));
    rotate_state(&tool).paint(&mut Canvas::new(&mut buf, w, h), 14);
    rotate_state(&tool).paint(&mut Canvas::new(&mut buf, 3, 2), 14);
    rotate_state(&tool).paint(&mut Canvas::new(&mut [], 0, 0), 14);
    assert!(tool.canvas_release());
    // 松手以后线就没了
    let mut clean = vec![BG; w * h];
    rotate_state(&tool).paint(&mut Canvas::new(&mut clean, w, h), 14);
    assert!(clean.iter().all(|&px| px == BG));
}

#[test]
fn the_result_line_says_what_letting_go_will_do_in_english() {
    with_lang(Lang::En, || {
        let mut tool = open_for(600, 400);
        assert!(tool.canvas_press((100.0, 300.0), &VIEW, 14, 1, false));
        assert!(tool.canvas_drag((400.0, 285.0), &VIEW));
        assert_eq!(result_text(&tool), "Release to turn right 2.9°");
        assert!(tool.canvas_drag((400.0, 315.0), &VIEW));
        assert_eq!(result_text(&tool), "Release to turn left 2.9°");
        assert!(tool.canvas_drag((400.0, 300.0), &VIEW));
        assert_eq!(result_text(&tool), "Release: already straight");
        assert!(tool.canvas_release());
        set_angle(&mut tool, 10.0);
        assert!(tool.canvas_press((100.0, 300.0), &VIEW, 14, 1, false));
        assert!(tool.canvas_drag((400.0, 285.0), &VIEW));
        assert_eq!(result_text(&tool), "Release to turn right another 2.9°");
        assert!(tool.canvas_release());
    });
}
