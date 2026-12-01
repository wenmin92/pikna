use std::time::Instant;

use super::*;
use crate::i18n::{with_lang, Lang};

#[test]
fn image_paths_are_handed_over_one_per_line() {
    let paths = [PathBuf::from("a b.png"), PathBuf::from("中文.png")];
    assert_eq!(join_paths(&paths), OsString::from("a b.png\n中文.png"));
    assert_eq!(join_paths(&paths[..1]), OsString::from("a b.png"));
    assert_eq!(join_paths(&[]), OsString::new());
}

#[test]
fn the_time_allowed_grows_with_the_number_of_tiles_up_to_a_ceiling() {
    let one = timeout_for(1);
    let many = timeout_for(5);
    assert!(many > one);
    assert!(
        one >= Duration::from_secs(60),
        "启动 PowerShell 与加载引擎要时间"
    );
    assert_eq!(timeout_for(10_000), Duration::from_secs(900));
}

#[test]
fn only_the_first_real_sentence_the_program_said_is_kept() {
    assert_eq!(first_complaint(b""), None);
    assert_eq!(first_complaint(b"\n  \r\n"), None);
    assert_eq!(
        first_complaint("\n  Error opening data file xx.traineddata  \nsecond".as_bytes()),
        Some("Error opening data file xx.traineddata".to_string())
    );
    // PowerShell 的 CLIXML 外壳不算
    assert_eq!(
        first_complaint(b"#< CLIXML\n<Objs Version=\"1.1.0.1\"></Objs>\n"),
        None
    );
    let long = "x".repeat(1000);
    assert_eq!(first_complaint(long.as_bytes()).map(|s| s.len()), Some(300));
}

#[test]
fn a_detail_follows_the_sentence_with_each_languages_own_colon() {
    let said = || Some("boom".to_string());
    assert_eq!(with_detail("没成".to_string(), None), "没成");
    assert_eq!(with_detail("没成".to_string(), said()), "没成：boom");
    with_lang(Lang::En, || {
        assert_eq!(with_detail("Failed".to_string(), None), "Failed");
        assert_eq!(with_detail("Failed".to_string(), said()), "Failed: boom");
    });
}

#[test]
fn a_program_that_is_not_there_makes_the_engine_unavailable() {
    let never = AtomicBool::new(false);
    let err = run(
        &mut Command::new("pikna-no-such-ocr-engine"),
        Duration::from_secs(5),
        &never,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Unavailable(_)), "{err:?}");
}

/// 一个要好几秒才退出的命令（各平台各自的写法）。
fn lingering() -> Command {
    if cfg!(windows) {
        let mut c = Command::new("ping");
        c.args(["-n", "6", "127.0.0.1"]);
        c
    } else {
        let mut c = Command::new("sleep");
        c.arg("5");
        c
    }
}

#[test]
fn a_run_that_is_told_to_stop_says_it_was_cancelled() {
    let stopped = AtomicBool::new(true);
    let started = Instant::now();
    let err = run(&mut lingering(), Duration::from_secs(30), &stopped).unwrap_err();
    assert_eq!(err, Error::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn a_run_that_takes_too_long_is_a_failure_that_says_so() {
    let never = AtomicBool::new(false);
    let err = run(&mut lingering(), Duration::from_millis(200), &never).unwrap_err();
    let Error::Failed(why) = err else {
        panic!("超时是失败，不是不可用");
    };
    assert!(why.contains("太久"), "{why}");
}

#[test]
fn a_timeout_is_explained_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let never = AtomicBool::new(false);
        let err = run(&mut lingering(), Duration::from_millis(200), &never).unwrap_err();
        // 这里的时限不到一秒，所以写的是 0 秒；真正用的时限最短也有一百秒（见 timeout_for）
        assert_eq!(
            err,
            Error::Failed("Recognition took too long (over 0 seconds) and was stopped".to_string())
        );
    });
}
