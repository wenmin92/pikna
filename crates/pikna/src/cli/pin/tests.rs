use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use pikna_raster::Bitmap;

use super::*;
use crate::encode::{self, Format};
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn job(list: &[&str]) -> Job {
    let mut all = vec!["pin"];
    all.extend_from_slice(list);
    match super::super::parse(&args(&all)) {
        Ok(Command::Pin(job)) => job,
        other => panic!("{list:?} 没解析成贴图命令：{other:?}"),
    }
}

fn fails(list: &[&str]) -> String {
    let mut all = vec!["pin"];
    all.extend_from_slice(list);
    match super::super::parse(&args(&all)) {
        Err(why) => why,
        Ok(command) => panic!("{list:?} 应当报错，却得到 {command:?}"),
    }
}

fn plain_job(inputs: Vec<OsString>) -> Job {
    Job {
        inputs,
        clipboard: false,
        page: None,
        at: None,
        zoom: None,
        opacity: None,
        border: None,
        on_top: None,
        toggle: false,
        restore: false,
    }
}

// ---- 解析 ----

#[test]
fn an_image_alone_means_all_defaults() {
    assert_eq!(job(&["a.png"]), plain_job(args(&["a.png"])));
}

#[test]
fn every_option_has_its_own_spelling() {
    let all = job(&[
        "-c",
        "a.png",
        "b.png",
        "--page",
        "3",
        "--at",
        "100,-20",
        "--zoom",
        "150%",
        "--opacity=80%",
        "--no-border",
        "--no-top",
    ]);
    assert_eq!(
        all,
        Job {
            inputs: args(&["a.png", "b.png"]),
            clipboard: true,
            page: Some(2),
            at: Some((100, -20)),
            zoom: Some(1.5),
            opacity: Some(80),
            border: Some(false),
            on_top: Some(false),
            toggle: false,
            restore: false,
        }
    );

    // 反过来：打开边框与总在最前（配置里关了的时候要它开），倍率不写 %、位置用等号
    let back = job(&["a.png", "--border", "--top", "--zoom=50", "--at=-5,7"]);
    assert_eq!(back.border, Some(true));
    assert_eq!(back.on_top, Some(true));
    assert_eq!(back.zoom, Some(0.5));
    assert_eq!(back.at, Some((-5, 7)));
    assert!(!back.clipboard);
}

#[test]
fn the_clipboard_alone_is_enough() {
    let clip = job(&["--clipboard"]);
    assert!(clip.clipboard);
    assert!(clip.inputs.is_empty());
}

#[test]
fn after_a_double_dash_everything_is_a_file_name() {
    assert_eq!(job(&["--", "-odd.png"]).inputs, args(&["-odd.png"]));
}

#[test]
fn bad_arguments_are_explained() {
    assert!(fails(&[]).contains("没有指定"), "{}", fails(&[]));
    assert!(fails(&["--page", "2"]).contains("没有指定"));
    for bad in ["10", "a,b", "1,2,3", "1;2", ",", "5,"] {
        let why = fails(&["a.png", "--at", bad]);
        assert!(why.contains("x,y"), "--at {bad}：{why}");
    }
    for bad in ["1", "0", "4000", "-5"] {
        let why = fails(&["a.png", "--zoom", bad]);
        assert!(why.contains("超出范围"), "--zoom {bad}：{why}");
    }
    assert!(fails(&["a.png", "--zoom", "big"]).contains("不是数字"));
    for bad in ["5", "101", "0"] {
        let why = fails(&["a.png", "--opacity", bad]);
        assert!(why.contains("超出范围"), "--opacity {bad}：{why}");
    }
    assert!(fails(&["a.png", "--opacity", "1.5"]).contains("不是整数"));
    assert!(fails(&["a.png", "--page", "0"]).contains("超出范围"));
    assert!(fails(&["a.png", "--wat"]).contains("不认识"));
    assert!(fails(&["a.png", "--clipboard=1"]).contains("不带参数"));
    assert!(fails(&["a.png", "--no-top=yes"]).contains("不带参数"));
    assert!(fails(&["a.png", "--zoom"]).contains("缺少参数"));
}

#[test]
fn the_limits_themselves_are_allowed() {
    assert_eq!(job(&["a.png", "--zoom", "2"]).zoom, Some(0.02));
    assert_eq!(job(&["a.png", "--zoom", "3200"]).zoom, Some(32.0));
    assert_eq!(job(&["a.png", "--opacity", "10"]).opacity, Some(10));
    assert_eq!(job(&["a.png", "--opacity", "100%"]).opacity, Some(100));
    assert_eq!(job(&["a.png", "--page", "1"]).page, Some(0));
}

#[test]
fn h_asks_for_the_help() {
    assert!(matches!(
        super::super::parse(&args(&["pin", "-h"])),
        Ok(Command::Help)
    ));
}

// ---- 执行 ----

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-cli-pin-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_png(path: &Path, w: usize, h: usize) {
    let bmp = Bitmap::from_argb(w, h, vec![0xFF33_6699; w * h], true);
    let frame = encode::Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    };
    let bytes = encode::encode(&[frame], Format::Png, &encode::Options::default()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// 交给贴图进程的东西：每张图的（大小，标题，位置，倍率），加上整批的设置。
type Launched = (
    Vec<((usize, usize), String, Option<(i32, i32)>, Option<f64>)>,
    Options,
);

/// 跑一个任务，贴图进程换成只记录收到了什么的假的；交回（退出码，输出，错误输出，收到的）。
fn go(
    job: &Job,
    configured: Options,
    launch: Result<(), String>,
) -> (i32, String, String, Vec<Launched>) {
    let seen: RefCell<Vec<Launched>> = RefCell::new(Vec::new());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execute(job, configured, &mut out, &mut err, &|pins, options| {
        let pins = pins
            .iter()
            .map(|p| ((p.bitmap.w, p.bitmap.h), p.title.clone(), p.at, p.zoom))
            .collect();
        seen.borrow_mut().push((pins, options));
        launch.clone()
    });
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
        seen.into_inner(),
    )
}

fn input(path: &Path) -> OsString {
    path.as_os_str().to_owned()
}

#[test]
fn readable_images_are_handed_over_with_the_requested_place_and_zoom() {
    let dir = scratch("handover");
    let (a, b) = (dir.join("a.png"), dir.join("b.png"));
    write_png(&a, 30, 20);
    write_png(&b, 10, 10);
    let mut all = plain_job(vec![input(&a), input(&b)]);
    all.at = Some((100, 50));
    all.zoom = Some(2.0);

    let (code, out, err, seen) = go(&all, Options::default(), Ok(()));
    assert_eq!(code, 0, "{err}");
    assert!(err.is_empty(), "{err}");
    assert!(out.contains("已贴出 2 张"), "{out}");
    assert_eq!(seen.len(), 1, "只该启动一次贴图进程");
    let (pins, options) = &seen[0];
    // 好几张依次错开，免得叠成一摞
    assert_eq!(
        pins,
        &vec![
            ((30, 20), "a.png".to_string(), Some((100, 50)), Some(2.0)),
            ((10, 10), "b.png".to_string(), Some((132, 82)), Some(2.0)),
        ]
    );
    assert_eq!(*options, Options::default());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn without_a_place_the_host_is_left_to_center_them() {
    let dir = scratch("nowhere");
    let a = dir.join("a.png");
    write_png(&a, 8, 8);
    let (code, _, _, seen) = go(&plain_job(vec![input(&a)]), Options::default(), Ok(()));
    assert_eq!(code, 0);
    assert_eq!(seen[0].0[0].2, None);
    assert_eq!(seen[0].0[0].3, None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn settings_fill_in_what_the_command_line_leaves_out() {
    let dir = scratch("settings");
    let a = dir.join("a.png");
    write_png(&a, 8, 8);
    let configured = Options {
        opacity: 70,
        border: false,
        on_top: false,
    };

    let (_, _, _, seen) = go(&plain_job(vec![input(&a)]), configured, Ok(()));
    assert_eq!(seen[0].1, configured);

    // 命令行上写了的盖过配置：opacity 只改它，边框与总在最前可以反过来打开
    let mut over = plain_job(vec![input(&a)]);
    over.opacity = Some(40);
    over.border = Some(true);
    over.on_top = Some(true);
    let (_, _, _, seen) = go(&over, configured, Ok(()));
    assert_eq!(
        seen[0].1,
        Options {
            opacity: 40,
            border: true,
            on_top: true,
        }
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_file_is_reported_and_the_others_are_still_pinned() {
    let dir = scratch("partial");
    let (good, bad) = (dir.join("good.png"), dir.join("bad.png"));
    write_png(&good, 12, 12);
    fs::write(&bad, b"this is not a picture").unwrap();

    let (code, out, err, seen) = go(
        &plain_job(vec![input(&bad), input(&good)]),
        Options::default(),
        Ok(()),
    );
    assert_eq!(code, 1, "有图没贴上，退出码要看得出来");
    assert!(err.contains("bad.png"), "{err}");
    assert!(out.contains("已贴出 1 张"), "{out}");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0.len(), 1);
    assert_eq!(seen[0].0[0].1, "good.png");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn when_nothing_can_be_read_the_host_is_not_started() {
    let dir = scratch("nothing");
    let bad = dir.join("bad.png");
    fs::write(&bad, b"not a picture either").unwrap();
    let (code, out, err, seen) = go(&plain_job(vec![input(&bad)]), Options::default(), Ok(()));
    assert_eq!(code, 1);
    assert!(err.contains("bad.png"), "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(seen.is_empty(), "一张也没有，不必拉起贴图进程");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_page_a_picture_does_not_have_is_a_failure_for_that_picture() {
    let dir = scratch("page");
    let a = dir.join("a.png");
    write_png(&a, 8, 8);
    let mut second = plain_job(vec![input(&a)]);
    second.page = Some(1);
    let (code, _, err, seen) = go(&second, Options::default(), Ok(()));
    assert_eq!(code, 1);
    assert!(err.contains("a.png"), "{err}");
    assert!(seen.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_host_that_cannot_start_is_a_failure_with_its_reason() {
    let dir = scratch("nohost");
    let a = dir.join("a.png");
    write_png(&a, 8, 8);
    let (code, out, err, _) = go(
        &plain_job(vec![input(&a)]),
        Options::default(),
        Err("没有图形界面".to_string()),
    );
    assert_eq!(code, 1);
    assert!(err.contains("贴不出来：没有图形界面"), "{err}");
    assert!(out.is_empty(), "没贴成就别说“已贴出”：{out}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_file_is_a_usage_error() {
    let dir = scratch("missing");
    let (code, out, err, seen) = go(
        &plain_job(vec![input(&dir.join("gone.png"))]),
        Options::default(),
        Ok(()),
    );
    assert_eq!(code, 2);
    assert!(err.contains("找不到"), "{err}");
    assert!(out.is_empty());
    assert!(seen.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_with_too_many_images_is_refused_before_any_is_decoded() {
    let dir = scratch("many");
    for i in 0..=MAX_PINS {
        // 里面是什么无所谓：数目超了，一张也不会去解码
        fs::write(dir.join(format!("{i:03}.png")), b"x").unwrap();
    }
    let (code, _, err, seen) = go(&plain_job(vec![input(&dir)]), Options::default(), Ok(()));
    assert_eq!(code, 2);
    assert!(err.contains(&format!("最多贴 {MAX_PINS} 张")), "{err}");
    assert!(!err.contains("000.png"), "不该去解码：{err}");
    assert!(seen.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn in_english_bad_arguments_are_explained_in_english() {
    with_lang(Lang::En, || {
        let cases: [(&[&str], &str); 9] = [
            (&[], "no images given to pin"),
            (&["a.png", "--at", "10"], "write “10” as x,y"),
            (&["a.png", "--zoom", "1"], "is out of range"),
            (&["a.png", "--zoom", "big"], "is not a number"),
            (&["a.png", "--opacity", "1.5"], "is not an integer"),
            (&["a.png", "--wat"], "unknown option “--wat”"),
            (&["a.png", "--clipboard=1"], "takes no argument"),
            (&["a.png", "--zoom"], "is missing its argument"),
            (&["a.png", "--page", "0"], "is out of range"),
        ];
        for (list, want) in cases {
            let why = fails(list);
            assert!(why.contains(want), "{list:?}：{why}");
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
    });
}

#[test]
fn in_english_the_outcome_of_pinning_is_told_in_english() {
    let dir = scratch("english");
    let (a, b) = (dir.join("a.png"), dir.join("b.png"));
    write_png(&a, 30, 20);
    write_png(&b, 10, 10);

    with_lang(Lang::En, || {
        let (code, out, err, _) = go(
            &plain_job(vec![input(&a), input(&b)]),
            Options::default(),
            Ok(()),
        );
        assert_eq!((code, err.as_str()), (0, ""));
        assert_eq!(out.trim_end(), "Pinned 2 images");

        let (_, out, _, _) = go(&plain_job(vec![input(&a)]), Options::default(), Ok(()));
        assert_eq!(out.trim_end(), "Pinned 1 image");

        // 贴图进程起不来：原话接在后面
        let (code, out, err, _) = go(
            &plain_job(vec![input(&a)]),
            Options::default(),
            Err("no display".to_string()),
        );
        assert_eq!(code, 1);
        assert!(err.contains("pikna: can’t pin: no display"), "{err}");
        assert!(out.is_empty(), "{out}");

        // 文件不在：用法问题
        let (code, _, err, _) = go(
            &plain_job(vec![input(&dir.join("gone.png"))]),
            Options::default(),
            Ok(()),
        );
        assert_eq!(code, 2);
        assert!(err.starts_with("pikna: "), "{err}");
        assert!(!has_cjk(&err), "{err}");
    });

    // 一个文件夹里的图太多：数目写在话里
    let many = scratch("english-many");
    for i in 0..=MAX_PINS {
        fs::write(many.join(format!("{i:03}.png")), b"x").unwrap();
    }
    with_lang(Lang::En, || {
        let (code, _, err, seen) = go(&plain_job(vec![input(&many)]), Options::default(), Ok(()));
        assert_eq!(code, 2);
        assert!(
            err.contains(&format!(
                "found {} images; at most {MAX_PINS} can be pinned at a time",
                MAX_PINS + 1
            )),
            "{err}"
        );
        assert!(seen.is_empty());
    });
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&many);
}
