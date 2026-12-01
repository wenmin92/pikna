//! 启动器的整体行为：把启动器和替身（fake/main.rs）拷进一个临时文件夹，当真去跑，
//! 看参数、输入输出、退出码，以及等不等。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

/// 发布时启动器叫 pikna.com；Cargo 给不出 .com 的文件名，所以测试里也是拷一份改名。
const LAUNCHER: &str = if cfg!(windows) {
    "pikna.com"
} else {
    "pikna-com"
};
/// 启动器要找的程序（替身冒充它）。
const TARGET: &str = if cfg!(windows) { "pikna.exe" } else { "pikna" };

/// 指定启动器说中文还是英文的环境变量（不指定就看运行测试的这台机器的显示语言，结果会随机器变）。
const LANG_VAR: &str = "PIKNA_LANG";

/// 等一件事最长等多久：机器再忙也够，真出了岔子也不会一直挂着。
const PATIENCE: Duration = Duration::from_secs(30);

/// 临时的“安装目录”都建在 Cargo 给集成测试备的 target/tmp 里：与被测程序在同一个文件系统上，才好用硬链接
/// （见 [`place`]）；系统的临时目录有时是另一个文件系统（比如 tmpfs）。
const BASE: &str = env!("CARGO_TARGET_TMPDIR");

/// 把程序放进测试目录。不用拷贝：拷贝要先以“写”的方式打开目标文件，各个测试并行跑，别的线程恰好在这时起子进程的话，
/// 子进程在 exec 之前还带着这个写入的文件描述符，新拷出来的程序就会被系统判为“正忙”（ETXTBSY，`Text file busy`），
/// 启动不了——机器忙的时候真会撞上。硬链接没有“写”这一步；链不了（跨了文件系统）才退回拷贝。
fn place(from: &str, to: &Path) {
    if fs::hard_link(from, to).is_err() {
        fs::copy(from, to).expect("拷程序");
    }
}

/// 一个临时的“安装目录”：启动器，旁边的替身，和放口令文件的地方。
struct Install {
    dir: PathBuf,
}

impl Install {
    fn new() -> Install {
        let install = Install::bare();
        place(env!("CARGO_BIN_EXE_fake-pikna"), &install.dir.join(TARGET));
        install
    }

    /// 只有启动器，旁边没有 pikna.exe。
    fn bare() -> Install {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = Path::new(BASE).join(format!(
            "pikna-com-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("建临时目录");
        place(env!("CARGO_BIN_EXE_pikna-com"), &dir.join(LAUNCHER));
        Install { dir }
    }

    fn launcher(&self) -> Command {
        Command::new(self.dir.join(LAUNCHER))
    }

    /// 替身与测试之间传话的文件夹：替身在里面建 started 与 finished，测试建 release 放它走。
    fn gate(&self) -> PathBuf {
        let gate = self.dir.join("gate");
        fs::create_dir_all(&gate).expect("建 gate");
        gate
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        // 替身还在跑的话删不掉（Windows），也无妨：临时目录而已
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(
            began.elapsed() < PATIENCE,
            "等了 {PATIENCE:?} 还没有：{what}"
        );
        sleep(Duration::from_millis(20));
    }
}

fn wait_for_exit(child: &mut Child) -> ExitStatus {
    let began = Instant::now();
    loop {
        if let Some(status) = child.try_wait().expect("查进程") {
            return status;
        }
        assert!(
            began.elapsed() < PATIENCE,
            "等了 {PATIENCE:?}，启动器还没退出"
        );
        sleep(Duration::from_millis(20));
    }
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("输出不是 UTF-8")
}

fn touch(path: &Path) {
    fs::write(path, b"").expect("建文件");
}

#[test]
fn a_command_is_waited_for_and_its_exit_code_comes_back() {
    let install = Install::new();
    let gate = install.gate();
    let mut launcher = install
        .launcher()
        .args(["convert", "hold"])
        .arg(&gate)
        .args(["exit", "7"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("启动启动器");

    wait_until("替身开跑", || gate.join("started").exists());
    // 替身还在等着放行：启动器不该已经走了
    sleep(Duration::from_millis(300));
    assert!(
        launcher.try_wait().expect("查进程").is_none(),
        "启动器没等替身就走了"
    );

    touch(&gate.join("release"));
    let status = wait_for_exit(&mut launcher);
    assert_eq!(status.code(), Some(7));
    assert!(gate.join("finished").exists(), "启动器走的时候替身还没做完");
}

/// 终端里按 Ctrl+C / Ctrl+Break，整个控制台上的程序都会收到。启动器要等 pikna.exe 收完场再走，
/// 不然提示符会赶在它前面回来，它的输出还在往终端里写。替身装作“结束不了”（deaf），
/// 看启动器是不是被带走了。
#[cfg(windows)]
#[test]
fn ctrl_break_does_not_take_the_launcher_away_before_pikna_is_done() {
    use std::os::windows::process::CommandExt;

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CTRL_BREAK_EVENT: u32 = 1;

    #[link(name = "kernel32")]
    extern "system" {
        fn GenerateConsoleCtrlEvent(event: u32, process_group: u32) -> i32;
    }

    let install = Install::new();
    let gate = install.gate();
    // 启动器自成一个进程组，Ctrl+Break 只发给这一组（测试程序自己不受影响）
    let mut launcher = install
        .launcher()
        .args(["convert", "deaf", "hold"])
        .arg(&gate)
        .args(["exit", "7"])
        .creation_flags(CREATE_NEW_PROCESS_GROUP)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("启动启动器");
    wait_until("替身开跑", || gate.join("started").exists());

    // SAFETY: 标准的 Win32 调用；进程组号就是启动器的进程号。
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, launcher.id()) };
    assert_ne!(sent, 0, "发不出 Ctrl+Break：测试程序没有控制台？");
    sleep(Duration::from_millis(500));
    assert!(
        launcher.try_wait().expect("查进程").is_none(),
        "Ctrl+Break 把启动器先带走了"
    );

    touch(&gate.join("release"));
    assert_eq!(wait_for_exit(&mut launcher).code(), Some(7));
}

#[test]
fn output_goes_to_the_same_streams_and_success_is_zero() {
    let install = Install::new();

    let out = install
        .launcher()
        .args([
            "convert",
            "say",
            "你好 world",
            "warn",
            "出错了",
            "exit",
            "3",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("启动启动器");
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(text(out.stdout), "你好 world\n");
    assert_eq!(text(out.stderr), "出错了\n");

    let out = install
        .launcher()
        .args(["--help", "say", "ok"])
        .stdin(Stdio::null())
        .output()
        .expect("启动启动器");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(out.stdout), "ok\n");
    assert!(out.stderr.is_empty());
}

#[test]
fn input_is_passed_through_untouched() {
    let install = Install::new();
    // 各种字节都有，还要大过管道的缓冲，才看得出有没有被动过
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 31 % 256) as u8).collect();

    let mut launcher = install
        .launcher()
        .args(["config", "cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动启动器");
    let mut input = launcher.stdin.take().expect("标准输入");
    let to_send = data.clone();
    let writer = thread::spawn(move || input.write_all(&to_send).expect("写标准输入"));

    let out: Output = launcher.wait_with_output().expect("等启动器");
    writer.join().expect("写入线程");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, data);
}

#[test]
fn arguments_arrive_exactly_as_typed() {
    let install = Install::new();
    let tricky = [
        "a b",
        "say \"hi\"",
        "end\\",
        "\\\\server\\share",
        "中文 名.png",
        "",
        "tab\there",
        "--page",
        "-",
        "%PATH%",
        "*.png",
        "'single'",
    ];

    let out = install
        .launcher()
        .arg("convert")
        .args(tricky)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .expect("启动启动器");
    assert_eq!(out.status.code(), Some(0));

    let mut expected = vec!["[convert]".to_string()];
    expected.extend(tricky.iter().map(|arg| format!("[{arg}]")));
    expected.push("[list]".to_string());
    let got = text(out.stdout);
    assert_eq!(got.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn opening_an_image_does_not_wait_and_does_not_hold_the_pipes() {
    let install = Install::new();
    let gate = install.gate();
    let log = gate.join("args.log");

    // 管道接着标准输出与标准错误，就像 `$x = pikna 图.png`：
    // 启动器一走，管道就该读到头；若窗口程序攥着另一头，这里就等到它关窗口了
    let launcher = install
        .launcher()
        .env("FAKE_PIKNA_LOG", &log)
        .args(["photo.jpg", "hold"])
        .arg(&gate)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动启动器");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(launcher.wait_with_output());
    });
    let out = receiver
        .recv_timeout(Duration::from_secs(20))
        .expect("启动器没有马上走，或者把终端的管道交给了窗口程序")
        .expect("等启动器");

    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty() && out.stderr.is_empty());

    // 这时窗口程序在不在跑？在，而且还没得到放行
    wait_until("替身开跑", || gate.join("started").exists());
    assert!(!gate.join("finished").exists(), "替身该还在等放行");
    touch(&gate.join("release"));
    wait_until("替身做完", || gate.join("finished").exists());

    // 参数一个不差地到了它那里
    let args = fs::read_to_string(&log).expect("读参数记录");
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        ["photo.jpg", "hold", &gate.display().to_string()]
    );
}

#[test]
fn no_arguments_opens_the_window_too() {
    let install = Install::new();
    let log = install.dir.join("args.log");

    let status = install
        .launcher()
        .env("FAKE_PIKNA_LOG", &log)
        .stdin(Stdio::null())
        .status()
        .expect("启动启动器");
    assert_eq!(status.code(), Some(0));

    wait_until("替身记下参数", || log.exists());
    assert_eq!(fs::read_to_string(&log).expect("读参数记录"), "");
}

#[test]
fn a_missing_pikna_is_reported_and_exits_127() {
    let install = Install::bare();

    for args in [&["convert", "x.png"][..], &["x.png"][..], &[][..]] {
        let out = install
            .launcher()
            .env(LANG_VAR, "zh")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("启动启动器");
        assert_eq!(out.status.code(), Some(127), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let why = text(out.stderr);
        assert!(why.starts_with("pikna.com：找不到 "), "{why}");
        assert!(why.contains(TARGET), "{why}");
        assert!(why.contains("同一个文件夹"), "{why}");
    }
}

#[test]
fn a_missing_pikna_is_reported_in_english_when_asked_to() {
    let install = Install::bare();

    for args in [&["convert", "x.png"][..], &["x.png"][..], &[][..]] {
        let out = install
            .launcher()
            .env(LANG_VAR, "en")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("启动启动器");
        assert_eq!(out.status.code(), Some(127), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let why = text(out.stderr);
        assert!(why.starts_with("pikna.com: Cannot find "), "{why}");
        assert!(why.contains(TARGET), "{why}");
        assert!(why.contains("same folder"), "{why}");
        // 路径是临时目录的，没有汉字；整条话里不该有中文字符与中文标点
        assert!(
            !why.chars().any(|c| ('\u{2e80}'..='\u{9fff}').contains(&c)
                || ('\u{ff00}'..='\u{ffef}').contains(&c)),
            "{why}"
        );
    }
}

#[test]
fn a_pikna_that_cannot_run_is_reported_and_exits_127() {
    let install = Install::bare();
    // 不是可执行文件：Windows 报“不是有效的 Win32 应用程序”，别的系统报没有执行权限
    fs::write(install.dir.join(TARGET), b"not a program").expect("放个假文件");

    for args in [&["convert", "x.png"][..], &["x.png"][..]] {
        let out = install
            .launcher()
            .env(LANG_VAR, "zh")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("启动启动器");
        assert_eq!(out.status.code(), Some(127), "{args:?}");
        let why = text(out.stderr);
        assert!(why.starts_with("pikna.com：启动不了 "), "{why}");
        assert!(why.contains(TARGET), "{why}");
    }
}

#[test]
fn a_pikna_that_cannot_run_is_reported_in_english_when_asked_to() {
    let install = Install::bare();
    fs::write(install.dir.join(TARGET), b"not a program").expect("放个假文件");

    for args in [&["convert", "x.png"][..], &["x.png"][..]] {
        let out = install
            .launcher()
            .env(LANG_VAR, "en")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("启动启动器");
        assert_eq!(out.status.code(), Some(127), "{args:?}");
        // 后面跟着系统自己给的原因，那是系统的语言；这里只看启动器说的那头
        let why = text(out.stderr);
        assert!(why.starts_with("pikna.com: Cannot start "), "{why}");
        assert!(why.contains(TARGET), "{why}");
    }
}

#[test]
fn the_working_directory_is_kept() {
    let install = Install::new();
    let elsewhere = install.dir.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("建目录");

    // 相对路径要照用户所在的目录解析：启动器不换目录，替身看到的就是同一个
    let out = install
        .launcher()
        .current_dir(&elsewhere)
        .args(["convert", "cwd"])
        .stdin(Stdio::null())
        .output()
        .expect("启动启动器");
    assert_eq!(out.status.code(), Some(0));
    let cwd = text(out.stdout);
    assert_eq!(
        fs::canonicalize(cwd.trim()).expect("规范化"),
        fs::canonicalize(&elsewhere).expect("规范化")
    );
}
