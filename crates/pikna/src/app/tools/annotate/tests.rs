//! Tests for the Snipaste-aligned annotation toolbar wiring, sub-bars, wheel tuning,
//! visual color picker, `⋮` output options, and contextual Scheme 2 shortcuts.

use std::sync::Arc;

use super::*;
use crate::edit::EditOp;
use crate::picture;
use crate::ui::form::{self, Event, Seg};

const VIEW: View = View {
    zoom: 2.0,
    ox: 10.0,
    oy: 20.0,
};

fn setup() -> Tool {
    open(&Arc::new(picture::blank(100, 80)))
}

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
    tool.as_annotate().expect("is annotate tool")
}

fn drive(tool: &mut Tool, ev: Event) {
    tool.on_event_for_test(ev);
}

fn strip_tool(tool: &Tool) -> Option<usize> {
    match tool.form.segments(ROW_MAIN).and_then(|s| s.segs.first()) {
        Some(Seg::Icons { selected, .. }) => *selected,
        _ => panic!("first segment of ROW_MAIN must be tool icons"),
    }
}

fn has_palette(tool: &Tool) -> bool {
    tool.form
        .segments(ROW_PARAM)
        .is_some_and(|s| s.segs.iter().any(|seg| matches!(seg, Seg::Palette { .. })))
}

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
    assert!(tool.canvas_press_with(from, &VIEW, 14, 1, false, GestureMods::default()));
    assert!(tool.canvas_drag(to, &VIEW));
    assert!(tool.canvas_release());
}

#[test]
fn main_strip_has_nine_snipaste_tools_and_20_color_palette_hides_on_mosaic_and_eraser() {
    let mut tool = setup();
    let main = tool.form.segments(ROW_MAIN).expect("ROW_MAIN is segments");
    let count = main.segs.iter().find_map(|seg| match seg {
        Seg::Icons { icons, .. } => Some(icons.len()),
        _ => None,
    });
    assert_eq!(count, Some(9));
    assert!(has_palette(&tool));
    assert!(tool.form.is_hidden(ROW_MORE));
    assert!(tool.form.is_hidden(ROW_HEX));

    // Mosaic (5) and Eraser (9) hide the color palette.
    assert!(tool.annotate_canvas_key(form::Key::Char('5'), no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Mosaic);
    assert!(!has_palette(&tool), "palette must be hidden on Mosaic/Blur");

    assert!(tool.annotate_canvas_key(form::Key::Char('9'), no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Eraser);
    assert!(!has_palette(&tool), "palette must be hidden on Eraser");

    // Switching back to Magnifier (8) via clicking ROW_MAIN cell 7 restores the 20-color palette.
    let ev = tool.form.activate_cell(ROW_MAIN, 7);
    drive(&mut tool, ev);
    assert_eq!(state(&tool).session.tool(), CoreTool::Magnifier);
    assert!(has_palette(&tool));
}

#[test]
fn digits_1_through_9_select_snipaste_tool_groups_and_sync_strip() {
    let mut tool = setup();
    for d in 1..=9u32 {
        let ch = char::from_digit(d, 10).unwrap();
        assert!(tool.annotate_canvas_key(form::Key::Char(ch), no_mods()));
        assert_eq!(
            state(&tool).session.tool(),
            CoreTool::from_digit(d).unwrap()
        );
        assert_eq!(strip_tool(&tool), Some((d - 1) as usize));
    }
}

#[test]
fn wheel_over_individual_size_dot_tunes_that_slot_and_wheel_over_pills_tunes_values() {
    let mut tool = setup();
    // Shape (1): slot 0..4 are the 5 SizeDots at flat sub 0..5.
    let before = state(&tool).session.width_slots()[2];
    drive(
        &mut tool,
        Event::Wheel {
            field: ROW_PARAM,
            sub: 2,
            delta: 1,
        },
    );
    assert!(state(&tool).session.width_slots()[2] > before);

    // Wheel over Rect (`shape_rect`) adjusts corner radius smoothly.
    let cr_sub = tool.form.segments(ROW_PARAM).unwrap().cell_count();
    let rect_flat = (0..cr_sub)
        .find(|&f| tool.form.segments(ROW_PARAM).unwrap().action_id(f) == Some("shape_rect"))
        .expect("shape_rect toggle exists on Shape");
    drive(
        &mut tool,
        Event::Wheel {
            field: ROW_PARAM,
            sub: rect_flat,
            delta: 3,
        },
    );
    assert_eq!(state(&tool).session.shape_corner_radius(), 6);
    // Wheeling Rect opens CornerRadius immediately (Snipaste parity); clicking closes then reopens.
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::CornerRadius { value: 6, .. })
    ));
    drive(&mut tool, Event::Button("shape_rect"));
    assert!(tool.annotate_popup_spec().is_none());
    drive(&mut tool, Event::Button("shape_rect"));
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::CornerRadius { value: 6, .. })
    ));
    tool.annotate_popup_action(PopupAction::SetCornerRadius(14));
    assert_eq!(state(&tool).session.shape_corner_radius(), 14);

    // Clicking LineStyle dropdown opens graphical DropList; picking Dashed applies & closes.
    drive(&mut tool, Event::Button("line_style"));
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::DropList {
            anchor_id: "line_style",
            ..
        })
    ));
    tool.annotate_popup_action(PopupAction::PickDrop("line_style", 1));
    assert_eq!(state(&tool).session.shape_line_style(), LineStyle::Dashed);
    assert!(tool.annotate_popup_spec().is_none());
}

#[test]
fn tab_f_l_r_m_shortcuts_drive_sub_modes_and_settings() {
    let mut tool = setup();
    // Tool 1 (Shape): Tab switches Rect <-> Ellipse, F toggles fill, L cycles line style, R cycles corner radius.
    assert_eq!(state(&tool).session.shape_kind(), ShapeKind::Rect);
    assert!(tool.annotate_canvas_key(form::Key::Char('f'), no_mods()));
    assert!(state(&tool).session.shape_filled());
    assert!(tool.annotate_canvas_key(form::Key::Char('r'), no_mods()));
    assert!(state(&tool).session.shape_corner_radius() > 0);
    assert!(tool.annotate_canvas_key(form::Key::Char('l'), no_mods()));
    assert_eq!(state(&tool).session.shape_line_style(), LineStyle::Dashed);
    assert!(tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    assert_eq!(state(&tool).session.shape_kind(), ShapeKind::Ellipse);

    // Tool 2 (Line): Tab toggles arrow on/off, ',' / '.' cycle start & end caps.
    assert!(tool.annotate_canvas_key(form::Key::Char('2'), no_mods()));
    assert!(state(&tool).session.arrow_on());
    assert!(tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    assert!(!state(&tool).session.arrow_on());
    assert!(tool.annotate_canvas_key(form::Key::Char(','), no_mods()));
    assert!(state(&tool).session.arrow_on());
    assert_eq!(state(&tool).session.start_cap(), CapStyle::TBar);

    // Tool 5 (Mosaic): M toggles Blur, Tab cycles Freehand -> Rect -> Ellipse.
    assert!(tool.annotate_canvas_key(form::Key::Char('5'), no_mods()));
    assert!(tool.annotate_canvas_key(form::Key::Char('m'), no_mods()));
    assert!(state(&tool).session.mosaic_blur());
    assert!(tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    assert_eq!(state(&tool).session.mosaic_area(), BrushArea::Rect);
    assert!(tool.annotate_canvas_key(form::Key::Tab, no_mods()));
    assert_eq!(state(&tool).session.mosaic_area(), BrushArea::Ellipse);
    // Wheel on the inline strength slider adjusts mosaic strength directly.
    let segs = tool.form.segments(ROW_PARAM).unwrap();
    let slider_flat = (0..segs.cell_count())
        .find(|&f| segs.action_id(f) == Some("mosaic_strength"))
        .expect("mosaic_strength inline slider exists");
    let before_lvl = state(&tool).session.mosaic_strength();
    drive(
        &mut tool,
        Event::Wheel {
            field: ROW_PARAM,
            sub: slider_flat,
            delta: 4,
        },
    );
    assert_eq!(state(&tool).session.mosaic_strength(), before_lvl + 4);
}

#[test]
fn more_menu_toggles_output_shadow_and_border_and_flattens_with_frame() {
    let mut tool = setup();
    drive(&mut tool, Event::Button("more"));
    assert!(!tool.form.is_hidden(ROW_MORE));
    drive(&mut tool, Event::Button("out_shadow"));
    drive(&mut tool, Event::Button("out_border"));
    assert!(state(&tool).session.output_shadow_on());
    assert!(state(&tool).session.output_border_on());

    let Some(EditOp::AnnotateSheet(sheet)) = tool.take_session_edit() else {
        panic!("expected AnnotateSheet with active output frame");
    };
    assert!(sheet.frame.shadow.is_some());
    assert!(sheet.frame.border.is_some());
}

#[test]
fn visual_color_picker_toggles_from_current_color_swatch_and_syncs_hsv_and_hex() {
    let mut tool = setup();
    drive(&mut tool, Event::Button("color_picker"));
    assert!(!tool.form.is_hidden(ROW_HUE));
    assert!(!tool.form.is_hidden(ROW_HEX));

    // Typing hex updates session color without leaving hex input.
    tool.form.focus_on(ROW_HEX);
    assert!(tool.form.wants_text());
    // Digits must yield to the hex input.
    assert!(!tool.annotate_canvas_key(form::Key::Char('3'), no_mods()));
    tool.form.set_input(ROW_HEX, "");
    for c in "00ff80".chars() {
        let ev = tool.form.insert_text(&c.to_string());
        drive(&mut tool, ev);
    }
    assert_eq!(state(&tool).session.color(), 0xFF00_FF80);
    assert_eq!(tool.form.focused(), Some(ROW_HEX));
}

#[test]
fn strokes_flatten_into_one_step_and_undo_redo_follow_session() {
    let mut tool = setup();
    tool.annotate_canvas_key(form::Key::Char('3'), no_mods()); // Pen
    assert!(!action_enabled(&tool, "undo"));
    drag(&mut tool, at(5.0, 5.0), at(30.0, 20.0));
    assert!(action_enabled(&tool, "undo"));
    drive(&mut tool, Event::Button("undo"));
    assert!(action_enabled(&tool, "redo"));
    drive(&mut tool, Event::Button("redo"));
    assert!(!state(&tool).session.is_empty());

    let Some(EditOp::AnnotateSheet(sheet)) = tool.take_session_edit() else {
        panic!("expected AnnotateSheet");
    };
    assert!(sheet.ink.is_some());
    assert!(tool.take_session_edit().is_none());
}

#[test]
fn text_mode_captures_typing_and_ctrl_b_i_o_h_formatting_chords() {
    let mut tool = setup();
    tool.annotate_canvas_key(form::Key::Char('6'), no_mods()); // Text
    assert!(tool.canvas_press_with(at(20.0, 20.0), &VIEW, 14, 1, false, GestureMods::default()));
    tool.canvas_release();
    assert!(state(&tool).session.text_editing());

    assert!(tool.annotate_canvas_key(form::Key::Char('h'), no_mods()));
    assert!(tool.annotate_canvas_key(form::Key::Char('1'), no_mods()));
    assert_eq!(state(&tool).session.tool(), CoreTool::Text);

    assert!(tool.annotate_canvas_key(form::Key::Char('b'), ctrl()));
    assert!(state(&tool).session.text_bold());
    assert!(tool.annotate_canvas_key(form::Key::Char('i'), ctrl()));
    assert!(state(&tool).session.text_italic());
    assert!(tool.annotate_canvas_key(form::Key::Char('h'), ctrl()));
    assert!(state(&tool).session.text_bg_box());

    // Esc commits non-empty text.
    assert!(tool.annotate_canvas_key(form::Key::Escape, no_mods()));
    assert!(!state(&tool).session.text_editing());
}

#[test]
fn ctrl_c_and_ctrl_s_emit_copy_and_save_button_events() {
    let mut tool = setup();
    assert_eq!(
        tool.annotate_canvas_event(form::Key::Char('c'), ctrl()),
        Some(Event::Button("copy"))
    );
    assert_eq!(
        tool.annotate_canvas_event(form::Key::Char('s'), ctrl()),
        Some(Event::Button("save"))
    );
}

#[test]
fn wheel_steps_param_after_full_notch() {
    let mut tool = setup();
    let before = state(&tool).session.width();
    assert!(tool.annotate_wheel(0.4));
    assert_eq!(state(&tool).session.width(), before);
    assert!(tool.annotate_wheel(0.7));
    assert!(state(&tool).session.width() > before);
}

#[test]
fn all_nine_tools_fit_cleanly_within_compact_snipaste_width_in_both_languages() {
    use crate::i18n::{with_lang, Lang};
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            let mut tool = setup();
            tool.form.set_dock(0.0);
            for d in 1..=9u32 {
                let ch = char::from_digit(d, 10).unwrap();
                assert!(tool.annotate_canvas_key(form::Key::Char(ch), no_mods()));
                tool.form.layout(1600, 1000, 14);
                let (w, h) = tool.form.min_window();
                let em = tool.form.em();
                assert!(
                    w <= (47.0 * em as f32).round() as i32,
                    "{lang:?} tool {d} too wide: {w}px ({:.1} em)",
                    w as f32 / em as f32
                );
                assert!(
                    h <= 80,
                    "{lang:?} tool {d} strip too tall: {h}px (expected ~72px flush dual-row)"
                );
            }
        });
    }
}

#[test]
fn non_annotate_tools_do_not_claim_annotate_hooks() {
    let pic = Arc::new(picture::blank(100, 80));
    let mut other = super::super::crop::open(&pic);
    assert!(!other.annotate_canvas_key(form::Key::Char('1'), no_mods()));
    assert!(!other.annotate_right_click());
    assert!(!other.annotate_wants_ime());
    assert!(other.take_session_edit().is_none());
}

#[test]
fn v3_row1_actions_font_family_counter_scale_smooth_popovers_and_shortcuts() {
    let mut tool = setup();
    // Row 1 OCR [A], Discard ✕, Finish ✓ actions.
    assert!(matches!(
        tool.on_event(Event::Button("ocr")),
        Outcome::Run(Action::Ocr)
    ));
    assert!(matches!(
        tool.on_event(Event::Button("discard")),
        Outcome::Discard
    ));
    assert!(matches!(
        tool.on_event(Event::Button("finish")),
        Outcome::Close
    ));

    // Text: FontFamily dropdown & wheel, TextOutline/TextBg popovers.
    assert!(tool.annotate_canvas_key(form::Key::Char('6'), no_mods()));
    tool.form.set_dock(0.0);
    drive(&mut tool, Event::Button("font_family"));
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::DropList {
            anchor_id: "font_family",
            ..
        })
    ));
    tool.annotate_popup_action(PopupAction::PickDrop("font_family", 2));
    assert_eq!(state(&tool).session.font_family(), FontFamily::Hei);
    // Left-click toggles text_outline; right-click opens TextOutline style popover.
    assert!(!state(&tool).session.text_outline());
    drive(&mut tool, Event::Button("text_outline"));
    assert!(state(&tool).session.text_outline());
    assert!(tool.annotate_popup_spec().is_none());
    assert!(tool.annotate_right_click_bar_id("text_outline"));
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::TextOutline { .. })
    ));
    tool.annotate_popup_action(PopupAction::SetTextOutlineWidth(4));
    assert_eq!(state(&tool).session.text_outline_width(), 4);

    // Counter: separate Scale dropdown & popup (single dropdown on Row 2).
    assert!(tool.annotate_canvas_key(form::Key::Char('7'), no_mods()));
    drive(&mut tool, Event::Button("counter_scale"));
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::DropList {
            anchor_id: "counter_scale",
            ..
        })
    ));
    tool.annotate_popup_action(PopupAction::PickDrop("counter_scale", 8));
    assert_eq!(state(&tool).session.counter_scale(), 10);

    // Magnifier: smooth dot defaults ON (`●`), toggled by `S` key to crisp pixel mode (`■`).
    assert!(tool.annotate_canvas_key(form::Key::Char('8'), no_mods()));
    assert!(state(&tool).session.mag_smooth());
    assert!(tool.annotate_canvas_key(form::Key::Char('s'), no_mods()));
    assert!(!state(&tool).session.mag_smooth());

    // ColorPicker alpha + custom slot + eyedropper arming.
    drive(&mut tool, Event::Button("color_picker"));
    assert!(matches!(
        tool.annotate_popup_spec(),
        Some(PopupSpec::ColorPicker { .. })
    ));
    tool.annotate_popup_action(PopupAction::SetAlpha(140));
    assert_eq!(state(&tool).session.alpha(), 140);
    tool.annotate_popup_action(PopupAction::SaveCustomSlot);
    assert_eq!(state(&tool).session.custom_slots().len(), 1);
    tool.annotate_popup_action(PopupAction::StartEyedropper);
    assert!(tool.annotate_eyedropper_active());
    assert!(tool.annotate_right_click());
    assert!(!tool.annotate_eyedropper_active());

    // PaletteSwap event updates session palette order.
    let (p0, p1) = (
        state(&tool).session.palette()[0],
        state(&tool).session.palette()[1],
    );
    drive(
        &mut tool,
        Event::PaletteSwap {
            field: ROW_PARAM,
            a: 0,
            b: 1,
        },
    );
    assert_eq!(state(&tool).session.palette()[0], p1);
    assert_eq!(state(&tool).session.palette()[1], p0);

    // Single-letter aliases, Delete, Arrows nudge, Ctrl+Shift+C/V, Ctrl+Shift+Z.
    assert!(tool.annotate_canvas_key(form::Key::Char('1'), no_mods()));
    drag(&mut tool, at(10.0, 10.0), at(40.0, 30.0));
    assert!(tool.annotate_canvas_key(form::Key::Right, no_mods()));
    let shift_ctrl = form::Mods {
        ctrl: true,
        shift: true,
        ..form::Mods::default()
    };
    assert!(tool.annotate_canvas_key(form::Key::Char('c'), shift_ctrl));
    assert!(tool.annotate_canvas_key(form::Key::Char('v'), shift_ctrl));
    assert!(tool.annotate_canvas_key(form::Key::Delete, no_mods()));
    assert!(tool.annotate_canvas_key(form::Key::Char('z'), shift_ctrl));
    assert!(state(&tool).session.is_empty());
}

#[test]
fn clicking_active_tool_or_pressing_0_deselects_and_split_strip_has_variable_widths() {
    let mut tool = setup();
    assert_eq!(strip_tool(&tool), Some(0));
    assert!(!tool.form.is_hidden(ROW_PARAM));

    // Clicking active tool cell 0 deselects it and hides ROW_PARAM.
    let ev = tool.form.activate_cell(ROW_MAIN, 0);
    drive(&mut tool, ev);
    assert_eq!(strip_tool(&tool), None);
    assert_eq!(state(&tool).session.active_tool(), None);
    assert!(tool.form.is_hidden(ROW_PARAM));

    // Clicking cell 0 again re-activates Shape.
    let ev = tool.form.activate_cell(ROW_MAIN, 0);
    drive(&mut tool, ev);
    assert_eq!(strip_tool(&tool), Some(0));
    assert_eq!(state(&tool).session.active_tool(), Some(CoreTool::Shape));
    assert!(!tool.form.is_hidden(ROW_PARAM));

    // Pressing '0' toggles deselection cleanly.
    assert!(tool.annotate_canvas_key(form::Key::Char('0'), no_mods()));
    assert_eq!(state(&tool).session.active_tool(), None);
    assert!(tool.annotate_canvas_key(form::Key::Char('0'), no_mods()));
    assert_eq!(state(&tool).session.active_tool(), Some(CoreTool::Shape));

    // Split-strip floating mode: Row 1 stays single-row fixed width, Row 2 is separate & variable width.
    tool.set_split_strip(true);
    tool.form.set_dock(0.0);
    assert!(tool.form.is_hidden(ROW_PARAM));
    let measure = |f: &mut form::Form| -> (i32, i32) {
        let mut sz = (1, 1);
        for _ in 0..4 {
            f.layout(sz.0, sz.1, 14);
            let (w, h) = f.min_window();
            let next = (w.max(1), h.max(1));
            if next == sz {
                break;
            }
            sz = next;
        }
        sz
    };

    let mut row1_widths = Vec::new();
    let mut sub_widths = Vec::new();
    for d in 1..=9u32 {
        let ch = char::from_digit(d, 10).unwrap();
        assert!(tool.annotate_canvas_key(form::Key::Char(ch), no_mods()));
        let (r1w, r1h) = measure(&mut tool.form);
        assert!(
            r1h <= 36,
            "split-strip Row 1 height must stay single-row, got {r1h}px"
        );
        row1_widths.push(r1w);
        let sub = tool
            .annotate_sub_form_mut()
            .expect("Row 2 sub-form must exist when tool active");
        let (sw, sh) = measure(sub);
        assert!(sh <= 36, "Row 2 height must stay single-row, got {sh}px");
        sub_widths.push(sw);
    }

    assert!(
        row1_widths.iter().all(|&w| w == row1_widths[0]),
        "Row 1 width must stay fixed across all 9 tools: {row1_widths:?}"
    );
    let shape_w = sub_widths[0];
    let pen_w = sub_widths[2];
    let counter_w = sub_widths[6];
    let mag_w = sub_widths[7];
    let eraser_w = sub_widths[8];
    assert!(
        eraser_w < counter_w && counter_w < pen_w && pen_w < shape_w,
        "expected variable Row 2 widths Eraser < Counter < Pen < Shape, got {sub_widths:?}"
    );
    assert!(
        eraser_w < row1_widths[0],
        "Eraser ({eraser_w}px) must be narrower than Row 1 ({}px)",
        row1_widths[0]
    );
    assert!(
        mag_w > row1_widths[0],
        "Magnifier ({mag_w}px) should be wider than Row 1 ({}px)",
        row1_widths[0]
    );

    // Deselecting in split-strip mode completely hides `annotate_sub_form()`.
    assert!(tool.annotate_canvas_key(form::Key::Char('0'), no_mods()));
    assert!(tool.annotate_sub_form().is_none());
}

#[test]
fn split_strip_row2_size_dots_palette_slider_and_area_toggles_update_session() {
    let mut tool = setup();
    tool.set_split_strip(true);
    tool.form.set_dock(0.0);

    // Select SizeDots slot 3 via `sub_form` and route Event::Changed(0 -> ROW_PARAM).
    let (dot_x, dot_y) = {
        let sub = tool.annotate_sub_form_mut().expect("sub_form visible");
        sub.layout(600, 34, 14);
        let r = sub.segments(0).expect("segments at 0").cell_count();
        assert!(r > 5);
        // Slot 3 is the 4th SizeDot (x = 1 + 3*32 + 16 = 113, y = 17).
        (1 + 3 * 32 + 16, 17)
    };
    let ev = tool
        .annotate_sub_form_mut()
        .unwrap()
        .mouse_down_n(dot_x, dot_y, 1);
    let mapped = match ev {
        Event::Changed(0) => Event::Changed(ROW_PARAM),
        other => other,
    };
    drive(&mut tool, mapped);
    assert_eq!(state(&tool).session.width_slot(), 3);

    // Click Palette swatch index 6 (Green) on `sub_form`.
    let pal_pt = {
        let sub = tool.annotate_sub_form_mut().unwrap();
        let segs = sub.segments(0).unwrap();
        let flat = (0..segs.cell_count())
            .find(|&f| matches!(segs.locate(f), Some((si, 7)) if matches!(segs.segs.get(si), Some(Seg::Palette { .. }))))
            .expect("palette swatch index 6 exists");
        let ev = sub.activate_cell(0, flat);
        let _ = flat;
        ev
    };
    let mapped = match pal_pt {
        Event::Changed(0) => Event::Changed(ROW_PARAM),
        other => other,
    };
    drive(&mut tool, mapped);
    assert_eq!(state(&tool).session.palette_index(), Some(6));

    // Switch to Mosaic (5): toggle Rect on and back off to Freehand, and slide strength on `sub_form`.
    assert!(tool.annotate_canvas_key(form::Key::Char('5'), no_mods()));
    assert_eq!(state(&tool).session.mosaic_area(), BrushArea::Freehand);
    drive(&mut tool, Event::Button("mosaic_rect"));
    assert_eq!(state(&tool).session.mosaic_area(), BrushArea::Rect);
    drive(&mut tool, Event::Button("mosaic_rect"));
    assert_eq!(state(&tool).session.mosaic_area(), BrushArea::Freehand);

    let slider_ev = {
        let sub = tool.annotate_sub_form_mut().unwrap();
        sub.layout(400, 34, 14);
        let r = sub
            .cell_rect_by_id("mosaic_strength")
            .expect("mosaic_strength rect on sub_form");
        sub.mouse_down_n(r.right() - 32, r.y + r.h / 2, 1)
    };
    let before = state(&tool).session.mosaic_strength();
    let mapped = match slider_ev {
        Event::Changed(0) => Event::Changed(ROW_PARAM),
        other => other,
    };
    drive(&mut tool, mapped);
    assert_ne!(
        state(&tool).session.mosaic_strength(),
        before,
        "dragging inline strength slider on split Row 2 must update session strength"
    );
}

#[test]
fn v7_more_button_stays_neutral_action_mosaic_strip_width_and_compact_output_menu() {
    use crate::i18n::{with_lang, Lang};
    use crate::ui::canvas::Canvas;
    use crate::ui::text::Text;
    use crate::ui::theme::{DARK, LIGHT};

    let mut tool = setup();
    tool.set_split_strip(true);
    tool.form.set_dock(0.0);

    // Row 1 `more` (`⋮`) must be a neutral Seg::Actions trigger (never solid blue Seg::Toggles).
    let assert_more_is_action = |t: &Tool| {
        let main = t.form.segments(ROW_MAIN).expect("ROW_MAIN segments");
        let seg = main
            .segs
            .iter()
            .find(|seg| match seg {
                Seg::Actions { ids, .. } | Seg::Toggles { ids, .. } => ids.contains(&"more"),
                _ => false,
            })
            .expect("more segment present");
        assert!(
            matches!(seg, Seg::Actions { .. }),
            "more must be Seg::Actions, got {seg:?}"
        );
    };
    assert_more_is_action(&tool);
    drive(&mut tool, Event::Button("more"));
    drive(&mut tool, Event::Button("out_shadow"));
    drive(&mut tool, Event::Button("out_border"));
    assert_more_is_action(&tool);
    tool.annotate_popup_action(PopupAction::ToggleShadow);
    tool.annotate_popup_action(PopupAction::ToggleBorder);

    // Mosaic (5) Row 2 uses Icon::MosaicMode (then Icon::Blur when blurred) and measures ~360 px.
    assert!(tool.annotate_canvas_key(form::Key::Char('5'), no_mods()));
    let mosaic_icon = |t: &Tool| {
        let sub = t.annotate_sub_form().expect("sub_form visible on Mosaic");
        let segs = sub.segments(0).expect("segments at 0");
        segs.segs.iter().find_map(|s| match s {
            Seg::Actions { icons, ids, .. } => ids
                .iter()
                .zip(icons)
                .find(|(id, _)| **id == "mosaic_mode")
                .map(|(_, ic)| *ic),
            _ => None,
        })
    };
    assert_eq!(mosaic_icon(&tool), Some(Icon::MosaicMode));
    let sub = tool.annotate_sub_form_mut().unwrap();
    let mut sz = (1, 1);
    for _ in 0..4 {
        sub.layout(sz.0, sz.1, 14);
        let (w, h) = sub.min_window();
        let next = (w.max(1), h.max(1));
        if next == sz {
            break;
        }
        sz = next;
    }
    assert!(
        (358..=364).contains(&sz.0),
        "Mosaic Row 2 should align to Snipaste 360 px, got {} px",
        sz.0
    );
    assert!(tool.annotate_canvas_key(form::Key::Char('m'), no_mods()));
    assert_eq!(mosaic_icon(&tool), Some(Icon::Blur));

    // Compact OutputMenu geometry, hit-testing, wheel tuning, and multi-theme/locale painting.
    let spec = PopupSpec::OutputMenu {
        anchor_id: "more",
        title: "输出选项:".to_string(),
        shadow_label: "投影:".to_string(),
        border_label: "边框:".to_string(),
        shadow_on: false,
        shadow_px: 32,
        shadow_color: 0xFF80_8080,
        border_on: false,
        border_px: 1,
        border_color: 0xFF00_0000,
        picking_color: 0,
    };
    let (pw, ph) = spec.size(14, 16);
    assert!(pw <= 166 && ph <= 96, "OutputMenu too big: {pw}x{ph}");

    let mut text = Text::new();
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            for theme in [&LIGHT, &DARK] {
                let mut buf = vec![0u32; (pw * ph) as usize];
                let mut c = Canvas::with_theme(&mut buf, pw as usize, ph as usize, theme);
                spec.paint(&mut c, &mut text, 14, Some((pw as i32 - 30, 42)));
                assert!(buf.iter().any(|&px| px != buf[0]));
            }
        });
    }

    // Shadow row: checkbox toggle, spinbox +2/-2, border row swatch toggle, wheel tuning.
    let (sh_cb, _) = spec.mouse_down(18, 40, pw as i32, ph as i32, 14, &mut text);
    assert_eq!(sh_cb, Some(PopupAction::ToggleShadow));
    let (sh_up, _) = spec.mouse_down(pw as i32 - 42, 34, pw as i32, ph as i32, 14, &mut text);
    assert_eq!(sh_up, Some(PopupAction::SetShadowPx(34)));
    let (sh_dn, _) = spec.mouse_down(pw as i32 - 42, 46, pw as i32, ph as i32, 14, &mut text);
    assert_eq!(sh_dn, Some(PopupAction::SetShadowPx(30)));
    let (bd_sw, _) = spec.mouse_down(pw as i32 - 18, 66, pw as i32, ph as i32, 14, &mut text);
    assert_eq!(bd_sw, Some(PopupAction::ToggleOutputColorPicker(2)));
    assert_eq!(spec.wheel(1, 40, 14), Some(PopupAction::SetShadowPx(34)));
    assert_eq!(spec.wheel(2, 66, 14), Some(PopupAction::SetBorderPx(3)));
}

#[test]
fn annotate_zoom_wheel_keys_and_hints_follow_snipaste() {
    let mut tool = setup();

    // Active tool: plain wheel consumes to step parameter; Ctrl+0/1 yield to host zoom;
    // hint advertises Ctrl/Cmd+Wheel zoom.
    assert!(tool.annotate_wheel_with(1.0, false));
    assert!(tool
        .annotate_canvas_event(form::Key::Char('0'), ctrl())
        .is_none());
    assert!(tool
        .annotate_canvas_event(form::Key::Char('1'), ctrl())
        .is_none());
    let (_, active_hints) = tool.mode_hints().expect("active hints");
    assert!(active_hints.iter().any(|h| h.label == tr("缩放视图")));
    assert!(tool
        .annotate_canvas_event(form::Key::Char('+'), no_mods())
        .is_some());

    // Deselected with no object selected: plain wheel and +/- yield to viewer zoom.
    assert!(tool.annotate_canvas_key(form::Key::Char('0'), no_mods()));
    assert!(!tool.annotate_wheel_with(1.0, false));
    assert!(!tool.annotate_wheel_with(-1.0, true));
    assert!(tool
        .annotate_canvas_event(form::Key::Char('+'), no_mods())
        .is_none());
    assert!(tool
        .annotate_canvas_event(form::Key::Char('='), no_mods())
        .is_none());
    assert!(tool
        .annotate_canvas_event(form::Key::Char('-'), no_mods())
        .is_none());
    assert!(tool
        .annotate_canvas_event(form::Key::Char('_'), no_mods())
        .is_none());
    let (_, idle_hints) = tool.mode_hints().expect("deselected hints");
    assert!(idle_hints
        .iter()
        .any(|h| h.key == tr("滚轮") && h.label == tr("缩放视图")));

    // Text editing: Ctrl + +/=/-/_/0/1 yield to viewer zoom.
    assert!(tool.annotate_canvas_key(form::Key::Char('6'), no_mods()));
    let view = View {
        ox: 0.0,
        oy: 0.0,
        zoom: 1.0,
    };
    assert!(tool.canvas_press((40.0, 40.0), &view, 14, 1, false));
    assert!(tool.annotate_wants_ime());
    for ch in ['+', '=', '-', '_', '0', '1'] {
        assert!(
            tool.annotate_canvas_event(form::Key::Char(ch), ctrl())
                .is_none(),
            "Ctrl+{ch} should yield to host zoom during text editing"
        );
    }
    let (_, text_hints) = tool.mode_hints().expect("text hints");
    assert!(text_hints.iter().any(|h| h.label == tr("缩放视图")));
}
