use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

#[test]
fn the_script_is_plain_ascii_and_prints_its_result_as_the_last_expression() {
    // 脚本经命令行传给 osascript，只用 ASCII 才不会因为区域设置走样
    assert!(SCRIPT.is_ascii());
    // osascript 打印最后一个表达式的值：脚本整个是一个立即执行的函数
    let body = SCRIPT
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(body.trim_start().starts_with("(function () {"));
    assert!(body.trim_end().ends_with("})();"));
}

#[test]
fn the_script_speaks_every_record_kind_the_parser_reads() {
    for record in [
        "'langs'",
        "'lang'",
        "'line'",
        "'error', 'nolang'",
        "'error', 'other'",
    ] {
        assert!(SCRIPT.contains(record), "脚本里没有 {record}");
    }
}

#[test]
fn the_command_is_osascript_running_the_script_as_javascript() {
    let cmd = command();
    assert_eq!(cmd.get_program(), "osascript");
    let args: Vec<_> = cmd.get_args().collect();
    assert_eq!(args, ["-l", "JavaScript", "-e", SCRIPT]);
}

#[test]
fn image_sizes_go_one_pair_per_line() {
    assert_eq!(size_list(&[(640, 480), (1, 2)]), "640 480\n1 2");
    assert_eq!(size_list(&[]), "");
}

#[test]
fn an_unknown_language_says_what_was_wanted_and_what_vision_knows() {
    let wanted = vec!["xx".to_string(), "yy".to_string()];
    let text = no_language(&wanted, "en-US,zh-Hans");
    assert!(text.contains("“xx、yy”"), "{text}");
    assert!(text.contains("en-US、zh-Hans"), "{text}");
    assert!(text.contains("ocr.languages"), "{text}");
    assert!(no_language(&wanted, "").contains("没有告诉我们"));
}

#[test]
fn an_unknown_language_is_explained_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let wanted = vec!["xx".to_string(), "yy".to_string()];
        let what_to_do = "Change the setting ocr.languages to a language it supports, or install tesseract to do the recognition";
        let text = no_language(&wanted, "en-US,zh-Hans");
        assert_eq!(
            text,
            format!("macOS built-in recognition does not support “xx, yy” (it supports: en-US, zh-Hans). {what_to_do}")
        );
        assert!(!has_cjk(&text), "{text}");
        let text = no_language(&wanted, "");
        assert_eq!(
            text,
            format!("macOS built-in recognition does not support “xx, yy” (this system version did not say which languages it supports). {what_to_do}")
        );
        assert!(!has_cjk(&text), "{text}");

        // 引擎的名字也随界面语言
        assert_eq!(NAME.tr(), "macOS built-in recognition");
    });
    assert_eq!(NAME.tr(), "macOS 自带的识别");
}

/// 在真的 macOS 上跑一遍：列出语言要么成功、要么有明确的原因。
#[cfg(target_os = "macos")]
#[test]
fn the_real_script_lists_what_vision_can_read() {
    let never = AtomicBool::new(false);
    match languages(&never) {
        Ok(list) => {
            assert!(!list.is_empty());
            assert!(
                list.iter().any(|(tag, _)| tag.starts_with("en")),
                "{list:?}"
            );
        }
        Err(Error::Failed(why) | Error::Unavailable(why)) => panic!("Vision 不可用：{why}"),
        Err(Error::Cancelled) => panic!("没有人叫停"),
    }
}
