//! Experimental hinted text rasterization through skrifa on Linux.
//!
//! The experiment is deliberately runtime-gated: the normal text path stays on ab_glyph unless
//! `PIKNA_TEXT_HINTING` asks for one of the hinting modes. Hinted outlines are rasterized with
//! the same analytic coverage rasterizer as ab_glyph, so the comparison isolates hinting rather
//! than the scan converter.

use std::collections::HashMap;

use ab_glyph_rasterizer::{point, Point, Rasterizer};
use skrifa::font::glyph::outline::PathElement;
use skrifa::{
    DrawMemory, Font as SkrifaFont, GlyphId as SkrifaGlyphId, HintOptions, RasterTarget, ScalerFont,
};

use super::Glyph;

pub(super) const TEXT_HINTING_VAR: &str = "PIKNA_TEXT_HINTING";

/// The hidden experiment selected by `PIKNA_TEXT_HINTING`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Experiment {
    /// Grayscale hinting with reduced horizontal adjustment.
    Light,
    /// Full grayscale grid fitting.
    Normal,
    /// Keep horizontal shapes and spacing linear; hint vertically only.
    Linear,
}

impl Experiment {
    fn options(self) -> HintOptions {
        let options = HintOptions::auto_fallback();
        match self {
            Self::Light => options.with_target(RasterTarget::Light),
            Self::Normal => options.with_target(RasterTarget::Normal),
            Self::Linear => options
                .with_target(RasterTarget::Normal)
                .with_preserve_linear_metrics(true),
        }
    }
}

/// Parses the experiment switch. Everything unrecognized is off: this is not a user-facing
/// setting, and a typo must not silently change text rendering.
pub(super) fn experiment(value: Option<&str>) -> Option<Experiment> {
    let value = value?.trim().to_ascii_lowercase();
    match value.as_str() {
        "light" => Some(Experiment::Light),
        "normal" => Some(Experiment::Normal),
        "linear" => Some(Experiment::Linear),
        _ => None,
    }
}

/// Everything needed to rasterize one glyph through the experiment.
pub(super) struct GlyphRequest {
    pub(super) slot: usize,
    pub(super) bytes: &'static [u8],
    pub(super) index: u32,
    pub(super) glyph_id: u16,
    pub(super) em: u32,
    pub(super) advance: i32,
}

/// Hinted scaler cache. One skrifa font is shared by every size of the same candidate slot;
/// the scaler itself is cached per slot and integral em size because hinting setup is expensive.
pub(super) struct Hinting {
    options: HintOptions,
    fonts: HashMap<usize, SkrifaFont>,
    scalers: HashMap<(usize, u32), ScalerFont>,
}

impl Hinting {
    pub(super) fn from_env() -> Option<Self> {
        experiment(std::env::var(TEXT_HINTING_VAR).ok().as_deref()).map(Self::new)
    }

    pub(super) fn new(experiment: Experiment) -> Self {
        Self {
            options: experiment.options(),
            fonts: HashMap::new(),
            scalers: HashMap::new(),
        }
    }

    fn scaler(
        &mut self,
        slot: usize,
        bytes: &'static [u8],
        index: u32,
        em: u32,
    ) -> Option<&mut ScalerFont> {
        if !self.scalers.contains_key(&(slot, em)) {
            let font = match self.fonts.get(&slot) {
                Some(font) => font.clone(),
                None => {
                    let font = SkrifaFont::new(bytes, index)?;
                    self.fonts.insert(slot, font.clone());
                    font
                }
            };
            let scaler = ScalerFont::hinted(font, em as f32, self.options);
            self.scalers.insert((slot, em), scaler);
        }
        self.scalers.get_mut(&(slot, em))
    }

    /// Rasterizes one hinted outline. `advance` intentionally remains the linear ab_glyph
    /// advance used by the control path: the experiment changes coverage, not pikna's layout.
    /// `None` means that skrifa could not produce this outline and the caller should use the
    /// ordinary ab_glyph path instead.
    pub(super) fn rasterize(&mut self, request: GlyphRequest, lut: &[u8; 256]) -> Option<Glyph> {
        let scaler = self.scaler(request.slot, request.bytes, request.index, request.em)?;
        let outline = scaler.outline(SkrifaGlyphId::new(u32::from(request.glyph_id)))?;
        let mut path = Vec::new();
        outline.draw(DrawMemory::Scratch, &mut path).ok()?;
        Some(rasterize_path(&path, request.advance, lut))
    }
}

/// Rasterizes a path in font convention (y up, baseline at y = 0) into Glyph's screen
/// convention (y down, `top` relative to the baseline).
fn rasterize_path(path: &[PathElement], advance: i32, lut: &[u8; 256]) -> Glyph {
    let Some((min_x, min_y, max_x, max_y)) = path_bounds(path) else {
        return empty_glyph(advance);
    };
    let left = min_x.floor() as i32;
    let right = max_x.ceil() as i32;
    let top = (-max_y).floor() as i32;
    let bottom = (-min_y).ceil() as i32;
    let w = (right - left).max(0) as usize;
    let h = (bottom - top).max(0) as usize;
    if w == 0 || h == 0 {
        return empty_glyph(advance);
    }

    let mut rasterizer = Rasterizer::new(w, h);
    feed_path(&mut rasterizer, path, left, top);
    let mut coverage = vec![0u8; w * h];
    rasterizer.for_each_pixel(|index, alpha| {
        let raw = (alpha * 255.0).round().clamp(0.0, 255.0) as usize;
        coverage[index] = lut[raw];
    });
    Glyph {
        w,
        h,
        left,
        top,
        advance,
        lcd: false,
        coverage,
    }
}

fn empty_glyph(advance: i32) -> Glyph {
    Glyph {
        w: 0,
        h: 0,
        left: 0,
        top: 0,
        advance,
        lcd: false,
        coverage: Vec::new(),
    }
}

/// Conservative control-polygon bounds. Bézier curves never leave their control polygon, so
/// the raster target is always large enough; a little slack at curved edges is harmless because
/// transparent pixels do not change the composed text mask.
fn path_bounds(path: &[PathElement]) -> Option<(f32, f32, f32, f32)> {
    let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
    let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut extend = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    for element in path {
        match *element {
            PathElement::MoveTo { x, y } | PathElement::LineTo { x, y } => extend(x, y),
            PathElement::QuadTo { cx0, cy0, x, y } => {
                extend(cx0, cy0);
                extend(x, y);
            }
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => {
                extend(cx0, cy0);
                extend(cx1, cy1);
                extend(x, y);
            }
            PathElement::Close => {}
        }
    }
    min_x.is_finite().then_some((min_x, min_y, max_x, max_y))
}

/// Feeds closed font contours to the coverage rasterizer after flipping y and translating the
/// control bounds to raster coordinates.
fn feed_path(rasterizer: &mut Rasterizer, path: &[PathElement], left: i32, top: i32) {
    let map = |x: f32, y: f32| point(x - left as f32, -y - top as f32);
    let mut current: Option<Point> = None;
    let mut start: Option<Point> = None;

    for element in path {
        match *element {
            PathElement::MoveTo { x, y } => {
                close_contour(rasterizer, current, start);
                let p = map(x, y);
                current = Some(p);
                start = Some(p);
            }
            PathElement::LineTo { x, y } => {
                let p = map(x, y);
                if let Some(from) = current {
                    rasterizer.draw_line(from, p);
                }
                current = Some(p);
            }
            PathElement::QuadTo { cx0, cy0, x, y } => {
                let control = map(cx0, cy0);
                let p = map(x, y);
                if let Some(from) = current {
                    rasterizer.draw_quad(from, control, p);
                }
                current = Some(p);
            }
            PathElement::CurveTo {
                cx0,
                cy0,
                cx1,
                cy1,
                x,
                y,
            } => {
                let control0 = map(cx0, cy0);
                let control1 = map(cx1, cy1);
                let p = map(x, y);
                if let Some(from) = current {
                    rasterizer.draw_cubic(from, control0, control1, p);
                }
                current = Some(p);
            }
            PathElement::Close => {
                close_contour(rasterizer, current, start);
                current = start;
            }
        }
    }
    close_contour(rasterizer, current, start);
}

fn close_contour(rasterizer: &mut Rasterizer, current: Option<Point>, start: Option<Point>) {
    if let (Some(current), Some(start)) = (current, start) {
        rasterizer.draw_line(current, start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity_lut() -> [u8; 256] {
        std::array::from_fn(|i| i as u8)
    }

    #[test]
    fn the_experiment_is_off_unless_a_known_mode_is_named() {
        assert_eq!(experiment(None), None);
        for value in ["", "off", "0", "yes", "LIGHTER", " lightx"] {
            assert_eq!(experiment(Some(value)), None, "{value:?}");
        }
        assert_eq!(experiment(Some("light")), Some(Experiment::Light));
        assert_eq!(experiment(Some("NORMAL")), Some(Experiment::Normal));
        assert_eq!(experiment(Some(" linear ")), Some(Experiment::Linear));
    }

    #[test]
    fn font_y_up_paths_are_flipped_into_screen_y_down_coverage() {
        // A 10x10 square sitting on the baseline in font coordinates.
        let path = vec![
            PathElement::MoveTo { x: 0.0, y: 0.0 },
            PathElement::LineTo { x: 10.0, y: 0.0 },
            PathElement::LineTo { x: 10.0, y: 10.0 },
            PathElement::LineTo { x: 0.0, y: 10.0 },
            PathElement::Close,
        ];
        let glyph = rasterize_path(&path, 11, &identity_lut());
        assert_eq!((glyph.left, glyph.top), (0, -10));
        assert_eq!((glyph.w, glyph.h), (10, 10));
        assert_eq!(glyph.advance, 11);
        assert_eq!(glyph.coverage[5 * glyph.w + 5], 255);
    }

    #[test]
    fn empty_paths_keep_their_advance_without_ink() {
        let glyph = rasterize_path(&[], 7, &identity_lut());
        assert_eq!((glyph.w, glyph.h), (0, 0));
        assert_eq!(glyph.advance, 7);
        assert!(glyph.coverage.is_empty());
    }

    #[test]
    fn a_real_font_produces_coverage_through_the_skrifa_path() {
        use ab_glyph::{Font, FontRef};

        let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf") else {
            eprintln!("DejaVuSans.ttf is not installed; skipping");
            return;
        };
        let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        let font = FontRef::try_from_slice(bytes).expect("DejaVu Sans should parse");
        let id = font.glyph_id('H');
        assert_ne!(id.0, 0);
        let lut = identity_lut();
        let control = super::super::raster_slot::rasterize_unhinted(&font, id, 16, &lut);

        let skrifa_font = SkrifaFont::new(bytes, 0).expect("DejaVu Sans should parse in skrifa");
        let probe = ScalerFont::hinted(skrifa_font, 16.0, Experiment::Light.options());
        assert!(
            probe.is_hinted(),
            "DejaVu Sans has bytecode instructions and should be hinted"
        );

        let mut hinting = Hinting::new(Experiment::Light);
        let request = GlyphRequest {
            slot: 0,
            bytes,
            index: 0,
            glyph_id: id.0,
            em: 16,
            advance: control.advance,
        };
        let glyph = hinting
            .rasterize(request, &lut)
            .expect("DejaVu Sans should have a scalable H outline");
        assert!(glyph.w > 0 && glyph.h > 0, "H should have bounds");
        assert!(glyph.top < 0, "H should rise above the baseline");
        assert!(
            glyph.coverage.iter().any(|&coverage| coverage > 200),
            "H should have solid stems"
        );
        assert_eq!(glyph.advance, control.advance);
        assert!(
            glyph.w != control.w
                || glyph.h != control.h
                || glyph.left != control.left
                || glyph.top != control.top
                || glyph.coverage != control.coverage,
            "hinting should change DejaVu Sans H at 16 px"
        );
    }
}
