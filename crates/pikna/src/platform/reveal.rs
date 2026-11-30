//! 在文件管理器里显示文件（Linux / macOS；Windows 有自己的实现）。
//!
//! macOS 用 `open -R`。Linux 没有统一的“选中文件”命令，走各桌面都实现了的
//! D-Bus 接口 `org.freedesktop.FileManager1.ShowItems`；没有这个服务时退而求其次，
//! 用 `xdg-open` 打开文件所在的文件夹。外部命令都放到后台线程里跑，不挡住界面。

// Windows 上这个模块只为让纯函数的测试能在开发机上跑，真正的入口 `reveal` 用不到
#![cfg_attr(windows, allow(dead_code))]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

/// `file://` 形式的 URI：路径里除字母、数字与 `-._~/` 以外的字节都做百分号编码。
pub fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 请 D-Bus 上的文件管理器（`org.freedesktop.FileManager1`）对 `path` 做 `method`
/// （`ShowItems` 是选中它，`ShowItemProperties` 是显示它的属性）的 `dbus-send` 参数。
pub(super) fn file_manager_args(method: &str, path: &Path) -> Vec<OsString> {
    [
        "--session".to_string(),
        "--print-reply".to_string(),
        "--reply-timeout=3000".to_string(),
        "--dest=org.freedesktop.FileManager1".to_string(),
        "/org/freedesktop/FileManager1".to_string(),
        format!("org.freedesktop.FileManager1.{method}"),
    ]
    .into_iter()
    .map(OsString::from)
    .chain([
        OsString::from(format!("array:string:{}", file_uri(path))),
        OsString::from("string:"),
    ])
    .collect()
}

/// 请 D-Bus 上的文件管理器选中 `path` 的 `dbus-send` 参数。
fn show_items_args(path: &Path) -> Vec<OsString> {
    file_manager_args("ShowItems", path)
}

/// 跑一条命令，输出一概丢掉；成功退出才返回真。
fn quietly(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn show(path: &Path) {
    if cfg!(target_os = "macos") {
        quietly(Command::new("open").arg("-R").arg(path));
        return;
    }
    if quietly(Command::new("dbus-send").args(show_items_args(path))) {
        return;
    }
    if let Some(dir) = path.parent() {
        quietly(Command::new("xdg-open").arg(dir));
    }
}

/// 在文件管理器里选中 `path`。
pub fn reveal(path: &Path) {
    let path: PathBuf = path.to_path_buf();
    let _ = thread::Builder::new()
        .name("pikna-reveal".into())
        .spawn(move || show(&path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_percent_encode_everything_but_the_safe_characters() {
        assert_eq!(
            file_uri(Path::new("/home/me/a.png")),
            "file:///home/me/a.png"
        );
        assert_eq!(
            file_uri(Path::new("/home/me/My Photos/a (2).png")),
            "file:///home/me/My%20Photos/a%20%282%29.png"
        );
        // 中文按 UTF-8 字节编码
        assert_eq!(file_uri(Path::new("/图/a")), "file:///%E5%9B%BE/a");
        assert_eq!(file_uri(Path::new("/a#b?c%d")), "file:///a%23b%3Fc%25d");
        assert_eq!(file_uri(Path::new("/x-y_z.~1")), "file:///x-y_z.~1");
    }

    #[test]
    fn the_dbus_call_selects_the_file_in_the_session_bus_file_manager() {
        let args: Vec<String> = show_items_args(Path::new("/tmp/a b.png"))
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "--session");
        assert!(args.contains(&"--dest=org.freedesktop.FileManager1".to_string()));
        assert_eq!(
            args[args.len() - 3],
            "org.freedesktop.FileManager1.ShowItems"
        );
        assert_eq!(args[args.len() - 2], "array:string:file:///tmp/a%20b.png");
        assert_eq!(args[args.len() - 1], "string:");
    }
}
