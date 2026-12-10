use std::fs;
use std::path::PathBuf;

use super::*;
use crate::cli::parse;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn config_cmd(list: &[&str]) -> ConfigCmd {
    let mut all = vec!["config"];
    all.extend_from_slice(list);
    match parse(&args(&all)) {
        Ok(Command::Config(cmd)) => cmd,
        other => panic!("{all:?} 没解析成 config 子命令：{other:?}"),
    }
}

fn fails(list: &[&str]) -> String {
    let mut all = vec!["config"];
    all.extend_from_slice(list);
    match parse(&args(&all)) {
        Err(e) => e,
        Ok(c) => panic!("{all:?} 应当报错，却得到 {c:?}"),
    }
}

fn temp(tag: &str, text: Option<&str>) -> (PathBuf, Settings) {
    let dir = std::env::temp_dir().join(format!("pikna-cfgcli-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let paths = config::Paths {
        config: dir.join("config.toml"),
        state: dir.join("state.toml"),
        instance: dir.join("instance"),
    };
    if let Some(text) = text {
        fs::write(&paths.config, text).unwrap();
    }
    (dir, Settings::open(Some(paths)))
}

fn set(settings: &mut Settings, name: &str, value: &str) -> Output {
    execute(ConfigCmd::Set(name.into(), value.into()), settings)
}

#[test]
fn every_subcommand_is_parsed() {
    assert_eq!(config_cmd(&[]), ConfigCmd::Show { init: false });
    assert_eq!(config_cmd(&["--init"]), ConfigCmd::Show { init: true });
    assert_eq!(config_cmd(&["path"]), ConfigCmd::Path);
    assert_eq!(config_cmd(&["list"]), ConfigCmd::List);
    assert_eq!(config_cmd(&["edit"]), ConfigCmd::Edit);
    assert_eq!(
        config_cmd(&["get", "view.background"]),
        ConfigCmd::Get("view.background".into())
    );
    assert_eq!(
        config_cmd(&["set", "keys.Ctrl+G", "grayscale"]),
        ConfigCmd::Set("keys.Ctrl+G".into(), "grayscale".into())
    );
    // 值可以是空串（取消按键的绑定）
    assert_eq!(
        config_cmd(&["set", "keys.Q", ""]),
        ConfigCmd::Set("keys.Q".into(), String::new())
    );
    assert_eq!(
        config_cmd(&["unset", "tool.1"]),
        ConfigCmd::Unset("tool.1".into())
    );
}

#[test]
fn help_and_mistakes_are_told_apart() {
    for list in [&["-h"][..], &["--help"], &["set", "-h"], &["get", "--help"]] {
        let mut all = vec!["config"];
        all.extend_from_slice(list);
        assert!(matches!(parse(&args(&all)), Ok(Command::Help)), "{all:?}");
    }
    assert!(fails(&["get"]).contains("config get"));
    assert!(fails(&["set", "view.background"]).contains("config set"));
    assert!(fails(&["unset", "a", "b"]).contains("config unset"));
    assert!(fails(&["path", "x"]).contains("config path"));
    assert!(fails(&["--bogus"]).contains("--bogus"));
    assert!(fails(&["--init", "list"]).contains("--init"));
}

#[test]
fn set_writes_the_file_and_the_settings_see_it_at_once() {
    let (dir, mut settings) = temp("set", None);
    let path = settings.config_path().unwrap().to_path_buf();
    let done = set(&mut settings, "view.background", "202020");
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(
        done.out.starts_with("view.background = #202020"),
        "{}",
        done.out
    );
    assert!(
        done.out.contains(&path.display().to_string()),
        "{}",
        done.out
    );
    assert_eq!(settings.config.background, Some(0xFF20_2020));
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("background = \"#202020\"   # 画布底色"),
        "{text}"
    );

    // 同一秒内连改两次也要看到最新的值
    let done = set(&mut settings, "view.background", "#303030");
    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(settings.config.background, Some(0xFF30_3030));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_rejected_value_exits_with_one_and_leaves_the_file_alone() {
    let (dir, mut settings) = temp("reject", Some("single_instance = true\n"));
    let path = settings.config_path().unwrap().to_path_buf();
    let done = set(&mut settings, "slideshow.interval", "100000");
    assert_eq!(done.code, 1);
    assert!(done.out.is_empty());
    assert!(done.err.starts_with("pikna: "), "{}", done.err);
    assert!(done.err.contains("slideshow.interval"), "{}", done.err);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "single_instance = true\n"
    );
    let done = set(&mut settings, "nope", "1");
    assert_eq!(done.code, 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn get_prints_the_bare_value_and_unset_goes_back_to_the_default() {
    let (dir, mut settings) = temp("get", Some("[view]\nbackground = \"#112233\"\n"));
    let done = execute(ConfigCmd::Get("view.background".into()), &mut settings);
    assert_eq!((done.out.as_str(), done.code), ("#112233\n", 0));
    let done = execute(ConfigCmd::Unset("view.background".into()), &mut settings);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(
        done.out.starts_with("已取消 view.background"),
        "{}",
        done.out
    );
    let done = execute(ConfigCmd::Get("view.background".into()), &mut settings);
    assert_eq!(done.out, "#1b1b1b\n");
    // 再取消一次：本来就没有
    let done = execute(ConfigCmd::Unset("view.background".into()), &mut settings);
    assert_eq!(done.code, 0);
    assert!(done.out.contains("本来就没有"), "{}", done.out);
    let done = execute(ConfigCmd::Get("tool.1.run".into()), &mut settings);
    assert_eq!(done.code, 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn keys_and_tools_can_be_changed_from_the_command_line() {
    let (dir, mut settings) = temp("keys", None);
    assert_eq!(set(&mut settings, "keys.Ctrl+G", "grayscale").code, 0);
    assert_eq!(set(&mut settings, "tool.1.run", "notepad \"%f\"").code, 0);
    assert_eq!(set(&mut settings, "tool.1.key", "F9").code, 0);
    let done = set(&mut settings, "keys.Q", "");
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(done.out.starts_with("keys.Q = \"\""), "{}", done.out);

    let (keymap, problems) = Keymap::from_config(&settings.config);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(keymap.command_of("ctrl+g").unwrap(), "grayscale");
    assert_eq!(keymap.command_of("F9").unwrap(), "tool1");
    assert_eq!(keymap.command_of("Q").unwrap(), "");

    let listing = execute(ConfigCmd::List, &mut settings);
    assert_eq!(listing.code, 0);
    assert!(listing.out.contains("keys.Ctrl+G"), "{}", listing.out);
    assert!(listing.out.contains("tool.1.run"), "{}", listing.out);
    assert!(listing.err.is_empty(), "{}", listing.err);

    let done = execute(ConfigCmd::Unset("tool.1".into()), &mut settings);
    assert_eq!(done.code, 0, "{}", done.err);
    assert!(settings.config.tools.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn path_says_where_and_without_a_place_everything_explains() {
    let (dir, mut settings) = temp("path", None);
    let path = settings.config_path().unwrap().display().to_string();
    let done = execute(ConfigCmd::Path, &mut settings);
    assert_eq!(done.out, format!("{path}\n"));
    let _ = fs::remove_dir_all(&dir);

    let mut nowhere = Settings::open(None);
    for cmd in [
        ConfigCmd::Path,
        ConfigCmd::Edit,
        ConfigCmd::Set("view.background".into(), "#000".into()),
        ConfigCmd::Unset("view.background".into()),
    ] {
        let done = execute(cmd, &mut nowhere);
        assert_eq!(done.code, 1);
        assert!(done.err.contains("PIKNA_CONFIG_DIR"), "{}", done.err);
    }
}

#[test]
fn list_points_out_problems_on_the_error_stream_but_still_lists() {
    let (dir, mut settings) = temp("list", Some("nonsense\nsingle_instance = true\n"));
    let done = execute(ConfigCmd::List, &mut settings);
    assert_eq!(done.code, 0);
    assert!(done.out.contains("single_instance"), "{}", done.out);
    assert!(done.err.contains("第 1 行"), "{}", done.err);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn in_english_a_change_says_what_it_did_and_where_it_was_saved() {
    // 改完设置会把配置重新读进来，界面语言也按配置里写的重新定（测试里“自动”是中文，
    // 会把 with_lang 压掉），所以这里把英文写进配置里
    let (dir, mut settings) = temp("english", Some("[ui]\nlanguage = \"en\"\n"));
    let path = settings.config_path().unwrap().display().to_string();
    with_lang(Lang::En, || {
        let done = set(&mut settings, "view.background", "202020");
        assert_eq!(done.code, 0, "{}", done.err);
        assert_eq!(
            done.out,
            format!("view.background = #202020 (saved to {path})\n")
        );
        // 写成同一个值：没有改动
        let done = set(&mut settings, "view.background", "202020");
        assert_eq!(
            done.out,
            "view.background = #202020 (it was already like this, nothing changed)\n"
        );

        let done = execute(ConfigCmd::Unset("view.background".into()), &mut settings);
        assert_eq!(
            done.out,
            format!("Unset view.background (saved to {path})\n")
        );
        let done = execute(ConfigCmd::Unset("view.background".into()), &mut settings);
        assert_eq!(done.out, "view.background wasn’t set, nothing changed\n");
        assert!(!has_cjk(&done.out), "{}", done.out);
    });
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn in_english_the_mistakes_in_a_config_command_are_explained_in_english() {
    with_lang(Lang::En, || {
        let cases: [(&[&str], &str); 5] = [
            (&["get"], "config get: wrong number of arguments"),
            (
                &["set", "view.background"],
                "config set: wrong number of arguments",
            ),
            (
                &["unset", "a", "b"],
                "config unset: wrong number of arguments",
            ),
            (&["--bogus"], "config: unknown argument “--bogus”"),
            (&["--init", "list"], "--init"),
        ];
        for (list, want) in cases {
            let why = fails(list);
            assert!(why.contains(want), "{list:?}：{why}");
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
    });
}

#[test]
fn in_english_the_problems_of_a_list_are_reported_on_the_error_stream() {
    let (dir, mut settings) = temp("english-list", Some("nonsense\nsingle_instance = true\n"));
    let done = with_lang(Lang::En, || execute(ConfigCmd::List, &mut settings));
    assert_eq!(done.code, 0);
    assert!(
        done.err.starts_with("pikna: problem in the config file: "),
        "{}",
        done.err
    );
    let _ = fs::remove_dir_all(&dir);
}
