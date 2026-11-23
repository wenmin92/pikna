//! 从剪贴板打开（Ctrl+V）：剪贴板里是文件（文件管理器里复制的）就打开那个文件，
//! 是图像（截图、网页上“复制图片”）就当作一张没有文件的图来看——能缩放、编辑，要留下就另存为。
//!
//! 读剪贴板可能被别的程序拖住（远程桌面、迟迟不交数据的程序），所以在后台做，
//! 慢了才在信息条里说一声；退出时不等它（见 [`crate::jobs::Jobs::spawn_detached`]）。
//! 读得太久的那一次，再按 Ctrl+V 就丢下它重来，它迟到的结果会被丢掉。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use super::{App, Pending, DONE_FLASH, FAILED_FLASH};
use crate::archive;
use crate::folder::{self, FileList};
use crate::guard;
use crate::jobs::Finished;
use crate::platform::clipboard::{self, Content};
use crate::source::{Pasted, Source};
use crate::ui::overlay::Tone;

/// 读了这么久还没读完，就在信息条里说一声。
const READING_HINT_DELAY: Duration = Duration::from_millis(250);
const READING: &str = "正在读取剪贴板…";
/// 读了这么久还没读完，就当它卡死了：再按 Ctrl+V 可以重来。
const READING_GIVE_UP: Duration = Duration::from_secs(10);
/// “剪贴板里没有可打开的东西”停留多久。
const NOTHING_FLASH: Duration = Duration::from_millis(3200);

/// 后台正在读剪贴板。
pub(super) struct Reading {
    /// 这一次的编号；结果带着编号回来，对不上的（被丢下的那一次）直接丢掉。
    ticket: u64,
    since: Instant,
    /// “正在读取…”的提示是否已经出现过。
    hinted: bool,
}

impl App {
    /// 读剪贴板，读到了就打开它（见 [`App::on_pasted`]）。
    pub(super) fn paste_open(&mut self) {
        if self
            .reading
            .as_ref()
            .is_some_and(|r| r.since.elapsed() < READING_GIVE_UP)
        {
            self.flash(
                "还在读取剪贴板，请稍候".into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        self.paste_ticket += 1;
        let ticket = self.paste_ticket;
        let owner = self.owner_handle();
        // 出了岔子（panic）也要交回结果，否则界面会一直停在“正在读取”
        let job = move || Finished::Pasted {
            ticket,
            result: guard::run_fallible("读取剪贴板", || clipboard::read(owner)),
        };
        match self.jobs.spawn_detached("pikna-paste", job) {
            Ok(()) => {
                self.reading = Some(Reading {
                    ticket,
                    since: Instant::now(),
                    hinted: false,
                });
            }
            Err(e) => self.flash(
                format!("无法读取剪贴板：{e}"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 读剪贴板的结果回来了：文件就打开它，图像就当作粘贴来的图显示。
    /// 打开会离开当前的图，有未保存的修改时先问用户（见 [`App::attempt`]）。
    pub(super) fn on_pasted(
        &mut self,
        el: &ActiveEventLoop,
        ticket: u64,
        result: Result<Option<Content>, String>,
    ) {
        if self.reading.as_ref().map(|r| r.ticket) != Some(ticket) {
            return;
        }
        self.reading = None;
        if self.flash.as_ref().is_some_and(|f| f.text == READING) {
            self.flash = None;
        }
        match result {
            Err(why) => self.flash(
                format!("无法读取剪贴板：{why}"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
            Ok(None) => self.flash(
                "剪贴板里没有图像，也没有图像文件".into(),
                Tone::Normal,
                Some(NOTHING_FLASH),
            ),
            Ok(Some(Content::Files(paths))) => match pick_file(paths) {
                Some(path) => self.attempt(el, Pending::Open(path)),
                None => self.flash(
                    "剪贴板里复制的文件已经不在了".into(),
                    Tone::Error,
                    Some(FAILED_FLASH),
                ),
            },
            Ok(Some(Content::Image { data, format })) => {
                let pasted = Source::Pasted(Pasted::new(data, format));
                self.attempt(el, Pending::Paste(pasted));
            }
        }
        self.request_redraw();
    }

    /// 显示粘贴来的图：它自己就是列表里唯一的一项（没有文件夹可翻）。
    pub(super) fn open_pasted(&mut self, src: Source) {
        self.list = FileList::single(src, self.settings.state.sort);
        self.show_current();
    }

    /// “正在读取…”提示该出现的时刻；已经出现过或没在读则为 `None`。
    pub(super) fn reading_due(&self) -> Option<Instant> {
        self.reading
            .as_ref()
            .filter(|r| !r.hinted)
            .map(|r| r.since + READING_HINT_DELAY)
    }

    /// 读得太久了：告诉用户还在读。
    pub(super) fn on_reading_slow(&mut self) {
        if let Some(reading) = self.reading.as_mut() {
            reading.hinted = true;
            self.flash(READING.into(), Tone::Normal, None);
        }
    }
}

/// 复制来的文件里打开哪一个：头一个看得出是图像、压缩包或文件夹的；一个也看不出来，
/// 就取头一个还在的（打不开时由打开流程说明原因，和拖进窗口一样）；一个都不在了是 `None`。
fn pick_file(paths: Vec<PathBuf>) -> Option<PathBuf> {
    let openable = |p: &&PathBuf| {
        let p: &Path = p;
        folder::is_supported(p) || archive::is_archive(p) || p.is_dir()
    };
    paths
        .iter()
        .find(openable)
        .or_else(|| paths.iter().find(|p| p.exists()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikna-paste-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_first_image_or_folder_among_copied_files_is_opened() {
        let dir = temp("pick");
        let note = dir.join("note.txt");
        let photo = dir.join("photo.JPG");
        let later = dir.join("later.png");
        let sub = dir.join("album");
        for f in [&note, &photo, &later] {
            fs::write(f, b"x").unwrap();
        }
        fs::create_dir_all(&sub).unwrap();

        // 先跳过不是图的，取头一个图像；扩展名不分大小写
        assert_eq!(
            pick_file(vec![note.clone(), photo.clone(), later.clone()]),
            Some(photo.clone())
        );
        // 文件夹也算能打开的
        assert_eq!(pick_file(vec![note.clone(), sub.clone()]), Some(sub));
        // 一个也看不出是图：取头一个还在的（打不开时由打开流程说明原因）
        let gone = dir.join("gone.txt");
        assert_eq!(pick_file(vec![gone.clone(), note.clone()]), Some(note));
        // 都不在了
        assert_eq!(pick_file(vec![gone]), None);
        assert_eq!(pick_file(Vec::new()), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
