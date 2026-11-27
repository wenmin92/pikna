//! 测试用的替身：假装是 pikna.exe（tests/launch.rs 把它拷成启动器旁边的 pikna.exe）。
//!
//! 命令行里的口令从左往右一个个办，不认得的当没看见（所以 `convert`、图片路径这些照写无妨）：
//!
//! - `say 字`：往标准输出写一行
//! - `warn 字`：往标准错误写一行
//! - `list`：把收到的每个参数各写一行，前后加方括号，空串与空格都看得出来
//! - `deaf`：（Windows）从这里起不理 Ctrl+C 与 Ctrl+Break
//! - `cwd`：往标准输出写当前目录
//! - `cat`：把标准输入原样抄到标准输出
//! - `hold 目录`：在目录里建 `started`，等到目录里出现 `release` 才继续，继续时建 `finished`
//! - `exit 数`：用这个退出码退出
//!
//! 环境变量 `FAKE_PIKNA_LOG` 指向一个文件的话，一启动先把收到的参数（每个一行）写进去：
//! 开窗口的用法里没有输出可看，只能靠它。

use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::exit;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// 等 `release` 最多等这么久：测试出了岔子也别让替身永远挂着。
const GIVE_UP: Duration = Duration::from_secs(60);

fn main() {
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();

    if let Some(log) = env::var_os("FAKE_PIKNA_LOG") {
        fs::write(log, args.join("\n")).expect("写 FAKE_PIKNA_LOG");
    }

    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "say" => println!("{}", words.next().expect("say 后面要有字")),
            "warn" => eprintln!("{}", words.next().expect("warn 后面要有字")),
            "list" => {
                for arg in &args {
                    println!("[{arg}]");
                }
            }
            "deaf" => ignore_interrupts(),
            "cwd" => println!("{}", env::current_dir().expect("当前目录").display()),
            "cat" => {
                let mut input = Vec::new();
                io::stdin().read_to_end(&mut input).expect("读标准输入");
                io::stdout().write_all(&input).expect("写标准输出");
                io::stdout().flush().expect("冲刷标准输出");
            }
            "hold" => hold(Path::new(words.next().expect("hold 后面要有目录"))),
            "exit" => {
                let code = words.next().and_then(|n| n.parse::<i32>().ok());
                exit(code.expect("exit 后面要有数"));
            }
            _ => {}
        }
    }
}

/// Windows：Ctrl+C 与 Ctrl+Break 都不理（真的 pikna.exe 会被它们结束，替身要当个“结束不了”的对照）。
#[cfg(windows)]
fn ignore_interrupts() {
    unsafe extern "system" fn swallow(_event: u32) -> i32 {
        1
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    // SAFETY: 标准的 Win32 调用，处理函数不碰任何状态。
    unsafe {
        SetConsoleCtrlHandler(Some(swallow), 1);
    }
}

#[cfg(not(windows))]
fn ignore_interrupts() {}

fn hold(dir: &Path) {
    fs::write(dir.join("started"), b"").expect("建 started");
    let began = Instant::now();
    while !dir.join("release").exists() && began.elapsed() < GIVE_UP {
        sleep(Duration::from_millis(20));
    }
    fs::write(dir.join("finished"), b"").expect("建 finished");
}
