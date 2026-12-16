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
use super::text::Text;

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
    /// 键位预设的一问；不问（老用户、问过了）就是 `None`。
    pub preset: Option<PresetAsk<'a>>,
    /// 操作提示，一条一段，各自折行。
    pub tips: &'a [String],
}

/// 键位预设那一问要写的字（#29）：一行小字引子，下面两个并排的按钮，
/// 各自一行名字加一两行小字说明。通用是推荐项，画成主按钮的样子。
#[derive(Clone, Copy, Default)]
pub struct PresetAsk<'a> {
    pub caption: &'a str,
    pub general_name: &'a str,
    pub general_desc: &'a str,
    pub vieas_name: &'a str,
    pub vieas_desc: &'a str,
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
    /// 键位预设那一问的“通用”按钮。
    PresetGeneral,
    /// 键位预设那一问的“Vieas 式”按钮。
    PresetVieas,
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
    /// 键位预设的一问；不问就是 `None`。这一节与“打开”按钮一样不让位：
    /// 问的这一回是仅有的一回，窗口再矮也是提示与最近打开先走。
    pub preset: Option<PresetLayout>,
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

/// 键位预设一问排好的样子：引子一行，下面两个并排的按钮。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetLayout {
    /// 引子（小字，会折行——英文比中文长不少，一行不一定放得下）。
    pub caption: Vec<Line>,
    pub general: PresetButton,
    pub vieas: PresetButton,
}

/// 一个预设按钮：整块能点，里头一行名字、一两行小字说明（都居中）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetButton {
    pub rect: Rect,
    pub name: Line,
    pub desc: Vec<Line>,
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
        if let Some(preset) = &self.preset {
            if preset.general.rect.contains(at) {
                return Some(Hit::PresetGeneral);
            }
            if preset.vieas.rect.contains(at) {
                return Some(Hit::PresetVieas);
            }
        }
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

    // 键位预设的一问：一行小字引子，下面两个并排的按钮——各自一行名字加一两行
    // 小字说明，都居中；两个一样宽一样高，高取两边内容里高的那个。
    let mut preset_layout = None;
    if let Some(ask) = content.preset {
        let small = small_em(em);
        let small_lh = text.line_height(small);
        y += scaled(em, 0.2);
        let mut caption = Vec::new();
        for s in text.wrap(ask.caption, small, inner_w) {
            caption.push(Line { x: pad, y, s });
            y += small_lh;
        }
        y += scaled(em, 0.45);
        let gap = scaled(em, 0.6);
        let col_w = (inner_w - gap) / 2;
        let (bpx, bpy) = (scaled(em, 0.7), scaled(em, 0.45));
        let text_w = (col_w - 2 * bpx).max(0);
        let desc_gap = scaled(em, 0.15);
        // 说明里的 \n 是有意的分行（左键一行、右键或双击一行），段内再按宽度折行
        let lines = |desc: &str, text: &mut Text| -> Vec<String> {
            desc.split('\n')
                .flat_map(|part| text.wrap(part, small, text_w))
                .collect()
        };
        let gname = text.ellipsize(ask.general_name, em, text_w);
        let vname = text.ellipsize(ask.vieas_name, em, text_w);
        let gdesc = lines(ask.general_desc, text);
        let vdesc = lines(ask.vieas_desc, text);
        let content_h = |desc: &[String]| 2 * bpy + lh + desc_gap + desc.len() as i32 * small_lh;
        let bh = content_h(&gdesc).max(content_h(&vdesc));
        // 一个按钮里的各条线：名字一行居中，说明逐行居中
        let mut place = |x: i32, name: String, desc: &[String]| {
            let rect = Rect {
                x,
                y,
                w: col_w,
                h: bh,
            };
            let nw = text.width(&name, em);
            let name = Line {
                x: x + (col_w - nw) / 2,
                y: y + bpy,
                s: name,
            };
            let mut lines = Vec::with_capacity(desc.len());
            let mut dy = y + bpy + lh + desc_gap;
            for s in desc {
                let w = text.width(s, small);
                lines.push(Line {
                    x: x + (col_w - w) / 2,
                    y: dy,
                    s: s.clone(),
                });
                dy += small_lh;
            }
            PresetButton {
                rect,
                name,
                desc: lines,
            }
        };
        let general = place(pad, gname, &gdesc);
        let vieas = place(pad + col_w + gap, vname, &vdesc);
        preset_layout = Some(PresetLayout {
            caption,
            general,
            vieas,
        });
        y += bh + scaled(em, 0.8);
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
    let shift_preset = |p: PresetButton| PresetButton {
        rect: shift_rect(p.rect),
        name: shift(p.name),
        desc: p.desc.into_iter().map(shift).collect(),
    };
    Some(Layout {
        card,
        icon: icon_rel.map(shift_rect),
        title: shift(title),
        title_em,
        lead: lead.into_iter().map(shift).collect(),
        preset: preset_layout.map(|p| PresetLayout {
            caption: p.caption.into_iter().map(shift).collect(),
            general: shift_preset(p.general),
            vieas: shift_preset(p.vieas),
        }),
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
    let theme = c.theme;
    let card = layout.card;
    c.fill_round_rect(
        card.x,
        card.y,
        card.w as usize,
        card.h as usize,
        scaled(em, RADIUS) as usize,
        theme.overlay.panel_bg,
    );
    if let (Some(rect), Some(px)) = (layout.icon, icon) {
        let (w, h) = (rect.w as usize, rect.h as usize);
        if px.len() >= w * h {
            c.blit_alpha(rect.x, rect.y, w, h, px);
        }
    }
    let title = &layout.title;
    text.draw(c, title.x, title.y, &title.s, layout.title_em, theme.accent);
    for l in &layout.lead {
        text.draw(c, l.x, l.y, &l.s, em, theme.overlay.panel_fg);
    }

    if let Some(preset) = &layout.preset {
        let small = small_em(em);
        for l in &preset.caption {
            text.draw(c, l.x, l.y, &l.s, small, theme.muted);
        }
        // 通用是推荐项：主按钮的配色（跟“打开”一套）；Vieas 式是次要的：
        // 底色用“最近打开”行的悬停/按下两层淡色，字用卡片正文色
        let one =
            |c: &mut Canvas, text: &mut Text, button: &PresetButton, hit: Hit, primary: bool| {
                let r = button.rect;
                let (fill, name_color) = if primary {
                    let fill = if look.down == Some(hit) {
                        theme.welcome.primary_down
                    } else if look.hover == Some(hit) {
                        theme.primary_hover
                    } else {
                        theme.primary_bg
                    };
                    (fill, theme.primary_text)
                } else {
                    // 次按钮只有两层淡色：指着与按着同一层，都是“比停着亮一点”
                    let fill = if look.down == Some(hit) || look.hover == Some(hit) {
                        theme.welcome.row_down
                    } else {
                        theme.welcome.row_hover
                    };
                    (fill, theme.overlay.panel_fg)
                };
                c.fill_round_rect(
                    r.x,
                    r.y,
                    r.w as usize,
                    r.h as usize,
                    scaled(em, 0.4) as usize,
                    fill,
                );
                let name = &button.name;
                text.draw(c, name.x, name.y, &name.s, em, name_color);
                let desc_color = if primary {
                    theme.welcome.primary_hint
                } else {
                    theme.muted
                };
                for l in &button.desc {
                    text.draw(c, l.x, l.y, &l.s, small, desc_color);
                }
            };
        one(c, text, &preset.general, Hit::PresetGeneral, true);
        one(c, text, &preset.vieas, Hit::PresetVieas, false);
    }

    let b = layout.button;
    let fill = if look.down == Some(Hit::Open) {
        theme.welcome.primary_down
    } else if look.hover == Some(Hit::Open) {
        theme.primary_hover
    } else {
        theme.primary_bg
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
    text.draw(
        c,
        b.x + bpx,
        ty,
        &layout.button_label,
        em,
        theme.primary_text,
    );
    if let Some(key) = content.open_key {
        let kw = text.width(key, em);
        text.draw(
            c,
            b.x + b.w - bpx - kw,
            ty,
            key,
            em,
            theme.welcome.primary_hint,
        );
    }

    if let Some(recents) = &layout.recents {
        let (title, clear) = (&recents.title, &recents.clear);
        text.draw(c, title.x, title.y, &title.s, layout.tip_em, theme.muted);
        let clear_color = if look.down == Some(Hit::Clear) {
            theme.overlay.panel_fg
        } else if look.hover == Some(Hit::Clear) {
            theme.accent
        } else {
            theme.muted
        };
        text.draw(c, clear.x, clear.y, &clear.s, layout.tip_em, clear_color);
        for (i, row) in recents.rows.iter().enumerate() {
            let fill = if look.down == Some(Hit::Recent(i)) {
                Some(theme.welcome.row_down)
            } else if look.hover == Some(Hit::Recent(i)) {
                Some(theme.welcome.row_hover)
            } else {
                None
            };
            if let Some(fill) = fill {
                let r = row.rect;
                let radius = scaled(em, ROW_RADIUS) as usize;
                c.fill_round_rect(r.x, r.y, r.w as usize, r.h as usize, radius, fill);
            }
            let label = &row.label;
            text.draw(c, label.x, label.y, &label.s, em, theme.overlay.panel_fg);
        }
    }

    for l in &layout.tips {
        text.draw(c, l.x, l.y, &l.s, layout.tip_em, theme.muted);
    }
}
