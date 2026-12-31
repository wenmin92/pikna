//! Shared annotation session core used by both the main viewer window and pin windows.
//!
//! During an annotation session the base picture remains untouched:
//! - Drawn annotations are kept as discrete scene objects (`ops`) so any shape, text,
//!   counter, magnifier, polyline, or area patch can be re-selected in-place (`二次编辑`),
//!   moved, resized, rotated, restyled, duplicated, nudged, or deleted while preserving z-order.
//! - Undo/redo snapshots (`history` / `future`) clone scene vectors in O(1) via `Arc`.
//! - Closing commits the flattened sheet (`Flattened`, including optional border & shadow)
//!   as one atomic edit-history step.

use std::sync::Arc;

use pikna_raster::{Annotation, Bitmap};
pub use pikna_raster::{CapStyle, CounterStyle, LineStyle, OutputFrame, PatchEffect};

use crate::ui::text::FontFamily;

mod geometry;
mod gesture;
mod scene;
mod text;

pub use geometry::{CursorHint, GestureMods, HandleKind};
pub use gesture::TextKey;
pub use scene::{AnnotationScene, Dihedral};
pub use text::TextSession;

#[cfg(test)]
mod tests;

/// Nine Snipaste-aligned annotation tool groups bound to keys `1`–`9`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Shape,
    Line,
    Pen,
    Marker,
    Mosaic,
    Text,
    Counter,
    Magnifier,
    Eraser,
}

impl Tool {
    pub const ALL: [Tool; 9] = [
        Tool::Shape,
        Tool::Line,
        Tool::Pen,
        Tool::Marker,
        Tool::Mosaic,
        Tool::Text,
        Tool::Counter,
        Tool::Magnifier,
        Tool::Eraser,
    ];

    pub fn index(self) -> usize {
        match self {
            Tool::Shape => 0,
            Tool::Line => 1,
            Tool::Pen => 2,
            Tool::Marker => 3,
            Tool::Mosaic => 4,
            Tool::Text => 5,
            Tool::Counter => 6,
            Tool::Magnifier => 7,
            Tool::Eraser => 8,
        }
    }

    pub fn from_index(index: usize) -> Option<Tool> {
        Self::ALL.get(index).copied()
    }

    pub fn from_digit(digit: u32) -> Option<Tool> {
        match digit {
            1..=9 => Self::from_index((digit - 1) as usize),
            _ => None,
        }
    }

    pub fn uses_color(self) -> bool {
        !matches!(self, Tool::Mosaic | Tool::Eraser)
    }

    pub fn shows_brush_ring(
        self,
        marker_area: BrushArea,
        mosaic_area: BrushArea,
        eraser_area: BrushArea,
    ) -> bool {
        match self {
            Tool::Pen => true,
            Tool::Marker => marker_area == BrushArea::Freehand,
            Tool::Mosaic => mosaic_area == BrushArea::Freehand,
            Tool::Eraser => eraser_area == BrushArea::Freehand,
            _ => false,
        }
    }
}

/// Active geometry kind for [`Tool::Shape`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ShapeKind {
    #[default]
    Rect,
    Ellipse,
}

impl ShapeKind {
    pub fn toggled(self) -> Self {
        match self {
            ShapeKind::Rect => ShapeKind::Ellipse,
            ShapeKind::Ellipse => ShapeKind::Rect,
        }
    }
}

/// Area selection mode shared by [`Tool::Marker`], [`Tool::Mosaic`], and [`Tool::Eraser`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BrushArea {
    Rect,
    Ellipse,
    Freehand,
}

impl BrushArea {
    pub fn next(self) -> Self {
        match self {
            BrushArea::Rect => BrushArea::Ellipse,
            BrushArea::Ellipse => BrushArea::Freehand,
            BrushArea::Freehand => BrushArea::Rect,
        }
    }
}

/// Corner mini-button actions surrounding a selected Counter badge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CounterBtn {
    Inc,
    Dec,
    Delete,
    Restart,
}

/// Screen-space `(action, (x0, y0, x1, y1))` rect for one Counter corner badge.
pub type CounterBtnRect = (CounterBtn, (i32, i32, i32, i32));

/// Visual callout linking a magnifier lens to its source area.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MagConnector {
    /// Solid colored line from source center to lens edge (`──`).
    LineOnly,
    /// Solid dot at source center + line to lens edge (`•──`).
    LineDot,
    /// Solid source outline + single connector line to lens edge (`□──`).
    #[default]
    LineBox,
    /// Solid source outline with dual outer tangent callout lines (`□═□`).
    TwoLineBox,
}

impl MagConnector {
    pub const ALL: [MagConnector; 4] = [
        MagConnector::LineOnly,
        MagConnector::LineDot,
        MagConnector::LineBox,
        MagConnector::TwoLineBox,
    ];

    pub fn index(self) -> usize {
        match self {
            MagConnector::LineOnly => 0,
            MagConnector::LineDot => 1,
            MagConnector::LineBox => 2,
            MagConnector::TwoLineBox => 3,
        }
    }

    pub fn step(self, delta: i32) -> Self {
        let len = Self::ALL.len() as i32;
        let idx = (self.index() as i32 + delta).rem_euclid(len) as usize;
        Self::ALL[idx]
    }
}

/// Rubber-band area preview kind for rect/ellipse mosaic, blur, and eraser drags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AreaWireKind {
    MosaicRect,
    MosaicEllipse,
    BlurRect,
    BlurEllipse,
    EraseRect,
    EraseEllipse,
}

impl AreaWireKind {
    pub fn is_ellipse(self) -> bool {
        matches!(
            self,
            AreaWireKind::MosaicEllipse | AreaWireKind::BlurEllipse | AreaWireKind::EraseEllipse
        )
    }

    pub fn is_erase(self) -> bool {
        matches!(self, AreaWireKind::EraseRect | AreaWireKind::EraseEllipse)
    }

    pub fn is_blur(self) -> bool {
        matches!(self, AreaWireKind::BlurRect | AreaWireKind::BlurEllipse)
    }
}

/// Active area drag rubber-band `(kind, anchor, current)` in image coordinates.
pub type AreaWire = (AreaWireKind, (f64, f64), (f64, f64));

/// Snipaste 2.11 exact 2×10 preset palette (straight `0xAARRGGBB`).
pub const COLORS: [u32; 20] = [
    0xFF00_0000,
    0xFF7F_7F7F,
    0xFF88_0015,
    0xFFED_1C24,
    0xFFFF_7F27,
    0xFFFF_F200,
    0xFF22_B14C,
    0xFF00_A2E8,
    0xFF3F_48CC,
    0xFFA3_49A4,
    0xFFFF_FFFF,
    0xFFC3_C3C3,
    0xFFB9_7A57,
    0xFFFF_AEC9,
    0xFFFF_C90E,
    0xFFEF_E4B0,
    0xFFB5_E61D,
    0xFF99_D9EA,
    0xFF70_92BE,
    0xFFC8_BFE7,
];

pub const DEFAULT_COLOR_INDEX: usize = 3;
pub const DEFAULT_MARKER_COLOR_INDEX: usize = 5;
pub const DEFAULT_MARKER_ALPHA: u8 = 0xFF;

pub const DEFAULT_WIDTHS_5: [usize; 5] = [2, 4, 6, 10, 16];
pub const DEFAULT_BRUSH_WIDTHS_5: [usize; 5] = [14, 20, 26, 32, 38];
pub const DEFAULT_MAG_WIDTHS: [usize; 5] = [1, 2, 4, 6, 8];

pub const MOSAIC_BLOCKS: [usize; 20] = [
    2, 4, 6, 8, 10, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 76, 88, 100, 112, 128,
];

pub const MIN_WIDTH: usize = 1;
pub const MAX_WIDTH: usize = 64;
pub const MIN_FONT_SIZE: u32 = 5;
pub const MAX_FONT_SIZE: u32 = 144;
pub const MIN_STRENGTH: usize = 1;
pub const MAX_STRENGTH: usize = 20;
pub const MIN_ZOOM: f64 = 1.0;
pub const MAX_ZOOM: f64 = 6.0;
pub const MIN_CORNER_RADIUS: usize = 0;
pub const MAX_CORNER_RADIUS: usize = 64;
pub const MIN_COUNTER_SCALE: usize = 1;
pub const MAX_COUNTER_SCALE: usize = 20;
pub const DEFAULT_COUNTER_SCALE: usize = 5;
pub const MIN_ALPHA: u8 = 3;
pub const CLICK_SLOP: f64 = 3.0;

const MAX_OPS: usize = 256;
const MAX_HISTORY: usize = 64;
const MAX_CUSTOM_SLOTS: usize = 8;

/// Per-tool remembered color and opacity (Snipaste "separate colors for different shapes").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ToolColorState {
    palette_idx: usize,
    custom_rgb: u32,
    use_custom: bool,
    alpha: u8,
}

impl ToolColorState {
    fn default_for(tool: Tool) -> Self {
        if tool == Tool::Marker {
            Self {
                palette_idx: DEFAULT_MARKER_COLOR_INDEX,
                custom_rgb: 0x00FF_F200,
                use_custom: false,
                alpha: DEFAULT_MARKER_ALPHA,
            }
        } else {
            Self {
                palette_idx: DEFAULT_COLOR_INDEX,
                custom_rgb: 0x00ED_1C24,
                use_custom: false,
                alpha: 0xFF,
            }
        }
    }
}

/// Normalize raw polyline points inside their bounding box `(x, y, w, h)` so moving,
/// resizing, and rotating freehand strokes stay exact without cumulative rounding drift.
pub(crate) fn normalize_points(points: &[(f64, f64)]) -> (f64, f64, f64, f64, Vec<(f64, f64)>) {
    if points.is_empty() {
        return (0.0, 0.0, 4.0, 4.0, Vec::new());
    }
    let mut x0 = f64::MAX;
    let mut y0 = f64::MAX;
    let mut x1 = f64::MIN;
    let mut y1 = f64::MIN;
    for &(px, py) in points {
        x0 = x0.min(px);
        y0 = y0.min(py);
        x1 = x1.max(px);
        y1 = y1.max(py);
    }
    let mut w = x1 - x0;
    let mut h = y1 - y0;
    if w < 4.0 {
        let cx = (x0 + x1) * 0.5;
        x0 = cx - 2.0;
        w = 4.0;
    }
    if h < 4.0 {
        let cy = (y0 + y1) * 0.5;
        y0 = cy - 2.0;
        h = 4.0;
    }
    let norm = points
        .iter()
        .map(|&(px, py)| ((px - x0) / w, (py - y0) / h))
        .collect();
    (x0, y0, w, h, norm)
}

/// Map normalized stroke points back to image space (applying box rotation around its center).
pub(crate) fn denormalize_points(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle: f64,
    norm_points: &[(f64, f64)],
) -> Vec<(f64, f64)> {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    norm_points
        .iter()
        .map(|&(nx, ny)| geometry::rotate_pt(x + nx * w, y + ny * h, cx, cy, angle))
        .collect()
}

/// Freehand Mosaic/Blur smudge stored as a normalized box so it can be re-selected,
/// moved, resized (8 handles), rotated, toggled between Mosaic/Blur, strength-tuned,
/// and width-tuned at any time.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingStrokePatch {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub angle: f64,
    pub norm_points: Arc<Vec<(f64, f64)>>,
    pub width: usize,
    pub blur: bool,
    pub strength: usize,
    pub patch: Option<(usize, usize, Arc<Bitmap>)>,
}

impl PendingStrokePatch {
    pub fn from_points(points: Vec<(f64, f64)>, width: usize, blur: bool, strength: usize) -> Self {
        let pad = width as f64 * 0.5;
        let (x, y, w, h, norm) = if points.is_empty() {
            (0.0, 0.0, 4.0, 4.0, Vec::new())
        } else {
            let mut x0 = f64::MAX;
            let mut y0 = f64::MAX;
            let mut x1 = f64::MIN;
            let mut y1 = f64::MIN;
            for &(px, py) in &points {
                x0 = x0.min(px);
                y0 = y0.min(py);
                x1 = x1.max(px);
                y1 = y1.max(py);
            }
            let x0 = x0 - pad;
            let y0 = y0 - pad;
            let mut w = (x1 + pad) - x0;
            let mut h = (y1 + pad) - y0;
            let mut bx = x0;
            let mut by = y0;
            if w < 4.0 {
                let cx = bx + w * 0.5;
                bx = cx - 2.0;
                w = 4.0;
            }
            if h < 4.0 {
                let cy = by + h * 0.5;
                by = cy - 2.0;
                h = 4.0;
            }
            let norm = points
                .iter()
                .map(|&(px, py)| ((px - bx) / w, (py - by) / h))
                .collect();
            (bx, by, w, h, norm)
        };
        Self {
            x,
            y,
            w,
            h,
            angle: 0.0,
            norm_points: Arc::new(norm),
            width,
            blur,
            strength: strength.clamp(MIN_STRENGTH, MAX_STRENGTH),
            patch: None,
        }
    }

    pub fn effect(&self) -> PatchEffect {
        let s = self.strength.clamp(MIN_STRENGTH, MAX_STRENGTH);
        if self.blur {
            PatchEffect::Blur((s as u32 * 10).clamp(10, 200))
        } else {
            PatchEffect::Mosaic(MOSAIC_BLOCKS[(s - 1).min(MOSAIC_BLOCKS.len() - 1)])
        }
    }

    pub fn world_points(&self) -> Vec<(f64, f64)> {
        denormalize_points(
            self.x,
            self.y,
            self.w,
            self.h,
            self.angle,
            &self.norm_points,
        )
    }
}

/// Freehand eraser stroke retained as a normalized box so it can be re-selected,
/// moved, resized, rotated, width-tuned, or deleted.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingEraseStroke {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub angle: f64,
    pub norm_points: Arc<Vec<(f64, f64)>>,
    pub width: usize,
}

impl PendingEraseStroke {
    pub fn from_points(points: Vec<(f64, f64)>, width: usize) -> Self {
        let (x, y, w, h, norm) = normalize_points(&points);
        Self {
            x,
            y,
            w,
            h,
            angle: 0.0,
            norm_points: Arc::new(norm),
            width,
        }
    }

    pub fn world_points(&self) -> Vec<(f64, f64)> {
        denormalize_points(
            self.x,
            self.y,
            self.w,
            self.h,
            self.angle,
            &self.norm_points,
        )
    }
}

/// Source geometry retained on area Mosaic/Blur/Erase patches so they stay re-editable.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingArea {
    pub kind: AreaWireKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub angle: f64,
    pub strength: usize,
    pub patch: Option<(usize, usize, Arc<Bitmap>)>,
}

impl PendingArea {
    pub fn effect(&self) -> PatchEffect {
        let s = self.strength.clamp(MIN_STRENGTH, MAX_STRENGTH);
        if self.kind.is_blur() {
            PatchEffect::Blur((s as u32 * 10).clamp(10, 200))
        } else {
            PatchEffect::Mosaic(MOSAIC_BLOCKS[(s - 1).min(MOSAIC_BLOCKS.len() - 1)])
        }
    }

    pub fn recompute_patch(&self, base: &Bitmap) -> Option<(usize, usize, Arc<Bitmap>)> {
        if self.kind.is_erase() {
            return None;
        }
        pikna_raster::masked_patch_box(
            base,
            (self.x, self.y, self.w, self.h),
            self.effect(),
            self.kind.is_ellipse(),
            self.angle,
        )
        .map(|(x, y, bmp)| (x, y, Arc::new(bmp)))
    }
}

/// One finalized ink element stored in vector form for undo replay and re-editing.
#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    Stroke {
        points: Vec<(f64, f64)>,
        width: usize,
        color: u32,
        style: LineStyle,
        start_cap: CapStyle,
        end_cap: CapStyle,
        square_tip: bool,
        is_polyline: bool,
        is_marker: bool,
        angle: f64,
    },
    Line {
        from: (f64, f64),
        to: (f64, f64),
        width: usize,
        color: u32,
        style: LineStyle,
        start_cap: CapStyle,
        end_cap: CapStyle,
        is_marker: bool,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
        radius: usize,
        filled: bool,
        style: LineStyle,
        angle: f64,
        is_marker: bool,
    },
    Ellipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
        filled: bool,
        style: LineStyle,
        angle: f64,
        is_marker: bool,
    },
    Text {
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        coverage: Arc<Vec<u8>>,
        radius: usize,
        color: u32,
        outline: bool,
        outline_color: Option<u32>,
        outline_width: usize,
        bg_box: bool,
        bg_color: Option<u32>,
        bg_alpha: u8,
        bold: bool,
        italic: bool,
        text: String,
        size: u32,
        font_family: FontFamily,
        anchor: (f64, f64),
        angle: f64,
    },
    Counter {
        cx: f64,
        cy: f64,
        radius: f64,
        scale: usize,
        color: u32,
        style: CounterStyle,
        number: u32,
        group: u32,
        label_cov: Arc<Vec<u8>>,
        label_w: usize,
        label_h: usize,
        tail: Option<(f64, f64)>,
    },
}

impl Ink {
    /// Returns true if this ink primitive is a highlighter Marker (`Multiply` compositing).
    pub fn is_marker(&self) -> bool {
        match self {
            Ink::Stroke { is_marker, .. }
            | Ink::Line { is_marker, .. }
            | Ink::Rect { is_marker, .. }
            | Ink::Ellipse { is_marker, .. } => *is_marker,
            Ink::Text { .. } | Ink::Counter { .. } => false,
        }
    }

    /// Raw ARGB color for ink primitives supporting `Multiply` Marker blending.
    pub fn ink_color(&self) -> u32 {
        match self {
            Ink::Stroke { color, .. }
            | Ink::Line { color, .. }
            | Ink::Rect { color, .. }
            | Ink::Ellipse { color, .. }
            | Ink::Text { color, .. }
            | Ink::Counter { color, .. } => *color,
        }
    }

    pub fn as_annotation(&self) -> Annotation {
        match self {
            Ink::Stroke {
                points,
                width,
                color,
                style,
                start_cap,
                end_cap,
                square_tip,
                angle,
                ..
            } => {
                let pts = if angle.abs() > 1e-6 && !points.is_empty() {
                    let (bx, by, bw, bh) = stroke_unrotated_box(points);
                    let (cx, cy) = (bx + bw * 0.5, by + bh * 0.5);
                    points
                        .iter()
                        .map(|&(px, py)| geometry::rotate_pt(px, py, cx, cy, *angle))
                        .collect()
                } else {
                    points.clone()
                };
                Annotation::StyledPath {
                    points: pts,
                    width: *width,
                    color: *color,
                    style: *style,
                    start_cap: *start_cap,
                    end_cap: *end_cap,
                    square_tip: *square_tip,
                }
            }
            Ink::Line {
                from,
                to,
                width,
                color,
                style,
                start_cap,
                end_cap,
                ..
            } => Annotation::StyledPath {
                points: vec![*from, *to],
                width: *width,
                color: *color,
                style: *style,
                start_cap: *start_cap,
                end_cap: *end_cap,
                square_tip: false,
            },
            Ink::Rect {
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
                ..
            } => Annotation::StyledRect {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                width: *width,
                color: *color,
                radius: *radius as f64,
                filled: *filled,
                style: *style,
                angle: *angle,
            },
            Ink::Ellipse {
                x,
                y,
                w,
                h,
                width,
                color,
                filled,
                style,
                angle,
                ..
            } => Annotation::StyledEllipse {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                width: *width,
                color: *color,
                filled: *filled,
                style: *style,
                angle: *angle,
            },
            Ink::Text {
                x,
                y,
                w,
                h,
                coverage,
                radius,
                color,
                outline,
                outline_color,
                outline_width,
                bg_box,
                bg_color,
                bg_alpha,
                bold,
                italic,
                size,
                angle,
                ..
            } => {
                let edge_col = outline_color.unwrap_or_else(|| pikna_raster::auto_outline(*color));
                let edge_w = (*outline_width).max(*radius).max(1);
                let edge = outline.then_some((edge_col, edge_w));
                let pad = ((*size as usize) / 4).clamp(4, 14);
                let base_bg = bg_color.unwrap_or(*color) & 0x00FF_FFFF;
                let box_col = (u32::from(*bg_alpha) << 24) | base_bg;
                let box_opt = bg_box.then_some((box_col, pad));
                Annotation::TextBox {
                    x: *x,
                    y: *y,
                    w: *w,
                    h: *h,
                    coverage: coverage.as_ref().clone(),
                    color: *color,
                    outline: edge,
                    bg_box: box_opt,
                    bold: *bold,
                    italic: *italic,
                    angle: *angle,
                }
            }
            Ink::Counter {
                cx,
                cy,
                radius,
                color,
                style,
                label_cov,
                label_w,
                label_h,
                tail,
                ..
            } => Annotation::Counter {
                cx: *cx,
                cy: *cy,
                radius: *radius,
                color: *color,
                style: *style,
                label_cov: label_cov.as_ref().clone(),
                label_w: *label_w,
                label_h: *label_h,
                tail: *tail,
            },
        }
    }

    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        match self {
            Ink::Stroke {
                points,
                width,
                start_cap,
                end_cap,
                angle,
                ..
            } => {
                if points.is_empty() {
                    return (0.0, 0.0, 0.0, 0.0);
                }
                let (bx, by, bw, bh) = stroke_unrotated_box(points);
                let (ax, ay, aw, ah) = geometry::rotated_aabb(bx, by, bw, bh, *angle);
                let cap_pad = if *start_cap != CapStyle::None || *end_cap != CapStyle::None {
                    (*width as f64 * 4.5 + 14.0).max(20.0)
                } else {
                    *width as f64 / 2.0 + 2.0
                };
                (
                    ax - cap_pad,
                    ay - cap_pad,
                    aw + cap_pad * 2.0,
                    ah + cap_pad * 2.0,
                )
            }
            Ink::Line {
                from,
                to,
                width,
                start_cap,
                end_cap,
                ..
            } => {
                let cap_pad = if *start_cap != CapStyle::None || *end_cap != CapStyle::None {
                    (*width as f64 * 4.5 + 14.0).max(20.0)
                } else {
                    *width as f64 / 2.0 + 2.0
                };
                let x0 = from.0.min(to.0) - cap_pad;
                let y0 = from.1.min(to.1) - cap_pad;
                (
                    x0,
                    y0,
                    (from.0 - to.0).abs() + cap_pad * 2.0,
                    (from.1 - to.1).abs() + cap_pad * 2.0,
                )
            }
            Ink::Rect {
                x,
                y,
                w,
                h,
                width,
                angle,
                ..
            }
            | Ink::Ellipse {
                x,
                y,
                w,
                h,
                width,
                angle,
                ..
            } => {
                let (ax, ay, aw, ah) = geometry::rotated_aabb(*x, *y, *w, *h, *angle);
                let pad = *width as f64 / 2.0 + 3.0;
                (ax - pad, ay - pad, aw + pad * 2.0, ah + pad * 2.0)
            }
            Ink::Text {
                x,
                y,
                w,
                h,
                radius,
                outline_width,
                bg_box,
                bold,
                italic,
                size,
                angle,
                ..
            } => {
                let box_pad = if *bg_box {
                    ((*size as usize) / 4).clamp(4, 14) as f64 + 3.0
                } else {
                    0.0
                };
                let edge_pad = ((*radius).max(*outline_width) as f64 + 3.0).max(box_pad);
                let bold_extra = if *bold { 2.0 } else { 0.0 };
                let italic_extra = if *italic { *h as f64 * 0.25 + 2.0 } else { 0.0 };
                let rw = *w as f64 + bold_extra + italic_extra;
                let rh = *h as f64;
                let (ax, ay, aw, ah) = geometry::rotated_aabb(*x as f64, *y as f64, rw, rh, *angle);
                (
                    ax - edge_pad,
                    ay - edge_pad,
                    aw + edge_pad * 2.0,
                    ah + edge_pad * 2.0,
                )
            }
            Ink::Counter {
                cx,
                cy,
                radius,
                tail,
                ..
            } => {
                let pad = *radius + 4.0;
                let mut x0 = cx - pad;
                let mut y0 = cy - pad;
                let mut x1 = cx + pad;
                let mut y1 = cy + pad;
                if let Some((tx, ty)) = *tail {
                    x0 = x0.min(tx - 4.0);
                    y0 = y0.min(ty - 4.0);
                    x1 = x1.max(tx + 4.0);
                    y1 = y1.max(ty + 4.0);
                }
                (x0, y0, x1 - x0, y1 - y0)
            }
        }
    }

    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Ink::Stroke { points, .. } => {
                for p in points.iter_mut() {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            Ink::Line { from, to, .. } => {
                from.0 += dx;
                from.1 += dy;
                to.0 += dx;
                to.1 += dy;
            }
            Ink::Rect { x, y, .. } | Ink::Ellipse { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Ink::Text { x, y, anchor, .. } => {
                let old_ax = anchor.0.round() as i32;
                let old_ay = anchor.1.round() as i32;
                anchor.0 += dx;
                anchor.1 += dy;
                *x += anchor.0.round() as i32 - old_ax;
                *y += anchor.1.round() as i32 - old_ay;
            }
            Ink::Counter { cx, cy, tail, .. } => {
                *cx += dx;
                *cy += dy;
                if let Some(tip) = tail {
                    tip.0 += dx;
                    tip.1 += dy;
                }
            }
        }
    }
}

/// Editable magnifier lens awaiting finalization.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingMagnifier {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub source: (f64, f64),
    pub source_custom: bool,
    pub anchor: (f64, f64),
    pub zoom: f64,
    pub ellipse: bool,
    pub radius: usize,
    pub border: bool,
    /// When true (`pb_clearContent`), sample only the clean base image, ignoring ink annotations.
    pub clear_content: bool,
    pub smooth: bool,
    pub width: usize,
    pub color: u32,
    pub connector: MagConnector,
    pub angle: f64,
    pub drawing: bool,
    pub patch: Option<(usize, usize, Arc<Bitmap>)>,
}

impl PendingMagnifier {
    /// Source sampling region `(sx, sy, sw, sh)` in image coordinates.
    pub fn source_box(&self) -> (f64, f64, f64, f64) {
        if self.drawing {
            return (self.x, self.y, self.w, self.h);
        }
        let sw = (self.w / self.zoom.max(1.0)).max(2.0);
        let sh = (self.h / self.zoom.max(1.0)).max(2.0);
        (self.source.0 - sw / 2.0, self.source.1 - sh / 2.0, sw, sh)
    }

    /// True once the source region is no longer fully contained inside the lens box.
    pub fn boxes_separated(&self) -> bool {
        if self.drawing {
            return false;
        }
        let (sx, sy, sw, sh) = self.source_box();
        sx < self.x + 0.5
            || sy < self.y + 0.5
            || sx + sw > self.x + self.w - 0.5
            || sy + sh > self.y + self.h - 0.5
    }

    /// Hit-test whether `at` grabs the inner/detached source sampling region.
    pub fn hits_source_zone(&self, at: (f64, f64), tol: f64) -> bool {
        if self.drawing {
            return false;
        }
        let (_, _, sw, sh) = self.source_box();
        let lcx = self.x + self.w / 2.0;
        let lcy = self.y + self.h / 2.0;
        let sep = self.boxes_separated();
        if !sep && (self.source.0 - lcx).hypot(self.source.1 - lcy) < 2.0 && self.zoom <= 1.15 {
            // At ~1.00× concentric zoom, prefer dragging the lens aside first.
            return false;
        }
        let pad = if sep { tol * 0.75 } else { 0.0 };
        let dx = at.0 - self.source.0;
        let dy = at.1 - self.source.1;
        if self.ellipse {
            let rx = (sw * 0.5 + pad).max(1.0);
            let ry = (sh * 0.5 + pad).max(1.0);
            (dx / rx).hypot(dy / ry) <= 1.0
        } else {
            dx.abs() <= sw * 0.5 + pad && dy.abs() <= sh * 0.5 + pad
        }
    }

    /// Clear prior annotation ink inside the magnifier source box when `clear_content` is enabled.
    pub fn clear_source_on_ink(&self, ink: &mut Bitmap) {
        if !self.clear_content {
            return;
        }
        let (sx, sy, sw, sh) = self.source_box();
        if sw < 1.0 || sh < 1.0 {
            return;
        }
        if self.ellipse {
            pikna_raster::erase_ellipse(ink, sx, sy, sw, sh);
        } else {
            pikna_raster::erase_rect(ink, sx, sy, sw, sh);
        }
    }

    pub fn decorations(&self) -> Vec<Ink> {
        let mut out = Vec::new();
        let line_w = self.width.max(1);
        let src_rad = (self.radius as f64 / self.zoom.max(1.0)).round() as usize;

        if self.drawing {
            if self.border && self.width > 0 && self.w >= 1.0 && self.h >= 1.0 {
                if self.ellipse {
                    out.push(Ink::Ellipse {
                        x: self.x,
                        y: self.y,
                        w: self.w,
                        h: self.h,
                        width: line_w,
                        color: self.color,
                        filled: false,
                        style: LineStyle::Solid,
                        angle: 0.0,
                        is_marker: false,
                    });
                } else {
                    out.push(Ink::Rect {
                        x: self.x,
                        y: self.y,
                        w: self.w,
                        h: self.h,
                        width: line_w,
                        color: self.color,
                        radius: src_rad,
                        filled: false,
                        style: LineStyle::Solid,
                        angle: 0.0,
                        is_marker: false,
                    });
                }
            }
            return out;
        }

        let (sx, sy, sw, sh) = self.source_box();
        let cx = self.x + self.w / 2.0;
        let cy = self.y + self.h / 2.0;
        let sep = self.boxes_separated();
        let dist = (self.source.0 - cx).hypot(self.source.1 - cy);
        let disjoint = if self.ellipse {
            let srx = sw * 0.5;
            let sry = sh * 0.5;
            let lrx = self.w * 0.5;
            let lry = self.h * 0.5;
            dist > 1.0 && {
                let d_src = 1.0
                    / ((cx - self.source.0) / srx.max(1.0))
                        .hypot((cy - self.source.1) / sry.max(1.0))
                        .max(1e-6);
                let d_lens = 1.0
                    / ((self.source.0 - cx) / lrx.max(1.0))
                        .hypot((self.source.1 - cy) / lry.max(1.0))
                        .max(1e-6);
                d_src + d_lens < 1.0
            }
        } else {
            let (sl, sr, st, sb) = (sx, sx + sw, sy, sy + sh);
            let (ll, lr, lt, lb) = (self.x, self.x + self.w, self.y, self.y + self.h);
            sr < ll || lr < sl || sb < lt || lb < st
        };

        if sep {
            match self.connector {
                MagConnector::LineOnly => {
                    if dist > 4.0 {
                        let edge = self.edge_point_toward(self.source);
                        out.push(Ink::Line {
                            from: self.source,
                            to: edge,
                            width: line_w,
                            color: self.color,
                            style: LineStyle::Solid,
                            start_cap: CapStyle::None,
                            end_cap: CapStyle::None,
                            is_marker: false,
                        });
                    }
                }
                MagConnector::LineDot => {
                    if dist > 4.0 {
                        let edge = self.edge_point_toward(self.source);
                        out.push(Ink::Line {
                            from: self.source,
                            to: edge,
                            width: line_w,
                            color: self.color,
                            style: LineStyle::Solid,
                            start_cap: CapStyle::Dot,
                            end_cap: CapStyle::None,
                            is_marker: false,
                        });
                    }
                }
                MagConnector::LineBox | MagConnector::TwoLineBox => {
                    if self.ellipse {
                        out.push(Ink::Ellipse {
                            x: sx,
                            y: sy,
                            w: sw,
                            h: sh,
                            width: line_w,
                            color: self.color,
                            filled: false,
                            style: LineStyle::Solid,
                            angle: 0.0,
                            is_marker: false,
                        });
                    } else {
                        out.push(Ink::Rect {
                            x: sx,
                            y: sy,
                            w: sw,
                            h: sh,
                            width: line_w,
                            color: self.color,
                            radius: src_rad,
                            filled: false,
                            style: LineStyle::Solid,
                            angle: 0.0,
                            is_marker: false,
                        });
                    }
                    if self.connector == MagConnector::TwoLineBox && dist > 4.0 {
                        let dx = cx - self.source.0;
                        let dy = cy - self.source.1;
                        let (nx, ny) = (-dy / dist, dx / dist);
                        let (srx, sry) = if self.ellipse {
                            (sw * 0.5, sh * 0.5)
                        } else {
                            (sw * 0.48, sh * 0.48)
                        };
                        let (lrx, lry) = if self.ellipse {
                            (self.w * 0.5, self.h * 0.5)
                        } else {
                            (self.w * 0.48, self.h * 0.48)
                        };
                        for sign in [-1.0_f64, 1.0_f64] {
                            let s_pt = (
                                self.source.0 + nx * sign * srx,
                                self.source.1 + ny * sign * sry,
                            );
                            let l_pt = (cx + nx * sign * lrx, cy + ny * sign * lry);
                            out.push(Ink::Line {
                                from: s_pt,
                                to: l_pt,
                                width: line_w,
                                color: self.color,
                                style: LineStyle::Solid,
                                start_cap: CapStyle::None,
                                end_cap: CapStyle::None,
                                is_marker: false,
                            });
                        }
                    } else if disjoint {
                        let from = if self.ellipse {
                            let scale = 1.0
                                / ((cx - self.source.0) / (sw * 0.5).max(1.0))
                                    .hypot((cy - self.source.1) / (sh * 0.5).max(1.0))
                                    .max(1e-6);
                            (
                                self.source.0 + (cx - self.source.0) * scale,
                                self.source.1 + (cy - self.source.1) * scale,
                            )
                        } else {
                            box_edge_toward(self.source, sw, sh, (cx, cy))
                        };
                        let to = self.edge_point_toward(self.source);
                        out.push(Ink::Line {
                            from,
                            to,
                            width: line_w,
                            color: self.color,
                            style: LineStyle::Solid,
                            start_cap: CapStyle::None,
                            end_cap: CapStyle::None,
                            is_marker: false,
                        });
                    }
                }
            }
        }

        if self.border && self.width > 0 && self.w >= 2.0 && self.h >= 2.0 {
            if self.ellipse {
                out.push(Ink::Ellipse {
                    x: self.x,
                    y: self.y,
                    w: self.w,
                    h: self.h,
                    width: self.width,
                    color: self.color,
                    filled: false,
                    style: LineStyle::Solid,
                    angle: 0.0,
                    is_marker: false,
                });
            } else {
                out.push(Ink::Rect {
                    x: self.x,
                    y: self.y,
                    w: self.w,
                    h: self.h,
                    width: self.width,
                    color: self.color,
                    radius: self.radius,
                    filled: false,
                    style: LineStyle::Solid,
                    angle: 0.0,
                    is_marker: false,
                });
            }
        }
        out
    }

    fn edge_point_toward(&self, target: (f64, f64)) -> (f64, f64) {
        let cx = self.x + self.w / 2.0;
        let cy = self.y + self.h / 2.0;
        let dx = target.0 - cx;
        let dy = target.1 - cy;
        if dx.hypot(dy) < 1e-6 {
            return (cx, cy);
        }
        let hx = (self.w / 2.0).max(1.0);
        let hy = (self.h / 2.0).max(1.0);
        if self.ellipse {
            let scale = 1.0 / (dx / hx).hypot(dy / hy).max(1e-6);
            (cx + dx * scale, cy + dy * scale)
        } else {
            box_edge_toward((cx, cy), self.w, self.h, target)
        }
    }
}

fn box_edge_toward(center: (f64, f64), w: f64, h: f64, target: (f64, f64)) -> (f64, f64) {
    let dx = target.0 - center.0;
    let dy = target.1 - center.1;
    let hx = (w / 2.0).max(1.0);
    let hy = (h / 2.0).max(1.0);
    let tx = if dx.abs() > 1e-6 {
        hx / dx.abs()
    } else {
        f64::MAX
    };
    let ty = if dy.abs() > 1e-6 {
        hy / dy.abs()
    } else {
        f64::MAX
    };
    let t = tx.min(ty).min(1.0);
    (center.0 + dx * t, center.1 + dy * t)
}

pub(crate) fn stroke_unrotated_box(points: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    if points.is_empty() {
        return (0.0, 0.0, 4.0, 4.0);
    }
    let mut x0 = f64::MAX;
    let mut y0 = f64::MAX;
    let mut x1 = f64::MIN;
    let mut y1 = f64::MIN;
    for &(px, py) in points {
        x0 = x0.min(px);
        y0 = y0.min(py);
        x1 = x1.max(px);
        y1 = y1.max(py);
    }
    let mut w = x1 - x0;
    let mut h = y1 - y0;
    if w < 4.0 {
        let cx = (x0 + x1) * 0.5;
        x0 = cx - 2.0;
        w = 4.0;
    }
    if h < 4.0 {
        let cy = (y0 + y1) * 0.5;
        y0 = cy - 2.0;
        h = 4.0;
    }
    (x0, y0, w, h)
}

/// One finalized operation in chronological z-order.
#[derive(Clone, Debug)]
pub enum Op {
    Ink(Ink),
    Erase {
        points: Vec<(f64, f64)>,
        width: usize,
        meta: Option<PendingEraseStroke>,
    },
    EraseRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        angle: f64,
    },
    EraseEllipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        angle: f64,
    },
    Patch {
        x: usize,
        y: usize,
        patch: Arc<Bitmap>,
        source: Option<PendingArea>,
        stroke_meta: Option<PendingStrokePatch>,
    },
    Magnifier {
        patch: (usize, usize, Arc<Bitmap>),
        decorations: Vec<Ink>,
        meta: Option<PendingMagnifier>,
    },
}

/// Host-provided glyph mask rasterizer (font stack lives in the UI layer).
pub trait TextRaster {
    fn set_font_family(&mut self, _family: FontFamily) {}
    fn rasterize(&mut self, text: &str, size: u32) -> Option<(Vec<u8>, usize, usize, i32, i32)>;
    fn text_advance(&mut self, text: &str, size: u32) -> f64 {
        text.chars()
            .map(|c| if c.is_ascii() { 0.56 } else { 1.0 } * f64::from(size.max(10)))
            .sum()
    }
    fn line_step(&mut self, size: u32) -> f64 {
        f64::from(size.max(10)) * 1.25
    }
}

/// Active editable annotation not yet committed back into `ops`.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Shape {
        ink: Ink,
        anchor: (f64, f64),
        drawing: bool,
    },
    Text {
        ink: Ink,
        session: TextSession,
        editing: bool,
    },
    Magnifier(PendingMagnifier),
    Area(PendingArea),
    StrokePatch(PendingStrokePatch),
    EraseStroke(PendingEraseStroke),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StrokeKind {
    Ink,
    Marker,
    Erase,
    Mosaic,
}

struct StrokeInput {
    points: Vec<(f64, f64)>,
    start: (f64, f64),
    kind: StrokeKind,
    width: usize,
    color: u32,
    style: LineStyle,
    square_tip: bool,
    live: bool,
}

/// Convert counter scale `1..=20` to badge radius in image pixels.
pub fn counter_radius_for_scale(scale: usize) -> f64 {
    let s = scale.clamp(MIN_COUNTER_SCALE, MAX_COUNTER_SCALE);
    9.0 + (s - 1) as f64 * 1.5
}

/// Shared annotation editing session for one image of size `dims`.
pub struct Session {
    dims: (usize, usize),
    ink: Bitmap,
    ops: Vec<Op>,
    history: Vec<Vec<Op>>,
    future: Vec<Vec<Op>>,
    pending: Option<Pending>,
    /// Index inside `ops` currently lifted for z-order-preserving re-editing.
    editing_idx: Option<usize>,
    /// True if the lifted `editing_idx` object has been mutated since selection.
    editing_dirty: bool,
    clipboard: Option<Op>,
    stroke: Option<StrokeInput>,
    poly: Option<Vec<(f64, f64)>>,
    poly_press: Option<(f64, f64)>,
    area_wire: Option<AreaWire>,
    gesture: gesture::Gesture,

    // Active tool, deselection state, per-tool color+opacity memory, customizable palette
    tool: Tool,
    tool_active: bool,
    palette: [u32; 20],
    custom_slots: Vec<u32>,
    tool_colors: [ToolColorState; 9],

    // Per-tool wheel-tunable width slots (5 slots everywhere matching Snipaste)
    shape_widths: [usize; 5],
    shape_slot: usize,
    line_widths: [usize; 5],
    line_slot: usize,
    pen_widths: [usize; 5],
    pen_slot: usize,
    marker_widths: [usize; 5],
    marker_slot: usize,
    mosaic_widths: [usize; 5],
    mosaic_slot: usize,
    mag_widths: [usize; 5],
    mag_slot: usize,
    eraser_widths: [usize; 5],
    eraser_slot: usize,

    // Tool 1: Shape
    shape_kind: ShapeKind,
    shape_filled: bool,
    shape_corner_radius: usize,
    shape_line_style: LineStyle,

    // Tool 2: Line / Polyline / Arrow
    arrow_on: bool,
    start_cap: CapStyle,
    end_cap: CapStyle,
    line_style: LineStyle,

    // Tool 3: Pen
    pen_line_style: LineStyle,

    // Tool 4: Marker
    marker_area: BrushArea,

    // Tool 5: Mosaic / Blur (independent effect levels remembered separately)
    mosaic_area: BrushArea,
    mosaic_blur: bool,
    mosaic_strength: usize,
    mosaic_level: usize,
    blur_level: usize,

    // Tool 6: Text
    font_family: FontFamily,
    font_size: u32,
    text_bold: bool,
    text_italic: bool,
    text_outline: bool,
    text_outline_color: Option<u32>,
    text_outline_width: usize,
    text_bg_box: bool,
    text_bg_color: Option<u32>,
    text_bg_alpha: u8,

    // Tool 7: Counter
    counter_style: CounterStyle,
    counter_next: u32,
    counter_scale: usize,
    counter_group: u32,
    next_group_id: u32,

    // Tool 8: Magnifier
    mag_ellipse: bool,
    mag_corner_radius: usize,
    mag_border: bool,
    mag_clear_content: bool,
    mag_smooth: bool,
    mag_zoom: f64,
    mag_connector: MagConnector,

    // Tool 9: Eraser
    eraser_area: BrushArea,

    // Output framing options (`⋮` menu — Snipaste defaults: shadow 32px #808080, border 1px #000000)
    output_shadow_on: bool,
    output_shadow_px: usize,
    output_shadow_color: u32,
    output_border_on: bool,
    output_border_px: usize,
    output_border_color: u32,
}

impl Session {
    pub fn new(dims: (usize, usize)) -> Self {
        let tool_colors = Tool::ALL.map(ToolColorState::default_for);
        Self {
            dims,
            ink: Bitmap::transparent(dims.0, dims.1),
            ops: Vec::new(),
            history: Vec::new(),
            future: Vec::new(),
            pending: None,
            editing_idx: None,
            editing_dirty: false,
            clipboard: None,
            stroke: None,
            poly: None,
            poly_press: None,
            area_wire: None,
            gesture: gesture::Gesture::None,
            tool: Tool::Shape,
            tool_active: true,
            palette: COLORS,
            custom_slots: Vec::new(),
            tool_colors,
            shape_widths: DEFAULT_WIDTHS_5,
            shape_slot: 1,
            line_widths: DEFAULT_WIDTHS_5,
            line_slot: 2,
            pen_widths: DEFAULT_WIDTHS_5,
            pen_slot: 1,
            marker_widths: DEFAULT_BRUSH_WIDTHS_5,
            marker_slot: 0,
            mosaic_widths: DEFAULT_BRUSH_WIDTHS_5,
            mosaic_slot: 0,
            mag_widths: DEFAULT_MAG_WIDTHS,
            mag_slot: 0,
            eraser_widths: DEFAULT_BRUSH_WIDTHS_5,
            eraser_slot: 0,
            shape_kind: ShapeKind::Rect,
            shape_filled: false,
            shape_corner_radius: 0,
            shape_line_style: LineStyle::Solid,
            arrow_on: true,
            start_cap: CapStyle::None,
            end_cap: CapStyle::TaperedArrow,
            line_style: LineStyle::Solid,
            pen_line_style: LineStyle::Solid,
            marker_area: BrushArea::Freehand,
            mosaic_area: BrushArea::Freehand,
            mosaic_blur: false,
            mosaic_strength: 6,
            mosaic_level: 6,
            blur_level: 10,
            font_family: FontFamily::Sans,
            font_size: 20,
            text_bold: false,
            text_italic: false,
            text_outline: false,
            text_outline_color: None,
            text_outline_width: 2,
            text_bg_box: false,
            text_bg_color: None,
            text_bg_alpha: 0xFF,
            counter_style: CounterStyle::Filled,
            counter_next: 1,
            counter_scale: DEFAULT_COUNTER_SCALE,
            counter_group: 0,
            next_group_id: 1,
            mag_ellipse: false,
            mag_corner_radius: 6,
            mag_border: true,
            mag_clear_content: true,
            mag_smooth: true,
            mag_zoom: 2.0,
            mag_connector: MagConnector::LineBox,
            eraser_area: BrushArea::Freehand,
            output_shadow_on: false,
            output_shadow_px: 32,
            output_shadow_color: 0xFF80_8080,
            output_border_on: false,
            output_border_px: 1,
            output_border_color: 0xFF00_0000,
        }
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// Currently active drawing tool (`None` when deselected so Row 2 hides).
    pub fn active_tool(&self) -> Option<Tool> {
        self.tool_active.then_some(self.tool)
    }

    #[cfg(test)]
    pub fn set_tool(&mut self, tool: Tool) {
        self.set_tool_with_base_opt(tool, None);
    }

    /// Switch the active tool while committing any live stroke, polyline, text, or area patch
    /// cleanly against `base` so nothing drawn with the previous tool is lost.
    pub fn set_tool_with_base(&mut self, tool: Tool, base: &Bitmap) {
        self.set_tool_with_base_opt(tool, Some(base));
    }

    fn set_tool_with_base_opt(&mut self, tool: Tool, base: Option<&Bitmap>) {
        self.end_stroke(base);
        self.end_poly();
        self.finalize_with_base_opt(base);
        self.cancel_stroke();
        self.tool = tool;
        self.tool_active = true;
    }

    /// Deselect the active drawing tool (collapses Row 2; existing items stay selectable).
    pub fn deselect_tool(&mut self) {
        self.deselect_tool_with_base_opt(None);
    }

    /// Deselect the active tool while committing any pending Mosaic/Blur/stroke against `base`.
    pub fn deselect_tool_with_base(&mut self, base: &Bitmap) {
        self.deselect_tool_with_base_opt(Some(base));
    }

    fn deselect_tool_with_base_opt(&mut self, base: Option<&Bitmap>) {
        self.end_stroke(base);
        self.end_poly();
        self.finalize_with_base_opt(base);
        self.cancel_stroke();
        self.tool_active = false;
    }

    pub fn shows_brush_ring(&self) -> bool {
        self.tool_active
            && self
                .tool
                .shows_brush_ring(self.marker_area, self.mosaic_area, self.eraser_area)
    }

    pub fn has_selected(&self) -> bool {
        self.pending.is_some()
    }

    // ───────────── Per-Tool Color, Alpha & Customizable Palette ─────────────

    pub fn palette(&self) -> &[u32; 20] {
        &self.palette
    }

    pub fn swap_palette_colors(&mut self, a: usize, b: usize) {
        if a < self.palette.len() && b < self.palette.len() && a != b {
            self.palette.swap(a, b);
        }
    }

    pub fn custom_slots(&self) -> &[u32] {
        &self.custom_slots
    }

    pub fn save_custom_slot(&mut self, color: u32) {
        let rgb = 0xFF00_0000 | (color & 0x00FF_FFFF);
        if let Some(pos) = self.custom_slots.iter().position(|&c| c == rgb) {
            self.custom_slots.remove(pos);
        }
        self.custom_slots.insert(0, rgb);
        if self.custom_slots.len() > MAX_CUSTOM_SLOTS {
            self.custom_slots.truncate(MAX_CUSTOM_SLOTS);
        }
    }

    fn tc(&self) -> ToolColorState {
        self.tool_colors[self.tool.index()]
    }

    fn tc_mut(&mut self) -> &mut ToolColorState {
        &mut self.tool_colors[self.tool.index()]
    }

    pub fn color(&self) -> u32 {
        let tc = self.tc();
        let rgb = if tc.use_custom {
            tc.custom_rgb
        } else {
            self.palette[tc.palette_idx % self.palette.len()]
        } & 0x00FF_FFFF;
        (u32::from(tc.alpha) << 24) | rgb
    }

    pub fn alpha(&self) -> u8 {
        self.tc().alpha
    }

    pub fn set_alpha(&mut self, alpha: u8) {
        let a = alpha.max(MIN_ALPHA);
        for t in Tool::ALL {
            self.tool_colors[t.index()].alpha = a;
        }
        self.recolor_pending();
    }

    pub fn step_alpha(&mut self, delta: i32) {
        let cur = i32::from(self.tc().alpha);
        let next = (cur + delta * 13).clamp(i32::from(MIN_ALPHA), 255) as u8;
        self.set_alpha(next);
    }

    pub fn palette_index(&self) -> Option<usize> {
        let tc = self.tc();
        (!tc.use_custom).then_some(tc.palette_idx % self.palette.len())
    }

    pub fn cycle_color(&mut self) {
        let len = self.palette.len();
        let tc = self.tc_mut();
        tc.use_custom = false;
        tc.palette_idx = (tc.palette_idx + 1) % len;
        self.recolor_pending();
    }

    pub fn pick_color(&mut self, index: usize) {
        let len = self.palette.len();
        let tc = self.tc_mut();
        tc.use_custom = false;
        tc.palette_idx = index % len;
        self.recolor_pending();
    }

    pub fn set_custom_color(&mut self, color: u32) {
        let tc = self.tc_mut();
        tc.custom_rgb = color & 0x00FF_FFFF;
        tc.use_custom = true;
        self.recolor_pending();
    }

    pub fn set_custom_color_rgba(&mut self, argb: u32) {
        let a = ((argb >> 24) as u8).max(MIN_ALPHA);
        let tc = self.tc_mut();
        tc.custom_rgb = argb & 0x00FF_FFFF;
        tc.alpha = a;
        tc.use_custom = true;
        self.recolor_pending();
    }

    // ───────────── Wheel-tunable width slots ─────────────

    pub fn width_slots(&self) -> &[usize] {
        match self.tool {
            Tool::Shape => &self.shape_widths,
            Tool::Line => &self.line_widths,
            Tool::Pen => &self.pen_widths,
            Tool::Marker => &self.marker_widths,
            Tool::Mosaic => &self.mosaic_widths,
            Tool::Magnifier => &self.mag_widths,
            Tool::Eraser => &self.eraser_widths,
            Tool::Text | Tool::Counter => &[],
        }
    }

    pub fn width_slot(&self) -> usize {
        match self.tool {
            Tool::Shape => self.shape_slot,
            Tool::Line => self.line_slot,
            Tool::Pen => self.pen_slot,
            Tool::Marker => self.marker_slot,
            Tool::Mosaic => self.mosaic_slot,
            Tool::Magnifier => self.mag_slot,
            Tool::Eraser => self.eraser_slot,
            Tool::Text | Tool::Counter => 0,
        }
    }

    fn width_slots_mut(&mut self) -> Option<(&mut [usize], &mut usize)> {
        match self.tool {
            Tool::Shape => Some((&mut self.shape_widths, &mut self.shape_slot)),
            Tool::Line => Some((&mut self.line_widths, &mut self.line_slot)),
            Tool::Pen => Some((&mut self.pen_widths, &mut self.pen_slot)),
            Tool::Marker => Some((&mut self.marker_widths, &mut self.marker_slot)),
            Tool::Mosaic => Some((&mut self.mosaic_widths, &mut self.mosaic_slot)),
            Tool::Magnifier => Some((&mut self.mag_widths, &mut self.mag_slot)),
            Tool::Eraser => Some((&mut self.eraser_widths, &mut self.eraser_slot)),
            Tool::Text | Tool::Counter => None,
        }
    }

    pub fn width(&self) -> usize {
        let slots = self.width_slots();
        if slots.is_empty() {
            return match self.tool {
                Tool::Text => self.font_size as usize,
                Tool::Counter => (self.counter_radius() * 2.0).round() as usize,
                _ => 4,
            };
        }
        slots[self.width_slot().min(slots.len() - 1)]
    }

    pub fn select_width_slot(&mut self, slot: usize) {
        match self.tool {
            Tool::Shape => {
                self.shape_filled = false;
                self.sync_pending_shape_style();
            }
            Tool::Marker => self.marker_area = BrushArea::Freehand,
            Tool::Mosaic => self.mosaic_area = BrushArea::Freehand,
            Tool::Eraser => self.eraser_area = BrushArea::Freehand,
            _ => {}
        }
        if let Some((slots, active)) = self.width_slots_mut() {
            *active = slot.min(slots.len() - 1);
            self.reparam_pending_width();
        }
    }

    pub fn step_width_slot(&mut self, delta: i32) {
        if let Some((slots, active)) = self.width_slots_mut() {
            let max = slots.len() as i32 - 1;
            *active = (*active as i32 + delta).clamp(0, max) as usize;
            self.reparam_pending_width();
        }
    }

    pub fn tune_width_slot(&mut self, slot: usize, delta: i32) {
        if delta == 0 {
            return;
        }
        let lo = if self.tool == Tool::Magnifier {
            0
        } else {
            MIN_WIDTH
        };
        if let Some((slots, active)) = self.width_slots_mut() {
            let idx = slot.min(slots.len() - 1);
            *active = idx;
            slots[idx] = step_px(slots[idx], delta, lo, MAX_WIDTH);
            self.reparam_pending_width();
        }
    }

    // ───────────── Per-tool getters & mutators ─────────────

    pub fn shape_kind(&self) -> ShapeKind {
        self.shape_kind
    }

    pub fn set_shape_kind(&mut self, kind: ShapeKind) {
        self.shape_kind = kind;
        self.sync_pending_shape_kind();
    }

    pub fn shape_filled(&self) -> bool {
        self.shape_filled
    }

    pub fn set_shape_filled(&mut self, filled: bool) {
        self.shape_filled = filled;
        self.sync_pending_shape_style();
    }

    pub fn shape_corner_radius(&self) -> usize {
        self.shape_corner_radius
    }

    pub fn shape_line_style(&self) -> LineStyle {
        self.shape_line_style
    }

    pub fn arrow_on(&self) -> bool {
        self.arrow_on
    }

    pub fn set_arrow_on(&mut self, on: bool) {
        self.arrow_on = on;
        if on && self.start_cap == CapStyle::None && self.end_cap == CapStyle::None {
            self.end_cap = CapStyle::TaperedArrow;
        }
        self.sync_pending_line_style();
    }

    #[cfg(test)]
    pub fn start_cap(&self) -> CapStyle {
        self.start_cap
    }

    #[cfg(test)]
    pub fn end_cap(&self) -> CapStyle {
        self.end_cap
    }

    pub fn set_start_cap(&mut self, cap: CapStyle) {
        self.start_cap = cap;
        if self.start_cap != CapStyle::None {
            self.arrow_on = true;
        } else if self.end_cap == CapStyle::None {
            self.arrow_on = false;
        }
        self.sync_pending_line_style();
    }

    pub fn set_end_cap(&mut self, cap: CapStyle) {
        self.end_cap = cap;
        if self.end_cap != CapStyle::None {
            self.arrow_on = true;
        } else if self.start_cap == CapStyle::None {
            self.arrow_on = false;
        }
        self.sync_pending_line_style();
    }

    pub fn step_start_cap(&mut self, delta: i32) {
        let len = CapStyle::ALL.len() as i32;
        let idx = (self.start_cap.index() as i32 + delta).rem_euclid(len) as usize;
        self.set_start_cap(CapStyle::from_index(idx));
    }

    pub fn step_end_cap(&mut self, delta: i32) {
        let len = CapStyle::ALL.len() as i32;
        let idx = (self.end_cap.index() as i32 + delta).rem_euclid(len) as usize;
        self.set_end_cap(CapStyle::from_index(idx));
    }

    pub fn effective_caps(&self) -> (CapStyle, CapStyle) {
        if self.arrow_on {
            (self.start_cap, self.end_cap)
        } else {
            (CapStyle::None, CapStyle::None)
        }
    }

    pub fn line_style(&self) -> LineStyle {
        self.line_style
    }

    pub fn pen_line_style(&self) -> LineStyle {
        self.pen_line_style
    }

    pub fn active_line_style(&self) -> LineStyle {
        match self.tool {
            Tool::Shape => self.shape_line_style,
            Tool::Line => self.line_style,
            Tool::Pen => self.pen_line_style,
            _ => LineStyle::Solid,
        }
    }

    pub fn set_active_line_style(&mut self, style: LineStyle) {
        match self.tool {
            Tool::Shape => {
                self.shape_line_style = style;
                self.sync_pending_shape_style();
            }
            Tool::Line => {
                self.line_style = style;
                self.sync_pending_line_style();
            }
            Tool::Pen => {
                self.pen_line_style = style;
                self.sync_pending_pen_style();
            }
            _ => {}
        }
    }

    pub fn marker_area(&self) -> BrushArea {
        self.marker_area
    }

    pub fn set_marker_area(&mut self, area: BrushArea) {
        self.marker_area = area;
        if let Some(Pending::Shape { ink, .. }) = &mut self.pending {
            match (ink.clone(), area) {
                (
                    Ink::Rect {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        filled,
                        style,
                        angle,
                        is_marker: true,
                        ..
                    },
                    BrushArea::Ellipse,
                ) => {
                    *ink = Ink::Ellipse {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        filled,
                        style,
                        angle,
                        is_marker: true,
                    };
                    self.editing_dirty = true;
                }
                (
                    Ink::Ellipse {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        filled,
                        style,
                        angle,
                        is_marker: true,
                    },
                    BrushArea::Rect,
                ) => {
                    *ink = Ink::Rect {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        radius: 0,
                        filled,
                        style,
                        angle,
                        is_marker: true,
                    };
                    self.editing_dirty = true;
                }
                _ => {}
            }
        }
    }

    pub fn mosaic_area(&self) -> BrushArea {
        self.mosaic_area
    }

    pub fn set_mosaic_area(&mut self, area: BrushArea) {
        self.mosaic_area = area;
        if let Some(Pending::Area(a)) = &mut self.pending {
            if !a.kind.is_erase() && matches!(area, BrushArea::Rect | BrushArea::Ellipse) {
                let ell = area == BrushArea::Ellipse;
                let next = match (a.kind.is_blur(), ell) {
                    (false, false) => AreaWireKind::MosaicRect,
                    (false, true) => AreaWireKind::MosaicEllipse,
                    (true, false) => AreaWireKind::BlurRect,
                    (true, true) => AreaWireKind::BlurEllipse,
                };
                if a.kind != next {
                    a.kind = next;
                    a.patch = None;
                    self.editing_dirty = true;
                }
            }
        }
    }

    pub fn mosaic_blur(&self) -> bool {
        self.mosaic_blur
    }

    pub fn mosaic_strength(&self) -> usize {
        self.mosaic_strength
    }

    pub fn set_mosaic_strength(&mut self, strength: usize) {
        let v = strength.clamp(MIN_STRENGTH, MAX_STRENGTH);
        self.mosaic_strength = v;
        if self.mosaic_blur {
            self.blur_level = v;
        } else {
            self.mosaic_level = v;
        }
        match &mut self.pending {
            Some(Pending::Area(a)) if !a.kind.is_erase() => {
                a.strength = self.mosaic_strength;
                a.patch = None;
                self.editing_dirty = true;
            }
            Some(Pending::StrokePatch(s)) => {
                s.strength = self.mosaic_strength;
                s.patch = None;
                self.editing_dirty = true;
            }
            _ => {}
        }
    }

    pub fn step_mosaic_strength(&mut self, delta: i32) {
        self.set_mosaic_strength((self.mosaic_strength as i32 + delta).max(1) as usize);
    }

    // ───────────── Text Properties ─────────────

    pub fn font_family(&self) -> FontFamily {
        self.font_family
    }

    pub fn set_font_family(&mut self, family: FontFamily, raster: &mut dyn TextRaster) {
        self.font_family = family;
        raster.set_font_family(family);
        if let Some(Pending::Text {
            ink: Ink::Text { font_family, .. },
            ..
        }) = &mut self.pending
        {
            *font_family = family;
            self.editing_dirty = true;
            self.retext(raster);
        }
    }

    pub fn step_font_family(&mut self, delta: i32, raster: &mut dyn TextRaster) {
        let len = FontFamily::ALL.len() as i32;
        let idx = (self.font_family.index() as i32 + delta).rem_euclid(len) as usize;
        self.set_font_family(FontFamily::from_index(idx), raster);
    }

    /// Font scale (`1` = `5px`, `4` = `20px`, matching Snipaste's `cbb_fontScale`).
    pub fn font_scale(&self) -> f32 {
        self.font_size as f32 / 5.0
    }

    pub fn set_font_scale(&mut self, scale: u32, raster: &mut dyn TextRaster) {
        self.set_font_size(scale.saturating_mul(5), raster);
    }

    pub fn font_size(&self) -> u32 {
        self.font_size
    }

    pub fn set_font_size(&mut self, px: u32, raster: &mut dyn TextRaster) {
        self.font_size = px.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if let Some(Pending::Text {
            ink: Ink::Text { size, .. },
            ..
        }) = &mut self.pending
        {
            *size = self.font_size;
            self.editing_dirty = true;
            self.retext(raster);
        }
    }

    pub fn step_font_size(&mut self, delta: i32, raster: &mut dyn TextRaster) {
        let cur = self.font_size as i32;
        let step = if cur >= 48 { 4 } else { 2 };
        let next = (cur + delta * step).clamp(MIN_FONT_SIZE as i32, MAX_FONT_SIZE as i32) as u32;
        self.set_font_size(next, raster);
    }

    pub fn text_bold(&self) -> bool {
        self.text_bold
    }

    pub fn text_italic(&self) -> bool {
        self.text_italic
    }

    pub fn text_outline(&self) -> bool {
        self.text_outline
    }

    pub fn text_outline_color(&self) -> Option<u32> {
        self.text_outline_color
    }

    pub fn text_outline_width(&self) -> usize {
        self.text_outline_width
    }

    pub fn text_bg_box(&self) -> bool {
        self.text_bg_box
    }

    pub fn text_bg_color(&self) -> Option<u32> {
        self.text_bg_color
    }

    pub fn text_bg_alpha(&self) -> u8 {
        self.text_bg_alpha
    }

    pub fn set_text_bg_alpha(&mut self, alpha: u8) {
        self.text_bg_alpha = alpha.clamp(26, 255);
        self.text_bg_box = true;
        self.sync_pending_text_style();
    }

    pub fn toggle_text_bold(&mut self) {
        self.text_bold = !self.text_bold;
        self.sync_pending_text_style();
    }

    pub fn toggle_text_italic(&mut self) {
        self.text_italic = !self.text_italic;
        self.sync_pending_text_style();
    }

    pub fn toggle_text_outline(&mut self) {
        self.text_outline = !self.text_outline;
        self.sync_pending_text_style();
    }

    pub fn set_text_outline_width(&mut self, w: usize) {
        self.text_outline_width = w.clamp(1, 8);
        self.text_outline = true;
        self.sync_pending_text_style();
    }

    pub fn set_text_outline_color(&mut self, color: Option<u32>) {
        self.text_outline_color = color.map(|c| 0xFF00_0000 | (c & 0x00FF_FFFF));
        self.text_outline = true;
        self.sync_pending_text_style();
    }

    pub fn toggle_text_bg_box(&mut self) {
        self.text_bg_box = !self.text_bg_box;
        self.sync_pending_text_style();
    }

    pub fn set_text_bg_color(&mut self, color: Option<u32>) {
        self.text_bg_color = color;
        self.text_bg_box = true;
        self.sync_pending_text_style();
    }

    // ───────────── Counter Properties ─────────────

    pub fn counter_style(&self) -> CounterStyle {
        self.counter_style
    }

    pub fn set_counter_style(&mut self, style: CounterStyle) {
        self.counter_style = style;
        if let Some(Pending::Shape {
            ink: Ink::Counter { style: s, .. },
            ..
        }) = &mut self.pending
        {
            *s = style;
            self.editing_dirty = true;
        }
    }

    pub fn counter_scale(&self) -> usize {
        self.counter_scale
    }

    pub fn counter_radius(&self) -> f64 {
        counter_radius_for_scale(self.counter_scale)
    }

    pub fn set_counter_scale(&mut self, scale: usize, raster: &mut dyn TextRaster) {
        self.counter_scale = scale.clamp(MIN_COUNTER_SCALE, MAX_COUNTER_SCALE);
        let rad = self.counter_radius();
        if let Some(Pending::Shape {
            ink: Ink::Counter {
                radius, scale: sc, ..
            },
            ..
        }) = &mut self.pending
        {
            *radius = rad;
            *sc = self.counter_scale;
            self.editing_dirty = true;
            self.reraster_pending_counter(raster);
        }
    }

    pub fn step_counter_scale(&mut self, delta: i32, raster: &mut dyn TextRaster) {
        let next = (self.counter_scale as i32 + delta)
            .clamp(MIN_COUNTER_SCALE as i32, MAX_COUNTER_SCALE as i32) as usize;
        self.set_counter_scale(next, raster);
    }

    pub fn counter_next(&self) -> u32 {
        self.counter_next
    }

    pub fn set_counter_next(&mut self, next: u32, raster: &mut dyn TextRaster) {
        let val = next.clamp(1, 99);
        if let Some(Pending::Shape {
            ink: Ink::Counter { number, .. },
            ..
        }) = &mut self.pending
        {
            *number = val;
            self.counter_next = (val + 1).min(99);
            self.editing_dirty = true;
            self.reraster_pending_counter(raster);
            return;
        }
        self.counter_next = val;
    }

    pub fn step_counter_next(&mut self, delta: i32, raster: &mut dyn TextRaster) {
        if let Some(Pending::Shape {
            ink: Ink::Counter { number, .. },
            ..
        }) = &mut self.pending
        {
            *number = (*number as i32 + delta).clamp(1, 99) as u32;
            self.counter_next = (*number + 1).min(99);
            self.editing_dirty = true;
            self.reraster_pending_counter(raster);
            return;
        }
        self.counter_next = (self.counter_next as i32 + delta).clamp(1, 99) as u32;
    }

    // ───────────── Magnifier Properties ─────────────

    pub fn mag_ellipse(&self) -> bool {
        self.mag_ellipse
    }

    pub fn set_mag_ellipse(&mut self, ellipse: bool) {
        self.mag_ellipse = ellipse;
        if let Some(Pending::Magnifier(m)) = &mut self.pending {
            m.ellipse = ellipse;
            m.patch = None;
            self.editing_dirty = true;
        }
    }

    pub fn mag_corner_radius(&self) -> usize {
        self.mag_corner_radius
    }

    pub fn mag_border(&self) -> bool {
        self.mag_border
    }

    pub fn set_mag_border(&mut self, border: bool) {
        self.mag_border = border;
        if let Some(Pending::Magnifier(m)) = &mut self.pending {
            m.border = border;
            self.editing_dirty = true;
        }
    }

    pub fn mag_clear_content(&self) -> bool {
        self.mag_clear_content
    }

    pub fn toggle_mag_clear_content(&mut self) {
        self.mag_clear_content = !self.mag_clear_content;
        if let Some(Pending::Magnifier(m)) = &mut self.pending {
            m.clear_content = self.mag_clear_content;
            m.patch = None;
            self.editing_dirty = true;
        }
    }

    pub fn mag_smooth(&self) -> bool {
        self.mag_smooth
    }

    pub fn toggle_mag_smooth(&mut self) {
        self.mag_smooth = !self.mag_smooth;
        if let Some(Pending::Magnifier(m)) = &mut self.pending {
            m.smooth = self.mag_smooth;
            m.patch = None;
            self.editing_dirty = true;
        }
    }

    pub fn mag_zoom(&self) -> f64 {
        self.mag_zoom
    }

    pub fn set_mag_zoom(&mut self, zoom: f64) {
        let snapped = (zoom * 100.0).round() / 100.0;
        let next = snapped.clamp(MIN_ZOOM, MAX_ZOOM);
        self.mag_zoom = next;
        if let Some(Pending::Magnifier(m)) = &mut self.pending {
            if !m.drawing && (m.zoom - next).abs() > 1e-6 {
                // Keep source region dimensions and lens center fixed while scaling lens size.
                let sw = (m.w / m.zoom.max(1.0)).max(2.0);
                let sh = (m.h / m.zoom.max(1.0)).max(2.0);
                let lcx = m.x + m.w / 2.0;
                let lcy = m.y + m.h / 2.0;
                m.zoom = next;
                m.w = (sw * next).max(4.0);
                m.h = (sh * next).max(4.0);
                m.x = lcx - m.w / 2.0;
                m.y = lcy - m.h / 2.0;
                m.patch = None;
                self.editing_dirty = true;
            } else {
                m.zoom = next;
            }
        }
    }

    pub fn step_mag_zoom(&mut self, delta: i32) {
        self.set_mag_zoom(self.mag_zoom + f64::from(delta) * 0.10);
    }

    pub fn mag_connector(&self) -> MagConnector {
        self.mag_connector
    }

    pub fn set_mag_connector(&mut self, conn: MagConnector) {
        self.mag_connector = conn;
        if let Some(Pending::Magnifier(m)) = &mut self.pending {
            m.connector = self.mag_connector;
            self.editing_dirty = true;
        }
    }

    pub fn step_mag_connector(&mut self, delta: i32) {
        self.set_mag_connector(self.mag_connector.step(delta));
    }

    pub fn eraser_area(&self) -> BrushArea {
        self.eraser_area
    }

    pub fn set_eraser_area(&mut self, area: BrushArea) {
        self.eraser_area = area;
        if let Some(Pending::Area(a)) = &mut self.pending {
            if a.kind.is_erase() && matches!(area, BrushArea::Rect | BrushArea::Ellipse) {
                let next = if area == BrushArea::Ellipse {
                    AreaWireKind::EraseEllipse
                } else {
                    AreaWireKind::EraseRect
                };
                if a.kind != next {
                    a.kind = next;
                    self.editing_dirty = true;
                }
            }
        }
    }

    // ───────────── Output Options (`⋮` Shadow & Border) ─────────────

    pub fn output_shadow_on(&self) -> bool {
        self.output_shadow_on
    }

    pub fn output_shadow_px(&self) -> usize {
        self.output_shadow_px
    }

    pub fn output_shadow_color(&self) -> u32 {
        self.output_shadow_color
    }

    pub fn toggle_output_shadow(&mut self) {
        self.output_shadow_on = !self.output_shadow_on;
    }

    pub fn set_output_shadow_px(&mut self, px: usize) {
        self.output_shadow_px = px.clamp(2, 64);
        self.output_shadow_on = true;
    }

    pub fn set_output_shadow_color(&mut self, color: u32) {
        self.output_shadow_color = 0xFF00_0000 | (color & 0x00FF_FFFF);
        self.output_shadow_on = true;
    }

    pub fn step_output_shadow_px(&mut self, delta: i32) {
        self.set_output_shadow_px((self.output_shadow_px as i32 + delta * 2).max(2) as usize);
    }

    pub fn output_border_on(&self) -> bool {
        self.output_border_on
    }

    pub fn output_border_px(&self) -> usize {
        self.output_border_px
    }

    pub fn output_border_color(&self) -> u32 {
        self.output_border_color
    }

    pub fn toggle_output_border(&mut self) {
        self.output_border_on = !self.output_border_on;
    }

    pub fn set_output_border_px(&mut self, px: usize) {
        self.output_border_px = px.clamp(1, 32);
        self.output_border_on = true;
    }

    pub fn set_output_border_color(&mut self, color: u32) {
        self.output_border_color = 0xFF00_0000 | (color & 0x00FF_FFFF);
        self.output_border_on = true;
    }

    pub fn step_output_border_px(&mut self, delta: i32) {
        self.set_output_border_px((self.output_border_px as i32 + delta).max(1) as usize);
    }

    pub fn output_frame(&self) -> OutputFrame {
        OutputFrame {
            border: self
                .output_border_on
                .then_some((self.output_border_px, self.output_border_color)),
            shadow: self
                .output_shadow_on
                .then_some((self.output_shadow_px, self.output_shadow_color)),
        }
    }

    // ───────────── Unified Keyboard / Wheel Shortcuts ─────────────

    pub fn param_step_text(&mut self, step: i32, raster: &mut dyn TextRaster) {
        if step == 0 {
            return;
        }
        match self.tool {
            Tool::Text => self.step_font_size(step, raster),
            Tool::Counter => self.step_counter_next(step, raster),
            Tool::Magnifier => self.step_mag_zoom(step),
            Tool::Mosaic if self.mosaic_area != BrushArea::Freehand => {
                self.step_mosaic_strength(step);
            }
            _ => {
                let slot = self.width_slot();
                self.tune_width_slot(slot, step);
            }
        }
    }

    pub fn secondary_step(&mut self, step: i32, raster: &mut dyn TextRaster) {
        if step == 0 {
            return;
        }
        match self.tool {
            Tool::Counter => self.step_counter_scale(step, raster),
            Tool::Mosaic if self.mosaic_area == BrushArea::Freehand => {
                self.step_mosaic_strength(step);
            }
            Tool::Text => self.step_font_size(step, raster),
            _ => self.step_width_slot(step),
        }
    }

    pub fn cycle_sub_mode(&mut self) -> bool {
        match self.tool {
            Tool::Shape => {
                self.set_shape_kind(self.shape_kind.toggled());
                true
            }
            Tool::Line => {
                self.set_arrow_on(!self.arrow_on);
                true
            }
            Tool::Marker => {
                self.set_marker_area(self.marker_area.next());
                true
            }
            Tool::Mosaic => {
                self.set_mosaic_area(self.mosaic_area.next());
                true
            }
            Tool::Counter => {
                let next = match self.counter_style {
                    CounterStyle::Filled => CounterStyle::DoubleRing,
                    CounterStyle::DoubleRing => CounterStyle::Outline,
                    CounterStyle::Outline => CounterStyle::Filled,
                };
                self.set_counter_style(next);
                true
            }
            Tool::Magnifier => {
                self.set_mag_ellipse(!self.mag_ellipse);
                true
            }
            Tool::Eraser => {
                self.set_eraser_area(self.eraser_area.next());
                true
            }
            Tool::Pen | Tool::Text => false,
        }
    }

    pub fn toggle_fill_or_border(&mut self) -> bool {
        match self.tool {
            Tool::Shape => {
                self.set_shape_filled(!self.shape_filled);
                true
            }
            Tool::Magnifier => {
                self.set_mag_border(!self.mag_border);
                true
            }
            _ => false,
        }
    }

    pub fn step_line_or_connector(&mut self, delta: i32) -> bool {
        let step_style = |cur: LineStyle| -> LineStyle {
            let len = LineStyle::ALL.len() as i32;
            LineStyle::from_index((cur.index() as i32 + delta).rem_euclid(len) as usize)
        };
        match self.tool {
            Tool::Shape => {
                self.shape_line_style = step_style(self.shape_line_style);
                self.sync_pending_shape_style();
                true
            }
            Tool::Line => {
                self.line_style = step_style(self.line_style);
                self.sync_pending_line_style();
                true
            }
            Tool::Pen => {
                self.pen_line_style = step_style(self.pen_line_style);
                self.sync_pending_pen_style();
                true
            }
            Tool::Magnifier => {
                self.step_mag_connector(delta);
                true
            }
            _ => false,
        }
    }

    pub fn set_corner_radius(&mut self, rad: usize) -> bool {
        let clamped = rad.clamp(MIN_CORNER_RADIUS, MAX_CORNER_RADIUS);
        match self.tool {
            Tool::Shape if self.shape_kind == ShapeKind::Rect => {
                self.shape_corner_radius = clamped;
                self.sync_pending_shape_style();
                true
            }
            Tool::Magnifier if !self.mag_ellipse => {
                self.mag_corner_radius = clamped;
                if let Some(Pending::Magnifier(m)) = &mut self.pending {
                    m.radius = self.mag_corner_radius;
                    m.patch = None;
                    self.editing_dirty = true;
                }
                true
            }
            _ => false,
        }
    }

    pub fn active_corner_radius(&self) -> usize {
        match self.tool {
            Tool::Magnifier => self.mag_corner_radius,
            _ => self.shape_corner_radius,
        }
    }

    pub fn step_corner_radius(&mut self, delta: i32) -> bool {
        let next = (self.active_corner_radius() as i32 + delta * 2)
            .clamp(MIN_CORNER_RADIUS as i32, MAX_CORNER_RADIUS as i32) as usize;
        self.set_corner_radius(next)
    }

    pub fn cycle_corner_radius(&mut self, reverse: bool) -> bool {
        const PRESETS: [usize; 5] = [0, 6, 12, 20, 32];
        let next_preset = |cur: usize| -> usize {
            if reverse {
                PRESETS
                    .iter()
                    .rev()
                    .copied()
                    .find(|&p| p < cur)
                    .unwrap_or(*PRESETS.last().unwrap())
            } else {
                PRESETS.iter().copied().find(|&p| p > cur).unwrap_or(0)
            }
        };
        match self.tool {
            Tool::Shape if self.shape_kind == ShapeKind::Rect => {
                self.shape_corner_radius = next_preset(self.shape_corner_radius);
                self.sync_pending_shape_style();
                true
            }
            Tool::Magnifier if !self.mag_ellipse => {
                self.mag_corner_radius = next_preset(self.mag_corner_radius);
                if let Some(Pending::Magnifier(m)) = &mut self.pending {
                    m.radius = self.mag_corner_radius;
                    m.patch = None;
                    self.editing_dirty = true;
                }
                true
            }
            _ => false,
        }
    }

    pub fn toggle_mosaic_blur(&mut self) -> bool {
        if self.tool != Tool::Mosaic {
            return false;
        }
        self.mosaic_blur = !self.mosaic_blur;
        self.mosaic_strength = if self.mosaic_blur {
            self.blur_level
        } else {
            self.mosaic_level
        };
        match &mut self.pending {
            Some(Pending::Area(a)) if !a.kind.is_erase() => {
                a.kind = match (self.mosaic_blur, a.kind.is_ellipse()) {
                    (false, false) => AreaWireKind::MosaicRect,
                    (false, true) => AreaWireKind::MosaicEllipse,
                    (true, false) => AreaWireKind::BlurRect,
                    (true, true) => AreaWireKind::BlurEllipse,
                };
                a.strength = self.mosaic_strength;
                a.patch = None;
                self.editing_dirty = true;
            }
            Some(Pending::StrokePatch(s)) => {
                s.blur = self.mosaic_blur;
                s.strength = self.mosaic_strength;
                s.patch = None;
                self.editing_dirty = true;
            }
            _ => {}
        }
        true
    }

    // ───────────── Re-editing, Clipboard, Nudge, Scale & Clear ─────────────

    /// Delete the currently selected pending annotation (`Delete` / `Backspace`).
    #[cfg(test)]
    pub fn delete_selected(&mut self) -> bool {
        self.delete_selected_with_base_opt(None)
    }

    /// Delete the selected annotation, auto-renumbering subsequent Counters in the same group.
    pub fn delete_selected_with_base_and_raster(
        &mut self,
        base: &Bitmap,
        raster: &mut dyn TextRaster,
    ) -> bool {
        if matches!(
            self.pending.as_ref(),
            Some(Pending::Shape {
                ink: Ink::Counter { .. },
                ..
            })
        ) {
            return self.delete_selected_counter_and_renumber(Some(base), raster);
        }
        self.delete_selected_with_base_opt(Some(base))
    }

    pub(crate) fn delete_selected_with_base_opt(&mut self, base: Option<&Bitmap>) -> bool {
        if self.pending.is_none() {
            return false;
        }
        self.save_snapshot();
        let lifted = self.editing_idx.take();
        if let Some(idx) = lifted {
            if idx < self.ops.len() {
                self.ops.remove(idx);
            }
        }
        if let Some(Pending::Shape {
            ink: Ink::Counter { number, .. },
            ..
        }) = self.pending.take()
        {
            if lifted.is_none() && self.counter_next == number + 1 {
                self.counter_next = number;
            }
        }
        self.editing_dirty = false;
        self.rebuild_ink_with_base(base);
        true
    }

    /// Remove the selected Counter badge and decrement subsequent counters in the same group by 1.
    pub fn delete_selected_counter_and_renumber(
        &mut self,
        base: Option<&Bitmap>,
        raster: &mut dyn TextRaster,
    ) -> bool {
        let (del_num, grp) = match self.pending.as_ref() {
            Some(Pending::Shape {
                ink: Ink::Counter { number, group, .. },
                ..
            }) => (*number, *group),
            _ => return false,
        };
        self.save_snapshot();
        let lifted = self.editing_idx.take();
        self.pending = None;
        self.editing_dirty = false;
        let start_idx = if let Some(idx) = lifted {
            if idx < self.ops.len() {
                self.ops.remove(idx);
            }
            idx
        } else {
            self.ops.len()
        };
        for op in self.ops.iter_mut().skip(start_idx) {
            if let Op::Ink(Ink::Counter {
                group: g,
                number: n,
                radius: r,
                label_cov: lc,
                label_w: lwi,
                label_h: lhi,
                ..
            }) = op
            {
                if *g == grp && *n > del_num {
                    *n = (*n - 1).max(1);
                    let (c, w, h) = rasterize_counter_label(*n, *r, raster);
                    *lc = Arc::new(c);
                    *lwi = w;
                    *lhi = h;
                }
            }
        }
        let max_grp = self
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::Ink(Ink::Counter { group, number, .. }) if *group == grp => Some(*number),
                _ => None,
            })
            .max();
        self.counter_group = grp;
        self.counter_next = max_grp.map_or(1, |n| (n + 1).min(99));
        self.rebuild_ink_with_base(base);
        true
    }

    /// Store the currently selected annotation into the session clipboard.
    pub fn yank_selected(&mut self, base: &Bitmap) -> bool {
        let Some(op) = self.pending_to_op(Some(base)) else {
            return false;
        };
        self.clipboard = Some(op);
        true
    }

    /// Paste a cloned copy of the session clipboard annotation offset by `(+14, +14)`.
    pub fn paste_selected(&mut self, base: &Bitmap) -> bool {
        let Some(mut op) = self.clipboard.clone() else {
            return false;
        };
        self.finalize_with_base_opt(Some(base));
        translate_op(&mut op, 14.0, 14.0, base, &self.ink);
        self.clipboard = Some(op.clone());
        self.save_snapshot();
        self.ops.push(op);
        let idx = self.ops.len() - 1;
        self.lift_op_with_base(idx, Some(base));
        self.rebuild_ink_with_base(Some(base));
        true
    }

    /// Nudge the currently selected annotation by `(dx, dy)` image pixels (`Arrow` / `Shift+Arrow`).
    pub fn nudge_selected(&mut self, dx: f64, dy: f64, base: &Bitmap) -> bool {
        let Some(pending) = &mut self.pending else {
            return false;
        };
        match pending {
            Pending::Shape { ink, .. } => ink.translate(dx, dy),
            Pending::Text { ink, session, .. } => {
                ink.translate(dx, dy);
                session.anchor.0 += dx;
                session.anchor.1 += dy;
            }
            Pending::Magnifier(m) => {
                m.x += dx;
                m.y += dy;
                m.source_custom = m.boxes_separated();
                m.patch = None;
            }
            Pending::Area(a) => {
                a.x += dx;
                a.y += dy;
                a.patch = None;
            }
            Pending::StrokePatch(s) => {
                s.x += dx;
                s.y += dy;
                s.patch = None;
            }
            Pending::EraseStroke(e) => {
                e.x += dx;
                e.y += dy;
            }
        }
        self.refresh_magnifier(base);
        self.editing_dirty = true;
        true
    }

    /// Scale the currently selected annotation symmetrically around its center (`Shift+Wheel` / `+/-`).
    pub fn scale_selected(
        &mut self,
        steps: i32,
        raster: &mut dyn TextRaster,
        base: &Bitmap,
    ) -> bool {
        if steps == 0 {
            return false;
        }
        let factor = if steps > 0 { 1.08_f64 } else { 1.0 / 1.08_f64 }.powi(steps.abs());
        let Some(pending) = &mut self.pending else {
            return false;
        };
        match pending {
            Pending::Shape {
                ink: Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. },
                ..
            } => {
                let (cx, cy) = (*x + *w / 2.0, *y + *h / 2.0);
                *w = (*w * factor).clamp(4.0, 8192.0);
                *h = (*h * factor).clamp(4.0, 8192.0);
                *x = cx - *w / 2.0;
                *y = cy - *h / 2.0;
            }
            Pending::Shape {
                ink: Ink::Counter { .. },
                ..
            } => {
                self.step_counter_scale(steps, raster);
                return true;
            }
            Pending::Text { .. } => {
                self.step_font_size(steps, raster);
                return true;
            }
            Pending::Magnifier(m) => {
                let (cx, cy) = (m.x + m.w / 2.0, m.y + m.h / 2.0);
                m.w = (m.w * factor).clamp(16.0, 4096.0);
                m.h = (m.h * factor).clamp(16.0, 4096.0);
                m.x = cx - m.w / 2.0;
                m.y = cy - m.h / 2.0;
                m.patch = None;
            }
            Pending::Shape {
                ink: Ink::Line { from, to, .. },
                ..
            } => {
                let (cx, cy) = ((from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5);
                *from = (cx + (from.0 - cx) * factor, cy + (from.1 - cy) * factor);
                *to = (cx + (to.0 - cx) * factor, cy + (to.1 - cy) * factor);
            }
            Pending::Shape {
                ink: Ink::Stroke { points, .. },
                ..
            } => {
                let (bx, by, bw, bh) = stroke_unrotated_box(points);
                let (cx, cy) = (bx + bw * 0.5, by + bh * 0.5);
                for p in points.iter_mut() {
                    p.0 = cx + (p.0 - cx) * factor;
                    p.1 = cy + (p.1 - cy) * factor;
                }
            }
            Pending::Area(a) => {
                let (cx, cy) = (a.x + a.w / 2.0, a.y + a.h / 2.0);
                a.w = (a.w * factor).clamp(4.0, 8192.0);
                a.h = (a.h * factor).clamp(4.0, 8192.0);
                a.x = cx - a.w / 2.0;
                a.y = cy - a.h / 2.0;
                a.patch = None;
            }
            Pending::StrokePatch(s) => {
                let (cx, cy) = (s.x + s.w / 2.0, s.y + s.h / 2.0);
                s.w = (s.w * factor).clamp(4.0, 8192.0);
                s.h = (s.h * factor).clamp(4.0, 8192.0);
                s.x = cx - s.w / 2.0;
                s.y = cy - s.h / 2.0;
                s.patch = None;
            }
            Pending::EraseStroke(e) => {
                let (cx, cy) = (e.x + e.w / 2.0, e.y + e.h / 2.0);
                e.w = (e.w * factor).clamp(4.0, 8192.0);
                e.h = (e.h * factor).clamp(4.0, 8192.0);
                e.x = cx - e.w / 2.0;
                e.y = cy - e.h / 2.0;
            }
            _ => return false,
        }
        self.refresh_magnifier(base);
        self.editing_dirty = true;
        true
    }

    /// Clear all annotations (`Ctrl+Shift+Z`, undoable via `Ctrl+Z`).
    pub fn clear_all(&mut self) -> bool {
        if self.ops.is_empty()
            && self.pending.is_none()
            && self.stroke.is_none()
            && self.poly.is_none()
        {
            return false;
        }
        self.save_snapshot();
        self.cancel_stroke();
        self.pending = None;
        self.editing_idx = None;
        self.editing_dirty = false;
        self.ops.clear();
        self.counter_next = 1;
        self.ink = Bitmap::transparent(self.dims.0, self.dims.1);
        true
    }

    // ───────────── Session Layers, Composite & Flatten ─────────────

    /// Compute the live composited preview patch for any active freehand Mosaic/Blur stroke,
    /// area rubber-band drag, pending Magnifier, or pending Area over `base + self.ink`.
    pub fn pending_magnifier_patch(&self, base: &Bitmap) -> Option<(usize, usize, Arc<Bitmap>)> {
        if let Some(stroke) = &self.stroke {
            if stroke.kind == StrokeKind::Mosaic && stroke.live && !stroke.points.is_empty() {
                let meta = PendingStrokePatch::from_points(
                    stroke.points.clone(),
                    stroke.width,
                    self.mosaic_blur,
                    self.mosaic_strength,
                );
                return compute_stroke_patch(base, &self.ink, &meta)
                    .map(|(x, y, bmp)| (x, y, Arc::new(bmp)));
            }
        }
        if let Some((kind, anchor, now)) = self.area_wire {
            let x = anchor.0.min(now.0);
            let y = anchor.1.min(now.1);
            let w = (now.0 - anchor.0).abs();
            let h = (now.1 - anchor.1).abs();
            if w >= 2.0 && h >= 2.0 {
                let temp = PendingArea {
                    kind,
                    x,
                    y,
                    w,
                    h,
                    angle: 0.0,
                    strength: self.mosaic_strength,
                    patch: None,
                };
                return compute_area_patch(base, &self.ink, &temp);
            }
        }
        match self.pending.as_ref()? {
            Pending::Magnifier(m) => {
                if m.drawing {
                    None
                } else {
                    m.patch
                        .clone()
                        .or_else(|| compute_magnifier_patch(base, &self.ink, m))
                }
            }
            Pending::Area(a) => a
                .patch
                .clone()
                .or_else(|| compute_area_patch(base, &self.ink, a)),
            Pending::StrokePatch(s) => s.patch.clone().or_else(|| {
                compute_stroke_patch(base, &self.ink, s).map(|(x, y, bmp)| (x, y, Arc::new(bmp)))
            }),
            _ => None,
        }
    }

    /// Live clean-base patch covering the active Magnifier source region while `clear_content` is ON.
    pub fn pending_source_clear_patch(&self, base: &Bitmap) -> Option<(usize, usize, Bitmap)> {
        let Pending::Magnifier(m) = self.pending.as_ref()? else {
            return None;
        };
        if !m.clear_content {
            return None;
        }
        let (sx, sy, sw, sh) = m.source_box();
        if sw < 1.0 || sh < 1.0 {
            return None;
        }
        pikna_raster::masked_patch_box(
            base,
            (sx, sy, sw, sh),
            PatchEffect::Mosaic(1),
            m.ellipse,
            0.0,
        )
    }

    /// Dashed `1px` black/white selection box for the active Magnifier source region when no solid
    /// source border is drawn (concentric before pulling apart, or in `LineOnly`/`LineDot` modes).
    pub fn pending_magnifier_source_outline(&self) -> Option<(f64, f64, f64, f64, bool)> {
        let Pending::Magnifier(m) = self.pending.as_ref()? else {
            return None;
        };
        if m.drawing {
            return None;
        }
        let (sx, sy, sw, sh) = m.source_box();
        let need_dashed = !m.boxes_separated()
            || matches!(m.connector, MagConnector::LineOnly | MagConnector::LineDot);
        need_dashed.then_some((sx, sy, sw, sh, m.ellipse))
    }

    /// Live `Multiply`-composited preview bitmap for an active Marker annotation.
    pub fn pending_marker_scratch(&self, base: &Bitmap) -> Option<(i32, i32, Bitmap)> {
        let Pending::Shape { ink, .. } = self.pending.as_ref()? else {
            return None;
        };
        if !ink.is_marker() {
            return None;
        }
        render_marker_multiply_roi(base, &self.ink, ink)
    }

    /// True if the active pending annotation is a Text box (for Snipaste corner badge chrome).
    pub fn is_text_pending(&self) -> bool {
        matches!(self.pending, Some(Pending::Text { .. }))
    }

    /// Recompute cached pending magnifier, area, or freehand mosaic/blur patch against `base + self.ink`.
    pub fn refresh_magnifier(&mut self, base: &Bitmap) {
        match &mut self.pending {
            Some(Pending::Magnifier(m)) if !m.drawing && m.patch.is_none() => {
                m.patch = compute_magnifier_patch(base, &self.ink, m);
            }
            Some(Pending::Area(a)) if !a.kind.is_erase() && a.patch.is_none() => {
                a.patch = compute_area_patch(base, &self.ink, a);
            }
            Some(Pending::StrokePatch(s)) if s.patch.is_none() => {
                s.patch = compute_stroke_patch(base, &self.ink, s)
                    .map(|(x, y, bmp)| (x, y, Arc::new(bmp)));
            }
            _ => {}
        }
    }

    /// Non-consuming snapshot of the fully composited image (with optional forced drop shadow for `Ctrl+Click`).
    #[cfg(test)]
    pub fn render_composite(&self, base: &Bitmap) -> Bitmap {
        self.render_composite_with_shadow(base, false)
    }

    pub fn render_composite_with_shadow(&self, base: &Bitmap, force_shadow: bool) -> Bitmap {
        // `self.ink` holds all committed patches, magnifiers, strokes, shapes, text, and erasers
        // in chronological z-order. Only composite any active pending item on top.
        let mut ink = self.ink.clone();
        if let Some((cx, cy, cpatch)) = self.pending_source_clear_patch(base) {
            if let Some(Pending::Magnifier(m)) = &self.pending {
                m.clear_source_on_ink(&mut ink);
            }
            let _ = (cx, cy, cpatch);
        }
        if let Some((px, py, p)) = self.pending_magnifier_patch(base) {
            blit_over_offset(&mut ink, px as i32, py as i32, &p);
        }
        if let Some((ox, oy, mscratch)) = self.pending_marker_scratch(base) {
            blit_over_offset(&mut ink, ox, oy, &mscratch);
        }
        if let Some((ox, oy, scratch)) = self.pending_scratch() {
            blit_over_offset(&mut ink, ox, oy, &scratch);
        }
        if let Some(Pending::EraseStroke(e)) = &self.pending {
            let pts = e.world_points();
            for pair in pts.windows(2) {
                pikna_raster::erase_line(&mut ink, pair[0], pair[1], e.width);
            }
            if pts.len() == 1 {
                pikna_raster::erase_line(&mut ink, pts[0], pts[0], e.width);
            }
        }
        let has_ink = ink.px.iter().any(|&p| p >> 24 != 0);
        let ink_ref = has_ink.then_some((0, 0, &ink));
        let mut frame = self.output_frame();
        if force_shadow && frame.shadow.is_none() {
            frame.shadow = Some((self.output_shadow_px, self.output_shadow_color));
        }
        pikna_raster::annotate_sheet_framed(base, &[], ink_ref, frame)
    }

    #[cfg(test)]
    pub fn flatten(&mut self) -> Option<Flattened> {
        self.flatten_with_shadow(false)
    }

    pub fn flatten_with_shadow(&mut self, force_shadow: bool) -> Option<Flattened> {
        self.end_stroke_without_base();
        self.finalize();
        if self.is_empty() {
            return None;
        }
        let (w, h) = (self.ink.w, self.ink.h);
        let mut x0 = w;
        let mut y0 = h;
        let mut x1 = 0usize;
        let mut y1 = 0usize;
        for y in 0..h {
            for x in 0..w {
                if self.ink.px[y * w + x] >> 24 != 0 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        let ink = if x1 > x0 && y1 > y0 {
            let (cw, ch) = (x1 - x0, y1 - y0);
            let mut px = vec![0u32; cw * ch];
            for y in 0..ch {
                let src = (y0 + y) * w + x0;
                px[y * cw..y * cw + cw].copy_from_slice(&self.ink.px[src..src + cw]);
            }
            Some((
                x0 as i32,
                y0 as i32,
                Bitmap {
                    w: cw,
                    h: ch,
                    px,
                    opaque: false,
                },
            ))
        } else {
            None
        };
        let mut frame = self.output_frame();
        if force_shadow && frame.shadow.is_none() {
            frame.shadow = Some((self.output_shadow_px, self.output_shadow_color));
        }
        self.ops.clear();
        self.history.clear();
        self.future.clear();
        self.pending = None;
        self.editing_idx = None;
        self.editing_dirty = false;
        self.output_shadow_on = false;
        self.output_border_on = false;
        self.ink = Bitmap::transparent(self.dims.0, self.dims.1);
        Some(Flattened {
            patches: Vec::new(),
            ink,
            frame,
            scene: None,
            clear_existing: false,
        })
    }

    pub fn text_caret_hint(&self) -> Option<(f64, f64)> {
        let Pending::Text {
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
        } = self.pending.as_ref()?
        else {
            return None;
        };
        let (rx, ry) = session.caret_rel(*size);
        let px = session.anchor.0 + rx;
        let py = session.anchor.1 + ry;
        if angle.abs() >= 1e-4 {
            let tw = (*w as f64).max(f64::from(*size) * 0.6);
            let th = (*h as f64).max(f64::from(*size) * 1.25);
            let cx = *x as f64 + tw / 2.0;
            let cy = *y as f64 + th / 2.0;
            return Some(geometry::rotate_pt(px, py, cx, cy, *angle));
        }
        Some((px, py))
    }

    fn params(&self) -> (u32, usize) {
        (self.color(), self.width())
    }

    pub fn can_undo(&self) -> bool {
        self.pending.is_some() || !self.history.is_empty() || !self.ops.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
            && self.pending.is_none()
            && self.stroke.is_none()
            && self.poly.is_none()
            && self.output_frame().is_empty()
    }

    pub fn ink_layer(&self) -> &Bitmap {
        &self.ink
    }

    /// All committed pixel patches (skipping any `editing_idx` currently lifted).
    #[cfg(test)]
    pub fn patches(&self) -> impl Iterator<Item = (usize, usize, &Bitmap)> {
        let skip = self.editing_idx;
        self.ops.iter().enumerate().filter_map(move |(i, op)| {
            if Some(i) == skip {
                return None;
            }
            match op {
                Op::Patch { x, y, patch, .. } => Some((*x, *y, patch.as_ref())),
                Op::Magnifier {
                    patch: (x, y, bmp), ..
                } => Some((*x, *y, bmp.as_ref())),
                _ => None,
            }
        })
    }

    /// Save current `ops` into undo history before mutating `ops`.
    fn save_snapshot(&mut self) {
        self.future.clear();
        self.history.push(self.ops.clone());
        if self.history.len() > MAX_HISTORY {
            self.history.remove(0);
        }
    }

    #[cfg(test)]
    pub fn undo(&mut self) -> bool {
        self.undo_with_base(None)
    }

    /// Re-edit helper: re-rasterizes any decoded text/counter ops missing glyph masks.
    pub fn undo_with_base_and_raster(
        &mut self,
        base: Option<&Bitmap>,
        raster: &mut dyn TextRaster,
    ) -> bool {
        let ok = self.undo_with_base(base);
        if ok {
            self.reraster_missing_glyphs(raster);
            self.rebuild_ink_with_base(base);
        }
        ok
    }

    pub fn redo_with_base_and_raster(
        &mut self,
        base: Option<&Bitmap>,
        raster: &mut dyn TextRaster,
    ) -> bool {
        let ok = self.redo_with_base(base);
        if ok {
            self.reraster_missing_glyphs(raster);
            self.rebuild_ink_with_base(base);
        }
        ok
    }

    /// Undo the active pending edit or most recent history entry, preserving a redo entry
    /// for cancelled pending items so `Ctrl+Y` restores them losslessly.
    pub fn undo_with_base(&mut self, base: Option<&Bitmap>) -> bool {
        self.cancel_stroke();
        if self.pending.is_some() {
            // If an existing item is lifted with no unsaved pending edits and history exists,
            // undo the last committed history snapshot directly (e.g. counter group renumbering).
            if self.editing_idx.is_some() && !self.editing_dirty && !self.history.is_empty() {
                self.pending = None;
                self.editing_idx = None;
                self.editing_dirty = false;
            } else {
                let pending_op = self.pending_to_op(base);
                let pending = self.pending.take().unwrap();
                let lifted = self.editing_idx.take();
                let dirty = self.editing_dirty;
                self.editing_dirty = false;
                if let Some(idx) = lifted {
                    if dirty {
                        if let Some(op) = pending_op {
                            let mut next = self.ops.clone();
                            if idx < next.len() {
                                next[idx] = op;
                            }
                            self.future.push(next);
                        }
                    }
                    self.rebuild_ink_with_base(base);
                    return true;
                }
                if let Some(op) = pending_op {
                    let mut next = self.ops.clone();
                    next.push(op);
                    self.future.push(next);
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
        }
        let Some(prev) = self.history.pop() else {
            return false;
        };
        let cur = std::mem::replace(&mut self.ops, prev);
        self.future.push(cur);
        self.sync_counter_next_from_ops();
        self.rebuild_ink_with_base(base);
        true
    }

    /// Redo the next history snapshot and rebuild overlapping patches against `base`.
    pub fn redo_with_base(&mut self, base: Option<&Bitmap>) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        self.cancel_stroke();
        self.pending = None;
        self.editing_idx = None;
        self.editing_dirty = false;
        let cur = std::mem::replace(&mut self.ops, next);
        self.history.push(cur);
        self.sync_counter_next_from_ops();
        self.rebuild_ink_with_base(base);
        true
    }

    fn sync_counter_next_from_ops(&mut self) {
        let max_n = self
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::Ink(Ink::Counter { number, .. }) => Some(*number),
                _ => None,
            })
            .max();
        self.counter_next = max_n.map_or(1, |n| (n + 1).min(99));
    }

    pub fn finalize(&mut self) {
        self.finalize_with_base_opt(None);
    }

    pub fn finalize_with_base(&mut self, base: &Bitmap) {
        self.refresh_magnifier(base);
        self.finalize_with_base_opt(Some(base));
    }

    pub(crate) fn finalize_with_base_opt(&mut self, base: Option<&Bitmap>) {
        self.end_poly();
        if self.pending.is_none() {
            return;
        }
        let lifted = self.editing_idx.take();
        let dirty = self.editing_dirty;
        self.editing_dirty = false;

        let new_op = self.pending_to_op(base);
        self.pending = None;

        match (lifted, new_op) {
            (Some(idx), Some(op)) => {
                if dirty {
                    self.save_snapshot();
                    if idx < self.ops.len() {
                        self.ops[idx] = op;
                    } else {
                        self.ops.push(op);
                    }
                }
                self.rebuild_ink_with_base(base);
            }
            (Some(idx), None) => {
                self.save_snapshot();
                if idx < self.ops.len() {
                    self.ops.remove(idx);
                }
                self.rebuild_ink_with_base(base);
            }
            (None, Some(op)) => {
                self.push_op_with_base(op, base);
            }
            (None, None) => {}
        }
    }

    fn pending_to_op(&self, base: Option<&Bitmap>) -> Option<Op> {
        let pending = self.pending.as_ref()?;
        match pending {
            Pending::Shape { ink, .. } => Some(Op::Ink(ink.clone())),
            Pending::Text { ink, session, .. } => {
                if session.empty() {
                    None
                } else {
                    Some(Op::Ink(ink.clone()))
                }
            }
            Pending::Magnifier(m) => {
                if m.drawing {
                    return None;
                }
                let mut m = m.clone();
                if m.patch.is_none() {
                    if let Some(b) = base {
                        m.patch = compute_magnifier_patch(b, &self.ink, &m);
                    }
                }
                let patch = m.patch.clone()?;
                let decorations = m.decorations();
                Some(Op::Magnifier {
                    patch,
                    decorations,
                    meta: Some(m),
                })
            }
            Pending::Area(a) => {
                if a.kind.is_erase() {
                    if a.kind.is_ellipse() {
                        Some(Op::EraseEllipse {
                            x: a.x,
                            y: a.y,
                            w: a.w,
                            h: a.h,
                            angle: a.angle,
                        })
                    } else {
                        Some(Op::EraseRect {
                            x: a.x,
                            y: a.y,
                            w: a.w,
                            h: a.h,
                            angle: a.angle,
                        })
                    }
                } else {
                    let (px, py, patch) = a
                        .patch
                        .clone()
                        .or_else(|| base.and_then(|b| compute_area_patch(b, &self.ink, a)))?;
                    let mut saved = a.clone();
                    saved.patch = None;
                    Some(Op::Patch {
                        x: px,
                        y: py,
                        patch,
                        source: Some(saved),
                        stroke_meta: None,
                    })
                }
            }
            Pending::StrokePatch(s) => {
                let (px, py, patch) = s.patch.clone().or_else(|| {
                    base.and_then(|b| {
                        compute_stroke_patch(b, &self.ink, s)
                            .map(|(x, y, bmp)| (x, y, Arc::new(bmp)))
                    })
                })?;
                let mut saved = s.clone();
                saved.patch = None;
                Some(Op::Patch {
                    x: px,
                    y: py,
                    patch,
                    source: None,
                    stroke_meta: Some(saved),
                })
            }
            Pending::EraseStroke(e) => Some(Op::Erase {
                points: e.world_points(),
                width: e.width,
                meta: Some(e.clone()),
            }),
        }
    }

    /// Lift `ops[idx]` into `pending` (keeping `editing_idx = Some(idx)` so z-order stays intact)
    /// and sync active toolbar controls to match the selected annotation.
    pub(crate) fn lift_op_with_base(&mut self, idx: usize, base: Option<&Bitmap>) {
        if idx >= self.ops.len() {
            return;
        }
        let op = self.ops[idx].clone();
        self.editing_idx = Some(idx);
        self.editing_dirty = false;
        self.tool_active = true;
        match op {
            Op::Ink(ink) => {
                self.sync_controls_from_ink(&ink);
                match ink {
                    Ink::Text {
                        ref text, anchor, ..
                    } => {
                        let session = TextSession::from_existing(anchor, text);
                        self.pending = Some(Pending::Text {
                            ink,
                            session,
                            editing: false,
                        });
                    }
                    other => {
                        let anchor = match &other {
                            Ink::Line { from, .. } => *from,
                            Ink::Rect { x, y, .. } | Ink::Ellipse { x, y, .. } => (*x, *y),
                            Ink::Counter { cx, cy, .. } => (*cx, *cy),
                            _ => (0.0, 0.0),
                        };
                        self.pending = Some(Pending::Shape {
                            ink: other,
                            anchor,
                            drawing: false,
                        });
                    }
                }
            }
            Op::EraseRect {
                x, y, w, h, angle, ..
            } => {
                self.tool = Tool::Eraser;
                self.eraser_area = BrushArea::Rect;
                self.pending = Some(Pending::Area(PendingArea {
                    kind: AreaWireKind::EraseRect,
                    x,
                    y,
                    w,
                    h,
                    angle,
                    strength: 1,
                    patch: None,
                }));
            }
            Op::EraseEllipse {
                x, y, w, h, angle, ..
            } => {
                self.tool = Tool::Eraser;
                self.eraser_area = BrushArea::Ellipse;
                self.pending = Some(Pending::Area(PendingArea {
                    kind: AreaWireKind::EraseEllipse,
                    x,
                    y,
                    w,
                    h,
                    angle,
                    strength: 1,
                    patch: None,
                }));
            }
            Op::Erase {
                points,
                width,
                meta,
            } => {
                self.tool = Tool::Eraser;
                self.eraser_area = BrushArea::Freehand;
                self.eraser_widths[self.eraser_slot] = width;
                let es = meta.unwrap_or_else(|| PendingEraseStroke::from_points(points, width));
                self.pending = Some(Pending::EraseStroke(es));
            }
            Op::Patch {
                source: Some(src), ..
            } => {
                self.tool = Tool::Mosaic;
                self.mosaic_blur = src.kind.is_blur();
                self.mosaic_strength = src.strength;
                self.mosaic_area = if src.kind.is_ellipse() {
                    BrushArea::Ellipse
                } else {
                    BrushArea::Rect
                };
                self.pending = Some(Pending::Area(src));
            }
            Op::Patch {
                stroke_meta: Some(sm),
                ..
            } => {
                self.tool = Tool::Mosaic;
                self.mosaic_area = BrushArea::Freehand;
                self.mosaic_blur = sm.blur;
                self.mosaic_strength = sm.strength;
                self.mosaic_widths[self.mosaic_slot] = sm.width;
                self.pending = Some(Pending::StrokePatch(sm));
            }
            Op::Magnifier {
                meta: Some(mut m), ..
            } => {
                self.tool = Tool::Magnifier;
                self.mag_ellipse = m.ellipse;
                self.mag_corner_radius = m.radius;
                self.mag_border = m.border;
                self.mag_clear_content = m.clear_content;
                self.mag_smooth = m.smooth;
                self.mag_zoom = m.zoom;
                self.mag_connector = m.connector;
                self.set_custom_color_rgba(m.color);
                m.drawing = false;
                self.pending = Some(Pending::Magnifier(m));
            }
            _ => {
                self.editing_idx = None;
                return;
            }
        }
        self.rebuild_ink_with_base(base);
        if let Some(b) = base {
            self.refresh_magnifier(b);
        }
    }

    fn sync_controls_from_ink(&mut self, ink: &Ink) {
        match ink {
            Ink::Rect {
                width,
                color,
                radius,
                filled,
                style,
                is_marker,
                ..
            } => {
                if *is_marker {
                    self.tool = Tool::Marker;
                    self.marker_area = BrushArea::Rect;
                    self.marker_widths[self.marker_slot] = *width;
                } else {
                    self.tool = Tool::Shape;
                    self.shape_kind = ShapeKind::Rect;
                    self.shape_corner_radius = *radius;
                    self.shape_filled = *filled;
                    self.shape_line_style = *style;
                    self.shape_widths[self.shape_slot] = *width;
                }
                self.set_color_from_argb(*color);
            }
            Ink::Ellipse {
                width,
                color,
                filled,
                style,
                is_marker,
                ..
            } => {
                if *is_marker {
                    self.tool = Tool::Marker;
                    self.marker_area = BrushArea::Ellipse;
                    self.marker_widths[self.marker_slot] = *width;
                } else {
                    self.tool = Tool::Shape;
                    self.shape_kind = ShapeKind::Ellipse;
                    self.shape_filled = *filled;
                    self.shape_line_style = *style;
                    self.shape_widths[self.shape_slot] = *width;
                }
                self.set_color_from_argb(*color);
            }
            Ink::Line {
                width,
                color,
                style,
                start_cap,
                end_cap,
                is_marker,
                ..
            } => {
                if *is_marker {
                    self.tool = Tool::Marker;
                    self.marker_area = BrushArea::Freehand;
                    self.marker_widths[self.marker_slot] = *width;
                } else {
                    self.tool = Tool::Line;
                    self.line_style = *style;
                    self.start_cap = *start_cap;
                    self.end_cap = *end_cap;
                    self.arrow_on = *start_cap != CapStyle::None || *end_cap != CapStyle::None;
                    self.line_widths[self.line_slot] = *width;
                }
                self.set_color_from_argb(*color);
            }
            Ink::Stroke {
                width,
                color,
                style,
                start_cap,
                end_cap,
                is_polyline,
                is_marker,
                ..
            } => {
                if *is_polyline {
                    self.tool = Tool::Line;
                    self.line_style = *style;
                    self.start_cap = *start_cap;
                    self.end_cap = *end_cap;
                    self.arrow_on = *start_cap != CapStyle::None || *end_cap != CapStyle::None;
                    self.line_widths[self.line_slot] = *width;
                } else if *is_marker {
                    self.tool = Tool::Marker;
                    self.marker_area = BrushArea::Freehand;
                    self.marker_widths[self.marker_slot] = *width;
                } else {
                    self.tool = Tool::Pen;
                    self.pen_line_style = *style;
                    self.pen_widths[self.pen_slot] = *width;
                }
                self.set_color_from_argb(*color);
            }
            Ink::Text {
                color,
                outline,
                outline_color,
                outline_width,
                bg_box,
                bg_color,
                bg_alpha,
                bold,
                italic,
                size,
                font_family,
                ..
            } => {
                self.tool = Tool::Text;
                self.font_size = *size;
                self.font_family = *font_family;
                self.text_bold = *bold;
                self.text_italic = *italic;
                self.text_outline = *outline;
                self.text_outline_color = *outline_color;
                self.text_outline_width = *outline_width;
                self.text_bg_box = *bg_box;
                self.text_bg_color = *bg_color;
                self.text_bg_alpha = *bg_alpha;
                self.set_color_from_argb(*color);
            }
            Ink::Counter {
                scale,
                color,
                style,
                group,
                number,
                ..
            } => {
                self.tool = Tool::Counter;
                self.counter_style = *style;
                self.counter_scale = *scale;
                self.counter_group = *group;
                self.counter_next = (*number + 1).min(99);
                self.set_color_from_argb(*color);
            }
        }
    }

    fn set_color_from_argb(&mut self, argb: u32) {
        let rgb = argb & 0x00FF_FFFF;
        let a = ((argb >> 24) as u8).max(MIN_ALPHA);
        if let Some(idx) = self.palette.iter().position(|&p| (p & 0x00FF_FFFF) == rgb) {
            let tc = self.tc_mut();
            tc.use_custom = false;
            tc.palette_idx = idx;
            tc.alpha = a;
        } else {
            let tc = self.tc_mut();
            tc.use_custom = true;
            tc.custom_rgb = rgb;
            tc.alpha = a;
        }
    }

    fn push_op(&mut self, op: Op) {
        self.push_op_with_base(op, None);
    }

    fn push_op_with_base(&mut self, op: Op, base: Option<&Bitmap>) {
        self.save_snapshot();
        Self::apply_ink_op(&mut self.ink, &op, base);
        self.ops.push(op);
        if self.ops.len() > MAX_OPS {
            self.ops.remove(0);
            self.rebuild_ink_with_base(base);
        }
    }

    fn apply_ink_op(ink: &mut Bitmap, op: &Op, base: Option<&Bitmap>) {
        match op {
            Op::Ink(obj) => {
                if obj.is_marker() {
                    if let Some(b) = base {
                        if let Some((ox, oy, roi)) = render_marker_multiply_roi(b, ink, obj) {
                            blit_over_offset(ink, ox, oy, &roi);
                            return;
                        }
                    }
                    // Fallback when no base bitmap is available (headless unit tests): translucent ink.
                    let mut ann = obj.as_annotation();
                    match &mut ann {
                        Annotation::StyledPath { color, .. }
                        | Annotation::StyledRect { color, .. }
                        | Annotation::StyledEllipse { color, .. }
                            if (*color >> 24) == 0xFF =>
                        {
                            *color = (0x80u32 << 24) | (*color & 0x00FF_FFFF);
                        }
                        _ => {}
                    }
                    ink.draw_annotation(&ann);
                } else {
                    ink.draw_annotation(&obj.as_annotation());
                }
            }
            Op::Erase { points, width, .. } => {
                for pair in points.windows(2) {
                    pikna_raster::erase_line(ink, pair[0], pair[1], *width);
                }
                if points.len() == 1 {
                    pikna_raster::erase_line(ink, points[0], points[0], *width);
                }
            }
            Op::EraseRect {
                x, y, w, h, angle, ..
            } => pikna_raster::erase_rect_rotated(ink, *x, *y, *w, *h, *angle),
            Op::EraseEllipse {
                x, y, w, h, angle, ..
            } => pikna_raster::erase_ellipse_rotated(ink, *x, *y, *w, *h, *angle),
            Op::Patch { x, y, patch, .. } => {
                blit_over_offset(ink, *x as i32, *y as i32, patch);
            }
            Op::Magnifier {
                patch: (x, y, bmp),
                decorations,
                meta,
            } => {
                if let Some(m) = meta {
                    m.clear_source_on_ink(ink);
                }
                blit_over_offset(ink, *x as i32, *y as i32, bmp);
                for dec in decorations {
                    ink.draw_annotation(&dec.as_annotation());
                }
            }
        }
    }

    fn rebuild_ink(&mut self) {
        self.rebuild_ink_with_base(None);
    }

    /// Rebuild `self.ink` chronologically across all committed ops (skipping any lifted
    /// `editing_idx`). When `base` is provided, area/stroke patches and magnifiers are
    /// recomputed cleanly over `base + earlier ink` so z-order edits remain accurate.
    pub(crate) fn rebuild_ink_with_base(&mut self, base: Option<&Bitmap>) {
        let skip = self.editing_idx;
        let mut ink = Bitmap::transparent(self.dims.0, self.dims.1);
        for (i, op) in self.ops.iter_mut().enumerate() {
            if Some(i) == skip {
                continue;
            }
            if let Some(b) = base {
                match op {
                    Op::Patch {
                        x,
                        y,
                        patch,
                        source: Some(src),
                        ..
                    } => {
                        let (ax, ay, aw, ah) =
                            geometry::rotated_aabb(src.x, src.y, src.w, src.h, src.angle);
                        let pad = if src.kind.is_blur() {
                            src.strength as isize * 4 + 8
                        } else {
                            12
                        };
                        let roi = (
                            ax.floor() as isize - pad,
                            ay.floor() as isize - pad,
                            aw.ceil() as isize + pad * 2,
                            ah.ceil() as isize + pad * 2,
                        );
                        let blended = composite_roi(b, &ink, roi);
                        if let Some((nx, ny, np)) =
                            src.recompute_patch(blended.as_ref().unwrap_or(b))
                        {
                            *x = nx;
                            *y = ny;
                            *patch = np;
                        }
                    }
                    Op::Patch {
                        x,
                        y,
                        patch,
                        stroke_meta: Some(sm),
                        ..
                    } => {
                        if let Some((nx, ny, np)) = compute_stroke_patch(b, &ink, sm) {
                            *x = nx;
                            *y = ny;
                            *patch = Arc::new(np);
                        }
                    }
                    Op::Magnifier {
                        patch,
                        meta: Some(m),
                        ..
                    } => {
                        if let Some(np) = compute_magnifier_patch(b, &ink, m) {
                            *patch = np.clone();
                            m.patch = Some(np);
                        }
                    }
                    _ => {}
                }
            }
            Self::apply_ink_op(&mut ink, op, base);
        }
        self.ink = ink;
    }

    fn cancel_stroke(&mut self) {
        let dirty = self
            .stroke
            .as_ref()
            .is_some_and(|s| s.kind == StrokeKind::Erase);
        self.stroke = None;
        self.poly = None;
        self.area_wire = None;
        if dirty {
            self.rebuild_ink();
        }
    }

    fn sync_pending_shape_kind(&mut self) {
        let kind = self.shape_kind;
        let radius = self.shape_corner_radius;
        if let Some(Pending::Shape { ink, .. }) = &mut self.pending {
            match (ink.clone(), kind) {
                (
                    Ink::Rect {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        filled,
                        style,
                        angle,
                        is_marker,
                        ..
                    },
                    ShapeKind::Ellipse,
                ) => {
                    *ink = Ink::Ellipse {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        filled,
                        style,
                        angle,
                        is_marker,
                    };
                    self.editing_dirty = true;
                }
                (
                    Ink::Ellipse {
                        x,
                        y,
                        w,
                        h,
                        width,
                        color,
                        filled,
                        style,
                        angle,
                        is_marker,
                    },
                    ShapeKind::Rect,
                ) => {
                    *ink = Ink::Rect {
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
                        is_marker,
                    };
                    self.editing_dirty = true;
                }
                _ => {}
            }
        }
    }

    fn sync_pending_shape_style(&mut self) {
        let filled = self.shape_filled;
        let radius = self.shape_corner_radius;
        let style = self.shape_line_style;
        if let Some(Pending::Shape { ink, .. }) = &mut self.pending {
            match ink {
                Ink::Rect {
                    radius: r,
                    filled: f,
                    style: s,
                    ..
                } => {
                    *r = radius;
                    *f = filled;
                    *s = style;
                    self.editing_dirty = true;
                }
                Ink::Ellipse {
                    filled: f,
                    style: s,
                    ..
                } => {
                    *f = filled;
                    *s = style;
                    self.editing_dirty = true;
                }
                _ => {}
            }
        }
    }

    fn sync_pending_line_style(&mut self) {
        let (sc, ec) = self.effective_caps();
        let style = self.line_style;
        if let Some(Pending::Shape {
            ink:
                Ink::Line {
                    style: s,
                    start_cap,
                    end_cap,
                    ..
                }
                | Ink::Stroke {
                    style: s,
                    start_cap,
                    end_cap,
                    is_polyline: true,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            *s = style;
            *start_cap = sc;
            *end_cap = ec;
            self.editing_dirty = true;
        }
    }

    fn sync_pending_pen_style(&mut self) {
        let style = self.pen_line_style;
        if let Some(Pending::Shape {
            ink:
                Ink::Stroke {
                    style: s,
                    is_polyline: false,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            *s = style;
            self.editing_dirty = true;
        }
    }

    fn sync_pending_text_style(&mut self) {
        let (bold, italic, outline, outline_color, outline_width, bg_box, bg_color, bg_alpha) = (
            self.text_bold,
            self.text_italic,
            self.text_outline,
            self.text_outline_color,
            self.text_outline_width,
            self.text_bg_box,
            self.text_bg_color,
            self.text_bg_alpha,
        );
        if let Some(Pending::Text {
            ink:
                Ink::Text {
                    bold: b,
                    italic: i,
                    outline: o,
                    outline_color: oc,
                    outline_width: ow,
                    bg_box: bg,
                    bg_color: bgc,
                    bg_alpha: bga,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            *b = bold;
            *i = italic;
            *o = outline;
            *oc = outline_color;
            *ow = outline_width;
            *bg = bg_box;
            *bgc = bg_color;
            *bga = bg_alpha;
            self.editing_dirty = true;
        }
    }

    fn reparam_pending_width(&mut self) {
        let width = self.width();
        match &mut self.pending {
            Some(Pending::Shape { ink, .. }) => match ink {
                Ink::Stroke { width: w, .. }
                | Ink::Line { width: w, .. }
                | Ink::Rect { width: w, .. }
                | Ink::Ellipse { width: w, .. } => {
                    *w = width;
                    self.editing_dirty = true;
                }
                Ink::Text { .. } | Ink::Counter { .. } => {}
            },
            Some(Pending::Magnifier(m)) => {
                m.width = width;
                self.editing_dirty = true;
            }
            Some(Pending::StrokePatch(s)) => {
                s.width = width;
                s.patch = None;
                self.editing_dirty = true;
            }
            Some(Pending::EraseStroke(e)) => {
                e.width = width;
                self.editing_dirty = true;
            }
            _ => {}
        }
    }

    /// Snipaste-style compact `13×13` blue corner badges around a selected Counter circle.
    /// `Restart` (`↻`) is shown only when `number > 1`.
    pub fn selected_counter_buttons(
        &self,
        view_ox: f64,
        view_oy: f64,
        zoom: f64,
        _canvas_h: f64,
    ) -> Option<Vec<CounterBtnRect>> {
        let Pending::Shape {
            ink:
                Ink::Counter {
                    cx,
                    cy,
                    radius,
                    number,
                    ..
                },
            ..
        } = self.pending.as_ref()?
        else {
            return None;
        };
        let scx = view_ox + *cx * zoom;
        let scy = view_oy + *cy * zoom;
        let sr = (*radius * zoom).max(10.0);
        let btn = 13i32;
        let half = btn / 2;
        let bx0 = (scx - sr).round() as i32;
        let by0 = (scy - sr).round() as i32;
        let bx1 = (scx + sr).round() as i32;
        let by1 = (scy + sr).round() as i32;
        let left_cx = bx0 - 2;
        let right_cx = bx1 + 2;
        let inc_cy = by0 - 2;
        let dec_cy = (inc_cy + btn + 2).max(((by0 + by1) / 2).max(inc_cy + 14));
        let mut out = vec![
            (CounterBtn::Inc, (left_cx - half, inc_cy - half, btn, btn)),
            (CounterBtn::Dec, (left_cx - half, dec_cy - half, btn, btn)),
            (
                CounterBtn::Delete,
                (right_cx - half, inc_cy - half, btn, btn),
            ),
        ];
        if *number > 1 {
            let rst_cy = (by1 + 2).max(dec_cy + btn + 2);
            out.push((
                CounterBtn::Restart,
                (left_cx - half, rst_cy - half, btn, btn),
            ));
        }
        Some(out)
    }

    /// Shift the selected counter (and subsequent counters in the same group) by `delta`,
    /// recording the whole renumbering inside one atomic undo snapshot.
    pub fn adjust_selected_counter(&mut self, delta: i32, raster: &mut dyn TextRaster) -> bool {
        let (old_n, grp) = match self.pending.as_ref() {
            Some(Pending::Shape {
                ink: Ink::Counter { number, group, .. },
                ..
            }) => (*number, *group),
            _ => return false,
        };
        let new_n = (old_n as i32 + delta).clamp(1, 99) as u32;
        if new_n == old_n {
            return false;
        }
        let actual_delta = new_n as i32 - old_n as i32;
        let start_idx = self.ensure_pending_counter_in_ops();
        self.save_snapshot();
        let mut max_n = new_n;
        if let Some(Pending::Shape {
            ink:
                Ink::Counter {
                    number,
                    radius,
                    label_cov,
                    label_w,
                    label_h,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            *number = new_n;
            let (cov, lw, lh) = rasterize_counter_label(new_n, *radius, raster);
            *label_cov = Arc::new(cov);
            *label_w = lw;
            *label_h = lh;
            if let Some(Op::Ink(Ink::Counter {
                number: op_n,
                label_cov: op_lc,
                label_w: op_lw,
                label_h: op_lh,
                ..
            })) = self.ops.get_mut(start_idx)
            {
                *op_n = new_n;
                *op_lc = label_cov.clone();
                *op_lw = lw;
                *op_lh = lh;
            }
        }
        self.editing_dirty = false;
        for (i, op) in self.ops.iter_mut().enumerate() {
            if i <= start_idx {
                continue;
            }
            if let Op::Ink(Ink::Counter {
                group: g,
                number: n,
                radius: r,
                label_cov: lc,
                label_w: lwi,
                label_h: lhi,
                ..
            }) = op
            {
                if *g == grp {
                    let nn = (*n as i32 + actual_delta).clamp(1, 99) as u32;
                    if nn != *n {
                        *n = nn;
                        let (c, w, h) = rasterize_counter_label(nn, *r, raster);
                        *lc = Arc::new(c);
                        *lwi = w;
                        *lhi = h;
                    }
                    max_n = max_n.max(*n);
                }
            }
        }
        self.rebuild_ink();
        self.counter_group = grp;
        self.counter_next = (max_n + 1).min(99);
        true
    }

    /// Start a new counter group from `1` at the selected badge and renumber subsequent
    /// badges from the old group into the new group (`2, 3, ...`) in one atomic undo snapshot.
    pub fn restart_selected_counter_group(&mut self, raster: &mut dyn TextRaster) -> bool {
        let old_group = match self.pending.as_ref() {
            Some(Pending::Shape {
                ink: Ink::Counter { group, .. },
                ..
            }) => *group,
            _ => return false,
        };
        let new_group = self.next_group_id;
        let start_idx = self.ensure_pending_counter_in_ops();
        self.save_snapshot();
        self.next_group_id = self.next_group_id.saturating_add(1).min(127);
        if let Some(Pending::Shape {
            ink:
                Ink::Counter {
                    number,
                    group,
                    radius,
                    label_cov,
                    label_w,
                    label_h,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            *group = new_group;
            *number = 1;
            let (cov, lw, lh) = rasterize_counter_label(1, *radius, raster);
            *label_cov = Arc::new(cov);
            *label_w = lw;
            *label_h = lh;
            if let Some(Op::Ink(Ink::Counter {
                group: op_g,
                number: op_n,
                label_cov: op_lc,
                label_w: op_lw,
                label_h: op_lh,
                ..
            })) = self.ops.get_mut(start_idx)
            {
                *op_g = new_group;
                *op_n = 1;
                *op_lc = label_cov.clone();
                *op_lw = lw;
                *op_lh = lh;
            }
        }
        self.editing_dirty = false;
        let mut seq = 2u32;
        for (i, op) in self.ops.iter_mut().enumerate() {
            if i <= start_idx {
                continue;
            }
            if let Op::Ink(Ink::Counter {
                group: g,
                number: n,
                radius: r,
                label_cov: lc,
                label_w: lwi,
                label_h: lhi,
                ..
            }) = op
            {
                if *g == old_group {
                    *g = new_group;
                    *n = seq.min(99);
                    let (c, w, h) = rasterize_counter_label(*n, *r, raster);
                    *lc = Arc::new(c);
                    *lwi = w;
                    *lhi = h;
                    seq = (seq + 1).min(99);
                }
            }
        }
        self.rebuild_ink();
        self.counter_group = new_group;
        self.counter_next = seq.min(99);
        true
    }

    /// Ensure a newly placed pending counter is materialized in `self.ops` before an atomic
    /// group-renumbering snapshot.
    fn ensure_pending_counter_in_ops(&mut self) -> usize {
        if let Some(idx) = self.editing_idx {
            return idx;
        }
        if let Some(Pending::Shape { ink, .. }) = self.pending.as_ref() {
            let idx = self.ops.len();
            self.ops.push(Op::Ink(ink.clone()));
            self.editing_idx = Some(idx);
            idx
        } else {
            self.ops.len()
        }
    }

    /// Rotation angle and center `(cx, cy)` of the active text editing box.
    pub fn text_box_transform(&self) -> Option<((f64, f64), f64)> {
        let Pending::Text {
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
            editing: true,
            ..
        } = self.pending.as_ref()?
        else {
            return None;
        };
        let tw = (*w as f64).max(f64::from(*size) * 0.6);
        let th = (*h as f64).max(f64::from(*size) * 1.25);
        Some(((*x as f64 + tw / 2.0, *y as f64 + th / 2.0), *angle))
    }

    /// Live styled polyline preview bitmap (including active dash pattern & arrow caps).
    pub fn live_polyline_scratch(&self, cursor_img: (f64, f64)) -> Option<(i32, i32, Bitmap)> {
        let poly = self.poly.as_ref()?;
        if poly.is_empty() {
            return None;
        }
        let mut pts = poly.clone();
        if pts
            .last()
            .is_none_or(|&p| (p.0 - cursor_img.0).hypot(p.1 - cursor_img.1) > 1.0)
        {
            pts.push(cursor_img);
        }
        let (color, width) = self.params();
        let (start_cap, end_cap) = self.effective_caps();
        let ink = Ink::Stroke {
            points: pts,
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
        gesture::render_scratch_pub(&[ink])
    }

    /// Joined non-empty text across all text annotations (for Pin's `Copy annotation text`).
    pub fn annotation_text(&self) -> Option<String> {
        let mut out = Vec::new();
        for (i, op) in self.ops.iter().enumerate() {
            if Some(i) == self.editing_idx {
                continue;
            }
            if let Op::Ink(Ink::Text { text, .. }) = op {
                if !text.trim().is_empty() {
                    out.push(text.clone());
                }
            }
        }
        if let Some(Pending::Text {
            ink: Ink::Text { text, .. },
            ..
        }) = &self.pending
        {
            if !text.trim().is_empty() {
                out.push(text.clone());
            }
        }
        (!out.is_empty()).then(|| out.join("\n"))
    }

    fn reraster_pending_counter(&mut self, raster: &mut dyn TextRaster) {
        if let Some(Pending::Shape {
            ink:
                Ink::Counter {
                    radius,
                    number,
                    label_cov,
                    label_w,
                    label_h,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            let (cov, w, h) = rasterize_counter_label(*number, *radius, raster);
            *label_cov = Arc::new(cov);
            *label_w = w;
            *label_h = h;
        }
    }
}

fn translate_op(op: &mut Op, dx: f64, dy: f64, base: &Bitmap, ink: &Bitmap) {
    match op {
        Op::Ink(ink) => ink.translate(dx, dy),
        Op::Erase {
            points,
            width: _,
            meta,
        } => {
            if let Some(m) = meta {
                m.x += dx;
                m.y += dy;
                *points = m.world_points();
            } else {
                for p in points {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
        }
        Op::EraseRect { x, y, .. } | Op::EraseEllipse { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        Op::Patch {
            x,
            y,
            patch,
            source,
            stroke_meta,
        } => {
            if let Some(src) = source {
                src.x += dx;
                src.y += dy;
                src.patch = None;
                if let Some((nx, ny, np)) = compute_area_patch(base, ink, src) {
                    *x = nx;
                    *y = ny;
                    *patch = np;
                }
            } else if let Some(sm) = stroke_meta {
                sm.x += dx;
                sm.y += dy;
                sm.patch = None;
                if let Some((nx, ny, np)) = compute_stroke_patch(base, ink, sm) {
                    *x = nx;
                    *y = ny;
                    *patch = Arc::new(np);
                }
            }
        }
        Op::Magnifier {
            patch,
            decorations,
            meta,
        } => {
            if let Some(m) = meta {
                m.x += dx;
                m.y += dy;
                m.source.0 += dx;
                m.source.1 += dy;
                m.patch = compute_magnifier_patch(base, ink, m);
                if let Some(p) = m.patch.clone() {
                    *patch = p;
                }
                *decorations = m.decorations();
            }
        }
    }
}

pub(crate) fn compute_area_patch(
    base: &Bitmap,
    ink: &Bitmap,
    a: &PendingArea,
) -> Option<(usize, usize, Arc<Bitmap>)> {
    if a.kind.is_erase() {
        return pikna_raster::masked_patch_box(
            base,
            (a.x, a.y, a.w, a.h),
            PatchEffect::Mosaic(1),
            a.kind.is_ellipse(),
            a.angle,
        )
        .map(|(x, y, bmp)| (x, y, Arc::new(bmp)));
    }
    let (ax, ay, aw, ah) = geometry::rotated_aabb(a.x, a.y, a.w, a.h, a.angle);
    let pad = if a.kind.is_blur() {
        a.strength as isize * 4 + 8
    } else {
        12
    };
    let roi = (
        ax.floor() as isize - pad,
        ay.floor() as isize - pad,
        aw.ceil() as isize + pad * 2,
        ah.ceil() as isize + pad * 2,
    );
    let blended = composite_roi(base, ink, roi);
    a.recompute_patch(blended.as_ref().unwrap_or(base))
}

pub(crate) fn compute_magnifier_patch(
    base: &Bitmap,
    ink: &Bitmap,
    m: &PendingMagnifier,
) -> Option<(usize, usize, Arc<Bitmap>)> {
    let blended = if m.clear_content {
        None
    } else {
        let sw = (m.w / m.zoom.max(1.0)).ceil() as usize + 4;
        let sh = (m.h / m.zoom.max(1.0)).ceil() as usize + 4;
        let sx = (m.source.0 - sw as f64 / 2.0).floor() as isize;
        let sy = (m.source.1 - sh as f64 / 2.0).floor() as isize;
        composite_roi(base, ink, (sx, sy, sw as isize, sh as isize))
    };
    let src = blended.as_ref().unwrap_or(base);
    pikna_raster::magnifier_patch(
        src,
        m.source,
        (m.x, m.y, m.w, m.h),
        m.zoom,
        m.ellipse,
        m.radius as f64,
        m.smooth,
        m.angle,
    )
    .map(|(px, py, bmp)| (px, py, Arc::new(bmp)))
}

pub(crate) fn rasterize_counter_label(
    number: u32,
    radius: f64,
    raster: &mut dyn TextRaster,
) -> (Vec<u8>, usize, usize) {
    let text = number.to_string();
    let scale = if number >= 10 { 1.05 } else { 1.25 };
    let font_px = (radius * scale).round().clamp(10.0, 48.0) as u32;
    match raster.rasterize(&text, font_px) {
        Some((cov, w, h, _, _)) => (cov, w, h),
        None => (Vec::new(), 0, 0),
    }
}

fn step_px(cur: usize, delta: i32, lo: usize, hi: usize) -> usize {
    let step = if cur >= 24 {
        4
    } else if cur >= 10 {
        2
    } else {
        1
    };
    (cur as i32 + delta * step).clamp(lo as i32, hi as i32) as usize
}

/// Alpha-blend `overlay` onto a cloned copy of `base` within `roi = (x, y, w, h)`.
/// Returns `None` with zero allocations when `overlay` is fully transparent inside `roi`.
pub(crate) fn composite_roi(
    base: &Bitmap,
    overlay: &Bitmap,
    roi: (isize, isize, isize, isize),
) -> Option<Bitmap> {
    let x0 = roi.0.max(0) as usize;
    let y0 = roi.1.max(0) as usize;
    let x1 = (roi.0 + roi.2).clamp(0, base.w as isize) as usize;
    let y1 = (roi.1 + roi.3).clamp(0, base.h as isize) as usize;
    if x0 >= x1 || y0 >= y1 || overlay.w != base.w || overlay.h != base.h {
        return None;
    }
    let mut dirty = false;
    'scan: for y in y0..y1 {
        let row = y * base.w;
        for x in x0..x1 {
            if (overlay.px[row + x] >> 24) != 0 {
                dirty = true;
                break 'scan;
            }
        }
    }
    if !dirty {
        return None;
    }
    let mut out = base.clone();
    for y in y0..y1 {
        let row = y * base.w;
        for x in x0..x1 {
            let sp = overlay.px[row + x];
            let sa = sp >> 24;
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                out.px[row + x] = sp;
            } else {
                let dp = out.px[row + x];
                let inv = 255 - sa;
                let mix = |shift: u32| {
                    let s = (sp >> shift) & 255;
                    let d = (dp >> shift) & 255;
                    (s + (d * inv + 127) / 255).min(255)
                };
                out.px[row + x] = (mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0);
            }
        }
    }
    out.opaque = false;
    Some(out)
}

pub(crate) fn compute_stroke_patch(
    base: &Bitmap,
    ink: &Bitmap,
    meta: &PendingStrokePatch,
) -> Option<(usize, usize, Bitmap)> {
    let pts = meta.world_points();
    if pts.is_empty() {
        return None;
    }
    let mut x0 = f64::MAX;
    let mut y0 = f64::MAX;
    let mut x1 = f64::MIN;
    let mut y1 = f64::MIN;
    for &p in &pts {
        x0 = x0.min(p.0);
        y0 = y0.min(p.1);
        x1 = x1.max(p.0);
        y1 = y1.max(p.1);
    }
    let pad = meta.width as f64 / 2.0 + 2.0;
    let rx0 = ((x0 - pad).floor() as isize).max(0) as usize;
    let ry0 = ((y0 - pad).floor() as isize).max(0) as usize;
    let rx1 = ((x1 + pad).ceil() as isize).min(base.w as isize).max(0) as usize;
    let ry1 = ((y1 + pad).ceil() as isize).min(base.h as isize).max(0) as usize;
    if rx1 <= rx0 || ry1 <= ry0 {
        return None;
    }
    let effect = meta.effect();
    let blur_pad = match effect {
        PatchEffect::Blur(r) => (r / 2 + 8) as isize,
        PatchEffect::Mosaic(_) => 12,
    };
    let roi = (
        rx0 as isize - blur_pad,
        ry0 as isize - blur_pad,
        (rx1 - rx0) as isize + blur_pad * 2,
        (ry1 - ry0) as isize + blur_pad * 2,
    );
    let blended = composite_roi(base, ink, roi);
    let src = blended.as_ref().unwrap_or(base);
    pikna_raster::masked_patch(
        src,
        (rx0, ry0, rx1 - rx0, ry1 - ry0),
        effect,
        pikna_raster::PatchMask::Stroke {
            points: pts.as_slice(),
            width: meta.width,
        },
    )
}

/// Render a Marker (`is_marker = true`) ink primitive composited with `Multiply` (`正片叠底`)
/// against `base + ink` inside its tight ROI so dark text stays jet-black crisp.
pub(crate) fn render_marker_multiply_roi(
    base: &Bitmap,
    ink: &Bitmap,
    obj: &Ink,
) -> Option<(i32, i32, Bitmap)> {
    let (bx, by, bw, bh) = obj.bounds();
    if bw < 0.5 || bh < 0.5 {
        return None;
    }
    let rx0 = (bx.floor() as isize).max(0) as usize;
    let ry0 = (by.floor() as isize).max(0) as usize;
    let rx1 = ((bx + bw).ceil() as isize).min(base.w as isize).max(0) as usize;
    let ry1 = ((by + bh).ceil() as isize).min(base.h as isize).max(0) as usize;
    if rx1 <= rx0 || ry1 <= ry0 {
        return None;
    }
    let rw = rx1 - rx0;
    let rh = ry1 - ry0;
    let mut shifted = obj.clone();
    shifted.translate(-(rx0 as f64), -(ry0 as f64));
    let mut ann = shifted.as_annotation();
    match &mut ann {
        Annotation::StyledPath { color, .. }
        | Annotation::StyledRect { color, .. }
        | Annotation::StyledEllipse { color, .. } => {
            *color = 0xFFFF_FFFF;
        }
        _ => return None,
    }
    let mut mask_bmp = Bitmap::transparent(rw, rh);
    mask_bmp.draw_annotation(&ann);
    let col = obj.ink_color();
    let sa = (col >> 24) & 255;
    let sr = (col >> 16) & 255;
    let sg = (col >> 8) & 255;
    let sb = col & 255;
    let fr = 255 - sa + (sr * sa + 127) / 255;
    let fg = 255 - sa + (sg * sa + 127) / 255;
    let fb = 255 - sa + (sb * sa + 127) / 255;
    let mut out = Bitmap::transparent(rw, rh);
    let mut any = false;
    for py in 0..rh {
        let base_row = (ry0 + py) * base.w + rx0;
        let out_row = py * rw;
        for px in 0..rw {
            let cov = mask_bmp.px[out_row + px] >> 24;
            if cov == 0 {
                continue;
            }
            let bg = base.px[base_row + px];
            let existing = if ink.w == base.w && ink.h == base.h {
                ink.px[base_row + px]
            } else {
                0
            };
            let vis = over_px_local(bg, existing);
            let dr = (vis >> 16) & 255;
            let dg = (vis >> 8) & 255;
            let db = vis & 255;
            let mr = (dr * fr + 127) / 255;
            let mg = (dg * fg + 127) / 255;
            let mb = (db * fb + 127) / 255;
            out.px[out_row + px] = (cov << 24) | (mr << 16) | (mg << 8) | mb;
            any = true;
        }
    }
    any.then_some((rx0 as i32, ry0 as i32, out))
}

#[inline]
fn over_px_local(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 0 {
        return dst;
    }
    if sa == 255 {
        return src;
    }
    let inv = 255 - sa;
    let mix = |shift: u32| {
        let s = (src >> shift) & 255;
        let d = (dst >> shift) & 255;
        (s + (d * inv + 127) / 255).min(255)
    };
    (255 << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

fn blit_over_offset(dst: &mut Bitmap, ox: i32, oy: i32, src: &Bitmap) {
    let x0 = (-ox).max(0) as usize;
    let y0 = (-oy).max(0) as usize;
    let x1 = ((dst.w as i32 - ox).min(src.w as i32)).max(0) as usize;
    let y1 = ((dst.h as i32 - oy).min(src.h as i32)).max(0) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for sy in y0..y1 {
        let dy = (oy + sy as i32) as usize;
        for sx in x0..x1 {
            let sp = src.px[sy * src.w + sx];
            let sa = sp >> 24;
            if sa == 0 {
                continue;
            }
            let dx = (ox + sx as i32) as usize;
            let idx = dy * dst.w + dx;
            if sa == 255 {
                dst.px[idx] = sp;
            } else {
                let dp = dst.px[idx];
                let inv = 255 - sa;
                let mix = |shift: u32| {
                    let s = (sp >> shift) & 255;
                    let d = (dp >> shift) & 255;
                    (s + (d * inv + 127) / 255).min(255)
                };
                dst.px[idx] = (mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0);
            }
        }
    }
    dst.opaque = false;
}

/// Flattened annotation result committed to edit history as one undoable step.
#[derive(Clone, Debug)]
pub struct Flattened {
    pub patches: Vec<(usize, usize, Bitmap)>,
    pub ink: Option<(i32, i32, Bitmap)>,
    pub frame: OutputFrame,
    pub scene: Option<Box<AnnotationScene>>,
    pub clear_existing: bool,
}

impl PartialEq for Flattened {
    fn eq(&self, other: &Self) -> bool {
        self.patches == other.patches
            && self.ink == other.ink
            && self.frame == other.frame
            && self.clear_existing == other.clear_existing
    }
}
