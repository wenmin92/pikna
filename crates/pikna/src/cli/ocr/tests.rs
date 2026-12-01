use std::fs;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::ocr::testing::{FakeTesseract, SAMPLE_TSV};

/// 一张小样张（HELLO 的大号块字）；用假的 tesseract 时图的内容无所谓，输出是现成的。
const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ocr-hello.png");

/// 假 tesseract 对样张的输出：三行字。
const SAMPLE_TEXT: &str = "Hello world\nSecond\n你好\n";

/// 假 tesseract 吐出的 TSV：通用的样本把第三行字放在 y=200，而样张只有 152 像素高，
/// 落在图外的行会被丢掉，所以把它挪到图里面（y=100）。
fn sample() -> String {
    SAMPLE_TSV.replace("\t200\t", "\t100\t")
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn job(list: &[&str]) -> Job {
    let mut all = vec!["ocr"];
    all.extend_from_slice(list);
    match super::super::parse(&args(&all)) {
        Ok(Command::Ocr(job)) => job,
        other => panic!("{list:?} 没解析成识别命令：{other:?}"),
    }
}

fn fails(list: &[&str]) -> String {
    let mut all = vec!["ocr"];
    all.extend_from_slice(list);
    match super::super::parse(&args(&all)) {
        Err(why) => why,
        Ok(command) => panic!("{list:?} 应当报错，却得到 {command:?}"),
    }
}

/// 只认 tesseract（也就是假的那个）的偏好。
fn prefs(fake: &FakeTesseract) -> Prefs {
    Prefs {
        engine: Engine::Tesseract,
        languages: vec!["en".to_string()],
        tesseract: Some(fake.exe.clone()),
    }
}

/// 跑一个任务，交回（退出码，输出，错误输出）。
fn go(job: &Job, prefs: Prefs) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execute(job, prefs, &mut out, &mut err, &AtomicBool::new(false));
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-cli-ocr-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

// ---- 解析 ----

#[test]
fn an_image_alone_means_all_defaults() {
    assert_eq!(
        job(&["a.png"]),
        Job {
            inputs: args(&["a.png"]),
            languages: None,
            engine: None,
            tesseract: None,
            page: None,
            json: false,
            single: false,
            output: None,
            overwrite: false,
            list_languages: false,
        }
    );
}

#[test]
fn every_option_is_read() {
    let j = job(&[
        "a.png",
        "b.png",
        "-l",
        "zh-Hans,en",
        "--engine",
        "tesseract",
        "--tesseract",
        "C:\\tools\\tesseract.exe",
        "--page",
        "3",
        "--single",
        "-o",
        "out.txt",
        "--overwrite",
    ]);
    assert_eq!(j.inputs, args(&["a.png", "b.png"]));
    assert_eq!(
        j.languages,
        Some(vec!["zh-Hans".to_string(), "en".to_string()])
    );
    assert_eq!(j.engine, Some(Engine::Tesseract));
    assert_eq!(j.tesseract, Some(PathBuf::from("C:\\tools\\tesseract.exe")));
    // 页码从 1 数起，内部从 0 数起
    assert_eq!(j.page, Some(2));
    assert!(j.single && !j.json);
    assert_eq!(j.output, Some(PathBuf::from("out.txt")));
    assert!(j.overwrite);
    // 等号的写法
    let j = job(&[
        "a.png",
        "--lang=en",
        "--engine=system",
        "--page=1",
        "--output=x.json",
        "--json",
    ]);
    assert_eq!(j.languages, Some(vec!["en".to_string()]));
    assert_eq!(j.engine, Some(Engine::System));
    assert_eq!(j.page, Some(0));
    assert_eq!(j.output, Some(PathBuf::from("x.json")));
    assert!(j.json);
}

#[test]
fn languages_may_be_written_as_tags_or_as_tesseract_names() {
    for (written, tags) in [
        ("en", vec!["en"]),
        ("zh-CN,en-US", vec!["zh-Hans", "en-US"]),
        ("chi_sim+eng", vec!["zh-Hans", "en"]),
        ("ja, ko", vec!["ja", "ko"]),
        // 重复的去掉，先写的在前
        ("en,eng,en", vec!["en"]),
        ("", vec![]),
    ] {
        let j = job(&["a.png", "-l", written]);
        assert_eq!(
            j.languages,
            Some(tags.iter().map(ToString::to_string).collect()),
            "{written}"
        );
    }
}

#[test]
fn after_a_double_dash_everything_is_an_input() {
    // 单独一个 - 也不是选项
    assert_eq!(job(&["-"]).inputs, args(&["-"]));
    assert_eq!(job(&["--", "-odd.png"]).inputs, args(&["-odd.png"]));
    assert_eq!(
        job(&["a.png", "--", "--json"]).inputs,
        args(&["a.png", "--json"])
    );
    assert!(!job(&["a.png", "--", "--json"]).json);
}

#[test]
fn help_and_listing_need_no_image() {
    assert!(matches!(
        super::super::parse(&args(&["ocr", "-h"])),
        Ok(Command::Help)
    ));
    assert!(matches!(
        super::super::parse(&args(&["ocr", "a.png", "--help"])),
        Ok(Command::Help)
    ));
    let j = job(&["--list-languages"]);
    assert!(j.list_languages && j.inputs.is_empty());
}

#[test]
fn bad_command_lines_are_refused_with_the_reason() {
    assert!(fails(&[]).contains("没有指定"));
    assert!(fails(&["--json"]).contains("没有指定"));
    assert!(fails(&["a.png", "--engine", "cloud"]).contains("cloud"));
    assert!(fails(&["a.png", "--engine", "cloud"]).contains("tesseract"));
    assert!(fails(&["a.png", "-l", "x"]).contains("-l"));
    assert!(fails(&["a.png", "--page", "0"]).contains("--page"));
    assert!(fails(&["a.png", "--page", "two"]).contains("不是整数"));
    assert!(fails(&["a.png", "--bogus"]).contains("--bogus"));
    assert!(fails(&["a.png", "--json", "--single"]).contains("不能一起用"));
    assert!(fails(&["a.png", "--list-languages"]).contains("不用写图像"));
    assert!(fails(&["a.png", "--json=yes"]).contains("--json"));
    assert!(fails(&["a.png", "-o"]).contains("缺少参数"));
    assert!(fails(&["a.png", "--tesseract"]).contains("缺少参数"));
}

#[test]
fn the_command_line_beats_the_configuration() {
    let configured = Prefs {
        engine: Engine::Tesseract,
        languages: vec!["en".to_string()],
        tesseract: Some(PathBuf::from("/configured/tesseract")),
    };
    // 什么都没写：全用配置的
    let same = prefs_for(&job(&["a.png"]), configured.clone());
    assert_eq!(same, configured);
    // 写了的盖过配置，没写的仍用配置的
    let j = job(&["a.png", "--engine", "system", "-l", "fr,de"]);
    let mixed = prefs_for(&j, configured.clone());
    assert_eq!(mixed.engine, Engine::System);
    assert_eq!(mixed.languages, ["fr", "de"]);
    assert_eq!(
        mixed.tesseract,
        Some(PathBuf::from("/configured/tesseract"))
    );
    let j = job(&["a.png", "--tesseract", "/mine/tesseract"]);
    assert_eq!(
        prefs_for(&j, configured).tesseract,
        Some(PathBuf::from("/mine/tesseract"))
    );
}

// ---- 输出的样子 ----

#[test]
fn json_strings_are_escaped_and_chinese_is_kept() {
    assert_eq!(json_string("plain"), "\"plain\"");
    assert_eq!(json_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
    assert_eq!(json_string("1\n2\r3\t4"), "\"1\\n2\\r3\\t4\"");
    assert_eq!(json_string("\u{1}\u{1f}"), "\"\\u0001\\u001f\"");
    assert_eq!(json_string("你好 😀"), "\"你好 😀\"");
}

// ---- 整条路（假的 tesseract） ----

#[test]
fn one_image_prints_its_lines() {
    let fake = FakeTesseract::new("cli-one", &["eng"], &sample());
    let (code, out, err) = go(&job(&[FIXTURE]), prefs(&fake));
    assert_eq!((code, err.as_str()), (0, ""));
    // 只有一张图：不带文件名的标题，中文的字间空格已去掉
    assert_eq!(out, SAMPLE_TEXT);
}

#[test]
fn several_images_each_get_a_heading() {
    let fake = FakeTesseract::new("cli-many", &["eng"], &sample());
    let (code, out, err) = go(&job(&[FIXTURE, FIXTURE]), prefs(&fake));
    assert_eq!((code, err.as_str()), (0, ""));
    let heading = format!("==> {FIXTURE} <==\n");
    assert_eq!(
        out,
        format!("{heading}{SAMPLE_TEXT}\n{heading}{SAMPLE_TEXT}\n")
    );
    assert_eq!(fake.calls().len(), 2);
}

#[test]
fn single_joins_the_lines_into_one_paragraph() {
    let fake = FakeTesseract::new("cli-single", &["eng"], &sample());
    let (code, out, err) = go(&job(&[FIXTURE, "--single"]), prefs(&fake));
    assert_eq!(code, 0, "{err}");
    // 英文的行之间隔一个空格，碰到汉字就直接连上
    assert_eq!(out, "Hello world Second你好\n");
}

#[test]
fn json_has_the_text_the_engine_and_every_line_with_its_box_and_words() {
    let fake = FakeTesseract::new("cli-json", &["eng"], &sample());
    let (code, out, err) = go(&job(&[FIXTURE, "--json"]), prefs(&fake));
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.ends_with("}\n") && out.matches('\n').count() == 1,
        "{out}"
    );
    let file = json_string(&Path::new(FIXTURE).display().to_string());
    let expected = format!(
        "{{\"file\":{file},\"engine\":\"tesseract\",\"language\":\"eng\",\
         \"text\":\"Hello world\\nSecond\\n你好\",\"lines\":[\
         {{\"text\":\"Hello world\",\"x\":10,\"y\":20,\"w\":120,\"h\":16,\"words\":[\
         {{\"text\":\"Hello\",\"x\":10,\"y\":20,\"w\":50,\"h\":12}},\
         {{\"text\":\"world\",\"x\":70,\"y\":22,\"w\":60,\"h\":14}}]}},\
         {{\"text\":\"Second\",\"x\":10,\"y\":50,\"w\":90,\"h\":12,\"words\":[\
         {{\"text\":\"Second\",\"x\":10,\"y\":50,\"w\":90,\"h\":12}}]}},\
         {{\"text\":\"你好\",\"x\":10,\"y\":100,\"w\":65,\"h\":20,\"words\":[\
         {{\"text\":\"你\",\"x\":10,\"y\":100,\"w\":30,\"h\":20}},\
         {{\"text\":\"好\",\"x\":45,\"y\":100,\"w\":30,\"h\":20}}]}}]}}\n"
    );
    assert_eq!(out, expected);
}

#[test]
fn an_image_without_text_is_not_a_failure() {
    let header = SAMPLE_TSV.lines().next().unwrap();
    let fake = FakeTesseract::new("cli-blank", &["eng"], &format!("{header}\n"));
    let (code, out, err) = go(&job(&[FIXTURE]), prefs(&fake));
    assert_eq!(code, 0);
    assert_eq!(out, "");
    assert!(err.contains("没有识别出文字"), "{err}");
    let (_, out, _) = go(&job(&[FIXTURE, "--json"]), prefs(&fake));
    assert!(out.contains("\"text\":\"\",\"lines\":[]"), "{out}");
}

// ---- 出错的时候 ----

#[test]
fn a_missing_input_is_a_usage_error() {
    let fake = FakeTesseract::new("cli-missing", &["eng"], &sample());
    let nowhere = std::env::temp_dir().join("pikna-cli-ocr-nowhere.png");
    let (code, out, err) = go(&job(&[nowhere.to_str().unwrap()]), prefs(&fake));
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("找不到"), "{err}");
    assert!(fake.calls().is_empty());
}

#[test]
fn a_file_that_is_not_an_image_fails_but_the_rest_go_on() {
    let dir = scratch("broken");
    let broken = dir.join("broken.png");
    fs::write(&broken, "this is not a picture").unwrap();
    let fake = FakeTesseract::new("cli-broken", &["eng"], &sample());
    let job = job(&[broken.to_str().unwrap(), FIXTURE]);
    let (code, out, err) = go(&job, prefs(&fake));
    assert_eq!(code, 1);
    assert!(err.contains("broken.png"), "{err}");
    // 好的那张照常识别
    assert!(
        out.ends_with(&format!("==> {FIXTURE} <==\n{SAMPLE_TEXT}\n")),
        "{out}"
    );
    assert_eq!(fake.calls().len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_engine_error_is_reported_per_image() {
    let fake = FakeTesseract::failing("cli-boom", &["eng"], "Error: out of cheese");
    let (code, out, err) = go(&job(&[FIXTURE, FIXTURE]), prefs(&fake));
    assert_eq!((code, out.as_str()), (1, ""));
    // 引擎出的错因图而异，每张都试：两张都说了
    assert_eq!(err.matches("out of cheese").count(), 2, "{err}");
}

#[test]
fn an_engine_that_is_not_there_is_said_once_and_the_rest_are_not_tried() {
    let prefs = Prefs {
        engine: Engine::Tesseract,
        languages: Vec::new(),
        tesseract: Some(std::env::temp_dir().join("pikna-cli-ocr-no-tesseract")),
    };
    let (code, out, err) = go(&job(&[FIXTURE, FIXTURE, FIXTURE]), prefs);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("tesseract"), "{err}");
}

#[test]
fn a_stopped_run_says_so_and_stops() {
    let fake = FakeTesseract::new("cli-stop", &["eng"], &sample());
    let stopped = AtomicBool::new(true);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execute(
        &job(&[FIXTURE, FIXTURE]),
        prefs(&fake),
        &mut out,
        &mut err,
        &stopped,
    );
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert_eq!(String::from_utf8(err).unwrap().lines().count(), 1);
    assert!(fake.calls().is_empty());
}

#[test]
fn only_paged_formats_have_a_second_page() {
    // 没有页的格式：第 1 页就是图本身；要第 2 页是错
    assert!(codec::load_first_frame(Path::new(FIXTURE), Some(0)).is_ok());
    assert!(codec::load_first_frame(Path::new(FIXTURE), None).is_ok());
    assert!(codec::load_first_frame(Path::new(FIXTURE), Some(1)).is_err());
}

// ---- 语言清单 ----

#[test]
fn the_language_list_names_the_engine_and_hides_what_is_not_a_language() {
    let fake = FakeTesseract::new("cli-list", &["eng", "chi_sim", "osd"], "");
    let (code, out, err) = go(&job(&["--list-languages"]), prefs(&fake));
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, "tesseract：\n  en  eng\n  zh-Hans  chi_sim\n");
}

#[test]
fn listing_with_no_engine_to_ask_fails() {
    let prefs = Prefs {
        engine: Engine::Tesseract,
        languages: Vec::new(),
        tesseract: Some(std::env::temp_dir().join("pikna-cli-ocr-no-tesseract")),
    };
    let (code, out, err) = go(&job(&["--list-languages"]), prefs);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("tesseract"), "{err}");
}

// ---- 写进文件 ----

#[test]
fn output_goes_to_the_file_and_an_existing_one_needs_overwrite() {
    let dir = scratch("file");
    let target = dir.join("text.txt");
    let fake = FakeTesseract::new("cli-file", &["eng"], &sample());
    let write = |extra: &[&str]| {
        let mut list = vec![FIXTURE, "-o", target.to_str().unwrap()];
        list.extend_from_slice(extra);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_with(&job(&list), prefs(&fake), &mut out, &mut err);
        // 写进文件的就不再打印
        assert!(out.is_empty());
        (code, String::from_utf8(err).unwrap())
    };
    // 新文件：写进去（UTF-8，不带 BOM）
    assert_eq!(write(&[]), (0, String::new()));
    assert_eq!(fs::read(&target).unwrap(), SAMPLE_TEXT.as_bytes());
    // 已经有了：不覆盖，也不识别
    fs::write(&target, "mine").unwrap();
    let before = fake.calls().len();
    let (code, err) = write(&[]);
    assert_eq!(code, 2);
    assert!(err.contains("--overwrite"), "{err}");
    assert_eq!(fs::read_to_string(&target).unwrap(), "mine");
    assert_eq!(fake.calls().len(), before);
    // --overwrite：换成新的
    assert_eq!(write(&["--overwrite"]), (0, String::new()));
    assert_eq!(fs::read_to_string(&target).unwrap(), SAMPLE_TEXT);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nothing_recognized_leaves_no_file_behind() {
    let dir = scratch("empty");
    let target = dir.join("text.txt");
    let fake = FakeTesseract::failing("cli-nofile", &["eng"], "Error: no");
    let job = job(&[FIXTURE, "-o", target.to_str().unwrap()]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run_with(&job, prefs(&fake), &mut out, &mut err), 1);
    assert!(!target.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn without_a_file_the_result_goes_to_standard_output() {
    let fake = FakeTesseract::new("cli-stdout", &["eng"], &sample());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        run_with(&job(&[FIXTURE]), prefs(&fake), &mut out, &mut err),
        0
    );
    assert_eq!(String::from_utf8(out).unwrap(), SAMPLE_TEXT);
    assert!(err.is_empty());
}

// ---- 英文 ----

#[test]
fn in_english_bad_command_lines_are_refused_in_english() {
    with_lang(Lang::En, || {
        let cases: [(&[&str], &str); 8] = [
            (&[], "ocr: no images given to recognize"),
            (
                &["a.png", "--engine", "cloud"],
                "unknown engine “cloud” (available: auto, system, tesseract)",
            ),
            (&["a.png", "--page", "two"], "is not an integer"),
            (&["a.png", "--bogus"], "ocr: unknown option “--bogus”"),
            (
                &["a.png", "--json", "--single"],
                "--json and --single can’t be used together",
            ),
            (
                &["a.png", "--list-languages"],
                "--list-languages takes no images",
            ),
            (&["a.png", "--json=yes"], "takes no argument"),
            (&["a.png", "-o"], "is missing its argument"),
        ];
        for (list, want) in cases {
            let why = fails(list);
            assert!(why.contains(want), "{list:?}：{why}");
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
    });
}

#[test]
fn in_english_what_goes_wrong_is_said_in_english() {
    // 没有识别出文字
    let header = SAMPLE_TSV.lines().next().unwrap();
    let blank = FakeTesseract::new("cli-blank-en", &["eng"], &format!("{header}\n"));
    let (code, out, err) = with_lang(Lang::En, || go(&job(&[FIXTURE]), prefs(&blank)));
    assert_eq!((code, out.as_str()), (0, ""));
    assert!(err.starts_with("pikna: no text recognized in "), "{err}");

    // 输入不在：用法问题
    let nowhere = std::env::temp_dir().join("pikna-cli-ocr-nowhere-en.png");
    let (code, out, err) = with_lang(Lang::En, || {
        go(&job(&[nowhere.to_str().unwrap()]), prefs(&blank))
    });
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("can’t find "), "{err}");

    // 停下来
    let stopped = AtomicBool::new(true);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = with_lang(Lang::En, || {
        execute(
            &job(&[FIXTURE, FIXTURE]),
            prefs(&blank),
            &mut out,
            &mut err,
            &stopped,
        )
    });
    assert_eq!(code, 1);
    assert_eq!(String::from_utf8(err).unwrap(), "pikna: cancelled\n");

    // 已有的输出文件不覆盖
    let dir = scratch("file-en");
    let target = dir.join("text.txt");
    fs::write(&target, "mine").unwrap();
    let fake = FakeTesseract::new("cli-file-en", &["eng"], &sample());
    let to_file = job(&[FIXTURE, "-o", target.to_str().unwrap()]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = with_lang(Lang::En, || {
        run_with(&to_file, prefs(&fake), &mut out, &mut err)
    });
    assert_eq!(code, 2);
    let err = String::from_utf8(err).unwrap();
    assert!(
        err.contains("already exists (add --overwrite to replace it)"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "mine");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn in_english_the_language_list_names_the_engine_with_a_colon() {
    let fake = FakeTesseract::new("cli-list-en", &["eng", "chi_sim", "osd"], "");
    let (code, out, err) = with_lang(Lang::En, || go(&job(&["--list-languages"]), prefs(&fake)));
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, "tesseract:\n  en  eng\n  zh-Hans  chi_sim\n");
}
