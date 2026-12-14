//! 系统明暗偏好的探测。macOS 由 winit 报告；Windows 读个性化设置里的 `AppsUseLightTheme`
//! 并用注册表通知跟着它走（winit 问的 uxtheme 缓存不会随系统切换刷新，实测会停在启动时的明暗）；
//! Linux 走 xdg-desktop-portal。

#[cfg(any(windows, all(unix, not(target_os = "macos")), test))]
use crate::ui::theme::SystemTheme;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::Registry::{
        RegCloseKey, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
        KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_DWORD,
    },
};

#[cfg(any(windows, test))]
fn windows_apps_theme(apps_use_light: Option<u32>) -> SystemTheme {
    match apps_use_light {
        Some(0) => SystemTheme::Dark,
        Some(1) => SystemTheme::Light,
        _ => SystemTheme::Unknown,
    }
}

#[cfg(windows)]
fn read_apps_use_light_theme() -> Option<u32> {
    let key =
        crate::platform::wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = crate::platform::wide("AppsUseLightTheme");
    let mut value = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY：键名与值名都以 0 结尾且在调用期间有效；输出缓冲区是大小刚好的局部 u32。
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    (code == ERROR_SUCCESS && bytes == size_of::<u32>() as u32).then_some(value)
}

/// Windows 现在的应用明暗；读不到或值不认识都是不知道。
#[cfg(windows)]
pub fn query_windows_color_scheme() -> SystemTheme {
    windows_apps_theme(read_apps_use_light_theme())
}

/// 盯着 Windows 的应用明暗，变了就叫 `changed`。这个调用本身不返回（键打不开会稍后再试），
/// 所以调用处要把它放在自己的线程里；进程退出时线程随进程结束。
///
/// 盯的是 `Themes` 父键并包含子键：`Personalize` 键还没建出来时，之后建出来也能听到。
#[cfg(windows)]
pub fn watch_windows_color_scheme(mut changed: impl FnMut(SystemTheme)) {
    let key = crate::platform::wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes");
    loop {
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY：路径以 0 结尾且在调用期间有效；成功打开的句柄在重新打开前关掉。
        let code =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_NOTIFY, &mut hkey) };
        if code != ERROR_SUCCESS {
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        loop {
            // SAFETY：`hkey` 是上面打开的注册表句柄；同步等待（事件句柄为空）只阻塞本线程。
            let noticed = unsafe {
                RegNotifyChangeKeyValue(
                    hkey,
                    1,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if noticed != ERROR_SUCCESS {
                break;
            }
            changed(query_windows_color_scheme());
        }
        // SAFETY：`hkey` 只在这里关一次；即使上面的等待失败也关。
        unsafe { RegCloseKey(hkey) };
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// 读出 `dbus-send --print-reply` 打印的 `color-scheme`：1 深色、2 浅色，其他都算不知道。
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn parse_portal_color_scheme(output: &str) -> SystemTheme {
    let mut words = output.split_whitespace();
    while let Some(word) = words.next() {
        if word != "uint32" {
            continue;
        }
        return match words.next() {
            Some("1") => SystemTheme::Dark,
            Some("2") => SystemTheme::Light,
            _ => SystemTheme::Unknown,
        };
    }
    SystemTheme::Unknown
}

/// 同步问一次 xdg-desktop-portal。只在 Linux 启动时用：300 毫秒上限，失败就当作不知道。
#[cfg(all(unix, not(target_os = "macos")))]
pub fn query_portal_color_scheme() -> SystemTheme {
    let output = std::process::Command::new("dbus-send")
        .args([
            "--print-reply",
            "--reply-timeout=300",
            "--dest=org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings.Read",
            "string:org.freedesktop.appearance",
            "string:color-scheme",
        ])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            parse_portal_color_scheme(&String::from_utf8_lossy(&output.stdout))
        }
        _ => SystemTheme::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::SystemTheme;

    #[test]
    fn windows_apps_use_light_theme_is_read() {
        assert_eq!(windows_apps_theme(Some(0)), SystemTheme::Dark);
        assert_eq!(windows_apps_theme(Some(1)), SystemTheme::Light);
        assert_eq!(windows_apps_theme(Some(2)), SystemTheme::Unknown);
        assert_eq!(windows_apps_theme(None), SystemTheme::Unknown);
    }

    #[test]
    fn xdg_portal_color_scheme_output_is_read() {
        let dark = "method return time=1.0 sender=:1.2 -> destination=:1.3 serial=2 reply_serial=1\n   variant       uint32 1\n";
        let light = "method return time=1.0 sender=:1.2 -> destination=:1.3 serial=2 reply_serial=1\n   variant       uint32 2\n";
        let none = "method return time=1.0 sender=:1.2 -> destination=:1.3 serial=2 reply_serial=1\n   variant       uint32 0\n";
        assert_eq!(parse_portal_color_scheme(dark), SystemTheme::Dark);
        assert_eq!(parse_portal_color_scheme(light), SystemTheme::Light);
        assert_eq!(parse_portal_color_scheme(none), SystemTheme::Unknown);
        assert_eq!(parse_portal_color_scheme(""), SystemTheme::Unknown);
        assert_eq!(
            parse_portal_color_scheme("Error org.freedesktop.portal.Error.NotFound"),
            SystemTheme::Unknown
        );
    }
}
