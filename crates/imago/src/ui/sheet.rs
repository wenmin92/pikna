//! “详细信息”面板：浮在画面左上角的一块面板，列出 [`crate::sheet`] 整理好的清单；放不下就滚动。
//!
//! 先把清单排成一份 [`Layout`]（折行、分成名称与内容两栏、算出能放几行），画出来只是照着摆。
//! 排版用到的量度经由 [`Measure`] 取，所以排版本身不依赖字体，可以直接测。
//! 滚动按“行”走：露出来的每一行都是完整的，不会有半截字压在面板边缘上。

use std::ops::Range;

use super::canvas::Canvas;
use super::overlay::{self, ACCENT_INFO, PANEL_BG, PANEL_FG};
use super::text::Text;
use crate::sheet::Sheet;

/// 名称那一栏的颜色（比内容暗一档）。
const LABEL_FG: u32 = 0xFF9AA0A6;
/// 滚动条的轨道与滑块。
const TRACK: u32 = 0x30FFFFFF;
const THUMB: u32 = 0x90FFFFFF;

/// 一条内容最多占几行：一段几百 KB 的提示词不该撑出几百行。
const MAX_ROW_LINES: usize = 40;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// 面板里的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// 组与组之间的空隙（半行高）。
    Gap,
    /// 组标题。
    Heading(String),
    /// 一条内容的第一行：名称，与内容的开头。
    First { label: String, text: String },
    /// 内容折行之后的后续行，缩进在内容那一栏下面。
    More(String),
}

/// 排版要用的量度。
pub trait Measure {
    fn line_height(&mut self) -> i32;
    fn width(&mut self, s: &str) -> i32;
    fn wrap(&mut self, s: &str, max_w: i32) -> Vec<String>;
    fn ellipsize(&mut self, s: &str, max_w: i32) -> String;
}

/// 按 `em` 号的界面字体来量。
struct FontAt<'a> {
    text: &'a mut Text,
    em: u32,
}

impl Measure for FontAt<'_> {
    fn line_height(&mut self) -> i32 {
        self.text.line_height(self.em)
    }

    fn width(&mut self, s: &str) -> i32 {
        self.text.width(s, self.em)
    }

    fn wrap(&mut self, s: &str, max_w: i32) -> Vec<String> {
        self.text.wrap(s, self.em, max_w)
    }

    fn ellipsize(&mut self, s: &str, max_w: i32) -> String {
        self.text.ellipsize(s, self.em, max_w)
    }
}

/// 排好的面板。
#[derive(Clone, Debug)]
pub struct Layout {
    em: u32,
    panel: Rect,
    /// 面板去掉内边距之后放文字的区域。
    inner: Rect,
    /// 内容那一栏离 `inner.x` 有多远。
    value_dx: i32,
    line_h: i32,
    gap_h: i32,
    lines: Vec<Line>,
    /// 全部行加起来的高度。
    content_h: i32,
}

impl Layout {
    pub fn panel(&self) -> Rect {
        self.panel
    }

    #[cfg(test)]
    fn lines(&self) -> &[Line] {
        &self.lines
    }

    fn height(&self, i: usize) -> i32 {
        match self.lines[i] {
            Line::Gap => self.gap_h,
            Line::Heading(_) | Line::First { .. } | Line::More(_) => self.line_h,
        }
    }

    /// 往下最多能滚到第几行当第一行：再往下，末尾就空出一截了。
    pub fn max_top(&self) -> usize {
        let mut used = 0;
        let mut top = self.lines.len();
        while top > 0 {
            let h = self.height(top - 1);
            if used + h > self.inner.h {
                break;
            }
            used += h;
            top -= 1;
        }
        top
    }

    /// 第一行是 `top` 时露出来的行：只算完整放得下的。
    pub fn visible(&self, top: usize) -> Range<usize> {
        let top = top.min(self.lines.len());
        let (mut used, mut end) = (0, top);
        while end < self.lines.len() {
            let h = self.height(end);
            if used + h > self.inner.h {
                break;
            }
            used += h;
            end += 1;
        }
        top..end
    }

    /// 把第一行挪 `by` 行（正数往下），不越过两头。
    pub fn scrolled(&self, top: usize, by: isize) -> usize {
        let max = self.max_top() as isize;
        (top as isize).saturating_add(by).clamp(0, max) as usize
    }

    /// 滚动条的滑块：（顶端，高度），窗口坐标；用不着滚动就没有。
    pub fn thumb(&self, top: usize) -> Option<(i32, i32)> {
        let max_top = self.max_top();
        if max_top == 0 {
            return None;
        }
        let track = i64::from(self.inner.h);
        let min = i64::from(scaled(self.em, 1.5)).min(track);
        let size = (track * track / i64::from(self.content_h.max(1))).clamp(min, track);
        let above = |n: usize| (0..n).map(|i| i64::from(self.height(i))).sum::<i64>();
        let (at, last) = (above(top.min(max_top)), above(max_top).max(1));
        let y = i64::from(self.inner.y) + (track - size) * at / last;
        Some((y as i32, size as i32))
    }
}

/// 把清单排进 `win`（窗口的宽、高）：面板贴着窗口左上角，高度刚好装下内容，装不下就封顶，
/// 并给左下角的信息条留出位置。窗口小得放不下一张像样的面板就不排。
pub fn layout(text: &mut Text, em: u32, sheet: &Sheet, win: (i32, i32)) -> Option<Layout> {
    if !text.available() {
        return None;
    }
    arrange(&mut FontAt { text, em }, em, sheet, win)
}

fn arrange(m: &mut impl Measure, em: u32, sheet: &Sheet, win: (i32, i32)) -> Option<Layout> {
    if sheet.groups.is_empty() {
        return None;
    }
    let (win_w, win_h) = win;
    let (margin, pad) = (scaled(em, 0.8), scaled(em, 0.9));
    let line_h = m.line_height();

    // 宽：够放一行像样的字，又不霸占窗口
    let width = scaled(em, 30.0)
        .min(win_w * 3 / 5)
        .max(scaled(em, 16.0))
        .min(win_w - 2 * margin);
    let inner_w = width - 2 * pad;
    if inner_w < scaled(em, 8.0) {
        return None;
    }
    // 高：信息条在左下角，它上面还要留一道空隙
    let max_h = win_h - margin - overlay::bar_clearance(em, line_h) - margin;
    if max_h < 2 * pad + 2 * line_h {
        return None;
    }

    // 两栏：名称在左（最多占四成），内容在右
    let widest = sheet
        .groups
        .iter()
        .flat_map(|g| &g.rows)
        .map(|r| m.width(&r.label))
        .max()
        .unwrap_or(0);
    let label_w = widest.min(inner_w * 2 / 5);
    let value_dx = label_w + scaled(em, 0.8);
    let value_w = inner_w - value_dx;

    let mut lines = Vec::new();
    for (i, group) in sheet.groups.iter().enumerate() {
        if i > 0 {
            lines.push(Line::Gap);
        }
        lines.push(Line::Heading(m.ellipsize(group.title, inner_w)));
        for row in &group.rows {
            let label = m.ellipsize(&row.label, label_w);
            let mut wrapped = m.wrap(&row.value, value_w);
            if wrapped.len() > MAX_ROW_LINES {
                wrapped.truncate(MAX_ROW_LINES);
                if let Some(last) = wrapped.last_mut() {
                    last.push('…');
                }
            }
            let mut rest = wrapped.into_iter();
            lines.push(Line::First {
                label,
                text: rest.next().unwrap_or_default(),
            });
            lines.extend(rest.map(Line::More));
        }
    }

    let gap_h = line_h / 2;
    let content_h: i32 = lines
        .iter()
        .map(|l| match l {
            Line::Gap => gap_h,
            Line::Heading(_) | Line::First { .. } | Line::More(_) => line_h,
        })
        .sum();
    let height = (content_h + 2 * pad).min(max_h);
    Some(Layout {
        em,
        panel: Rect {
            x: margin,
            y: margin,
            w: width,
            h: height,
        },
        inner: Rect {
            x: margin + pad,
            y: margin + pad,
            w: inner_w,
            h: height - 2 * pad,
        },
        value_dx,
        line_h,
        gap_h,
        lines,
        content_h,
    })
}

/// 画面板；第一行是 `top`（越界就取最远能到的那一行）。
pub fn draw(c: &mut Canvas, text: &mut Text, lay: &Layout, top: usize) {
    let (em, panel) = (lay.em, lay.panel);
    c.fill_round_rect(
        panel.x,
        panel.y,
        panel.w as usize,
        panel.h as usize,
        scaled(em, 0.5) as usize,
        PANEL_BG,
    );
    let top = top.min(lay.max_top());
    let mut y = lay.inner.y;
    for i in lay.visible(top) {
        let (x, value_x) = (lay.inner.x, lay.inner.x + lay.value_dx);
        match &lay.lines[i] {
            Line::Gap => {}
            Line::Heading(title) => {
                text.draw(c, x, y, title, em, ACCENT_INFO);
            }
            Line::First { label, text: value } => {
                text.draw(c, x, y, label, em, LABEL_FG);
                text.draw(c, value_x, y, value, em, PANEL_FG);
            }
            Line::More(value) => {
                text.draw(c, value_x, y, value, em, PANEL_FG);
            }
        }
        y += lay.height(i);
    }
    if let Some((thumb_y, thumb_h)) = lay.thumb(top) {
        let w = scaled(em, 0.25).max(2);
        let x = panel.x + panel.w - scaled(em, 0.55);
        let r = (w / 2) as usize;
        let (w, track_h) = (w as usize, lay.inner.h as usize);
        c.fill_round_rect(x, lay.inner.y, w, track_h, r, TRACK);
        c.fill_round_rect(x, thumb_y, w, thumb_h as usize, r, THUMB);
    }
}

#[cfg(test)]
mod tests;
