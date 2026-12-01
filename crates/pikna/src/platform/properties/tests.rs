use std::path::Path;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::platform::reveal::file_manager_args;

#[test]
fn the_macos_script_opens_the_information_window_of_the_quoted_file() {
    let script = macos_script(Path::new("/Users/me/My \"Pics\"/a b.png"));
    assert!(script.contains("tell application \"Finder\""), "{script}");
    // 先把访达调到前台，不然简介窗口出现在本窗口后面
    let activate = script.find("activate").expect("要激活访达");
    let open = script
        .find("open information window")
        .expect("要开简介窗口");
    assert!(activate < open, "{script}");
    assert!(
        script.contains("(POSIX file \"/Users/me/My \\\"Pics\\\"/a b.png\" as alias)"),
        "路径里的引号要转义：{script}"
    );
    assert!(script.trim_end().ends_with("end tell"), "{script}");
}

#[test]
fn the_dbus_call_asks_for_the_properties_of_the_file() {
    let args: Vec<String> = file_manager_args("ShowItemProperties", Path::new("/tmp/a b.png"))
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args[0], "--session");
    assert!(args.contains(&"--dest=org.freedesktop.FileManager1".to_string()));
    assert_eq!(
        args[args.len() - 3],
        "org.freedesktop.FileManager1.ShowItemProperties"
    );
    assert_eq!(args[args.len() - 2], "array:string:file:///tmp/a%20b.png");
    assert_eq!(args[args.len() - 1], "string:");
}

#[test]
fn a_missing_dbus_service_or_tool_is_explained() {
    let tool = explain_dbus("无法启动 dbus-send：No such file or directory");
    assert!(
        tool.contains("dbus-send") && tool.contains("安装"),
        "{tool}"
    );
    let service = explain_dbus(
        "Error org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.FileManager1 \
         was not provided by any .service files",
    );
    assert!(
        service.contains("文件管理器") && service.contains("FileManager1"),
        "{service}"
    );
    // 别的失败原样交出去
    assert_eq!(explain_dbus("超时了"), "超时了");
}

#[test]
fn in_english_a_missing_dbus_service_or_tool_is_explained_in_english() {
    with_lang(Lang::En, || {
        let tool = explain_dbus("Can’t start dbus-send: No such file or directory");
        assert!(
            tool.starts_with("Can’t start dbus-send: No such file or directory. This relies on"),
            "{tool}"
        );
        assert!(
            tool.contains("dbus-send") && tool.contains("install"),
            "{tool}"
        );
        let service = explain_dbus(
            "Error org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.FileManager1 \
             was not provided by any .service files",
        );
        assert!(
            service.starts_with("No file manager that supports “Properties”")
                && service.contains("FileManager1"),
            "{service}"
        );
        assert!(!has_cjk(&tool) && !has_cjk(&service), "{tool}｜{service}");
        // 别的失败原样交出去
        assert_eq!(explain_dbus("timed out"), "timed out");
        // 文件不在：不开任何窗口
        let why = show(0, Path::new("/definitely/not/here/a.png")).unwrap_err();
        assert!(why.starts_with("Can’t find "), "{why}");
    });
}

#[test]
fn a_missing_file_is_reported_without_opening_any_window() {
    let why = show(0, Path::new("/definitely/not/here/a.png")).unwrap_err();
    assert!(why.contains("找不到"), "{why}");
}
