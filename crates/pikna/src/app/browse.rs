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
    ///
    /// 同级扫描（`folder::hop`：读上一级目录、逐个探同级里面有没有图像）在后台线程做——
    /// 本地盘上亚毫秒的事，网络盘断线时一次 `read_dir` 就是二十几秒的 SMB 超时，在界面
    /// 线程做就是窗口冻结（Issue #71）。结果由 `finish_hop_folder` 在事件循环里收下。
    pub(super) fn hop_folder(&mut self, way: Way) {
        let Some((home, archive)) = self.list.current().and_then(home_of) else {
            return;
        };
        self.hop_ticket += 1;
        let ticket = self.hop_ticket;
        // 记下发出时的打开编号：扫描中途用户打开了别的，结果回来就不该再跳了
        let open_ticket = self.open_ticket;
        let wrap = self.wrap;
        let slot = self.hop_result.clone();
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new()
            .name("pikna-hop".into())
            .spawn(move || {
                let result = folder::hop(&home, way, wrap);
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(HopOutcome {
                        ticket,
                        open_ticket,
                        result,
                    });
                }
                let _ = proxy.send_event(crate::app::UserEvent::FolderHopped);
            });
        if let Err(why) = spawned {
            // 线程都起不来（内存枯竭）：没有后台可等了，说清楚（与打开管线一个处理法）
            self.flash(
                tr_fmt!(
                    "{what}过程中程序内部出错：{reason}",
                    what = tr("打开"),
                    reason = why
                ),
                Tone::Error,
                Some(FAILED_FLASH),
            );
            return;
        }
        // 过渡态：眼前的图原样留着，信息条说在找什么。是不是压缩包由 home 的来路决定
        //（见 `home_of`），不问磁盘——网络断了时一个 is_dir 就是一次超时。
        let text: String = if archive {
            tr("正在找装着图像的压缩包…").into()
        } else {
            tr("正在找装着图像的文件夹…").into()
        };
        self.flash(text.clone(), Tone::Normal, None);
        self.hop_flash = Some(text);
    }

    /// 后台同级扫描的结果回来了：编号对得上、且这之间没有别的打开，才采用——
    /// 用户已经去了别处，这次跳转就算过期，整个丢掉。
    pub(super) fn finish_hop_folder(&mut self, el: &ActiveEventLoop) {
        let outcome = self
            .hop_result
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        let Some(outcome) = outcome else {
            return;
        };
        // 过期的整个丢掉，正在找着的提示也不动——它多半属于那次更新的扫描或打开
        if outcome.ticket != self.hop_ticket || outcome.open_ticket != self.open_ticket {
            return;
        }
        // “正在找…”该收了——除非中途有别的提示把它换掉了（与“正在打开…”一个收法）
        if self
            .hop_flash
            .as_ref()
            .is_some_and(|scanning| self.flash.as_ref().is_some_and(|f| &f.text == scanning))
        {
            self.flash = None;
        }
        self.hop_flash = None;
        match outcome.result {
            Ok(hop) => self.attempt(
                el,
                Pending::Folder {
                    path: hop.path,
                    wrapped: hop.wrapped,
                },
            ),
            Err(miss) => {
                let archive = self
                    .list
                    .current()
                    .and_then(home_of)
                    .is_some_and(|(_, archive)| archive);
                let text = miss.why(archive);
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
/// 压缩包里的图则是压缩包本身。粘贴来的图哪里也不站。第二个分量是“站在压缩包上”——
/// 由来源的种类推出来，不问磁盘：网络断了时一个 `is_dir` 就是一次 SMB 超时（Issue #71）。
fn home_of(src: &Source) -> Option<(PathBuf, bool)> {
    match src {
        Source::File(path) => absolute(path).parent().map(|p| (p.to_path_buf(), false)),
        Source::Entry { archive, .. } => Some((absolute(archive), true)),
        Source::Pasted(_) => None,
        Source::Page { of, .. } => home_of(of),
    }
}

/// 后台同级扫描跑完的结果（见 [`App::hop_folder`]）。
pub(super) struct HopOutcome {
    /// 发出时的跳转编号：只采纳还对得上的。
    pub ticket: u64,
    /// 发出时的打开编号：扫描中途用户打开了别的，这次跳转就过期了。
    pub open_ticket: u64,
    pub result: Result<folder::Hop, folder::Miss>,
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
