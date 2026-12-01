//! 开窗口看图时命令行上的起始参数：`pikna --fullscreen photo.jpg`。
//!
//! 参数放在路径前后都行；`--` 之后的一律当路径（文件名真以 `--` 开头时用）。
//! Windows 上还认 Vieas 的写法 `/f`、`/a`、`/s`、`/v`，Vieas 留下的快捷方式与“发送到”接着能用——
//! 只有当前目录里没有叫这个名字的文件时才当选项读。
//!
//! 单实例开着时，这些参数连同文件一起交给已经开着的窗口（见 [`crate::instance`]），
//! 所以带参数再开一次，已有的窗口也会照办。唯独 `--new-window` 反过来：它就是要另开一个窗口，
//! 不交给任何别的进程（窗口里的“新窗口”命令就是这样启动新进程的）。

use crate::i18n::tr_fmt;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// 起始参数：一开始就是什么样。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Start {
    /// 一开始就全屏。
    pub fullscreen: bool,
    /// 一开始就放幻灯片（它自己会进全屏）。
    pub slideshow: bool,
    /// 一开始就进编辑视图。
    pub edit: bool,
    /// 一开始就开画廊（缩略图墙）。
    pub gallery: bool,
    /// 另开一个窗口：开着单实例时也不交给已经开着的那一个，自己也不登记成“那一个”。
    /// 只管这一次启动，不会交给别的进程（见 [`Start::to_wire`]）。
    pub new_window: bool,
}

impl Start {
    /// 协议里各项的写法，也是命令行上选项的名字（去掉 `--`）。`new_window` 不在其中：
    /// 它是对自己说的，没有谁可交。
    const NAMES: [&'static str; 4] = ["fullscreen", "slideshow", "edit", "gallery"];

    fn flags(&mut self) -> [&mut bool; 4] {
        [
            &mut self.fullscreen,
            &mut self.slideshow,
            &mut self.edit,
            &mut self.gallery,
        ]
    }

    /// 交给别的进程时的写法：开着的项用逗号隔开，一项也没有就是空的。
    pub fn to_wire(self) -> String {
        let Start {
            fullscreen,
            slideshow,
            edit,
            gallery,
            new_window: _,
        } = self;
        Self::NAMES
            .iter()
            .zip([fullscreen, slideshow, edit, gallery])
            .filter_map(|(name, on)| on.then_some(*name))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// 读回 [`Start::to_wire`] 的写法；认不得的项略过（对方可能是别的版本）。
    pub fn from_wire(text: &str) -> Start {
        let mut start = Start::default();
        for word in text.split(',').map(str::trim) {
            if let Some(at) = Self::NAMES.iter().position(|name| *name == word) {
                *start.flags()[at] = true;
            }
        }
        start
    }
}

/// 把命令行拆成起始参数与路径。不认得的 `--选项` 报错，免得手误（`--fullscren`）被当成文件名。
pub fn split(args: &[OsString]) -> Result<(Start, Vec<OsString>), String> {
    split_with(args, cfg!(windows), |arg| Path::new(arg).exists())
}

fn split_with(
    args: &[OsString],
    dos_style: bool,
    exists: impl Fn(&OsStr) -> bool,
) -> Result<(Start, Vec<OsString>), String> {
    let mut start = Start::default();
    let mut paths = Vec::new();
    let mut only_paths = false;
    for arg in args {
        let Some(text) = arg.to_str().filter(|_| !only_paths) else {
            paths.push(arg.clone());
            continue;
        };
        match text {
            "--" => only_paths = true,
            "--fullscreen" => start.fullscreen = true,
            "--slideshow" => start.slideshow = true,
            "--edit" => start.edit = true,
            "--gallery" => start.gallery = true,
            "--new-window" => start.new_window = true,
            long if long.starts_with("--") => {
                return Err(tr_fmt!(
                    "不认识的选项 {long}（用 pikna --help 查看用法）",
                    long = long
                ));
            }
            dos if dos_style && dos.starts_with('/') && !exists(arg) => {
                match dos.to_ascii_lowercase().as_str() {
                    "/f" => start.fullscreen = true,
                    "/a" => start.slideshow = true,
                    "/s" => start.edit = true,
                    // Vieas 的“普通窗口”：本来就是这样
                    "/v" => {}
                    _ => paths.push(arg.clone()),
                }
            }
            _ => paths.push(arg.clone()),
        }
    }
    Ok((start, paths))
}

#[cfg(test)]
mod tests;
