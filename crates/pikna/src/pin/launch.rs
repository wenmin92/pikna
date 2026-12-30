//! 拉起贴图进程：把要贴的图交给它，等它说“好了”。
//!
//! 看图的窗口与命令行都走这里。图经标准输入交过去，进程把图读完、窗口建好才在标准输出上说一行 [`READY`]，
//! 所以返回 `Ok` 就是贴图确实出现了；进程没能起来（连不上窗口系统、图交不全……）返回它留在错误输出里的话。
//! 返回的 [`Child`] 就是那个进程：它会一直活到最后一张贴图被关掉，调用方不用等它，也可以 `wait` 着收尸。

use std::io::{BufRead, BufReader, BufWriter, Read};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows_sys::Win32::Foundation::{
    SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
};
#[cfg(windows)]
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{wire, Options, Pin};
use crate::i18n::{lang, tr, tr_fmt, LANG_VAR};

/// 贴图进程的第一个参数。
pub(super) const HOST: &str = "__pin";
/// 贴图进程把图读完、窗口建好之后，在标准输出上说的一行。
pub(super) const READY: &str = "ready";
/// 最多等贴图进程多久。冷启动的慢机器上也许要好几秒；等到这么久它还活着、只是没出声，就当它成了。
const READY_WAIT: Duration = Duration::from_secs(10);
/// 进程没说“好了”就走了：最多再等它多久，免得一个赖着不走的进程卡住调用方。
const EXIT_WAIT: Duration = Duration::from_secs(2);
/// 进程留在错误输出里的话最多收多少字节。
const COMPLAINT_LIMIT: u64 = 4096;

/// Launch (or reuse a running) pin host process, handing over `pins`.
/// Returns `Ok(Some(child))` when a new host process was spawned, or `Ok(None)` when
/// an already-running host accepted the pins over IPC.
pub fn start(pins: &[Pin], options: Options) -> Result<Option<Child>, String> {
    for pin in pins {
        pin.check()?;
    }
    if super::ipc::try_open(pins, options) {
        return Ok(None);
    }
    start_fresh(pins, options).map(Some)
}

/// Spawn a fresh pin host process directly (used when IPC confirmed none is running).
pub(super) fn start_fresh(pins: &[Pin], options: Options) -> Result<Child, String> {
    start_with(host_command(own_exe()?), pins, options, READY_WAIT)
}

/// 贴图进程的启动命令：第一个参数是 [`HOST`]。它不读配置，语言只能靠环境变量定（见
/// [`crate::i18n::init`]）：把现在用的语言交给它，它在错误输出里说的话才和窗口、命令行是同一种语言
/// （设置里固定了英文、系统却是中文时尤其如此）。
fn host_command(exe: PathBuf) -> Command {
    let mut command = Command::new(exe);
    command.arg(HOST).env(LANG_VAR, lang().code());
    command
}

/// [`start`] 的内核：贴图进程的启动命令由调用方给，方便测试。
fn start_with(
    mut command: Command,
    pins: &[Pin],
    options: Options,
    wait: Duration,
) -> Result<Child, String> {
    // 交不过去的图（太大、没有画面）不必拉起进程再被它拒绝
    for pin in pins {
        pin.check()?;
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    detach(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| tr_fmt!("无法启动贴图：{e}", e = e))?;
    let (Some(stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(tr("无法与贴图进程通信").to_string());
    };
    // 进程读完才会说“好了”，所以先把图写完；写完关掉这一头，它才知道没有更多了
    let sent = {
        let mut out = BufWriter::with_capacity(1 << 16, stdin);
        wire::write(&mut out, pins, options)
    };
    if let Err(e) = &sent {
        if e.kind() == std::io::ErrorKind::InvalidInput {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e.to_string());
        }
    }
    let (tx, rx) = mpsc::channel();
    let listening = thread::Builder::new()
        .name("pikna-pin-ready".into())
        .spawn(move || {
            let _ = tx.send(heard_ready(stdout));
        });
    if listening.is_err() {
        // 听不了就不等了：进程要是起来了，窗口自然会出现
        return Ok(child);
    }
    match (sent, rx.recv_timeout(wait)) {
        (Ok(()), Ok(true)) => Ok(child),
        // 迟迟不出声：也许是机器慢，进程还活着，窗口随后会出现
        (Ok(()), Err(mpsc::RecvTimeoutError::Timeout)) => Ok(child),
        _ => Err(explain(&mut child, stderr)),
    }
}

/// 读贴图进程的标准输出，直到它说了 [`READY`]（真）或者关掉了输出（假）。别的话（调试时的输出）不理。
fn heard_ready(stdout: ChildStdout) -> bool {
    let mut lines = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        match lines.read_line(&mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) if line.trim() == READY => return true,
            Ok(_) => {}
        }
    }
}

/// 进程没能起来：它留下的话，没有话就报退出码。
fn explain(child: &mut Child, stderr: ChildStderr) -> String {
    // 先等它走（赖着不走就让它走）：错误输出到进程没了才读得到头，不然会一直等下去
    let code = exit_code(child);
    let mut raw = Vec::new();
    let _ = stderr.take(COMPLAINT_LIMIT).read_to_end(&mut raw);
    let said = String::from_utf8_lossy(&raw);
    match said.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some(line) => without_program_name(line).chars().take(300).collect(),
        None => match code {
            Some(code) => tr_fmt!("贴图进程没能启动（退出码 {code}）", code = code),
            None => tr("贴图进程没能启动").to_string(),
        },
    }
}

/// 去掉一句话开头的“pikna:”：贴图进程自己说话带着程序名，转述给用户时外面已经有一层说明，不必叠两个。
fn without_program_name(line: &str) -> &str {
    // 带哪种冒号都剥：这是在认别人说的话，不是在显示，不随界面语言变
    line.strip_prefix("pikna:")
        .or_else(|| line.strip_prefix("pikna：")) // i18n: keep
        .map_or(line, str::trim_start)
}

/// 等进程退出（最多 [`EXIT_WAIT`]），没退就让它退。
fn exit_code(child: &mut Child) -> Option<i32> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) if start.elapsed() < EXIT_WAIT => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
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

/// 贴图进程要比拉起它的人活得久：Windows 上不弹控制台窗口（调试版是控制台程序），也不攥着拉起它的人的
/// 标准输入输出；Unix 上自成一组，终端关掉或在终端里按 Ctrl+C 时不跟着没了。
#[cfg(windows)]
fn detach(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
    keep_terminal_handles_private();
}

/// 只把子进程的标准输入输出设成管道还不够：Windows 上启动子进程会把父进程所有“可继承”的句柄都带过去
/// （Rust 的标准库没有改用句柄清单），终端交给我们的管道句柄一般就是可继承的，贴图进程便悄悄攥住了
/// 管道的另一头，`$x = pikna pin 图.png` 之类捕获输出的写法要等贴图全关掉才结束。
/// 先把自己的这三个句柄设成不可继承（给子进程的标准输入输出是 Rust 另外复制出来的，不受影响）。
#[cfg(windows)]
fn keep_terminal_handles_private() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: 标准的 Win32 调用，只是向系统要句柄。
        make_private(unsafe { GetStdHandle(which) });
    }
}

/// 把一个句柄设成不可继承。没有这个句柄（空、无效）就不管；改不成也无妨（只是贴图进程会攥着管道，
/// 贴图本身不受影响）。
#[cfg(windows)]
fn make_private(handle: HANDLE) {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return;
    }
    // SAFETY: 句柄由系统给出，在进程存续期间有效；改的只是它的“可继承”标记。
    unsafe {
        SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
    }
}

#[cfg(unix)]
fn detach(command: &mut Command) {
    command.process_group(0);
}

#[cfg(test)]
mod tests;
