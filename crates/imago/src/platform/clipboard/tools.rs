//! 借外部程序写剪贴板（Windows 以外）：选程序、拼命令行与要喂给它的数据。
//!
//! Linux 的 wl-copy 与 xclip 都是读完标准输入就把数据交给显示服务、自己留一份在后台守着，
//! 前台这个进程很快退出；macOS 用 osascript。命令行与数据的拼装都是纯函数；
//! 真去运行它们见 [`super::super::runner`]。

// Windows 上这个模块只为让纯函数的测试能在开发机上跑
#![cfg_attr(windows, allow(dead_code))]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::super::dialogs::{applescript_quote, is_program, on_path};
use super::super::reveal::file_uri;

/// 借来写剪贴板的程序（Linux）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    WlCopy,
    Xclip,
}

impl Tool {
    pub fn program(self) -> &'static str {
        match self {
            Tool::WlCopy => "wl-copy",
            Tool::Xclip => "xclip",
        }
    }

    /// 把标准输入的内容以 `mime` 类型放进剪贴板的命令行参数。
    pub fn args(self, mime: &str) -> Vec<String> {
        let args: &[&str] = match self {
            Tool::WlCopy => &["--type", mime],
            Tool::Xclip => &["-selection", "clipboard", "-t", mime, "-i"],
        };
        args.iter().map(|a| a.to_string()).collect()
    }
}

/// 用哪个程序：Wayland 会话先找 wl-copy；有 X11 显示（纯 X11 会话，或 Wayland 下的 XWayland）
/// 就还能用 xclip；两种显示都没有就没法复制。
pub fn pick(
    wayland: bool,
    x11: bool,
    path: &OsStr,
    is_prog: impl Fn(&Path) -> bool,
) -> Option<Tool> {
    let mut order = Vec::new();
    if wayland {
        order.push(Tool::WlCopy);
    }
    if x11 {
        order.push(Tool::Xclip);
    }
    order
        .into_iter()
        .find(|t| on_path(t.program(), path, &is_prog))
}

/// 找不到程序时给用户的说明。
pub fn missing_hint(wayland: bool, x11: bool) -> String {
    if !wayland && !x11 {
        "没有图形会话（没有 WAYLAND_DISPLAY 或 DISPLAY），无法使用剪贴板".to_string()
    } else {
        "没有找到 wl-copy 或 xclip，无法使用剪贴板：请安装其中一个\
         （例如 sudo apt install wl-clipboard xclip）"
            .to_string()
    }
}

/// 这台机器上现成的剪贴板程序，找不到就说明为什么。
pub fn installed() -> Result<Tool, String> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let (wayland, x11) = (set("WAYLAND_DISPLAY"), set("DISPLAY"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    pick(wayland, x11, &path, is_program).ok_or_else(|| missing_hint(wayland, x11))
}

/// 要放进剪贴板的文件列表：（类型，内容）。KDE 的文件管理器认 `text/uri-list`；
/// GNOME 系（Nautilus、Nemo、Caja、Thunar、PCManFM 等）认 `x-special/gnome-copied-files`。
pub fn file_payload(desktop: &str, paths: &[PathBuf]) -> (&'static str, String) {
    let uris: Vec<String> = paths.iter().map(|p| file_uri(p)).collect();
    if desktop.to_ascii_lowercase().contains("kde") {
        ("text/uri-list", uris.join("\r\n") + "\r\n")
    } else {
        (
            "x-special/gnome-copied-files",
            format!("copy\n{}", uris.join("\n")),
        )
    }
}

/// macOS：把 PNG 文件的内容放进剪贴板的脚本。
pub fn macos_image_script(png: &Path) -> String {
    format!(
        "set the clipboard to (read (POSIX file {}) as «class PNGf»)",
        applescript_quote(&png.to_string_lossy())
    )
}

/// macOS：把这些文件放进剪贴板的脚本（Finder 里可以直接粘贴）。
pub fn macos_files_script(paths: &[PathBuf]) -> String {
    let items: Vec<String> = paths
        .iter()
        .map(|p| format!("POSIX file {}", applescript_quote(&p.to_string_lossy())))
        .collect();
    format!("set the clipboard to {{{}}}", items.join(", "))
}
