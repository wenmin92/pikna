//! Headless unit tests for the Snipaste-aligned annotation session core.

use super::*;

struct FakeRaster;

impl TextRaster for FakeRaster {
    fn rasterize(&mut self, text: &str, size: u32) -> Option<(Vec<u8>, usize, usize, i32, i32)> {
        if text.is_empty() {
            return None;
        }
        let lines: Vec<&str> = text.split('\n').collect();
        let cols = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        if cols == 0 {
            return None;
        }
        let cw = (size as usize / 2).max(1);
        let lh = size as usize;
        let (w, h) = (cols * cw, lines.len() * lh);
        Some((vec![200u8; w * h], w, h, 0, 0))
    }
}

fn session() -> Session {
    Session::new((120, 90))
}

fn base() -> Bitmap {
    let mut rgb = vec![0u8; 120 * 90 * 3];
    for y in 0..90 {
        for x in 0..120 {
            let i = (y * 120 + x) * 3;
            rgb[i] = ((x * 2) % 255) as u8;
            rgb[i + 1] = ((y * 2) % 255) as u8;
            rgb[i + 2] = 140;
        }
    }
    Bitmap::from_rgb8(120, 90, &rgb)
}

fn raster() -> FakeRaster {
    FakeRaster
}

fn drag_stroke(s: &mut Session, from: (f64, f64), to: (f64, f64)) {
    drag_stroke_with(s, from, to, false);
}

fn drag_stroke_with(s: &mut Session, from: (f64, f64), to: (f64, f64), constrained: bool) {
    let b = base();
    s.press(from, 6.0, &mut raster());
    let steps = 8;
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        let moved = (at.0 - from.0).hypot(at.1 - from.1);
        s.drag_to_with(at, moved + 10.0, constrained);
    }
    s.release(&b);
}

#[test]
fn nine_snipaste_tool_groups_map_to_digits_1_through_9() {
    let expected = [
        (1, Tool::Shape),
        (2, Tool::Line),
        (3, Tool::Pen),
        (4, Tool::Marker),
        (5, Tool::Mosaic),
        (6, Tool::Text),
        (7, Tool::Counter),
        (8, Tool::Magnifier),
        (9, Tool::Eraser),
    ];
    for (digit, tool) in expected {
        assert_eq!(Tool::from_digit(digit), Some(tool));
        assert_eq!(Tool::from_index(tool.index()), Some(tool));
    }
    assert_eq!(Tool::from_digit(0), None);
    assert_eq!(Tool::from_digit(10), None);
    assert!(!Tool::Mosaic.uses_color());
    assert!(!Tool::Eraser.uses_color());
    assert!(Tool::Shape.uses_color());
    assert!(Tool::Magnifier.uses_color());
}

#[test]
fn a_dragged_pen_stroke_lands_in_ink_and_supports_line_styles() {
    let mut s = session();
    s.set_tool(Tool::Pen);
    assert!(s.step_line_or_connector(1));
    assert_eq!(s.pen_line_style(), LineStyle::Dashed);
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 10.0));
    assert!(!s.is_empty());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
    assert!(s.pending_scratch().is_none());
}

#[test]
fn a_mere_click_on_pen_draws_nothing() {
    let mut s = session();
    s.set_tool(Tool::Pen);
    let b = base();
    s.press((10.0, 10.0), 6.0, &mut raster());
    s.drag_to((10.5, 10.5), 1.0);
    s.release(&b);
    assert!(s.is_empty());
}

#[test]
fn shape_supports_rect_ellipse_fill_corner_radius_line_style_and_shift_square() {
    let mut s = session();
    s.set_tool(Tool::Shape);
    assert_eq!(s.shape_kind(), ShapeKind::Rect);

    // Shift-constrained drag produces a square.
    drag_stroke_with(&mut s, (10.0, 10.0), (45.0, 22.0), true);
    let Some(Pending::Shape {
        ink: Ink::Rect { w, h, .. },
        ..
    }) = s.pending()
    else {
        panic!("expected pending rect");
    };
    assert!(
        (*w - *h).abs() < 0.01,
        "Shift must constrain to square: {w}x{h}"
    );

    // Live style updates apply to the pending shape.
    assert!(s.step_corner_radius(3));
    assert_eq!(s.shape_corner_radius(), 6);
    assert!(s.toggle_fill_or_border());
    assert!(s.shape_filled());
    assert!(s.step_line_or_connector(1));
    assert_eq!(s.shape_line_style(), LineStyle::Dashed);

    // Tab converts pending Rect <-> Ellipse live.
    assert!(s.cycle_sub_mode());
    assert_eq!(s.shape_kind(), ShapeKind::Ellipse);
    assert!(matches!(
        s.pending(),
        Some(Pending::Shape {
            ink: Ink::Ellipse { filled: true, .. },
            ..
        })
    ));
    assert!(s.pending_scratch().is_some());
    s.right_click();
    assert!(s.pending().is_none());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
}

#[test]
fn line_tool_toggles_arrow_supports_eight_caps_and_polyline() {
    let mut s = session();
    s.set_tool(Tool::Line);
    assert!(s.arrow_on());
    assert_eq!(s.end_cap(), CapStyle::TaperedArrow);

    // Drag creates editable line/arrow; Tab turns arrow off and on cleanly.
    drag_stroke_with(&mut s, (10.0, 40.0), (60.0, 43.0), true);
    let Some(Pending::Shape {
        ink: Ink::Line {
            from, to, end_cap, ..
        },
        ..
    }) = s.pending()
    else {
        panic!("expected pending line");
    };
    assert_eq!(*end_cap, CapStyle::TaperedArrow);
    assert!(
        (from.1 - to.1).abs() < 0.5,
        "Shift snaps nearly-horizontal line to 0 deg"
    );

    assert!(s.cycle_sub_mode());
    assert!(!s.arrow_on());
    assert_eq!(s.effective_caps(), (CapStyle::None, CapStyle::None));

    // Stepping start_cap auto-enables arrow_on.
    s.step_start_cap(1);
    assert!(s.arrow_on());
    assert_eq!(s.start_cap(), CapStyle::TBar);
    s.right_click();

    // Clicking without dragging builds a multi-vertex polyline.
    let b = base();
    for pt in [(10.0, 10.0), (30.0, 25.0), (55.0, 15.0)] {
        s.press(pt, 6.0, &mut raster());
        s.release(&b);
    }
    assert_eq!(s.polyline_so_far().map(Vec::len), Some(3));
    s.enter();
    assert!(s.polyline_so_far().is_none());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
}

#[test]
fn each_width_dot_slot_can_be_tuned_independently_by_wheel() {
    let mut s = session();
    s.set_tool(Tool::Pen);
    let orig = s.width_slots().to_vec();
    assert_eq!(orig.len(), 5);
    // Tune slot 2 up and slot 0 down.
    s.tune_width_slot(2, 1);
    assert!(s.width_slots()[2] > orig[2]);
    assert_eq!(s.width_slot(), 2);
    assert_eq!(s.width_slots()[0], orig[0]);

    s.tune_width_slot(0, -1);
    assert!(s.width_slots()[0] < orig[0]);
    assert_eq!(s.width_slot(), 0);
}

#[test]
fn mosaic_supports_rect_ellipse_freehand_and_gaussian_blur_toggle() {
    let mut s = session();
    s.set_tool(Tool::Mosaic);
    assert!(!s.mosaic_blur());
    assert_eq!(s.mosaic_area(), BrushArea::Freehand);

    // Freehand mosaic brush
    drag_stroke(&mut s, (15.0, 60.0), (85.0, 65.0));
    assert_eq!(s.patches().count(), 1);

    // Cycle to Rect mosaic (area patches stay re-editable until finalized).
    assert!(s.cycle_sub_mode());
    assert_eq!(s.mosaic_area(), BrushArea::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 40.0));
    s.finalize_with_base(&base());
    assert_eq!(s.patches().count(), 2);

    // Toggle to Blur + Ellipse + adjust strength
    assert!(s.toggle_mosaic_blur());
    assert!(s.mosaic_blur());
    let before = s.mosaic_strength();
    s.step_mosaic_strength(3);
    assert_eq!(s.mosaic_strength(), before + 3);
    assert!(s.cycle_sub_mode());
    assert_eq!(s.mosaic_area(), BrushArea::Ellipse);
    drag_stroke(&mut s, (50.0, 10.0), (90.0, 45.0));
    s.finalize_with_base(&base());
    assert_eq!(s.patches().count(), 3);
}

#[test]
fn marker_supports_freehand_rect_and_ellipse_translucent_highlight() {
    let mut s = session();
    s.set_tool(Tool::Marker);
    assert_eq!(s.marker_area(), BrushArea::Freehand);
    assert_eq!(s.width_slots(), &[14, 20, 26, 32, 38]);

    // Rect translucent highlight
    s.set_marker_area(BrushArea::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 30.0));
    assert!(matches!(
        s.pending(),
        Some(Pending::Shape {
            ink: Ink::Rect { filled: true, .. },
            ..
        })
    ));
    s.right_click();
    assert!(s
        .ink_layer()
        .px
        .iter()
        .any(|&p| (p >> 24) > 0 && (p >> 24) < 255));

    // Picking a width dot exits area mode back to Freehand brush (Snipaste UX)
    s.set_marker_area(BrushArea::Ellipse);
    s.select_width_slot(2);
    assert_eq!(s.marker_area(), BrushArea::Freehand);
    assert_eq!(s.width(), 26);
}

#[test]
fn text_supports_bold_italic_outline_bg_box_and_live_editing() {
    let mut s = session();
    s.set_tool(Tool::Text);
    let mut r = raster();
    s.press((12.0, 16.0), 6.0, &mut r);
    assert!(s.text_editing());
    s.text_insert("Hi", &mut r);
    s.text_preedit("!");
    assert_eq!(s.text_session().unwrap().text(), "Hi");
    assert_eq!(s.text_session().unwrap().preedit(), "!");
    s.text_preedit("");
    s.toggle_text_bold();
    s.toggle_text_italic();
    s.toggle_text_bg_box();
    assert!(s.text_bold() && s.text_italic() && s.text_bg_box());
    assert!(s.pending_scratch().is_some());

    // Esc commits non-empty text into ink layer.
    assert!(s.escape());
    assert!(!s.text_editing());
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
}

#[test]
fn counter_auto_increments_rolls_back_on_undo_and_supports_styles() {
    let mut s = session();
    s.set_tool(Tool::Counter);
    let b = base();
    let mut r = raster();

    assert_eq!(s.counter_next(), 1);
    s.press((25.0, 25.0), 6.0, &mut r);
    s.release(&b);
    assert_eq!(s.counter_next(), 2);
    assert!(s.pending_scratch().is_some());

    // Cycle counter style live while pending.
    assert!(s.cycle_sub_mode());
    assert_eq!(s.counter_style(), CounterStyle::DoubleRing);

    // Undo pending #1 rolls counter_next back to 1.
    assert!(s.undo());
    assert_eq!(s.counter_next(), 1);

    // Place #1 then #2.
    s.press((25.0, 25.0), 6.0, &mut r);
    s.release(&b);
    s.press((65.0, 25.0), 6.0, &mut r);
    s.release(&b);
    assert_eq!(s.counter_next(), 3);
    s.right_click();
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
}

#[test]
fn magnifier_creates_zoomed_patch_supports_source_handle_and_atomic_undo() {
    let mut s = session();
    s.set_tool(Tool::Magnifier);
    let b = base();
    // Drag out source box (20,20)->(70,60): source = 50x40 centered at (45,40), lens expands by 2x to 100x80.
    drag_stroke(&mut s, (20.0, 20.0), (70.0, 60.0));
    assert!(s.pending_magnifier_patch(&b).is_some());
    assert_eq!(
        s.pending_handles().len(),
        8,
        "Snipaste Magnifier has 8 hollow lens resize handles only (no rotate, no orange dot)"
    );

    // Drag inside the inner source box to move source sampling point while lens stays put.
    let src = s.magnifier_source_handle().expect("source handle");
    s.press(src, 6.0, &mut raster());
    s.drag_to((10.0, 10.0), 35.0);
    s.release(&b);
    assert_eq!(s.magnifier_source_handle(), Some((10.0, 10.0)));
    assert!(s.pending_scratch().is_some(), "connector + border rendered");

    // Finalize commits patch + decorations atomically; one undo clears both.
    s.finalize_with_base(&b);
    assert_eq!(s.patches().count(), 1);
    assert!(s.ink_layer().px.iter().any(|&p| p != 0));
    assert!(s.undo());
    assert_eq!(s.patches().count(), 0);
    assert!(s.ink_layer().px.iter().all(|&p| p == 0));
}

#[test]
fn eraser_supports_freehand_rect_and_ellipse_modes() {
    let mut s = session();
    s.set_tool(Tool::Shape);
    s.set_shape_filled(true);
    drag_stroke(&mut s, (10.0, 10.0), (80.0, 70.0));
    s.right_click();
    let before = s.ink_layer().px.iter().filter(|&&p| p != 0).count();
    assert!(before > 500);

    // Rect eraser stays re-editable until finalized, then punches a hole.
    s.set_tool(Tool::Eraser);
    s.set_eraser_area(BrushArea::Rect);
    drag_stroke(&mut s, (20.0, 20.0), (50.0, 50.0));
    s.right_click();
    let after_rect = s.ink_layer().px.iter().filter(|&&p| p != 0).count();
    assert!(after_rect < before);

    // Ellipse eraser punches another hole.
    s.set_eraser_area(BrushArea::Ellipse);
    drag_stroke(&mut s, (52.0, 20.0), (76.0, 50.0));
    s.right_click();
    let after_ellipse = s.ink_layer().px.iter().filter(|&&p| p != 0).count();
    assert!(after_ellipse < after_rect);
}

#[test]
fn hover_cursor_hints_distinguish_handles_body_and_text() {
    let mut s = session();
    s.set_tool(Tool::Shape);
    drag_stroke(&mut s, (20.0, 20.0), (60.0, 50.0));
    assert_eq!(s.cursor_hit((20.0, 20.0), 5.0), CursorHint::ResizeNwSe);
    assert_eq!(s.cursor_hit((60.0, 20.0), 5.0), CursorHint::ResizeNeSw);
    assert_eq!(s.cursor_hit((40.0, 20.0), 5.0), CursorHint::ResizeNs);
    assert_eq!(s.cursor_hit((60.0, 35.0), 5.0), CursorHint::ResizeEw);
    assert_eq!(s.cursor_hit((40.0, 35.0), 5.0), CursorHint::Move);
    assert_eq!(s.cursor_hit((5.0, 5.0), 5.0), CursorHint::Crosshair);

    s.right_click();
    s.set_tool(Tool::Text);
    assert_eq!(s.cursor_hit((5.0, 5.0), 5.0), CursorHint::Text);
}

#[test]
fn output_frame_and_render_composite_expand_canvas_non_destructively() {
    let mut s = session();
    let b = base();
    s.toggle_output_border();
    s.toggle_output_shadow();
    assert!(!s.is_empty(), "active output frame counts as a real edit");
    let comp = s.render_composite(&b);
    assert!(comp.w > b.w && comp.h > b.h);
    // render_composite must not consume the session.
    assert!(!s.is_empty());

    let flat = s
        .flatten()
        .expect("flatten produces sheet with output frame");
    assert!(!flat.frame.is_empty());
    assert!(s.is_empty(), "flatten consumes the session");
}

#[test]
fn reselect_preserves_z_order_and_syncs_toolbar_state() {
    let mut s = session();
    let b = base();
    // Draw red rect at bottom.
    s.set_tool(Tool::Shape);
    s.pick_color(3); // Red
    s.set_shape_filled(true);
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 50.0));
    s.right_click();

    // Draw overlapping blue ellipse on top.
    s.set_shape_kind(ShapeKind::Ellipse);
    s.pick_color(7); // Cyan/blue
    drag_stroke(&mut s, (35.0, 35.0), (80.0, 75.0));
    s.right_click();

    // Switch to another tool and Ctrl+click inside the bottom filled rect (away from ellipse).
    s.set_tool(Tool::Shape);
    s.pick_color(0);
    s.set_shape_filled(false);
    s.press_with_mods(
        (15.0, 15.0),
        6.0,
        GestureMods {
            ctrl: true,
            ..GestureMods::default()
        },
        1,
        &mut raster(),
    );
    assert!(s.has_selected(), "clicking existing rect lifts it");
    assert_eq!(s.shape_kind(), ShapeKind::Rect);
    assert!(s.shape_filled(), "toolbar synced filled=true");
    assert_eq!(s.palette_index(), Some(3), "toolbar synced red color");

    // Re-color to yellow and finalize; ellipse must still stay on top at (42, 42).
    s.pick_color(5);
    s.release(&b);
    s.finalize_with_base(&b);
    let comp = s.render_composite(&b);
    let top_px = comp.px[42 * comp.w + 42] & 0x00FF_FFFF;
    let blue_rgb = COLORS[7] & 0x00FF_FFFF;
    assert_eq!(top_px, blue_rgb, "z-order preserved after re-edit");
    let bot_px = comp.px[15 * comp.w + 15] & 0x00FF_FFFF;
    let yellow_rgb = COLORS[5] & 0x00FF_FFFF;
    assert_eq!(bot_px, yellow_rgb, "bottom rect updated to yellow");
}

#[test]
fn rotation_shift_snap_and_text_shift_reset_horizontal() {
    let mut s = session();
    let b = base();
    s.set_tool(Tool::Shape);
    drag_stroke(&mut s, (30.0, 30.0), (70.0, 60.0));
    let stem = 24.0;
    let rot_pos = s
        .pending_handles_meta(stem)
        .into_iter()
        .find_map(|(k, p)| (k == HandleKind::Rotate).then_some(p))
        .expect("rect has rotate handle");
    assert!(s.pending_rotate_stem(stem).is_some());

    // Drag rotate handle to ~45 deg with Shift snap.
    s.press(rot_pos, 6.0, &mut raster());
    s.drag_to_with_mods(
        (80.0, 15.0),
        30.0,
        GestureMods {
            shift: true,
            ..GestureMods::default()
        },
        &mut raster(),
    );
    s.release(&b);
    let angle = match s.pending() {
        Some(Pending::Shape {
            ink: Ink::Rect { angle, .. },
            ..
        }) => *angle,
        other => panic!("expected rect, got {other:?}"),
    };
    let deg = angle.to_degrees();
    assert!(
        (deg / 15.0 - (deg / 15.0).round()).abs() < 1e-4 && deg.abs() > 1.0,
        "expected non-zero 15-degree snapped angle, got {deg}"
    );
    s.right_click();

    // Text rotate then Shift+corner drag resets angle back to 0.
    s.set_tool(Tool::Text);
    let mut r = raster();
    s.press((30.0, 30.0), 6.0, &mut r);
    s.text_insert("Hello", &mut r);
    s.escape();
    s.press((40.0, 36.0), 6.0, &mut r);
    s.release(&b);
    let text_rot = s
        .pending_handles_meta(stem)
        .into_iter()
        .find_map(|(k, p)| (k == HandleKind::Rotate).then_some(p))
        .expect("selected text has rotate handle");
    s.press(text_rot, 6.0, &mut r);
    s.drag_to_with_mods((80.0, 40.0), 30.0, GestureMods::default(), &mut r);
    s.release(&b);
    let corner = s
        .pending_handles_meta(stem)
        .into_iter()
        .find_map(|(k, p)| (k == HandleKind::Resize(0)).then_some(p))
        .expect("text has corner handle");
    s.press(corner, 6.0, &mut r);
    s.drag_to_with_mods(
        (corner.0 - 10.0, corner.1 - 10.0),
        14.0,
        GestureMods {
            shift: true,
            ..GestureMods::default()
        },
        &mut r,
    );
    s.release(&b);
    match s.pending() {
        Some(Pending::Text {
            ink: Ink::Text { angle, .. },
            ..
        }) => assert!(angle.abs() < 1e-6, "Shift+drag resets text to horizontal"),
        other => panic!("expected text, got {other:?}"),
    }
}

#[test]
fn ctrl_center_out_space_anchor_move_and_shift_pen_straighten() {
    let mut s = session();
    let b = base();
    let mut r = raster();

    // Ctrl draws symmetrically from anchor center.
    s.set_tool(Tool::Shape);
    s.press((50.0, 50.0), 6.0, &mut r);
    s.drag_to_with_mods(
        (70.0, 60.0),
        20.0,
        GestureMods {
            ctrl: true,
            ..GestureMods::default()
        },
        &mut r,
    );
    match s.pending() {
        Some(Pending::Shape {
            ink: Ink::Rect { x, y, w, h, .. },
            ..
        }) => {
            assert!((*x - 30.0).abs() < 0.01 && (*y - 40.0).abs() < 0.01);
            assert!((*w - 40.0).abs() < 0.01 && (*h - 20.0).abs() < 0.01);
        }
        other => panic!("expected rect, got {other:?}"),
    }
    // Space translates anchor + box mid-drag.
    s.drag_to_with_mods(
        (75.0, 65.0),
        25.0,
        GestureMods {
            space: true,
            ..GestureMods::default()
        },
        &mut r,
    );
    match s.pending() {
        Some(Pending::Shape {
            ink: Ink::Rect { x, y, w, h, .. },
            ..
        }) => {
            assert!((*x - 35.0).abs() < 0.01 && (*y - 45.0).abs() < 0.01);
            assert!((*w - 40.0).abs() < 0.01 && (*h - 20.0).abs() < 0.01);
        }
        other => panic!("expected rect, got {other:?}"),
    }
    s.release(&b);
    s.right_click();

    // Shift straightens freehand Pen into a 2-point segment.
    s.set_tool(Tool::Pen);
    s.press((10.0, 20.0), 6.0, &mut r);
    s.drag_to_with_mods((25.0, 35.0), 20.0, GestureMods::default(), &mut r);
    s.drag_to_with_mods(
        (60.0, 25.0),
        50.0,
        GestureMods {
            shift: true,
            ..GestureMods::default()
        },
        &mut r,
    );
    s.release(&b);
    s.right_click();
    assert!(!s.is_empty());
}

#[test]
fn clone_clipboard_nudge_scale_delete_and_clear_all_undo() {
    let mut s = session();
    let b = base();
    let mut r = raster();

    s.set_tool(Tool::Shape);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 30.0));
    assert!(s.nudge_selected(5.0, 3.0, &b));
    assert!(s.scale_selected(2, &mut r, &b));
    assert!(s.yank_selected(&b));

    // Paste creates a shifted clone.
    assert!(s.paste_selected(&b));
    assert!(s.has_selected());
    s.finalize_with_base(&b);

    // Ctrl+Drag clones selected shape.
    s.press((30.0, 25.0), 6.0, &mut r);
    s.release(&b);
    s.press_with_mods(
        (30.0, 25.0),
        6.0,
        GestureMods {
            ctrl: true,
            ..GestureMods::default()
        },
        1,
        &mut r,
    );
    s.drag_to_with_mods((60.0, 50.0), 30.0, GestureMods::default(), &mut r);
    s.release(&b);
    assert!(s.delete_selected());

    assert!(s.clear_all());
    assert!(s.is_empty());
    assert!(s.undo());
    assert!(!s.is_empty(), "Ctrl+Z restores cleared annotations");
}

#[test]
fn per_tool_color_alpha_memory_and_palette_swap() {
    let mut s = session();
    s.set_tool(Tool::Marker);
    assert_eq!(s.palette_index(), Some(DEFAULT_MARKER_COLOR_INDEX));
    assert_eq!(s.alpha(), DEFAULT_MARKER_ALPHA);

    s.set_tool(Tool::Shape);
    assert_eq!(s.palette_index(), Some(DEFAULT_COLOR_INDEX));
    assert_eq!(s.alpha(), 0xFF);

    s.pick_color(6);
    s.set_alpha(180);
    // Snipaste unifies opacity across all 9 tools (Marker uses Multiply at 100% by default).
    s.set_tool(Tool::Marker);
    assert_eq!(s.alpha(), 180);
    s.set_tool(Tool::Shape);
    assert_eq!(s.palette_index(), Some(6));
    assert_eq!(s.alpha(), 180);

    let (c0, c1) = (s.palette()[0], s.palette()[1]);
    s.swap_palette_colors(0, 1);
    assert_eq!(s.palette()[0], c1);
    assert_eq!(s.palette()[1], c0);
}

#[test]
fn counter_callout_tail_drag_and_text_session_selection() {
    let mut s = session();
    let b = base();
    let mut r = raster();

    // Dragging during Counter placement repositions `(cx, cy)` smoothly (no accidental tail).
    s.set_tool(Tool::Counter);
    s.press((40.0, 40.0), 6.0, &mut r);
    s.drag_to_with_mods((80.0, 65.0), 40.0, GestureMods::default(), &mut r);
    s.release(&b);
    match s.pending() {
        Some(Pending::Shape {
            ink: Ink::Counter { cx, cy, tail, .. },
            ..
        }) => {
            assert_eq!((*cx, *cy), (80.0, 65.0));
            assert_eq!(*tail, None);
        }
        other => panic!("expected repositioned counter without tail, got {other:?}"),
    }

    // Text selection, cut, paste, select-all.
    let mut ts = TextSession::new((0.0, 0.0));
    ts.insert("Hello World");
    ts.select_all();
    assert_eq!(ts.selected_text().as_deref(), Some("Hello World"));
    assert_eq!(ts.cut().as_deref(), Some("Hello World"));
    assert!(ts.empty());
    ts.paste("Pikna\nV3");
    assert_eq!(ts.text(), "Pikna\nV3");
    ts.set_caret_from_rel(20.0, 30.0, 20);
    assert_eq!(ts.caret_line_col().0, 1);
}

#[test]
fn tool_deselection_two_stage_right_click_and_reselect_existing_op() {
    let mut s = session();
    let b = base();
    let mut r = raster();

    assert_eq!(s.active_tool(), Some(Tool::Shape));
    drag_stroke(&mut s, (10.0, 10.0), (50.0, 40.0));
    assert!(s.has_selected());

    // Stage 1 right-click finalizes pending shape while keeping tool active.
    s.right_click_with_base(&b);
    assert!(!s.has_selected());
    assert_eq!(s.active_tool(), Some(Tool::Shape));

    // Stage 2 right-click on idle canvas deselects the active tool.
    s.right_click_with_base(&b);
    assert_eq!(s.active_tool(), None);
    assert_eq!(s.cursor_hit((100.0, 80.0), 6.0), CursorHint::Default);

    // Clicking empty canvas while deselected returns false (yields to host).
    assert!(!s.press((100.0, 80.0), 6.0, &mut r));
    assert_eq!(s.active_tool(), None);

    // Clicking an existing annotation lifts it for re-editing and re-activates its tool.
    assert!(s.press((10.0, 25.0), 6.0, &mut r));
    s.release(&b);
    assert!(s.has_selected());
    assert_eq!(s.active_tool(), Some(Tool::Shape));
}

#[test]
fn chronological_z_order_mosaic_over_ink_eraser_on_patch_and_magnifier_over_ink() {
    // Clean white 120x90 base so any red ink or blur/mosaic change is unambiguous.
    let white = Bitmap::from_rgb8(120, 90, &vec![255u8; 120 * 90 * 3]);
    let mut s = Session::new((120, 90));
    let mut r = raster();

    // 1. Draw an opaque red horizontal Pen stroke from (10, 30) to (70, 30).
    s.set_tool(Tool::Pen);
    s.pick_color(3); // Red (0xFFFF_0000 or similar strong red)
    let stroke_color = s.color();
    assert!(s.press((10.0, 30.0), 6.0, &mut r));
    for i in 1..=6 {
        let at = (10.0 + i as f64 * 10.0, 30.0);
        s.drag_to_with_mods(at, (i * 10) as f64, GestureMods::default(), &mut r);
    }
    s.release(&white);
    s.finalize_with_base(&white);
    let after_ink = s.render_composite(&white);
    let ink_px = after_ink.px[30 * 120 + 40];
    assert_eq!(
        ink_px, stroke_color,
        "pen stroke should paint solid stroke color at (40, 30)"
    );

    // 2. Apply Mosaic Rect over (20..60, 15..45) covering the earlier red ink.
    s.set_tool(Tool::Mosaic);
    s.set_mosaic_area(BrushArea::Rect);
    assert!(s.press((20.0, 15.0), 6.0, &mut r));
    s.drag_to_with_mods((60.0, 45.0), 50.0, GestureMods::default(), &mut r);
    s.release(&white);
    s.finalize_with_base(&white);

    let after_mosaic = s.render_composite(&white);
    let redacted_px = after_mosaic.px[30 * 120 + 40];
    assert_ne!(
        redacted_px, stroke_color,
        "mosaic placed AFTER red ink must redact/mix the sharp stroke pixel at (40, 30)"
    );
    // Uncovered red ink outside the mosaic stays intact.
    assert_eq!(after_mosaic.px[30 * 120 + 14], stroke_color);

    // 3. Apply Eraser Rect over the mosaic patch around (30..50, 20..40) -> clean white base!
    s.set_tool(Tool::Eraser);
    s.set_eraser_area(BrushArea::Rect);
    assert!(s.press((30.0, 20.0), 6.0, &mut r));
    s.drag_to_with_mods((50.0, 40.0), 30.0, GestureMods::default(), &mut r);
    s.release(&white);
    s.finalize_with_base(&white);

    let after_erase = s.render_composite(&white);
    assert_eq!(
        after_erase.px[30 * 120 + 40],
        0xFFFF_FFFF,
        "eraser placed AFTER mosaic patch must restore clean base pixel"
    );

    // 4. Magnifier whose source sits over the un-erased red stroke at (14, 30) magnifies red ink!
    s.set_tool(Tool::Magnifier);
    s.set_mag_zoom(2.0);
    s.set_mag_border(false);
    let mag = PendingMagnifier {
        x: 76.0,
        y: 50.0,
        w: 36.0,
        h: 32.0,
        source: (14.0, 30.0),
        zoom: 2.0,
        ellipse: false,
        radius: 0,
        border: false,
        clear_content: false,
        smooth: false,
        connector: MagConnector::LineOnly,
        color: stroke_color,
        width: 2,
        angle: 0.0,
        anchor: (76.0, 50.0),
        drawing: false,
        source_custom: true,
        patch: None,
    };
    s.pending = Some(Pending::Magnifier(mag));
    s.refresh_magnifier(&white);
    s.finalize_with_base(&white);
    let after_mag = s.render_composite(&white);
    let lens_cx = 76 + 18;
    let lens_cy = 50 + 16;
    let lens_px = after_mag.px[lens_cy * 120 + lens_cx];
    assert_eq!(
        lens_px, stroke_color,
        "magnifier lens center must show the magnified earlier red stroke"
    );
}

#[test]
fn measured_cjk_and_ascii_text_advance_drives_caret_and_hit_testing() {
    struct CjkRaster;
    impl TextRaster for CjkRaster {
        fn rasterize(
            &mut self,
            _text: &str,
            _size: u32,
        ) -> Option<(Vec<u8>, usize, usize, i32, i32)> {
            None
        }
        fn text_advance(&mut self, text: &str, _size: u32) -> f64 {
            text.chars()
                .map(|c| if c.is_ascii() { 10.0 } else { 20.0 })
                .sum()
        }
        fn line_step(&mut self, _size: u32) -> f64 {
            28.0
        }
    }

    let mut ts = TextSession::new((5.0, 8.0));
    ts.insert("中文ab\nX");
    let mut r = CjkRaster;
    ts.update_metrics(20, &mut r);

    assert!((ts.line_height(20) - 28.0).abs() < 1e-6);
    assert!((ts.col_x(0, 0, 20) - 0.0).abs() < 1e-6);
    assert!((ts.col_x(0, 1, 20) - 20.0).abs() < 1e-6); // after '中'
    assert!((ts.col_x(0, 2, 20) - 40.0).abs() < 1e-6); // after '中文'
    assert!((ts.col_x(0, 3, 20) - 50.0).abs() < 1e-6); // after '中文a'
    assert!((ts.col_x(0, 4, 20) - 60.0).abs() < 1e-6); // after '中文ab'

    // Click near x=49 on line 0 -> lands between 'a' and 'b' (col 3).
    ts.set_caret_from_rel(49.0, 10.0, 20);
    assert_eq!(ts.caret_line_col(), (0, 3));
    assert!((ts.caret_rel(20).0 - 50.0).abs() < 1e-6);

    // Click on line 1 (y=35 > 28) near x=12 -> lands after 'X' (line 1, col 1).
    ts.set_caret_from_rel(12.0, 35.0, 20);
    assert_eq!(ts.caret_line_col(), (1, 1));
    assert!((ts.caret_rel(20).0 - 10.0).abs() < 1e-6);
    assert!((ts.caret_rel(20).1 - 28.0).abs() < 1e-6);
}

#[test]
fn mosaic_and_blur_survive_tool_switch_deselect_second_draw_and_undo_redo() {
    // High-contrast vertical stripes so any mosaic or blur change differs sharply from base.
    let mut rgb = vec![0u8; 120 * 90 * 3];
    for y in 0..90 {
        for x in 0..120 {
            let i = (y * 120 + x) * 3;
            let stripe = (x / 4) % 2 == 0;
            rgb[i] = if stripe { 20 } else { 240 };
            rgb[i + 1] = if stripe { 40 } else { 60 };
            rgb[i + 2] = if stripe { 200 } else { 30 };
        }
    }
    let b = Bitmap::from_rgb8(120, 90, &rgb);
    let mut s = Session::new((120, 90));
    let mut r = raster();

    // 1. Freehand Mosaic smear -> switch to Shape -> draw Shape -> Freehand Mosaic persists!
    s.set_tool_with_base(Tool::Mosaic, &b);
    s.set_mosaic_area(BrushArea::Freehand);
    assert!(s.press_with_mods_and_base(
        (10.0, 16.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((60.0, 16.0), 50.0, GestureMods::default(), &mut r);
    // Mid-drag check: live raster preview exists and NO fake gray scratch stroke is emitted.
    assert!(s.pending_magnifier_patch(&b).is_some());
    assert!(s.pending_scratch().is_none());
    s.release(&b);
    s.set_tool_with_base(Tool::Shape, &b);
    assert!(s.press_with_mods_and_base(
        (80.0, 60.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((110.0, 82.0), 40.0, GestureMods::default(), &mut r);
    s.release(&b);
    let comp1 = s.render_composite(&b);
    assert_ne!(
        comp1.px[16 * 120 + 35],
        b.px[16 * 120 + 35],
        "freehand mosaic smear must survive switching to Shape and drawing a Shape"
    );

    // 2. Rect Mosaic -> switch to Pen -> draw Pen -> Rect Mosaic persists!
    s.set_tool_with_base(Tool::Mosaic, &b);
    s.set_mosaic_area(BrushArea::Rect);
    assert!(s.press_with_mods_and_base(
        (10.0, 32.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((50.0, 52.0), 45.0, GestureMods::default(), &mut r);
    s.release(&b);
    s.set_tool_with_base(Tool::Pen, &b);
    assert!(s.press_with_mods_and_base(
        (75.0, 12.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((105.0, 30.0), 35.0, GestureMods::default(), &mut r);
    s.release(&b);
    let comp2 = s.render_composite(&b);
    assert_ne!(
        comp2.px[42 * 120 + 30],
        b.px[42 * 120 + 30],
        "rect mosaic must survive switching to Pen and drawing a Pen stroke"
    );

    // 3. Ellipse Blur -> deselect tool -> Ellipse Blur persists!
    s.set_tool_with_base(Tool::Mosaic, &b);
    s.toggle_mosaic_blur();
    s.set_mosaic_area(BrushArea::Ellipse);
    assert!(s.press_with_mods_and_base(
        (10.0, 60.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((54.0, 84.0), 45.0, GestureMods::default(), &mut r);
    s.release(&b);
    s.deselect_tool_with_base(&b);
    let comp3 = s.render_composite(&b);
    assert_ne!(
        comp3.px[72 * 120 + 32],
        b.px[72 * 120 + 32],
        "ellipse blur must survive deselecting tool"
    );

    // 4. Deselected single-click on committed Rect Mosaic re-selects it for re-editing!
    assert_eq!(s.active_tool(), None);
    assert!(s.press_with_mods_and_base(
        (30.0, 42.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.release(&b);
    assert!(s.has_selected());
    assert_eq!(s.active_tool(), Some(Tool::Mosaic));

    // 5. Drawing a new Rect Mosaic and undoing while still pending preserves Redo!
    s.set_tool_with_base(Tool::Mosaic, &b);
    s.set_mosaic_area(BrushArea::Rect);
    assert!(s.press_with_mods_and_base(
        (66.0, 32.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((104.0, 52.0), 40.0, GestureMods::default(), &mut r);
    s.release(&b);
    assert!(s.has_selected());
    assert!(s.undo_with_base(Some(&b)));
    assert!(
        s.can_redo(),
        "undoing a pending mosaic area must preserve a redo snapshot"
    );
    assert!(s.redo_with_base(Some(&b)));
    let comp4 = s.render_composite(&b);
    assert_ne!(comp4.px[42 * 120 + 85], b.px[42 * 120 + 85]);
}

#[test]
fn moving_text_in_subpixel_steps_updates_anchor_and_caret_without_drift() {
    let b = base();
    let mut s = Session::new((120, 90));
    let mut r = raster();

    s.set_tool_with_base(Tool::Text, &b);
    assert!(s.press_with_mods_and_base(
        (10.0, 12.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.text_insert("Hello", &mut r);
    let caret_before = s.text_caret_hint().expect("caret while editing");
    s.escape();

    // Re-select and drag by (+40.0, +25.0) across 100 tiny fractional increments.
    assert!(s.press_with_mods_and_base(
        (18.0, 18.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    for i in 1..=100 {
        let p = (18.0 + 0.4 * i as f64, 18.0 + 0.25 * i as f64);
        s.drag_to_with_mods(p, 20.0, GestureMods::default(), &mut r);
    }
    s.release(&b);

    // Double-click text body to re-enter editing and check caret moved cleanly.
    assert!(s.press_with_mods_and_base(
        (58.0, 43.0),
        6.0,
        GestureMods::default(),
        2,
        &mut r,
        Some(&b)
    ));
    assert!(s.text_editing());
    let caret_after = s.text_caret_hint().expect("caret after move");
    assert!(
        (caret_after.1 - (caret_before.1 + 25.0)).abs() <= 1.5,
        "text vertical caret drifted after subpixel drag: before={caret_before:?}, after={caret_after:?}"
    );
}

#[test]
fn freehand_mosaic_and_blur_smudges_can_be_selected_moved_resized_rotated_and_adjusted() {
    let mut rgb = vec![0u8; 160 * 120 * 3];
    for y in 0..120 {
        for x in 0..160 {
            let i = (y * 160 + x) * 3;
            let checker = ((x / 5) + (y / 5)) % 2 == 0;
            rgb[i] = if checker { 16 } else { 235 };
            rgb[i + 1] = if checker { 180 } else { 40 };
            rgb[i + 2] = if checker { 240 } else { 20 };
        }
    }
    let b = Bitmap::from_rgb8(160, 120, &rgb);
    let mut s = Session::new((160, 120));
    let mut r = raster();

    // Paint a freehand Mosaic smudge along y=30, x=20..80.
    s.set_tool_with_base(Tool::Mosaic, &b);
    s.set_mosaic_area(BrushArea::Freehand);
    s.select_width_slot(1);
    s.tune_width_slot(s.width_slot(), 6);
    assert!(s.press_with_mods_and_base(
        (20.0, 30.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((80.0, 30.0), 60.0, GestureMods::default(), &mut r);
    s.release(&b);
    assert_eq!(
        s.patches().count(),
        1,
        "freehand mosaic smudge must commit into ops on release"
    );

    // Switch to another tool and deselect, then click directly on the smudge polyline.
    s.set_tool_with_base(Tool::Shape, &b);
    s.deselect_tool_with_base(&b);
    assert!(s.press_with_mods_and_base(
        (50.0, 30.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.release(&b);
    assert!(
        s.has_selected(),
        "clicking freehand mosaic smudge must re-select it"
    );
    assert_eq!(s.active_tool(), Some(Tool::Mosaic));

    // Toggle Mosaic -> Blur and adjust strength & width live.
    let mosaic_comp = s.render_composite(&b);
    assert!(s.toggle_mosaic_blur());
    s.set_mosaic_strength(16);
    s.tune_width_slot(s.width_slot(), 6);
    let blur_comp = s.render_composite(&b);
    assert_ne!(
        blur_comp.px[30 * 160 + 50],
        mosaic_comp.px[30 * 160 + 50],
        "toggling Blur and adjusting strength must update the smudge live"
    );

    // All 8 resize handles + 1 rotate handle must exist on the selected freehand smudge.
    let handles = geometry::handles_meta(s.pending.as_ref().unwrap(), 18.0);
    assert!(
        handles.iter().any(|(k, _)| *k == HandleKind::Rotate),
        "freehand smudge must expose a rotation handle"
    );
    let resize_count = handles
        .iter()
        .filter(|(k, _)| matches!(k, HandleKind::Resize(_)))
        .count();
    assert_eq!(
        resize_count, 8,
        "freehand smudge must expose 8 resize handles"
    );

    // Move the smudge down by +40 px and verify the old area reverts to clean base pixels.
    assert!(s.press_with_mods_and_base(
        (50.0, 30.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((50.0, 70.0), 40.0, GestureMods::default(), &mut r);
    s.release(&b);
    let moved_comp = s.render_composite(&b);
    assert_eq!(
        moved_comp.px[30 * 160 + 50],
        b.px[30 * 160 + 50],
        "pixels uncovered when moving a smudge must restore cleanly from base"
    );
    assert_ne!(
        moved_comp.px[70 * 160 + 50],
        b.px[70 * 160 + 50],
        "pixels covered at the smudge's new location must reflect blur"
    );

    // Resize via a corner handle and rotate via HandleKind::Rotate.
    let r_handle = geometry::handles_meta(s.pending.as_ref().unwrap(), 18.0)
        .into_iter()
        .find(|(k, _)| *k == HandleKind::Resize(2))
        .expect("bottom-right resize handle")
        .1;
    assert!(s.press_with_mods_and_base(r_handle, 6.0, GestureMods::default(), 1, &mut r, Some(&b)));
    s.drag_to_with_mods(
        (r_handle.0 + 20.0, r_handle.1 + 10.0),
        22.0,
        GestureMods::default(),
        &mut r,
    );
    s.release(&b);

    let rot_handle = geometry::handles_meta(s.pending.as_ref().unwrap(), 18.0)
        .into_iter()
        .find(|(k, _)| *k == HandleKind::Rotate)
        .expect("rotate handle")
        .1;
    assert!(s.press_with_mods_and_base(
        rot_handle,
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods(
        (rot_handle.0 + 30.0, rot_handle.1 + 20.0),
        36.0,
        GestureMods::default(),
        &mut r,
    );
    s.release(&b);
    let final_comp = s.render_composite(&b);
    assert_ne!(final_comp.px, moved_comp.px);
}

#[test]
fn freehand_pen_and_marker_support_handles_rotation_and_marker_tool_sync() {
    let b = base();
    let mut s = Session::new((120, 90));
    let mut r = raster();

    // Draw a freehand Marker stroke.
    s.set_tool_with_base(Tool::Marker, &b);
    s.set_marker_area(BrushArea::Freehand);
    assert!(s.press_with_mods_and_base(
        (16.0, 24.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((72.0, 24.0), 56.0, GestureMods::default(), &mut r);
    s.release(&b);

    // Draw a freehand Pen stroke below it.
    s.set_tool_with_base(Tool::Pen, &b);
    assert!(s.press_with_mods_and_base(
        (16.0, 56.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.drag_to_with_mods((72.0, 62.0), 56.0, GestureMods::default(), &mut r);
    s.release(&b);

    // Switch to Rect and click the Marker stroke -> must sync back to Tool::Marker.
    s.set_tool_with_base(Tool::Shape, &b);
    assert!(s.press_with_mods_and_base(
        (44.0, 24.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.release(&b);
    assert!(s.has_selected());
    assert_eq!(
        s.tool(),
        Tool::Marker,
        "selecting a marker stroke must restore Tool::Marker"
    );

    let hs = geometry::handles_meta(s.pending.as_ref().unwrap(), 18.0);
    // Straight-line Marker exposes 2 hollow endpoint handles (Snipaste parity).
    assert_eq!(
        hs.iter()
            .filter(|(k, _)| matches!(k, HandleKind::Resize(_)))
            .count(),
        2
    );
    assert!(!hs.iter().any(|(k, _)| *k == HandleKind::Rotate));

    // Drag endpoint 1, commit, and verify it stays a Marker.
    let end_pos = hs
        .iter()
        .find(|(k, _)| *k == HandleKind::Resize(1))
        .unwrap()
        .1;
    assert!(s.press_with_mods_and_base(end_pos, 6.0, GestureMods::default(), 1, &mut r, Some(&b)));
    s.drag_to_with_mods(
        (end_pos.0 + 20.0, end_pos.1 + 15.0),
        25.0,
        GestureMods::default(),
        &mut r,
    );
    s.release(&b);
    s.finalize_with_base(&b);

    // Click Pen stroke to confirm it also has handles and syncs Tool::Pen.
    assert!(s.press_with_mods_and_base(
        (44.0, 59.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b)
    ));
    s.release(&b);
    assert_eq!(s.tool(), Tool::Pen);
    assert!(geometry::handles_meta(s.pending.as_ref().unwrap(), 18.0)
        .iter()
        .any(|(k, _)| *k == HandleKind::Rotate));
}

#[test]
fn annotation_scene_roundtrips_binary_codec_and_dihedral_transforms() {
    let mut rgb = vec![0u8; 120 * 90 * 3];
    for y in 0..90 {
        for x in 0..120 {
            let i = (y * 120 + x) * 3;
            rgb[i] = ((x * 2) % 255) as u8;
            rgb[i + 1] = ((y * 3) % 255) as u8;
            rgb[i + 2] = (((x + y) * 2) % 255) as u8;
        }
    }
    let b = Bitmap::from_rgb8(120, 90, &rgb);
    let mut s = Session::new((120, 90));
    let mut r = raster();

    // Shape
    s.set_tool_with_base(Tool::Shape, &b);
    s.press_with_mods_and_base((8.0, 8.0), 6.0, GestureMods::default(), 1, &mut r, Some(&b));
    s.drag_to_with_mods((32.0, 26.0), 30.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Line/Arrow
    s.set_tool_with_base(Tool::Line, &b);
    s.press_with_mods_and_base(
        (40.0, 12.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((78.0, 28.0), 40.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Freehand Pen
    s.set_tool_with_base(Tool::Pen, &b);
    s.press_with_mods_and_base(
        (12.0, 42.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((42.0, 50.0), 30.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Freehand Marker
    s.set_tool_with_base(Tool::Marker, &b);
    s.set_marker_area(BrushArea::Freehand);
    s.press_with_mods_and_base(
        (12.0, 60.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((48.0, 66.0), 36.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Freehand Mosaic
    s.set_tool_with_base(Tool::Mosaic, &b);
    s.set_mosaic_area(BrushArea::Freehand);
    s.press_with_mods_and_base(
        (54.0, 42.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((96.0, 48.0), 42.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Text
    s.set_tool_with_base(Tool::Text, &b);
    s.press_with_mods_and_base(
        (14.0, 74.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.text_insert("Hi", &mut r);
    s.escape();
    // Counter
    s.set_tool_with_base(Tool::Counter, &b);
    s.press_with_mods_and_base(
        (98.0, 18.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((84.0, 26.0), 16.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Magnifier
    s.set_tool_with_base(Tool::Magnifier, &b);
    s.press_with_mods_and_base(
        (62.0, 56.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((108.0, 82.0), 50.0, GestureMods::default(), &mut r);
    s.release(&b);
    // Eraser
    s.set_tool_with_base(Tool::Eraser, &b);
    s.set_eraser_area(BrushArea::Freehand);
    s.press_with_mods_and_base(
        (20.0, 44.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&b),
    );
    s.drag_to_with_mods((28.0, 46.0), 10.0, GestureMods::default(), &mut r);
    s.release(&b);
    s.finalize_with_base(&b);

    let orig_comp = s.render_composite_with_shadow(&b, false);
    let scene = s.snapshot_scene_with_shadow(Some(&b), false);
    let mut encoded = Vec::new();
    scene.encode(&mut encoded).expect("encode scene");
    let decoded =
        AnnotationScene::decode(&mut encoded.as_slice(), (120, 90)).expect("decode scene");

    let restored = Session::from_scene(&decoded, &b, &mut r);
    let restored_comp = restored.render_composite_with_shadow(&b, false);
    assert_eq!(
        restored_comp.px, orig_comp.px,
        "decoded AnnotationScene must render pixel-for-pixel identically"
    );

    // Four 90° clockwise rotations return to original dimensions and geometry.
    let mut rot_bmp = b.clone();
    let mut rot_s = restored;
    for _ in 0..4 {
        rot_bmp = rot_bmp.rotated_cw();
        rot_s.transform_dihedral(Dihedral::RotateCw, &rot_bmp);
    }
    assert_eq!(rot_bmp.w, 120);
    assert_eq!(rot_bmp.h, 90);
    let rot_comp = rot_s.render_composite_with_shadow(&rot_bmp, false);
    assert_eq!(rot_comp.w, orig_comp.w);
    assert_eq!(rot_comp.h, orig_comp.h);
    assert_eq!(rot_comp.px, orig_comp.px);
}

#[test]
fn v8_independent_mosaic_blur_levels_and_marker_alpha_isolation() {
    let mut s = Session::new((120, 90));
    s.set_tool(Tool::Mosaic);
    assert!(!s.mosaic_blur());
    assert_eq!(s.mosaic_strength(), 6);
    s.set_mosaic_strength(14);
    assert_eq!(s.mosaic_strength(), 14);
    s.toggle_mosaic_blur();
    assert!(s.mosaic_blur());
    assert_eq!(
        s.mosaic_strength(),
        10,
        "blur starts at independent default 10"
    );
    s.set_mosaic_strength(4);
    s.toggle_mosaic_blur();
    assert!(!s.mosaic_blur());
    assert_eq!(s.mosaic_strength(), 14, "mosaic remembers its own level");
    s.toggle_mosaic_blur();
    assert_eq!(s.mosaic_strength(), 4, "blur remembers its own level");

    // All 9 tools share unified opacity (Snipaste Marker uses Multiply at 100%).
    s.set_tool(Tool::Shape);
    assert_eq!(s.alpha(), 255);
    s.set_alpha(180);
    s.set_tool(Tool::Pen);
    assert_eq!(s.alpha(), 180);
    s.set_tool(Tool::Text);
    assert_eq!(s.alpha(), 180);
    s.set_tool(Tool::Marker);
    assert_eq!(s.alpha(), 180);
    s.set_alpha(90);
    s.set_tool(Tool::Line);
    assert_eq!(s.alpha(), 90);
    s.set_tool(Tool::Marker);
    assert_eq!(s.alpha(), 90);
}

#[test]
fn v8_text_defaults_font_scale_rotated_drag_select_and_annotation_text() {
    let mut s = Session::new((200, 140));
    let mut r = gesture::NoopRaster;
    assert!(!s.text_outline(), "Snipaste 2.11 defaults outline OFF");
    assert_eq!(s.font_size(), 20);
    assert!((s.font_scale() - 4.0).abs() < 1e-4);
    s.set_font_scale(6, &mut r);
    assert_eq!(s.font_size(), 30);

    // Insert text, rotate it, click+drag inside rotated box to select characters.
    s.set_tool(Tool::Text);
    s.press((40.0, 50.0), 6.0, &mut r);
    s.text_insert("hello world", &mut r);
    if let Some(Pending::Text {
        ink: Ink::Text { angle, .. },
        ..
    }) = &mut s.pending
    {
        *angle = std::f64::consts::FRAC_PI_4;
    }
    assert_eq!(s.annotation_text().as_deref(), Some("hello world"));
    assert!(s.text_box_transform().is_some_and(|(_, a)| a > 0.5));
    let ((cx, cy), _) = s.text_box_transform().unwrap();
    // Double-click center selects a word even when rotated.
    s.press_with_mods((cx, cy), 6.0, GestureMods::default(), 2, &mut r);
    assert!(s.text_session().and_then(|t| t.selected_text()).is_some());
    // Triple-click selects all.
    s.press_with_mods((cx, cy), 6.0, GestureMods::default(), 3, &mut r);
    assert_eq!(
        s.text_session().and_then(|t| t.selected_text()).as_deref(),
        Some("hello world")
    );
}

#[test]
fn v8_counter_groups_renumber_and_undo_atomically() {
    let b = Bitmap::from_argb(200, 140, vec![0xFFFF_FFFF; 200 * 140], true);
    let mut s = Session::new((200, 140));
    let mut r = gesture::NoopRaster;
    s.set_tool(Tool::Counter);
    for (i, x) in [30.0, 80.0, 130.0].into_iter().enumerate() {
        s.press((x, 50.0), 6.0, &mut r);
        s.release(&b);
        s.finalize_with_base(&b);
        assert_eq!(s.counter_next(), (i + 2) as u32);
    }
    // Select badge #2 and increment it -> #2 becomes #3, #3 becomes #4.
    s.press((80.0, 50.0), 8.0, &mut r);
    assert!(s.adjust_selected_counter(1, &mut r));
    let nums: Vec<(u32, u32)> = s
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Ink(Ink::Counter { number, group, .. }) => Some((*group, *number)),
            _ => None,
        })
        .collect();
    assert_eq!(nums, vec![(0, 1), (0, 3), (0, 4)]);
    // Restart group at badge #2 -> badge #2 becomes (1, 1), badge #3 becomes (1, 2).
    assert!(s.restart_selected_counter_group(&mut r));
    let nums_after: Vec<(u32, u32)> = s
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Ink(Ink::Counter { number, group, .. }) => Some((*group, *number)),
            _ => None,
        })
        .collect();
    assert_eq!(nums_after, vec![(0, 1), (1, 1), (1, 2)]);
    // Single undo rolls back the entire restart_selected_counter_group atomically!
    assert!(s.undo_with_base(Some(&b)));
    let nums_undo: Vec<(u32, u32)> = s
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Ink(Ink::Counter { number, group, .. }) => Some((*group, *number)),
            _ => None,
        })
        .collect();
    assert_eq!(nums_undo, vec![(0, 1), (0, 3), (0, 4)]);
}

#[test]
fn v8_shift_move_axis_lock_aspect_resize_and_freehand_continuous_draw() {
    let b = Bitmap::from_argb(200, 160, vec![0xFFFF_FFFF; 200 * 160], true);
    let mut s = Session::new((200, 160));
    let mut r = gesture::NoopRaster;
    // Draw a 100x40 rect (aspect 2.5:1) at (20, 20).
    s.set_tool(Tool::Shape);
    s.press((20.0, 20.0), 6.0, &mut r);
    s.drag_to((120.0, 60.0), 100.0);
    s.release(&b);

    // Shift+Drag move locks strictly to dominant axis (horizontal).
    let init_aspect = match &s.pending {
        Some(Pending::Shape {
            ink: Ink::Rect { w, h, .. },
            ..
        }) => *w / *h,
        _ => panic!("expected pending rect"),
    };
    s.press((40.0, 20.0), 6.0, &mut r);
    s.drag_to_with_mods(
        (70.0, 32.0),
        32.0,
        GestureMods {
            shift: true,
            ..GestureMods::default()
        },
        &mut r,
    );
    s.release(&b);
    if let Some(Pending::Shape {
        ink: Ink::Rect { x, y, w, h, .. },
        ..
    }) = &s.pending
    {
        assert!((*x - 50.0).abs() < 1e-4, "expected x=50, got {x}");
        assert!(
            (*y - 20.0).abs() < 1e-4,
            "Shift move must lock y=20, got {y}"
        );
        assert!((*w / *h - init_aspect).abs() < 1e-3);
    } else {
        panic!("expected pending rect");
    }

    // Shift+Drag bottom-right corner resize preserves original aspect ratio.
    s.press((150.0, 60.0), 8.0, &mut r);
    s.drag_to_with_mods(
        (200.0, 120.0),
        80.0,
        GestureMods {
            shift: true,
            ..GestureMods::default()
        },
        &mut r,
    );
    s.release(&b);
    if let Some(Pending::Shape {
        ink: Ink::Rect { w, h, .. },
        ..
    }) = &s.pending
    {
        assert!(
            (*w / *h - init_aspect).abs() < 0.02,
            "Shift resize must keep original aspect ratio {init_aspect}, got {w}x{h}"
        );
    }
    s.finalize_with_base(&b);

    // Continuous freehand Pen draw over the existing rect edge draws a new stroke without moving rect.
    s.set_tool(Tool::Pen);
    let before_ops = s.ops.len();
    s.press((50.0, 20.0), 6.0, &mut r);
    s.drag_to((90.0, 80.0), 70.0);
    s.release(&b);
    assert_eq!(
        s.ops.len(),
        before_ops + 1,
        "dragging Pen over rect must add stroke"
    );

    // Plain click (no drag) on the rect edge (away from the Pen stroke) still selects the rect (`tap_select`).
    s.press((80.0, 20.0), 6.0, &mut r);
    s.release(&b);
    assert!(matches!(
        s.pending,
        Some(Pending::Shape {
            ink: Ink::Rect { .. },
            ..
        })
    ));
}

#[test]
fn v8_magnifier_clear_content_and_two_line_box_connector() {
    let white = Bitmap::from_argb(120, 90, vec![0xFFFF_FFFF; 120 * 90], true);
    let red = 0xFFFF_0000;
    let mut s = Session::new((120, 90));
    let mut r = gesture::NoopRaster;
    s.set_tool(Tool::Line);
    s.press((10.0, 30.0), 4.0, &mut r);
    s.drag_to((40.0, 30.0), 30.0);
    s.release(&white);
    s.finalize_with_base(&white);

    s.set_tool(Tool::Magnifier);
    assert!(s.mag_clear_content());
    let mag_clear = PendingMagnifier {
        x: 68.0,
        y: 42.0,
        w: 40.0,
        h: 36.0,
        source: (22.0, 30.0),
        zoom: 2.0,
        ellipse: false,
        radius: 0,
        border: true,
        clear_content: true,
        smooth: false,
        connector: MagConnector::TwoLineBox,
        color: red,
        width: 2,
        angle: 0.0,
        anchor: (68.0, 42.0),
        drawing: false,
        source_custom: true,
        patch: None,
    };
    let decs = mag_clear.decorations();
    // Source box + 2 callout lines + lens border = 4 decorations.
    assert_eq!(decs.len(), 4);
    let (_, _, patch) = compute_magnifier_patch(&white, &s.ink, &mag_clear).unwrap();
    // With clear_content=true, center pixel samples clean white base (ignoring red line).
    assert_eq!(
        patch.px[(patch.h / 2) * patch.w + (patch.w / 2)],
        0xFFFF_FFFF
    );
}

#[test]
fn v9_magnifier_source_first_dual_drag_clear_source_and_zoom_coupling() {
    let mut white = Bitmap::from_argb(200, 140, vec![0xFFFF_FFFF; 200 * 140], true);
    let _ = &mut white;
    let mut s = Session::new((200, 140));
    let mut r = gesture::NoopRaster;

    // Draw a blue stroke across (100, 60) -> (140, 60).
    s.set_tool(Tool::Line);
    s.pick_color(7);
    s.press((100.0, 60.0), 4.0, &mut r);
    s.drag_to((140.0, 60.0), 40.0);
    s.release(&white);
    s.finalize_with_base(&white);
    assert_ne!(s.ink_layer().px[60 * 200 + 120] >> 24, 0);

    // Magnifier defaults match Snipaste: smooth ON, clear_content ON, zoom 2.0, width 1px.
    s.set_tool(Tool::Magnifier);
    assert!(s.mag_smooth());
    assert!(s.mag_clear_content());
    assert_eq!(s.width(), 1);
    assert_eq!(s.mag_connector(), MagConnector::LineBox);

    // Mid-drag shows source box only with ZERO handles and NO magnified patch yet.
    s.press_with_mods_and_base(
        (110.0, 50.0),
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.drag_to_with_mods((130.0, 70.0), 28.0, GestureMods::default(), &mut r);
    assert!(s.pending_handles().is_empty(), "no handles while drawing");
    assert!(
        s.pending_magnifier_patch(&white).is_none(),
        "no lens while drawing"
    );
    assert!(
        s.pending_source_clear_patch(&white).is_some(),
        "live clear_content while drawing"
    );

    // Release expands 20×20 source at (120,60) into 40×40 lens centered at (120,60).
    s.release(&white);
    let m0 = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    assert_eq!((m0.w, m0.h), (40.0, 40.0));
    assert_eq!(m0.source, (120.0, 60.0));
    assert_eq!(s.pending_handles().len(), 8);
    assert!(s.pending_magnifier_source_outline().is_some());

    // Drag outer lens ring (106, 46) left by -60px: lens moves, source stays at (120, 60)!
    assert!(s.press_with_mods_and_base(
        (106.0, 46.0),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white)
    ));
    s.drag_to_with_mods((46.0, 46.0), 60.0, GestureMods::default(), &mut r);
    s.release(&white);
    let m1 = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    assert_eq!(
        m1.source,
        (120.0, 60.0),
        "source stays anchored when dragging lens"
    );
    assert_eq!((m1.x, m1.y), (40.0, 40.0), "lens moved left by 60px");
    assert!(m1.boxes_separated());
    // In LineBox mode with separated boxes, source border is SOLID (not dashed) & no dashed outline needed.
    let decs = m1.decorations();
    assert!(decs.iter().any(
        |d| matches!(d, Ink::Rect { style: LineStyle::Solid, x, .. } if (*x - 110.0).abs() < 0.5)
    ));
    assert!(s.pending_magnifier_source_outline().is_none());

    // Changing zoom 2.0 -> 4.0 keeps source size (20×20) fixed and scales lens to 80×80.
    s.set_mag_zoom(4.0);
    let m2 = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    assert_eq!((m2.w, m2.h), (80.0, 80.0));
    let (_, _, sw, sh) = m2.source_box();
    assert!((sw - 20.0).abs() < 1e-4 && (sh - 20.0).abs() < 1e-4);

    // Committing with clear_content ON erases the blue ink inside the source box on ink_layer()!
    s.finalize_with_base(&white);
    assert_eq!(s.ink_layer().px[60 * 200 + 120] >> 24, 0);

    // LineOnly connector emits a solid line from source center to lens edge.
    let mut lo = m1;
    lo.connector = MagConnector::LineOnly;
    assert!(lo.decorations().iter().any(|d| matches!(
        d,
        Ink::Line {
            start_cap: CapStyle::None,
            ..
        }
    )));
}

#[test]
fn v9_marker_straight_line_multiply_and_scene_roundtrip() {
    // Left half white paper with black text pixel at (20, 20); right half dark bg with white text pixel at (60, 20).
    let mut base = Bitmap::from_argb(80, 40, vec![0xFFFF_FFFF; 80 * 40], true);
    for y in 0..40 {
        for x in 40..80 {
            base.px[y * 80 + x] = 0xFF10_1010;
        }
    }
    base.px[20 * 80 + 20] = 0xFF00_0000; // black text on white paper
    base.px[20 * 80 + 60] = 0xFFFF_FFFF; // white text on dark bg

    let mut s = Session::new((80, 40));
    let mut r = gesture::NoopRaster;
    s.set_tool(Tool::Marker);
    s.pick_color(5); // yellow #FFF200 at 100% alpha
    s.press_with_mods_and_base(
        (5.0, 20.0),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&base),
    );
    s.drag_to_with_mods((75.0, 20.0), 70.0, GestureMods::default(), &mut r);
    s.release(&base);
    assert!(matches!(
        s.pending(),
        Some(Pending::Shape {
            ink: Ink::Line {
                is_marker: true,
                ..
            },
            ..
        })
    ));
    s.finalize_with_base(&base);

    let comp = s.render_composite(&base);
    // Multiply keeps black text pixel 100% crisp black, turns white pixels vivid yellow, keeps dark bg dark.
    assert_eq!(comp.px[20 * 80 + 20], 0xFF00_0000);
    assert_eq!(comp.px[20 * 80 + 60], 0xFFFF_F200);
    assert_eq!(comp.px[20 * 80 + 10], 0xFFFF_F200);
    assert!((comp.px[20 * 80 + 50] & 0x00FF_FFFF) != 0x00FF_F200);
    assert!(((comp.px[20 * 80 + 50] >> 16) & 255) < 32);

    // Scene binary roundtrip preserves `is_marker: true` on `Ink::Line`.
    let scene = s.snapshot_scene_with_shadow(Some(&base), false);
    let mut encoded = Vec::new();
    scene.encode(&mut encoded).expect("encode scene");
    let decoded = AnnotationScene::decode(&mut encoded.as_slice(), (80, 40)).expect("decode scene");
    assert!(matches!(
        decoded.ops.first(),
        Some(Op::Ink(Ink::Line {
            is_marker: true,
            ..
        }))
    ));
}

#[test]
fn v9_counter_delete_renumbers_and_restart_only_when_gt_1() {
    let white = Bitmap::from_argb(160, 100, vec![0xFFFF_FFFF; 160 * 100], true);
    let mut s = Session::new((160, 100));
    let mut r = gesture::NoopRaster;
    s.set_tool(Tool::Counter);

    for x in [30.0, 75.0, 120.0] {
        s.press_with_mods_and_base(
            (x, 50.0),
            4.0,
            GestureMods::default(),
            1,
            &mut r,
            Some(&white),
        );
        s.release(&white);
    }
    s.finalize_with_base(&white);
    assert_eq!(s.counter_next(), 4);

    // Select #1 -> Restart badge MUST be hidden.
    s.press_with_mods_and_base(
        (30.0, 50.0),
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.release(&white);
    let btns1 = s.selected_counter_buttons(0.0, 0.0, 1.0, 100.0).unwrap();
    assert!(!btns1.iter().any(|(k, _)| *k == CounterBtn::Restart));

    // Select #2 -> Restart badge MUST appear; delete #2 -> #3 renumbers to #2.
    s.press_with_mods_and_base(
        (75.0, 50.0),
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.release(&white);
    let btns2 = s.selected_counter_buttons(0.0, 0.0, 1.0, 100.0).unwrap();
    assert!(btns2.iter().any(|(k, _)| *k == CounterBtn::Restart));
    assert!(s.delete_selected_counter_and_renumber(Some(&white), &mut r));
    let nums: Vec<u32> = s
        .ops
        .iter()
        .filter_map(|op| match op {
            Op::Ink(Ink::Counter { number, .. }) => Some(*number),
            _ => None,
        })
        .collect();
    assert_eq!(nums, vec![1, 2]);
    assert_eq!(s.counter_next(), 3);
}

#[test]
fn v9_text_delete_handle_and_polyline_stays_selected() {
    let white = Bitmap::from_argb(160, 100, vec![0xFFFF_FFFF; 160 * 100], true);
    let mut s = Session::new((160, 100));
    let mut r = gesture::NoopRaster;

    // Text box exposes blue Delete handle at top-right that deletes pending text.
    s.set_tool(Tool::Text);
    s.press_with_mods_and_base(
        (40.0, 40.0),
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.text_insert("Hi", &mut r);
    let hs = s.pending_handles_meta(18.0);
    let del_pos = hs
        .iter()
        .find(|(k, _)| *k == HandleKind::Delete)
        .expect("Delete handle")
        .1;
    assert!(s.press_with_mods_and_base(
        del_pos,
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white)
    ));
    assert!(!s.has_selected());

    // Polyline finished via right-click stays selected in `pending` with vertex handles.
    s.set_tool(Tool::Line);
    for pt in [(20.0, 20.0), (60.0, 50.0), (100.0, 25.0)] {
        s.press_with_mods_and_base(pt, 4.0, GestureMods::default(), 1, &mut r, Some(&white));
        s.release(&white);
    }
    assert!(s.right_click_with_base(&white));
    assert!(
        s.has_selected(),
        "finished polyline remains selected with vertex handles"
    );
    assert!(s
        .pending_handles_meta(18.0)
        .iter()
        .any(|(k, _)| matches!(k, HandleKind::PolyVertex(_))));
}

#[test]
fn v10_magnifier_source_edge_corner_resize_and_opposite_edge_anchoring() {
    let white = Bitmap::from_argb(240, 160, vec![0xFFFF_FFFF; 240 * 160], true);
    let mut s = Session::new((240, 160));
    let mut r = gesture::NoopRaster;
    s.set_tool(Tool::Magnifier);

    // Create 20×20 source at (110..130, 50..70), releasing to 40×40 concentric lens at (100..140, 40..80).
    s.press_with_mods_and_base(
        (110.0, 50.0),
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.drag_to_with_mods((130.0, 70.0), 28.0, GestureMods::default(), &mut r);
    s.release(&white);
    assert_eq!(s.pending_handles().len(), 8);

    // Concentric inner dashed source box right edge (130, 60) -> ResizeEw & anchors left edge!
    assert_eq!(s.cursor_hit((130.0, 60.0), 4.0), CursorHint::ResizeEw);
    assert!(s.press_with_mods_and_base(
        (130.0, 60.0),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    ));
    s.drag_to_with_mods((140.0, 60.0), 10.0, GestureMods::default(), &mut r);
    s.release(&white);
    let mc = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    let (csx, csy, csw, csh) = mc.source_box();
    assert!((csx - 110.0).abs() < 1e-4 && (csy - 50.0).abs() < 1e-4);
    assert!((csw - 30.0).abs() < 1e-4 && (csh - 20.0).abs() < 1e-4);
    assert!((mc.w - 60.0).abs() < 1e-4 && (mc.h - 40.0).abs() < 1e-4);
    assert!((mc.x + mc.w * 0.5 - mc.source.0).abs() < 1e-4);

    // Reset to a clean 20×20 source (110..130, 50..70) and drag lens aside to (40..80, 40..80).
    let mut s = Session::new((240, 160));
    s.set_tool(Tool::Magnifier);
    s.press_with_mods_and_base(
        (110.0, 50.0),
        5.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.drag_to_with_mods((130.0, 70.0), 28.0, GestureMods::default(), &mut r);
    s.release(&white);
    s.press_with_mods_and_base(
        (106.0, 46.0),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    );
    s.drag_to_with_mods((46.0, 46.0), 60.0, GestureMods::default(), &mut r);
    s.release(&white);
    assert_eq!(s.pending_handles().len(), 8);

    // Separated source box cursor hints on all 4 corners, 4 edges, and interior center.
    assert_eq!(s.cursor_hit((110.0, 50.0), 4.0), CursorHint::ResizeNwSe);
    assert_eq!(s.cursor_hit((130.0, 50.0), 4.0), CursorHint::ResizeNeSw);
    assert_eq!(s.cursor_hit((130.0, 70.0), 4.0), CursorHint::ResizeNwSe);
    assert_eq!(s.cursor_hit((110.0, 70.0), 4.0), CursorHint::ResizeNeSw);
    assert_eq!(s.cursor_hit((120.0, 50.0), 4.0), CursorHint::ResizeNs);
    assert_eq!(s.cursor_hit((130.0, 60.0), 4.0), CursorHint::ResizeEw);
    assert_eq!(s.cursor_hit((120.0, 70.0), 4.0), CursorHint::ResizeNs);
    assert_eq!(s.cursor_hit((110.0, 60.0), 4.0), CursorHint::ResizeEw);
    assert_eq!(s.cursor_hit((120.0, 60.0), 4.0), CursorHint::Move);

    // Drag separated source right edge (130, 60) -> (155, 60): sx=110 stays anchored, sw=45, lens w=90, m.x=40.
    assert!(s.press_with_mods_and_base(
        (130.0, 60.0),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    ));
    s.drag_to_with_mods((155.0, 60.0), 25.0, GestureMods::default(), &mut r);
    s.release(&white);
    let m1 = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    let (sx1, _, sw1, _) = m1.source_box();
    assert!((sx1 - 110.0).abs() < 1e-4 && (sw1 - 45.0).abs() < 1e-4);
    assert!((m1.x - 40.0).abs() < 1e-4 && (m1.w - 90.0).abs() < 1e-4);

    // Drag separated lens right handle (130, 60) outward +20px -> (150, 60): sx=110 stays anchored, sw=55!
    assert!(s.press_with_mods_and_base(
        (m1.x + m1.w, m1.y + m1.h * 0.5),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    ));
    s.drag_to_with_mods(
        (m1.x + m1.w + 20.0, m1.y + m1.h * 0.5),
        20.0,
        GestureMods::default(),
        &mut r,
    );
    s.release(&white);
    let m2 = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    let (sx2, _, sw2, _) = m2.source_box();
    assert!(
        (sx2 - 110.0).abs() < 1e-4,
        "lens resize anchors source left edge"
    );
    assert!((sw2 - 55.0).abs() < 1e-4 && (m2.w - 110.0).abs() < 1e-4);

    // Drag separated source interior moves source only while lens stays fixed.
    assert!(s.press_with_mods_and_base(
        (m2.source.0, m2.source.1),
        4.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&white),
    ));
    s.drag_to_with_mods(
        (m2.source.0, m2.source.1 + 18.0),
        18.0,
        GestureMods::default(),
        &mut r,
    );
    s.release(&white);
    let m3 = match s.pending() {
        Some(Pending::Magnifier(m)) => m.clone(),
        other => panic!("expected magnifier, got {other:?}"),
    };
    assert!((m3.source.1 - (m2.source.1 + 18.0)).abs() < 1e-4);
    assert!((m3.x - m2.x).abs() < 1e-4 && (m3.y - m2.y).abs() < 1e-4);
    assert!((m3.w - m2.w).abs() < 1e-4 && (m3.h - m2.h).abs() < 1e-4);
}
