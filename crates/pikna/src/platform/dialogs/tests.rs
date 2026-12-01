use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn filter(label: &str, exts: &[&str]) -> FileFilter {
    FileFilter::new(label, exts)
}

fn open_request() -> Request {
    Request::Open {
        filters: vec![
            filter("图像与压缩包", &["jpg", "png", "zip"]),
            filter("压缩包", &["zip"]),
        ],
        current: Some(PathBuf::from("/home/me/pics/a.jpg")),
    }
}

fn save_request(start: Option<&str>) -> Request {
    Request::Save {
        filters: vec![filter("PNG", &["png"]), filter("JPEG", &["jpg"])],
        name: "photo (2).png".to_string(),
        start: start.map(PathBuf::from),
        selected: 1,
    }
}

fn strings(args: Vec<OsString>) -> Vec<String> {
    args.into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn zenity_open_lists_each_filter_in_both_cases_and_starts_at_the_current_file() {
    let args = strings(zenity_args(&open_request(), None));
    assert_eq!(args[0], "--file-selection");
    assert_eq!(args[1], "--title=打开图像或压缩包");
    assert!(
        args.contains(&"--filename=/home/me/pics/a.jpg".to_string()),
        "给当前文件而不是文件夹，GTK 4 才会进到那个文件夹里：{args:?}"
    );
    assert!(args
        .contains(&"--file-filter=图像与压缩包 | *.jpg *.JPG *.png *.PNG *.zip *.ZIP".to_string()));
    assert!(args.contains(&"--file-filter=压缩包 | *.zip *.ZIP".to_string()));
    assert!(!args.iter().any(|a| a == "--save" || a == "--directory"));
    assert!(
        !args.iter().any(|a| a.starts_with("--attach")),
        "没给父窗口就不挂"
    );
}

#[test]
fn zenity_save_prefills_the_whole_path_and_asks_before_overwriting() {
    let args = strings(zenity_args(&save_request(Some("/tmp/out")), None));
    assert!(args.contains(&"--save".to_string()));
    assert!(args.contains(&"--confirm-overwrite".to_string()));
    assert!(
        args.contains(&"--filename=/tmp/out/photo (2).png".to_string()),
        "{args:?}"
    );
    assert!(
        !args.iter().any(|a| a.starts_with("--file-filter")),
        "保存对话框不放过滤项（让人在文件名里写扩展名）"
    );
    // 没有起始文件夹：只预填文件名
    let args = strings(zenity_args(&save_request(None), None));
    assert!(args.contains(&"--filename=photo (2).png".to_string()));
}

#[test]
fn zenity_folder_mode_and_attaching_to_the_parent_window() {
    let req = Request::Folder {
        start: Some(PathBuf::from("/data/")),
    };
    let args = strings(zenity_args(&req, Some(0x3A00007)));
    assert!(args.contains(&"--directory".to_string()));
    assert!(
        args.contains(&"--filename=/data/".to_string()),
        "已有斜杠不重复加：{args:?}"
    );
    assert!(args.contains(&"--modal".to_string()));
    assert!(args.contains(&format!("--attach={}", 0x3A00007u64)));
    let args = strings(zenity_args(&Request::Folder { start: None }, None));
    assert!(!args.iter().any(|a| a.starts_with("--filename")));
}

#[test]
fn kdialog_commands_per_mode() {
    let args = strings(kdialog_args(&open_request(), Some(77)));
    assert_eq!(
        &args[..4],
        ["--title", "打开图像或压缩包", "--attach", "77"]
    );
    assert_eq!(args[4], "--getopenfilename");
    assert_eq!(args[5], "/home/me/pics/a.jpg");
    assert_eq!(args[6], "*.jpg *.png *.zip|图像与压缩包\n*.zip|压缩包");

    let args = strings(kdialog_args(&save_request(Some("/tmp/out")), None));
    assert_eq!(
        args,
        [
            "--title",
            "另存为",
            "--getsavefilename",
            "/tmp/out/photo (2).png"
        ]
    );

    let args = strings(kdialog_args(&Request::Folder { start: None }, None));
    assert_eq!(
        args,
        ["--title", "选择文件夹", "--getexistingdirectory", "."]
    );

    // 没有过滤项就不传空的过滤参数
    let req = Request::Open {
        filters: vec![],
        current: None,
    };
    let args = strings(kdialog_args(&req, None));
    assert_eq!(
        args,
        ["--title", "打开图像或压缩包", "--getopenfilename", "."]
    );
}

#[test]
fn applescript_quotes_what_needs_quoting_and_runs_inside_system_events() {
    assert_eq!(applescript_quote(r#"a"b\c"#), r#""a\"b\\c""#);

    // 起始文件夹存在才写“默认位置”
    let here = std::env::temp_dir();
    let req = Request::Folder {
        start: Some(here.clone()),
    };
    let lines = osascript_lines(&req);
    assert_eq!(lines.first().unwrap(), "tell application \"System Events\"");
    assert_eq!(lines[1], "activate");
    assert_eq!(lines.last().unwrap(), "end tell");
    assert!(lines[2].starts_with(
        "POSIX path of (choose folder with prompt \"选择文件夹\" default location POSIX file \""
    ));
    let gone = Request::Folder {
        start: Some(here.join("pikna-no-such-folder-xyz")),
    };
    assert!(!osascript_lines(&gone)[2].contains("default location"));

    // 打开：只列第一组过滤的扩展名
    let lines = osascript_lines(&Request::Open {
        filters: vec![filter("图像", &["jpg", "png"]), filter("压缩包", &["zip"])],
        current: None,
    });
    assert_eq!(
        lines[2],
        "POSIX path of (choose file with prompt \"打开图像或压缩包\" of type {\"jpg\", \"png\"})"
    );
    // 双扩展名只取最后一段，重复的合并
    let lines = osascript_lines(&Request::Open {
        filters: vec![filter(
            "全部",
            &["jpg", "tgz", "tar.gz", "gz", "tar.xz", "7z"],
        )],
        current: None,
    });
    assert_eq!(
        lines[2],
        "POSIX path of (choose file with prompt \"打开图像或压缩包\" of type {\"jpg\", \"tgz\", \"gz\", \"xz\", \"7z\"})"
    );
    // 默认位置是正看着的文件所在的文件夹
    let lines = osascript_lines(&Request::Open {
        filters: vec![],
        current: Some(here.join("a.jpg")),
    });
    assert!(
        lines[2].contains(" default location POSIX file \""),
        "{}",
        lines[2]
    );

    // 保存：预填的名字里的引号也要转义
    let req = Request::Save {
        filters: vec![],
        name: "5\" screen.png".to_string(),
        start: None,
        selected: 0,
    };
    assert_eq!(
        osascript_lines(&req)[2],
        "POSIX path of (choose file name with prompt \"另存为\" default name \"5\\\" screen.png\")"
    );
}

#[test]
fn the_command_hands_osascript_one_e_option_per_line() {
    let cmd = command(Backend::Osascript, &Request::Folder { start: None }, None);
    let args: Vec<_> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args.len(), 8);
    assert!(args.iter().step_by(2).all(|a| a == "-e"));
    assert_eq!(cmd.get_program(), "osascript");
}

#[test]
fn answers_are_read_from_what_the_program_printed() {
    let open = open_request();
    assert_eq!(
        parse_answer(&open, true, "/home/me/pics/a b.jpg\n"),
        Answer::Path(PathBuf::from("/home/me/pics/a b.jpg"))
    );
    // Windows 风格的换行、多行（只取第一行）
    assert_eq!(
        parse_answer(&open, true, "/x/y.png\r\n/x/z.png\n"),
        Answer::Path(PathBuf::from("/x/y.png"))
    );
    // 取消（非零退出）、什么也没选：都是取消
    assert_eq!(parse_answer(&open, false, "/x/y.png\n"), Answer::Cancelled);
    assert_eq!(parse_answer(&open, true, ""), Answer::Cancelled);
    assert_eq!(parse_answer(&open, true, "\n"), Answer::Cancelled);

    // 保存：过滤项序号就是预填的默认格式
    assert_eq!(
        parse_answer(&save_request(None), true, "/tmp/p.jpg\n"),
        Answer::Save {
            path: PathBuf::from("/tmp/p.jpg"),
            filter: 1
        }
    );
    // 文件夹：去掉结尾的斜杠，根目录保留
    let folder = Request::Folder { start: None };
    assert_eq!(
        parse_answer(&folder, true, "/Users/me/out/\n"),
        Answer::Path(PathBuf::from("/Users/me/out"))
    );
    assert_eq!(
        parse_answer(&folder, true, "/\n"),
        Answer::Path(PathBuf::from("/"))
    );
}

#[test]
fn the_program_choice_follows_the_desktop_and_what_is_installed() {
    let installed = |names: &'static [&'static str]| {
        move |p: &Path| names.iter().any(|n| p.ends_with(n)) && p.starts_with("/usr/bin")
    };
    let path = std::env::join_paths(["/opt/none", "/usr/bin"]).unwrap();

    // 两个都装了：KDE 桌面先用 kdialog，其他先用 zenity
    let both = installed(&["zenity", "kdialog"]);
    assert_eq!(detect(false, "KDE", &path, both), Some(Backend::Kdialog));
    assert_eq!(
        detect(false, "ubuntu:GNOME", &path, both),
        Some(Backend::Zenity)
    );
    assert_eq!(detect(false, "", &path, both), Some(Backend::Zenity));
    // 只装了一个：不管桌面是什么都用它
    assert_eq!(
        detect(false, "KDE", &path, installed(&["zenity"])),
        Some(Backend::Zenity)
    );
    assert_eq!(
        detect(false, "GNOME", &path, installed(&["kdialog"])),
        Some(Backend::Kdialog)
    );
    // 都没装
    assert_eq!(detect(false, "GNOME", &path, installed(&[])), None);
    // 目录不在 PATH 里就找不到
    assert_eq!(
        detect(false, "GNOME", std::ffi::OsStr::new("/opt/none"), both),
        None
    );
    // macOS 只认 osascript
    assert_eq!(
        detect(true, "", &path, installed(&["osascript", "zenity"])),
        Some(Backend::Osascript)
    );
    assert_eq!(detect(true, "", &path, installed(&["zenity"])), None);
}

#[test]
fn the_missing_program_hint_says_what_to_install() {
    let hint = missing_hint();
    if !cfg!(target_os = "macos") {
        assert!(
            hint.contains("zenity") && hint.contains("kdialog") && hint.contains("拖进窗口"),
            "{hint}"
        );
    }
}

#[test]
fn the_dialog_titles_and_the_missing_program_hint_read_in_english_too() {
    with_lang(Lang::En, || {
        assert_eq!(open_request().title(), "Open an image or archive");
        assert_eq!(save_request(None).title(), "Save as");
        assert_eq!(Request::Folder { start: None }.title(), "Choose a folder");
        // 标题是写进外部程序的命令行的
        let args = strings(zenity_args(&open_request(), None));
        assert_eq!(args[1], "--title=Open an image or archive");
        let hint = missing_hint();
        assert!(!has_cjk(&hint), "{hint}");
        if !cfg!(target_os = "macos") {
            assert!(
                hint.contains("zenity")
                    && hint.contains("kdialog")
                    && hint.contains("drag the file into the window"),
                "{hint}"
            );
        }
    });
}

/// 一条在当前平台上能跑的“输出一行字”的命令。
fn echo_command(text: &str) -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", &format!("echo {text}")]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", &format!("echo {text}")]);
        c
    }
}

/// 一条要跑很久的命令。
fn long_command() -> Command {
    if cfg!(windows) {
        let mut c = Command::new("ping");
        c.args(["-n", "60", "127.0.0.1"]);
        c
    } else {
        let mut c = Command::new("sleep");
        c.arg("60");
        c
    }
}

#[test]
fn a_finished_program_hands_back_its_exit_status_and_output() {
    let cancel = AtomicBool::new(false);
    match run_command(&mut echo_command("hello"), &cancel).unwrap() {
        Run::Exited { success, stdout } => {
            assert!(success);
            assert_eq!(stdout.trim(), "hello");
        }
        other => panic!("{other:?}"),
    }
    // 失败退出
    let mut fail = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "exit 1"]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", "exit 1"]);
        c
    };
    match run_command(&mut fail, &cancel).unwrap() {
        Run::Exited { success, stdout } => assert!(!success && stdout.trim().is_empty()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn cancelling_kills_a_program_that_would_run_for_a_minute() {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let killer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        flag.store(true, Ordering::SeqCst);
    });
    let start = Instant::now();
    let result = run_command(&mut long_command(), &cancel).unwrap();
    killer.join().unwrap();
    assert_eq!(result, Run::Killed);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "叫停后应当很快返回，花了 {:?}",
        start.elapsed()
    );
    // 一开始就叫停：不等任何时间
    let result = run_command(&mut long_command(), &AtomicBool::new(true)).unwrap();
    assert_eq!(result, Run::Killed);
}

#[test]
fn a_program_that_cannot_start_is_an_error_not_a_panic() {
    let mut cmd = Command::new("pikna-no-such-dialog-program");
    assert!(run_command(&mut cmd, &AtomicBool::new(false)).is_err());
}

#[test]
fn on_path_finds_a_program_only_in_the_listed_directories() {
    let present: HashSet<PathBuf> = [PathBuf::from("/a").join("zenity")].into_iter().collect();
    let is = |p: &Path| present.contains(p);
    let path = std::env::join_paths(["/b", "/a"]).unwrap();
    assert!(on_path("zenity", &path, &is));
    assert!(!on_path("kdialog", &path, &is));
    assert!(!on_path("zenity", std::ffi::OsStr::new("/b"), &is));
}
