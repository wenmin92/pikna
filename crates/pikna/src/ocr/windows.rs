//! Windows 自带的文字识别：`Windows.Media.Ocr`，不用装任何东西（装了语言就能认那种语言）。
//!
//! 它是 WinRT 的接口。要在 Rust 里直接调，得带上一大套 WinRT 的绑定，体积不值；
//! 所以把活儿交给系统自带的 Windows PowerShell 5.1：一段脚本（见 `windows.ps1`）装好图、调引擎、
//! 把每一行的文字与外框一行一行打在标准输出上（格式见 [`super::protocol`]），这里只管启动与读结果。
//! 脚本作为 `-EncodedCommand` 传过去：既不用写临时文件，也不受“禁止运行脚本”的执行策略管（策略管的是脚本文件）。

// 别的系统上这个引擎不会被选中，但代码照常编译（测试要用）
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use super::protocol::{self, Problem};
use super::{exec, Error, Languages, Output};
use crate::i18n::{list_sep, n_, tr, tr_fmt, Msg};

const SCRIPT: &str = include_str!("windows.ps1");

/// 这个引擎叫什么（给人看的名字，经 [`Msg::tr`] 取）。
pub const NAME: Msg = n_("Windows 自带的识别");

/// 脚本里每张图最多认几遍（一种语言一遍，见 `windows.ps1` 的 `$MaxEngines`）：算超时用。
const MAX_PASSES: usize = 3;

/// 识别 `images`（每张是一个 PNG 文件）。`wanted` 是想用的语言（BCP-47 标签）：装了的每种各认一遍
/// （最多三种）再合起来，见 [`super::merge`]；空就用 Windows 里这个用户的语言，同样各认一遍。
pub fn recognize(
    images: &[PathBuf],
    wanted: &[String],
    cancel: &AtomicBool,
) -> Result<Output, Error> {
    let mut cmd = command();
    cmd.env("PIKNA_OCR_IMAGES", exec::join_paths(images))
        .env("PIKNA_OCR_LANGS", wanted.join(","));
    let done = exec::run(
        &mut cmd,
        exec::timeout_for(images.len() * MAX_PASSES),
        cancel,
    )?;
    protocol::parse(&String::from_utf8_lossy(&done.stdout)).into_output(
        NAME.tr(),
        "PowerShell",
        done.status.success(),
        &done.stderr,
        images.len(),
        |installed| no_language(wanted, installed),
    )
}

/// 系统里装了哪些识别语言：标签与显示名。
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
                tr_fmt!("{host} 没有交回结果", host = "PowerShell"),
                exec::first_complaint(&done.stderr),
            )))
        }
        None => Ok(report.languages),
    }
}

/// 没有可用的识别语言：说清想要什么、已有什么、怎么装。
fn no_language(wanted: &[String], installed: &str) -> String {
    let want = if wanted.is_empty() {
        tr("你的 Windows 语言列表里的语言").to_string()
    } else {
        wanted.join(list_sep())
    };
    let have = if installed.is_empty() {
        tr("现在一种也没有").to_string()
    } else {
        tr_fmt!("现在有：{}", installed.replace(',', list_sep()))
    };
    tr_fmt!(
        "Windows 里没有装“{want}”的文字识别（{have}）。\
         到“设置 → 时间和语言 → 语言和区域”添加这种语言，并勾上它的“光学字符识别”（OCR）功能；\
         或者把设置 ocr.languages 改成已有的语言，也可以装 tesseract 来识别",
        want = want,
        have = have
    )
}

/// Windows PowerShell 5.1 的位置：先看系统目录，再退回到 PATH 里的名字。
fn powershell() -> PathBuf {
    let in_system = std::env::var_os("SystemRoot")
        .map(|root| Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .filter(|path| path.is_file());
    in_system.unwrap_or_else(|| PathBuf::from("powershell.exe"))
}

/// 启动脚本的命令（环境变量由调用方接着设）。
fn command() -> Command {
    let mut cmd = Command::new(powershell());
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-NoLogo",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
    ])
    .arg(encode_command(SCRIPT));
    cmd
}

/// `-EncodedCommand` 要的写法：UTF-16 小端字节的 Base64。
fn encode_command(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&bytes)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | (u32::from(b) << (16 - 8 * i)));
        for k in 0..4 {
            // 一组三个字节出四个字符；不足三个字节的，后面补等号
            if k <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * k)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
