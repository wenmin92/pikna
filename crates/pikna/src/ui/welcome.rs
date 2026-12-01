//! 空窗口里的欢迎卡片：程序图标与名字、一句引导、一个能点的“打开”按钮，再加几行最要紧的操作提示。
//!
//! 这一块只管排布、画法与“点中了什么”，不知道窗口里发生了什么（那是 [`crate::app`] 的事）。
//! 尺寸都以 em（正文字号的像素数）为单位，随 DPI 与字号缩放；文字多了（英文比中文宽）就折行，
//! 卡片的宽度不变。窗口矮时一块一块省掉：先是提示，再是图标，实在放不下就不排卡片，
//! 调用方改用只有文字的说明（见 [`super::overlay::notice`]）。

#[cfg(test)]
mod tests;

use super::canvas::Canvas;
use super::overlay::{ACCENT_INFO, PANEL_BG, PANEL_FG};
use super::text::Text;

const MUTED: u32 = 0xFF9AA0A6;
const BUTTON: u32 = 0xFF3367D6;
const BUTTON_HOVER: u32 = 0xFF4A7BE8;
const BUTTON_DOWN: u32 = 0xFF2A58BC;
const BUTTON_TEXT: u32 = 0xFFFFFFFF;
const BUTTON_HINT: u32 = 0xFFC9D8F8;

/// 卡片离窗口边的空隙、卡片的内边距。
const MARGIN: f32 = 0.8;
const PAD: f32 = 1.4;
/// 卡片最宽多少；窗口窄时跟着窄，窄到里面不到 [`MIN_INNER`] 就不排了。
const MAX_WIDTH: f32 = 26.0;
const MIN_INNER: f32 = 10.0;
const ICON_SIDE: f32 = 3.6;
const TITLE_SIZE: f32 = 1.6;
const TIP_SIZE: f32 = 0.92;
const BUTTON_HEIGHT: f32 = 2.4;
const BUTTON_MIN_WIDTH: f32 = 12.0;
const BUTTON_PAD_X: f32 = 1.1;
const RADIUS: f32 = 0.6;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

/// 窗口坐标里的一块矩形。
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

/// 卡片上写的字（已经按界面语言与现在的键位定好）。
pub struct Content<'a> {
    pub title: &'a str,
    /// 引导语：写在按钮前面，会折行。
    pub lead: &'a str,
    pub open: &'a str,
    /// “打开”现在的快捷键，没有就是 `None`。
    pub open_key: Option<&'a str>,
    /// 操作提示，一条一段，各自折行。
    pub tips: &'a [String],
}

/// 卡片上能点的东西。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Open,
}

/// 指针此刻对卡片的影响：停在哪个目标上、按着哪个目标。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub hover: Option<Hit>,
    pub down: Option<Hit>,
}

/// 一行字：左上角与内容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub x: i32,
    pub y: i32,
    pub s: String,
}

/// 排好的卡片：每一块在窗口里的位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub card: Rect,
    /// 图标（正方形）；这一档放不下时没有。
    pub icon: Option<Rect>,
    pub title: Line,
    pub title_em: u32,
    pub lead: Vec<Line>,
    pub button: Rect,
    /// 按钮上的字（放不下时已经省略过）。
    pub button_label: String,
    pub tips: Vec<Line>,
    pub tip_em: u32,
}

impl Layout {
    /// 窗口坐标 `at` 处点得中的东西。
    pub fn hit(&self, at: (i32, i32)) -> Option<Hit> {
        self.button.contains(at).then_some(Hit::Open)
    }
}

/// 在 `win`（窗口宽、高）里排卡片。`icon` 为假是调用方没有图标可画。
/// 放得下的最完整的一档：提示与图标都有 → 去掉提示 → 再去掉图标；还是放不下就是 `None`。
pub fn layout(
    text: &mut Text,
    em: u32,
    win: (i32, i32),
    content: &Content,
    icon: bool,
) -> Option<Layout> {
    if !text.available() {
        return None;
    }
    [(true, icon), (false, icon), (false, false)]
        .into_iter()
        .find_map(|(tips, icon)| build(text, em, win, content, tips, icon))
}

/// 按一档的内容排一遍；放不下返回 `None`。
fn build(
    text: &mut Text,
    em: u32,
    win: (i32, i32),
    content: &Content,
    with_tips: bool,
    with_icon: bool,
) -> Option<Layout> {
    let (margin, pad) = (scaled(em, MARGIN), scaled(em, PAD));
    let card_w = (win.0 - 2 * margin).min(scaled(em, MAX_WIDTH));
    let inner_w = card_w - 2 * pad;
    if inner_w < scaled(em, MIN_INNER) {
        return None;
    }
    let lh = text.line_height(em);
    let (gap_head, gap_lead, gap_tips) = (scaled(em, 0.9), scaled(em, 0.7), scaled(em, 1.1));

    // 下面的坐标都相对卡片的左上角，卡片的高度定下来之后再整体挪到窗口里。
    let mut y = pad;

    // 抬头：图标（有的话）与名字，竖直方向居中对齐
    let title_em = scaled(em, TITLE_SIZE).max(1) as u32;
    let title_lh = text.line_height(title_em);
    let icon_side = if with_icon { scaled(em, ICON_SIDE) } else { 0 };
    let head_h = icon_side.max(title_lh);
    let title_dx = if with_icon {
        icon_side + scaled(em, 0.9)
    } else {
        0
    };
    let title = Line {
        x: pad + title_dx,
        y: y + (head_h - title_lh) / 2,
        s: text.ellipsize(content.title, title_em, inner_w - title_dx),
    };
    let icon_rel = with_icon.then_some(Rect {
        x: pad,
        y: y + (head_h - icon_side) / 2,
        w: icon_side,
        h: icon_side,
    });
    y += head_h + gap_head;

    // 引导语
    let mut lead = Vec::new();
    for s in text.wrap(content.lead, em, inner_w) {
        lead.push(Line { x: pad, y, s });
        y += lh;
    }
    if !lead.is_empty() {
        y += gap_lead;
    }

    // 按钮：字靠左，快捷键靠右
    let (bpx, bh) = (scaled(em, BUTTON_PAD_X), scaled(em, BUTTON_HEIGHT));
    let key_w = content.open_key.map_or(0, |k| text.width(k, em));
    let key_room = content.open_key.map_or(0, |_| key_w + scaled(em, 1.0));
    let label = text.ellipsize(content.open, em, (inner_w - 2 * bpx - key_room).max(0));
    let want_w = 2 * bpx + text.width(&label, em) + key_room;
    let button = Rect {
        x: pad,
        y,
        w: want_w.max(scaled(em, BUTTON_MIN_WIDTH)).min(inner_w),
        h: bh,
    };
    y += bh;

    // 提示：比正文小一号、淡一点，一条一段
    let tip_em = scaled(em, TIP_SIZE).max(1) as u32;
    let tip_lh = text.line_height(tip_em);
    let mut tips = Vec::new();
    if with_tips && content.tips.iter().any(|t| !t.is_empty()) {
        y += gap_tips;
        for (i, tip) in content.tips.iter().enumerate() {
            if i > 0 {
                y += scaled(em, 0.25);
            }
            for s in text.wrap(tip, tip_em, inner_w) {
                tips.push(Line { x: pad, y, s });
                y += tip_lh;
            }
        }
    }
    y += pad;

    if y > win.1 - 2 * margin {
        return None;
    }
    let card = Rect {
        x: (win.0 - card_w) / 2,
        y: (win.1 - y) / 2,
        w: card_w,
        h: y,
    };
    let shift = |l: Line| Line {
        x: card.x + l.x,
        y: card.y + l.y,
        s: l.s,
    };
    let shift_rect = |r: Rect| Rect {
        x: card.x + r.x,
        y: card.y + r.y,
        ..r
    };
    Some(Layout {
        card,
        icon: icon_rel.map(shift_rect),
        title: shift(title),
        title_em,
        lead: lead.into_iter().map(shift).collect(),
        button: shift_rect(button),
        button_label: label,
        tips: tips.into_iter().map(shift).collect(),
        tip_em,
    })
}

/// 画卡片。`icon` 是缩到 `layout.icon` 那么大的图标像素（`0xAARRGGBB`，非预乘），没有就不画。
pub fn draw(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    layout: &Layout,
    content: &Content,
    look: Look,
    icon: Option<&[u32]>,
) {
    let card = layout.card;
    c.fill_round_rect(
        card.x,
        card.y,
        card.w as usize,
        card.h as usize,
        scaled(em, RADIUS) as usize,
        PANEL_BG,
    );
    if let (Some(rect), Some(px)) = (layout.icon, icon) {
        let (w, h) = (rect.w as usize, rect.h as usize);
        if px.len() >= w * h {
            c.blit_alpha(rect.x, rect.y, w, h, px);
        }
    }
    let title = &layout.title;
    text.draw(c, title.x, title.y, &title.s, layout.title_em, ACCENT_INFO);
    for l in &layout.lead {
        text.draw(c, l.x, l.y, &l.s, em, PANEL_FG);
    }

    let b = layout.button;
    let fill = if look.down == Some(Hit::Open) {
        BUTTON_DOWN
    } else if look.hover == Some(Hit::Open) {
        BUTTON_HOVER
    } else {
        BUTTON
    };
    c.fill_round_rect(
        b.x,
        b.y,
        b.w as usize,
        b.h as usize,
        scaled(em, 0.4) as usize,
        fill,
    );
    let lh = text.line_height(em);
    let ty = b.y + (b.h - lh) / 2;
    let bpx = scaled(em, BUTTON_PAD_X);
    text.draw(c, b.x + bpx, ty, &layout.button_label, em, BUTTON_TEXT);
    if let Some(key) = content.open_key {
        let kw = text.width(key, em);
        text.draw(c, b.x + b.w - bpx - kw, ty, key, em, BUTTON_HINT);
    }

    for l in &layout.tips {
        text.draw(c, l.x, l.y, &l.s, layout.tip_em, MUTED);
    }
}
