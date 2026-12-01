use std::ffi::OsStr;
use std::io::{self, Write};
use std::process;

use pikna_raster::Bitmap;
#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, GetHandleInformation};
#[cfg(windows)]
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CreateEventW;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

/// 告诉被拉起来的测试进程要演哪一出；没设就不是“贴图进程”，下面的 `fake_host` 什么也不做。
const ENV: &str = "PIKNA_FAKE_PIN";

/// 测试里“自己”是测试框架：让它只跑 `fake_host` 这一个测试，由它扮演贴图进程。
fn fake(mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "pin::launch::tests::fake_host",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ENV, mode);
    command
}

/// 扮演贴图进程：读图，再按剧本说话。
#[test]
fn fake_host() {
    let Ok(mode) = std::env::var(ENV) else {
        return;
    };
    if mode == "deaf" {
        // 一个字节都不读就走
        process::exit(3);
    }
    let (pins, _) = match wire::read(&mut io::stdin().lock()) {
        Ok(got) => got,
        Err(why) => {
            eprintln!("{why}");
            process::exit(1);
        }
    };
    match mode.as_str() {
        "ready" => {
            // 收到的与交出去的一致才说“好了”
            if pins.len() != 2 || pins[1].bitmap.w != 200 || pins[1].at != Some((7, 9)) {
                eprintln!("收到的图不对");
                process::exit(1);
            }
            // 测试框架会先在同一行写“test … ... ”，换行再说，“好了”才是单独的一行
            println!("\n{READY}");
            let _ = io::stdout().flush();
        }
        "refuse" => {
            eprintln!("\n无法连接窗口系统\n第二句不用看");
            process::exit(1);
        }
        "refuse-as-pikna" => {
            // 真的贴图进程说话带着程序名
            eprintln!("pikna: 无法创建事件循环：没有窗口系统\n第二句不用看");
            process::exit(1);
        }
        "mute" => process::exit(4),
        "slow" => std::thread::sleep(Duration::from_secs(5)),
        other => panic!("不认识的剧本：{other}"),
    }
    process::exit(0);
}

fn bitmap(w: usize, h: usize) -> Bitmap {
    Bitmap::from_argb(w, h, vec![0xFF33_6699; w * h], true)
}

fn two() -> Vec<Pin> {
    let mut second = Pin::new(bitmap(200, 100), "第二张");
    second.at = Some((7, 9));
    vec![Pin::new(bitmap(3, 2), "第一张"), second]
}

const PATIENT: Duration = Duration::from_secs(30);

#[test]
fn a_host_that_has_read_the_pictures_and_says_ready_is_a_success() {
    let mut child = start_with(fake("ready"), &two(), Options::default(), PATIENT).unwrap();
    // 它说完就走了，收个尸
    assert!(child.wait().unwrap().success());
}

#[test]
fn a_host_that_cannot_start_says_why() {
    let why = start_with(fake("refuse"), &two(), Options::default(), PATIENT).unwrap_err();
    // 取它说的头一句有内容的话
    assert_eq!(why, "无法连接窗口系统");
}

#[test]
fn the_program_name_the_host_puts_in_front_of_its_words_is_not_repeated() {
    let why = start_with(fake("refuse-as-pikna"), &two(), Options::default(), PATIENT).unwrap_err();
    assert_eq!(why, "无法创建事件循环：没有窗口系统");
    // 只剥开头的程序名，别的照原样
    assert_eq!(without_program_name("pikna: 出错了"), "出错了");
    assert_eq!(without_program_name("pikna：出错了"), "出错了");
    assert_eq!(
        without_program_name("出错了 pikna: 两次"),
        "出错了 pikna: 两次"
    );
    assert_eq!(without_program_name("pikna"), "pikna");
    assert_eq!(without_program_name(""), "");
}

#[test]
fn a_host_that_leaves_without_a_word_is_reported_by_its_exit_code() {
    let why = start_with(fake("mute"), &two(), Options::default(), PATIENT).unwrap_err();
    assert!(why.contains("退出码 4"), "{why}");
}

#[test]
fn a_host_that_exits_without_reading_is_a_failure_not_a_hang() {
    // 大图写不进一个没人读的管道：写的一头得到“管道断了”，不能卡住
    let pins = [Pin::new(bitmap(1500, 1500), "大")];
    let why = start_with(fake("deaf"), &pins, Options::default(), PATIENT).unwrap_err();
    assert!(!why.is_empty());
    assert!(!why.contains("无法启动贴图"), "{why}");
}

#[test]
fn a_host_that_is_alive_but_silent_is_taken_for_a_success_after_the_wait() {
    let begun = Instant::now();
    let mut child = start_with(
        fake("slow"),
        &two(),
        Options::default(),
        Duration::from_millis(300),
    )
    .unwrap();
    assert!(begun.elapsed() < Duration::from_secs(4));
    assert!(child.try_wait().unwrap().is_none(), "还活着");
    child.kill().unwrap();
    let _ = child.wait();
}

#[test]
fn pictures_that_cannot_be_pinned_are_refused_before_any_process_exists() {
    // 程序名是假的：真去拉起会报“无法启动”，所以报的是图的问题就说明没去拉
    let huge = Pin::new(
        Bitmap {
            w: 9000,
            h: 9000,
            px: Vec::new(),
            opaque: true,
        },
        "大",
    );
    let why = start_with(
        Command::new("no-such-program-pikna"),
        &[huge],
        Options::default(),
        PATIENT,
    )
    .unwrap_err();
    assert!(why.contains("9000×9000"), "{why}");
}

#[test]
fn a_program_that_cannot_run_is_said_so() {
    let why = start_with(
        Command::new("no-such-program-pikna"),
        &two(),
        Options::default(),
        PATIENT,
    )
    .unwrap_err();
    assert!(why.starts_with("无法启动贴图"), "{why}");
}

#[test]
fn a_batch_the_wire_refuses_stops_the_host_and_names_the_reason() {
    // 单张都能贴，但一次三张加起来超过总上限：由写数据那一步拒绝，拉起来的进程要被收掉
    let each = || {
        Pin::new(
            Bitmap {
                w: 8000,
                h: 8000,
                px: Vec::new(),
                opaque: true,
            },
            "大",
        )
    };
    let why = start_with(
        fake("slow"),
        &[each(), each(), each()],
        Options::default(),
        PATIENT,
    )
    .unwrap_err();
    assert!(why.contains("加起来"), "{why}");
}

#[test]
fn the_host_is_started_with_its_own_argument() {
    assert_eq!(HOST, "__pin");
    assert_eq!(READY, "ready");
}

#[test]
fn the_host_is_told_which_language_the_window_speaks() {
    // 贴图进程不读配置：设置里固定了英文、系统却是中文时，它也得说英文
    for lang in Lang::ALL {
        let command = with_lang(lang, || host_command(PathBuf::from("pikna")));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [HOST]);
        let envs: Vec<_> = command.get_envs().collect();
        assert_eq!(
            envs,
            [(OsStr::new(LANG_VAR), Some(OsStr::new(lang.code())))]
        );
    }
}

#[test]
fn what_goes_wrong_in_starting_the_host_is_told_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        // 没有话可转述：报退出码
        let why = start_with(fake("mute"), &two(), Options::default(), PATIENT).unwrap_err();
        assert_eq!(why, "The pin process failed to start (exit code 4)");
        // 程序起不来：后面跟着系统给的原因，那是系统的语言，这里只看前一半
        let why = start_with(
            Command::new("no-such-program-pikna"),
            &two(),
            Options::default(),
            PATIENT,
        )
        .unwrap_err();
        assert!(why.starts_with("Cannot start the pin process: "), "{why}");
        // 图的问题
        let huge = Pin::new(
            Bitmap {
                w: 9000,
                h: 9000,
                px: Vec::new(),
                opaque: true,
            },
            "big",
        );
        let why = start_with(
            Command::new("no-such-program-pikna"),
            &[huge],
            Options::default(),
            PATIENT,
        )
        .unwrap_err();
        assert!(!has_cjk(&why), "{why}");
        assert!(why.contains("9000×9000"), "{why}");
    });
}

#[cfg(windows)]
#[test]
fn a_handle_made_private_is_no_longer_handed_to_children() {
    fn inherited(handle: HANDLE) -> bool {
        let mut flags = 0u32;
        // SAFETY: 句柄是下面自己建的事件，flags 是有效的出参。
        assert_ne!(unsafe { GetHandleInformation(handle, &mut flags) }, 0);
        flags & HANDLE_FLAG_INHERIT != 0
    }

    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    // SAFETY: 参数都有效；名字给空指针，建的是匿名事件。
    let handle = unsafe { CreateEventW(&attributes, 0, 0, std::ptr::null()) };
    assert!(!handle.is_null());
    assert!(inherited(handle), "起点：建出来就是可继承的");

    make_private(handle);
    assert!(!inherited(handle));

    // 再来一次、没有句柄，都不出事，也不改变结果
    make_private(handle);
    make_private(std::ptr::null_mut());
    make_private(INVALID_HANDLE_VALUE);
    assert!(!inherited(handle));

    // SAFETY: 句柄是自己建的，只关这一次。
    unsafe { CloseHandle(handle) };
}
