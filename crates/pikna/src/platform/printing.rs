//! 打印：把一个已经存在的图像文件交给系统去打印。
//!
//! Windows 请系统自带的“打印图片”向导来办（ShellExecute 的 print 动词）：选打印机、纸张、
//! 版式、份数都在向导里。这个动词挂在“图片”这一大类上，不看默认的看图软件是谁，
//! 所以 pikna 自己当了默认程序也照样能打印。
//! 其他系统没有通用的打印对话框，借 CUPS 的 `lp`：缩放到整页，送到默认打印机。
//! 命令行是纯函数（见 [`lp_args`]），在任何平台上都能测试。

#[cfg(test)]
mod tests;

#[cfg(any(not(windows), test))]
use std::ffi::OsString;
use std::path::Path;

#[cfg(any(windows, test))]
use crate::i18n::tr;
use crate::i18n::tr_fmt;
#[cfg(any(not(windows), test))]
use crate::platform::runner::is_start_failure;

/// 系统打印时直接认的文件类型：用它们的原文件就不必再转一遍。
/// Windows 的向导认 BMP；CUPS 自带的过滤器不认，那里的 BMP 要先转成 PNG。
pub fn accepts(path: &Path) -> bool {
    let types: &[&str] = if cfg!(windows) {
        &["jpg", "jpeg", "png", "bmp"]
    } else {
        &["jpg", "jpeg", "png"]
    };
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| types.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

/// 交出文件以后，系统还会不会再读它：Windows 的向导是慢慢读的（点了“打印”还要再读一遍），
/// 文件得留着；`lp` 返回时 CUPS 已经把文件收进了自己的队列。
pub const READS_LATER: bool = cfg!(windows);

/// 打印 `path`（已经存在的图像文件）。`title` 是打印队列里这份作业的名字（Windows 用不上）。
///
/// Windows 上成功是说向导打开了，别的系统上是说作业已进了打印队列；
/// 纸什么时候出来、用户有没有在向导里取消，这里无从知道。
pub fn print(path: &Path, title: &str) -> Result<(), String> {
    let full = std::path::absolute(path).map_err(|e| {
        tr_fmt!(
            "无法确定 {path} 的完整路径：{e}",
            path = path.display(),
            e = e
        )
    })?;
    if !full.is_file() {
        return Err(tr_fmt!("找不到文件 {}", full.display()));
    }
    sys::print(&full, title)
}

/// `lp` 的参数：缩放到整页，作业标题用 `title`。`path` 必须是绝对路径，免得被当成选项。
#[cfg(any(not(windows), test))]
fn lp_args(path: &Path, title: &str) -> Vec<OsString> {
    vec![
        "-o".into(),
        "fit-to-page".into(),
        "-t".into(),
        title.into(),
        path.into(),
    ]
}

/// `lp` 没成功时给用户的说明：`why` 是 runner 报的原因。
#[cfg(any(not(windows), test))]
fn explain_lp(why: &str) -> String {
    // lp 的原话常以句号收尾，接着写中文的句号就重复了
    let said = why.trim_end_matches(['.', '。']);
    if is_start_failure(why) {
        tr_fmt!("{said}。打印要靠 CUPS 的 lp 命令（Linux 上请安装 cups-client，例如 sudo apt install cups-client）", said = said)
    } else if why.contains("no default destination") {
        tr_fmt!(
            "{said}。请先在系统设置里添加打印机，并把它设为默认打印机",
            said = said
        )
    } else {
        why.to_string()
    }
}

/// ShellExecute 失败时返回的小数字（它们是错误码，不是句柄）对应的说法。
#[cfg(any(windows, test))]
fn shell_error(code: isize) -> String {
    match code {
        0 | 8 => tr("系统的内存或资源不足").into(),
        2 | 3 => tr("找不到要打印的文件").into(),
        5 => tr("没有权限读这个文件").into(),
        27 | 31 => tr("系统里没有可以打印图片的程序").into(),
        _ => tr_fmt!("系统没有受理打印（错误代码 {code}）", code = code),
    }
}

#[cfg(windows)]
mod sys {
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use super::shell_error;
    use crate::platform::com::Apartment;
    use crate::platform::{wide, wide_path};

    pub fn print(path: &Path, _title: &str) -> Result<(), String> {
        let (verb, file) = (wide("print"), wide_path(path));
        // 打印这个动词是系统的外壳扩展（拖放目标）实现的，调用它的线程得先初始化 COM
        let _com = Apartment::enter();
        // SAFETY: 两个字符串都以 0 结尾且在调用期间有效；其余参数为空。
        let handle = unsafe {
            ShellExecuteW(
                null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecute 的约定：返回值大于 32 才是成功，不大于 32 的是错误码
        let code = handle as isize;
        if code > 32 {
            Ok(())
        } else {
            Err(shell_error(code))
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use std::path::Path;
    use std::process::Command;

    use super::{explain_lp, lp_args};
    use crate::platform::runner::{run_explaining, TOOL_TIMEOUT};

    pub fn print(path: &Path, title: &str) -> Result<(), String> {
        run_explaining(Command::new("lp").args(lp_args(path, title)), TOOL_TIMEOUT)
            .map_err(|why| explain_lp(&why))
    }
}
