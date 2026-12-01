use std::collections::HashMap;

use super::*;

/// 用一张假的环境变量表跑 `env_tags`。
fn env(vars: &[(&str, &str)]) -> Vec<String> {
    let map: HashMap<&str, &str> = vars.iter().copied().collect();
    env_tags(&|name| map.get(name).map(|v| v.to_string()))
}

#[test]
fn the_first_language_we_have_an_interface_for_wins() {
    assert_eq!(pick(&["zh-CN", "en-US"]), Lang::Zh);
    assert_eq!(pick(&["en-US", "zh-CN"]), Lang::En);
    // 前面的语言没有界面，就看后面的
    assert_eq!(pick(&["fr-FR", "de", "zh-Hans-CN"]), Lang::Zh);
    assert_eq!(pick(&["fr-FR", "en-GB"]), Lang::En);
    // 繁体中文暂时也给简体界面：同一种文字，比英文好读
    assert_eq!(pick(&["zh-Hant-TW"]), Lang::Zh);
    assert_eq!(pick(&["zh_TW.UTF-8"]), Lang::Zh);
    assert_eq!(pick(&["EN_us"]), Lang::En);
}

#[test]
fn a_language_nobody_made_an_interface_for_gets_english_not_chinese() {
    assert_eq!(pick(&["fr-FR"]), Lang::En);
    assert_eq!(pick(&["ja-JP", "ko-KR"]), Lang::En);
    assert_eq!(pick(&["C", "POSIX"]), Lang::En);
    assert_eq!(pick::<&str>(&[]), Lang::En);
    assert_eq!(pick(&[""]), Lang::En);
}

#[test]
fn the_environment_is_read_the_way_gettext_reads_it() {
    assert_eq!(env(&[("LANG", "zh_CN.UTF-8")]), ["zh_CN.UTF-8"]);
    // LC_ALL 压过 LC_MESSAGES，LC_MESSAGES 压过 LANG
    assert_eq!(
        env(&[
            ("LC_ALL", "en_US.UTF-8"),
            ("LC_MESSAGES", "zh_CN.UTF-8"),
            ("LANG", "ja_JP.UTF-8"),
        ]),
        ["en_US.UTF-8"]
    );
    assert_eq!(
        env(&[("LC_MESSAGES", "zh_CN.UTF-8"), ("LANG", "en_US.UTF-8")]),
        ["zh_CN.UTF-8"]
    );
    // 设成空的等于没设
    assert_eq!(
        env(&[("LC_ALL", ""), ("LC_MESSAGES", "  "), ("LANG", "zh_CN")]),
        ["zh_CN"]
    );
    // LANGUAGE 里的清单排在语言环境前面
    assert_eq!(
        env(&[("LANGUAGE", "fr:zh_CN:en"), ("LANG", "en_US.UTF-8")]),
        ["fr", "zh_CN", "en", "en_US.UTF-8"]
    );
    assert_eq!(
        pick(&env(&[("LANGUAGE", "fr:zh"), ("LANG", "en_US")])),
        Lang::Zh
    );
    assert_eq!(
        pick(&env(&[("LANGUAGE", "en"), ("LANG", "zh_CN")])),
        Lang::En
    );
}

#[test]
fn the_c_locale_means_no_translation_and_language_is_then_ignored() {
    for locale in ["C", "POSIX", "C.UTF-8", "C.utf8@euro"] {
        assert!(
            env(&[("LANG", locale), ("LANGUAGE", "zh_CN")]).is_empty(),
            "{locale}"
        );
        assert_eq!(
            pick(&env(&[("LANG", locale), ("LANGUAGE", "zh_CN")])),
            Lang::En
        );
    }
    // 名字以 C 开头不等于是 C 语言环境
    assert_eq!(env(&[("LANG", "ca_ES.UTF-8")]), ["ca_ES.UTF-8"]);
}

#[test]
fn nothing_set_means_no_answer_and_so_english() {
    assert!(env(&[]).is_empty());
    assert!(env(&[("LANGUAGE", "zh_CN")]).is_empty());
    assert_eq!(pick(&env(&[])), Lang::En);
}

#[test]
fn what_defaults_prints_is_read_with_or_without_quotes() {
    let listing = "(\n    \"zh-Hans-CN\",\n    \"en-CN\"\n)\n";
    assert_eq!(parse_apple_languages(listing), ["zh-Hans-CN", "en-CN"]);
    assert_eq!(
        parse_apple_languages("(\n    en,\n    fr\n)\n"),
        ["en", "fr"]
    );
    assert_eq!(parse_apple_languages("(\n    \"en-US\"\n)"), ["en-US"]);
    assert!(parse_apple_languages("").is_empty());
    assert!(parse_apple_languages("(\n)\n").is_empty());
    assert_eq!(pick(&parse_apple_languages(listing)), Lang::Zh);
}

#[test]
fn a_windows_list_ends_at_the_empty_string() {
    let mut buf: Vec<u16> = "zh-CN\0en-US\0\0".encode_utf16().collect();
    assert_eq!(split_wide_list(&buf), ["zh-CN", "en-US"]);
    buf.clear();
    assert!(split_wide_list(&buf).is_empty());
    assert!(split_wide_list(&[0, 0]).is_empty());
    // 没有结尾的 NUL（缓冲区被截短）也不出错
    let cut: Vec<u16> = "en-US".encode_utf16().collect();
    assert_eq!(split_wide_list(&cut), ["en-US"]);
}

#[cfg(windows)]
#[test]
fn windows_answers_with_real_language_tags() {
    // 机器上有几种首选语言各不相同，清单也可能空着；给出来的每一项都得像个语言标记
    for tag in tags() {
        assert!(
            tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "{tag:?}"
        );
        assert!(tag.len() >= 2, "{tag:?}");
    }
}
