use std::ffi::OsString;
use std::path::Path;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

#[test]
fn the_types_the_system_prints_directly_depend_on_who_prints() {
    for name in ["a.jpg", "a.JPEG", "dir.v2/a.Png"] {
        assert!(accepts(Path::new(name)), "{name}");
    }
    // 向导认 BMP，CUPS 不认
    assert_eq!(accepts(Path::new("a.bmp")), cfg!(windows));
    for name in ["a.webp", "a.gif", "a.tif", "a.heic", "a.jxl", "a", "jpg"] {
        assert!(!accepts(Path::new(name)), "{name}");
    }
}

#[test]
fn lp_is_told_to_fit_the_picture_to_the_page_and_to_name_the_job() {
    let path = Path::new("/tmp/pikna-print-1.png");
    let args = lp_args(path, "夕阳 1.jpg");
    let expected: Vec<OsString> = ["-o", "fit-to-page", "-t", "夕阳 1.jpg"]
        .into_iter()
        .map(OsString::from)
        .chain([path.as_os_str().to_os_string()])
        .collect();
    assert_eq!(args, expected);
    // 文件名放在最后，且原样（空格、汉字都不拆开）
    assert_eq!(args.last().map(OsString::as_os_str), Some(path.as_os_str()));
}

#[test]
fn the_reason_lp_gives_is_followed_by_what_to_do_about_it() {
    let missing = explain_lp("无法启动 lp：No such file or directory (os error 2)");
    assert!(missing.starts_with("无法启动 lp"), "{missing}");
    assert!(missing.contains("cups-client"), "{missing}");

    let none =
        explain_lp("lp 没有成功（exit status: 1）：lp: Error - no default destination available.");
    assert!(none.contains("no default destination"), "原因照给：{none}");
    assert!(
        none.contains("available。请先"),
        "原话的句点换成句号，不重复：{none}"
    );
    assert!(none.ends_with("设为默认打印机"), "{none}");

    // 别的原因原样给，不乱加建议
    let other = "lp 没有成功（exit status: 1）：lp: The printer or class does not exist.";
    assert_eq!(explain_lp(other), other);
    assert_eq!(explain_lp("lp 迟迟没有结束"), "lp 迟迟没有结束");
}

#[test]
fn shell_execute_error_codes_are_put_into_words() {
    assert!(shell_error(2).contains("找不到"));
    assert_eq!(shell_error(2), shell_error(3));
    assert!(shell_error(5).contains("权限"));
    assert!(shell_error(31).contains("没有可以打印"));
    assert_eq!(shell_error(27), shell_error(31));
    assert!(shell_error(0).contains("内存"));
    assert_eq!(shell_error(0), shell_error(8));
    // 没有专门说法的，把代码带上
    assert!(shell_error(30).contains("30"), "{}", shell_error(30));
}

#[test]
fn a_missing_file_is_reported_before_the_system_is_bothered() {
    let gone = std::env::temp_dir().join(format!("pikna-print-gone-{}.png", std::process::id()));
    let err = print(&gone, "x").unwrap_err();
    assert!(err.starts_with("找不到文件"), "{err}");
    assert!(err.contains("pikna-print-gone"), "{err}");
    // 文件夹不是文件
    let err = print(&std::env::temp_dir(), "x").unwrap_err();
    assert!(err.starts_with("找不到文件"), "{err}");
}

#[test]
fn in_english_the_reason_lp_gives_is_followed_by_what_to_do_about_it() {
    with_lang(Lang::En, || {
        let missing = explain_lp("Can’t start lp: No such file or directory (os error 2)");
        assert!(
            missing.starts_with("Can’t start lp: No such file or directory (os error 2). Printing"),
            "{missing}"
        );
        assert!(missing.contains("cups-client"), "{missing}");

        let none =
            explain_lp("lp failed (exit status: 1): lp: Error - no default destination available.");
        assert!(
            none.contains("available. Please add a printer"),
            "原话的句点不重复：{none}"
        );
        assert!(none.ends_with("set it as the default printer"), "{none}");
        assert!(!has_cjk(&none) && !has_cjk(&missing), "{none}｜{missing}");

        // 别的原因原样给，不乱加建议
        let other = "lp failed (exit status: 1): lp: The printer or class does not exist.";
        assert_eq!(explain_lp(other), other);
        assert_eq!(
            explain_lp("lp is taking too long to finish"),
            "lp is taking too long to finish"
        );
    });
}

#[test]
fn in_english_shell_execute_error_codes_are_put_into_words() {
    with_lang(Lang::En, || {
        for code in [0, 2, 3, 5, 8, 27, 30, 31] {
            assert!(!has_cjk(&shell_error(code)), "{code}");
        }
        assert_eq!(shell_error(2), "The file to print can’t be found");
        assert_eq!(shell_error(5), "No permission to read this file");
        assert_eq!(
            shell_error(31),
            "There is no program on the system that can print pictures"
        );
        // 不说 “out of memory”：中文那句不含“内存不足”，memory::is_shortage 不能随语言变
        assert_eq!(shell_error(0), "The system is low on memory or resources");
        assert_eq!(
            shell_error(30),
            "The system didn’t accept the print job (error code 30)"
        );
        // 文件不在：先于打印报
        let gone =
            std::env::temp_dir().join(format!("pikna-print-gone-{}.png", std::process::id()));
        let err = print(&gone, "x").unwrap_err();
        assert!(err.starts_with("File not found: "), "{err}");
    });
}
