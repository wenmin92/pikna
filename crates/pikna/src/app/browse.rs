//! 浏览：另开一个窗口，以及在同级的文件夹之间跳。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use winit::event_loop::ActiveEventLoop;

use super::{App, Pending, DONE_FLASH, FAILED_FLASH};
use crate::external;
use crate::folder::{self, Way};
use crate::i18n::{tr, tr_fmt, trn};
use crate::source::{self, Source};
use crate::ui::overlay::Tone;

/// 跳到新文件夹后，信息条里“到了哪里”那一句停多久（比一般的提示长一点：名字要读）。
const ARRIVAL_FLASH: Duration = Duration::from_millis(2500);

impl App {
    /// 新窗口：另起一个 pikna 进程，让它打开眼前这张图所在的文件夹（压缩包里的图则是压缩包）；
    /// 粘贴来的图没有文件，新窗口就是空的。两个窗口各是各的进程，互不相干。
    pub(super) fn new_window(&mut self) {
        let file = self
            .list
            .current()
            .and_then(Source::container)
            .map(Path::to_path_buf);
        let launched = std::env::current_exe()
            .map_err(|e| tr_fmt!("找不到程序自己的位置：{e}", e = e))
            .and_then(|exe| {
                external::spawn(exe.as_os_str(), &new_window_args(file.as_deref()), None)
            });
        match launched {
            Ok(()) => self.flash(
                tr("已开了一个新窗口").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            ),
            Err(why) => self.flash(
                tr_fmt!("开不了新窗口：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 跳到同级的上一个、下一个文件夹（眼前是压缩包时，同一个文件夹里的上一个、下一个压缩包）。
    /// 有未保存的修改时和翻页一样先问用户；找不到可去的就在信息条里说为什么。
    pub(super) fn hop_folder(&mut self, el: &ActiveEventLoop, way: Way) {
        let Some(home) = self.list.current().and_then(home_of) else {
            return;
        };
        match folder::hop(&home, way, self.wrap) {
            Ok(hop) => self.attempt(
                el,
                Pending::Folder {
                    path: hop.path,
                    wrapped: hop.wrapped,
                },
            ),
            Err(miss) => {
                let text = miss.why(folder::is_archive_list(&home));
                self.flash(text, Tone::Normal, Some(DONE_FLASH));
            }
        }
    }

    /// 已经问过（或没什么可问）：打开那个文件夹，第一张图显示出来时说一声到了哪里。
    pub(super) fn open_folder_now(&mut self, path: &Path, wrapped: bool) {
        self.nav_dir = 1;
        let arrival = (source::file_name(path), wrapped);
        self.open_listed(path, Some(arrival));
    }

    /// 刚跳到新文件夹、它的第一张图显示出来了：信息条里说一声到了哪里。
    pub(super) fn announce_arrival(&mut self) {
        if let Some((name, wrapped)) = self.arrival.take() {
            let archive = matches!(self.list.current(), Some(Source::Entry { .. }));
            let text = arrival_text(archive, &name, self.list.len(), wrapped);
            self.flash(text, Tone::Normal, Some(ARRIVAL_FLASH));
        }
    }
}

/// 这张图“站”在哪里，也就是同级的文件夹要从哪里数起：图所在的文件夹，
/// 压缩包里的图则是压缩包本身。粘贴来的图哪里也不站。
fn home_of(src: &Source) -> Option<PathBuf> {
    match src {
        Source::File(path) => absolute(path).parent().map(Path::to_path_buf),
        Source::Entry { archive, .. } => Some(absolute(archive)),
        Source::Pasted(_) => None,
        Source::Page { of, .. } => home_of(of),
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 新窗口进程的命令行：`--new-window`，再跟要打开的路径（单独的 `--` 之后一律当路径，
/// 文件名以 `--` 开头也不会被当成选项）。
fn new_window_args(file: Option<&Path>) -> Vec<OsString> {
    let mut args = vec![OsString::from("--new-window")];
    if let Some(file) = file {
        args.push("--".into());
        args.push(file.as_os_str().to_owned());
    }
    args
}

/// 跳到新文件夹（或压缩包）后信息条里的话：它的名字与里面有几张；
/// 是从另一头绕过来的就先说一声。
fn arrival_text(archive: bool, name: &str, count: usize, wrapped: bool) -> String {
    // 四种各写一句整话（文件夹与压缩包、绕回来与否）：别的语言的词序与单复数都不一样，零件拼不出来
    match (archive, wrapped) {
        (false, false) => trn!(
            count,
            "文件夹 {name} · {count} 张",
            name = name,
            count = count
        ),
        (false, true) => trn!(
            count,
            "绕回到文件夹 {name} · {count} 张",
            name = name,
            count = count
        ),
        (true, false) => trn!(
            count,
            "压缩包 {name} · {count} 张",
            name = name,
            count = count
        ),
        (true, true) => trn!(
            count,
            "绕回到压缩包 {name} · {count} 张",
            name = name,
            count = count
        ),
    }
}

#[cfg(test)]
mod tests;
