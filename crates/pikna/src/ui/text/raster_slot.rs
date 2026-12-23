//! Rasterization for a glyph in a font slot that `Text` has already chosen.

use ab_glyph::{point, Font, FontRef, GlyphId, ScaleFont};

use super::{px_scale, Glyph, Text};

/// Rasterizes with the hidden platform experiment when it is enabled, otherwise with the
/// established unhinted ab_glyph path.
pub(super) fn rasterize_slot(
    text: &mut Text,
    slot: usize,
    id: GlyphId,
    em: u32,
    lut: &[u8; 256],
) -> Option<Glyph> {
    #[cfg(all(target_os = "linux", feature = "text-hinting"))]
    if let Some(g) = hinted_glyph(text, slot, id, em, lut) {
        return Some(g);
    }
    let font = text.font(slot)?;
    Some(rasterize_unhinted(font, id, em, lut))
}

/// Tries the hidden Linux hinting experiment. Any scaler or outline failure falls back to the
/// established unhinted ab_glyph rasterization rather than losing text.
#[cfg(all(target_os = "linux", feature = "text-hinting"))]
fn hinted_glyph(
    text: &mut Text,
    slot: usize,
    id: GlyphId,
    em: u32,
    lut: &[u8; 256],
) -> Option<Glyph> {
    text.font(slot)?;
    let (bytes, index, advance) = match &text.slots[slot] {
        super::Slot::Ready(face) => {
            let scale = px_scale(&face.font, em as f32);
            (
                face.bytes,
                face.index,
                face.font.as_scaled(scale).h_advance(id).round() as i32,
            )
        }
        _ => return None,
    };
    let request = super::skrifa_hint::GlyphRequest {
        slot,
        bytes,
        index,
        glyph_id: id.0,
        em,
        advance,
    };
    text.hinting.as_mut()?.rasterize(request, lut)
}

/// Rasterizes with ab_glyph, without font hinting. This is the control path on every platform.
pub(super) fn rasterize_unhinted(
    font: &FontRef<'static>,
    id: GlyphId,
    em: u32,
    lut: &[u8; 256],
) -> Glyph {
    let scale = px_scale(font, em as f32);
    let advance = font.as_scaled(scale).h_advance(id).round() as i32;
    let glyph = id.with_scale_and_position(scale, point(0.0, 0.0));
    match font.outline_glyph(glyph) {
        Some(outline) => {
            let b = outline.px_bounds();
            let (w, h) = (b.width().ceil() as usize, b.height().ceil() as usize);
            let mut coverage = vec![0u8; w * h];
            outline.draw(|x, y, c| {
                let (x, y) = (x as usize, y as usize);
                if x < w && y < h {
                    let raw = (c * 255.0).round().clamp(0.0, 255.0) as usize;
                    coverage[y * w + x] = lut[raw];
                }
            });
            Glyph {
                w,
                h,
                left: b.min.x.floor() as i32,
                top: b.min.y.floor() as i32,
                advance,
                lcd: false,
                coverage,
            }
        }
        // 空格等没有轮廓的字符：只占位
        None => Glyph {
            w: 0,
            h: 0,
            left: 0,
            top: 0,
            advance,
            lcd: false,
            coverage: Vec::new(),
        },
    }
}
