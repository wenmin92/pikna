use super::*;

/// 有没有汉字或中文才用的标点（英文界面里都不许有）：全角的冒号、括号、逗号混进英文句子，
/// 和汉字一样露馅。中文排版里的弯引号 “”、省略号、间隔号英文里也用，不算。
/// （`tools/i18n/migrate.py` 里的 `HAN` 是同一份范围。）
pub(crate) fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{3400}'..='\u{4dbf}').contains(&c)
            || ('\u{4e00}'..='\u{9fff}').contains(&c)
            || ('\u{f900}'..='\u{faff}').contains(&c)
            || matches!(
                c,
                '\u{3001}'
                    | '\u{3002}'
                    | '\u{3008}'..='\u{3011}'
                    | '\u{3014}'..='\u{301b}'
                    | '\u{ff01}'
                    | '\u{ff08}'
                    | '\u{ff09}'
                    | '\u{ff0c}'
                    | '\u{ff1a}'
                    | '\u{ff1b}'
                    | '\u{ff1f}'
                    | '\u{ff5e}'
            )
    })
}

/// `i18n/en.tsv` 里的各条（原文，译文）；还没翻译的（译文是空的）不算。
/// 解析写了第二份（`build.rs` 里是第一份），两份对出同样的结果才算数。
pub(crate) fn tsv_entries() -> Vec<(String, String)> {
    fn unescape(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('#') => out.push('#'),
                other => panic!("不认识的转义：{other:?}"),
            }
        }
        out
    }
    include_str!("../../i18n/en.tsv")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let key = unescape(columns.next()?);
            let value = unescape(columns.next().unwrap_or_default());
            (!value.is_empty()).then_some((key, value))
        })
        .collect()
}

/// 一段文字里的占位符（去掉重复）：`{}` 按出现的顺序记成 `#0`、`#1`，`{0}` 记成 `#0`，`{名字}` 就是名字。
fn placeholders(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut next = 0;
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("{{") {
            rest = after;
            continue;
        }
        let end = tail.find('}').expect("占位符没有收尾");
        let name = &tail[1..end];
        found.push(if name.is_empty() {
            next += 1;
            format!("#{}", next - 1)
        } else if name.chars().all(|c| c.is_ascii_digit()) {
            format!("#{name}")
        } else {
            name.to_string()
        });
        rest = &tail[end + 1..];
    }
    found.sort();
    found.dedup();
    found
}

#[test]
fn fnv1a_matches_the_published_test_vectors() {
    assert_eq!(fnv1a(""), 0x811c_9dc5);
    assert_eq!(fnv1a("a"), 0xe40c_292c);
    assert_eq!(fnv1a("foobar"), 0xbf9c_f968);
}

#[test]
fn language_tags_are_read_by_their_first_part() {
    assert_eq!(Lang::parse("zh"), Some(Lang::Zh));
    assert_eq!(Lang::parse("zh-CN"), Some(Lang::Zh));
    assert_eq!(Lang::parse("zh_TW.UTF-8"), Some(Lang::Zh));
    assert_eq!(Lang::parse(" EN "), Some(Lang::En));
    assert_eq!(Lang::parse("en_US.UTF-8"), Some(Lang::En));
    assert_eq!(Lang::parse("fr_FR"), None);
    assert_eq!(Lang::parse(""), None);
    assert_eq!(Lang::parse("C"), None);
}

#[test]
fn the_setting_is_read_from_its_key_and_written_back_the_same() {
    assert_eq!(Pref::from_key("auto"), Some(Pref::Auto));
    assert_eq!(Pref::from_key(" AUTO "), Some(Pref::Auto));
    assert_eq!(Pref::from_key("zh"), Some(Pref::Fixed(Lang::Zh)));
    assert_eq!(Pref::from_key("zh-CN"), Some(Pref::Fixed(Lang::Zh)));
    assert_eq!(Pref::from_key("en_US"), Some(Pref::Fixed(Lang::En)));
    assert_eq!(Pref::from_key("fr"), None);
    assert_eq!(Pref::from_key(""), None);
    assert_eq!(Pref::default(), Pref::Auto);
    for pref in Pref::ALL {
        assert_eq!(Pref::from_key(pref.key()), Some(pref), "{pref:?}");
    }
}

#[test]
fn a_language_is_named_in_itself_whatever_the_interface_language_is() {
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            assert_eq!(Pref::Fixed(Lang::Zh).label(), "中文");
            assert_eq!(Pref::Fixed(Lang::En).label(), "English");
        });
    }
    // 其余的名字与说明要译：英文界面里不能剩汉字
    with_lang(Lang::En, || {
        for pref in Pref::ALL {
            if pref != Pref::Fixed(Lang::Zh) {
                assert!(!has_cjk(pref.label()), "{pref:?}：{}", pref.label());
            }
            assert!(!has_cjk(pref.about()), "{pref:?}：{}", pref.about());
        }
    });
}

#[test]
fn a_fixed_setting_beats_the_environment_which_beats_the_system_only_when_automatic() {
    let system = || Lang::En;
    // A fixed setting is explicit and wins even over a valid environment variable.
    assert_eq!(choose(Some("zh"), Pref::Fixed(Lang::En), system), Lang::En);
    assert_eq!(
        choose(Some("en_US"), Pref::Fixed(Lang::Zh), system),
        Lang::Zh
    );
    // In automatic mode a valid environment variable wins over the system.
    assert_eq!(choose(Some("en_US"), Pref::Auto, || Lang::Zh), Lang::En);
    assert_eq!(choose(Some("zh"), Pref::Auto, system), Lang::Zh);
    // In automatic mode an invalid or missing environment variable falls through to the system.
    assert_eq!(choose(Some("fr"), Pref::Auto, || Lang::Zh), Lang::Zh);
    assert_eq!(choose(Some(""), Pref::Auto, system), Lang::En);
    assert_eq!(choose(None, Pref::Auto, system), Lang::En);
    // A fixed setting never asks the system, whether the environment is valid, invalid, or absent.
    assert_eq!(
        choose(Some("en"), Pref::Fixed(Lang::Zh), || {
            panic!("must not ask the system")
        }),
        Lang::Zh
    );
    assert_eq!(
        choose(Some("fr"), Pref::Fixed(Lang::En), || {
            panic!("must not ask the system")
        }),
        Lang::En
    );
    assert_eq!(
        choose(None, Pref::Fixed(Lang::En), || {
            panic!("must not ask the system")
        }),
        Lang::En
    );
}

#[test]
fn configuring_says_whether_the_language_changed() {
    // 测试里“自动”是中文，也不看环境变量（结果不随机器变）
    assert!(!configure(None));
    assert_eq!(lang(), Lang::Zh);
    assert!(configure(Some(Pref::Fixed(Lang::En))));
    assert_eq!(lang(), Lang::En);
    assert!(!configure(Some(Pref::Fixed(Lang::En))));
    assert!(configure(Some(Pref::Auto)), "回到自动：测试里就是中文");
    assert_eq!(lang(), Lang::Zh);
    init();
    assert_eq!(lang(), Lang::Zh);
}

#[test]
fn the_default_is_chinese_and_the_override_is_per_thread_and_always_restored() {
    assert_eq!(lang(), Lang::Zh);
    with_lang(Lang::En, || {
        assert_eq!(lang(), Lang::En);
        with_lang(Lang::Zh, || assert_eq!(lang(), Lang::Zh));
        assert_eq!(lang(), Lang::En, "内层出来要还原成外层的");
    });
    assert_eq!(lang(), Lang::Zh);

    let panicked = std::panic::catch_unwind(|| with_lang(Lang::En, || panic!("中途出错")));
    assert!(panicked.is_err());
    assert_eq!(
        lang(),
        Lang::Zh,
        "中途 panic 也要还原，不然后面的测试跟着变英文"
    );
}

#[test]
fn chinese_gets_the_original_back_untouched() {
    let original = "任意一句话";
    assert!(
        std::ptr::eq(tr(original), original),
        "中文界面不查找，返回的就是传进去的那一份"
    );
    assert_eq!(n_(original).tr(), original);
    assert_eq!(n_(original).to_string(), original);
    assert_eq!(n_(original).zh(), original);
}

#[test]
fn items_and_clauses_are_joined_the_way_each_language_does() {
    assert_eq!(["甲", "乙", "丙"].join(list_sep()), "甲、乙、丙");
    assert_eq!(["甲", "乙"].join(clause_sep()), "甲；乙");
    assert_eq!(["甲", "乙"].join(comma_sep()), "甲，乙");
    assert_eq!(["甲", "乙"].join(detail_sep()), "甲：乙");
    with_lang(Lang::En, || {
        assert_eq!(["a", "b", "c"].join(list_sep()), "a, b, c");
        assert_eq!(["a", "b"].join(clause_sep()), "a; b");
        assert_eq!(["a", "b"].join(comma_sep()), "a, b");
        assert_eq!(["a", "b"].join(detail_sep()), "a: b");
        // 英文里不许混进全角的标点
        assert!(!has_cjk(list_sep()) && !has_cjk(clause_sep()) && !has_cjk(comma_sep()));
        assert!(!has_cjk(detail_sep()));
    });
}

#[test]
fn a_reason_shown_on_its_own_starts_with_a_capital_in_english_only() {
    with_lang(Lang::En, || {
        assert_eq!(
            capitalized("not a recognized image"),
            "Not a recognized image"
        );
        assert_eq!(
            capitalized(tr("不是能识别的图像")),
            "Not a recognized image"
        );
        // 已经大写的、数字与符号开头的、空的，都不动
        for same in [
            "PNG: the image is too large",
            "Can’t start lp",
            "3 files",
            "’x",
            "",
        ] {
            assert_eq!(capitalized(same), same);
        }
    });
    // 中文界面里一个字也不动，连小写英文开头的程序名也不碰
    for text in ["不是能识别的图像", "pdftoppm 没有成功", "a.png"] {
        assert_eq!(capitalized(text), text);
    }
}

#[test]
fn a_sentence_without_a_translation_falls_back_to_the_original() {
    with_lang(Lang::En, || {
        assert_eq!(tr("语言包里肯定没有这一句"), "语言包里肯定没有这一句");
        assert_eq!(lookup(Lang::En, "语言包里肯定没有这一句"), None);
    });
}

#[test]
fn a_phrase_is_found_in_any_language_not_just_the_current_one() {
    let phrase = n_("内存不足");
    for lang in Lang::ALL {
        with_lang(lang, || {
            assert!(phrase.occurs_in("内存不足：x"), "{lang:?}");
            assert!(phrase.occurs_in("it said: out of memory"), "{lang:?}");
            assert!(!phrase.occurs_in("PNG: 数据损坏"), "{lang:?}");
            assert!(!phrase.occurs_in("PNG: corrupt data"), "{lang:?}");
        });
    }
    // 没有译文的句子只认原文
    let alone = n_("语言包里肯定没有这一句");
    assert!(alone.occurs_in("……语言包里肯定没有这一句……"));
    assert!(!alone.occurs_in("anything else"));
}

#[test]
fn filling_in_arguments_matches_what_format_does() {
    // 中文界面也走 subst：同样的模板，结果要和 format! 一模一样
    let key = "F1";
    assert_eq!(
        subst("按 {key}，或右键菜单里的“操作一览”", &[("key", &key)]),
        format!("按 {key}，或右键菜单里的“操作一览”")
    );
    assert_eq!(
        subst("{}左键拖动", &[("", &"Ctrl+")]),
        format!("{}左键拖动", "Ctrl+")
    );
    assert_eq!(
        subst("{}{}", &[("", &1), ("", &"x")]),
        format!("{}{}", 1, "x")
    );
    // format! 里 `{{}}` 是两个字面的花括号
    assert_eq!(subst("{{}}", &[]), "{}");
    assert_eq!(subst("没有占位符", &[]), "没有占位符");
    assert_eq!(subst("", &[]), "");
}

#[test]
fn a_translation_may_reorder_and_repeat_placeholders() {
    let (n, name) = (3, "a.png");
    assert_eq!(
        subst("{1}: {0} images, {0} in total", &[("", &n), ("", &name)]),
        "a.png: 3 images, 3 in total"
    );
    assert_eq!(
        subst("{name} has {count}", &[("count", &n), ("name", &name)]),
        "a.png has 3"
    );
}

#[test]
fn a_placeholder_with_no_argument_stays_visible_instead_of_vanishing() {
    assert_eq!(subst("共 {count} 张", &[]), "共 {count} 张");
    assert_eq!(subst("{} 与 {}", &[("", &1)]), "1 与 {}");
    assert_eq!(subst("没收尾 {", &[]), "没收尾 {");
    assert_eq!(subst("多一个 } 号", &[]), "多一个 } 号");
}

#[test]
fn placeholders_and_arguments_are_checked_against_each_other() {
    assert!(placeholders_ok("没有占位符", &[]));
    assert!(placeholders_ok("{{}} 是花括号", &[]));
    assert!(placeholders_ok("{key}", &["key"]));
    assert!(
        placeholders_ok("{a} {b} {a}", &["a", "b"]),
        "同一个参数可以用几次"
    );
    assert!(placeholders_ok("{b} {a}", &["a", "b"]), "顺序随意");
    assert!(placeholders_ok("{} 与 {}", &["", ""]));
    assert!(placeholders_ok("{1} 与 {0}", &["", ""]));

    assert!(!placeholders_ok("{key}", &[]), "占位符没有参数");
    assert!(!placeholders_ok("{key}", &["name"]), "名字对不上");
    assert!(!placeholders_ok("没用上", &["key"]), "参数没人用");
    assert!(!placeholders_ok("{} 与 {}", &[""]), "占位符比参数多");
    assert!(!placeholders_ok("{}", &["", ""]), "参数比占位符多");
    assert!(!placeholders_ok("{2}", &["", ""]), "序号越界");
    assert!(!placeholders_ok("{999}", &[""]), "序号太大");
    assert!(
        !placeholders_ok("{:>3}", &[""]),
        "带格式的不认：格式在参数里先做好"
    );
    assert!(!placeholders_ok("{key:?}", &["key"]));
    assert!(!placeholders_ok("没收尾 {", &[]));
    assert!(!placeholders_ok("多一个 }", &[]));
}

// 编译期就对过账了：这几行写错一个字母，整个程序编不过
const _: () = assert!(placeholders_ok("{a}{b}{a}", &["a", "b"]));
const _: () = assert!(!placeholders_ok("{a}", &["b"]));

#[test]
fn the_macros_take_named_positional_and_no_arguments() {
    let (key, n) = ("F1", 3);
    assert_eq!(tr_fmt!("按 {key}", key = key), "按 F1");
    assert_eq!(tr_fmt!("{}张，{}", n, key), "3张，F1");
    assert_eq!(tr_fmt!("{n}张", n = n + 1,), "4张");
    assert_eq!(tr_fmt!("纯文字"), "纯文字");
    assert_eq!(tr_fmt!("花括号 {{}}"), "花括号 {}");
    assert_eq!(trn!(n, "共 {count} 张", count = n), "共 3 张");
}

#[test]
fn the_plural_form_is_chosen_by_the_number() {
    assert_eq!(pick_form("{n} image|{n} images", 0), "{n} images");
    assert_eq!(pick_form("{n} image|{n} images", 1), "{n} image");
    assert_eq!(pick_form("{n} image|{n} images", 2), "{n} images");
    assert_eq!(pick_form("{n} 枚", 1), "{n} 枚", "只有一种写法：整条用");
    assert_eq!(pick_form("{n} 枚", 5), "{n} 枚");
}

#[test]
fn a_broken_pack_is_refused_not_trusted() {
    let junk: &'static [u8] = b"not a pack at all";
    assert!(Pack::load(junk).is_none());
    assert!(Pack::load(b"").is_none());
    assert!(Pack::load(b"PKI1").is_none(), "只有魔数");
    // 声称有一千条，数据却只有头
    let short: &'static [u8] = b"PKI1\xe8\x03\x00\x00\x10\x00\x00\x00";
    assert!(Pack::load(short).is_none());
    // 声称解压后几个 GiB：不照着申请
    let huge: &'static [u8] = b"PKI1\x00\x00\x00\x00\xff\xff\xff\x7f";
    assert!(Pack::load(huge).is_none());
}

#[test]
fn the_embedded_pack_gives_back_every_translation_in_the_tsv() {
    let entries = tsv_entries();
    assert!(!entries.is_empty(), "语言包是空的");
    let pack = english().expect("内嵌的语言包要能读出来");
    assert_eq!(pack.offsets.len(), entries.len() + 1, "条数对不上");
    for (key, value) in &entries {
        assert_eq!(
            lookup(Lang::En, key),
            Some(value.as_str()),
            "查不到或查错了：{key:?}"
        );
    }
}

#[test]
fn every_original_is_chinese_and_no_translation_is() {
    for (key, value) in tsv_entries() {
        assert!(
            has_cjk(&key),
            "原文里没有汉字（是不是写成了译文？）：{key:?}"
        );
        assert!(!has_cjk(&value), "译文里留着汉字：{key:?} → {value:?}");
    }
}

#[test]
fn a_translation_keeps_exactly_the_placeholders_of_its_original() {
    for (key, value) in tsv_entries() {
        let wanted = placeholders(&key);
        // “单数|复数”：每一种写法都要有同样的占位符
        for form in value.split('|') {
            assert_eq!(
                placeholders(form),
                wanted,
                "占位符对不上：{key:?} → {value:?}"
            );
        }
    }
}

#[test]
fn a_translation_does_not_start_or_end_with_stray_whitespace_the_original_lacks() {
    for (key, value) in tsv_entries() {
        assert_eq!(
            key.starts_with(char::is_whitespace),
            value.starts_with(char::is_whitespace),
            "开头的空白不一致：{key:?} → {value:?}"
        );
        assert_eq!(
            key.ends_with(char::is_whitespace),
            value.ends_with(char::is_whitespace),
            "结尾的空白不一致：{key:?} → {value:?}"
        );
    }
}
