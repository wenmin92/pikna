//! 设为桌面壁纸：把一个已经存在的图像文件换成桌面背景，铺满桌面（保持比例，多出的部分裁掉）。
//!
//! Windows 直接用系统接口：先在注册表里把摆放方式定成“填充”，再让系统换上这张图。
//! 其他平台不绑定桌面环境的库，借系统里现成的命令行程序：GNOME 系用 gsettings，
//! KDE 用 plasma-apply-wallpaperimage，别的 X11 桌面用 feh，macOS 用 osascript。
//! 该运行哪些命令是纯函数（见 [`plan`]），在任何平台上都能测试。

#[cfg(any(not(windows), test))]
mod plan;
#[cfg(test)]
mod tests;

use std::path::Path;

use crate::i18n::tr_fmt;

/// 系统直接认的壁纸文件类型：三大系统都读得了，用它们的原文件就不必再转一遍。
pub fn accepts(path: &Path) -> bool {
    const TYPES: [&str; 4] = ["jpg", "jpeg", "png", "bmp"];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TYPES.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

/// 把 `path`（已经存在的图像文件）换成桌面壁纸。
pub fn set(path: &Path) -> Result<(), String> {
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
    sys::set(&full)
}

#[cfg(windows)]
mod sys {
    use std::io;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
    };

    use crate::i18n::tr_fmt;
    use crate::platform::clipboard::drop_path;
    use crate::platform::wide;

    /// 摆放方式“填充”：`WallpaperStyle` 取 10，不平铺。
    const FILL: [(&str, &str); 2] = [("WallpaperStyle", "10"), ("TileWallpaper", "0")];

    /// 把摆放方式写进当前用户的桌面设置。
    fn fill_the_desktop() -> Result<(), String> {
        let key = wide(r"Control Panel\Desktop");
        let mut hkey: HKEY = null_mut();
        // SAFETY: 路径以 0 结尾且在调用期间有效；其余指针为空或指向局部变量。
        let code = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut hkey,
                null_mut(),
            )
        };
        if code != 0 {
            return Err(tr_fmt!("无法打开桌面设置（错误 {code}）", code = code));
        }
        let mut result = Ok(());
        for (name, value) in FILL {
            let (name_w, value_w) = (wide(name), wide(value));
            // SAFETY: `hkey` 刚打开；名字与数据都是以 0 结尾的 UTF-16，字节数把结尾的 0 也算上。
            let code = unsafe {
                RegSetValueExW(
                    hkey,
                    name_w.as_ptr(),
                    0,
                    REG_SZ,
                    value_w.as_ptr().cast(),
                    (value_w.len() * 2) as u32,
                )
            };
            if code != 0 {
                result = Err(tr_fmt!(
                    "无法写入桌面设置 {name}（错误 {code}）",
                    name = name,
                    code = code
                ));
                break;
            }
        }
        // SAFETY: `hkey` 是上面成功打开的句柄，只关一次。
        unsafe { RegCloseKey(hkey) };
        result
    }

    pub fn set(path: &Path) -> Result<(), String> {
        fill_the_desktop()?;
        let mut text = drop_path(&path.to_string_lossy());
        text.push(0);
        // SAFETY: 路径以 0 结尾且在调用期间有效；这个动作只读它（参数类型是可写指针而已）。
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                text.as_mut_ptr().cast(),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        };
        if ok == 0 {
            Err(tr_fmt!(
                "系统没有接受这张图：{}",
                io::Error::last_os_error()
            ))
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use std::path::Path;
    use std::process::Command;

    use super::plan::{self, Desktop};
    use crate::platform::runner::{run_with_input, TOOL_TIMEOUT};

    fn run(program: &str, args: &[String]) -> Result<(), String> {
        run_with_input(Command::new(program).args(args), &[], TOOL_TIMEOUT)
    }

    pub fn set(path: &Path) -> Result<(), String> {
        if cfg!(target_os = "macos") {
            return run("osascript", &["-e".into(), plan::macos_script(path)]);
        }
        let name = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let desktop = Desktop::from_env(&name);
        for step in plan::steps(desktop, path) {
            match run(step.program, &step.args) {
                Ok(()) => {}
                Err(_) if step.optional => {}
                Err(why) => return Err(plan::explain(desktop, &name, &why)),
            }
        }
        Ok(())
    }
}
