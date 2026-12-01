//! 空窗口里的欢迎卡片：程序图标与名字、一句引导、一个能点的“打开”按钮、最近打开过的几个文件
//! （点一下再打开；没有就没有这一节），再加几行最要紧的操作提示。
//!
//! 这一块只管排布、画法与“点中了什么”，不知道窗口里发生了什么（那是 [`crate::app`] 的事）。
//! 尺寸都以 em（正文字号的像素数）为单位，随 DPI 与字号缩放；文字多了（英文比中文宽）就折行，
//! 卡片的宽度不变。窗口矮时一块一块省掉：先是提示，再是最近打开少放几项，然后是图标，
//! 实在放不下就不排卡片，调用方改用只有文字的说明（见 [`super::overlay::notice`]）。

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
/// “最近打开”里被指着、被按着的那一行的底色：半透明的白，叠在卡片上。
const ROW_HOVER: u32 = 0x2EFFFFFF;
const ROW_DOWN: u32 = 0x47FFFFFF;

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
/// “最近打开”每一行里：字离行框左右、上下的空隙，行框的圆角。
const ROW_PAD_X: f32 = 0.6;
const ROW_PAD_Y: f32 = 0.25;
const ROW_RADIUS: f32 = 0.4;
/// “清除”能点的那一块比字大出的一圈（字小，不放大一点不好点中）。
const CLEAR_PAD_X: f32 = 0.5;
const CLEAR_PAD_Y: f32 = 0.2;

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
    /// 最近打开过的文件；一项也没有就没有这一节。
    pub recent: Recent<'a>,
    /// 操作提示，一条一段，各自折行。
    pub tips: &'a [String],
}

/// “最近打开”一节要写的字：标题、标题行右边的“清除”，以及最近的几项
/// （已经写成要显示的名字，从新到旧；放不下的名字会省略中间）。
#[derive(Clone, Copy, Default)]
pub struct Recent<'a> {
    pub title: &'a str,
    pub clear: &'a str,
    pub items: &'a [String],
}

/// 卡片上能点的东西。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Open,
    /// “最近打开”里的第几行（从 0 数起，对着这一次排出来的行）。
    Recent(usize),
    /// “最近打开”标题行右边的“清除”。
    Clear,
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
    /// “最近打开”一节；这一档里没有（没有最近的项，或者窗口矮了让位了）就是 `None`。
    pub recents: Option<Recents>,
    pub tips: Vec<Line>,
    pub tip_em: u32,
}

/// 排好的“最近打开”一节（标题与“清除”用提示的字号，各行用正文的字号）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recents {
    pub title: Line,
    /// “清除”的字，与它能点的那一块（比字大一圈）。
    pub clear: Line,
    pub clear_rect: Rect,
    pub rows: Vec<Row>,
}

/// “最近打开”里的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// 整行：指着、按着时亮的那一块，也是能点的那一块。
    pub rect: Rect,
    pub label: Line,
}

impl Layout {
    /// 窗口坐标 `at` 处点得中的东西。
    pub fn hit(&self, at: (i32, i32)) -> Option<Hit> {
        if self.button.contains(at) {
            return Some(Hit::Open);
        }
        let recents = self.recents.as_ref()?;
        if recents.clear_rect.contains(at) {
            return Some(Hit::Clear);
        }
        recents
            .rows
            .iter()
            .position(|row| row.rect.contains(at))
            .map(Hit::Recent)
    }
}

/// 在 `win`（窗口宽、高）里排卡片。`icon` 为假是调用方没有图标可画。
/// 放得下的最完整的一档，档的次序见 [`steps`]；一档都放不下就是 `None`。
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
    steps(content.recent.items.len(), icon)
        .into_iter()
        .find_map(|parts| build(text, em, win, content, parts))
}

/// 一档里放哪几块。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Parts {
    /// “最近打开”放前几项；0 就是不放这一节。
    recent: usize,
    tips: bool,
    icon: bool,
}

/// 从最完整到最省的各档，窗口矮了就往后退：提示与图标都有 → 去掉提示 → “最近打开”一项一项少放
/// （最少留一项）→ 去掉图标 → 不放“最近打开”（先留图标，再去掉）。紧挨着的两档一样
/// （比如本来就没有最近打开、或没有图标可画）只排一遍。
/// 提示最先让位：它教的是头一回用的人，而有最近打开的多半不是头一回。
fn steps(recent: usize, icon: bool) -> Vec<Parts> {
    let full = Parts {
        recent,
        tips: true,
        icon,
    };
    let mut steps = vec![full];
    steps.extend((1..=recent).rev().map(|recent| Parts {
        recent,
        tips: false,
        icon,
    }));
    if recent > 0 {
        steps.push(Parts {
            recent: 1,
            tips: false,
            icon: false,
        });
    }
    steps.push(Parts {
        recent: 0,
        tips: false,
        icon,
    });
    steps.push(Parts {
        recent: 0,
        tips: false,
        icon: false,
    });
    steps.dedup();
    steps
}

/// 提示、标题行与“清除”用的字号：比正文小一号。
fn small_em(em: u32) -> u32 {
    scaled(em, TIP_SIZE).max(1) as u32
}

/// 排“最近打开”一节：标题行（左边标题、右边“清除”）与下面每项一行，字与行内的字左右对齐。
/// 坐标相对卡片的左上角；`y` 是这一节的上沿，返回排好的一节与它的下沿。
fn build_recents(
    text: &mut Text,
    em: u32,
    (pad, inner_w): (i32, i32),
    y: i32,
    recent: &Recent,
    rows: &[String],
) -> (Recents, i32) {
    let small = small_em(em);
    let small_lh = text.line_height(small);
    let (rpx, rpy) = (scaled(em, ROW_PAD_X), scaled(em, ROW_PAD_Y));
    let (cpx, cpy) = (scaled(em, CLEAR_PAD_X), scaled(em, CLEAR_PAD_Y));
    let clear_w = text.width(recent.clear, small);
    let head_h = small_lh + 2 * cpy;
    // “清除”的字右缘与各行字的右缘（行框右边缩进 rpx）对齐，能点的那一块比字大一圈
    let clear_rect = Rect {
        x: pad + inner_w - rpx - clear_w - cpx,
        y,
        w: clear_w + 2 * cpx,
        h: head_h,
    };
    let title_room = (clear_rect.x - (pad + rpx) - scaled(em, 0.5)).max(0);
    let title = Line {
        x: pad + rpx,
        y: y + cpy,
        s: text.ellipsize(recent.title, small, title_room),
    };
    let clear = Line {
        x: clear_rect.x + cpx,
        y: y + cpy,
        s: recent.clear.to_owned(),
    };
    let row_h = text.line_height(em) + 2 * rpy;
    let mut y = y + head_h;
    let mut lines = Vec::with_capacity(rows.len());
    for name in rows {
        lines.push(Row {
            rect: Rect {
                x: pad,
                y,
                w: inner_w,
                h: row_h,
            },
            label: Line {
                x: pad + rpx,
                y: y + rpy,
                s: text.ellipsize(name, em, inner_w - 2 * rpx),
            },
        });
        y += row_h;
    }
    let recents = Recents {
        title,
        clear,
        clear_rect,
        rows: lines,
    };
    (recents, y)
}

/// 按一档的内容排一遍；放不下返回 `None`。
fn build(
    text: &mut Text,
    em: u32,
    win: (i32, i32),
    content: &Content,
    parts: Parts,
) -> Option<Layout> {
    let (with_icon, with_tips) = (parts.icon, parts.tips);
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

    // 最近打开：标题行（右边是“清除”），下面每项一行；这一档放几项就排几项
    let shown = &content.recent.items[..parts.recent.min(content.recent.items.len())];
    let mut recents = None;
    if !shown.is_empty() {
        y += gap_tips;
        let (section, bottom) = build_recents(text, em, (pad, inner_w), y, &content.recent, shown);
        recents = Some(section);
        y = bottom;
    }

    // 提示：比正文小一号、淡一点，一条一段
    let tip_em = small_em(em);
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
        recents: recents.map(|r| Recents {
            title: shift(r.title),
            clear: shift(r.clear),
            clear_rect: shift_rect(r.clear_rect),
            rows: r
                .rows
                .into_iter()
                .map(|row| Row {
                    rect: shift_rect(row.rect),
                    label: shift(row.label),
                })
                .collect(),
        }),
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

    if let Some(recents) = &layout.recents {
        let (title, clear) = (&recents.title, &recents.clear);
        text.draw(c, title.x, title.y, &title.s, layout.tip_em, MUTED);
        let clear_color = if look.down == Some(Hit::Clear) {
            PANEL_FG
        } else if look.hover == Some(Hit::Clear) {
            ACCENT_INFO
        } else {
            MUTED
        };
        text.draw(c, clear.x, clear.y, &clear.s, layout.tip_em, clear_color);
        for (i, row) in recents.rows.iter().enumerate() {
            let fill = if look.down == Some(Hit::Recent(i)) {
                Some(ROW_DOWN)
            } else if look.hover == Some(Hit::Recent(i)) {
                Some(ROW_HOVER)
            } else {
                None
            };
            if let Some(fill) = fill {
                let r = row.rect;
                let radius = scaled(em, ROW_RADIUS) as usize;
                c.fill_round_rect(r.x, r.y, r.w as usize, r.h as usize, radius, fill);
            }
            let label = &row.label;
            text.draw(c, label.x, label.y, &label.s, em, PANEL_FG);
        }
    }

    for l in &layout.tips {
        text.draw(c, l.x, l.y, &l.s, layout.tip_em, MUTED);
    }
}
