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

    // Cycle to Rect mosaic
    assert!(s.cycle_sub_mode());
    assert_eq!(s.mosaic_area(), BrushArea::Rect);
    drag_stroke(&mut s, (10.0, 10.0), (40.0, 40.0));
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
    drag_stroke(&mut s, (20.0, 20.0), (70.0, 60.0));
    assert!(s.pending_magnifier_patch(&b).is_some());
    assert_eq!(
        s.pending_handles().len(),
        9,
        "8 box handles + 1 source anchor"
    );

    // Drag source anchor handle (8) away from lens center.
    let src = s.magnifier_source_handle().expect("source handle");
    s.press(src, 6.0, &mut raster());
    s.drag_to((10.0, 10.0), 20.0);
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

    // Rect eraser punches a hole.
    s.set_tool(Tool::Eraser);
    s.set_eraser_area(BrushArea::Rect);
    drag_stroke(&mut s, (20.0, 20.0), (50.0, 50.0));
    let after_rect = s.ink_layer().px.iter().filter(|&&p| p != 0).count();
    assert!(after_rect < before);

    // Ellipse eraser punches another hole.
    s.set_eraser_area(BrushArea::Ellipse);
    drag_stroke(&mut s, (52.0, 20.0), (76.0, 50.0));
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
