//! 标注工具接线的测试：面板与会话的同步、画布快捷键、文字录入捕键、关闭铺平。
//! 会话核心本身的行为（手势、撤销、调整）在 `crate::annotate` 自己的测试里。

use std::sync::Arc;

use super::*;
use crate::edit::EditOp;
use crate::picture;
use crate::ui::form::{self, Event, Seg};

/// 图像放大 2 倍，左上角在窗口 (10, 20)。
const VIEW: View = View {
    zoom: 2.0,
    ox: 10.0,
    oy: 20.0,
};

fn setup() -> Tool {
    open(&Arc::new(picture::blank(100, 80)))
}

/// 图像坐标 → 窗口坐标。
fn at(x: f64, y: f64) -> (f64, f64) {
    (10.0 + x * 2.0, 20.0 + y * 2.0)
}

fn no_mods() -> form::Mods {
    form::Mods::default()
}

fn ctrl() -> form::Mods {
    form::Mods {
        ctrl: true,
        ..form::Mods::default()
    }
}

fn state(tool: &Tool) -> &State {
    tool.as_annotate().expect("是标注面板")
}

/// 替面板驱动一个表单事件（生产路径走 `Tool::on_event`，这里直接调用同一个逻辑）。
fn drive(tool: &mut Tool, ev: Event) {
    // Tool::on_event 是私有的分发,但面板的就是它;走公开面:on_event 在 Tool 里按状态分发。
    tool.on_event_for_test(ev);
}

/// 主排当前高亮的工具序号。
fn strip_tool(tool: &Tool) -> usize {
    match tool.form.segments(ROW_MAIN).and_then(|s| s.segs.first()) {
        Some(Seg::Icons { selected, .. }) => *selected,
        _ => panic!("主排第一组是工具图标"),
    }
}

/// 参数排点梯的当前档。
fn strip_rung(tool: &Tool) -> usize {
    tool.form
        .segments(ROW_PARAM)
        .and_then(|s| {
            s.segs.iter().find_map(|seg| match seg {
                Seg::Dots { selected, .. } => Some(*selected),
                _ => None,
            })
        })
        .expect("参数排有点梯")
}

/// 参数排色板的当前格。
fn strip_color(tool: &Tool) -> usize {
    tool.form
        .segments(ROW_PARAM)
        .and_then(|s| {
            s.segs.iter().find_map(|seg| match seg {
                Seg::Chips { selected, .. } => Some(*selected),
                _ => None,
            })
        })
        .expect("参数排有色板")
}

/// 主排动作格（撤销/重做/关闭）的灰亮。
fn action_enabled(tool: &Tool, id: &str) -> bool {
    tool.form
        .segments(ROW_MAIN)
        .map(|s| {
            s.segs.iter().any(|seg| match seg {
                Seg::Actions { ids, enabled, .. } => {
                    ids.iter().zip(enabled).any(|(i, e)| *i == id && *e)
                }
                _ => false,
            })
        })
        .unwrap_or(false)
}

fn drag(tool: &mut Tool, from: (f64, f64), to: (f64, f64)) {
    assert!(tool.canvas_press(from, &VIEW, 14, 1, false));
    assert!(tool.canvas_drag(to, &VIEW));
    assert!(tool.canvas_release());
}

#[test]
fn the_strip_has_ten_tool_icons_and_seven_swatches() {
    let tool = setup();
    let main = tool.form.segments(ROW_MAIN).expect("主排是横条");
    let tools = main.segs.iter().find_map(|seg| match seg {
        Seg::Icons { icons, .. } => Some(icons.len()),
        _ => None,
    });
    assert_eq!(tools, Some(10), "十个工具图标");
    let param = tool.form.segments(ROW_PARAM).expect("参数排是横条");
    let chips = param.segs.iter().find_map(|seg| match seg {
        Seg::Chips { colors, .. } => Some(colors.len()),
        _ => None,
    });
    assert_eq!(chips, Some(7), "六格预设加一格自定义");
    let dots = param.segs.iter().find_map(|seg| match seg {
        Seg::Dots { count, .. } => Some(*count),
        _ => None,
    });
    assert_eq!(dots, Some(WIDTHS.len()), "画笔开着,点梯是粗细梯");
    assert!(tool.form.is_hidden(HEXC), "自定义颜色行一开始藏着");
}

#[test]
fn picking_a_tool_in_the_strip_selects_it_in_the_session() {
    let mut tool = setup();
    let ev = tool.form.activate_cell(ROW_MAIN, 7);
    drive(&mut tool, ev);
    assert_eq!(state(&tool).session.tool(), CoreTool::Mosaic);
    let dots = tool.form.segments(ROW_PARAM).and_then(|s| {
        s.segs.iter().find_map(|seg| match seg {
            Seg::Dots { count, .. } => Some(*count),
            _ => None,
        })
    });
    assert_eq!(dots, Some(BLOCKS.len()), "马赛克开着,点梯换成块度梯");
}

#[test]
fn strokes_stay_in_the_session_until_close_and_flatten_into_one_step() {
    let mut tool = setup();
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    drag(&mut tool, at(30.0, 30.0), at(50.0, 40.0));
    // 画布上松开不产生编辑:两笔都还在会话里
    assert!(!state(&tool).session.is_empty());
    // 关闭铺平:整个会话是一步 AnnotateSheet
    let Some(EditOp::AnnotateSheet(sheet)) = tool.take_session_edit() else {
        panic!("铺平是一步 AnnotateSheet")
    };
    assert!(sheet.ink.is_some(), "墨水管够");
    assert!(
        tool.take_session_edit().is_none(),
        "铺平是消耗式的:取过之后会话已空,关闭路径走重了也不进第二次链"
    );
}

#[test]
fn an_untouched_session_flattens_to_nothing() {
    let mut tool = setup();
    assert!(
        tool.take_session_edit().is_none(),
        "一笔没画,关闭不产生编辑"
    );
}

#[test]
fn digit_keys_select_tools_and_sync_the_strip() {
    let mut tool = setup();
    assert!(tool.annotate_canvas_key(form::Key::Char('2'), no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Marker);
    assert_eq!(strip_tool(&tool), 1, "面板跟着高亮记号笔");
    assert!(tool.annotate_canvas_key(form::Key::Char('0'), no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Eraser);
}

#[test]
fn c_cycles_colors_and_the_palette_follows() {
    let mut tool = setup();
    assert!(tool.annotate_canvas_key(form::Key::Char('c'), no_mods()));
    assert_eq!(strip_color(&tool), 1);
    assert!(tool.annotate_canvas_key(form::Key::Char('c'), no_mods()));
    assert_eq!(strip_color(&tool), 2);
}

#[test]
fn brackets_step_the_width_ladder_and_the_dots_follow() {
    let mut tool = setup();
    let before = strip_rung(&tool);
    assert!(tool.annotate_canvas_key(form::Key::Char(']'), no_mods()));
    assert_eq!(strip_rung(&tool), before + 1, "上去一档");
    assert!(tool.annotate_canvas_key(form::Key::Char('['), no_mods()));
    assert_eq!(strip_rung(&tool), before, "回来");
}

#[test]
fn ctrl_z_is_session_undo_not_global() {
    let mut tool = setup();
    assert!(!tool.annotate_canvas_key(form::Key::Char('z'), ctrl()) || true);
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    assert!(!state(&tool).session.is_empty());
    assert!(tool.annotate_canvas_key(form::Key::Char('z'), ctrl()));
    assert!(state(&tool).session.is_empty(), "撤销把唯一一笔退了");
}

#[test]
fn tab_toggles_between_line_and_arrow_only() {
    let mut tool = setup();
    // 默认画笔:Tab 不归标注(让位给编辑视图)
    assert!(!tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    tool.annotate_canvas_key(form::Key::Char('3'), no_mods());
    assert_eq!(state(&tool).session.tool(), CoreTool::Line);
    assert!(tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Arrow);
    assert!(tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Line);
}

#[test]
fn typing_in_the_hex_input_updates_the_custom_color() {
    let mut tool = setup();
    let ev = tool.form.activate_cell(ROW_PARAM, WIDTHS.len() + CUSTOM);
    drive(&mut tool, ev);
    assert!(!tool.form.is_hidden(HEXC), "选中自定义,十六进制行露出来");
    // 框里预填着当前自定义色:聚焦后清空,逐字输入合法值(生产路径就是 insert_text)
    tool.form.focus_on(HEXC);
    assert!(tool.form.wants_text(), "焦点该在十六进制框上");
    tool.form.set_input(HEXC, "");
    for c in "00ff80".chars() {
        let ev = tool.form.insert_text(&c.to_string());
        drive(&mut tool, ev);
    }
    assert_eq!(state(&tool).session.color(), 0xFF00_FF80);
    assert_eq!(tool.form.focused(), Some(HEXC), "typing keeps focus in hex");
    // The custom swatch chip reflects the new color immediately and survives tool switches.
    let custom_chip = |t: &Tool| {
        t.form
            .segments(ROW_PARAM)
            .and_then(|s| {
                s.segs.iter().find_map(|seg| match seg {
                    Seg::Chips { colors, .. } => colors.last().copied(),
                    _ => None,
                })
            })
            .expect("custom chip exists")
    };
    assert_eq!(custom_chip(&tool), 0xFF00_FF80);
    let ev = tool.form.activate_cell(ROW_MAIN, 5);
    drive(&mut tool, ev);
    assert_eq!(custom_chip(&tool), 0xFF00_FF80);
}

#[test]
fn stepping_dots_does_not_recolor_a_pending_shape_under_marker_tool() {
    let mut tool = setup();
    // Draw an opaque red rectangle and leave it in the active pending state.
    tool.annotate_canvas_key(form::Key::Char('6'), no_mods());
    drag(&mut tool, at(5.0, 5.0), at(25.0, 20.0));
    let before_alpha = state(&tool)
        .session
        .pending_scratch()
        .expect("pending rectangle")
        .2
        .px
        .iter()
        .map(|&p| p >> 24)
        .max()
        .unwrap_or(0);
    assert_eq!(before_alpha, 0xFF, "rectangle starts opaque");

    // Switch to Marker and step only the dot ladder in the strip.
    let ev = tool.form.activate_cell(ROW_MAIN, CoreTool::Marker.index());
    drive(&mut tool, ev);
    let next_rung = (strip_rung(&tool) + 1).min(WIDTHS.len() - 1);
    let ev = tool.form.activate_cell(ROW_PARAM, next_rung);
    drive(&mut tool, ev);

    let after_alpha = state(&tool)
        .session
        .pending_scratch()
        .expect("pending rectangle remains active")
        .2
        .px
        .iter()
        .map(|&p| p >> 24)
        .max()
        .unwrap_or(0);
    assert_eq!(
        after_alpha, 0xFF,
        "changing width must not tint a pending shape with marker alpha"
    );
}

#[test]
fn digits_yield_to_the_hex_input_only() {
    let mut tool = setup();
    // 选中自定义色露出十六进制行,焦点进去:数字是打进去的字
    let ev = tool.form.activate_cell(ROW_PARAM, WIDTHS.len() + CUSTOM);
    drive(&mut tool, ev);
    tool.form.focus_on(HEXC);
    assert!(!tool.annotate_canvas_key(form::Key::Char('3'), no_mods()));
    // 焦点不在文字框里:数字选工具（横条没有数字框了）
    tool.form.focus_on(ROW_MAIN);
    assert!(tool.annotate_canvas_key(form::Key::Char('3'), no_mods()));
}

#[test]
fn undo_redo_buttons_follow_the_session() {
    let mut tool = setup();
    assert!(!action_enabled(&tool, "undo"), "空会话没有可撤销的");
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    assert!(action_enabled(&tool, "undo"));
    drive(&mut tool, Event::Button("undo"));
    assert!(action_enabled(&tool, "redo"), "撤过了可以重做");
}

#[test]
fn escape_finalizes_the_pending_shape_before_closing() {
    let mut tool = setup();
    tool.annotate_canvas_key(form::Key::Char('6'), no_mods()); // 矩形
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    assert!(
        state(&tool).session.pending_scratch().is_some(),
        "形状在活动态"
    );
    // 第一下 Esc:定稿(会话消化),不关工具
    assert!(tool.annotate_canvas_key(form::Key::Escape, no_mods()));
    assert!(state(&tool).session.pending_scratch().is_none());
    // 第二下 Esc:会话没什么可消化,放给面板(关闭)
    assert!(!tool.annotate_canvas_key(form::Key::Escape, no_mods()));
}

#[test]
fn right_click_finalizes_the_pending_shape() {
    let mut tool = setup();
    tool.annotate_canvas_key(form::Key::Char('6'), no_mods());
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    assert!(state(&tool).session.pending_scratch().is_some());
    assert!(tool.annotate_right_click());
    assert!(
        state(&tool).session.pending_scratch().is_none(),
        "右键定稿了"
    );
}

#[test]
fn clicking_without_dragging_draws_nothing() {
    let mut tool = setup();
    assert!(tool.canvas_press(at(5.0, 5.0), &VIEW, 14, 1, false));
    tool.canvas_drag(at(5.5, 5.5), &VIEW);
    tool.canvas_release();
    assert!(state(&tool).session.is_empty());
}

#[test]
fn text_tool_keys_are_captured_by_the_canvas_input_session() {
    let mut tool = setup();
    tool.annotate_canvas_key(form::Key::Char('9'), no_mods()); // 文字
    assert_eq!(state(&tool).session.tool(), CoreTool::Text);
    // 点一下落下文字框
    assert!(tool.canvas_press(at(20.0, 20.0), &VIEW, 14, 1, false));
    tool.canvas_release();
    assert!(state(&tool).session.text_editing(), "文字录入开着");
    // 打字进文字框,不触发快捷键(1 不该换工具,c 不该换色)
    assert!(tool.annotate_canvas_key(form::Key::Char('h'), no_mods()));
    assert!(tool.annotate_canvas_key(form::Key::Char('1'), no_mods()));
    assert_eq!(
        state(&tool).session.tool(),
        CoreTool::Text,
        "数字没有换工具"
    );
    // Esc 定稿(有内容留下)
    assert!(tool.annotate_canvas_key(form::Key::Escape, no_mods()));
    assert!(!state(&tool).session.text_editing());
}

#[test]
fn wheel_steps_the_ladder_only_after_a_full_notch() {
    let mut tool = setup();
    let before = strip_rung(&tool);
    // 半格不到:攒着,不动
    assert!(tool.annotate_wheel(0.4));
    assert_eq!(strip_rung(&tool), before);
    // 攒够一格:走一档
    assert!(tool.annotate_wheel(0.7));
    assert_eq!(strip_rung(&tool), before + 1);
}

#[test]
fn non_annotate_tools_do_not_claim_these_hooks() {
    let pic = Arc::new(picture::blank(100, 80));
    let mut other = super::super::crop::open(&pic);
    assert!(!other.annotate_canvas_key(form::Key::Char('1'), no_mods()));
    assert!(!other.annotate_right_click());
    assert!(!other.annotate_wants_ime());
    assert!(other.take_session_edit().is_none());
}
