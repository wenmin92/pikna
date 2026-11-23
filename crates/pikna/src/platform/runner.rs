//! 借系统里现成的命令行程序干活（Windows 以外）：启动、喂标准输入、等它退出。
//!
//! 剪贴板（wl-copy、wl-paste、xclip、osascript、pbcopy、pbpaste）、
//! 桌面壁纸（gsettings、plasma-apply-wallpaperimage、feh）与打印（lp）都不绑定窗口系统的库，
//! 而是把活儿交给这些程序；它们都很快就该退出，所以等得有限。

// Windows 上这个模块只为让测试能在开发机上跑
#![cfg_attr(windows, allow(dead_code))]

use std::io::{Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// 等外部程序最多多久：它们读完标准输入（或做完手上的事）就该退出。
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(15);
/// 多久看一眼外部程序退出了没有。
const POLL: Duration = Duration::from_millis(15);
/// 程序已经退出了，再等它的错误输出多久：读不到就不带原因了。
const REASON_WAIT: Duration = Duration::from_millis(300);
/// 错误输出只留开头这么多字节：够读出原因了。
const REASON_BYTES: usize = 2048;
/// 带进错误信息里的原因最多这么多个字。
const REASON_CHARS: usize = 200;

/// 运行 `cmd`，把 `input` 写进它的标准输入，等它退出（最多 `timeout`）。
pub fn run_with_input(cmd: &mut Command, input: &[u8], timeout: Duration) -> Result<(), String> {
    run(cmd, input, timeout, false)
}

/// 运行 `cmd`（不喂标准输入），等它退出（最多 `timeout`）；它失败时，把它在错误输出里
/// 说的头一句话带进错误信息（`lp` 就在那里说“没有默认打印机”之类的原因）。
///
/// 只用于做完事就退出的程序：自己跑到后台去的程序（xclip、wl-copy）会一直握着错误输出，
/// 读不到头。
pub fn run_explaining(cmd: &mut Command, timeout: Duration) -> Result<(), String> {
    run(cmd, &[], timeout, true)
}

/// 运行 `cmd`（不喂标准输入），等它退出（最多 `timeout`），收下它的标准输出，只留开头 `limit` 个字节。
///
/// 程序没能启动、迟迟不退出是 `Err`；它以失败的状态退出是 `Ok(None)`：读剪贴板的 `wl-paste`
/// 与 `xclip` 在里面没有文字时就是这样退出的，那不算出错。
pub fn run_capture(
    cmd: &mut Command,
    timeout: Duration,
    limit: usize,
) -> Result<Option<Vec<u8>>, String> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动 {program}：{e}"))?;
    // 输出得有人边读边收：管道写满了，程序就会卡在写它的那一步
    let output = child.stdout.take().map(|pipe| collect(pipe, limit));
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                // 程序退出了，管道里剩下的很快就会读完
                let bytes = output
                    .and_then(|rx| rx.recv_timeout(REASON_WAIT).ok())
                    .unwrap_or_default();
                return Ok(Some(bytes));
            }
            Ok(Some(_)) => return Ok(None),
            Ok(None) if start.elapsed() < timeout => thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} 迟迟没有结束"));
            }
            Err(e) => return Err(format!("等 {program} 时出错：{e}")),
        }
    }
}

fn run(cmd: &mut Command, input: &[u8], timeout: Duration, explain: bool) -> Result<(), String> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(if explain {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()
        .map_err(|e| format!("无法启动 {program}：{e}"))?;
    // 错误输出得有人边读边收：管道写满了，程序就会卡在写它的那一步
    let errors = child.stderr.take().map(|pipe| collect(pipe, REASON_BYTES));
    if let Some(mut stdin) = child.stdin.take() {
        // 程序提前退出会让写入失败：不在这里报，下面看它的退出状态
        let _ = stdin.write_all(input);
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(failure(&program, status, errors)),
            Ok(None) if start.elapsed() < timeout => thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} 迟迟没有结束"));
            }
            Err(e) => return Err(format!("等 {program} 时出错：{e}")),
        }
    }
}

/// 程序以失败的状态退出了：“没有成功（状态）”，有原因就接在后面。
fn failure(program: &str, status: ExitStatus, errors: Option<Receiver<Vec<u8>>>) -> String {
    let said = errors
        .and_then(|rx| rx.recv_timeout(REASON_WAIT).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    match said.as_deref().and_then(first_line) {
        Some(reason) => format!("{program} 没有成功（{status}）：{reason}"),
        None => format!("{program} 没有成功（{status}）"),
    }
}

/// 在后台把 `pipe` 读到头，只留开头 `limit` 个字节（多出来的照读不误，免得程序卡在写上）；
/// 读完了通过通道交回来。
fn collect<R: Read + Send + 'static>(mut pipe: R, limit: usize) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        // 剪贴板里的图像有几十 MB，块太小要读上几万次
        let mut chunk = vec![0u8; 1 << 16];
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let room = limit.saturating_sub(kept.len());
            kept.extend_from_slice(&chunk[..n.min(room)]);
        }
        let _ = tx.send(kept);
    });
    rx
}

/// 第一行不空的话（去掉两头的空白），太长就截断；没有这样的一行是 `None`。
fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(REASON_CHARS).collect())
}

#[cfg(test)]
mod tests;
