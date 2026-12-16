use std::fs;
use std::path::PathBuf;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn set_op(name: &str, value: &str) -> Op {
    Op::set(name, value)
}

fn cfg(text: &str) -> Config {
    Config::parse(text)
}

fn one(text: &str, op: Op) -> String {
    apply(text, &[op]).unwrap()
}

fn failure(text: &str, op: Op) -> String {
    apply(text, &[op]).unwrap_err()
}

/// 整数设置里一个合法、又和默认值不同的数。
fn another_whole(setting: Setting) -> i64 {
    let range = setting.whole_range().expect("整数设置有范围");
    match setting.default_value() {
        Value::Int(n) if n == *range.start() => n + 1,
        Value::Int(_) => *range.start(),
        other => panic!("{}：{other:?} 不是整数", setting.name()),
    }
}

/// 文字设置里一个合法、又和默认值不同的写法。
fn another_text(setting: Setting) -> &'static str {
    match setting {
        Setting::DefaultFormats => "raw svg",
        Setting::Language => "en",
        Setting::Theme => "dark",
        Setting::KeysPreset => "general",
        Setting::OpenZoom => "keep",
        Setting::PickFormat => "hsl",
        Setting::RenamePattern => "trip-{n}_{date}",
        Setting::RenameExt => "upper",
        Setting::OcrEngine => "tesseract",
        Setting::OcrLanguages => "zh-Hans,en",
        Setting::OcrTesseract => "C:/Tools/tesseract.exe",
        other => panic!("{}不是文字设置", other.name()),
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-setting-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------- 普通设置 ----------

#[test]
fn a_plain_setting_changes_only_its_own_line() {
    let text = "# 我的\nsingle_instance = false  # 说明\n\n[view]\nbackground = \"#111111\"\n";
    let out = one(text, set_op("single_instance", "on"));
    assert_eq!(
        out,
        "# 我的\nsingle_instance = true  # 说明\n\n[view]\nbackground = \"#111111\"\n"
    );
    let out = one(&out, set_op("view.background", "#abc"));
    assert!(out.contains("background = \"#aabbcc\""), "{out}");
    assert_eq!(cfg(&out).background, Some(0xFFAA_BBCC));
    assert!(cfg(&out).single_instance);
}

#[test]
fn colors_are_accepted_with_or_without_the_hash_and_written_the_same_way() {
    for raw in ["#202020", "202020", "#202020 ", "#222"] {
        let out = one("", set_op("view.background", raw));
        assert!(cfg(&out).problems.is_empty(), "{raw}: {out}");
        assert!(
            out.contains("background = \"#202020\"") || out.contains("background = \"#222222\""),
            "{raw}: {out}"
        );
    }
    let why = failure("", set_op("view.background", "红色"));
    assert!(
        why.contains("view.background") && why.contains("颜色"),
        "{why}"
    );
    assert!(apply("", &[set_op("view.background", "#12345")]).is_err());
}

#[test]
fn slideshow_seconds_are_written_as_integers_when_whole_and_range_checked() {
    let out = one("", set_op("slideshow.interval", "5"));
    assert!(out.contains("interval = 5\n"), "{out}");
    assert_eq!(cfg(&out).slideshow_interval, Some(Duration::from_secs(5)));
    let out = one(&out, set_op("slideshow.interval", "2.5"));
    assert!(out.contains("interval = 2.5\n"), "{out}");
    assert_eq!(
        cfg(&out).slideshow_interval,
        Some(Duration::from_millis(2500))
    );
    // 啰嗦的小数不会让读回来的值对不上
    let out = one(&out, set_op("slideshow.interval", "3.123456789123"));
    assert!(cfg(&out).problems.is_empty(), "{out}");
    for bad in ["0.1", "7200", "abc", "", "NaN", "inf"] {
        assert!(
            apply("", &[set_op("slideshow.interval", bad)]).is_err(),
            "{bad:?} 应当被拒绝"
        );
    }
}

#[test]
fn whole_numbers_are_written_as_integers_and_range_checked() {
    let out = one("", set_op("ui.font_size", "16"));
    assert!(out.contains("font_size = 16\n"), "{out}");
    assert_eq!(cfg(&out).font_size, Some(16));
    // 两端的边界值行，范围之外、小数、不是数字的都不行
    for good in ["10", "24", " 12 "] {
        assert!(
            apply("", &[set_op("ui.font_size", good)]).is_ok(),
            "{good:?}"
        );
    }
    for bad in ["9", "25", "1.5", "abc", "", "-3", "1e1"] {
        assert!(
            apply("", &[set_op("ui.font_size", bad)]).is_err(),
            "{bad:?} 应当被拒绝"
        );
    }
    // 说明范围，免得用户猜
    let why = failure("", set_op("ui.font_size", "99"));
    assert!(why.contains("10") && why.contains("24"), "{why}");
    let why = failure("", set_op("cache.size", "many"));
    assert!(why.contains("整数") && why.contains("64"), "{why}");
}

#[test]
fn the_tuning_numbers_are_range_checked_at_both_ends() {
    for (name, low, high) in [
        ("window.corner_reach", 4, 40),
        ("ui.toolbar_delay", 0, 5000),
        ("ui.navigator_delay", 0, 5000),
        ("ui.flash_time", 25, 400),
        ("view.pan_step", 1, 100),
        ("browse.preload_max", 1, 1024),
        ("edit.undo_steps", 1, 200),
        ("edit.undo_memory", 64, 16384),
        ("files.rename_start", 0, 999_999),
        ("files.rename_digits", 1, 9),
    ] {
        for n in [low, high] {
            let out = one("", set_op(name, &n.to_string()));
            assert_eq!(get(&cfg(&out), name).unwrap(), n.to_string(), "{name}");
        }
        for n in [low - 1, high + 1] {
            let why = failure("", set_op(name, &n.to_string()));
            assert!(
                why.contains(&format!("{low}～{high}")),
                "{name} = {n}：{why}"
            );
        }
    }
}

#[test]
fn the_newer_settings_each_live_in_their_own_table() {
    for (name, value, table, key) in [
        ("window.on_top", "true", "window", "on_top"),
        ("window.corner_zoom", "false", "window", "corner_zoom"),
        ("ui.toolbar", "false", "ui", "toolbar"),
        ("ui.navigator", "false", "ui", "navigator"),
        ("ui.font_size", "18", "ui", "font_size"),
        ("view.pan_step", "20", "view", "pan_step"),
        ("view.zoom_step", "25", "view", "zoom_step"),
        ("browse.wrap", "false", "browse", "wrap"),
        ("browse.preload", "false", "browse", "preload"),
        ("cache.size", "1024", "cache", "size"),
        ("window.corner_reach", "20", "window", "corner_reach"),
        ("ui.toolbar_delay", "0", "ui", "toolbar_delay"),
        ("ui.navigator_delay", "900", "ui", "navigator_delay"),
        ("ui.flash_time", "200", "ui", "flash_time"),
        ("view.pan_step", "25", "view", "pan_step"),
        ("browse.preload_max", "128", "browse", "preload_max"),
        ("edit.undo_steps", "50", "edit", "undo_steps"),
        ("edit.undo_memory", "1024", "edit", "undo_memory"),
        ("edit.dock_panels", "false", "edit", "dock_panels"),
        ("edit.status_bar", "false", "edit", "status_bar"),
        ("files.paste_path", "false", "files", "paste_path"),
        ("files.rename_start", "20", "files", "rename_start"),
        ("files.rename_digits", "5", "files", "rename_digits"),
        ("slideshow.fullscreen", "false", "slideshow", "fullscreen"),
    ] {
        let out = one("", set_op(name, value));
        assert!(out.contains(&format!("[{table}]")), "{name}: {out}");
        assert!(out.contains(&format!("{key} = {value}")), "{name}: {out}");
        assert!(cfg(&out).problems.is_empty(), "{name}: {out}");
        assert_eq!(get(&cfg(&out), name).unwrap(), value, "{name}");
    }
}

#[test]
fn every_setting_names_its_table_and_belongs_to_a_group() {
    for setting in Setting::ALL {
        assert!(
            setting.name().contains('.') || setting.name() == "single_instance",
            "{}",
            setting.name()
        );
        assert!(!setting.group().zh().is_empty(), "{}", setting.name());
        assert!(!setting.label().is_empty(), "{}", setting.name());
        assert!(!setting.about().is_empty(), "{}", setting.name());
        // 整数设置才有范围，范围得把默认值包进去
        match setting.default_value() {
            Value::Int(n) => assert!(
                setting.whole_range().is_some_and(|r| r.contains(&n)),
                "{}：默认值 {n} 不在范围里",
                setting.name()
            ),
            _ => assert!(setting.whole_range().is_none(), "{}", setting.name()),
        }
    }
    // 名字不重复
    let mut names: Vec<&str> = Setting::ALL.iter().map(|s| s.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Setting::ALL.len());
}

#[test]
fn in_english_every_setting_label_starts_with_a_capital_like_the_others_in_the_list() {
    // 设置窗口里的一长串名字：同一个中文原文既当列表里的名字、又当提示语里的名词时，
    // 译文只能有一个，别让英文的名字掉成小写开头
    with_lang(Lang::En, || {
        let lowercase: Vec<String> = Setting::ALL
            .iter()
            .filter(|s| {
                !s.label()
                    .starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit())
            })
            .map(|s| format!("{}：{}", s.name(), s.label()))
            .collect();
        assert!(lowercase.is_empty(), "{}", lowercase.join("\n"));
    });
}

#[test]
fn the_open_zoom_is_one_of_seven_words_stored_in_lowercase() {
    let out = one("", set_op("view.open_zoom", " Keep "));
    assert!(out.contains("[view]"), "{out}");
    assert!(out.contains("open_zoom = \"keep\""), "{out}");
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).open_zoom, Some(OpenZoom::Keep));
    assert_eq!(get(&cfg(&out), "view.open_zoom").unwrap(), "keep");
    for (raw, mode) in [
        ("auto", OpenZoom::Auto),
        ("ACTUAL", OpenZoom::Actual),
        ("fit", OpenZoom::Fit),
        ("Fit-Width", OpenZoom::FitWidth),
        (" fit-height ", OpenZoom::FitHeight),
        ("fill", OpenZoom::Fill),
    ] {
        let out = one("", set_op("view.open_zoom", raw));
        assert_eq!(cfg(&out).open_zoom, Some(mode), "{raw}");
        assert!(cfg(&out).problems.is_empty(), "{raw}: {out}");
        // 存的是规范写法，读回来对得上
        assert_eq!(get(&cfg(&out), "view.open_zoom").unwrap(), mode.key());
    }
    // 没设过：auto
    assert_eq!(get(&cfg(""), "view.open_zoom").unwrap(), "auto");
    // 写错了不收，并把可以写的都列出来（一个不少）
    for bad in ["100%", "", "full", "fit_width"] {
        let why = failure("", set_op("view.open_zoom", bad));
        for mode in OpenZoom::ALL {
            assert!(
                why.contains(mode.key()),
                "{bad:?} 的提示里没有 {mode:?}：{why}"
            );
        }
    }
    let back = one(&out, Op::unset("view.open_zoom"));
    assert_eq!(cfg(&back).open_zoom, None);
    assert_eq!(get(&cfg(&back), "view.open_zoom").unwrap(), "auto");
}

#[test]
fn the_interface_language_is_auto_or_one_of_the_languages_stored_in_lowercase() {
    let out = one("", set_op("ui.language", " EN "));
    assert!(out.contains("[ui]"), "{out}");
    assert!(out.contains("language = \"en\""), "{out}");
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).language, Some(Pref::Fixed(Lang::En)));
    assert_eq!(get(&cfg(&out), "ui.language").unwrap(), "en");
    for (raw, pref) in [
        ("auto", Pref::Auto),
        ("zh", Pref::Fixed(Lang::Zh)),
        ("zh-CN", Pref::Fixed(Lang::Zh)),
        ("en_US", Pref::Fixed(Lang::En)),
    ] {
        let out = one("", set_op("ui.language", raw));
        assert_eq!(cfg(&out).language, Some(pref), "{raw}");
        // 存的是规范写法，读回来对得上
        assert_eq!(get(&cfg(&out), "ui.language").unwrap(), pref.key());
    }
    // 没设过：auto
    assert_eq!(get(&cfg(""), "ui.language").unwrap(), "auto");
    // 写错了不收，并把可以写的都列出来；不会悄悄猜成英文
    for bad in ["fr", "", "chinese", "中文"] {
        let why = failure("", set_op("ui.language", bad));
        for pref in Pref::ALL {
            assert!(
                why.contains(pref.key()),
                "{bad:?} 的提示里没有 {pref:?}：{why}"
            );
        }
    }
    let back = one(&out, Op::unset("ui.language"));
    assert_eq!(cfg(&back).language, None);
    assert_eq!(get(&cfg(&back), "ui.language").unwrap(), "auto");
}

#[test]
fn the_interface_theme_is_system_or_a_builtin_theme_stored_in_lowercase() {
    assert_eq!(Setting::ALL[1], Setting::Theme, "主题紧跟界面语言");
    assert_eq!(Setting::Theme.kind(), Kind::Theme);
    assert!(
        Setting::Theme.choices().is_empty(),
        "主题候选项随运行时的目录变化"
    );

    let out = one("", set_op("ui.theme", " LIGHT "));
    assert!(out.contains("[ui]"), "{out}");
    assert!(out.contains("theme = \"light\""), "{out}");
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).theme.as_deref(), Some("light"));
    assert_eq!(get(&cfg(&out), "ui.theme").unwrap(), "light");
    for text in [
        "system",
        "dark",
        "light",
        "nord",
        "dracula",
        "solarized-dark",
        "solarized-light",
        "one-dark",
        "one-light",
        "gruvbox-dark",
        "gruvbox-light",
        "github-dark",
        "github-light",
    ] {
        let out = one("", set_op("ui.theme", text));
        assert_eq!(cfg(&out).theme.as_deref(), Some(text), "{text}");
        assert_eq!(get(&cfg(&out), "ui.theme").unwrap(), text);
    }
    // 没设过：system
    assert_eq!(get(&cfg(""), "ui.theme").unwrap(), "system");
    // 写错了不收，并把现在可以写的列出来
    for bad in ["sepia", "", "auto"] {
        let why = failure("", set_op("ui.theme", bad));
        for text in [
            "system",
            "dark",
            "light",
            "nord",
            "dracula",
            "solarized-dark",
            "solarized-light",
            "one-dark",
            "one-light",
            "gruvbox-dark",
            "gruvbox-light",
            "github-dark",
            "github-light",
        ] {
            assert!(why.contains(text), "{bad:?} 的提示里没有 {text}：{why}");
        }
    }
    let back = one(&out, Op::unset("ui.theme"));
    assert_eq!(cfg(&back).theme, None);
    assert_eq!(get(&cfg(&back), "ui.theme").unwrap(), "system");
}

#[test]
fn the_interface_theme_can_be_a_custom_theme_defined_in_the_same_file() {
    let file = "[[theme]]\nname = \"Mine\"\nbase = \"light\"\n";
    let out = one(file, set_op("ui.theme", "Mine"));
    assert!(out.contains("theme = \"Mine\""), "{out}");
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).theme.as_deref(), Some("Mine"));
    assert_eq!(get(&cfg(&out), "ui.theme").unwrap(), "Mine");

    // 自定义主题名区分大小写：写错了不收；提示里列出文件里现在有效的自定义主题
    let why = failure(file, set_op("ui.theme", "mine"));
    assert!(why.contains("Mine"), "{why}");
    assert!(why.contains("github-light"), "{why}");

    // 无效的 [[theme]] 不算数，不能拿它的名字设 ui.theme
    let invalid = "[[theme]]\nname = \"broken\"\nbase = \"sepia\"\n";
    let why = failure(invalid, set_op("ui.theme", "broken"));
    assert!(why.contains("不是界面主题"), "{why}");

    // 自定义主题名区分大小写：哪怕它只差大小写就像一套内置主题，精确写它时选的也是它，
    // 不被命令行的大小写归一抢先变成内置主题
    let capital = "[[theme]]\nname = \"NORD\"\nbase = \"light\"\n";
    let out = one(capital, set_op("ui.theme", "NORD"));
    assert!(out.contains("theme = \"NORD\""), "{out}");
    assert_eq!(cfg(&out).theme.as_deref(), Some("NORD"));
}

#[test]
fn the_pick_format_is_one_of_five_words_stored_in_lowercase() {
    let out = one("", set_op("view.pick_format", " HSL "));
    assert!(out.contains("[view]"), "{out}");
    assert!(out.contains("pick_format = \"hsl\""), "{out}");
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).pick_format, Some(PickFormat::Hsl));
    assert_eq!(get(&cfg(&out), "view.pick_format").unwrap(), "hsl");
    for format in PickFormat::ALL {
        let out = one("", set_op("view.pick_format", format.key()));
        assert_eq!(cfg(&out).pick_format, Some(format), "{format:?}");
    }
    // 没设过：hex
    assert_eq!(get(&cfg(""), "view.pick_format").unwrap(), "hex");
    // 写错了不收，并把可以写的都列出来
    for bad in ["css", "", "#fff"] {
        let why = failure("", set_op("view.pick_format", bad));
        for format in PickFormat::ALL {
            assert!(
                why.contains(format.key()),
                "{bad:?} 的提示里没有 {format:?}：{why}"
            );
        }
    }
    // 文件里写错了：说清是哪一行、哪个设置，别的设置照常
    let broken = cfg("[view]\nzoom_step = 20\npick_format = \"css\"\n");
    assert_eq!(broken.pick_format, None);
    assert_eq!(broken.zoom_step, Some(20));
    assert_eq!(broken.problems.len(), 1, "{:?}", broken.problems);
    assert!(
        broken.problems[0].contains("第 3 行"),
        "{:?}",
        broken.problems
    );
    // 取消之后回到默认
    let back = one(&out, Op::unset("view.pick_format"));
    assert_eq!(cfg(&back).pick_format, None);
    assert_eq!(get(&cfg(&back), "view.pick_format").unwrap(), "hex");
}

#[test]
fn the_rename_pattern_is_checked_before_it_is_stored() {
    let out = one("", set_op("files.rename_pattern", " trip-{n}_{DATE} "));
    assert!(out.contains("[files]"), "{out}");
    assert!(
        out.contains("rename_pattern = \"trip-{n}_{DATE}\""),
        "两头的空白不存：{out}"
    );
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).rename_pattern.as_deref(), Some("trip-{n}_{DATE}"));
    assert_eq!(
        get(&cfg(&out), "files.rename_pattern").unwrap(),
        "trip-{n}_{DATE}"
    );
    // 没设过：名字原样
    assert_eq!(get(&cfg(""), "files.rename_pattern").unwrap(), "{name}");
    // 空的也收（当作 {name}）
    let empty = one("", set_op("files.rename_pattern", ""));
    assert_eq!(cfg(&empty).rename_pattern.as_deref(), Some(""));
    assert!(cfg(&empty).problems.is_empty(), "{empty}");
    // 写错的模板说清毛病，也不写进文件
    for (bad, hint) in [
        ("a{oops}b", "不认识"),
        ("a{name", "没有配对"),
        ("a}b", "多出"),
    ] {
        let why = failure("", set_op("files.rename_pattern", bad));
        assert!(why.contains(hint), "{bad:?}：{why}");
    }
    // 文件里写错了：说清是哪一行，别的设置照常
    let broken = cfg("[files]\nrename_start = 7\nrename_pattern = \"x{y}\"\n");
    assert_eq!(broken.rename_pattern, None);
    assert_eq!(broken.rename_start, Some(7));
    assert_eq!(broken.problems.len(), 1, "{:?}", broken.problems);
    assert!(
        broken.problems[0].contains("第 3 行") && broken.problems[0].contains("rename_pattern"),
        "{:?}",
        broken.problems
    );
    let back = one(&out, Op::unset("files.rename_pattern"));
    assert_eq!(cfg(&back).rename_pattern, None);
}

#[test]
fn the_rename_extension_case_is_one_of_three_words_stored_in_lowercase() {
    let out = one("", set_op("files.rename_ext", " LOWER "));
    assert!(out.contains("rename_ext = \"lower\""), "{out}");
    assert_eq!(cfg(&out).rename_ext, Some(ExtCase::Lower));
    for case in ExtCase::ALL {
        let out = one("", set_op("files.rename_ext", case.key()));
        assert_eq!(cfg(&out).rename_ext, Some(case), "{case:?}");
        assert_eq!(get(&cfg(&out), "files.rename_ext").unwrap(), case.key());
    }
    assert_eq!(get(&cfg(""), "files.rename_ext").unwrap(), "keep");
    for bad in ["", "title", "uppercase"] {
        let why = failure("", set_op("files.rename_ext", bad));
        for case in ExtCase::ALL {
            assert!(why.contains(case.key()), "{bad:?}：{why}");
        }
    }
    let broken = cfg("[files]\nrename_ext = \"title\"\n");
    assert_eq!(broken.rename_ext, None);
    assert_eq!(broken.problems.len(), 1, "{:?}", broken.problems);
}

#[test]
fn the_four_rename_settings_make_up_the_rule_and_default_to_the_plain_one() {
    let plain = cfg("").rename_rule();
    assert_eq!(plain, batch::Rule::default());
    assert_eq!(plain.pattern, "{name}");
    assert_eq!((plain.start, plain.digits), (1, 3));
    assert!(plain.find.is_empty() && plain.replace.is_empty());
    let text = "[files]\nrename_pattern = \"{folder}-{n}\"\nrename_start = 10\n\
                rename_digits = 4\nrename_ext = \"lower\"\n";
    let rule = cfg(text).rename_rule();
    assert_eq!(rule.pattern, "{folder}-{n}");
    assert_eq!((rule.start, rule.digits), (10, 4));
    assert_eq!(rule.ext, ExtCase::Lower);
    // 查找与替换不进配置，永远是空的
    assert!(rule.find.is_empty() && rule.replace.is_empty());
    // 写错了的项退回默认，别的项照常
    let rule = cfg("[files]\nrename_start = 5\nrename_digits = 99\n").rename_rule();
    assert_eq!((rule.start, rule.digits), (5, 3));
}

#[test]
fn the_ocr_engine_is_one_of_three_and_stored_by_its_key() {
    let out = one("", set_op("ocr.engine", " Tesseract "));
    assert!(out.contains("[ocr]"), "{out}");
    assert!(out.contains("engine = \"tesseract\""), "{out}");
    assert_eq!(cfg(&out).ocr_engine, Some(Engine::Tesseract));
    assert_eq!(get(&cfg(&out), "ocr.engine").unwrap(), "tesseract");
    // 中文名也认，存的还是 key
    let out = one("", set_op("ocr.engine", "系统自带"));
    assert!(out.contains("engine = \"system\""), "{out}");
    // 没设过：自动
    assert_eq!(get(&cfg(""), "ocr.engine").unwrap(), "auto");
    for bad in ["bing", "", "windows"] {
        let why = failure("", set_op("ocr.engine", bad));
        assert!(
            why.contains("auto") && why.contains("tesseract"),
            "{bad:?}: {why}"
        );
    }
    let back = one(&out, Op::unset("ocr.engine"));
    assert_eq!(cfg(&back).ocr_engine, None);
    assert_eq!(get(&cfg(&back), "ocr.engine").unwrap(), "auto");
}

#[test]
fn ocr_languages_are_stored_as_tags_in_the_order_given() {
    // 逗号、分号、空白、加号都能隔开；tesseract 的名字与下划线写法换成标签；重复的去掉
    let out = one("", set_op("ocr.languages", "zh_CN; en-us chi_tra+EN-US"));
    assert!(
        out.contains("languages = \"zh-Hans,en-US,zh-Hant\""),
        "{out}"
    );
    assert_eq!(
        cfg(&out).ocr_languages,
        Some(vec![
            "zh-Hans".to_string(),
            "en-US".to_string(),
            "zh-Hant".to_string()
        ])
    );
    assert_eq!(
        get(&cfg(&out), "ocr.languages").unwrap(),
        "zh-Hans,en-US,zh-Hant"
    );
    // 空的是“按系统语言”：和没设过读回来一样
    let out = one("", set_op("ocr.languages", ""));
    assert_eq!(get(&cfg(&out), "ocr.languages").unwrap(), "");
    assert_eq!(get(&cfg(""), "ocr.languages").unwrap(), "");
    // 不像语言的拒绝，并说清楚怎么写
    let why = failure("", set_op("ocr.languages", "en, 火星语"));
    assert!(why.contains("火星语") && why.contains("zh-Hans"), "{why}");
}

#[test]
fn the_tesseract_location_is_kept_as_written_even_with_backslashes_and_spaces() {
    let path = r"C:\Program Files\Tesseract-OCR\tesseract.exe";
    let out = one("", set_op("ocr.tesseract", path));
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(cfg(&out).ocr_tesseract, Some(PathBuf::from(path)), "{out}");
    assert_eq!(get(&cfg(&out), "ocr.tesseract").unwrap(), path);
    // 空的是“自己去找”
    let out = one(&out, set_op("ocr.tesseract", "  "));
    assert_eq!(cfg(&out).ocr_tesseract, None, "{out}");
    assert_eq!(get(&cfg(&out), "ocr.tesseract").unwrap(), "");
}

#[test]
fn the_ocr_settings_make_up_a_group_of_their_own() {
    let ocr: Vec<Setting> = Setting::ALL
        .into_iter()
        .filter(|s| s.group().zh() == "文字识别")
        .collect();
    assert_eq!(
        ocr,
        [
            Setting::OcrEngine,
            Setting::OcrLanguages,
            Setting::OcrTesseract
        ]
    );
    // 同一组挨着排，面板上才不会出现两个同名的标题
    let first = Setting::ALL.iter().position(|s| *s == ocr[0]).unwrap();
    assert!(Setting::ALL[first..first + 3] == ocr[..]);
}

#[test]
fn the_default_formats_are_checked_and_stored_in_their_plain_spelling() {
    // 读得懂才收；写进文件、读回来的都是规范写法（词之间一个空格）
    let out = one("", set_op("default_app.formats", "photos,  HEIC;\t-gif"));
    assert!(out.contains("[default_app]"), "{out}");
    assert!(out.contains("formats = \"photos HEIC -gif\""), "{out}");
    assert!(cfg(&out).problems.is_empty(), "{out}");
    assert_eq!(
        get(&cfg(&out), "default_app.formats").unwrap(),
        "photos HEIC -gif"
    );
    // 没设过：是内置的常用图片
    assert_eq!(get(&cfg(""), "default_app.formats").unwrap(), "photos");
    // 写错了不收，原因说清楚
    for bad in ["xyzzy", "", "pdf", "-gif", "photos -photos"] {
        assert!(
            !failure("", set_op("default_app.formats", bad)).is_empty(),
            "{bad:?}"
        );
    }
    let why = failure("", set_op("default_app.formats", "photos xyzzy"));
    assert!(why.contains("不认识“xyzzy”"), "{why}");
    // 取消之后回到默认
    let back = one(&out, Op::unset("default_app.formats"));
    assert_eq!(cfg(&back).default_formats, None);
    assert_eq!(
        get(&cfg(&back), "default_app.formats").unwrap(),
        "photos",
        "{back}"
    );
}

#[test]
fn booleans_accept_the_usual_spellings() {
    for (raw, want) in [
        ("true", true),
        ("ON", true),
        ("Yes", true),
        ("1", true),
        ("false", false),
        ("off", false),
        ("No", false),
        ("0", false),
    ] {
        let out = one("", set_op("slideshow.loop", raw));
        assert_eq!(cfg(&out).slideshow_loop, Some(want), "{raw}");
    }
    assert!(failure("", set_op("slideshow.loop", "也许")).contains("true 或 false"));
}

#[test]
fn unset_comments_the_line_out_and_the_default_returns() {
    let text = "single_instance = true\n[slideshow]\ninterval = 9  # 慢一点\n";
    let out = one(text, Op::unset("slideshow.interval"));
    assert_eq!(
        out,
        "single_instance = true\n[slideshow]\n# interval = 9  # 慢一点\n"
    );
    assert_eq!(cfg(&out).slideshow_interval, None);
    // 再设一次，把注释掉的那行请回来
    let out = one(&out, set_op("slideshow.interval", "4"));
    assert_eq!(
        out,
        "single_instance = true\n[slideshow]\ninterval = 4  # 慢一点\n"
    );
    // 本来就没有的，原样不动
    assert_eq!(one(text, Op::unset("view.pan_step")), text);
}

#[test]
fn unknown_names_are_refused_with_a_hint() {
    let why = failure("", set_op("background", "#000"));
    assert!(why.contains("view.background"), "{why}");
    let why = failure("", set_op("nonsense", "1"));
    assert!(
        why.contains("不认识") && why.contains("config list"),
        "{why}"
    );
    assert!(apply("", &[set_op("keys.", "next")]).is_err());
    assert!(apply("", &[set_op("tool.0.run", "x")]).is_err());
    assert!(apply("", &[set_op("tool.9.run", "x")]).is_err());
    assert!(apply("", &[set_op("tool.x.run", "x")]).is_err());
    assert!(apply("", &[set_op("tool.1.colour", "x")]).is_err());
}

#[test]
fn every_setting_has_an_example_in_the_template_that_set_just_uncomments() {
    let template = keymap::template();
    for setting in Setting::ALL {
        let other = match setting.kind() {
            Kind::Bool if setting.default_value() == Value::Bool(true) => "false".to_string(),
            Kind::Bool => "true".to_string(),
            Kind::Color => "#123456".to_string(),
            Kind::Seconds => "7.5".to_string(),
            Kind::Whole => another_whole(setting).to_string(),
            Kind::Text | Kind::Choice | Kind::Theme => another_text(setting).to_string(),
        };
        let out = one(&template, set_op(setting.name(), &other));
        assert_eq!(
            out.lines().count(),
            template.lines().count(),
            "{} 在模板里没有示例行，设置时只好新添一行：\n{out}",
            setting.name()
        );
        let changed: Vec<(&str, &str)> = out
            .lines()
            .zip(template.lines())
            .filter(|(new, old)| new != old)
            .collect();
        assert_eq!(changed.len(), 1, "{}: {changed:?}", setting.name());
        let (new, old) = changed[0];
        // 行尾的说明跟着留下
        if let Some(at) = old.find("   # ") {
            assert!(new.ends_with(&old[at..]), "{new:?} 丢了 {old:?} 的说明");
        }
        // 取消后又变回注释，文件和原来一个字不差也不要求，但必须读得通
        let back = one(&out, Op::unset(setting.name()));
        assert!(cfg(&back).problems.is_empty(), "{back}");
        assert_eq!(setting.current(&cfg(&back)), setting.default_value());
    }
}

// ---------- 按键 ----------

#[test]
fn a_new_binding_goes_under_the_keys_header_and_works() {
    let template = keymap::template();
    let out = one(&template, set_op("keys.ctrl+g", "grayscale"));
    let (keymap, problems) = Keymap::from_config(&cfg(&out));
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(keymap.command_of("Ctrl+G").unwrap(), "grayscale");
    assert!(
        out.contains("[keys]\n\"ctrl+g\" = \"grayscale\"\n"),
        "{out}"
    );
    // 命令名写成别的大小写，文件里存规范的名字
    let out = one(&out, set_op("keys.F7", "Sepia"));
    assert!(out.contains("\"F7\" = \"sepia\""), "{out}");
}

#[test]
fn rebinding_a_default_uncomments_its_example_and_cancelling_writes_an_empty_command() {
    let template = keymap::template();
    let out = one(&template, set_op("keys.Q", ""));
    assert!(out.contains("\n\"Q\" = \"\"\n"), "{out}");
    assert!(!out.contains("# \"Q\" = \"exit\""), "{out}");
    assert_eq!(out.lines().count(), template.lines().count());
    let (keymap, problems) = Keymap::from_config(&cfg(&out));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(keymap.command_of("Q").unwrap(), "");

    let out = one(&template, set_op("keys.Space", "prev"));
    assert_eq!(
        Keymap::from_config(&cfg(&out))
            .0
            .command_of("Space")
            .unwrap(),
        "prev"
    );
}

#[test]
fn the_same_trigger_written_differently_is_one_binding() {
    let text = "[keys]\n\"Ctrl+S\" = \"open\"\n\"X\" = \"next\"\n";
    let out = one(text, set_op("keys.ctrl+s", "save"));
    assert_eq!(out, "[keys]\n\"Ctrl+S\" = \"save\"\n\"X\" = \"next\"\n");
    let out = one(&out, Op::unset("keys.CTRL+S"));
    assert_eq!(out, "[keys]\n# \"Ctrl+S\" = \"save\"\n\"X\" = \"next\"\n");
    // Mod 与它在本机上的写法也是同一个
    let primary = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let text = "[keys]\n\"Mod+O\" = \"info\"\n";
    let out = one(text, set_op(&format!("keys.{primary}+O"), "exif"));
    assert_eq!(out, "[keys]\n\"Mod+O\" = \"exif\"\n");
}

#[test]
fn the_preset_is_written_read_and_unset_like_a_setting() {
    // 写进去：不占绑定的位置（key 不带引号），读回来生效
    let out = one("", set_op("keys.preset", "general"));
    assert!(out.contains("preset = "), "{out}");
    let parsed = cfg(&out);
    assert_eq!(parsed.keys_preset.as_deref(), Some("general"));
    let (keymap, problems) = Keymap::from_config(&parsed);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(keymap.preset(), crate::keymap::Preset::General);
    assert_eq!(
        keymap.drag(crate::keymap::Button::Left),
        crate::keymap::DragRole::Pan
    );

    // 写错名字：不改文件，说明应该写什么
    let why = failure("", set_op("keys.preset", "modern"));
    assert!(why.contains("vieas") && why.contains("general"), "{why}");

    // get 读现在的；没写就读出 vieas
    assert_eq!(get(&parsed, "keys.preset").unwrap(), "general");
    assert_eq!(get(&cfg(""), "keys.preset").unwrap(), "vieas");

    // unset 摘掉这一行：回到 vieas 的底表
    let out2 = one(&out, Op::unset("keys.preset"));
    let parsed2 = cfg(&out2);
    assert_eq!(parsed2.keys_preset, None);
    assert_eq!(
        Keymap::from_config(&parsed2).0.preset(),
        crate::keymap::Preset::Vieas
    );
}

#[test]
fn the_preset_line_and_bindings_live_in_the_same_table() {
    // 预设与用户绑定同写在一节里：底表换成 general，用户行照样压过它
    let text = "[keys]
preset = \"general\"
\"mouse:left-drag\" = \"move-window\"
";
    let (keymap, problems) = Keymap::from_config(&cfg(text));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(keymap.preset(), crate::keymap::Preset::General);
    // 用户行压过 general 底表的 pan
    assert_eq!(
        keymap.drag(crate::keymap::Button::Left),
        crate::keymap::DragRole::MoveWindow
    );
    // 没写过的跟随 general 底表：双击是全屏不是 escape
    assert_eq!(
        keymap.command_of("mouse:left-double").unwrap(),
        "fullscreen"
    );
}

#[test]
fn drag_roles_are_set_like_any_other_binding() {
    let out = one("", set_op("keys.mouse:left-drag", "pan"));
    let (keymap, problems) = Keymap::from_config(&cfg(&out));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(keymap.command_of("mouse:left-drag").unwrap(), "pan");
    assert!(failure("", set_op("keys.mouse:left-drag", "next")).contains("move-window"));
}

#[test]
fn bad_bindings_are_refused_before_anything_is_written() {
    let why = failure("", set_op("keys.Ctrl+S", "no-such-command"));
    assert!(why.contains("no-such-command"), "{why}");
    let why = failure("", set_op("keys.Banana", "next"));
    assert!(why.contains("Banana"), "{why}");
    let why = failure("", set_op("keys.Hyper+S", "save"));
    assert!(why.contains("Hyper"), "{why}");
}

// ---------- 外部工具 ----------

#[test]
fn tools_are_created_edited_and_removed_by_slot() {
    let text = "single_instance = true\n";
    let out = one(text, set_op("tool.1.run", "notepad \"%f\""));
    let tools = cfg(&out).tools;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].run, "notepad \"%f\"");
    // 带双引号的命令行用单引号括起来，原样写
    assert!(out.contains("run = 'notepad \"%f\"'"), "{out}");

    let out = one(&out, set_op("tool.1.name", "记事本"));
    let out = one(&out, set_op("tool.1.key", "Ctrl+E"));
    let out = one(&out, set_op("tool.2.run", "mspaint"));
    let config = cfg(&out);
    assert_eq!(config.problems, Vec::<String>::new());
    assert_eq!(config.tools[0].name, "记事本");
    assert_eq!(config.tools[0].key.as_deref(), Some("Ctrl+E"));
    assert_eq!(config.tools[1].name, "mspaint");
    let (keymap, _) = Keymap::from_config(&config);
    assert_eq!(keymap.command_of("Ctrl+E").unwrap(), "tool1");

    // 改第 2 个的命令行，第 1 个不受影响
    let out = one(&out, set_op("tool.2.run", "gimp \"%f\""));
    let config = cfg(&out);
    assert_eq!(config.tools[1].run, "gimp \"%f\"");
    assert_eq!(config.tools[0].run, "notepad \"%f\"");

    // 取消 key；key 设成空也是取消
    let out = one(&out, Op::unset("tool.1.key"));
    assert_eq!(cfg(&out).tools[0].key, None);
    let out = one(&out, set_op("tool.1.key", "F9"));
    assert_eq!(cfg(&out).tools[0].key.as_deref(), Some("F9"));
    let out = one(&out, set_op("tool.1.key", ""));
    assert_eq!(cfg(&out).tools[0].key, None);

    // 删掉第 1 个，原来的第 2 个顶上来
    let out = one(&out, Op::unset("tool.1"));
    let config = cfg(&out);
    assert_eq!(config.tools.len(), 1);
    assert_eq!(config.tools[0].run, "gimp \"%f\"");
    assert!(out.starts_with("single_instance = true\n"), "{out}");
}

#[test]
fn a_tool_slot_must_exist_before_it_is_edited_and_run_is_required() {
    let why = failure("", set_op("tool.1.name", "x"));
    assert!(why.contains("tool.1.run"), "{why}");
    let text = one("", set_op("tool.1.run", "a"));
    let why = failure(&text, set_op("tool.3.run", "c"));
    assert!(why.contains("tool.2"), "{why}");
    assert!(failure(&text, set_op("tool.1.run", "  ")).contains("run"));
    assert!(failure(&text, Op::unset("tool.1.run")).contains("unset tool.N"));
    assert!(failure(&text, Op::unset("tool.2")).contains("不存在"));
    assert!(failure(&text, set_op("tool.1.key", "Hyper+E")).contains("Hyper"));
    assert!(failure(&text, set_op("tool.1", "x")).contains("整个外部工具"));
}

#[test]
fn no_more_than_eight_tools() {
    let mut text = String::new();
    for n in 1..=MAX_TOOLS {
        text = one(&text, set_op(&format!("tool.{n}.run"), &format!("prog{n}")));
    }
    assert_eq!(cfg(&text).tools.len(), MAX_TOOLS);
    let why = failure(&text, set_op(&format!("tool.{}.run", MAX_TOOLS + 1), "x"));
    assert!(why.contains(&MAX_TOOLS.to_string()), "{why}");
}

// ---------- 把关 ----------

#[test]
fn a_file_that_already_has_problems_can_still_be_edited() {
    let text = "nonsense\nsingle_instance = false\n[keys]\n\"X\" = \"nope\"\n";
    let before = cfg(text);
    assert!(!before.problems.is_empty());
    let out = one(text, set_op("single_instance", "true"));
    assert!(cfg(&out).single_instance);
    // 原来的毛病原样还在，没有因为改动多出新的
    assert_eq!(cfg(&out).problems.len(), before.problems.len());
}

#[test]
fn only_new_problems_count_and_line_numbers_do_not_matter() {
    let same = |a: &[&str], b: &[&str]| {
        let a: Vec<String> = a.iter().map(|s| s.to_string()).collect();
        let b: Vec<String> = b.iter().map(|s| s.to_string()).collect();
        new_problem(&a, &b)
    };
    assert_eq!(same(&["第 3 行：甲"], &["第 4 行：甲"]), None);
    assert_eq!(
        same(&["第 3 行：甲", "第 5 行：甲"], &["第 9 行：甲"]),
        None
    );
    assert_eq!(
        same(&["第 3 行：甲"], &["第 4 行：甲", "第 9 行：乙"]).as_deref(),
        Some("第 9 行：乙")
    );
    assert_eq!(
        same(&["第 3 行：甲"], &["第 4 行：甲", "第 6 行：甲"]).as_deref(),
        Some("第 6 行：甲")
    );
    assert_eq!(same(&[], &["读不了文件"]).as_deref(), Some("读不了文件"));
}

#[test]
fn several_ops_are_all_or_nothing() {
    let text = "single_instance = true\n";
    let ops = [
        set_op("view.background", "#000"),
        set_op("slideshow.interval", "0"),
    ];
    assert!(apply(text, &ops).is_err());
    let ops = [
        set_op("view.background", "#000"),
        set_op("slideshow.loop", "false"),
    ];
    let out = apply(text, &ops).unwrap();
    assert_eq!(cfg(&out).background, Some(0xFF00_0000));
    assert_eq!(cfg(&out).slideshow_loop, Some(false));
}

// ---------- 文件 ----------

#[test]
fn the_first_set_creates_the_documented_file_and_later_ones_keep_the_users_comments() {
    let dir = temp_dir("file");
    let path = dir.join("sub").join("config.toml");
    apply_to_file(&path, &[set_op("view.background", "#202020")]).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# pikna 的配置文件"), "{text}");
    assert!(
        text.contains("background = \"#202020\"   # 画布底色"),
        "{text}"
    );
    assert_eq!(cfg(&text).background, Some(0xFF20_2020));
    assert!(cfg(&text).problems.is_empty());

    // 用户在文件里加了自己的注释，之后的改动不能冲掉
    let mine = format!("# 这是我加的\n{text}\n# 末尾的话\n");
    fs::write(&path, &mine).unwrap();
    apply_to_file(&path, &[set_op("single_instance", "true")]).unwrap();
    let after = fs::read_to_string(&path).unwrap();
    assert!(after.starts_with("# 这是我加的\n"));
    assert!(after.ends_with("# 末尾的话\n"));
    assert_eq!(
        after,
        mine.replace("# single_instance = true", "single_instance = true")
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nothing_is_written_when_nothing_changes_or_when_a_step_fails() {
    let dir = temp_dir("noop");
    let path = dir.join("config.toml");
    apply_to_file(&path, &[Op::unset("view.pan_step")]).unwrap();
    assert!(!path.exists(), "没有实际改动，不该建文件");

    fs::write(&path, "single_instance = true\n").unwrap();
    let ops = [
        set_op("view.zoom_step", "20"),
        set_op("view.background", "不是颜色"),
    ];
    assert!(apply_to_file(&path, &ops).is_err());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "single_instance = true\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_is_not_utf8_is_left_alone() {
    let dir = temp_dir("utf8");
    let path = dir.join("config.toml");
    let bytes = b"# \xff\xfe\nsingle_instance = false\n";
    fs::write(&path, bytes).unwrap();
    let why = apply_to_file(&path, &[set_op("single_instance", "true")]).unwrap_err();
    assert!(why.contains("UTF-8"), "{why}");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let _ = fs::remove_dir_all(&dir);
}

// ---------- 看 ----------

#[test]
fn get_and_list_show_what_is_in_effect() {
    let text = "single_instance = true\n[view]\nbackground = \"#202020\"\n\
                [slideshow]\ninterval = 2.5\n\
                [keys]\n\"G\" = \"grayscale\"\n\"Q\" = \"\"\n\
                [[tool]]\nname = \"画图\"\nrun = \"mspaint\"\nkey = \"Ctrl+E\"\n";
    let config = cfg(text);
    assert_eq!(get(&config, "single_instance").unwrap(), "true");
    assert_eq!(get(&config, "view.background").unwrap(), "#202020");
    assert_eq!(get(&config, "view.zoom_step").unwrap(), "10");
    assert_eq!(get(&config, "slideshow.interval").unwrap(), "2.5");
    assert_eq!(get(&config, "slideshow.loop").unwrap(), "true");
    assert_eq!(get(&config, "keys.G").unwrap(), "grayscale");
    assert_eq!(
        get(&config, "keys.Space").unwrap(),
        "next",
        "默认的绑定也看得到"
    );
    assert_eq!(get(&config, "keys.Q").unwrap(), "");
    assert_eq!(get(&config, "tool.1.name").unwrap(), "画图");
    assert_eq!(get(&config, "tool.1.key").unwrap(), "Ctrl+E");
    assert!(get(&config, "tool.2.run").is_err());
    assert!(get(&config, "tool.1").is_err());

    let listing = list(&config);
    for setting in Setting::ALL {
        assert!(listing.contains(setting.name()), "{listing}");
    }
    assert!(listing.contains("view.background"), "{listing}");
    assert!(
        listing.contains("#202020") && listing.contains("（默认 #1b1b1b）"),
        "{listing}"
    );
    assert!(listing.contains("keys.G"), "{listing}");
    assert!(listing.contains("tool.1.run   mspaint"), "{listing}");
    // 没改过的设置不带“默认”的注解
    let plain = list(&Config::default());
    assert!(!plain.contains("默认 "), "{plain}");
    assert!(
        !plain.contains("你写的按键") && !plain.contains("tool."),
        "{plain}"
    );
}

#[test]
fn only_choice_settings_have_choices_and_each_choice_reads_back_as_itself() {
    for setting in Setting::ALL {
        let choices = setting.choices();
        if setting.kind() != Kind::Choice {
            assert!(
                choices.is_empty(),
                "{} 不是选项类设置，不该有选项",
                setting.name()
            );
            continue;
        }
        assert!(
            choices.len() >= 2,
            "{} 至少要有两个选项才算“选”",
            setting.name()
        );
        for (k, choice) in choices.iter().enumerate() {
            // 窗口里选一下，文件里存的就是这个写法：写进去读出来要还是它自己
            assert_eq!(
                setting.parse(choice.key).unwrap(),
                Value::Str(choice.key.to_string()),
                "{}：{}",
                setting.name(),
                choice.key
            );
            assert!(
                !choice.label.is_empty() && !choice.about.is_empty(),
                "{}：{} 缺名字或说明",
                setting.name(),
                choice.key
            );
            // 写法与名字各不相同，选项才分得开
            for other in &choices[k + 1..] {
                assert_ne!(choice.key, other.key, "{}", setting.name());
                assert_ne!(choice.label, other.label, "{}", setting.name());
            }
        }
        let default = setting.default_value();
        assert!(
            choices
                .iter()
                .any(|choice| Value::Str(choice.key.to_string()) == default),
            "{} 的默认值 {default:?} 不在选项里",
            setting.name()
        );
        // 不在选项里的写法照旧被拒绝
        assert!(setting.parse("没有这一项").is_err(), "{}", setting.name());
    }
}

#[test]
fn every_setting_round_trips_through_set_and_get() {
    for setting in Setting::ALL {
        let raw = match setting.kind() {
            Kind::Bool => "false".to_string(),
            Kind::Color => "#0a0b0c".to_string(),
            Kind::Seconds => "12.5".to_string(),
            Kind::Whole => another_whole(setting).to_string(),
            Kind::Text | Kind::Choice | Kind::Theme => another_text(setting).to_string(),
        };
        let out = one("", set_op(setting.name(), &raw));
        let config = cfg(&out);
        assert_eq!(config.problems, Vec::<String>::new(), "{out}");
        let shown = get(&config, setting.name()).unwrap();
        assert_eq!(shown, raw, "{}", setting.name());
        assert_eq!(setting.parse(&shown).unwrap(), setting.current(&config));
    }
}

// ---------- 英文 ----------

#[test]
fn every_setting_reads_in_english_without_chinese_left_over() {
    with_lang(Lang::En, || {
        for setting in Setting::ALL {
            for text in [setting.group().tr(), setting.label(), setting.about()] {
                assert!(!has_cjk(text), "{}：{text}", setting.name());
            }
        }
        let listed = list(&cfg(
            "[window]\non_top = true\n[keys]\n\"Q\" = \"\"\n[[tool]]\nrun = \"x\"\n",
        ));
        let left: Vec<&str> = listed.lines().filter(|l| has_cjk(l)).collect();
        assert!(left.is_empty(), "{left:#?}");
        assert!(listed.contains("(default "), "{listed}");
        assert!(listed.contains("External tools:"), "{listed}");
    });
}

#[test]
fn every_way_a_set_or_get_can_fail_is_explained_in_english_too() {
    with_lang(Lang::En, || {
        let ops = [
            set_op("nope", "1"),
            set_op("window.on_top", "maybe"),
            set_op("window.corner_reach", "x"),
            set_op("window.corner_reach", "999"),
            set_op("view.background", "red"),
            set_op("slideshow.interval", "x"),
            set_op("slideshow.interval", "99999"),
            set_op("view.open_zoom", "huge"),
            set_op("view.pick_format", "x"),
            set_op("files.rename_ext", "x"),
            set_op("ocr.engine", "x"),
            set_op("ui.language", "fr"),
            set_op("keys.", "next"),
            set_op("keys.Banana", "next"),
            set_op("keys.X", "nope"),
            set_op("tool.0.run", "x"),
            set_op("tool.9.run", "x"),
            set_op("tool.x.run", "x"),
            set_op("tool.1.colour", "x"),
            set_op("tool.1.run", ""),
            set_op("tool.2.name", "x"),
            set_op("tool.1", "x"),
            Op::unset("tool.1.run"),
            Op::unset("tool.5"),
            Op::unset("nope"),
        ];
        let mut seen = 0;
        for op in ops {
            if let Err(why) = apply("", &[op]) {
                seen += 1;
                assert!(!has_cjk(&why), "{why}");
            }
        }
        assert!(seen >= 20, "{seen}");
        let config = Config::default();
        for name in ["nope", "tool.1", "tool.1.name", "on_top", "keys."] {
            let why = get(&config, name).unwrap_err();
            assert!(!has_cjk(&why), "{why}");
        }
        // 只写了设置名的最后一段：猜它是哪一个
        let why = get(&config, "on_top").unwrap_err();
        assert!(why.contains(", did you mean window.on_top? ("), "{why}");
    });
}
