//! Interactive floating visual popups for the Snipaste-aligned annotation toolbar:
//! - Graphical dropdown lists (5 line styles, 8 start/end caps, 3 magnifier connectors,
//!   font families, font sizes, counter scales, and a compact 4×5 counter number grid)
//! - Corner-radius slider popover with `[-]`/`[+]` spin buttons beneath Rect/Magnifier `◢`
//! - True 2D Saturation×Value + Hue + Alpha checkerboard color picker with Eyedropper
//!   button and 8 custom color slots
//! - Text outline & text background popovers (checkbox, width/alpha, auto toggle, swatches)
//! - `⋮` Output options floating menu (`输出选项:`, spin buttons, and Shadow/Border color swatches)

use crate::i18n::tr;
use crate::ui::canvas::Canvas;
use crate::ui::form::layout::Rect;
use crate::ui::form::{
    draw_alpha_swatch, draw_checker_rect, draw_drop_visual, draw_rainbow_corner, DropVisual,
    StripColors,
};
use crate::ui::icons::{self, Icon};
use crate::ui::text::Text;

/// Font size presets offered in the Text tool dropdown.
pub(crate) const FONT_PRESETS: [u32; 11] = [10, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];

/// Quick mini-palette swatches shown inside TextOutline, TextBg, and OutputMenu popovers.
const MINI_SWATCHES: [u32; 10] = [
    0xFF00_0000,
    0xFF80_8080,
    0xFFFF_FFFF,
    0xFFED_1C24,
    0xFFFF_7F27,
    0xFFFF_F200,
    0xFF22_B14C,
    0xFF00_A2E8,
    0xFF3F_48CC,
    0xFFA3_49A4,
];

/// Semantic popup payload owned by the annotation tool and rendered by `ToolWindow`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PopupSpec {
    /// Vertical graphical list (LineStyle, StartCap, EndCap, MagConnector, FontFamily, FontSize, CounterScale).
    DropList {
        anchor_id: &'static str,
        items: Vec<DropVisual>,
        selected: usize,
    },
    /// Compact 4×5 grid (`1..=20`) for choosing the next counter number.
    CounterGrid {
        anchor_id: &'static str,
        selected: u32,
    },
    /// Compact slider popover (`圆角半径: [──○──] [-] N [+]`) beneath the Rect/Mag `◢` button.
    CornerRadius {
        anchor_id: &'static str,
        value: usize,
        max: usize,
    },
    /// True 2D Saturation×Value gradient square + Hue strip + Alpha checkerboard slider +
    /// Eyedropper button + Hex readout + 8 custom color slots (`+` saves current).
    ColorPicker {
        anchor_id: &'static str,
        h: f64,
        s: f64,
        v: f64,
        alpha: u8,
        rgb: u32,
        custom_slots: Vec<u32>,
    },
    /// Floating popover for Text outline (`描边`): toggle, width spin, auto toggle, mini swatches.
    TextOutline {
        anchor_id: &'static str,
        enabled: bool,
        width: usize,
        color: u32,
        auto: bool,
    },
    /// Floating popover for Text background box (`背景色块`): toggle, alpha slider, auto toggle, mini swatches.
    TextBg {
        anchor_id: &'static str,
        enabled: bool,
        color: u32,
        alpha: u8,
        auto: bool,
    },
    /// Floating `⋮` output options menu (`输出选项:`): Shadow & Border checkboxes, sliders,
    /// `[-]`/`[+]` spin buttons, and color swatches with optional inline swatch strip.
    OutputMenu {
        anchor_id: &'static str,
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

/// User action returned when interacting with the floating popup window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PopupAction {
    /// Picked item index in `DropList` (closes popup).
    PickDrop(&'static str, usize),
    /// Picked counter number `1..=20` in `CounterGrid` (closes popup).
    PickCounter(u32),
    /// Updated corner radius from slider drag/spin/wheel (keeps popup open).
    SetCornerRadius(usize),
    /// Updated HSV color from 2D SV square or Hue bar (keeps popup open).
    SetHsv(f64, f64, f64),
    /// Updated opacity alpha (`15..=255`) from the ColorPicker alpha slider.
    SetAlpha(u8),
    /// Picked a saved custom color slot from ColorPicker.
    PickCustomSlot(u32),
    /// Saved the current color into ColorPicker custom slots (`+`).
    SaveCustomSlot,
    /// Armed canvas eyedropper sampling from ColorPicker.
    StartEyedropper,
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
pub(crate) enum PopupDrag {
    None,
    CornerSlider,
    ColorSv,
    ColorHue,
    ColorAlpha,
    TextBgAlpha,
}

impl PopupSpec {
    pub(crate) fn is_compact_list(&self) -> bool {
        matches!(
            self,
            PopupSpec::DropList { .. } | PopupSpec::CounterGrid { .. }
        )
    }

    pub(crate) fn anchor_id(&self) -> &'static str {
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
    pub(crate) fn size(&self, em: u32, anchor_w: i32) -> (u32, u32) {
        let em = em.max(10) as i32;
        match self {
            PopupSpec::DropList { items, .. } => {
                let row_h = (em * 2 - 4).max(24);
                let w = anchor_w.max(em * 4 + 12);
                let h = 4 + items.len() as i32 * row_h + 4;
                (w as u32, h as u32)
            }
            PopupSpec::CounterGrid { .. } => {
                let cell = (em * 2).max(26);
                let w = 6 + 4 * cell + 6;
                let h = 6 + 5 * cell + 6;
                (w as u32, h as u32)
            }
            PopupSpec::CornerRadius { .. } => {
                let w = (em * 13 + 8).max(178);
                let h = (em * 2 + 10).max(38);
                (w as u32, h as u32)
            }
            PopupSpec::ColorPicker { .. } => {
                let pad = 10;
                let sv = (em * 11).clamp(144, 210);
                let gap = 8;
                let hue_w = (em * 3 / 2).clamp(18, 26);
                let alpha_h = (em + 2).clamp(14, 20);
                let foot_h = (em * 2 + 6).max(30);
                let slots_h = (em * 3 / 2 + 4).max(24);
                let w = pad + sv + gap + hue_w + pad;
                let h = pad + sv + gap + alpha_h + gap + foot_h + gap + slots_h + pad;
                (w as u32, h as u32)
            }
            PopupSpec::TextOutline { .. } | PopupSpec::TextBg { .. } => {
                let w = (em * 15 + 4).max(210);
                let row_h = (em * 2).max(28);
                let h = 8 + row_h + 4 + 24 + 8;
                (w as u32, h as u32)
            }
            PopupSpec::OutputMenu { picking_color, .. } => {
                let w = (em * 11 + 8).max(160);
                let (_hdr_h, _r0, r1) = output_menu_layout(w, em as u32);
                let pal_h = if *picking_color != 0 { 26 } else { 0 };
                let h = r1.bottom() + pal_h + 10;
                (w as u32, h as u32)
            }
        }
    }

    /// Render the popup contents into `c` (`w × h` physical pixels).
    pub(crate) fn paint(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        hover: Option<(i32, i32)>,
    ) {
        let theme = c.theme;
        let sc = StripColors::from_theme(theme);
        let light = (theme.form.dock_bg & 0xFF) > 0x80;
        let (card_bg, edge_col) = match self {
            PopupSpec::DropList { .. } | PopupSpec::CounterGrid { .. } => {
                if light {
                    (0xFFFF_FFFF, 0xFFC8_C8C8)
                } else {
                    (theme.form.field_bg, 0xFF4E_5258)
                }
            }
            _ => {
                if light {
                    (0xFFF5_F5F5, 0xFFC8_C8C8)
                } else {
                    (theme.form.dock_bg, 0xFF4E_5258)
                }
            }
        };
        let (w, h) = (c.w as i32, c.h as i32);
        c.fill_rect(0, 0, c.w, c.h, card_bg);
        let corner_r = if cfg!(windows) {
            if self.is_compact_list() {
                4
            } else {
                7
            }
        } else {
            0
        };
        c.stroke_round_rect(0, 0, c.w, c.h, corner_r, 1, edge_col);
        let lh = text.line_height(em);

        match self {
            PopupSpec::DropList {
                items, selected, ..
            } => {
                let row_h = (em as i32 * 2 - 4).max(24);
                for (idx, visual) in items.iter().enumerate() {
                    let r = Rect::new(2, 4 + idx as i32 * row_h, (w - 4).max(1), row_h);
                    let is_sel = idx == *selected;
                    let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
                    if is_sel {
                        c.fill_rect(
                            r.x,
                            r.y,
                            u(r.w),
                            u(r.h),
                            if light { 0xFFC8_E2FC } else { theme.selection },
                        );
                        stroke_1px(c, r, sc.accent);
                    } else if is_hov {
                        c.fill_rect(r.x, r.y, u(r.w), u(r.h), sc.hover_bg);
                    }
                    let area = Rect::new(r.x + 2, r.y, (r.w - 4).max(4), r.h);
                    draw_drop_visual(c, text, em, area, visual, sc.icon);
                }
            }
            PopupSpec::CounterGrid { selected, .. } => {
                let cell = (em as i32 * 2).max(26);
                for n in 1..=20u32 {
                    let idx = (n - 1) as i32;
                    let col = idx % 4;
                    let row = idx / 4;
                    let r = Rect::new(6 + col * cell, 6 + row * cell, cell, cell);
                    let is_sel = n == *selected;
                    let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
                    if is_sel {
                        c.fill_rect(r.x + 1, r.y + 1, u(r.w - 2), u(r.h - 2), sc.accent);
                    } else if is_hov {
                        c.fill_rect(r.x + 1, r.y + 1, u(r.w - 2), u(r.h - 2), sc.hover_bg);
                    }
                    let s = n.to_string();
                    let tw = text.width(&s, em);
                    let fg = if is_sel { sc.icon_on } else { sc.icon };
                    text.draw(c, r.x + (r.w - tw) / 2, r.y + (r.h - lh) / 2, &s, em, fg);
                }
            }
            PopupSpec::CornerRadius { value, max, .. } => {
                let label = tr("圆角半径");
                let lw = text.width(label, em);
                text.draw(c, 8, (h - lh) / 2, label, em, sc.icon);
                let (lo, hi, spin_r) = corner_parts(w, h, lw);
                draw_mini_slider(c, lo, hi, h / 2, *value as f64 / (*max).max(1) as f64);
                draw_compact_spinbox(c, text, em, spin_r, &format!("{value}"), hover, &sc);
            }
            PopupSpec::ColorPicker {
                h: hue,
                s,
                v,
                alpha,
                rgb,
                custom_slots,
                ..
            } => {
                let (sv_r, hue_r, alpha_r, foot_r, slots_r) = color_picker_rects(w, h, em);
                // 2D Saturation × Value gradient plane.
                for py in 0..sv_r.h {
                    let vf = 1.0 - f64::from(py) / f64::from((sv_r.h - 1).max(1));
                    for px in 0..sv_r.w {
                        let sf = f64::from(px) / f64::from((sv_r.w - 1).max(1));
                        let col = super::hsv_to_rgb(*hue, sf * 100.0, vf * 100.0);
                        c.fill_rect(sv_r.x + px, sv_r.y + py, 1, 1, col);
                    }
                }
                stroke_1px(c, sv_r, theme.form.field_edge);
                let cx =
                    sv_r.x + ((*s / 100.0).clamp(0.0, 1.0) * f64::from(sv_r.w - 1)).round() as i32;
                let cy = sv_r.y
                    + ((1.0 - (*v / 100.0).clamp(0.0, 1.0)) * f64::from(sv_r.h - 1)).round() as i32;
                crate::ui::canvas::ring(c, cx, cy, 5.5, 0xFF00_0000);
                crate::ui::canvas::ring(c, cx, cy, 4.5, 0xFFFF_FFFF);

                // Vertical Hue rainbow strip.
                for py in 0..hue_r.h {
                    let hf = f64::from(py) / f64::from((hue_r.h - 1).max(1)) * 360.0;
                    let col = super::hsv_to_rgb(hf, 100.0, 100.0);
                    c.fill_rect(hue_r.x, hue_r.y + py, u(hue_r.w), 1, col);
                }
                stroke_1px(c, hue_r, theme.form.field_edge);
                let hy = hue_r.y
                    + ((hue.rem_euclid(360.0) / 360.0) * f64::from(hue_r.h - 1)).round() as i32;
                let ind = Rect::new(
                    hue_r.x - 1,
                    (hy - 2).clamp(hue_r.y, hue_r.bottom() - 4),
                    hue_r.w + 2,
                    5,
                );
                stroke_1px(c, ind, 0xFF00_0000);
                stroke_1px(
                    c,
                    Rect::new(ind.x + 1, ind.y + 1, ind.w - 2, ind.h - 2),
                    0xFFFF_FFFF,
                );

                // Checkerboard Alpha opacity bar (`15..=255`).
                draw_checker_rect(c, alpha_r, 4);
                let sr = (rgb >> 16) & 255;
                let sg = (rgb >> 8) & 255;
                let sb = rgb & 255;
                for px in 0..alpha_r.w {
                    let t = f64::from(px) / f64::from((alpha_r.w - 1).max(1));
                    let a = (t * 255.0).round() as u32;
                    let inv = 255 - a;
                    for py in 0..alpha_r.h {
                        let bg = if ((px / 4) + (py / 4)) % 2 == 0 {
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
                            0xFF00_0000 | (rr << 16) | (gg << 8) | bb,
                        );
                    }
                }
                stroke_1px(c, alpha_r, theme.form.field_edge);
                let ax = alpha_r.x
                    + (f64::from(*alpha) / 255.0 * f64::from(alpha_r.w - 1)).round() as i32;
                let aind = Rect::new(
                    (ax - 2).clamp(alpha_r.x, alpha_r.right() - 4),
                    alpha_r.y - 1,
                    5,
                    alpha_r.h + 2,
                );
                stroke_1px(c, aind, 0xFF00_0000);
                stroke_1px(
                    c,
                    Rect::new(aind.x + 1, aind.y + 1, aind.w - 2, aind.h - 2),
                    0xFFFF_FFFF,
                );

                // Footer: preview swatch + #RRGGBB + % alpha + eyedropper button.
                let sw = Rect::new(foot_r.x, foot_r.y + 2, foot_r.h - 4, foot_r.h - 4);
                draw_alpha_swatch(c, sw, (u32::from(*alpha) << 24) | (rgb & 0x00FF_FFFF));
                stroke_1px(c, sw, theme.form.field_edge);
                let pct = (f64::from(*alpha) * 100.0 / 255.0).round() as u32;
                let hex = format!(
                    "#{} {}%",
                    super::super::hex_digits_of(*rgb).to_ascii_uppercase(),
                    pct
                );
                text.draw(
                    c,
                    sw.right() + 7,
                    foot_r.y + (foot_r.h - lh) / 2,
                    &hex,
                    em,
                    theme.text,
                );
                let eye_r = eyedropper_rect(foot_r);
                let eye_hov = hover.is_some_and(|(hx, hy)| eye_r.contains(hx, hy));
                c.fill_round_rect(
                    eye_r.x,
                    eye_r.y,
                    u(eye_r.w),
                    u(eye_r.h),
                    3,
                    if eye_hov {
                        theme.form.button_hover
                    } else {
                        theme.form.field_bg
                    },
                );
                stroke_1px(
                    c,
                    eye_r,
                    if eye_hov {
                        theme.primary_bg
                    } else {
                        theme.form.field_edge
                    },
                );
                let side = (eye_r.h - 8).clamp(12, 18) as usize;
                let mask = icons::render(Icon::Eyedropper, side);
                c.blit_mask(
                    eye_r.x + (eye_r.w - side as i32) / 2,
                    eye_r.y + (eye_r.h - side as i32) / 2,
                    side,
                    side,
                    &mask,
                    theme.text,
                );

                // Bottom row: `+` save current button + 8 custom color slots.
                let cell = (slots_r.h - 2).max(16);
                let gap = 4;
                let add_r = Rect::new(slots_r.x, slots_r.y + 1, cell, cell);
                let add_hov = hover.is_some_and(|(hx, hy)| add_r.contains(hx, hy));
                c.fill_rect(
                    add_r.x,
                    add_r.y,
                    u(add_r.w),
                    u(add_r.h),
                    if add_hov {
                        theme.form.button_hover
                    } else {
                        theme.form.field_bg
                    },
                );
                stroke_1px(c, add_r, theme.form.field_edge);
                let pw = text.width("+", em);
                text.draw(
                    c,
                    add_r.x + (add_r.w - pw) / 2,
                    add_r.y + (add_r.h - lh) / 2,
                    "+",
                    em,
                    theme.text,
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
                        draw_checker_rect(c, sr_rect, 4);
                    }
                    let is_hov = hover.is_some_and(|(hx, hy)| sr_rect.contains(hx, hy));
                    stroke_1px(
                        c,
                        sr_rect,
                        if is_hov {
                            theme.primary_bg
                        } else {
                            theme.form.field_edge
                        },
                    );
                }
            }
            PopupSpec::TextOutline {
                enabled,
                width,
                color,
                auto,
                ..
            } => {
                let row_h = (em as i32 * 2).max(28);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                let cb = checkbox_rect(r0, em);
                let cb_hov = hover.is_some_and(|(hx, hy)| cb.contains(hx, hy));
                draw_checkbox(c, cb, *enabled, cb_hov);
                text.draw(
                    c,
                    cb.right() + 7,
                    r0.y + (r0.h - lh) / 2,
                    tr("文字描边"),
                    em,
                    sc.icon,
                );
                let spin_r = compact_spin_rect(r0);
                draw_compact_spinbox(c, text, em, spin_r, &format!("{width}"), hover, &sc);
                let sw_y = r0.bottom() + 5;
                draw_auto_and_swatches(c, text, em, 8, sw_y, w - 16, *auto, *color, hover);
            }
            PopupSpec::TextBg {
                enabled,
                color,
                alpha,
                auto,
                ..
            } => {
                let row_h = (em as i32 * 2).max(28);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                let cb = checkbox_rect(r0, em);
                let cb_hov = hover.is_some_and(|(hx, hy)| cb.contains(hx, hy));
                draw_checkbox(c, cb, *enabled, cb_hov);
                let lbl = tr("背景色块");
                text.draw(c, cb.right() + 7, r0.y + (r0.h - lh) / 2, lbl, em, sc.icon);
                let (lo, hi) = text_bg_slider_span(r0, em);
                draw_mini_slider(c, lo, hi, r0.y + r0.h / 2, f64::from(*alpha) / 255.0);
                let pct = format!("{}%", (f64::from(*alpha) * 100.0 / 255.0).round() as u32);
                let pw = text.width(&pct, em);
                text.draw(
                    c,
                    r0.right() - pw,
                    r0.y + (r0.h - lh) / 2,
                    &pct,
                    em,
                    sc.icon,
                );
                let sw_y = r0.bottom() + 5;
                draw_auto_and_swatches(c, text, em, 8, sw_y, w - 16, *auto, *color, hover);
            }
            PopupSpec::OutputMenu {
                shadow_on,
                shadow_px,
                shadow_color,
                border_on,
                border_px,
                border_color,
                picking_color,
                ..
            } => {
                let uem = ui_font_px(em);
                let ulh = text.line_height(uem);
                let (hdr_h, r0, r1) = output_menu_layout(w, em);
                let hdr = format!("{}:", tr("输出选项：").trim_end_matches(['：', ':']));
                text.draw(c, 12, 8 + (hdr_h - ulh) / 2, &hdr, uem, sc.icon);
                let sh_lbl = format!("{}:", tr("投影"));
                let bd_lbl = format!("{}:", tr("边框"));
                draw_output_row(
                    c,
                    text,
                    uem,
                    r0,
                    &sh_lbl,
                    *shadow_on,
                    *shadow_px,
                    *shadow_color,
                    *picking_color == 1,
                    hover,
                    &sc,
                );
                draw_output_row(
                    c,
                    text,
                    uem,
                    r1,
                    &bd_lbl,
                    *border_on,
                    *border_px,
                    *border_color,
                    *picking_color == 2,
                    hover,
                    &sc,
                );
                if *picking_color != 0 {
                    let active_col = if *picking_color == 1 {
                        *shadow_color
                    } else {
                        *border_color
                    };
                    draw_mini_swatch_row(c, 10, r1.bottom() + 4, w - 20, active_col, hover);
                }
            }
        }
    }

    /// Handle left mouse button press at `(x, y)` inside the popup.
    pub(crate) fn mouse_down(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        em: u32,
        text: &mut Text,
    ) -> (Option<PopupAction>, PopupDrag) {
        match self {
            PopupSpec::DropList {
                anchor_id, items, ..
            } => {
                let row_h = (em as i32 * 2 - 4).max(24);
                let idx = (y - 4) / row_h;
                if y >= 4 && idx >= 0 && (idx as usize) < items.len() {
                    return (
                        Some(PopupAction::PickDrop(anchor_id, idx as usize)),
                        PopupDrag::None,
                    );
                }
                (None, PopupDrag::None)
            }
            PopupSpec::CounterGrid { .. } => {
                let cell = (em as i32 * 2).max(26);
                let col = (x - 6) / cell;
                let row = (y - 6) / cell;
                if x >= 6 && y >= 6 && (0..4).contains(&col) && (0..5).contains(&row) {
                    let n = (row * 4 + col + 1) as u32;
                    return (Some(PopupAction::PickCounter(n)), PopupDrag::None);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::CornerRadius { value, max, .. } => {
                let lw = text.width(tr("圆角半径"), em);
                let (lo, hi, spin_r) = corner_parts(w, h, lw);
                if let Some(dir) = hit_compact_spinbox(spin_r, x, y) {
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
                let (sv_r, hue_r, alpha_r, foot_r, slots_r) = color_picker_rects(w, h, em);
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
                if slots_r.contains(x, y) {
                    let cell = (slots_r.h - 2).max(16);
                    let gap = 4;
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
            PopupSpec::TextOutline { width, .. } => {
                let row_h = (em as i32 * 2).max(28);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                if r0.contains(x, y) {
                    let spin_r = compact_spin_rect(r0);
                    if let Some(dir) = hit_compact_spinbox(spin_r, x, y) {
                        let next = (*width as i32 + dir).clamp(1, 8) as usize;
                        return (
                            Some(PopupAction::SetTextOutlineWidth(next)),
                            PopupDrag::None,
                        );
                    }
                    return (Some(PopupAction::ToggleTextOutline), PopupDrag::None);
                }
                let sw_y = r0.bottom() + 5;
                if let Some(hit) = hit_auto_or_swatch(text, em, 8, sw_y, w - 16, x, y) {
                    return (Some(PopupAction::SetTextOutlineColor(hit)), PopupDrag::None);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::TextBg { .. } => {
                let row_h = (em as i32 * 2).max(28);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                if r0.contains(x, y) {
                    let (lo, hi) = text_bg_slider_span(r0, em);
                    if x >= lo - 6 && x <= hi + 6 {
                        let a = slider_from_x(x, lo, hi, 26, 255) as u8;
                        return (Some(PopupAction::SetTextBgAlpha(a)), PopupDrag::TextBgAlpha);
                    }
                    return (Some(PopupAction::ToggleTextBg), PopupDrag::None);
                }
                let sw_y = r0.bottom() + 5;
                if let Some(hit) = hit_auto_or_swatch(text, em, 8, sw_y, w - 16, x, y) {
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
                let uem = ui_font_px(em);
                let (_hdr_h, r0, r1) = output_menu_layout(w, em);
                if r0.contains(x, y) {
                    let (_cb, spin_r, sw_r) = output_row_parts(r0, uem);
                    if sw_r.contains(x, y) {
                        return (
                            Some(PopupAction::ToggleOutputColorPicker(
                                if *picking_color == 1 { 0 } else { 1 },
                            )),
                            PopupDrag::None,
                        );
                    }
                    if let Some(dir) = hit_compact_spinbox(spin_r, x, y) {
                        let next = (*shadow_px as i32 + dir * 2).clamp(2, 64) as usize;
                        return (Some(PopupAction::SetShadowPx(next)), PopupDrag::None);
                    }
                    return (Some(PopupAction::ToggleShadow), PopupDrag::None);
                }
                if r1.contains(x, y) {
                    let (_cb, spin_r, sw_r) = output_row_parts(r1, uem);
                    if sw_r.contains(x, y) {
                        return (
                            Some(PopupAction::ToggleOutputColorPicker(
                                if *picking_color == 2 { 0 } else { 2 },
                            )),
                            PopupDrag::None,
                        );
                    }
                    if let Some(dir) = hit_compact_spinbox(spin_r, x, y) {
                        let next = (*border_px as i32 + dir).clamp(1, 32) as usize;
                        return (Some(PopupAction::SetBorderPx(next)), PopupDrag::None);
                    }
                    return (Some(PopupAction::ToggleBorder), PopupDrag::None);
                }
                if *picking_color != 0 {
                    if let Some(col) = hit_mini_swatch(10, r1.bottom() + 4, w - 20, x, y) {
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
    pub(crate) fn mouse_drag(
        &self,
        drag: PopupDrag,
        at: (i32, i32),
        size: (i32, i32),
        em: u32,
        text: &mut Text,
    ) -> Option<PopupAction> {
        let (x, y) = at;
        let (w, h) = size;
        match (self, drag) {
            (PopupSpec::CornerRadius { max, .. }, PopupDrag::CornerSlider) => {
                let lw = text.width(tr("圆角半径"), em);
                let (lo, hi, _) = corner_parts(w, h, lw);
                Some(PopupAction::SetCornerRadius(slider_from_x(
                    x, lo, hi, 0, *max,
                )))
            }
            (PopupSpec::ColorPicker { h: hue, .. }, PopupDrag::ColorSv) => {
                let (sv_r, _, _, _, _) = color_picker_rects(w, h, em);
                let (ns, nv) = sv_from_xy(x, y, sv_r);
                Some(PopupAction::SetHsv(*hue, ns, nv))
            }
            (PopupSpec::ColorPicker { s, v, .. }, PopupDrag::ColorHue) => {
                let (_, hue_r, _, _, _) = color_picker_rects(w, h, em);
                let nh = hue_from_y(y, hue_r);
                Some(PopupAction::SetHsv(nh, *s, *v))
            }
            (PopupSpec::ColorPicker { .. }, PopupDrag::ColorAlpha) => {
                let (_, _, alpha_r, _, _) = color_picker_rects(w, h, em);
                Some(PopupAction::SetAlpha(alpha_from_x(x, alpha_r)))
            }
            (PopupSpec::TextBg { .. }, PopupDrag::TextBgAlpha) => {
                let row_h = (em as i32 * 2).max(28);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                let (lo, hi) = text_bg_slider_span(r0, em);
                Some(PopupAction::SetTextBgAlpha(
                    slider_from_x(x, lo, hi, 26, 255) as u8,
                ))
            }
            _ => None,
        }
    }

    /// Handle mouse wheel scrolled inside the popup.
    pub(crate) fn wheel(&self, delta: i32, y: i32, em: u32) -> Option<PopupAction> {
        match self {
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
                let (_hdr_h, r0, _r1) = output_menu_layout(160, em);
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

fn ui_font_px(em: u32) -> u32 {
    ((em as f32) * 0.88).round().max(11.0) as u32
}

fn output_menu_layout(w: i32, em: u32) -> (i32, Rect, Rect) {
    let hdr_h = (em as i32 + 6).max(20);
    let row_h = (em as i32 * 2 - 2).max(26);
    let r0 = Rect::new(10, 8 + hdr_h, (w - 20).max(1), row_h);
    let r1 = Rect::new(10, 8 + hdr_h + row_h, (w - 20).max(1), row_h);
    (hdr_h, r0, r1)
}

fn checkbox_rect(row: Rect, em: u32) -> Rect {
    let s = (ui_font_px(em) as i32 + 1).clamp(13, 16);
    Rect::new(row.x + 2, row.y + (row.h - s) / 2, s, s)
}

fn draw_checkbox(c: &mut Canvas, cb: Rect, on: bool, hovered: bool) {
    let theme = c.theme;
    let sc = StripColors::from_theme(theme);
    let light = (theme.form.dock_bg & 0xFF) > 0x80;
    if on {
        c.fill_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), 2, sc.accent);
        let mask = icons::render(Icon::Check, u(cb.w));
        c.blit_mask(cb.x, cb.y, u(cb.w), u(cb.h), &mask, sc.icon_on);
    } else {
        c.fill_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), 2, sc.combo_bg);
        let edge = if hovered {
            sc.accent
        } else if light {
            0xFF76_7676
        } else {
            0xFF8A_9098
        };
        c.stroke_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), 2, 1, edge);
    }
}

fn draw_mini_slider(c: &mut Canvas, lo: i32, hi: i32, cy: i32, frac: f64) {
    let theme = c.theme;
    let sc = StripColors::from_theme(theme);
    let light = (theme.form.dock_bg & 0xFF) > 0x80;
    let frac = frac.clamp(0.0, 1.0);
    let tx = lo + ((hi - lo) as f64 * frac).round() as i32;
    let track_bg = if light { 0xFFCC_CCCC } else { theme.form.track };
    c.fill_rect(lo, cy - 1, u(hi - lo), 3, track_bg);
    if tx > lo {
        c.fill_rect(lo, cy - 1, u(tx - lo), 3, sc.accent);
    }
    c.fill_round_rect(tx - 5, cy - 5, 11, 11, 2, sc.accent);
    c.fill_round_rect(tx - 3, cy - 3, 7, 7, 1, 0xFFFF_FFFF);
}

fn compact_spin_rect(row: Rect) -> Rect {
    let h = 20;
    let w = 44;
    Rect::new(row.right() - w, row.y + (row.h - h) / 2, w, h)
}

fn hit_compact_spinbox(r: Rect, x: i32, y: i32) -> Option<i32> {
    if !r.contains(x, y) {
        return None;
    }
    if x >= r.right() - 15 {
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
    em: u32,
    r: Rect,
    val_str: &str,
    hover: Option<(i32, i32)>,
    sc: &StripColors,
) {
    let uem = ui_font_px(em);
    let lh = text.line_height(uem);
    let btn_x = r.right() - 14;
    let box_hovered = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
    c.fill_round_rect(r.x, r.y, u(r.w), u(r.h), 2, sc.combo_bg);
    if let Some((hx, hy)) = hover {
        if hx >= btn_x && hx < r.right() && hy >= r.y && hy < r.bottom() {
            let half = r.h / 2;
            let hy0 = if hy < r.y + half { r.y + 1 } else { r.y + half };
            let hh = if hy < r.y + half {
                half - 1
            } else {
                r.h - half - 1
            };
            c.fill_rect(btn_x, hy0, 13, u(hh), sc.combo_chev_hover);
        }
    }
    let edge = if box_hovered {
        sc.accent
    } else {
        sc.combo_edge
    };
    c.stroke_round_rect(r.x, r.y, u(r.w), u(r.h), 2, 1, edge);
    text.draw(c, r.x + 6, r.y + (r.h - lh) / 2, val_str, uem, sc.icon);
    // Crisp 5x3 stacked ▲ / ▼ stepper arrows with no internal vertical divider line.
    let cx = btn_x + 7;
    let cy = r.y + r.h / 2;
    let cy_up = cy - 3;
    let cy_dn = cy + 3;
    for row in 0..3i32 {
        let w = (1 + row * 2) as usize;
        c.fill_rect(cx - row, cy_up - 1 + row, w, 1, sc.icon);
        c.fill_rect(cx - row, cy_dn + 1 - row, w, 1, sc.icon);
    }
}

fn corner_parts(w: i32, h: i32, label_w: i32) -> (i32, i32, Rect) {
    let r = Rect::new(0, 0, w - 8, h);
    let spin_r = compact_spin_rect(r);
    let lo = (8 + label_w + 10).min(spin_r.x - 24);
    let hi = (spin_r.x - 10).max(lo + 16);
    (lo, hi, spin_r)
}

fn text_bg_slider_span(row: Rect, em: u32) -> (i32, i32) {
    let lo = row.x + em as i32 * 5 + 8;
    let hi = (row.right() - em as i32 * 3 - 4).max(lo + 20);
    (lo, hi)
}

fn eyedropper_rect(foot_r: Rect) -> Rect {
    let s = (foot_r.h - 4).max(20);
    Rect::new(foot_r.right() - s, foot_r.y + 2, s, s)
}

fn color_picker_rects(w: i32, h: i32, em: u32) -> (Rect, Rect, Rect, Rect, Rect) {
    let pad = 10;
    let gap = 8;
    let hue_w = (em as i32 * 3 / 2).clamp(18, 26);
    let alpha_h = (em as i32 + 2).clamp(14, 20);
    let foot_h = (em as i32 * 2 + 6).max(30);
    let slots_h = (em as i32 * 3 / 2 + 4).max(24);
    let sv_w = (w - pad * 2 - gap - hue_w).max(60);
    let sv_h = (h - pad * 2 - gap * 3 - alpha_h - foot_h - slots_h).max(60);
    let sv_r = Rect::new(pad, pad, sv_w, sv_h);
    let hue_r = Rect::new(sv_r.right() + gap, pad, hue_w, sv_h);
    let alpha_r = Rect::new(pad, sv_r.bottom() + gap, w - pad * 2, alpha_h);
    let foot_r = Rect::new(pad, alpha_r.bottom() + gap, w - pad * 2, foot_h);
    let slots_r = Rect::new(pad, foot_r.bottom() + gap, w - pad * 2, slots_h);
    (sv_r, hue_r, alpha_r, foot_r, slots_r)
}

fn output_row_parts(row: Rect, ui_em: u32) -> (Rect, Rect, Rect) {
    let cb_s = (ui_em as i32 + 1).clamp(13, 16);
    let cb = Rect::new(row.x + 2, row.y + (row.h - cb_s) / 2, cb_s, cb_s);
    let sw_s = 18;
    let sw = Rect::new(row.right() - sw_s, row.y + (row.h - sw_s) / 2, sw_s, sw_s);
    let spin_outer = Rect::new(row.x, row.y, sw.x - row.x - 6, row.h);
    let spin_r = compact_spin_rect(spin_outer);
    (cb, spin_r, sw)
}

#[allow(clippy::too_many_arguments)]
fn draw_output_row(
    c: &mut Canvas,
    text: &mut Text,
    ui_em: u32,
    row: Rect,
    label: &str,
    on: bool,
    val: usize,
    color: u32,
    picking: bool,
    hover: Option<(i32, i32)>,
    sc: &StripColors,
) {
    let lh = text.line_height(ui_em);
    let (cb, spin_r, sw_r) = output_row_parts(row, ui_em);
    let cb_hov = hover.is_some_and(|(hx, hy)| cb.contains(hx, hy));
    draw_checkbox(c, cb, on, cb_hov);
    text.draw(
        c,
        cb.right() + 6,
        row.y + (row.h - lh) / 2,
        label,
        ui_em,
        sc.icon,
    );
    draw_compact_spinbox(c, text, ui_em, spin_r, &format!("{val}"), hover, sc);
    c.fill_rect(sw_r.x, sw_r.y, u(sw_r.w), u(sw_r.h), color | 0xFF00_0000);
    draw_rainbow_corner(c, sw_r);
    let sw_hov = hover.is_some_and(|(hx, hy)| sw_r.contains(hx, hy));
    stroke_1px(
        c,
        sw_r,
        if picking || sw_hov {
            sc.accent
        } else {
            sc.cur_edge
        },
    );
}

fn auto_btn_rect(text: &mut Text, em: u32, x: i32, y: i32) -> Rect {
    let lbl = tr("自动");
    let w = (text.width(lbl, em) + 12).max(38);
    Rect::new(x, y, w, 20)
}

#[allow(clippy::too_many_arguments)]
fn draw_auto_and_swatches(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    x: i32,
    y: i32,
    w: i32,
    auto: bool,
    color: u32,
    hover: Option<(i32, i32)>,
) {
    let theme = c.theme;
    let lh = text.line_height(em);
    let ar = auto_btn_rect(text, em, x, y);
    let ahov = hover.is_some_and(|(hx, hy)| ar.contains(hx, hy));
    c.fill_round_rect(
        ar.x,
        ar.y,
        u(ar.w),
        u(ar.h),
        2,
        if auto {
            theme.primary_bg
        } else if ahov {
            theme.form.button_hover
        } else {
            theme.form.field_bg
        },
    );
    stroke_1px(
        c,
        ar,
        if auto {
            theme.primary_bg
        } else {
            theme.form.field_edge
        },
    );
    let lbl = tr("自动");
    let lw = text.width(lbl, em);
    text.draw(
        c,
        ar.x + (ar.w - lw) / 2,
        ar.y + (ar.h - lh) / 2,
        lbl,
        em,
        if auto { theme.primary_text } else { theme.text },
    );
    let sx = ar.right() + 6;
    draw_mini_swatch_row(
        c,
        sx,
        y,
        (x + w - sx).max(20),
        if auto { 0 } else { color },
        hover,
    );
}

fn hit_auto_or_swatch(
    text: &mut Text,
    em: u32,
    x: i32,
    y: i32,
    w: i32,
    px: i32,
    py: i32,
) -> Option<Option<u32>> {
    let ar = auto_btn_rect(text, em, x, y);
    if ar.contains(px, py) {
        return Some(None);
    }
    let sx = ar.right() + 6;
    hit_mini_swatch(sx, y, (x + w - sx).max(20), px, py).map(Some)
}

fn draw_mini_swatch_row(
    c: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    active_col: u32,
    hover: Option<(i32, i32)>,
) {
    let theme = c.theme;
    let count = MINI_SWATCHES.len() as i32;
    let gap = 3;
    let sw = ((w - gap * (count - 1)) / count).clamp(12, 22);
    for (i, &col) in MINI_SWATCHES.iter().enumerate() {
        let r = Rect::new(x + i as i32 * (sw + gap), y, sw, 20);
        c.fill_rect(r.x, r.y, u(r.w), u(r.h), col | 0xFF00_0000);
        let is_sel = active_col != 0 && (col & 0x00FF_FFFF) == (active_col & 0x00FF_FFFF);
        let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
        stroke_1px(
            c,
            r,
            if is_sel || is_hov {
                theme.primary_bg
            } else {
                theme.form.field_edge
            },
        );
    }
}

fn hit_mini_swatch(x: i32, y: i32, w: i32, px: i32, py: i32) -> Option<u32> {
    if py < y || py >= y + 20 {
        return None;
    }
    let count = MINI_SWATCHES.len() as i32;
    let gap = 3;
    let sw = ((w - gap * (count - 1)) / count).clamp(12, 22);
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
    (t * 255.0).round().clamp(15.0, 255.0) as u8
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
