//! Reusable compact floating popovers:
//! - Graphical dropdown lists (`DropList`) and 4×5 counter grid (`CounterGrid`)
//! - Corner-radius slider popover (`CornerRadius`) with compact spinbox
//! - True 2D Saturation×Value + Hue + Alpha checkerboard color picker (`ColorPicker`)
//!   with eyedropper trigger and 8 custom color slots
//! - Text outline & text background popovers (`TextOutline`, `TextBg`)
//! - Compact output options card (`OutputMenu`) with checkboxes, spinboxes, and swatches
//!
//! All dimensions scale from `em` via [`CompactMetrics`] (calibrated so `em = 14`
//! matches crisp 1× desktop proportions and `em = 28` scales 2× on HiDPI displays).
//! All UI chrome colors come from [`crate::theme::CompactTheme`]; no i18n crate is
//! required because localized labels are supplied in [`PopupSpec`].

use crate::canvas::{ring, Canvas};
use crate::color::{hex_digits_of, hsv_to_rgb};
use crate::form::{
    draw_alpha_swatch, draw_checker_rect, draw_drop_visual, draw_rainbow_corner, DropVisual, Rect,
};
use crate::icons::{self, Icon};
use crate::text::Text;
use crate::theme::CompactTheme;

/// Font size presets commonly offered in a compact text-size dropdown.
pub const FONT_PRESETS: [u32; 11] = [10, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];

/// Maximum visible rows in a floating `DropList` before enabling a vertical scrollbar.
pub const DROP_MAX_VISIBLE: usize = 8;

/// Initial scroll offset centering `selected` within a `DROP_MAX_VISIBLE`-row window.
pub fn drop_initial_scroll(len: usize, selected: usize) -> usize {
    if len <= DROP_MAX_VISIBLE {
        0
    } else {
        selected
            .saturating_sub(DROP_MAX_VISIBLE / 2)
            .min(len - DROP_MAX_VISIBLE)
    }
}

/// Quick mini-palette swatches shown inside `TextOutline`, `TextBg`, and `OutputMenu`.
const MINI_SWATCHES: [u32; 10] = [
    0xFF00_0000, // theme: semantic
    0xFF80_8080, // theme: semantic
    0xFFFF_FFFF, // theme: semantic
    0xFFED_1C24, // theme: semantic
    0xFFFF_7F27, // theme: semantic
    0xFFFF_F200, // theme: semantic
    0xFF22_B14C, // theme: semantic
    0xFF00_A2E8, // theme: semantic
    0xFF3F_48CC, // theme: semantic
    0xFFA3_49A4, // theme: semantic
];

/// `em`-proportional metrics for compact floating popovers.
/// At `em = 14` these reproduce the calibrated desktop pixel layout
/// (`OutputMenu` `162×90`, spinbox `44×20`, checkbox `13×13`, swatch `18×18`).
#[derive(Clone, Copy, Debug)]
struct CompactMetrics {
    em: i32,
    ui_em: u32,
    pad: i32,
    pad_sm: i32,
    gap: i32,
    gap_sm: i32,
    radius_sm: i32,
    spin_w: i32,
    spin_h: i32,
    spin_btn_w: i32,
    check_s: i32,
    swatch_s: i32,
    swatch_row_h: i32,
    track_h: i32,
    thumb_s: i32,
}

impl CompactMetrics {
    fn new(em: u32) -> Self {
        let em = em.max(8) as i32;
        let s = |k: f32| (em as f32 * k).round() as i32;
        let ui_em = ((em as f32) * 0.88).round().max(10.0) as u32;
        let mut thumb_s = s(0.79).max(9);
        if thumb_s % 2 == 0 {
            thumb_s += 1;
        }
        Self {
            em,
            ui_em,
            pad: s(0.71).max(6),
            pad_sm: s(0.57).max(4),
            gap: s(0.57).max(4),
            gap_sm: s(0.36).max(3),
            radius_sm: s(0.14).max(1),
            spin_w: s(3.15).max(32),
            spin_h: s(1.43).max(16),
            spin_btn_w: s(1.0).max(11),
            check_s: (ui_em as i32 + s(0.07).max(1)).max(11),
            swatch_s: s(1.29).max(14),
            swatch_row_h: s(1.43).max(16),
            track_h: s(0.21).max(2),
            thumb_s,
        }
    }

    fn output_menu_width(&self) -> i32 {
        self.em * 11 + self.em * 4 / 7
    }

    fn output_menu_layout(&self, w: i32) -> (i32, Rect, Rect) {
        let hdr_h = (self.em + self.pad_sm - 2).max(self.em + 4);
        let row_h = (self.em * 2 - 2).max(self.spin_h + self.gap_sm);
        let r0 = Rect::new(
            self.pad,
            self.pad_sm + hdr_h,
            (w - self.pad * 2).max(1),
            row_h,
        );
        let r1 = Rect::new(
            self.pad,
            self.pad_sm + hdr_h + row_h,
            (w - self.pad * 2).max(1),
            row_h,
        );
        (hdr_h, r0, r1)
    }

    fn card_corner_radius(&self, compact_list: bool) -> u32 {
        if cfg!(windows) {
            let base = if compact_list { 0.29 } else { 0.50 };
            ((self.em as f32 * base).round().max(2.0)) as u32
        } else {
            0
        }
    }

    fn scaled(&self, factor: f32) -> i32 {
        (self.em as f32 * factor).round() as i32
    }
}

/// Semantic popup payload rendered by a host floating window or offscreen canvas.
#[derive(Clone, Debug, PartialEq)]
pub enum PopupSpec {
    /// Vertical graphical list (line styles, caps, connectors, fonts, sizes, scales).
    DropList {
        anchor_id: &'static str,
        items: Vec<DropVisual>,
        selected: usize,
        scroll: usize,
    },
    /// Compact 4×5 grid (`1..=20`) for choosing the next sequential counter number.
    CounterGrid {
        anchor_id: &'static str,
        selected: u32,
    },
    /// Compact slider popover with spinbox beneath a rounded-rectangle toggle.
    CornerRadius {
        anchor_id: &'static str,
        label: String,
        value: usize,
        max: usize,
    },
    /// True 2D Saturation×Value gradient square + Hue strip + Alpha checkerboard slider +
    /// eyedropper button + cyclable Hex/RGB/HSV readout + 8 custom color slots (`+` saves current).
    ColorPicker {
        anchor_id: &'static str,
        h: f64,
        s: f64,
        v: f64,
        alpha: u8,
        rgb: u32,
        custom_slots: Vec<u32>,
        /// `0` = `#RRGGBB %`, `1` = `RGB`, `2` = `HSV`.
        readout_mode: u8,
    },
    /// Floating popover for text outline: toggle, width spinbox, auto button, mini swatches.
    TextOutline {
        anchor_id: &'static str,
        label: String,
        auto_label: String,
        enabled: bool,
        width: usize,
        color: u32,
        auto: bool,
    },
    /// Floating popover for text background box: toggle, alpha slider, auto button, mini swatches.
    TextBg {
        anchor_id: &'static str,
        label: String,
        auto_label: String,
        enabled: bool,
        color: u32,
        alpha: u8,
        auto: bool,
    },
    /// Floating output options menu: Shadow & Border checkboxes, spinboxes, and color swatches.
    OutputMenu {
        anchor_id: &'static str,
        title: String,
        shadow_label: String,
        border_label: String,
        shadow_on: bool,
        shadow_px: usize,
        shadow_color: u32,
        border_on: bool,
        border_px: usize,
        border_color: u32,
        /// `0` = none, `1` = editing shadow color, `2` = editing border color.
        picking_color: u8,
    },
}

/// User action returned when interacting with a floating popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PopupAction {
    /// Picked item index in `DropList` (closes popup).
    PickDrop(&'static str, usize),
    /// Scrolled `DropList` top visible row index (keeps popup open).
    ScrollDrop(usize),
    /// Picked counter number `1..=20` in `CounterGrid` (closes popup).
    PickCounter(u32),
    /// Updated corner radius from slider drag/spin/wheel (keeps popup open).
    SetCornerRadius(usize),
    /// Updated HSV color from 2D SV square or Hue bar (keeps popup open).
    SetHsv(f64, f64, f64),
    /// Updated opacity alpha (`3..=255`) from the ColorPicker alpha slider.
    SetAlpha(u8),
    /// Picked a saved custom color slot from ColorPicker.
    PickCustomSlot(u32),
    /// Saved the current color into ColorPicker custom slots (`+`).
    SaveCustomSlot,
    /// Armed canvas eyedropper sampling from ColorPicker.
    StartEyedropper,
    /// Cycled ColorPicker footer readout format (`#HEX` -> `RGB` -> `HSV`).
    CycleColorReadout,
    /// Text outline popover actions.
    ToggleTextOutline,
    SetTextOutlineWidth(usize),
    SetTextOutlineColor(Option<u32>),
    /// Text background popover actions.
    ToggleTextBg,
    SetTextBgAlpha(u8),
    SetTextBgColor(Option<u32>),
    /// Output options menu actions.
    ToggleShadow,
    SetShadowPx(usize),
    SetShadowColor(u32),
    ToggleBorder,
    SetBorderPx(usize),
    SetBorderColor(u32),
    ToggleOutputColorPicker(u8),
}

/// Active drag state inside a floating popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupDrag {
    None,
    DropScroll,
    CornerSlider,
    ColorSv,
    ColorHue,
    ColorAlpha,
    TextBgAlpha,
}

impl PopupSpec {
    /// Whether this popup is a compact dropdown/grid (`RoundSmall`) rather than a card (`Round`).
    pub fn is_compact_list(&self) -> bool {
        matches!(
            self,
            PopupSpec::DropList { .. } | PopupSpec::CounterGrid { .. }
        )
    }

    pub fn anchor_id(&self) -> &'static str {
        match self {
            PopupSpec::DropList { anchor_id, .. }
            | PopupSpec::CounterGrid { anchor_id, .. }
            | PopupSpec::CornerRadius { anchor_id, .. }
            | PopupSpec::ColorPicker { anchor_id, .. }
            | PopupSpec::TextOutline { anchor_id, .. }
            | PopupSpec::TextBg { anchor_id, .. }
            | PopupSpec::OutputMenu { anchor_id, .. } => anchor_id,
        }
    }

    /// Physical pixel size `(w, h)` required for this popup at font size `em`.
    pub fn size(&self, em: u32, anchor_w: i32) -> (u32, u32) {
        let m = CompactMetrics::new(em);
        match self {
            PopupSpec::DropList { items, .. } => {
                let row_h = (m.em * 2 - m.scaled(0.29).max(2)).max(m.em + m.gap);
                let vis = items.len().clamp(1, DROP_MAX_VISIBLE);
                let sb_w = if items.len() > DROP_MAX_VISIBLE {
                    m.scaled(0.72).max(9)
                } else {
                    0
                };
                let w = anchor_w.max(m.em * 4 + m.pad + sb_w);
                let h = m.gap_sm * 2 + vis as i32 * row_h;
                (w as u32, h as u32)
            }
            PopupSpec::CounterGrid { .. } => {
                let cell = m.em * 2;
                let pad = m.scaled(0.43).max(4);
                let w = pad * 2 + 4 * cell;
                let h = pad * 2 + 5 * cell;
                (w as u32, h as u32)
            }
            PopupSpec::CornerRadius { .. } => {
                let w = m.em * 13 + m.gap;
                let h = m.em * 2 + m.pad;
                (w as u32, h as u32)
            }
            PopupSpec::ColorPicker { .. } => {
                let sv = (m.em * 11).max(m.scaled(10.0));
                let hue_w = m.scaled(1.5).max(m.em);
                let alpha_h = (m.em + 2).max(m.scaled(1.0));
                let foot_h = m.em * 2 + m.scaled(0.43);
                let slots_h = m.scaled(1.5) + 4;
                let w = m.pad + sv + m.gap + hue_w + m.pad;
                let h = m.pad + sv + m.gap + alpha_h + m.gap + foot_h + m.gap + slots_h + m.pad;
                (w as u32, h as u32)
            }
            PopupSpec::TextOutline { .. } | PopupSpec::TextBg { .. } => {
                let w = m.em * 15 + m.scaled(0.29);
                let row_h = m.em * 2;
                let h = m.pad_sm * 2 + row_h + m.gap_sm + m.swatch_row_h + m.gap_sm;
                (w as u32, h as u32)
            }
            PopupSpec::OutputMenu { picking_color, .. } => {
                let w = m.output_menu_width();
                let (_hdr_h, _r0, r1) = m.output_menu_layout(w);
                let pal_h = if *picking_color != 0 {
                    m.swatch_row_h + m.gap_sm + 1
                } else {
                    0
                };
                let h = r1.bottom() + pal_h + m.pad;
                (w as u32, h as u32)
            }
        }
    }

    /// Render the popup contents into `c` (`w × h` physical pixels).
    pub fn paint(&self, c: &mut Canvas, text: &mut Text, em: u32, hover: Option<(i32, i32)>) {
        let m = CompactMetrics::new(em);
        let em_u = m.em as u32;
        let theme = c.theme;
        let k = &theme.compact;
        let (card_bg, edge_col) = if self.is_compact_list() {
            (k.list_bg, k.card_edge)
        } else {
            (k.card_bg, k.card_edge)
        };
        let (w, h) = (c.w as i32, c.h as i32);
        c.fill_rect(0, 0, c.w, c.h, card_bg);
        let corner_r = m.card_corner_radius(self.is_compact_list()) as usize;
        c.stroke_round_rect(0, 0, c.w, c.h, corner_r, 1, edge_col);
        let lh = text.line_height(em_u);

        match self {
            PopupSpec::DropList {
                items,
                selected,
                scroll,
                ..
            } => {
                let row_h = (m.em * 2 - m.scaled(0.29).max(2)).max(m.em + m.gap);
                let vis = items.len().clamp(1, DROP_MAX_VISIBLE);
                let max_top = items.len().saturating_sub(vis);
                let top = (*scroll).min(max_top);
                let sb_w = if max_top > 0 {
                    m.scaled(0.72).max(9)
                } else {
                    0
                };
                let list_w = (w - 4 - sb_w).max(1);
                for row in 0..vis {
                    let idx = top + row;
                    let Some(visual) = items.get(idx) else {
                        break;
                    };
                    let r = Rect::new(2, m.gap_sm + row as i32 * row_h, list_w, row_h);
                    let is_sel = idx == *selected;
                    let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
                    if is_sel {
                        c.fill_rect(r.x, r.y, u(r.w), u(r.h), k.list_sel_bg);
                        stroke_1px(c, r, k.accent);
                    } else if is_hov {
                        c.fill_rect(r.x, r.y, u(r.w), u(r.h), k.hover_bg);
                    }
                    let area = Rect::new(r.x + 2, r.y, (r.w - 4).max(4), r.h);
                    draw_drop_visual(c, text, em_u, area, visual, k.icon);
                }
                if sb_w > 0 {
                    let tr_x = w - sb_w - 2;
                    let tr_y = m.gap_sm;
                    let tr_h = (h - m.gap_sm * 2).max(8);
                    let track = Rect::new(tr_x, tr_y, sb_w, tr_h);
                    c.fill_rect(track.x, track.y, u(track.w), u(track.h), k.combo_bg);
                    let thumb_h = ((tr_h * vis as i32) / items.len().max(1) as i32).clamp(16, tr_h);
                    let avail = (tr_h - thumb_h).max(1);
                    let thumb_y = tr_y + (avail * top as i32) / max_top.max(1) as i32;
                    let thumb = Rect::new(
                        tr_x + 2,
                        thumb_y + 1,
                        (sb_w - 4).max(4),
                        (thumb_h - 2).max(6),
                    );
                    let hov = hover.is_some_and(|(hx, hy)| track.contains(hx, hy));
                    c.fill_round_rect(
                        thumb.x,
                        thumb.y,
                        u(thumb.w),
                        u(thumb.h),
                        2,
                        if hov { k.icon } else { k.check_edge },
                    );
                }
            }
            PopupSpec::CounterGrid { selected, .. } => {
                let cell = m.em * 2;
                let pad = m.scaled(0.43).max(4);
                for n in 1..=20u32 {
                    let idx = (n - 1) as i32;
                    let col = idx % 4;
                    let row = idx / 4;
                    let r = Rect::new(pad + col * cell, pad + row * cell, cell, cell);
                    let is_sel = n == *selected;
                    let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
                    if is_sel {
                        c.fill_rect(r.x + 1, r.y + 1, u(r.w - 2), u(r.h - 2), k.accent);
                    } else if is_hov {
                        c.fill_rect(r.x + 1, r.y + 1, u(r.w - 2), u(r.h - 2), k.hover_bg);
                    }
                    let s = n.to_string();
                    let tw = text.width(&s, em_u);
                    let fg = if is_sel { k.icon_on } else { k.icon };
                    text.draw(c, r.x + (r.w - tw) / 2, r.y + (r.h - lh) / 2, &s, em_u, fg);
                }
            }
            PopupSpec::CornerRadius {
                label, value, max, ..
            } => {
                let lw = text.width(label, em_u);
                text.draw(c, m.pad_sm, (h - lh) / 2, label, em_u, k.icon);
                let (lo, hi, spin_r) = corner_parts(&m, w, h, lw);
                draw_mini_slider(c, &m, lo, hi, h / 2, *value as f64 / (*max).max(1) as f64);
                draw_compact_spinbox(c, text, &m, spin_r, &format!("{value}"), hover, k);
            }
            PopupSpec::ColorPicker {
                h: hue,
                s,
                v,
                alpha,
                rgb,
                custom_slots,
                readout_mode,
                ..
            } => {
                let (sv_r, hue_r, alpha_r, foot_r, slots_r) = color_picker_rects(&m, w, h);
                for py in 0..sv_r.h {
                    let vf = 1.0 - f64::from(py) / f64::from((sv_r.h - 1).max(1));
                    for px in 0..sv_r.w {
                        let sf = f64::from(px) / f64::from((sv_r.w - 1).max(1));
                        let col = hsv_to_rgb(*hue, sf * 100.0, vf * 100.0);
                        c.fill_rect(sv_r.x + px, sv_r.y + py, 1, 1, col);
                    }
                }
                stroke_1px(c, sv_r, theme.form.field_edge);
                let cx =
                    sv_r.x + ((*s / 100.0).clamp(0.0, 1.0) * f64::from(sv_r.w - 1)).round() as i32;
                let cy = sv_r.y
                    + ((1.0 - (*v / 100.0).clamp(0.0, 1.0)) * f64::from(sv_r.h - 1)).round() as i32;
                let ring_r = (m.em as f64 * 0.39).max(4.5);
                ring(c, cx, cy, ring_r, 0xFF00_0000); // theme: semantic
                ring(c, cx, cy, ring_r - 1.0, 0xFFFF_FFFF); // theme: semantic

                for py in 0..hue_r.h {
                    let hf = f64::from(py) / f64::from((hue_r.h - 1).max(1)) * 360.0;
                    let col = hsv_to_rgb(hf, 100.0, 100.0);
                    c.fill_rect(hue_r.x, hue_r.y + py, u(hue_r.w), 1, col);
                }
                stroke_1px(c, hue_r, theme.form.field_edge);
                let hy = hue_r.y
                    + ((hue.rem_euclid(360.0) / 360.0) * f64::from(hue_r.h - 1)).round() as i32;
                let ind_h = m.scaled(0.36).max(4);
                let ind = Rect::new(
                    hue_r.x - 1,
                    (hy - ind_h / 2).clamp(hue_r.y, hue_r.bottom() - ind_h + 1),
                    hue_r.w + 2,
                    ind_h,
                );
                stroke_1px(c, ind, 0xFF00_0000); // theme: semantic
                stroke_1px(
                    c,
                    Rect::new(ind.x + 1, ind.y + 1, ind.w - 2, ind.h - 2),
                    0xFFFF_FFFF, // theme: semantic
                );

                let cell_ck = m.scaled(0.29).max(3);
                draw_checker_rect(c, alpha_r, cell_ck);
                let sr = (rgb >> 16) & 255;
                let sg = (rgb >> 8) & 255;
                let sb = rgb & 255;
                for px in 0..alpha_r.w {
                    let t = f64::from(px) / f64::from((alpha_r.w - 1).max(1));
                    let a = (t * 255.0).round() as u32;
                    let inv = 255 - a;
                    for py in 0..alpha_r.h {
                        let bg = if ((px / cell_ck) + (py / cell_ck)) % 2 == 0 {
                            255u32
                        } else {
                            204u32
                        };
                        let rr = (sr * a + bg * inv + 127) / 255;
                        let gg = (sg * a + bg * inv + 127) / 255;
                        let bb = (sb * a + bg * inv + 127) / 255;
                        c.fill_rect(
                            alpha_r.x + px,
                            alpha_r.y + py,
                            1,
                            1,
                            0xFF00_0000 | (rr << 16) | (gg << 8) | bb, // theme: semantic
                        );
                    }
                }
                stroke_1px(c, alpha_r, theme.form.field_edge);
                let ax = alpha_r.x
                    + (f64::from(*alpha) / 255.0 * f64::from(alpha_r.w - 1)).round() as i32;
                let aind = Rect::new(
                    (ax - ind_h / 2).clamp(alpha_r.x, alpha_r.right() - ind_h + 1),
                    alpha_r.y - 1,
                    ind_h,
                    alpha_r.h + 2,
                );
                stroke_1px(c, aind, 0xFF00_0000); // theme: semantic
                stroke_1px(
                    c,
                    Rect::new(aind.x + 1, aind.y + 1, aind.w - 2, aind.h - 2),
                    0xFFFF_FFFF, // theme: semantic
                );

                let sw = Rect::new(foot_r.x, foot_r.y + 2, foot_r.h - 4, foot_r.h - 4);
                draw_alpha_swatch(c, sw, (u32::from(*alpha) << 24) | (rgb & 0x00FF_FFFF));
                stroke_1px(c, sw, theme.form.field_edge);
                let pct = (f64::from(*alpha) * 100.0 / 255.0).round() as u32;
                let readout = match readout_mode % 3 {
                    1 => format!("RGB {sr},{sg},{sb}"),
                    2 => format!("HSV {:.0}°,{:.0}%,{:.0}%", hue.rem_euclid(360.0), s, v),
                    _ => format!("#{} {}%", hex_digits_of(*rgb).to_ascii_uppercase(), pct),
                };
                let eye_r = eyedropper_rect(foot_r);
                let text_em = if readout_mode % 3 == 0 { em_u } else { m.ui_em };
                let tlh = text.line_height(text_em);
                let max_tw = (eye_r.x - (sw.right() + m.gap_sm) - 2).max(20);
                let shown_ro = text.ellipsize(&readout, text_em, max_tw);
                text.draw(
                    c,
                    sw.right() + m.gap_sm,
                    foot_r.y + (foot_r.h - tlh) / 2,
                    &shown_ro,
                    text_em,
                    theme.text,
                );
                let eye_hov = hover.is_some_and(|(hx, hy)| eye_r.contains(hx, hy));
                c.fill_round_rect(
                    eye_r.x,
                    eye_r.y,
                    u(eye_r.w),
                    u(eye_r.h),
                    m.radius_sm as usize + 1,
                    if eye_hov { k.hover_bg } else { k.combo_bg },
                );
                stroke_1px(c, eye_r, if eye_hov { k.accent } else { k.combo_edge });
                let side = (eye_r.h - m.pad_sm).max(12) as usize;
                let mask = icons::render(Icon::Eyedropper, side);
                c.blit_mask(
                    eye_r.x + (eye_r.w - side as i32) / 2,
                    eye_r.y + (eye_r.h - side as i32) / 2,
                    side,
                    side,
                    &mask,
                    k.icon,
                );

                let cell = (slots_r.h - 2).max(m.em);
                let gap = m.scaled(0.29).max(3);
                let add_r = Rect::new(slots_r.x, slots_r.y + 1, cell, cell);
                let add_hov = hover.is_some_and(|(hx, hy)| add_r.contains(hx, hy));
                c.fill_rect(
                    add_r.x,
                    add_r.y,
                    u(add_r.w),
                    u(add_r.h),
                    if add_hov { k.hover_bg } else { k.combo_bg },
                );
                stroke_1px(c, add_r, k.combo_edge);
                let pw = text.width("+", em_u);
                text.draw(
                    c,
                    add_r.x + (add_r.w - pw) / 2,
                    add_r.y + (add_r.h - lh) / 2,
                    "+",
                    em_u,
                    k.icon,
                );
                for idx in 0..8usize {
                    let sx = add_r.right() + gap + idx as i32 * (cell + gap);
                    if sx + cell > slots_r.right() {
                        break;
                    }
                    let sr_rect = Rect::new(sx, slots_r.y + 1, cell, cell);
                    if let Some(&col) = custom_slots.get(idx) {
                        c.fill_rect(
                            sr_rect.x,
                            sr_rect.y,
                            u(sr_rect.w),
                            u(sr_rect.h),
                            col | 0xFF00_0000,
                        );
                    } else {
                        draw_checker_rect(c, sr_rect, cell_ck);
                    }
                    let is_hov = hover.is_some_and(|(hx, hy)| sr_rect.contains(hx, hy));
                    stroke_1px(c, sr_rect, if is_hov { k.accent } else { k.swatch_edge });
                }
            }
            PopupSpec::TextOutline {
                label,
                auto_label,
                enabled,
                width,
                color,
                auto,
                ..
            } => {
                let row_h = m.em * 2;
                let r0 = Rect::new(m.pad_sm, m.pad_sm, w - m.pad_sm * 2, row_h);
                let cb = checkbox_rect(&m, r0);
                let cb_hov = hover.is_some_and(|(hx, hy)| cb.contains(hx, hy));
                draw_checkbox(c, &m, cb, *enabled, cb_hov, k);
                text.draw(
                    c,
                    cb.right() + m.gap_sm + 2,
                    r0.y + (r0.h - lh) / 2,
                    label,
                    em_u,
                    k.icon,
                );
                let spin_r = compact_spin_rect(&m, r0);
                draw_compact_spinbox(c, text, &m, spin_r, &format!("{width}"), hover, k);
                let sw_y = r0.bottom() + m.gap_sm;
                draw_auto_and_swatches(
                    c,
                    text,
                    &m,
                    auto_label,
                    m.pad_sm,
                    sw_y,
                    w - m.pad_sm * 2,
                    *auto,
                    *color,
                    hover,
                    k,
                );
            }
            PopupSpec::TextBg {
                label,
                auto_label,
                enabled,
                color,
                alpha,
                auto,
                ..
            } => {
                let row_h = m.em * 2;
                let r0 = Rect::new(m.pad_sm, m.pad_sm, w - m.pad_sm * 2, row_h);
                let cb = checkbox_rect(&m, r0);
                let cb_hov = hover.is_some_and(|(hx, hy)| cb.contains(hx, hy));
                draw_checkbox(c, &m, cb, *enabled, cb_hov, k);
                text.draw(
                    c,
                    cb.right() + m.gap_sm + 2,
                    r0.y + (r0.h - lh) / 2,
                    label,
                    em_u,
                    k.icon,
                );
                let (lo, hi) = text_bg_slider_span(&m, r0);
                draw_mini_slider(c, &m, lo, hi, r0.y + r0.h / 2, f64::from(*alpha) / 255.0);
                let pct = format!("{}%", (f64::from(*alpha) * 100.0 / 255.0).round() as u32);
                let pw = text.width(&pct, em_u);
                text.draw(
                    c,
                    r0.right() - pw,
                    r0.y + (r0.h - lh) / 2,
                    &pct,
                    em_u,
                    k.icon,
                );
                let sw_y = r0.bottom() + m.gap_sm;
                draw_auto_and_swatches(
                    c,
                    text,
                    &m,
                    auto_label,
                    m.pad_sm,
                    sw_y,
                    w - m.pad_sm * 2,
                    *auto,
                    *color,
                    hover,
                    k,
                );
            }
            PopupSpec::OutputMenu {
                title,
                shadow_label,
                border_label,
                shadow_on,
                shadow_px,
                shadow_color,
                border_on,
                border_px,
                border_color,
                picking_color,
                ..
            } => {
                let ulh = text.line_height(m.ui_em);
                let (hdr_h, r0, r1) = m.output_menu_layout(w);
                text.draw(
                    c,
                    m.pad + 2,
                    m.pad_sm + (hdr_h - ulh) / 2,
                    title,
                    m.ui_em,
                    k.icon,
                );
                draw_output_row(
                    c,
                    text,
                    &m,
                    r0,
                    shadow_label,
                    *shadow_on,
                    *shadow_px,
                    *shadow_color,
                    *picking_color == 1,
                    hover,
                    k,
                );
                draw_output_row(
                    c,
                    text,
                    &m,
                    r1,
                    border_label,
                    *border_on,
                    *border_px,
                    *border_color,
                    *picking_color == 2,
                    hover,
                    k,
                );
                if *picking_color != 0 {
                    let active_col = if *picking_color == 1 {
                        *shadow_color
                    } else {
                        *border_color
                    };
                    draw_mini_swatch_row(
                        c,
                        &m,
                        m.pad,
                        r1.bottom() + m.gap_sm - 1,
                        w - m.pad * 2,
                        active_col,
                        hover,
                        k,
                    );
                }
            }
        }
    }

    /// Handle left mouse button press at `(x, y)` inside the popup.
    pub fn mouse_down(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        em: u32,
        text: &mut Text,
    ) -> (Option<PopupAction>, PopupDrag) {
        let m = CompactMetrics::new(em);
        let em_u = m.em as u32;
        match self {
            PopupSpec::DropList {
                anchor_id,
                items,
                scroll,
                ..
            } => {
                let row_h = (m.em * 2 - m.scaled(0.29).max(2)).max(m.em + m.gap);
                let vis = items.len().clamp(1, DROP_MAX_VISIBLE);
                let max_top = items.len().saturating_sub(vis);
                let top = (*scroll).min(max_top);
                if max_top > 0 {
                    let sb_w = m.scaled(0.72).max(9);
                    let tr_x = w - sb_w - 2;
                    if x >= tr_x && x < w {
                        let tr_y = m.gap_sm;
                        let tr_h = (h - m.gap_sm * 2).max(8);
                        let t = ((y - tr_y) as f64 / tr_h as f64).clamp(0.0, 1.0);
                        let next = (t * max_top as f64).round() as usize;
                        return (
                            Some(PopupAction::ScrollDrop(next.min(max_top))),
                            PopupDrag::DropScroll,
                        );
                    }
                }
                let row = (y - m.gap_sm) / row_h;
                if y >= m.gap_sm && row >= 0 && (row as usize) < vis {
                    let idx = top + row as usize;
                    if idx < items.len() {
                        return (Some(PopupAction::PickDrop(anchor_id, idx)), PopupDrag::None);
                    }
                }
                (None, PopupDrag::None)
            }
            PopupSpec::CounterGrid { .. } => {
                let cell = m.em * 2;
                let pad = m.scaled(0.43).max(4);
                let col = (x - pad) / cell;
                let row = (y - pad) / cell;
                if x >= pad && y >= pad && (0..4).contains(&col) && (0..5).contains(&row) {
                    let n = (row * 4 + col + 1) as u32;
                    return (Some(PopupAction::PickCounter(n)), PopupDrag::None);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::CornerRadius {
                label, value, max, ..
            } => {
                let lw = text.width(label, em_u);
                let (lo, hi, spin_r) = corner_parts(&m, w, h, lw);
                if let Some(dir) = hit_compact_spinbox(&m, spin_r, x, y) {
                    let next = (*value as i32 + dir * 2).clamp(0, *max as i32) as usize;
                    return (Some(PopupAction::SetCornerRadius(next)), PopupDrag::None);
                }
                let val = slider_from_x(x, lo, hi, 0, *max);
                (
                    Some(PopupAction::SetCornerRadius(val)),
                    PopupDrag::CornerSlider,
                )
            }
            PopupSpec::ColorPicker {
                h: hue,
                s,
                v,
                custom_slots,
                ..
            } => {
                let (sv_r, hue_r, alpha_r, foot_r, slots_r) = color_picker_rects(&m, w, h);
                if sv_r.contains(x, y) {
                    let (ns, nv) = sv_from_xy(x, y, sv_r);
                    return (Some(PopupAction::SetHsv(*hue, ns, nv)), PopupDrag::ColorSv);
                }
                if hue_r.contains(x, y) {
                    let nh = hue_from_y(y, hue_r);
                    return (Some(PopupAction::SetHsv(nh, *s, *v)), PopupDrag::ColorHue);
                }
                if alpha_r.contains(x, y) {
                    let a = alpha_from_x(x, alpha_r);
                    return (Some(PopupAction::SetAlpha(a)), PopupDrag::ColorAlpha);
                }
                if eyedropper_rect(foot_r).contains(x, y) {
                    return (Some(PopupAction::StartEyedropper), PopupDrag::None);
                }
                let sw_end = foot_r.x + (foot_r.h - 4) + m.gap_sm;
                if foot_r.contains(x, y) && x >= sw_end && x < eyedropper_rect(foot_r).x {
                    return (Some(PopupAction::CycleColorReadout), PopupDrag::None);
                }
                if slots_r.contains(x, y) {
                    let cell = (slots_r.h - 2).max(m.em);
                    let gap = m.scaled(0.29).max(3);
                    let add_r = Rect::new(slots_r.x, slots_r.y + 1, cell, cell);
                    if add_r.contains(x, y) {
                        return (Some(PopupAction::SaveCustomSlot), PopupDrag::None);
                    }
                    let rel = x - (add_r.right() + gap);
                    if rel >= 0 {
                        let idx = (rel / (cell + gap)) as usize;
                        if let Some(&col) = custom_slots.get(idx) {
                            return (Some(PopupAction::PickCustomSlot(col)), PopupDrag::None);
                        }
                    }
                }
                (None, PopupDrag::None)
            }
            PopupSpec::TextOutline {
                auto_label, width, ..
            } => {
                let row_h = m.em * 2;
                let r0 = Rect::new(m.pad_sm, m.pad_sm, w - m.pad_sm * 2, row_h);
                if r0.contains(x, y) {
                    let spin_r = compact_spin_rect(&m, r0);
                    if let Some(dir) = hit_compact_spinbox(&m, spin_r, x, y) {
                        let next = (*width as i32 + dir).clamp(1, 8) as usize;
                        return (
                            Some(PopupAction::SetTextOutlineWidth(next)),
                            PopupDrag::None,
                        );
                    }
                    return (Some(PopupAction::ToggleTextOutline), PopupDrag::None);
                }
                let sw_y = r0.bottom() + m.gap_sm;
                if let Some(hit) =
                    hit_auto_or_swatch(text, &m, auto_label, m.pad_sm, sw_y, w - m.pad_sm * 2, x, y)
                {
                    return (Some(PopupAction::SetTextOutlineColor(hit)), PopupDrag::None);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::TextBg { auto_label, .. } => {
                let row_h = m.em * 2;
                let r0 = Rect::new(m.pad_sm, m.pad_sm, w - m.pad_sm * 2, row_h);
                if r0.contains(x, y) {
                    let (lo, hi) = text_bg_slider_span(&m, r0);
                    if x >= lo - m.gap_sm && x <= hi + m.gap_sm {
                        let a = slider_from_x(x, lo, hi, 26, 255) as u8;
                        return (Some(PopupAction::SetTextBgAlpha(a)), PopupDrag::TextBgAlpha);
                    }
                    return (Some(PopupAction::ToggleTextBg), PopupDrag::None);
                }
                let sw_y = r0.bottom() + m.gap_sm;
                if let Some(hit) =
                    hit_auto_or_swatch(text, &m, auto_label, m.pad_sm, sw_y, w - m.pad_sm * 2, x, y)
                {
                    return (Some(PopupAction::SetTextBgColor(hit)), PopupDrag::None);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::OutputMenu {
                shadow_px,
                border_px,
                picking_color,
                ..
            } => {
                let (_hdr_h, r0, r1) = m.output_menu_layout(w);
                if r0.contains(x, y) {
                    let (_cb, spin_r, sw_r) = output_row_parts(&m, r0);
                    if sw_r.contains(x, y) {
                        return (
                            Some(PopupAction::ToggleOutputColorPicker(
                                if *picking_color == 1 { 0 } else { 1 },
                            )),
                            PopupDrag::None,
                        );
                    }
                    if let Some(dir) = hit_compact_spinbox(&m, spin_r, x, y) {
                        let next = (*shadow_px as i32 + dir * 2).clamp(2, 64) as usize;
                        return (Some(PopupAction::SetShadowPx(next)), PopupDrag::None);
                    }
                    return (Some(PopupAction::ToggleShadow), PopupDrag::None);
                }
                if r1.contains(x, y) {
                    let (_cb, spin_r, sw_r) = output_row_parts(&m, r1);
                    if sw_r.contains(x, y) {
                        return (
                            Some(PopupAction::ToggleOutputColorPicker(
                                if *picking_color == 2 { 0 } else { 2 },
                            )),
                            PopupDrag::None,
                        );
                    }
                    if let Some(dir) = hit_compact_spinbox(&m, spin_r, x, y) {
                        let next = (*border_px as i32 + dir).clamp(1, 32) as usize;
                        return (Some(PopupAction::SetBorderPx(next)), PopupDrag::None);
                    }
                    return (Some(PopupAction::ToggleBorder), PopupDrag::None);
                }
                if *picking_color != 0 {
                    if let Some(col) =
                        hit_mini_swatch(&m, m.pad, r1.bottom() + m.gap_sm - 1, w - m.pad * 2, x, y)
                    {
                        return if *picking_color == 1 {
                            (Some(PopupAction::SetShadowColor(col)), PopupDrag::None)
                        } else {
                            (Some(PopupAction::SetBorderColor(col)), PopupDrag::None)
                        };
                    }
                }
                (None, PopupDrag::None)
            }
        }
    }

    /// Handle active mouse drag inside the popup.
    pub fn mouse_drag(
        &self,
        drag: PopupDrag,
        at: (i32, i32),
        size: (i32, i32),
        em: u32,
        text: &mut Text,
    ) -> Option<PopupAction> {
        let m = CompactMetrics::new(em);
        let (x, y) = at;
        let (w, h) = size;
        match (self, drag) {
            (PopupSpec::DropList { items, .. }, PopupDrag::DropScroll) => {
                let vis = items.len().clamp(1, DROP_MAX_VISIBLE);
                let max_top = items.len().saturating_sub(vis);
                if max_top == 0 {
                    return None;
                }
                let tr_y = m.gap_sm;
                let tr_h = (h - m.gap_sm * 2).max(8);
                let t = ((y - tr_y) as f64 / tr_h as f64).clamp(0.0, 1.0);
                Some(PopupAction::ScrollDrop(
                    (t * max_top as f64).round() as usize
                ))
            }
            (PopupSpec::CornerRadius { label, max, .. }, PopupDrag::CornerSlider) => {
                let lw = text.width(label, m.em as u32);
                let (lo, hi, _) = corner_parts(&m, w, h, lw);
                Some(PopupAction::SetCornerRadius(slider_from_x(
                    x, lo, hi, 0, *max,
                )))
            }
            (PopupSpec::ColorPicker { h: hue, .. }, PopupDrag::ColorSv) => {
                let (sv_r, _, _, _, _) = color_picker_rects(&m, w, h);
                let (ns, nv) = sv_from_xy(x, y, sv_r);
                Some(PopupAction::SetHsv(*hue, ns, nv))
            }
            (PopupSpec::ColorPicker { s, v, .. }, PopupDrag::ColorHue) => {
                let (_, hue_r, _, _, _) = color_picker_rects(&m, w, h);
                let nh = hue_from_y(y, hue_r);
                Some(PopupAction::SetHsv(nh, *s, *v))
            }
            (PopupSpec::ColorPicker { .. }, PopupDrag::ColorAlpha) => {
                let (_, _, alpha_r, _, _) = color_picker_rects(&m, w, h);
                Some(PopupAction::SetAlpha(alpha_from_x(x, alpha_r)))
            }
            (PopupSpec::TextBg { .. }, PopupDrag::TextBgAlpha) => {
                let row_h = m.em * 2;
                let r0 = Rect::new(m.pad_sm, m.pad_sm, w - m.pad_sm * 2, row_h);
                let (lo, hi) = text_bg_slider_span(&m, r0);
                Some(PopupAction::SetTextBgAlpha(
                    slider_from_x(x, lo, hi, 26, 255) as u8,
                ))
            }
            _ => None,
        }
    }

    /// Handle mouse wheel scrolled inside the popup.
    pub fn wheel(&self, delta: i32, y: i32, em: u32) -> Option<PopupAction> {
        let m = CompactMetrics::new(em);
        match self {
            PopupSpec::DropList { items, scroll, .. } => {
                let vis = items.len().clamp(1, DROP_MAX_VISIBLE);
                let max_top = items.len().saturating_sub(vis);
                if max_top == 0 {
                    return None;
                }
                let next = (*scroll as i32 - delta * 2).clamp(0, max_top as i32) as usize;
                Some(PopupAction::ScrollDrop(next))
            }
            PopupSpec::CornerRadius { value, max, .. } => {
                let next = (*value as i32 + delta * 2).clamp(0, *max as i32) as usize;
                Some(PopupAction::SetCornerRadius(next))
            }
            PopupSpec::TextOutline { width, .. } => {
                let next = (*width as i32 + delta).clamp(1, 8) as usize;
                Some(PopupAction::SetTextOutlineWidth(next))
            }
            PopupSpec::TextBg { alpha, .. } => {
                let next = (i32::from(*alpha) + delta * 15).clamp(26, 255) as u8;
                Some(PopupAction::SetTextBgAlpha(next))
            }
            PopupSpec::OutputMenu {
                shadow_px,
                border_px,
                ..
            } => {
                let (_hdr_h, r0, _r1) = m.output_menu_layout(m.output_menu_width());
                if y < r0.bottom() {
                    let next = (*shadow_px as i32 + delta * 2).clamp(2, 64) as usize;
                    Some(PopupAction::SetShadowPx(next))
                } else {
                    let next = (*border_px as i32 + delta).clamp(1, 32) as usize;
                    Some(PopupAction::SetBorderPx(next))
                }
            }
            PopupSpec::ColorPicker { h, s, v, .. } => {
                let nh = (*h + f64::from(delta) * 6.0).rem_euclid(360.0);
                Some(PopupAction::SetHsv(nh, *s, *v))
            }
            _ => None,
        }
    }
}

fn u(v: i32) -> usize {
    v.max(0) as usize
}

fn stroke_1px(c: &mut Canvas, r: Rect, color: u32) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    c.fill_rect(r.x, r.y, u(r.w), 1, color);
    c.fill_rect(r.x, r.bottom() - 1, u(r.w), 1, color);
    c.fill_rect(r.x, r.y, 1, u(r.h), color);
    c.fill_rect(r.right() - 1, r.y, 1, u(r.h), color);
}

fn checkbox_rect(m: &CompactMetrics, row: Rect) -> Rect {
    Rect::new(
        row.x + 2,
        row.y + (row.h - m.check_s) / 2,
        m.check_s,
        m.check_s,
    )
}

fn draw_checkbox(
    c: &mut Canvas,
    m: &CompactMetrics,
    cb: Rect,
    on: bool,
    hovered: bool,
    k: &CompactTheme,
) {
    let rad = m.radius_sm as usize;
    if on {
        c.fill_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), rad, k.accent);
        let mask = icons::render(Icon::Check, u(cb.w));
        c.blit_mask(cb.x, cb.y, u(cb.w), u(cb.h), &mask, k.icon_on);
    } else {
        c.fill_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), rad, k.combo_bg);
        let edge = if hovered { k.accent } else { k.check_edge };
        c.stroke_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), rad, 1, edge);
    }
}

fn draw_mini_slider(c: &mut Canvas, m: &CompactMetrics, lo: i32, hi: i32, cy: i32, frac: f64) {
    let k = &c.theme.compact;
    let frac = frac.clamp(0.0, 1.0);
    let tx = lo + ((hi - lo) as f64 * frac).round() as i32;
    let th = m.track_h;
    c.fill_rect(lo, cy - th / 2, u(hi - lo), u(th), k.track);
    if tx > lo {
        c.fill_rect(lo, cy - th / 2, u(tx - lo), u(th), k.accent);
    }
    let outer = m.thumb_s;
    let inner = (outer - 4).max(3);
    let r_out = outer as f32 / 2.0;
    let r_in = inner as f32 / 2.0;
    let x0 = (tx - outer / 2 - 1).max(0);
    let y0 = (cy - outer / 2 - 1).max(0);
    let side = (outer + 2) as usize;
    let mut omask = vec![0u8; side * side];
    let mut imask = vec![0u8; side * side];
    for yy in 0..side {
        for xx in 0..side {
            let d = ((x0 + xx as i32 - tx) as f32).hypot((y0 + yy as i32 - cy) as f32);
            omask[yy * side + xx] = ((r_out + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
            imask[yy * side + xx] = ((r_in + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    c.blit_mask(x0, y0, side, side, &omask, k.accent);
    c.blit_mask(x0, y0, side, side, &imask, 0xFFFF_FFFF); // theme: semantic
}

fn compact_spin_rect(m: &CompactMetrics, row: Rect) -> Rect {
    Rect::new(
        row.right() - m.spin_w,
        row.y + (row.h - m.spin_h) / 2,
        m.spin_w,
        m.spin_h,
    )
}

fn hit_compact_spinbox(m: &CompactMetrics, r: Rect, x: i32, y: i32) -> Option<i32> {
    if !r.contains(x, y) {
        return None;
    }
    if x >= r.right() - m.spin_btn_w - 1 {
        if y < r.y + r.h / 2 {
            Some(1)
        } else {
            Some(-1)
        }
    } else {
        None
    }
}

fn draw_compact_spinbox(
    c: &mut Canvas,
    text: &mut Text,
    m: &CompactMetrics,
    r: Rect,
    val_str: &str,
    hover: Option<(i32, i32)>,
    k: &CompactTheme,
) {
    let lh = text.line_height(m.ui_em);
    let btn_x = r.right() - m.spin_btn_w;
    let box_hovered = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
    let rad = m.radius_sm as usize;
    c.fill_round_rect(r.x, r.y, u(r.w), u(r.h), rad, k.combo_bg);
    if let Some((hx, hy)) = hover {
        if hx >= btn_x && hx < r.right() && hy >= r.y && hy < r.bottom() {
            let half = r.h / 2;
            let hy0 = if hy < r.y + half { r.y + 1 } else { r.y + half };
            let hh = if hy < r.y + half {
                half - 1
            } else {
                r.h - half - 1
            };
            c.fill_rect(btn_x, hy0, u(m.spin_btn_w - 1), u(hh), k.combo_chev_hover);
        }
    }
    let edge = if box_hovered { k.accent } else { k.combo_edge };
    c.stroke_round_rect(r.x, r.y, u(r.w), u(r.h), rad, 1, edge);
    let text_pad = m.scaled(0.43).max(4);
    text.draw(
        c,
        r.x + text_pad,
        r.y + (r.h - lh) / 2,
        val_str,
        m.ui_em,
        k.icon,
    );
    // Crisp stacked ▲ / ▼ stepper arrows with no internal vertical divider line.
    let cx = btn_x + m.spin_btn_w / 2;
    let cy = r.y + r.h / 2;
    let rows = m.scaled(0.21).max(3);
    let sep = m.scaled(0.21).max(2);
    let cy_up = cy - sep;
    let cy_dn = cy + sep;
    for row in 0..rows {
        let w = (1 + row * 2) as usize;
        c.fill_rect(cx - row, cy_up - rows / 2 + row, w, 1, k.icon);
        c.fill_rect(cx - row, cy_dn + rows / 2 - row, w, 1, k.icon);
    }
}

fn corner_parts(m: &CompactMetrics, w: i32, h: i32, label_w: i32) -> (i32, i32, Rect) {
    let r = Rect::new(0, 0, w - m.pad_sm, h);
    let spin_r = compact_spin_rect(m, r);
    let lo = (m.pad_sm + label_w + m.pad).min(spin_r.x - m.em * 2);
    let hi = (spin_r.x - m.pad).max(lo + m.em);
    (lo, hi, spin_r)
}

fn text_bg_slider_span(m: &CompactMetrics, row: Rect) -> (i32, i32) {
    let lo = row.x + m.em * 5 + m.gap;
    let hi = (row.right() - m.em * 3 - 4).max(lo + m.em * 2);
    (lo, hi)
}

fn eyedropper_rect(foot_r: Rect) -> Rect {
    let s = (foot_r.h - 4).max(20);
    Rect::new(foot_r.right() - s, foot_r.y + 2, s, s)
}

fn color_picker_rects(m: &CompactMetrics, w: i32, h: i32) -> (Rect, Rect, Rect, Rect, Rect) {
    let pad = m.pad;
    let gap = m.gap;
    let hue_w = m.scaled(1.5).max(m.em);
    let alpha_h = (m.em + 2).max(m.scaled(1.0));
    let foot_h = m.em * 2 + m.scaled(0.43);
    let slots_h = m.scaled(1.5) + 4;
    let sv_w = (w - pad * 2 - gap - hue_w).max(m.em * 4);
    let sv_h = (h - pad * 2 - gap * 3 - alpha_h - foot_h - slots_h).max(m.em * 4);
    let sv_r = Rect::new(pad, pad, sv_w, sv_h);
    let hue_r = Rect::new(sv_r.right() + gap, pad, hue_w, sv_h);
    let alpha_r = Rect::new(pad, sv_r.bottom() + gap, w - pad * 2, alpha_h);
    let foot_r = Rect::new(pad, alpha_r.bottom() + gap, w - pad * 2, foot_h);
    let slots_r = Rect::new(pad, foot_r.bottom() + gap, w - pad * 2, slots_h);
    (sv_r, hue_r, alpha_r, foot_r, slots_r)
}

fn output_row_parts(m: &CompactMetrics, row: Rect) -> (Rect, Rect, Rect) {
    let cb = checkbox_rect(m, row);
    let sw = Rect::new(
        row.right() - m.swatch_s,
        row.y + (row.h - m.swatch_s) / 2,
        m.swatch_s,
        m.swatch_s,
    );
    let spin_outer = Rect::new(row.x, row.y, sw.x - row.x - m.gap_sm - 1, row.h);
    let spin_r = compact_spin_rect(m, spin_outer);
    (cb, spin_r, sw)
}

#[allow(clippy::too_many_arguments)]
fn draw_output_row(
    c: &mut Canvas,
    text: &mut Text,
    m: &CompactMetrics,
    row: Rect,
    label: &str,
    on: bool,
    val: usize,
    color: u32,
    picking: bool,
    hover: Option<(i32, i32)>,
    k: &CompactTheme,
) {
    let lh = text.line_height(m.ui_em);
    let (cb, spin_r, sw_r) = output_row_parts(m, row);
    let cb_hov = hover.is_some_and(|(hx, hy)| cb.contains(hx, hy));
    draw_checkbox(c, m, cb, on, cb_hov, k);
    text.draw(
        c,
        cb.right() + m.gap_sm + 1,
        row.y + (row.h - lh) / 2,
        label,
        m.ui_em,
        k.icon,
    );
    draw_compact_spinbox(c, text, m, spin_r, &format!("{val}"), hover, k);
    c.fill_rect(sw_r.x, sw_r.y, u(sw_r.w), u(sw_r.h), color | 0xFF00_0000);
    draw_rainbow_corner(c, sw_r);
    let sw_hov = hover.is_some_and(|(hx, hy)| sw_r.contains(hx, hy));
    stroke_1px(
        c,
        sw_r,
        if picking || sw_hov {
            k.accent
        } else {
            k.cur_edge
        },
    );
}

fn auto_btn_rect(text: &mut Text, m: &CompactMetrics, label: &str, x: i32, y: i32) -> Rect {
    let w = (text.width(label, m.em as u32) + m.pad).max(m.em * 3 - 4);
    Rect::new(x, y, w, m.swatch_row_h)
}

#[allow(clippy::too_many_arguments)]
fn draw_auto_and_swatches(
    c: &mut Canvas,
    text: &mut Text,
    m: &CompactMetrics,
    auto_label: &str,
    x: i32,
    y: i32,
    w: i32,
    auto: bool,
    color: u32,
    hover: Option<(i32, i32)>,
    k: &CompactTheme,
) {
    let em_u = m.em as u32;
    let lh = text.line_height(em_u);
    let ar = auto_btn_rect(text, m, auto_label, x, y);
    let ahov = hover.is_some_and(|(hx, hy)| ar.contains(hx, hy));
    c.fill_round_rect(
        ar.x,
        ar.y,
        u(ar.w),
        u(ar.h),
        m.radius_sm as usize,
        if auto {
            k.accent
        } else if ahov {
            k.hover_bg
        } else {
            k.combo_bg
        },
    );
    stroke_1px(c, ar, if auto { k.accent } else { k.combo_edge });
    let lw = text.width(auto_label, em_u);
    text.draw(
        c,
        ar.x + (ar.w - lw) / 2,
        ar.y + (ar.h - lh) / 2,
        auto_label,
        em_u,
        if auto { k.icon_on } else { k.icon },
    );
    let sx = ar.right() + m.gap_sm + 1;
    draw_mini_swatch_row(
        c,
        m,
        sx,
        y,
        (x + w - sx).max(m.em + 6),
        if auto { 0 } else { color },
        hover,
        k,
    );
}

#[allow(clippy::too_many_arguments)]
fn hit_auto_or_swatch(
    text: &mut Text,
    m: &CompactMetrics,
    auto_label: &str,
    x: i32,
    y: i32,
    w: i32,
    px: i32,
    py: i32,
) -> Option<Option<u32>> {
    let ar = auto_btn_rect(text, m, auto_label, x, y);
    if ar.contains(px, py) {
        return Some(None);
    }
    let sx = ar.right() + m.gap_sm + 1;
    hit_mini_swatch(m, sx, y, (x + w - sx).max(m.em + 6), px, py).map(Some)
}

#[allow(clippy::too_many_arguments)]
fn draw_mini_swatch_row(
    c: &mut Canvas,
    m: &CompactMetrics,
    x: i32,
    y: i32,
    w: i32,
    active_col: u32,
    hover: Option<(i32, i32)>,
    k: &CompactTheme,
) {
    let count = MINI_SWATCHES.len() as i32;
    let gap = m.scaled(0.21).max(2);
    let sw = ((w - gap * (count - 1)) / count).max(m.scaled(0.8));
    for (i, &col) in MINI_SWATCHES.iter().enumerate() {
        let r = Rect::new(x + i as i32 * (sw + gap), y, sw, m.swatch_row_h);
        c.fill_rect(r.x, r.y, u(r.w), u(r.h), col | 0xFF00_0000);
        let is_sel = active_col != 0 && (col & 0x00FF_FFFF) == (active_col & 0x00FF_FFFF);
        let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        stroke_1px(
            c,
            r,
            if is_sel || is_hov {
                k.accent
            } else {
                k.swatch_edge
            },
        );
    }
}

fn hit_mini_swatch(m: &CompactMetrics, x: i32, y: i32, w: i32, px: i32, py: i32) -> Option<u32> {
    if py < y || py >= y + m.swatch_row_h {
        return None;
    }
    let count = MINI_SWATCHES.len() as i32;
    let gap = m.scaled(0.21).max(2);
    let sw = ((w - gap * (count - 1)) / count).max(m.scaled(0.8));
    let rel = px - x;
    if rel < 0 {
        return None;
    }
    let idx = (rel / (sw + gap)) as usize;
    let off = rel % (sw + gap);
    if off < sw {
        MINI_SWATCHES.get(idx).copied()
    } else {
        None
    }
}

fn slider_from_x(x: i32, lo: i32, hi: i32, min: usize, max: usize) -> usize {
    let t = if hi > lo {
        ((x - lo) as f64 / (hi - lo) as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (min as f64 + t * (max - min) as f64)
        .round()
        .clamp(min as f64, max as f64) as usize
}

fn alpha_from_x(x: i32, alpha_r: Rect) -> u8 {
    let t = ((x - alpha_r.x) as f64 / (alpha_r.w - 1).max(1) as f64).clamp(0.0, 1.0);
    (t * 255.0).round().clamp(3.0, 255.0) as u8
}

fn sv_from_xy(x: i32, y: i32, sv_r: Rect) -> (f64, f64) {
    let sf = ((x - sv_r.x) as f64 / (sv_r.w - 1).max(1) as f64).clamp(0.0, 1.0);
    let vf = 1.0 - ((y - sv_r.y) as f64 / (sv_r.h - 1).max(1) as f64).clamp(0.0, 1.0);
    ((sf * 100.0).round(), (vf * 100.0).round())
}

fn hue_from_y(y: i32, hue_r: Rect) -> f64 {
    let hf = ((y - hue_r.y) as f64 / (hue_r.h - 1).max(1) as f64).clamp(0.0, 1.0);
    (hf * 360.0).round().clamp(0.0, 359.0)
}
