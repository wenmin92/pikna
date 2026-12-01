//! 识别文字在 `App` 这一侧的事：把面板排好的识别交给后台线程、收回结果，
//! 以及把识别出的文字放进剪贴板或存成文本文件。
//!
//! 面板与识别的步骤见 [`super::tools`] 里的 `ocr` 子模块，引擎本身见 [`crate::ocr`]。

use std::path::{Path, PathBuf};

use super::dialog::Purpose;
use super::tools::Tool;
use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::encode;
use crate::i18n::{tr, tr_fmt};
use crate::jobs::Finished;
use crate::ocr::{self, Recognized};
use crate::platform::{clipboard, trash, Answer, FileFilter, Request};
use crate::source::{self, Source};
use crate::ui::overlay::Tone;

/// 存文本文件的对话框弹出时的上下文：答案回来时据此写盘。
pub(super) struct TextTarget {
    text: String,
    /// 图所在的文件夹：对话框从这里开始；对话框弹不出来时文字就存在这里。
    dir: Option<PathBuf>,
    /// 文件名的主干（取自图的名字）。
    stem: String,
}

/// 用户在保存对话框里没写扩展名时补上 `.txt`；写了（哪怕是别的）就照他写的。
fn with_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some() {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".txt");
    PathBuf::from(name)
}

impl App {
    /// 识别文字面板有排着的识别就开工（已经有一次在跑就等它回来）。
    pub(super) fn pump_ocr(&mut self) {
        let Some(job) = self.tool.as_mut().and_then(Tool::next_ocr) else {
            return;
        };
        let ticket = job.ticket;
        // 识别要几秒、又只读：退出程序时不必等它（见 `Jobs::spawn_detached`）
        let spawned = self
            .jobs
            .spawn_detached("pikna-ocr", move || Finished::Ocr {
                ticket,
                result: job.run(),
            });
        if let Err(e) = spawned {
            // 线程都开不出来：让面板直接报告失败。这一次已经记下，不会再去重试
            let why = ocr::Error::Failed(tr_fmt!("无法开始识别：{e}", e = e));
            self.on_ocr(ticket, Err(why));
        }
    }

    /// 后台识别完了：交给面板。不是这个面板在等的（已经关了、点过“重新识别”）就丢掉。
    pub(super) fn on_ocr(&mut self, ticket: u64, result: Result<Recognized, ocr::Error>) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let size_before = tool.form.min_window();
        if !tool.on_ocr(ticket, result) {
            return;
        }
        // 面板的高度随结果变了（状态文字多了几行）：窗口要还放得下它
        if tool.form.min_window() != size_before {
            self.make_room_for_tool();
        }
        self.request_redraw();
    }

    /// 把识别出的文字放进剪贴板，并在信息条里说一声（`amount` 是复制了多少，如“3 行文字”）。
    pub(super) fn copy_text(&mut self, text: &str, amount: &str) {
        let owner = self.owner_handle();
        match clipboard::put_text(owner, text) {
            Ok(()) => self.flash(
                tr_fmt!("已复制 {amount}", amount = amount),
                Tone::Normal,
                Some(DONE_FLASH),
            ),
            Err(why) => self.flash(
                tr_fmt!("无法复制文字：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 弹出保存对话框，把识别出的文字存成文本文件（见 [`App::finish_text_dialog`]）。
    /// 对话框从图所在的文件夹开始，起的名字取自图的名字，不与已有的文件重名。
    pub(super) fn ask_text_destination(&mut self, text: String) {
        let src = self.shown_page();
        let stem = src.as_ref().map_or_else(|| "text".into(), Source::stem);
        let dir: Option<PathBuf> = src
            .as_ref()
            .and_then(|s| s.container().and_then(Path::parent))
            .map(Path::to_path_buf);
        let name = match &dir {
            Some(d) => source::file_name(&encode::unused_path(d, &stem, "txt")),
            None => format!("{stem}.txt"),
        };
        let request = Request::Save {
            filters: vec![FileFilter::new(tr("文本文件"), &["txt"])],
            name,
            start: dir.clone(),
            selected: 0,
        };
        self.ask(Purpose::Text(TextTarget { text, dir, stem }), request);
    }

    /// 保存对话框有了答案：写文件。取消了就什么也不做，面板还开着，接着选、接着复制都行。
    pub(super) fn finish_text_dialog(&mut self, answer: Answer, target: TextTarget) {
        let TextTarget { text, dir, stem } = target;
        let path = match answer {
            Answer::Save { path, .. } => with_extension(path),
            Answer::Cancelled | Answer::Path(_) => return,
            Answer::Unavailable(_) => {
                // 弹不出对话框（没装 zenity 之类）：存到图旁边，名字自动避开已有文件
                let dir = dir.unwrap_or_else(|| PathBuf::from("."));
                encode::unused_path(&dir, &stem, "txt")
            }
        };
        let name = source::file_name(&path);
        // 要顶替已有的同名文件时，旧文件先进回收站，留条后路（与保存图像一样）
        match encode::write_file_with(&path, text.as_bytes(), trash::before_overwrite) {
            Ok(()) => self.flash(
                tr_fmt!("已把文字存为 {name}", name = name),
                Tone::Normal,
                Some(DONE_FLASH),
            ),
            Err(e) => self.flash(
                tr_fmt!("无法保存 {name}：{e}", name = name, e = e),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }
}

#[cfg(test)]
mod tests;
