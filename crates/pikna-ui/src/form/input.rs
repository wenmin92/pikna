//! 表单面板的键盘与鼠标处理。

use super::layout::{
    button_rects, choice_cells_of, inline_slider_span, input_box, input_text, list_body,
    scroll_top_at, scroll_track, segments_cells, slider_parts, slider_span, Rect,
};
use super::text_input::Move;
use super::{Clipboard, Drag, Edit, Event, Field, Focus, Form, Key, Mods, Role, Seg, MAX_DIGITS};

/// 拖着选字、指针停在文字框之外时，选区每一步最多走这么多个字符（离框越远走得越快，见 [`Form::autoscroll`]）。
const AUTOSCROLL_MAX_STEP: i32 = 8;

/// 滚轮拨一格，带滚动条的列表挪几行。
pub(super) const WHEEL_ROWS: isize = 3;

/// 文字框里的剪贴板操作。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Clip {
    Copy,
    Cut,
    Paste,
}

/// 这次按键是不是剪贴板快捷键：单独按着 Ctrl（Shift 不论）再按 C、X、V；
/// 还有老式的一套：Ctrl+Insert 复制、Shift+Delete 剪切、Shift+Insert 粘贴（只按着那一个修饰键）。
/// Ctrl 与 Alt 同时按着是 AltGr，那是在打字（见 [`Mods`]）。
fn clip_op(key: Key, mods: Mods) -> Option<Clip> {
    if mods.alt {
        return None;
    }
    match key {
        Key::Insert if mods.ctrl && !mods.shift => Some(Clip::Copy),
        Key::Insert if mods.shift && !mods.ctrl => Some(Clip::Paste),
        Key::Delete if mods.shift && !mods.ctrl => Some(Clip::Cut),
        Key::Char(c) if mods.ctrl => match c.to_ascii_lowercase() {
            'c' => Some(Clip::Copy),
            'x' => Some(Clip::Cut),
            'v' => Some(Clip::Paste),
            _ => None,
        },
        _ => None,
    }
}

impl Form {
    // ───────────── 键盘 ─────────────

    /// 同 [`Form::key`]，只是焦点在文字框上时，Ctrl+C / X / V（以及老式的 Ctrl+Insert、Shift+Delete、
    /// Shift+Insert）走 `clipboard`：复制、剪切只在有选区时做事（剪切还会删掉选中的字，算文字变了）；
    /// 粘贴把剪贴板里的文字写在光标处，顶替选区，换行与制表符按空格算、装不下的尾巴丢掉。
    /// 剪贴板出了岔子就返回原因，文字不动。
    pub fn key_with(
        &mut self,
        key: Key,
        mods: Mods,
        clipboard: &mut dyn Clipboard,
    ) -> Result<Event, String> {
        let (Some(i), Some(op)) = (self.focused_input(), clip_op(key, mods)) else {
            return Ok(self.key(key, mods));
        };
        let Some(Field::Input(t)) = self.fields.get_mut(i) else {
            return Ok(Event::None);
        };
        match op {
            Clip::Copy => {
                if let Some(text) = t.selected_text() {
                    clipboard.put(&text)?;
                }
                Ok(Event::None)
            }
            Clip::Cut => {
                let Some(text) = t.selected_text() else {
                    return Ok(Event::None);
                };
                clipboard.put(&text)?;
                t.remove_selection();
                Ok(Event::Changed(i))
            }
            Clip::Paste => Ok(match clipboard.get()? {
                Some(text) => self.insert_text(&text),
                None => Event::None,
            }),
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Event {
        match key {
            Key::Tab => {
                let ev = self.commit();
                self.move_focus(if mods.shift { -1 } else { 1 });
                ev
            }
            Key::Escape => self.escape(),
            Key::Enter => self.enter(),
            _ => match self.focus {
                Some(f) => self.key_on(f, key, mods),
                None => Event::None,
            },
        }
    }

    fn escape(&mut self) -> Event {
        // 数字框里正在输入：先退回输入前的值
        if let Some(f) = self.focus {
            if let Some(Field::Number(n)) = self.fields.get_mut(f.field) {
                if let Some(e) = n.edit.take() {
                    let changed = n.value != e.before;
                    n.value = e.before;
                    return if changed {
                        Event::Changed(f.field)
                    } else {
                        Event::None
                    };
                }
            }
        }
        self.button_with(Role::Cancel)
            .map_or(Event::Cancel, Event::Button)
    }

    fn enter(&mut self) -> Event {
        if let Some(f) = self.focus {
            if let Some(Field::Buttons(bs)) = self.fields.get(f.field) {
                if let Some(b) = bs.get(f.sub).filter(|b| b.enabled) {
                    return Event::Button(b.id);
                }
            }
            if let Some(Field::Segments(s)) = self.fields.get(f.field) {
                let n = s.cell_count();
                if n > 0 {
                    let at = s.cursor.min(n - 1);
                    return self.activate_segments(f.field, at);
                }
            }
        }
        self.commit();
        self.button_with(Role::Primary)
            .map_or(Event::None, Event::Button)
    }

    /// 第一个可用的、指定用途的按钮。
    fn button_with(&self, role: Role) -> Option<&'static str> {
        self.fields.iter().find_map(|f| match f {
            Field::Buttons(bs) => bs
                .iter()
                .find(|b| b.role == role && b.enabled)
                .map(|b| b.id),
            _ => None,
        })
    }

    fn key_on(&mut self, f: Focus, key: Key, mods: Mods) -> Event {
        let i = f.field;
        // 方向键的含义：减少 / 增加
        let dir = match key {
            Key::Left | Key::Down => -1.0,
            Key::Right | Key::Up => 1.0,
            _ => 0.0,
        };
        match &self.fields[i] {
            Field::Slider(s) => {
                let (step, min, max, default, value) = (s.step, s.min, s.max, s.default, s.value);
                match key {
                    Key::Left | Key::Right | Key::Up | Key::Down => {
                        self.move_slider(i, value + dir * step)
                    }
                    Key::PageUp => self.move_slider(i, value + 10.0 * step),
                    Key::PageDown => self.move_slider(i, value - 10.0 * step),
                    Key::Home => self.move_slider(i, min),
                    Key::End => self.move_slider(i, max),
                    Key::Backspace | Key::Delete => self.move_slider(i, default),
                    Key::Tab
                    | Key::Enter
                    | Key::Escape
                    | Key::Space
                    | Key::Insert
                    | Key::Char(_) => Event::None,
                }
            }
            Field::Number(_) => self.key_on_number(i, key, mods),
            Field::Input(_) => self.key_on_input(i, key, mods),
            Field::Segments(s) => {
                let n = s.cell_count();
                if n == 0 {
                    return Event::None;
                }
                let at = s.cursor.min(n - 1);
                match key {
                    Key::Left | Key::Up | Key::Right | Key::Down | Key::Home | Key::End => {
                        let to = match key {
                            Key::Left | Key::Up => at.saturating_sub(1),
                            Key::Right | Key::Down => (at + 1).min(n - 1),
                            Key::Home => 0,
                            _ => n - 1,
                        };
                        if let Some(Field::Segments(s)) = self.fields.get_mut(i) {
                            s.cursor = to;
                        }
                        Event::None
                    }
                    Key::Space | Key::Enter => self.activate_segments(i, at),
                    _ => Event::None,
                }
            }
            Field::Choice(c) => {
                let n = c.options.len();
                let at = c.selected;
                // 横排：左右；竖排：上下；两种都认四个方向键
                let target = match key {
                    Key::Left | Key::Up => at.saturating_sub(1),
                    Key::Right | Key::Down => (at + 1).min(n.saturating_sub(1)),
                    Key::Home => 0,
                    Key::End => n.saturating_sub(1),
                    _ => at,
                };
                self.pick(i, target)
            }
            Field::List(l) => {
                let n = l.items.len();
                let (at, page) = (l.selected, l.shown());
                // 标题行选不中：每个方向都落在最近的一项上，一项也找不到就留在原处
                let up = |from: isize| l.seek(from, -1).unwrap_or(at);
                let down = |from: isize| l.seek(from, 1).unwrap_or(at);
                let target = match key {
                    Key::Left | Key::Up => up(at as isize - 1),
                    Key::Right | Key::Down => down(at as isize + 1),
                    Key::PageUp => l.seek(at.saturating_sub(page) as isize, 1).unwrap_or(at),
                    Key::PageDown => l
                        .seek((at + page).min(n.saturating_sub(1)) as isize, -1)
                        .unwrap_or(at),
                    Key::Home => down(0),
                    Key::End => up(n as isize - 1),
                    _ => at,
                };
                self.pick(i, target)
            }
            Field::Check(c) => match key {
                Key::Space => {
                    let on = !c.on;
                    self.set_checked(i, on);
                    Event::Changed(i)
                }
                _ => Event::None,
            },
            Field::Buttons(bs) => {
                let n = bs.len();
                match key {
                    Key::Left | Key::Up => self.step_button(f, -1, n),
                    Key::Right | Key::Down => self.step_button(f, 1, n),
                    Key::Space => bs
                        .get(f.sub)
                        .filter(|b| b.enabled)
                        .map_or(Event::None, |b| Event::Button(b.id)),
                    _ => Event::None,
                }
            }
            Field::Text(_) | Field::Lead(_) | Field::Gap | Field::Rule | Field::Progress(_) => {
                Event::None
            }
        }
    }

    /// 按钮行里左右挪动焦点（跳过停用的按钮）。
    fn step_button(&mut self, f: Focus, dir: i32, n: usize) -> Event {
        let Some(Field::Buttons(bs)) = self.fields.get(f.field) else {
            return Event::None;
        };
        let mut k = f.sub as i32;
        loop {
            k += dir;
            if k < 0 || k >= n as i32 {
                return Event::None;
            }
            if bs[k as usize].enabled {
                self.focus = Some(Focus {
                    field: f.field,
                    sub: k as usize,
                });
                return Event::None;
            }
        }
    }

    fn key_on_input(&mut self, i: usize, key: Key, mods: Mods) -> Event {
        let Some(Field::Input(t)) = self.fields.get_mut(i) else {
            return Event::None;
        };
        let changed = match key {
            // 带着 Ctrl 或 Alt 的不是在打字：Ctrl+A 全选，别的不理
            Key::Char(c) if mods.is_chord() => {
                if mods.ctrl && c.eq_ignore_ascii_case(&'a') {
                    t.select_all();
                }
                false
            }
            Key::Space if mods.is_chord() => false,
            Key::Char(c) => t.insert(c.encode_utf8(&mut [0; 4])),
            Key::Space => t.insert(" "),
            Key::Backspace => t.backspace(),
            Key::Delete => t.delete(),
            Key::Left => {
                t.go(Move::Left, mods.shift);
                false
            }
            Key::Right => {
                t.go(Move::Right, mods.shift);
                false
            }
            Key::Home => {
                t.go(Move::Home, mods.shift);
                false
            }
            Key::End => {
                t.go(Move::End, mods.shift);
                false
            }
            // 一行文字没有上下可走；Tab、Enter、Esc 在更上面就处理掉了；Insert 只有配着 Ctrl 或
            // Shift 才有用（复制、粘贴），那在 `key_with` 里已经处理，单按它没有“改写”模式可切
            Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
            | Key::Insert
            | Key::Tab
            | Key::Enter
            | Key::Escape => false,
        };
        if changed {
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    fn key_on_number(&mut self, i: usize, key: Key, mods: Mods) -> Event {
        let Some(Field::Number(n)) = self.fields.get_mut(i) else {
            return Event::None;
        };
        let before = n.value;
        match key {
            Key::Char(c) if c.is_ascii_digit() || (c == '-' && n.min < 0) => {
                let e = n.edit.get_or_insert_with(|| Edit {
                    buf: String::new(),
                    before,
                });
                if e.buf == "0" {
                    e.buf.clear();
                }
                let digits = e.buf.chars().filter(char::is_ascii_digit).count();
                let minus_ok = c == '-' && e.buf.is_empty();
                if (c.is_ascii_digit() && digits < MAX_DIGITS) || minus_ok {
                    e.buf.push(c);
                }
                return if n.apply_edit() {
                    Event::Changed(i)
                } else {
                    Event::None
                };
            }
            Key::Backspace | Key::Delete => {
                // 从数字改起（框里写着“不限”之类的话时，改的也是它背后的 0）
                let digits = n.value.to_string();
                let e = n.edit.get_or_insert(Edit {
                    buf: digits,
                    before,
                });
                if key == Key::Delete {
                    e.buf.clear();
                } else {
                    e.buf.pop();
                }
                return if n.apply_edit() {
                    Event::Changed(i)
                } else {
                    Event::None
                };
            }
            Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown => {}
            Key::Tab
            | Key::Enter
            | Key::Escape
            | Key::Space
            | Key::Insert
            | Key::Home
            | Key::End
            | Key::Char(_) => return Event::None,
        }
        // 方向键：先定下输入到一半的数，再加减
        let ev = self.commit();
        let Some(Field::Number(n)) = self.fields.get_mut(i) else {
            return ev;
        };
        let big = if mods.shift { 10 } else { 1 };
        let delta = match key {
            Key::Up | Key::Right => big,
            Key::Down | Key::Left => -big,
            Key::PageUp => 10,
            Key::PageDown => -10,
            _ => 0,
        };
        let v = (n.value + delta).clamp(n.min, n.max);
        if v != n.value || ev != Event::None {
            n.value = v;
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    /// 把滑块拨到 `v`（对齐步长）；值变了才算事件。
    pub(super) fn move_slider(&mut self, i: usize, v: f64) -> Event {
        let Some(Field::Slider(s)) = self.fields.get_mut(i) else {
            return Event::None;
        };
        let v = s.snap(v);
        if (v - s.value).abs() > 1e-9 {
            s.value = v;
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    /// 单选字段选中第 `k` 项（列表还要把那一项带进露出的行）。
    pub(super) fn pick(&mut self, i: usize, k: usize) -> Event {
        let changed = match self.fields.get_mut(i) {
            Some(Field::Choice(c)) => {
                let k = k.min(c.options.len().saturating_sub(1));
                std::mem::replace(&mut c.selected, k) != k
            }
            Some(Field::List(l)) => {
                let k = k.min(l.items.len().saturating_sub(1));
                let changed = std::mem::replace(&mut l.selected, k) != k;
                l.reveal();
                changed
            }
            _ => return Event::None,
        };
        if changed {
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    /// 激活横条里的一格（平坦序号）：互斥格（图标/点梯/色板）选中它并报变化；
    /// 动作格报按钮事件；灰着的动作格与分隔线什么也不发生。
    pub(super) fn activate_segments(&mut self, i: usize, flat: usize) -> Event {
        let Some(Field::Segments(s)) = self.fields.get_mut(i) else {
            return Event::None;
        };
        let count = s.cell_count();
        if flat < count {
            s.cursor = flat;
        }
        if let Some(id) = s.action_id(flat) {
            return if s.cell_enabled(flat) {
                Event::Button(id)
            } else {
                Event::None
            };
        }
        let Some((seg, cell)) = s.locate(flat) else {
            return Event::None;
        };
        if matches!(s.segs.get(seg), Some(Seg::Icons { .. })) {
            let changed = s.toggle_icon(seg, cell);
            return if changed {
                Event::Changed(i)
            } else {
                Event::None
            };
        }
        let changed = match s.segs.get(seg) {
            Some(Seg::SizeDots { selected, .. }) => *selected != Some(cell),
            Some(Seg::Palette { selected, .. }) if cell > 0 => *selected != Some(cell - 1),
            _ => false,
        };
        s.select(seg, cell);
        if changed {
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    /// `(x, y)` 压在哪个列表的滚动条上（只有项目多得要滚动的列表才有）。
    fn scrollbar_at(&self, x: i32, y: i32) -> Option<usize> {
        self.fields
            .iter()
            .zip(&self.rows)
            .enumerate()
            .find_map(|(i, (f, row))| match f {
                Field::List(l)
                    if l.scrollable()
                        && !self.off.contains(&i)
                        && scroll_track(*row, &self.m).contains(x, y) =>
                {
                    Some(i)
                }
                _ => None,
            })
    }

    /// 第 `i` 个字段的滚动条被按到、拖到纵向 `y`：露出的第一项跟着走。
    fn scroll_to(&mut self, i: usize, y: i32) {
        let Some(row) = self.rows.get(i).copied() else {
            return;
        };
        let track = scroll_track(row, &self.m);
        if let Some(Field::List(l)) = self.fields.get_mut(i) {
            let at = scroll_top_at(track, l.items.len(), l.shown(), y);
            l.top = at.min(l.max_top());
        }
    }

    // ───────────── 鼠标 ─────────────

    /// 点 `(x, y)` 处是哪个部件。
    fn locate(&self, x: i32, y: i32) -> Option<Focus> {
        let m = &self.m;
        for (i, (f, row)) in self.fields.iter().zip(&self.rows).enumerate() {
            if !row.contains(x, y) {
                continue;
            }
            // 停用的字段当它不存在：不悬停、点不动
            if self.off.contains(&i) {
                return None;
            }
            return match f {
                Field::Slider(_) | Field::Number(_) | Field::Input(_) | Field::Check(_) => {
                    Some(Focus { field: i, sub: 0 })
                }
                Field::Choice(c) => choice_cells_of(*row, c, m)
                    .iter()
                    .position(|r| r.contains(x, y))
                    .map(|sub| Focus { field: i, sub }),
                Field::Segments(s) => segments_cells(*row, &s.segs, m)
                    .iter()
                    .find(|sc| sc.cell.is_some() && sc.rect.contains(x, y))
                    .map(|sc| Focus {
                        field: i,
                        sub: sc.flat,
                    }),
                Field::List(l) => {
                    // 滚动条那一条不算点在项目上
                    if !list_body(*row, l.scrollable(), m).contains(x, y) {
                        return None;
                    }
                    let sub = l.top() + ((y - row.y) / m.item.max(1)) as usize;
                    // 标题行点不中
                    l.selectable(sub).then_some(Focus { field: i, sub })
                }
                Field::Buttons(bs) => {
                    let labels: Vec<&str> = bs.iter().map(|b| b.label.as_str()).collect();
                    button_rects(*row, &labels, m)
                        .iter()
                        .position(|r| r.contains(x, y))
                        .map(|sub| Focus { field: i, sub })
                }
                Field::Text(_) | Field::Lead(_) | Field::Gap | Field::Rule | Field::Progress(_) => {
                    None
                }
            };
        }
        None
    }

    /// 窗口里 `(x, y)` 处压着的部件：（第几个字段，字段里的第几项——列表的一行、选项的一格、一个按钮）。
    /// 压在别处（标题、说明文字、列表的滚动条、停用的字段……）是 `None`。
    /// 工具要在点击之前先知道点的是什么时用（例如双击列表里的一行）。
    pub fn part_at(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        self.locate(x, y).map(|f| (f.field, f.sub))
    }

    /// 按下左键（单击）。点在标题上开始拖动面板；点在控件上操作它。
    pub fn mouse_down(&mut self, x: i32, y: i32) -> Event {
        self.mouse_down_n(x, y, 1)
    }

    /// Directly activate one flat cell inside a `Segments` row (bypassing pointer hit-testing).
    pub fn activate_cell(&mut self, field: usize, flat: usize) -> Event {
        if matches!(self.fields.get(field), Some(Field::Segments(_))) {
            self.focus = Some(Focus { field, sub: 0 });
            self.activate_segments(field, flat)
        } else {
            Event::None
        }
    }

    /// 按下左键，这是连着的第 `clicks` 下（两次按下间隔够短、位置够近算连着，由窗口那边数）：
    /// 在文字框里，第一下放光标，第二下选中压着的词，第三下选中整行；别的控件不分第几下。
    pub fn mouse_down_n(&mut self, x: i32, y: i32, clicks: u8) -> Event {
        if !self.panel.contains(x, y) {
            return Event::None;
        }
        if self.title_rect().contains(x, y) {
            // 钉在一列上的面板不跟着鼠标走：点在标题上只是点在面板上
            if self.column.is_none() {
                self.drag = Some(Drag::Panel {
                    dx: x - self.panel.x,
                    dy: y - self.panel.y,
                });
            }
            return Event::None;
        }
        if let Some(i) = self.scrollbar_at(x, y) {
            let ev = self.commit();
            self.focus = Some(Focus { field: i, sub: 0 });
            self.drag = Some(Drag::Scroll(i));
            self.scroll_to(i, y);
            return ev;
        }
        let Some(target) = self.locate(x, y) else {
            // 面板里的空白处：不做事，但点击也不穿透到图像上
            return self.commit();
        };
        // 点在正在输入的那个数字框里不算离开
        let same_number = self.focus.is_some_and(|f| f.field == target.field)
            && matches!(self.fields[target.field], Field::Number(_));
        let committed = if same_number {
            Event::None
        } else {
            self.commit()
        };
        self.focus = Some(target);
        let ev = match &self.fields[target.field] {
            Field::Slider(_) => {
                self.drag = Some(Drag::Slider(target.field));
                self.slide_to(target.field, x)
            }
            Field::Choice(_) => self.pick(target.field, target.sub),
            Field::Segments(_) => {
                // Keep focus on the valid `stops()` entry (`sub: 0`) so rebuilding
                // the strip in place via `set_field` does not kick focus back to row 0.
                self.focus = Some(Focus {
                    field: target.field,
                    sub: 0,
                });
                // Check inline slider first: drag immediately updates live value.
                let seg_slider = self.rows.get(target.field).copied().and_then(|row| {
                    let Field::Segments(s) = self.fields.get(target.field)? else {
                        return None;
                    };
                    let (si, _) = s.locate(target.sub)?;
                    if !matches!(s.segs.get(si), Some(Seg::InlineSlider { .. })) {
                        return None;
                    }
                    let cells = segments_cells(row, &s.segs, &self.m);
                    cells
                        .iter()
                        .find(|c| c.cell.is_some() && c.flat == target.sub)
                        .map(|c| (si, c.rect))
                });
                if let Some((si, rect)) = seg_slider {
                    self.drag = Some(Drag::SegSlider {
                        field: target.field,
                        seg: si,
                        rect,
                    });
                    return self.slide_seg_to(target.field, si, rect, x);
                }
                let (is_action, palette_drag) = match self.fields.get_mut(target.field) {
                    Some(Field::Segments(s)) => {
                        let count = s.cell_count();
                        if target.sub < count {
                            s.cursor = target.sub;
                        }
                        let pal = s.locate(target.sub).and_then(|(si, ci)| {
                            matches!(s.segs.get(si), Some(Seg::Palette { .. }))
                                .then_some((si, ci))
                                .filter(|&(_, ci)| ci > 0)
                                .map(|(si, ci)| (si, ci - 1))
                        });
                        (s.action_id(target.sub).is_some(), pal)
                    }
                    _ => (false, None),
                };
                if let Some((seg, from)) = palette_drag {
                    self.drag = Some(Drag::PaletteSwatch {
                        field: target.field,
                        seg,
                        from,
                    });
                    // Select immediately on press (so click behaves identically to other exclusive
                    // cells) while still arming drag-to-swap on release over another swatch.
                    self.activate_segments(target.field, target.sub)
                } else if is_action {
                    // 动作格像按钮：按下起按住态,松手才触发
                    self.drag = Some(Drag::Press(target));
                    Event::None
                } else {
                    self.activate_segments(target.field, target.sub)
                }
            }
            Field::List(l) => {
                let repeat = l.repeat;
                let ev = self.pick(target.field, target.sub);
                // 点的是已经选着的那一项：要求重报的列表也报一次
                if repeat && ev == Event::None {
                    Event::Changed(target.field)
                } else {
                    ev
                }
            }
            Field::Check(c) => {
                let on = !c.on;
                self.set_checked(target.field, on);
                Event::Changed(target.field)
            }
            Field::Buttons(_) => {
                self.drag = Some(Drag::Press(target));
                Event::None
            }
            Field::Input(_) => {
                // 按在框里：接下来拖动就是选字；按在标签上只是拿到焦点
                if self.click_input(target.field, x, y, clicks) {
                    self.drag = Some(Drag::Text {
                        field: target.field,
                        x,
                    });
                }
                Event::None
            }
            Field::Number(_)
            | Field::Text(_)
            | Field::Lead(_)
            | Field::Gap
            | Field::Rule
            | Field::Progress(_) => Event::None,
        };
        if ev == Event::None {
            committed
        } else {
            ev
        }
    }

    /// 点在文字框那一行的 `(x, y)`，这是连着的第 `clicks` 下：点在框里（返回真）第一下把光标放到那个位置，
    /// 第二下选中压着的词，第三下选中整行（再往后同第三下）；点在标签上只是拿到焦点（返回假）。
    fn click_input(&mut self, i: usize, x: i32, y: i32, clicks: u8) -> bool {
        let Some(row) = self.rows.get(i).copied() else {
            return false;
        };
        let Some(Field::Input(t)) = self.fields.get_mut(i) else {
            return false;
        };
        let inside = input_box(row, &self.m).contains(x, y);
        if inside {
            match clicks {
                0 | 1 => t.click(x),
                2 => t.select_word_at(x),
                _ => t.select_all(),
            }
        }
        inside
    }

    /// 指针在滑块行的横坐标 `x` 处：把值拨过去。
    fn slide_to(&mut self, i: usize, x: i32) -> Event {
        let (Some(Field::Slider(s)), Some(row)) = (self.fields.get(i), self.rows.get(i)) else {
            return Event::None;
        };
        let (_, track, _) = slider_parts(*row, &self.m);
        let (lo, hi) = slider_span(track, &self.m);
        let t = if hi > lo {
            ((x - lo) as f64 / (hi - lo) as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let v = s.min + t * (s.max - s.min);
        self.move_slider(i, v)
    }

    /// Update an inline [`Seg::InlineSlider`] from pointer x-coordinate.
    fn slide_seg_to(&mut self, field: usize, seg: usize, rect: Rect, x: i32) -> Event {
        let (lo, hi) = inline_slider_span(rect, &self.m);
        let t = if hi > lo {
            ((x - lo) as f64 / (hi - lo) as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let Some(Field::Segments(s)) = self.fields.get_mut(field) else {
            return Event::None;
        };
        let Some(Seg::InlineSlider {
            min,
            max,
            step,
            value,
            ..
        }) = s.segs.get_mut(seg)
        else {
            return Event::None;
        };
        let raw = *min + t * (*max - *min);
        let k = ((raw - *min) / (*step).max(1e-6)).round();
        let snapped = ((*min + k * *step) * 1e6).round() / 1e6;
        let next = snapped.clamp(*min, *max);
        if (next - *value).abs() > 1e-9 {
            *value = next;
            Event::Changed(field)
        } else {
            Event::None
        }
    }

    pub fn mouse_move(&mut self, x: i32, y: i32) -> Event {
        match self.drag {
            Some(Drag::Slider(i)) => return self.slide_to(i, x),
            Some(Drag::SegSlider { field, seg, rect }) => {
                return self.slide_seg_to(field, seg, rect, x);
            }
            Some(Drag::Scroll(i)) => {
                self.scroll_to(i, y);
                return Event::None;
            }
            Some(Drag::Panel { dx, dy }) => {
                self.moved = Some((x - dx, y - dy));
                return Event::None;
            }
            // 选字：光标跟着指针走（只看横向；指针拖出框外也继续选，选区先走到框边，
            // 再往外靠 `autoscroll` 按时间一点点延伸）
            Some(Drag::Text { field, .. }) => {
                self.drag = Some(Drag::Text { field, x });
                let inner = self.rows.get(field).map(|&row| input_text(row, &self.m));
                if let (Some(inner), Some(Field::Input(t))) = (inner, self.fields.get_mut(field)) {
                    t.drag_to(x.clamp(inner.x, inner.right()));
                }
                return Event::None;
            }
            Some(Drag::PaletteSwatch { .. }) => {
                self.hover = self.locate(x, y);
                return Event::None;
            }
            Some(Drag::Press(_)) | None => {}
        }
        self.hover = self.locate(x, y);
        self.pointed = self.rows.iter().position(|row| row.contains(x, y));
        Event::None
    }

    pub fn mouse_up(&mut self, x: i32, y: i32) -> Event {
        let Some(drag) = self.drag.take() else {
            return Event::None;
        };
        match drag {
            Drag::Press(f) => {
                if self.locate(x, y) != Some(f) {
                    return Event::None;
                }
                match self.fields.get(f.field) {
                    Some(Field::Buttons(bs)) => bs
                        .get(f.sub)
                        .filter(|b| b.enabled)
                        .map_or(Event::None, |b| Event::Button(b.id)),
                    Some(Field::Segments(s)) if s.cell_enabled(f.sub) => {
                        s.action_id(f.sub).map_or(Event::None, Event::Button)
                    }
                    _ => Event::None,
                }
            }
            Drag::PaletteSwatch { field, seg, from } => {
                let target = self.locate(x, y);
                if let Some(t) = target {
                    if t.field == field {
                        if let Some((si, ci)) = self.fields.get(field).and_then(|f| match f {
                            Field::Segments(s) => s.locate(t.sub),
                            _ => None,
                        }) {
                            if si == seg && ci > 0 {
                                let to = ci - 1;
                                if to != from {
                                    if let Some(Field::Segments(s)) = self.fields.get_mut(field) {
                                        s.select(seg, ci);
                                    }
                                    return Event::PaletteSwap {
                                        field,
                                        a: from,
                                        b: to,
                                    };
                                }
                            }
                        }
                    }
                }
                Event::None
            }
            _ => Event::None,
        }
    }

    /// 拖着选字、指针停在文字框的左边或右边之外时，选区该往那一侧走几个字符（负数往左）；
    /// 不在这种状态、或那一侧已经没有字可选了是 `None`。离框越远走得越快：贴着框边一步一个字符，
    /// 每远出一个字号多一个，至多 [`AUTOSCROLL_MAX_STEP`] 个。
    fn pull(&self) -> Option<(usize, isize)> {
        let Some(Drag::Text { field, x }) = self.drag else {
            return None;
        };
        let inner = input_text(*self.rows.get(field)?, &self.m);
        let Some(Field::Input(t)) = self.fields.get(field) else {
            return None;
        };
        let (over, room, sign) = if x < inner.x {
            (inner.x - x, t.caret(), -1)
        } else if x > inner.right() {
            (x - inner.right(), t.len() - t.caret(), 1)
        } else {
            return None;
        };
        if room == 0 {
            return None;
        }
        let steps = (1 + over / self.m.em.max(1)).min(AUTOSCROLL_MAX_STEP);
        Some((field, sign * steps as isize))
    }

    /// 正拖着选字、指针停在文字框之外、那一侧还有字可选：窗口那边该隔一小会儿调一次 [`Form::autoscroll`]
    /// （指针不动就没有鼠标事件，不靠定时器选区就停住了）。
    pub fn autoscrolling(&self) -> bool {
        self.pull().is_some()
    }

    /// 选区往指针停着的那一侧再延伸几个字符（见 [`Form::autoscrolling`]）；选区变了返回真，要重画。
    pub fn autoscroll(&mut self) -> bool {
        let Some((field, by)) = self.pull() else {
            return false;
        };
        let Some(Field::Input(t)) = self.fields.get_mut(field) else {
            return false;
        };
        t.drag_by(by)
    }

    /// Abort any in-progress pointer capture (e.g. when a frameless strip engages window drag or loses focus).
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// 指针离开窗口或面板：去掉悬停高亮。
    pub fn mouse_leave(&mut self) {
        self.hover = None;
        self.pointed = None;
    }

    /// 滚轮：`steps` 为正是向上滚。滑块、数字框是增减；单选是上一项、下一项；
    /// 带滚动条的列表是把露出的行往上、往下挪（选中的项不变）。
    pub fn wheel(&mut self, x: i32, y: i32, steps: f64) -> Event {
        let dir = if steps > 0.0 {
            1
        } else if steps < 0.0 {
            -1
        } else {
            return Event::None;
        };
        // 指针在列表的哪一处都算（包括滚动条）
        let over_list = self
            .fields
            .iter()
            .zip(&self.rows)
            .enumerate()
            .find_map(|(i, (f, row))| {
                let hit = matches!(f, Field::List(l) if l.scrollable())
                    && !self.off.contains(&i)
                    && row.contains(x, y);
                hit.then_some(i)
            });
        if let Some(i) = over_list {
            if let Some(Field::List(l)) = self.fields.get_mut(i) {
                l.scroll_by(-WHEEL_ROWS * dir as isize);
            }
            return Event::None;
        }
        let Some(t) = self.locate(x, y) else {
            return Event::None;
        };
        let i = t.field;
        match &self.fields[i] {
            Field::Slider(s) => {
                let v = s.value + dir as f64 * s.step;
                self.move_slider(i, v)
            }
            Field::Number(_) => {
                let ev = self.commit();
                let Some(Field::Number(n)) = self.fields.get_mut(i) else {
                    return ev;
                };
                let v = (n.value + dir).clamp(n.min, n.max);
                if v != n.value {
                    n.value = v;
                    Event::Changed(i)
                } else {
                    ev
                }
            }
            Field::Choice(c) => {
                let to = (c.selected as i64 - dir).clamp(0, c.options.len() as i64 - 1);
                self.pick(i, to as usize)
            }
            Field::Segments(s) => {
                // Step whichever exclusive segment lies under the pointer coordinates
                // directly from `locate(x, y)` so consecutive wheel notches keep
                // working even without an intervening mouse move.
                let Some((seg, _)) = s.locate(t.sub) else {
                    return Event::None;
                };
                let (len, at, invert) = match s.segs.get(seg) {
                    Some(Seg::Icons {
                        icons, selected, ..
                    }) => {
                        let Some(cur) = *selected else {
                            if icons.is_empty() {
                                return Event::None;
                            }
                            if let Some(Field::Segments(s)) = self.fields.get_mut(i) {
                                s.select(seg, 0);
                            }
                            return Event::Changed(i);
                        };
                        (icons.len(), cur, true)
                    }
                    Some(
                        Seg::Actions { .. }
                        | Seg::Toggles { .. }
                        | Seg::Pills { .. }
                        | Seg::Dropdown { .. }
                        | Seg::InlineSlider { .. }
                        | Seg::SizeDots { .. }
                        | Seg::Palette { .. },
                    ) => {
                        return Event::Wheel {
                            field: i,
                            sub: t.sub,
                            delta: dir as i32,
                        };
                    }
                    _ => return Event::None,
                };
                if len == 0 {
                    return Event::None;
                }
                let step = if invert { -dir } else { dir };
                let to = (at as i64 + step).clamp(0, len as i64 - 1) as usize;
                let flat = {
                    let Some(Field::Segments(s)) = self.fields.get_mut(i) else {
                        return Event::None;
                    };
                    s.select(seg, to);
                    to
                };
                let _ = flat;
                if to != at {
                    Event::Changed(i)
                } else {
                    Event::None
                }
            }
            Field::List(l) => {
                // 往上滚是上一项：跨过标题行去找最近的一项，没有就不动
                let from = l.selected as isize - dir as isize;
                let to = l.seek(from, -(dir as isize)).unwrap_or(l.selected);
                self.pick(i, to)
            }
            Field::Check(_)
            | Field::Input(_)
            | Field::Buttons(_)
            | Field::Text(_)
            | Field::Lead(_)
            | Field::Gap
            | Field::Rule
            | Field::Progress(_) => Event::None,
        }
    }

    // ───────────── 文字与输入法 ─────────────

    /// 焦点所在的文字框（没有就是 `None`）。
    fn focused_input(&self) -> Option<usize> {
        let f = self.focus?;
        matches!(self.fields.get(f.field), Some(Field::Input(_))).then_some(f.field)
    }

    /// 焦点在文字框上：这时该打开输入法，打出来的字交给 [`Form::insert_text`]。
    pub fn wants_text(&self) -> bool {
        self.focused_input().is_some()
    }

    /// 输入法交来定稿的文字：写进焦点所在的文字框（替换选中的部分），同时结束输入中的状态。
    pub fn insert_text(&mut self, s: &str) -> Event {
        let Some(i) = self.focused_input() else {
            return Event::None;
        };
        let Some(Field::Input(t)) = self.fields.get_mut(i) else {
            return Event::None;
        };
        t.set_preedit("");
        if t.insert(s) {
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    /// 输入法里正在编辑、还没定稿的文字；空串表示编辑结束。
    /// 刚开始编辑时选中的字被顶掉，那算文字变了，返回 [`Event::Changed`]。
    pub fn set_preedit(&mut self, s: &str) -> Event {
        let Some(i) = self.focused_input() else {
            return Event::None;
        };
        let Some(Field::Input(t)) = self.fields.get_mut(i) else {
            return Event::None;
        };
        if t.set_preedit(s) {
            Event::Changed(i)
        } else {
            Event::None
        }
    }

    /// 光标在窗口里的位置（上一次绘制时量的）：输入法的候选框要贴着它放。
    /// 焦点不在文字框上，或者还没画过，是 `None`。
    pub fn caret_rect(&self) -> Option<Rect> {
        self.focused_input()?;
        self.caret_at.get()
    }
}
