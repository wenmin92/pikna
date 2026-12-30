//! Serializable non-destructive annotation scene (`AnnotationScene`) and dihedral transforms.
//!
//! Stores committed scene objects, undo/redo history, counter state, and output framing options
//! without baked bitmap caches or glyph masks so scenes can survive viewer edits, rotations,
//! flips, pin IPC transfers, hide/show cycles, and closed-pin history persistence.

use std::f64::consts::FRAC_PI_2;
use std::io::{self, Read, Write};
use std::sync::Arc;

use pikna_raster::{Bitmap, CapStyle, CounterStyle, LineStyle};

use super::{
    counter_radius_for_scale, geometry, rasterize_counter_label, AreaWireKind, Ink, MagConnector,
    Op, Pending, PendingArea, PendingEraseStroke, PendingMagnifier, PendingStrokePatch, Session,
    TextRaster, MAX_HISTORY, MAX_OPS, MAX_STRENGTH, MIN_STRENGTH,
};
use crate::i18n::{tr, tr_fmt};
use crate::ui::text::FontFamily;

const MAGIC: [u8; 8] = *b"PKANSCN1";
const VERSION: u8 = 1;
const MAX_POINTS: usize = 65_536;
const MAX_TEXT_BYTES: usize = 65_536;
const MAX_SCENE_OPS: usize = MAX_OPS * 2;
const MAX_SCENE_HISTORY: usize = MAX_HISTORY;

/// Discrete 90° rotation or mirror transform applied to a clean image + its annotation scene.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dihedral {
    RotateCw,
    RotateCcw,
    FlipH,
    FlipV,
}

impl Dihedral {
    pub fn next_dims(self, (w, h): (usize, usize)) -> (usize, usize) {
        match self {
            Dihedral::RotateCw | Dihedral::RotateCcw => (h, w),
            Dihedral::FlipH | Dihedral::FlipV => (w, h),
        }
    }

    fn map_pt(self, (x, y): (f64, f64), (w, h): (f64, f64)) -> (f64, f64) {
        match self {
            Dihedral::RotateCw => (h - y, x),
            Dihedral::RotateCcw => (y, w - x),
            Dihedral::FlipH => (w - x, y),
            Dihedral::FlipV => (x, h - y),
        }
    }

    fn map_angle(self, angle: f64) -> f64 {
        use std::f64::consts::{PI, TAU};
        let raw = match self {
            Dihedral::RotateCw => angle + FRAC_PI_2,
            Dihedral::RotateCcw => angle - FRAC_PI_2,
            Dihedral::FlipH | Dihedral::FlipV => -angle,
        };
        let mut norm = (raw + PI).rem_euclid(TAU) - PI;
        if norm.abs() < 1e-9 {
            norm = 0.0;
        }
        norm
    }

    fn map_norm(self, (nx, ny): (f64, f64)) -> (f64, f64) {
        match self {
            Dihedral::RotateCw | Dihedral::RotateCcw => (nx, ny),
            Dihedral::FlipH => (1.0 - nx, ny),
            Dihedral::FlipV => (nx, 1.0 - ny),
        }
    }
}

/// Persistent, non-destructive annotation document attached to a viewer `Picture` or `Pin`.
#[derive(Clone, Debug)]
pub struct AnnotationScene {
    pub dims: (usize, usize),
    pub ops: Vec<Op>,
    pub history: Vec<Vec<Op>>,
    pub future: Vec<Vec<Op>>,
    pub counter_next: u32,
    pub output_shadow_on: bool,
    pub output_shadow_px: usize,
    pub output_shadow_color: u32,
    pub output_border_on: bool,
    pub output_border_px: usize,
    pub output_border_color: u32,
}

impl AnnotationScene {
    #[cfg(test)]
    pub fn empty(dims: (usize, usize)) -> Self {
        Self {
            dims,
            ops: Vec::new(),
            history: Vec::new(),
            future: Vec::new(),
            counter_next: 1,
            output_shadow_on: false,
            output_shadow_px: 32,
            output_shadow_color: 0xFF80_8080,
            output_border_on: false,
            output_border_px: 1,
            output_border_color: 0xFF00_0000,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty() && !self.output_shadow_on && !self.output_border_on
    }

    /// Apply a 90° rotation or mirror flip across all committed ops and undo/redo history.
    pub fn transform_dihedral(&mut self, kind: Dihedral) {
        let old = (self.dims.0 as f64, self.dims.1 as f64);
        for op in &mut self.ops {
            transform_op(op, kind, old);
        }
        for snap in &mut self.history {
            for op in snap {
                transform_op(op, kind, old);
            }
        }
        for snap in &mut self.future {
            for op in snap {
                transform_op(op, kind, old);
            }
        }
        self.dims = kind.next_dims(self.dims);
    }

    /// Encode this scene into compact little-endian bytes (omitting rebuildable caches).
    pub fn encode(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&MAGIC)?;
        out.write_all(&[VERSION, 0, 0, 0])?;
        write_u32(out, self.dims.0 as u32)?;
        write_u32(out, self.dims.1 as u32)?;
        write_u32(out, self.counter_next)?;
        let mut flags = 0u8;
        if self.output_shadow_on {
            flags |= 1;
        }
        if self.output_border_on {
            flags |= 2;
        }
        out.write_all(&[flags, 0, 0, 0])?;
        write_u32(out, self.output_shadow_px as u32)?;
        write_u32(out, self.output_shadow_color)?;
        write_u32(out, self.output_border_px as u32)?;
        write_u32(out, self.output_border_color)?;
        write_ops(out, &self.ops)?;
        write_u32(out, self.history.len().min(MAX_SCENE_HISTORY) as u32)?;
        let h_start = self.history.len().saturating_sub(MAX_SCENE_HISTORY);
        for snap in &self.history[h_start..] {
            write_ops(out, snap)?;
        }
        write_u32(out, self.future.len().min(MAX_SCENE_HISTORY) as u32)?;
        let f_start = self.future.len().saturating_sub(MAX_SCENE_HISTORY);
        for snap in &self.future[f_start..] {
            write_ops(out, snap)?;
        }
        Ok(())
    }

    /// Decode a scene produced by [`Self::encode`] with strict bounds checks.
    pub fn decode(input: &mut impl Read, expected_dims: (usize, usize)) -> Result<Self, String> {
        let mut magic = [0u8; 8];
        input
            .read_exact(&mut magic)
            .map_err(|_| tr("标注场景数据不完整").to_string())?;
        if magic != MAGIC {
            return Err(tr("标注场景格式无效").to_string());
        }
        let mut ver = [0u8; 4];
        input
            .read_exact(&mut ver)
            .map_err(|_| tr("标注场景数据不完整").to_string())?;
        if ver[0] != VERSION {
            return Err(tr_fmt!("标注场景版本不支持（{v}）", v = ver[0]));
        }
        let w = read_u32(input)? as usize;
        let h = read_u32(input)? as usize;
        if w == 0 || h == 0 || (w, h) != expected_dims {
            return Err(tr("标注场景尺寸与图像不一致").to_string());
        }
        let counter_next = read_u32(input)?.clamp(1, 99);
        let mut fbuf = [0u8; 4];
        input
            .read_exact(&mut fbuf)
            .map_err(|_| tr("标注场景数据不完整").to_string())?;
        let flags = fbuf[0];
        let output_shadow_px = (read_u32(input)? as usize).clamp(2, 64);
        let output_shadow_color = read_u32(input)?;
        let output_border_px = (read_u32(input)? as usize).clamp(1, 32);
        let output_border_color = read_u32(input)?;
        let ops = read_ops(input)?;
        let h_len = read_u32(input)? as usize;
        if h_len > MAX_SCENE_HISTORY {
            return Err(tr("标注撤销记录过多").to_string());
        }
        let mut history = Vec::with_capacity(h_len);
        for _ in 0..h_len {
            history.push(read_ops(input)?);
        }
        let f_len = read_u32(input)? as usize;
        if f_len > MAX_SCENE_HISTORY {
            return Err(tr("标注重做记录过多").to_string());
        }
        let mut future = Vec::with_capacity(f_len);
        for _ in 0..f_len {
            future.push(read_ops(input)?);
        }
        Ok(Self {
            dims: (w, h),
            ops,
            history,
            future,
            counter_next,
            output_shadow_on: flags & 1 != 0,
            output_shadow_px,
            output_shadow_color,
            output_border_on: flags & 2 != 0,
            output_border_px,
            output_border_color,
        })
    }
}

impl Session {
    /// Non-destructively capture the full editable scene (including any active pending item,
    /// stroke, or polyline) without mutating or clearing the live session.
    pub fn snapshot_scene_with_shadow(
        &self,
        base: Option<&Bitmap>,
        force_shadow: bool,
    ) -> AnnotationScene {
        let mut ops = self.ops.clone();
        if let Some(stroke) = &self.stroke {
            if stroke.live && !stroke.points.is_empty() {
                match stroke.kind {
                    super::StrokeKind::Erase => {
                        let meta =
                            PendingEraseStroke::from_points(stroke.points.clone(), stroke.width);
                        ops.push(Op::Erase {
                            points: stroke.points.clone(),
                            width: stroke.width,
                            meta: Some(meta),
                        });
                    }
                    super::StrokeKind::Ink | super::StrokeKind::Marker => {
                        ops.push(Op::Ink(Ink::Stroke {
                            points: stroke.points.clone(),
                            width: stroke.width,
                            color: stroke.color,
                            style: stroke.style,
                            start_cap: CapStyle::None,
                            end_cap: CapStyle::None,
                            square_tip: stroke.square_tip,
                            is_polyline: false,
                            is_marker: stroke.kind == super::StrokeKind::Marker,
                            angle: 0.0,
                        }));
                    }
                    super::StrokeKind::Mosaic => {
                        if let Some(b) = base {
                            let mut sm = PendingStrokePatch::from_points(
                                stroke.points.clone(),
                                stroke.width,
                                self.mosaic_blur,
                                self.mosaic_strength,
                            );
                            if let Some((px, py, bmp)) =
                                super::compute_stroke_patch(b, &self.ink, &sm)
                            {
                                sm.patch = None;
                                ops.push(Op::Patch {
                                    x: px,
                                    y: py,
                                    patch: Arc::new(bmp),
                                    source: None,
                                    stroke_meta: Some(sm),
                                });
                            }
                        }
                    }
                }
            }
        }
        if let Some(points) = &self.poly {
            if points.len() >= 2 {
                let (color, width) = self.params();
                let (start_cap, end_cap) = self.effective_caps();
                ops.push(Op::Ink(Ink::Stroke {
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
                }));
            }
        }
        if self.pending.is_some() {
            if let Some(op) = self.pending_to_op(base) {
                match self.editing_idx {
                    Some(idx) if idx < ops.len() => ops[idx] = op,
                    _ => ops.push(op),
                }
            } else if let Some(idx) = self.editing_idx {
                if idx < ops.len() && matches!(self.pending, Some(Pending::Text { .. })) {
                    ops.remove(idx);
                }
            }
        }
        // Strip cached patch bitmaps so cloned snapshots stay cheap in memory.
        for op in &mut ops {
            clear_op_caches(op);
        }
        let mut history = self.history.clone();
        for snap in &mut history {
            for op in snap {
                clear_op_caches(op);
            }
        }
        let mut future = self.future.clone();
        for snap in &mut future {
            for op in snap {
                clear_op_caches(op);
            }
        }
        AnnotationScene {
            dims: self.dims,
            ops,
            history,
            future,
            counter_next: self.counter_next,
            output_shadow_on: self.output_shadow_on || force_shadow,
            output_shadow_px: self.output_shadow_px,
            output_shadow_color: self.output_shadow_color,
            output_border_on: self.output_border_on,
            output_border_px: self.output_border_px,
            output_border_color: self.output_border_color,
        }
    }

    /// Construct a live session restored from a serialized [`AnnotationScene`].
    pub fn from_scene(scene: &AnnotationScene, base: &Bitmap, raster: &mut dyn TextRaster) -> Self {
        let mut session = Session::new((base.w, base.h));
        session.restore_scene(scene, base, raster);
        session
    }

    /// Replace all ops, undo/redo stacks, and output framing from `scene` and rebuild caches.
    pub fn restore_scene(
        &mut self,
        scene: &AnnotationScene,
        base: &Bitmap,
        raster: &mut dyn TextRaster,
    ) {
        self.dims = (base.w, base.h);
        self.cancel_stroke();
        self.pending = None;
        self.editing_idx = None;
        self.editing_dirty = false;
        self.ops = scene.ops.clone();
        self.history = scene.history.clone();
        self.future = scene.future.clone();
        self.counter_next = scene.counter_next.clamp(1, 99);
        self.output_shadow_on = scene.output_shadow_on;
        self.output_shadow_px = scene.output_shadow_px.clamp(2, 64);
        self.output_shadow_color = scene.output_shadow_color;
        self.output_border_on = scene.output_border_on;
        self.output_border_px = scene.output_border_px.clamp(1, 32);
        self.output_border_color = scene.output_border_color;
        reraster_ops(&mut self.ops, raster);
        for snap in &mut self.history {
            reraster_ops(snap, raster);
        }
        for snap in &mut self.future {
            reraster_ops(snap, raster);
        }
        self.rebuild_ink_with_base(Some(base));
    }

    /// Apply a 90° rotation or mirror flip to the live session in place.
    pub fn transform_dihedral(&mut self, kind: Dihedral, new_base: &Bitmap) {
        self.end_stroke(Some(new_base));
        self.end_poly();
        self.finalize_with_base_opt(None);
        let old = (self.dims.0 as f64, self.dims.1 as f64);
        for op in &mut self.ops {
            transform_op(op, kind, old);
        }
        for snap in &mut self.history {
            for op in snap {
                transform_op(op, kind, old);
            }
        }
        for snap in &mut self.future {
            for op in snap {
                transform_op(op, kind, old);
            }
        }
        self.dims = (new_base.w, new_base.h);
        self.rebuild_ink_with_base(Some(new_base));
    }

    /// Re-rasterize any text/counter ops lacking glyph masks (e.g. after undo/redo of a decoded scene).
    pub(crate) fn reraster_missing_glyphs(&mut self, raster: &mut dyn TextRaster) {
        reraster_ops(&mut self.ops, raster);
    }

    /// Re-rasterize a pending text item if needed (exposed helper for `from_scene`).
    #[allow(dead_code)]
    pub(crate) fn ensure_pending_text_raster(&mut self, raster: &mut dyn TextRaster) {
        if let Some(Pending::Text {
            ink: Ink::Text { coverage, .. },
            session,
            ..
        }) = &self.pending
        {
            if coverage.is_empty() && !session.empty() {
                self.retext(raster);
            }
        }
    }
}

fn clear_op_caches(op: &mut Op) {
    match op {
        Op::Patch {
            source,
            stroke_meta,
            ..
        } => {
            if let Some(s) = source {
                s.patch = None;
            }
            if let Some(sm) = stroke_meta {
                sm.patch = None;
            }
        }
        Op::Magnifier { meta: Some(m), .. } => {
            m.patch = None;
        }
        _ => {}
    }
}

fn reraster_ops(ops: &mut [Op], raster: &mut dyn TextRaster) {
    for op in ops {
        if let Op::Ink(ink) = op {
            match ink {
                Ink::Text {
                    x,
                    y,
                    w,
                    h,
                    coverage,
                    radius,
                    text,
                    size,
                    font_family,
                    anchor,
                    ..
                } if coverage.is_empty() && !text.is_empty() => {
                    raster.set_font_family(*font_family);
                    if let Some((cov, mw, mh, ox, oy)) = raster.rasterize(text, *size) {
                        *coverage = Arc::new(cov);
                        *w = mw;
                        *h = mh;
                        *radius = pikna_raster::outline_radius(*size);
                        *x = anchor.0.round() as i32 + ox;
                        *y = anchor.1.round() as i32 + oy;
                    }
                }
                Ink::Counter {
                    radius,
                    number,
                    label_cov,
                    label_w,
                    label_h,
                    ..
                } if label_cov.is_empty() => {
                    let (cov, mw, mh) = rasterize_counter_label(*number, *radius, raster);
                    *label_cov = Arc::new(cov);
                    *label_w = mw;
                    *label_h = mh;
                }
                _ => {}
            }
        }
    }
}

fn transform_box(
    x: &mut f64,
    y: &mut f64,
    w: f64,
    h: f64,
    angle: &mut f64,
    kind: Dihedral,
    old: (f64, f64),
) {
    let cx = *x + w * 0.5;
    let cy = *y + h * 0.5;
    let (ncx, ncy) = kind.map_pt((cx, cy), old);
    *x = ncx - w * 0.5;
    *y = ncy - h * 0.5;
    *angle = kind.map_angle(*angle);
}

fn transform_op(op: &mut Op, kind: Dihedral, old: (f64, f64)) {
    match op {
        Op::Ink(ink) => transform_ink(ink, kind, old),
        Op::Erase { points, meta, .. } => {
            if let Some(m) = meta {
                transform_box(&mut m.x, &mut m.y, m.w, m.h, &mut m.angle, kind, old);
                let mut np = m.norm_points.as_ref().clone();
                for p in &mut np {
                    *p = kind.map_norm(*p);
                }
                m.norm_points = Arc::new(np);
                *points = m.world_points();
            } else {
                for p in points {
                    *p = kind.map_pt(*p, old);
                }
            }
        }
        Op::EraseRect {
            x, y, w, h, angle, ..
        }
        | Op::EraseEllipse {
            x, y, w, h, angle, ..
        } => {
            transform_box(x, y, *w, *h, angle, kind, old);
        }
        Op::Patch {
            source,
            stroke_meta,
            ..
        } => {
            if let Some(s) = source {
                transform_box(&mut s.x, &mut s.y, s.w, s.h, &mut s.angle, kind, old);
                s.patch = None;
            }
            if let Some(sm) = stroke_meta {
                transform_box(&mut sm.x, &mut sm.y, sm.w, sm.h, &mut sm.angle, kind, old);
                let mut np = sm.norm_points.as_ref().clone();
                for p in &mut np {
                    *p = kind.map_norm(*p);
                }
                sm.norm_points = Arc::new(np);
                sm.patch = None;
            }
        }
        Op::Magnifier {
            decorations,
            meta: Some(m),
            ..
        } => {
            transform_box(&mut m.x, &mut m.y, m.w, m.h, &mut m.angle, kind, old);
            m.source = kind.map_pt(m.source, old);
            m.anchor = kind.map_pt(m.anchor, old);
            m.patch = None;
            *decorations = m.decorations();
        }
        Op::Magnifier { meta: None, .. } => {}
    }
}

fn transform_ink(ink: &mut Ink, kind: Dihedral, old: (f64, f64)) {
    match ink {
        Ink::Stroke { points, angle, .. } => {
            if !points.is_empty() {
                let (bx, by, bw, bh) = super::stroke_unrotated_box(points);
                let (cx, cy) = (bx + bw * 0.5, by + bh * 0.5);
                let world: Vec<(f64, f64)> = points
                    .iter()
                    .map(|&(px, py)| {
                        let rp = geometry::rotate_pt(px, py, cx, cy, *angle);
                        kind.map_pt(rp, old)
                    })
                    .collect();
                *points = world;
                *angle = 0.0;
            }
        }
        Ink::Line { from, to, .. } => {
            *from = kind.map_pt(*from, old);
            *to = kind.map_pt(*to, old);
        }
        Ink::Rect {
            x, y, w, h, angle, ..
        }
        | Ink::Ellipse {
            x, y, w, h, angle, ..
        } => {
            transform_box(x, y, *w, *h, angle, kind, old);
        }
        Ink::Text {
            x,
            y,
            w,
            h,
            size,
            anchor,
            angle,
            ..
        } => {
            let tw = (*w as f64).max(f64::from(*size) * 0.6);
            let th = (*h as f64).max(f64::from(*size) * 1.25);
            let ox = *x - anchor.0.round() as i32;
            let oy = *y - anchor.1.round() as i32;
            let mut bx = anchor.0 + f64::from(ox);
            let mut by = anchor.1 + f64::from(oy);
            transform_box(&mut bx, &mut by, tw, th, angle, kind, old);
            anchor.0 = bx - f64::from(ox);
            anchor.1 = by - f64::from(oy);
            *x = anchor.0.round() as i32 + ox;
            *y = anchor.1.round() as i32 + oy;
        }
        Ink::Counter { cx, cy, tail, .. } => {
            let (ncx, ncy) = kind.map_pt((*cx, *cy), old);
            *cx = ncx;
            *cy = ncy;
            if let Some(tip) = tail {
                *tip = kind.map_pt(*tip, old);
            }
        }
    }
}

// ───────────── Binary Codec Helpers ─────────────

fn write_u32(out: &mut impl Write, v: u32) -> io::Result<()> {
    out.write_all(&v.to_le_bytes())
}

fn read_u32(input: &mut impl Read) -> Result<u32, String> {
    let mut b = [0u8; 4];
    input
        .read_exact(&mut b)
        .map_err(|_| tr("标注场景数据不完整").to_string())?;
    Ok(u32::from_le_bytes(b))
}

fn write_f64(out: &mut impl Write, v: f64) -> io::Result<()> {
    out.write_all(&v.to_le_bytes())
}

fn read_f64(input: &mut impl Read) -> Result<f64, String> {
    let mut b = [0u8; 8];
    input
        .read_exact(&mut b)
        .map_err(|_| tr("标注场景数据不完整").to_string())?;
    let v = f64::from_le_bytes(b);
    if !v.is_finite() {
        return Err(tr("标注场景数值无效").to_string());
    }
    Ok(v)
}

fn write_u8(out: &mut impl Write, v: u8) -> io::Result<()> {
    out.write_all(&[v])
}

fn read_u8(input: &mut impl Read) -> Result<u8, String> {
    let mut b = [0u8; 1];
    input
        .read_exact(&mut b)
        .map_err(|_| tr("标注场景数据不完整").to_string())?;
    Ok(b[0])
}

fn write_opt_u32(out: &mut impl Write, v: Option<u32>) -> io::Result<()> {
    match v {
        Some(val) => {
            write_u8(out, 1)?;
            write_u32(out, val)
        }
        None => write_u8(out, 0),
    }
}

fn read_opt_u32(input: &mut impl Read) -> Result<Option<u32>, String> {
    match read_u8(input)? {
        0 => Ok(None),
        1 => Ok(Some(read_u32(input)?)),
        _ => Err(tr("标注场景格式无效").to_string()),
    }
}

fn write_points(out: &mut impl Write, pts: &[(f64, f64)]) -> io::Result<()> {
    let n = pts.len().min(MAX_POINTS);
    write_u32(out, n as u32)?;
    for &(x, y) in &pts[..n] {
        write_f64(out, x)?;
        write_f64(out, y)?;
    }
    Ok(())
}

fn read_points(input: &mut impl Read) -> Result<Vec<(f64, f64)>, String> {
    let n = read_u32(input)? as usize;
    if n > MAX_POINTS {
        return Err(tr("标注节点数超出上限").to_string());
    }
    let mut pts = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        pts.push((read_f64(input)?, read_f64(input)?));
    }
    Ok(pts)
}

fn write_ops(out: &mut impl Write, ops: &[Op]) -> io::Result<()> {
    let n = ops.len().min(MAX_SCENE_OPS);
    write_u32(out, n as u32)?;
    for op in &ops[..n] {
        write_op(out, op)?;
    }
    Ok(())
}

fn read_ops(input: &mut impl Read) -> Result<Vec<Op>, String> {
    let n = read_u32(input)? as usize;
    if n > MAX_SCENE_OPS {
        return Err(tr("标注对象数超出上限").to_string());
    }
    let mut ops = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        ops.push(read_op(input)?);
    }
    Ok(ops)
}

fn area_kind_to_u8(kind: AreaWireKind) -> u8 {
    match kind {
        AreaWireKind::MosaicRect => 0,
        AreaWireKind::MosaicEllipse => 1,
        AreaWireKind::BlurRect => 2,
        AreaWireKind::BlurEllipse => 3,
        AreaWireKind::EraseRect => 4,
        AreaWireKind::EraseEllipse => 5,
    }
}

fn area_kind_from_u8(v: u8) -> Result<AreaWireKind, String> {
    Ok(match v {
        0 => AreaWireKind::MosaicRect,
        1 => AreaWireKind::MosaicEllipse,
        2 => AreaWireKind::BlurRect,
        3 => AreaWireKind::BlurEllipse,
        4 => AreaWireKind::EraseRect,
        5 => AreaWireKind::EraseEllipse,
        _ => return Err(tr("标注区域类型无效").to_string()),
    })
}

fn write_op(out: &mut impl Write, op: &Op) -> io::Result<()> {
    match op {
        Op::Ink(ink) => {
            write_u8(out, 1)?;
            write_ink(out, ink)
        }
        Op::Erase {
            points,
            width,
            meta,
        } => {
            write_u8(out, 2)?;
            write_u32(out, *width as u32)?;
            if let Some(m) = meta {
                write_u8(out, 1)?;
                write_f64(out, m.x)?;
                write_f64(out, m.y)?;
                write_f64(out, m.w)?;
                write_f64(out, m.h)?;
                write_f64(out, m.angle)?;
                write_points(out, &m.norm_points)
            } else {
                write_u8(out, 0)?;
                write_points(out, points)
            }
        }
        Op::EraseRect { x, y, w, h, angle } => {
            write_u8(out, 3)?;
            write_f64(out, *x)?;
            write_f64(out, *y)?;
            write_f64(out, *w)?;
            write_f64(out, *h)?;
            write_f64(out, *angle)
        }
        Op::EraseEllipse { x, y, w, h, angle } => {
            write_u8(out, 4)?;
            write_f64(out, *x)?;
            write_f64(out, *y)?;
            write_f64(out, *w)?;
            write_f64(out, *h)?;
            write_f64(out, *angle)
        }
        Op::Patch {
            source,
            stroke_meta,
            ..
        } => {
            if let Some(s) = source {
                write_u8(out, 5)?;
                write_u8(out, area_kind_to_u8(s.kind))?;
                write_f64(out, s.x)?;
                write_f64(out, s.y)?;
                write_f64(out, s.w)?;
                write_f64(out, s.h)?;
                write_f64(out, s.angle)?;
                write_u32(out, s.strength as u32)
            } else if let Some(sm) = stroke_meta {
                write_u8(out, 6)?;
                write_f64(out, sm.x)?;
                write_f64(out, sm.y)?;
                write_f64(out, sm.w)?;
                write_f64(out, sm.h)?;
                write_f64(out, sm.angle)?;
                write_u32(out, sm.width as u32)?;
                write_u8(out, u8::from(sm.blur))?;
                write_u32(out, sm.strength as u32)?;
                write_points(out, &sm.norm_points)
            } else {
                write_u8(out, 0)
            }
        }
        Op::Magnifier { meta, .. } => {
            if let Some(m) = meta {
                write_u8(out, 7)?;
                write_f64(out, m.x)?;
                write_f64(out, m.y)?;
                write_f64(out, m.w)?;
                write_f64(out, m.h)?;
                write_f64(out, m.source.0)?;
                write_f64(out, m.source.1)?;
                write_u8(out, u8::from(m.source_custom))?;
                write_f64(out, m.anchor.0)?;
                write_f64(out, m.anchor.1)?;
                write_f64(out, m.zoom)?;
                write_u8(out, u8::from(m.ellipse))?;
                write_u32(out, m.radius as u32)?;
                write_u8(out, u8::from(m.border) | (u8::from(!m.clear_content) << 1))?;
                write_u8(out, u8::from(m.smooth))?;
                write_u32(out, m.width as u32)?;
                write_u32(out, m.color)?;
                write_u8(out, m.connector.index() as u8)?;
                write_f64(out, m.angle)
            } else {
                write_u8(out, 0)
            }
        }
    }
}

fn read_op(input: &mut impl Read) -> Result<Op, String> {
    match read_u8(input)? {
        1 => Ok(Op::Ink(read_ink(input)?)),
        2 => {
            let width = (read_u32(input)? as usize).clamp(1, 256);
            let has_meta = read_u8(input)?;
            if has_meta == 1 {
                let x = read_f64(input)?;
                let y = read_f64(input)?;
                let w = read_f64(input)?.max(4.0);
                let h = read_f64(input)?.max(4.0);
                let angle = read_f64(input)?;
                let norm = read_points(input)?;
                let meta = PendingEraseStroke {
                    x,
                    y,
                    w,
                    h,
                    angle,
                    norm_points: Arc::new(norm),
                    width,
                };
                let points = meta.world_points();
                Ok(Op::Erase {
                    points,
                    width,
                    meta: Some(meta),
                })
            } else {
                let points = read_points(input)?;
                Ok(Op::Erase {
                    points,
                    width,
                    meta: None,
                })
            }
        }
        3 => Ok(Op::EraseRect {
            x: read_f64(input)?,
            y: read_f64(input)?,
            w: read_f64(input)?.max(1.0),
            h: read_f64(input)?.max(1.0),
            angle: read_f64(input)?,
        }),
        4 => Ok(Op::EraseEllipse {
            x: read_f64(input)?,
            y: read_f64(input)?,
            w: read_f64(input)?.max(1.0),
            h: read_f64(input)?.max(1.0),
            angle: read_f64(input)?,
        }),
        5 => {
            let kind = area_kind_from_u8(read_u8(input)?)?;
            let x = read_f64(input)?;
            let y = read_f64(input)?;
            let w = read_f64(input)?.max(1.0);
            let h = read_f64(input)?.max(1.0);
            let angle = read_f64(input)?;
            let strength = (read_u32(input)? as usize).clamp(MIN_STRENGTH, MAX_STRENGTH);
            let src = PendingArea {
                kind,
                x,
                y,
                w,
                h,
                angle,
                strength,
                patch: None,
            };
            Ok(Op::Patch {
                x: 0,
                y: 0,
                patch: Arc::new(Bitmap::transparent(1, 1)),
                source: Some(src),
                stroke_meta: None,
            })
        }
        6 => {
            let x = read_f64(input)?;
            let y = read_f64(input)?;
            let w = read_f64(input)?.max(4.0);
            let h = read_f64(input)?.max(4.0);
            let angle = read_f64(input)?;
            let width = (read_u32(input)? as usize).clamp(1, 256);
            let blur = read_u8(input)? != 0;
            let strength = (read_u32(input)? as usize).clamp(MIN_STRENGTH, MAX_STRENGTH);
            let norm = read_points(input)?;
            let sm = PendingStrokePatch {
                x,
                y,
                w,
                h,
                angle,
                norm_points: Arc::new(norm),
                width,
                blur,
                strength,
                patch: None,
            };
            Ok(Op::Patch {
                x: 0,
                y: 0,
                patch: Arc::new(Bitmap::transparent(1, 1)),
                source: None,
                stroke_meta: Some(sm),
            })
        }
        7 => {
            let x = read_f64(input)?;
            let y = read_f64(input)?;
            let w = read_f64(input)?.max(1.0);
            let h = read_f64(input)?.max(1.0);
            let sx = read_f64(input)?;
            let sy = read_f64(input)?;
            let source_custom = read_u8(input)? != 0;
            let ax = read_f64(input)?;
            let ay = read_f64(input)?;
            let zoom = read_f64(input)?.clamp(super::MIN_ZOOM, super::MAX_ZOOM);
            let ellipse = read_u8(input)? != 0;
            let radius = (read_u32(input)? as usize).min(64);
            let border_flags = read_u8(input)?;
            let border = border_flags & 1 != 0;
            let clear_content = border_flags & 2 == 0;
            let smooth = read_u8(input)? != 0;
            let width = (read_u32(input)? as usize).clamp(0, 64);
            let color = read_u32(input)?;
            let conn_idx = read_u8(input)? as usize;
            let connector = MagConnector::ALL
                .get(conn_idx)
                .copied()
                .unwrap_or(MagConnector::LineBox);
            let angle = read_f64(input)?;
            let m = PendingMagnifier {
                x,
                y,
                w,
                h,
                source: (sx, sy),
                source_custom,
                anchor: (ax, ay),
                zoom,
                ellipse,
                radius,
                border,
                clear_content,
                smooth,
                width,
                color,
                connector,
                angle,
                drawing: false,
                patch: None,
            };
            let decorations = m.decorations();
            Ok(Op::Magnifier {
                patch: (0, 0, Arc::new(Bitmap::transparent(1, 1))),
                decorations,
                meta: Some(m),
            })
        }
        _ => Err(tr("标注对象类型无效").to_string()),
    }
}

fn write_ink(out: &mut impl Write, ink: &Ink) -> io::Result<()> {
    match ink {
        Ink::Stroke {
            points,
            width,
            color,
            style,
            start_cap,
            end_cap,
            square_tip,
            is_polyline,
            is_marker,
            angle,
        } => {
            write_u8(out, 1)?;
            write_points(out, points)?;
            write_u32(out, *width as u32)?;
            write_u32(out, *color)?;
            write_u8(out, style.index() as u8)?;
            write_u8(out, start_cap.index() as u8)?;
            write_u8(out, end_cap.index() as u8)?;
            let flags =
                u8::from(*square_tip) | (u8::from(*is_polyline) << 1) | (u8::from(*is_marker) << 2);
            write_u8(out, flags)?;
            write_f64(out, *angle)
        }
        Ink::Line {
            from,
            to,
            width,
            color,
            style,
            start_cap,
            end_cap,
            is_marker,
        } => {
            write_u8(out, 2)?;
            write_f64(out, from.0)?;
            write_f64(out, from.1)?;
            write_f64(out, to.0)?;
            write_f64(out, to.1)?;
            write_u32(out, *width as u32)?;
            write_u32(out, *color)?;
            let style_byte = (style.index() as u8) | (u8::from(*is_marker) << 7);
            write_u8(out, style_byte)?;
            write_u8(out, start_cap.index() as u8)?;
            write_u8(out, end_cap.index() as u8)
        }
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
            is_marker,
        } => {
            write_u8(out, 3)?;
            write_f64(out, *x)?;
            write_f64(out, *y)?;
            write_f64(out, *w)?;
            write_f64(out, *h)?;
            write_u32(out, *width as u32)?;
            write_u32(out, *color)?;
            write_u32(out, *radius as u32)?;
            write_u8(out, u8::from(*filled) | (u8::from(*is_marker) << 1))?;
            write_u8(out, style.index() as u8)?;
            write_f64(out, *angle)
        }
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
        } => {
            write_u8(out, 4)?;
            write_f64(out, *x)?;
            write_f64(out, *y)?;
            write_f64(out, *w)?;
            write_f64(out, *h)?;
            write_u32(out, *width as u32)?;
            write_u32(out, *color)?;
            write_u8(out, u8::from(*filled) | (u8::from(*is_marker) << 1))?;
            write_u8(out, style.index() as u8)?;
            write_f64(out, *angle)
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
            text,
            size,
            font_family,
            anchor,
            angle,
            ..
        } => {
            write_u8(out, 5)?;
            write_u32(out, *color)?;
            let flags = u8::from(*outline)
                | (u8::from(*bg_box) << 1)
                | (u8::from(*bold) << 2)
                | (u8::from(*italic) << 3);
            write_u8(out, flags)?;
            write_opt_u32(out, *outline_color)?;
            write_u32(out, *outline_width as u32)?;
            write_opt_u32(out, *bg_color)?;
            write_u8(out, *bg_alpha)?;
            write_u32(out, *size)?;
            write_u8(out, font_family.index() as u8)?;
            write_f64(out, anchor.0)?;
            write_f64(out, anchor.1)?;
            write_f64(out, *angle)?;
            let bytes = text.as_bytes();
            let n = bytes.len().min(MAX_TEXT_BYTES);
            write_u32(out, n as u32)?;
            out.write_all(&bytes[..n])
        }
        Ink::Counter {
            cx,
            cy,
            scale,
            color,
            style,
            number,
            group,
            tail,
            ..
        } => {
            write_u8(out, 6)?;
            write_f64(out, *cx)?;
            write_f64(out, *cy)?;
            write_u32(out, *scale as u32)?;
            write_u32(out, *color)?;
            write_u8(out, style.index() as u8)?;
            write_u32(out, *number)?;
            let gbits = (*group).min(127) as u8;
            match tail {
                Some((tx, ty)) => {
                    write_u8(out, (gbits << 1) | 1)?;
                    write_f64(out, *tx)?;
                    write_f64(out, *ty)
                }
                None => write_u8(out, gbits << 1),
            }
        }
    }
}

fn read_ink(input: &mut impl Read) -> Result<Ink, String> {
    match read_u8(input)? {
        1 => {
            let points = read_points(input)?;
            let width = (read_u32(input)? as usize).clamp(1, 256);
            let color = read_u32(input)?;
            let style = LineStyle::from_index(read_u8(input)? as usize);
            let start_cap = CapStyle::from_index(read_u8(input)? as usize);
            let end_cap = CapStyle::from_index(read_u8(input)? as usize);
            let flags = read_u8(input)?;
            let angle = read_f64(input)?;
            Ok(Ink::Stroke {
                points,
                width,
                color,
                style,
                start_cap,
                end_cap,
                square_tip: flags & 1 != 0,
                is_polyline: flags & 2 != 0,
                is_marker: flags & 4 != 0,
                angle,
            })
        }
        2 => {
            let from = (read_f64(input)?, read_f64(input)?);
            let to = (read_f64(input)?, read_f64(input)?);
            let width = (read_u32(input)? as usize).clamp(1, 256);
            let color = read_u32(input)?;
            let style_raw = read_u8(input)?;
            let is_marker = (style_raw & 0x80) != 0;
            let style = LineStyle::from_index((style_raw & 0x7F) as usize);
            let start_cap = CapStyle::from_index(read_u8(input)? as usize);
            let end_cap = CapStyle::from_index(read_u8(input)? as usize);
            Ok(Ink::Line {
                from,
                to,
                width,
                color,
                style,
                start_cap,
                end_cap,
                is_marker,
            })
        }
        3 => {
            let x = read_f64(input)?;
            let y = read_f64(input)?;
            let w = read_f64(input)?;
            let h = read_f64(input)?;
            let width = (read_u32(input)? as usize).clamp(1, 256);
            let color = read_u32(input)?;
            let radius = (read_u32(input)? as usize).min(64);
            let flags = read_u8(input)?;
            let style = LineStyle::from_index(read_u8(input)? as usize);
            let angle = read_f64(input)?;
            Ok(Ink::Rect {
                x,
                y,
                w,
                h,
                width,
                color,
                radius,
                filled: flags & 1 != 0,
                style,
                angle,
                is_marker: flags & 2 != 0,
            })
        }
        4 => {
            let x = read_f64(input)?;
            let y = read_f64(input)?;
            let w = read_f64(input)?;
            let h = read_f64(input)?;
            let width = (read_u32(input)? as usize).clamp(1, 256);
            let color = read_u32(input)?;
            let flags = read_u8(input)?;
            let style = LineStyle::from_index(read_u8(input)? as usize);
            let angle = read_f64(input)?;
            Ok(Ink::Ellipse {
                x,
                y,
                w,
                h,
                width,
                color,
                filled: flags & 1 != 0,
                style,
                angle,
                is_marker: flags & 2 != 0,
            })
        }
        5 => {
            let color = read_u32(input)?;
            let flags = read_u8(input)?;
            let outline_color = read_opt_u32(input)?;
            let outline_width = (read_u32(input)? as usize).clamp(1, 16);
            let bg_color = read_opt_u32(input)?;
            let bg_alpha = read_u8(input)?.clamp(26, 255);
            let size = read_u32(input)?.clamp(10, 144);
            let font_family = FontFamily::from_index(read_u8(input)? as usize);
            let anchor = (read_f64(input)?, read_f64(input)?);
            let angle = read_f64(input)?;
            let n = read_u32(input)? as usize;
            if n > MAX_TEXT_BYTES {
                return Err(tr("标注文字过长").to_string());
            }
            let mut raw = vec![0u8; n];
            input
                .read_exact(&mut raw)
                .map_err(|_| tr("标注场景数据不完整").to_string())?;
            let text = String::from_utf8_lossy(&raw).into_owned();
            Ok(Ink::Text {
                x: anchor.0.round() as i32,
                y: anchor.1.round() as i32,
                w: 0,
                h: 0,
                coverage: Arc::new(Vec::new()),
                radius: pikna_raster::outline_radius(size),
                color,
                outline: flags & 1 != 0,
                outline_color,
                outline_width,
                bg_box: flags & 2 != 0,
                bg_color,
                bg_alpha,
                bold: flags & 4 != 0,
                italic: flags & 8 != 0,
                text,
                size,
                font_family,
                anchor,
                angle,
            })
        }
        6 => {
            let cx = read_f64(input)?;
            let cy = read_f64(input)?;
            let scale = (read_u32(input)? as usize).clamp(1, 20);
            let color = read_u32(input)?;
            let style = CounterStyle::from_index(read_u8(input)? as usize);
            let number = read_u32(input)?.clamp(1, 99);
            let tail_flags = read_u8(input)?;
            let has_tail = tail_flags & 1;
            let group = u32::from(tail_flags >> 1);
            let tail = if has_tail != 0 {
                Some((read_f64(input)?, read_f64(input)?))
            } else {
                None
            };
            Ok(Ink::Counter {
                cx,
                cy,
                radius: counter_radius_for_scale(scale),
                scale,
                color,
                style,
                number,
                group,
                label_cov: Arc::new(Vec::new()),
                label_w: 0,
                label_h: 0,
                tail,
            })
        }
        _ => Err(tr("标注图元类型无效").to_string()),
    }
}
