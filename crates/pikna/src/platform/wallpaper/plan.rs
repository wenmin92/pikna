//! Windows 以外设壁纸要运行的命令：按桌面环境挑办法，把命令行拼出来。
//!
//! 全是纯函数，在任何平台上都能测；真去运行见 [`super::set`]。

// Windows 上这个模块只为让纯函数的测试能在开发机上跑
#![cfg_attr(windows, allow(dead_code))]

use std::path::Path;

use super::super::dialogs::applescript_quote;
use super::super::reveal::file_uri;
use crate::i18n::{tr, tr_fmt};

/// 一条要运行的命令。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub program: &'static str,
    pub args: Vec<String>,
    /// 失败了也不要紧（比如旧版 GNOME 没有深色模式的那个键）。
    pub optional: bool,
}

/// 桌面环境：只分设壁纸的办法不一样的几类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Gnome,
    Cinnamon,
    Mate,
    Kde,
    /// 认不出的桌面（XFCE、LXQt、各种平铺窗口管理器……）：只能碰运气用 feh。
    Other,
}

impl Desktop {
    /// 由 `XDG_CURRENT_DESKTOP` 判断。它是冒号隔开的几项（例如 `ubuntu:GNOME`），不分大小写。
    pub fn from_env(value: &str) -> Desktop {
        let lower = value.to_ascii_lowercase();
        let has = |names: &[&str]| lower.split(':').any(|part| names.contains(&part));
        if has(&["kde"]) {
            Desktop::Kde
        } else if has(&["x-cinnamon", "cinnamon"]) {
            Desktop::Cinnamon
        } else if has(&["mate"]) {
            Desktop::Mate
        } else if has(&["gnome", "unity", "budgie", "pantheon"]) {
            Desktop::Gnome
        } else {
            Desktop::Other
        }
    }
}

/// GVariant 文本里的字符串：单引号括起来，里面的反斜杠与单引号转义。
/// gsettings 的值就是按这个格式读的。
pub fn gvariant_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\\' || c == '\'' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// 在 `desktop` 上把 `path`（绝对路径）设成壁纸要依次运行的命令；铺满桌面（保持比例，多出的裁掉）。
pub fn steps(desktop: Desktop, path: &Path) -> Vec<Step> {
    let text = path.to_string_lossy().into_owned();
    let gsettings = |schema: &str, key: &str, value: &str, optional: bool| Step {
        program: "gsettings",
        args: vec![
            "set".into(),
            schema.into(),
            key.into(),
            gvariant_string(value),
        ],
        optional,
    };
    match desktop {
        Desktop::Gnome => {
            let (schema, uri) = ("org.gnome.desktop.background", file_uri(path));
            vec![
                gsettings(schema, "picture-options", "zoom", false),
                gsettings(schema, "picture-uri", &uri, false),
                // GNOME 42 起深色模式另有一个键；老版本没有它
                gsettings(schema, "picture-uri-dark", &uri, true),
            ]
        }
        Desktop::Cinnamon => {
            let schema = "org.cinnamon.desktop.background";
            vec![
                gsettings(schema, "picture-options", "zoom", false),
                gsettings(schema, "picture-uri", &file_uri(path), false),
            ]
        }
        Desktop::Mate => {
            let schema = "org.mate.background";
            vec![
                gsettings(schema, "picture-options", "zoom", false),
                gsettings(schema, "picture-filename", &text, false),
            ]
        }
        Desktop::Kde => vec![Step {
            program: "plasma-apply-wallpaperimage",
            args: vec![text],
            optional: false,
        }],
        Desktop::Other => vec![Step {
            program: "feh",
            args: vec!["--bg-fill".into(), text],
            optional: false,
        }],
    }
}

/// macOS：让每个桌面（每块屏幕、每个空间）都换上这张图的脚本。
pub fn macos_script(path: &Path) -> String {
    format!(
        "tell application \"System Events\" to tell every desktop to set picture to {}",
        applescript_quote(&path.to_string_lossy())
    )
}

/// 命令没成功时，给用户的说明：`why` 是命令那边报的原因，`name` 是 `XDG_CURRENT_DESKTOP` 的值。
pub fn explain(desktop: Desktop, name: &str, why: &str) -> String {
    match desktop {
        Desktop::Kde => {
            tr_fmt!(
                "{why}（需要 KDE Plasma 5.25 或更新版本自带的 plasma-apply-wallpaperimage）",
                why = why
            )
        }
        Desktop::Other => {
            let name = if name.is_empty() { tr("未知") } else { name };
            tr_fmt!("{why}。这个桌面环境（{name}）没有内置的办法，请安装 feh（例如 sudo apt install feh），\
                 或者在系统设置里手动选这张图", why = why, name = name)
        }
        Desktop::Gnome | Desktop::Cinnamon | Desktop::Mate => why.to_string(),
    }
}
