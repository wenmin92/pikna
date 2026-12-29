//! Interactive centered modal dialog card: scrim, title, wrapped body, and
//! clickable action buttons with shortcut hints.
//!
//! Pure layout, software rendering, and hit-testing — holds no application
//! state (mirroring [`super::welcome`]). All dimensions scale from `em`
//! (body font size in physical pixels).

use super::canvas::Canvas;
use super::text::Text;

const MARGIN: f32 = 0.8;
const PAD_X: f32 = 1.4;
const PAD_Y: f32 = 1.2;
const MIN_WIDTH: f32 = 18.0;
const MAX_WIDTH: f32 = 28.0;
const TITLE_SCALE: f32 = 1.15;
const RADIUS: f32 = 0.55;
const BTN_RADIUS: f32 = 0.35;
const BTN_HEIGHT: f32 = 2.15;
const BTN_MIN_WIDTH: f32 = 5.2;
const BTN_PAD_X: f32 = 0.9;
const BTN_GAP: f32 = 0.6;
const KEY_GAP: f32 = 0.5;
const SECTION_GAP: f32 = 0.65;
const ACTIONS_GAP: f32 = 1.15;
const SCRIM: u32 = 0x6600_0000;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

/// Rectangle in window coordinates (physical pixels).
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

/// One action button described by the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ButtonSpec {
    pub label: String,
    pub key: String,
    pub primary: bool,
}

/// Owned modal content prepared before painting so the surface borrow stays disjoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    pub title: String,
    pub body: String,
    pub accent: u32,
    pub buttons: Vec<ButtonSpec>,
}

/// Pointer and keyboard state affecting how the dialog paints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub hover: Option<usize>,
    pub down: Option<usize>,
    pub focus: usize,
    /// Show an explicit keyboard focus ring once the user navigates with Tab/arrows.
    pub focus_visible: bool,
}

/// One laid-out line of text in window coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub x: i32,
    pub y: i32,
    pub s: String,
}

/// One laid-out button in window coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ButtonLayout {
    pub rect: Rect,
    pub label: String,
    pub label_x: i32,
    pub key: String,
    pub key_x: i32,
    pub text_y: i32,
    pub primary: bool,
}

/// Complete laid-out modal dialog in window coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub card: Rect,
    pub title: Line,
    pub title_em: u32,
    pub body: Vec<Line>,
    pub buttons: Vec<ButtonLayout>,
}

impl Layout {
    /// Index of the button under `at` (window coordinates), if any.
    pub fn hit(&self, at: (i32, i32)) -> Option<usize> {
        self.buttons.iter().position(|b| b.rect.contains(at))
    }
}

/// Compute a centered layout inside `win` (width, height in physical pixels).
/// Returns `None` when fonts are unavailable or the window is too tiny to draw.
pub fn layout(text: &mut Text, em: u32, win: (i32, i32), content: &Content) -> Option<Layout> {
    if !text.available() || win.0 <= 0 || win.1 <= 0 {
        return None;
    }
    let margin = scaled(em, MARGIN);
    let pad_x = scaled(em, PAD_X);
    let pad_y = scaled(em, PAD_Y);
    let max_card_w = (win.0 - 2 * margin).min(scaled(em, MAX_WIDTH));
    let max_inner_w = max_card_w - 2 * pad_x;
    if max_inner_w <= em as i32 {
        return None;
    }
    let min_inner_w = (scaled(em, MIN_WIDTH) - 2 * pad_x).min(max_inner_w);

    let title_em = scaled(em, TITLE_SCALE).max(em as i32) as u32;
    let title_lh = text.line_height(title_em);
    let body_lh = text.line_height(em);
    let btn_h = scaled(em, BTN_HEIGHT).max(body_lh + 4);
    let btn_pad_x = scaled(em, BTN_PAD_X);
    let btn_min_w = scaled(em, BTN_MIN_WIDTH);
    let btn_gap = scaled(em, BTN_GAP);
    let key_gap = scaled(em, KEY_GAP);
    let sec_gap = scaled(em, SECTION_GAP);
    let act_gap = scaled(em, ACTIONS_GAP);

    // Measure natural button widths first so the card widens cleanly to keep
    // buttons on a single row whenever window width allows.
    let natural_widths: Vec<i32> = content
        .buttons
        .iter()
        .map(|b| {
            let lw = text.width(&b.label, em);
            let kw = if b.key.is_empty() {
                0
            } else {
                key_gap + text.width(&b.key, em)
            };
            (lw + kw + 2 * btn_pad_x).max(btn_min_w)
        })
        .collect();
    let row_w: i32 = natural_widths.iter().sum::<i32>()
        + btn_gap * (content.buttons.len().saturating_sub(1) as i32);

    let title_w = text.width(&content.title, title_em).min(max_inner_w);
    let body_lines_full = if content.body.is_empty() {
        Vec::new()
    } else {
        text.wrap(&content.body, em, max_inner_w)
    };
    let body_w = body_lines_full
        .iter()
        .map(|l| text.width(l, em))
        .max()
        .unwrap_or(0);

    let inner_w = title_w
        .max(body_w)
        .max(row_w.min(max_inner_w))
        .max(min_inner_w)
        .min(max_inner_w);

    // Re-wrap body at the final inner_w if narrower than max_inner_w, and
    // lay out buttons in one row if they fit or wrap into stacked rows if not.
    let title_s = text.ellipsize(&content.title, title_em, inner_w);
    let mut body_lines = if content.body.is_empty() {
        Vec::new()
    } else if inner_w == max_inner_w {
        body_lines_full
    } else {
        text.wrap(&content.body, em, inner_w)
    };

    // Place buttons in relative coordinates (x in 0..inner_w, y starting at 0).
    let single_row = row_w <= inner_w;
    let mut btn_rows: Vec<Vec<(usize, i32)>> = Vec::new();
    if single_row {
        btn_rows.push(
            natural_widths
                .iter()
                .enumerate()
                .map(|(i, &w)| (i, w))
                .collect(),
        );
    } else {
        let mut cur: Vec<(usize, i32)> = Vec::new();
        let mut cur_w = 0;
        for (i, &nw) in natural_widths.iter().enumerate() {
            let w = nw.min(inner_w);
            let add = if cur.is_empty() { w } else { btn_gap + w };
            if !cur.is_empty() && cur_w + add > inner_w {
                btn_rows.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            cur_w += if cur.is_empty() { w } else { btn_gap + w };
            cur.push((i, w));
        }
        if !cur.is_empty() {
            btn_rows.push(cur);
        }
    }

    let buttons_h = if btn_rows.is_empty() {
        0
    } else {
        btn_rows.len() as i32 * btn_h + (btn_rows.len() as i32 - 1) * btn_gap
    };
    let buttons_block_h = if buttons_h > 0 {
        act_gap + buttons_h
    } else {
        0
    };

    // Keep buttons visible even in short windows by truncating body lines first.
    let max_card_h = (win.1 - 2 * margin).max(1);
    let avail_body_h = max_card_h - 2 * pad_y - title_lh - sec_gap - buttons_block_h;
    let max_body_lines = if avail_body_h > 0 && body_lh > 0 {
        (avail_body_h / body_lh) as usize
    } else {
        0
    };
    if body_lines.len() > max_body_lines {
        body_lines.truncate(max_body_lines);
        if let Some(last) = body_lines.last_mut() {
            *last = text.ellipsize(&format!("{last}…"), em, inner_w);
        }
    }

    let mut rel_y = pad_y;
    let title_rel = Line {
        x: pad_x,
        y: rel_y,
        s: title_s,
    };
    rel_y += title_lh;

    let mut body_rel = Vec::with_capacity(body_lines.len());
    if !body_lines.is_empty() {
        rel_y += sec_gap;
        for line in body_lines {
            body_rel.push(Line {
                x: pad_x,
                y: rel_y,
                s: line,
            });
            rel_y += body_lh;
        }
    }

    let mut buttons_rel = vec![None; content.buttons.len()];
    if !btn_rows.is_empty() {
        rel_y += act_gap;
        for row in &btn_rows {
            let this_row_w: i32 = row.iter().map(|&(_, w)| w).sum::<i32>()
                + btn_gap * (row.len().saturating_sub(1) as i32);
            // Right-align single or multi-button rows inside the card for clean balance.
            let mut bx = pad_x + (inner_w - this_row_w).max(0);
            for &(idx, bw) in row {
                let spec = &content.buttons[idx];
                let rect = Rect {
                    x: bx,
                    y: rel_y,
                    w: bw,
                    h: btn_h,
                };
                let max_text_w = (bw - 2 * btn_pad_x).max(0);
                let (label, key, label_x, key_x) = if spec.key.is_empty() {
                    let lbl = text.ellipsize(&spec.label, em, max_text_w);
                    let lw = text.width(&lbl, em);
                    let lx = bx + (bw - lw) / 2;
                    (lbl, String::new(), lx, bx + bw)
                } else {
                    let kw = text.width(&spec.key, em);
                    let label_room = (max_text_w - kw - key_gap).max(0);
                    if label_room >= em as i32 {
                        let lbl = text.ellipsize(&spec.label, em, label_room);
                        let lw = text.width(&lbl, em);
                        let total = lw + key_gap + kw;
                        let lx = bx + (bw - total) / 2;
                        (lbl, spec.key.clone(), lx, lx + lw + key_gap)
                    } else {
                        let lbl = text.ellipsize(&spec.label, em, max_text_w);
                        let lw = text.width(&lbl, em);
                        let lx = bx + (bw - lw) / 2;
                        (lbl, String::new(), lx, bx + bw)
                    }
                };
                buttons_rel[idx] = Some(ButtonLayout {
                    rect,
                    label,
                    label_x,
                    key,
                    key_x,
                    text_y: rel_y + (btn_h - body_lh) / 2,
                    primary: spec.primary,
                });
                bx += bw + btn_gap;
            }
            rel_y += btn_h + btn_gap;
        }
        rel_y -= btn_gap;
    }

    let card_w = inner_w + 2 * pad_x;
    let card_h = rel_y + pad_y;
    let card = Rect {
        x: (win.0 - card_w) / 2,
        y: (win.1 - card_h) / 2,
        w: card_w,
        h: card_h,
    };

    let shift_line = |l: Line| Line {
        x: card.x + l.x,
        y: card.y + l.y,
        s: l.s,
    };
    let buttons = buttons_rel
        .into_iter()
        .flatten()
        .map(|b| ButtonLayout {
            rect: Rect {
                x: card.x + b.rect.x,
                y: card.y + b.rect.y,
                ..b.rect
            },
            label: b.label,
            label_x: card.x + b.label_x,
            key: b.key,
            key_x: card.x + b.key_x,
            text_y: card.y + b.text_y,
            primary: b.primary,
        })
        .collect();

    Some(Layout {
        card,
        title: shift_line(title_rel),
        title_em,
        body: body_rel.into_iter().map(shift_line).collect(),
        buttons,
    })
}

/// Paint the translucent scrim, centered card, text, and interactive buttons.
pub fn draw(c: &mut Canvas, text: &mut Text, em: u32, layout: &Layout, accent: u32, look: Look) {
    let theme = c.theme;
    // Translucent backdrop marks the rest of the window as modal-blocked.
    c.fill_rect(0, 0, c.w, c.h, SCRIM);

    let card = layout.card;
    let radius = scaled(em, RADIUS).max(1) as usize;
    c.fill_round_rect(
        card.x,
        card.y,
        card.w.max(0) as usize,
        card.h.max(0) as usize,
        radius,
        theme.form.panel_bg,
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

    text.draw(
        c,
        layout.title.x,
        layout.title.y,
        &layout.title.s,
        layout.title_em,
        accent,
    );
    for line in &layout.body {
        text.draw(c, line.x, line.y, &line.s, em, theme.text);
    }

    let btn_r = scaled(em, BTN_RADIUS).max(1) as usize;
    for (i, b) in layout.buttons.iter().enumerate() {
        let hovered = look.hover == Some(i);
        let down = look.down == Some(i);
        let (fill, fg, key_fg) = if b.primary {
            let fill = if down {
                theme.welcome.primary_down
            } else if hovered {
                theme.primary_hover
            } else {
                theme.primary_bg
            };
            (fill, theme.primary_text, theme.welcome.primary_hint)
        } else {
            let fill = if down {
                theme.selection
            } else if hovered {
                theme.form.button_hover
            } else {
                theme.form.button_bg
            };
            (fill, theme.text, theme.muted)
        };
        let r = b.rect;
        c.fill_round_rect(
            r.x,
            r.y,
            r.w.max(0) as usize,
            r.h.max(0) as usize,
            btn_r,
            fill,
        );
        if !b.primary {
            c.stroke_round_rect(
                r.x,
                r.y,
                r.w.max(0) as usize,
                r.h.max(0) as usize,
                btn_r,
                1,
                theme.rule,
            );
        }
        if look.focus_visible && look.focus == i {
            c.stroke_round_rect(
                r.x - 2,
                r.y - 2,
                (r.w + 4).max(0) as usize,
                (r.h + 4).max(0) as usize,
                btn_r + 2,
                2,
                theme.accent,
            );
        }
        text.draw(c, b.label_x, b.text_y, &b.label, em, fg);
        if !b.key.is_empty() {
            text.draw(c, b.key_x, b.text_y, &b.key, em, key_fg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{DARK, LIGHT};

    fn sample_unsaved() -> Content {
        Content {
            title: "有未保存的修改".into(),
            body: "这张图已经被编辑，还没有保存。".into(),
            accent: DARK.accent,
            buttons: vec![
                ButtonSpec {
                    label: "另存为…".into(),
                    key: "S".into(),
                    primary: true,
                },
                ButtonSpec {
                    label: "放弃修改".into(),
                    key: "D".into(),
                    primary: false,
                },
                ButtonSpec {
                    label: "取消".into(),
                    key: "Esc".into(),
                    primary: false,
                },
            ],
        }
    }

    #[test]
    fn layout_places_three_non_overlapping_buttons_and_hit_tests_accurately() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let content = sample_unsaved();
        let lay = layout(&mut text, 14, (800, 600), &content).expect("fits in 800x600");
        assert_eq!(lay.buttons.len(), 3);
        // All buttons lie inside the card and sit in left-to-right order on one row.
        for (i, b) in lay.buttons.iter().enumerate() {
            assert!(b.rect.x >= lay.card.x);
            assert!(b.rect.x + b.rect.w <= lay.card.x + lay.card.w);
            assert!(b.rect.y >= lay.card.y);
            assert!(b.rect.y + b.rect.h <= lay.card.y + lay.card.h);
            let cx = b.rect.x + b.rect.w / 2;
            let cy = b.rect.y + b.rect.h / 2;
            assert_eq!(lay.hit((cx, cy)), Some(i), "center of button {i}");
        }
        assert_eq!(lay.buttons[0].rect.y, lay.buttons[1].rect.y);
        assert_eq!(lay.buttons[1].rect.y, lay.buttons[2].rect.y);
        assert!(lay.buttons[0].rect.x + lay.buttons[0].rect.w < lay.buttons[1].rect.x);
        assert!(lay.buttons[1].rect.x + lay.buttons[1].rect.w < lay.buttons[2].rect.x);
        // Outside the card hits nothing.
        assert_eq!(lay.hit((0, 0)), None);
        assert_eq!(lay.hit((lay.card.x + 2, lay.card.y + 2)), None);
    }

    #[test]
    fn narrow_window_wraps_buttons_and_tiny_windows_never_panic() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let content = sample_unsaved();
        let narrow = layout(&mut text, 14, (220, 320), &content).expect("fits in 220x320");
        assert_eq!(narrow.buttons.len(), 3);
        assert!(narrow.card.w <= 220);
        for b in &narrow.buttons {
            assert!(b.rect.x + b.rect.w <= narrow.card.x + narrow.card.w);
        }
        // Extreme sizes never panic when laying out or drawing.
        for (w, h) in [(1usize, 1usize), (20, 20), (160, 120), (800, 600)] {
            for theme in [&DARK, &LIGHT] {
                let mut buf = vec![0xFF1B_1B1Bu32; w * h];
                let mut c = Canvas::with_theme(&mut buf, w, h, theme);
                if let Some(lay) = layout(&mut text, 14, (w as i32, h as i32), &content) {
                    draw(
                        &mut c,
                        &mut text,
                        14,
                        &lay,
                        theme.accent,
                        Look {
                            hover: Some(1),
                            down: None,
                            focus: 2,
                            focus_visible: true,
                        },
                    );
                }
            }
        }
    }
}
