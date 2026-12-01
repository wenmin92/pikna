//! 导出全部帧在看图窗口这一侧的事：问存进哪个文件夹，在后台逐帧写文件，在信息条里说结果。
//! 文件怎么起名、怎么写见 [`crate::frames`]。
//!
//! 导出的是眼前这段动画（含还没保存的修改）的各帧，格式固定是 PNG：每帧无损、带透明。
//! 想要别的格式，用命令行的 `pikna frames`，或者导出之后再用批量转换转一遍。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::dialog::Purpose;
use super::{App, DONE_FLASH, FAILED_FLASH, PROBLEM_FLASH};
use crate::encode::{Format, Options};
use crate::frames;
use crate::guard;
use crate::i18n::{tr, tr_fmt, trn};
use crate::jobs::Finished;
use crate::picture::Picture;
use crate::platform::{Answer, Request};
use crate::source::Source;
use crate::ui::overlay::Tone;

/// 导出的格式。
const FORMAT: Format = Format::Png;

/// 问文件夹的对话框弹出时记下的事：答案回来后据此开始导出。
pub(super) struct FramesTarget {
    /// 弹出时眼前的这段动画：答案回来后导出的仍是它。
    pic: Arc<Picture>,
    stem: String,
    /// 图所在的文件夹：对话框从这里开始；弹不出对话框（没装 zenity 之类）时也导到这里。
    dir: Option<PathBuf>,
}

impl App {
    /// 导出全部帧：问一个文件夹，把眼前这段动画的每一帧各存成一个 PNG，
    /// 放进它里面新建的“名字-frames”文件夹（见 [`App::finish_frames_dialog`]）。
    pub(super) fn export_frames(&mut self) {
        let Some(pic) = self.pic.clone().filter(|p| p.animated()) else {
            return;
        };
        // 上一步编辑还在后台做：现在的画面马上要变，等它做完再导才是用户要的
        if self.editing() {
            self.flash_busy();
            return;
        }
        if self.exporting_frames {
            self.flash(
                tr("上一次导出还没完，请稍候").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        let src = self.shown_page();
        let stem = src
            .as_ref()
            .map_or_else(|| "frames".to_string(), Source::stem);
        let dir = src
            .as_ref()
            .and_then(Source::container)
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let target = FramesTarget {
            pic,
            stem,
            dir: dir.clone(),
        };
        self.ask(Purpose::Frames(target), Request::Folder { start: dir });
    }

    /// 文件夹对话框有了答案：在后台开始导出。取消了就什么也不做。
    pub(super) fn finish_frames_dialog(&mut self, answer: Answer, target: FramesTarget) {
        let FramesTarget { pic, stem, dir } = target;
        let parent = match answer {
            Answer::Path(path) => path,
            Answer::Cancelled | Answer::Save { .. } => return,
            // 弹不出对话框：放到图旁边，做完信息条里会说放在了哪个文件夹
            Answer::Unavailable(why) => match dir {
                Some(dir) => dir,
                None => {
                    self.flash(why, Tone::Error, Some(FAILED_FLASH));
                    return;
                }
            },
        };
        self.start_frames(pic, stem, parent);
    }

    fn start_frames(&mut self, pic: Arc<Picture>, stem: String, parent: PathBuf) {
        let count = pic.frames.len();
        let spawned = self.jobs.spawn("pikna-frames", move || {
            // 出了岔子（panic）也要交回结果，否则信息条会一直停在“正在导出”
            Finished::Frames(guard::run_fallible(tr("导出全部帧"), move || {
                frames::export(&pic, &parent, &stem, FORMAT, &Options::default())
                    .map(|done| done.summary(FORMAT))
            }))
        });
        match spawned {
            Ok(()) => {
                self.exporting_frames = true;
                self.flash(
                    trn!(count, "正在导出 {count} 帧…", count = count),
                    Tone::Normal,
                    None,
                );
            }
            Err(e) => self.flash(
                tr_fmt!("无法开始导出：{e}", e = e),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 后台导完了。
    pub(super) fn on_frames_exported(&mut self, result: Result<String, String>) {
        self.exporting_frames = false;
        match result {
            // 句子里有文件夹名，要读一会儿，停得比一般的“已完成”久
            Ok(text) => self.flash(text, Tone::Normal, Some(PROBLEM_FLASH)),
            Err(why) => self.flash(
                tr_fmt!("无法导出全部帧：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }
}
