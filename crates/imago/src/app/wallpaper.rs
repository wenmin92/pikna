//! 设为桌面壁纸：把眼前的图交给系统当桌面背景。
//!
//! 壁纸文件放在配置文件夹里、由本程序保管：不依赖原文件还在不在（删了原图桌面不会变黑），
//! 记路径的系统（GNOME、KDE、feh）也有个固定的地方可指。
//! 眼前的图就是磁盘上某个 JPEG、PNG、BMP 文件原样的样子（没改过、没按 EXIF 方向转正过、
//! 没换算过色彩）时，原样拷一份，不重新压缩；其余的（编辑过的、压缩包里的、系统不认的格式）
//! 把眼前这一帧编成 PNG。系统不肯收原样拷来的文件时，也改用编出来的 PNG 再试一次。
//!
//! 整件事（拷贝或编码、交给系统）都在后台做，做完在信息条里说一声。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{App, DONE_FLASH, FAILED_FLASH};
use crate::encode::{self, Format, Options};
use crate::guard;
use crate::jobs::Finished;
use crate::picture::Picture;
use crate::platform::wallpaper;
use crate::source::Source;
use crate::ui::overlay::Tone;

/// 壁纸文件名的开头：在配置文件夹（或临时文件夹）里认得出哪些是自己放的，清理时只动它们。
const PREFIX: &str = "imago-wallpaper-";

const SETTING: &str = "正在设为壁纸…";

impl App {
    /// 把眼前的图设为桌面壁纸（动画取正在显示的这一帧）。
    pub(super) fn set_wallpaper(&mut self) {
        let Some(pic) = self.pic.clone() else {
            return;
        };
        // 上一步编辑还在后台做：现在的画面马上要变，等它做完再设才是用户要的
        if self.editing() {
            self.flash_busy();
            return;
        }
        if self.wallpapering {
            self.flash(
                "上一次还没设完，请稍候".into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        let unedited = !self.history.can_undo();
        let original = self
            .shown
            .as_ref()
            .and_then(|source| original_file(source, &pic, unedited));
        let frame = self.frame.min(pic.frames.len().saturating_sub(1));
        let dir = keeping_place(self.settings.config_path());
        // 出了岔子（panic）也要交回结果，否则界面会一直停在“正在设为壁纸”
        let spawned = self.jobs.spawn("imago-wallpaper", move || {
            Finished::Wallpaper(guard::run_fallible("设为壁纸", move || {
                apply(&wallpaper::set, &dir, original.as_deref(), &pic, frame)
            }))
        });
        match spawned {
            Ok(()) => {
                self.wallpapering = true;
                self.flash(SETTING.into(), Tone::Normal, None);
            }
            Err(e) => self.flash(
                format!("无法开始设置壁纸：{e}"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 后台设完了。
    pub(super) fn on_wallpaper(&mut self, result: Result<(), String>) {
        self.wallpapering = false;
        match result {
            Ok(()) => self.flash("已设为桌面壁纸".into(), Tone::Normal, Some(DONE_FLASH)),
            Err(why) => self.flash(
                format!("无法设为壁纸：{why}"),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }
}

/// 壁纸文件放哪：配置文件夹（便携模式下是程序旁边）；没有配置文件夹就用临时文件夹。
fn keeping_place(config_file: Option<&Path>) -> PathBuf {
    config_file
        .and_then(Path::parent)
        .map_or_else(std::env::temp_dir, Path::to_path_buf)
}

/// 眼前的 `pic`（来自 `source`）能不能直接用磁盘上的原文件当壁纸：能就返回那个文件。
/// `unedited` 是说没有动过它（撤销栈是空的）。
///
/// 必须是普通文件、系统直接认的类型，而且画面上的像素就是文件里的像素：
/// JPEG 看记下的来源有没有变（转过、翻过、方向标签、文件被别人改过都不算）；
/// 没有来源记录的 JPEG 无从核对方向，不冒险；PNG 若带 EXIF，像素可能已按方向转正过，同理。
fn original_file(source: &Source, pic: &Picture, unedited: bool) -> Option<PathBuf> {
    let Source::File(path) = source else {
        return None;
    };
    if !unedited || !wallpaper::accepts(path) || pic.meta.converted_from.is_some() {
        return None;
    }
    let same = match &pic.origin {
        Some(origin) => origin.is_unchanged(),
        None => !is_jpeg(path) && pic.meta.exif.is_none(),
    };
    same.then(|| path.clone())
}

fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
}

/// 备好壁纸文件并交给 `set`（系统的接口，测试里换成假的）：先试原文件的拷贝，系统不收（或拷不了）
/// 就试编出来的 PNG。成功后清掉先前留下的壁纸文件；失败不留下半成品。
fn apply(
    set: &dyn Fn(&Path) -> Result<(), String>,
    dir: &Path,
    original: Option<&Path>,
    pic: &Picture,
    frame: usize,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("无法创建文件夹 {}：{e}", dir.display()))?;
    // 每次换一个名字：Windows 与 GNOME 看到同一个路径可能认为壁纸没变而不刷新
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut failure = None;
    let copy = original.map(Way::Copy);
    // 第 n 次尝试的名字用 stamp + n：失败的那一份已经删了，但名字不重复总是省心
    for (n, way) in copy.into_iter().chain([Way::Export]).enumerate() {
        let target = dir.join(file_name(stamp + n as u128, &way));
        let made = match &way {
            Way::Copy(from) => copy_file(from, &target).map_err(|e| e.to_string()),
            Way::Export => export_png(pic, frame, &target),
        };
        let outcome = made.and_then(|()| set(&target));
        match outcome {
            Ok(()) => {
                tidy(dir, &target);
                return Ok(());
            }
            Err(why) => {
                let _ = fs::remove_file(&target);
                // 导出的 PNG 都不行，就没有别的办法了；原文件那一路的失败只是换条路再试
                failure = Some(why);
            }
        }
    }
    Err(failure.unwrap_or_else(|| "没有可用的图像".into()))
}

/// 壁纸文件的来路。
enum Way<'a> {
    /// 原样拷这个文件。
    Copy(&'a Path),
    /// 把眼前这一帧编成 PNG。
    Export,
}

fn file_name(stamp: u128, way: &Way) -> String {
    let ext = match way {
        Way::Copy(from) => from
            .extension()
            .and_then(|e| e.to_str())
            .map_or_else(|| "png".to_string(), str::to_ascii_lowercase),
        Way::Export => "png".to_string(),
    };
    format!("{PREFIX}{stamp}.{ext}")
}

/// 拷文件；拷到一半出错就把半截的删掉。
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to).map(drop).inspect_err(|_| {
        let _ = fs::remove_file(to);
    })
}

fn export_png(pic: &Picture, frame: usize, to: &Path) -> Result<(), String> {
    let encoded = encode::encode_picture(pic, frame, Format::Png, &Options::default())?;
    encode::write_file_with(to, &encoded.bytes, |_| Ok(()))
        .map_err(|e| format!("无法写入 {}：{e}", to.display()))
}

/// 删掉 `dir` 里先前放的壁纸文件，只留 `keep`。删不掉（被占用了）也不要紧，下次再清。
fn tidy(dir: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(PREFIX));
        if ours && path != keep {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests;
