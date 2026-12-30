//! 表单面板的几何：各种尺寸都从 `em`（正文字号的像素数）换算，随 DPI 一起缩放。

use crate::text::wrap_lines;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub const fn contains_pt(&self, (px, py): (i32, i32)) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

/// 面板默认的宽度（单位是 em，即正文字号的倍数）。
pub const PANEL_EM: f32 = 24.0;

/// 面板最宽撑到多少 em：标签与选项多出来的话，面板会自己加宽（英文比中文长得多），但不会无限宽。
pub const PANEL_MAX_EM: f32 = 36.0;

/// 行首标签那一列最宽撑到多少 em（再长的标签只好省略）。
const LABEL_MAX_EM: f32 = 9.5;

/// 一句固定的说明文字在默认宽度的面板里是否放得下一行（正文区 22 em，留一个字的余量）。
/// 说明文字太长会自己折行（见 [`text_lines`]），但同一块地方轮流显示几句话的面板（拖动时的提示与结果），
/// 每句都得只占一行，面板的高度才不会跟着跳；这样的固定说明写短到这里放得下。供各面板的测试把关。
pub fn fits_a_note_line(s: &str) -> bool {
    text_width(s, 100) <= ((PANEL_EM - 3.0) * 100.0) as i32
}

/// 一套随 `em` 缩放的尺寸。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Metrics {
    pub em: i32,
    /// 面板内边距。
    pub pad: i32,
    /// 面板宽度。
    pub panel_w: i32,
    /// 标题栏高度（也是拖动面板的把手）。
    pub title_h: i32,
    /// 普通一行（滑块、数字框、选项、复选框、进度条）的高度。
    pub row: i32,
    /// 说明文字一行的高度。
    pub line: i32,
    /// 竖排单选列表每一项的高度。
    pub item: i32,
    /// 按钮行的高度。
    pub button_h: i32,
    pub gap: i32,
    /// 行首标签占的宽度。
    pub label_w: i32,
    /// 滑块右侧数值占的宽度。
    pub value_w: i32,
    /// 与窗口边缘的距离。
    pub margin: i32,
}

impl Metrics {
    pub fn new(em: u32) -> Self {
        let em = em.max(8) as i32;
        let f = |k: f32| (em as f32 * k).round() as i32;
        Self {
            em,
            pad: f(1.0),
            panel_w: f(PANEL_EM),
            title_h: f(2.6),
            row: f(2.1),
            line: f(1.45),
            item: f(1.9),
            button_h: f(2.3),
            gap: f(0.6),
            label_w: f(6.2),
            value_w: f(4.0),
            margin: f(1.0),
        }
    }

    /// 紧凑的一套：字号小一成，行高、间距与留白也收紧。内容多的面板（设置）用它，
    /// 同样大的面板里能放下更多行。
    pub fn compact(em: u32) -> Self {
        let base = Self::new(((em as f32 * 0.9).round() as u32).max(10));
        let f = |k: f32| (base.em as f32 * k).round() as i32;
        Self {
            pad: f(0.9),
            title_h: f(2.2),
            row: f(1.8),
            line: f(1.35),
            item: f(1.65),
            button_h: f(2.0),
            gap: f(0.5),
            label_w: f(5.6),
            margin: f(0.8),
            ..base
        }
    }

    /// Flush zero-padding toolbar strip metrics (Snipaste-style 32px inner / 34px outer row).
    pub fn strip(em: u32) -> Self {
        let base = Self::new(em);
        let f = |k: f32| (base.em as f32 * k).round() as i32;
        Self {
            pad: 1,
            row: f(2.28).max(32),
            gap: 1,
            margin: f(0.5),
            ..base
        }
    }

    /// 正文区的宽度。
    pub fn content_w(&self) -> i32 {
        self.panel_w - 2 * self.pad
    }

    /// 行首标签里最宽的那个有 `widest` 像素：标签列放不下就撑宽（英文的标签比中文长得多），
    /// 但不超过 [`LABEL_MAX_EM`]，再长的标签在画的时候省略。放得下的不动，中文原来的排版不变。
    pub fn fit_labels(&mut self, widest: i32) {
        let want = widest + self.em * 6 / 10;
        let cap = (self.em as f32 * LABEL_MAX_EM).round() as i32;
        self.label_w = self.label_w.max(want.min(cap));
    }

    /// 标签列里放文字的宽度：比列宽少半个字，标签与控件之间留一点空。
    pub fn label_room(&self) -> i32 {
        self.label_w - self.em / 2
    }

    /// 滑块、数字框这类控件的圆角。
    pub fn radius(&self) -> i32 {
        (self.em as f32 * 0.3).round() as i32
    }
}

/// 估算一段文字的宽度：中日韩字符一个 em，其余约 0.56 em。
/// 只用来给按钮定宽，不必很准，好处是布局不依赖字体。
pub fn text_width(s: &str, em: i32) -> i32 {
    let units: f32 = s
        .chars()
        .map(|c| if c.is_ascii() { 0.56 } else { 1.0 })
        .sum();
    (units * em as f32).ceil() as i32
}

/// 把一段话折成适合面板宽度的几行：优先在空格处断开，中文在字间断开。
/// `width_em` 是一行最多多少个字号宽，估算方法同 [`text_width`]。
/// 说明文字太长时面板自己也会折（见 [`text_lines`]），这个是给需要自己定行数的地方用的
/// （凑足固定的行数、截断过长的结果）。
pub fn wrapped(s: &str, width_em: f32) -> String {
    // 一个字号按 100 算：中日韩字符 100，其余 56
    wrap_lines(s, (width_em * 100.0).round() as i32, &mut |s: &str| {
        s.chars().map(|c| if c.is_ascii() { 56 } else { 100 }).sum()
    })
    .join("\n")
}

/// 一行文字有多宽，单位是百分之一个字号（中日韩字符 100，其余 58）：面板折行用的估算
/// （见 [`text_paragraphs`]），比 [`text_width`] 给英文字母多留一点余量。
fn text_units(s: &str) -> i32 {
    s.chars().map(|c| if c.is_ascii() { 58 } else { 100 }).sum()
}

/// 这一行放得进 `width_em` 个字号宽吗（量法同 [`listed`]，面板不会把它再折一遍）。
pub fn fits(s: &str, width_em: f32) -> bool {
    text_units(s) <= (width_em * 100.0).round() as i32
}

/// 把一串条目接在 `lead` 后面、用 `sep` 隔开，排成不超过 `lines` 行、每行不超过 `width_em` 个字号宽的几行
/// （字宽的估算同 [`text_paragraphs`]，面板不会再把排好的行折一遍）：一行放不下就换行，条目本身不拆开；
/// 还有放不下的条目，最后一行的末尾用“…”代替。
///
/// 给按键、扩展名这类一串短条目用：[`wrapped`] 只在空格处与汉字之间断，中文里用“、”隔开的一串里没有空格，
/// 会被当成断不开的一个词，整串挪到下一行，上一行只剩个开头。
pub fn listed(lead: &str, items: &[String], sep: &str, width_em: f32, lines: usize) -> Vec<String> {
    let max = (width_em * 100.0).round() as i32;
    // 第 `row` 行放着 `picked` 这几个条目时的样子（只有第一行有行首）
    let text_of = |row: usize, picked: &[&String]| -> String {
        let body: Vec<&str> = picked.iter().map(|item| item.as_str()).collect();
        let lead = if row == 0 { lead } else { "" };
        format!("{lead}{}", body.join(sep))
    };
    // 先把条目分到各行：每行至少一个，再放就超宽了才换行
    let mut rows: Vec<Vec<&String>> = vec![Vec::new()];
    for item in items {
        let at = rows.len() - 1;
        let mut with = rows[at].clone();
        with.push(item);
        if rows[at].is_empty() || text_units(&text_of(at, &with)) <= max {
            rows[at] = with;
        } else {
            rows.push(vec![item]);
        }
    }
    let more = rows.len() > lines.max(1);
    rows.truncate(lines.max(1));
    if more {
        // 最后一行：丢到“…”也放得下为止（行末的“…”不能把一整行再顶出去）
        let at = rows.len() - 1;
        while rows[at].len() > 1 && text_units(&text_of(at, &rows[at])) + text_units("…") > max {
            rows[at].pop();
        }
    }
    let count = rows.len();
    rows.iter()
        .enumerate()
        .map(|(at, row)| {
            let mut text = text_of(at, row);
            if more && at + 1 == count {
                text.push('…');
            } else if at + 1 < count {
                // 一行排满换到下一行：行末留着隔开用的标点（英文的“, ”不留空格）
                text.push_str(sep.trim_end());
            }
            text
        })
        .collect()
}

/// 把一块说明文字按段排成一行一行，面板的高度与绘制用的都是它：本来就有的换行分段，
/// 装不下的段在空格处（中文在字间）折成几行，装得下的原样不动；每段至少一行。
/// `width` 是放字的宽度（像素），`em` 是字号。字宽估算同 [`text_width`]，只是英文字母多留一点余量：
/// 真实字体与估算总有出入，宁可早折一点，也别让一行被画到一半省略掉。
pub fn text_paragraphs(s: &str, width: i32, em: i32) -> Vec<Vec<String>> {
    let max = (i64::from(width) * 100 / i64::from(em.max(1))) as i32;
    s.lines()
        .map(|para| {
            wrap_lines(para, max, &mut |s: &str| {
                s.chars().map(|c| if c.is_ascii() { 58 } else { 100 }).sum()
            })
        })
        .collect()
}

/// [`text_paragraphs`] 的各行连起来。
pub fn text_lines(s: &str, width: i32, em: i32) -> Vec<String> {
    text_paragraphs(s, width, em).concat()
}

/// 滑块行：（标签区，轨道区，数值区）。
pub fn slider_parts(row: Rect, m: &Metrics) -> (Rect, Rect, Rect) {
    let label = Rect::new(row.x, row.y, m.label_w, row.h);
    let value = Rect::new(row.right() - m.value_w, row.y, m.value_w, row.h);
    let track = Rect::new(
        label.right(),
        row.y,
        (value.x - label.right() - m.gap / 2).max(0),
        row.h,
    );
    (label, track, value)
}

/// 滑块拇指圆心能走到的横向范围（轨道两端各留出拇指的半径）。
pub fn slider_span(track: Rect, m: &Metrics) -> (i32, i32) {
    let r = m.em / 2;
    let (lo, hi) = (track.x + r, track.right() - r);
    (lo, hi.max(lo))
}

/// 数字输入框：标签右边的一个框，高度比行矮一点。
pub fn number_box(row: Rect, m: &Metrics) -> Rect {
    let x = row.x + m.label_w;
    let w = (m.em * 8).min(row.right() - x).max(0);
    let h = row.h - m.gap / 2;
    Rect::new(x, row.y + (row.h - h) / 2, w, h)
}

/// 文字框：标签右边一直铺到行尾的框，高度比行矮一点。
pub fn input_box(row: Rect, m: &Metrics) -> Rect {
    let x = row.x + m.label_w;
    let h = row.h - m.gap / 2;
    Rect::new(x, row.y + (row.h - h) / 2, (row.right() - x).max(0), h)
}

/// 文字框里放文字的地方：框去掉左右的留白。文字、选区与光标都画在这里面，
/// 拖着选字时指针出了它的左右边缘，文字就要跟着滚。
pub fn input_text(row: Rect, m: &Metrics) -> Rect {
    let b = input_box(row, m);
    let pad = m.em * 6 / 10;
    Rect::new(b.x + pad, b.y, (b.w - 2 * pad).max(0), b.h)
}

/// 一个选项的格子至少多宽：文字加上左右留白。
fn choice_weight(option: &str, m: &Metrics) -> i32 {
    text_width(option, m.em) + m.em * 6 / 10
}

/// 横排分段选项一行至少要多宽：标签那一列，加上每个选项至少要的格子。
/// 行比这窄，格子里就放不下字了；面板按它撑宽（见 [`choice_cells`]）。
pub fn choice_need<S: AsRef<str>>(labelled: bool, options: &[S], m: &Metrics) -> i32 {
    let lead = if labelled { m.label_w } else { 0 };
    lead + options
        .iter()
        .map(|o| choice_weight(o.as_ref(), m))
        .sum::<i32>()
}

/// 横排分段选项：把标签右边（没有标签时是整行）分成每个选项一格，
/// 格子宽度按选项文字的长短分配（“Lanczos”比“双线性”宽），整行刚好铺满。
pub fn choice_cells<S: AsRef<str>>(
    row: Rect,
    labelled: bool,
    options: &[S],
    m: &Metrics,
) -> Vec<Rect> {
    let x = if labelled { row.x + m.label_w } else { row.x };
    let total = i64::from((row.right() - x).max(0));
    let h = row.h - m.gap / 2;
    let y = row.y + (row.h - h) / 2;
    // 每格的份量：文字宽度加上左右留白
    let weights: Vec<i64> = options
        .iter()
        .map(|o| i64::from(choice_weight(o.as_ref(), m)))
        .collect();
    let sum = weights.iter().sum::<i64>().max(1);
    let edge = |acc: i64| x + (total * acc / sum) as i32;
    let mut acc = 0;
    weights
        .iter()
        .map(|w| {
            let x0 = edge(acc);
            acc += w;
            Rect::new(x0, y, edge(acc) - x0, h)
        })
        .collect()
}

/// 一个单选字段的单元格：文字格按文字宽度分份量。
pub fn choice_cells_of(row: Rect, ch: &super::Choice, m: &Metrics) -> Vec<Rect> {
    choice_cells(row, !ch.label.is_empty(), &ch.options, m)
}

/// 横条里一格的排布结果：位置与尺寸、属于第几段、段内第几格（分隔线的格号是 None，
/// 不可交互——它不占平坦序号，这里的 `flat` 只对可交互的格有值）。
#[derive(Clone, Copy, Debug)]
pub struct SegCell {
    pub rect: Rect,
    pub seg: usize,
    pub cell: Option<usize>,
    pub flat: usize,
}

fn pill_width(label: &str, m: &Metrics, row_h: i32) -> i32 {
    let icon_w = (row_h * 9 / 10).max(m.em + 10);
    let units: f32 = label
        .chars()
        .map(|c| {
            if c.is_ascii() || c == '×' {
                0.64
            } else {
                1.05
            }
        })
        .sum();
    let est = (units * m.em as f32).ceil() as i32;
    (est + 10).max(icon_w)
}

fn palette_metrics(row_h: i32, count: usize) -> (i32, i32, i32, i32, i32, i32, usize) {
    // Unified 24px inner control band inside a 32px row:
    // lead(5) + Current(24×24) + mid(3) + 10×11 + 9×2 + trail(5) = 165px.
    let band_h = ((row_h * 3) / 4).max(22);
    let sw_gap = 2;
    let sw = ((band_h - sw_gap) / 2).max(10);
    let cur_side = sw * 2 + sw_gap;
    let lead_pad = 5;
    let mid_gap = 3;
    let trail_pad = 5;
    let cols = count.div_ceil(2).max(1);
    (cur_side, lead_pad, mid_gap, trail_pad, sw, sw_gap, cols)
}

fn dropdown_width(width_em: f32, m: &Metrics, row_h: i32) -> i32 {
    if m.pad > 2 {
        let w = (width_em.min(4.5) * m.em as f32).round() as i32;
        w.max(row_h + 4)
    } else {
        let w = (width_em * m.em as f32).round() as i32;
        w.max(row_h + 8)
    }
}

/// Horizontal track span `(lo, hi)` inside an [`Seg::InlineSlider`] cell.
pub fn inline_slider_span(rect: Rect, m: &Metrics) -> (i32, i32) {
    let val_w = (m.em * 2 + 2).max(26);
    let lo = rect.x + 7;
    let hi = (rect.right() - val_w - 4).max(lo + 16);
    (lo, hi)
}

fn inline_slider_width(m: &Metrics) -> i32 {
    let factor = if m.pad > 2 { 4.8 } else { 7.0 };
    (m.em as f32 * factor).round() as i32
}

fn seg_sizes(m: &Metrics, row_h: i32) -> (i32, i32, i32) {
    if m.pad <= 2 {
        // Exact square 32×32 tiles so Row 2 SizeDots align pixel-for-pixel under Row 1 tools.
        (row_h, row_h, 5)
    } else {
        // Embedded sidebar panel: tighter cells so annotate fits within 36.0 em.
        let icon_w = (row_h * 74 / 100).max(m.em + 5);
        let sdot_w = (row_h * 68 / 100).max(m.em + 4);
        (icon_w, sdot_w, 5)
    }
}

fn tile_width_for_id(id: &str, icon_w: i32, row_h: i32, flush: bool) -> i32 {
    if flush && id == "more" {
        (row_h / 2).max(16)
    } else {
        icon_w
    }
}

/// Compact strip cell layout supporting flush Snipaste-style icon rows, toggle tiles,
/// graphical dropdowns, inline mini-sliders, proportional/numeric size dots, and 2×10 palette.
pub fn segments_cells(row: Rect, segs: &[super::Seg], m: &Metrics) -> Vec<SegCell> {
    let h = row.h;
    let (icon_w, sdot_w, sep_w) = seg_sizes(m, h);
    let mut out = Vec::new();
    let mut x = row.x;
    let mut flat = 0;
    for (si, s) in segs.iter().enumerate() {
        match s {
            super::Seg::Sep => {
                out.push(SegCell {
                    rect: Rect::new(x, row.y, sep_w, h),
                    seg: si,
                    cell: None,
                    flat,
                });
                x += sep_w;
            }
            super::Seg::Icons { icons, .. } => {
                for ci in 0..icons.len() {
                    out.push(SegCell {
                        rect: Rect::new(x, row.y, icon_w, h),
                        seg: si,
                        cell: Some(ci),
                        flat,
                    });
                    x += icon_w;
                    flat += 1;
                }
            }
            super::Seg::Actions { icons, ids, .. } | super::Seg::Toggles { icons, ids, .. } => {
                let flush = m.pad <= 2;
                for ci in 0..icons.len() {
                    let id = ids.get(ci).copied().unwrap_or("");
                    let w = tile_width_for_id(id, icon_w, h, flush);
                    out.push(SegCell {
                        rect: Rect::new(x, row.y, w, h),
                        seg: si,
                        cell: Some(ci),
                        flat,
                    });
                    x += w;
                    flat += 1;
                }
            }
            super::Seg::Pills { labels, .. } => {
                for (ci, label) in labels.iter().enumerate() {
                    let w = pill_width(label, m, h);
                    out.push(SegCell {
                        rect: Rect::new(x, row.y, w, h),
                        seg: si,
                        cell: Some(ci),
                        flat,
                    });
                    x += w;
                    flat += 1;
                }
            }
            super::Seg::Dropdown { width_em, .. } => {
                let w = dropdown_width(*width_em, m, h);
                out.push(SegCell {
                    rect: Rect::new(x + 3, row.y, w, h),
                    seg: si,
                    cell: Some(0),
                    flat,
                });
                x += w + 6;
                flat += 1;
            }
            super::Seg::InlineSlider { .. } => {
                let w = inline_slider_width(m);
                out.push(SegCell {
                    rect: Rect::new(x, row.y, w, h),
                    seg: si,
                    cell: Some(0),
                    flat,
                });
                x += w;
                flat += 1;
            }
            super::Seg::SizeDots { values, .. } => {
                for ci in 0..values.len() {
                    out.push(SegCell {
                        rect: Rect::new(x, row.y, sdot_w, h),
                        seg: si,
                        cell: Some(ci),
                        flat,
                    });
                    x += sdot_w;
                    flat += 1;
                }
            }
            super::Seg::Palette { colors, .. } => {
                let (cur_side, lead_pad, mid_gap, trail_pad, sw, sw_gap, cols) =
                    palette_metrics(h, colors.len());
                // Cell 0: large Current Color preview swatch (24×24) with rainbow corner indicator.
                let top_y = row.y + (h - cur_side) / 2;
                out.push(SegCell {
                    rect: Rect::new(x + lead_pad, top_y, cur_side, cur_side),
                    seg: si,
                    cell: Some(0),
                    flat,
                });
                flat += 1;
                let gx = x + lead_pad + cur_side + mid_gap;
                for ci in 0..colors.len() {
                    let r_idx = ci / cols;
                    let c_idx = ci % cols;
                    out.push(SegCell {
                        rect: Rect::new(
                            gx + c_idx as i32 * (sw + sw_gap),
                            top_y + r_idx as i32 * (sw + sw_gap),
                            sw,
                            sw,
                        ),
                        seg: si,
                        cell: Some(1 + ci),
                        flat,
                    });
                    flat += 1;
                }
                x = gx + cols as i32 * sw + (cols.saturating_sub(1)) as i32 * sw_gap + trail_pad;
            }
        }
    }
    out
}

/// Minimum width required by a compact segment row.
pub fn segments_need(segs: &[super::Seg], m: &Metrics) -> i32 {
    let h = m.row;
    let (icon_w, sdot_w, sep_w) = seg_sizes(m, h);
    let flush = m.pad <= 2;
    segs.iter()
        .map(|s| match s {
            super::Seg::Icons { icons, .. } => icons.len() as i32 * icon_w,
            super::Seg::Actions { ids, .. } | super::Seg::Toggles { ids, .. } => ids
                .iter()
                .map(|id| tile_width_for_id(id, icon_w, h, flush))
                .sum(),
            super::Seg::Pills { labels, .. } => labels.iter().map(|l| pill_width(l, m, h)).sum(),
            super::Seg::Dropdown { width_em, .. } => dropdown_width(*width_em, m, h) + 6,
            super::Seg::InlineSlider { .. } => inline_slider_width(m),
            super::Seg::SizeDots { values, .. } => values.len() as i32 * sdot_w,
            super::Seg::Palette { colors, .. } => {
                let (cur_side, lead_pad, mid_gap, trail_pad, sw, sw_gap, cols) =
                    palette_metrics(h, colors.len());
                lead_pad
                    + cur_side
                    + mid_gap
                    + cols as i32 * sw
                    + (cols.saturating_sub(1)) as i32 * sw_gap
                    + trail_pad
            }
            super::Seg::Sep => sep_w,
        })
        .sum::<i32>()
        + 2 * m.pad
}

/// 竖排列表露出的第 `i` 行（不是第 `i` 项：滚动之后要加上露出的第一项）；
/// `row` 是放项目的那一块，见 [`list_body`]。
pub fn list_item(row: Rect, i: usize, m: &Metrics) -> Rect {
    Rect::new(row.x, row.y + m.item * i as i32, row.w, m.item)
}

/// 列表滚动条那一条的宽度。
fn scroll_w(m: &Metrics) -> i32 {
    (m.em / 2).max(6)
}

/// 列表右边的滚动条轨道（贴着行的右缘，与行等高）。
pub fn scroll_track(row: Rect, m: &Metrics) -> Rect {
    let w = scroll_w(m);
    Rect::new(row.right() - w, row.y, w, row.h)
}

/// 带滚动条的列表里，放项目的那一块（行去掉右边的滚动条和一点空隙）。
pub fn list_body(row: Rect, scrollable: bool, m: &Metrics) -> Rect {
    if scrollable {
        Rect::new(row.x, row.y, row.w - scroll_w(m) - m.gap / 2, row.h)
    } else {
        row
    }
}

/// 滚动条的拇指：高度按“露出的行数 / 总项数”算，位置按露出的第一项算。
pub fn scroll_thumb(track: Rect, total: usize, shown: usize, top: usize) -> Rect {
    let total = total.max(1) as i64;
    let h = (i64::from(track.h) * shown as i64 / total)
        .max(i64::from(track.w) * 2)
        .min(i64::from(track.h)) as i32;
    let room = i64::from(track.h - h);
    let range = (total - shown as i64).max(1);
    let y = track.y + (room * top.min(range as usize) as i64 / range) as i32;
    Rect::new(track.x, y, track.w, h)
}

/// 指针在滚动条轨道上的纵向位置 `y` 对应露出的第一项：拇指的中心跟着指针走。
pub fn scroll_top_at(track: Rect, total: usize, shown: usize, y: i32) -> usize {
    let thumb = scroll_thumb(track, total, shown, 0);
    let room = i64::from(track.h - thumb.h).max(1);
    let range = total.saturating_sub(shown) as i64;
    let at = i64::from(y - track.y - thumb.h / 2).clamp(0, room);
    ((at * range + room / 2) / room) as usize
}

/// 复选框：行首的小方块。
pub fn check_box(row: Rect, m: &Metrics) -> Rect {
    let side = (m.em as f32 * 1.15).round() as i32;
    Rect::new(row.x, row.y + (row.h - side) / 2, side, side)
}

/// 一个按钮的宽度：随文字，最窄 5 em。
fn button_width(label: &str, m: &Metrics) -> i32 {
    (text_width(label, m.em) + 2 * m.em).max(5 * m.em)
}

/// 按钮行至少要多宽：每个按钮的宽度加按钮之间的空隙。
pub fn buttons_need(labels: &[&str], m: &Metrics) -> i32 {
    let widths: i32 = labels.iter().map(|l| button_width(l, m)).sum();
    widths + m.gap * labels.len().saturating_sub(1) as i32
}

/// 按钮行：按钮靠右排，宽度随文字，最窄 5 em。
pub fn button_rects(row: Rect, labels: &[&str], m: &Metrics) -> Vec<Rect> {
    let y = row.y + m.gap / 2;
    let mut x = row.right();
    let mut rects: Vec<Rect> = labels
        .iter()
        .rev()
        .map(|l| {
            let w = button_width(l, m);
            x -= w;
            let r = Rect::new(x, y, w, m.button_h);
            x -= m.gap;
            r
        })
        .collect();
    rects.reverse();
    rects
}

/// 进度条：标签右边的一条。
pub fn progress_bar(row: Rect, m: &Metrics) -> Rect {
    let x = row.x + m.label_w;
    let h = (m.em / 2).max(4);
    Rect::new(x, row.y + (row.h - h) / 2, (row.right() - x).max(0), h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_is_half_open() {
        let r = Rect::new(10, 20, 30, 40);
        assert!(r.contains(10, 20) && r.contains(39, 59));
        assert!(!r.contains(40, 20) && !r.contains(10, 60) && !r.contains(9, 20));
        assert_eq!(r.offset(5, -5), Rect::new(15, 15, 30, 40));
        assert_eq!((r.right(), r.bottom()), (40, 60));
    }

    #[test]
    fn metrics_scale_with_em_and_survive_tiny_values() {
        let (a, b) = (Metrics::new(14), Metrics::new(28));
        assert_eq!(b.panel_w, 2 * a.panel_w);
        assert!(b.row >= 2 * a.row - 1 && b.row <= 2 * a.row + 1);
        assert!(a.content_w() > a.label_w + a.value_w, "滑块的轨道要有地方");
        let tiny = Metrics::new(0);
        assert!(tiny.em >= 8 && tiny.row > 0 && tiny.panel_w > 0);
    }

    #[test]
    fn text_width_counts_cjk_as_full_em() {
        assert_eq!(text_width("取消", 14), 28);
        assert_eq!(text_width("OK", 14), 16);
        assert_eq!(text_width("", 14), 0);
    }

    /// `wrapped` 量字宽的办法：中日韩 100，其余 56（一个字号按 100 算）。
    fn width_of(line: &str) -> i32 {
        line.chars()
            .map(|c| if c.is_ascii() { 56 } else { 100 })
            .sum()
    }

    #[test]
    fn wrapped_text_stays_within_the_width_and_loses_nothing() {
        let text = "Windows 没有装可用的识别语言：请先在系统设置里添加，然后重新识别 English (United States)";
        for width in [8.0f32, 12.0, 24.0] {
            let lines = wrapped(text, width);
            for line in lines.lines() {
                assert!(width_of(line) <= (width * 100.0) as i32, "{width}：{line}");
            }
            // 折行只动空白：去掉空白与换行之后和原文一样
            let squeeze = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
            assert_eq!(squeeze(&lines), squeeze(text), "{width}");
        }
        // 够短就原样
        assert_eq!(wrapped("没有识别出文字", 24.0), "没有识别出文字");
        assert_eq!(wrapped("", 24.0), "");
    }

    #[test]
    fn wrapped_text_breaks_at_spaces_and_between_chinese_characters() {
        // 英文在空格处断开，词不会被劈开
        assert_eq!(wrapped("alpha beta gamma", 5.0), "alpha\nbeta\ngamma");
        // 中文在字间断开：每行 4 个字
        assert_eq!(wrapped("一二三四五六七八九", 4.0), "一二三四\n五六七八\n九");
        // 原有的换行保留
        assert_eq!(wrapped("第一行\n第二行", 24.0), "第一行\n第二行");
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_list_goes_on_one_line_when_it_fits_and_never_splits_an_item() {
        let keys = names(&["滚轮向上", "+", "=", "Ctrl+滚轮向上"]);
        assert_eq!(
            listed("按键：", &keys, "、", 20.0, 2),
            ["按键：滚轮向上、+、=、Ctrl+滚轮向上"]
        );
        // 放不下就换行：行末留着隔开用的“、”，下一行从条目开始，条目不被劈开
        let rows = listed("按键：", &keys, "、", 8.0, 3);
        assert_eq!(rows, ["按键：滚轮向上、", "+、=、", "Ctrl+滚轮向上"]);
        // 英文的隔开是“, ”：行末不留空格
        let keys = names(&["Wheel up", "Ctrl+Wheel up", "+"]);
        assert_eq!(
            listed("Keys: ", &keys, ", ", 14.0, 3),
            ["Keys: Wheel up,", "Ctrl+Wheel up, +"]
        );
        // 没有条目：只有行首
        assert_eq!(listed("按键：", &[], "、", 9.0, 2), ["按键："]);
    }

    #[test]
    fn a_list_that_runs_out_of_lines_ends_with_an_ellipsis_and_no_dangling_separator() {
        let keys: Vec<String> = (1..=9).map(|n| format!("Alt+{n}")).collect();
        let rows = listed("", &keys, "、", 8.0, 2);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(
            rows[1].ends_with('…') && !rows[1].ends_with("、…"),
            "{rows:?}"
        );
        assert!(rows[0].ends_with('、'), "{rows:?}");
        // 每一行都放得下，面板不会再折一遍
        for row in &rows {
            assert!(fits(row, 8.0), "{row}");
        }
        // 第一个条目再长也留着，不拆
        let long = names(&["Ctrl+Alt+Shift+Win+PageDown", "x"]);
        assert_eq!(
            listed("", &long, "、", 4.0, 1),
            ["Ctrl+Alt+Shift+Win+PageDown…"]
        );
    }

    #[test]
    fn fits_measures_with_the_margin_the_panel_uses() {
        // 中日韩 100，其余 58：十个字母 5.8 个字号
        assert!(fits("abcdefghij", 5.8) && !fits("abcdefghij", 5.7));
        assert!(fits("一二三", 3.0) && !fits("一二三四", 3.0));
        assert!(fits("", 0.0));
    }

    #[test]
    fn text_lines_keeps_what_fits_and_folds_what_does_not() {
        let em = 14;
        let width = 22 * em;
        // 装得下的原样：一段一行，段与段之间的空行也留着
        assert_eq!(text_lines("一句话", width, em), ["一句话"]);
        assert_eq!(text_lines("a\n\nb", width, em), ["a", "", "b"]);
        assert!(
            text_lines("", width, em).is_empty(),
            "什么都没有就是零行，行高另算一行"
        );
        // 中文：22 个字刚好一行，多一个就折
        assert_eq!(text_lines(&"字".repeat(22), width, em).len(), 1);
        assert_eq!(text_lines(&"字".repeat(23), width, em).len(), 2);
        // 英文在空格处折，词不劈开，每一行都放得下
        let text = "Drag on the image to select text, double-click a word or triple-click a line";
        let lines = text_lines(text, width, em);
        assert!(lines.len() >= 2, "{lines:?}");
        for line in &lines {
            assert!(text_width(line, em) <= width, "{line}");
        }
        assert_eq!(lines.join(" "), text, "折行只动空白");
        // 分段：每一段自己折，段数不变
        let paragraphs = text_paragraphs("one two three four five six seven\nshort", 8 * em, em);
        assert_eq!(paragraphs.len(), 2);
        assert!(paragraphs[0].len() >= 2 && paragraphs[1] == ["short"]);
        assert_eq!(
            text_lines("one two three four five six seven\nshort", 8 * em, em).len(),
            paragraphs.concat().len()
        );
    }

    #[test]
    fn a_wider_label_column_grows_to_fit_but_never_past_its_cap() {
        let mut m = Metrics::new(14);
        let base = m.label_w;
        m.fit_labels(text_width("宽度", m.em));
        assert_eq!(m.label_w, base, "放得下的不动");
        m.fit_labels(base + 10);
        assert_eq!(m.label_w, base + 10 + m.em * 6 / 10);
        assert!(m.label_room() >= base + 10, "标签放得进，还留着空隙");
        m.fit_labels(10_000);
        assert_eq!(m.label_w, (m.em as f32 * LABEL_MAX_EM).round() as i32);
        // 紧凑排布也一样
        let mut c = Metrics::compact(14);
        let base = c.label_w;
        c.fit_labels(3);
        assert_eq!(c.label_w, base);
    }

    #[test]
    fn a_row_exactly_as_wide_as_the_options_need_gives_every_cell_room_for_its_text() {
        let options = ["Transparent", "White", "Black", "Gray", "Edge"];
        for em in [10u32, 14, 21, 28] {
            let m = Metrics::new(em);
            for labelled in [false, true] {
                let need = choice_need(labelled, &options, &m);
                let row = Rect::new(0, 0, need, m.row);
                let cells = choice_cells(row, labelled, &options, &m);
                for (cell, name) in cells.iter().zip(options) {
                    // 画的时候文字最宽是格子宽度减半个字；取整的误差最多一两像素
                    assert!(
                        text_width(name, m.em) <= cell.w - m.em / 2 + 2,
                        "字号 {em}：{name} 的格子只有 {} 像素",
                        cell.w
                    );
                }
            }
        }
        // 没有标签的一行，比有标签的少一个标签列
        let m = Metrics::new(14);
        assert_eq!(
            choice_need(true, &options, &m) - choice_need(false, &options, &m),
            m.label_w
        );
    }

    #[test]
    fn a_row_of_buttons_needs_the_buttons_and_the_gaps_between_them() {
        let m = Metrics::new(14);
        let labels = ["OK", "Cancel", "Restore all defaults"];
        let row = Rect::new(0, 0, buttons_need(&labels, &m), m.button_h);
        let rects = button_rects(row, &labels, &m);
        assert_eq!(rects[0].x, row.x, "刚好铺满，最左的按钮贴着行首");
        assert_eq!(rects[2].right(), row.right());
        assert_eq!(buttons_need(&[], &m), 0);
    }

    fn inside(inner: Rect, outer: Rect) -> bool {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom()
    }

    #[test]
    fn control_geometry_stays_inside_its_row_at_any_scale() {
        for em in [10u32, 14, 21, 28, 42] {
            let m = Metrics::new(em);
            let row = Rect::new(100, 50, m.content_w(), m.row);

            let (label, track, value) = slider_parts(row, &m);
            assert!(inside(label, row) && inside(track, row) && inside(value, row));
            assert!(
                label.right() <= track.x && track.right() <= value.x,
                "三块不重叠"
            );
            let (lo, hi) = slider_span(track, &m);
            assert!(lo < hi && lo >= track.x && hi <= track.right(), "em {em}");

            let b = number_box(row, &m);
            assert!(inside(b, row) && b.w > 0);

            let t = input_box(row, &m);
            assert!(inside(t, row) && t.w > 4 * m.em, "文字框要有地方打字");
            assert_eq!(t.right(), row.right(), "一直铺到行尾");
            assert_eq!(t.x, row.x + m.label_w, "紧挨着标签");
            assert_eq!(t.h, b.h, "与数字框一样高");

            for n in [1usize, 2, 4, 7] {
                let options: Vec<String> = (0..n).map(|i| "x".repeat(1 + 2 * i)).collect();
                for labelled in [false, true] {
                    let cells = choice_cells(row, labelled, &options, &m);
                    assert_eq!(cells.len(), n);
                    assert!(cells.iter().all(|c| inside(*c, row) && c.w > 0));
                    assert!(cells.windows(2).all(|w| w[0].right() <= w[1].x));
                    // 整行被铺满，没有零头漏出
                    let left = if labelled { row.x + m.label_w } else { row.x };
                    assert_eq!(cells[0].x, left);
                    assert_eq!(cells[n - 1].right(), row.right());
                }
            }

            let cb = check_box(row, &m);
            assert!(inside(cb, row) && cb.w == cb.h);

            let brow = Rect::new(100, 50, m.content_w(), m.button_h + m.gap / 2);
            let bs = button_rects(brow, &["应用", "取消", "Reset"], &m);
            assert_eq!(bs.len(), 3);
            assert!(bs.iter().all(|b| inside(*b, brow) && b.w >= 5 * m.em));
            assert!(
                bs.windows(2).all(|w| w[0].right() < w[1].x),
                "按钮之间留有空隙"
            );
            assert_eq!(bs[2].right(), brow.right(), "靠右排");

            let bar = progress_bar(row, &m);
            assert!(inside(bar, row) && bar.w > 0);
        }
    }

    #[test]
    fn longer_choice_labels_get_wider_cells() {
        let m = Metrics::new(14);
        let row = Rect::new(0, 0, m.content_w(), m.row);
        let cells = choice_cells(row, true, &["最近邻", "双线性", "双三次", "Lanczos"], &m);
        assert_eq!(cells.len(), 4);
        // 三个汉字一样宽；“Lanczos” 的 7 个字母比 3 个汉字窄，但留白一样，格子不该更窄
        assert!((cells[0].w - cells[1].w).abs() <= 1 && (cells[1].w - cells[2].w).abs() <= 1);
        let label = |w: i32| text_width("Lanczos", m.em) <= w - m.em / 2;
        assert!(label(cells[3].w), "最长的标签放得下：{:?}", cells[3]);
        // 极端：一个很长的选项挤占更多地方
        let skew = choice_cells(row, false, &["a", "a very long option name"], &m);
        assert!(skew[1].w > skew[0].w * 3);
    }

    #[test]
    fn list_items_stack_without_gaps() {
        let m = Metrics::new(14);
        let row = Rect::new(0, 0, 200, m.item * 3);
        let items: Vec<_> = (0..3).map(|i| list_item(row, i, &m)).collect();
        assert_eq!(items[0].y, 0);
        assert_eq!(items[1].y, m.item);
        assert_eq!(items[2].bottom(), row.bottom());
    }

    #[test]
    fn the_list_body_leaves_room_for_a_scroll_bar_only_when_there_is_one() {
        let m = Metrics::new(14);
        let row = Rect::new(10, 20, 300, m.item * 7);
        assert_eq!(list_body(row, false, &m), row);
        let body = list_body(row, true, &m);
        let track = scroll_track(row, &m);
        assert_eq!((body.x, body.y, body.h), (row.x, row.y, row.h));
        assert!(body.right() < track.x, "项目与滚动条之间留一点空");
        assert_eq!(track.right(), row.right(), "滚动条贴着行的右缘");
        assert_eq!((track.y, track.h), (row.y, row.h));
    }

    #[test]
    fn the_scroll_thumb_stays_on_its_track_and_shrinks_as_the_list_grows() {
        for em in [10u32, 14, 28] {
            let m = Metrics::new(em);
            let track = scroll_track(Rect::new(10, 20, 300, m.item * 7), &m);
            for (total, shown) in [(8usize, 7usize), (20, 7), (58, 7), (500, 7)] {
                let range = total - shown;
                let mut last = track.y;
                for top in 0..=range {
                    let t = scroll_thumb(track, total, shown, top);
                    assert!(inside(t, track), "em {em}: {total} 项第 {top} 项：{t:?}");
                    assert!(t.y >= last, "往下滚，拇指只会往下");
                    assert!(t.h >= track.w * 2, "再长的列表也留一个抓得住的高度");
                    last = t.y;
                }
                assert_eq!(scroll_thumb(track, total, shown, 0).y, track.y);
                assert_eq!(
                    scroll_thumb(track, total, shown, range).bottom(),
                    track.bottom(),
                    "滚到底，拇指贴着轨道的底"
                );
            }
            let few = scroll_thumb(track, 8, 7, 0);
            let many = scroll_thumb(track, 200, 7, 0);
            assert!(few.h > many.h);
            // 滚过头也不出轨道
            assert!(inside(scroll_thumb(track, 20, 7, 999), track));
        }
    }

    #[test]
    fn pressing_the_track_is_the_inverse_of_where_the_thumb_sits() {
        let m = Metrics::new(14);
        let track = scroll_track(Rect::new(0, 0, 300, m.item * 7), &m);
        for (total, shown) in [(8usize, 7usize), (20, 7), (58, 7)] {
            let range = total - shown;
            // 拇指停在第 top 项时按它的中心，露出的第一项还是 top
            for top in 0..=range {
                let thumb = scroll_thumb(track, total, shown, top);
                let y = thumb.y + thumb.h / 2;
                assert_eq!(
                    scroll_top_at(track, total, shown, y),
                    top,
                    "{total} 项第 {top} 项"
                );
            }
            // 轨道之外按也不越界
            assert_eq!(scroll_top_at(track, total, shown, track.y - 500), 0);
            assert_eq!(
                scroll_top_at(track, total, shown, track.bottom() + 500),
                range
            );
        }
        // 没有可滚的：怎么按都是 0
        assert_eq!(scroll_top_at(track, 5, 7, 40), 0);
    }
}
