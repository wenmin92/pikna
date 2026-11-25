//! 把有风险的渲染放到另一个进程里做。
//!
//! SVG、PDF 这样的格式给的不是像素，而是一份要“执行”的描述。几十 KB 的文件就能让渲染库递归到
//! 栈溢出（整个进程直接倒下，`catch_unwind` 兜不住）、申请几十 GB 内存、一算就是几分钟；
//! 这些不是渲染库的缺陷，是格式本身允许的写法。所以这类格式不在主进程里渲染，而是交给
//! 本程序自己的另一个实例：
//!
//! - 用法是 `pikna __isolated <活>`：标准输入给文件内容，标准输出先是一段记号，再是结果；
//! - 活儿干砸了——栈溢出、内存超限、超时——只是那个进程没了，主进程收到一句失败的原因；
//! - 子进程有内存上限（Windows 用作业对象，Linux 用 `RLIMIT_DATA`；macOS 没有这样的机制）与时限；
//! - 用户翻走了、这张图没人要了，就当场把子进程杀掉（见 [`cancel`]）；预读线程发起的活，子进程也降一档优先级；
//! - 主进程走了，子进程也跟着走（Windows 的作业对象、Linux 的 `PDEATHSIG`），不留孤儿；
//! - 干活的线程栈有 256 MiB（只占地址空间，用到多少才占多少）：嵌套很深但合法的文件不必为栈发愁。
//!
//! 代价是每张图多一次进程启动（几十毫秒），相比这类渲染本来的耗时可以忽略。

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::{cancel, guard, memory, platform};

/// 子进程的第一个参数。
const HELPER: &str = "__isolated";
/// 回复前面的记号：子进程的标准输出里，这之前的东西（测试框架的开场白之类）一概不看。
const MARK: &[u8] = b"\0pikna-isolated\0";
const OK: u8 = 0;
const FAILED: u8 = 1;
/// 干活的线程的栈。
const STACK: usize = 256 << 20;
/// 回复最多多大：一张最大尺寸的图加一点头。再大就是子进程不对劲，杀掉。
const MAX_REPLY: u64 = 1 << 29;
/// 找记号时最多往前找多远：平时记号就在最前面，测试框架的开场白也不过几百字节。
const MARK_WITHIN: usize = 4 << 10;
/// 等回复时隔多久问一次“这张图还有人要吗”。
const POLL: Duration = Duration::from_millis(50);

/// 一份渲染结果。
#[derive(Debug)]
pub(crate) struct Rendered {
    pub width: usize,
    pub height: usize,
    /// 预乘 alpha 的 RGBA8，`width * height * 4` 字节。
    pub rgba: Vec<u8>,
    /// 要告诉用户的话（比如“画布太大，缩小了渲染”）。
    pub note: Option<String>,
}

/// 子进程里做的活：文件内容进，渲染结果或一句失败的原因出。
type Job = fn(&[u8]) -> Result<Rendered, String>;

fn find(job: &str) -> Option<Job> {
    #[cfg(test)]
    if let Some(found) = tests::job(job) {
        return Some(found);
    }
    match job {
        #[cfg(feature = "svg")]
        super::svg::JOB => Some(super::svg::render),
        _ => None,
    }
}

/// 没做成：区分“压根没拉起子进程”与“拉起了，没做成”。
#[derive(Debug)]
pub(crate) enum Failure {
    /// 没能拉起另一个进程（找不到自己、系统不让）：调用方可以退回本进程里做。
    NoHelper(String),
    /// 子进程没做成，附原因（它自己说的，或它是怎么没的）。
    Failed(String),
}

/// 给子进程的限制。
pub(crate) struct Limits {
    /// 最多占多少内存（字节）。
    pub memory: u64,
    /// 最多做多久。
    pub timeout: Duration,
}

impl Limits {
    /// 平时用的：内存上限取可用内存的六成、最多 4 GiB（最少 512 MiB，免得一台吃紧的机器上什么都画不出），
    /// 时限一分钟。
    pub(crate) fn standard() -> Self {
        Self::within(memory::available())
    }

    fn within(available: Option<u64>) -> Self {
        const CEILING: u64 = 4 << 30;
        const FLOOR: u64 = 512 << 20;
        Self {
            memory: available.map_or(CEILING, |a| (a / 10 * 6).clamp(FLOOR, CEILING)),
            timeout: Duration::from_secs(60),
        }
    }
}

// ---------- 主进程这一边 ----------

/// 在另一个进程里做 `job`。
pub(crate) fn run(job: &str, input: &[u8]) -> Result<Rendered, Failure> {
    run_with(job, input, &Limits::standard())
}

pub(crate) fn run_with(job: &str, input: &[u8], limits: &Limits) -> Result<Rendered, Failure> {
    let mut command = helper(job).map_err(Failure::NoHelper)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // `_jail` 要活到子进程做完：作业对象一关，里面的进程就没了
    let gentle = platform::is_gentle_thread();
    let (mut child, _jail) = os::launch(&mut command, limits.memory, gentle)
        .map_err(|e| Failure::NoHelper(format!("无法启动渲染进程：{e}")))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::NoHelper("拿不到渲染进程的管道".into()));
    };
    let (sender, receiver) = mpsc::channel();
    let heard = thread::scope(|scope| {
        // 子进程中途没了，写会失败：不用管，下面按它的结局说话
        scope.spawn(move || {
            let mut stdin = stdin;
            let _ = stdin.write_all(input);
        });
        scope.spawn(move || {
            let mut out = Vec::new();
            let read = stdout.take(MAX_REPLY + 1).read_to_end(&mut out);
            let _ = sender.send(read.map(|_| out));
        });
        let heard = wait(&receiver, limits.timeout);
        let clean = matches!(&heard, Heard::Reply(Ok(out)) if out.len() as u64 <= MAX_REPLY);
        if !clean {
            // 超时、没人要了，或读不下去，或回复大得离谱（它还在往管道里写）：杀掉。
            // 管道一断，上面两个线程也都会结束
            let _ = child.kill();
        }
        heard
    });
    let status = child.wait();
    match heard {
        Heard::Reply(Ok(out)) if out.len() as u64 <= MAX_REPLY => match parse(out) {
            Some(Ok(rendered)) => Ok(rendered),
            Some(Err(why)) => Err(Failure::Failed(why)),
            None => Err(Failure::Failed(format!(
                "渲染进程意外结束：{}",
                status.map_or_else(|e| e.to_string(), describe_exit)
            ))),
        },
        Heard::Reply(Ok(_)) => Err(Failure::Failed("渲染进程的回复大得不正常".into())),
        Heard::Reply(Err(e)) => Err(Failure::Failed(format!("读不到渲染进程的回复：{e}"))),
        Heard::TimedOut => Err(Failure::Failed(format!(
            "超过 {} 秒还没画完，放弃了",
            limits.timeout.as_secs()
        ))),
        Heard::Abandoned => Err(Failure::Failed("不需要这张图了，已中止渲染".into())),
    }
}

/// 子进程标准输出的读取结果。
type Reply = io::Result<Vec<u8>>;

/// 等回复的结局。
enum Heard {
    /// 子进程的标准输出读完了（或读出错了）。
    Reply(Reply),
    TimedOut,
    /// 没人要这份结果了（见 [`cancel`]）。
    Abandoned,
}

/// 等回复；每隔一小会儿问一声这份结果还有没有人要，没人要了就不等了。
fn wait(receiver: &mpsc::Receiver<Reply>, timeout: Duration) -> Heard {
    let deadline = Instant::now() + timeout;
    loop {
        let slice = deadline.saturating_duration_since(Instant::now()).min(POLL);
        match receiver.recv_timeout(slice) {
            Ok(reply) => return Heard::Reply(reply),
            // 读线程没留下回复就没了：只会是它 panic 了
            Err(RecvTimeoutError::Disconnected) => {
                return Heard::Reply(Err(io::Error::other("读取线程意外结束")));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancel::abandoned() {
            return Heard::Abandoned;
        }
        if Instant::now() >= deadline {
            return Heard::TimedOut;
        }
    }
}

/// 本程序的可执行文件：Linux 上直接用 `/proc/self/exe`，程序在运行期间被升级、替换掉之后
/// （`current_exe` 读出来是“……（deleted）”）也能拉起来。
fn own_exe() -> Result<PathBuf, String> {
    if cfg!(target_os = "linux") {
        return Ok(PathBuf::from("/proc/self/exe"));
    }
    std::env::current_exe().map_err(|e| format!("找不到自己的位置：{e}"))
}

/// 拉起子进程的命令。
#[cfg(not(test))]
fn helper(job: &str) -> Result<Command, String> {
    let mut command = Command::new(own_exe()?);
    command.arg(HELPER).arg(job);
    Ok(command)
}

/// 测试时“自己”是测试框架：让它只跑 `tests::helper` 这一个测试，那个测试认得环境变量，干子进程的活。
#[cfg(test)]
fn helper(job: &str) -> Result<Command, String> {
    let mut command = Command::new(own_exe()?);
    command
        .args([
            "--exact",
            "codec::isolated::tests::helper",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(tests::ENV, job);
    Ok(command)
}

/// 读子进程的标准输出：找到记号，后面是回复。`None` 是没有一份完整的回复（子进程半路没了）。
fn parse(mut out: Vec<u8>) -> Option<Result<Rendered, String>> {
    let at = if out.starts_with(MARK) {
        0
    } else {
        let head = &out[..out.len().min(MARK_WITHIN + MARK.len())];
        head.windows(MARK.len()).position(|w| w == MARK)?
    };
    let start = at + MARK.len();
    let body = &out[start..];
    match *body.first()? {
        OK => {
            let (w, h, note_len) = (word(body, 1)?, word(body, 5)?, word(body, 9)?);
            let note = body.get(13..13usize.checked_add(note_len)?)?;
            let note = (!note.is_empty()).then(|| String::from_utf8_lossy(note).into_owned());
            let pixels = start + 13 + note_len;
            if w == 0 || h == 0 || w.checked_mul(h)?.checked_mul(4)? != out.len() - pixels {
                return Some(Err("渲染进程的回复对不上".into()));
            }
            out.drain(..pixels);
            Some(Ok(Rendered {
                width: w,
                height: h,
                rgba: out,
                note,
            }))
        }
        FAILED => Some(Err(String::from_utf8_lossy(&body[1..]).into_owned())),
        _ => None,
    }
}

fn word(bytes: &[u8], at: usize) -> Option<usize> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize)
}

/// 子进程是怎么没的，用人话说。
fn describe_exit(status: ExitStatus) -> String {
    #[cfg(windows)]
    {
        match status.code().map(|code| code as u32) {
            Some(0xC000_00FD) => "栈溢出（嵌套太深）".into(),
            Some(0xC000_0409) => "异常终止（多半是申请不到内存）".into(),
            Some(0xC000_0017 | 0xC000_012D) => "内存不足".into(),
            Some(0xC000_0005) => "访问了无效的内存".into(),
            Some(code) => format!("退出码 {code:#X}"),
            None => "原因不明".into(),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        match (status.signal(), status.code()) {
            (Some(6), _) => "异常终止（多半是申请不到内存或栈溢出）".into(),
            (Some(9), _) => "被系统结束（多半是内存不足）".into(),
            (Some(11), _) => "栈溢出或访问了无效的内存".into(),
            (Some(signal), _) => format!("收到信号 {signal}"),
            (None, Some(code)) => format!("退出码 {code}"),
            (None, None) => "原因不明".into(),
        }
    }
}

// ---------- 子进程这一边 ----------

/// 本进程是不是被主进程拉起来做事的：是就做完，返回退出码；不是返回 `None`，照常启动。
pub(crate) fn serve(args: &[OsString]) -> Option<i32> {
    if args.first().map(OsString::as_os_str) != Some(OsStr::new(HELPER)) {
        return None;
    }
    let job = args.get(1).and_then(|job| job.to_str()).unwrap_or_default();
    Some(child_main(job))
}

fn child_main(job: &str) -> i32 {
    os::quiet_crashes();
    let mut input = Vec::new();
    let result = io::stdin()
        .lock()
        .read_to_end(&mut input)
        .map_err(|e| format!("读不到要处理的数据：{e}"))
        .and_then(|_| work(job, input));
    let mut out = io::stdout().lock();
    match reply(&mut out, &result).and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// 在栈大的线程里做活，panic 也只是这一份的失败。
fn work(job: &str, input: Vec<u8>) -> Result<Rendered, String> {
    let Some(job) = find(job) else {
        return Err(format!("不认识的活：{job}"));
    };
    thread::Builder::new()
        .name("pikna-isolated".into())
        .stack_size(STACK)
        .spawn(move || guard::run_fallible("渲染", || job(&input)))
        .map_err(|e| format!("无法创建渲染线程：{e}"))?
        .join()
        .unwrap_or_else(|_| Err("渲染线程意外结束".into()))
}

fn reply(out: &mut impl Write, result: &Result<Rendered, String>) -> io::Result<()> {
    out.write_all(MARK)?;
    match result {
        Ok(r) => {
            let note = r.note.as_deref().unwrap_or_default();
            out.write_all(&[OK])?;
            for n in [r.width, r.height, note.len()] {
                out.write_all(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes())?;
            }
            out.write_all(note.as_bytes())?;
            out.write_all(&r.rgba)
        }
        Err(why) => {
            out.write_all(&[FAILED])?;
            out.write_all(why.as_bytes())
        }
    }
}

// ---------- 系统相关：内存上限、不留孤儿 ----------

#[cfg(windows)]
mod os {
    use std::ffi::c_void;
    use std::io;
    use std::mem;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};
    use std::ptr;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    };

    /// 不弹控制台窗口（调试版是控制台程序）。
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    /// 低于普通的优先级。
    pub(super) const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

    /// 子进程崩了就崩了：不弹“已停止工作”的对话框，也不让 Windows 错误报告去收集现场——
    /// 它对一个占着几百 MiB 栈的进程要忙上很久，进程一直不结束，主进程就只能干等到超时。
    pub(super) fn quiet_crashes() {
        // SAFETY: 只是设置本进程的错误模式。
        unsafe {
            SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX)
        };
    }

    /// 关着子进程的作业对象：限它的内存，主进程一走（句柄随之关闭）里面的进程就跟着没了。
    pub(super) struct Jail(HANDLE);

    impl Drop for Jail {
        fn drop(&mut self) {
            // SAFETY: 句柄是 `CreateJobObjectW` 给的，只在这里关一次。
            unsafe { CloseHandle(self.0) };
        }
    }

    /// `gentle`：让给界面一档优先级（预读线程发起的活）。
    pub(super) fn launch(
        command: &mut Command,
        memory: u64,
        gentle: bool,
    ) -> io::Result<(Child, Option<Jail>)> {
        let priority = if gentle {
            BELOW_NORMAL_PRIORITY_CLASS
        } else {
            0
        };
        command.creation_flags(CREATE_NO_WINDOW | priority);
        let child = command.spawn()?;
        // 套不上（比如主进程自己已在一个不让嵌套的作业里）就算了：时限照样管用
        let jail = jail(&child, memory);
        Ok((child, jail))
    }

    fn jail(child: &Child, memory: u64) -> Option<Jail> {
        // SAFETY: 参数都是有效的；`info` 在调用期间活着，大小传的就是它的大小。
        unsafe {
            let job = CreateJobObjectW(ptr::null(), ptr::null());
            if job.is_null() {
                return None;
            }
            let jail = Jail(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            info.ProcessMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
            let set = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast::<c_void>(),
                mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if set == 0 || AssignProcessToJobObject(job, child.as_raw_handle()) == 0 {
                return None;
            }
            Some(jail)
        }
    }
}

#[cfg(unix)]
mod os {
    use std::io;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};

    /// 返回值的第二项在 Windows 上是要一直拿着的作业对象；Unix 的限制是子进程启动前设好的，没什么可拿的。
    /// `gentle`：让给界面一档优先级（预读线程发起的活）。
    pub(super) fn launch(
        command: &mut Command,
        memory: u64,
        gentle: bool,
    ) -> io::Result<(Child, ())> {
        // SAFETY: 闭包在 fork 之后、exec 之前运行，里面只调 `setrlimit`、`setpriority` 与 `prctl`，
        // 都可以在这时调。
        unsafe {
            command.pre_exec(move || {
                restrict(memory);
                if gentle {
                    // 失败了就是没降成，不影响运行
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                }
                Ok(())
            });
        }
        Ok((command.spawn()?, ()))
    }

    /// 崩了不留内存转储：一个占着几百 MiB 的进程写出的转储没人要，系统的转储服务还会为它忙上一阵。
    pub(super) fn quiet_crashes() {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: 参数有效；失败就是没设上，不影响运行。
        unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) };
    }

    #[cfg(target_os = "linux")]
    fn restrict(memory: u64) {
        // 数据段（堆、匿名映射）的上限，加上干活的线程的栈。内核 4.7 起才把匿名映射算进去，
        // 老内核上限不住，也无害。用不了 `RLIMIT_AS`：它连只预留不占用的地址空间一起算，线程栈就吃光了。
        let cap = memory.saturating_add(super::STACK as u64 + (64 << 20)) as libc::rlim_t;
        let limit = libc::rlimit {
            rlim_cur: cap,
            rlim_max: cap,
        };
        // SAFETY: 参数有效；失败就是没设上，不影响运行。
        unsafe {
            libc::setrlimit(libc::RLIMIT_DATA, &limit);
            // 主进程没了，子进程也不留
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0,
                0,
                0,
            );
        }
    }

    /// macOS 没有能限住内存的机制（`RLIMIT_DATA` 不管用）：只有时限。
    #[cfg(not(target_os = "linux"))]
    fn restrict(_memory: u64) {}
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetPriorityClass};

    use super::*;

    /// 告诉测试里的子进程要干哪件活。
    pub(super) const ENV: &str = "PIKNA_ISOLATED_TEST_JOB";

    /// 测试用的活。
    pub(super) fn job(name: &str) -> Option<Job> {
        let job: Job = match name {
            "picture" => picture,
            "refuse" => |_| Err("不想做".into()),
            "panic" => |_| panic!("做到一半坏了"),
            "abort" => |_| std::process::abort(),
            "overflow" => |_| Ok(rendered(recurse(0) as usize + 1, 1)),
            "sleep" => |_| loop {
                thread::sleep(Duration::from_secs(1));
            },
            "hog" => hog,
            "checksum" => checksum,
            "priority" => priority,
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
        }
    }

    /// 3×2 的图，每个字节都不同；带一句说明。
    fn picture(_: &[u8]) -> Result<Rendered, String> {
        Ok(Rendered {
            width: 3,
            height: 2,
            rgba: (0..24).collect(),
            note: Some("说明：画布太大，缩小了".into()),
        })
    }

    /// 无限递归：每层压一点东西，免得被优化成循环。
    #[allow(unconditional_recursion)]
    fn recurse(n: u64) -> u64 {
        let pad = [n as u8; 512];
        std::hint::black_box(&pad);
        recurse(n + 1) + u64::from(pad[0])
    }

    /// 不停地要内存（并且真的写进去），直到被限住。
    fn hog(_: &[u8]) -> Result<Rendered, String> {
        let mut held: Vec<Vec<u8>> = Vec::new();
        loop {
            held.push(vec![1; 16 << 20]);
            std::hint::black_box(&held);
        }
    }

    /// 输入的字节和与长度：证明大输入完整地到了。
    fn checksum(input: &[u8]) -> Result<Rendered, String> {
        let sum = input.iter().map(|&b| u64::from(b)).sum::<u64>();
        Ok(Rendered {
            note: Some(format!("{} {sum}", input.len())),
            ..rendered(1, 1)
        })
    }

    /// 报告自己的优先级：Windows 上是优先级类，Unix 上是 nice 值。
    fn priority(_: &[u8]) -> Result<Rendered, String> {
        Ok(Rendered {
            note: Some(own_priority().to_string()),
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
        match run_with(job, b"", &limits(60)) {
            Err(Failure::Failed(why)) => why,
            Err(Failure::NoHelper(why)) => panic!("没拉起来：{why}"),
            Ok(_) => panic!("不该成功"),
        }
    }

    #[test]
    fn a_reply_comes_back_whole_and_noise_before_it_is_skipped() {
        let mut wire = Vec::new();
        reply(&mut wire, &picture(b"")).unwrap();
        let back = parse(wire.clone()).unwrap().unwrap();
        assert_eq!((back.width, back.height), (3, 2));
        assert_eq!(back.rgba, (0..24).collect::<Vec<u8>>());
        assert_eq!(back.note.as_deref(), Some("说明：画布太大，缩小了"));
        // 测试框架在记号前面写了开场白
        let mut noisy = b"\nrunning 1 test\ntest codec::isolated::tests::helper ... ".to_vec();
        noisy.extend(&wire);
        assert!(parse(noisy).unwrap().is_ok());
        // 没有说明
        let mut wire = Vec::new();
        reply(&mut wire, &Ok(rendered(2, 2))).unwrap();
        assert!(parse(wire).unwrap().unwrap().note.is_none());
        // 失败的原因原样带回
        let mut wire = Vec::new();
        reply(&mut wire, &Err("文件坏了".into())).unwrap();
        assert_eq!(parse(wire).unwrap().unwrap_err(), "文件坏了");
    }

    #[test]
    fn half_a_reply_is_not_a_reply() {
        let mut wire = Vec::new();
        reply(&mut wire, &picture(b"")).unwrap();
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
        for n in [u32::MAX, u32::MAX, 0] {
            wire.extend(n.to_le_bytes());
        }
        assert!(parse(wire).is_none_or(|r| r.is_err()));
        // 宽 0
        let mut wire = MARK.to_vec();
        wire.push(OK);
        for n in [0u32, 5, 0] {
            wire.extend(n.to_le_bytes());
        }
        assert!(parse(wire).unwrap().is_err());
        // 说明的长度超过了剩下的字节
        let mut wire = MARK.to_vec();
        wire.push(OK);
        for n in [1u32, 1, u32::MAX] {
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
        let r = run_with("picture", b"ignored", &limits(60)).ok().unwrap();
        assert_eq!((r.width, r.height), (3, 2));
        assert_eq!(r.rgba, (0..24).collect::<Vec<u8>>());
        assert!(r.note.is_some_and(|n| n.starts_with("说明")));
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
    fn a_big_input_gets_there_whole() {
        let input: Vec<u8> = (0..24 << 20).map(|i| (i % 251) as u8).collect();
        let sum = input.iter().map(|&b| u64::from(b)).sum::<u64>();
        let r = run_with("checksum", &input, &limits(60)).ok().unwrap();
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
        assert!(run_with("picture", b"", &limits(60)).is_ok());
    }

    #[test]
    fn a_job_that_never_ends_is_stopped_at_the_time_limit() {
        let started = Instant::now();
        match run_with("sleep", b"", &limits(1)) {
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
            || run_with("sleep", b"", &limits(60)),
        );
        assert!(gave_up, "要被问到过“还要吗”");
        match outcome {
            Err(Failure::Failed(why)) => assert!(why.contains("不需要"), "{why}"),
            other => panic!("{:?}", other.map(|_| ())),
        }
        // 没等到一分钟的时限
        assert!(started.elapsed() < Duration::from_secs(20));
        // 这个进程还好好的，下一件活照做
        assert!(run_with("picture", b"", &limits(60)).is_ok());
    }

    #[test]
    fn a_job_somebody_still_wants_is_not_disturbed() {
        let (outcome, gave_up) =
            cancel::watching(|| false, || run_with("picture", b"", &limits(60)));
        assert!(outcome.is_ok());
        assert!(!gave_up);
    }

    /// 子进程报告的优先级。
    fn child_priority() -> i64 {
        let r = run_with("priority", b"", &limits(60)).ok().unwrap();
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

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_greedy_job_is_stopped_at_the_memory_ceiling() {
        let started = Instant::now();
        let tight = Limits {
            memory: 400 << 20,
            timeout: Duration::from_secs(60),
        };
        match run_with("hog", b"", &tight) {
            Err(Failure::Failed(why)) => assert!(why.contains("意外结束"), "{why}"),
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
}
