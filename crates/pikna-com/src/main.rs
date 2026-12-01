//! `pikna.com`：Windows 终端里的命令行入口。
//!
//! 发布版的 `pikna.exe` 是图形程序（不然从资源管理器打开会闪一下黑窗口），cmd 与 PowerShell 不会等
//! 图形程序做完，退出码也拿不到。这个小程序补上这一环：Windows 找可执行文件时按 PATHEXT 的顺序，
//! `.com` 排在 `.exe` 前面，所以在终端里敲 `pikna`，先找到的是它。它自己是控制台程序，
//! 去同一个文件夹里找 `pikna.exe`（只找那里，不找当前目录或 PATH，免得被同名程序顶替），然后分两种情形：
//!
//! - 命令行用法（`convert`、`keys`、`config`、`--help`……，认哪些见 `cli/commands.rs`）：
//!   把参数原样交给 `pikna.exe`，标准输入输出沿用自己的（管道与重定向照常），等它做完，用它的退出码退出。
//! - 别的（打开图像，或什么也不写）：让 `pikna.exe` 开窗口，自己马上退出，终端的提示符立刻回来。
//!   不把终端的标准输入输出交给窗口程序：窗口开着的时候它还攥着管道的另一头，
//!   `$x = pikna 图.png` 这样接管道的写法就等不到结束了。
//!
//! `pikna.exe` 本身不受影响：资源管理器、文件关联、`pikna register` 登记的都是它。
//!
//! 启动器自己只有出了岔子（找不到或启动不了 `pikna.exe`）才开口。它没有语言包（越小越好），那几句话
//! 只有中文与英文两种，由 [`chinese`] 挑；转交出去的命令行用法说什么话，是 `pikna.exe` 自己的事。

// 与 pikna.exe 共用同一份清单：两边认的命令不会各说各话。
#[path = "../../pikna/src/cli/commands.rs"]
mod commands;

#[cfg(test)]
use std::cell::Cell;
use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// 要启动的程序，与自己放在同一个文件夹里。
const TARGET: &str = if cfg!(windows) { "pikna.exe" } else { "pikna" };

/// 退出码：找不到或启动不了 pikna.exe（与 POSIX 里“找不到命令”的 127 一致）。
const EXIT_CANNOT_START: i32 = 127;

/// 指定界面语言的环境变量，与 pikna.exe 认的是同一个。
const LANG_VAR: &str = "PIKNA_LANG";

#[cfg(test)]
thread_local! {
    /// 测试各在自己的线程里跑：只改本线程用哪种语言，别的测试照常按环境定。
    static OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// 启动器的话用中文还是英文。
///
/// 环境变量 `PIKNA_LANG`（`zh`、`en`，也认 `zh-CN`、`en_US` 这样的写法）说了算；没设或认不出，就看系统的
/// 显示语言：是中文就用中文，其余用英文。这与 pikna.exe 在设置里选“自动”时的选法是一回事；
/// 设置里固定了某种语言的话，启动器不读配置，不知道。
fn chinese() -> bool {
    #[cfg(test)]
    if let Some(chinese) = OVERRIDE.with(Cell::get) {
        return chinese;
    }
    static CHINESE: OnceLock<bool> = OnceLock::new();
    *CHINESE.get_or_init(|| chosen(env::var(LANG_VAR).ok().as_deref(), system_is_chinese))
}

/// `var` 是环境变量的值：写明了语言就是它（只看第一段字母），否则问系统。
fn chosen(var: Option<&str>, system_is_chinese: impl FnOnce() -> bool) -> bool {
    let primary: String = var
        .unwrap_or_default()
        .trim()
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    match primary.to_ascii_lowercase().as_str() {
        "zh" => true,
        "en" => false,
        _ => system_is_chinese(),
    }
}

/// 系统的显示语言是不是中文（Windows 上看当前用户的界面语言）。
#[cfg(windows)]
fn system_is_chinese() -> bool {
    /// 语言标识的低 10 位是主语言，中文是 0x04（简体、繁体、香港……都是）。
    const PRIMARY_MASK: u16 = 0x03FF;
    const LANG_CHINESE: u16 = 0x04;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }

    // SAFETY: 不带参数、只读系统设置的 Win32 调用。
    let id = unsafe { GetUserDefaultUILanguage() };
    id & PRIMARY_MASK == LANG_CHINESE
}

/// 别的系统：照惯例看 `LC_ALL`、`LC_MESSAGES`、`LANG` 里先设了的那个。
#[cfg(not(windows))]
fn system_is_chinese() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()))
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("zh"))
}

/// 只在测试里：在 `f` 期间让本线程的启动器说中文（`true`）或英文（出来时恢复）。
#[cfg(test)]
fn with_chinese<R>(chinese: bool, f: impl FnOnce() -> R) -> R {
    let before = OVERRIDE.with(|cell| cell.replace(Some(chinese)));
    let result = f();
    OVERRIDE.with(|cell| cell.set(before));
    result
}

/// 找不到自己放在哪里。
fn cannot_tell_where_i_am(e: &io::Error) -> String {
    if chinese() {
        format!("不知道自己放在哪里：{e}") // i18n: keep
    } else {
        format!("Cannot tell where this program is: {e}")
    }
}

/// 旁边没有要启动的程序。
fn cannot_find_beside_me(dir: &str) -> String {
    if chinese() {
        format!("找不到 {TARGET}（它要和这个程序放在同一个文件夹里：{dir}）") // i18n: keep
    } else {
        format!("Cannot find {TARGET} (it must be in the same folder as this program: {dir})")
    }
}

/// 有这个程序，但启动不了。
fn cannot_start(target: &Path, e: &io::Error) -> String {
    if chinese() {
        format!("启动不了 {}：{e}", target.display()) // i18n: keep
    } else {
        format!("Cannot start {}: {e}", target.display())
    }
}

fn main() {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let started = env::current_exe()
        .map_err(|e| cannot_tell_where_i_am(&e))
        .and_then(|me| target_beside(&me));
    let code = match started {
        Ok(target) => run(&target, &args),
        Err(why) => fail(&why),
    };
    std::process::exit(code);
}

/// 与启动器同一个文件夹里的 pikna.exe。
fn target_beside(launcher: &Path) -> Result<PathBuf, String> {
    let target = launcher.with_file_name(TARGET);
    if target.is_file() {
        Ok(target)
    } else {
        let dir = launcher
            .parent()
            .map_or_else(String::new, |dir| dir.display().to_string());
        Err(cannot_find_beside_me(&dir))
    }
}

/// 第一个参数是命令行用法的话，要等 pikna.exe 做完；否则是要开窗口。
fn is_command_line(args: &[OsString]) -> bool {
    args.first()
        .and_then(|first| first.to_str())
        .is_some_and(commands::is_command)
}

/// 按用法办事，返回退出码。
fn run(target: &Path, args: &[OsString]) -> i32 {
    if is_command_line(args) {
        forward(target, args)
    } else {
        open_window(target, args)
    }
}

/// 命令行用法：参数原样交过去，输入输出沿用自己的，等它做完，用它的退出码。
fn forward(target: &Path, args: &[OsString]) -> i32 {
    ignore_interrupts();
    // `pikna pin` 会留下比 pikna.exe 活得久的贴图进程。`Stdio::inherit` 交给 pikna.exe 的是复制出来的句柄，
    // 终端交给我们的原件若还可继承，pikna.exe 又会连原件一起带给贴图进程，管道就被攥住了
    keep_terminal_handles_private();
    match Command::new(target).args(args).status() {
        // 被信号杀掉（只有非 Windows 上才有）没有退出码，按失败算
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => fail(&cannot_start(target, &e)),
    }
}

/// 开窗口：让它自己去跑，不等，也不把终端的输入输出交给它。
fn open_window(target: &Path, args: &[OsString]) -> i32 {
    keep_terminal_handles_private();
    let started = Command::new(target)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match started {
        // 不 wait：丢掉 Child 并不会结束那个进程，我们一退出它就是独立的了
        Ok(_window) => 0,
        Err(e) => fail(&cannot_start(target, &e)),
    }
}

fn fail(why: &str) -> i32 {
    if chinese() {
        eprintln!("pikna.com：{why}"); // i18n: keep
    } else {
        eprintln!("pikna.com: {why}");
    }
    EXIT_CANNOT_START
}

/// 只把标准输入输出设成 `Stdio::null()` 还不够：Windows 上启动子进程会把父进程所有“可继承”的句柄都带过去
/// （Rust 的标准库没有改用句柄清单），终端交给启动器的管道句柄一般就是可继承的，窗口程序便悄悄攥住了
/// 管道的另一头，`$x = pikna 图.png` 要等窗口关掉才结束。先把自己的这三个句柄设成不可继承。
/// 转交命令行用法时也要这样，理由见 [`forward`]。
#[cfg(windows)]
fn keep_terminal_handles_private() {
    // 这三个是 Win32 里 (DWORD)-10、-11、-12 的约定值
    const STD_HANDLES: [u32; 3] = [0xFFFF_FFF6, 0xFFFF_FFF5, 0xFFFF_FFF4];
    const HANDLE_FLAG_INHERIT: u32 = 1;
    /// 没有这个句柄时 GetStdHandle 给 NULL；出错时给 INVALID_HANDLE_VALUE（-1）。
    const NO_HANDLE: [isize; 2] = [0, -1];

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
    }

    for which in STD_HANDLES {
        // SAFETY: 标准的 Win32 调用，句柄由系统给出且在进程存续期间有效；改的只是它的“可继承”标记。
        // 改不成也无妨（只是窗口程序会攥着管道，不影响打开图片）。
        unsafe {
            let handle = GetStdHandle(which);
            if !NO_HANDLE.contains(&handle) {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(not(windows))]
fn keep_terminal_handles_private() {}

/// 在终端里按 Ctrl+C，整个控制台上的程序都会收到：pikna.exe 照默认的办法收场，
/// 这里不跟着立刻死，等它收完场，用它的退出码退出，提示符才不会赶在它前面回来。
/// （“忽略 Ctrl+C”的开关会传给子进程，pikna.exe 就中断不了了，所以装的是一个只吞掉事件的处理函数。）
#[cfg(windows)]
fn ignore_interrupts() {
    /// CTRL_C_EVENT 与 CTRL_BREAK_EVENT 吞掉；关闭窗口、注销、关机照常。
    unsafe extern "system" fn swallow(event: u32) -> i32 {
        i32::from(event == 0 || event == 1)
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    // SAFETY: 标准的 Win32 调用；处理函数是个不碰任何状态的 extern "system" 函数，进程存续期间一直有效。
    // 装不上也无妨（只是 Ctrl+C 时这里会跟着退出）。
    unsafe {
        SetConsoleCtrlHandler(Some(swallow), 1);
    }
}

#[cfg(not(windows))]
fn ignore_interrupts() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_the_commands_wait_for_pikna() {
        for command in commands::COMMANDS {
            assert!(is_command_line(&args(&[command, "x"])), "{command}");
        }
        // 图像路径、什么也不写、不认得的选项：开窗口就走
        assert!(!is_command_line(&args(&[])));
        assert!(!is_command_line(&args(&["photo.jpg"])));
        assert!(!is_command_line(&args(&["C:\\pics\\convert"])));
        assert!(!is_command_line(&args(&["--no-such-option"])));
        assert!(!is_command_line(&args(&["photo.jpg", "convert"])));
        // 只看第一个参数，且大小写要对
        assert!(!is_command_line(&args(&["Convert"])));
    }

    #[test]
    fn the_target_is_looked_for_next_to_the_launcher_and_nowhere_else() {
        let dir = env::temp_dir().join(format!("pikna-com-unit-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("建临时目录");
        let launcher = dir.join("pikna.com");

        let why = with_chinese(true, || target_beside(&launcher)).expect_err("旁边还没有 pikna");
        // 说明里要写出找的是什么、在哪里找
        assert!(why.contains(TARGET), "{why}");
        assert!(why.contains("同一个文件夹"), "{why}");
        assert!(why.contains(&dir.display().to_string()), "{why}");
        // 英文也一样
        let why = with_chinese(false, || target_beside(&launcher)).expect_err("旁边还没有 pikna");
        assert!(why.contains(TARGET), "{why}");
        assert!(why.contains("same folder"), "{why}");
        assert!(why.contains(&dir.display().to_string()), "{why}");

        // 目录不算：必须是文件
        fs::create_dir(dir.join(TARGET)).expect("建同名目录");
        assert!(target_beside(&launcher).is_err());
        fs::remove_dir(dir.join(TARGET)).expect("删同名目录");

        fs::write(dir.join(TARGET), b"x").expect("放一个文件");
        assert_eq!(target_beside(&launcher), Ok(dir.join(TARGET)));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_language_follows_the_variable_and_otherwise_the_system() {
        // 写明了的就是它，不问系统
        for (var, chinese) in [
            ("zh", true),
            ("zh-CN", true),
            ("ZH_tw.UTF-8", true),
            ("en", false),
            ("en_US", false),
            (" en ", false),
        ] {
            assert_eq!(chosen(Some(var), || panic!("不该问系统")), chinese, "{var}");
        }
        // 没设、写空了、写了不认得的：问系统
        for var in [None, Some(""), Some("fr"), Some("auto"), Some("1")] {
            assert!(chosen(var, || true), "{var:?}");
            assert!(!chosen(var, || false), "{var:?}");
        }
    }

    #[test]
    fn what_goes_wrong_is_said_in_the_language_asked_for() {
        let boom = io::Error::other("boom");
        let exe = Path::new("some-folder").join(TARGET);

        with_chinese(true, || {
            assert_eq!(cannot_tell_where_i_am(&boom), "不知道自己放在哪里：boom");
            assert_eq!(
                cannot_find_beside_me("C:\\x"),
                format!("找不到 {TARGET}（它要和这个程序放在同一个文件夹里：C:\\x）")
            );
            assert_eq!(
                cannot_start(&exe, &boom),
                format!("启动不了 {}：boom", exe.display())
            );
        });
        with_chinese(false, || {
            assert_eq!(
                cannot_tell_where_i_am(&boom),
                "Cannot tell where this program is: boom"
            );
            assert_eq!(
                cannot_find_beside_me("C:\\x"),
                format!(
                    "Cannot find {TARGET} (it must be in the same folder as this program: C:\\x)"
                )
            );
            assert_eq!(
                cannot_start(&exe, &boom),
                format!("Cannot start {}: boom", exe.display())
            );
        });
    }
}
