//! 表单的取值与改值：工具读各字段现在的值、改字段的内容与状态（启用、隐藏、预留行数……）都从这里走。

use super::*;

impl Form {
    /// 第 `i` 个字段这次排布占的位置（没排过、或没有这个字段，是全零的矩形）。
    pub fn row_rect(&self, i: usize) -> Rect {
        self.rows.get(i).copied().unwrap_or_default()
    }

    pub fn slider(&self, i: usize) -> f64 {
        match self.fields.get(i) {
            Some(Field::Slider(s)) => s.value,
            _ => 0.0,
        }
    }

    pub fn number(&self, i: usize) -> i64 {
        match self.fields.get(i) {
            Some(Field::Number(n)) => n.value,
            _ => 0,
        }
    }

    /// 第 `i` 个字段是紧凑横条时借出来（工具条读格子状态用）。
    pub fn segments(&self, i: usize) -> Option<&crate::form::Segments> {
        match self.fields.get(i) {
            Some(Field::Segments(s)) => Some(s),
            _ => None,
        }
    }

    /// Anchor rectangle (in form/window coordinates) and tooltip label for the
    /// currently hovered compact segment cell, if any (#84).
    pub fn hover_tip(&self) -> Option<(Rect, String)> {
        let f = self.hover?;
        if self.hidden.contains(&f.field) || self.off.contains(&f.field) {
            return None;
        }
        let Field::Segments(s) = self.fields.get(f.field)? else {
            return None;
        };
        let row = *self.rows.get(f.field)?;
        let cells = layout::segments_cells(row, &s.segs, &self.m);
        let cell = cells
            .iter()
            .find(|c| c.cell.is_some() && c.flat == f.sub)?
            .rect;
        let label = s.cell_name(f.sub);
        if label.is_empty() {
            return None;
        }
        Some((cell, label))
    }

    /// Exact bounding rectangle (in form/window coordinates) of the segment cell
    /// matching action/dropdown `id`, used to anchor floating visual popups right
    /// below the clicked toolbar button.
    pub fn cell_rect_by_id(&self, id: &str) -> Option<Rect> {
        for (i, field) in self.fields.iter().enumerate() {
            if self.hidden.contains(&i) {
                continue;
            }
            let Field::Segments(s) = field else {
                continue;
            };
            let row = *self.rows.get(i)?;
            let cells = layout::segments_cells(row, &s.segs, &self.m);
            for c in cells {
                if c.cell.is_some() && s.action_id(c.flat) == Some(id) {
                    return Some(c.rect);
                }
            }
        }
        None
    }

    /// Action/dropdown id of the segment cell at window coordinate `(x, y)`, if any.
    pub fn action_id_at(&self, x: i32, y: i32) -> Option<&'static str> {
        let (field, flat) = self.part_at(x, y)?;
        let Field::Segments(s) = self.fields.get(field)? else {
            return None;
        };
        s.action_id(flat)
    }

    pub fn selected(&self, i: usize) -> usize {
        match self.fields.get(i) {
            Some(Field::Choice(c)) => c.selected,
            Some(Field::List(l)) => l.selected,
            _ => 0,
        }
    }

    pub fn checked(&self, i: usize) -> bool {
        matches!(self.fields.get(i), Some(Field::Check(c)) if c.on)
    }

    /// 文字框里现在的文字。
    pub fn input(&self, i: usize) -> &str {
        match self.fields.get(i) {
            Some(Field::Input(t)) => t.text(),
            _ => "",
        }
    }

    /// Replace the whole content of input `i` and report the change if it differed.
    pub fn set_input(&mut self, i: usize, text: &str) -> Event {
        if let Some(Field::Input(t)) = self.fields.get_mut(i) {
            t.select_all();
            let cleared = t.backspace();
            let inserted = t.insert(text);
            if cleared || inserted {
                return Event::Changed(i);
            }
        }
        Event::None
    }

    pub fn set_slider(&mut self, i: usize, v: f64) {
        if let Some(Field::Slider(s)) = self.fields.get_mut(i) {
            s.value = s.snap(v);
        }
    }

    pub fn set_number(&mut self, i: usize, v: i64) {
        if let Some(Field::Number(n)) = self.fields.get_mut(i) {
            n.value = v.clamp(n.min, n.max);
            n.edit = None;
        }
    }

    pub fn set_selected(&mut self, i: usize, k: usize) {
        match self.fields.get_mut(i) {
            Some(Field::Choice(c)) => c.selected = k.min(c.options.len().saturating_sub(1)),
            Some(Field::List(l)) => {
                l.selected = l.nearest(k);
                l.reveal();
            }
            _ => {}
        }
    }

    /// 换掉列表的内容（比如某一项右边的补充文字变了）：选中项与露出的位置尽量不动
    /// （选中项落在标题行上，就挪到最近的一项）。
    pub fn set_items(&mut self, i: usize, items: Vec<Item>) {
        let Some(Field::List(l)) = self.fields.get_mut(i) else {
            return;
        };
        l.selected = l.selected.min(items.len().saturating_sub(1));
        l.items = items;
        l.selected = l.nearest(l.selected);
        l.reveal();
        // 项目数变了，列表占的行数可能跟着变，面板的高度也就变了
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    /// 键盘焦点所在的字段。
    pub fn focused(&self) -> Option<usize> {
        self.focus.map(|f| f.field)
    }

    /// 键盘焦点正落在哪个按钮上（按钮的编号）；不在按钮上是 `None`。
    pub fn focused_button(&self) -> Option<&'static str> {
        let f = self.focus?;
        match self.fields.get(f.field)? {
            Field::Buttons(bs) => bs.get(f.sub).map(|b| b.id),
            _ => None,
        }
    }

    /// 把键盘焦点放到第 `i` 个字段上（换了一套内容之后接着在原来的地方操作）；
    /// 它不是个能停的地方（说明文字、停用的字段）就不动。
    pub fn focus_on(&mut self, i: usize) {
        if let Some(stop) = self.stops().into_iter().find(|f| f.field == i) {
            self.focus = Some(stop);
        }
    }

    /// Move the keyboard focus to the exact stop `(field, sub)` — the accessibility
    /// focus path (Issue #35): a client asking to focus a node lands here. Same
    /// discipline as mouse and Tab travel: half-typed number edits commit first,
    /// and a stop that does not exist (hidden, disabled, no such button) is not
    /// a place focus can go — nothing moves then. Gated with its only consumer
    /// (the accessibility event path); a general caller would use [`Form::focus_on`].
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn focus_stop(&mut self, field: usize, sub: usize) -> Event {
        let valid = self
            .stops()
            .into_iter()
            .any(|f| f.field == field && f.sub == sub);
        if !valid {
            return Event::None;
        }
        let ev = self.commit();
        self.focus = Some(Focus { field, sub });
        ev
    }

    // ───── The assistive-action surface (Issue #35) ─────
    // Every method here walks the same paths the mouse and the keyboard take:
    // the activation composes like `mouse_down_n` (commit first, focus moves,
    // the action's own event wins over the commit's), stepping and setting
    // reuse the same `move_slider`/`pick`/`set_checked` the keys use. Gated
    // with their only consumer, like `focus_stop`.

    /// The click-equivalent on a widget: a button fires, the check box toggles,
    /// a radio cell or a list row becomes the selected one. `sub` is the button
    /// index in a buttons row, the cell index in a choice, the **absolute** item
    /// index in a list (the tree numbers rows by their place in the item
    /// sequence, not by the visible window). Focus moves to the field first —
    /// a mouse click would focus it too. Disabled fields answer nothing; the
    /// tree does not advertise the action there, and this is the same honesty
    /// one level down.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn activate(&mut self, i: usize, sub: usize) -> Event {
        // The field index travels in from the tree's reverse mapping; a stale
        // tree can name a field the form no longer has — a no-op then, never a panic.
        if self.off.contains(&i) || i >= self.fields.len() {
            return Event::None;
        }
        let committed = self.commit();
        self.focus = Some(Focus { field: i, sub });
        let ev = match &self.fields[i] {
            Field::Choice(_) => self.pick(i, sub),
            Field::List(l) => {
                let repeat = l.repeat;
                let ev = self.pick(i, sub);
                // Same as the mouse: re-clicking the selected row still reports
                // once on a list that asked for repeat clicks.
                if repeat && ev == Event::None {
                    Event::Changed(i)
                } else {
                    ev
                }
            }
            Field::Check(c) => {
                let on = !c.on;
                self.set_checked(i, on);
                Event::Changed(i)
            }
            Field::Buttons(bs) => bs
                .get(sub)
                .filter(|b| b.enabled)
                .map_or(Event::None, |b| Event::Button(b.id)),
            Field::Segments(_) => {
                // Segments keeps field-level focus at sub=0 while tracking the
                // active cell in `cursor`, matching `stops()` and keyboard travel.
                self.focus = Some(Focus { field: i, sub: 0 });
                if let Some(Field::Segments(s)) = self.fields.get_mut(i) {
                    let count = s.cell_count();
                    if count > 0 {
                        s.cursor = sub.min(count - 1);
                    }
                }
                self.activate_segments(i, sub)
            }
            _ => Event::None,
        };
        if ev == Event::None {
            committed
        } else {
            ev
        }
    }

    /// One step up or down on a slider or a number box — the Increment/Decrement
    /// pair, stepping what the arrow keys step (plain, not the shifted big step).
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn step_value(&mut self, i: usize, up: bool) -> Event {
        if self.off.contains(&i) || i >= self.fields.len() {
            return Event::None;
        }
        let dir = if up { 1.0 } else { -1.0 };
        let committed = self.commit();
        self.focus = Some(Focus { field: i, sub: 0 });
        let ev = match self.fields.get(i) {
            Some(Field::Slider(s)) => self.move_slider(i, s.value + dir * s.step),
            Some(Field::Number(n)) => {
                let v = (n.value + if up { 1 } else { -1 }).clamp(n.min, n.max);
                if v != n.value {
                    if let Some(Field::Number(n)) = self.fields.get_mut(i) {
                        n.value = v;
                    }
                    Event::Changed(i)
                } else {
                    Event::None
                }
            }
            _ => Event::None,
        };
        if ev == Event::None {
            committed
        } else {
            ev
        }
    }

    /// An absolute numeric value — SetValue on a slider (snapped to the step,
    /// exactly like a drag landing there) or a number box (clamped, rounded —
    /// the box holds integers).
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn set_numeric(&mut self, i: usize, v: f64) -> Event {
        if self.off.contains(&i) || i >= self.fields.len() {
            return Event::None;
        }
        let committed = self.commit();
        self.focus = Some(Focus { field: i, sub: 0 });
        let ev = match self.fields.get(i) {
            Some(Field::Slider(_)) => self.move_slider(i, v),
            Some(Field::Number(n)) => {
                let v = v.round().clamp(n.min as f64, n.max as f64) as i64;
                if v != n.value {
                    if let Some(Field::Number(n)) = self.fields.get_mut(i) {
                        n.value = v;
                        n.edit = None;
                    }
                    Event::Changed(i)
                } else {
                    Event::None
                }
            }
            _ => Event::None,
        };
        if ev == Event::None {
            committed
        } else {
            ev
        }
    }

    /// Replace a text input's whole content — SetValue on a text input. Same
    /// discipline as typing it in: newlines and tabs count as spaces (the box
    /// is one line), what does not fit is dropped from the tail.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn replace_text(&mut self, i: usize, text: &str) -> Event {
        if self.off.contains(&i) || i >= self.fields.len() {
            return Event::None;
        }
        let committed = self.commit();
        self.focus = Some(Focus { field: i, sub: 0 });
        let ev = if let Some(Field::Input(t)) = self.fields.get_mut(i) {
            let before = t.text().to_string();
            t.select_all();
            t.backspace();
            t.insert(text);
            // Silence when the content ends identical — retyping the same text
            // is not a change, same discipline as set_numeric's no-op.
            if t.text() != before {
                Event::Changed(i)
            } else {
                Event::None
            }
        } else {
            Event::None
        };
        if ev == Event::None {
            committed
        } else {
            ev
        }
    }

    /// Move the caret or reshape the selection in a text input — SetTextSelection.
    /// `anchor` is the fixed end, `focus` the moving one; direction preserved,
    /// both clamped inside `select_directional`. Selection changes commit no
    /// value, so this reports nothing — but the focus does land on the input,
    /// the same as clicking into it would.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn select_text(&mut self, i: usize, anchor: usize, focus: usize) -> Event {
        if self.off.contains(&i) || i >= self.fields.len() {
            return Event::None;
        }
        let committed = self.commit();
        self.focus = Some(Focus { field: i, sub: 0 });
        if let Some(Field::Input(t)) = self.fields.get_mut(i) {
            t.select_directional(anchor, focus);
        }
        committed
    }

    /// Scroll a list's viewport — ScrollUp/ScrollDown. One step is the wheel's
    /// notch (the same three rows), and the wheel's discipline holds: the focus
    /// does not move for scrolling. Reports nothing (scrolling changes no
    /// value); the caller redraws regardless.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub fn scroll_rows(&mut self, i: usize, down: bool) {
        if self.off.contains(&i) || i >= self.fields.len() {
            return;
        }
        if let Some(Field::List(l)) = self.fields.get_mut(i) {
            if l.scrollable() {
                l.scroll_by(if down {
                    super::input::WHEEL_ROWS
                } else {
                    -super::input::WHEEL_ROWS
                });
            }
        }
    }

    pub fn set_checked(&mut self, i: usize, on: bool) {
        if let Some(Field::Check(c)) = self.fields.get_mut(i) {
            c.on = on;
        }
    }

    /// 把第 `i` 个字段整个换成 `field`（换了一项设置，编辑区从开关变成输入框）；
    /// 别的字段、列表滚动的位置都不动。
    pub fn set_field(&mut self, i: usize, mut field: Field) {
        let Some(slot) = self.fields.get_mut(i) else {
            return;
        };
        // Preserve the keyboard cursor and valid hover cell when a strip is
        // rebuilt in place (e.g. syncing toolbar state after a click or wheel step).
        let keep_hover = match (&*slot, &mut field) {
            (Field::Segments(old), Field::Segments(new)) => {
                let count = new.cell_count();
                if count > 0 {
                    new.cursor = old.cursor.min(count - 1);
                }
                self.hover.is_some_and(|h| h.field == i && h.sub < count)
            }
            _ => false,
        };
        *slot = field;
        // 悬停在被换掉的字段上：旧的部件编号对新字段未必有意义
        if self.hover.is_some_and(|h| h.field == i) && !keep_hover {
            self.hover = None;
        }
        self.fix_focus();
        let (w, h, em) = self.last_layout;
        self.layout(w, h, em);
    }

    pub fn set_text(&mut self, i: usize, s: &str) {
        match self.fields.get_mut(i) {
            Some(Field::Text(t) | Field::Lead(t)) => *t = s.into(),
            Some(Field::Check(c)) => c.label = s.into(),
            Some(Field::Progress(p)) => p.label = s.into(),
            Some(Field::Input(t)) => t.set(s),
            _ => {}
        }
    }

    /// 选中文字框里第 `lo` 到第 `hi` 个字符（含头不含尾）：接着键入就是换掉它们。
    pub fn select_range(&mut self, i: usize, lo: usize, hi: usize) {
        if let Some(Field::Input(t)) = self.fields.get_mut(i) {
            t.select(lo, hi);
        }
    }

    pub fn set_progress(&mut self, i: usize, frac: f32) {
        if let Some(Field::Progress(p)) = self.fields.get_mut(i) {
            p.frac = frac.clamp(0.0, 1.0);
        }
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        for f in &mut self.fields {
            if let Field::Buttons(bs) = f {
                for b in bs.iter_mut().filter(|b| b.id == id) {
                    b.enabled = enabled;
                }
            }
        }
        self.fix_focus();
    }

    /// 停用或启用整个第 `i` 个字段（滑块、数字框、选项、复选框……）：停用的字段画得发灰，
    /// 点它、滚轮、键盘都不起作用，Tab 也跳过它。按钮用 [`Form::set_enabled`] 按编号来。
    pub fn set_field_enabled(&mut self, i: usize, enabled: bool) {
        self.off.retain(|&k| k != i);
        if !enabled && i < self.fields.len() {
            self.off.push(i);
        }
        self.fix_focus();
    }

    /// 第 `i` 个字段是不是隐藏着（见 [`Form::set_field_hidden`]）。
    pub fn is_hidden(&self, i: usize) -> bool {
        self.hidden.contains(&i)
    }

    /// 隐藏或显示整个第 `i` 个字段：隐藏的字段不占地方、不画、点不到，Tab 也跳过它；
    /// 它的值照旧留着，取值与改值都照常。面板随之变高变矮。
    ///
    /// 同 [`Form::set_field_enabled`] 分工：选项这会儿用不上、但让人看得出它在（过会儿选了别的就有用）的，停用；
    /// 选项同眼下的选择压根无关的（选了存成 PNG，“质量”就与它无关），隐藏，别占着地方、也别让人纳闷为什么灰着。
    ///
    /// 面板变高变矮时左上角留在原处，不按窗口重新居中：点着的那一行（比如选格式的那一排）才不会随之跳走。
    /// 刚建好、还没按窗口排过版时没有“原处”可言，照常排。
    pub fn set_field_hidden(&mut self, i: usize, hidden: bool) {
        if i >= self.fields.len() || self.hidden.contains(&i) == hidden {
            return;
        }
        if self.moved.is_none()
            && self.column.is_none()
            && self.dock.is_none()
            && self.last_layout.0 > 0
        {
            self.moved = Some((self.panel.x, self.panel.y));
        }
        if hidden {
            self.hidden.push(i);
        } else {
            self.hidden.retain(|&k| k != i);
        }
        self.fix_focus();
        self.relayout();
    }

    /// 键盘焦点落在刚被停用的东西上：按刚出现时的规矩（[`Form::initial_focus`]）重新落位。
    fn fix_focus(&mut self) {
        if self.focus.is_some_and(|f| !self.stops().contains(&f)) {
            self.focus = self.initial_focus();
        }
    }

    /// 面板刚出现时键盘焦点的落点：第一个能编辑的控件；整个面板只剩按钮时落在主按钮上；
    /// 连主按钮都没有就先不落——免得一下 Enter 就按中“取消转换”之类的按钮。
    pub(super) fn initial_focus(&self) -> Option<Focus> {
        let stops = self.stops();
        let is_button = |f: &Focus| matches!(self.fields[f.field], Field::Buttons(_));
        let is_primary = |f: &Focus| matches!(&self.fields[f.field], Field::Buttons(bs) if bs[f.sub].role == Role::Primary);
        stops
            .iter()
            .copied()
            .find(|f| !is_button(f))
            .or_else(|| stops.iter().copied().find(is_primary))
    }

    /// 读某个字段（只有测试要核对面板里的内容）。
    pub fn field(&self, i: usize) -> Option<&Field> {
        self.fields.get(i)
    }

    /// 面板的标题（标题栏上写的那行字；测试核对之外，无障碍树的容器节点也拿它当名字）。
    pub fn title(&self) -> &str {
        &self.title
    }

    /// 面板上所有的文字（标题与各字段）连成一个串（只有测试要核对：英文界面里有没有漏网的汉字）。
    pub fn dump(&self) -> String {
        let mut out = format!("{}\n", self.title);
        for field in &self.fields {
            out.push_str(&format!("{field:?}\n"));
        }
        out
    }

    /// 行首标签那一列里放文字的宽度，像素（只有测试要核对：标签有没有被省略）。
    pub fn label_room(&self) -> i32 {
        self.m.label_room()
    }

    /// 排布实际用的字号，像素。紧凑排布的比传给 [`Form::layout`] 的小一点（只有测试要核对）。
    pub fn em(&self) -> i32 {
        self.m.em
    }

    /// 第 `i` 个字段是不是启用着（没停用；隐藏与否另算，见 [`Form::is_hidden`]）。
    pub fn field_enabled(&self, i: usize) -> bool {
        !self.off.contains(&i)
    }

    /// 指针眼下压着第几个字段：只看位置，停用的、没有悬停高亮的（说明文字、空隙）也算；
    /// 隐藏的字段高是 0，压不着。指针不在面板里是 `None`。工具据此在说明区里讲指针指着的那一项
    /// ——灰着的选项最需要讲一讲为什么灰。
    pub fn pointed(&self) -> Option<usize> {
        self.pointed
    }

    /// 第 `i` 个字段（说明文字）至少占 `lines` 行高：文字再短也留够，面板的高度才不会随文字的长短跳；
    /// 写长了超出的话照常撑高，不会截掉。给“指到哪一项就在这里说明哪一项”的说明区用。
    pub fn reserve_lines(&mut self, i: usize, lines: usize) {
        if i >= self.fields.len() {
            return;
        }
        match self.reserved.iter_mut().find(|(k, _)| *k == i) {
            Some(slot) => slot.1 = lines,
            None => self.reserved.push((i, lines)),
        }
        self.relayout();
    }

    /// 按钮 `id` 是不是启用着（只有测试要核对）；没有这个按钮为 `None`。
    pub fn button_enabled(&self, id: &str) -> Option<bool> {
        self.fields.iter().find_map(|f| match f {
            Field::Buttons(bs) => bs.iter().find(|b| b.id == id).map(|b| b.enabled),
            _ => None,
        })
    }
}
