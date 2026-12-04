use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

/// 一个会失败退出的命令、一个迟迟不退出的命令（各平台各自的写法）。
fn failing() -> Command {
    let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    c.args(if cfg!(windows) {
        ["/c", "exit 3"]
    } else {
        ["-c", "exit 3"]
    });
    c
}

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

/// 往错误输出里说一句话（前面还有空行）再失败的命令。
fn complaining() -> Command {
    let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    c.args(if cfg!(windows) {
        ["/c", "echo. 1>&2 & echo no printer 1>&2 & exit 3"]
    } else {
        ["-c", "echo >&2; echo no printer >&2; exit 3"]
    });
    c
}

fn succeeding() -> Command {
    let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    c.args(if cfg!(windows) {
        ["/c", "exit 0"]
    } else {
        ["-c", "exit 0"]
    });
    c
}

/// 往标准输出打一行 hello 再成功退出的命令。
fn printing() -> Command {
    let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    c.args(if cfg!(windows) {
        ["/c", "echo hello"]
    } else {
        ["-c", "echo hello"]
    });
    c
}

#[test]
fn running_a_tool_reports_missing_failed_and_stuck_programs() {
    let secs = |n| Duration::from_secs(n);
    let err = run_with_input(
        &mut Command::new("pikna-no-such-external-tool"),
        b"x",
        secs(1),
    )
    .unwrap_err();
    assert!(err.contains("pikna-no-such-external-tool"), "{err}");

    let err = run_with_input(&mut failing(), b"x", secs(5)).unwrap_err();
    assert!(err.contains("没有成功"), "{err}");

    let started = std::time::Instant::now();
    let err = run_with_input(&mut lingering(), b"", Duration::from_millis(200)).unwrap_err();
    assert!(err.contains("迟迟"), "{err}");
    assert!(started.elapsed() < secs(4), "到点就该杀掉它");
}

#[test]
fn a_failed_tool_can_say_why_in_its_own_words() {
    let secs = Duration::from_secs(5);
    let err = run_explaining(&mut complaining(), secs).unwrap_err();
    assert!(err.contains("没有成功"), "{err}");
    assert!(
        err.ends_with("：no printer"),
        "空行跳过，说了什么就带什么：{err}"
    );

    // 什么也没说就失败了：只有退出状态
    let err = run_explaining(&mut failing(), secs).unwrap_err();
    assert!(err.contains("没有成功") && !err.contains('：'), "{err}");

    // 成功了不吭声；找不到、卡住的程序与平常一样报
    assert_eq!(run_explaining(&mut succeeding(), secs), Ok(()));
    let err = run_explaining(&mut Command::new("pikna-no-such-external-tool"), secs).unwrap_err();
    assert!(err.contains("无法启动"), "{err}");
    let err = run_explaining(&mut lingering(), Duration::from_millis(200)).unwrap_err();
    assert!(err.contains("迟迟"), "{err}");
}

#[test]
fn what_a_tool_prints_is_collected_up_to_the_limit() {
    let secs = Duration::from_secs(5);
    let out = run_capture(&mut printing(), secs, 1000).unwrap().unwrap();
    assert_eq!(String::from_utf8_lossy(&out).trim(), "hello");
    // 只留开头 `limit` 个字节，多出来的照读不误，程序照样正常结束
    assert_eq!(
        run_capture(&mut printing(), secs, 3),
        Ok(Some(b"hel".to_vec()))
    );
    assert_eq!(run_capture(&mut printing(), secs, 0), Ok(Some(Vec::new())));
}

#[test]
fn a_tool_that_fails_has_no_output_but_a_missing_or_stuck_one_is_an_error() {
    let secs = Duration::from_secs(5);
    // 失败退出（读剪贴板的程序在里面没有文字时就这样）：没有东西，但不算出错
    assert_eq!(run_capture(&mut failing(), secs, 100), Ok(None));
    let err = run_capture(&mut Command::new("pikna-no-such-external-tool"), secs, 100).unwrap_err();
    assert!(err.contains("无法启动"), "{err}");
    let started = std::time::Instant::now();
    let err = run_capture(&mut lingering(), Duration::from_millis(200), 100).unwrap_err();
    assert!(err.contains("迟迟"), "{err}");
    assert!(started.elapsed() < secs, "到点就该杀掉它");
}

/// 往标准输出与错误输出各说一句话，再以失败状态退出的命令。
fn talking() -> Command {
    let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    c.args(if cfg!(windows) {
        ["/c", "echo said-out& echo said-err 1>&2& exit 3"]
    } else {
        ["-c", "echo said-out; echo said-err >&2; exit 3"]
    });
    c
}

#[test]
fn a_collected_run_hands_back_both_outputs_and_the_status_whatever_it_was() {
    let secs = Duration::from_secs(5);
    let never = AtomicBool::new(false);
    let done = run_collect(&mut talking(), secs, &never, 1000).unwrap();
    assert_eq!(done.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&done.stdout).trim(), "said-out");
    assert_eq!(String::from_utf8_lossy(&done.stderr).trim(), "said-err");
    // 只留开头 `limit` 个字节（两路各自算），多出来的照读不误
    let cut = run_collect(&mut talking(), secs, &never, 4).unwrap();
    assert_eq!(cut.stdout, b"said");
    assert_eq!(cut.stderr, b"said");
    assert!(run_collect(&mut succeeding(), secs, &never, 10)
        .unwrap()
        .status
        .success());
}

#[test]
fn a_collected_run_that_cannot_start_or_never_ends_is_an_error() {
    let never = AtomicBool::new(false);
    let secs = Duration::from_secs(5);
    let Err(Stopped::Start(why)) = run_collect(
        &mut Command::new("pikna-no-such-external-tool"),
        secs,
        &never,
        10,
    ) else {
        panic!("找不到的程序应当是启动失败");
    };
    assert!(why.contains("pikna-no-such-external-tool"), "{why}");

    let started = std::time::Instant::now();
    let stopped = run_collect(&mut lingering(), Duration::from_millis(200), &never, 10);
    assert_eq!(stopped.unwrap_err(), Stopped::Timeout);
    assert!(started.elapsed() < secs, "到点就该杀掉它");
}

#[test]
fn a_collected_run_stops_at_once_when_told_to() {
    let secs = Duration::from_secs(30);
    // 一开始就叫停：连等都不用等
    let stopped = AtomicBool::new(true);
    let started = std::time::Instant::now();
    assert_eq!(
        run_collect(&mut lingering(), secs, &stopped, 10).unwrap_err(),
        Stopped::Cancelled
    );
    assert!(started.elapsed() < Duration::from_secs(4));

    // 跑到一半被叫停
    let flag = Arc::new(AtomicBool::new(false));
    let setter = flag.clone();
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        setter.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    assert_eq!(
        run_collect(&mut lingering(), secs, &flag, 10).unwrap_err(),
        Stopped::Cancelled
    );
    handle.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(4), "叫停就该杀掉它");
}

#[test]
fn the_ordinary_runner_does_not_collect_what_a_tool_says() {
    let err = run_with_input(&mut complaining(), b"", Duration::from_secs(5)).unwrap_err();
    assert!(
        err.contains("没有成功") && !err.contains("no printer"),
        "{err}"
    );
}

#[test]
fn a_start_failure_is_recognized_whatever_the_language_it_was_said_in() {
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            let why = start_failure("lp", &io::Error::from(io::ErrorKind::NotFound));
            assert!(is_start_failure(&why), "{lang:?}：{why}");
            // 别的话不算：卡住、没成功、空话
            for other in [
                tr_fmt!("{program} 迟迟没有结束", program = "lp"),
                tr_fmt!("{program} 没有成功（{status}）", program = "lp", status = 1),
                String::new(),
            ] {
                assert!(!is_start_failure(&other), "{lang:?}：{other}");
            }
        });
    }
    // 话里的程序名不影响认：程序名只是接在固定的开头后面
    with_lang(Lang::En, || {
        assert_eq!(
            start_failure("dbus-send", &io::Error::other("gone")),
            "Can’t start dbus-send: gone"
        );
        assert!(is_start_failure("Can’t start anything at all"));
    });
}

#[test]
fn why_a_program_would_not_start_is_said_in_the_interface_language() {
    let missing = io::Error::from(io::ErrorKind::NotFound);
    assert_eq!(
        with_lang(Lang::Zh, || start_failure("lp", &missing)),
        "无法启动 lp：找不到这个文件"
    );
    assert_eq!(
        with_lang(Lang::En, || start_failure("lp", &missing)),
        "Can’t start lp: File not found"
    );
}

#[test]
fn in_english_the_runner_reports_in_english() {
    with_lang(Lang::En, || {
        let secs = Duration::from_secs(5);
        let err = run_with_input(&mut failing(), b"x", secs).unwrap_err();
        assert!(err.contains(" failed (") && !has_cjk(&err), "{err}");

        // 说了什么就带什么：状态在括号里，原话接在冒号后面
        let err = run_explaining(&mut complaining(), secs).unwrap_err();
        assert!(err.ends_with("): no printer"), "{err}");
        assert!(!has_cjk(&err), "{err}");

        // 系统自己的报错可能是本地语言，所以只看我们说的那一头
        let err =
            run_explaining(&mut Command::new("pikna-no-such-external-tool"), secs).unwrap_err();
        assert!(
            err.starts_with("Can’t start pikna-no-such-external-tool: "),
            "{err}"
        );

        let err = run_with_input(&mut lingering(), b"", Duration::from_millis(200)).unwrap_err();
        assert!(err.ends_with(" is taking too long to finish"), "{err}");
    });
}

#[test]
fn only_the_first_line_that_says_something_is_kept_and_it_is_kept_short() {
    assert_eq!(first_line(""), None);
    assert_eq!(first_line(" \r\n\t\n"), None);
    assert_eq!(
        first_line("\n  lp: no default destination \nsecond line\n"),
        Some("lp: no default destination".to_string())
    );
    let long = "x".repeat(REASON_CHARS * 3);
    assert_eq!(
        first_line(&long).map(|s| s.chars().count()),
        Some(REASON_CHARS)
    );
    // 按字截断，不会切坏汉字
    let han = "错".repeat(REASON_CHARS + 5);
    assert_eq!(first_line(&han), Some("错".repeat(REASON_CHARS)));
}

#[cfg(unix)]
#[test]
fn the_data_reaches_the_tools_standard_input() {
    let out = std::env::temp_dir().join(format!("pikna-runner-test-{}", std::process::id()));
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("cat > '{}'", out.display()));
    run_with_input(&mut cmd, b"PNG bytes here", Duration::from_secs(5)).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"PNG bytes here");
    let _ = std::fs::remove_file(&out);
}
