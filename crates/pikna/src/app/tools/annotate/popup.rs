//! Interactive floating visual popups for the Snipaste-aligned annotation toolbar:
//! - Graphical dropdown lists (5 line styles, 8 start/end caps, 3 magnifier connectors,
//!   font sizes, and a compact 4×5 counter number grid)
//! - Corner-radius slider popover below the Rectangle button (`◢`)
//! - True 2D Saturation×Value + Hue visual color picker with Hex readout
//! - `⋮` Output options floating menu (Shadow & Border toggles + sliders)

use crate::i18n::{tr, tr_fmt};
use crate::ui::canvas::Canvas;
use crate::ui::form::layout::Rect;
use crate::ui::form::{draw_drop_visual, DropVisual};
use crate::ui::icons::{self, Icon};
use crate::ui::text::Text;

/// Font size presets offered in the Text tool dropdown.
pub(crate) const FONT_PRESETS: [u32; 11] = [10, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];

/// Semantic popup payload owned by the annotation tool and rendered by `ToolWindow`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum PopupSpec {
    /// Vertical graphical list (LineStyle, StartCap, EndCap, MagConnector, FontSize).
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
    /// Compact slider popover (`圆角半径: [──○──] N`) beneath the Rect `◢` button.
    CornerRadius {
        anchor_id: &'static str,
        value: usize,
        max: usize,
    },
    /// True 2D Saturation×Value gradient square + vertical Hue strip + preview & Hex.
    ColorPicker {
        anchor_id: &'static str,
        h: f64,
        s: f64,
        v: f64,
        rgb: u32,
    },
    /// Floating `⋮` output options menu (drop shadow & outer frame border).
    OutputMenu {
        anchor_id: &'static str,
        shadow_on: bool,
        shadow_px: usize,
        border_on: bool,
        border_px: usize,
    },
}

/// User action returned when interacting with the floating popup window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum PopupAction {
    /// Picked item index in `DropList` (closes popup).
    PickDrop(&'static str, usize),
    /// Picked counter number `1..=20` in `CounterGrid` (closes popup).
    PickCounter(u32),
    /// Updated corner radius from slider drag/wheel (keeps popup open).
    SetCornerRadius(usize),
    /// Updated HSV color from 2D SV square or Hue bar (keeps popup open).
    SetHsv(f64, f64, f64),
    /// Toggled output shadow checkbox.
    ToggleShadow,
    /// Updated output shadow radius from slider.
    SetShadowPx(usize),
    /// Toggled output border checkbox.
    ToggleBorder,
    /// Updated output border width from slider.
    SetBorderPx(usize),
}

/// Active drag state inside a floating popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum PopupDrag {
    None,
    CornerSlider,
    ColorSv,
    ColorHue,
    ShadowSlider,
    BorderSlider,
}

impl PopupSpec {
    pub(in crate::app) fn anchor_id(&self) -> &'static str {
        match self {
            PopupSpec::DropList { anchor_id, .. }
            | PopupSpec::CounterGrid { anchor_id, .. }
            | PopupSpec::CornerRadius { anchor_id, .. }
            | PopupSpec::ColorPicker { anchor_id, .. }
            | PopupSpec::OutputMenu { anchor_id, .. } => anchor_id,
        }
    }

    /// Physical pixel size `(w, h)` required for this popup at font size `em`.
    pub(in crate::app) fn size(&self, em: u32, anchor_w: i32) -> (u32, u32) {
        let em = em.max(10) as i32;
        match self {
            PopupSpec::DropList { items, .. } => {
                let row_h = (em * 2 - 2).max(24);
                let w = anchor_w.max(em * 4 + 10);
                let h = 4 + items.len() as i32 * row_h + 4;
                (w as u32, h as u32)
            }
            PopupSpec::CounterGrid { .. } => {
                let cell = (em * 2 + 2).max(28);
                let w = 6 + 4 * cell + 6;
                let h = 6 + 5 * cell + 6;
                (w as u32, h as u32)
            }
            PopupSpec::CornerRadius { .. } => {
                let w = (em * 15).max(200);
                let h = (em * 2 + 12).max(38);
                (w as u32, h as u32)
            }
            PopupSpec::ColorPicker { .. } => {
                let pad = 10;
                let sv = (em * 11).clamp(144, 220);
                let gap = 8;
                let hue_w = (em * 3 / 2).clamp(18, 28);
                let foot_h = (em * 2 + 6).max(32);
                let w = pad + sv + gap + hue_w + pad;
                let h = pad + sv + gap + foot_h + pad;
                (w as u32, h as u32)
            }
            PopupSpec::OutputMenu { .. } => {
                let w = (em * 17).max(230);
                let row_h = (em * 2 + 8).max(34);
                let h = 8 + row_h * 2 + 8;
                (w as u32, h as u32)
            }
        }
    }

    /// Render the popup contents into `c` (`w × h` physical pixels).
    pub(in crate::app) fn paint(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        hover: Option<(i32, i32)>,
    ) {
        let theme = c.theme;
        let (w, h) = (c.w as i32, c.h as i32);
        c.fill_rect(0, 0, c.w, c.h, theme.form.dock_bg);
        // Crisp 1px accent frame matching the Snipaste strip.
        stroke_1px(c, Rect::new(0, 0, w, h), theme.primary_bg);
        let lh = text.line_height(em);

        match self {
            PopupSpec::DropList {
                items, selected, ..
            } => {
                let row_h = (em as i32 * 2 - 2).max(24);
                for (idx, visual) in items.iter().enumerate() {
                    let r = Rect::new(3, 4 + idx as i32 * row_h, (w - 6).max(1), row_h);
                    let is_sel = idx == *selected;
                    let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
                    if is_sel {
                        c.fill_rect(r.x, r.y, u(r.w), u(r.h), theme.selection);
                        stroke_1px(c, r, theme.primary_bg);
                    } else if is_hov {
                        c.fill_rect(r.x, r.y, u(r.w), u(r.h), theme.form.button_hover);
                    }
                    let fg = theme.text;
                    let area = Rect::new(r.x + 2, r.y, (r.w - 4).max(4), r.h);
                    draw_drop_visual(c, text, em, area, visual, fg);
                }
            }
            PopupSpec::CounterGrid { selected, .. } => {
                let cell = (em as i32 * 2 + 2).max(28);
                for n in 1..=20u32 {
                    let idx = (n - 1) as i32;
                    let col = idx % 4;
                    let row = idx / 4;
                    let r = Rect::new(6 + col * cell, 6 + row * cell, cell, cell);
                    let is_sel = n == *selected;
                    let is_hov = hover.is_some_and(|(hx, hy)| r.contains(hx, hy));
                    if is_sel {
                        c.fill_rect(r.x + 1, r.y + 1, u(r.w - 2), u(r.h - 2), theme.primary_bg);
                    } else if is_hov {
                        c.fill_rect(
                            r.x + 1,
                            r.y + 1,
                            u(r.w - 2),
                            u(r.h - 2),
                            theme.form.button_hover,
                        );
                    }
                    let s = n.to_string();
                    let tw = text.width(&s, em);
                    let fg = if is_sel {
                        theme.primary_text
                    } else {
                        theme.text
                    };
                    text.draw(c, r.x + (r.w - tw) / 2, r.y + (r.h - lh) / 2, &s, em, fg);
                }
            }
            PopupSpec::CornerRadius { value, max, .. } => {
                let label = tr("圆角半径");
                let lw = text.width(label, em);
                text.draw(c, 10, (h - lh) / 2, label, em, theme.text);
                let val_str = format!("{value}");
                let val_box = Rect::new(w - 40, (h - 24) / 2, 30, 24);
                c.fill_rect(
                    val_box.x,
                    val_box.y,
                    u(val_box.w),
                    u(val_box.h),
                    theme.form.field_bg,
                );
                stroke_1px(c, val_box, theme.form.field_edge);
                let vw = text.width(&val_str, em);
                text.draw(
                    c,
                    val_box.x + (val_box.w - vw) / 2,
                    val_box.y + (val_box.h - lh) / 2,
                    &val_str,
                    em,
                    theme.text,
                );
                let (lo, hi) = corner_slider_span(w, lw);
                draw_mini_slider(c, lo, hi, h / 2, *value as f64 / (*max).max(1) as f64);
            }
            PopupSpec::ColorPicker {
                h: hue, s, v, rgb, ..
            } => {
                let (sv_r, hue_r, foot_r) = color_picker_rects(w, h, em);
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
                // Active (S, V) double-ring crosshair circle.
                let cx =
                    sv_r.x + ((*s / 100.0).clamp(0.0, 1.0) * f64::from(sv_r.w - 1)).round() as i32;
                let cy = sv_r.y
                    + ((1.0 - (*v / 100.0).clamp(0.0, 1.0)) * f64::from(sv_r.h - 1)).round() as i32;
                crate::ui::canvas::ring(c, cx, cy, 5.5, 0xFF00_0000);
                crate::ui::canvas::ring(c, cx, cy, 4.5, 0xFFFF_FFFF);

                // Vertical Hue rainbow strip (0°..360°).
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

                // Footer: color preview swatch + crisp #RRGGBB hex code.
                let sw = Rect::new(foot_r.x, foot_r.y + 2, foot_r.h - 4, foot_r.h - 4);
                c.fill_rect(sw.x, sw.y, u(sw.w), u(sw.h), *rgb | 0xFF00_0000);
                stroke_1px(c, sw, theme.form.field_edge);
                let hex = format!(
                    "#{}",
                    super::super::hex_digits_of(*rgb).to_ascii_uppercase()
                );
                text.draw(
                    c,
                    sw.right() + 10,
                    foot_r.y + (foot_r.h - lh) / 2,
                    &hex,
                    em,
                    theme.text,
                );
                let hint = tr("拖动取色");
                let hw = text.width(hint, em);
                text.draw(
                    c,
                    foot_r.right() - hw,
                    foot_r.y + (foot_r.h - lh) / 2,
                    hint,
                    em,
                    theme.muted,
                );
            }
            PopupSpec::OutputMenu {
                shadow_on,
                shadow_px,
                border_on,
                border_px,
                ..
            } => {
                let row_h = (em as i32 * 2 + 8).max(34);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                let r1 = Rect::new(8, 8 + row_h, w - 16, row_h);
                draw_output_row(
                    c,
                    text,
                    em,
                    r0,
                    tr("投影"),
                    *shadow_on,
                    *shadow_px,
                    2,
                    40,
                    hover,
                );
                draw_output_row(
                    c,
                    text,
                    em,
                    r1,
                    tr("边框"),
                    *border_on,
                    *border_px,
                    1,
                    32,
                    hover,
                );
            }
        }
    }

    /// Handle left mouse button press at `(x, y)` inside the popup.
    pub(in crate::app) fn mouse_down(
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
                let row_h = (em as i32 * 2 - 2).max(24);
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
                let cell = (em as i32 * 2 + 2).max(28);
                let col = (x - 6) / cell;
                let row = (y - 6) / cell;
                if x >= 6 && y >= 6 && (0..4).contains(&col) && (0..5).contains(&row) {
                    let n = (row * 4 + col + 1) as u32;
                    return (Some(PopupAction::PickCounter(n)), PopupDrag::None);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::CornerRadius { max, .. } => {
                let lw = text.width(tr("圆角半径"), em);
                let (lo, hi) = corner_slider_span(w, lw);
                let val = slider_from_x(x, lo, hi, 0, *max);
                (
                    Some(PopupAction::SetCornerRadius(val)),
                    PopupDrag::CornerSlider,
                )
            }
            PopupSpec::ColorPicker { h: hue, s, v, .. } => {
                let (sv_r, hue_r, _) = color_picker_rects(w, h, em);
                if sv_r.contains(x, y) {
                    let (ns, nv) = sv_from_xy(x, y, sv_r);
                    return (Some(PopupAction::SetHsv(*hue, ns, nv)), PopupDrag::ColorSv);
                }
                if hue_r.contains(x, y) {
                    let nh = hue_from_y(y, hue_r);
                    return (Some(PopupAction::SetHsv(nh, *s, *v)), PopupDrag::ColorHue);
                }
                (None, PopupDrag::None)
            }
            PopupSpec::OutputMenu { .. } => {
                let row_h = (em as i32 * 2 + 8).max(34);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                let r1 = Rect::new(8, 8 + row_h, w - 16, row_h);
                if r0.contains(x, y) {
                    let (cb, lo, hi) = output_row_parts(r0, em);
                    if x <= cb.right() + em as i32 * 3 {
                        return (Some(PopupAction::ToggleShadow), PopupDrag::None);
                    }
                    let px = slider_from_x(x, lo, hi, 2, 40);
                    return (Some(PopupAction::SetShadowPx(px)), PopupDrag::ShadowSlider);
                }
                if r1.contains(x, y) {
                    let (cb, lo, hi) = output_row_parts(r1, em);
                    if x <= cb.right() + em as i32 * 3 {
                        return (Some(PopupAction::ToggleBorder), PopupDrag::None);
                    }
                    let px = slider_from_x(x, lo, hi, 1, 32);
                    return (Some(PopupAction::SetBorderPx(px)), PopupDrag::BorderSlider);
                }
                (None, PopupDrag::None)
            }
        }
    }

    /// Handle active mouse drag inside the popup.
    pub(in crate::app) fn mouse_drag(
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
                let (lo, hi) = corner_slider_span(w, lw);
                Some(PopupAction::SetCornerRadius(slider_from_x(
                    x, lo, hi, 0, *max,
                )))
            }
            (PopupSpec::ColorPicker { h: hue, .. }, PopupDrag::ColorSv) => {
                let (sv_r, _, _) = color_picker_rects(w, h, em);
                let (ns, nv) = sv_from_xy(x, y, sv_r);
                Some(PopupAction::SetHsv(*hue, ns, nv))
            }
            (PopupSpec::ColorPicker { s, v, .. }, PopupDrag::ColorHue) => {
                let (_, hue_r, _) = color_picker_rects(w, h, em);
                let nh = hue_from_y(y, hue_r);
                Some(PopupAction::SetHsv(nh, *s, *v))
            }
            (PopupSpec::OutputMenu { .. }, PopupDrag::ShadowSlider) => {
                let row_h = (em as i32 * 2 + 8).max(34);
                let r0 = Rect::new(8, 8, w - 16, row_h);
                let (_, lo, hi) = output_row_parts(r0, em);
                Some(PopupAction::SetShadowPx(slider_from_x(x, lo, hi, 2, 40)))
            }
            (PopupSpec::OutputMenu { .. }, PopupDrag::BorderSlider) => {
                let row_h = (em as i32 * 2 + 8).max(34);
                let r1 = Rect::new(8, 8 + row_h, w - 16, row_h);
                let (_, lo, hi) = output_row_parts(r1, em);
                Some(PopupAction::SetBorderPx(slider_from_x(x, lo, hi, 1, 32)))
            }
            _ => None,
        }
    }

    /// Handle mouse wheel scrolled inside the popup.
    pub(in crate::app) fn wheel(&self, delta: i32, y: i32, em: u32) -> Option<PopupAction> {
        match self {
            PopupSpec::CornerRadius { value, max, .. } => {
                let next = (*value as i32 + delta * 2).clamp(0, *max as i32) as usize;
                Some(PopupAction::SetCornerRadius(next))
            }
            PopupSpec::OutputMenu {
                shadow_px,
                border_px,
                ..
            } => {
                let row_h = (em as i32 * 2 + 8).max(34);
                if y < 8 + row_h {
                    let next = (*shadow_px as i32 + delta * 2).clamp(2, 40) as usize;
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

fn draw_mini_slider(c: &mut Canvas, lo: i32, hi: i32, cy: i32, frac: f64) {
    let theme = c.theme;
    let frac = frac.clamp(0.0, 1.0);
    let tx = lo + ((hi - lo) as f64 * frac).round() as i32;
    c.fill_round_rect(lo, cy - 1, u(hi - lo), 3, 1, theme.form.track);
    if tx > lo {
        c.fill_round_rect(lo, cy - 1, u(tx - lo), 3, 1, theme.primary_bg);
    }
    c.fill_round_rect(tx - 5, cy - 5, 11, 11, 5, theme.primary_bg);
    c.fill_round_rect(tx - 3, cy - 3, 7, 7, 3, theme.primary_text);
}

fn corner_slider_span(w: i32, label_w: i32) -> (i32, i32) {
    let lo = (10 + label_w + 12).min(w - 60);
    let hi = (w - 50).max(lo + 16);
    (lo, hi)
}

fn color_picker_rects(w: i32, h: i32, em: u32) -> (Rect, Rect, Rect) {
    let pad = 10;
    let gap = 8;
    let hue_w = (em as i32 * 3 / 2).clamp(18, 28);
    let foot_h = (em as i32 * 2 + 6).max(32);
    let sv_w = (w - pad * 2 - gap - hue_w).max(60);
    let sv_h = (h - pad * 2 - gap - foot_h).max(60);
    let sv_r = Rect::new(pad, pad, sv_w, sv_h);
    let hue_r = Rect::new(sv_r.right() + gap, pad, hue_w, sv_h);
    let foot_r = Rect::new(pad, sv_r.bottom() + gap, w - pad * 2, foot_h);
    (sv_r, hue_r, foot_r)
}

fn output_row_parts(row: Rect, em: u32) -> (Rect, i32, i32) {
    let em = em as i32;
    let cb_s = (em + 2).clamp(14, 20);
    let cb = Rect::new(row.x + 2, row.y + (row.h - cb_s) / 2, cb_s, cb_s);
    let lo = cb.right() + em * 3 + 12;
    let hi = (row.right() - em * 3 - 4).max(lo + 20);
    (cb, lo, hi)
}

#[allow(clippy::too_many_arguments)]
fn draw_output_row(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    row: Rect,
    label: &str,
    on: bool,
    val: usize,
    min: usize,
    max: usize,
    hover: Option<(i32, i32)>,
) {
    let theme = c.theme;
    let lh = text.line_height(em);
    let (cb, lo, hi) = output_row_parts(row, em);
    if hover.is_some_and(|(hx, hy)| row.contains(hx, hy)) {
        c.fill_round_rect(
            row.x,
            row.y + 1,
            u(row.w),
            u(row.h - 2),
            3,
            theme.form.row_focus,
        );
    }
    if on {
        c.fill_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), 3, theme.primary_bg);
        let mask = icons::render(Icon::Check, u(cb.w));
        c.blit_mask(cb.x, cb.y, u(cb.w), u(cb.h), &mask, theme.primary_text);
    } else {
        c.fill_round_rect(cb.x, cb.y, u(cb.w), u(cb.h), 3, theme.form.field_bg);
        stroke_1px(c, cb, theme.form.field_edge);
    }
    text.draw(
        c,
        cb.right() + 7,
        row.y + (row.h - lh) / 2,
        label,
        em,
        theme.text,
    );
    let frac = (val.saturating_sub(min) as f64) / (max.saturating_sub(min)).max(1) as f64;
    draw_mini_slider(c, lo, hi, row.y + row.h / 2, frac);
    let txt = tr_fmt!("{px}px", px = val);
    let tw = text.width(&txt, em);
    text.draw(
        c,
        row.right() - tw - 2,
        row.y + (row.h - lh) / 2,
        &txt,
        em,
        if on { theme.text } else { theme.muted },
    );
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

fn sv_from_xy(x: i32, y: i32, sv_r: Rect) -> (f64, f64) {
    let sf = ((x - sv_r.x) as f64 / (sv_r.w - 1).max(1) as f64).clamp(0.0, 1.0);
    let vf = 1.0 - ((y - sv_r.y) as f64 / (sv_r.h - 1).max(1) as f64).clamp(0.0, 1.0);
    ((sf * 100.0).round(), (vf * 100.0).round())
}

fn hue_from_y(y: i32, hue_r: Rect) -> f64 {
    let hf = ((y - hue_r.y) as f64 / (hue_r.h - 1).max(1) as f64).clamp(0.0, 1.0);
    (hf * 360.0).round().clamp(0.0, 359.0)
}
