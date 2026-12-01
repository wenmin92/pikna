//! 外部工具：把配置里的命令行展开成程序与参数，再在后台启动。
//!
//! 命令行先按空白切成参数（引号括起来的部分算一个；引号里原样保留、不转义，
//! 因为 Windows 路径里全是反斜杠），再在每个参数里替换占位符，所以路径里有空格也不会被拆开：
//!
//! - `%f` 当前文件的完整路径，`%d` 所在的文件夹，`%n` 文件名，`%b` 不含扩展名的文件名；
//! - `%%` 是一个百分号；别的 `%x` 原样保留；
//! - 命令行里一个占位符都没有时，当前文件的路径会作为最后一个参数补上。

use crate::i18n::{tr, tr_fmt};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

/// 一个参数里的一小段：原样的文字，或要换成文件信息的占位符。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// `%f`
    Full,
    /// `%d`
    Dir,
    /// `%n`
    Name,
    /// `%b`
    Base,
}

impl Slot {
    fn from_letter(c: char) -> Option<Slot> {
        match c {
            'f' => Some(Slot::Full),
            'd' => Some(Slot::Dir),
            'n' => Some(Slot::Name),
            'b' => Some(Slot::Base),
            _ => None,
        }
    }

    fn fill(self, file: &Path) -> OsString {
        match self {
            Slot::Full => file.as_os_str().to_os_string(),
            Slot::Dir => file
                .parent()
                .map(|d| d.as_os_str().to_os_string())
                .unwrap_or_default(),
            Slot::Name => file
                .file_name()
                .map(OsStr::to_os_string)
                .unwrap_or_default(),
            Slot::Base => file
                .file_stem()
                .map(OsStr::to_os_string)
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Slot(Slot),
}

/// 按空白切成参数。引号（单双都行）括起来的部分连空白一起算进当前参数，可以出现在参数中间；
/// 引号本身不留。
fn split(run: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    // 当前参数已经开始了（`""` 这样的空参数也算开始）
    let mut started = false;
    let mut quote: Option<char> = None;
    for c in run.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(c);
                started = true;
            }
        }
    }
    if let Some(q) = quote {
        return Err(tr_fmt!("命令行里的引号 {q} 没有配对", q = q));
    }
    if started {
        args.push(current);
    }
    Ok(args)
}

/// 把一个参数拆成文字与占位符。
fn pieces(arg: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut chars = arg.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            text.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('%') => {
                chars.next();
                text.push('%');
            }
            Some(letter) => match Slot::from_letter(letter) {
                Some(slot) => {
                    chars.next();
                    if !text.is_empty() {
                        out.push(Piece::Text(std::mem::take(&mut text)));
                    }
                    out.push(Piece::Slot(slot));
                }
                None => text.push('%'),
            },
            None => text.push('%'),
        }
    }
    if !text.is_empty() || out.is_empty() {
        out.push(Piece::Text(text));
    }
    out
}

fn render(pieces: &[Piece], file: &Path) -> OsString {
    let mut out = OsString::new();
    for piece in pieces {
        match piece {
            Piece::Text(t) => out.push(t),
            Piece::Slot(slot) => out.push(slot.fill(file)),
        }
    }
    out
}

/// 展开命令行：第一项是程序，其余是参数。
pub fn expand(run: &str, file: &Path) -> Result<Vec<OsString>, String> {
    let args = split(run)?;
    if args.is_empty() {
        return Err(tr("命令行是空的").to_string());
    }
    let parsed: Vec<Vec<Piece>> = args.iter().map(|a| pieces(a)).collect();
    let mentions_file = parsed.iter().flatten().any(|p| matches!(p, Piece::Slot(_)));
    let mut out: Vec<OsString> = parsed.iter().map(|p| render(p, file)).collect();
    if !mentions_file {
        out.push(file.as_os_str().to_os_string());
    }
    Ok(out)
}

fn describe(program: &OsStr, error: &io::Error) -> String {
    let name = program.to_string_lossy();
    match error.kind() {
        io::ErrorKind::NotFound => {
            tr_fmt!(
                "找不到程序“{name}”（检查 run 里的路径，或把它所在的文件夹加进 PATH）",
                name = name
            )
        }
        io::ErrorKind::PermissionDenied => tr_fmt!("没有权限运行“{name}”", name = name),
        _ => tr_fmt!("无法启动“{name}”：{error}", name = name, error = error),
    }
}

/// 启动一个程序然后不管它：输出丢掉，不等它结束（另起一个线程收尸，
/// 免得在类 Unix 系统上留下僵尸进程）。`dir` 是它的工作目录。
pub fn spawn(program: &OsStr, args: &[OsString], dir: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    let mut child = command.spawn().map_err(|e| describe(program, &e))?;
    let _ = thread::Builder::new()
        .name("pikna-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

/// 用 `file` 展开 `run` 并启动；工作目录是文件所在的文件夹。
pub fn launch(run: &str, file: &Path) -> Result<(), String> {
    let mut parts = expand(run, file)?;
    let program = parts.remove(0);
    spawn(&program, &parts, file.parent())
}

#[cfg(test)]
mod tests;
