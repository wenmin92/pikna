//! 对比参照：把一张图定下来，翻到别的图上去和它比。
//!
//! 平时的对比（见 [`super::edit_view`]）拿这张图改动之前的样子当“另一幅”；定了参照之后，
//! “另一幅”换成这张参照图，翻页也一直留着——一张一张看、每张都和同一张参照比：
//! 挑最接近的一张、看压缩前后差了什么、核对一批图有没有跑偏，都是这个用法。
//!
//! 参照怎么来：把眼前这张图定下来（`set-reference`），或者从文件对话框里挑一个图像文件
//! （`compare-with`，挑好立刻左右分屏）。取消参照（`clear-reference`）之后，又只和改动之前的原图比。
//! 参照图只是拿来看的：不能编辑，也不会被存回去。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::dialog::Purpose;
use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::codec;
use crate::compare::{self, Base, Compare};
use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::jobs::Finished;
use crate::picture::Picture;
use crate::platform::{FileFilter, Request};
use crate::source::Source;
use crate::ui::overlay::Tone;
use crate::ui::toolbar::Action;

/// 载入参照图时信息条上的话；载好了（或没载成）就收掉。
const LOADING: Msg = n_("正在载入对比参照…");

/// 对比时画面上两个标签的字：（另一幅，这张图）。
///
/// 没有参照就是“原图”“编辑后”；和参照比，另一幅写“参照图：文件名”，这张图写它自己的文件名
/// （认不出是谁时写“这张图”），分屏时才看得出哪边是哪张。
pub(super) fn labels(reference: Option<&str>, this: Option<String>) -> (String, String) {
    match reference {
        None => (
            Base::Original.other_name().to_string(),
            Base::Original.this_name().to_string(),
        ),
        Some(name) => (
            tr_fmt!(
                "{other_name}：{name}",
                other_name = Base::Reference.other_name(),
                name = name
            ),
            this.unwrap_or_else(|| Base::Reference.this_name().to_string()),
        ),
    }
}

/// 定下来的参照叫什么：文件名（认不出是谁时写“这张图”）；定的是改过的图就注明一声，
/// 免得之后翻到原文件时对不上号。
pub(super) fn reference_name(label: Option<String>, edited: bool) -> String {
    let name = label.unwrap_or_else(|| Base::Reference.this_name().to_string());
    if edited {
        tr_fmt!("{name}（已编辑）", name = name)
    } else {
        name
    }
}

/// 定好参照时信息条上的话；`key` 是“对比”的键（没绑键就指路到命令）。
pub(super) fn set_flash(name: &str, key: Option<&str>) -> String {
    // 有没有按键各写一整句：别的语言的词序不同，零件拼不出来
    match key {
        Some(key) => tr_fmt!(
            "已定为对比参照：{name}（翻到别的图，按 {key} 与它对比）",
            name = name,
            key = key
        ),
        None => tr_fmt!(
            "已定为对比参照：{name}（翻到别的图，用“对比”命令与它对比）",
            name = name
        ),
    }
}

/// 定下来的对比参照。
pub(super) struct Reference {
    /// 参照图本身。自己留一份：缓存把它淘汰了、翻到别的图上去了，它都还在。
    pub pic: Arc<Picture>,
    /// 给人看的名字：文件名；定的是改过的图就注明一声。
    pub name: String,
}

impl App {
    /// 有东西可以和这张图对比：改过的图有改动之前的样子，或者定着对比参照。
    pub(super) fn can_compare(&self) -> bool {
        self.pic.is_some() && (self.reference.is_some() || self.history.original().is_some())
    }

    /// 拿什么在比：定着参照就是参照图，否则是这张图改动之前的样子。
    pub(super) fn compare_base(&self) -> Base {
        if self.reference.is_some() {
            Base::Reference
        } else {
            Base::Original
        }
    }

    /// 对比时画面上“另一幅”：参照图，或者撤销历史里最老的一版。
    pub(super) fn baseline(&self) -> Option<Arc<Picture>> {
        match &self.reference {
            Some(reference) => Some(reference.pic.clone()),
            None => self.history.original().cloned(),
        }
    }

    /// 对比时画面上两个标签的字：另一幅叫什么、这张图叫什么（见 [`labels`]）。
    pub(super) fn compare_labels(&self) -> (String, String) {
        let this = self.shown.as_ref().map(Source::label);
        labels(self.reference.as_ref().map(|r| r.name.as_str()), this)
    }

    /// 把眼前这张图定为对比参照（已经有参照的换成这一张）。定的是眼前看到的样子：改过的图就是改过的。
    pub(super) fn set_reference(&mut self) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        // 还在载入的那一张作废：用户后来的决定算数
        self.reference_ticket += 1;
        self.clear_loading_hint();
        let label = self.shown.as_ref().map(Source::label);
        let name = reference_name(label, self.history.undo_steps() > 0);
        let said = set_flash(&name, self.keymap.hint(Action::Compare).as_deref());
        self.reference = Some(Reference { pic, name });
        self.flash(said, Tone::Normal, Some(DONE_FLASH));
        self.request_redraw();
    }

    /// 取消对比参照：以后又只和改动之前的原图比。没有参照时什么也不做。
    pub(super) fn clear_reference(&mut self) {
        self.reference_ticket += 1;
        self.clear_loading_hint();
        if self.reference.take().is_none() {
            return;
        }
        // 正在对比的话，另一幅换了人：回到这张图，要对比再按
        self.reset_compare();
        self.flash(tr("已取消对比参照").into(), Tone::Normal, Some(DONE_FLASH));
        self.request_redraw();
    }

    /// “与另一张图对比…”：弹出文件对话框，挑一个图像文件定为参照（见 [`App::finish_reference_dialog`]）。
    pub(super) fn compare_with(&mut self) {
        let images: Vec<&str> = codec::image_exts().collect();
        let filters = vec![FileFilter::new(tr("图像文件"), &images)];
        // 从眼前这张图所在的文件夹开始挑：要比的多半就在旁边
        let current = self
            .list
            .current()
            .and_then(Source::container)
            .map(Path::to_path_buf);
        self.ask(Purpose::Reference, Request::Open { filters, current });
    }

    /// 在后台把 `path` 这个图像文件解码出来当参照（见 [`App::on_reference`]）。
    pub(super) fn load_reference(&mut self, path: PathBuf) {
        self.reference_ticket += 1;
        let ticket = self.reference_ticket;
        let src = Source::file(path);
        let name = src.label();
        // 出了岔子（panic）也要交回结果，否则信息条会一直停在“正在载入”
        let job = {
            let name = name.clone();
            move || Finished::Reference {
                ticket,
                name,
                result: guard::run_fallible(tr("载入对比参照"), || Picture::load(&src)),
            }
        };
        // 只读的活：退出时不必等它
        match self.jobs.spawn_detached("pikna-reference", job) {
            Ok(()) => self.flash(LOADING.tr().into(), Tone::Normal, None),
            Err(e) => self.flash(
                tr_fmt!("无法载入对比参照 {name}：{e}", name = name, e = e),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 参照图解码好了：定下来，立刻左右分屏看。编号对不上的（后来又换了参照、取消了）直接丢掉。
    pub(super) fn on_reference(
        &mut self,
        ticket: u64,
        name: String,
        result: Result<Picture, String>,
    ) {
        if ticket != self.reference_ticket {
            return;
        }
        self.clear_loading_hint();
        match result {
            Ok(pic) => {
                self.reference = Some(Reference {
                    pic: Arc::new(pic),
                    name: name.clone(),
                });
                // 对比时画面上不是这张图自己的像素，取色、看通道让位
                self.pick_off();
                self.channel_off();
                self.compare = Compare::Split;
                self.split = compare::DEFAULT_SPLIT;
                self.divider_drag = false;
                let said = tr_fmt!(
                    "对比参照：{name}（左边参照图，右边这张，拖中间的线调位置）",
                    name = name
                );
                self.flash(said, Tone::Normal, Some(DONE_FLASH));
            }
            Err(why) => self.flash(
                tr_fmt!("无法载入对比参照 {name}：{why}", name = name, why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
        self.request_redraw();
    }

    /// 收掉“正在载入对比参照…”（只收自己的：信息条上已经换成别的消息就不动它）。
    fn clear_loading_hint(&mut self) {
        if self.flash.as_ref().is_some_and(|f| f.text == LOADING.tr()) {
            self.flash = None;
        }
    }
}

#[cfg(test)]
mod tests;
