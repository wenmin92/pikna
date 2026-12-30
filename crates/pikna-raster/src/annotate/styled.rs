//! Extended Snipaste-aligned annotation primitives for `pikna-raster` (Issue #82):
//! - 5 line styles (solid, dashed, dotted, dash-dot, dash-dot-dot)
//! - 8 start/end line caps (none, T-bar, dot, diamond, 4 arrow styles)
//! - Rounded & filled rectangles and ellipses
//! - Square-tip translucent marker strokes
//! - Bold, italic, outline, and background-box text rendering
//! - Numbered counter badges (filled, double-ring, outline)
//! - Rect / ellipse ink erasers
//! - Masked mosaic & Gaussian blur patches (rect, ellipse, freehand brush)
//! - Zoomed magnifier lens patches (rect with corner radius or ellipse)
//! - Output border & drop-shadow framing

use crate::{Bitmap, Fx};

use super::{auto_outline, blend, dilated, line, mask, over, plot};

/// Five line stroke patterns matching Snipaste's line style dropdown.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    DashDot,
    DashDotDot,
}

impl LineStyle {
    pub const ALL: [LineStyle; 5] = [
        LineStyle::Solid,
        LineStyle::Dashed,
        LineStyle::Dotted,
        LineStyle::DashDot,
        LineStyle::DashDotDot,
    ];

    pub fn index(self) -> usize {
        match self {
            LineStyle::Solid => 0,
            LineStyle::Dashed => 1,
            LineStyle::Dotted => 2,
            LineStyle::DashDot => 3,
            LineStyle::DashDotDot => 4,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % Self::ALL.len()]
    }

    /// Alternating (draw, gap) pattern lengths in multiples of stroke width.
    fn pattern(self) -> &'static [f64] {
        match self {
            LineStyle::Solid => &[],
            LineStyle::Dashed => &[4.0, 2.5],
            LineStyle::Dotted => &[0.4, 2.2],
            LineStyle::DashDot => &[4.5, 2.2, 0.5, 2.2],
            LineStyle::DashDotDot => &[4.5, 2.0, 0.5, 1.8, 0.5, 2.0],
        }
    }
}

/// Ten line/arrow endpoint cap styles matching Snipaste 2.11's start/end cap dropdowns.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CapStyle {
    #[default]
    None,
    TBar,
    Dot,
    Diamond,
    /// Snipaste's classic tapered wedge arrow (sharp tail flaring into a swept filled head
    /// when drawn solid with a single endpoint cap; sharp filled head otherwise).
    TaperedArrow,
    /// Open V chevron arrowhead.
    OpenArrow,
    /// Swept-back concave stealth arrowhead on a uniform shaft.
    StealthArrow,
    /// Crisp hollow outlined triangle arrowhead with shaft stopped cleanly at its base.
    HollowArrow,
    /// Hollow circular ring endpoint (`──○`).
    HollowDot,
    /// Hollow outlined diamond endpoint (`──◇`).
    HollowDiamond,
}

impl CapStyle {
    pub const ALL: [CapStyle; 10] = [
        CapStyle::None,
        CapStyle::TBar,
        CapStyle::Dot,
        CapStyle::Diamond,
        CapStyle::TaperedArrow,
        CapStyle::OpenArrow,
        CapStyle::StealthArrow,
        CapStyle::HollowArrow,
        CapStyle::HollowDot,
        CapStyle::HollowDiamond,
    ];

    pub fn index(self) -> usize {
        match self {
            CapStyle::None => 0,
            CapStyle::TBar => 1,
            CapStyle::Dot => 2,
            CapStyle::Diamond => 3,
            CapStyle::TaperedArrow => 4,
            CapStyle::OpenArrow => 5,
            CapStyle::StealthArrow => 6,
            CapStyle::HollowArrow => 7,
            CapStyle::HollowDot => 8,
            CapStyle::HollowDiamond => 9,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % Self::ALL.len()]
    }
}

/// Three visual styles for numbered counter markers.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CounterStyle {
    #[default]
    Filled,
    DoubleRing,
    Outline,
}

impl CounterStyle {
    pub const ALL: [CounterStyle; 3] = [
        CounterStyle::Filled,
        CounterStyle::DoubleRing,
        CounterStyle::Outline,
    ];

    pub fn index(self) -> usize {
        match self {
            CounterStyle::Filled => 0,
            CounterStyle::DoubleRing => 1,
            CounterStyle::Outline => 2,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx % Self::ALL.len()]
    }
}

/// Patch effect for region/brush privacy redaction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PatchEffect {
    Mosaic(usize),
    Blur(u32),
}

/// Alpha mask shape for a mosaic/blur patch.
#[derive(Clone, Copy, Debug)]
pub enum PatchMask<'a> {
    Rect,
    Ellipse,
    RotatedRect {
        angle: f64,
    },
    RotatedEllipse {
        angle: f64,
    },
    Stroke {
        points: &'a [(f64, f64)],
        width: usize,
    },
}

/// Optional border and drop shadow baked onto the output image (`⋮` output options).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OutputFrame {
    /// `(thickness_px, 0xFFRRGGBB)`
    pub border: Option<(usize, u32)>,
    /// `(radius_px, 0xFFRRGGBB)`
    pub shadow: Option<(usize, u32)>,
}

impl OutputFrame {
    pub fn is_empty(self) -> bool {
        self.border.is_none_or(|(px, _)| px == 0) && self.shadow.is_none_or(|(px, _)| px == 0)
    }
}

/// Draw a polyline with any of the 5 [`LineStyle`] patterns, optional start/end
/// [`CapStyle`] markers (including Snipaste's classic tapered wedge arrow), and
/// optional translucent square/round tip handling.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_styled_path(
    bmp: &mut Bitmap,
    points: &[(f64, f64)],
    width: usize,
    color: u32,
    style: LineStyle,
    start_cap: CapStyle,
    end_cap: CapStyle,
    square_tip: bool,
) {
    if points.is_empty() {
        return;
    }
    // Snipaste signature tapered wedge arrow: solid line with TaperedArrow on exactly one end.
    if style == LineStyle::Solid && points.len() >= 2 {
        if start_cap == CapStyle::None && end_cap == CapStyle::TaperedArrow {
            draw_tapered_arrow(bmp, points, width, color);
            return;
        }
        if start_cap == CapStyle::TaperedArrow && end_cap == CapStyle::None {
            let rev: Vec<(f64, f64)> = points.iter().rev().copied().collect();
            draw_tapered_arrow(bmp, &rev, width, color);
            return;
        }
    }

    let trimmed = if points.len() >= 2 {
        let trim_s = cap_setback(start_cap, width);
        let trim_e = cap_setback(end_cap, width);
        trim_polyline(points, trim_s, trim_e)
    } else {
        points.to_vec()
    };

    let translucent = (color >> 24) < 0xFF;
    if !trimmed.is_empty() {
        if translucent && style == LineStyle::Solid {
            translucent_stroke(bmp, &trimmed, width, color, square_tip);
        } else if style == LineStyle::Solid {
            if trimmed.len() == 1 {
                if square_tip {
                    fill_square(bmp, trimmed[0], width, color);
                } else {
                    line(bmp, trimmed[0], trimmed[0], width, color);
                }
            } else {
                for pair in trimmed.windows(2) {
                    line(bmp, pair[0], pair[1], width, color);
                }
            }
        } else {
            draw_dashed_polyline(bmp, &trimmed, width, color, style);
        }
    }

    // Draw endpoint caps using the original untrimmed endpoints & directions.
    if points.len() >= 2 {
        if start_cap != CapStyle::None {
            if let Some(dir) = first_dir(points) {
                draw_cap(bmp, points[0], dir, width, color, start_cap);
            }
        }
        if end_cap != CapStyle::None {
            if let Some(dir) = last_dir(points) {
                let tip = *points.last().unwrap();
                // Invert direction so `inward` always points back along the shaft from `tip`.
                draw_cap(bmp, tip, (-dir.0, -dir.1), width, color, end_cap);
            }
        }
    }
}

/// How far to pull back the uniform shaft from `tip` so rounded stroke ends never
/// poke past sharp arrow tips or bleed through hollow arrowheads.
fn cap_setback(cap: CapStyle, width: usize) -> f64 {
    let w = width.max(1) as f64;
    let head = w * 2.8 + 6.0;
    match cap {
        CapStyle::None | CapStyle::TBar | CapStyle::Dot | CapStyle::Diamond => 0.0,
        CapStyle::HollowDot => w * 1.15 + 2.0,
        CapStyle::HollowDiamond => (w * 1.35 + 2.8) * 1.4,
        CapStyle::OpenArrow => w * 0.7,
        CapStyle::TaperedArrow | CapStyle::StealthArrow => head * 0.68,
        CapStyle::HollowArrow => head * 0.96,
    }
}

/// Smooth a raw freehand polyline using jitter filtering and 2 passes of
/// corner-preserving Chaikin subdivision (matching Snipaste's `SmoothMousePath`).
pub fn smooth_freehand(pts: &[(f32, f32)]) -> Vec<(f32, f32)> {
    const MAX_OUT: usize = 1024;
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let last = pts[pts.len() - 1];
    let mut filtered = Vec::with_capacity(pts.len());
    filtered.push(pts[0]);
    for i in 1..pts.len() - 1 {
        let prev = *filtered.last().unwrap();
        let cur = pts[i];
        let next = pts[i + 1];
        let (dx0, dy0) = (cur.0 - prev.0, cur.1 - prev.1);
        let d0 = dx0.hypot(dy0);
        let (dx1, dy1) = (next.0 - cur.0, next.1 - cur.1);
        let d1 = dx1.hypot(dy1);
        let sharp = d0 > 0.2 && d1 > 0.2 && (dx0 * dx1 + dy0 * dy1) / (d0 * d1) < -0.2;
        if d0 >= 1.4 || sharp {
            filtered.push(cur);
        }
    }
    filtered.push(last);
    if filtered.len() <= 2 {
        return filtered;
    }
    let mut cur = filtered;
    for _ in 0..2 {
        if cur.len() * 2 >= MAX_OUT {
            break;
        }
        let mut next = Vec::with_capacity(cur.len() * 2);
        next.push(cur[0]);
        for i in 0..cur.len() - 1 {
            let p0 = cur[i];
            let p1 = cur[i + 1];
            let keep_p0 = i > 0 && {
                let pm = cur[i - 1];
                let (ax, ay) = (p0.0 - pm.0, p0.1 - pm.1);
                let (bx, by) = (p1.0 - p0.0, p1.1 - p0.1);
                let la = ax.hypot(ay);
                let lb = bx.hypot(by);
                la > 0.1 && lb > 0.1 && (ax * bx + ay * by) / (la * lb) < -0.25
            };
            if keep_p0 {
                next.push(p0);
            }
            let q = (p0.0 * 0.75 + p1.0 * 0.25, p0.1 * 0.75 + p1.1 * 0.25);
            let r = (p0.0 * 0.25 + p1.0 * 0.75, p0.1 * 0.25 + p1.1 * 0.75);
            next.push(q);
            next.push(r);
            if next.len() >= MAX_OUT - 1 {
                break;
            }
        }
        next.push(cur[cur.len() - 1]);
        cur = next;
    }
    cur
}

/// Trim `trim_start` pixels off the front and `trim_end` pixels off the back of `points`.
fn trim_polyline(points: &[(f64, f64)], trim_start: f64, trim_end: f64) -> Vec<(f64, f64)> {
    if points.len() < 2 || (trim_start <= 0.0 && trim_end <= 0.0) {
        return points.to_vec();
    }
    let mut cum = Vec::with_capacity(points.len());
    cum.push(0.0);
    for pair in points.windows(2) {
        let len = (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
        cum.push(cum.last().copied().unwrap_or(0.0) + len);
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total <= 1e-4 {
        return points.to_vec();
    }
    let s0 = trim_start.clamp(0.0, total);
    let s1 = (total - trim_end).clamp(0.0, total);
    if s0 >= s1 - 1e-3 {
        return Vec::new();
    }
    let sample = |s: f64| -> (f64, f64) {
        for i in 0..points.len() - 1 {
            let a = cum[i];
            let b = cum[i + 1];
            if s <= b + 1e-6 || i + 2 == points.len() {
                let span = (b - a).max(1e-6);
                let t = ((s - a) / span).clamp(0.0, 1.0);
                return (
                    points[i].0 + (points[i + 1].0 - points[i].0) * t,
                    points[i].1 + (points[i + 1].1 - points[i].1) * t,
                );
            }
        }
        *points.last().unwrap()
    };
    let mut out = vec![sample(s0)];
    for i in 1..points.len() - 1 {
        if cum[i] > s0 + 1e-4 && cum[i] < s1 - 1e-4 {
            out.push(points[i]);
        }
    }
    out.push(sample(s1));
    out
}

/// Exact distance from point `p` to line segment `(a, b)`.
fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-12 {
        (p.0 - a.0).hypot(p.1 - a.1)
    } else {
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
        (p.0 - (a.0 + dx * t)).hypot(p.1 - (a.1 + dy * t))
    }
}

/// Exact signed distance to a simple closed polygon (negative inside, positive outside).
fn poly_sdf(p: (f64, f64), verts: &[(f64, f64)]) -> f64 {
    let n = verts.len();
    let mut min_d = f64::MAX;
    let mut inside = false;
    for i in 0..n {
        let a = verts[i];
        let b = verts[(i + 1) % n];
        min_d = min_d.min(seg_dist(p, a, b));
        if (a.1 > p.1) != (b.1 > p.1) {
            let x_int = a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1);
            if p.0 < x_int {
                inside = !inside;
            }
        }
    }
    if inside {
        -min_d
    } else {
        min_d
    }
}

/// Render an arbitrary simple closed polygon with smooth 256-level SDF anti-aliasing.
fn fill_polygon_aa(bmp: &mut Bitmap, verts: &[(f64, f64)], color: u32) {
    if verts.len() < 3 {
        return;
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in verts {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let x0 = ((min_x - 1.5).floor() as isize).max(0);
    let y0 = ((min_y - 1.5).floor() as isize).max(0);
    let x1 = ((max_x + 1.5).ceil() as isize).min(bmp.w as isize - 1);
    let y1 = ((max_y + 1.5).ceil() as isize).min(bmp.h as isize - 1);
    if x0 > x1 || y0 > y1 {
        return;
    }
    for y in y0..=y1 {
        let py = y as f64;
        for x in x0..=x1 {
            let sd = poly_sdf((x as f64, py), verts);
            let cov = ((0.5 - sd) * 255.0).round().clamp(0.0, 255.0) as u32;
            if cov > 0 {
                plot(bmp, x, y, color, cov);
            }
        }
    }
}

/// Snipaste's classic tapered wedge arrow: sharp point tail flaring linearly to a wide
/// neck, then sweeping out into a bold barbed arrowhead (calibrated to Snipaste 2.11).
fn draw_tapered_arrow(bmp: &mut Bitmap, points: &[(f64, f64)], width: usize, color: u32) {
    let w = width.max(1) as f64;
    // Fast single-polygon path for standard 2-point arrows (zero internal seams).
    if points.len() == 2 {
        let (tail, tip) = (points[0], points[1]);
        let (dx, dy) = (tip.0 - tail.0, tip.1 - tail.1);
        let len = dx.hypot(dy);
        if len < 1.5 {
            fill_disc(bmp, tail.0, tail.1, (w * 0.5).max(1.0), color);
            return;
        }
        let (ux, uy) = (dx / len, dy / len);
        let (px, py) = (-uy, ux);
        let head_len = (w * 3.8 + 8.0).min(len * 0.56);
        let wing_half = head_len * 0.47;
        let neck_half = (w * 0.78).min(wing_half * 0.42);
        let tail_half = (w * 0.11).max(0.55).min((neck_half * 0.32).max(0.25));
        let notch_dist = head_len * 0.85;
        let neck_s = (len - notch_dist).max(0.0);
        let wing_s = (len - head_len).max(0.0);
        let pt = |s: f64, t: f64| (tail.0 + ux * s + px * t, tail.1 + uy * s + py * t);
        let poly = [
            pt(0.0, -tail_half),
            pt(neck_s, -neck_half),
            pt(wing_s, -wing_half),
            tip,
            pt(wing_s, wing_half),
            pt(neck_s, neck_half),
            pt(0.0, tail_half),
        ];
        fill_polygon_aa(bmp, &poly, color);
        return;
    }

    // Multi-segment polyline: linearly taper shaft width along total arc-length into the head.
    let mut cum = Vec::with_capacity(points.len());
    cum.push(0.0);
    for pair in points.windows(2) {
        cum.push(
            cum.last().copied().unwrap_or(0.0)
                + (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1),
        );
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1.5 {
        return;
    }
    let Some(dir) = last_dir(points) else { return };
    let tip = *points.last().unwrap();
    let (ux, uy) = dir;
    let (px, py) = (-uy, ux);
    let head_len = (w * 3.8 + 8.0).min(total * 0.45);
    let wing_half = head_len * 0.47;
    let neck_half = (w * 0.78).min(wing_half * 0.42);
    let tail_half = (w * 0.11).max(0.55).min((neck_half * 0.32).max(0.25));
    let notch_dist = head_len * 0.85;
    let shaft = trim_polyline(points, 0.0, notch_dist);
    let wing_base = (tip.0 - ux * head_len, tip.1 - uy * head_len);
    let neck_pt = (tip.0 - ux * notch_dist, tip.1 - uy * notch_dist);
    let head_poly = [
        neck_pt,
        (wing_base.0 - px * wing_half, wing_base.1 - py * wing_half),
        tip,
        (wing_base.0 + px * wing_half, wing_base.1 + py * wing_half),
    ];

    // Unified single-pass coverage buffer so bends and head join seamlessly.
    let pad = wing_half + 2.0;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &p in points.iter().chain(&head_poly) {
        min_x = min_x.min(p.0 - pad);
        min_y = min_y.min(p.1 - pad);
        max_x = max_x.max(p.0 + pad);
        max_y = max_y.max(p.1 + pad);
    }
    let ox = (min_x.floor() as i32).max(0);
    let oy = (min_y.floor() as i32).max(0);
    let ex = (max_x.ceil() as i32).min(bmp.w as i32);
    let ey = (max_y.ceil() as i32).min(bmp.h as i32);
    if ex <= ox || ey <= oy {
        return;
    }
    let (bw, bh) = ((ex - ox) as usize, (ey - oy) as usize);
    if bw.saturating_mul(bh) > 256_000_000 {
        return;
    }
    let mut cov = vec![0u8; bw * bh];
    let shaft_len = (total - notch_dist).max(1e-4);
    let mut acc = 0.0;
    for pair in shaft.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let slen = dx.hypot(dy);
        let len2 = dx * dx + dy * dy;
        let ra = tail_half + (neck_half - tail_half) * (acc / shaft_len).clamp(0.0, 1.0);
        let rb = tail_half + (neck_half - tail_half) * ((acc + slen) / shaft_len).clamp(0.0, 1.0);
        acc += slen;
        let sp = ra.max(rb) + 1.5;
        let xa = ((a.0.min(b.0) - sp).floor() as i32 - ox).max(0) as usize;
        let xb = ((a.0.max(b.0) + sp).ceil() as i32 - ox)
            .min(bw as i32 - 1)
            .max(0) as usize;
        let ya = ((a.1.min(b.1) - sp).floor() as i32 - oy).max(0) as usize;
        let yb = ((a.1.max(b.1) + sp).ceil() as i32 - oy)
            .min(bh as i32 - 1)
            .max(0) as usize;
        for y in ya..=yb {
            let gy = (oy + y as i32) as f64;
            for x in xa..=xb {
                let gx = (ox + x as i32) as f64;
                let t = if len2 <= 1e-12 {
                    0.0
                } else {
                    (((gx - a.0) * dx + (gy - a.1) * dy) / len2).clamp(0.0, 1.0)
                };
                let d = (gx - (a.0 + dx * t)).hypot(gy - (a.1 + dy * t));
                let r = ra + (rb - ra) * t;
                let c = ((r + 0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u8;
                let idx = y * bw + x;
                if c > cov[idx] {
                    cov[idx] = c;
                }
            }
        }
    }
    // Composite arrowhead into the same coverage buffer.
    let (mut hx0, mut hy0, mut hx1, mut hy1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in &head_poly {
        hx0 = hx0.min(x - 1.5);
        hy0 = hy0.min(y - 1.5);
        hx1 = hx1.max(x + 1.5);
        hy1 = hy1.max(y + 1.5);
    }
    let xa = (hx0.floor() as i32 - ox).max(0) as usize;
    let xb = (hx1.ceil() as i32 - ox).min(bw as i32 - 1).max(0) as usize;
    let ya = (hy0.floor() as i32 - oy).max(0) as usize;
    let yb = (hy1.ceil() as i32 - oy).min(bh as i32 - 1).max(0) as usize;
    for y in ya..=yb {
        let gy = (oy + y as i32) as f64;
        for x in xa..=xb {
            let sd = poly_sdf(((ox + x as i32) as f64, gy), &head_poly);
            let c = ((0.5 - sd) * 255.0).round().clamp(0.0, 255.0) as u8;
            let idx = y * bw + x;
            if c > cov[idx] {
                cov[idx] = c;
            }
        }
    }
    mask(bmp, ox, oy, bw, bh, &cov, color);
}

fn first_dir(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let a = points[0];
    for &b in &points[1..] {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len >= 1e-3 {
            return Some((dx / len, dy / len));
        }
    }
    None
}

fn last_dir(points: &[(f64, f64)]) -> Option<(f64, f64)> {
    let b = *points.last()?;
    for &a in points[..points.len() - 1].iter().rev() {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len >= 1e-3 {
            return Some((dx / len, dy / len));
        }
    }
    None
}

/// Step along `points` in arc-length space and emit styled dash/dot spans.
fn draw_dashed_polyline(
    bmp: &mut Bitmap,
    points: &[(f64, f64)],
    width: usize,
    color: u32,
    style: LineStyle,
) {
    let unit = (width.max(1) as f64).max(2.0);
    let pat = style.pattern();
    if pat.is_empty() || points.len() < 2 {
        for pair in points.windows(2) {
            line(bmp, pair[0], pair[1], width, color);
        }
        return;
    }
    let mut pat_idx = 0usize;
    let mut drawing = true;
    let mut rem = pat[0] * unit;

    for pair in points.windows(2) {
        let (mut a, b) = (pair[0], pair[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let mut seg_len = dx.hypot(dy);
        if seg_len < 1e-4 {
            continue;
        }
        let (ux, uy) = (dx / seg_len, dy / seg_len);
        while seg_len > 1e-4 {
            let take = seg_len.min(rem);
            let next = (a.0 + ux * take, a.1 + uy * take);
            if drawing {
                line(bmp, a, next, width, color);
            }
            a = next;
            seg_len -= take;
            rem -= take;
            if rem <= 1e-4 {
                pat_idx = (pat_idx + 1) % pat.len();
                drawing = !drawing;
                rem = pat[pat_idx] * unit;
            }
        }
    }
}

/// Draw one cap at `tip`, where `(ux, uy)` is the unit vector pointing INWARD
/// along the line shaft away from `tip`.
fn draw_cap(
    bmp: &mut Bitmap,
    tip: (f64, f64),
    inward: (f64, f64),
    width: usize,
    color: u32,
    cap: CapStyle,
) {
    let (ux, uy) = inward;
    let (px, py) = (-uy, ux); // perpendicular unit vector
    let w = width.max(1) as f64;
    let head = w * 2.8 + 6.0;
    let half = head * 0.50;
    match cap {
        CapStyle::None => {}
        CapStyle::TBar => {
            let span = (w * 1.8 + 4.0) * 0.5;
            line(
                bmp,
                (tip.0 - px * span, tip.1 - py * span),
                (tip.0 + px * span, tip.1 + py * span),
                width.max(1),
                color,
            );
        }
        CapStyle::Dot => {
            let r = w * 1.15 + 2.0;
            fill_disc(bmp, tip.0, tip.1, r, color);
        }
        CapStyle::Diamond => {
            let r = w * 1.35 + 2.8;
            let c = (tip.0 + ux * r * 0.4, tip.1 + uy * r * 0.4);
            let poly = [
                (c.0 - ux * r, c.1 - uy * r),
                (c.0 + px * r * 0.72, c.1 + py * r * 0.72),
                (c.0 + ux * r, c.1 + uy * r),
                (c.0 - px * r * 0.72, c.1 - py * r * 0.72),
            ];
            fill_polygon_aa(bmp, &poly, color);
        }
        CapStyle::TaperedArrow => {
            // Fallback for dashed or double-ended lines: crisp filled arrowhead.
            let wing1 = (tip.0 + ux * head + px * half, tip.1 + uy * head + py * half);
            let wing2 = (tip.0 + ux * head - px * half, tip.1 + uy * head - py * half);
            let notch = (tip.0 + ux * head * 0.84, tip.1 + uy * head * 0.84);
            fill_polygon_aa(bmp, &[tip, wing1, notch, wing2], color);
        }
        CapStyle::OpenArrow => {
            let wing1 = (tip.0 + ux * head + px * half, tip.1 + uy * head + py * half);
            let wing2 = (tip.0 + ux * head - px * half, tip.1 + uy * head - py * half);
            line(bmp, tip, wing1, width.max(1), color);
            line(bmp, tip, wing2, width.max(1), color);
        }
        CapStyle::StealthArrow => {
            let wing1 = (
                tip.0 + ux * head * 1.15 + px * half * 0.92,
                tip.1 + uy * head * 1.15 + py * half * 0.92,
            );
            let wing2 = (
                tip.0 + ux * head * 1.15 - px * half * 0.92,
                tip.1 + uy * head * 1.15 - py * half * 0.92,
            );
            let notch = (tip.0 + ux * head * 0.70, tip.1 + uy * head * 0.70);
            fill_polygon_aa(bmp, &[tip, wing1, notch, wing2], color);
        }
        CapStyle::HollowArrow => {
            let wing1 = (tip.0 + ux * head + px * half, tip.1 + uy * head + py * half);
            let wing2 = (tip.0 + ux * head - px * half, tip.1 + uy * head - py * half);
            let stroke = (width * 2 / 3).max(1);
            line(bmp, tip, wing1, stroke, color);
            line(bmp, tip, wing2, stroke, color);
            line(bmp, wing1, wing2, stroke, color);
        }
        CapStyle::HollowDot => {
            let r = w * 1.15 + 2.0;
            let stroke = (width * 2 / 3).max(1);
            draw_styled_ellipse(
                bmp,
                tip.0 - r,
                tip.1 - r,
                r * 2.0,
                r * 2.0,
                stroke,
                color,
                false,
                LineStyle::Solid,
                0.0,
            );
        }
        CapStyle::HollowDiamond => {
            let r = w * 1.35 + 2.8;
            let c = (tip.0 + ux * r * 0.4, tip.1 + uy * r * 0.4);
            let stroke = (width * 2 / 3).max(1);
            let p0 = (c.0 - ux * r, c.1 - uy * r);
            let p1 = (c.0 + px * r * 0.72, c.1 + py * r * 0.72);
            let p2 = (c.0 + ux * r, c.1 + uy * r);
            let p3 = (c.0 - px * r * 0.72, c.1 - py * r * 0.72);
            line(bmp, p0, p1, stroke, color);
            line(bmp, p1, p2, stroke, color);
            line(bmp, p2, p3, stroke, color);
            line(bmp, p3, p0, stroke, color);
        }
    }
}

/// Translucent uniform-coverage pen/marker stroke supporting round or square tip.
fn translucent_stroke(
    bmp: &mut Bitmap,
    points: &[(f64, f64)],
    width: usize,
    color: u32,
    square_tip: bool,
) {
    let radius = width.max(1) as f64 / 2.0;
    let pad = radius + 1.5;
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in points {
        x0 = x0.min(p.0 - pad);
        y0 = y0.min(p.1 - pad);
        x1 = x1.max(p.0 + pad);
        y1 = y1.max(p.1 + pad);
    }
    let (ox, oy) = (x0.floor() as i32, y0.floor() as i32);
    let (w, h) = (
        (x1.ceil() as i32 - ox).max(1) as usize,
        (y1.ceil() as i32 - oy).max(1) as usize,
    );
    if w.saturating_mul(h) > 256_000_000 {
        return;
    }
    let mut cov = vec![0u8; w * h];
    let mut stamp = |a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let (min_x, max_x) = (a.0.min(b.0) - pad, a.0.max(b.0) + pad);
        let (min_y, max_y) = (a.1.min(b.1) - pad, a.1.max(b.1) + pad);
        let (xa, xb) = (
            (min_x.floor() as i32 - ox).max(0),
            (max_x.ceil() as i32 - ox).min(w as i32 - 1),
        );
        let (ya, yb) = (
            (min_y.floor() as i32 - oy).max(0),
            (max_y.ceil() as i32 - oy).min(h as i32 - 1),
        );
        for y in ya..=yb {
            for x in xa..=xb {
                let (px, py) = ((x + ox) as f64, (y + oy) as f64);
                let dist = if len2 == 0.0 {
                    if square_tip {
                        (px - a.0).abs().max((py - a.1).abs())
                    } else {
                        (px - a.0).hypot(py - a.1)
                    }
                } else {
                    let t = (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0);
                    let cx = a.0 + dx * t;
                    let cy = a.1 + dy * t;
                    if square_tip {
                        (px - cx).abs().max((py - cy).abs())
                    } else {
                        (px - cx).hypot(py - cy)
                    }
                };
                let c = ((radius + 0.5 - dist) * 255.0).round().clamp(0.0, 255.0) as u8;
                let idx = y as usize * w + x as usize;
                if c > cov[idx] {
                    cov[idx] = c;
                }
            }
        }
    };
    if points.len() == 1 {
        stamp(points[0], points[0]);
    } else {
        for pair in points.windows(2) {
            stamp(pair[0], pair[1]);
        }
    }
    mask(bmp, ox, oy, w, h, &cov, color);
}

fn fill_square(bmp: &mut Bitmap, center: (f64, f64), width: usize, color: u32) {
    let half = width.max(1) as f64 / 2.0;
    let x0 = (center.0 - half).floor() as isize;
    let x1 = (center.0 + half).ceil() as isize;
    let y0 = (center.1 - half).floor() as isize;
    let y1 = (center.1 + half).ceil() as isize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = (x as f64 - center.0).abs().max((y as f64 - center.1).abs());
            let cov = ((half + 0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
            plot(bmp, x, y, color, cov);
        }
    }
}

fn fill_disc(bmp: &mut Bitmap, cx: f64, cy: f64, radius: f64, color: u32) {
    let pad = radius + 1.0;
    let x0 = (cx - pad).floor() as isize;
    let x1 = (cx + pad).ceil() as isize;
    let y0 = (cy - pad).floor() as isize;
    let y1 = (cy + pad).ceil() as isize;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dist = (x as f64 - cx).hypot(y as f64 - cy);
            let cov = ((radius + 0.5 - dist) * 255.0).round().clamp(0.0, 255.0) as u32;
            plot(bmp, x, y, color, cov);
        }
    }
}

/// Signed distance to a rounded rectangle centered at `(cx, cy)` with half-extents `(hx, hy)` and corner radius `r`.
fn rounded_rect_sdf(px: f64, py: f64, cx: f64, cy: f64, hx: f64, hy: f64, r: f64) -> f64 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let out = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    out + inside - r
}

/// Build an ordered closed perimeter polyline for a rounded rectangle.
fn rounded_rect_outline_points(x: f64, y: f64, w: f64, h: f64, radius: f64) -> Vec<(f64, f64)> {
    let x0 = x;
    let y0 = y;
    let x1 = x + (w - 1.0).max(0.0);
    let y1 = y + (h - 1.0).max(0.0);
    let r = radius.clamp(0.0, ((x1 - x0) / 2.0).min((y1 - y0) / 2.0));
    if r < 0.5 {
        return vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)];
    }
    let arc_steps = ((r * 0.7).ceil() as usize).clamp(4, 24);
    let mut pts = Vec::with_capacity(4 * (arc_steps + 1) + 1);
    let corners = [
        (x1 - r, y0 + r, -std::f64::consts::FRAC_PI_2, 0.0),
        (x1 - r, y1 - r, 0.0, std::f64::consts::FRAC_PI_2),
        (
            x0 + r,
            y1 - r,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        ),
        (
            x0 + r,
            y0 + r,
            std::f64::consts::PI,
            std::f64::consts::PI * 1.5,
        ),
    ];
    for (cx, cy, a0, a1) in corners {
        for i in 0..=arc_steps {
            let t = i as f64 / arc_steps as f64;
            let a = a0 + (a1 - a0) * t;
            pts.push((cx + a.cos() * r, cy + a.sin() * r));
        }
    }
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    pts
}

/// Rotate a point `(px, py)` around `(cx, cy)` by `angle` radians (screen Y-down, clockwise positive).
fn rotate_pt(px: f64, py: f64, cx: f64, cy: f64, angle: f64) -> (f64, f64) {
    let (s, c) = angle.sin_cos();
    let dx = px - cx;
    let dy = py - cy;
    (cx + dx * c - dy * s, cy + dx * s + dy * c)
}

/// Transform `(px, py)` into the unrotated local coordinate space centered at `(cx, cy)`.
fn unrotate_local(px: f64, py: f64, cx: f64, cy: f64, angle: f64) -> (f64, f64) {
    let (s, c) = angle.sin_cos();
    let dx = px - cx;
    let dy = py - cy;
    (dx * c + dy * s, -dx * s + dy * c)
}

/// Conservative integer bounding box `(x0, y0, x1, y1)` enclosing a rotated box `(x, y, w, h)`.
fn rotated_bounds(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle: f64,
    pad: f64,
) -> (isize, isize, isize, isize) {
    if angle.abs() < 1e-4 {
        return (
            (x - pad).floor() as isize,
            (y - pad).floor() as isize,
            (x + w + pad).ceil() as isize,
            (y + h + pad).ceil() as isize,
        );
    }
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let hx = w / 2.0;
    let hy = h / 2.0;
    let (s, c) = angle.sin_cos();
    let ex = hx * c.abs() + hy * s.abs() + pad;
    let ey = hx * s.abs() + hy * c.abs() + pad;
    (
        (cx - ex).floor() as isize,
        (cy - ey).floor() as isize,
        (cx + ex).ceil() as isize,
        (cy + ey).ceil() as isize,
    )
}

/// Draw a stroked or filled rectangle (with optional corner radius, 5 line styles, and rotation).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_styled_rect(
    bmp: &mut Bitmap,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    width: usize,
    color: u32,
    radius: f64,
    filled: bool,
    style: LineStyle,
    angle: f64,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let cx = x + (w - 1.0) / 2.0;
    let cy = y + (h - 1.0) / 2.0;
    if filled {
        let hx = w / 2.0;
        let hy = h / 2.0;
        let r = radius.clamp(0.0, hx.min(hy));
        let (x0, y0, x1, y1) = rotated_bounds(x, y, w, h, angle, 1.5);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = if angle.abs() < 1e-4 {
                    rounded_rect_sdf(px as f64, py as f64, cx, cy, hx, hy, r)
                } else {
                    let (lx, ly) = unrotate_local(px as f64, py as f64, cx, cy, angle);
                    rounded_rect_sdf(lx, ly, 0.0, 0.0, hx, hy, r)
                };
                let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
                plot(bmp, px, py, color, cov);
            }
        }
        return;
    }
    let mut pts = rounded_rect_outline_points(x, y, w, h, radius);
    if angle.abs() >= 1e-4 {
        for p in &mut pts {
            *p = rotate_pt(p.0, p.1, cx, cy, angle);
        }
    }
    if style == LineStyle::Solid {
        for pair in pts.windows(2) {
            line(bmp, pair[0], pair[1], width, color);
        }
    } else {
        draw_dashed_polyline(bmp, &pts, width, color, style);
    }
}

/// Draw a stroked or filled ellipse (with all 5 line styles and optional rotation).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_styled_ellipse(
    bmp: &mut Bitmap,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    width: usize,
    color: u32,
    filled: bool,
    style: LineStyle,
    angle: f64,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let rx = (w / 2.0).max(0.5);
    let ry = (h / 2.0).max(0.5);
    if filled {
        let (x0, y0, x1, y1) = rotated_bounds(x, y, w, h, angle, 1.5);
        let scale = rx.min(ry);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let (lx, ly) = if angle.abs() < 1e-4 {
                    (px as f64 - cx, py as f64 - cy)
                } else {
                    unrotate_local(px as f64, py as f64, cx, cy, angle)
                };
                let d = ((lx / rx).hypot(ly / ry) - 1.0) * scale;
                let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
                plot(bmp, px, py, color, cov);
            }
        }
        return;
    }
    let n = ((w + h).ceil() as usize).clamp(48, 512);
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let a = i as f64 / n as f64 * std::f64::consts::TAU;
        let p = (cx + a.cos() * rx, cy + a.sin() * ry);
        pts.push(if angle.abs() < 1e-4 {
            p
        } else {
            rotate_pt(p.0, p.1, cx, cy, angle)
        });
    }
    if style == LineStyle::Solid {
        for pair in pts.windows(2) {
            line(bmp, pair[0], pair[1], width, color);
        }
    } else {
        draw_dashed_polyline(bmp, &pts, width, color, style);
    }
}

/// Apply synthetic bold (horizontal 1px dilation) and/or synthetic italic shear
/// to a coverage mask, returning `(new_cov, new_w, new_h, dx_offset)`.
fn transform_text_mask(
    coverage: &[u8],
    w: usize,
    h: usize,
    bold: bool,
    italic: bool,
) -> (Vec<u8>, usize, usize, i32) {
    if w == 0 || h == 0 || coverage.len() < w.saturating_mul(h) {
        return (Vec::new(), 0, 0, 0);
    }
    let mut cur = coverage[..w * h].to_vec();
    let mut cw = w;
    if bold {
        let nw = cw + 1;
        let mut out = vec![0u8; nw * h];
        for y in 0..h {
            for x in 0..cw {
                let v = cur[y * cw + x];
                if v > 0 {
                    let i0 = y * nw + x;
                    out[i0] = out[i0].max(v);
                    out[i0 + 1] = out[i0 + 1].max((u16::from(v) * 220 / 255) as u8);
                }
            }
        }
        cur = out;
        cw = nw;
    }
    if italic {
        let slant = 0.22_f64;
        let extra = ((h as f64) * slant).ceil() as usize + 1;
        let nw = cw + extra;
        let mut out = vec![0u8; nw * h];
        for y in 0..h {
            // Top of glyphs leans right by `shift`.
            let shift = (h.saturating_sub(1 + y) as f64) * slant;
            let base = shift.floor() as usize;
            let frac = shift - shift.floor();
            let w0 = 1.0 - frac;
            let w1 = frac;
            for x in 0..cw {
                let v = cur[y * cw + x] as f64;
                if v > 0.0 {
                    let dx0 = x + base;
                    if dx0 < nw {
                        let c0 = (v * w0).round().clamp(0.0, 255.0) as u8;
                        let i0 = y * nw + dx0;
                        out[i0] = out[i0].saturating_add(c0);
                    }
                    if dx0 + 1 < nw {
                        let c1 = (v * w1).round().clamp(0.0, 255.0) as u8;
                        let i1 = y * nw + dx0 + 1;
                        out[i1] = out[i1].saturating_add(c1);
                    }
                }
            }
        }
        cur = out;
        cw = nw;
    }
    (cur, cw, h, 0)
}

/// Render styled text with optional bold, italic, outline, rounded background box, and rotation.
/// Both `outline` and `bg_box` may be enabled simultaneously (matching Snipaste 2.11).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_box(
    bmp: &mut Bitmap,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    coverage: &[u8],
    color: u32,
    outline: Option<(u32, usize)>,
    bg_box: Option<(u32, usize)>,
    bold: bool,
    italic: bool,
    angle: f64,
) {
    let (cov, cw, ch, dx) = transform_text_mask(coverage, w, h, bold, italic);
    if cw == 0 || ch == 0 {
        return;
    }
    let tx = x + dx;
    let draw_upright = |dst: &mut Bitmap, ox: i32, oy: i32| {
        if let Some((box_color, pad)) = bg_box {
            let p = pad as f64;
            let rad = (p * 0.65).clamp(3.0, 10.0);
            draw_styled_rect(
                dst,
                ox as f64 - p,
                oy as f64 - p * 0.6,
                cw as f64 + p * 2.0,
                ch as f64 + p * 1.2,
                1,
                box_color,
                rad,
                true,
                LineStyle::Solid,
                0.0,
            );
        }
        // When a filled background box shares the exact ink RGB and no custom outline is set,
        // flip glyphs to high-contrast white/black automatically (Snipaste `[A]` box toggle).
        let text_color = if let Some((box_color, _)) = bg_box {
            if (box_color & 0x00FF_FFFF) == (color & 0x00FF_FFFF) {
                (color & 0xFF00_0000) | (auto_outline(box_color) & 0x00FF_FFFF)
            } else {
                color
            }
        } else {
            color
        };
        if let Some((edge_color, radius)) = outline {
            let spread = dilated(&cov, cw, ch, radius);
            mask(dst, ox, oy, cw, ch, &spread, edge_color);
        } else if bg_box.is_none() && (text_color >> 24) >= 200 {
            // Snipaste 2.11 subtle drop shadow for opaque un-outlined text over mixed backgrounds.
            let sh_a = (((text_color >> 24) * 0x66) / 255).min(0x88);
            mask(dst, ox + 1, oy + 1, cw, ch, &cov, sh_a << 24);
        }
        mask(dst, ox, oy, cw, ch, &cov, text_color);
    };

    if angle.abs() < 1e-4 {
        draw_upright(bmp, tx, y);
        return;
    }

    // Render upright into a tight temporary buffer and rotate via inverse bilinear sampling.
    let pad_bg = bg_box.map_or(0, |(_, p)| p + 2);
    let pad_out = outline.map_or(0, |(_, r)| r + 2);
    let pad = pad_bg.max(pad_out) + 2;
    let tw = cw + pad * 2;
    let th = ch + pad * 2;
    if tw.saturating_mul(th) > 64_000_000 {
        return;
    }
    let mut tmp = Bitmap::transparent(tw, th);
    draw_upright(&mut tmp, pad as i32, pad as i32);

    let cx = tx as f64 + cw as f64 / 2.0;
    let cy = y as f64 + ch as f64 / 2.0;
    let tcx = tw as f64 / 2.0;
    let tcy = th as f64 / 2.0;
    let (x0, y0, x1, y1) = rotated_bounds(cx - tcx, cy - tcy, tw as f64, th as f64, angle, 1.5);
    let dx0 = x0.max(0) as usize;
    let dy0 = y0.max(0) as usize;
    let dx1 = (x1 + 1).min(bmp.w as isize).max(0) as usize;
    let dy1 = (y1 + 1).min(bmp.h as isize).max(0) as usize;
    for py in dy0..dy1 {
        for px in dx0..dx1 {
            let (lx, ly) = unrotate_local(px as f64, py as f64, cx, cy, angle);
            let sx = lx + tcx;
            let sy = ly + tcy;
            if sx < -0.5 || sy < -0.5 || sx > tw as f64 - 0.5 || sy > th as f64 - 0.5 {
                continue;
            }
            let sp = sample_bilinear_zero(&tmp, sx, sy);
            if sp >> 24 == 0 {
                continue;
            }
            let idx = py * bmp.w + px;
            bmp.px[idx] = over(bmp.px[idx], sp);
        }
    }
    bmp.opaque = false;
}

/// Draw a numbered counter badge (`①`, `②`, `③`) in one of the 3 Snipaste styles,
/// with an optional triangular callout pointer tail directed at `tail`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_counter(
    bmp: &mut Bitmap,
    cx: f64,
    cy: f64,
    radius: f64,
    color: u32,
    style: CounterStyle,
    label_cov: &[u8],
    label_w: usize,
    label_h: usize,
    tail: Option<(f64, f64)>,
) {
    let r = radius.max(6.0);
    let contrast = (color & 0xFF00_0000) | (auto_outline(color) & 0x00FF_FFFF);
    let stroke_w = ((r * 0.16).round() as usize).max(2);

    // Render callout pointer tail before the badge so it merges seamlessly at the rim.
    if let Some((tx, ty)) = tail {
        let dx = tx - cx;
        let dy = ty - cy;
        let dist = dx.hypot(dy);
        if dist > r + 3.0 {
            let (ux, uy) = (dx / dist, dy / dist);
            let (px, py) = (-uy, ux);
            let base_half = r * 0.42;
            let p0 = (cx + px * base_half, cy + py * base_half);
            let p1 = (cx - px * base_half, cy - py * base_half);
            let poly = [p0, (tx, ty), p1];
            fill_polygon_aa(bmp, &poly, color);
        }
    }

    match style {
        CounterStyle::Filled => {
            fill_disc(bmp, cx, cy, r, color);
        }
        CounterStyle::DoubleRing => {
            fill_disc(bmp, cx, cy, r, contrast);
            fill_disc(bmp, cx, cy, (r - stroke_w as f64).max(2.0), color);
            draw_styled_ellipse(
                bmp,
                cx - r,
                cy - r,
                r * 2.0,
                r * 2.0,
                stroke_w.min(2),
                color,
                false,
                LineStyle::Solid,
                0.0,
            );
        }
        CounterStyle::Outline => {
            // Subtle backing keeps outline counters readable over dark photos.
            let back = (contrast & 0x00FF_FFFF) | 0xD800_0000;
            fill_disc(bmp, cx, cy, r, back);
            draw_styled_ellipse(
                bmp,
                cx - r,
                cy - r,
                r * 2.0,
                r * 2.0,
                stroke_w,
                color,
                false,
                LineStyle::Solid,
                0.0,
            );
        }
    }
    if label_w > 0 && label_h > 0 && label_cov.len() >= label_w * label_h {
        let fg = match style {
            CounterStyle::Filled | CounterStyle::DoubleRing => contrast,
            CounterStyle::Outline => color,
        };
        let lx = (cx - label_w as f64 / 2.0).round() as i32;
        let ly = (cy - label_h as f64 / 2.0).round() as i32;
        mask(bmp, lx, ly, label_w, label_h, label_cov, fg);
    }
}

/// Erase a rectangular area out of an ink layer (axis-aligned fast path).
pub fn erase_rect(bmp: &mut Bitmap, x: f64, y: f64, w: f64, h: f64) {
    erase_rect_rotated(bmp, x, y, w, h, 0.0);
}

/// Erase a possibly rotated rectangular area out of an ink layer.
pub fn erase_rect_rotated(bmp: &mut Bitmap, x: f64, y: f64, w: f64, h: f64, angle: f64) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    if angle.abs() < 1e-4 {
        let x0 = (x.floor() as isize).max(0) as usize;
        let y0 = (y.floor() as isize).max(0) as usize;
        let x1 = ((x + w).ceil() as isize).min(bmp.w as isize).max(0) as usize;
        let y1 = ((y + h).ceil() as isize).min(bmp.h as isize).max(0) as usize;
        for py in y0..y1 {
            let row = py * bmp.w;
            for px in x0..x1 {
                bmp.px[row + px] = 0;
            }
        }
        bmp.opaque = false;
        return;
    }
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let hx = w / 2.0;
    let hy = h / 2.0;
    let (x0, y0, x1, y1) = rotated_bounds(x, y, w, h, angle, 1.5);
    let dx0 = x0.max(0) as usize;
    let dy0 = y0.max(0) as usize;
    let dx1 = (x1 + 1).min(bmp.w as isize).max(0) as usize;
    let dy1 = (y1 + 1).min(bmp.h as isize).max(0) as usize;
    for py in dy0..dy1 {
        for px in dx0..dx1 {
            let (lx, ly) = unrotate_local(px as f64, py as f64, cx, cy, angle);
            let d = rounded_rect_sdf(lx, ly, 0.0, 0.0, hx, hy, 0.0);
            let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
            if cov == 0 {
                continue;
            }
            let i = py * bmp.w + px;
            let keep = 255 - cov;
            let p = bmp.px[i];
            let chan = |shift: u32| (((p >> shift) & 255) * keep + 127) / 255;
            bmp.px[i] = (chan(24) << 24) | (chan(16) << 16) | (chan(8) << 8) | chan(0);
        }
    }
    bmp.opaque = false;
}

/// Erase an anti-aliased elliptical area out of an ink layer.
pub fn erase_ellipse(bmp: &mut Bitmap, x: f64, y: f64, w: f64, h: f64) {
    erase_ellipse_rotated(bmp, x, y, w, h, 0.0);
}

/// Erase a possibly rotated anti-aliased elliptical area out of an ink layer.
pub fn erase_ellipse_rotated(bmp: &mut Bitmap, x: f64, y: f64, w: f64, h: f64, angle: f64) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let rx = (w / 2.0).max(0.5);
    let ry = (h / 2.0).max(0.5);
    let scale = rx.min(ry);
    let (x0, y0, x1, y1) = rotated_bounds(x, y, w, h, angle, 1.5);
    let dx0 = x0.max(0) as usize;
    let dy0 = y0.max(0) as usize;
    let dx1 = (x1 + 1).min(bmp.w as isize).max(0) as usize;
    let dy1 = (y1 + 1).min(bmp.h as isize).max(0) as usize;
    for py in dy0..dy1 {
        for px in dx0..dx1 {
            let (lx, ly) = if angle.abs() < 1e-4 {
                (px as f64 - cx, py as f64 - cy)
            } else {
                unrotate_local(px as f64, py as f64, cx, cy, angle)
            };
            let d = ((lx / rx).hypot(ly / ry) - 1.0) * scale;
            let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
            if cov == 0 {
                continue;
            }
            let i = py * bmp.w + px;
            let keep = 255 - cov;
            let p = bmp.px[i];
            let chan = |shift: u32| (((p >> shift) & 255) * keep + 127) / 255;
            bmp.px[i] = (chan(24) << 24) | (chan(16) << 16) | (chan(8) << 8) | chan(0);
        }
    }
    bmp.opaque = false;
}

/// Compute a mosaic or Gaussian blur patch over `region` clipped to `patch_mask`
/// (rect, ellipse, or freehand stroke). Returns `(x, y, patch_bitmap)`.
pub fn masked_patch(
    base: &Bitmap,
    region: (usize, usize, usize, usize),
    effect: PatchEffect,
    patch_mask: PatchMask<'_>,
) -> Option<(usize, usize, Bitmap)> {
    let (x, y, w, h) = region;
    if w == 0 || h == 0 || x >= base.w || y >= base.h {
        return None;
    }
    let w = w.min(base.w - x);
    let h = h.min(base.h - y);
    let part = base.cropped(x, y, w, h)?;
    let fx = match effect {
        PatchEffect::Mosaic(block) => Fx::Pixelate {
            block: block.max(1) as u32,
        },
        PatchEffect::Blur(radius) => Fx::Blur {
            radius: radius.max(5),
        },
    };
    let mut patch = part.filtered(fx, 1.0);
    match patch_mask {
        PatchMask::Rect => {}
        PatchMask::Ellipse => {
            let cx = (w as f64 - 1.0) / 2.0;
            let cy = (h as f64 - 1.0) / 2.0;
            let rx = (w as f64 / 2.0).max(0.5);
            let ry = (h as f64 / 2.0).max(0.5);
            let scale = rx.min(ry);
            for py in 0..h {
                for px in 0..w {
                    let nx = (px as f64 - cx) / rx;
                    let ny = (py as f64 - cy) / ry;
                    let d = (nx.hypot(ny) - 1.0) * scale;
                    let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
                    let i = py * w + px;
                    patch.px[i] = scale_premul(patch.px[i], cov);
                }
            }
            patch.opaque = false;
        }
        PatchMask::RotatedRect { angle } => {
            let cx = (w as f64 - 1.0) / 2.0;
            let cy = (h as f64 - 1.0) / 2.0;
            let (s, c) = angle.sin_cos();
            let denom_w = (c.abs() * c.abs() - s.abs() * s.abs()).abs();
            // Recover unrotated inner box dimensions roughly when called with exact axis-aligned region,
            // or callers can pass `masked_patch_rotated` directly for exact inner extents.
            let _ = denom_w;
            let hx = w as f64 / 2.0;
            let hy = h as f64 / 2.0;
            for py in 0..h {
                for px in 0..w {
                    let (lx, ly) = unrotate_local(px as f64, py as f64, cx, cy, angle);
                    let d = rounded_rect_sdf(lx, ly, 0.0, 0.0, hx, hy, 0.0);
                    let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
                    let i = py * w + px;
                    patch.px[i] = scale_premul(patch.px[i], cov);
                }
            }
            patch.opaque = false;
        }
        PatchMask::RotatedEllipse { angle } => {
            let cx = (w as f64 - 1.0) / 2.0;
            let cy = (h as f64 - 1.0) / 2.0;
            let rx = (w as f64 / 2.0).max(0.5);
            let ry = (h as f64 / 2.0).max(0.5);
            let scale = rx.min(ry);
            for py in 0..h {
                for px in 0..w {
                    let (lx, ly) = unrotate_local(px as f64, py as f64, cx, cy, angle);
                    let d = ((lx / rx).hypot(ly / ry) - 1.0) * scale;
                    let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
                    let i = py * w + px;
                    patch.px[i] = scale_premul(patch.px[i], cov);
                }
            }
            patch.opaque = false;
        }
        PatchMask::Stroke { points, width } => {
            let radius = width.max(1) as f64 / 2.0;
            let pad = radius + 1.0;
            let mut cov = vec![0u8; w * h];
            let mut stamp = |a: (f64, f64), b: (f64, f64)| {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len2 = dx * dx + dy * dy;
                let (xa, xb) = (
                    ((a.0.min(b.0) - pad).floor() as isize - x as isize).max(0) as usize,
                    ((a.0.max(b.0) + pad).ceil() as isize - x as isize)
                        .min(w as isize - 1)
                        .max(0) as usize,
                );
                let (ya, yb) = (
                    ((a.1.min(b.1) - pad).floor() as isize - y as isize).max(0) as usize,
                    ((a.1.max(b.1) + pad).ceil() as isize - y as isize)
                        .min(h as isize - 1)
                        .max(0) as usize,
                );
                for py in ya..=yb {
                    for px in xa..=xb {
                        let gx = (x + px) as f64;
                        let gy = (y + py) as f64;
                        let dist = if len2 == 0.0 {
                            (gx - a.0).hypot(gy - a.1)
                        } else {
                            let t = (((gx - a.0) * dx + (gy - a.1) * dy) / len2).clamp(0.0, 1.0);
                            (gx - (a.0 + dx * t)).hypot(gy - (a.1 + dy * t))
                        };
                        let c = ((radius + 0.5 - dist) * 255.0).round().clamp(0.0, 255.0) as u8;
                        let i = py * w + px;
                        if c > cov[i] {
                            cov[i] = c;
                        }
                    }
                }
            };
            if points.len() == 1 {
                stamp(points[0], points[0]);
            } else {
                for pair in points.windows(2) {
                    stamp(pair[0], pair[1]);
                }
            }
            for (px, &c) in patch.px.iter_mut().zip(&cov) {
                *px = scale_premul(*px, u32::from(c));
            }
            patch.opaque = false;
        }
    }
    Some((x, y, patch))
}

/// Multiply a premultiplied ARGB pixel by coverage `cov` in `0..=255`.
fn scale_premul(p: u32, cov: u32) -> u32 {
    if cov == 255 {
        return p;
    }
    if cov == 0 {
        return 0;
    }
    let chan = |shift: u32| (((p >> shift) & 255) * cov + 127) / 255;
    (chan(24) << 24) | (chan(16) << 16) | (chan(8) << 8) | chan(0)
}

/// Compute a rotated rectangular or elliptical mosaic/blur patch using exact unrotated box extents.
pub fn masked_patch_box(
    base: &Bitmap,
    box_rect: (f64, f64, f64, f64),
    effect: PatchEffect,
    ellipse: bool,
    angle: f64,
) -> Option<(usize, usize, Bitmap)> {
    let (bx, by, bw, bh) = box_rect;
    if bw < 1.0 || bh < 1.0 || base.w == 0 || base.h == 0 {
        return None;
    }
    let (x0, y0, x1, y1) = rotated_bounds(bx, by, bw, bh, angle, 1.5);
    let rx0 = x0.max(0) as usize;
    let ry0 = y0.max(0) as usize;
    let rx1 = (x1 + 1).min(base.w as isize).max(0) as usize;
    let ry1 = (y1 + 1).min(base.h as isize).max(0) as usize;
    if rx0 >= rx1 || ry0 >= ry1 {
        return None;
    }
    let pw = rx1 - rx0;
    let ph = ry1 - ry0;
    let part = base.cropped(rx0, ry0, pw, ph)?;
    let fx = match effect {
        PatchEffect::Mosaic(block) => Fx::Pixelate {
            block: block.max(1) as u32,
        },
        PatchEffect::Blur(radius) => Fx::Blur {
            radius: radius.max(5),
        },
    };
    let mut patch = part.filtered(fx, 1.0);
    let cx = bx + bw / 2.0;
    let cy = by + bh / 2.0;
    let hx = (bw / 2.0).max(0.5);
    let hy = (bh / 2.0).max(0.5);
    let scale = hx.min(hy);
    for py in 0..ph {
        let gy = (ry0 + py) as f64;
        for px in 0..pw {
            let gx = (rx0 + px) as f64;
            let (lx, ly) = if angle.abs() < 1e-4 {
                (gx - cx, gy - cy)
            } else {
                unrotate_local(gx, gy, cx, cy, angle)
            };
            let d = if ellipse {
                ((lx / hx).hypot(ly / hy) - 1.0) * scale
            } else {
                rounded_rect_sdf(lx, ly, 0.0, 0.0, hx, hy, 0.0)
            };
            let cov = ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32;
            let i = py * pw + px;
            patch.px[i] = scale_premul(patch.px[i], cov);
        }
    }
    patch.opaque = false;
    Some((rx0, ry0, patch))
}

/// Sample a zoomed lens patch from `base` centered at `source` into `dest = (x, y, w, h)`
/// with either elliptical or rounded-rectangle clipping, optional pixel smoothing, and rotation.
#[allow(clippy::too_many_arguments)]
pub fn magnifier_patch(
    base: &Bitmap,
    source: (f64, f64),
    dest: (f64, f64, f64, f64),
    zoom: f64,
    ellipse: bool,
    radius: f64,
    smooth: bool,
    angle: f64,
) -> Option<(usize, usize, Bitmap)> {
    let (dx, dy, dw, dh) = dest;
    if dw < 2.0 || dh < 2.0 || zoom <= 0.1 || base.w == 0 || base.h == 0 {
        return None;
    }
    let (bx0, by0, bx1, by1) = rotated_bounds(dx, dy, dw, dh, angle, 1.5);
    let x0 = bx0.max(0) as usize;
    let y0 = by0.max(0) as usize;
    let x1 = (bx1 + 1).min(base.w as isize).max(0) as usize;
    let y1 = (by1 + 1).min(base.h as isize).max(0) as usize;
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let pw = x1 - x0;
    let ph = y1 - y0;
    let mut out = Bitmap::transparent(pw, ph);
    let cx = dx + dw / 2.0;
    let cy = dy + dh / 2.0;
    let hx = dw / 2.0;
    let hy = dh / 2.0;
    let r = radius.clamp(0.0, hx.min(hy));
    let scale = hx.min(hy).max(0.5);
    for py in 0..ph {
        let gy = (y0 + py) as f64;
        for px in 0..pw {
            let gx = (x0 + px) as f64;
            let (lx, ly) = if angle.abs() < 1e-4 {
                (gx - cx, gy - cy)
            } else {
                unrotate_local(gx, gy, cx, cy, angle)
            };
            let cov = if ellipse {
                let d = ((lx / hx.max(0.5)).hypot(ly / hy.max(0.5)) - 1.0) * scale;
                ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32
            } else if r >= 0.5 {
                let d = rounded_rect_sdf(lx, ly, 0.0, 0.0, hx, hy, r);
                ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32
            } else {
                let d = rounded_rect_sdf(lx, ly, 0.0, 0.0, hx, hy, 0.0);
                ((0.5 - d) * 255.0).round().clamp(0.0, 255.0) as u32
            };
            if cov == 0 {
                continue;
            }
            let sx = source.0 + lx / zoom;
            let sy = source.1 + ly / zoom;
            let sample = if smooth {
                sample_bilinear(base, sx, sy)
            } else {
                sample_nearest(base, sx, sy)
            };
            out.px[py * pw + px] = scale_premul(sample, cov);
        }
    }
    Some((x0, y0, out))
}

fn sample_nearest(bmp: &Bitmap, sx: f64, sy: f64) -> u32 {
    let ix = (sx.floor() as isize).clamp(0, bmp.w.saturating_sub(1) as isize) as usize;
    let iy = (sy.floor() as isize).clamp(0, bmp.h.saturating_sub(1) as isize) as usize;
    bmp.px[iy * bmp.w + ix]
}

fn sample_bilinear_zero(bmp: &Bitmap, sx: f64, sy: f64) -> u32 {
    let x0 = sx.floor() as isize;
    let y0 = sy.floor() as isize;
    let fx = sx - x0 as f64;
    let fy = sy - y0 as f64;
    let get = |ix: isize, iy: isize| -> u32 {
        if ix < 0 || iy < 0 || ix >= bmp.w as isize || iy >= bmp.h as isize {
            0
        } else {
            bmp.px[iy as usize * bmp.w + ix as usize]
        }
    };
    let c00 = get(x0, y0);
    let c10 = get(x0 + 1, y0);
    let c01 = get(x0, y0 + 1);
    let c11 = get(x0 + 1, y0 + 1);
    let lerp = |shift: u32| {
        let v00 = ((c00 >> shift) & 255) as f64;
        let v10 = ((c10 >> shift) & 255) as f64;
        let v01 = ((c01 >> shift) & 255) as f64;
        let v11 = ((c11 >> shift) & 255) as f64;
        let top = v00 + (v10 - v00) * fx;
        let bot = v01 + (v11 - v01) * fx;
        (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u32
    };
    (lerp(24) << 24) | (lerp(16) << 16) | (lerp(8) << 8) | lerp(0)
}

fn sample_bilinear(bmp: &Bitmap, sx: f64, sy: f64) -> u32 {
    let max_x = (bmp.w.saturating_sub(1)) as f64;
    let max_y = (bmp.h.saturating_sub(1)) as f64;
    let x = sx.clamp(0.0, max_x);
    let y = sy.clamp(0.0, max_y);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(bmp.w - 1);
    let y1 = (y0 + 1).min(bmp.h - 1);
    let fx = x - x0 as f64;
    let fy = y - y0 as f64;
    let c00 = bmp.px[y0 * bmp.w + x0];
    let c10 = bmp.px[y0 * bmp.w + x1];
    let c01 = bmp.px[y1 * bmp.w + x0];
    let c11 = bmp.px[y1 * bmp.w + x1];
    let lerp = |shift: u32| {
        let v00 = ((c00 >> shift) & 255) as f64;
        let v10 = ((c10 >> shift) & 255) as f64;
        let v01 = ((c01 >> shift) & 255) as f64;
        let v11 = ((c11 >> shift) & 255) as f64;
        let top = v00 + (v10 - v00) * fx;
        let bot = v01 + (v11 - v01) * fx;
        (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u32
    };
    (lerp(24) << 24) | (lerp(16) << 16) | (lerp(8) << 8) | lerp(0)
}

/// Apply optional outer border and soft drop shadow around `bmp` (`⋮` output options).
pub fn apply_output_frame(bmp: &Bitmap, frame: OutputFrame) -> Bitmap {
    let border = frame.border.filter(|&(px, _)| px > 0);
    let shadow = frame.shadow.filter(|&(px, _)| px > 0);
    if border.is_none() && shadow.is_none() {
        return bmp.clone();
    }
    let bw = border.map_or(0, |(px, _)| px);
    let sr = shadow.map_or(0, |(px, _)| px);
    // Reserve symmetric margin for shadow blur plus slight downward offset.
    let pad = sr.saturating_mul(2);
    let body_w = bmp.w + bw * 2;
    let body_h = bmp.h + bw * 2;
    let out_w = body_w + pad * 2;
    let out_h = body_h + pad * 2;
    let mut out = Bitmap::transparent(out_w, out_h);

    if let Some((radius, color)) = shadow {
        // Fill a shadow silhouette offset slightly down, then Gaussian blur it.
        let mut sil = Bitmap::transparent(out_w, out_h);
        let sh_y_off = (radius / 3).min(pad);
        let sh_alpha = (color >> 24).clamp(0x90, 0xFF);
        let sh_col = (sh_alpha << 24) | (color & 0x00FF_FFFF);
        let sh_premul = blend(0, sh_col, 255);
        for y in 0..body_h {
            let row = (pad + sh_y_off + y) * out_w + pad;
            sil.px[row..row + body_w].fill(sh_premul);
        }
        let blurred = sil.filtered(
            Fx::Blur {
                radius: ((radius as u32) * 5).clamp(5, 300),
            },
            1.0,
        );
        out = blurred;
    }

    if let Some((_, bcolor)) = border {
        let premul = blend(0, 0xFF00_0000 | (bcolor & 0x00FF_FFFF), 255);
        for y in 0..body_h {
            let dy = pad + y;
            let row = dy * out_w + pad;
            if y < bw || y >= body_h - bw {
                out.px[row..row + body_w].fill(premul);
            } else {
                out.px[row..row + bw].fill(premul);
                out.px[row + body_w - bw..row + body_w].fill(premul);
            }
        }
    }

    // Blit the image body on top of the border/shadow canvas.
    let ox = pad + bw;
    let oy = pad + bw;
    for y in 0..bmp.h {
        let dst = (oy + y) * out_w + ox;
        let src = y * bmp.w;
        for x in 0..bmp.w {
            out.px[dst + x] = over(out.px[dst + x], bmp.px[src + x]);
        }
    }
    out.opaque = out.px.iter().all(|p| p >> 24 == 0xFF);
    out
}
