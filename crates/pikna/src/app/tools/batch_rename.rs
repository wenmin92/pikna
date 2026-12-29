//! 批量重命名工具：按一条规则给当前文件夹里的全部图像改名。
//!
//! 规则由几个框填出来：新名字的模板（`{name}` 原名、`{n}` 序号、`{date}` `{time}` 修改时间、
//! `{folder}` 文件夹名）、查找与替换、序号从几开始与补几位、扩展名的大小写。框里每改一个字，
//! 下面的列表就按新规则重新排一遍预览（新名字在左，原名在右），哪些名字有问题也当场标出来；
//! 有一个有问题，“重命名”就不让按——要么全改，要么一个也不改。
//!
//! 面板只管算与看（见 [`crate::rename::batch::plan`]）；真的去改、改完同步列表与缓存、
//! 撤销上一批是 `App` 的事（见 `app::files`）——那要碰磁盘，也可能失败，失败的原因再交回面板显示
//! （见 [`show_failure`]），面板留在原地让人接着改。

use std::path::PathBuf;

use super::{Outcome, Tool};
use crate::i18n::{n_, tr, tr_fmt, trn, Msg};
use crate::rename::batch::{self, Entry, ExtCase, Plan, Rule, Verdict};
use crate::source::file_name;
use crate::ui::form::layout::wrapped;
use crate::ui::form::{Button, Event, Field, Form, Item, Role};

// 表单里各字段的位置（第 0 项是顶上的用法说明）。
const PATTERN: usize = 1;
const FIND: usize = 2;
const REPLACE: usize = 3;
const START: usize = 4;
const DIGITS: usize = 5;
const EXT: usize = 6;
const LIST: usize = 7;
const STATUS: usize = 8;
const NOTE: usize = 9;

/// 面板的宽度（紧凑字号的倍数）。
const WIDTH_EM: f32 = 36.0;
/// 提示折行的宽度：比面板窄一点，留出两边的空白。
const WRAP_EM: f32 = WIDTH_EM - 4.0;
/// 预览列表露出几行。
const ROWS: usize = 8;
/// 提示区固定几行：问题、失败的原因长短不一，面板的高度不能跟着跳。
const NOTE_LINES: usize = 3;
/// 查找与替换框最多容纳的字符数。
const TEXT_CHARS: usize = 80;
/// 面板顶上一直写着的用法。
const HELP_TEXT: Msg = n_("{name} 原名 {n} 序号 {date} {time} 修改时间 {folder} 文件夹");

pub(super) struct State {
    /// 这批文件是画廊里选出来的（不是整个文件夹）：状态行的计数照实说“选中的”。
    selection: bool,
    /// 要改名的文件，按翻页的顺序（序号就按这个顺序排）；`modified` 要等模板用上日期或时间才去读。
    entries: Vec<Entry>,
    /// 修改时间读过了（读一次就够，改模板不必重读）。
    times_read: bool,
    /// 同一个文件夹里不在这一批里的东西的名字：新名字不能和它们重。
    others: Vec<String>,
    /// 按现在的规则算出的计划；模板写得不对是 `None`。
    plan: Option<Plan>,
}

/// 打开面板：`paths` 是要改名的文件（按翻页的顺序），`others` 是它们所在的文件夹里别的东西的名字，
/// `rule` 是起点（配置里的默认规则），`undoable` 是上一批改名还能撤销几个（没有就不放“撤销”按钮）。
pub(super) fn open(
    paths: Vec<PathBuf>,
    others: Vec<String>,
    rule: &Rule,
    undoable: Option<usize>,
    selection: bool,
) -> Tool {
    let mut buttons = vec![Button::new("ok", tr("重命名"), Role::Primary)];
    if let Some(count) = undoable {
        buttons.push(Button::new(
            "undo",
            &trn!(count, "撤销上次（{count} 个）", count = count),
            Role::Normal,
        ));
    }
    buttons.push(Button::new("close", tr("关闭"), Role::Cancel));
    let labels: Vec<&str> = ExtCase::ALL.iter().map(|case| case.label()).collect();
    let ext = ExtCase::ALL
        .iter()
        .position(|case| *case == rule.ext)
        .unwrap_or_default();
    let mut form = Form::new(
        tr("批量重命名"),
        vec![
            Field::text(HELP_TEXT.tr()),
            Field::input(tr("新名字"), &rule.pattern, batch::MAX_PATTERN_CHARS)
                .with_hint(batch::DEFAULT_PATTERN),
            Field::input(tr("查找"), &rule.find, TEXT_CHARS),
            Field::input(tr("替换为"), &rule.replace, TEXT_CHARS),
            Field::number(
                tr("起始序号"),
                0,
                batch::MAX_START as i64,
                i64::try_from(rule.start).unwrap_or(0),
                "",
            ),
            Field::number(
                tr("序号位数"),
                1,
                batch::MAX_DIGITS as i64,
                i64::try_from(rule.digits).unwrap_or(1),
                tr(" 位"),
            ),
            Field::choice(tr("扩展名"), &labels, ext),
            Field::list_of(Vec::new(), 0, ROWS).with_full_height(),
            Field::text(""),
            Field::lead(&padded("")),
            Field::buttons(buttons),
        ],
    );
    form.set_compact(true);
    form.set_width(WIDTH_EM);
    // 模板先整个选中：直接键入就换掉它
    form.select_range(PATTERN, 0, rule.pattern.chars().count());
    let entries = paths
        .into_iter()
        .map(|path| Entry {
            path,
            modified: None,
        })
        .collect();
    let mut state = State {
        selection,
        entries,
        times_read: false,
        others,
        plan: None,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::BatchRename(state))
}

/// 去改名没有成功：把原因写在面板里。面板留着，规则还在框里，改一改可以再试。
pub(super) fn show_failure(form: &mut Form, why: &str) {
    show_note(form, why);
}

/// 把一段话写进提示区：折行，凑足固定的行数（太长的在最后一行末尾加省略号）。
fn show_note(form: &mut Form, text: &str) {
    form.set_text(NOTE, &padded(text));
    form.relayout();
}

fn padded(text: &str) -> String {
    let mut lines: Vec<String> = wrapped(text, WRAP_EM).lines().map(str::to_string).collect();
    if lines.len() > NOTE_LINES {
        lines.truncate(NOTE_LINES);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    lines.resize(NOTE_LINES, " ".to_string());
    lines.join("\n")
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => {}
            Event::Cancel | Event::Button("close") => return Outcome::Close,
            Event::Button("ok") => {
                if let Some(plan) = self.plan.as_ref().filter(|plan| plan.is_ready()) {
                    return Outcome::BatchRename(plan.moves());
                }
            }
            Event::Button("undo") => return Outcome::BatchUndo,
            Event::Button(_) => {}
            // 在预览里选哪一行不影响什么
            Event::Changed(LIST) => {}
            // 规则变了：预览跟着变（上一次改名失败的原因也就此作废）
            Event::Changed(_) => self.refresh(form),
        }
        Outcome::Stay
    }

    /// 框里现在填的规则。
    fn rule(form: &Form) -> Rule {
        Rule {
            pattern: form.input(PATTERN).to_string(),
            find: form.input(FIND).to_string(),
            replace: form.input(REPLACE).to_string(),
            start: u64::try_from(form.number(START)).unwrap_or(0),
            digits: usize::try_from(form.number(DIGITS)).unwrap_or(1),
            ext: ExtCase::ALL
                .get(form.selected(EXT))
                .copied()
                .unwrap_or_default(),
        }
    }

    /// 按框里现在的规则重新算一遍：刷新预览、状态与提示，并启用或停用“重命名”按钮。
    fn refresh(&mut self, form: &mut Form) {
        let rule = Self::rule(form);
        // 模板里用上日期或时间才去读各文件的修改时间（文件多时读一遍要点工夫，不用就不读）
        if !self.times_read && batch::needs_time(&rule.pattern) {
            for entry in &mut self.entries {
                entry.modified = batch::modified_of(&entry.path);
            }
            self.times_read = true;
        }
        let total = self.entries.len();
        match batch::plan(&self.entries, &rule, &self.others) {
            Ok(plan) => {
                let first_problem = plan.items.iter().position(|item| item.verdict.is_problem());
                form.set_items(LIST, rows(&plan));
                // 有问题的话，预览停在第一个有问题的那一行，一眼就看得到
                if let Some(at) = first_problem {
                    form.set_selected(LIST, at);
                }
                form.set_text(STATUS, &status(&plan, self.selection));
                show_note(form, &first_problem_note(&plan));
                form.set_enabled("ok", plan.is_ready());
                self.plan = Some(plan);
            }
            Err(why) => {
                let items = self
                    .entries
                    .iter()
                    .map(|entry| Item::dimmed(&file_name(&entry.path), ""))
                    .collect();
                form.set_items(LIST, items);
                form.set_text(
                    STATUS,
                    &tr_fmt!(
                        "{count}：模板写得不对",
                        count = count_phrase(total, self.selection)
                    ),
                );
                show_note(form, &why);
                form.set_enabled("ok", false);
                self.plan = None;
            }
        }
    }
}

/// 预览的各行：能改的，新名字在左、原名（暗色）在右；不用改的整行暗着；有问题的写出毛病。
fn rows(plan: &Plan) -> Vec<Item> {
    plan.items
        .iter()
        .map(|item| match &item.verdict {
            Verdict::Ready => Item::new(&item.new, &format!("← {}", item.old)),
            Verdict::Same => Item::dimmed(&item.old, tr("不变")),
            problem => {
                // 算不出新名字的（读不出修改时间）就写原名
                let shown = if item.new.is_empty() {
                    &item.old
                } else {
                    &item.new
                };
                Item::new(shown, &problem.explain())
            }
        })
        .collect()
}

/// 计数怎么开头：整个文件夹的一批是“共 N 个”，画廊里选出来的照实说“选中的 N 个”。
fn count_phrase(total: usize, selection: bool) -> String {
    if selection {
        tr_fmt!("选中的 {total} 个", total = total)
    } else {
        tr_fmt!("共 {total} 个", total = total)
    }
}

/// 状态行：一共几个、改几个、有几个问题。
fn status(plan: &Plan, selection: bool) -> String {
    let total = plan.items.len();
    let count = count_phrase(total, selection);
    let problems = plan.problems();
    if problems > 0 {
        tr_fmt!(
            "{count}：{problems} 个有问题，有问题就一个也不改",
            count = count,
            problems = problems
        )
    } else if plan.changes() == 0 {
        tr_fmt!("{count}：名字都不用改", count = count)
    } else {
        tr_fmt!(
            "{count}：改 {plan} 个，不变 {unchanged} 个",
            count = count,
            plan = plan.changes(),
            unchanged = plan.unchanged(),
        )
    }
}

/// 提示区：第一个有问题的文件与毛病；没有问题就是空的。
fn first_problem_note(plan: &Plan) -> String {
    plan.items
        .iter()
        .find(|item| item.verdict.is_problem())
        .map(|item| tr_fmt!("“{}”：{}", item.old, item.verdict.explain()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
