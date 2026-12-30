//! 把字段排进窗口：面板的宽度与字号、平常浮在窗口里的排布与铺满窗口的停靠布局、
//! 以及“面板在哪、至少要多大窗口”这类查询。

use super::*;

impl Form {
    /// 面板宽 `em_units` 个字号（默认见 [`layout::PANEL_EM`]）：内容多的面板要放宽些。
    pub fn set_width(&mut self, em_units: f32) {
        self.width_em = em_units;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 紧凑排布：字小一成，行距与留白收紧（见 [`Metrics::compact`]）。内容多的面板用它。
    /// 宽度（[`Form::set_width`]）按紧凑之后的字号算。
    pub fn set_compact(&mut self, on: bool) {
        self.compact = on;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// Snipaste-style zero-padding flush toolbar strip layout (34px full-height tiles,
    /// 2px divider seam between Row 1 and Row 2).
    pub fn set_strip(&mut self, on: bool) {
        self.strip = on;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    pub fn is_strip(&self) -> bool {
        self.strip
    }

    pub fn is_docked(&self) -> bool {
        self.dock.is_some()
    }

    /// 没拖动过的面板默认摆在窗口正中（`true`），还是靠右、上下居中（`false`，
    /// 要对着图调的面板这样摆，图才露在旁边）。
    pub fn set_centered(&mut self, on: bool) {
        self.centered = on;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 把面板钉在窗口里 `column` 那一列上（`None` 是放开，回到浮在窗口里的样子）：面板贴着这一列的
    /// 上沿、左右各留一份边距，标题栏不再是拖动的把手。编辑视图里对着图改的面板这样排在窗口右边，
    /// 不盖在图上。列宽按 [`Form::column_width`] 留，窗口不够高时由调用方撑大窗口
    /// （最矮多少见 [`Form::min_window`]）。
    pub fn set_column(&mut self, column: Option<Rect>) {
        if self.column == column {
            return;
        }
        self.column = column;
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 面板钉在一列上时，这一列要多宽：面板的宽度加两边的边距。字号 `em` 下的值，
    /// 不用先排布过——窗口留多宽的边要在排布之前就知道。
    pub fn column_width(&self, em: u32) -> i32 {
        let m = self.sized(em);
        m.panel_w + 2 * m.margin
    }

    /// 字号 `em` 下排布这个面板用的各项尺寸。标签列与面板的宽度随内容撑开：英文的标签与选项比中文
    /// 长得多，固定的宽度放不下；原来放得下的（中文）宽度一点不变。
    fn sized(&self, em: u32) -> Metrics {
        let mut m = if self.strip && self.dock.is_some() {
            Metrics::strip(em)
        } else if self.compact {
            Metrics::compact(em)
        } else {
            Metrics::new(em)
        };
        let widest = self
            .fields
            .iter()
            .map(|f| label_width(f, m.em))
            .max()
            .unwrap_or(0);
        m.fit_labels(widest);
        m.panel_w = self.min_width(&m).max(self.needed_width(&m) + 2 * m.pad);
        m
    }

    /// 面板的最小宽度（[`Form::set_width`]）。
    fn min_width(&self, m: &Metrics) -> i32 {
        if self.strip && self.dock.is_some() {
            return 0;
        }
        (m.em as f32 * self.width_em).round() as i32
    }

    /// 字段里标签与控件、选项与按钮挤在一行的那几种，一行至少要多宽才放得下；
    /// 不超过 [`layout::PANEL_MAX_EM`]。
    fn needed_width(&self, m: &Metrics) -> i32 {
        let cap = (m.em as f32 * layout::PANEL_MAX_EM).round() as i32 - 2 * m.pad;
        let seg_cap = (m.em as f32 * 64.0).round() as i32 - 2 * m.pad;
        self.fields
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.hidden.contains(i))
            .map(|(_, f)| match f {
                Field::Choice(c) => {
                    layout::choice_need(!c.label.is_empty(), &c.options, m).min(cap)
                }
                Field::Segments(s) => (layout::segments_need(&s.segs, m) - 2 * m.pad).min(seg_cap),
                Field::Buttons(bs) => {
                    let labels: Vec<&str> = bs.iter().map(|b| b.label.as_str()).collect();
                    layout::buttons_need(&labels, m).min(cap)
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    /// 说明文字换了、行数跟着变之后，按上一次的窗口与字号重排（文字的行数决定那一行有多高；
    /// [`Form::set_text`] 只换字，不重排）。
    pub fn relayout(&mut self) {
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 第 `i` 个字段排布时占多高：隐藏的不占，预留了行数的（[`Form::reserve_lines`]）至少占那么高。
    fn height_of(&self, i: usize, field: &Field, m: &Metrics, width: i32) -> i32 {
        if self.hidden.contains(&i) {
            return 0;
        }
        let natural = row_height(field, m, width);
        match self.reserved.iter().find(|(k, _)| *k == i) {
            Some(&(_, lines)) => natural.max(m.line * lines as i32),
            None => natural,
        }
    }

    /// 按窗口大小与字号重新排布。窗口比面板小就贴着左上角，由调用方决定要不要撑大窗口。
    pub fn layout(&mut self, win_w: i32, win_h: i32, em: u32) {
        self.last_layout = (win_w, win_h, em);
        self.m = self.sized(em);
        if let Some(side_em) = self.dock {
            self.layout_docked(win_w, win_h, side_em);
            return;
        }
        let m = self.m;
        let heights: Vec<i32> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| self.height_of(i, f, &m, m.content_w()))
            .collect();
        let h = m.title_h + heights.iter().sum::<i32>() + m.pad;
        let w = m.panel_w;
        let home_x = if self.centered {
            (win_w - w) / 2
        } else {
            win_w - w - m.margin
        };
        let (x, y) = match self.column {
            Some(col) => (col.x + m.margin, col.y + m.margin),
            None => self.moved.unwrap_or((home_x, (win_h - h) / 2)),
        };
        let x = x.clamp(0, (win_w - w).max(0));
        let y = y.clamp(0, (win_h - h).max(0));
        self.panel = Rect::new(x, y, w, h);
        let mut at = y + m.title_h;
        self.rows = heights
            .iter()
            .map(|&rh| {
                let r = Rect::new(x + m.pad, at, m.content_w(), rh);
                at += rh;
                r
            })
            .collect();
    }

    /// 铺满窗口的停靠布局：面板就是整个窗口，没有标题栏、不能拖动；字段按 [`Slot`] 分在顶栏、侧栏、
    /// 正文与正文底部的按钮条四块（见 [`Form::set_slot`]），顶栏通栏，侧栏宽 `side_em` 个字号，
    /// 正文与按钮条占其余的宽度；跟着窗口伸缩的列表（[`Field::with_flex`]）把各栏剩下的高度占满。
    /// [`Form::set_width`] 在这里指的是正文至少要多宽。窗口至少多大见 [`Form::min_window`]。
    pub fn set_dock(&mut self, side_em: f32) {
        self.dock = Some(side_em);
        self.relayout();
    }

    /// Return from the whole-window dock layout to an ordinary floating panel. Tool
    /// panels use the dock layout only while their system window is just a frame around
    /// the form; when the edit view embeds them again, its column supplies the chrome.
    pub fn clear_dock(&mut self) {
        if self.dock.take().is_some() {
            self.relayout();
        }
    }

    /// 停靠布局里把第 `i` 个字段放到 `slot` 那一块。
    pub fn set_slot(&mut self, i: usize, slot: Slot) {
        if self.slots.len() <= i {
            self.slots.resize(i + 1, Slot::Body);
        }
        self.slots[i] = slot;
        self.relayout();
    }

    /// 第 `i` 个字段放在停靠布局的哪一块（没记的在正文）。
    pub fn slot_of(&self, i: usize) -> Slot {
        self.slots.get(i).copied().unwrap_or_default()
    }

    /// 现在有多少个字段。
    pub fn field_count(&self) -> usize {
        self.fields.len()
    }

    /// 停靠布局的排布：算出各栏的位置，并把伸缩的列表撑到刚好占满各栏。
    fn layout_docked(&mut self, win_w: i32, win_h: i32, side_em: f32) {
        self.m.panel_w = win_w;
        // 没有标题栏：也就没有可拖动的把手
        self.m.title_h = 0;
        let m = self.m;
        let n = self.fields.len();
        let slots: Vec<Slot> = (0..n).map(|i| self.slot_of(i)).collect();
        let column = |slot: Slot| -> Vec<usize> { (0..n).filter(|&i| slots[i] == slot).collect() };
        let (top, side, body, foot) = (
            column(Slot::Top),
            column(Slot::Side),
            column(Slot::Body),
            column(Slot::Foot),
        );
        // 伸缩的列表先按最少的行数算，各栏最矮要多高由此而来（上一次露出几行先记下，见 `stretch`）
        let was: Vec<usize> = self
            .fields
            .iter()
            .map(|f| match f {
                Field::List(l) => l.rows,
                _ => 0,
            })
            .collect();
        for f in &mut self.fields {
            if let Field::List(l) = f {
                if l.flex > 0 {
                    l.rows = l.flex;
                }
            }
        }
        let side_w = if side.is_empty() {
            0
        } else {
            (side_em * m.em as f32).round() as i32
        };
        let body_x = if side.is_empty() {
            m.pad
        } else {
            m.pad + side_w + m.pad
        };
        let body_w = (win_w - body_x - m.pad).max(0);
        // 说明文字按所在那一栏的宽度折行，各栏宽度不同，行高也就要分栏算
        let width_of = |i: usize| match slots[i] {
            Slot::Top => (win_w - 2 * m.pad).max(0),
            Slot::Side => side_w,
            Slot::Body | Slot::Foot => body_w,
        };
        let mut heights: Vec<i32> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| self.height_of(i, f, &m, width_of(i)))
            .collect();
        let total =
            |idx: &[usize], heights: &[i32]| -> i32 { idx.iter().map(|&i| heights[i]).sum() };

        let top_h = total(&top, &heights);
        let below_top = m.pad + top_h + if top.is_empty() { 0 } else { m.gap };
        let spare = (win_h - m.pad - below_top).max(0);
        // 底部的按钮条占的高度从正文能伸缩的高度里扣掉
        let foot_h = total(&foot, &heights);
        let body_spare = spare.saturating_sub(foot_h);
        let body_min_w = self.min_width(&m).max(self.needed_width(&m));
        let side_min = total(&side, &heights);
        let body_min = total(&body, &heights) + foot_h;
        self.dock_min = (
            body_x + body_min_w + m.pad,
            below_top + side_min.max(body_min) + m.pad,
        );
        stretch(&mut self.fields, &mut heights, &side, spare, &m, &was);
        stretch(&mut self.fields, &mut heights, &body, body_spare, &m, &was);
        // 按钮条贴着窗口下缘；窗口矮得不够放时顺着正文往下排，不压在它上面
        let body_end = below_top + total(&body, &heights);
        let foot_y = (win_h - m.pad - foot_h).max(body_end);

        self.rows = vec![Rect::default(); n];
        let mut stack = |idx: &[usize], x: i32, y: i32, w: i32| {
            let mut at = y;
            for &i in idx {
                self.rows[i] = Rect::new(x, at, w, heights[i]);
                at += heights[i];
            }
        };
        stack(&top, m.pad, m.pad, (win_w - 2 * m.pad).max(0));
        stack(&side, m.pad, below_top, side_w);
        stack(&body, body_x, below_top, body_w);
        stack(&foot, body_x, foot_y, body_w);
        self.panel = Rect::new(0, 0, win_w, win_h);
        // 侧栏的底一直铺到窗口下缘，右边留出一半的空隙放分隔线
        self.side_back = (!side.is_empty())
            .then(|| Rect::new(0, below_top - m.pad / 2, m.pad + side_w + m.pad / 2, win_h));
        self.top_rule = (!top.is_empty()).then_some(m.pad + top_h + m.gap / 2);
    }

    /// 面板占的位置（只有测试要核对）。
    pub fn rect(&self) -> Rect {
        self.panel
    }

    /// Rectangle of field `i` from the last layout (zero rect if out of bounds).
    pub fn field_rect(&self, i: usize) -> Rect {
        self.rows.get(i).copied().unwrap_or_default()
    }

    /// 窗口至少要这么大才放得下面板（含四周的空隙）。
    /// 停靠布局里是伸缩的列表只留最少行数时，各栏放得下的最小窗口。
    pub fn min_window(&self) -> (i32, i32) {
        if self.dock.is_some() {
            return self.dock_min;
        }
        (
            self.panel.w + 2 * self.m.margin,
            self.panel.h + 2 * self.m.margin,
        )
    }

    /// 面板贴着窗口一侧时占的宽度（面板加一边的留白）：窗口比图宽出两倍这么多，居中的图就不会被面板盖住。
    pub fn beside_width(&self) -> i32 {
        self.panel.w + self.m.margin
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.panel.contains(x, y)
    }

    /// 鼠标正按着东西（滑块、按钮、拖动面板、在文字框里选字）：此时指针移出面板也该继续交给表单。
    pub fn captures_mouse(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn title_rect(&self) -> Rect {
        Rect::new(self.panel.x, self.panel.y, self.panel.w, self.m.title_h)
    }
}

/// 停靠布局里，在 `idx` 这一栏中把伸缩的列表撑到占满栏高 `spare`：别的字段占完之后剩下的地方
/// 平分给伸缩的列表，每个至少露出它最少的行数；不满一行的零头留在栏底。
/// `was` 是各字段上一次排布时露出几行（按字段序号）：行数变了（窗口高度变了）才把选中项拉回视野。
/// 每次重绘都要重新排布，要是每次都拉，滚轮、拖滚动条滚到别处，下一帧就被拉回选中项那里，
/// 列表也就滚不动了。
fn stretch(
    fields: &mut [Field],
    heights: &mut [i32],
    idx: &[usize],
    spare: i32,
    m: &Metrics,
    was: &[usize],
) {
    let flexible: Vec<usize> = idx
        .iter()
        .copied()
        .filter(|&i| matches!(&fields[i], Field::List(l) if l.flex > 0))
        .collect();
    if flexible.is_empty() {
        return;
    }
    let fixed: i32 = idx
        .iter()
        .filter(|i| !flexible.contains(i))
        .map(|&i| heights[i])
        .sum();
    let each = (spare - fixed).max(0) / flexible.len() as i32;
    for i in flexible {
        let Field::List(l) = &mut fields[i] else {
            continue;
        };
        l.rows = ((each / m.item.max(1)) as usize).max(l.flex);
        if was.get(i) != Some(&l.rows) {
            l.reveal();
        }
        heights[i] = m.item * l.rows as i32;
    }
}

/// 字段行首标签的宽度（估算，没有标签的字段是 0）。进度条的标签不算：它只在转换时才有，
/// 算进去标签列会在转换开始与结束时跳一下。
fn label_width(f: &Field, em: i32) -> i32 {
    let label = match f {
        Field::Slider(s) => s.label,
        Field::Number(n) => n.label,
        Field::Input(t) => t.label,
        Field::Choice(c) => c.label,
        _ => return 0,
    };
    layout::text_width(label, em)
}

/// 一个字段占多高。`width` 是它所在那一栏放字的宽度：说明文字太长要折行，行数由它定。
fn row_height(f: &Field, m: &Metrics, width: i32) -> i32 {
    match f {
        Field::Text(s) | Field::Lead(s) => {
            m.line * layout::text_lines(s, width, m.em).len().max(1) as i32
        }
        Field::Gap => m.gap,
        Field::Rule => m.gap * 2,
        Field::Slider(_)
        | Field::Number(_)
        | Field::Input(_)
        | Field::Choice(_)
        | Field::Check(_)
        | Field::Progress(_)
        | Field::Segments(_) => m.row,
        Field::List(l) => m.item * l.shown() as i32,
        Field::Buttons(_) => m.button_h + m.gap / 2 + m.gap,
    }
}
