use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

#[test]
fn base64_matches_the_rfc_4648_test_vectors() {
    for (plain, coded) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(base64(plain.as_bytes()), coded, "{plain:?}");
    }
    // 字母表的最后两个字符都用到
    assert_eq!(base64(&[0xFB, 0xFF, 0xBF]), "+/+/");
}

#[test]
fn a_script_travels_as_utf16_little_endian() {
    assert_eq!(encode_command("A"), "QQA=");
    assert_eq!(encode_command("é"), "6QA=");
    // 基本平面之外的字要成对的代理项
    assert_eq!(encode_command("😀"), "PdgA3g==");
    assert_eq!(encode_command(""), "");
}

#[test]
fn the_script_fits_on_a_command_line_and_is_plain_ascii() {
    // CreateProcess 的命令行最长 32767 个字符；留出可执行文件的路径与别的参数的余地
    let coded = encode_command(SCRIPT);
    assert!(coded.len() < 24_000, "编码后 {} 个字符", coded.len());
    // 脚本要经过命令行与各种代码页，只用 ASCII 才不会走样
    assert!(SCRIPT.is_ascii());
}

#[test]
fn the_command_runs_powershell_quietly_without_policy_or_profile_getting_in_the_way() {
    let cmd = command();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        &args[..6],
        [
            "-NoProfile",
            "-NonInteractive",
            "-NoLogo",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand"
        ]
    );
    assert_eq!(args[6], encode_command(SCRIPT));
    assert_eq!(args.len(), 7);
}

#[test]
fn a_missing_language_says_what_was_wanted_what_exists_and_what_to_do() {
    let wanted = vec!["ja".to_string(), "ko".to_string()];
    let text = no_language(&wanted, "en-US,zh-Hans-CN");
    assert!(text.contains("ja、ko"), "{text}");
    assert!(text.contains("en-US、zh-Hans-CN"), "{text}");
    assert!(
        text.contains("设置") && text.contains("光学字符识别"),
        "{text}"
    );
    assert!(text.contains("ocr.languages"), "{text}");

    // 一种也没有、也没指定语言
    let text = no_language(&[], "");
    assert!(text.contains("一种也没有"), "{text}");
    assert!(text.contains("你的 Windows 语言列表"), "{text}");
}

#[test]
fn a_missing_language_is_explained_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let wanted = vec!["ja".to_string(), "ko".to_string()];
        let how_to_fix = "Go to “Settings → Time & language → Language & region”, add that language and turn on its “Optical character recognition” (OCR) feature; or change the setting ocr.languages to a language that is already available, or install tesseract to do the recognition";
        let text = no_language(&wanted, "en-US,zh-Hans-CN");
        assert_eq!(
            text,
            format!("Windows has no text recognition for “ja, ko” (currently available: en-US, zh-Hans-CN). {how_to_fix}")
        );
        assert!(!has_cjk(&text), "{text}");

        // 一种也没有、也没指定语言
        let text = no_language(&[], "");
        assert_eq!(
            text,
            format!("Windows has no text recognition for “the languages in your Windows language list” (none available at the moment). {how_to_fix}")
        );
        assert!(!has_cjk(&text), "{text}");

        // 引擎的名字也随界面语言
        assert_eq!(NAME.tr(), "Windows built-in recognition");
    });
    assert_eq!(NAME.tr(), "Windows 自带的识别");
}

/// 这台机器上真的跑一遍脚本：Windows 自带 PowerShell 5.1，不论有没有装识别语言都该有个明确的结果
/// （列出语言，或者说明没有语言）。没有语言包的机器不能让测试失败，所以只核对结果的形状。
#[cfg(windows)]
#[test]
fn the_real_script_lists_the_installed_languages_or_explains_why_it_cannot() {
    let never = AtomicBool::new(false);
    match languages(&never) {
        Ok(list) => {
            for (tag, name) in &list {
                assert!(!tag.is_empty() && !name.is_empty(), "{list:?}");
            }
        }
        Err(Error::Failed(why) | Error::Unavailable(why)) => assert!(!why.is_empty()),
        Err(Error::Cancelled) => panic!("没有人叫停"),
    }
}
