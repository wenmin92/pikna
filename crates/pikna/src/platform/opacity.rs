//! 窗口整体的不透明度：贴图用它半透明地盖在别的窗口上。
//!
//! - Windows：给窗口加上 `WS_EX_LAYERED`，再用 `SetLayeredWindowAttributes` 设整体的透明度；
//!   100% 时去掉分层，窗口回到普通窗口的样子（分层窗口画起来慢一点，没必要白付）。
//! - macOS：`NSWindow` 的 `alphaValue`。
//! - X11：窗口管理器（合成器）认的 `_NET_WM_WINDOW_OPACITY` 属性，靠命令行工具 `xprop` 写；没装它就做不到。
//! - Wayland：没有这样的协议，做不到。

#[cfg(all(unix, not(target_os = "macos")))]
use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
use objc2::msg_send;
#[cfg(target_os = "macos")]
use objc2::runtime::AnyObject;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA,
    WS_EX_LAYERED,
};
#[cfg(target_os = "macos")]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// 不透明度的百分数（压在 1～100）换成 0～1 的小数。
#[cfg(any(target_os = "macos", test))]
fn fraction(percent: u8) -> f64 {
    f64::from(percent.clamp(1, 100)) / 100.0
}

/// Windows 的整体透明度是 0～255。
#[cfg(any(windows, test))]
fn alpha8(percent: u8) -> u8 {
    (f64::from(percent.clamp(1, 100)) * 255.0 / 100.0).round() as u8
}

/// `_NET_WM_WINDOW_OPACITY` 是 32 位无符号数，全满（0xFFFFFFFF）是不透明。
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn alpha32(percent: u8) -> u32 {
    (f64::from(percent.clamp(1, 100)) / 100.0 * f64::from(u32::MAX)).round() as u32
}

/// 把 `window` 整个设成 `percent`%（1～100）的不透明度；系统做不到就返回假。
#[cfg(windows)]
pub fn set(window: &Window, percent: u8) -> bool {
    let Some(hwnd) = super::hwnd_of(window) else {
        return false;
    };
    // SAFETY: `hwnd` 是本进程里还活着的窗口；下面只读写它的扩展样式与整体透明度，
    // 窗口已经没了的话系统只会让调用失败。
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if percent >= 100 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
            return true;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
        SetLayeredWindowAttributes(hwnd, 0, alpha8(percent), LWA_ALPHA) != 0
    }
}

#[cfg(target_os = "macos")]
pub fn set(window: &Window, percent: u8) -> bool {
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return false;
    };
    let view: *mut AnyObject = handle.ns_view.as_ptr().cast();
    // SAFETY: `ns_view` 是窗口自己的视图，窗口活着它就有效；视图的 `window` 返回它所在的 NSWindow（可能为空，
    // 先判空），`setAlphaValue:` 接一个 CGFloat（64 位上就是 f64）。
    unsafe {
        let ns_window: *mut AnyObject = msg_send![view, window];
        if ns_window.is_null() {
            return false;
        }
        let _: () = msg_send![ns_window, setAlphaValue: fraction(percent)];
    }
    true
}

/// 给 `xprop` 的参数：把 X11 窗口 `id` 设成 `percent`%（1～100）的不透明度；100% 是去掉这个属性，回到不透明。
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn xprop_args(id: u64, percent: u8) -> Vec<String> {
    let mut args = vec!["-id".to_string(), id.to_string()];
    if percent >= 100 {
        args.extend(["-remove", "_NET_WM_WINDOW_OPACITY"].map(String::from));
    } else {
        args.extend(
            [
                "-f",
                "_NET_WM_WINDOW_OPACITY",
                "32c",
                "-set",
                "_NET_WM_WINDOW_OPACITY",
            ]
            .map(String::from),
        );
        // 写成十六进制：这是 xprop 设不透明度的惯用写法（0xffffffff 是不透明）
        args.push(format!("{:#x}", alpha32(percent)));
    }
    args
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn set(window: &Window, percent: u8) -> bool {
    // 只有 X11 的窗口有编号可写（Wayland 没有）
    let Some(id) = super::parent_window_id(window) else {
        return false;
    };
    Command::new("xprop")
        .args(xprop_args(id, percent))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_percentage_maps_into_the_ranges_the_systems_take() {
        assert_eq!(alpha8(100), 255);
        assert_eq!(alpha8(50), 128);
        assert_eq!(alpha8(10), 26);
        assert_eq!(alpha32(100), u32::MAX);
        assert_eq!(alpha32(50), 2_147_483_648);
        assert!((fraction(70) - 0.7).abs() < 1e-12);
        // 越界的数压回 1～100：0 不会把窗口变成完全看不见，200 也不会越过全满
        assert_eq!(alpha8(0), alpha8(1));
        assert_eq!(alpha8(200), 255);
        assert_eq!(alpha32(0), alpha32(1));
        assert_eq!(alpha32(255), u32::MAX);
        assert_eq!(fraction(0), 0.01);
        assert_eq!(fraction(255), 1.0);
        // 越不透明数越大
        let mut last = 0;
        for percent in 1..=100 {
            let now = alpha8(percent);
            assert!(now >= last, "{percent}");
            last = now;
        }
    }

    #[test]
    fn the_xprop_command_sets_or_removes_the_opacity_property() {
        assert_eq!(
            xprop_args(0x40_0003, 50),
            [
                "-id",
                "4194307",
                "-f",
                "_NET_WM_WINDOW_OPACITY",
                "32c",
                "-set",
                "_NET_WM_WINDOW_OPACITY",
                "0x80000000"
            ]
        );
        // 100% 是去掉属性，窗口回到不透明
        assert_eq!(
            xprop_args(7, 100),
            ["-id", "7", "-remove", "_NET_WM_WINDOW_OPACITY"]
        );
        // 最低的一档也不是 0：0 会让有些合成器把窗口当成看不见
        assert_eq!(
            xprop_args(7, 10).last().map(String::as_str),
            Some("0x1999999a")
        );
    }
}
