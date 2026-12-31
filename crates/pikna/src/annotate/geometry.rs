//! Hit-testing, resize/rotation/tail/vertex handles, cursor hints, and drawing modifiers.

use std::f64::consts::FRAC_PI_4;

use super::{
    stroke_unrotated_box, Ink, Op, Pending, PendingArea, PendingEraseStroke, PendingMagnifier,
    PendingStrokePatch,
};

/// Modifier keys held during a canvas pointer gesture (Snipaste UX parity).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct GestureMods {
    pub shift: bool,
    pub ctrl: bool,
    pub space: bool,
}

/// Semantic kind of an interactive handle rendered around a pending annotation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandleKind {
    /// Box corner (`0..4`: TL, TR, BR, BL) or edge midpoint (`4..8`: T, R, B, L), or Line end (`0, 1`).
    Resize(usize),
    /// Circular top stem rotation handle.
    Rotate,
    /// Compact blue `[×]` delete badge on Text top-right.
    Delete,
    /// Compact blue `[⤡]` resize handle on Counter bottom-right.
    CounterScale,
    /// Invisible edge/corner grab zone (`0..4` corners, `4..8` edges) on the Magnifier source box.
    MagSourceResize(usize),
    /// Legacy magnifier source anchor (no longer emitted in Snipaste-parity mode).
    #[allow(dead_code)]
    MagSource,
    /// Individual polyline vertex handle.
    PolyVertex(usize),
    /// Counter callout pointer tail tip (legacy scenes only).
    CounterTail,
}

/// Hit result against an active pending annotation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Handle(HandleKind),
    /// Inside the Magnifier's source sampling box (dragging moves `source` while lens stays fixed).
    MagSourceBody,
    Body,
    Miss,
}

/// Hover cursor icon suggested by the annotation session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CursorHint {
    Default,
    Crosshair,
    Pointer,
    Text,
    Move,
    ResizeNwSe,
    ResizeNeSw,
    ResizeNs,
    ResizeEw,
    Rotate,
}

/// Stem length (in image pixels) above a box's top-center edge for the rotation handle.
#[cfg(test)]
pub const ROTATE_STEM_PX: f64 = 22.0;

/// Rotate point `(px, py)` around `(cx, cy)` by `angle` radians (clockwise, Y-down).
pub fn rotate_pt(px: f64, py: f64, cx: f64, cy: f64, angle: f64) -> (f64, f64) {
    if angle.abs() < 1e-6 {
        return (px, py);
    }
    let (s, c) = angle.sin_cos();
    let dx = px - cx;
    let dy = py - cy;
    (cx + dx * c - dy * s, cy + dx * s + dy * c)
}

/// Transform point `(px, py)` into unrotated local space centered at `(cx, cy)`.
pub fn unrotate_local(px: f64, py: f64, cx: f64, cy: f64, angle: f64) -> (f64, f64) {
    if angle.abs() < 1e-6 {
        return (px - cx, py - cy);
    }
    let (s, c) = angle.sin_cos();
    let dx = px - cx;
    let dy = py - cy;
    (dx * c + dy * s, -dx * s + dy * c)
}

/// Axis-aligned bounding box `(x, y, w, h)` enclosing a rotated box.
pub fn rotated_aabb(x: f64, y: f64, w: f64, h: f64, angle: f64) -> (f64, f64, f64, f64) {
    if angle.abs() < 1e-6 {
        return (x, y, w, h);
    }
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let hx = w / 2.0;
    let hy = h / 2.0;
    let (s, c) = angle.sin_cos();
    let ex = hx * c.abs() + hy * s.abs();
    let ey = hx * s.abs() + hy * c.abs();
    (cx - ex, cy - ey, ex * 2.0, ey * 2.0)
}

/// Padded unrotated editing box `(bx, by, bw, bh, angle)` for a Text annotation.
pub fn text_padded_box(ink: &Ink) -> Option<(f64, f64, f64, f64, f64)> {
    let Ink::Text {
        x,
        y,
        w,
        h,
        angle,
        size,
        ..
    } = ink
    else {
        return None;
    };
    let pad_x = 6.0;
    let pad_y = 4.0;
    let tw = (*w as f64).max(f64::from(*size) * 0.55);
    let th = (*h as f64).max(f64::from(*size) * 1.25);
    Some((
        *x as f64 - pad_x,
        *y as f64 - pad_y,
        tw + pad_x * 2.0,
        th + pad_y * 2.0,
        *angle,
    ))
}

/// Handle descriptors `(kind, image_pos)` for any pending annotation.
pub fn handles_meta(pending: &Pending, stem: f64) -> Vec<(HandleKind, (f64, f64))> {
    let stem = stem.max(12.0);
    match pending {
        Pending::Shape { drawing: true, .. } => Vec::new(),
        Pending::Magnifier(m) if m.drawing => Vec::new(),
        Pending::Shape { ink, .. } => ink_handles_meta(ink, stem),
        Pending::Text { ink, .. } => {
            if let Some((bx, by, bw, bh, angle)) = text_padded_box(ink) {
                let (cx, cy) = (bx + bw / 2.0, by + bh / 2.0);
                vec![
                    (HandleKind::Resize(0), rotate_pt(bx, by, cx, cy, angle)),
                    (HandleKind::Delete, rotate_pt(bx + bw, by, cx, cy, angle)),
                    (
                        HandleKind::Resize(2),
                        rotate_pt(bx + bw, by + bh, cx, cy, angle),
                    ),
                    (HandleKind::Resize(3), rotate_pt(bx, by + bh, cx, cy, angle)),
                    (HandleKind::Rotate, rotate_pt(cx, by - stem, cx, cy, angle)),
                ]
            } else {
                Vec::new()
            }
        }
        Pending::Magnifier(m) => {
            // Snipaste Magnifier has 8 hollow 7×7 lens resize handles only (no Rotate, no MagSource dot).
            let mut out = box_handles_meta(m.x, m.y, m.w, m.h, 0.0, stem);
            out.retain(|(k, _)| *k != HandleKind::Rotate);
            out
        }
        Pending::Area(a) => box_handles_meta(a.x, a.y, a.w, a.h, a.angle, stem),
        Pending::StrokePatch(s) => box_handles_meta(s.x, s.y, s.w, s.h, s.angle, stem),
        Pending::EraseStroke(e) => box_handles_meta(e.x, e.y, e.w, e.h, e.angle, stem),
    }
}

/// Handle positions only (compat helper).
#[cfg(test)]
pub fn handles(pending: &Pending) -> Vec<(f64, f64)> {
    handles_meta(pending, ROTATE_STEM_PX)
        .into_iter()
        .map(|(_, p)| p)
        .collect()
}

fn ink_handles_meta(ink: &Ink, stem: f64) -> Vec<(HandleKind, (f64, f64))> {
    match ink {
        Ink::Line { from, to, .. } => {
            vec![(HandleKind::Resize(0), *from), (HandleKind::Resize(1), *to)]
        }
        Ink::Rect {
            x, y, w, h, angle, ..
        }
        | Ink::Ellipse {
            x, y, w, h, angle, ..
        } => box_handles_meta(*x, *y, *w, *h, *angle, stem),
        Ink::Stroke {
            points,
            is_polyline: true,
            ..
        } => points
            .iter()
            .enumerate()
            .map(|(i, &p)| (HandleKind::PolyVertex(i), p))
            .collect(),
        Ink::Stroke {
            points,
            is_polyline: false,
            angle,
            ..
        } => {
            if points.is_empty() {
                Vec::new()
            } else {
                let (bx, by, bw, bh) = stroke_unrotated_box(points);
                box_handles_meta(bx, by, bw, bh, *angle, stem)
            }
        }
        Ink::Counter {
            cx,
            cy,
            radius,
            tail,
            ..
        } => {
            let mut out = vec![(HandleKind::CounterScale, (*cx + *radius, *cy + *radius))];
            if let Some(tip) = *tail {
                out.push((HandleKind::CounterTail, tip));
            }
            out
        }
        Ink::Text { .. } => Vec::new(),
    }
}

fn box_handles_meta(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle: f64,
    stem: f64,
) -> Vec<(HandleKind, (f64, f64))> {
    let (x0, y0, x1, y1) = (x, y, x + w, y + h);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let pts = [
        (x0, y0),
        (x1, y0),
        (x1, y1),
        (x0, y1),
        (cx, y0),
        (x1, cy),
        (cx, y1),
        (x0, cy),
    ];
    let mut out: Vec<(HandleKind, (f64, f64))> = pts
        .iter()
        .enumerate()
        .map(|(i, &(px, py))| (HandleKind::Resize(i), rotate_pt(px, py, cx, cy, angle)))
        .collect();
    out.push((HandleKind::Rotate, rotate_pt(cx, y0 - stem, cx, cy, angle)));
    out
}

#[allow(dead_code)]
/// Center `(cx, cy)` and rotation angle (if rotatable) for drawing the rotation stem line.
pub fn rotate_stem_segment(pending: &Pending, stem: f64) -> Option<((f64, f64), (f64, f64))> {
    let stem = stem.max(12.0);
    let (x, y, w, h, angle) = match pending {
        Pending::Shape {
            ink:
                Ink::Rect {
                    x, y, w, h, angle, ..
                }
                | Ink::Ellipse {
                    x, y, w, h, angle, ..
                },
            ..
        } => (*x, *y, *w, *h, *angle),
        Pending::Text { ink, .. } => {
            let (x, y, w, h, angle) = text_padded_box(ink)?;
            (x, y, w, h, angle)
        }
        Pending::Shape {
            ink: Ink::Counter { cx, cy, radius, .. },
            ..
        } => (
            *cx - *radius,
            *cy - *radius,
            *radius * 2.0,
            *radius * 2.0,
            0.0,
        ),
        Pending::Shape {
            ink:
                Ink::Stroke {
                    points,
                    is_polyline: false,
                    angle,
                    ..
                },
            ..
        } if !points.is_empty() => {
            let (bx, by, bw, bh) = stroke_unrotated_box(points);
            (bx, by, bw, bh, *angle)
        }
        Pending::Magnifier(m) => (m.x, m.y, m.w, m.h, m.angle),
        Pending::Area(a) => (a.x, a.y, a.w, a.h, a.angle),
        Pending::StrokePatch(s) => (s.x, s.y, s.w, s.h, s.angle),
        Pending::EraseStroke(e) => (e.x, e.y, e.w, e.h, e.angle),
        _ => return None,
    };
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    Some((
        rotate_pt(cx, y, cx, cy, angle),
        rotate_pt(cx, y - stem, cx, cy, angle),
    ))
}

/// Rotated 4 corners `(TL, TR, BR, BL)` for drawing the dashed bounding frame on pending text/areas.
pub fn rotated_corners(pending: &Pending) -> Option<[(f64, f64); 4]> {
    let (x, y, w, h, angle) = match pending {
        Pending::Text { ink, .. } => {
            let (x, y, w, h, angle) = text_padded_box(ink)?;
            (x, y, w, h, angle)
        }
        Pending::Shape {
            ink: Ink::Counter { cx, cy, radius, .. },
            ..
        } => (
            *cx - *radius,
            *cy - *radius,
            *radius * 2.0,
            *radius * 2.0,
            0.0,
        ),
        Pending::Area(a) => (a.x, a.y, a.w, a.h, a.angle),
        Pending::StrokePatch(s) => (s.x, s.y, s.w, s.h, s.angle),
        Pending::EraseStroke(e) => (e.x, e.y, e.w, e.h, e.angle),
        _ => return None,
    };
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    Some([
        rotate_pt(x, y, cx, cy, angle),
        rotate_pt(x + w, y, cx, cy, angle),
        rotate_pt(x + w, y + h, cx, cy, angle),
        rotate_pt(x, y + h, cx, cy, angle),
    ])
}

/// Rotation center of a pending item.
pub fn pending_center(pending: &Pending) -> Option<(f64, f64)> {
    match pending {
        Pending::Shape {
            ink: Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. },
            ..
        } => Some((x + w / 2.0, y + h / 2.0)),
        Pending::Shape {
            ink: Ink::Counter { cx, cy, .. },
            ..
        } => Some((*cx, *cy)),
        Pending::Shape {
            ink: Ink::Line { from, to, .. },
            ..
        } => Some(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0)),
        Pending::Text {
            ink: Ink::Text {
                x, y, w, h, size, ..
            },
            ..
        } => {
            let tw = (*w as f64).max(f64::from(*size) * 0.6);
            let th = (*h as f64).max(f64::from(*size) * 1.25);
            Some((*x as f64 + tw / 2.0, *y as f64 + th / 2.0))
        }
        Pending::Shape {
            ink: Ink::Stroke { points, .. },
            ..
        } if !points.is_empty() => {
            let (bx, by, bw, bh) = stroke_unrotated_box(points);
            Some((bx + bw / 2.0, by + bh / 2.0))
        }
        Pending::Magnifier(m) => Some((m.x + m.w / 2.0, m.y + m.h / 2.0)),
        Pending::Area(a) => Some((a.x + a.w / 2.0, a.y + a.h / 2.0)),
        Pending::StrokePatch(s) => Some((s.x + s.w / 2.0, s.y + s.h / 2.0)),
        Pending::EraseStroke(e) => Some((e.x + e.w / 2.0, e.y + e.h / 2.0)),
        _ => None,
    }
}

/// Hit-test `at` (image coordinates) against `pending` with tolerance `tol`.
pub fn hit(pending: &Pending, at: (f64, f64), tol: f64) -> Hit {
    let stem = (tol * 2.2).max(18.0);
    let hs = handles_meta(pending, stem);
    // Prioritize special handles (MagSource, CounterTail, Rotate) so they remain easy to grab.
    for &(kind, pos) in hs.iter().rev() {
        let extra = match kind {
            HandleKind::Delete | HandleKind::CounterScale => tol.max(7.0) + 3.0,
            HandleKind::MagSource | HandleKind::Rotate | HandleKind::CounterTail => tol + 2.0,
            _ => tol,
        };
        if (at.0 - pos.0).abs() <= extra && (at.1 - pos.1).abs() <= extra {
            return Hit::Handle(kind);
        }
    }
    if let Pending::Magnifier(m) = pending {
        if let Some(i) = hit_mag_source_edge(m, at, tol) {
            return Hit::Handle(HandleKind::MagSourceResize(i));
        }
        if m.hits_source_zone(at, tol) {
            return Hit::MagSourceBody;
        }
        if hit_rot_box(m.x, m.y, m.w, m.h, 0.0, at, tol) {
            return Hit::Body;
        }
        return Hit::Miss;
    }
    let body = match pending {
        Pending::Shape {
            ink:
                Ink::Rect {
                    x, y, w, h, angle, ..
                }
                | Ink::Ellipse {
                    x, y, w, h, angle, ..
                },
            ..
        } => hit_rot_box(*x, *y, *w, *h, *angle, at, tol),
        Pending::Shape { ink, .. } | Pending::Text { ink, .. } => hit_ink_body(ink, at, tol, true),
        Pending::Magnifier(_) => false,
        Pending::Area(a) => hit_rot_box(a.x, a.y, a.w, a.h, a.angle, at, tol),
        Pending::StrokePatch(s) => {
            point_near_polyline(at, &s.world_points(), tol.max(s.width as f64 / 2.0 + 3.0))
        }
        Pending::EraseStroke(e) => {
            point_near_polyline(at, &e.world_points(), tol.max(e.width as f64 / 2.0 + 3.0))
        }
    };
    if body {
        Hit::Body
    } else {
        Hit::Miss
    }
}

/// Hit-test a finalized scene [`Op`] for re-selection (`二次编辑`).
/// When `include_filled` is false (plain click without `Ctrl`/double-click), filled
/// background shapes are skipped so users can draw new shapes/arrows on top of them.
pub fn hit_op(op: &Op, at: (f64, f64), tol: f64, include_filled: bool) -> bool {
    match op {
        Op::Ink(ink) => hit_ink_body(ink, at, tol, include_filled),
        Op::Erase {
            points,
            width,
            meta,
        } => {
            let t = tol.max(*width as f64 / 2.0 + 3.0);
            if let Some(m) = meta {
                point_near_polyline(at, &m.world_points(), t)
            } else {
                point_near_polyline(at, points, t)
            }
        }
        Op::EraseRect {
            x, y, w, h, angle, ..
        }
        | Op::EraseEllipse {
            x, y, w, h, angle, ..
        } => include_filled && hit_rot_box(*x, *y, *w, *h, *angle, at, tol),
        Op::Patch {
            source: Some(src), ..
        } => include_filled && hit_rot_box(src.x, src.y, src.w, src.h, src.angle, at, tol),
        Op::Patch {
            stroke_meta: Some(sm),
            ..
        } => point_near_polyline(at, &sm.world_points(), tol.max(sm.width as f64 / 2.0 + 3.0)),
        Op::Magnifier {
            meta: Some(meta), ..
        } => {
            hit_rot_box(meta.x, meta.y, meta.w, meta.h, 0.0, at, tol)
                || meta.hits_source_zone(at, tol)
        }
        Op::Patch {
            source: None,
            stroke_meta: None,
            ..
        }
        | Op::Magnifier { meta: None, .. } => false,
    }
}

/// Cursor icon hint for hovering over `pending` at `at`.
pub fn hover_cursor(pending: &Pending, at: (f64, f64), tol: f64) -> Option<CursorHint> {
    match hit(pending, at, tol) {
        Hit::Miss => None,
        Hit::Body | Hit::MagSourceBody => Some(CursorHint::Move),
        Hit::Handle(HandleKind::Delete) => Some(CursorHint::Pointer),
        Hit::Handle(HandleKind::CounterScale) => Some(CursorHint::ResizeNwSe),
        Hit::Handle(HandleKind::Rotate) => Some(CursorHint::Rotate),
        Hit::Handle(
            HandleKind::MagSource | HandleKind::CounterTail | HandleKind::PolyVertex(_),
        ) => Some(CursorHint::Move),
        Hit::Handle(HandleKind::Resize(i) | HandleKind::MagSourceResize(i)) => {
            Some(match pending {
                Pending::Shape {
                    ink: Ink::Line { .. },
                    ..
                } => CursorHint::Move,
                _ => match i {
                    0 | 2 => CursorHint::ResizeNwSe,
                    1 | 3 => CursorHint::ResizeNeSw,
                    4 | 6 => CursorHint::ResizeNs,
                    5 | 7 => CursorHint::ResizeEw,
                    _ => CursorHint::Move,
                },
            })
        }
    }
}

fn hit_rot_box(x: f64, y: f64, w: f64, h: f64, angle: f64, at: (f64, f64), tol: f64) -> bool {
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let (lx, ly) = unrotate_local(at.0, at.1, cx, cy, angle);
    let hx = w.abs() / 2.0 + tol;
    let hy = h.abs() / 2.0 + tol;
    lx.abs() <= hx && ly.abs() <= hy
}

fn hit_ink_body(ink: &Ink, at: (f64, f64), tol: f64, include_filled: bool) -> bool {
    match ink {
        Ink::Rect {
            x,
            y,
            w,
            h,
            angle,
            filled,
            width,
            ..
        } => {
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            let (lx, ly) = unrotate_local(at.0, at.1, cx, cy, *angle);
            let hx = w.abs() / 2.0;
            let hy = h.abs() / 2.0;
            let pad = tol.max(*width as f64 / 2.0 + 3.0);
            if *filled {
                include_filled && lx.abs() <= hx + pad && ly.abs() <= hy + pad
            } else {
                // Hollow rect: inside thin frame ring OR within inner tolerance.
                let outer = lx.abs() <= hx + pad && ly.abs() <= hy + pad;
                let inner = lx.abs() < (hx - pad).max(0.0) && ly.abs() < (hy - pad).max(0.0);
                outer && !inner
            }
        }
        Ink::Ellipse {
            x,
            y,
            w,
            h,
            angle,
            filled,
            width,
            ..
        } => {
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            let (lx, ly) = unrotate_local(at.0, at.1, cx, cy, *angle);
            let rx = (w.abs() / 2.0).max(1.0);
            let ry = (h.abs() / 2.0).max(1.0);
            let pad = tol.max(*width as f64 / 2.0 + 3.0);
            let nd = (lx / rx).hypot(ly / ry);
            let scale = rx.min(ry);
            let edge_d = (nd - 1.0) * scale;
            if *filled {
                include_filled && edge_d <= pad
            } else {
                edge_d.abs() <= pad
            }
        }
        Ink::Text { .. } => {
            if let Some((bx, by, bw, bh, angle)) = text_padded_box(ink) {
                hit_rot_box(bx, by, bw, bh, angle, at, tol)
            } else {
                false
            }
        }
        Ink::Line {
            from, to, width, ..
        } => point_near_segment(at, *from, *to, tol.max(*width as f64 / 2.0 + 3.0)),
        Ink::Counter {
            cx,
            cy,
            radius,
            tail,
            ..
        } => {
            if (at.0 - cx).hypot(at.1 - cy) <= *radius + tol {
                return true;
            }
            if let Some(tip) = *tail {
                return point_near_segment(at, (*cx, *cy), tip, tol + 2.0);
            }
            false
        }
        Ink::Stroke {
            points,
            width,
            angle,
            ..
        } => {
            let t = tol.max(*width as f64 / 2.0 + 3.0);
            if angle.abs() > 1e-6 && !points.is_empty() {
                let (bx, by, bw, bh) = stroke_unrotated_box(points);
                let (cx, cy) = (bx + bw * 0.5, by + bh * 0.5);
                let rot: Vec<(f64, f64)> = points
                    .iter()
                    .map(|&(px, py)| rotate_pt(px, py, cx, cy, *angle))
                    .collect();
                point_near_polyline(at, &rot, t)
            } else {
                point_near_polyline(at, points, t)
            }
        }
    }
}

fn point_near_polyline(p: (f64, f64), points: &[(f64, f64)], tol: f64) -> bool {
    if points.len() == 1 {
        return (p.0 - points[0].0).hypot(p.1 - points[0].1) <= tol;
    }
    points
        .windows(2)
        .any(|w| point_near_segment(p, w[0], w[1], tol))
}

fn point_near_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64), tol: f64) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let dist = if len2 == 0.0 {
        (p.0 - a.0).hypot(p.1 - a.1)
    } else {
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
        (p.0 - (a.0 + dx * t)).hypot(p.1 - (a.1 + dy * t))
    };
    dist <= tol
}

/// Snap a point `to` relative to `from` to the nearest 45° angle increment (Shift constraint).
pub fn snap_angle_45(from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = dx.hypot(dy);
    if len < 1e-6 {
        return to;
    }
    let angle = (dy.atan2(dx) / FRAC_PI_4).round() * FRAC_PI_4;
    (from.0 + len * angle.cos(), from.1 + len * angle.sin())
}

/// Snap a rotation angle in radians to 15° increments (`Shift` during rotation).
pub fn snap_angle_15(angle: f64) -> f64 {
    let step = std::f64::consts::PI / 12.0;
    (angle / step).round() * step
}

/// Constrain a dragged endpoint `at` relative to `anchor` into a square (Shift constraint).
pub fn constrain_square(anchor: (f64, f64), at: (f64, f64)) -> (f64, f64) {
    let dx = at.0 - anchor.0;
    let dy = at.1 - anchor.1;
    let side = dx.abs().max(dy.abs());
    (
        anchor.0 + if dx < 0.0 { -side } else { side },
        anchor.1 + if dy < 0.0 { -side } else { side },
    )
}

/// Compute box `(x, y, w, h)` from `anchor` and `at`, respecting `Shift` (square) and `Ctrl` (center-out).
pub fn box_from_drag(
    anchor: (f64, f64),
    at: (f64, f64),
    mods: GestureMods,
) -> (f64, f64, f64, f64) {
    if mods.ctrl {
        let mut hx = (at.0 - anchor.0).abs();
        let mut hy = (at.1 - anchor.1).abs();
        if mods.shift {
            let side = hx.max(hy);
            hx = side;
            hy = side;
        }
        (anchor.0 - hx, anchor.1 - hy, hx * 2.0, hy * 2.0)
    } else {
        let target = if mods.shift {
            constrain_square(anchor, at)
        } else {
            at
        };
        (
            anchor.0.min(target.0),
            anchor.1.min(target.1),
            (target.0 - anchor.0).abs(),
            (target.1 - anchor.1).abs(),
        )
    }
}

/// Resize a pending annotation by dragging a resize/vertex/tail/source handle to `at`.
pub fn resize_pending(
    pending: &mut Pending,
    kind: HandleKind,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    match (pending, kind) {
        (
            Pending::Shape {
                ink: Ink::Stroke { points, .. },
                ..
            },
            HandleKind::PolyVertex(idx),
        ) => {
            if let Some(pt) = points.get_mut(idx) {
                *pt = at;
            }
        }
        (
            Pending::Shape {
                ink:
                    Ink::Counter {
                        cx,
                        cy,
                        radius,
                        tail,
                        ..
                    },
                ..
            },
            HandleKind::CounterTail,
        ) => {
            let dist = (at.0 - *cx).hypot(at.1 - *cy);
            *tail = if dist > *radius + 3.0 { Some(at) } else { None };
        }
        (Pending::Shape { ink, .. }, HandleKind::Resize(handle)) => {
            resize_ink(ink, handle, at, mods, orig_aspect);
        }
        (Pending::Magnifier(m), kind) => resize_magnifier(m, kind, at, mods, orig_aspect),
        (Pending::Area(a), HandleKind::Resize(handle)) => {
            resize_area(a, handle, at, mods, orig_aspect);
        }
        (Pending::StrokePatch(s), HandleKind::Resize(handle)) => {
            resize_stroke_patch(s, handle, at, mods, orig_aspect);
        }
        (Pending::EraseStroke(e), HandleKind::Resize(handle)) => {
            resize_erase_stroke(e, handle, at, mods, orig_aspect);
        }
        _ => {}
    }
}

/// Extract current unrotated aspect ratio `w / h` for Shift-locked proportional resizing.
pub fn pending_aspect(pending: &Pending) -> Option<f64> {
    let (w, h) = match pending {
        Pending::Shape {
            ink: Ink::Rect { w, h, .. } | Ink::Ellipse { w, h, .. },
            ..
        } => (*w, *h),
        Pending::Shape {
            ink:
                Ink::Stroke {
                    points,
                    is_polyline: false,
                    ..
                },
            ..
        } => {
            let (_, _, w, h) = stroke_unrotated_box(points);
            (w, h)
        }
        Pending::Magnifier(m) => (m.w, m.h),
        Pending::Area(a) => (a.w, a.h),
        Pending::StrokePatch(s) => (s.w, s.h),
        Pending::EraseStroke(e) => (e.w, e.h),
        _ => return None,
    };
    (w >= 1.0 && h >= 1.0).then_some((w / h).clamp(0.05, 20.0))
}

fn constrain_aspect(anchor: (f64, f64), at: (f64, f64), aspect: f64) -> (f64, f64) {
    let dx = at.0 - anchor.0;
    let dy = at.1 - anchor.1;
    let sx = if dx < 0.0 { -1.0 } else { 1.0 };
    let sy = if dy < 0.0 { -1.0 } else { 1.0 };
    let (adx, ady) = (dx.abs(), dy.abs());
    let (nw, nh) = if adx >= ady * aspect {
        (adx, adx / aspect)
    } else {
        (ady * aspect, ady)
    };
    (anchor.0 + sx * nw, anchor.1 + sy * nh)
}

fn resize_ink(
    ink: &mut Ink,
    handle: usize,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    match ink {
        Ink::Line { from, to, .. } => {
            if handle == 0 {
                *from = if mods.shift {
                    snap_angle_45(*to, at)
                } else {
                    at
                };
            } else {
                *to = if mods.shift {
                    snap_angle_45(*from, at)
                } else {
                    at
                };
            }
        }
        Ink::Rect {
            x, y, w, h, angle, ..
        }
        | Ink::Ellipse {
            x, y, w, h, angle, ..
        } => {
            resize_box_rotated(x, y, w, h, *angle, handle, at, mods, orig_aspect);
        }
        Ink::Stroke {
            points,
            is_polyline: false,
            angle,
            ..
        } if !points.is_empty() => {
            let (mut x, mut y, mut w, mut h) = stroke_unrotated_box(points);
            let old_x = x;
            let old_y = y;
            let old_w = w.max(1e-6);
            let old_h = h.max(1e-6);
            resize_box_rotated(
                &mut x,
                &mut y,
                &mut w,
                &mut h,
                *angle,
                handle,
                at,
                mods,
                orig_aspect,
            );
            let nw = w.max(4.0);
            let nh = h.max(4.0);
            for p in points.iter_mut() {
                let nx = (p.0 - old_x) / old_w;
                let ny = (p.1 - old_y) / old_h;
                p.0 = x + nx * nw;
                p.1 = y + ny * nh;
            }
        }
        _ => {}
    }
}

/// Hit-test the 4 corners (`0..4`: TL, TR, BR, BL) and 4 edges (`4..8`: T, R, B, L)
/// of a selected Magnifier's source box without drawing extra handle squares.
/// Always leaves an interior move core so even small source boxes remain draggable.
pub fn hit_mag_source_edge(m: &PendingMagnifier, at: (f64, f64), tol: f64) -> Option<usize> {
    if m.drawing {
        return None;
    }
    let (sx, sy, sw, sh) = m.source_box();
    let lcx = m.x + m.w * 0.5;
    let lcy = m.y + m.h * 0.5;
    let sep = m.boxes_separated();
    if !sep && (m.source.0 - lcx).hypot(m.source.1 - lcy) < 2.0 && m.zoom <= 1.15 {
        return None;
    }
    let in_tol = tol.min(sw * 0.28).min(sh * 0.28).max(2.0);
    let out_tol = if sep {
        tol * 0.75
    } else {
        (tol * 0.5)
            .min((m.w - sw).max(0.0) * 0.25)
            .min((m.h - sh).max(0.0) * 0.25)
    };
    if m.ellipse {
        let dx = at.0 - m.source.0;
        let dy = at.1 - m.source.1;
        let rx = (sw * 0.5).max(1.0);
        let ry = (sh * 0.5).max(1.0);
        let nr = (dx / rx).hypot(dy / ry);
        if nr <= 1e-4 {
            return None;
        }
        let bx = m.source.0 + dx / nr;
        let by = m.source.1 + dy / nr;
        let d_edge = (at.0 - bx).hypot(at.1 - by);
        if !((nr < 1.0 && d_edge <= in_tol) || (nr >= 1.0 && d_edge <= out_tol)) {
            return None;
        }
        let deg = dy.atan2(dx).to_degrees();
        let idx = if (-22.5..22.5).contains(&deg) {
            5
        } else if (22.5..67.5).contains(&deg) {
            2
        } else if (67.5..112.5).contains(&deg) {
            6
        } else if (112.5..157.5).contains(&deg) {
            3
        } else if (-67.5..-22.5).contains(&deg) {
            1
        } else if (-112.5..-67.5).contains(&deg) {
            4
        } else if (-157.5..-112.5).contains(&deg) {
            0
        } else {
            7
        };
        return Some(idx);
    }
    let (sx1, sy1) = (sx + sw, sy + sh);
    if at.0 < sx - out_tol || at.0 > sx1 + out_tol || at.1 < sy - out_tol || at.1 > sy1 + out_tol {
        return None;
    }
    let c_tol = tol.min(sw * 0.32).min(sh * 0.32).max(2.5);
    if (at.0 - sx).abs() <= c_tol && (at.1 - sy).abs() <= c_tol {
        return Some(0);
    }
    if (at.0 - sx1).abs() <= c_tol && (at.1 - sy).abs() <= c_tol {
        return Some(1);
    }
    if (at.0 - sx1).abs() <= c_tol && (at.1 - sy1).abs() <= c_tol {
        return Some(2);
    }
    if (at.0 - sx).abs() <= c_tol && (at.1 - sy1).abs() <= c_tol {
        return Some(3);
    }
    if at.1 <= sy + in_tol && at.0 >= sx && at.0 <= sx1 {
        return Some(4);
    }
    if at.0 >= sx1 - in_tol && at.1 >= sy && at.1 <= sy1 {
        return Some(5);
    }
    if at.1 >= sy1 - in_tol && at.0 >= sx && at.0 <= sx1 {
        return Some(6);
    }
    if at.0 <= sx + in_tol && at.1 >= sy && at.1 <= sy1 {
        return Some(7);
    }
    None
}

fn clamp_axis_min(old_x: f64, old_w: f64, x: &mut f64, w: &mut f64, min_w: f64) {
    if *w >= min_w {
        return;
    }
    let old_x1 = old_x + old_w;
    let dl = (*x - old_x).abs();
    let dr = ((*x + *w) - old_x1).abs();
    if (dl - dr).abs() < 1e-6 {
        let c = old_x + old_w * 0.5;
        *x = c - min_w * 0.5;
    } else if dl > dr {
        *x = old_x1 - min_w;
    }
    *w = min_w;
}

fn resize_magnifier(
    m: &mut PendingMagnifier,
    kind: HandleKind,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    let z = m.zoom.max(1.0);
    match kind {
        HandleKind::MagSource => {
            m.source = at;
            m.source_custom = true;
            m.patch = None;
        }
        HandleKind::Resize(handle) => {
            let (old_lx, old_ly, old_lw, old_lh) = (m.x, m.y, m.w, m.h);
            let (old_sx, old_sy, _, _) = m.source_box();
            resize_box_rotated(
                &mut m.x,
                &mut m.y,
                &mut m.w,
                &mut m.h,
                m.angle,
                handle,
                at,
                mods,
                orig_aspect,
            );
            clamp_axis_min(old_lx, old_lw, &mut m.x, &mut m.w, 4.0 * z);
            clamp_axis_min(old_ly, old_lh, &mut m.y, &mut m.h, 4.0 * z);
            if !m.source_custom {
                m.source = (m.x + m.w * 0.5, m.y + m.h * 0.5);
            } else {
                // Anchor the source box's opposite edge when resizing a separated lens handle.
                let new_sw = m.w / z;
                let new_sh = m.h / z;
                let new_sx = old_sx + (m.x - old_lx) / z;
                let new_sy = old_sy + (m.y - old_ly) / z;
                m.source = (new_sx + new_sw * 0.5, new_sy + new_sh * 0.5);
                m.source_custom = m.boxes_separated();
            }
            m.patch = None;
        }
        HandleKind::MagSourceResize(handle) => {
            let (old_sx, old_sy, old_sw, old_sh) = m.source_box();
            let (mut sx, mut sy, mut sw, mut sh) = (old_sx, old_sy, old_sw, old_sh);
            resize_box_rotated(
                &mut sx,
                &mut sy,
                &mut sw,
                &mut sh,
                0.0,
                handle,
                at,
                mods,
                orig_aspect,
            );
            clamp_axis_min(old_sx, old_sw, &mut sx, &mut sw, 4.0);
            clamp_axis_min(old_sy, old_sh, &mut sy, &mut sh, 4.0);
            m.source = (sx + sw * 0.5, sy + sh * 0.5);
            let new_lw = sw * z;
            let new_lh = sh * z;
            if !m.source_custom {
                m.x = m.source.0 - new_lw * 0.5;
                m.y = m.source.1 - new_lh * 0.5;
            } else {
                // Anchor the lens box's opposite edge when resizing a separated source border.
                m.x += (sx - old_sx) * z;
                m.y += (sy - old_sy) * z;
            }
            m.w = new_lw;
            m.h = new_lh;
            m.source_custom = m.boxes_separated();
            m.patch = None;
        }
        _ => {}
    }
}

fn resize_area(
    a: &mut PendingArea,
    handle: usize,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    resize_box_rotated(
        &mut a.x,
        &mut a.y,
        &mut a.w,
        &mut a.h,
        a.angle,
        handle,
        at,
        mods,
        orig_aspect,
    );
    a.patch = None;
}

fn resize_stroke_patch(
    s: &mut PendingStrokePatch,
    handle: usize,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    resize_box_rotated(
        &mut s.x,
        &mut s.y,
        &mut s.w,
        &mut s.h,
        s.angle,
        handle,
        at,
        mods,
        orig_aspect,
    );
    s.w = s.w.max(4.0);
    s.h = s.h.max(4.0);
    s.patch = None;
}

fn resize_erase_stroke(
    e: &mut PendingEraseStroke,
    handle: usize,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    resize_box_rotated(
        &mut e.x,
        &mut e.y,
        &mut e.w,
        &mut e.h,
        e.angle,
        handle,
        at,
        mods,
        orig_aspect,
    );
    e.w = e.w.max(4.0);
    e.h = e.h.max(4.0);
}

#[allow(clippy::too_many_arguments)]
fn resize_box_rotated(
    x: &mut f64,
    y: &mut f64,
    w: &mut f64,
    h: &mut f64,
    angle: f64,
    handle: usize,
    at: (f64, f64),
    mods: GestureMods,
    orig_aspect: Option<f64>,
) {
    let cx = *x + *w / 2.0;
    let cy = *y + *h / 2.0;
    let local_at = unrotate_local(at.0, at.1, cx, cy, angle);
    let local_center = (cx, cy);
    let mut lx0 = -*w / 2.0;
    let mut ly0 = -*h / 2.0;
    let mut lx1 = *w / 2.0;
    let mut ly1 = *h / 2.0;

    if mods.ctrl {
        let mut hx = local_at.0.abs();
        let mut hy = local_at.1.abs();
        if mods.shift && handle < 4 {
            if let Some(aspect) = orig_aspect {
                if hx >= hy * aspect {
                    hy = hx / aspect;
                } else {
                    hx = hy * aspect;
                }
            } else {
                let side = hx.max(hy);
                hx = side;
                hy = side;
            }
        }
        match handle {
            0..=3 => {
                lx0 = -hx;
                lx1 = hx;
                ly0 = -hy;
                ly1 = hy;
            }
            4 | 6 => {
                ly0 = -hy;
                ly1 = hy;
            }
            5 | 7 => {
                lx0 = -hx;
                lx1 = hx;
            }
            _ => {}
        }
    } else {
        let target = if mods.shift && handle < 4 {
            let opp = match handle {
                0 => (lx1, ly1),
                1 => (lx0, ly1),
                2 => (lx0, ly0),
                _ => (lx1, ly0),
            };
            match orig_aspect {
                Some(aspect) => constrain_aspect(opp, local_at, aspect),
                None => constrain_square(opp, local_at),
            }
        } else {
            local_at
        };
        match handle {
            0 => {
                lx0 = target.0;
                ly0 = target.1;
            }
            1 => {
                lx1 = target.0;
                ly0 = target.1;
            }
            2 => {
                lx1 = target.0;
                ly1 = target.1;
            }
            3 => {
                lx0 = target.0;
                ly1 = target.1;
            }
            4 => ly0 = target.1,
            5 => lx1 = target.0,
            6 => ly1 = target.1,
            7 => lx0 = target.0,
            _ => {}
        }
    }

    let nw = (lx1 - lx0).abs();
    let nh = (ly1 - ly0).abs();
    let ncx_local = (lx0 + lx1) / 2.0;
    let ncy_local = (ly0 + ly1) / 2.0;
    let (ncx, ncy) = rotate_pt(
        local_center.0 + ncx_local,
        local_center.1 + ncy_local,
        local_center.0,
        local_center.1,
        angle,
    );
    *x = ncx - nw / 2.0;
    *y = ncy - nh / 2.0;
    *w = nw;
    *h = nh;
}
