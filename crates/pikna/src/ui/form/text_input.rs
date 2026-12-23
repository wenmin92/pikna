//! 单行文字框的内容与编辑：文字、光标、选区，以及输入法正在编辑的那一小段。
//!
//! 这里只管“文字怎么变”，不碰窗口系统与字体：按键与输入法交来的字符怎么改文字、光标怎么走、
//! 点在哪里光标落到哪个字符前，都能单独测试。画出来见 `draw.rs`。
//!
//! 光标与选区的位置都按字符数算，不是字节数，中文、emoji 都是一个字符一格。

use std::cell::{Cell, Ref, RefCell};

/// 光标往哪里走。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Move {
    Left,
    Right,
    Home,
    End,
}

/// 上一次画出来的样子：鼠标点在哪里、光标该落到哪个字符前面，要靠它换算。
#[derive(Clone, Debug, Default)]
struct Seen {
    /// 前 k 个字符的宽度（像素），长度比字符数多一。
    bounds: Vec<i32>,
    /// 画出来的第一个字符，以及它的左边缘在窗口里的横坐标。
    first: usize,
    left: i32,
}

/// 绘制时留下的记号：[`Seen`]，以及文字滚到了哪里。只是缓存，不算文字框内容的一部分，
/// 比较两个文字框时不看它。
#[derive(Clone, Debug, Default)]
struct Marks {
    seen: RefCell<Seen>,
    /// 上一次画出来的第一个字符：放不下的文字只在光标要跑出框时才跟着滚（见 [`visible`]）。
    from: Cell<usize>,
}

impl PartialEq for Marks {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Marks {}

/// 单行文字框。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub label: &'static str,
    /// 框是空的时候，淡淡地写在里面的话。
    pub hint: &'static str,
    text: String,
    /// 光标在第几个字符前面。
    caret: usize,
    /// 选区的另一端；选中的是它与光标之间的字符。`None` 或与光标重合就是没有选区。
    anchor: Option<usize>,
    /// 最多容纳多少个字符。
    max_chars: usize,
    /// 输入法正在编辑、还没定稿的文字：显示在光标处，定稿之后由 [`Input::insert`] 写进正文。
    preedit: String,
    marks: Marks,
}

/// 文字里换行、制表当空格，别的控制字符去掉：框里只有一行。
fn clean(text: &str) -> String {
    text.replace("\r\n", " ")
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

impl Input {
    /// 光标落在文字末尾。`text` 比 `max_chars` 长就截断。
    pub(super) fn new(label: &'static str, text: &str, max_chars: usize) -> Self {
        let mut input = Self {
            label,
            hint: "",
            text: String::new(),
            caret: 0,
            anchor: None,
            max_chars,
            preedit: String::new(),
            marks: Marks::default(),
        };
        input.set(text);
        input
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 换成 `text`：光标落在末尾，选区与输入法里没定稿的文字都清掉。
    pub(super) fn set(&mut self, text: &str) {
        self.text = clean(text).chars().take(self.max_chars).collect();
        self.caret = self.len();
        self.anchor = None;
        self.preedit.clear();
    }

    /// 字符数。
    pub(super) fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub(super) fn caret(&self) -> usize {
        self.caret
    }

    /// 选中的范围（含头不含尾，按字符）；没有选区是 `None`。
    pub(super) fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor.filter(|&a| a != self.caret)?;
        Some((a.min(self.caret), a.max(self.caret)))
    }

    /// The raw selection anchor with its direction kept: which end of the
    /// selection is fixed and which one the caret is at. `None` is a bare
    /// caret — the accessibility tree reports a degenerate selection then.
    #[cfg_attr(
        not(all(feature = "a11y", any(windows, target_os = "macos"))),
        allow(dead_code)
    )]
    pub(super) fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Set the selection the way an assistive client asked for it: `anchor`
    /// is the fixed end, `caret` the moving one — direction preserved, both
    /// clamped into the text. Answers accesskit's `SetTextSelection`.
    #[cfg_attr(
        not(all(feature = "a11y", any(windows, target_os = "macos"))),
        allow(dead_code)
    )]
    pub(super) fn select_directional(&mut self, anchor: usize, caret: usize) {
        let n = self.len();
        self.anchor = Some(anchor.min(n));
        self.caret = caret.min(n);
    }

    /// 选中的那段文字；没有选区是 `None`。
    pub(super) fn selected_text(&self) -> Option<String> {
        let (lo, hi) = self.selection()?;
        Some(self.text.chars().skip(lo).take(hi - lo).collect())
    }

    pub(super) fn preedit(&self) -> &str {
        &self.preedit
    }

    /// 输入法正在编辑的文字；空串是编辑结束。
    /// 刚开始编辑时选中的字就让位给正在打的字（和常见的文字框一样），那时正文变了，返回真。
    pub(super) fn set_preedit(&mut self, text: &str) -> bool {
        let next = clean(text);
        let replaced = self.preedit.is_empty() && !next.is_empty() && self.remove_selection();
        self.preedit = next;
        replaced
    }

    /// 第 `at` 个字符在 `text` 里的字节位置（越界就是末尾）。
    fn byte(&self, at: usize) -> usize {
        self.text
            .char_indices()
            .nth(at)
            .map_or(self.text.len(), |(b, _)| b)
    }

    fn collapse(&mut self, to: usize) {
        self.caret = to;
        self.anchor = None;
    }

    /// 删掉选中的字符，光标落在原选区的开头；没有选区返回假。
    pub(super) fn remove_selection(&mut self) -> bool {
        let Some((lo, hi)) = self.selection() else {
            return false;
        };
        let (from, to) = (self.byte(lo), self.byte(hi));
        self.text.replace_range(from..to, "");
        self.collapse(lo);
        true
    }

    /// 在光标处写入 `s`（有选区就顶替它）；装不下的尾巴丢掉。改动了文字返回真。
    pub(super) fn insert(&mut self, s: &str) -> bool {
        let selected = self.selection().map_or(0, |(lo, hi)| hi - lo);
        let room = self.max_chars.saturating_sub(self.len() - selected);
        let add: String = clean(s).chars().take(room).collect();
        if add.is_empty() {
            return false;
        }
        self.remove_selection();
        let at = self.byte(self.caret);
        self.text.insert_str(at, &add);
        self.caret += add.chars().count();
        self.anchor = None;
        true
    }

    /// 退格：删选区，没有选区就删光标前一个字符。
    pub(super) fn backspace(&mut self) -> bool {
        if self.remove_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let (from, to) = (self.byte(self.caret - 1), self.byte(self.caret));
        self.text.replace_range(from..to, "");
        self.caret -= 1;
        true
    }

    /// Delete：删选区，没有选区就删光标后一个字符。
    pub(super) fn delete(&mut self) -> bool {
        if self.remove_selection() {
            return true;
        }
        if self.caret >= self.len() {
            return false;
        }
        let (from, to) = (self.byte(self.caret), self.byte(self.caret + 1));
        self.text.replace_range(from..to, "");
        true
    }

    /// 挪光标。`extend` 为真（按着 Shift）是扩选：选区的一端留在原地；
    /// 否则有选区时左右键只是收起选区，光标落到对应的一端，和常见的文字框一样。
    pub(super) fn go(&mut self, to: Move, extend: bool) {
        if !extend {
            if let Some((lo, hi)) = self.selection() {
                match to {
                    Move::Left => return self.collapse(lo),
                    Move::Right => return self.collapse(hi),
                    Move::Home | Move::End => {}
                }
            }
        }
        let target = match to {
            Move::Left => self.caret.saturating_sub(1),
            Move::Right => (self.caret + 1).min(self.len()),
            Move::Home => 0,
            Move::End => self.len(),
        };
        if extend {
            self.anchor.get_or_insert(self.caret);
            self.caret = target;
        } else {
            self.collapse(target);
        }
    }

    pub(super) fn select_all(&mut self) {
        self.anchor = Some(0);
        self.caret = self.len();
    }

    /// 选中第 `lo` 到第 `hi` 个字符之间的文字（含头不含尾，越界的按文字长度截断），光标落在选区末尾。
    /// 两头对调或者重合就只是把光标放在那里。
    pub(super) fn select(&mut self, lo: usize, hi: usize) {
        let n = self.len();
        let (lo, hi) = (lo.min(hi).min(n), lo.max(hi).min(n));
        self.anchor = Some(lo);
        self.caret = hi;
    }

    /// 绘制时记下各字符的位置（见 [`Seen`]）。
    pub(super) fn remember(&self, bounds: Vec<i32>, first: usize, left: i32) {
        *self.marks.seen.borrow_mut() = Seen {
            bounds,
            first,
            left,
        };
    }

    /// 上一次画出来的第一个字符（还没画过是 0）：下一次绘制从它出发决定要不要滚。
    pub(super) fn first_shown(&self) -> usize {
        self.marks.from.get()
    }

    /// 记下这一次画出来的第一个字符。
    pub(super) fn scrolled_to(&self, first: usize) {
        self.marks.from.set(first);
    }

    /// 上一次绘制的结果。对不上现在的文字（还没画过、画过之后文字变了），或者输入法正在编辑
    /// （画出来的比正文多一段）时，按它换算位置不准，返回 `None`。
    fn seen(&self) -> Option<Ref<'_, Seen>> {
        let seen = self.marks.seen.borrow();
        let n = self.len();
        (self.preedit.is_empty() && seen.bounds.len() == n + 1 && seen.first <= n).then_some(seen)
    }

    /// 窗口里横坐标 `x` 处压着第几个字符；`x` 在文字之外就取最靠近的那一头的字符。
    /// 框是空的、或者换算不了（见 [`Input::seen`]）返回 `None`。
    fn char_at(&self, x: i32) -> Option<usize> {
        let seen = self.seen()?;
        let n = self.len();
        if n == 0 {
            return None;
        }
        let at = x - seen.left + seen.bounds[seen.first];
        // 左边缘不超过 `at` 的字符里最靠右的那个
        let passed = seen.bounds.partition_point(|&b| b <= at);
        Some(passed.saturating_sub(1).min(n - 1))
    }

    /// 窗口里横坐标 `x` 处最近的字符边界。换算不了（见 [`Input::seen`]）返回 `None`。
    fn boundary_at(&self, x: i32) -> Option<usize> {
        let seen = self.seen()?;
        let n = self.len();
        let at = x - seen.left + seen.bounds[seen.first];
        // 第一个比 `at` 靠右的边界；落点是它与前一个里更近的
        let next = seen.bounds.partition_point(|&b| b <= at);
        Some(match next {
            0 => 0,
            k if k > n => n,
            k => {
                if at - seen.bounds[k - 1] <= seen.bounds[k] - at {
                    k - 1
                } else {
                    k
                }
            }
        })
    }

    /// 鼠标点在窗口横坐标 `x` 处：光标落到那里（换算不了就落在末尾），选区收起。
    pub(super) fn click(&mut self, x: i32) {
        let to = self.boundary_at(x).unwrap_or_else(|| self.len());
        self.collapse(to);
    }

    /// 按着左键把鼠标拖到窗口横坐标 `x` 处：光标跟过去，选区从按下的地方拉到那里。
    /// 换算不了位置（还没画过、输入法正在编辑）就原地不动。
    pub(super) fn drag_to(&mut self, x: i32) {
        let Some(to) = self.boundary_at(x) else {
            return;
        };
        self.anchor.get_or_insert(self.caret);
        self.caret = to;
    }

    /// 拖着选字时指针停在框外：选区的活动一端再往那一侧走 `by` 个字符（负数往左），
    /// 另一端仍留在按下的地方。光标真的走动了返回真。
    pub(super) fn drag_by(&mut self, by: isize) -> bool {
        let to = self.caret.saturating_add_signed(by).min(self.len());
        if to == self.caret {
            return false;
        }
        self.anchor.get_or_insert(self.caret);
        self.caret = to;
        true
    }

    /// 双击窗口横坐标 `x` 处：选中压着的那个字所在的词（见 [`kind`]）。
    /// 框是空的就什么也不选；换算不了位置（还没画过、输入法正在编辑）就当一次普通的点击。
    pub(super) fn select_word_at(&mut self, x: i32) {
        let Some(at) = self.char_at(x) else {
            return self.click(x);
        };
        let chars: Vec<Kind> = self.text.chars().map(kind).collect();
        let same = |k: &usize| chars[*k] == chars[at];
        let lo = (0..at).rev().take_while(same).last().unwrap_or(at);
        let hi = (at + 1..chars.len()).take_while(same).last().unwrap_or(at) + 1;
        self.select(lo, hi);
    }
}

/// 字符属于哪一类：同一类连着的字符算一个词。汉字、平假名、片假名各自成类（日文里词的边界
/// 大多就落在文字种类变化的地方，中文没有空格也只能连成一段），其余的字母数字下划线连成一类，
/// 空白连成一类；标点符号只有重复的同一个字符才连在一起（`...` 是一个词，`()` 是两个）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Space,
    Word,
    Han,
    Hiragana,
    Katakana,
    Mark(char),
}

fn kind(c: char) -> Kind {
    match c {
        c if c.is_whitespace() => Kind::Space,
        // 汉字：基本区与扩展区、兼容汉字，以及夹在汉字词里的々、〇
        '\u{3005}' | '\u{3007}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' => Kind::Han,
        '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{2FA1F}' => Kind::Han,
        '\u{3040}'..='\u{309F}' => Kind::Hiragana,
        // 片假名：含长音符ー、半角、小号扩展，不含中点・（它是词与词之间的分隔）
        '\u{30A1}'..='\u{30FA}' | '\u{30FC}'..='\u{30FF}' => Kind::Katakana,
        '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}' => Kind::Katakana,
        c if c.is_alphanumeric() || c == '_' => Kind::Word,
        c => Kind::Mark(c),
    }
}

/// Word-start character indices of `text` under the same word definition the
/// mouse double-click selects with (`kind`): wherever the character class
/// changes, a new word begins. Index 0 is a word start implicitly, so it is
/// not listed. The accessibility tree's word navigation must agree with the
/// editor's own notion of a word, or the reading cursor and the selection
/// would split the text differently.
#[cfg_attr(
    not(all(feature = "a11y", any(windows, target_os = "macos"))),
    allow(dead_code)
)]
pub(super) fn word_starts(text: &str) -> Vec<usize> {
    let kinds: Vec<Kind> = text.chars().map(kind).collect();
    (1..kinds.len())
        .filter(|&i| kinds[i] != kinds[i - 1])
        .collect()
}

/// 文字框里看得见的一段。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Window {
    /// 画出来的第一个字符，和最后一个字符之后（字符下标，含头不含尾）。
    pub first: usize,
    pub last: usize,
    /// 光标相对第一个字符左边缘的横向偏移。
    pub caret_x: i32,
}

/// 在宽 `room` 的框里把光标露出来。`bounds[k]` 是前 k 个字符的宽度（长度比字符数多一，递增），
/// `from` 是上一次画出来的第一个字符。文字放得下就从头画；放不下，就只在光标要跑出框时才滚——
/// 光标出了右边缘，把它刚好挪到右边缘；出了左边缘，挪到左边缘；光标在框里就原样不动。
/// 一次挪整个字符。文字删短了，右边也不留空：能多露出左边的字就往回滚。
pub(super) fn visible(bounds: &[i32], caret: usize, room: i32, from: usize) -> Window {
    let n = bounds.len().saturating_sub(1);
    let caret = caret.min(n);
    let at = |k: usize| bounds.get(k).copied().unwrap_or(0);
    // 光标自己占一个像素，也要留出来：从第 `reach(k)` 个字符画起，第 k 个字符之前的边界才露得出来
    let reach = |k: usize| bounds.partition_point(|&b| b < at(k) - room + 1);
    let first = from.max(reach(caret)).min(caret).min(reach(n));
    let last = (first..=n)
        .take_while(|&k| at(k) - at(first) <= room)
        .last()
        .unwrap_or(first);
    Window {
        first,
        last,
        caret_x: at(caret) - at(first),
    }
}

#[cfg(test)]
mod tests;
