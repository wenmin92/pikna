//! 贴图窗口的“弹出窗口”样式（Windows）。
//!
//! winit 的无边框窗口在 Windows 上其实带着标题栏的样式（`WS_CAPTION`），只是把非客户区抹掉了。
//! 系统给这种窗口定了最小尺寸（实测约 126×39），再怎么设最小尺寸都压不到它以下：
//! 比它小的图（图标、表情）贴出来，窗口被撑成一大块，图也跟着被拉伸。
//! `WS_POPUP` 的窗口没有这个下限，所以把样式换成它，图多小窗口就多小。其他系统没有这回事，什么也不做。

#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION, WS_POPUP,
};
use winit::window::Window;

/// 一个窗口样式换成弹出窗口：去掉标题栏与边框（`WS_CAPTION`），加上 `WS_POPUP`，其余不动。
#[cfg(windows)]
fn popup_style(style: u32) -> u32 {
    (style & !WS_CAPTION) | WS_POPUP
}

/// 把 `window` 换成弹出窗口的样式。winit 每次按自己的窗口标志重写样式（显示窗口、改层级）之后要再调一次。
#[cfg(windows)]
pub fn apply(window: &Window) {
    let Some(hwnd) = super::hwnd_of(window) else {
        return;
    };
    // SAFETY: `hwnd` 是本进程里还活着的窗口；只读写它的样式，并让系统按新样式重算边框（不动位置、大小、层级与焦点）。
    // 窗口已经没了的话，系统只会让调用失败。
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let popup = popup_style(style);
        if popup != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, popup as i32 as isize);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | SWP_NOOWNERZORDER,
            );
        }
    }
}

#[cfg(not(windows))]
pub fn apply(_window: &Window) {}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WS_BORDER, WS_CLIPSIBLINGS, WS_DLGFRAME, WS_SYSMENU, WS_VISIBLE,
    };

    use super::*;

    #[test]
    fn a_captioned_window_becomes_a_popup_and_keeps_the_rest() {
        let winit_style = WS_CAPTION | WS_BORDER | WS_CLIPSIBLINGS | WS_SYSMENU | WS_VISIBLE;
        let popup = popup_style(winit_style);
        assert_eq!(popup & WS_CAPTION, 0, "标题栏与边框都去掉");
        assert_eq!(popup & WS_BORDER, 0);
        assert_eq!(popup & WS_DLGFRAME, 0);
        assert_eq!(popup & WS_POPUP, WS_POPUP);
        for kept in [WS_CLIPSIBLINGS, WS_SYSMENU, WS_VISIBLE] {
            assert_eq!(popup & kept, kept);
        }
    }

    #[test]
    fn making_a_popup_twice_changes_nothing() {
        let once = popup_style(WS_CAPTION | WS_SYSMENU);
        assert_eq!(popup_style(once), once);
    }
}
