//! 打印：把眼前的图交给系统去打印。
//!
//! 眼前的图就是磁盘上某个文件原样的样子（没改过、没按 EXIF 方向转正过、没换算过色彩，
//! 而且是系统直接认的类型）时，直接把那个文件交出去，不重新压缩；其余的（编辑过的、
//! 压缩包里的、系统不认的格式）把眼前这一帧（动画取正在显示的那一帧）编成 PNG，
//! 放进临时文件夹再交出去。
//!
//! 整件事（编码、交给系统）都在后台做，做完在信息条里说一声。Windows 上“做完”是说
//! “打印图片”向导打开了，选打印机、纸张与版式都在向导里；其他系统是作业进了默认打印机的队列。

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::picture_file::{export_png, unchanged_file};
use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::jobs::Finished;
use crate::picture::Picture;
use crate::platform::printing;
use crate::source::Source;
use crate::ui::overlay::Tone;

/// 临时 PNG 的文件名开头：在临时文件夹里认得出哪些是自己放的，清理时只动它们。
const PREFIX: &str = "pikna-print-";
/// 临时 PNG 放多久以后可以清掉：Windows 的向导拿到文件后还要再读它，不能一交出去就删。
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

const PREPARING: Msg = n_("正在准备打印…");
const HANDED_OVER: Msg = if cfg!(windows) {
    n_("已打开“打印图片”向导")
} else {
    n_("已交给默认打印机")
};

impl App {
    /// 打印眼前的图（动画取正在显示的这一帧）。
    pub(super) fn print(&mut self) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        // 上一步编辑还在后台做：现在的画面马上要变，等它做完再打才是用户要的
        if self.editing() {
            self.flash_busy();
            return;
        }
        if self.printing {
            self.flash(
                tr("上一次还没交出去，请稍候").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        let unedited = !self.history.can_undo();
        let original = self
            .shown
            .as_ref()
            .and_then(|source| unchanged_file(source, &pic, unedited, &printing::accepts));
        let title = self
            .shown
            .as_ref()
            .map_or_else(|| "pikna".to_string(), Source::label);
        let frame = self.frame.min(pic.frames.len().saturating_sub(1));
        let dir = std::env::temp_dir();
        // 出了岔子（panic）也要交回结果，否则界面会一直停在“正在准备打印”
        let spawned = self.jobs.spawn("pikna-print", move || {
            Finished::Printed(guard::run_fallible(tr("打印"), move || {
                let print = |file: &Path| printing::print(file, &title);
                hand_over(
                    &print,
                    printing::READS_LATER,
                    &dir,
                    original.as_deref(),
                    &pic,
                    frame,
                )
            }))
        });
        match spawned {
            Ok(()) => {
                self.printing = true;
                self.flash(PREPARING.tr().into(), Tone::Normal, None);
            }
            Err(e) => self.flash(
                tr_fmt!("无法开始打印：{e}", e = e),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 后台交完了（或没交成）。
    pub(super) fn on_printed(&mut self, result: Result<(), String>) {
        self.printing = false;
        match result {
            Ok(()) => self.flash(HANDED_OVER.tr().into(), Tone::Normal, Some(DONE_FLASH)),
            Err(why) => self.flash(
                tr_fmt!("无法打印：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }
}

/// 备好要打印的文件并交给 `print`（系统的接口，测试里换成假的）：有能原样交出去的原文件就交它，
/// 否则把 `pic` 的第 `frame` 帧编成 PNG 放进 `dir` 再交。
///
/// 编出来的临时文件：交不出去就删；交出去了，系统若还要再读（`reads_later`）就留着，
/// 由以后的打印按年龄清掉，否则马上删。
fn hand_over(
    print: &dyn Fn(&Path) -> Result<(), String>,
    reads_later: bool,
    dir: &Path,
    original: Option<&Path>,
    pic: &Picture,
    frame: usize,
) -> Result<(), String> {
    if let Some(file) = original {
        return print(file);
    }
    tidy(dir, KEEP);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let target = dir.join(format!("{PREFIX}{stamp}.png"));
    export_png(pic, frame, &target)?;
    let outcome = print(&target);
    if outcome.is_err() || !reads_later {
        let _ = fs::remove_file(&target);
    }
    outcome
}

/// 删掉 `dir` 里放了 `age` 以上的临时 PNG，别的文件不动。删不掉（被占用了）也不要紧，下次再清。
fn tidy(dir: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(PREFIX));
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|made| now.duration_since(made).ok())
            .is_some_and(|since| since >= age);
        if ours && old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests;
