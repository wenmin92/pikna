use super::*;
use crate::i18n::{with_lang, Lang};

fn tag(raw: &str) -> String {
    normalize(raw).unwrap_or_else(|why| panic!("{raw}：{why}"))
}

#[test]
fn tags_are_written_in_their_standard_case() {
    assert_eq!(tag("en"), "en");
    assert_eq!(tag("EN-us"), "en-US");
    assert_eq!(tag("zh_hans"), "zh-Hans");
    assert_eq!(tag("pt_br"), "pt-BR");
    assert_eq!(tag("sr-latn-rs"), "sr-Latn-RS");
    assert_eq!(tag("es-419"), "es-419", "三位数字的地区");
    assert_eq!(tag("  ja  "), "ja");
}

#[test]
fn the_names_tesseract_uses_become_tags() {
    assert_eq!(tag("eng"), "en");
    assert_eq!(tag("chi_sim"), "zh-Hans");
    assert_eq!(tag("CHI_TRA"), "zh-Hant");
    assert_eq!(tag("jpn"), "ja");
    assert_eq!(tag("deu"), "de");
    // 表里没有的三个字母：当作语言标签（也是 tesseract 的名字）
    assert_eq!(tag("grc"), "grc");
}

#[test]
fn chinese_regions_become_the_script_they_write_in() {
    assert_eq!(tag("zh-CN"), "zh-Hans");
    assert_eq!(tag("zh_SG"), "zh-Hans");
    assert_eq!(tag("zh-TW"), "zh-Hant");
    assert_eq!(tag("zh-HK"), "zh-Hant");
    assert_eq!(tag("zh-MO"), "zh-Hant");
    // 写明了文字就照写的来，地区留着（Windows 的标签就是 zh-Hans-CN）
    assert_eq!(tag("zh-Hans-CN"), "zh-Hans-CN");
    assert_eq!(tag("zh-Hant-TW"), "zh-Hant-TW");
    assert_eq!(tag("zh-Hant-CN"), "zh-Hant-CN");
    // 光写 zh：让引擎自己挑
    assert_eq!(tag("zh"), "zh");
}

#[test]
fn norwegian_written_as_no_is_bokmal() {
    assert_eq!(tag("no"), "nb");
    assert_eq!(tag("nb-NO"), "nb-NO");
    assert_eq!(tag("nor"), "nb");
}

#[test]
fn things_that_are_not_languages_are_refused_with_a_hint() {
    for bad in [
        "", "   ", "e", "english", "en-", "en-U", "en_US_x", "1a", "中文", "zh-Han", "en-US-GB",
    ] {
        let why = normalize(bad).expect_err(bad);
        assert!(!why.is_empty(), "{bad}");
    }
    let why = normalize("english").unwrap_err();
    assert!(why.contains("english") && why.contains("zh-Hans"), "{why}");
}

#[test]
fn the_hints_are_given_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        assert_eq!(normalize("   ").unwrap_err(), "The language name is empty");
        // 引用的是用户写的原样（去掉两头的空白），不是整理过的
        assert_eq!(
            normalize(" english ").unwrap_err(),
            "“english” does not look like a language: write a tag such as en, en-US, zh-Hans or zh-TW, or a tesseract name such as eng or chi_sim"
        );
        // 列表里有一个读不懂，整个报错，说的也是英文
        assert_eq!(
            parse_list("en,中文").unwrap_err(),
            "“中文” does not look like a language: write a tag such as en, en-US, zh-Hans or zh-TW, or a tesseract name such as eng or chi_sim"
        );
    });
}

#[test]
fn a_list_may_be_separated_in_any_of_the_usual_ways_and_keeps_its_order() {
    let expect = ["zh-Hans", "en"];
    for text in [
        "zh-Hans,en",
        "zh-CN en",
        "chi_sim+eng",
        "zh-Hans; en",
        " zh_CN ,, en ",
        "zh-Hans en zh-CN eng",
    ] {
        assert_eq!(parse_list(text).unwrap(), expect, "{text}");
    }
    assert_eq!(parse_list("").unwrap(), Vec::<String>::new());
    assert_eq!(parse_list(" , ; ").unwrap(), Vec::<String>::new());
    assert!(parse_list("en,english").is_err(), "有一个读不懂就整个不收");
}

#[test]
fn a_tag_becomes_the_tesseract_name() {
    for (tag, code) in [
        ("en", "eng"),
        ("en-US", "eng"),
        ("en-GB", "eng"),
        ("zh-Hans", "chi_sim"),
        ("zh-Hans-CN", "chi_sim"),
        ("zh-Hant", "chi_tra"),
        ("zh-Hant-TW", "chi_tra"),
        ("zh", "chi_sim"),
        ("ja", "jpn"),
        ("ja-JP", "jpn"),
        ("ko-KR", "kor"),
        ("pt-BR", "por"),
        ("de", "deu"),
        ("grc", "grc"),
    ] {
        assert_eq!(to_tesseract(tag).as_deref(), Some(code), "{tag}");
    }
    // 认不出的两个字母、乱写的
    assert_eq!(to_tesseract("xx"), None);
    assert_eq!(to_tesseract("zz-ZZ"), None);
}

#[test]
fn every_table_entry_goes_there_and_back() {
    for (tag, code) in TESSERACT {
        assert_eq!(to_tesseract(tag).as_deref(), Some(*code), "{tag}");
        assert_eq!(from_tesseract(code), *tag, "{code}");
        assert_eq!(normalize(code).unwrap(), *tag, "{code}");
        assert_eq!(normalize(tag).unwrap(), *tag, "{tag}");
    }
    // 表里没有的原样返回
    assert_eq!(from_tesseract("osd"), "osd");
    assert_eq!(from_tesseract("script/Latin"), "script/Latin");
}

#[test]
fn the_tables_have_no_duplicates() {
    for (i, (tag, code)) in TESSERACT.iter().enumerate() {
        for (other_tag, other_code) in &TESSERACT[i + 1..] {
            assert_ne!(tag, other_tag);
            assert_ne!(code, other_code);
        }
    }
}

#[test]
fn the_system_locale_gives_the_languages_to_try() {
    assert_eq!(
        from_locale(&[None, None, Some("zh_CN.UTF-8"), None]),
        ["zh-Hans", "en"],
        "总要补上英文"
    );
    assert_eq!(
        from_locale(&[Some("en_US.UTF-8"), None, Some("zh_CN.UTF-8"), None]),
        ["en-US", "zh-Hans"],
        "排在前面的变量优先；已经有英文就不再补"
    );
    assert_eq!(
        from_locale(&[
            None,
            None,
            Some("de_DE.ISO-8859-1@euro"),
            Some("fr_FR:ja_JP")
        ]),
        ["de-DE", "fr-FR", "ja-JP", "en"]
    );
    // C 与 POSIX 不是语言；读不懂的跳过
    assert_eq!(
        from_locale(&[Some("C"), Some("POSIX"), Some("C.UTF-8")]),
        ["en"]
    );
    assert_eq!(from_locale(&[Some("not a locale"), Some("")]), ["en"]);
    assert_eq!(from_locale(&[]), ["en"]);
}
