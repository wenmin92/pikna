use std::fs;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn job(list: &[&str]) -> Job {
    match parse(&args(list)).expect("能解析") {
        Command::Rename(job) => job,
        other => panic!("不是 rename：{other:?}"),
    }
}

fn usage_error(list: &[&str]) -> String {
    match parse(&args(list)) {
        Err(why) => why,
        Ok(command) => panic!("该报用法错，却解析出了 {command:?}"),
    }
}

#[test]
fn the_defaults_leave_every_choice_to_the_settings() {
    assert_eq!(
        job(&["shots"]),
        Job {
            inputs: args(&["shots"]),
            pattern: None,
            find: String::new(),
            replace: String::new(),
            start: None,
            digits: None,
            ext: None,
            dry_run: false,
        }
    );
}

#[test]
fn options_go_before_or_after_the_inputs_in_either_spelling() {
    let parsed = job(&[
        "--pattern",
        "trip-{n}",
        "a.jpg",
        "--find=IMG_",
        "--replace=x",
        "b.jpg",
        "--start",
        "10",
        "--digits=4",
        "--ext",
        "UPPER",
        "-n",
    ]);
    assert_eq!(parsed.inputs, args(&["a.jpg", "b.jpg"]));
    assert_eq!(parsed.pattern.as_deref(), Some("trip-{n}"));
    assert_eq!(
        (parsed.find.as_str(), parsed.replace.as_str()),
        ("IMG_", "x")
    );
    assert_eq!((parsed.start, parsed.digits), (Some(10), Some(4)));
    assert_eq!(parsed.ext, Some(ExtCase::Upper));
    assert!(parsed.dry_run);
    assert!(job(&["a.jpg", "--dry-run"]).dry_run);
    // 路径本身以 - 开头：写在单独的 -- 之后
    assert_eq!(job(&["--", "-odd.jpg"]).inputs, args(&["-odd.jpg"]));
    // 选项的值可以以 - 开头，等号写法里的也行；--replace= 是换成空的
    let dashed = job(&["a.jpg", "--find", "-draft", "--replace="]);
    assert_eq!(
        (dashed.find.as_str(), dashed.replace.as_str()),
        ("-draft", "")
    );
}

#[test]
fn a_wrong_command_line_says_what_is_wrong() {
    assert!(usage_error(&[]).contains("没有指定"));
    assert!(usage_error(&["--bogus", "a.jpg"]).contains("不认识的选项“--bogus”"));
    let pattern = usage_error(&["a.jpg", "--pattern", "{oops}"]);
    assert!(
        pattern.contains("--pattern") && pattern.contains("{oops}"),
        "{pattern}"
    );
    assert!(usage_error(&["a.jpg", "--pattern"]).contains("--pattern"));
    for bad in ["-1", "1000000", "x", ""] {
        assert!(
            usage_error(&["a.jpg", "--start", bad]).contains("--start"),
            "{bad}"
        );
    }
    for bad in ["0", "10", "x"] {
        assert!(
            usage_error(&["a.jpg", "--digits", bad]).contains("--digits"),
            "{bad}"
        );
    }
    let ext = usage_error(&["a.jpg", "--ext", "shout"]);
    assert!(
        ext.contains("不认识“shout”") && ext.contains("keep lower upper"),
        "{ext}"
    );
    assert!(matches!(parse(&args(&["-h"])), Ok(Command::Help)));
}

#[test]
fn what_the_command_line_says_wins_over_the_settings() {
    let base = Rule {
        pattern: "base-{n}".into(),
        start: 7,
        digits: 5,
        ext: ExtCase::Lower,
        ..Rule::default()
    };
    // 什么都没写：全用设置里的（查找与替换没有对应的设置）
    let plain = job(&["a.jpg"]).rule(&base);
    assert_eq!(
        (plain.pattern.as_str(), plain.start, plain.digits, plain.ext),
        ("base-{n}", 7, 5, ExtCase::Lower)
    );
    let loud = job(&[
        "a.jpg",
        "--pattern",
        "x",
        "--start",
        "0",
        "--digits",
        "1",
        "--ext",
        "keep",
        "--find",
        "a",
        "--replace",
        "b",
    ])
    .rule(&base);
    assert_eq!(
        loud,
        Rule {
            pattern: "x".into(),
            find: "a".into(),
            replace: "b".into(),
            start: 0,
            digits: 1,
            ext: ExtCase::Keep,
        }
    );
}

#[test]
fn the_help_mentions_every_option() {
    for text in [
        "pikna rename",
        "--pattern <模板>",
        "--find <文字>",
        "--replace <文字>",
        "--start <数>",
        "--digits <位数>",
        "--ext <写法>",
        "-n, --dry-run",
        "files.rename_pattern",
        "files.rename_start",
        "files.rename_digits",
        "files.rename_ext",
    ] {
        assert!(crate::cli::help().contains(text), "帮助里没有 {text}");
    }
}

/// 一个随手建的临时文件夹，用完（包括测试失败时）自己删掉。
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("pikna-cli-rename-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建临时文件夹");
        Scratch(dir)
    }

    /// 写一个文件，内容就是它的名字（看内容就知道是哪个文件挪到了哪里）。
    fn add(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("建子文件夹");
        }
        fs::write(&path, name).expect("写文件");
        path
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// 文件夹里的文件名，排好序。
    fn listing(&self, sub: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.0.join(sub))
            .expect("读文件夹")
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("读文件")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 跑一遍：退出码、标准输出、标准错误。
fn run_job(list: &[&str]) -> (i32, String, String) {
    run_with_base(list, &Rule::default())
}

fn run_with_base(list: &[&str], base: &Rule) -> (i32, String, String) {
    let job = job(list);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_with(&job, base, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn a_dry_run_lists_what_would_change_and_touches_nothing() {
    let dir = Scratch::new("dry");
    dir.add("IMG_1.jpg");
    dir.add("IMG_2.jpg");
    let folder = path_arg(&dir.0);
    let (code, out, err) = run_job(&[&folder, "--pattern", "trip-{n}", "--dry-run"]);
    assert_eq!(code, 0, "{err}");
    assert!(err.is_empty(), "{err}");
    assert!(out.contains("IMG_1.jpg → "), "{out}");
    assert!(
        out.contains("trip-001.jpg") && out.contains("trip-002.jpg"),
        "{out}"
    );
    assert!(out.contains("预览：会改 2 个，不变 0 个"), "{out}");
    assert_eq!(dir.listing(""), ["IMG_1.jpg", "IMG_2.jpg"]);
}

#[test]
fn a_real_run_renames_the_files_and_keeps_their_contents() {
    let dir = Scratch::new("real");
    dir.add("a.jpg");
    dir.add("b.png");
    let folder = path_arg(&dir.0);
    let (code, out, err) = run_job(&[&folder, "--pattern", "trip-{n}"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("完成：改了 2 个，不变 0 个"), "{out}");
    assert_eq!(dir.listing(""), ["trip-001.jpg", "trip-002.png"]);
    assert_eq!(dir.read("trip-001.jpg"), "a.jpg");
    assert_eq!(dir.read("trip-002.png"), "b.png");
}

#[test]
fn a_folder_is_numbered_in_natural_order_and_named_files_keep_the_order_given() {
    let dir = Scratch::new("order");
    for name in ["img10.jpg", "img2.jpg", "img1.jpg"] {
        dir.add(name);
    }
    let folder = path_arg(&dir.0);
    let (code, _, err) = run_job(&[&folder, "--pattern", "{n}"]);
    assert_eq!(code, 0, "{err}");
    // img1、img2、img10：按数的大小，不是按字典序
    assert_eq!(dir.read("001.jpg"), "img1.jpg");
    assert_eq!(dir.read("002.jpg"), "img2.jpg");
    assert_eq!(dir.read("003.jpg"), "img10.jpg");

    // 点名的文件按写的顺序排
    let named = Scratch::new("order-named");
    let b = named.add("b.jpg");
    let a = named.add("a.jpg");
    let (code, _, err) = run_job(&[&path_arg(&b), &path_arg(&a), "--pattern", "{n}"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(named.read("001.jpg"), "b.jpg");
    assert_eq!(named.read("002.jpg"), "a.jpg");
}

#[test]
fn a_wildcard_matches_by_name_and_the_same_file_named_twice_counts_once() {
    let dir = Scratch::new("wild");
    let a = dir.add("a.jpg");
    dir.add("b.jpg");
    dir.add("c.png");
    let wild = path_arg(&dir.at("*.jpg"));
    let (code, _, err) = run_job(&[&wild, &path_arg(&a), "--pattern", "p{n}"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(dir.listing(""), ["c.png", "p001.jpg", "p002.jpg"]);
}

#[test]
fn every_folder_is_its_own_batch_numbered_from_the_start() {
    let dir = Scratch::new("groups");
    dir.add("one/a.jpg");
    dir.add("one/b.jpg");
    dir.add("two/c.jpg");
    let one = path_arg(&dir.at("one"));
    let two = path_arg(&dir.at("two"));
    let (code, out, err) = run_job(&[&one, &two, "--pattern", "{folder}-{n}"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(dir.listing("one"), ["one-001.jpg", "one-002.jpg"]);
    assert_eq!(dir.listing("two"), ["two-001.jpg"]);
    assert!(out.contains("完成：改了 3 个，不变 0 个"), "{out}");
}

#[test]
fn find_replace_extension_case_and_the_settings_rule_all_apply() {
    let dir = Scratch::new("rule");
    dir.add("IMG_7.JPG");
    dir.add("IMG_8.JPG");
    let folder = path_arg(&dir.0);
    // 设置里的模板是 {name}-{n}，序号从 5、补 2 位、扩展名小写；命令行只管查找与替换
    let base = Rule {
        pattern: "{name}-{n}".into(),
        start: 5,
        digits: 2,
        ext: ExtCase::Lower,
        ..Rule::default()
    };
    let (code, _, err) = run_with_base(&[&folder, "--find", "IMG_", "--replace", "holiday"], &base);
    assert_eq!(code, 0, "{err}");
    assert_eq!(dir.listing(""), ["holiday7-05.jpg", "holiday8-06.jpg"]);
}

#[test]
fn one_problem_stops_everything_and_says_which_file() {
    let dir = Scratch::new("problem");
    dir.add("a.jpg");
    dir.add("b.jpg");
    let a = path_arg(&dir.at("a.jpg"));
    let b = path_arg(&dir.at("b.jpg"));
    // 两个文件都想叫 same.jpg
    let (code, out, err) = run_job(&[&a, &b, "--pattern", "same"]);
    assert_eq!(code, 1, "{out}{err}");
    assert!(err.contains("有 2 个文件改不了，所以一个也没有改"), "{err}");
    assert!(err.contains("a.jpg") && err.contains("b.jpg"), "{err}");
    assert!(out.is_empty(), "{out}");
    assert_eq!(dir.listing(""), ["a.jpg", "b.jpg"]);

    // 想要的名字被这一批之外的文件（没点名的 b.jpg）占着
    let (code, _, err) = run_job(&[&a, "--pattern", "b"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("a.jpg"), "{err}");
    assert_eq!(dir.read("b.jpg"), "b.jpg", "别人的文件一个字也没动");
    assert_eq!(dir.read("a.jpg"), "a.jpg");
}

#[test]
fn a_problem_in_one_folder_stops_the_other_folders_too() {
    let dir = Scratch::new("problem-groups");
    dir.add("one/a.jpg");
    dir.add("two/b.jpg");
    dir.add("two/taken.jpg");
    // 两个文件夹各是一批：two 里的 b.jpg 想叫 taken.jpg，那里已经有一个没点名的 taken.jpg
    let one = path_arg(&dir.at("one/a.jpg"));
    let two = path_arg(&dir.at("two/b.jpg"));
    let (code, _, err) = run_job(&[&one, &two, "--pattern", "taken"]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(dir.listing("one"), ["a.jpg"], "没问题的那个文件夹也不改");
    assert_eq!(dir.listing("two"), ["b.jpg", "taken.jpg"]);
}

#[test]
fn nothing_to_change_is_not_an_error() {
    let dir = Scratch::new("same");
    dir.add("a.jpg");
    let folder = path_arg(&dir.0);
    let (code, out, err) = run_job(&[&folder]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("没有要改的：1 个文件的名字都已经符合规则"),
        "{out}"
    );
    assert_eq!(dir.listing(""), ["a.jpg"]);
}

#[test]
fn a_chain_of_names_is_done_in_one_go() {
    let dir = Scratch::new("chain");
    dir.add("1.jpg");
    dir.add("2.jpg");
    let folder = path_arg(&dir.0);
    // 序号从 2 起、补 1 位：1.jpg → 2.jpg，而 2.jpg 同时 → 3.jpg（新名字正是别的文件现在的名字）
    let (code, out, err) = run_job(&[&folder, "--pattern", "{n}", "--start", "2", "--digits", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("完成：改了 2 个"), "{out}");
    assert_eq!(dir.listing(""), ["2.jpg", "3.jpg"]);
    assert_eq!(dir.read("2.jpg"), "1.jpg");
    assert_eq!(dir.read("3.jpg"), "2.jpg");
}

#[test]
fn the_date_comes_from_the_modified_time() {
    let dir = Scratch::new("date");
    let a = dir.add("a.jpg");
    let when = batch::modified_of(&a).expect("读得到修改时间");
    let folder = path_arg(&dir.0);
    let (code, _, err) = run_job(&[&folder, "--pattern", "{date}-{n}"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(dir.listing(""), [format!("{}-001.jpg", when.date())]);
}

#[test]
fn nothing_found_or_missing_input_is_a_usage_error() {
    let dir = Scratch::new("missing");
    let missing = path_arg(&dir.at("nope.jpg"));
    let (code, _, err) = run_job(&[&missing, "--pattern", "x"]);
    assert_eq!(code, 2);
    assert!(err.contains("找不到"), "{err}");
    // 没有图像的文件夹：没有可改的
    let empty = path_arg(&dir.0);
    let (code, _, err) = run_job(&[&empty, "--pattern", "x"]);
    assert_eq!(code, 2);
    assert!(err.contains("没有找到要改名的文件"), "{err}");
}

#[test]
fn in_english_a_wrong_command_line_says_what_is_wrong_in_english() {
    with_lang(Lang::En, || {
        assert!(usage_error(&[]).contains("no files given to rename"));
        assert!(usage_error(&["--bogus", "a.jpg"]).contains("unknown option “--bogus”"));
        let ext = usage_error(&["a.jpg", "--ext", "shout"]);
        assert!(
            ext.contains("unknown “shout”") && ext.contains("keep lower upper"),
            "{ext}"
        );
        assert!(!has_cjk(&ext), "{ext}");
    });
}

#[test]
fn in_english_the_outcome_of_renaming_is_told_in_english_with_the_right_plural() {
    let dir = Scratch::new("english");
    dir.add("IMG_1.jpg");
    dir.add("IMG_2.jpg");
    let folder = path_arg(&dir.0);
    with_lang(Lang::En, || {
        let (code, out, err) = run_job(&[&folder, "--pattern", "trip-{n}", "--dry-run"]);
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains(
                "Preview: 2 to rename, 0 unchanged \
                 (no file was touched; drop --dry-run to rename for real)"
            ),
            "{out}"
        );
        let (code, out, err) = run_job(&[&folder, "--pattern", "trip-{n}"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Done: 2 renamed, 0 unchanged"), "{out}");
        assert!(!has_cjk(&out), "{out}");

        // 已经符合规则：不是错误
        let (code, out, _) = run_job(&[&folder, "--pattern", "trip-{n}"]);
        assert_eq!(code, 0);
        assert!(
            out.contains("Nothing to rename: all 2 file names already follow the rule"),
            "{out}"
        );
        let single = Scratch::new("english-single");
        single.add("a.jpg");
        let (_, out, _) = run_job(&[&path_arg(&single.0)]);
        assert!(
            out.contains("Nothing to rename: 1 file name already follows the rule"),
            "{out}"
        );

        // 改不了：先说有几个、都没改，再逐个说（逐个的原因来自批量重命名那一层，那里还没有英文）
        let (a, b) = (
            path_arg(&dir.at("trip-001.jpg")),
            path_arg(&dir.at("trip-002.jpg")),
        );
        let (code, _, err) = run_job(&[&a, &b, "--pattern", "same"]);
        assert_eq!(code, 1, "{err}");
        assert!(
            err.starts_with("pikna: 2 files can’t be renamed, so nothing was renamed:\n"),
            "{err}"
        );
        let (code, _, err) = run_job(&[&a, "--pattern", "trip-002"]);
        assert_eq!(code, 1, "{err}");
        assert!(
            err.starts_with("pikna: 1 file can’t be renamed, so nothing was renamed:\n"),
            "{err}"
        );

        // 找不到的文件、没有可改的文件：用法问题
        let missing = path_arg(&dir.at("nope.jpg"));
        let (code, _, err) = run_job(&[&missing, "--pattern", "x"]);
        assert_eq!(code, 2);
        assert!(err.contains("can’t find "), "{err}");
        let empty = Scratch::new("english-empty");
        let (code, _, err) = run_job(&[&path_arg(&empty.0), "--pattern", "x"]);
        assert_eq!(code, 2);
        assert!(err.contains("pikna: no files found to rename"), "{err}");
    });
}
