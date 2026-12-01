//! macOS 自带的文字识别：Vision 框架的 `VNRecognizeTextRequest`（macOS 10.15 起有）。
//!
//! 这里没有链接 Objective-C 的库，而是交给系统自带的 `osascript` 去跑一段 JavaScript for Automation
//! （见 `vision.js`）：脚本调 Vision，把每一行的文字与外框按 [`super::protocol`] 的格式打出来。
//! 这样不必为一个功能加一整套 Objective-C 的绑定，程序也不会因此变大。

// 别的系统上这个引擎不会被选中，但代码照常编译（测试要用）
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use super::protocol::{self, Problem};
use super::{exec, Error, Languages, Output};
use crate::i18n::{list_sep, n_, tr, tr_fmt, Msg};

const SCRIPT: &str = include_str!("vision.js");

/// 这个引擎叫什么（给人看的名字，经 [`Msg::tr`] 取）。
pub const NAME: Msg = n_("macOS 自带的识别");

/// 识别 `images`（每张是一个 PNG 文件，`sizes` 是它们的宽高，像素）。
/// `wanted` 是想用的语言（BCP-47 标签，依次试），空就用系统设置里的偏好语言。
pub fn recognize(
    images: &[PathBuf],
    sizes: &[(usize, usize)],
    wanted: &[String],
    cancel: &AtomicBool,
) -> Result<Output, Error> {
    let mut cmd = command();
    cmd.env("PIKNA_OCR_IMAGES", exec::join_paths(images))
        .env("PIKNA_OCR_SIZES", size_list(sizes))
        .env("PIKNA_OCR_LANGS", wanted.join(","));
    let done = exec::run(&mut cmd, exec::timeout_for(images.len()), cancel)?;
    protocol::parse(&String::from_utf8_lossy(&done.stdout)).into_output(
        NAME.tr(),
        "osascript",
        done.status.success(),
        &done.stderr,
        images.len(),
        |installed| no_language(wanted, installed),
    )
}

/// Vision 能识别的语言：标签与显示名（两者相同，Vision 只给标签）。
pub fn languages(cancel: &AtomicBool) -> Result<Languages, Error> {
    let mut cmd = command();
    cmd.env("PIKNA_OCR_LIST", "1");
    let done = exec::run(&mut cmd, exec::timeout_for(1), cancel)?;
    let report = protocol::parse(&String::from_utf8_lossy(&done.stdout));
    match report.error {
        Some(Problem::Other(why) | Problem::NoLanguage(why)) => Err(Error::Failed(tr_fmt!(
            "{engine}出了错：{why}",
            engine = NAME.tr(),
            why = why
        ))),
        None if report.languages.is_empty() && !done.status.success() => {
            Err(Error::Failed(exec::with_detail(
                tr_fmt!("{host} 没有交回结果", host = "osascript"),
                exec::first_complaint(&done.stderr),
            )))
        }
        None => Ok(report.languages),
    }
}

/// 想要的语言 Vision 一种也不认：说清想要什么、认哪些。
fn no_language(wanted: &[String], supported: &str) -> String {
    let have = if supported.is_empty() {
        tr("这个系统版本没有告诉我们它认哪些语言").to_string()
    } else {
        tr_fmt!("它认的有：{}", supported.replace(',', list_sep()))
    };
    tr_fmt!(
        "macOS 自带的识别不认“{wanted}”（{have}）。\
         把设置 ocr.languages 改成它认得的语言，或者装 tesseract 来识别",
        wanted = wanted.join(list_sep()),
        have = have
    )
}

/// 每张图的宽高，一行一张，宽高之间一个空格。
fn size_list(sizes: &[(usize, usize)]) -> String {
    sizes
        .iter()
        .map(|(w, h)| format!("{w} {h}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 启动脚本的命令（环境变量由调用方接着设）。
fn command() -> Command {
    let mut cmd = Command::new("osascript");
    cmd.args(["-l", "JavaScript", "-e", SCRIPT]);
    cmd
}

#[cfg(test)]
mod tests;
