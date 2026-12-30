//! Pure ARGB/HSV/hex color conversion helpers shared across UI controls.

/// Parse `#rrggbb` or `rrggbb` into an opaque `0xFFRRGGBB` color.
pub fn parse_hex_color(text: &str) -> Option<u32> {
    let trimmed = text.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(hex, 16)
            .ok()
            .map(|rgb| 0xFF00_0000 | rgb)
    } else {
        None
    }
}

/// Format an opaque color as six lowercase hex digits (`rrggbb`).
pub fn hex_digits_of(color: u32) -> String {
    format!("{:06x}", color & 0x00FF_FFFF)
}

/// Convert an opaque ARGB color to `(hue_deg, sat_pct, val_pct)` rounded to integers.
pub fn rgb_to_hsv(argb: u32) -> (f64, f64, f64) {
    let r = f64::from((argb >> 16) & 255) / 255.0;
    let g = f64::from((argb >> 8) & 255) / 255.0;
    let b = f64::from(argb & 255) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { (d / max) * 100.0 };
    (h.round(), s.round(), (max * 100.0).round())
}

/// Convert `(hue_deg, sat_pct, val_pct)` into an opaque `0xFFRRGGBB` color.
pub fn hsv_to_rgb(h: f64, s_pct: f64, v_pct: f64) -> u32 {
    let s = (s_pct / 100.0).clamp(0.0, 1.0);
    let v = (v_pct / 100.0).clamp(0.0, 1.0);
    let c = v * s;
    let hh = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hh % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hh.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}
