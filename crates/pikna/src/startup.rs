//! 开窗口看图时命令行上的起始参数：`pikna --fullscreen photo.jpg`。
//!
//! 参数放在路径前后都行；`--` 之后的一律当路径（文件名真以 `--` 开头时用）。
//! Windows 上还认 Vieas 的写法 `/f`、`/a`、`/s`、`/v`，Vieas 留下的快捷方式与“发送到”接着能用——
//! 只有当前目录里没有叫这个名字的文件时才当选项读。
//!
//! 单实例开着时，这些参数连同文件一起交给已经开着的窗口（见 [`crate::instance`]），
//! 所以带参数再开一次，已有的窗口也会照办。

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
}

impl Start {
    /// 协议里各项的写法，也是命令行上选项的名字（去掉 `--`）。
    const NAMES: [&'static str; 3] = ["fullscreen", "slideshow", "edit"];

    fn flags(&mut self) -> [&mut bool; 3] {
        [&mut self.fullscreen, &mut self.slideshow, &mut self.edit]
    }

    /// 交给别的进程时的写法：开着的项用逗号隔开，一项也没有就是空的。
    pub fn to_wire(self) -> String {
        let Start {
            fullscreen,
            slideshow,
            edit,
        } = self;
        Self::NAMES
            .iter()
            .zip([fullscreen, slideshow, edit])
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
            long if long.starts_with("--") => {
                return Err(format!("不认识的选项 {long}（用 pikna --help 查看用法）"));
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
