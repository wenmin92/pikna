//! Toggleable bottom-left mode shortcut hint card (Issue #84).
//!
//! Renders a compact, semi-transparent panel with keycap badges and short
//! descriptions for the active mode (annotation, crop, perspective, color
//! picker, compare), plus a clickable collapse/expand control so users can
//! discover shortcuts at a glance without cluttering the picture.
//!
//! Pure layout, software rendering, and hit-testing — holds no app state.

use super::canvas::Canvas;
use super::text::Text;

const MARGIN: f32 = 0.6;
const PAD_X: f32 = 0.65;
const PAD_Y: f32 = 0.45;
const RADIUS: f32 = 0.4;
const CAP_PAD_X: f32 = 0.35;
const CAP_PAD_Y: f32 = 0.10;
const CAP_RADIUS: f32 = 0.22;
const KEY_LABEL_GAP: f32 = 0.35;
const ITEM_GAP_X: f32 = 0.9;
const ROW_GAP_Y: f32 = 0.32;
const HEADER_GAP: f32 = 0.4;
const SMALL_SCALE: f32 = 0.86;
const MAX_WIDTH_EM: f32 = 34.0;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

/// Rectangle in canvas coordinates (physical pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, (px, py): (i32, i32)) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// One shortcut entry shown as `[key] label`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HintItem {
    pub key: String,
    pub label: String,
}

impl HintItem {
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
        }
    }
}

/// Owned hint card content prepared before painting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    pub title: String,
    pub toggle_label: String,
    pub items: Vec<HintItem>,
    pub collapsed: bool,
}

/// Pointer state for the collapse/expand toggle target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub hover: bool,
    pub down: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PlacedItem {
    cap: Rect,
    key: String,
    key_x: i32,
    key_y: i32,
    label: String,
    label_x: i32,
    label_y: i32,
}

/// Laid-out hint card (expanded or collapsed pill) in canvas coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub card: Rect,
    pub toggle: Rect,
    pub toggle_text_x: i32,
    pub toggle_text_y: i32,
    pub toggle_label: String,
    pub title: String,
    pub title_x: i32,
    pub title_y: i32,
    pub small_em: u32,
    pub collapsed: bool,
    items: Vec<PlacedItem>,
}

impl Layout {
    /// Whether `at` hits the collapse/expand toggle button (or the whole collapsed pill).
    pub fn hit_toggle(&self, at: (i32, i32)) -> bool {
        self.toggle.contains(at)
    }

    /// Whether `at` falls anywhere inside the card (used to prevent canvas strokes
    /// from starting on top of the hint overlay).
    pub fn contains(&self, at: (i32, i32)) -> bool {
        self.card.contains(at)
    }
}

/// Compute layout anchored at bottom-left of `canvas_size`, leaving `bottom_clearance`
/// pixels clear above the bottom edge (e.g. for the info bar).
pub fn layout(
    text: &mut Text,
    em: u32,
    canvas_size: (i32, i32),
    bottom_clearance: i32,
    content: &Content,
) -> Option<Layout> {
    if !text.available() || content.items.is_empty() || canvas_size.0 <= 0 || canvas_size.1 <= 0 {
        return None;
    }
    let small_em = scaled(em, SMALL_SCALE).max(10) as u32;
    let lh = text.line_height(small_em);
    let margin = scaled(em, MARGIN).max(6);
    let pad_x = scaled(em, PAD_X).max(6);
    let pad_y = scaled(em, PAD_Y).max(4);
    let avail_w = canvas_size.0 - 2 * margin;
    if avail_w < scaled(em, 8.0) {
        return None;
    }
    let bottom_y = canvas_size.1 - margin - bottom_clearance.max(0);
    if bottom_y < margin + lh + 2 * pad_y {
        return None;
    }

    if content.collapsed {
        let tw = text.width(&content.toggle_label, small_em);
        let w = (tw + 2 * pad_x).min(avail_w);
        let h = lh + 2 * pad_y;
        let card = Rect {
            x: margin,
            y: bottom_y - h,
            w,
            h,
        };
        let lbl = text.ellipsize(&content.toggle_label, small_em, (w - 2 * pad_x).max(0));
        return Some(Layout {
            card,
            toggle: card,
            toggle_text_x: card.x + pad_x,
            toggle_text_y: card.y + pad_y,
            toggle_label: lbl,
            title: String::new(),
            title_x: 0,
            title_y: 0,
            small_em,
            collapsed: true,
            items: Vec::new(),
        });
    }

    let max_card_w = avail_w.min(scaled(em, MAX_WIDTH_EM));
    let max_inner_w = (max_card_w - 2 * pad_x).max(1);
    let cap_px = scaled(em, CAP_PAD_X).max(4);
    let cap_py = scaled(em, CAP_PAD_Y).max(1);
    let cap_h = lh + 2 * cap_py;
    let kl_gap = scaled(em, KEY_LABEL_GAP).max(4);
    let item_gap = scaled(em, ITEM_GAP_X).max(8);
    let row_gap = scaled(em, ROW_GAP_Y).max(4);
    let header_gap = scaled(em, HEADER_GAP).max(5);

    // Measure every item and flow-wrap into compact rows inside max_inner_w.
    let mut rows: Vec<Vec<(usize, i32, i32, i32)>> = Vec::new();
    let mut cur_row: Vec<(usize, i32, i32, i32)> = Vec::new();
    let mut cur_w = 0;
    for (idx, item) in content.items.iter().enumerate() {
        let kw = text.width(&item.key, small_em);
        let cap_w = kw + 2 * cap_px;
        let lw = text.width(&item.label, small_em);
        let total_w = cap_w + kl_gap + lw;
        let add = if cur_row.is_empty() {
            total_w
        } else {
            item_gap + total_w
        };
        if !cur_row.is_empty() && cur_w + add > max_inner_w {
            rows.push(std::mem::take(&mut cur_row));
            cur_w = 0;
        }
        cur_w += if cur_row.is_empty() {
            total_w
        } else {
            item_gap + total_w
        };
        cur_row.push((idx, cap_w, lw, total_w));
    }
    if !cur_row.is_empty() {
        rows.push(cur_row);
    }

    let rows_widest = rows
        .iter()
        .map(|row| {
            row.iter().map(|&(_, _, _, tw)| tw).sum::<i32>()
                + item_gap * (row.len().saturating_sub(1) as i32)
        })
        .max()
        .unwrap_or(0);

    let toggle_pad_x = scaled(em, 0.35).max(4);
    let toggle_pad_y = scaled(em, 0.12).max(2);
    let toggle_tw = text.width(&content.toggle_label, small_em);
    let toggle_w = toggle_tw + 2 * toggle_pad_x;
    let toggle_h = lh + 2 * toggle_pad_y;
    let title_w = text.width(&content.title, small_em);
    let header_min_w = title_w + item_gap + toggle_w;

    let inner_w = rows_widest.max(header_min_w).min(max_inner_w);
    let card_w = inner_w + 2 * pad_x;
    let items_h = rows.len() as i32 * cap_h + (rows.len().saturating_sub(1) as i32) * row_gap;
    let card_h = pad_y + toggle_h + header_gap + items_h + pad_y;
    if bottom_y - card_h < margin {
        // Window is too short for the expanded card; caller stays unobstructed.
        return None;
    }

    let card = Rect {
        x: margin,
        y: bottom_y - card_h,
        w: card_w,
        h: card_h,
    };

    let toggle = Rect {
        x: card.x + pad_x + inner_w - toggle_w,
        y: card.y + pad_y,
        w: toggle_w,
        h: toggle_h,
    };
    let title_room = (toggle.x - (card.x + pad_x) - item_gap / 2).max(0);
    let title = text.ellipsize(&content.title, small_em, title_room);
    let title_x = card.x + pad_x;
    let title_y = card.y + pad_y + toggle_pad_y;

    let mut placed = Vec::with_capacity(content.items.len());
    let mut ry = card.y + pad_y + toggle_h + header_gap;
    for row in &rows {
        let mut rx = card.x + pad_x;
        for &(idx, cap_w, _lw, total_w) in row {
            let item = &content.items[idx];
            let cap = Rect {
                x: rx,
                y: ry,
                w: cap_w,
                h: cap_h,
            };
            let label_x = rx + cap_w + kl_gap;
            let label_room = (card.x + pad_x + inner_w - label_x).max(0);
            let label = text.ellipsize(&item.label, small_em, label_room);
            placed.push(PlacedItem {
                cap,
                key: item.key.clone(),
                key_x: rx + cap_px,
                key_y: ry + cap_py,
                label,
                label_x,
                label_y: ry + cap_py,
            });
            rx += total_w + item_gap;
        }
        ry += cap_h + row_gap;
    }

    Some(Layout {
        card,
        toggle,
        toggle_text_x: toggle.x + toggle_pad_x,
        toggle_text_y: toggle.y + toggle_pad_y,
        toggle_label: content.toggle_label.clone(),
        title,
        title_x,
        title_y,
        small_em,
        collapsed: false,
        items: placed,
    })
}

/// Paint the mode shortcut hint card onto `c`.
pub fn draw(c: &mut Canvas, text: &mut Text, em: u32, layout: &Layout, look: Look) {
    let theme = c.theme;
    let radius = scaled(em, RADIUS).max(3) as usize;
    // Semi-transparent panel background so the picture remains subtly legible behind it.
    let bg = (theme.form.panel_bg & 0x00FF_FFFF) | 0xE600_0000;
    let card = layout.card;
    c.fill_round_rect(
        card.x,
        card.y,
        card.w.max(0) as usize,
        card.h.max(0) as usize,
        radius,
        bg,
    );
    c.stroke_round_rect(
        card.x,
        card.y,
        card.w.max(0) as usize,
        card.h.max(0) as usize,
        radius,
        1,
        theme.panel_edge,
    );

    if layout.collapsed {
        if look.hover || look.down {
            let tint = if look.down {
                theme.selection
            } else {
                theme.form.row_focus
            };
            c.fill_round_rect(
                card.x + 1,
                card.y + 1,
                (card.w - 2).max(0) as usize,
                (card.h - 2).max(0) as usize,
                radius.saturating_sub(1),
                tint,
            );
        }
        let fg = if look.hover { theme.accent } else { theme.text };
        text.draw(
            c,
            layout.toggle_text_x,
            layout.toggle_text_y,
            &layout.toggle_label,
            layout.small_em,
            fg,
        );
        return;
    }

    text.draw(
        c,
        layout.title_x,
        layout.title_y,
        &layout.title,
        layout.small_em,
        theme.accent,
    );

    let cap_r = scaled(em, CAP_RADIUS).max(2) as usize;
    let tog = layout.toggle;
    if look.hover || look.down {
        let fill = if look.down {
            theme.selection
        } else {
            theme.form.button_hover
        };
        c.fill_round_rect(
            tog.x,
            tog.y,
            tog.w.max(0) as usize,
            tog.h.max(0) as usize,
            cap_r,
            fill,
        );
    }
    let tog_fg = if look.hover { theme.text } else { theme.muted };
    text.draw(
        c,
        layout.toggle_text_x,
        layout.toggle_text_y,
        &layout.toggle_label,
        layout.small_em,
        tog_fg,
    );

    for item in &layout.items {
        let cap = item.cap;
        c.fill_round_rect(
            cap.x,
            cap.y,
            cap.w.max(0) as usize,
            cap.h.max(0) as usize,
            cap_r,
            theme.form.button_bg,
        );
        c.stroke_round_rect(
            cap.x,
            cap.y,
            cap.w.max(0) as usize,
            cap.h.max(0) as usize,
            cap_r,
            1,
            theme.rule,
        );
        text.draw(
            c,
            item.key_x,
            item.key_y,
            &item.key,
            layout.small_em,
            theme.text,
        );
        text.draw(
            c,
            item.label_x,
            item.label_y,
            &item.label,
            layout.small_em,
            theme.muted,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{DARK, LIGHT};

    fn sample(collapsed: bool) -> Content {
        Content {
            title: "标注快捷键".into(),
            toggle_label: if collapsed {
                "? 快捷键".into()
            } else {
                "? 隐藏".into()
            },
            items: vec![
                HintItem::new("1–0", "切换工具"),
                HintItem::new("[ ] / 滚轮", "粗细"),
                HintItem::new("C", "换色"),
                HintItem::new("Ctrl+Z", "撤销"),
                HintItem::new("Esc", "关闭"),
            ],
            collapsed,
        }
    }

    #[test]
    fn expanded_and_collapsed_cards_fit_inside_canvas_and_hit_test_toggle() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let exp = layout(&mut text, 14, (800, 600), 36, &sample(false)).expect("expanded fits");
        assert!(exp.card.y + exp.card.h <= 600 - 36);
        assert!(exp.card.x >= 0 && exp.card.x + exp.card.w <= 800);
        let tcx = exp.toggle.x + exp.toggle.w / 2;
        let tcy = exp.toggle.y + exp.toggle.h / 2;
        assert!(exp.hit_toggle((tcx, tcy)));
        assert!(!exp.hit_toggle((exp.card.x + 2, exp.card.y + exp.card.h - 2)));
        assert!(exp.contains((exp.card.x + 2, exp.card.y + exp.card.h - 2)));

        let col = layout(&mut text, 14, (800, 600), 0, &sample(true)).expect("collapsed fits");
        assert!(col.card.w < exp.card.w);
        assert!(col.card.h < exp.card.h);
        assert!(col.hit_toggle((col.card.x + 4, col.card.y + 4)));

        // Draws cleanly on both dark and light themes without panicking.
        for theme in [&DARK, &LIGHT] {
            let mut buf = vec![0xFF1B_1B1Bu32; 800 * 600];
            let mut c = Canvas::with_theme(&mut buf, 800, 600, theme);
            draw(
                &mut c,
                &mut text,
                14,
                &exp,
                Look {
                    hover: true,
                    down: false,
                },
            );
            draw(
                &mut c,
                &mut text,
                14,
                &col,
                Look {
                    hover: true,
                    down: true,
                },
            );
        }
    }
}
