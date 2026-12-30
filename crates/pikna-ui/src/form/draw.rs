//! 表单面板的绘制。

use super::layout::{
    button_rects, check_box, choice_cells_of, inline_slider_span, input_box, input_text, list_body,
    list_item, number_box, progress_bar, scroll_thumb, scroll_track, segments_cells, slider_parts,
    slider_span, text_paragraphs, Rect,
};
use super::text_input::visible;
use super::{
    Button, Check, Choice, Drag, DropVisual, Field, Fmt, Form, Input, List, Number, Progress, Role,
    Slider,
};
use crate::canvas::Canvas;
use crate::icons::{self, Icon};
use crate::text::Text;

/// Draw a tiny downward chevron (`∨`) centered inside `r`.
pub fn draw_chevron(c: &mut Canvas, cx: i32, cy: i32, size: i32, color: u32) {
    let h = (size / 2).max(2);
    c.line((cx - h, cy - h / 2), (cx, cy + h - h / 2), 1, color);
    c.line((cx, cy + h - h / 2), (cx + h, cy - h / 2), 1, color);
}

/// Draw a filled convex/simple triangle on [`Canvas`] (for crisp arrowheads in dropdowns).
fn fill_tri(c: &mut Canvas, a: (i32, i32), b: (i32, i32), d: (i32, i32), color: u32) {
    let min_x = a.0.min(b.0).min(d.0);
    let max_x = a.0.max(b.0).max(d.0);
    let min_y = a.1.min(b.1).min(d.1);
    let max_y = a.1.max(b.1).max(d.1);
    let edge = |p0: (i32, i32), p1: (i32, i32), px: f32, py: f32| {
        (px - p0.0 as f32) * (p1.1 - p0.1) as f32 - (py - p0.1 as f32) * (p1.0 - p0.0) as f32
    };
    let area = edge(a, b, d.0 as f32, d.1 as f32);
    if area.abs() < 1e-4 {
        return;
    }
    let w = (max_x - min_x + 1).max(0) as usize;
    let h = (max_y - min_y + 1).max(0) as usize;
    if w == 0 || h == 0 {
        return;
    }
    let mut mask = vec![0u8; w * h];
    for yy in 0..h {
        for xx in 0..w {
            let mut hits = 0u32;
            for &(ox, oy) in &[(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                let px = (min_x + xx as i32) as f32 + ox;
                let py = (min_y + yy as i32) as f32 + oy;
                if edge(a, b, px, py) * area >= 0.0
                    && edge(b, d, px, py) * area >= 0.0
                    && edge(d, a, px, py) * area >= 0.0
                {
                    hits += 1;
                }
            }
            mask[yy * w + xx] = (hits * 255 / 4) as u8;
        }
    }
    c.blit_mask(min_x, min_y, w, h, &mask, color);
}

/// Shared graphical vector renderer for [`DropVisual`] previews — used identically by
/// both closed toolbar combo boxes and open floating dropdown popups.
pub fn draw_drop_visual(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    area: Rect,
    visual: &DropVisual,
    color: u32,
) {
    let cy = area.y + area.h / 2;
    let x0 = area.x + 5;
    let x1 = (area.right() - 4).max(x0 + 6);
    match visual {
        DropVisual::LineStyle(style) => {
            let thick = 2usize;
            let y = cy - (thick as i32) / 2;
            match style {
                pikna_raster::LineStyle::Solid => {
                    c.fill_rect(x0, y, u(x1 - x0), thick, color);
                }
                pikna_raster::LineStyle::Dashed => {
                    let mut x = x0;
                    while x < x1 {
                        let seg = 8.min(x1 - x);
                        c.fill_rect(x, y, u(seg), thick, color);
                        x += 12;
                    }
                }
                pikna_raster::LineStyle::Dotted => {
                    let mut x = x0;
                    while x < x1 {
                        let seg = 2.min(x1 - x);
                        c.fill_rect(x, y, u(seg), thick, color);
                        x += 5;
                    }
                }
                pikna_raster::LineStyle::DashDot => {
                    let mut x = x0;
                    let mut long = true;
                    while x < x1 {
                        let seg = if long { 9 } else { 2 }.min(x1 - x);
                        c.fill_rect(x, y, u(seg), thick, color);
                        x += seg + 4;
                        long = !long;
                    }
                }
                pikna_raster::LineStyle::DashDotDot => {
                    let mut x = x0;
                    let mut phase = 0u8;
                    while x < x1 {
                        let seg = if phase == 0 { 9 } else { 2 }.min(x1 - x);
                        c.fill_rect(x, y, u(seg), thick, color);
                        x += seg + 3;
                        phase = (phase + 1) % 3;
                    }
                }
            }
        }
        DropVisual::StartCap(cap) | DropVisual::EndCap(cap) => {
            let is_start = matches!(visual, DropVisual::StartCap(_));
            let mid_span = (x1 - x0).clamp(12, 24);
            let lx = area.x + (area.w - mid_span) / 2;
            let rx = lx + mid_span;
            let (tip_x, dir) = if is_start { (lx, 1) } else { (rx, -1) };
            let tail_x = if is_start { rx } else { lx };
            let head = 7;
            let wing = 4;
            match cap {
                pikna_raster::CapStyle::None => {
                    c.fill_rect(lx, cy - 1, u(rx - lx), 2, color);
                }
                pikna_raster::CapStyle::TBar => {
                    c.fill_rect(lx, cy - 1, u(rx - lx), 2, color);
                    c.fill_rect(tip_x - 1, cy - 4, 2, 9, color);
                }
                pikna_raster::CapStyle::Dot => {
                    c.fill_rect(lx.min(rx), cy - 1, u(rx - lx), 2, color);
                    disc(c, tip_x + dir * 2, cy, 6.5, color);
                }
                pikna_raster::CapStyle::Diamond => {
                    c.fill_rect(lx, cy - 1, u(rx - lx), 2, color);
                    let cx = tip_x + dir * 3;
                    fill_tri(c, (cx - 4, cy), (cx, cy - 4), (cx, cy + 4), color);
                    fill_tri(c, (cx + 4, cy), (cx, cy - 4), (cx, cy + 4), color);
                }
                pikna_raster::CapStyle::TaperedArrow => {
                    // Miniature Snipaste tapered wedge arrow!
                    let nx = tip_x + dir * (head - 1);
                    let wx = tip_x + dir * head;
                    fill_tri(c, (tail_x, cy), (nx, cy - 2), (nx, cy + 2), color);
                    fill_tri(c, (tip_x, cy), (wx, cy - wing - 1), (nx, cy), color);
                    fill_tri(c, (tip_x, cy), (nx, cy), (wx, cy + wing + 1), color);
                }
                pikna_raster::CapStyle::OpenArrow => {
                    c.fill_rect(
                        lx.min(rx - 1) + if is_start { 2 } else { 0 },
                        cy - 1,
                        u((rx - lx - 2).max(2)),
                        2,
                        color,
                    );
                    c.line((tip_x, cy), (tip_x + dir * (head - 1), cy - wing), 2, color);
                    c.line((tip_x, cy), (tip_x + dir * (head - 1), cy + wing), 2, color);
                }
                pikna_raster::CapStyle::StealthArrow => {
                    let sx0 = if is_start { tip_x + head - 2 } else { lx };
                    let sx1 = if is_start { rx } else { tip_x - head + 2 };
                    if sx1 > sx0 {
                        c.fill_rect(sx0, cy - 1, u(sx1 - sx0), 2, color);
                    }
                    let wx = tip_x + dir * (head + 1);
                    let nx = tip_x + dir * (head - 2);
                    fill_tri(c, (tip_x, cy), (wx, cy - wing), (nx, cy), color);
                    fill_tri(c, (tip_x, cy), (nx, cy), (wx, cy + wing), color);
                }
                pikna_raster::CapStyle::HollowArrow => {
                    let bx = tip_x + dir * head;
                    let sx0 = if is_start { bx } else { lx };
                    let sx1 = if is_start { rx } else { bx };
                    if sx1 > sx0 {
                        c.fill_rect(sx0, cy - 1, u(sx1 - sx0), 2, color);
                    }
                    c.line((tip_x, cy), (bx, cy - wing), 1, color);
                    c.line((tip_x, cy), (bx, cy + wing), 1, color);
                    c.line((bx, cy - wing), (bx, cy + wing), 1, color);
                }
                pikna_raster::CapStyle::HollowDot => {
                    let cx = tip_x + dir * 3;
                    let sx0 = if is_start { cx + 3 } else { lx };
                    let sx1 = if is_start { rx } else { cx - 3 };
                    if sx1 > sx0 {
                        c.fill_rect(sx0, cy - 1, u(sx1 - sx0), 2, color);
                    }
                    crate::canvas::ring(c, cx, cy, 3.3, color);
                }
                pikna_raster::CapStyle::HollowDiamond => {
                    let cx = tip_x + dir * 4;
                    let sx0 = if is_start { cx + 4 } else { lx };
                    let sx1 = if is_start { rx } else { cx - 4 };
                    if sx1 > sx0 {
                        c.fill_rect(sx0, cy - 1, u(sx1 - sx0), 2, color);
                    }
                    c.line((cx - 4, cy), (cx, cy - 4), 1, color);
                    c.line((cx, cy - 4), (cx + 4, cy), 1, color);
                    c.line((cx + 4, cy), (cx, cy + 4), 1, color);
                    c.line((cx, cy + 4), (cx - 4, cy), 1, color);
                }
            }
        }
        DropVisual::MagConnector(kind) => {
            let span = (x1 - x0).clamp(16, 28);
            let lx = area.x + (area.w - span) / 2;
            let rx = lx + span;
            match *kind {
                0 => {
                    // Direct solid line from source center (`──`)
                    c.fill_rect(lx + 3, cy - 1, u((span - 6).max(6)), 2, color);
                }
                1 => {
                    // Dot + connector line (`●──`)
                    disc(c, lx + 3, cy, 5.5, color);
                    c.fill_rect(lx + 6, cy - 1, u((rx - (lx + 6)).max(4)), 2, color);
                }
                2 => {
                    // Source box + single connector line (`□──`)
                    let b = Rect::new(lx, cy - 4, 8, 8);
                    outline(c, b, 0, 1, color);
                    c.fill_rect(b.right(), cy - 1, u((rx - b.right()).max(4)), 2, color);
                }
                _ => {
                    // Source box + dual diverging callout lines (`□═[`)
                    let b = Rect::new(lx, cy - 3, 6, 6);
                    outline(c, b, 0, 1, color);
                    let lx1 = rx - 2;
                    c.line((b.right(), b.y), (lx1, cy - 5), 1, color);
                    c.line((b.right(), b.bottom() - 1), (lx1, cy + 5), 1, color);
                    c.fill_rect(lx1, cy - 5, 2, 11, color);
                }
            }
        }
        DropVisual::Text(s) => {
            let lh = text.line_height(em);
            let shown = text.ellipsize(s, em, (area.w - 6).max(6));
            text.draw(c, area.x + 5, area.y + (area.h - lh) / 2, &shown, em, color);
        }
    }
}

/// Draw a subtle 4×4 transparency checkerboard behind translucent color swatches.
pub fn draw_checker_rect(c: &mut Canvas, r: Rect, cell: i32) {
    let cell = cell.max(2);
    let mut y = r.y;
    let mut ry = 0i32;
    while y < r.bottom() {
        let ch = cell.min(r.bottom() - y);
        let mut x = r.x;
        let mut rx = 0i32;
        while x < r.right() {
            let cw = cell.min(r.right() - x);
            let col = if (rx + ry) % 2 == 0 {
                0xFFFF_FFFF // theme: semantic
            } else {
                0xFFCC_CCCC // theme: semantic
            };
            c.fill_rect(x, y, u(cw), u(ch), col);
            x += cell;
            rx += 1;
        }
        y += cell;
        ry += 1;
    }
}

/// Draw an ARGB straight-alpha color over `r` (showing checkerboard when translucent).
pub fn draw_alpha_swatch(c: &mut Canvas, r: Rect, argb: u32) {
    let a = (argb >> 24) & 0xFF;
    if a < 0xFF {
        draw_checker_rect(c, r, 4);
        let inv = 255 - a;
        let sr = (argb >> 16) & 0xFF;
        let sg = (argb >> 8) & 0xFF;
        let sb = argb & 0xFF;
        let cell = 4i32;
        let mut y = r.y;
        let mut ry = 0i32;
        while y < r.bottom() {
            let ch = cell.min(r.bottom() - y);
            let mut x = r.x;
            let mut rx = 0i32;
            while x < r.right() {
                let cw = cell.min(r.right() - x);
                let bg = if (rx + ry) % 2 == 0 { 255u32 } else { 204u32 };
                let rr = (sr * a + bg * inv + 127) / 255;
                let gg = (sg * a + bg * inv + 127) / 255;
                let bb = (sb * a + bg * inv + 127) / 255;
                c.fill_rect(
                    x,
                    y,
                    u(cw),
                    u(ch),
                    0xFF00_0000 | (rr << 16) | (gg << 8) | bb,
                );
                x += cell;
                rx += 1;
            }
            y += cell;
            ry += 1;
        }
    } else {
        c.fill_rect(r.x, r.y, u(r.w), u(r.h), argb | 0xFF00_0000);
    }
}

/// Harmonic surface and ink colors for frameless compact toolbar strips.
#[derive(Clone, Copy)]
pub struct StripColors {
    pub bar_bg: u32,
    pub accent: u32,
    pub hover_bg: u32,
    pub icon: u32,
    pub icon_on: u32,
    pub sep: u32,
    pub combo_bg: u32,
    pub combo_edge: u32,
    pub combo_chev_hover: u32,
    pub swatch_edge: u32,
    pub cur_edge: u32,
}

impl StripColors {
    pub fn from_theme(theme: &crate::theme::Theme) -> Self {
        let k = theme.compact;
        Self {
            bar_bg: k.bar_bg,
            accent: k.accent,
            hover_bg: k.hover_bg,
            icon: k.icon,
            icon_on: k.icon_on,
            sep: k.sep,
            combo_bg: k.combo_bg,
            combo_edge: k.combo_edge,
            combo_chev_hover: k.combo_chev_hover,
            swatch_edge: k.swatch_edge,
            cur_edge: k.cur_edge,
        }
    }
}

/// Draw Snipaste's tiny 7×4 downward triangle `▾` at the bottom-right corner of split-popover tiles.
fn draw_corner_triangle(c: &mut Canvas, tile: Rect, color: u32) {
    let bx = tile.right() - 7;
    let by = tile.bottom() - 5;
    for row in 0..3i32 {
        let w = (5 - row * 2).max(1) as usize;
        c.fill_rect(bx + row, by + row, w, 1, color);
    }
}

fn has_split_popover(id: &str) -> bool {
    matches!(id, "shape_rect" | "mag_rect")
}

/// Draw the vivid rainbow triangle in the bottom-right corner of color
/// swatches to afford opening the full 2D color picker.
pub fn draw_rainbow_corner(c: &mut Canvas, r: Rect) {
    let tri = (r.w * 2 / 5).clamp(6, 8);
    // Inset by 1 px so the swatch's 1 px border never clips the rainbow corner.
    let bx = r.right() - 2;
    let by = r.bottom() - 2;
    for dy in 0..tri {
        for dx in 0..tri {
            if dx + dy >= tri - 1 {
                let t = f64::from(dx) / f64::from((tri - 1).max(1));
                let sat = if dx + dy == tri - 1 { 0.35 } else { 0.95 };
                let col = hsv_unit(t * 0.85, sat, 1.0);
                c.fill_rect(bx - tri + 1 + dx, by - tri + 1 + dy, 1, 1, col);
            }
        }
    }
}

/// 坐标与尺寸转成画布要的无符号数（负数当 0）。
fn u(v: i32) -> usize {
    v.max(0) as usize
}

/// Hue color helper with explicit saturation and value in `0..=1`.
fn hsv_unit(t: f64, s: f64, v: f64) -> u32 {
    let h = t.clamp(0.0, 1.0) * 6.0;
    let sector = (h.floor() as u32).min(5);
    let f = h - f64::from(sector);
    let (p, q, r) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let [red, green, blue] = match sector {
        0 => [v, r, p],
        1 => [q, v, p],
        2 => [p, v, r],
        3 => [p, q, v],
        4 => [r, p, v],
        _ => [v, p, q],
    }
    .map(|c| (c * 255.0).round() as u32);
    0xFF00_0000 | red << 16 | green << 8 | blue
}

/// 色相带上 `t`（0..=1）处的颜色：红、黄、绿、青、蓝、品红再回到红。饱和度与明度收一点，
/// 和深色的面板搭得上。
fn hue_color(t: f64) -> u32 {
    hsv_unit(t, 0.65, 0.95)
}

/// Use larger 20px icon rendering for Row 2 graphical area/mode toggles in flush 32px strips.
fn strip_icon_side(icon: Icon, row_h: i32, base_side: usize, flush: bool) -> usize {
    if flush
        && matches!(
            icon,
            Icon::HatchedRect | Icon::HatchedEllipse | Icon::MosaicMode | Icon::Blur
        )
    {
        (((row_h as f32 * 0.625).round() as usize) / 2 * 2).clamp(18, 36)
    } else {
        base_side
    }
}

fn fill(c: &mut Canvas, r: Rect, radius: i32, color: u32) {
    c.fill_round_rect(r.x, r.y, u(r.w), u(r.h), u(radius), color);
}

/// 实心圆盘：直径 `d`（可为非整像素），边缘半个像素做抗锯齿。
fn disc(c: &mut Canvas, cx: i32, cy: i32, d: f32, color: u32) {
    let r = d / 2.0;
    let x0 = (cx as f32 - r - 1.0).floor() as i32;
    let y0 = (cy as f32 - r - 1.0).floor() as i32;
    let side = ((r + 1.0) * 2.0).ceil() as usize;
    if side == 0 {
        return;
    }
    let mut mask = vec![0u8; side * side];
    for yy in 0..side {
        for xx in 0..side {
            let px = x0 + xx as i32;
            let py = y0 + yy as i32;
            let dist = ((px as f32 - cx as f32).powi(2) + (py as f32 - cy as f32).powi(2)).sqrt();
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
            mask[yy * side + xx] = (cov * 255.0).round() as u8;
        }
    }
    c.blit_mask(x0, y0, side, side, &mask, color);
}

fn outline(c: &mut Canvas, r: Rect, radius: i32, thickness: i32, color: u32) {
    c.stroke_round_rect(r.x, r.y, u(r.w), u(r.h), u(radius), u(thickness), color);
}

impl Form {
    pub fn draw(&self, c: &mut Canvas, text: &mut Text, em: u32) {
        if !text.available() {
            return;
        }
        let theme = c.theme;
        // 紧凑排布的字号是排布时算好的那个，不是调用方给的
        let em = if self.compact { self.m.em as u32 } else { em };
        self.caret_at.set(None);
        let p = self.panel;
        if self.dock.is_some() {
            self.draw_dock_back(c);
        } else {
            let radius = (em as f32 * 0.5).round() as i32;
            fill(c, p, radius, theme.form.panel_bg);
            // 标题栏：一条比正文略亮的底，底下一道细线，把标题和下面的内容分开
            let band = Rect::new(p.x + 1, p.y + 1, p.w - 2, self.m.title_h - 1);
            fill(c, band, radius - 1, theme.form.title_bg);
            c.fill_rect(
                band.x,
                band.y + band.h / 2,
                u(band.w),
                u(band.h - band.h / 2),
                theme.form.title_bg,
            );
            c.fill_rect(band.x, band.bottom() - 1, u(band.w), 1, theme.rule);
            outline(c, p, radius, 1, theme.panel_edge);
            let lh = text.line_height(em);
            let title = text.ellipsize(&self.title, em, self.m.content_w());
            text.draw(
                c,
                p.x + self.m.pad,
                p.y + (self.m.title_h - lh) / 2,
                &title,
                em,
                theme.accent,
            );
        }
        for (i, (field, row)) in self.fields.iter().zip(&self.rows).enumerate() {
            // 隐藏的字段高是 0：不画（有的控件在零高的格子里也会画出东西来）
            if self.hidden.contains(&i) {
                continue;
            }
            // 焦点所在的行：淡淡的底色和左侧一道强调色（贴着这一行所在那一栏的左缘）；
            // 铺满窗口的布局里列表占的是一整栏，焦点落在哪一项上列表自己画着，不再另加底色与强调条
            let whole_column = self.dock.is_some() && matches!(field, Field::List(_));
            if self.focus.is_some_and(|f| f.field == i)
                && !matches!(field, Field::Buttons(_) | Field::Segments(_))
                && !whole_column
            {
                fill(c, *row, self.m.radius(), theme.form.row_focus);
                let bar = Rect::new(row.x - self.m.pad + 3, row.y + 4, 2, (row.h - 8).max(2));
                fill(c, bar, 1, theme.accent);
            }
            match field {
                Field::Text(s) => self.draw_text(c, text, em, s, false, *row),
                Field::Lead(s) => self.draw_text(c, text, em, s, true, *row),
                Field::Gap => {}
                Field::Rule => {
                    if self.strip && self.dock.is_some() {
                        c.fill_rect(p.x, row.y, u(p.w), 1, theme.primary_bg);
                        if row.h >= 2 {
                            c.fill_rect(p.x, row.y + 1, u(p.w), 1, theme.chrome_rule);
                        }
                    } else {
                        c.fill_rect(row.x, row.y + row.h / 2, u(row.w), 1, theme.rule);
                    }
                }
                Field::Slider(s) => self.draw_slider(c, text, em, i, s, *row),
                Field::Number(n) => self.draw_number(c, text, em, i, n, *row),
                Field::Input(t) => self.draw_input(c, text, em, i, t, *row),
                Field::Choice(ch) => self.draw_choice(c, text, em, i, ch, *row),
                Field::Segments(s) => self.draw_segments(c, text, em, i, s, *row),
                Field::List(list) => self.draw_list(c, text, em, i, list, *row),
                Field::Check(ch) => self.draw_check(c, text, em, i, ch, *row),
                Field::Buttons(bs) => self.draw_buttons(c, text, em, i, bs, *row),
                Field::Progress(pr) => self.draw_progress(c, text, em, pr, *row),
            }
            // 停用的字段：蒙上一层面板底色，看上去就是灰的
            if self.off.contains(&i) {
                c.fill_rect(row.x, row.y, u(row.w), u(row.h), theme.form.dimmed);
            }
        }
    }

    /// 停靠布局的底：整个窗口一层不透明的底色，侧栏比正文略深、与正文之间一道细线，
    /// 顶栏之下也有一道细线。
    fn draw_dock_back(&self, c: &mut Canvas) {
        let theme = c.theme;
        let p = self.panel;
        let bg = if self.strip {
            StripColors::from_theme(theme).bar_bg
        } else {
            theme.form.dock_bg
        };
        c.fill_rect(p.x, p.y, u(p.w), u(p.h), bg);
        if let Some(side) = self.side_back {
            c.fill_rect(side.x, side.y, u(side.w), u(side.h), theme.form.side_bg);
            c.fill_rect(side.right() - 1, side.y, 1, u(side.h), theme.rule);
        }
        if let Some(y) = self.top_rule {
            c.fill_rect(p.x, y, u(p.w), 1, theme.rule);
        }
    }

    fn is_focused(&self, i: usize) -> bool {
        self.focus.is_some_and(|f| f.field == i)
    }

    fn is_hovered(&self, i: usize) -> bool {
        self.hover.is_some_and(|f| f.field == i)
    }

    /// 说明文字都用暗一点的颜色；`lead` 的第一段例外，用正文色。太长就折行（与排布时算行高
    /// 用的是同一个 [`text_paragraphs`]，行数对得上）。
    fn draw_text(&self, c: &mut Canvas, text: &mut Text, em: u32, s: &str, lead: bool, row: Rect) {
        let theme = c.theme;
        let mut k = 0;
        for (p, para) in text_paragraphs(s, row.w, em as i32).iter().enumerate() {
            let color = if lead && p == 0 {
                theme.text
            } else {
                theme.muted
            };
            for line in para {
                let line = text.ellipsize(line, em, row.w);
                let y = row.y + self.m.line * k + (self.m.line - text.line_height(em)) / 2;
                text.draw(c, row.x, y, &line, em, color);
                k += 1;
            }
        }
    }

    fn draw_slider(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        s: &Slider,
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let (label, track, value) = slider_parts(row, m);
        let focused = self.is_focused(i);
        let active = self.is_hovered(i) || matches!(self.drag, Some(Drag::Slider(j)) if j == i);
        let ty = row.y + (row.h - text.line_height(em)) / 2;
        let name = text.ellipsize(s.label, em, m.label_room());
        text.draw(c, label.x, ty, &name, em, theme.text);
        let shown = s.fmt.format(s.value);
        let vw = text.width(&shown, em);
        text.draw(
            c,
            value.right() - vw,
            ty,
            &shown,
            em,
            if focused { theme.text } else { theme.muted },
        );

        let (lo, hi) = slider_span(track, m);
        let cy = row.y + row.h / 2;
        let th = (m.em / 4).max(3);
        let top = cy - th / 2;
        let tx = lo + ((hi - lo) as f64 * s.fraction()).round() as i32;
        if s.fmt == Fmt::Hue {
            // 色相带：整条轨道是彩虹色，“已填”的那一段与默认值的刻度都不要，滑块的位置就是答案
            let wide = (hi - lo).max(1);
            for x in lo..hi {
                let t = f64::from(x - lo) / f64::from(wide);
                c.fill_rect(x, top, 1, u(th), hue_color(t));
            }
            // 两头削成圆角：盖一块与端点同色的圆头
            c.fill_round_rect(lo, top, u(th), u(th), u(th / 2), hue_color(0.0));
            c.fill_round_rect(hi - th, top, u(th), u(th), u(th / 2), hue_color(1.0));
        } else {
            c.fill_round_rect(lo, top, u(hi - lo), u(th), u(th / 2), theme.form.track);
            c.fill_round_rect(lo, top, u(tx - lo), u(th), u(th / 2), theme.accent);
            // 默认值处的小刻度，方便知道“回到原样”在哪
            if s.max > s.min {
                let dx = lo
                    + ((hi - lo) as f64 * ((s.default - s.min) / (s.max - s.min))).round() as i32;
                c.fill_rect(dx, cy - th, 1, u(2 * th), theme.muted);
            }
        }
        let r = m.em / 2 - i32::from(!active);
        let thumb = Rect::new(tx - r, cy - r, 2 * r, 2 * r);
        fill(c, thumb, r, theme.form.thumb);
        if focused {
            let ring = Rect::new(tx - r - 2, cy - r - 2, 2 * r + 4, 2 * r + 4);
            outline(c, ring, r + 2, 2, theme.accent);
        }
    }

    fn draw_number(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        n: &Number,
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let lh = text.line_height(em);
        let name = text.ellipsize(n.label, em, m.label_room());
        text.draw(c, row.x, row.y + (row.h - lh) / 2, &name, em, theme.text);
        let b = number_box(row, m);
        fill(c, b, m.radius(), theme.form.field_bg);
        let focused = self.is_focused(i);
        let edge = if focused {
            theme.accent
        } else {
            theme.form.field_edge
        };
        outline(c, b, m.radius(), if focused { 2 } else { 1 }, edge);
        let pad = m.em * 6 / 10;
        let shown = n.shown();
        let ty = b.y + (b.h - lh) / 2;
        let w = text.draw(c, b.x + pad, ty, &shown, em, theme.text);
        if n.editing() {
            // 光标
            c.fill_rect(b.x + pad + w + 1, ty + 1, 1, u(lh - 2), theme.accent);
        }
        if !n.suffix.is_empty() && !n.shows_zero() {
            let sw = text.width(n.suffix, em);
            text.draw(c, b.right() - pad - sw, ty, n.suffix, em, theme.muted);
        }
    }

    /// 文字框：标签、框、文字（放不下就跟着光标滚动）、选区、光标，以及输入法里没定稿的一段
    /// （带下划线，和正文区别开）。
    fn draw_input(&self, c: &mut Canvas, text: &mut Text, em: u32, i: usize, t: &Input, row: Rect) {
        let theme = c.theme;
        let m = &self.m;
        let lh = text.line_height(em);
        let name = text.ellipsize(t.label, em, m.label_room());
        text.draw(c, row.x, row.y + (row.h - lh) / 2, &name, em, theme.text);
        let b = input_box(row, m);
        fill(c, b, m.radius(), theme.form.field_bg);
        let focused = self.is_focused(i);
        let edge = if focused {
            theme.accent
        } else {
            theme.form.field_edge
        };
        outline(c, b, m.radius(), if focused { 2 } else { 1 }, edge);
        let inner = input_text(row, m);
        let (left, room) = (inner.x, inner.w);
        let ty = b.y + (b.h - lh) / 2;

        // 正文，光标处插进输入法里没定稿的那一段；`bounds[k]` 是前 k 个字符的宽度
        let preedit: Vec<char> = t.preedit().chars().collect();
        let mut chars: Vec<char> = t.text().chars().collect();
        let caret = t.caret().min(chars.len());
        let tail = chars.split_off(caret);
        chars.extend(&preedit);
        chars.extend(tail);
        let composing = (!preedit.is_empty()).then_some((caret, caret + preedit.len()));
        let mut bounds = Vec::with_capacity(chars.len() + 1);
        let mut acc = 0;
        bounds.push(acc);
        for ch in &chars {
            acc += text.width(ch.encode_utf8(&mut [0; 4]), em);
            bounds.push(acc);
        }

        if chars.is_empty() {
            let hint = text.ellipsize(t.hint, em, room);
            text.draw(c, left, ty, &hint, em, theme.muted);
        }
        // 光标在输入法那一段的末尾；放不下的文字只在光标要跑出框时才滚，光标在框里就不动
        let cursor = caret + preedit.len();
        let win = visible(&bounds, cursor, room, t.first_shown());
        t.scrolled_to(win.first);
        let x_of = |k: usize| left + bounds[k] - bounds[win.first];

        if let Some((lo, hi)) = t.selection().filter(|_| composing.is_none()) {
            let (lo, hi) = (lo.max(win.first), hi.min(win.last));
            if lo < hi {
                let r = Rect::new(x_of(lo), ty, x_of(hi) - x_of(lo), lh);
                c.fill_rect(r.x, r.y, u(r.w), u(r.h), theme.selection);
            }
        }
        // 一段一段画：输入法那一段换个颜色，另外加下划线
        let mut piece = |from: usize, to: usize, color: u32, c: &mut Canvas| {
            let (from, to) = (from.max(win.first), to.min(win.last));
            if from < to {
                let s: String = chars[from..to].iter().collect();
                text.draw(c, x_of(from), ty, &s, em, color);
            }
        };
        match composing {
            Some((lo, hi)) => {
                piece(0, lo, theme.text, c);
                piece(lo, hi, theme.accent, c);
                piece(hi, chars.len(), theme.text, c);
                let (a, z) = (lo.max(win.first), hi.min(win.last));
                if a < z {
                    c.fill_rect(x_of(a), ty + lh - 1, u(x_of(z) - x_of(a)), 1, theme.accent);
                }
            }
            None => piece(0, chars.len(), theme.text, c),
        }

        let caret_x = left + win.caret_x;
        if focused {
            c.fill_rect(caret_x, ty + 1, 1, u(lh - 2), theme.accent);
            self.caret_at.set(Some(Rect::new(caret_x, ty, 1, lh)));
        }
        if composing.is_none() {
            t.remember(bounds, win.first, left);
        }
    }

    fn draw_choice(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        ch: &Choice,
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let lh = text.line_height(em);
        if !ch.label.is_empty() {
            let name = text.ellipsize(ch.label, em, m.label_room());
            text.draw(c, row.x, row.y + (row.h - lh) / 2, &name, em, theme.text);
        }
        let cells = choice_cells_of(row, ch, m);
        for (k, (cell, name)) in cells.iter().zip(&ch.options).enumerate() {
            let on = k == ch.selected;
            let hovered = self.hover.is_some_and(|h| h.field == i && h.sub == k);
            let bg = if on {
                theme.selection
            } else if hovered {
                theme.form.button_hover
            } else {
                theme.form.button_bg
            };
            // 相邻两格之间留一像素的缝
            let cell = Rect::new(cell.x, cell.y, (cell.w - 1).max(1), cell.h);
            fill(c, cell, m.radius(), bg);
            if on && self.is_focused(i) {
                outline(c, cell, m.radius(), 2, theme.accent);
            }
            let name = text.ellipsize(name, em, cell.w - m.em / 2);
            let w = text.width(&name, em);
            let color = if on { theme.text } else { theme.muted };
            text.draw(
                c,
                cell.x + (cell.w - w) / 2,
                cell.y + (cell.h - lh) / 2,
                &name,
                em,
                color,
            );
        }
    }

    /// Snipaste-faithful flush toolbar strip rendering:
    /// full-height saturated accent active tiles (`theme.primary_bg` + white icons/dots),
    /// crisp high-contrast inactive icons (`theme.text`), proportional/numeric size tiles,
    /// graphical vector dropdown combo boxes, interactive inline sliders, and rainbow-corner palette.
    fn draw_segments(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        s: &crate::form::Segments,
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let cells = segments_cells(row, &s.segs, m);
        let lh = text.line_height(em);
        let flush = self.strip && self.dock.is_some();
        let sc = StripColors::from_theme(theme);
        let r_pill = if flush { 0 } else { m.radius().max(4) };
        for cell in &cells {
            let Some(ci) = cell.cell else {
                // Crisp centered vertical divider (14px inside 32px row matching Snipaste).
                let x = cell.rect.x + cell.rect.w / 2;
                let sep_h = (cell.rect.h * 44 / 100).max(12);
                let pad_y = (cell.rect.h - sep_h) / 2;
                let sep_col = if flush { sc.sep } else { theme.rule };
                c.fill_rect(x, cell.rect.y + pad_y, 1, u(sep_h), sep_col);
                continue;
            };
            let seg = &s.segs[cell.seg];
            let r = cell.rect;
            let hovered = self
                .hover
                .is_some_and(|h| h.field == i && h.sub == cell.flat);
            let enabled = s.cell_enabled(cell.flat);
            let tile = if flush {
                r
            } else {
                Rect::new(r.x + 1, r.y + 2, (r.w - 2).max(1), (r.h - 4).max(1))
            };
            let icon_side = if flush {
                (((r.h as f32 * 0.50).round() as usize) / 2 * 2).clamp(16, 32)
            } else {
                ((tile.h - 8).max(12) as usize).min((tile.w - 6).max(12) as usize)
            };

            match seg {
                crate::form::Seg::Icons {
                    icons, selected, ..
                } => {
                    let on = *selected == Some(ci);
                    if on {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.accent);
                        } else {
                            fill(c, tile, r_pill, theme.primary_bg);
                        }
                    } else if hovered && enabled {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.hover_bg);
                        } else {
                            fill(c, tile, r_pill, theme.form.button_hover);
                        }
                    }
                    if let Some(icon) = icons.get(ci) {
                        let mask = icons::render(*icon, icon_side);
                        let color = if !enabled {
                            theme.disabled
                        } else if on {
                            if flush {
                                sc.icon_on
                            } else {
                                theme.primary_text
                            }
                        } else if flush {
                            sc.icon
                        } else {
                            theme.text
                        };
                        c.blit_mask(
                            r.x + (r.w - icon_side as i32) / 2,
                            r.y + (r.h - icon_side as i32) / 2,
                            icon_side,
                            icon_side,
                            &mask,
                            color,
                        );
                    }
                }
                crate::form::Seg::Actions { icons, .. } => {
                    if hovered && enabled {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.hover_bg);
                        } else {
                            fill(c, tile, r_pill, theme.form.button_hover);
                        }
                    }
                    if let Some(icon) = icons.get(ci) {
                        let side = strip_icon_side(*icon, r.h, icon_side, flush);
                        let mask = icons::render(*icon, side);
                        let color = if !enabled {
                            theme.disabled
                        } else if flush {
                            sc.icon
                        } else {
                            theme.text
                        };
                        c.blit_mask(
                            r.x + (r.w - side as i32) / 2,
                            r.y + (r.h - side as i32) / 2,
                            side,
                            side,
                            &mask,
                            color,
                        );
                    }
                }
                crate::form::Seg::Toggles {
                    icons, ids, active, ..
                } => {
                    let on = active.get(ci).copied().unwrap_or(false);
                    if on && enabled {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.accent);
                        } else {
                            fill(c, tile, r_pill, theme.primary_bg);
                        }
                    } else if hovered && enabled {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.hover_bg);
                        } else {
                            fill(c, tile, r_pill, theme.form.button_hover);
                        }
                    }
                    let color = if !enabled {
                        theme.disabled
                    } else if on {
                        if flush {
                            sc.icon_on
                        } else {
                            theme.primary_text
                        }
                    } else if flush {
                        sc.icon
                    } else {
                        theme.text
                    };
                    if let Some(icon) = icons.get(ci) {
                        let side = strip_icon_side(*icon, r.h, icon_side, flush);
                        let mask = icons::render(*icon, side);
                        c.blit_mask(
                            r.x + (r.w - side as i32) / 2,
                            r.y + (r.h - side as i32) / 2,
                            side,
                            side,
                            &mask,
                            color,
                        );
                    }
                    if flush && ids.get(ci).is_some_and(|id| has_split_popover(id)) {
                        draw_corner_triangle(c, tile, color);
                    }
                }
                crate::form::Seg::Pills { labels, active, .. } => {
                    let on = active.get(ci).copied().unwrap_or(false);
                    let pill = Rect::new(r.x + 1, r.y + 3, (r.w - 2).max(1), (r.h - 6).max(1));
                    let bg = if on {
                        theme.selection
                    } else if hovered {
                        theme.form.button_hover
                    } else {
                        theme.form.field_bg
                    };
                    fill(c, pill, r_pill, bg);
                    let edge = if on || hovered {
                        theme.accent
                    } else {
                        theme.form.field_edge
                    };
                    outline(c, pill, r_pill, 1, edge);
                    if let Some(label) = labels.get(ci) {
                        let shown = text.ellipsize(label, em, (pill.w - 4).max(4));
                        let tw = text.width(&shown, em);
                        text.draw(
                            c,
                            pill.x + (pill.w - tw) / 2,
                            pill.y + (pill.h - lh) / 2,
                            &shown,
                            em,
                            theme.text,
                        );
                    }
                }
                crate::form::Seg::Dropdown { visual, open, .. } => {
                    let band_h = if flush {
                        ((r.h * 3) / 4).max(22)
                    } else {
                        (r.h - 6).max(14)
                    };
                    let box_r = Rect::new(r.x, r.y + (r.h - band_h) / 2, r.w, band_h);
                    let chev_w = if flush { 16 } else { (m.em * 9 / 10).max(14) };
                    let bg = if flush {
                        sc.combo_bg
                    } else if *open {
                        theme.selection
                    } else if hovered {
                        theme.form.button_hover
                    } else {
                        theme.form.field_bg
                    };
                    if flush {
                        c.fill_rect(box_r.x, box_r.y, u(box_r.w), u(box_r.h), bg);
                        if *open || hovered {
                            c.fill_rect(
                                box_r.right() - chev_w,
                                box_r.y + 1,
                                u(chev_w - 1),
                                u(box_r.h - 2),
                                sc.combo_chev_hover,
                            );
                        }
                        let edge = if *open || hovered {
                            sc.accent
                        } else {
                            sc.combo_edge
                        };
                        outline(c, box_r, 0, 1, edge);
                    } else {
                        fill(c, box_r, 2, bg);
                        let edge = if *open || hovered {
                            theme.primary_bg
                        } else {
                            theme.form.field_edge
                        };
                        outline(c, box_r, 2, 1, edge);
                    }
                    let preview_r = Rect::new(
                        box_r.x + 1,
                        box_r.y + 1,
                        (box_r.w - chev_w - 2).max(8),
                        (box_r.h - 2).max(8),
                    );
                    let ink = if flush { sc.icon } else { theme.text };
                    draw_drop_visual(c, text, em, preview_r, visual, ink);
                    draw_chevron(
                        c,
                        box_r.right() - chev_w / 2,
                        box_r.y + box_r.h / 2,
                        (m.em / 2).clamp(6, 8),
                        if *open || hovered { ink } else { theme.muted },
                    );
                }
                crate::form::Seg::InlineSlider {
                    min,
                    max,
                    value,
                    shown,
                    square_thumb,
                    ..
                } => {
                    let (lo, hi) = inline_slider_span(r, m);
                    let cy = r.y + r.h / 2;
                    let th = 3i32;
                    let frac = if *max > *min {
                        ((*value - *min) / (*max - *min)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let tx = lo + ((hi - lo) as f64 * frac).round() as i32;
                    let accent = if flush { sc.accent } else { theme.primary_bg };
                    let track_bg = if flush {
                        theme.compact.track
                    } else {
                        theme.form.track
                    };
                    c.fill_rect(lo, cy - 1, u(hi - lo), u(th), track_bg);
                    if tx > lo {
                        c.fill_rect(lo, cy - 1, u(tx - lo), u(th), accent);
                    }
                    let active = hovered
                        || matches!(self.drag, Some(Drag::SegSlider { field, seg, .. }) if field == i && seg == cell.seg);
                    // Snipaste cue: rounded-square thumb in Mosaic mode; circular thumb in Blur / Magnifier mode.
                    let outer = if active { 13i32 } else { 11i32 };
                    let inner = outer - 4;
                    if *square_thumb {
                        c.fill_round_rect(
                            tx - outer / 2,
                            cy - outer / 2,
                            u(outer),
                            u(outer),
                            2,
                            accent,
                        );
                        c.fill_round_rect(
                            tx - inner / 2,
                            cy - inner / 2,
                            u(inner),
                            u(inner),
                            1,
                            0xFFFF_FFFF, // theme: semantic
                        );
                    } else {
                        disc(c, tx, cy, outer as f32, accent);
                        disc(c, tx, cy, inner as f32, 0xFFFF_FFFF); // theme: semantic
                    }
                    let val_em = if flush {
                        ((em as f32) * 0.84).round().max(10.0) as u32
                    } else {
                        em
                    };
                    let vlh = text.line_height(val_em);
                    let vw = text.width(shown, val_em);
                    let val_x0 = hi + 4;
                    let val_span = (r.right() - val_x0).max(vw);
                    text.draw(
                        c,
                        val_x0 + (val_span - vw) / 2,
                        r.y + (r.h - vlh) / 2,
                        shown,
                        val_em,
                        if flush { sc.icon } else { theme.text },
                    );
                }
                crate::form::Seg::SizeDots {
                    values, selected, ..
                } => {
                    let on = *selected == Some(ci);
                    if on {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.accent);
                        } else {
                            fill(c, tile, r_pill, theme.primary_bg);
                        }
                    } else if hovered {
                        if flush {
                            c.fill_rect(tile.x, tile.y, u(tile.w), u(tile.h), sc.hover_bg);
                        } else {
                            fill(c, tile, r_pill, theme.form.button_hover);
                        }
                    }
                    let val = values.get(ci).copied().unwrap_or(2);
                    let fg = if on {
                        if flush {
                            sc.icon_on
                        } else {
                            theme.primary_text
                        }
                    } else if flush {
                        sc.icon
                    } else {
                        theme.text
                    };
                    if val >= 20 {
                        // Snipaste style: compact numeric brush sizes (>=20px).
                        let label = val.to_string();
                        let num_em = ((em as f32) * 0.82).round().max(10.0) as u32;
                        let nlh = text.line_height(num_em);
                        let nw = text.width(&label, num_em);
                        text.draw(
                            c,
                            r.x + (r.w - nw) / 2,
                            r.y + (r.h - nlh) / 2,
                            &label,
                            num_em,
                            fg,
                        );
                    } else {
                        // Calibrated Snipaste diameter progression capped at 13px next to 20px label.
                        let maxd = (r.h as f32 * 0.52).min(r.w as f32 * 0.52).min(13.5);
                        let d = match val {
                            0..=2 => 2.6_f32,
                            3..=4 => 5.4,
                            5..=6 => 7.8,
                            7..=10 => 10.6,
                            11..=14 => 12.2,
                            _ => 13.0,
                        }
                        .min(maxd);
                        disc(c, r.x + r.w / 2, r.y + r.h / 2, d, fg);
                    }
                }
                crate::form::Seg::Palette {
                    current,
                    picker_open,
                    colors,
                    selected,
                    ..
                } => {
                    if ci == 0 {
                        // 24×24 Current Color box (checkerboard when translucent) + 6×6 rainbow corner.
                        draw_alpha_swatch(c, r, *current);
                        draw_rainbow_corner(c, r);
                        let edge = if *picker_open || hovered {
                            sc.accent
                        } else if flush {
                            sc.cur_edge
                        } else {
                            theme.form.field_edge
                        };
                        outline(c, r, 0, 1, edge);
                    } else if let Some(&col) = colors.get(ci - 1) {
                        // Clean 11×11 gapped swatch with subtle 1px border; blue highlight only on hover/drag.
                        let inner = Rect::new(r.x + 1, r.y + 1, (r.w - 2).max(1), (r.h - 2).max(1));
                        c.fill_rect(inner.x, inner.y, u(inner.w), u(inner.h), col | 0xFF00_0000);
                        let dragging_from = matches!(self.drag, Some(Drag::PaletteSwatch { field, from, .. }) if field == i && from == ci - 1);
                        let on = *selected == Some(ci - 1);
                        let edge = if hovered || dragging_from || (!flush && on) {
                            sc.accent
                        } else if flush {
                            sc.swatch_edge
                        } else {
                            theme.form.field_edge
                        };
                        outline(c, r, 0, 1, edge);
                    }
                }
                crate::form::Seg::Sep => {}
            }
        }
    }

    /// 列表：选中的一行亮着，名字在左、补充文字在右；项目多就在右边画滚动条。
    fn draw_list(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        list: &List,
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let lh = text.line_height(em);
        // 列表像一个凹下去的框：比面板暗一层，带细边，跟上下的内容分得开（左右与别的控件对齐，上下比行多出 3 像素）
        if !list.plain {
            let well = Rect::new(row.x, row.y - 3, row.w, row.h + 6);
            fill(c, well, m.radius(), theme.form.field_bg);
            outline(c, well, m.radius(), 1, theme.form.field_edge);
        }
        let body = list_body(row, list.scrollable(), m);
        let top = list.top();
        // 有缩进的项就当树画：顶层的字亮一点，子项往里缩
        let tree = list.items.iter().any(|entry| entry.depth > 0);
        for k in 0..list.shown() {
            let Some(entry) = list.items.get(top + k) else {
                break;
            };
            // 行只是画得往里缩了 2 像素，别紧贴着框的边；点哪一行仍按整行算
            let at = list_item(body, k, m);
            let item = Rect::new(at.x + 2, at.y, at.w - 4, at.h);
            // 一组的标题：强调色的字，底下一道线；不悬停、不高亮
            if entry.heading {
                let inner = Rect::new(item.x + m.em / 2, item.y, item.w - m.em, item.h);
                let name = text.ellipsize(&entry.name, em, inner.w);
                text.draw(
                    c,
                    inner.x,
                    item.y + (item.h - lh) / 2,
                    &name,
                    em,
                    theme.accent,
                );
                c.fill_rect(inner.x, item.bottom() - 1, u(inner.w), 1, theme.rule);
                continue;
            }
            let on = top + k == list.selected;
            let hovered = self.hover.is_some_and(|h| h.field == i && h.sub == top + k);
            // 相邻两行之间一道细线（选中的那行自己有底色，不画）；最后一行底下就是框的边
            let next = list.items.get(top + k + 1);
            let last = k + 1 == list.shown() || next.is_none() || next.is_some_and(|n| n.heading);
            if !on && !last && !list.plain && top + k + 1 != list.selected {
                c.fill_rect(
                    item.x + m.em / 2,
                    item.bottom() - 1,
                    u(item.w - m.em),
                    1,
                    theme.form.row_rule,
                );
            }
            if on {
                fill(c, item, m.radius(), theme.selection);
                if self.is_focused(i) {
                    outline(c, item, m.radius(), 2, theme.accent);
                }
            } else if hovered {
                fill(c, item, m.radius(), theme.form.button_bg);
            }
            let indent = m.em * i32::from(entry.depth);
            let inner = Rect::new(
                item.x + m.em / 2 + indent,
                item.y,
                item.w - m.em - indent,
                item.h,
            );
            // 色板贴右边；补充文字在它左边。两者先量好，名字用剩下的地方
            let swatch_w = entry.swatch.map_or(0, |_| m.em * 4);
            let swatch_gap = if swatch_w > 0 { m.em / 2 } else { 0 };
            let hint = text.ellipsize(&entry.hint, em, inner.w * 2 / 5);
            let hint_w = if hint.is_empty() {
                0
            } else {
                text.width(&hint, em)
            };
            let hint_gap = if hint_w > 0 { m.em } else { 0 };
            let right_w = hint_w + hint_gap + swatch_w + swatch_gap;
            let name = text.ellipsize(&entry.name, em, inner.w - right_w);
            let y = item.y + (item.h - lh) / 2;
            // 灰着的项：字比同样状态下的普通项暗一档（选中的那行底色是蓝的，太暗的字在上面看不清，
            // 所以选中时用普通的暗字）
            let (name_color, hint_color) = match (on, entry.dim) {
                (true, false) => (theme.text, theme.text),
                (false, false) if tree && entry.depth == 0 => (theme.text, theme.disabled),
                (false, false) => (theme.muted, theme.disabled),
                (true, true) => (theme.muted, theme.muted),
                (false, true) => (theme.disabled, theme.disabled),
            };
            text.draw(c, inner.x, y, &name, em, name_color);
            let mut right = inner.right();
            if let Some(swatch) = entry.swatch {
                let h = (m.em * 3 / 4).max(8);
                let strip = Rect::new(right - swatch_w, item.y + (item.h - h) / 2, swatch_w, h);
                let cell = swatch_w / 4;
                for (k, color) in swatch.colors.iter().enumerate() {
                    let x = strip.x + k as i32 * cell;
                    let w = if k == 3 { strip.right() - x } else { cell };
                    if let Some(alternate) = swatch.alternate {
                        let half = w / 2;
                        c.fill_rect(x, strip.y, u(half), u(strip.h), *color);
                        c.fill_rect(x + half, strip.y, u(w - half), u(strip.h), alternate[k]);
                    } else {
                        c.fill_rect(x, strip.y, u(w), u(strip.h), *color);
                    }
                }
                outline(c, strip, 0, 1, theme.panel_edge);
                right -= swatch_w + swatch_gap;
            }
            if hint_w > 0 {
                text.draw(c, right - hint_w, y, &hint, em, hint_color);
            }
        }
        if list.scrollable() {
            let track = scroll_track(row, m).offset(-2, 0);
            fill(c, track, track.w / 2, theme.form.track);
            let thumb = scroll_thumb(track, list.items.len(), list.shown(), top);
            let held = matches!(self.drag, Some(Drag::Scroll(f)) if f == i);
            fill(
                c,
                thumb,
                thumb.w / 2,
                if held { theme.form.thumb } else { theme.muted },
            );
        }
    }

    fn draw_check(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        ch: &Check,
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let b = check_box(row, m);
        let r = m.radius() / 2 + 1;
        if ch.on {
            fill(c, b, r, theme.accent);
            let mask = icons::render(Icon::Check, u(b.w));
            c.blit_mask(b.x, b.y, u(b.w), u(b.w), &mask, theme.form.field_bg);
        } else {
            fill(c, b, r, theme.form.field_bg);
            outline(
                c,
                b,
                r,
                1,
                if self.is_focused(i) {
                    theme.accent
                } else {
                    theme.form.field_edge
                },
            );
        }
        let lh = text.line_height(em);
        let x = b.right() + m.em * 6 / 10;
        let label = text.ellipsize(&ch.label, em, row.right() - x);
        text.draw(c, x, row.y + (row.h - lh) / 2, &label, em, theme.text);
    }

    fn draw_buttons(
        &self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        i: usize,
        bs: &[Button],
        row: Rect,
    ) {
        let theme = c.theme;
        let m = &self.m;
        let labels: Vec<&str> = bs.iter().map(|b| b.label.as_str()).collect();
        let lh = text.line_height(em);
        for (k, (b, r)) in bs.iter().zip(button_rects(row, &labels, m)).enumerate() {
            let me = crate::form::Focus { field: i, sub: k };
            let hovered = b.enabled && self.hover == Some(me);
            let pressed = matches!(self.drag, Some(Drag::Press(f)) if f == me);
            let (bg, fg) = match (b.role, b.enabled) {
                (_, false) => (theme.form.button_bg, theme.disabled),
                (Role::Primary, true) => (
                    if hovered {
                        theme.primary_hover
                    } else {
                        theme.primary_bg
                    },
                    theme.primary_text,
                ),
                (Role::Normal | Role::Cancel, true) => (
                    if hovered {
                        theme.form.button_hover
                    } else {
                        theme.form.button_bg
                    },
                    theme.text,
                ),
            };
            // 按下去时整体下沉一像素
            let r = if pressed { r.offset(0, 1) } else { r };
            fill(c, r, m.radius(), bg);
            if self.focus == Some(me) {
                outline(c, r, m.radius(), 2, theme.accent);
            }
            let label = text.ellipsize(&b.label, em, r.w - m.em / 2);
            let w = text.width(&label, em);
            text.draw(c, r.x + (r.w - w) / 2, r.y + (r.h - lh) / 2, &label, em, fg);
        }
    }

    fn draw_progress(&self, c: &mut Canvas, text: &mut Text, em: u32, pr: &Progress, row: Rect) {
        let theme = c.theme;
        let m = &self.m;
        let lh = text.line_height(em);
        let label = text.ellipsize(&pr.label, em, m.label_w - m.em / 2);
        text.draw(c, row.x, row.y + (row.h - lh) / 2, &label, em, theme.text);
        let bar = progress_bar(row, m);
        c.fill_round_rect(
            bar.x,
            bar.y,
            u(bar.w),
            u(bar.h),
            u(bar.h / 2),
            theme.form.track,
        );
        let done = (bar.w as f32 * pr.frac).round() as i32;
        c.fill_round_rect(bar.x, bar.y, u(done), u(bar.h), u(bar.h / 2), theme.accent);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Button, Field, Fmt, Form, Role};
    use super::*;
    use crate::theme::DARK;

    fn form() -> Form {
        Form::new(
            "色彩校正",
            vec![
                Field::text("拖动滑块预览效果\n按 Enter 应用"),
                Field::slider("亮度", -100.0, 100.0, 1.0, 20.0, Fmt::Signed),
                Field::number("宽度", 1, 9999, 800, "px"),
                Field::choice("算法", &["最近邻", "双线性", "双三次"], 1),
                Field::list(&["灰度", "反相"], 1),
                Field::check("保持比例", true),
                Field::check("预览", false),
                Field::Gap,
                Field::progress("进度"),
                Field::buttons(vec![
                    Button::new("ok", "应用", Role::Primary),
                    Button::new("cancel", "取消", Role::Cancel),
                ]),
                // 排在最后，前面各行的编号不变
                Field::input("注释", "海边的日落", 20).with_hint("没有注释"),
            ],
        )
    }

    fn lit(buf: &[u32]) -> usize {
        buf.iter().filter(|&&p| p != 0xFF000000).count()
    }

    #[test]
    fn the_panel_paints_inside_its_rect_and_nowhere_else() {
        let mut text = Text::new();
        if !text.available() {
            eprintln!("没有找到系统字体，跳过");
            return;
        }
        let (w, h) = (800usize, 700usize);
        let mut f = form();
        f.layout(w as i32, h as i32, 14);
        f.set_progress(8, 0.4);
        let mut buf = vec![0xFF000000u32; w * h];
        f.draw(&mut Canvas::new(&mut buf, w, h), &mut text, 14);
        let r = f.rect();
        assert!(lit(&buf) > 5000, "面板应画出内容");
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let inside = x >= r.x - 1 && x <= r.right() && y >= r.y - 1 && y <= r.bottom();
                if !inside {
                    assert_eq!(
                        buf[y as usize * w + x as usize],
                        0xFF000000,
                        "({x},{y}) 在面板外被画了"
                    );
                }
            }
        }
    }

    #[test]
    fn every_state_draws_without_panicking_on_tiny_and_huge_canvases() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        for (w, h, em) in [
            (1usize, 1usize, 14u32),
            (30, 20, 14),
            (200, 150, 10),
            (640, 480, 28),
        ] {
            let mut f = form();
            f.layout(w as i32, h as i32, em);
            // 把各种状态都过一遍：悬停、拖动、输入到一半、焦点落在每个停靠点
            let r = f.rect();
            f.mouse_move(r.x + 5, r.y + r.h / 2);
            let _ = f.key(super::super::Key::Char('7'), Default::default());
            for _ in 0..12 {
                let _ = f.key(super::super::Key::Tab, Default::default());
                let mut buf = vec![0xFF000000u32; w * h];
                f.draw(&mut Canvas::new(&mut buf, w, h), &mut text, em);
            }
            f.mouse_down(r.x + 5, r.y + 3);
            f.mouse_move(r.x + 50, r.y + 40);
            f.layout(w as i32, h as i32, em);
            let mut buf = vec![0xFF000000u32; w * h];
            f.draw(&mut Canvas::new(&mut buf, w, h), &mut text, em);
        }
    }

    #[test]
    fn a_disabled_field_is_painted_dimmer_and_the_rest_is_untouched() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let (w, h) = (700usize, 700usize);
        let render = |f: &Form, text: &mut Text| {
            let mut buf = vec![0xFF000000u32; w * h];
            f.draw(&mut Canvas::new(&mut buf, w, h), text, 14);
            buf
        };
        // 一行里“发亮”的程度：蓝色通道超出面板底色（约 0x23）一截的部分之和，也就是文字与控件的亮度
        let glow = |buf: &[u32], r: Rect| -> u64 {
            let mut sum = 0;
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    sum +=
                        u64::from((buf[y as usize * w + x as usize] & 0xFF).saturating_sub(0x30));
                }
            }
            sum
        };
        let mut f = form();
        f.layout(w as i32, h as i32, 14);
        // 焦点在第一个控件（滑块）上，停用的是别处的“预览”复选框，焦点不会因此挪动
        let on = render(&f, &mut text);
        f.set_field_enabled(6, false);
        let off = render(&f, &mut text);
        let row = f.rows[6];
        assert!(
            glow(&off, row) * 4 < glow(&on, row) * 3,
            "停用的行应当明显变暗：{} → {}",
            glow(&on, row),
            glow(&off, row)
        );
        for (i, other) in f.rows.iter().enumerate().filter(|&(i, _)| i != 6) {
            assert_eq!(glow(&off, *other), glow(&on, *other), "第 {i} 行不该变");
        }
    }

    #[test]
    fn only_the_first_line_of_a_lead_is_drawn_in_the_bright_color() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let (w, h) = (400usize, 300usize);
        let render = |field: Field, text: &mut Text| {
            let mut f = Form::new("t", vec![field]);
            f.layout(w as i32, h as i32, 14);
            let mut buf = vec![0xFF000000u32; w * h];
            f.draw(&mut Canvas::new(&mut buf, w, h), text, 14);
            (f, buf)
        };
        // 一行里“发亮”的程度：蓝色通道超出面板底色（约 0x23）一截的部分之和
        let glow = |buf: &[u32], r: Rect| -> u64 {
            let mut sum = 0;
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    sum +=
                        u64::from((buf[y as usize * w + x as usize] & 0xFF).saturating_sub(0x30));
                }
            }
            sum
        };
        let s = "保存后  484 KB\n比原文件小 25%";
        let (plain_form, plain) = render(Field::text(s), &mut text);
        let (lead_form, lead) = render(Field::lead(s), &mut text);
        assert_eq!(plain_form.rows[0].h, lead_form.rows[0].h, "两种文字一样高");
        let row = lead_form.rows[0];
        let line = row.h / 2;
        let first = Rect::new(row.x, row.y, row.w, line);
        let second = Rect::new(row.x, row.y + line, row.w, row.h - line);
        assert!(
            glow(&lead, first) * 5 > glow(&plain, first) * 6,
            "第一行应当更亮：{} → {}",
            glow(&plain, first),
            glow(&lead, first)
        );
        assert_eq!(glow(&lead, second), glow(&plain, second), "第二行不该变");
    }

    #[test]
    fn a_rule_is_a_one_pixel_line_across_the_row_and_nothing_else() {
        let (w, h) = (500usize, 400usize);
        let mut text = Text::new();
        let mut f = Form::new("t", vec![Field::Rule]);
        f.layout(w as i32, h as i32, 14);
        let mut buf = vec![0xFF000000u32; w * h];
        f.draw(&mut Canvas::new(&mut buf, w, h), &mut text, 14);
        let row = f.rows[0];
        let at = |x: i32, y: i32| buf[y as usize * w + x as usize];
        let mid = row.y + row.h / 2;
        let (x0, panel) = (row.x + row.w / 2, at(row.x + 2, row.y + 1));
        let line = at(x0, mid);
        assert_ne!(line, panel, "正中该有一条线");
        for x in row.x..row.right() {
            assert_eq!(at(x, mid), line, "线要铺满整行，第 {x} 列断了");
        }
        for y in (row.y..row.bottom()).filter(|&y| y != mid) {
            assert_eq!(at(x0, y), panel, "线只有 1 像素粗，第 {y} 行不该有东西");
        }
    }

    #[test]
    fn a_list_sits_in_a_darker_well_with_a_rim() {
        let (w, h) = (500usize, 400usize);
        let mut text = Text::new();
        let mut f = Form::new("t", vec![Field::list(&["甲", "乙", "丙"], 2)]);
        f.layout(w as i32, h as i32, 14);
        let mut buf = vec![0xFF000000u32; w * h];
        f.draw(&mut Canvas::new(&mut buf, w, h), &mut text, 14);
        let row = f.rows[0];
        let at = |x: i32, y: i32| buf[y as usize * w + x as usize];
        // 第一行（没选中）最左边的一个像素：是框底色，比框外的面板暗
        let y = row.y + row.h / 6;
        let sum = |c: u32| ((c >> 16) & 0xFF) + ((c >> 8) & 0xFF) + (c & 0xFF);
        assert_eq!(at(row.x + 1, y), DARK.form.field_bg, "框里是比面板暗的底色");
        assert!(
            sum(at(row.x + 1, y)) < sum(at(row.x - 8, y)),
            "框要比外面的面板暗"
        );
        // 框的边在行上方 3 像素，亮于框里也亮于面板
        let rim = at(row.x + row.w / 2, row.y - 3);
        assert!(sum(rim) > sum(DARK.form.field_bg), "上沿该有一圈浅色的边");
        // 左右与别的控件对齐，不比行宽
        assert_eq!(at(row.x - 1, y), at(row.x - 8, y), "框不该比行向左伸出去");
        assert_eq!(
            at(row.right(), y),
            at(row.right() + 8, y),
            "框不该比行向右伸出去"
        );
    }
    #[test]
    fn selected_and_focused_states_look_different() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let (w, h) = (700usize, 700usize);
        let render = |f: &Form, text: &mut Text| {
            let mut buf = vec![0xFF000000u32; w * h];
            f.draw(&mut Canvas::new(&mut buf, w, h), text, 14);
            buf
        };
        let mut f = form();
        f.layout(w as i32, h as i32, 14);
        let a = render(&f, &mut text);
        f.set_slider(1, 80.0);
        let b = render(&f, &mut text);
        assert_ne!(a, b, "滑块动了，画面要变");
        f.set_selected(3, 2);
        let c = render(&f, &mut text);
        assert_ne!(b, c, "选中项换了，画面要变");
        f.set_checked(5, false);
        let d = render(&f, &mut text);
        assert_ne!(c, d, "复选框翻转，画面要变");
    }

    #[test]
    fn the_hue_band_runs_through_the_whole_rainbow_and_comes_back_to_red() {
        let channels = |c: u32| [(c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF];
        let [r, g, b] = channels(hue_color(0.0));
        assert!(r > g && r > b, "起点是红");
        assert_eq!(hue_color(1.0), hue_color(0.0), "转一圈回到红");
        let [r, g, b] = channels(hue_color(1.0 / 3.0));
        assert!(g > r && g > b, "三分之一处是绿");
        let [r, g, b] = channels(hue_color(2.0 / 3.0));
        assert!(b > r && b > g, "三分之二处是蓝");
        let [r, g, b] = channels(hue_color(0.5));
        assert!(g > r && b > r && g == b, "正中间是青");
        // 越界按两端算；任何位置都是不透明的，而且既不刺眼也不发暗
        assert_eq!(hue_color(-3.0), hue_color(0.0));
        assert_eq!(hue_color(7.0), hue_color(1.0));
        for k in 0..=360 {
            let c = hue_color(f64::from(k) / 360.0);
            assert_eq!(c >> 24, 0xFF);
            let top = channels(c).into_iter().max().unwrap_or(0);
            let low = channels(c).into_iter().min().unwrap_or(0);
            assert!((200..=255).contains(&top), "色相 {k}°：最亮的通道 {top}");
            assert!((60..=120).contains(&low), "色相 {k}°：最暗的通道 {low}");
        }
    }

    /// 在 `f` 的第 `i` 行滑块轨道正中，从左到右逐像素读出画布的颜色。
    fn track_pixels(f: &Form, buf: &[u32], w: usize, i: usize) -> Vec<(i32, u32)> {
        let row = f.rows[i];
        let (_, track, _) = slider_parts(row, &f.m);
        let (lo, hi) = slider_span(track, &f.m);
        let y = (row.y + row.h / 2) as usize;
        (lo..hi).map(|x| (x, buf[y * w + x as usize])).collect()
    }

    #[test]
    fn a_hue_slider_paints_a_rainbow_track_whatever_the_value() {
        let mut text = Text::new();
        if !text.available() {
            return;
        }
        let (w, h) = (700usize, 300usize);
        let mut f = Form::new(
            "替换颜色",
            vec![
                Field::slider("目标色相", 0.0, 360.0, 1.0, 0.0, Fmt::Hue),
                Field::slider("亮度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
            ],
        );
        f.layout(w as i32, h as i32, 14);
        let render = |f: &Form, text: &mut Text| {
            let mut buf = vec![0xFF000000u32; w * h];
            f.draw(&mut Canvas::new(&mut buf, w, h), text, 14);
            buf
        };
        let distinct = |px: &[(i32, u32)]| {
            let mut all: Vec<u32> = px.iter().map(|&(_, c)| c).collect();
            all.sort_unstable();
            all.dedup();
            all.len()
        };
        for value in [0.0, 180.0, 360.0] {
            f.set_slider(0, value);
            let buf = render(&f, &mut text);
            let hue = track_pixels(&f, &buf, w, 0);
            let (lo, hi) = (hue[0].0, hue[hue.len() - 1].0 + 1);
            let wide = f64::from((hi - lo).max(1));
            // 滑块本体（直径约一个 em）盖住的那一段不看；其余每个像素都是色相带上对应位置的颜色
            let thumb = lo + ((hi - lo) as f64 * value / 360.0).round() as i32;
            let mut seen = 0;
            for &(x, c) in &hue {
                if (x - thumb).abs() <= 9 || x < lo + 6 || x >= hi - 6 {
                    continue;
                }
                assert_eq!(
                    c,
                    hue_color(f64::from(x - lo) / wide),
                    "色相 {value}°，x={x}"
                );
                seen += 1;
            }
            assert!(
                seen * 2 > hue.len(),
                "轨道应当有大半可查：{seen}/{}",
                hue.len()
            );
            assert!(
                distinct(&hue) * 2 > hue.len(),
                "彩虹轨道的颜色应当连续变化：{} 种/{} 像素",
                distinct(&hue),
                hue.len()
            );
        }
        // 对照：普通滑块的轨道只有底色、已填的强调色与滑块边缘的过渡色这寥寥几种
        let plain = track_pixels(&f, &render(&f, &mut text), w, 1);
        assert!(
            distinct(&plain) <= 12,
            "普通轨道不该有渐变：{} 种",
            distinct(&plain)
        );
    }
}
