#[cfg(windows)]
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetPriorityClass};

use super::*;
use crate::i18n::{self, with_lang, Lang, Pref};

/// 告诉测试里的子进程要干哪件活。
pub(super) const ENV: &str = "PIKNA_ISOLATED_TEST_JOB";

/// 测试用的活。
pub(super) fn job(name: &str) -> Option<Job> {
    let job: Job = match name {
        "picture" => picture,
        "refuse" => |_, _| Err("不想做".into()),
        "panic" => |_, _| panic!("做到一半坏了"),
        "abort" => |_, _| std::process::abort(),
        "overflow" => |_, _| Ok(rendered(recurse(0) as usize + 1, 1)),
        "sleep" => |_, _| loop {
            thread::sleep(Duration::from_secs(1));
        },
        "hog" => hog,
        "checksum" => checksum,
        "priority" => priority,
        "page" => which_page,
        _ => return None,
    };
    Some(job)
}

fn rendered(width: usize, height: usize) -> Rendered {
    Rendered {
        width,
        height,
        rgba: vec![7; width * height * 4],
        note: None,
        pages: 1,
    }
}

/// 3×2 的图，每个字节都不同；带一句说明，说是一份 7 页文档里的。
fn picture(_: &[u8], _: usize) -> Result<Rendered, String> {
    Ok(Rendered {
        width: 3,
        height: 2,
        rgba: (0..24).collect(),
        note: Some("说明：画布太大，缩小了".into()),
        pages: 7,
    })
}

/// 无限递归：每层压一点东西，免得被优化成循环。
#[allow(unconditional_recursion)]
fn recurse(n: u64) -> u64 {
    let pad = [n as u8; 512];
    std::hint::black_box(&pad);
    recurse(n + 1) + u64::from(pad[0])
}

/// 不停地要内存（并且真的写进去），直到被限住。没人限它的话（限制失灵了），要到 2 GiB 就不再要，
/// 只是占着不放：测试因超时失败，而不是把整台机器拖垮。
fn hog(_: &[u8], _: usize) -> Result<Rendered, String> {
    let mut held: Vec<Vec<u8>> = Vec::new();
    while held.len() < 128 {
        held.push(vec![1; 16 << 20]);
        std::hint::black_box(&held);
    }
    loop {
        thread::sleep(Duration::from_secs(1));
        std::hint::black_box(&held);
    }
}

/// 输入的字节和与长度：证明大输入完整地到了。
fn checksum(input: &[u8], _: usize) -> Result<Rendered, String> {
    let sum = input.iter().map(|&b| u64::from(b)).sum::<u64>();
    Ok(Rendered {
        note: Some(format!("{} {sum}", input.len())),
        ..rendered(1, 1)
    })
}

/// 报告自己的优先级：Windows 上是优先级类，Unix 上是 nice 值。
fn priority(_: &[u8], _: usize) -> Result<Rendered, String> {
    Ok(Rendered {
        note: Some(own_priority().to_string()),
        ..rendered(1, 1)
    })
}

/// 报告收到的页码与输入的头一个字节：证明页码到了，而且没有混进文件内容里。
fn which_page(input: &[u8], page: usize) -> Result<Rendered, String> {
    Ok(Rendered {
        note: Some(format!("{page} {:?}", input.first())),
        ..rendered(1, 1)
    })
}

#[cfg(windows)]
fn own_priority() -> i64 {
    // SAFETY: 取当前进程的优先级类，没有别的副作用。
    i64::from(unsafe { GetPriorityClass(GetCurrentProcess()) })
}

#[cfg(unix)]
fn own_priority() -> i64 {
    // SAFETY: 读当前进程的 nice 值，没有别的副作用。
    i64::from(unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) })
}

/// 子进程的入口：平常跑测试时没有环境变量，什么也不做；被 `run` 拉起来时干完活就退出。
#[test]
fn helper() {
    if let Some(job) = std::env::var_os(ENV) {
        // 与 `main` 一样，语言由环境变量定（测试里的 `i18n::init` 不看环境变量，这里补上）
        if let Some(lang) = std::env::var(LANG_VAR)
            .ok()
            .and_then(|code| Lang::parse(&code))
        {
            i18n::configure(Some(Pref::Fixed(lang)));
        }
        std::process::exit(child_main(&job.to_string_lossy()));
    }
}

fn limits(seconds: u64) -> Limits {
    Limits {
        memory: 1 << 30,
        timeout: Duration::from_secs(seconds),
    }
}

fn failure(job: &str) -> String {
    match run_with(job, 0, b"", &limits(60)) {
        Err(Failure::Failed(why)) => why,
        Err(Failure::NoHelper(why)) => panic!("没拉起来：{why}"),
        Ok(_) => panic!("不该成功"),
    }
}

#[test]
fn a_reply_comes_back_whole_and_noise_before_it_is_skipped() {
    let mut wire = Vec::new();
    reply(&mut wire, &picture(b"", 0)).unwrap();
    let back = parse(wire.clone()).unwrap().unwrap();
    assert_eq!((back.width, back.height), (3, 2));
    assert_eq!(back.rgba, (0..24).collect::<Vec<u8>>());
    assert_eq!(back.note.as_deref(), Some("说明：画布太大，缩小了"));
    assert_eq!(back.pages, 7);
    // 测试框架在记号前面写了开场白
    let mut noisy = b"\nrunning 1 test\ntest codec::isolated::tests::helper ... ".to_vec();
    noisy.extend(&wire);
    assert!(parse(noisy).unwrap().is_ok());
    // 没有说明
    let mut wire = Vec::new();
    reply(&mut wire, &Ok(rendered(2, 2))).unwrap();
    let plain = parse(wire).unwrap().unwrap();
    assert!(plain.note.is_none());
    assert_eq!(plain.pages, 1);
    // 页数报成 0 的，按一页算：调用方不必防一个“没有页”的结果
    let mut wire = Vec::new();
    let none = Rendered {
        pages: 0,
        ..rendered(2, 2)
    };
    reply(&mut wire, &Ok(none)).unwrap();
    assert_eq!(parse(wire).unwrap().unwrap().pages, 1);
    // 失败的原因原样带回
    let mut wire = Vec::new();
    reply(&mut wire, &Err("文件坏了".into())).unwrap();
    assert_eq!(parse(wire).unwrap().unwrap_err(), "文件坏了");
}

#[test]
fn half_a_reply_is_not_a_reply() {
    let mut wire = Vec::new();
    reply(&mut wire, &picture(b"", 0)).unwrap();
    // 在每个位置截断：要么认不出回复（`None`），要么说回复对不上，绝不是一张图
    for cut in 0..wire.len() {
        match parse(wire[..cut].to_vec()) {
            None | Some(Err(_)) => {}
            Some(Ok(_)) => panic!("截在 {cut} 处不该成功"),
        }
    }
    assert!(parse(Vec::new()).is_none());
    assert!(parse(b"nothing here".to_vec()).is_none());
    // 状态字节不认识
    let mut odd = MARK.to_vec();
    odd.push(9);
    assert!(parse(odd).is_none());
}

#[test]
fn a_reply_that_contradicts_itself_is_refused() {
    let mut wire = MARK.to_vec();
    wire.push(OK);
    // 声称 u32::MAX × u32::MAX：乘法不能溢出成一个“对得上”的长度
    for n in [u32::MAX, u32::MAX, 0, 1] {
        wire.extend(n.to_le_bytes());
    }
    assert!(parse(wire).is_none_or(|r| r.is_err()));
    // 宽 0
    let mut wire = MARK.to_vec();
    wire.push(OK);
    for n in [0u32, 5, 0, 1] {
        wire.extend(n.to_le_bytes());
    }
    assert!(parse(wire).unwrap().is_err());
    // 说明的长度超过了剩下的字节
    let mut wire = MARK.to_vec();
    wire.push(OK);
    for n in [1u32, 1, u32::MAX, 1] {
        wire.extend(n.to_le_bytes());
    }
    assert!(parse(wire).is_none());
}

#[test]
fn the_limits_follow_the_available_memory() {
    let gib = 1u64 << 30;
    assert_eq!(Limits::within(None).memory, 4 * gib);
    assert_eq!(Limits::within(Some(64 * gib)).memory, 4 * gib);
    assert_eq!(Limits::within(Some(5 * gib)).memory, 3 * gib);
    assert_eq!(Limits::within(Some(gib / 10)).memory, gib / 2);
    assert_eq!(Limits::within(Some(0)).memory, gib / 2);
    assert_eq!(Limits::within(None).timeout, Duration::from_secs(60));
}

#[test]
fn a_job_runs_in_another_process_and_its_picture_comes_back() {
    let r = run_with("picture", 0, b"ignored", &limits(60))
        .ok()
        .unwrap();
    assert_eq!((r.width, r.height), (3, 2));
    assert_eq!(r.rgba, (0..24).collect::<Vec<u8>>());
    assert_eq!(r.pages, 7);
    assert!(r.note.is_some_and(|n| n.starts_with("说明")));
}

#[test]
fn the_page_number_reaches_the_helper_and_stays_out_of_the_file() {
    let r = run_with("page", 5, b"xyz", &limits(60)).ok().unwrap();
    assert_eq!(r.note.as_deref(), Some("5 Some(120)"));
    let r = run_with("page", 0, b"", &limits(60)).ok().unwrap();
    assert_eq!(r.note.as_deref(), Some("0 None"));
    // 收到的数据短得连页码都放不下：说明白，不 panic
    match work("page", vec![1, 2]) {
        Err(why) => assert!(why.contains("缺了页码"), "{why}"),
        Ok(_) => panic!("不该成功"),
    }
}

#[test]
fn what_the_job_says_about_a_failure_is_passed_on() {
    assert_eq!(failure("refuse"), "不想做");
    assert!(failure("no-such-job").contains("不认识的活"));
    // 做活的库 panic：子进程兜住了，原因带回来
    let why = failure("panic");
    assert!(
        why.contains("程序内部出错") && why.contains("做到一半坏了"),
        "{why}"
    );
}

#[test]
fn the_helper_speaks_the_language_of_the_window_that_asked() {
    // 帮手是另一个进程，不读配置：说什么话全看拉起它时交给它的语言
    assert_eq!(failure("no-such-job"), "不认识的活：no-such-job");
    with_lang(Lang::En, || {
        assert_eq!(failure("no-such-job"), "unrecognized job: no-such-job");
    });
}

#[test]
fn running_out_of_time_counts_seconds_in_english() {
    let why = with_lang(Lang::En, || match run_with("sleep", 0, b"", &limits(1)) {
        Err(Failure::Failed(why)) => why,
        other => panic!("{:?}", other.map(|_| ())),
    });
    assert_eq!(
        why,
        "drawing didn’t finish within 1 second, so it was abandoned"
    );
}

#[test]
#[cfg(windows)]
fn how_the_helper_died_is_described_in_the_current_language() {
    use std::os::windows::process::ExitStatusExt;
    let status = ExitStatus::from_raw;
    assert_eq!(describe_exit(status(0xC000_00FD)), "栈溢出（嵌套太深）");
    with_lang(Lang::En, || {
        let said = |code| describe_exit(status(code));
        assert_eq!(said(0xC000_00FD), "stack overflow (nested too deeply)");
        assert_eq!(said(0xC000_0005), "accessed invalid memory");
        assert_eq!(said(0xC000_0017), "out of memory");
        assert_eq!(said(3), "exit code 0x3");
    });
}

#[test]
#[cfg(unix)]
fn how_the_helper_died_is_described_in_the_current_language() {
    use std::os::unix::process::ExitStatusExt;
    // 等待状态：低 7 位是终止它的信号，正常退出的退出码在第二个字节
    let killed_by = ExitStatus::from_raw;
    let exited_with = |code: i32| ExitStatus::from_raw(code << 8);
    assert_eq!(describe_exit(killed_by(11)), "栈溢出或访问了无效的内存");
    with_lang(Lang::En, || {
        assert_eq!(
            describe_exit(killed_by(11)),
            "stack overflow or invalid memory access"
        );
        assert_eq!(
            describe_exit(killed_by(9)),
            "killed by the system (most likely out of memory)"
        );
        assert_eq!(describe_exit(killed_by(2)), "received signal 2");
        assert_eq!(describe_exit(exited_with(3)), "exit code 3");
    });
}

#[test]
fn a_big_input_gets_there_whole() {
    let input: Vec<u8> = (0..24 << 20).map(|i| (i % 251) as u8).collect();
    let sum = input.iter().map(|&b| u64::from(b)).sum::<u64>();
    let r = run_with("checksum", 0, &input, &limits(60)).ok().unwrap();
    assert_eq!(r.note, Some(format!("{} {sum}", input.len())));
}

#[test]
fn a_crash_takes_only_the_helper_with_it() {
    let why = failure("abort");
    assert!(why.contains("意外结束"), "{why}");
    // 栈溢出是进程级的致命错误，catch_unwind 管不着：整个进程没了，只是子进程
    let why = failure("overflow");
    assert!(why.contains("意外结束"), "{why}");
    // 这个进程还好好的，下一件活照做
    assert!(run_with("picture", 0, b"", &limits(60)).is_ok());
}

#[test]
fn a_job_that_never_ends_is_stopped_at_the_time_limit() {
    let started = Instant::now();
    match run_with("sleep", 0, b"", &limits(1)) {
        Err(Failure::Failed(why)) => assert!(why.contains("超过 1 秒"), "{why}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn a_job_nobody_wants_any_more_is_stopped_at_once() {
    let started = Instant::now();
    let (outcome, gave_up) = cancel::watching(
        move || started.elapsed() > Duration::from_millis(300),
        || run_with("sleep", 0, b"", &limits(60)),
    );
    assert!(gave_up, "要被问到过“还要吗”");
    match outcome {
        Err(Failure::Failed(why)) => assert!(why.contains("不需要"), "{why}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
    // 没等到一分钟的时限
    assert!(started.elapsed() < Duration::from_secs(20));
    // 这个进程还好好的，下一件活照做
    assert!(run_with("picture", 0, b"", &limits(60)).is_ok());
}

#[test]
fn a_job_somebody_still_wants_is_not_disturbed() {
    let (outcome, gave_up) =
        cancel::watching(|| false, || run_with("picture", 0, b"", &limits(60)));
    assert!(outcome.is_ok());
    assert!(!gave_up);
}

/// 子进程报告的优先级。
fn child_priority() -> i64 {
    let r = run_with("priority", 0, b"", &limits(60)).ok().unwrap();
    r.note.unwrap().parse().unwrap()
}

#[test]
fn a_preload_thread_starts_its_helper_at_lower_priority() {
    let gentle = thread::spawn(|| {
        platform::lower_thread_priority();
        child_priority()
    })
    .join()
    .unwrap();
    let normal = child_priority();
    let own = own_priority();
    #[cfg(windows)]
    {
        let below = i64::from(os::BELOW_NORMAL_PRIORITY_CLASS);
        assert_eq!(gentle, below);
        // 界面线程发起的不降（测试进程自己就在低优先级上的话，子进程照样继承）
        assert!(normal != below || own == below, "{normal} {own}");
    }
    #[cfg(unix)]
    {
        // nice 值至少是 10（测试进程本来就更“让着”的话，保持原样）；界面线程发起的和主进程一样
        assert!(gentle >= 10, "{gentle}");
        assert_eq!(normal, own);
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[test]
fn a_greedy_job_is_stopped_at_the_memory_ceiling() {
    let started = Instant::now();
    let tight = Limits {
        memory: 400 << 20,
        timeout: Duration::from_secs(60),
    };
    match run_with("hog", 0, b"", &tight) {
        // Windows 与 Linux：系统掐掉了子进程；macOS：主进程量到超了，把它杀了
        Err(Failure::Failed(why)) => assert!(
            why.contains("意外结束") || why.contains("占用的内存超过了 400 MiB"),
            "{why}"
        ),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn only_the_hidden_argument_makes_a_process_a_helper() {
    let args = |parts: &[&str]| parts.iter().map(OsString::from).collect::<Vec<_>>();
    assert!(serve(&args(&[])).is_none());
    assert!(serve(&args(&["photo.png"])).is_none());
    assert!(serve(&args(&["convert", HELPER])).is_none());
}
