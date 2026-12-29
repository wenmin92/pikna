//! Hit-testing, resize handles, cursor hints, and Shift constraint geometry for pending items.

use super::{Ink, Pending, PendingMagnifier};

/// Hit result against an active pending annotation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    /// Pressed a handle (`0..8` resize/endpoint handles, or `8` for magnifier source anchor).
    Handle(usize),
    /// Pressed the body of the annotation (drag moves it).
    Body,
    /// Outside the pending annotation (starts a new stroke/shape).
    Miss,
}

/// Hover cursor icon suggested by the annotation session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CursorHint {
    Crosshair,
    Text,
    Move,
    ResizeNwSe,
    ResizeNeSw,
    ResizeNs,
    ResizeEw,
}

/// Handle positions in image coordinates for any pending annotation.
///
/// - Line/Arrow: `0` = start, `1` = end.
/// - Rect/Ellipse: `0..4` = TL, TR, BR, BL corners; `4..8` = T, R, B, L edge midpoints.
/// - Magnifier: `0..8` = lens box handles, `8` = magnified source anchor center.
/// - Counter/Text/Stroke: empty (body-drag only).
pub fn handles(pending: &Pending) -> Vec<(f64, f64)> {
    match pending {
        Pending::Shape { ink, .. } => ink_handles(ink),
        Pending::Text { .. } => Vec::new(),
        Pending::Magnifier(m) => {
            let mut h = rect_handles(m.x, m.y, m.w, m.h);
            h.push(m.source);
            h
        }
    }
}

fn ink_handles(ink: &Ink) -> Vec<(f64, f64)> {
    match ink {
        Ink::Line { from, to, .. } => vec![*from, *to],
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            rect_handles(*x, *y, *w, *h)
        }
        Ink::Stroke { .. } | Ink::Text { .. } | Ink::Counter { .. } => Vec::new(),
    }
}

fn rect_handles(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64)> {
    let (x0, y0, x1, y1) = (x, y, x + w, y + h);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    vec![
        (x0, y0),
        (x1, y0),
        (x1, y1),
        (x0, y1),
        (mx, y0),
        (x1, my),
        (mx, y1),
        (x0, my),
    ]
}

/// Hit-test `at` (image coordinates) against `pending` with tolerance `tol`.
pub fn hit(pending: &Pending, at: (f64, f64), tol: f64) -> Hit {
    let hs = handles(pending);
    // Check magnifier source anchor (handle 8) first so it stays easy to grab even at lens center.
    if matches!(pending, Pending::Magnifier(_)) && hs.len() == 9 {
        let src = hs[8];
        if (at.0 - src.0).abs() <= tol && (at.1 - src.1).abs() <= tol {
            return Hit::Handle(8);
        }
    }
    for (i, h) in hs.iter().enumerate() {
        if (at.0 - h.0).abs() <= tol && (at.1 - h.1).abs() <= tol {
            return Hit::Handle(i);
        }
    }
    let body = match pending {
        Pending::Shape { ink, .. } | Pending::Text { ink, .. } => hit_ink_body(ink, at, tol),
        Pending::Magnifier(m) => {
            let (x0, x1) = (m.x - tol, m.x + m.w + tol);
            let (y0, y1) = (m.y - tol, m.y + m.h + tol);
            at.0 >= x0 && at.0 <= x1 && at.1 >= y0 && at.1 <= y1
        }
    };
    if body {
        Hit::Body
    } else {
        Hit::Miss
    }
}

/// Cursor icon hint for hovering over `pending` at `at`.
pub fn hover_cursor(pending: &Pending, at: (f64, f64), tol: f64) -> Option<CursorHint> {
    match hit(pending, at, tol) {
        Hit::Miss => None,
        Hit::Body => Some(CursorHint::Move),
        Hit::Handle(i) => Some(match pending {
            Pending::Shape {
                ink: Ink::Line { .. },
                ..
            } => CursorHint::Move,
            Pending::Magnifier(_) if i == 8 => CursorHint::Move,
            _ => match i {
                0 | 2 => CursorHint::ResizeNwSe,
                1 | 3 => CursorHint::ResizeNeSw,
                4 | 6 => CursorHint::ResizeNs,
                5 | 7 => CursorHint::ResizeEw,
                _ => CursorHint::Move,
            },
        }),
    }
}

fn hit_ink_body(ink: &Ink, at: (f64, f64), tol: f64) -> bool {
    match ink {
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            let (x0, x1) = (x.min(x + w) - tol, x.max(x + w) + tol);
            let (y0, y1) = (y.min(y + h) - tol, y.max(y + h) + tol);
            at.0 >= x0 && at.0 <= x1 && at.1 >= y0 && at.1 <= y1
        }
        Ink::Text { .. } => {
            let (x, y, w, h) = ink.bounds();
            at.0 >= x - tol && at.0 <= x + w + tol && at.1 >= y - tol && at.1 <= y + h + tol
        }
        Ink::Line { from, to, .. } => point_near_segment(at, *from, *to, tol),
        Ink::Counter { cx, cy, radius, .. } => (at.0 - cx).hypot(at.1 - cy) <= *radius + tol,
        Ink::Stroke { .. } => false,
    }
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
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    (from.0 + len * angle.cos(), from.1 + len * angle.sin())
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

/// Resize a pending shape or magnifier by dragging `handle` to `at`.
pub fn resize_pending(pending: &mut Pending, handle: usize, at: (f64, f64), constrained: bool) {
    match pending {
        Pending::Shape { ink, .. } => resize_ink(ink, handle, at, constrained),
        Pending::Magnifier(m) => resize_magnifier(m, handle, at, constrained),
        Pending::Text { .. } => {}
    }
}

fn resize_ink(ink: &mut Ink, handle: usize, at: (f64, f64), constrained: bool) {
    match ink {
        Ink::Line { from, to, .. } => {
            if handle == 0 {
                *from = if constrained {
                    snap_angle_45(*to, at)
                } else {
                    at
                };
            } else {
                *to = if constrained {
                    snap_angle_45(*from, at)
                } else {
                    at
                };
            }
        }
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            resize_box(x, y, w, h, handle, at, constrained);
        }
        Ink::Stroke { .. } | Ink::Text { .. } | Ink::Counter { .. } => {}
    }
}

fn resize_magnifier(m: &mut PendingMagnifier, handle: usize, at: (f64, f64), constrained: bool) {
    if handle == 8 {
        m.source = at;
        m.source_custom = true;
        m.patch = None;
        return;
    }
    resize_box(
        &mut m.x,
        &mut m.y,
        &mut m.w,
        &mut m.h,
        handle,
        at,
        constrained,
    );
    if !m.source_custom {
        m.source = (m.x + m.w / 2.0, m.y + m.h / 2.0);
    }
    m.patch = None;
}

fn resize_box(
    x: &mut f64,
    y: &mut f64,
    w: &mut f64,
    h: &mut f64,
    handle: usize,
    at: (f64, f64),
    constrained: bool,
) {
    let (mut x0, mut y0) = (*x, *y);
    let (mut x1, mut y1) = (*x + *w, *y + *h);
    let target = if constrained && handle < 4 {
        let opp = match handle {
            0 => (x1, y1),
            1 => (x0, y1),
            2 => (x0, y0),
            _ => (x1, y0),
        };
        constrain_square(opp, at)
    } else {
        at
    };
    match handle {
        0 => {
            x0 = target.0;
            y0 = target.1;
        }
        1 => {
            x1 = target.0;
            y0 = target.1;
        }
        2 => {
            x1 = target.0;
            y1 = target.1;
        }
        3 => {
            x0 = target.0;
            y1 = target.1;
        }
        4 => y0 = target.1,
        5 => x1 = target.0,
        6 => y1 = target.1,
        7 => x0 = target.0,
        _ => {}
    }
    *x = x0.min(x1);
    *y = y0.min(y1);
    *w = (x1 - x0).abs();
    *h = (y1 - y0).abs();
}
