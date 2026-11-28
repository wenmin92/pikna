//! 在识别出的文字上选字：按下、拖动怎么变成选区，选区怎么变成文字。纯逻辑，不碰界面。
//!
//! 选区在每一行上是连着的一段字（也可以一个字也不选）。几种选法：
//!
//! - **按阅读的顺序**：从一个插入点（[`Caret`]）到另一个，中间的整行都选上；在图上拖动就是这样选的；
//! - **框选**：中心落在框里的字，适合多栏的页面与表格；
//! - **整个词、整行、全部**：双击、三击与全选。
//!
//! 每个字在图里的框来自 [`glyphs`]：引擎给了词的外框就以词为准，没给就把整行匀着分。

use super::glyphs::{self, Glyph};
use super::{layout, Line};

/// 插入点：第 `line` 行里第 `ch` 个字之前（`ch` 等于这一行的字数就是行尾）。
/// 先比行、再比字，就是阅读的先后。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Caret {
    pub line: usize,
    pub ch: usize,
}

/// 一行字：每个字、每个字的框，以及引擎说的整行外框。
struct Row {
    chars: Vec<char>,
    glyphs: Vec<Glyph>,
    frame: Glyph,
    vertical: bool,
}

impl Row {
    fn of(line: &Line) -> Row {
        Row {
            chars: line.text.chars().collect(),
            glyphs: glyphs::of(line),
            frame: Glyph::of_rect(line.rect),
            vertical: glyphs::is_vertical(line),
        }
    }

    /// 这一行全部的字；一个字也没有就是 `None`。
    fn whole(&self) -> Option<(usize, usize)> {
        (!self.chars.is_empty()).then_some((0, self.chars.len()))
    }

    /// 选中的 `[起, 止)` 那一段字（越界的压回这一行里）。
    fn slice(&self, from: usize, to: usize) -> &[char] {
        let to = to.min(self.chars.len());
        &self.chars[from.min(to)..to]
    }

    /// 指针在 `at` 处，沿着字排的方向看，在第几个字之前。
    fn before(&self, at: (f64, f64)) -> usize {
        let n = self.glyphs.partition_point(|g| {
            let c = g.centre();
            if self.vertical {
                c.1 < at.1
            } else {
                c.0 < at.0
            }
        });
        n.min(self.chars.len())
    }
}

/// 点 `at` 到框 `frame` 的距离（点在框里是 0）。
fn gap(frame: &Glyph, at: (f64, f64)) -> f64 {
    let dx = (frame.x0 - at.0).max(at.0 - frame.x1).max(0.0);
    let dy = (frame.y0 - at.1).max(at.1 - frame.y1).max(0.0);
    dx.hypot(dy)
}

fn area(frame: &Glyph) -> f64 {
    (frame.x1 - frame.x0) * (frame.y1 - frame.y0)
}

/// 字的类别：空白、汉字与假名、别的字母与数字、标点符号。双击选词时同一类连着的算一个词。
fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if layout::is_cjk(c) && c.is_alphanumeric() {
        1
    } else if c.is_alphanumeric() || c == '_' {
        2
    } else {
        3
    }
}

/// 第 `at` 个字所在的“词”：同一类的字连成的一段 `[起, 止)`。
fn word_range(chars: &[char], at: usize) -> (usize, usize) {
    let Some(&here) = chars.get(at.min(chars.len().saturating_sub(1))) else {
        return (0, 0);
    };
    let at = at.min(chars.len() - 1);
    let kind = class(here);
    let mut from = at;
    while from > 0 && class(chars[from - 1]) == kind {
        from -= 1;
    }
    let mut to = at + 1;
    while to < chars.len() && class(chars[to]) == kind {
        to += 1;
    }
    (from, to)
}

/// 一次识别结果上的选区。
pub struct Picker {
    rows: Vec<Row>,
    /// 与 `rows` 一一对应：这一行选中的那一段字 `[起, 止)`，没选就是 `None`。
    picked: Vec<Option<(usize, usize)>>,
}

impl Picker {
    /// `lines` 的选区：一开始全选。
    pub fn new(lines: &[Line]) -> Picker {
        let mut picker = Picker {
            rows: lines.iter().map(Row::of).collect(),
            picked: Vec::new(),
        };
        picker.select_all();
        picker
    }

    pub fn select_all(&mut self) {
        self.picked = self.rows.iter().map(Row::whole).collect();
    }

    pub fn clear(&mut self) {
        self.picked = vec![None; self.rows.len()];
    }

    /// 只选第 `line` 行（整行）。
    pub fn select_line(&mut self, line: usize) {
        self.clear();
        if let Some(row) = self.rows.get(line) {
            self.picked[line] = row.whole();
        }
    }

    /// 换成 `picked`；返回选区有没有变（拖动时据此决定要不要重画）。
    fn replace(&mut self, picked: Vec<Option<(usize, usize)>>) -> bool {
        let changed = picked != self.picked;
        self.picked = picked;
        changed
    }

    /// 按阅读的顺序选 `a` 到 `b` 之间的字（谁在前都行）：头一行从插入点到行尾，中间整行，最后一行从行首到插入点。
    /// 返回选区有没有变。
    pub fn select_between(&mut self, a: Caret, b: Caret) -> bool {
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let picked = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                if i < start.line || i > end.line {
                    return None;
                }
                let n = row.chars.len();
                let from = if i == start.line { start.ch.min(n) } else { 0 };
                let to = if i == end.line { end.ch.min(n) } else { n };
                (from < to).then_some((from, to))
            })
            .collect();
        self.replace(picked)
    }

    /// 框选：选中心落在 `a`、`b` 两点围出的框里的字（每行取头一个到最后一个，连成一段）。
    /// 返回选区有没有变。
    pub fn select_in(&mut self, a: (f64, f64), b: (f64, f64)) -> bool {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
        let inside = |g: &Glyph| {
            let (cx, cy) = g.centre();
            (x0..=x1).contains(&cx) && (y0..=y1).contains(&cy)
        };
        let picked = self
            .rows
            .iter()
            .map(|row| {
                let first = row.glyphs.iter().position(inside)?;
                let last = row.glyphs.iter().rposition(inside)?;
                Some((first, last + 1))
            })
            .collect();
        self.replace(picked)
    }

    /// 选 `at` 处的那个词（同一类的字连成的一段，见 [`class`]）；那里没有字就什么也不改。
    pub fn select_word_at(&mut self, at: (f64, f64)) {
        let Some((line, ch)) = self.char_at(at) else {
            return;
        };
        self.clear();
        let (from, to) = word_range(&self.rows[line].chars, ch);
        self.picked[line] = (from < to).then_some((from, to));
    }

    /// 离 `at` 最近的那一行：点在框里的算最近，叠着的取面积小的。
    fn nearest(&self, at: (f64, f64)) -> Option<usize> {
        (0..self.rows.len()).min_by(|&i, &j| {
            let (a, b) = (&self.rows[i].frame, &self.rows[j].frame);
            gap(a, at)
                .total_cmp(&gap(b, at))
                .then_with(|| area(a).total_cmp(&area(b)))
        })
    }

    /// 指针在图里 `at` 处该落在哪个插入点：最近的一行里、按指针在字排方向上的位置数出来。
    pub fn caret_at(&self, at: (f64, f64)) -> Option<Caret> {
        let line = self.nearest(at)?;
        Some(Caret {
            line,
            ch: self.rows[line].before(at),
        })
    }

    /// 指针压着的那个字：最近的一行里、在字排方向上盖住指针的字（指针在行外就取头一个或最后一个）。
    pub fn char_at(&self, at: (f64, f64)) -> Option<(usize, usize)> {
        let line = self.nearest(at)?;
        let row = &self.rows[line];
        let last = row.glyphs.len().checked_sub(1)?;
        let ch = row.glyphs.partition_point(|g| {
            if row.vertical {
                g.y1 <= at.1
            } else {
                g.x1 <= at.0
            }
        });
        Some((line, ch.min(last)))
    }

    /// `at` 落在哪一行的框里（框向四周放宽 `slack` 个像素）；几行叠在一起时取面积最小的。
    pub fn line_at(&self, at: (f64, f64), slack: f64) -> Option<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                let f = &row.frame;
                at.0 >= f.x0 - slack
                    && at.0 <= f.x1 + slack
                    && at.1 >= f.y0 - slack
                    && at.1 <= f.y1 + slack
            })
            .min_by(|(_, a), (_, b)| area(&a.frame).total_cmp(&area(&b.frame)))
            .map(|(i, _)| i)
    }

    /// 第 `line` 行选中的那一段字 `[起, 止)`。
    pub fn range(&self, line: usize) -> Option<(usize, usize)> {
        self.picked.get(line).copied().flatten()
    }

    /// 第 `line` 行是不是整行都选中了。
    pub fn is_whole(&self, line: usize) -> bool {
        match (self.range(line), self.rows.get(line)) {
            (Some(picked), Some(row)) => Some(picked) == row.whole(),
            _ => false,
        }
    }

    /// 是不是每一行都整行选中了（也就是“全选”）。
    pub fn is_all(&self) -> bool {
        (0..self.rows.len()).all(|i| self.is_whole(i))
    }

    /// 第 `line` 行选中的那一段在图里的外框（给画选中的高亮用）。
    pub fn highlight(&self, line: usize) -> Option<Glyph> {
        let (from, to) = self.range(line)?;
        let row = self.rows.get(line)?;
        let to = to.min(row.glyphs.len());
        row.glyphs
            .get(from.min(to)..to)?
            .iter()
            .copied()
            .reduce(|a, b| a.union(&b))
    }

    /// 选中的文字，一行一段（两头的空白去掉，空的不要）。
    pub fn pieces(&self) -> Vec<String> {
        self.rows
            .iter()
            .zip(&self.picked)
            .filter_map(|(row, range)| {
                let (from, to) = (*range)?;
                let text: String = row.slice(from, to).iter().collect();
                let text = text.trim();
                (!text.is_empty()).then(|| text.to_string())
            })
            .collect()
    }

    /// 选中了几个字（不算空白）。
    pub fn picked_chars(&self) -> usize {
        self.rows
            .iter()
            .zip(&self.picked)
            .filter_map(|(row, range)| range.map(|(from, to)| row.slice(from, to)))
            .map(|chars| chars.iter().filter(|c| !c.is_whitespace()).count())
            .sum()
    }

    /// 选中的是不是都是整行（没有只选了半行的）。
    pub fn only_whole_lines(&self) -> bool {
        (0..self.rows.len()).all(|i| self.range(i).is_none() || self.is_whole(i))
    }

    /// 第一行有选中的字的行（列表里的高亮跟着它）。
    pub fn first_picked(&self) -> Option<usize> {
        self.picked.iter().position(Option::is_some)
    }
}

#[cfg(test)]
mod tests;
