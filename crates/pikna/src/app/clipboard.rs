//! 复制到剪贴板：图像（含还没保存的修改）或文件（还能剪切文件）。
//!
//! 大图编码要几秒，所以放进剪贴板的整件事都在后台做，做完在信息条里说一声。

use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, trn, Msg};
use crate::jobs::Finished;
use crate::platform::clipboard::Effect;
use crate::platform::{self, clipboard};
use crate::source;
use crate::ui::form;
use crate::ui::overlay::Tone;

const COPYING: Msg = n_("正在复制…");

/// 面板里文字框用的系统剪贴板，只管文字。文字这么短，当场做完，不必像图像那样放到后台。
pub(super) struct TextClipboard {
    owner: usize,
}

impl form::Clipboard for TextClipboard {
    fn put(&mut self, text: &str) -> Result<(), String> {
        clipboard::put_text(self.owner, text)
    }

    fn get(&mut self) -> Result<Option<String>, String> {
        clipboard::get_text(self.owner)
    }
}

impl App {
    /// 文字框的剪贴板。
    pub(super) fn text_clipboard(&self) -> TextClipboard {
        TextClipboard {
            owner: self.owner_handle(),
        }
    }

    /// 复制当前图像（动画取正在显示的这一帧）。
    pub(super) fn copy_image(&mut self) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        // 上一步编辑还在后台做：现在的画面马上要变，等它做完再复制才是用户要的
        if self.editing() {
            self.flash_busy();
            return;
        }
        let frame = self.frame.min(pic.frames.len().saturating_sub(1));
        let owner = self.owner_handle();
        self.start_copy(tr("复制图像"), move || {
            let image = clipboard::prepare(pic.frames[frame].pyr.base())?;
            clipboard::put_image(owner, &image)?;
            Ok(tr_fmt!("已复制图像（{}×{}）", image.w, image.h))
        });
    }

    /// Copy an already-composited bitmap (e.g. live annotated image) to the clipboard.
    pub(super) fn copy_bitmap(&mut self, bmp: pikna_raster::Bitmap) {
        let owner = self.owner_handle();
        self.start_copy(tr("复制图像"), move || {
            let image = clipboard::prepare(&bmp)?;
            clipboard::put_image(owner, &image)?;
            Ok(tr_fmt!("已复制图像（{}×{}）", image.w, image.h))
        });
    }

    /// 复制“这一张”的文件本身（不是文件内容；“这一张”见 [`App::file_target`]）：
    /// 可以粘贴到文件管理器、邮件与聊天窗口。
    pub(super) fn copy_file(&mut self) {
        self.put_file(Effect::Copy);
    }

    /// 剪切“这一张”的文件：和复制一样放进剪贴板，只是标明“移动”；到文件管理器里粘贴时才真的搬走，
    /// 这里不动文件（所以粘贴之前改了主意，什么也没发生）。
    pub(super) fn cut_file(&mut self) {
        self.put_file(Effect::Move);
    }

    fn put_file(&mut self, effect: Effect) {
        let indices = self.target_indices();
        let (files, skipped) = super::files::real_files_in(self.list.sources(), &indices);
        if files.is_empty() {
            return;
        }
        let owner = self.owner_handle();
        let what = match effect {
            Effect::Copy => tr("复制文件"),
            Effect::Move => tr("剪切文件"),
        };
        let single = (files.len() == 1 && skipped == 0).then(|| source::file_name(&files[0].1));
        let paths: Vec<std::path::PathBuf> = files.into_iter().map(|(_, p)| p).collect();
        self.start_copy(what, move || {
            clipboard::put_files(owner, &paths, effect)?;
            Ok(match single {
                // 只一个文件、没跳过什么（看图界面、单格选区）：按原来的样子报名字
                Some(name) => put_file_done(&name, effect),
                None => put_files_done(paths.len(), skipped, effect),
            })
        });
    }

    /// 复制“这一张”的文件路径（文字）：贴进聊天、终端、别的程序的地址栏里用。
    /// 文字这么短，当场放进剪贴板，不必像图像那样放到后台。
    pub(super) fn copy_path(&mut self) {
        let indices = self.target_indices();
        let (files, skipped) = super::files::real_files_in(self.list.sources(), &indices);
        if files.is_empty() {
            return;
        }
        let count = files.len();
        let paths: Vec<std::path::PathBuf> = files.into_iter().map(|(_, p)| p).collect();
        // 一个文件没跳过什么时照旧只说“文件路径”；多个报个数，有跳过的（不是磁盘上的文件）也报
        let mut amount = if count == 1 {
            tr("文件路径").to_string()
        } else {
            trn!(count, "{n} 个路径", n = count)
        };
        if skipped > 0 {
            amount.push_str(&trn!(skipped, "，跳过 {n} 个", n = skipped));
        }
        self.copy_text(&paths_text(&paths), &amount);
    }

    /// 主窗口的系统句柄（Windows 的剪贴板要靠它当主人）；还没有窗口就是 0。
    pub(super) fn owner_handle(&self) -> usize {
        self.window.as_deref().map_or(0, platform::native_handle)
    }

    /// 在后台做 `work`；上一次复制还没完就不再开新的（大图的复制要占不少内存）。
    fn start_copy(
        &mut self,
        what: &'static str,
        work: impl FnOnce() -> Result<String, String> + Send + 'static,
    ) {
        if self.copying {
            self.flash(
                tr("上一次复制还没完，请稍候").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        // 出了岔子（panic）也要交回结果，否则界面会一直停在“正在复制”
        let spawned = self.jobs.spawn("pikna-copy", move || {
            Finished::Copied(guard::run_fallible(what, work))
        });
        match spawned {
            Ok(()) => {
                self.copying = true;
                self.flash(COPYING.tr().into(), Tone::Normal, None);
            }
            Err(e) => self.flash(
                tr_fmt!("无法开始复制：{e}", e = e),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 后台复制完了。
    pub(super) fn on_copied(&mut self, result: Result<String, String>) {
        self.copying = false;
        match result {
            Ok(text) => self.flash(text, Tone::Normal, Some(DONE_FLASH)),
            Err(why) => self.flash(
                tr_fmt!("无法放进剪贴板：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }
}

/// 多个路径拼成一段文字：一行一个，贴进终端或脚本里直接能用。
fn paths_text(paths: &[std::path::PathBuf]) -> String {
    let lines: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    lines.join("\n")
}

/// 一批文件放进剪贴板之后在信息条里说的话（单个文件走 [`put_file_done`，带名字）。
/// 剪切的“粘贴才算数”照单文件的说法；跳过（不是磁盘上的文件）的个数也报。
fn put_files_done(count: usize, skipped: usize, effect: Effect) -> String {
    let mut msg = match effect {
        Effect::Copy => trn!(count, "已复制 {n} 个文件", n = count),
        Effect::Move if cfg!(target_os = "macos") => {
            trn!(
                count,
                "已复制 {n} 个文件（访达没有剪切：到目的地按 Option+Command+V 才是移动）",
                n = count
            )
        }
        Effect::Move => trn!(
            count,
            "已剪切 {n} 个文件（到目的地粘贴时才会移动）",
            n = count
        ),
    };
    if skipped > 0 {
        msg.push_str(&trn!(skipped, "，跳过 {n} 个", n = skipped));
    }
    msg
}

/// 文件放进剪贴板之后在信息条里说的话。剪切要把“到哪里才算数”说清楚：粘贴之前文件原地不动；
/// macOS 的访达没有剪切，放进去的是复制，得在目的地用“移动到这里”（Option+Command+V）。
fn put_file_done(name: &str, effect: Effect) -> String {
    match effect {
        Effect::Copy => tr_fmt!("已复制文件 {name}", name = name),
        Effect::Move if cfg!(target_os = "macos") => {
            tr_fmt!(
                "已复制文件 {name}（访达没有剪切：到目的地按 Option+Command+V 才是移动）",
                name = name
            )
        }
        Effect::Move => tr_fmt!("已剪切文件 {name}（到目的地粘贴时才会移动）", name = name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_put_done_counts_files_and_skips() {
        // 多个文件复制：报个数；有跳过的非文件项也报
        let msg = put_files_done(3, 0, Effect::Copy);
        assert!(msg.contains('3'), "{msg}");
        assert!(!msg.contains("跳过"), "{msg}");
        let msg = put_files_done(4, 2, Effect::Copy);
        assert!(msg.contains('4') && msg.contains('2'), "{msg}");
        assert!(msg.contains("跳过"), "{msg}");
        // 剪切也要说得清“粘贴才算数”
        let cut = put_files_done(2, 0, Effect::Move);
        assert!(cut.contains('2'), "{cut}");
        if !cfg!(target_os = "macos") {
            assert!(cut.contains("粘贴"), "{cut}");
        }
    }

    #[test]
    fn copy_paths_joins_with_newlines() {
        let paths = vec![
            std::path::PathBuf::from("a.png"),
            std::path::PathBuf::from("dir/b.png"),
        ];
        let text = paths_text(&paths);
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("a.png") && text.contains("dir"));
    }

    #[test]
    fn what_is_said_after_putting_a_file_on_the_clipboard_depends_on_copy_or_cut() {
        assert_eq!(put_file_done("a.png", Effect::Copy), "已复制文件 a.png");
        let cut = put_file_done("a.png", Effect::Move);
        assert!(cut.contains("a.png"), "{cut}");
        if cfg!(target_os = "macos") {
            assert!(cut.contains("Option+Command+V"), "{cut}");
        } else {
            assert!(
                cut.starts_with("已剪切文件") && cut.contains("粘贴"),
                "{cut}"
            );
        }
    }
}
