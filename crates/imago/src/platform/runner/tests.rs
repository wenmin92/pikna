use std::process::Command;
use std::time::Duration;

use super::*;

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

#[test]
fn running_a_tool_reports_missing_failed_and_stuck_programs() {
    let secs = |n| Duration::from_secs(n);
    let err = run_with_input(
        &mut Command::new("imago-no-such-external-tool"),
        b"x",
        secs(1),
    )
    .unwrap_err();
    assert!(err.contains("imago-no-such-external-tool"), "{err}");

    let err = run_with_input(&mut failing(), b"x", secs(5)).unwrap_err();
    assert!(err.contains("没有成功"), "{err}");

    let started = std::time::Instant::now();
    let err = run_with_input(&mut lingering(), b"", Duration::from_millis(200)).unwrap_err();
    assert!(err.contains("迟迟"), "{err}");
    assert!(started.elapsed() < secs(4), "到点就该杀掉它");
}

#[cfg(unix)]
#[test]
fn the_data_reaches_the_tools_standard_input() {
    let out = std::env::temp_dir().join(format!("imago-runner-test-{}", std::process::id()));
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("cat > '{}'", out.display()));
    run_with_input(&mut cmd, b"PNG bytes here", Duration::from_secs(5)).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"PNG bytes here");
    let _ = std::fs::remove_file(&out);
}
