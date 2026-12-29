//! Pointer and keyboard input state machine for the annotation session.

use pikna_raster::{Bitmap, CapStyle, LineStyle, PatchMask};

use super::geometry::{self, CursorHint, Hit};
use super::{
    rasterize_counter_label, AreaWire, AreaWireKind, BrushArea, Ink, Op, Pending, PendingMagnifier,
    Session, ShapeKind, StrokeInput, StrokeKind, TextRaster, TextSession, Tool, CLICK_SLOP,
};

/// Active pointer gesture inside the canvas.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Gesture {
    None,
    Drawing,
    Stroking,
    MaybePoly,
    Moving { last: (f64, f64) },
    Resizing { handle: usize },
    AreaDrag,
}

impl Session {
    /// Suggest a hover cursor icon at image coordinate `at`.
    pub fn cursor_hit(&self, at: (f64, f64), tol: f64) -> CursorHint {
        if let Some(pending) = &self.pending {
            if let Some(hint) = geometry::hover_cursor(pending, at, tol) {
                return hint;
            }
        }
        if self.tool == Tool::Text {
            CursorHint::Text
        } else {
            CursorHint::Crosshair
        }
    }

    /// Handle a primary button press at image coordinate `at`.
    pub fn press(&mut self, at: (f64, f64), tol: f64, raster: &mut dyn TextRaster) -> bool {
        if self.pending.is_some() {
            match self.hit_pending(at, tol) {
                Hit::Handle(i) => {
                    self.gesture = Gesture::Resizing { handle: i };
                    return true;
                }
                Hit::Body => {
                    self.gesture = Gesture::Moving { last: at };
                    return true;
                }
                Hit::Miss => self.finalize(),
            }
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
                    },
                };
                self.pending = Some(Pending::Shape {
                    ink,
                    anchor: at,
                    drawing: true,
                });
                self.gesture = Gesture::Drawing;
            }
            Tool::Line => {
                // Click without drag accumulates polyline vertices; drag draws a single editable segment/arrow.
                self.gesture = Gesture::MaybePoly;
                self.poly_press = Some(at);
            }
            Tool::Pen => {
                let (color, width) = self.params();
                self.stroke = Some(StrokeInput {
                    points: vec![at],
                    kind: StrokeKind::Ink,
                    width,
                    color,
                    style: self.pen_line_style,
                    square_tip: false,
                    live: false,
                });
                self.gesture = Gesture::Stroking;
            }
            Tool::Marker => match self.marker_area {
                BrushArea::Freehand => {
                    let (color, width) = self.params();
                    self.stroke = Some(StrokeInput {
                        points: vec![at],
                        kind: StrokeKind::Ink,
                        width,
                        color,
                        style: LineStyle::Solid,
                        square_tip: self.marker_square_tip,
                        live: false,
                    });
                    self.gesture = Gesture::Stroking;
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
                        }
                    };
                    self.pending = Some(Pending::Shape {
                        ink,
                        anchor: at,
                        drawing: true,
                    });
                    self.gesture = Gesture::Drawing;
                }
            },
            Tool::Mosaic => match self.mosaic_area {
                BrushArea::Freehand => {
                    let width = self.width();
                    self.stroke = Some(StrokeInput {
                        points: vec![at],
                        kind: StrokeKind::Mosaic,
                        width,
                        color: 0x6080_8080,
                        style: LineStyle::Solid,
                        square_tip: false,
                        live: false,
                    });
                    self.gesture = Gesture::Stroking;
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
                    self.gesture = Gesture::AreaDrag;
                }
            },
            Tool::Text => {
                let session = TextSession::new(at);
                let ink = Ink::Text {
                    x: at.0.round() as i32,
                    y: at.1.round() as i32,
                    w: 0,
                    h: 0,
                    coverage: Vec::new(),
                    radius: pikna_raster::outline_radius(self.font_size),
                    color: self.color(),
                    outline: self.text_outline,
                    bg_box: self.text_bg_box,
                    bold: self.text_bold,
                    italic: self.text_italic,
                    text: String::new(),
                    size: self.font_size,
                    anchor: at,
                };
                self.pending = Some(Pending::Text { ink, session });
                self.gesture = Gesture::None;
            }
            Tool::Counter => {
                let number = self.counter_next;
                let (label_cov, label_w, label_h) =
                    rasterize_counter_label(number, self.counter_radius, raster);
                let ink = Ink::Counter {
                    cx: at.0,
                    cy: at.1,
                    radius: self.counter_radius,
                    color: self.color(),
                    style: self.counter_style,
                    number,
                    label_cov,
                    label_w,
                    label_h,
                };
                self.counter_next = (number + 1).min(99);
                self.pending = Some(Pending::Shape {
                    ink,
                    anchor: at,
                    drawing: false,
                });
                // Allow click-and-drag repositioning immediately after placement.
                self.gesture = Gesture::Moving { last: at };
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
                    width,
                    color,
                    connector: self.mag_connector,
                    drawing: true,
                    patch: None,
                }));
                self.gesture = Gesture::Drawing;
            }
            Tool::Eraser => match self.eraser_area {
                BrushArea::Freehand => {
                    let width = self.width();
                    self.stroke = Some(StrokeInput {
                        points: vec![at],
                        kind: StrokeKind::Erase,
                        width,
                        color: 0,
                        style: LineStyle::Solid,
                        square_tip: false,
                        live: false,
                    });
                    self.gesture = Gesture::Stroking;
                }
                BrushArea::Rect => {
                    self.area_wire = Some((AreaWireKind::EraseRect, at, at));
                    self.gesture = Gesture::AreaDrag;
                }
                BrushArea::Ellipse => {
                    self.area_wire = Some((AreaWireKind::EraseEllipse, at, at));
                    self.gesture = Gesture::AreaDrag;
                }
            },
        }
        true
    }

    /// Drag pointer to `at` without Shift constraint.
    #[cfg(test)]
    pub fn drag_to(&mut self, at: (f64, f64), screen_moved: f64) {
        self.drag_to_with(at, screen_moved, false);
    }

    /// Drag pointer to `at` with optional `Shift` geometry constraint (square/circle/45°).
    pub fn drag_to_with(&mut self, at: (f64, f64), screen_moved: f64, constrained: bool) {
        match self.gesture {
            Gesture::None => {}
            Gesture::Drawing => match &mut self.pending {
                Some(Pending::Shape { ink, anchor, .. }) => {
                    grow_shape(ink, at, *anchor, constrained);
                }
                Some(Pending::Magnifier(m)) => {
                    let target = if constrained {
                        geometry::constrain_square(m.anchor, at)
                    } else {
                        at
                    };
                    m.x = m.anchor.0.min(target.0);
                    m.y = m.anchor.1.min(target.1);
                    m.w = (target.0 - m.anchor.0).abs();
                    m.h = (target.1 - m.anchor.1).abs();
                    if !m.source_custom {
                        m.source = (m.x + m.w / 2.0, m.y + m.h / 2.0);
                    }
                    m.patch = None;
                }
                _ => {}
            },
            Gesture::Stroking => self.extend_stroke(at, screen_moved),
            Gesture::MaybePoly => {
                if screen_moved > CLICK_SLOP {
                    let from = self.poly_press.take().unwrap_or(at);
                    self.poly = None;
                    let (color, width) = self.params();
                    let (start_cap, end_cap) = self.effective_caps();
                    let target = if constrained {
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
                        },
                        anchor: from,
                        drawing: true,
                    });
                    self.gesture = Gesture::Drawing;
                }
            }
            Gesture::Moving { last } => {
                let (dx, dy) = (at.0 - last.0, at.1 - last.1);
                match &mut self.pending {
                    Some(Pending::Shape { ink, .. } | Pending::Text { ink, .. }) => {
                        ink.translate(dx, dy);
                    }
                    Some(Pending::Magnifier(m)) => {
                        m.x += dx;
                        m.y += dy;
                        m.source.0 += dx;
                        m.source.1 += dy;
                        m.patch = None;
                    }
                    None => {}
                }
                self.gesture = Gesture::Moving { last: at };
            }
            Gesture::Resizing { handle } => {
                if let Some(pending) = &mut self.pending {
                    geometry::resize_pending(pending, handle, at, constrained);
                }
            }
            Gesture::AreaDrag => {
                if let Some((kind, anchor, _)) = self.area_wire {
                    let target = if constrained {
                        geometry::constrain_square(anchor, at)
                    } else {
                        at
                    };
                    self.area_wire = Some((kind, anchor, target));
                }
            }
        }
    }

    /// Release primary button; `base` is the unmodified source image for mosaic/blur/magnifier patches.
    pub fn release(&mut self, base: &Bitmap) {
        match self.gesture {
            Gesture::None => {}
            Gesture::Drawing => {
                match &mut self.pending {
                    Some(Pending::Shape { drawing, .. }) => *drawing = false,
                    Some(Pending::Magnifier(m)) => {
                        m.drawing = false;
                        m.recompute_patch(base);
                    }
                    _ => {}
                }
                if self.pending_outside() {
                    self.pending = None;
                }
                self.gesture = Gesture::None;
            }
            Gesture::Stroking => self.end_stroke(Some(base)),
            Gesture::MaybePoly => {
                if let Some(at) = self.poly_press.take() {
                    let snapped = self
                        .poly
                        .as_ref()
                        .and_then(|pts| pts.last().copied())
                        .map_or(at, |_| at);
                    self.poly.get_or_insert_with(Vec::new).push(snapped);
                }
                self.gesture = Gesture::None;
            }
            Gesture::Moving { .. } | Gesture::Resizing { .. } => {
                if let Some(Pending::Magnifier(m)) = &mut self.pending {
                    m.recompute_patch(base);
                }
                self.gesture = Gesture::None;
            }
            Gesture::AreaDrag => {
                self.gesture = Gesture::None;
                if let Some((kind, anchor, now)) = self.area_wire.take() {
                    self.apply_area_drag(kind, anchor, now, base);
                }
            }
        }
    }

    /// Right-click: finalize active shape/text/magnifier or finish an open polyline.
    pub fn right_click(&mut self) {
        self.cancel_stroke();
        self.end_poly();
        self.finalize();
    }

    /// Enter: finish an open polyline (text editing uses `text_key` instead).
    pub fn enter(&mut self) {
        self.end_poly();
    }

    /// Commit an open polyline if it has at least 2 vertices.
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
            }));
        }
    }

    pub fn text_session(&self) -> Option<&TextSession> {
        match &self.pending {
            Some(Pending::Text { session, .. }) => Some(session),
            _ => None,
        }
    }

    pub fn text_editing(&self) -> bool {
        self.text_session().is_some()
    }

    pub fn text_key(&mut self, key: TextKey, raster: &mut dyn TextRaster) -> bool {
        if !self.text_editing() {
            return false;
        }
        let eaten = {
            let session = match &mut self.pending {
                Some(Pending::Text { session, .. }) => session,
                _ => return false,
            };
            match key {
                TextKey::Backspace => session.backspace(),
                TextKey::Delete => session.delete(),
                TextKey::Left => session.move_caret(-1),
                TextKey::Right => session.move_caret(1),
                TextKey::Up => session.move_line(-1),
                TextKey::Down => session.move_line(1),
                TextKey::Home => session.caret_to_end(false),
                TextKey::End => session.caret_to_end(true),
                TextKey::Enter => session.newline(),
            }
            true
        };
        if eaten {
            self.retext(raster);
        }
        eaten
    }

    pub fn text_insert(&mut self, s: &str, raster: &mut dyn TextRaster) {
        if !self.text_editing() {
            return;
        }
        if let Some(Pending::Text { session, .. }) = &mut self.pending {
            session.insert(s);
        }
        self.retext(raster);
    }

    pub fn text_preedit(&mut self, s: &str) {
        if let Some(Pending::Text { session, .. }) = &mut self.pending {
            session.set_preedit(s);
        }
    }

    /// `Esc`: commit non-empty text (discard empty text), cancel active stroke/polyline,
    /// or discard a pending shape/magnifier. Returns `false` when nothing remained (host closes tool).
    pub fn escape(&mut self) -> bool {
        if self.text_editing() {
            let empty = self.text_session().is_some_and(|t| t.empty());
            if empty {
                self.pending = None;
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

/// Abstract editing keys forwarded into an active canvas text box.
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

impl Session {
    fn hit_pending(&self, at: (f64, f64), tol: f64) -> Hit {
        match &self.pending {
            Some(pending) => geometry::hit(pending, at, tol),
            None => Hit::Miss,
        }
    }

    fn extend_stroke(&mut self, at: (f64, f64), screen_moved: f64) {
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

    fn end_stroke(&mut self, base: Option<&Bitmap>) {
        let Some(stroke) = self.stroke.take() else {
            return;
        };
        if !stroke.live {
            return;
        }
        match stroke.kind {
            StrokeKind::Erase => {
                self.push_applied(Op::Erase {
                    points: stroke.points,
                    width: stroke.width,
                });
            }
            StrokeKind::Ink => {
                self.push_op(Op::Ink(Ink::Stroke {
                    points: stroke.points,
                    width: stroke.width,
                    color: stroke.color,
                    style: stroke.style,
                    start_cap: CapStyle::None,
                    end_cap: CapStyle::None,
                    square_tip: stroke.square_tip,
                }));
            }
            StrokeKind::Mosaic => {
                let Some(base) = base else { return };
                let mut x0 = f64::MAX;
                let mut y0 = f64::MAX;
                let mut x1 = f64::MIN;
                let mut y1 = f64::MIN;
                for &p in &stroke.points {
                    x0 = x0.min(p.0);
                    y0 = y0.min(p.1);
                    x1 = x1.max(p.0);
                    y1 = y1.max(p.1);
                }
                let pad = stroke.width as f64 / 2.0 + 2.0;
                let rx0 = ((x0 - pad).floor() as isize).max(0) as usize;
                let ry0 = ((y0 - pad).floor() as isize).max(0) as usize;
                let rx1 = ((x1 + pad).ceil() as isize)
                    .min(self.dims.0 as isize)
                    .max(0) as usize;
                let ry1 = ((y1 + pad).ceil() as isize)
                    .min(self.dims.1 as isize)
                    .max(0) as usize;
                if rx1 > rx0 && ry1 > ry0 {
                    let effect = self.patch_effect();
                    if let Some((px, py, patch)) = pikna_raster::masked_patch(
                        base,
                        (rx0, ry0, rx1 - rx0, ry1 - ry0),
                        effect,
                        PatchMask::Stroke {
                            points: &stroke.points,
                            width: stroke.width,
                        },
                    ) {
                        self.push_op(Op::Patch {
                            x: px,
                            y: py,
                            patch,
                        });
                    }
                }
            }
        }
    }

    fn push_applied(&mut self, op: Op) {
        self.redo.clear();
        self.ops.push(op);
        if self.ops.len() > super::MAX_OPS {
            let front = self.ops.remove(0);
            if front.touches_ink() {
                self.rebuild_ink();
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
        match kind {
            AreaWireKind::EraseRect | AreaWireKind::EraseEllipse => {
                let x = anchor.0.min(now.0);
                let y = anchor.1.min(now.1);
                let w = (now.0 - anchor.0).abs();
                let h = (now.1 - anchor.1).abs();
                if w < 1.0 || h < 1.0 {
                    return;
                }
                let op = if kind == AreaWireKind::EraseRect {
                    Op::EraseRect { x, y, w, h }
                } else {
                    Op::EraseEllipse { x, y, w, h }
                };
                self.push_op(op);
            }
            AreaWireKind::MosaicRect
            | AreaWireKind::MosaicEllipse
            | AreaWireKind::BlurRect
            | AreaWireKind::BlurEllipse => {
                let Some(region) = pikna_raster::mosaic_region(anchor, now, self.dims) else {
                    return;
                };
                let effect = self.patch_effect();
                let mask = match kind {
                    AreaWireKind::MosaicEllipse | AreaWireKind::BlurEllipse => PatchMask::Ellipse,
                    _ => PatchMask::Rect,
                };
                if let Some((x, y, patch)) = pikna_raster::masked_patch(base, region, effect, mask)
                {
                    self.push_op(Op::Patch { x, y, patch });
                }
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
        let Some(Pending::Text { ink, session }) = &mut self.pending else {
            return;
        };
        let shown = session.shown();
        let (size, anchor) = match ink {
            Ink::Text { size, anchor, .. } => (*size, *anchor),
            _ => return,
        };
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
            ..
        }) = &mut self.pending
        {
            *text = shown;
            match new {
                Some((cov, mw, mh, ox, oy)) => {
                    *radius = pikna_raster::outline_radius(size);
                    *coverage = cov;
                    *w = mw;
                    *h = mh;
                    *x = anchor.0.round() as i32 + ox;
                    *y = anchor.1.round() as i32 + oy;
                }
                None => {
                    *coverage = Vec::new();
                    *w = 0;
                    *h = 0;
                }
            }
        }
    }

    pub(crate) fn recolor_pending(&mut self) {
        let rgb = self.color() & 0x00FF_FFFF;
        match &mut self.pending {
            Some(Pending::Shape { ink, .. } | Pending::Text { ink, .. }) => {
                ink_recolor(ink, rgb);
            }
            Some(Pending::Magnifier(m)) => {
                m.color = (m.color & 0xFF00_0000) | rgb;
            }
            None => {}
        }
    }

    /// Pending handles in image coordinates (`0..8`, plus `8` = magnifier source anchor).
    pub fn pending_handles(&self) -> Vec<(f64, f64)> {
        match &self.pending {
            Some(pending) => geometry::handles(pending),
            None => Vec::new(),
        }
    }

    /// Index of the magnifier source-anchor handle if a magnifier is pending (drawn distinctly).
    pub fn magnifier_source_handle(&self) -> Option<(f64, f64)> {
        match &self.pending {
            Some(Pending::Magnifier(m)) => Some(m.source),
            _ => None,
        }
    }

    /// Scratch overlay preview `(x, y, bitmap)` for active stroke, open polyline, or pending shape/decorations.
    pub fn pending_scratch(&self) -> Option<(i32, i32, Bitmap)> {
        if let Some(stroke) = &self.stroke {
            if stroke.kind != StrokeKind::Erase && stroke.live && !stroke.points.is_empty() {
                let ink = Ink::Stroke {
                    points: stroke.points.clone(),
                    width: stroke.width,
                    color: stroke.color,
                    style: stroke.style,
                    start_cap: CapStyle::None,
                    end_cap: CapStyle::None,
                    square_tip: stroke.square_tip,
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
                };
                return render_scratch(&[ink]);
            }
        }
        match self.pending.as_ref()? {
            Pending::Shape { ink, .. } | Pending::Text { ink, .. } => {
                render_scratch(std::slice::from_ref(ink))
            }
            Pending::Magnifier(m) => {
                let decs = m.decorations();
                render_scratch(&decs)
            }
        }
    }

    #[cfg(test)]
    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    /// Active area drag rubber-band (mosaic/blur/eraser rect or ellipse).
    pub fn area_rubber_band(&self) -> Option<AreaWire> {
        self.area_wire
    }

    /// Vertices of an open polyline currently being placed.
    pub fn polyline_so_far(&self) -> Option<&Vec<(f64, f64)>> {
        self.poly.as_ref()
    }

    /// True while a drag/stroke/resize/move gesture is actively in progress.
    pub fn interacting(&self) -> bool {
        !matches!(self.gesture, Gesture::None)
    }
}

fn ink_recolor(ink: &mut Ink, rgb: u32) {
    let color = match ink {
        Ink::Stroke { color, .. }
        | Ink::Line { color, .. }
        | Ink::Rect { color, .. }
        | Ink::Ellipse { color, .. }
        | Ink::Text { color, .. }
        | Ink::Counter { color, .. } => color,
    };
    *color = (*color & 0xFF00_0000) | rgb;
}

fn grow_shape(ink: &mut Ink, at: (f64, f64), anchor: (f64, f64), constrained: bool) {
    match ink {
        Ink::Line { to, .. } => {
            *to = if constrained {
                geometry::snap_angle_45(anchor, at)
            } else {
                at
            };
        }
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            let target = if constrained {
                geometry::constrain_square(anchor, at)
            } else {
                at
            };
            *x = anchor.0.min(target.0);
            *y = anchor.1.min(target.1);
            *w = (target.0 - anchor.0).abs();
            *h = (target.1 - anchor.1).abs();
        }
        Ink::Stroke { .. } | Ink::Text { .. } | Ink::Counter { .. } => {}
    }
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
        } => A::StyledEllipse {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
            filled: *filled,
            style: *style,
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
        } => A::Counter {
            cx: cx + dx,
            cy: cy + dy,
            radius: *radius,
            color: *color,
            style: *style,
            label_cov: label_cov.clone(),
            label_w: *label_w,
            label_h: *label_h,
        },
    }
}
