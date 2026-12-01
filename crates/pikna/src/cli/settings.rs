//! `pikna config` 的各个子命令：位置与检查、列出、查看、修改、取消、用编辑器打开。
//!
//! 修改都经 [`config::setting`]：只动要改的那几行，保留用户写的注释与排版；
//! 设置窗口走的是同一条路，所以命令行、面板与直接改文件三者看到的永远是同一份配置。

use std::ffi::OsString;
use std::path::Path;

use super::Command;
use crate::config::{self, setting, Settings};
use crate::i18n::{tr, tr_fmt, trn};
use crate::keymap::{self, Keymap};
use crate::platform;

/// `pikna config` 的各个子命令。
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigCmd {
    /// 不带子命令：配置文件在哪、读起来有没有问题；`init` 为真时没有就先建一份带说明的。
    Show {
        init: bool,
    },
    Path,
    List,
    Get(String),
    Set(String, String),
    Unset(String),
    Edit,
}

/// 子命令的名字，`-h` 跟在它们后面也是求助。
const SUBCOMMANDS: [&str; 6] = ["path", "list", "edit", "get", "set", "unset"];

/// `config` 后面的参数。
pub(super) fn parse(rest: &[OsString]) -> Result<Command, String> {
    let words: Vec<&str> = rest
        .iter()
        .map(|arg| {
            arg.to_str()
                .ok_or_else(|| tr("config：参数不是有效的文字").to_string())
        })
        .collect::<Result<_, _>>()?;
    let cmd = match words.as_slice() {
        [] => ConfigCmd::Show { init: false },
        ["-h" | "--help", ..] => return Ok(Command::Help),
        [sub, "-h" | "--help"] if SUBCOMMANDS.contains(sub) => return Ok(Command::Help),
        ["--init"] => ConfigCmd::Show { init: true },
        ["path"] => ConfigCmd::Path,
        ["list"] => ConfigCmd::List,
        ["edit"] => ConfigCmd::Edit,
        ["get", name] => ConfigCmd::Get((*name).to_string()),
        ["set", name, value] => ConfigCmd::Set((*name).to_string(), (*value).to_string()),
        ["unset", name] => ConfigCmd::Unset((*name).to_string()),
        [sub, ..] if SUBCOMMANDS.contains(sub) => {
            return Err(tr_fmt!(
                "config {sub}：参数的个数不对（pikna --help 看用法）",
                sub = sub
            ))
        }
        [other, ..] => return Err(tr_fmt!("config：不认识的参数“{other}”", other = other)),
    };
    Ok(Command::Config(cmd))
}

/// 一次执行的结果：该打到标准输出与标准错误的文字，以及退出码。
#[derive(Debug, Default)]
pub(super) struct Output {
    pub out: String,
    pub err: String,
    pub code: i32,
}

impl Output {
    fn said(out: String) -> Output {
        Output {
            out,
            ..Output::default()
        }
    }

    fn failed(why: &str) -> Output {
        Output {
            err: format!("pikna: {why}\n"),
            code: 1,
            ..Output::default()
        }
    }
}

/// 值给人看的样子：空串写成 `""`，不然看不出来是空还是没打出来。
fn shown(value: &str) -> &str {
    if value.is_empty() {
        "\"\""
    } else {
        value
    }
}

/// 执行一个子命令。
pub(super) fn execute(cmd: ConfigCmd, settings: &mut Settings) -> Output {
    match cmd {
        ConfigCmd::Show { init } => {
            let (out, code) = config_report(settings, init);
            Output {
                out,
                code,
                ..Output::default()
            }
        }
        ConfigCmd::Path => match settings.config_path() {
            Some(path) => Output::said(format!("{}\n", path.display())),
            None => Output::failed(config::NO_CONFIG_DIR.tr()),
        },
        ConfigCmd::List => {
            let (_, problems) = Keymap::from_config(&settings.config);
            Output {
                out: setting::list(&settings.config),
                err: problems
                    .iter()
                    .map(|p| tr_fmt!("pikna: 配置文件有问题：{p}\n", p = p))
                    .collect(),
                code: 0,
            }
        }
        ConfigCmd::Get(name) => match setting::get(&settings.config, &name) {
            Ok(value) => Output::said(format!("{value}\n")),
            Err(why) => Output::failed(&why),
        },
        ConfigCmd::Set(name, value) => {
            match settings.change(&[setting::Op::set(&name, &value)]) {
                Ok(changed) => {
                    // 读回来的才是生效的值（颜色写成统一的格式、命令名写成规范的名字）
                    let now = setting::get(&settings.config, &name).unwrap_or(value);
                    let value = shown(&now);
                    // 整句各写一条：跟在后面的那一句，英文要不要空格、怎么写，由译文自己定
                    Output::said(match saved_to(settings, changed) {
                        Some(path) => tr_fmt!(
                            "{name} = {value}（已写入 {path}）\n",
                            name = name,
                            value = value,
                            path = path.display()
                        ),
                        None => tr_fmt!(
                            "{name} = {value}（本来就是这样，没有改动）\n",
                            name = name,
                            value = value
                        ),
                    })
                }
                Err(why) => Output::failed(&why),
            }
        }
        ConfigCmd::Unset(name) => match settings.change(&[setting::Op::unset(&name)]) {
            Ok(true) => Output::said(match saved_to(settings, true) {
                Some(path) => tr_fmt!(
                    "已取消 {name}（已写入 {path}）\n",
                    name = name,
                    path = path.display()
                ),
                None => tr_fmt!("已取消 {name}（本来就是这样，没有改动）\n", name = name),
            }),
            Ok(false) => Output::said(tr_fmt!("{name} 本来就没有设置，没有改动\n", name = name)),
            Err(why) => Output::failed(&why),
        },
        ConfigCmd::Edit => edit(settings),
    }
}

/// 写入成功之后：配置文件写到了哪里；没有实际改动（或没有配置文件的位置）就是 `None`。
fn saved_to(settings: &Settings, changed: bool) -> Option<&Path> {
    settings.config_path().filter(|_| changed)
}

/// 用文本编辑器打开配置文件；还没有就先建一份带说明的。
fn edit(settings: &Settings) -> Output {
    let Some(path) = settings.config_path() else {
        return Output::failed(config::NO_CONFIG_DIR.tr());
    };
    if let Err(e) = config::create_if_missing(path, &keymap::template()) {
        return Output::failed(&tr_fmt!(
            "无法创建 {path}：{e}",
            path = path.display(),
            e = e
        ));
    }
    match platform::open_in_text_editor(path) {
        Ok(()) => Output::said(tr_fmt!("已打开 {}\n", path.display())),
        Err(why) => Output::failed(&why),
    }
}

/// `pikna config` 的输出与退出码：配置文件在哪、读起来有没有问题（有问题退出码为 1）。
/// `init` 为真而文件还没有时，先建一份带说明的。
pub(super) fn config_report(settings: &mut Settings, init: bool) -> (String, i32) {
    let Some(path) = settings.config_path().map(Path::to_path_buf) else {
        return (format!("{}\n", config::NO_CONFIG_DIR), 1);
    };
    let mut out = String::new();
    if init {
        match config::create_if_missing(&path, &keymap::template()) {
            Ok(true) => {
                out.push_str(&tr_fmt!("已创建 {}\n", path.display()));
                settings.reload_config();
            }
            Ok(false) => out.push_str(tr("配置文件已经有了，没有改动\n")),
            Err(e) => {
                return (
                    tr_fmt!("无法创建 {path}：{e}\n", path = path.display(), e = e),
                    1,
                )
            }
        }
    }
    let state = if path.is_file() {
        tr("已有")
    } else {
        tr("还没有，pikna config --init 可以建一份带说明的")
    };
    out.push_str(&tr_fmt!(
        "配置文件：{path}（{state}）\n",
        path = path.display(),
        state = state
    ));
    if let Some(state) = settings.state_path() {
        out.push_str(&tr_fmt!("状态文件：{}\n", state.display()));
    }
    let (_, problems) = Keymap::from_config(&settings.config);
    if problems.is_empty() {
        out.push_str(tr("读取正常\n"));
        return (out, 0);
    }
    out.push_str(&trn!(
        problems.len(),
        "发现 {count} 处问题：\n",
        count = problems.len()
    ));
    for problem in &problems {
        out.push_str(&format!("  {problem}\n"));
    }
    (out, 1)
}

#[cfg(test)]
mod tests;
