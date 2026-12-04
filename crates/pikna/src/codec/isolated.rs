//! 把有风险的渲染放到另一个进程里做。
//!
//! SVG、PDF、图元文件这样的格式给的不是像素，而是一份要“执行”的描述。几十 KB 的文件就能让渲染库递归到
//! 栈溢出（整个进程直接倒下，`catch_unwind` 兜不住）、申请几十 GB 内存、一算就是几分钟；
//! 这些不是渲染库的缺陷，是格式本身允许的写法。所以这类格式不在主进程里渲染，而是交给
//! 本程序自己的另一个实例：
//!
//! - 用法是 `pikna __isolated <活>`：标准输入先是 4 个字节的页码（小端；单页的格式不看它），再是文件内容，
//!   标准输出先是一段记号，再是结果；
//! - 活儿干砸了——栈溢出、内存超限、超时——只是那个进程没了，主进程收到一句失败的原因；
//! - 子进程有内存上限（Windows 用作业对象，Linux 用 `RLIMIT_DATA`；macOS 没有这样的机制，
//!   由主进程每隔一小会儿量一次子进程占的内存，超了就杀）与时限；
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

use crate::i18n::{inherit, lang, reason, tr, tr_fmt, trn, LANG_VAR};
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
    /// 文件一共有几页（单页的格式是 1）：渲染的是其中的哪一页由调用方指定。
    pub pages: usize,
}

/// 子进程里做的活：文件内容与要渲染的页（从 0 数起）进，渲染结果或一句失败的原因出。
type Job = fn(&[u8], usize) -> Result<Rendered, String>;

fn find(job: &str) -> Option<Job> {
    #[cfg(test)]
    if let Some(found) = tests::job(job) {
        return Some(found);
    }
    match job {
        #[cfg(feature = "svg")]
        super::svg::JOB => Some(super::svg::job),
        #[cfg(feature = "svg")]
        super::svg::TILE_JOB => Some(super::svg::tile_job),
        #[cfg(feature = "pdf")]
        super::pdf::JOB => Some(super::pdf::job),
        #[cfg(feature = "pdf")]
        super::pdf::TILE_JOB => Some(super::pdf::tile_job),
        #[cfg(feature = "pdf")]
        super::pdf::COUNT_JOB => Some(super::pdf::count_job),
        #[cfg(feature = "metafile")]
        super::metafile::JOB => Some(super::metafile::job),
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

/// 在另一个进程里做 `job`，渲染 `input` 的第 `page` 页（从 0 数起）。
pub(crate) fn run(job: &str, page: usize, input: &[u8]) -> Result<Rendered, Failure> {
    run_with(job, page, input, &Limits::standard())
}

pub(crate) fn run_with(
    job: &str,
    page: usize,
    input: &[u8],
    limits: &Limits,
) -> Result<Rendered, Failure> {
    let mut command = helper(job).map_err(Failure::NoHelper)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // `_jail` 要活到子进程做完：作业对象一关，里面的进程就没了
    let gentle = platform::is_gentle_thread();
    let (mut child, _jail) = os::launch(&mut command, limits.memory, gentle)
        .map_err(|e| Failure::NoHelper(tr_fmt!("无法启动渲染进程：{e}", e = e)))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::NoHelper(tr("拿不到渲染进程的管道").into()));
    };
    let pid = child.id();
    let (sender, receiver) = mpsc::channel();
    let heard = thread::scope(|scope| {
        // 子进程中途没了，写会失败：不用管，下面按它的结局说话
        scope.spawn(move || {
            let mut stdin = stdin;
            let _ = stdin
                .write_all(&u32::try_from(page).unwrap_or(u32::MAX).to_le_bytes())
                .and_then(|()| stdin.write_all(input));
        });
        scope.spawn(move || {
            let mut out = Vec::new();
            let read = stdout.take(MAX_REPLY + 1).read_to_end(&mut out);
            let _ = sender.send(read.map(|_| out));
        });
        let heard = wait(&receiver, limits.timeout, &|| {
            os::over_memory(pid, limits.memory)
        });
        let clean = matches!(&heard, Heard::Reply(Ok(out)) if out.len() as u64 <= MAX_REPLY);
        if !clean {
            // 超时、没人要了、占的内存超了，或读不下去，或回复大得离谱（它还在往管道里写）：杀掉。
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
            None => Err(Failure::Failed(tr_fmt!(
                "渲染进程意外结束：{}",
                status.map_or_else(|e| reason::io_error(&e), describe_exit)
            ))),
        },
        Heard::Reply(Ok(_)) => Err(Failure::Failed(tr("渲染进程的回复大得不正常").into())),
        Heard::Reply(Err(e)) => Err(Failure::Failed(tr_fmt!("读不到渲染进程的回复：{e}", e = e))),
        Heard::TimedOut => Err(Failure::Failed(trn!(
            limits.timeout.as_secs(),
            "超过 {secs} 秒还没画完，放弃了",
            secs = limits.timeout.as_secs()
        ))),
        Heard::Abandoned => Err(Failure::Failed(tr("不需要这张图了，已中止渲染").into())),
        Heard::OverMemory => Err(Failure::Failed(tr_fmt!(
            "渲染占用的内存超过了 {} MiB，放弃了",
            limits.memory >> 20
        ))),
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
    /// 子进程占的内存超了上限：只有系统限不住内存的 macOS 会走到这里，其余平台是子进程自己被系统掐掉。
    OverMemory,
}

/// 等回复；每隔一小会儿问一声这份结果还有没有人要、子进程有没有超出内存上限，没人要或超了就不等了。
fn wait(
    receiver: &mpsc::Receiver<Reply>,
    timeout: Duration,
    over_memory: &dyn Fn() -> bool,
) -> Heard {
    let deadline = Instant::now() + timeout;
    loop {
        let slice = deadline.saturating_duration_since(Instant::now()).min(POLL);
        match receiver.recv_timeout(slice) {
            Ok(reply) => return Heard::Reply(reply),
            // 读线程没留下回复就没了：只会是它 panic 了
            Err(RecvTimeoutError::Disconnected) => {
                return Heard::Reply(Err(io::Error::other(tr("读取线程意外结束"))));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancel::abandoned() {
            return Heard::Abandoned;
        }
        if over_memory() {
            return Heard::OverMemory;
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
    std::env::current_exe().map_err(|e| tr_fmt!("找不到自己的位置：{e}", e = e))
}

/// 拉起子进程的命令。子进程不读配置，语言只能靠环境变量定（见 [`crate::i18n::init`]）：
/// 把窗口现在用的语言交给它，它说出来的错误与说明才和界面是同一种语言（设置里固定了英文、
/// 系统却是中文时尤其如此）。
#[cfg(not(test))]
fn helper(job: &str) -> Result<Command, String> {
    let mut command = Command::new(own_exe()?);
    command.arg(HELPER).arg(job).env(LANG_VAR, lang().code());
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
        .env(tests::ENV, job)
        .env(LANG_VAR, lang().code());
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
            let (w, h, note_len, pages) = (
                word(body, 1)?,
                word(body, 5)?,
                word(body, 9)?,
                word(body, 13)?,
            );
            let note = body.get(17..17usize.checked_add(note_len)?)?;
            let note = (!note.is_empty()).then(|| String::from_utf8_lossy(note).into_owned());
            let pixels = start + 17 + note_len;
            if w == 0 || h == 0 || w.checked_mul(h)?.checked_mul(4)? != out.len() - pixels {
                return Some(Err(tr("渲染进程的回复对不上").into()));
            }
            out.drain(..pixels);
            Some(Ok(Rendered {
                width: w,
                height: h,
                rgba: out,
                note,
                pages: pages.max(1),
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
            Some(0xC000_00FD) => tr("栈溢出（嵌套太深）").into(),
            Some(0xC000_0409) => tr("异常终止（多半是申请不到内存）").into(),
            Some(0xC000_0017 | 0xC000_012D) => tr("内存不足").into(),
            Some(0xC000_0005) => tr("访问了无效的内存").into(),
            Some(code) => tr_fmt!("退出码 {code}", code = format!("{:#X}", code)),
            None => tr("原因不明").into(),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        match (status.signal(), status.code()) {
            (Some(6), _) => tr("异常终止（多半是申请不到内存或栈溢出）").into(),
            (Some(9), _) => tr("被系统结束（多半是内存不足）").into(),
            (Some(11), _) => tr("栈溢出或访问了无效的内存").into(),
            (Some(signal), _) => tr_fmt!("收到信号 {signal}", signal = signal),
            (None, Some(code)) => tr_fmt!("退出码 {code}", code = code),
            (None, None) => tr("原因不明").into(),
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
        .map_err(|e| tr_fmt!("读不到要处理的数据：{e}", e = e))
        .and_then(|_| work(job, input));
    let mut out = io::stdout().lock();
    match reply(&mut out, &result).and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// 在栈大的线程里做活，panic 也只是这一份的失败。`input` 是页码加文件内容，见模块文档。
fn work(job: &str, input: Vec<u8>) -> Result<Rendered, String> {
    let Some(job) = find(job) else {
        return Err(tr_fmt!("不认识的活：{job}", job = job));
    };
    let Some((head, _)) = input.split_first_chunk::<4>() else {
        return Err(tr("收到的数据缺了页码").into());
    };
    let page = u32::from_le_bytes(*head) as usize;
    on_big_stack(|| job(&input[4..], page))
}

/// 在栈大的线程里做 `work`：嵌套很深的内容（表单套表单、组套组）靠递归处理，默认的栈不够用，
/// 栈溢出会让整个进程直接消失。panic 也兜住，只算这一份的失败。
///
/// 子进程用它做活；起不了子进程、只好在本进程里画的退路上也用它，免得把主程序撑爆。
pub(super) fn on_big_stack<T: Send>(
    work: impl FnOnce() -> Result<T, String> + Send,
) -> Result<T, String> {
    thread::scope(|scope| {
        thread::Builder::new()
            .name("pikna-isolated".into())
            .stack_size(STACK)
            .spawn_scoped(scope, inherit(|| guard::run_fallible(tr("渲染"), work)))
            .map_err(|e| tr_fmt!("无法创建渲染线程：{e}", e = e))?
            .join()
            .unwrap_or_else(|_| Err(tr("渲染线程意外结束").into()))
    })
}

fn reply(out: &mut impl Write, result: &Result<Rendered, String>) -> io::Result<()> {
    out.write_all(MARK)?;
    match result {
        Ok(r) => {
            let note = r.note.as_deref().unwrap_or_default();
            out.write_all(&[OK])?;
            for n in [r.width, r.height, note.len(), r.pages] {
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

    /// 内存由作业对象限着，超了子进程自己就没了，主进程不用另外盯。
    pub(super) fn over_memory(_pid: u32, _limit: u64) -> bool {
        false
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

    /// macOS 没有能限住内存的机制（`RLIMIT_DATA` 不管用）：限制由主进程一边等一边量（见 [`over_memory`]），
    /// 另外有时限。
    #[cfg(not(target_os = "linux"))]
    fn restrict(_memory: u64) {}

    /// 子进程眼下占的内存是否超了上限。Linux 的 `RLIMIT_DATA` 超了子进程自己就没了，不用另外盯；
    /// macOS 只能主进程来量：失控的渲染每秒能吃几百 MiB，等到时限（一分钟）再杀，机器早就卡死了。
    #[cfg(target_os = "macos")]
    pub(super) fn over_memory(pid: u32, limit: u64) -> bool {
        crate::memory::footprint(pid).is_some_and(|used| used > limit)
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn over_memory(_pid: u32, _limit: u64) -> bool {
        false
    }
}

#[cfg(test)]
mod tests;
