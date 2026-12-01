//! 文件属性：请系统自带的属性窗口显示一个文件的大小、时间、权限……这些系统自己最清楚，
//! 窗口里还能改只读属性、看安全选项，这里不重画一遍。
//!
//! Windows 是资源管理器的“属性”（ShellExecute 的 properties 动词，窗口由外壳在本进程里摆出来，
//! 所以要在有消息循环的界面线程上叫）；macOS 是访达的“显示简介”（借 osascript）；
//! Linux 走各桌面的文件管理器都实现了的 D-Bus 接口 `org.freedesktop.FileManager1.ShowItemProperties`。
//! 借外部命令的两个平台要等命令跑完（见 [`IN_BACKGROUND`]）。
//! 命令行与脚本都是纯函数，在任何平台上都能测试。

use std::path::Path;

#[cfg(any(all(not(windows), not(target_os = "macos")), test))]
use crate::i18n::tr;
use crate::i18n::tr_fmt;
#[cfg(any(all(not(windows), not(target_os = "macos")), test))]
use crate::platform::runner::is_start_failure;

/// 调用 [`show`] 该不该放进后台线程：Windows 上当场叫出窗口就返回，要在界面线程上做；
/// 其他系统要等外部命令跑完（最久几秒），放进后台线程免得卡住界面。
pub const IN_BACKGROUND: bool = cfg!(not(windows));

/// macOS：请访达显示 `path` 的简介窗口的脚本（先把访达调到前台，不然窗口出现在本窗口后面）。
#[cfg(any(target_os = "macos", test))]
fn macos_script(path: &Path) -> String {
    format!(
        "tell application \"Finder\"\n\
         \tactivate\n\
         \topen information window of (POSIX file {} as alias)\n\
         end tell",
        super::dialogs::applescript_quote(&path.to_string_lossy())
    )
}

/// D-Bus 上没有文件管理器服务时给用户的说明；`why` 是 runner 报的原因。
#[cfg(any(all(not(windows), not(target_os = "macos")), test))]
fn explain_dbus(why: &str) -> String {
    if is_start_failure(why) {
        tr_fmt!("{why}。这要靠 dbus-send 命令（Linux 上请安装 dbus 工具，例如 sudo apt install dbus-bin）", why = why)
    } else if why.contains("ServiceUnknown") || why.contains("NameHasNoOwner") {
        tr(
            "没有找到支持“属性”的文件管理器：它得提供 D-Bus 接口 org.freedesktop.FileManager1\
         （Nautilus、Dolphin、Nemo、Thunar 都有）",
        )
        .to_string()
    } else {
        why.to_string()
    }
}

/// 显示 `path` 的属性窗口；窗口弹出来就算成功，不等它关掉。`owner` 是主窗口的系统句柄
/// （Windows 上属性窗口归它所有，随它一起最小化；别的系统用不上）。
pub fn show(owner: usize, path: &Path) -> Result<(), String> {
    let full = std::path::absolute(path).map_err(|e| {
        tr_fmt!(
            "无法确定 {path} 的完整路径：{e}",
            path = path.display(),
            e = e
        )
    })?;
    if !full.exists() {
        return Err(tr_fmt!("找不到 {}", full.display()));
    }
    sys::show(owner, &full)
}

#[cfg(windows)]
mod sys {
    use std::path::Path;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    use crate::i18n::tr_fmt;
    use crate::platform::com::Apartment;
    use crate::platform::{wide, wide_path};

    pub fn show(owner: usize, path: &Path) -> Result<(), String> {
        let (verb, file) = (wide("properties"), wide_path(path));
        // 属性窗口是系统的外壳扩展摆出来的，调用它的线程得先初始化 COM
        let _com = Apartment::enter();
        // SAFETY: 结构体先清零再填，`cbSize` 按 API 要求设成它的大小；两个字符串以 0 结尾，
        // 在调用期间有效；`SEE_MASK_FLAG_NO_UI` 让出错时不弹系统自己的对话框（原因由我们说）。
        // `owner` 只是个窗口句柄的编号，不是有效窗口时调用照样成功，只是窗口没有所有者。
        let ok = unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
            info.hwnd = owner as HWND;
            info.lpVerb = verb.as_ptr();
            info.lpFile = file.as_ptr();
            info.nShow = SW_SHOWNORMAL;
            ShellExecuteExW(&mut info) != 0
        };
        if ok {
            Ok(())
        } else {
            Err(tr_fmt!(
                "系统没有打开属性窗口：{}",
                std::io::Error::last_os_error()
            ))
        }
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use std::path::Path;
    use std::process::Command;

    use crate::platform::runner::{run_explaining, TOOL_TIMEOUT};

    pub fn show(_owner: usize, path: &Path) -> Result<(), String> {
        run_explaining(
            Command::new("osascript")
                .arg("-e")
                .arg(super::macos_script(path)),
            TOOL_TIMEOUT,
        )
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
mod sys {
    use std::path::Path;
    use std::process::Command;

    use crate::platform::reveal::file_manager_args;
    use crate::platform::runner::{run_explaining, TOOL_TIMEOUT};

    pub fn show(_owner: usize, path: &Path) -> Result<(), String> {
        run_explaining(
            Command::new("dbus-send").args(file_manager_args("ShowItemProperties", path)),
            TOOL_TIMEOUT,
        )
        .map_err(|why| super::explain_dbus(&why))
    }
}

#[cfg(test)]
mod tests;
