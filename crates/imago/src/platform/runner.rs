//! 借系统里现成的命令行程序干活（Windows 以外）：启动、喂标准输入、等它退出。
//!
//! 剪贴板（wl-copy、xclip、osascript）与桌面壁纸（gsettings、plasma-apply-wallpaperimage、feh）
//! 都不绑定窗口系统的库，而是把活儿交给这些程序；它们都很快就该退出，所以等得有限。

// Windows 上这个模块只为让测试能在开发机上跑
#![cfg_attr(windows, allow(dead_code))]

use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// 等外部程序最多多久：它们读完标准输入（或做完手上的事）就该退出。
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(15);
/// 多久看一眼外部程序退出了没有。
const POLL: Duration = Duration::from_millis(15);

/// 运行 `cmd`，把 `input` 写进它的标准输入，等它退出（最多 `timeout`）。
pub fn run_with_input(cmd: &mut Command, input: &[u8], timeout: Duration) -> Result<(), String> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动 {program}：{e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // 程序提前退出会让写入失败：不在这里报，下面看它的退出状态
        let _ = stdin.write_all(input);
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("{program} 没有成功（{status}）")),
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

#[cfg(test)]
mod tests;
