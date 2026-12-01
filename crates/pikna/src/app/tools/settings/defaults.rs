//! 设置窗口的“默认程序”页（Windows）：勾上要设成默认看图软件的格式，一键设成默认。
//!
//! 勾的是几组常见的组合（[`PRESETS`]），底下再有一个框自己写别的格式或扩展名；写法与命令行
//! `pikna set-default`、配置里的 `default_app.formats` 是同一种格式表达式（见 [`choice`]），
//! 三条路改的是同一个设置。
//!
//! “设为默认”是实验性的：直接写系统记用户选择的那一项，系统不收就撤回，再退回到“登记并打开系统设置页”
//! （做法与保险见 `platform::assoc::claim` 开头的说明）。真的去改系统的是 `App`（[`Outcome::Defaults`]），
//! 办完把一句话的结果交回来（[`State::defaults_done`]）。

use super::{Job, Outcome, State, BLANK};
use crate::i18n::{lang, n_, tr, tr_fmt, Lang, Msg};
use crate::platform::assoc::choice::{self, PRESETS};
use crate::ui::form::{Button, Field, Form, Role};

/// 这一页的字段位置（接在搜索框与导航树之后）：开头一段说明，接着每组一个勾选框，
/// 然后是写其余格式的输入框、一段两行的提示、分隔线与按钮。
const INTRO: usize = super::SHARED;
pub(super) const FIRST: usize = INTRO + 1;
const EXTRA: usize = FIRST + PRESETS.len();
pub(super) const NOTE: usize = EXTRA + 1;
#[cfg(test)]
pub(super) const BUTTONS: usize = NOTE + 2;

const INTRO_TEXT: Msg = n_("勾上要设成默认看图软件的格式，再点“设为默认”。\n\
     实验性做法：直接写系统的“用户选择”；系统不收就撤回，\n\
     退回到登记并打开系统设置页，由你点选。原来的默认程序会记下。");

/// 一条提示拆成两行：第一个“：”或“；”之前是一句话的结果，后面是细节；没有就第二行留空。
/// 永远是两行，面板的高度才不会跟着内容跳；太长的行由表单画成省略号。
fn two_lines(text: &str) -> String {
    // 中文的冒号与分号是全角的，后面不留空格；英文是半角的，后面跟着空格
    let (marks, gap) = match lang() {
        Lang::Zh => (['：', '；'], ""),
        Lang::En => ([':', ';'], " "),
    };
    match text.split_once(marks) {
        Some((head, rest)) => format!("{head}\n{}", rest.strip_prefix(gap).unwrap_or(rest)),
        None => format!("{text}\n "),
    }
}

impl State {
    /// 搜索框里的词在这一页里找得到吗：页名、说明、每组格式的名字与成员都算。
    pub(super) fn defaults_hit(&self) -> bool {
        let mut haystacks = vec![
            tr("默认程序"),
            tr("默认看图软件"),
            tr("格式"),
            tr("扩展名"),
            INTRO_TEXT.tr(),
        ];
        for preset in PRESETS {
            haystacks.push(preset.label.tr());
            haystacks.push(preset.members.tr());
        }
        self.found_in(&haystacks)
    }

    /// 这一页现在显示的格式表达式：这趟改过还没用上的，没有就是配置里的。
    fn defaults_expr(&self) -> String {
        self.draft.clone().unwrap_or_else(|| {
            self.config
                .default_formats
                .clone()
                .unwrap_or_else(|| choice::DEFAULT_FORMATS.to_string())
        })
    }

    pub(super) fn defaults_fields(&self) -> Vec<Field> {
        let (checked, extra) = choice::split(&self.defaults_expr());
        let mut fields = vec![Field::text(INTRO_TEXT.tr())];
        fields.extend(PRESETS.iter().enumerate().map(|(k, preset)| {
            Field::check(
                &tr_fmt!("{}（{}）", preset.label, preset.members),
                checked.contains(&k),
            )
        }));
        fields.push(
            Field::input(tr("其他格式"), &extra, 200)
                .with_hint(tr("格式名或扩展名，如 heic svg；写 -gif 是去掉")),
        );
        fields.push(Field::text(BLANK));
        fields.push(Field::Rule);
        fields.push(Field::buttons(vec![
            // 不设 Primary：回车不该顺手就去改系统的默认程序
            Button::new("claim", tr("设为默认（实验性）"), Role::Normal),
            Button::new("restore", tr("恢复原来的"), Role::Normal),
            Button::new("guide", tr("用系统设置页"), Role::Normal),
            Button::new("close", tr("关闭"), Role::Cancel),
        ]));
        fields
    }

    /// 勾选框与输入框里现在合成的格式表达式（不一定读得懂）。
    fn defaults_typed(&self, form: &Form) -> String {
        let checked: Vec<usize> = (0..PRESETS.len())
            .filter(|k| form.checked(FIRST + k))
            .collect();
        choice::join(&checked, form.input(EXTRA))
    }

    /// 把勾选框与输入框换成 [`State::defaults_expr`] 的样子。
    pub(super) fn show_defaults(&self, form: &mut Form) {
        let (checked, extra) = choice::split(&self.defaults_expr());
        for k in 0..PRESETS.len() {
            form.set_checked(FIRST + k, checked.contains(&k));
        }
        form.set_text(EXTRA, &extra);
    }

    /// 按现在的勾选与输入刷新底下的提示，并启用或停用按钮。
    pub(super) fn refresh_defaults(&self, form: &mut Form) -> String {
        let parsed = choice::parse(&self.defaults_typed(form));
        form.set_enabled("claim", parsed.is_ok());
        form.set_enabled("restore", self.restorable > 0);
        let text = if !self.note.is_empty() {
            self.note.clone()
        } else {
            match parsed {
                Ok(selection) => tr_fmt!("将设成 {}", selection.describe()),
                Err(why) => why,
            }
        };
        two_lines(&text)
    }

    /// 勾了一个框、或输入框里改了字：提示换成新的选择；这一页的选择先记在草稿里（点按钮才真的用上）。
    pub(super) fn defaults_edited(&mut self, form: &mut Form) -> Outcome {
        self.note.clear();
        self.draft = Some(self.defaults_typed(form));
        self.refresh(form);
        Outcome::Stay
    }

    /// 点了这一页的按钮：要改系统的交给 `App` 办（[`Outcome::Defaults`]）。
    pub(super) fn defaults_button(&mut self, form: &mut Form, id: &'static str) -> Outcome {
        self.note.clear();
        let job = match id {
            "claim" => {
                let typed = self.defaults_typed(form);
                match choice::parse(&typed) {
                    Ok(_) => Job::Claim(choice::normalize(&typed)),
                    Err(why) => {
                        self.note = why;
                        self.refresh(form);
                        return Outcome::Stay;
                    }
                }
            }
            "restore" => Job::Restore,
            "guide" => Job::Guide,
            "close" => return Outcome::Close,
            _ => return Outcome::Stay,
        };
        Outcome::Defaults(job)
    }

    /// `App` 办完了 [`Outcome::Defaults`]：把结果（一句话，可以带细节）写在提示里；
    /// `restorable` 是现在还记着多少个扩展名的原默认程序。
    pub(in crate::app::tools) fn defaults_done(
        &mut self,
        form: &mut Form,
        text: String,
        restorable: usize,
    ) {
        self.note = text;
        self.restorable = restorable;
        self.refresh(form);
    }
}
