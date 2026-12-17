use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::ui::theme::{Catalog, Polarity, LIGHT};

// ---------- 读配置 ----------

#[test]
fn an_empty_config_is_the_default() {
    assert_eq!(Config::parse(""), Config::default());
    assert_eq!(Config::parse("# 只有注释\n\n"), Config::default());
}

#[test]
fn a_full_config_is_read() {
    let cfg = Config::parse(
        r##"
        single_instance = true

        [view]
        background = "#102030"

        [keys]
        "Ctrl+S" = "save"
        "mouse:left-double" = "exit"
        "Q" = ""

        [[tool]]
        name = "画图"
        run = 'mspaint.exe "%f"'
        key = "Ctrl+E"

        [[tool]]
        run = "gimp %f"
        "##,
    );
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert!(cfg.single_instance);
    assert_eq!(cfg.background, Some(0xFF10_2030));
    let keys: Vec<(&str, &str)> = cfg
        .keys
        .iter()
        .map(|b| (b.trigger.as_str(), b.command.as_str()))
        .collect();
    assert_eq!(
        keys,
        [("Ctrl+S", "save"), ("mouse:left-double", "exit"), ("Q", "")]
    );
    assert_eq!(cfg.tools.len(), 2);
    assert_eq!(cfg.tools[0].name, "画图");
    assert_eq!(cfg.tools[0].run, "mspaint.exe \"%f\"");
    assert_eq!(cfg.tools[0].key.as_deref(), Some("Ctrl+E"));
    assert_eq!(cfg.tools[1].name, "gimp", "没起名就用程序名");
    assert_eq!(cfg.tools[1].key, None);
}

#[test]
fn the_slideshow_settings_are_read_and_checked() {
    let cfg = Config::parse("[slideshow]\ninterval = 5\nloop = false\n");
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.slideshow_interval, Some(Duration::from_secs(5)));
    assert_eq!(cfg.slideshow_loop, Some(false));
    // 不写就是没设（用程序内置的）
    let cfg = Config::parse("[slideshow]\n");
    assert_eq!((cfg.slideshow_interval, cfg.slideshow_loop), (None, None));
    // 小数与两端的边界值都行
    for (text, want) in [
        ("0.5", Duration::from_millis(500)),
        ("2.5", Duration::from_millis(2500)),
        ("3600", Duration::from_secs(3600)),
    ] {
        let cfg = Config::parse(&format!("[slideshow]\ninterval = {text}\n"));
        assert_eq!(cfg.problems, Vec::<String>::new(), "{text}");
        assert_eq!(cfg.slideshow_interval, Some(want), "{text}");
    }
}

#[test]
fn bad_slideshow_settings_are_reported_and_ignored() {
    // 太短、太长、不是数字、写错类型、不认识的设置：各记一条带行号的问题，都不生效
    for (line, word) in [
        ("interval = 0.1", "0.5"),
        ("interval = 7200", "3600"),
        ("interval = \"3\"", "秒数"),
        ("loop = 1", "true 或 false"),
        ("speed = 2", "speed"),
    ] {
        let cfg = Config::parse(&format!("[slideshow]\n{line}\n"));
        assert_eq!(cfg.slideshow_interval, None, "{line}");
        assert_eq!(cfg.slideshow_loop, None, "{line}");
        assert_eq!(cfg.problems.len(), 1, "{line}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 2 行"),
            "{}",
            cfg.problems[0]
        );
        assert!(cfg.problems[0].contains(word), "{}", cfg.problems[0]);
    }
    // 一行有问题不牵连别的行
    let cfg = Config::parse("[slideshow]\ninterval = 0.1\nloop = false\n");
    assert_eq!(cfg.slideshow_interval, None);
    assert_eq!(cfg.slideshow_loop, Some(false));
    assert_eq!(cfg.problems.len(), 1);
    // 方括号写成两层
    let cfg = Config::parse("[[slideshow]]\n");
    assert_eq!(cfg.problems.len(), 1);
    assert!(cfg.problems[0].contains("[slideshow]"));
}

#[test]
fn the_window_ui_browse_and_cache_settings_are_read() {
    let cfg = Config::parse(
        "[window]\non_top = true\ncorner_zoom = false\n\
         [ui]\nfont_size = 18\ntoolbar = false\nnavigator = false\n\
         [view]\nzoom_step = 25\nopen_zoom = \"fit\"\n\
         [browse]\nwrap = false\npreload = false\n\
         [cache]\nsize = 2048\n",
    );
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.on_top, Some(true));
    assert_eq!(cfg.corner_zoom, Some(false));
    assert_eq!(cfg.font_size, Some(18));
    assert_eq!((cfg.toolbar, cfg.navigator), (Some(false), Some(false)));
    assert_eq!(cfg.zoom_step, Some(25));
    assert_eq!(cfg.open_zoom, Some(OpenZoom::Fit));
    assert_eq!(cfg.wrap, Some(false));
    assert_eq!(cfg.preload, Some(false));
    assert_eq!(cfg.cache_mb, Some(2048));
    // 不写就是没设（用程序内置的）
    let cfg = Config::parse("[window]\n[ui]\n[browse]\n[cache]\n");
    assert_eq!(cfg, Config::default());
    // 范围的两端都行
    for (table, key, ok) in [
        ("ui", "font_size", [10, 24]),
        ("view", "zoom_step", [2, 50]),
        ("cache", "size", [64, 16384]),
    ] {
        for n in ok {
            let cfg = Config::parse(&format!("[{table}]\n{key} = {n}\n"));
            assert_eq!(cfg.problems, Vec::<String>::new(), "{table}.{key} = {n}");
        }
    }
}

#[test]
fn the_interface_language_is_read_and_a_wrong_one_is_reported_not_guessed() {
    for (text, want) in [
        ("auto", Pref::Auto),
        ("zh", Pref::Fixed(Lang::Zh)),
        ("zh-CN", Pref::Fixed(Lang::Zh)),
        ("en", Pref::Fixed(Lang::En)),
        ("en_US", Pref::Fixed(Lang::En)),
    ] {
        let cfg = Config::parse(&format!("[ui]\nlanguage = \"{text}\"\n"));
        assert_eq!(cfg.problems, Vec::<String>::new(), "{text}");
        assert_eq!(cfg.language, Some(want), "{text}");
    }
    // Unset means automatic (the environment, then the system outside tests).
    assert_eq!(Config::parse("[ui]\n").language, None);
    // 没有这种界面：带行号记一条，不生效，也不猜成别的语言
    for line in ["language = \"fr\"", "language = \"\"", "language = 3"] {
        let cfg = Config::parse(&format!("[ui]\n{line}\n"));
        assert_eq!(cfg.language, None, "{line} 不该生效");
        assert_eq!(cfg.problems.len(), 1, "{line}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 2 行"),
            "{}",
            cfg.problems[0]
        );
    }
    let cfg = Config::parse("[ui]\nlanguage = \"fr\"\n");
    assert!(
        cfg.problems[0].contains("“fr”") && cfg.problems[0].contains("auto、zh 或 en"),
        "{}",
        cfg.problems[0]
    );
}

#[test]
fn the_interface_theme_is_read_and_a_wrong_one_is_reported_not_guessed() {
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
        let cfg = Config::parse(&format!("[ui]\ntheme = \"{text}\"\n"));
        assert_eq!(cfg.problems, Vec::<String>::new(), "{text}");
        assert_eq!(cfg.theme.as_deref(), Some(text), "{text}");
    }
    // 不写就是没设（跟随系统）
    assert_eq!(Config::parse("[ui]\n").theme, None);
    // 没有这套主题：带行号记一条，不生效，也不猜成别的主题
    for line in ["theme = \"sepia\"", "theme = \"\"", "theme = 3"] {
        let cfg = Config::parse(&format!("[ui]\n{line}\n"));
        assert_eq!(cfg.theme, None, "{line} 不该生效");
        assert_eq!(cfg.problems.len(), 1, "{line}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 2 行"),
            "{}",
            cfg.problems[0]
        );
    }
    let cfg = Config::parse("[ui]\ntheme = \"sepia\"\n");
    assert!(
        cfg.problems[0].contains("“sepia”")
            && [
                "system",
                "dark",
                "light",
                "nord",
                "dracula",
                "solarized-dark",
                "github-light"
            ]
            .iter()
            .all(|name| cfg.problems[0].contains(name)),
        "{}",
        cfg.problems[0]
    );
}

#[test]
fn custom_themes_inherit_a_builtin_base_and_override_only_the_written_colors() {
    let cfg = Config::parse(
        r##"
        [ui]
        theme = "mine"

        [[theme]]
        name = "mine"
        base = "light"
        accent = "#123"
        form_panel_bg = "#11223380"
        text = '#445566'

        [[theme]]
        name = "夜蓝"
        base = "github-dark"
        chrome_bg = "#010203"
        "##,
    );
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.theme.as_deref(), Some("mine"));
    assert_eq!(cfg.themes.len(), 2);

    let mine = &cfg.themes[0];
    assert_eq!(mine.base, "light");
    assert_eq!(mine.entry.id, "mine");
    assert_eq!(mine.entry.label, "mine");
    assert_eq!(mine.entry.polarity, Polarity::Light);
    assert!(mine.entry.custom);
    assert_eq!(mine.entry.theme.accent, 0xFF11_2233);
    assert_eq!(mine.entry.theme.form.panel_bg, 0x8011_2233);
    assert_eq!(mine.entry.theme.text, 0xFF44_5566);
    assert_eq!(mine.entry.theme.muted, LIGHT.muted, "没写的颜色继承 base");

    let night = &cfg.themes[1];
    let github_dock_bg = Catalog::builtins()
        .entries()
        .iter()
        .find(|entry| entry.id == "github-dark")
        .expect("内置 GitHub Dark")
        .theme
        .form
        .dock_bg;
    assert_eq!(night.base, "github-dark");
    assert_eq!(night.entry.id, "夜蓝");
    assert_eq!(night.entry.polarity, Polarity::Dark);
    assert_eq!(night.entry.theme.chrome_bg, 0xFF01_0203);
    assert_eq!(night.entry.theme.form.dock_bg, github_dock_bg);

    let catalog = cfg.theme_catalog();
    assert_eq!(catalog.entries().len(), 14);
    assert_eq!(catalog.entries()[12].id, "mine");
    assert_eq!(catalog.entries()[13].id, "夜蓝");
    assert_eq!(
        catalog.resolve(Some("mine"), crate::ui::theme::SystemTheme::Dark),
        mine.entry.theme
    );
}

#[test]
fn incomplete_or_conflicting_custom_themes_are_left_out_and_reported() {
    for (text, word) in [
        ("[[theme]]\nbase = \"light\"\n", "缺少 name"),
        ("[[theme]]\nname = \"mine\"\n", "缺少 base"),
        ("[[theme]]\nname = \"  \"\nbase = \"light\"\n", "不能是空的"),
        (
            "[[theme]]\nname = \"system\"\nbase = \"light\"\n",
            "不能叫 system",
        ),
        (
            "[[theme]]\nname = \"dark\"\nbase = \"light\"\n",
            "与内置主题重名",
        ),
        (
            "[[theme]]\nname = \"mine\"\nbase = \"sepia\"\n",
            "不是内置主题",
        ),
    ] {
        let cfg = Config::parse(text);
        assert_eq!(cfg.themes.len(), 0, "{text} 不该生成主题");
        assert_eq!(cfg.problems.len(), 1, "{text}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 1 行"),
            "{}",
            cfg.problems[0]
        );
        assert!(cfg.problems[0].contains(word), "{}", cfg.problems[0]);
    }

    // name/base 的类型错了：问题指在那一条配置行，不是整张表的表头
    for (text, line) in [
        ("[[theme]]\nname = 3\nbase = \"light\"\n", 2),
        ("[[theme]]\nname = \"mine\"\nbase = 3\n", 3),
    ] {
        let cfg = Config::parse(text);
        assert_eq!(cfg.themes.len(), 0);
        assert_eq!(cfg.problems.len(), 1, "{:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with(&format!("第 {line} 行")),
            "{}",
            cfg.problems[0]
        );
        assert!(cfg.problems[0].contains("字符串"), "{}", cfg.problems[0]);
    }

    let cfg = Config::parse(
        "[[theme]]\nname = \"mine\"\nbase = \"light\"\n\
         [[theme]]\nname = \"mine\"\nbase = \"dark\"\n",
    );
    assert_eq!(cfg.themes.len(), 1, "前一个有效的保留，后一个重名的忽略");
    assert_eq!(cfg.themes[0].base, "light");
    assert_eq!(cfg.problems.len(), 1, "{:?}", cfg.problems);
    assert!(cfg.problems[0].contains("重名"), "{}", cfg.problems[0]);

    // base 只能是内置主题：第一版不许自定义主题互相继承
    let cfg = Config::parse(
        "[[theme]]\nname = \"mine\"\nbase = \"light\"\n\
         [[theme]]\nname = \"copy\"\nbase = \"mine\"\n",
    );
    assert_eq!(cfg.themes.len(), 1);
    assert_eq!(cfg.problems.len(), 1);
    assert!(
        cfg.problems[0].contains("不是内置主题"),
        "{}",
        cfg.problems[0]
    );

    // 自定义主题要写成 [[theme]]；单层 [theme] 不猜成一张主题
    let cfg = Config::parse("[theme]\nname = \"mine\"\nbase = \"light\"\n");
    assert_eq!(cfg.themes.len(), 0);
    assert!(
        cfg.problems.iter().any(|p| p.contains("[[theme]]")),
        "{:?}",
        cfg.problems
    );
}

#[test]
fn bad_custom_theme_color_lines_are_reported_without_dropping_the_theme() {
    let cfg = Config::parse(
        "[[theme]]\nname = \"mine\"\nbase = \"light\"\n\
         bogus = \"#123456\"\naccent = \"red\"\ntext = 3\nchrome_bg = \"#010203\"\n",
    );
    assert_eq!(cfg.themes.len(), 1, "坏的颜色行只跳过那一行");
    let theme = cfg.themes[0].entry.theme;
    assert_eq!(theme.chrome_bg, 0xFF01_0203);
    assert_eq!(theme.accent, LIGHT.accent);
    assert_eq!(theme.text, LIGHT.text);
    assert_eq!(cfg.problems.len(), 3, "{:?}", cfg.problems);
    assert!(
        cfg.problems[0].starts_with("第 4 行"),
        "{}",
        cfg.problems[0]
    );
    assert!(cfg.problems[0].contains("不认识"), "{}", cfg.problems[0]);
    assert!(
        cfg.problems[1].starts_with("第 5 行"),
        "{}",
        cfg.problems[1]
    );
    assert!(
        cfg.problems[1].contains("不是主题颜色"),
        "{}",
        cfg.problems[1]
    );
    assert!(
        cfg.problems[2].starts_with("第 6 行"),
        "{}",
        cfg.problems[2]
    );
    assert!(
        cfg.problems[2].contains("颜色字符串"),
        "{}",
        cfg.problems[2]
    );
}

#[test]
fn ui_theme_accepts_custom_names_wherever_the_tables_are_and_reports_missing_ones() {
    // `[ui]` 写在 `[[theme]]` 前面也能选中它：先把整份文件里的自定义主题读完再校验
    let cfg =
        Config::parse("[ui]\ntheme = \"mine\"\n[[theme]]\nname = \"mine\"\nbase = \"light\"\n");
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.theme.as_deref(), Some("mine"));

    // 大小写要完全一样；提示里除了内置主题也列出现在有效的自定义主题
    let cfg =
        Config::parse("[[theme]]\nname = \"mine\"\nbase = \"light\"\n[ui]\ntheme = \"MINE\"\n");
    assert_eq!(cfg.theme, None);
    assert_eq!(cfg.problems.len(), 1, "{:?}", cfg.problems);
    assert!(cfg.problems[0].contains("“MINE”"), "{}", cfg.problems[0]);
    assert!(cfg.problems[0].contains("mine"), "{}", cfg.problems[0]);
    assert!(
        cfg.problems[0].contains("github-light"),
        "{}",
        cfg.problems[0]
    );

    // 选中的自定义主题本身无效，等于它不存在：按行报告，运行时仍会退回 system
    let cfg =
        Config::parse("[[theme]]\nname = \"mine\"\nbase = \"sepia\"\n[ui]\ntheme = \"mine\"\n");
    assert_eq!(cfg.themes.len(), 0);
    assert_eq!(cfg.theme, None);
    assert_eq!(cfg.problems.len(), 2, "{:?}", cfg.problems);
}

#[test]
fn rereading_the_config_switches_the_interface_language_and_dropping_the_line_switches_back() {
    let dir = TempDir::new("lang");
    fs::write(&dir.paths().config, "[ui]\nlanguage = \"en\"\n").unwrap();
    let mut settings = Settings::open(Some(dir.paths()));
    assert_eq!(settings.config.language, Some(Pref::Fixed(Lang::En)));
    // `open` 只读不改语言：它是测试与别处共用的；改语言的是 `load` 与重新读
    assert_eq!(i18n::lang(), Lang::Zh);
    settings.reread_config();
    assert_eq!(i18n::lang(), Lang::En);
    // 文件里去掉这一行：回到“自动”，测试里自动就是中文
    fs::write(&dir.paths().config, "[ui]\n").unwrap();
    settings.reread_config();
    assert_eq!(settings.config.language, None);
    assert_eq!(i18n::lang(), Lang::Zh);
}

#[test]
fn the_default_app_formats_are_read_checked_and_kept_in_their_plain_spelling() {
    let cfg = Config::parse("[default_app]\nformats = \"photos,  HEIC; -gif\"\n");
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.default_formats.as_deref(), Some("photos HEIC -gif"));
    assert_eq!(Config::parse("[default_app]\n"), Config::default());
    // 读不懂的：带行号记一条，不生效
    for (line, word) in [
        ("formats = \"xyzzy\"", "不认识“xyzzy”"),
        ("formats = \"\"", "还没有选格式"),
        ("formats = \"pdf\"", "不会被设成默认"),
        ("formats = \"gif -gif\"", "一种格式也不剩"),
        ("formats = 3", "字符串"),
        ("format = \"png\"", "format"),
    ] {
        let cfg = Config::parse(&format!("[default_app]\n{line}\n"));
        assert_eq!(cfg.default_formats, None, "{line} 不该生效");
        assert_eq!(cfg.problems.len(), 1, "{line}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 2 行"),
            "{}",
            cfg.problems[0]
        );
        assert!(cfg.problems[0].contains(word), "{}", cfg.problems[0]);
    }
    let cfg = Config::parse("[[default_app]]\n");
    assert_eq!(cfg.problems.len(), 1);
    assert!(
        cfg.problems[0].contains("[default_app]"),
        "{:?}",
        cfg.problems
    );
}

#[test]
fn the_ocr_table_is_read_and_turned_into_preferences() {
    let cfg = Config::parse(
        "[ocr]\nengine = \"System\"\nlanguages = \"zh_CN, en\"\ntesseract = \"C:\\\\Tools\\\\tesseract.exe\"\n",
    );
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.ocr_engine, Some(Engine::System));
    assert_eq!(
        cfg.ocr_languages,
        Some(vec!["zh-Hans".to_string(), "en".to_string()])
    );
    assert_eq!(
        cfg.ocr_tesseract,
        Some(PathBuf::from("C:\\Tools\\tesseract.exe"))
    );
    assert_eq!(
        cfg.ocr_prefs(),
        crate::ocr::Prefs {
            engine: Engine::System,
            languages: vec!["zh-Hans".to_string(), "en".to_string()],
            tesseract: Some(PathBuf::from("C:\\Tools\\tesseract.exe")),
        }
    );
    // 什么也没写：自动、系统语言、自己找
    assert_eq!(Config::parse("[ocr]\n"), Config::default());
    assert_eq!(Config::default().ocr_prefs(), crate::ocr::Prefs::default());
    // 空的 tesseract 位置就是“自己找”
    assert_eq!(
        Config::parse("[ocr]\ntesseract = \"  \"\n").ocr_tesseract,
        None
    );
}

#[test]
fn bad_ocr_settings_are_reported_with_their_line_and_ignored() {
    for (line, word) in [
        ("engine = \"bing\"", "不是识别引擎"),
        ("engine = 1", "字符串"),
        ("languages = \"en, 火星语\"", "火星语"),
        ("languages = true", "字符串"),
        ("tesseract = 7", "字符串"),
        ("engines = \"auto\"", "engines"),
    ] {
        let cfg = Config::parse(&format!("[ocr]\n{line}\n"));
        assert_eq!(
            cfg.ocr_prefs(),
            crate::ocr::Prefs::default(),
            "{line} 不该生效"
        );
        assert_eq!(cfg.problems.len(), 1, "{line}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 2 行"),
            "{}",
            cfg.problems[0]
        );
        assert!(cfg.problems[0].contains(word), "{}", cfg.problems[0]);
    }
    let cfg = Config::parse("[[ocr]]\n");
    assert_eq!(cfg.problems.len(), 1);
    assert!(cfg.problems[0].contains("[ocr]"), "{:?}", cfg.problems);
}

#[test]
fn bad_whole_number_settings_are_reported_and_ignored() {
    // 过小、过大、小数、写成字符串、写错类型：各记一条带行号的问题，都不生效
    for (table, line, word) in [
        ("ui", "font_size = 9", "10"),
        ("ui", "font_size = 25", "24"),
        ("ui", "font_size = 12.5", "整数"),
        ("ui", "font_size = \"14\"", "整数"),
        ("ui", "toolbar = 0", "true 或 false"),
        ("ui", "navigator = \"off\"", "true 或 false"),
        ("view", "zoom_step = 1", "50"),
        ("cache", "size = 63", "16384"),
        ("browse", "wrap = 1", "true 或 false"),
        ("window", "on_top = \"yes\"", "true 或 false"),
        ("window", "corner_zoom = 1", "true 或 false"),
        ("view", "open_zoom = 100", "字符串"),
        ("view", "open_zoom = \"huge\"", "keep"),
        ("browse", "loop = true", "loop"),
        ("window", "corner_reach = 3", "4～40"),
        ("window", "corner_reach = 41", "4～40"),
        ("window", "corner_reach = 14.5", "整数"),
        ("ui", "toolbar_delay = -1", "0～5000"),
        ("ui", "toolbar_delay = 5001", "0～5000"),
        ("ui", "navigator_delay = \"fast\"", "整数"),
        ("ui", "navigator_delay = 5001", "0～5000"),
        ("ui", "flash_time = 24", "25～400"),
        ("ui", "flash_time = 401", "25～400"),
        ("view", "pan_step = 0", "1～100"),
        ("view", "pan_step = 101", "1～100"),
        ("browse", "preload_max = 0", "1～1024"),
        ("browse", "preload_max = 1025", "1～1024"),
        ("edit", "undo_steps = 0", "1～200"),
        ("edit", "undo_steps = 201", "1～200"),
        ("edit", "undo_memory = 63", "64～16384"),
        ("edit", "undo_memory = 16385", "64～16384"),
        ("edit", "undo = 5", "undo"),
        ("edit", "dock_panels = 1", "true 或 false"),
        ("edit", "status_bar = \"no\"", "true 或 false"),
        ("files", "paste_path = \"yes\"", "true 或 false"),
        ("files", "paste = true", "paste"),
        ("files", "rename_start = 1000000", "0～999999"),
        ("files", "rename_start = -1", "0～999999"),
        ("files", "rename_digits = 0", "1～9"),
        ("files", "rename_digits = 10", "1～9"),
        ("files", "rename_pattern = 5", "字符串"),
        ("files", "rename_pattern = \"a{b}\"", "不认识"),
        ("files", "rename_ext = \"Title\"", "keep"),
        ("files", "rename_ext = 3", "字符串"),
        ("slideshow", "fullscreen = 1", "true 或 false"),
    ] {
        let cfg = Config::parse(&format!("[{table}]\n{line}\n"));
        assert_eq!(
            Config {
                problems: Vec::new(),
                ..cfg.clone()
            },
            Config::default(),
            "{line} 不该生效"
        );
        assert_eq!(cfg.problems.len(), 1, "{line}: {:?}", cfg.problems);
        assert!(
            cfg.problems[0].starts_with("第 2 行"),
            "{}",
            cfg.problems[0]
        );
        assert!(cfg.problems[0].contains(word), "{}", cfg.problems[0]);
    }
    // 方括号写成两层
    for table in ["window", "ui", "browse", "cache", "edit", "files"] {
        let cfg = Config::parse(&format!("[[{table}]]\n"));
        assert_eq!(cfg.problems.len(), 1, "{table}");
        assert!(cfg.problems[0].contains(&format!("[{table}]")), "{table}");
    }
}

#[test]
fn the_tuning_settings_are_read_and_turned_into_working_values() {
    let cfg = Config::parse(
        "[window]\ncorner_reach = 24\n\
         [ui]\ntoolbar_delay = 0\nnavigator_delay = 1500\nflash_time = 250\n\
         [view]\npan_step = 25\n\
         [browse]\npreload_max = 200\n\
         [edit]\nundo_steps = 64\nundo_memory = 2048\ndock_panels = false\nstatus_bar = false\n\
         [files]\npaste_path = false\n\
         [slideshow]\nfullscreen = false\n",
    );
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.paste_path, Some(false));
    assert_eq!(cfg.corner_reach_px(), 24.0);
    assert_eq!(cfg.toolbar_hide_delay(), Duration::ZERO);
    assert_eq!(cfg.navigator_hide_delay(), Duration::from_millis(1500));
    assert_eq!(cfg.flash_scale(), 2.5);
    assert_eq!(cfg.pan_fraction(), 0.25);
    assert_eq!(cfg.preload_max_bytes(), 200 << 20);
    assert_eq!(cfg.undo_limits(), (64, 2048 << 20));
    assert_eq!((cfg.edit_dock, cfg.edit_status), (Some(false), Some(false)));
    assert!(!cfg.slideshow_goes_fullscreen());
    // 一个都不写：就是这些设置出现之前写死的值
    let plain = Config::default();
    assert_eq!(plain.corner_reach_px(), 14.0);
    assert_eq!(plain.toolbar_hide_delay(), Duration::from_millis(500));
    assert_eq!(plain.navigator_hide_delay(), Duration::from_millis(400));
    assert_eq!(plain.flash_scale(), 1.0);
    assert_eq!(plain.pan_fraction(), 0.1);
    assert_eq!(plain.preload_max_bytes(), 48 << 20);
    assert_eq!(plain.undo_limits(), (32, 768 << 20));
    assert_eq!((plain.edit_dock, plain.edit_status), (None, None));
    assert_eq!(plain.paste_path, None);
    assert!(plain.slideshow_goes_fullscreen());
    // 空表什么也不改
    assert_eq!(Config::parse("[edit]\n"), Config::default());
    // 范围的两端都行
    for (table, key, ok) in [
        ("window", "corner_reach", [4, 40]),
        ("ui", "toolbar_delay", [0, 5000]),
        ("ui", "navigator_delay", [0, 5000]),
        ("ui", "flash_time", [25, 400]),
        ("view", "pan_step", [1, 100]),
        ("browse", "preload_max", [1, 1024]),
        ("edit", "undo_steps", [1, 200]),
        ("edit", "undo_memory", [64, 16384]),
    ] {
        for n in ok {
            let cfg = Config::parse(&format!("[{table}]\n{key} = {n}\n"));
            assert_eq!(cfg.problems, Vec::<String>::new(), "{table}.{key} = {n}");
        }
    }
}

#[test]
fn binding_lines_remember_where_they_were_written() {
    let cfg = Config::parse("[keys]\n\"A\" = \"info\"\n\n\"B\" = \"open\"\n");
    let lines: Vec<usize> = cfg.keys.iter().map(|b| b.line).collect();
    assert_eq!(lines, [2, 4]);
}

#[test]
fn colors_accept_short_and_long_hex_only() {
    assert_eq!(parse_color("#1b1b1b"), Some(0xFF1B_1B1B));
    assert_eq!(parse_color("#FFF"), Some(0xFFFF_FFFF));
    assert_eq!(parse_color(" #000 "), Some(0xFF00_0000));
    assert_eq!(parse_color("#12345"), None);
    assert_eq!(parse_color("#1234567"), None);
    assert_eq!(parse_color("123456"), None);
    assert_eq!(parse_color("#ggg"), None);
    assert_eq!(parse_color("#"), None);
    assert_eq!(parse_color(""), None);
}

#[test]
fn problems_come_with_line_numbers_in_file_order_and_the_rest_still_applies() {
    let cfg = Config::parse(
        "single_instance = 1\n\
         nonsense = 1\n\
         [view]\n\
         background = \"red\"\n\
         zoom_step = \"x\"\n\
         size = 3\n\
         [keys]\n\
         \"A\" = 7\n\
         \"B\" = \"info\"\n\
         [mystery]\n\
         x = 1\n",
    );
    // 每条问题都以“第 N 行：”开头，并且按行号排好
    let numbers: Vec<usize> = cfg
        .problems
        .iter()
        .map(|p| {
            let rest = p.strip_prefix("第 ").unwrap_or_else(|| panic!("{p}"));
            rest.split(' ').next().unwrap().parse().unwrap()
        })
        .collect();
    assert_eq!(numbers, [1, 2, 4, 5, 6, 8, 10], "{:#?}", cfg.problems);
    let expect = [
        "true 或 false",
        "nonsense",
        "颜色",
        "整数",
        "size",
        "命令名",
        "mystery",
    ];
    for (problem, word) in cfg.problems.iter().zip(expect) {
        assert!(problem.contains(word), "{problem} 里应有“{word}”");
    }
    // 好的那一条照常生效
    assert_eq!(cfg.keys.len(), 1);
    assert_eq!(cfg.keys[0].trigger, "B");
}

#[test]
fn a_syntax_error_is_reported_with_its_line() {
    let cfg = Config::parse("[keys]\n\"A\" = open\n");
    assert_eq!(cfg.problems.len(), 1);
    assert!(
        cfg.problems[0].starts_with("第 2 行"),
        "{}",
        cfg.problems[0]
    );
}

#[test]
fn a_wrongly_bracketed_table_gets_a_hint() {
    let cfg = Config::parse("[tool]\nrun = \"x\"\n[[keys]]\n[[view]]\n");
    assert_eq!(cfg.problems.len(), 3, "{:?}", cfg.problems);
    assert!(cfg.problems[0].contains("[[tool]]"));
    assert!(cfg.problems[1].contains("[keys]"));
    assert!(cfg.problems[2].contains("[view]"));
}

#[test]
fn a_tool_needs_a_command_and_there_are_at_most_eight() {
    let cfg = Config::parse("[[tool]]\nname = \"没有命令\"\n[[tool]]\nrun = \"  \"\n");
    assert!(cfg.tools.is_empty());
    assert_eq!(cfg.problems.len(), 2);
    assert!(cfg.problems[0].contains("run"));

    let text: String = (1..=10)
        .map(|i| format!("[[tool]]\nrun = \"t{i}\"\n"))
        .collect();
    let cfg = Config::parse(&text);
    assert_eq!(cfg.tools.len(), MAX_TOOLS);
    assert_eq!(cfg.tools.last().unwrap().run, "t8");
    assert_eq!(cfg.problems.len(), 2, "第 9、10 个各记一条");
    assert!(cfg.problems[0].contains("最多"));
}

#[test]
fn only_the_first_of_a_repeated_plain_table_counts() {
    let cfg = Config::parse("[keys]\n\"A\" = \"info\"\n[keys]\n\"B\" = \"open\"\n");
    assert_eq!(cfg.keys.len(), 1);
    assert_eq!(cfg.keys[0].trigger, "A");
    assert_eq!(cfg.problems.len(), 1, "只记一次：写了不止一次");
}

#[test]
fn tools_are_named_after_their_program_when_unnamed() {
    assert_eq!(program_name("gimp %f"), "gimp");
    assert_eq!(
        program_name(r#""C:\Program Files\GIMP 2\bin\gimp-2.10.exe" "%f""#),
        "gimp-2.10"
    );
    assert_eq!(program_name("/usr/bin/eog %f"), "eog");
    assert_eq!(program_name("  mspaint.exe  "), "mspaint");
    assert_eq!(program_name(""), "");
}

// ---------- 找文件 ----------

fn env_of(pairs: &[(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs = pairs.to_vec();
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| OsString::from(v))
    }
}

#[test]
fn an_explicit_directory_wins_over_everything() {
    let paths = Paths::locate_with(
        env_of(&[
            ("PIKNA_CONFIG_DIR", "/x/cfg"),
            ("APPDATA", "/a"),
            ("HOME", "/h"),
        ]),
        None,
    )
    .unwrap();
    assert_eq!(paths.config, PathBuf::from("/x/cfg").join("config.toml"));
    assert_eq!(paths.state, PathBuf::from("/x/cfg").join("state.toml"));
    assert_eq!(paths.instance, PathBuf::from("/x/cfg").join("instance"));
}

#[test]
fn an_empty_variable_counts_as_unset() {
    assert_eq!(
        Paths::locate_with(
            env_of(&[
                ("PIKNA_CONFIG_DIR", ""),
                ("APPDATA", ""),
                ("HOME", ""),
                ("XDG_CONFIG_HOME", "")
            ]),
            None
        ),
        None
    );
}

#[test]
fn the_user_directory_follows_the_platform_convention() {
    let paths = Paths::locate_with(
        env_of(&[
            ("APPDATA", "/appdata"),
            ("HOME", "/home/u"),
            ("XDG_CONFIG_HOME", "/home/u/xdg"),
        ]),
        None,
    )
    .unwrap();
    let dir = paths.config.parent().unwrap().to_path_buf();
    if cfg!(windows) {
        assert_eq!(dir, PathBuf::from("/appdata").join("pikna"));
    } else if cfg!(target_os = "macos") {
        assert_eq!(
            dir,
            PathBuf::from("/home/u")
                .join("Library")
                .join("Application Support")
                .join("pikna")
        );
    } else if PathBuf::from("/home/u/xdg").is_absolute() {
        assert_eq!(dir, PathBuf::from("/home/u/xdg").join("pikna"));
    }
    assert_eq!(paths.config.file_name().unwrap(), "config.toml");
    assert_eq!(paths.state.parent(), paths.config.parent());
}

#[test]
fn without_a_xdg_directory_linux_uses_dot_config() {
    if cfg!(windows) || cfg!(target_os = "macos") {
        return;
    }
    let paths = Paths::locate_with(env_of(&[("HOME", "/home/u")]), None).unwrap();
    assert_eq!(
        paths.config,
        PathBuf::from("/home/u/.config/pikna/config.toml")
    );
    // 相对路径的 XDG_CONFIG_HOME 按规范忽略
    let paths = Paths::locate_with(
        env_of(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "rel")]),
        None,
    )
    .unwrap();
    assert_eq!(
        paths.config,
        PathBuf::from("/home/u/.config/pikna/config.toml")
    );
}

#[test]
fn pikna_toml_beside_the_program_means_portable_mode() {
    let dir = TempDir::new("portable");
    let exe = dir.path().join("pikna.exe");
    // 旁边没有 pikna.toml：不是便携模式
    let normal = Paths::locate_with(
        env_of(&[("APPDATA", "/appdata"), ("HOME", "/h")]),
        Some(&exe),
    );
    assert!(normal
        .as_ref()
        .is_none_or(|p| p.config.file_name().unwrap() == "config.toml"));
    fs::write(dir.path().join("pikna.toml"), "").unwrap();
    let paths = Paths::locate_with(
        env_of(&[("APPDATA", "/appdata"), ("HOME", "/h")]),
        Some(&exe),
    )
    .unwrap();
    assert_eq!(paths.config, dir.path().join("pikna.toml"));
    assert_eq!(paths.state, dir.path().join("pikna-state.toml"));
    assert_eq!(paths.instance, dir.path().join("pikna-instance"));
}

// ---------- 读写文件 ----------

/// 测试用的临时目录，用完删掉。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pikna-config-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn paths(&self) -> Paths {
        Paths {
            config: self.0.join("config.toml"),
            state: self.0.join("sub").join("state.toml"),
            instance: self.0.join("sub").join("instance"),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_files_means_defaults_but_the_fresh_install_marks_itself_on_the_first_save() {
    let dir = TempDir::new("none");
    let mut settings = Settings::open(Some(dir.paths()));
    assert_eq!(settings.config, Config::default());
    // 装好之后第一次启动：键位预设的一问还等着，内存里带着“还没问过”；
    // 其余字段都还是默认的
    assert_eq!(settings.state.preset_prompted, Some(false));
    assert_eq!(
        settings.state,
        State {
            preset_prompted: Some(false),
            ..State::default()
        }
    );
    settings.save_state();
    // 这个标记要跟着第一次写盘落下去：不然带图启动的人，状态文件被最近打开写出来之后，
    // 就与老用户分辨不开了（见 State::preset_prompted）
    let text = fs::read_to_string(dir.paths().state).unwrap();
    assert!(text.contains("preset_prompted = false"), "{text}");
    // 下一次启动读回来：还是“还没问过”——第一次见到欢迎卡片时那一问还等着
    assert_eq!(
        Settings::open(Some(dir.paths())).state.preset_prompted,
        Some(false)
    );
}

#[test]
fn the_preset_question_tri_state_tells_legacy_users_from_new_ones() {
    // 老用户：升级前就有状态文件，里头没有这个键——None，永远不问
    let dir = TempDir::new("legacy");
    fs::create_dir_all(dir.paths().state.parent().unwrap()).unwrap();
    fs::write(&dir.paths().state, "welcomed = true\n").unwrap();
    let mut legacy = Settings::open(Some(dir.paths()));
    assert_eq!(legacy.state.preset_prompted, None, "键不在是老用户");
    // 关键护栏：老用户写盘不会把这个键写出来——不然他就变成“还没问过”了
    legacy.state.info = false;
    legacy.save_state();
    let text = fs::read_to_string(dir.paths().state).unwrap();
    assert!(!text.contains("preset_prompted"), "{text}");

    // 问过了的：Some(true)，不再问
    let dir2 = TempDir::new("asked");
    fs::create_dir_all(dir2.paths().state.parent().unwrap()).unwrap();
    fs::write(&dir2.paths().state, "preset_prompted = true\n").unwrap();
    assert_eq!(
        Settings::open(Some(dir2.paths())).state.preset_prompted,
        Some(true)
    );

    // 装好之后还没问过的：Some(false)，那一问还等着（带图启动的人走到这里）
    let dir3 = TempDir::new("waiting");
    fs::create_dir_all(dir3.paths().state.parent().unwrap()).unwrap();
    fs::write(&dir3.paths().state, "preset_prompted = false\n").unwrap();
    assert_eq!(
        Settings::open(Some(dir3.paths())).state.preset_prompted,
        Some(false)
    );
    // 写坏了的写法当没写：老用户待遇，不问
    let dir4 = TempDir::new("broken");
    fs::create_dir_all(dir4.paths().state.parent().unwrap()).unwrap();
    fs::write(&dir4.paths().state, "preset_prompted = \"yes\"\n").unwrap();
    assert_eq!(
        Settings::open(Some(dir4.paths())).state.preset_prompted,
        None
    );
}

#[test]
fn state_is_saved_and_comes_back() {
    let dir = TempDir::new("state");
    let mut settings = Settings::open(Some(dir.paths()));
    settings.state.info = true;
    settings.state.convert.quality = 55;
    settings.save_state();
    assert!(dir.paths().state.exists(), "目录不存在也要建出来");
    assert!(
        !dir.paths().state.with_extension("tmp").exists(),
        "临时文件不留"
    );

    let again = Settings::open(Some(dir.paths()));
    assert!(again.state.info);
    assert_eq!(again.state.convert.quality, 55);
}

#[test]
fn the_state_counts_as_saved_only_when_the_file_really_has_it() {
    let dir = TempDir::new("is-saved");
    let mut settings = Settings::open(Some(dir.paths()));
    // 第一次启动就带着“还没问过”的标记：内存与（还没有的）文件不一致，算是没存住；
    // 这正是它要的——第一次写盘会把这个标记带下去
    assert!(!settings.state_is_saved(), "标记还没落盘");
    settings.state.welcomed = true;
    assert!(!settings.state_is_saved(), "改了还没写");
    settings.save_state();
    assert!(settings.state_is_saved());
    assert!(Settings::open(Some(dir.paths())).state.welcomed);

    // 没有地方可写：永远存不住
    let mut nowhere = Settings::open(None);
    nowhere.state.welcomed = true;
    nowhere.save_state();
    assert!(!nowhere.state_is_saved());

    // 路径上有一段是普通文件，建不出目录：写不进去，也算没存住
    let blocker = dir.path().join("blocker");
    fs::write(&blocker, "x").unwrap();
    let paths = Paths {
        state: blocker.join("state.toml"),
        ..dir.paths()
    };
    let mut stuck = Settings::open(Some(paths));
    stuck.state.welcomed = true;
    stuck.save_state();
    assert!(!stuck.state_is_saved());
}

#[test]
fn an_unchanged_state_is_not_rewritten() {
    let dir = TempDir::new("quiet");
    let mut settings = Settings::open(Some(dir.paths()));
    settings.state.info = true;
    settings.save_state();
    let first = fs::metadata(dir.paths().state).unwrap().modified().unwrap();
    // 把文件改旧一点：若又被写了，修改时间会变回当前
    let old = first - std::time::Duration::from_secs(3600);
    let file = fs::File::options()
        .write(true)
        .open(dir.paths().state)
        .unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    settings.save_state();
    let after = fs::metadata(dir.paths().state).unwrap().modified().unwrap();
    assert_eq!(after, old, "没有变化却重写了文件");
}

#[test]
fn a_config_is_loaded_and_reloaded_when_the_file_changes() {
    let dir = TempDir::new("reload");
    let paths = dir.paths();
    fs::write(&paths.config, "single_instance = true\n").unwrap();
    let mut settings = Settings::open(Some(paths.clone()));
    assert!(settings.config.single_instance);
    assert!(!settings.reload_config(), "没变就不重读");

    // 内容和修改时间都变了
    fs::write(
        &paths.config,
        "single_instance = false\n[keys]\n\"A\" = \"info\"\n",
    )
    .unwrap();
    let later = fs::metadata(&paths.config).unwrap().modified().unwrap()
        + std::time::Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&paths.config)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert!(settings.reload_config());
    assert!(!settings.config.single_instance);
    assert_eq!(settings.config.keys.len(), 1);
    assert!(!settings.reload_config(), "读过一次后又安静了");

    // 删掉文件：回到默认配置
    fs::remove_file(&paths.config).unwrap();
    assert!(settings.reload_config());
    assert_eq!(settings.config, Config::default());
    assert!(!settings.reload_config());
}

#[test]
fn a_new_config_file_is_picked_up_too() {
    let dir = TempDir::new("appear");
    let paths = dir.paths();
    let mut settings = Settings::open(Some(paths.clone()));
    assert!(!settings.reload_config());
    fs::write(&paths.config, "single_instance = true\n").unwrap();
    assert!(settings.reload_config());
    assert!(settings.config.single_instance);
}

#[test]
fn a_missing_file_is_created_with_its_directory_and_an_existing_one_is_left_alone() {
    let dir = TempDir::new("create");
    let path = dir.path().join("deep").join("er").join("config.toml");
    assert!(create_if_missing(&path, "# 第一版\n").unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), "# 第一版\n");
    assert!(
        !create_if_missing(&path, "# 第二版\n").unwrap(),
        "已有的不覆盖"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "# 第一版\n");
}

#[test]
fn an_unreadable_config_is_reported_instead_of_crashing() {
    let dir = TempDir::new("unreadable");
    let paths = dir.paths();
    // 把 config.toml 弄成一个目录：读它必然失败，又不是“不存在”
    fs::create_dir_all(&paths.config).unwrap();
    let settings = Settings::open(Some(paths));
    assert_eq!(settings.config.problems.len(), 1);
    assert!(settings.config.problems[0].contains("读不了"));
}

#[test]
fn invalid_utf8_in_the_config_does_not_stop_it_loading() {
    let dir = TempDir::new("utf8");
    let paths = dir.paths();
    fs::write(&paths.config, b"single_instance = true\n# \xff\xfe\n").unwrap();
    let settings = Settings::open(Some(paths));
    assert!(settings.config.single_instance);
}

#[test]
fn without_paths_nothing_is_read_or_written() {
    let mut settings = Settings::open(None);
    settings.state.info = true;
    settings.save_state();
    assert!(!settings.reload_config());
    assert!(settings.config_path().is_none());
}

// ---------- 问题的说法随语言 ----------

#[test]
fn the_line_prefix_of_a_problem_reads_back_in_every_language() {
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            for what in ["甲", "甲：乙", "第 7 行：丙", " 开头有空格", ""] {
                let problem = at_line(42, what);
                assert_eq!(split_at_line(&problem), Some((42, what)), "{problem}");
            }
            assert_eq!(split_at_line("读不了配置文件 x"), None);
            assert_eq!(split_at_line("Cannot read x"), None);
            assert_eq!(split_at_line("第 x 行：甲"), None);
        });
    }
    with_lang(Lang::En, || assert_eq!(at_line(3, "x"), "Line 3: x"));
}

#[test]
fn every_kind_of_problem_in_a_config_file_is_reported_in_english_too() {
    // 每一类问题都来几处：不认识的、类型不对的、越界的、写法不对的、TOML 本身的语法错误
    let text = r##"
bogus = 1
single_instance = "yes"
[window]
on_top = "x"
corner_reach = "x"
corner_reach = 999
corner_reach = 1.5
bogus = 1
[ui]
language = "fr"
font_size = 99
toolbar_delay = "x"
bogus = 1
[view]
background = "red"
background = 5
pan_step = 999
open_zoom = "huge"
pick_format = "x"
diff_gain = 0
bogus = 1
[browse]
preload_max = 0
bogus = 1
[cache]
size = 1
thumbs = 1
bogus = 1
[edit]
undo_steps = 0
undo_memory = 1
bogus = 1
[files]
rename_start = -1
rename_digits = 99
rename_ext = "x"
bogus = 1
[slideshow]
interval = "x"
interval = 99999
bogus = 1
[ocr]
engine = "x"
bogus = 1
[pin]
opacity = 1
bogus = 1
[default_app]
formats = 5
bogus = 1
[[tool]]
name = "x"
bogus = 1
[[tool]]
run = 5
[tool]
run = "x"
[[window]]
[keys]
Ctrl = "x"
[nonsense]
[[nonsense]]
[window]
[cache
a = 1 2
a
a =
a = foo
a = 1.2.3
a = {x = 1}
a = [[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]
a = [1 2]
a = [1
a = "x
a = "\q"
a = "\uZZ"
a = "\ud800"
a = """x"""
"##;
    let cfg = Config::parse(text);
    assert!(cfg.problems.len() >= 40, "{:#?}", cfg.problems);
    with_lang(Lang::En, || {
        let (_, problems) = crate::keymap::Keymap::from_config(&Config::parse(text));
        assert!(problems.len() >= 40, "{problems:#?}");
        let left: Vec<&String> = problems.iter().filter(|p| has_cjk(p)).collect();
        assert!(left.is_empty(), "{left:#?}");
        assert!(
            problems.iter().all(|p| p.starts_with("Line ")),
            "{problems:#?}"
        );
    });
}

#[test]
fn the_state_file_header_and_the_missing_config_dir_read_in_english() {
    with_lang(Lang::En, || {
        assert!(!has_cjk(NO_CONFIG_DIR.tr()));
        let dir = TempDir::new("state-en");
        let mut settings = Settings::open(Some(dir.paths()));
        settings.state.info = true;
        settings.save_state();
        let text = fs::read_to_string(&dir.paths().state).unwrap();
        assert!(text.starts_with("# State that pikna keeps"), "{text}");
        assert!(!has_cjk(&text), "{text}");
        let mut none = Settings::open(None);
        let why = none.change(&[]).unwrap_err();
        assert_eq!(why, NO_CONFIG_DIR.tr());
    });
}
