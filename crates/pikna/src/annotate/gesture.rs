//! Pointer and keyboard input state machine for the Snipaste-aligned annotation session.

use std::sync::Arc;

use pikna_raster::{Bitmap, CapStyle, LineStyle};

use super::geometry::{self, CursorHint, GestureMods, HandleKind, Hit};
use super::{
    compute_area_patch, compute_stroke_patch, rasterize_counter_label, AreaWire, AreaWireKind,
    BrushArea, Ink, Op, Pending, PendingArea, PendingEraseStroke, PendingMagnifier,
    PendingStrokePatch, Session, ShapeKind, StrokeInput, StrokeKind, TextRaster, TextSession, Tool,
    CLICK_SLOP, MAX_FONT_SIZE, MIN_FONT_SIZE,
};

/// Active pointer gesture inside the canvas.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Gesture {
    None,
    Drawing {
        last: (f64, f64),
    },
    Stroking {
        tap_select: Option<usize>,
    },
    MaybePoly,
    Moving {
        start: (f64, f64),
        applied: (f64, f64),
        cloned: bool,
    },
    MovingMagSource {
        start: (f64, f64),
        applied: (f64, f64),
    },
    Resizing {
        handle: HandleKind,
        orig_aspect: Option<f64>,
    },
    Rotating {
        center: (f64, f64),
    },
    ScalingText {
        start_dist: f64,
        start_size: u32,
    },
    ScalingCounter {
        center: (f64, f64),
    },
    CounterPlacing,
    AreaDrag {
        last: (f64, f64),
    },
    TextSelecting {
        anchor: usize,
    },
}

impl Session {
    /// Unified re-selection predicate used by both hover cursor hints and canvas clicks.
    fn can_reselect_op(&self, op: &Op, mods: GestureMods, clicks: u32) -> bool {
        if !self.tool_active || mods.ctrl || clicks >= 2 {
            return true;
        }
        match self.tool {
            Tool::Eraser => false,
            Tool::Text => matches!(op, Op::Ink(Ink::Text { .. })),
            Tool::Counter => matches!(op, Op::Ink(Ink::Counter { .. })),
            Tool::Pen
            | Tool::Marker
            | Tool::Shape
            | Tool::Line
            | Tool::Mosaic
            | Tool::Magnifier => !matches!(
                op,
                Op::Erase { .. } | Op::EraseRect { .. } | Op::EraseEllipse { .. }
            ),
        }
    }

    pub fn cursor_hit(&self, at: (f64, f64), tol: f64) -> CursorHint {
        if let Some(pending) = &self.pending {
            if let Some(hint) = geometry::hover_cursor(pending, at, tol) {
                return hint;
            }
        }
        // Hovering over a previously drawn object suggests Move (re-edit) even when deselected.
        if self
            .hit_scene_op(at, tol, GestureMods::default(), 1)
            .is_some()
        {
            return CursorHint::Move;
        }
        if !self.tool_active {
            return CursorHint::Default;
        }
        if self.tool == Tool::Text {
            CursorHint::Text
        } else {
            CursorHint::Crosshair
        }
    }

    fn hit_scene_op(
        &self,
        at: (f64, f64),
        tol: f64,
        mods: GestureMods,
        clicks: u32,
    ) -> Option<usize> {
        let skip = self.editing_idx;
        let include_filled = !self.tool_active || mods.ctrl || clicks >= 2;
        for (i, op) in self.ops.iter().enumerate().rev() {
            if Some(i) == skip {
                continue;
            }
            if !self.can_reselect_op(op, mods, clicks) {
                continue;
            }
            let eff_filled = include_filled
                || matches!(
                    op,
                    Op::Patch {
                        source: Some(_),
                        ..
                    }
                );
            if geometry::hit_op(op, at, tol, eff_filled) {
                return Some(i);
            }
        }
        None
    }

    /// Handle a primary button press at image coordinate `at` (no modifiers).
    #[cfg(test)]
    pub fn press(&mut self, at: (f64, f64), tol: f64, raster: &mut dyn TextRaster) -> bool {
        self.press_with_mods(at, tol, GestureMods::default(), 1, raster)
    }

    /// Handle a primary button press with modifiers (`Ctrl` clone on drag) and click count.
    #[cfg(test)]
    pub fn press_with_mods(
        &mut self,
        at: (f64, f64),
        tol: f64,
        mods: GestureMods,
        clicks: u32,
        raster: &mut dyn TextRaster,
    ) -> bool {
        self.press_with_mods_and_base(at, tol, mods, clicks, raster, None)
    }

    /// Handle a primary button press with access to `base` so finalizing or cloning
    /// Mosaic/Blur/Magnifier annotations never loses their rendered patch.
    pub fn press_with_mods_and_base(
        &mut self,
        at: (f64, f64),
        tol: f64,
        mods: GestureMods,
        clicks: u32,
        raster: &mut dyn TextRaster,
        base: Option<&Bitmap>,
    ) -> bool {
        if self.pending.is_some() {
            match self.hit_pending(at, tol) {
                Hit::Handle(HandleKind::Delete) => {
                    self.delete_selected_with_base_opt(base);
                    self.gesture = Gesture::None;
                    return true;
                }
                Hit::Handle(HandleKind::CounterScale) => {
                    if let Some(Pending::Shape {
                        ink: Ink::Counter { cx, cy, .. },
                        ..
                    }) = &self.pending
                    {
                        self.gesture = Gesture::ScalingCounter { center: (*cx, *cy) };
                        return true;
                    }
                }
                Hit::MagSourceBody => {
                    self.gesture = Gesture::MovingMagSource {
                        start: at,
                        applied: (0.0, 0.0),
                    };
                    return true;
                }
                Hit::Handle(HandleKind::Rotate) => {
                    if let Some(center) = geometry::pending_center(self.pending.as_ref().unwrap()) {
                        self.gesture = Gesture::Rotating { center };
                        return true;
                    }
                }
                Hit::Handle(HandleKind::Resize(i))
                    if matches!(self.pending, Some(Pending::Text { .. })) =>
                {
                    if let Some(Pending::Text {
                        ink:
                            Ink::Text {
                                size, x, y, w, h, ..
                            },
                        ..
                    }) = &self.pending
                    {
                        let cx = *x as f64 + (*w as f64).max(f64::from(*size) * 0.6) / 2.0;
                        let cy = *y as f64 + (*h as f64).max(f64::from(*size) * 1.25) / 2.0;
                        let start_dist = (at.0 - cx).hypot(at.1 - cy).max(6.0);
                        let _ = i;
                        self.gesture = Gesture::ScalingText {
                            start_dist,
                            start_size: *size,
                        };
                        return true;
                    }
                }
                Hit::Handle(kind) => {
                    let orig_aspect = self.pending.as_ref().and_then(geometry::pending_aspect);
                    self.gesture = Gesture::Resizing {
                        handle: kind,
                        orig_aspect,
                    };
                    return true;
                }
                Hit::Body => {
                    if let Some(Pending::Text {
                        ink:
                            Ink::Text {
                                x,
                                y,
                                w,
                                h,
                                size,
                                font_family,
                                angle,
                                ..
                            },
                        session,
                        editing,
                    }) = &mut self.pending
                    {
                        if clicks >= 2 || (*editing && !mods.ctrl) {
                            *editing = true;
                            raster.set_font_family(*font_family);
                            session.update_metrics(*size, raster);
                            let tw = (*w as f64).max(f64::from(*size) * 0.6);
                            let th = (*h as f64).max(f64::from(*size) * 1.25);
                            let cx = *x as f64 + tw / 2.0;
                            let cy = *y as f64 + th / 2.0;
                            let (lx, ly) = if angle.abs() >= 1e-4 {
                                let loc = geometry::unrotate_local(at.0, at.1, cx, cy, *angle);
                                (loc.0 + tw / 2.0, loc.1 + th / 2.0)
                            } else {
                                (at.0 - session.anchor.0, at.1 - session.anchor.1)
                            };
                            if clicks >= 3 {
                                session.select_all();
                                self.gesture = Gesture::None;
                            } else if clicks == 2 {
                                let idx = session.index_from_rel(lx, ly, *size);
                                session.select_word_at(idx);
                                self.gesture = Gesture::None;
                            } else {
                                let anchor = session.set_caret_from_rel(lx, ly, *size);
                                self.gesture = Gesture::TextSelecting { anchor };
                            }
                            return true;
                        }
                    }
                    // Ctrl+Drag clones the selected annotation while keeping the original in place.
                    if mods.ctrl {
                        if let Some(op) = self.pending_to_op(base) {
                            let is_lifted = self.editing_idx.is_some();
                            if !is_lifted {
                                self.save_snapshot();
                                self.ops.push(op);
                            } else {
                                self.editing_idx = None;
                                self.editing_dirty = false;
                            }
                            self.rebuild_ink_with_base(base);
                            self.gesture = Gesture::Moving {
                                start: at,
                                applied: (0.0, 0.0),
                                cloned: true,
                            };
                            return true;
                        }
                    }
                    self.gesture = Gesture::Moving {
                        start: at,
                        applied: (0.0, 0.0),
                        cloned: false,
                    };
                    return true;
                }
                Hit::Miss => {
                    self.finalize_with_base_opt(base);
                }
            }
        }

        // Double-click finishes an active polyline and leaves it selected with vertex handles.
        if self.poly.is_some() && clicks >= 2 {
            self.finish_poly_selected();
            self.gesture = Gesture::None;
            return true;
        }

        // Continuous freehand tools (Pen / freehand Mosaic / Eraser) never
        // accidentally drag an older stroke when starting a new stroke over it; a plain
        // click without drag still re-selects the item underneath (`tap_select`).
        let is_freehand_draw = self.tool_active
            && !mods.ctrl
            && clicks < 2
            && matches!(self.tool, Tool::Pen | Tool::Mosaic | Tool::Eraser)
            && match self.tool {
                Tool::Pen => true,
                Tool::Mosaic => self.mosaic_area == BrushArea::Freehand,
                Tool::Eraser => self.eraser_area == BrushArea::Freehand,
                _ => false,
            };
        let mut tap_select = None;
        if self.poly.is_none() {
            if let Some(idx) = self.hit_scene_op(at, tol, mods, clicks) {
                if is_freehand_draw && self.tool != Tool::Eraser {
                    tap_select = Some(idx);
                } else if !is_freehand_draw {
                    self.lift_op_with_base(idx, base);
                    if let Some(Pending::Magnifier(m)) = &self.pending {
                        if m.hits_source_zone(at, tol) {
                            self.gesture = Gesture::MovingMagSource {
                                start: at,
                                applied: (0.0, 0.0),
                            };
                            return true;
                        }
                    }
                    if let Some(Pending::Text {
                        ink:
                            Ink::Text {
                                size, font_family, ..
                            },
                        session,
                        editing,
                    }) = &mut self.pending
                    {
                        raster.set_font_family(*font_family);
                        session.update_metrics(*size, raster);
                        if clicks >= 2 {
                            *editing = true;
                            self.gesture = Gesture::None;
                            return true;
                        }
                    }
                    self.gesture = Gesture::Moving {
                        start: at,
                        applied: (0.0, 0.0),
                        cloned: false,
                    };
                    return true;
                }
            }
        }

        // Empty-canvas click with no active drawing tool yields back to the host (e.g. panning).
        if !self.tool_active {
            self.gesture = Gesture::None;
            return false;
        }

        self.gesture = Gesture::None;
        match self.tool {
            Tool::Shape => {
                let (color, width) = self.params();
                let ink = match self.shape_kind {
                    ShapeKind::Rect => Ink::Rect {
                        x: at.0,
                        y: at.1,
                        w: 0.0,
                        h: 0.0,
                        width,
                        color,
                        radius: self.shape_corner_radius,
                        filled: self.shape_filled,
                        style: self.shape_line_style,
                        angle: 0.0,
                        is_marker: false,
                    },
                    ShapeKind::Ellipse => Ink::Ellipse {
                        x: at.0,
                        y: at.1,
                        w: 0.0,
                        h: 0.0,
                        width,
                        color,
                        filled: self.shape_filled,
                        style: self.shape_line_style,
                        angle: 0.0,
                        is_marker: false,
                    },
                };
                self.pending = Some(Pending::Shape {
                    ink,
                    anchor: at,
                    drawing: true,
                });
                self.gesture = Gesture::Drawing { last: at };
            }
            Tool::Line => {
                self.gesture = Gesture::MaybePoly;
                self.poly_press = Some(at);
            }
            Tool::Pen => {
                let (color, width) = self.params();
                self.stroke = Some(StrokeInput {
                    points: vec![at],
                    start: at,
                    kind: StrokeKind::Ink,
                    width,
                    color,
                    style: self.pen_line_style,
                    square_tip: false,
                    live: false,
                });
                self.gesture = Gesture::Stroking { tap_select };
            }
            Tool::Marker => match self.marker_area {
                BrushArea::Freehand => {
                    let (color, width) = self.params();
                    // Snipaste highlighter draws a straight multiply line with 2 endpoint handles.
                    self.pending = Some(Pending::Shape {
                        ink: Ink::Line {
                            from: at,
                            to: at,
                            width,
                            color,
                            style: LineStyle::Solid,
                            start_cap: CapStyle::None,
                            end_cap: CapStyle::None,
                            is_marker: true,
                        },
                        anchor: at,
                        drawing: true,
                    });
                    self.gesture = Gesture::Drawing { last: at };
                }
                BrushArea::Rect | BrushArea::Ellipse => {
                    let (color, width) = self.params();
                    let ink = if self.marker_area == BrushArea::Rect {
                        Ink::Rect {
                            x: at.0,
                            y: at.1,
                            w: 0.0,
                            h: 0.0,
                            width,
                            color,
                            radius: 0,
                            filled: true,
                            style: LineStyle::Solid,
                            angle: 0.0,
                            is_marker: true,
                        }
                    } else {
                        Ink::Ellipse {
                            x: at.0,
                            y: at.1,
                            w: 0.0,
                            h: 0.0,
                            width,
                            color,
                            filled: true,
                            style: LineStyle::Solid,
                            angle: 0.0,
                            is_marker: true,
                        }
                    };
                    self.pending = Some(Pending::Shape {
                        ink,
                        anchor: at,
                        drawing: true,
                    });
                    self.gesture = Gesture::Drawing { last: at };
                }
            },
            Tool::Mosaic => match self.mosaic_area {
                BrushArea::Freehand => {
                    let width = self.width();
                    self.stroke = Some(StrokeInput {
                        points: vec![at],
                        start: at,
                        kind: StrokeKind::Mosaic,
                        width,
                        color: 0x6080_8080,
                        style: LineStyle::Solid,
                        square_tip: false,
                        live: false,
                    });
                    self.gesture = Gesture::Stroking { tap_select };
                }
                BrushArea::Rect | BrushArea::Ellipse => {
                    let kind = match (self.mosaic_blur, self.mosaic_area) {
                        (false, BrushArea::Rect) => AreaWireKind::MosaicRect,
                        (false, BrushArea::Ellipse) => AreaWireKind::MosaicEllipse,
                        (true, BrushArea::Rect) => AreaWireKind::BlurRect,
                        (true, BrushArea::Ellipse) => AreaWireKind::BlurEllipse,
                        _ => AreaWireKind::MosaicRect,
                    };
                    self.area_wire = Some((kind, at, at));
                    self.gesture = Gesture::AreaDrag { last: at };
                }
            },
            Tool::Text => {
                let session = TextSession::new(at);
                let ink = Ink::Text {
                    x: at.0.round() as i32,
                    y: at.1.round() as i32,
                    w: 0,
                    h: 0,
                    coverage: Arc::new(Vec::new()),
                    radius: pikna_raster::outline_radius(self.font_size),
                    color: self.color(),
                    outline: self.text_outline,
                    outline_color: self.text_outline_color,
                    outline_width: self.text_outline_width,
                    bg_box: self.text_bg_box,
                    bg_color: self.text_bg_color,
                    bg_alpha: self.text_bg_alpha,
                    bold: self.text_bold,
                    italic: self.text_italic,
                    text: String::new(),
                    size: self.font_size,
                    font_family: self.font_family,
                    anchor: at,
                    angle: 0.0,
                };
                self.pending = Some(Pending::Text {
                    ink,
                    session,
                    editing: true,
                });
                self.gesture = Gesture::None;
            }
            Tool::Counter => {
                let number = self.counter_next;
                let radius = self.counter_radius();
                let (label_cov, label_w, label_h) = rasterize_counter_label(number, radius, raster);
                let ink = Ink::Counter {
                    cx: at.0,
                    cy: at.1,
                    radius,
                    scale: self.counter_scale,
                    color: self.color(),
                    style: self.counter_style,
                    number,
                    group: self.counter_group,
                    label_cov: Arc::new(label_cov),
                    label_w,
                    label_h,
                    tail: None,
                };
                self.counter_next = (number + 1).min(99);
                self.pending = Some(Pending::Shape {
                    ink,
                    anchor: at,
                    drawing: false,
                });
                // Dragging during placement repositions the Counter badge smoothly (Snipaste parity).
                self.gesture = Gesture::CounterPlacing;
            }
            Tool::Magnifier => {
                let (color, width) = self.params();
                self.pending = Some(Pending::Magnifier(PendingMagnifier {
                    x: at.0,
                    y: at.1,
                    w: 0.0,
                    h: 0.0,
                    source: at,
                    source_custom: false,
                    anchor: at,
                    zoom: self.mag_zoom,
                    ellipse: self.mag_ellipse,
                    radius: self.mag_corner_radius,
                    border: self.mag_border,
                    clear_content: self.mag_clear_content,
                    smooth: self.mag_smooth,
                    width,
                    color,
                    connector: self.mag_connector,
                    angle: 0.0,
                    drawing: true,
                    patch: None,
                }));
                self.gesture = Gesture::Drawing { last: at };
            }
            Tool::Eraser => match self.eraser_area {
                BrushArea::Freehand => {
                    let width = self.width();
                    self.stroke = Some(StrokeInput {
                        points: vec![at],
                        start: at,
                        kind: StrokeKind::Erase,
                        width,
                        color: 0,
                        style: LineStyle::Solid,
                        square_tip: false,
                        live: false,
                    });
                    self.gesture = Gesture::Stroking { tap_select: None };
                }
                BrushArea::Rect => {
                    self.area_wire = Some((AreaWireKind::EraseRect, at, at));
                    self.gesture = Gesture::AreaDrag { last: at };
                }
                BrushArea::Ellipse => {
                    self.area_wire = Some((AreaWireKind::EraseEllipse, at, at));
                    self.gesture = Gesture::AreaDrag { last: at };
                }
            },
        }
        true
    }

    #[cfg(test)]
    pub fn drag_to(&mut self, at: (f64, f64), screen_moved: f64) {
        self.drag_to_with(at, screen_moved, false);
    }

    #[cfg(test)]
    pub fn drag_to_with(&mut self, at: (f64, f64), screen_moved: f64, constrained: bool) {
        self.drag_to_with_mods(
            at,
            screen_moved,
            GestureMods {
                shift: constrained,
                ..GestureMods::default()
            },
            &mut NoopRaster,
        );
    }

    /// Drag pointer to `at` honoring `Shift` (constrain/snap/straighten), `Ctrl` (center-out),
    /// and `Space` (translate anchor mid-drag).
    pub fn drag_to_with_mods(
        &mut self,
        at: (f64, f64),
        screen_moved: f64,
        mods: GestureMods,
        raster: &mut dyn TextRaster,
    ) {
        match self.gesture {
            Gesture::None => {}
            Gesture::Drawing { last } => {
                let (dx, dy) = (at.0 - last.0, at.1 - last.1);
                match &mut self.pending {
                    Some(Pending::Shape { ink, anchor, .. }) => {
                        if mods.space {
                            anchor.0 += dx;
                            anchor.1 += dy;
                            ink.translate(dx, dy);
                        } else {
                            grow_shape(ink, at, *anchor, mods);
                        }
                    }
                    Some(Pending::Magnifier(m)) => {
                        if mods.space {
                            m.anchor.0 += dx;
                            m.anchor.1 += dy;
                            m.x += dx;
                            m.y += dy;
                            m.source.0 += dx;
                            m.source.1 += dy;
                        } else {
                            // Drag out the source region first; on release, lens expands by `zoom`.
                            let (bx, by, bw, bh) = geometry::box_from_drag(m.anchor, at, mods);
                            m.x = bx;
                            m.y = by;
                            m.w = bw;
                            m.h = bh;
                            m.source = (bx + bw / 2.0, by + bh / 2.0);
                        }
                        m.patch = None;
                    }
                    _ => {}
                }
                self.gesture = Gesture::Drawing { last: at };
            }
            Gesture::Stroking { .. } => self.extend_stroke(at, screen_moved, mods),
            Gesture::TextSelecting { anchor } => {
                if let Some(Pending::Text {
                    ink:
                        Ink::Text {
                            x,
                            y,
                            w,
                            h,
                            size,
                            angle,
                            ..
                        },
                    session,
                    editing: true,
                }) = &mut self.pending
                {
                    let tw = (*w as f64).max(f64::from(*size) * 0.6);
                    let th = (*h as f64).max(f64::from(*size) * 1.25);
                    let cx = *x as f64 + tw / 2.0;
                    let cy = *y as f64 + th / 2.0;
                    let (lx, ly) = if angle.abs() >= 1e-4 {
                        let loc = geometry::unrotate_local(at.0, at.1, cx, cy, *angle);
                        (loc.0 + tw / 2.0, loc.1 + th / 2.0)
                    } else {
                        (at.0 - session.anchor.0, at.1 - session.anchor.1)
                    };
                    session.set_sel_from_rel(anchor, lx, ly, *size);
                }
            }
            Gesture::MaybePoly => {
                if screen_moved > CLICK_SLOP {
                    let from = self.poly_press.take().unwrap_or(at);
                    self.poly = None;
                    let (color, width) = self.params();
                    let (start_cap, end_cap) = self.effective_caps();
                    let target = if mods.shift {
                        geometry::snap_angle_45(from, at)
                    } else {
                        at
                    };
                    self.pending = Some(Pending::Shape {
                        ink: Ink::Line {
                            from,
                            to: target,
                            width,
                            color,
                            style: self.line_style,
                            start_cap,
                            end_cap,
                            is_marker: false,
                        },
                        anchor: from,
                        drawing: true,
                    });
                    self.gesture = Gesture::Drawing { last: at };
                }
            }
            Gesture::Moving {
                start,
                applied,
                cloned,
            } => {
                let (mut tot_x, mut tot_y) = (at.0 - start.0, at.1 - start.1);
                if mods.shift {
                    if tot_x.abs() >= tot_y.abs() {
                        tot_y = 0.0;
                    } else {
                        tot_x = 0.0;
                    }
                }
                let (dx, dy) = (tot_x - applied.0, tot_y - applied.1);
                if dx != 0.0 || dy != 0.0 {
                    match &mut self.pending {
                        Some(Pending::Shape { ink, .. }) => {
                            ink.translate(dx, dy);
                        }
                        Some(Pending::Text { ink, session, .. }) => {
                            ink.translate(dx, dy);
                            session.anchor.0 += dx;
                            session.anchor.1 += dy;
                        }
                        Some(Pending::Magnifier(m)) => {
                            // Dragging the lens box keeps `source` anchored on its target.
                            m.x += dx;
                            m.y += dy;
                            m.source_custom = m.boxes_separated();
                            m.patch = None;
                        }
                        Some(Pending::Area(a)) => {
                            a.x += dx;
                            a.y += dy;
                            a.patch = None;
                        }
                        Some(Pending::StrokePatch(s)) => {
                            s.x += dx;
                            s.y += dy;
                            s.patch = None;
                        }
                        Some(Pending::EraseStroke(e)) => {
                            e.x += dx;
                            e.y += dy;
                        }
                        None => {}
                    }
                    self.editing_dirty = true;
                }
                self.gesture = Gesture::Moving {
                    start,
                    applied: (tot_x, tot_y),
                    cloned,
                };
            }
            Gesture::Resizing {
                handle,
                orig_aspect,
            } => {
                if let Some(pending) = &mut self.pending {
                    geometry::resize_pending(pending, handle, at, mods, orig_aspect);
                    self.editing_dirty = true;
                }
            }
            Gesture::Rotating { center } => {
                let raw = (at.1 - center.1).atan2(at.0 - center.0) + std::f64::consts::FRAC_PI_2;
                let angle = if mods.shift {
                    geometry::snap_angle_15(raw)
                } else {
                    raw
                };
                if let Some(pending) = &mut self.pending {
                    set_pending_angle(pending, angle);
                    self.editing_dirty = true;
                }
            }
            Gesture::ScalingText {
                start_dist,
                start_size,
            } => {
                if let Some(Pending::Text {
                    ink:
                        Ink::Text {
                            x,
                            y,
                            w,
                            h,
                            size,
                            angle,
                            ..
                        },
                    ..
                }) = &mut self.pending
                {
                    if mods.shift {
                        // Snipaste trick: Shift + corner drag resets rotated text back to horizontal.
                        *angle = 0.0;
                    }
                    let cx = *x as f64 + (*w as f64).max(f64::from(*size) * 0.6) / 2.0;
                    let cy = *y as f64 + (*h as f64).max(f64::from(*size) * 1.25) / 2.0;
                    let dist = (at.0 - cx).hypot(at.1 - cy).max(6.0);
                    let next = (f64::from(start_size) * dist / start_dist)
                        .round()
                        .clamp(f64::from(MIN_FONT_SIZE), f64::from(MAX_FONT_SIZE))
                        as u32;
                    if next != self.font_size {
                        self.font_size = next;
                        *size = next;
                        self.editing_dirty = true;
                        self.retext(raster);
                    }
                }
            }
            Gesture::MovingMagSource { start, applied } => {
                let (mut tot_x, mut tot_y) = (at.0 - start.0, at.1 - start.1);
                if mods.shift {
                    if tot_x.abs() >= tot_y.abs() {
                        tot_y = 0.0;
                    } else {
                        tot_x = 0.0;
                    }
                }
                let (dx, dy) = (tot_x - applied.0, tot_y - applied.1);
                if dx != 0.0 || dy != 0.0 {
                    if let Some(Pending::Magnifier(m)) = &mut self.pending {
                        m.source.0 += dx;
                        m.source.1 += dy;
                        m.source_custom = m.boxes_separated();
                        m.patch = None;
                        self.editing_dirty = true;
                    }
                }
                self.gesture = Gesture::MovingMagSource {
                    start,
                    applied: (tot_x, tot_y),
                };
            }
            Gesture::ScalingCounter { center } => {
                let dist = (at.0 - center.0).hypot(at.1 - center.1) / std::f64::consts::SQRT_2;
                let next_scale = (((dist - 9.0) / 1.5).round() as isize + 1).clamp(
                    super::MIN_COUNTER_SCALE as isize,
                    super::MAX_COUNTER_SCALE as isize,
                ) as usize;
                if next_scale != self.counter_scale {
                    self.counter_scale = next_scale;
                    let radius = super::counter_radius_for_scale(next_scale);
                    if let Some(Pending::Shape {
                        ink:
                            Ink::Counter {
                                scale,
                                radius: r,
                                number,
                                label_cov,
                                label_w,
                                label_h,
                                ..
                            },
                        ..
                    }) = &mut self.pending
                    {
                        *scale = next_scale;
                        *r = radius;
                        let (cov, lw, lh) = super::rasterize_counter_label(*number, radius, raster);
                        *label_cov = Arc::new(cov);
                        *label_w = lw;
                        *label_h = lh;
                        self.editing_dirty = true;
                    }
                }
            }
            Gesture::CounterPlacing => {
                if let Some(Pending::Shape {
                    ink: Ink::Counter { cx, cy, .. },
                    anchor,
                    ..
                }) = &mut self.pending
                {
                    *cx = at.0;
                    *cy = at.1;
                    *anchor = at;
                }
            }
            Gesture::AreaDrag { last } => {
                if let Some((kind, mut anchor, mut cur)) = self.area_wire {
                    if mods.space {
                        let (dx, dy) = (at.0 - last.0, at.1 - last.1);
                        anchor.0 += dx;
                        anchor.1 += dy;
                        cur.0 += dx;
                        cur.1 += dy;
                        self.area_wire = Some((kind, anchor, cur));
                    } else if mods.ctrl {
                        let (bx, by, bw, bh) = geometry::box_from_drag(anchor, at, mods);
                        // Represent symmetric box around anchor via virtual wire endpoint:
                        self.area_wire = Some((kind, (bx, by), (bx + bw, by + bh)));
                        self.gesture = Gesture::AreaDrag { last: at };
                        return;
                    } else {
                        let target = if mods.shift {
                            geometry::constrain_square(anchor, at)
                        } else {
                            at
                        };
                        self.area_wire = Some((kind, anchor, target));
                    }
                }
                self.gesture = Gesture::AreaDrag { last: at };
            }
        }
    }

    pub fn release(&mut self, base: &Bitmap) {
        match self.gesture {
            Gesture::None => {}
            Gesture::Drawing { .. } => {
                match &mut self.pending {
                    Some(Pending::Shape { drawing, .. }) => *drawing = false,
                    Some(Pending::Magnifier(m)) => {
                        let (sw, sh) = (m.w, m.h);
                        let scx = m.x + sw / 2.0;
                        let scy = m.y + sh / 2.0;
                        m.source = (scx, scy);
                        m.w = sw * m.zoom.max(1.0);
                        m.h = sh * m.zoom.max(1.0);
                        m.x = scx - m.w / 2.0;
                        m.y = scy - m.h / 2.0;
                        m.source_custom = false;
                        m.drawing = false;
                        m.patch = None;
                        if sw < 3.0 || sh < 3.0 {
                            self.pending = None;
                        }
                    }
                    _ => {}
                }
                if self.pending_outside() {
                    self.pending = None;
                } else {
                    self.refresh_magnifier(base);
                }
                self.gesture = Gesture::None;
            }
            Gesture::Stroking { tap_select } => {
                let was_live = self.stroke.as_ref().is_some_and(|s| s.live);
                self.end_stroke(Some(base));
                if !was_live {
                    if let Some(idx) = tap_select {
                        self.lift_op_with_base(idx, Some(base));
                    }
                }
                self.gesture = Gesture::None;
            }
            Gesture::TextSelecting { .. } => {
                self.gesture = Gesture::None;
            }
            Gesture::MaybePoly => {
                if let Some(at) = self.poly_press.take() {
                    self.poly.get_or_insert_with(Vec::new).push(at);
                }
                self.gesture = Gesture::None;
            }
            Gesture::Moving { .. }
            | Gesture::MovingMagSource { .. }
            | Gesture::Resizing { .. }
            | Gesture::Rotating { .. }
            | Gesture::ScalingText { .. }
            | Gesture::ScalingCounter { .. }
            | Gesture::CounterPlacing => {
                if let Some(Pending::Magnifier(m)) = &mut self.pending {
                    m.patch = None;
                }
                self.refresh_magnifier(base);
                self.gesture = Gesture::None;
            }
            Gesture::AreaDrag { .. } => {
                self.gesture = Gesture::None;
                if let Some((kind, anchor, now)) = self.area_wire.take() {
                    self.apply_area_drag(kind, anchor, now, base);
                }
            }
        }
    }

    #[cfg(test)]
    pub fn right_click(&mut self) -> bool {
        self.right_click_inner(None)
    }

    /// Right-click with access to the base image so pending Mosaic/Blur areas
    /// composite cleanly into `self.ink` on commit. Returns `false` if already idle.
    pub fn right_click_with_base(&mut self, base: &Bitmap) -> bool {
        self.right_click_inner(Some(base))
    }

    fn right_click_inner(&mut self, base: Option<&Bitmap>) -> bool {
        if self.poly.is_some() {
            self.finish_poly_selected();
            return true;
        }
        if self.stroke.is_some() || self.area_wire.is_some() || self.pending.is_some() {
            self.cancel_stroke();
            self.finalize_with_base_opt(base);
            true
        } else if self.tool_active {
            self.deselect_tool();
            true
        } else {
            false
        }
    }

    pub fn enter(&mut self) {
        self.finish_poly_selected();
    }

    /// Finish an active polyline, keeping it selected in `pending` so vertex handles show immediately.
    pub(crate) fn finish_poly_selected(&mut self) {
        let Some(mut points) = self.poly.take() else {
            return;
        };
        while points.len() >= 2 {
            let n = points.len();
            if (points[n - 1].0 - points[n - 2].0).hypot(points[n - 1].1 - points[n - 2].1) < 2.0 {
                points.pop();
            } else {
                break;
            }
        }
        if points.len() >= 2 {
            let (color, width) = self.params();
            let (start_cap, end_cap) = self.effective_caps();
            self.pending = Some(Pending::Shape {
                ink: Ink::Stroke {
                    points,
                    width,
                    color,
                    style: self.line_style,
                    start_cap,
                    end_cap,
                    square_tip: false,
                    is_polyline: true,
                    is_marker: false,
                    angle: 0.0,
                },
                anchor: (0.0, 0.0),
                drawing: false,
            });
            self.editing_idx = None;
            self.editing_dirty = false;
        }
    }

    pub(crate) fn end_poly(&mut self) {
        let Some(points) = self.poly.take() else {
            return;
        };
        if points.len() >= 2 {
            let (color, width) = self.params();
            let (start_cap, end_cap) = self.effective_caps();
            self.push_op(Op::Ink(Ink::Stroke {
                points,
                width,
                color,
                style: self.line_style,
                start_cap,
                end_cap,
                square_tip: false,
                is_polyline: true,
                is_marker: false,
                angle: 0.0,
            }));
        }
    }

    pub fn text_session(&self) -> Option<&TextSession> {
        match &self.pending {
            Some(Pending::Text {
                session,
                editing: true,
                ..
            }) => Some(session),
            _ => None,
        }
    }

    pub fn text_session_mut(&mut self) -> Option<&mut TextSession> {
        match &mut self.pending {
            Some(Pending::Text {
                session,
                editing: true,
                ..
            }) => Some(session),
            _ => None,
        }
    }

    pub fn text_editing(&self) -> bool {
        self.text_session().is_some()
    }

    pub fn text_select_all(&mut self) -> bool {
        if let Some(s) = self.text_session_mut() {
            s.select_all();
            true
        } else {
            false
        }
    }

    pub fn text_copy(&self) -> Option<String> {
        self.text_session()?.selected_text()
    }

    pub fn text_cut(&mut self, raster: &mut dyn TextRaster) -> Option<String> {
        let cut = self.text_session_mut()?.cut()?;
        self.editing_dirty = true;
        self.retext(raster);
        Some(cut)
    }

    pub fn text_paste(&mut self, text: &str, raster: &mut dyn TextRaster) -> bool {
        if let Some(s) = self.text_session_mut() {
            s.paste(text);
            self.editing_dirty = true;
            self.retext(raster);
            true
        } else {
            false
        }
    }

    pub fn text_key_ext(
        &mut self,
        key: TextKey,
        extend_sel: bool,
        raster: &mut dyn TextRaster,
    ) -> bool {
        if !self.text_editing() {
            return false;
        }
        let eaten = {
            let session = match &mut self.pending {
                Some(Pending::Text {
                    session,
                    editing: true,
                    ..
                }) => session,
                _ => return false,
            };
            match key {
                TextKey::Backspace => session.backspace(),
                TextKey::Delete => session.delete(),
                TextKey::Left => session.move_caret_ext(-1, extend_sel),
                TextKey::Right => session.move_caret_ext(1, extend_sel),
                TextKey::Up => session.move_line_ext(-1, extend_sel),
                TextKey::Down => session.move_line_ext(1, extend_sel),
                TextKey::Home => session.caret_to_end_ext(false, extend_sel),
                TextKey::End => session.caret_to_end_ext(true, extend_sel),
                TextKey::Enter => session.newline(),
            }
            true
        };
        if eaten {
            self.editing_dirty = true;
            self.retext(raster);
        }
        eaten
    }

    pub fn text_insert(&mut self, s: &str, raster: &mut dyn TextRaster) {
        if !self.text_editing() {
            return;
        }
        if let Some(Pending::Text {
            session,
            editing: true,
            ..
        }) = &mut self.pending
        {
            session.insert(s);
            self.editing_dirty = true;
        }
        self.retext(raster);
    }

    pub fn text_preedit(&mut self, s: &str) {
        if let Some(Pending::Text {
            session,
            editing: true,
            ..
        }) = &mut self.pending
        {
            session.set_preedit(s);
        }
    }

    pub fn escape(&mut self) -> bool {
        if self.text_editing() {
            let empty = self.text_session().is_some_and(|t| t.empty());
            if empty {
                self.pending = None;
                self.editing_idx = None;
                self.editing_dirty = false;
            } else {
                self.finalize();
            }
            return true;
        }
        if self.stroke.is_some() || self.poly.is_some() || self.area_wire.is_some() {
            self.cancel_stroke();
            return true;
        }
        if let Some(pending) = self.pending.take() {
            let lifted = self.editing_idx.take();
            self.editing_dirty = false;
            if lifted.is_some() {
                self.rebuild_ink();
                return true;
            }
            if let Pending::Shape {
                ink: Ink::Counter { number, .. },
                ..
            } = pending
            {
                if self.counter_next == number + 1 {
                    self.counter_next = number;
                }
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
pub(super) struct NoopRaster;
#[cfg(test)]
impl TextRaster for NoopRaster {
    fn rasterize(&mut self, _text: &str, _size: u32) -> Option<(Vec<u8>, usize, usize, i32, i32)> {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextKey {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
}

fn set_pending_angle(pending: &mut Pending, angle: f64) {
    match pending {
        Pending::Shape {
            ink:
                Ink::Rect { angle: a, .. }
                | Ink::Ellipse { angle: a, .. }
                | Ink::Stroke {
                    angle: a,
                    is_polyline: false,
                    ..
                },
            ..
        }
        | Pending::Text {
            ink: Ink::Text { angle: a, .. },
            ..
        } => *a = angle,
        Pending::Magnifier(m) => {
            m.angle = angle;
            m.patch = None;
        }
        Pending::Area(a) => {
            a.angle = angle;
            a.patch = None;
        }
        Pending::StrokePatch(s) => {
            s.angle = angle;
            s.patch = None;
        }
        Pending::EraseStroke(e) => {
            e.angle = angle;
        }
        _ => {}
    }
}

impl Session {
    fn hit_pending(&self, at: (f64, f64), tol: f64) -> Hit {
        match &self.pending {
            Some(pending) => geometry::hit(pending, at, tol),
            None => Hit::Miss,
        }
    }

    fn extend_stroke(&mut self, at: (f64, f64), screen_moved: f64, mods: GestureMods) {
        if screen_moved > CLICK_SLOP {
            if let Some(stroke) = &mut self.stroke {
                stroke.live = true;
            }
        }
        let Some(stroke) = &mut self.stroke else {
            return;
        };
        if !stroke.live {
            return;
        }
        // Shift on freehand Pen straightens to a single line; Shift on Marker/Mosaic/Eraser locks 45°.
        if mods.shift {
            let end = if self.tool == Tool::Pen {
                at
            } else {
                geometry::snap_angle_45(stroke.start, at)
            };
            stroke.points.clear();
            stroke.points.push(stroke.start);
            stroke.points.push(end);
            if stroke.kind == StrokeKind::Erase {
                let (start, width) = (stroke.start, stroke.width);
                self.rebuild_ink();
                pikna_raster::erase_line(&mut self.ink, start, end, width);
            }
            return;
        }
        let Some(&last) = stroke.points.last() else {
            return;
        };
        if last == at {
            return;
        }
        stroke.points.push(at);
        if stroke.kind == StrokeKind::Erase {
            let width = stroke.width;
            pikna_raster::erase_line(&mut self.ink, last, at, width);
        }
    }

    pub(crate) fn end_stroke_without_base(&mut self) {
        self.end_stroke(None);
    }

    pub(crate) fn end_stroke(&mut self, base: Option<&Bitmap>) {
        let Some(stroke) = self.stroke.take() else {
            return;
        };
        if !stroke.live {
            return;
        }
        match stroke.kind {
            StrokeKind::Erase => {
                let meta = PendingEraseStroke::from_points(stroke.points.clone(), stroke.width);
                self.save_snapshot();
                self.ops.push(Op::Erase {
                    points: stroke.points,
                    width: stroke.width,
                    meta: Some(meta),
                });
                if self.ops.len() > super::MAX_OPS {
                    self.ops.remove(0);
                    self.rebuild_ink();
                }
            }
            StrokeKind::Ink | StrokeKind::Marker => {
                let raw: Vec<(f32, f32)> = stroke
                    .points
                    .iter()
                    .map(|&(x, y)| (x as f32, y as f32))
                    .collect();
                let smoothed: Vec<(f64, f64)> = pikna_raster::smooth_freehand(&raw)
                    .into_iter()
                    .map(|(x, y)| (f64::from(x), f64::from(y)))
                    .collect();
                self.push_op(Op::Ink(Ink::Stroke {
                    points: smoothed,
                    width: stroke.width,
                    color: stroke.color,
                    style: stroke.style,
                    start_cap: CapStyle::None,
                    end_cap: CapStyle::None,
                    square_tip: stroke.square_tip,
                    is_polyline: false,
                    is_marker: stroke.kind == StrokeKind::Marker,
                    angle: 0.0,
                }));
            }
            StrokeKind::Mosaic => {
                let Some(base) = base else { return };
                let mut meta = PendingStrokePatch::from_points(
                    stroke.points,
                    stroke.width,
                    self.mosaic_blur,
                    self.mosaic_strength,
                );
                if let Some((px, py, patch)) = compute_stroke_patch(base, &self.ink, &meta) {
                    meta.patch = None;
                    self.push_op(Op::Patch {
                        x: px,
                        y: py,
                        patch: Arc::new(patch),
                        source: None,
                        stroke_meta: Some(meta),
                    });
                }
            }
        }
    }

    fn apply_area_drag(
        &mut self,
        kind: AreaWireKind,
        anchor: (f64, f64),
        now: (f64, f64),
        base: &Bitmap,
    ) {
        let x = anchor.0.min(now.0);
        let y = anchor.1.min(now.1);
        let w = (now.0 - anchor.0).abs();
        let h = (now.1 - anchor.1).abs();
        if w < 1.0 || h < 1.0 {
            return;
        }
        let mut area = PendingArea {
            kind,
            x,
            y,
            w,
            h,
            angle: 0.0,
            strength: self.mosaic_strength,
            patch: None,
        };
        if kind.is_erase() {
            // Keep area erasers re-editable & rotatable right after drag!
            self.pending = Some(Pending::Area(area));
        } else {
            area.patch = compute_area_patch(base, &self.ink, &area);
            if area.patch.is_some() {
                self.pending = Some(Pending::Area(area));
            }
        }
    }

    fn pending_outside(&self) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        match pending {
            Pending::Magnifier(m) => {
                let outside = m.x + m.w < 0.0
                    || m.y + m.h < 0.0
                    || m.x >= self.dims.0 as f64
                    || m.y >= self.dims.1 as f64;
                outside || m.w < 4.0 || m.h < 4.0
            }
            Pending::Area(a) => a.w < 2.0 || a.h < 2.0,
            Pending::StrokePatch(s) => s.w < 2.0 || s.h < 2.0,
            Pending::EraseStroke(e) => e.w < 2.0 || e.h < 2.0,
            Pending::Shape { ink, .. } | Pending::Text { ink, .. } => {
                let (x, y, w, h) = ink.bounds();
                let outside = x + w < 0.0
                    || y + h < 0.0
                    || x >= self.dims.0 as f64
                    || y >= self.dims.1 as f64;
                let degenerate = match ink {
                    Ink::Line { from, to, .. } => (from.0 - to.0).hypot(from.1 - to.1) < 0.5,
                    Ink::Rect { w, h, .. } | Ink::Ellipse { w, h, .. } => *w < 1.0 || *h < 1.0,
                    _ => false,
                };
                outside || degenerate
            }
        }
    }

    pub(crate) fn retext(&mut self, raster: &mut dyn TextRaster) {
        let Some(Pending::Text { ink, session, .. }) = &mut self.pending else {
            return;
        };
        let shown = session.shown();
        let (size, family, anchor) = match ink {
            Ink::Text {
                size,
                font_family,
                anchor,
                ..
            } => (*size, *font_family, *anchor),
            _ => return,
        };
        raster.set_font_family(family);
        let new = if shown.is_empty() {
            None
        } else {
            raster.rasterize(&shown, size)
        };
        if let Some(Pending::Text {
            ink:
                Ink::Text {
                    x,
                    y,
                    w,
                    h,
                    coverage,
                    radius,
                    text,
                    ..
                },
            session,
            ..
        }) = &mut self.pending
        {
            session.update_metrics(size, raster);
            *text = shown;
            match new {
                Some((cov, mw, mh, ox, oy)) => {
                    *radius = pikna_raster::outline_radius(size);
                    *coverage = Arc::new(cov);
                    *w = mw;
                    *h = mh;
                    *x = anchor.0.round() as i32 + ox;
                    *y = anchor.1.round() as i32 + oy;
                }
                None => {
                    *coverage = Arc::new(Vec::new());
                    *w = 0;
                    *h = 0;
                }
            }
        }
    }

    pub(crate) fn recolor_pending(&mut self) {
        let argb = self.color();
        match &mut self.pending {
            Some(Pending::Shape { ink, .. } | Pending::Text { ink, .. }) => {
                ink_recolor(ink, argb);
                self.editing_dirty = true;
            }
            Some(Pending::Magnifier(m)) => {
                m.color = argb;
                self.editing_dirty = true;
            }
            _ => {}
        }
    }

    pub fn pending_handles_meta(&self, stem: f64) -> Vec<(HandleKind, (f64, f64))> {
        match &self.pending {
            Some(pending) => geometry::handles_meta(pending, stem),
            None => Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn pending_handles(&self) -> Vec<(f64, f64)> {
        match &self.pending {
            Some(pending) => geometry::handles(pending),
            None => Vec::new(),
        }
    }

    #[allow(dead_code)]
    pub fn pending_rotate_stem(&self, stem: f64) -> Option<((f64, f64), (f64, f64))> {
        geometry::rotate_stem_segment(self.pending.as_ref()?, stem)
    }

    pub fn pending_dashed_corners(&self) -> Option<[(f64, f64); 4]> {
        geometry::rotated_corners(self.pending.as_ref()?)
    }

    #[cfg(test)]
    pub fn magnifier_source_handle(&self) -> Option<(f64, f64)> {
        match self.pending.as_ref()? {
            Pending::Magnifier(m) => Some(m.source),
            _ => None,
        }
    }

    pub fn pending_scratch(&self) -> Option<(i32, i32, Bitmap)> {
        if let Some(stroke) = &self.stroke {
            if matches!(stroke.kind, StrokeKind::Ink | StrokeKind::Marker)
                && stroke.live
                && !stroke.points.is_empty()
            {
                let ink = Ink::Stroke {
                    points: stroke.points.clone(),
                    width: stroke.width,
                    color: stroke.color,
                    style: stroke.style,
                    start_cap: CapStyle::None,
                    end_cap: CapStyle::None,
                    square_tip: stroke.square_tip,
                    is_polyline: false,
                    is_marker: stroke.kind == StrokeKind::Marker,
                    angle: 0.0,
                };
                return render_scratch(&[ink]);
            }
        }
        if let Some(points) = &self.poly {
            if points.len() >= 2 {
                let (color, width) = self.params();
                let (start_cap, end_cap) = self.effective_caps();
                let ink = Ink::Stroke {
                    points: points.clone(),
                    width,
                    color,
                    style: self.line_style,
                    start_cap,
                    end_cap,
                    square_tip: false,
                    is_polyline: true,
                    is_marker: false,
                    angle: 0.0,
                };
                return render_scratch(&[ink]);
            }
        }
        match self.pending.as_ref()? {
            Pending::Shape { ink, .. } => {
                if ink.is_marker() {
                    None
                } else {
                    render_scratch(std::slice::from_ref(ink))
                }
            }
            Pending::Text { ink, .. } => render_scratch(std::slice::from_ref(ink)),
            Pending::Magnifier(m) => {
                let decs = m.decorations();
                render_scratch(&decs)
            }
            Pending::Area(_) | Pending::StrokePatch(_) | Pending::EraseStroke(_) => None,
        }
    }

    #[cfg(test)]
    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    pub fn area_rubber_band(&self) -> Option<AreaWire> {
        self.area_wire
    }

    pub fn polyline_so_far(&self) -> Option<&Vec<(f64, f64)>> {
        self.poly.as_ref()
    }

    pub fn interacting(&self) -> bool {
        !matches!(self.gesture, Gesture::None)
    }
}

fn ink_recolor(ink: &mut Ink, argb: u32) {
    let color = match ink {
        Ink::Stroke { color, .. }
        | Ink::Line { color, .. }
        | Ink::Rect { color, .. }
        | Ink::Ellipse { color, .. }
        | Ink::Text { color, .. }
        | Ink::Counter { color, .. } => color,
    };
    *color = argb;
}

fn grow_shape(ink: &mut Ink, at: (f64, f64), anchor: (f64, f64), mods: GestureMods) {
    match ink {
        Ink::Line { to, .. } => {
            *to = if mods.shift {
                geometry::snap_angle_45(anchor, at)
            } else {
                at
            };
        }
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            let (bx, by, bw, bh) = geometry::box_from_drag(anchor, at, mods);
            *x = bx;
            *y = by;
            *w = bw;
            *h = bh;
        }
        _ => {}
    }
}

pub(super) fn render_scratch_pub(inks: &[Ink]) -> Option<(i32, i32, Bitmap)> {
    render_scratch(inks)
}

fn render_scratch(inks: &[Ink]) -> Option<(i32, i32, Bitmap)> {
    if inks.is_empty() {
        return None;
    }
    let mut x0 = f64::MAX;
    let mut y0 = f64::MAX;
    let mut x1 = f64::MIN;
    let mut y1 = f64::MIN;
    for ink in inks {
        let (bx, by, bw, bh) = ink.bounds();
        if bw < 0.5 || bh < 0.5 {
            continue;
        }
        x0 = x0.min(bx);
        y0 = y0.min(by);
        x1 = x1.max(bx + bw);
        y1 = y1.max(by + bh);
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (ox, oy) = (x0.floor() as i32, y0.floor() as i32);
    let (w, h) = (
        ((x1 - ox as f64).ceil() as usize).max(1),
        ((y1 - oy as f64).ceil() as usize).max(1),
    );
    if w.saturating_mul(h) > 64_000_000 {
        return None;
    }
    let mut bmp = Bitmap::transparent(w, h);
    for ink in inks {
        let ann = shifted(&ink.as_annotation(), -(ox as f64), -(oy as f64));
        bmp.draw_annotation(&ann);
    }
    if bmp.px.iter().all(|&p| p == 0) {
        return None;
    }
    Some((ox, oy, bmp))
}

fn shifted(ann: &pikna_raster::Annotation, dx: f64, dy: f64) -> pikna_raster::Annotation {
    use pikna_raster::Annotation as A;
    match ann {
        A::Line {
            from,
            to,
            width,
            color,
        } => A::Line {
            from: (from.0 + dx, from.1 + dy),
            to: (to.0 + dx, to.1 + dy),
            width: *width,
            color: *color,
        },
        A::Arrow {
            from,
            to,
            width,
            color,
        } => A::Arrow {
            from: (from.0 + dx, from.1 + dy),
            to: (to.0 + dx, to.1 + dy),
            width: *width,
            color: *color,
        },
        A::Rectangle {
            x,
            y,
            w,
            h,
            width,
            color,
        } => A::Rectangle {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
        },
        A::Ellipse {
            x,
            y,
            w,
            h,
            width,
            color,
        } => A::Ellipse {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
        },
        A::Pen {
            points,
            width,
            color,
        } => A::Pen {
            points: points.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(),
            width: *width,
            color: *color,
        },
        A::Mosaic { .. } => ann.clone(),
        A::Mask {
            x,
            y,
            w,
            h,
            coverage,
            color,
            outline,
        } => A::Mask {
            x: x + dx.round() as i32,
            y: y + dy.round() as i32,
            w: *w,
            h: *h,
            coverage: coverage.clone(),
            color: *color,
            outline: *outline,
        },
        A::StyledPath {
            points,
            width,
            color,
            style,
            start_cap,
            end_cap,
            square_tip,
        } => A::StyledPath {
            points: points.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(),
            width: *width,
            color: *color,
            style: *style,
            start_cap: *start_cap,
            end_cap: *end_cap,
            square_tip: *square_tip,
        },
        A::StyledRect {
            x,
            y,
            w,
            h,
            width,
            color,
            radius,
            filled,
            style,
            angle,
        } => A::StyledRect {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
            radius: *radius,
            filled: *filled,
            style: *style,
            angle: *angle,
        },
        A::StyledEllipse {
            x,
            y,
            w,
            h,
            width,
            color,
            filled,
            style,
            angle,
        } => A::StyledEllipse {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
            filled: *filled,
            style: *style,
            angle: *angle,
        },
        A::TextBox {
            x,
            y,
            w,
            h,
            coverage,
            color,
            outline,
            bg_box,
            bold,
            italic,
            angle,
        } => A::TextBox {
            x: x + dx.round() as i32,
            y: y + dy.round() as i32,
            w: *w,
            h: *h,
            coverage: coverage.clone(),
            color: *color,
            outline: *outline,
            bg_box: *bg_box,
            bold: *bold,
            italic: *italic,
            angle: *angle,
        },
        A::Counter {
            cx,
            cy,
            radius,
            color,
            style,
            label_cov,
            label_w,
            label_h,
            tail,
        } => A::Counter {
            cx: cx + dx,
            cy: cy + dy,
            radius: *radius,
            color: *color,
            style: *style,
            label_cov: label_cov.clone(),
            label_w: *label_w,
            label_h: *label_h,
            tail: tail.map(|(tx, ty)| (tx + dx, ty + dy)),
        },
    }
}
