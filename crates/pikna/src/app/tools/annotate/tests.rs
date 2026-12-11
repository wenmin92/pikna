use pikna_raster::Annotation;

use super::*;
use crate::edit::EditOp;
use crate::picture;
use crate::ui::form::Event;

/// 图像放大 2 倍，左上角在窗口 (10, 20)。
const VIEW: View = View {
    zoom: 2.0,
    ox: 10.0,
    oy: 20.0,
};

fn setup() -> Tool {
    open(&picture::blank(100, 80))
}

/// 图像坐标 → 窗口坐标。
fn at(x: f64, y: f64) -> (f64, f64) {
    (10.0 + x * 2.0, 20.0 + y * 2.0)
}

fn drag(tool: &mut Tool, from: (f64, f64), to: (f64, f64)) {
    assert!(tool.canvas_press(from, &VIEW, 14, 1, false));
    assert!(tool.canvas_drag(to, &VIEW));
    assert!(tool.canvas_release());
}

#[test]
fn dragging_an_arrow_makes_one_undoable_annotation_and_the_panel_stays_open() {
    let mut tool = setup();
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Arrow {
            from,
            to,
            width,
            color,
        })) => {
            assert_eq!(from, (5.0, 5.0));
            assert_eq!(to, (25.0, 15.0));
            assert_eq!(width, 4);
            assert_eq!(color, 0xFFE5_3935);
        }
        other => panic!("应当得到一笔箭头标注，得到 {other:?}"),
    }
    assert!(tool.take_edit().is_none(), "同一笔只应用一次");
}

#[test]
fn pen_strokes_keep_their_intermediate_points_in_image_coordinates() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 0);
    assert!(tool.canvas_press(at(2.0, 2.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag(at(8.0, 2.0), &VIEW));
    assert!(tool.canvas_drag(at(8.0, 9.0), &VIEW));
    assert!(tool.canvas_release());
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Pen { points, .. })) => {
            assert_eq!(points, vec![(2.0, 2.0), (8.0, 2.0), (8.0, 9.0)]);
        }
        other => panic!("应当得到一笔自由笔画，得到 {other:?}"),
    }
}

#[test]
fn rectangles_dragged_backwards_are_normalized_before_being_applied() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 3);
    tool.form.set_selected(COLOR, 2);
    tool.form.set_number(WIDTH, 7);
    drag(&mut tool, at(40.0, 30.0), at(10.0, 20.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Rectangle {
            x,
            y,
            w,
            h,
            width,
            color,
        })) => {
            assert_eq!((x, y, w, h), (10.0, 20.0, 31.0, 11.0));
            assert_eq!(width, 7);
            assert_eq!(color, 0xFF1E_88E5);
        }
        other => panic!("应当得到矩形标注，得到 {other:?}"),
    }
}

#[test]
fn mosaic_regions_are_integer_pixel_regions_clipped_to_the_image() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 5);
    tool.form.set_number(BLOCK, 20);
    drag(&mut tool, at(5.0, 5.0), at(120.0, 30.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mosaic { x, y, w, h, block })) => {
            assert_eq!((x, y, w, h, block), (5, 5, 95, 26, 20));
        }
        other => panic!("应当得到区域马赛克，得到 {other:?}"),
    }
}

#[test]
fn clicking_without_dragging_does_not_create_an_edit() {
    let mut tool = setup();
    assert!(tool.canvas_press(at(20.0, 20.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag((at(20.0, 20.0).0 + 1.0, at(20.0, 20.0).1), &VIEW));
    assert!(tool.canvas_release());
    assert!(tool.take_edit().is_none());
}

#[test]
fn only_the_size_field_relevant_to_the_current_tool_is_shown() {
    let mut tool = setup();
    assert!(!tool.form.is_hidden(WIDTH));
    assert!(tool.form.is_hidden(BLOCK));
    tool.on_event(Event::Changed(MODE));
    assert!(!tool.form.is_hidden(WIDTH));
    tool.form.set_selected(MODE, 5);
    tool.on_event(Event::Changed(MODE));
    assert!(tool.form.is_hidden(WIDTH));
    assert!(!tool.form.is_hidden(BLOCK));
}

#[test]
fn cancel_closes_without_applying_anything() {
    let mut tool = setup();
    assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
    assert!(tool.take_edit().is_none());
}
