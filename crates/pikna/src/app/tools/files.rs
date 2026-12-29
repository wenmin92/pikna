//! 文件列表工具：列出当前文件夹（或压缩包）里的全部图像，可以按名字筛，选一张转到它。
//!
//! 翻页只能一张张走，文件夹里有几百张图时想直接去某一张，就用这个面板：
//! 名字框里键入就筛（不分大小写，空格隔开几个词表示都要有）；写成 `#12` 是直接转到第 12 张；
//! 焦点在名字框里时上下键与翻页键照样挪动下面的列表（见 [`Tool::steer`]）；
//! 回车、“转到”或双击一行，转到选中的那一张。
//!
//! 面板只管挑；真的去换图（有未保存的修改要先问用户）是 `App` 的事，见 [`Outcome::Goto`]。

use super::{Outcome, Tool};
use crate::i18n::{tr, tr_fmt};
use crate::source::{self, Source};
use crate::ui::form::{self, Button, Event, Field, Form, Item, Role};

// 表单里各字段的位置。
pub(super) const QUERY: usize = 0;
pub(super) const LIST: usize = 1;
const STATUS: usize = 2;

/// 面板的宽度（紧凑字号的倍数）。
const WIDTH_EM: f32 = 26.0;
/// 列表露出几行。
const ROWS: usize = 12;
/// 名字框最多容纳的字符数。
const QUERY_CHARS: usize = 80;
/// 状态行里最多引用筛选词的几个字符：词太长会把状态行撑成两行，面板的高度就跟着跳。
const QUOTE_CHARS: usize = 10;

/// 名字框里写的是什么。
#[derive(Debug, PartialEq, Eq)]
enum Query {
    /// 空的：全部都要。
    All,
    /// `#12`：第 12 张（从 1 数起）。数得太大放不下的写成 0，什么也对不上。
    Position(usize),
    /// 几个词（已转成小写），名字里要都有。
    Terms(Vec<String>),
}

fn parse(typed: &str) -> Query {
    let typed = typed.trim();
    if let Some(rest) = typed.strip_prefix('#') {
        let rest = rest.trim();
        if rest.is_empty() {
            return Query::All;
        }
        if rest.chars().all(|c| c.is_ascii_digit()) {
            return Query::Position(rest.parse().unwrap_or(0));
        }
    }
    let terms: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        Query::All
    } else {
        Query::Terms(terms)
    }
}

/// 筛出来的各项在 `folded`（小写的名字，按翻页的顺序）里的序号，顺序不变。
fn matching(folded: &[String], query: &Query) -> Vec<usize> {
    match query {
        Query::All => (0..folded.len()).collect(),
        Query::Position(n) if (1..=folded.len()).contains(n) => vec![n - 1],
        Query::Position(_) => Vec::new(),
        Query::Terms(terms) => folded
            .iter()
            .enumerate()
            .filter(|(_, name)| terms.iter().all(|t| name.contains(t.as_str())))
            .map(|(i, _)| i)
            .collect(),
    }
}

/// 状态行：筛出了几张、一共几张。
fn status(query: &Query, typed: &str, shown: usize, total: usize) -> String {
    match query {
        Query::All => tr_fmt!("共 {total} 张", total = total),
        Query::Position(n) if shown == 0 => {
            tr_fmt!("没有第 {n} 张（共 {total} 张）", n = n, total = total)
        }
        Query::Position(n) => tr_fmt!("第 {n} 张（共 {total} 张）", n = n, total = total),
        Query::Terms(_) if shown == 0 => {
            let typed = typed.trim();
            let mut quoted: String = typed.chars().take(QUOTE_CHARS).collect();
            if typed.chars().count() > QUOTE_CHARS {
                quoted.push('…');
            }
            tr_fmt!(
                "没有名字里带“{quoted}”的（共 {total} 张）",
                quoted = quoted,
                total = total
            )
        }
        Query::Terms(_) => tr_fmt!(
            "筛出 {shown} 张（共 {total} 张）",
            shown = shown,
            total = total
        ),
    }
}

/// 列表里一项在面板上叫什么：文件只写文件名（目录大家都一样）；压缩包里的条目写它在包里的路径
/// （同名的文件可以在不同的子目录里）。
pub(super) fn name_of(src: &Source) -> String {
    match src {
        Source::File(path) => source::file_name(path),
        Source::Entry { name, .. } => name.clone(),
        Source::Pasted(_) | Source::Page { .. } => src.label(),
    }
}

/// 列表里的各行：名字，右边暗色的是它在翻页顺序里的序号（从 1 数起）。
fn rows(names: &[String], shown: &[usize]) -> Vec<Item> {
    shown
        .iter()
        .map(|&i| Item::new(&names[i], &(i + 1).to_string()))
        .collect()
}

pub(super) struct State {
    /// 列表里每一项的名字，按翻页的顺序。
    names: Vec<String>,
    /// 同样的名字，转成了小写（筛选时不分大小写）。
    folded: Vec<String>,
    /// 眼下筛出来的各项，在 `names` 里的序号。
    shown: Vec<usize>,
    /// 现在正看着的那一张的序号：筛选词清空时，选中它。
    current: usize,
}

/// 打开面板：`names` 是列表里每一项的名字（按翻页的顺序），`current` 是正看着的那一张。
/// 一开始列出全部，选中的是正看着的那一张。
pub(super) fn open(names: Vec<String>, current: usize) -> Tool {
    let folded: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let shown: Vec<usize> = (0..names.len()).collect();
    let mut form = Form::new(
        tr("文件列表"),
        vec![
            Field::input(tr("查找"), "", QUERY_CHARS).with_hint(tr("名字的一部分；#12 是第 12 张")),
            Field::list_of(rows(&names, &shown), current, ROWS).with_full_height(),
            Field::text(&status(&Query::All, "", names.len(), names.len())),
            Field::buttons(vec![
                Button::new("go", tr("转到"), Role::Primary),
                Button::new("close", tr("关闭"), Role::Cancel),
            ]),
        ],
    );
    form.set_compact(true);
    form.set_width(WIDTH_EM);
    let state = State {
        names,
        folded,
        shown,
        current,
    };
    Tool::new(form, super::State::Files(state))
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => {}
            Event::Changed(QUERY) => self.refilter(form),
            Event::Changed(_) => {}
            Event::Button("go") => {
                if let Some(&index) = self.shown.get(form.selected(LIST)) {
                    return Outcome::Goto(index);
                }
            }
            // 筛选词还在名字框里时，Esc 先把它清掉，再按一下才关面板（和设置窗口的搜索框一样）
            Event::Cancel | Event::Button("close") => {
                if form.focused() == Some(QUERY) && !form.input(QUERY).is_empty() {
                    form.set_text(QUERY, "");
                    self.refilter(form);
                } else {
                    return Outcome::Close;
                }
            }
            Event::Button(_) => {}
        }
        Outcome::Stay
    }

    /// 名字框里的词变了：按它重新列。筛着的时候选中第一项（回车就去最靠前的那一张）；
    /// 词清空了，选回正看着的那一张。
    fn refilter(&mut self, form: &mut Form) {
        let typed = form.input(QUERY).to_string();
        let query = parse(&typed);
        self.shown = matching(&self.folded, &query);
        let at = match query {
            Query::All => self.shown.iter().position(|&i| i == self.current),
            Query::Position(_) | Query::Terms(_) => None,
        };
        form.set_items(LIST, rows(&self.names, &self.shown));
        form.set_selected(LIST, at.unwrap_or(0));
        form.set_text(
            STATUS,
            &status(&query, &typed, self.shown.len(), self.names.len()),
        );
        form.set_enabled("go", !self.shown.is_empty());
    }
}

impl Tool {
    /// 焦点在名字框里时，上下键与翻页键挪动下面的列表（名字框是一行字，本来用不着这几个键）。
    /// 文件列表与命令面板都是“上面一个名字框、下面一个列表”，在名字框里按这几个键就挪列表。
    /// 返回挪动引起的事件；这一下不是它的事（别的面板、焦点不在名字框里、别的按键）是 `None`。
    pub(super) fn steer(&mut self, key: form::Key, mods: form::Mods) -> Option<Event> {
        let on_picker = matches!(
            self.state,
            super::State::Files(_) | super::State::Palette(_)
        );
        let moves = matches!(
            key,
            form::Key::Up | form::Key::Down | form::Key::PageUp | form::Key::PageDown
        );
        if !on_picker || !moves || mods.ctrl || mods.alt || self.form.focused() != Some(QUERY) {
            return None;
        }
        // 借一下列表的焦点让它自己处理按键（标题行、滚动、到头不动都已经有了），再还给名字框
        self.form.focus_on(LIST);
        let ev = self.form.key(key, mods);
        self.form.focus_on(QUERY);
        Some(ev)
    }

    /// 在窗口里 `part`（见 [`Form::part_at`]）处连着按了两下左键，这就是要转到的意思吗：
    /// 文件列表里双击一行转到它，命令面板里双击一行执行它。
    pub(super) fn double_click_acts(&self, part: Option<(usize, usize)>) -> bool {
        matches!(
            self.state,
            super::State::Files(_) | super::State::Palette(_)
        ) && part.is_some_and(|(field, _)| field == LIST)
    }
}

#[cfg(test)]
mod tests;
