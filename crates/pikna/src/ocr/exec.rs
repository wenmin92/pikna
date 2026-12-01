//! 把外部的识别程序跑起来：不弹控制台窗口、有时限、能中途叫停。

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::Error;
use crate::i18n::{detail_sep, tr_fmt};
use crate::platform::runner::{self, Captured, Stopped};

/// 每一路输出最多收这么多字节：一张密密麻麻的整页文字也用不到几兆，再多就是出了岔子。
const OUTPUT_LIMIT: usize = 32 << 20;

/// 一次识别最长等多久：每块图给 `PER_TILE`，再加上程序启动的固定开销，封顶 `MOST`。
pub fn timeout_for(tiles: usize) -> Duration {
    const BASE: u64 = 60;
    const PER_TILE: u64 = 40;
    const MOST: u64 = 900;
    Duration::from_secs((BASE + PER_TILE * tiles as u64).min(MOST))
}

/// Windows 上的程序是控制台程序，不加这个标志从窗口程序里启动它会闪出一个黑窗口。
#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_: &mut Command) {}

/// 运行 `cmd` 等它结束，收下两路输出。程序不存在是 [`Error::Unavailable`]（换个引擎也许行），
/// 超时与等待出错是 [`Error::Failed`]，被叫停是 [`Error::Cancelled`]。
pub fn run(cmd: &mut Command, timeout: Duration, cancel: &AtomicBool) -> Result<Captured, Error> {
    hide_window(cmd);
    runner::run_collect(cmd, timeout, cancel, OUTPUT_LIMIT).map_err(|stopped| match stopped {
        Stopped::Start(why) => Error::Unavailable(why),
        Stopped::Timeout => Error::Failed(tr_fmt!(
            "识别用了太久（超过 {} 秒），已经停掉",
            timeout.as_secs()
        )),
        Stopped::Cancelled => Error::Cancelled,
        Stopped::Wait(why) => Error::Failed(why),
    })
}

/// 把图片路径排成一份“一行一个”的清单，经环境变量交给脚本（路径里可以有空格与中文，只是不能有换行）。
pub fn join_paths(paths: &[PathBuf]) -> OsString {
    let mut out = OsString::new();
    for (i, path) in paths.iter().enumerate() {
        if i > 0 {
            out.push("\n");
        }
        out.push(path);
    }
    out
}

/// 程序留在错误输出里的头一句话（跳过空行），截到合理的长度；什么也没说是 `None`。
pub fn first_complaint(stderr: &[u8]) -> Option<String> {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::trim)
        // PowerShell 把错误包成 CLIXML 写出来，那一行对人没有用
        .find(|line| !line.is_empty() && !line.starts_with("#< CLIXML") && !line.starts_with('<'))
        .map(|line| line.chars().take(300).collect())
}

/// 在 `what` 后面接上细节（中间用 [`detail_sep`]）；没有细节就是 `what` 本身。
/// 细节多半是程序留在错误输出里的头一句话（见 [`first_complaint`]）：它是程序的原话，不翻译。
pub fn with_detail(what: String, detail: Option<String>) -> String {
    match detail {
        Some(detail) => format!("{what}{}{detail}", detail_sep()),
        None => what,
    }
}

#[cfg(test)]
mod tests;
