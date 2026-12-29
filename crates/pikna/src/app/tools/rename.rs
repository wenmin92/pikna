//! 重命名工具：给当前文件改个名字。文字框里先选中扩展名之前的部分，直接键入就换掉名字，
//! 扩展名留着；回车确认。
//!
//! 面板只管名字合不合规矩（见 [`crate::rename`]，输入时就地提示）；真的去改文件、改完同步列表与缓存
//! 是 `App` 的事（见 `app::files`）——那要碰磁盘，也可能失败，失败的原因再交回面板显示
//! （见 [`show_failure`]），面板留在原地让人接着改。

use std::path::{Path, PathBuf};

use super::{Outcome, Tool};
use crate::folder;
use crate::i18n::{tr, tr_fmt};
use crate::rename::{self, Problem};
use crate::source;
use crate::ui::form::{Button, Event, Field, Form, Role};

// 表单里各字段的位置（第 0 行是“原名称”）。
const NAME: usize = 1;
const NOTE: usize = 2;

/// 键入的名字眼下是什么情形。
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// 还是原来的名字（或者只多了两头的空白）：没有可改的。
    Unchanged,
    /// 不能用，原因在 [`Problem`] 里。
    Refused(Problem),
    /// 能改；`warning` 是改之前要提醒一句的话。
    Fine { warning: Option<&'static str> },
}

pub(super) struct State {
    /// 要改名的文件（打开面板那一刻就定了：之后游标挪走、列表重排，改的都是它）。
    target: PathBuf,
    /// 改名之前的文件名。
    old: String,
}

pub(super) fn open(target: &Path) -> Tool {
    let old = source::file_name(target);
    let mut form = Form::new(
        tr("重命名"),
        vec![
            Field::text(&tr_fmt!("原名称  {old}", old = old)),
            Field::input(tr("新名称"), &old, rename::MAX_CHARS),
            Field::lead(""),
            Field::buttons(vec![
                Button::new("ok", tr("重命名"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    // 先选中扩展名之前的部分：直接键入就换掉名字，扩展名留着
    form.select_range(NAME, 0, rename::stem_chars(&old));
    let state = State {
        target: target.into(),
        old,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Rename(state))
}

/// 去改名没有成功：把原因写在面板里。面板留着，名字还在框里，改一改可以再试。
pub(super) fn show_failure(form: &mut Form, why: &str) {
    form.set_text(NOTE, why);
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => {}
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                let name = rename::clean(form.input(NAME)).to_string();
                if matches!(self.judge(&name), Verdict::Fine { .. }) {
                    return Outcome::Rename {
                        target: self.target.clone(),
                        name,
                    };
                }
            }
            Event::Button(_) => {}
            // 改了字：提示跟着变（上一次改名失败的原因也就此作废）
            Event::Changed(_) => self.refresh(form),
        }
        Outcome::Stay
    }

    fn judge(&self, typed: &str) -> Verdict {
        let name = rename::clean(typed);
        if name == self.old {
            return Verdict::Unchanged;
        }
        if let Err(why) = rename::check(name) {
            return Verdict::Refused(why);
        }
        // 原来是能看的图像、改完不是了：翻页的列表只收认得的扩展名，这个文件之后就看不到了
        let hidden =
            folder::is_supported(Path::new(&self.old)) && !folder::is_supported(Path::new(name));
        Verdict::Fine {
            warning: hidden.then_some(tr("扩展名不是图像格式：之后翻页时看不到它")),
        }
    }

    /// 按框里现在的名字刷新提示，并启用或停用“重命名”按钮。
    fn refresh(&self, form: &mut Form) {
        let verdict = self.judge(form.input(NAME));
        let note = match &verdict {
            Verdict::Unchanged => String::new(),
            Verdict::Refused(why) => why.to_string(),
            Verdict::Fine { warning } => warning.unwrap_or_default().to_string(),
        };
        form.set_text(NOTE, &note);
        form.set_enabled("ok", matches!(verdict, Verdict::Fine { .. }));
    }
}

#[cfg(test)]
mod tests;
