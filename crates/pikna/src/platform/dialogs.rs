//! 文件对话框的请求与答案，以及 Windows 以外平台上的实现。
//!
//! Windows 有现成的原生对话框（见 `platform.rs`）。其他平台不绑定 GTK / AppKit（体积不允许），
//! 而是借系统里现成的程序弹对话框：Linux 等用 zenity 或 kdialog，macOS 用 osascript。
//! 这些程序一弹出来就要等用户操作，所以在后台线程里跑（见 [`run`]），随时可以叫停。
//!
//! 命令行的拼装与输出的解析都是纯函数，在任何平台上都能测试。

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use super::FileFilter;
use crate::i18n::{tr, tr_fmt};

/// 等对话框程序时多久看一眼它退出了没有、是不是被叫停了。
const POLL: Duration = Duration::from_millis(30);

/// 要弹出的对话框。
#[derive(Clone, Debug)]
pub enum Request {
    /// 选一个文件；`filters` 的第一组是默认的。`current` 是正看着的文件：对话框从它所在的
    /// 文件夹开始，能选中它的话就选中。
    Open {
        filters: Vec<FileFilter>,
        current: Option<PathBuf>,
    },
    /// 选保存的目标：预填 `name`；`selected` 是默认格式在 `filters` 里的序号。
    Save {
        /// 只有原生对话框（Windows）用得上：外部程序的保存对话框说不出用户选了哪个过滤项，
        /// 给了它反而让人以为选了就算数，所以不给。
        #[cfg_attr(not(windows), allow(dead_code))]
        filters: Vec<FileFilter>,
        name: String,
        start: Option<PathBuf>,
        selected: usize,
    },
    /// 选一个文件夹。
    Folder { start: Option<PathBuf> },
}

impl Request {
    /// 对话框的标题。
    pub fn title(&self) -> &'static str {
        match self {
            Request::Open { .. } => tr("打开图像或压缩包"),
            Request::Save { .. } => tr("另存为"),
            Request::Folder { .. } => tr("选择文件夹"),
        }
    }
}

/// 对话框的答案。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Answer {
    /// 选中的文件（打开）或文件夹。
    Path(PathBuf),
    /// 保存的目标，以及所选过滤项的序号（对应 [`Request::Save`] 的 `filters`）。
    Save { path: PathBuf, filter: usize },
    /// 用户取消。
    Cancelled,
    /// 这台机器上弹不出对话框；原因写给用户看。
    Unavailable(String),
}

/// 借来弹对话框的外部程序。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Backend {
    Zenity,
    Kdialog,
    Osascript,
}

impl Backend {
    fn program(self) -> &'static str {
        match self {
            Backend::Zenity => "zenity",
            Backend::Kdialog => "kdialog",
            Backend::Osascript => "osascript",
        }
    }
}

/// 在 `path`（形如 `PATH` 的目录列表）里有没有叫 `name` 的可执行文件。
pub(super) fn on_path(name: &str, path: &OsStr, is_program: &impl Fn(&Path) -> bool) -> bool {
    std::env::split_paths(path).any(|dir| is_program(&dir.join(name)))
}

/// 选用哪个外部程序：macOS 只有 osascript；其他平台桌面是 KDE 就先找 kdialog，否则先找 zenity。
fn detect(
    macos: bool,
    desktop: &str,
    path: &OsStr,
    is_program: impl Fn(&Path) -> bool,
) -> Option<Backend> {
    let order: &[Backend] = if macos {
        &[Backend::Osascript]
    } else if desktop.to_ascii_lowercase().contains("kde") {
        &[Backend::Kdialog, Backend::Zenity]
    } else {
        &[Backend::Zenity, Backend::Kdialog]
    };
    order
        .iter()
        .copied()
        .find(|b| on_path(b.program(), path, &is_program))
}

/// 找不到对话框程序时给用户的说明。
fn missing_hint() -> String {
    if cfg!(target_os = "macos") {
        tr("找不到 osascript，无法弹出文件对话框").to_string()
    } else {
        tr("没有找到 zenity 或 kdialog，无法弹出文件对话框：请安装其中一个（例如 sudo apt install zenity），\
         或者直接把文件拖进窗口")
            .to_string()
    }
}

#[cfg(unix)]
pub(super) fn is_program(p: &Path) -> bool {
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(super) fn is_program(p: &Path) -> bool {
    p.is_file()
}

/// 起始位置的路径字符串：目录要以分隔符结尾，对话框才会把它当文件夹而不是文件名。
fn dir_with_slash(dir: &Path) -> OsString {
    let mut s = dir.as_os_str().to_os_string();
    if !s.to_string_lossy().ends_with(['/', '\\']) {
        s.push("/");
    }
    s
}

/// `--选项=值` 形式的一个参数。
fn option(name: &str, value: impl AsRef<OsStr>) -> OsString {
    let mut s = OsString::from(name);
    s.push("=");
    s.push(value);
    s
}

/// zenity 的一组过滤：`说明 | *.jpg *.JPG ...`（GTK 的模式区分大小写，大小写各列一遍）。
fn zenity_filter(f: &FileFilter) -> String {
    let mut patterns = Vec::new();
    for e in &f.exts {
        patterns.push(format!("*.{e}"));
        let upper = e.to_uppercase();
        if upper != *e {
            patterns.push(format!("*.{upper}"));
        }
    }
    format!("{} | {}", f.label, patterns.join(" "))
}

fn zenity_args(req: &Request, parent: Option<u64>) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["--file-selection".into(), option("--title", req.title())];
    if let Some(id) = parent {
        a.push("--modal".into());
        a.push(option("--attach", id.to_string()));
    }
    match req {
        Request::Open { filters, current } => {
            // 给文件而不是文件夹：GTK 4 版的 zenity 对“文件夹/”只会在它的上一层里选中它，
            // 给一个现成的文件才会进到文件夹里
            if let Some(file) = current {
                a.push(option("--filename", file));
            }
            a.extend(
                filters
                    .iter()
                    .map(|f| option("--file-filter", zenity_filter(f))),
            );
        }
        Request::Save { name, start, .. } => {
            a.push("--save".into());
            a.push("--confirm-overwrite".into());
            let target = start.as_ref().map_or_else(
                || OsString::from(name),
                |dir| {
                    let mut s = dir_with_slash(dir);
                    s.push(name);
                    s
                },
            );
            a.push(option("--filename", target));
        }
        Request::Folder { start } => {
            a.push("--directory".into());
            if let Some(dir) = start {
                a.push(option("--filename", dir_with_slash(dir)));
            }
        }
    }
    a
}

/// kdialog 的过滤：每组 `模式|说明`，组与组之间换行。
fn kdialog_filters(filters: &[FileFilter]) -> String {
    filters
        .iter()
        .map(|f| {
            let patterns: Vec<String> = f.exts.iter().map(|e| format!("*.{e}")).collect();
            format!("{}|{}", patterns.join(" "), f.label)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn kdialog_args(req: &Request, parent: Option<u64>) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["--title".into(), req.title().into()];
    if let Some(id) = parent {
        a.push("--attach".into());
        a.push(id.to_string().into());
    }
    match req {
        Request::Open { filters, current } => {
            a.push("--getopenfilename".into());
            a.push(
                current
                    .as_ref()
                    .map_or(".".into(), |file| file.as_os_str().to_os_string()),
            );
            // 没有过滤项就不给这个参数，免得塞给 kdialog 一个空的过滤串
            if !filters.is_empty() {
                a.push(kdialog_filters(filters).into());
            }
        }
        Request::Save { name, start, .. } => {
            a.push("--getsavefilename".into());
            a.push(start.as_ref().map_or_else(
                || OsString::from(name),
                |dir| {
                    let mut s = dir_with_slash(dir);
                    s.push(name);
                    s
                },
            ));
        }
        Request::Folder { start } => {
            a.push("--getexistingdirectory".into());
            a.push(start.as_deref().map_or(".".into(), dir_with_slash));
        }
    }
    a
}

/// AppleScript 字符串字面量里要转义的：反斜杠与双引号。
pub(super) fn applescript_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// “默认位置”子句：只有起始文件夹真的存在才给（给了不存在的路径 AppleScript 会报错）。
fn applescript_location(start: Option<&Path>) -> String {
    match start.filter(|d| d.is_dir()) {
        Some(dir) => format!(
            " default location POSIX file {}",
            applescript_quote(&dir.to_string_lossy())
        ),
        None => String::new(),
    }
}

/// 交给 `osascript -e` 的各行脚本。放在 System Events 里并 `activate`，
/// 对话框才会出现在最前面（osascript 自己不是前台程序）。
fn osascript_lines(req: &Request) -> Vec<String> {
    let prompt = applescript_quote(req.title());
    let choose = match req {
        Request::Open { filters, current } => {
            // 苹果的对话框只认最后一个点之后的部分：tar.gz 要写成 gz（重复的合并）
            let mut types: Vec<String> = Vec::new();
            for ext in filters
                .first()
                .map(|f| f.exts.as_slice())
                .unwrap_or_default()
            {
                let quoted = applescript_quote(ext.rsplit('.').next().unwrap_or(ext));
                if !types.contains(&quoted) {
                    types.push(quoted);
                }
            }
            let of_type = if types.is_empty() {
                String::new()
            } else {
                format!(" of type {{{}}}", types.join(", "))
            };
            format!(
                "POSIX path of (choose file with prompt {prompt}{of_type}{})",
                applescript_location(current.as_deref().and_then(Path::parent))
            )
        }
        Request::Save { name, start, .. } => format!(
            "POSIX path of (choose file name with prompt {prompt} default name {}{})",
            applescript_quote(name),
            applescript_location(start.as_deref())
        ),
        Request::Folder { start } => format!(
            "POSIX path of (choose folder with prompt {prompt}{})",
            applescript_location(start.as_deref())
        ),
    };
    vec![
        "tell application \"System Events\"".to_string(),
        "activate".to_string(),
        choose,
        "end tell".to_string(),
    ]
}

fn command(backend: Backend, req: &Request, parent: Option<u64>) -> Command {
    let mut cmd = Command::new(backend.program());
    match backend {
        Backend::Zenity => {
            cmd.args(zenity_args(req, parent));
        }
        Backend::Kdialog => {
            cmd.args(kdialog_args(req, parent));
        }
        Backend::Osascript => {
            for line in osascript_lines(req) {
                cmd.arg("-e").arg(line);
            }
        }
    }
    cmd
}

/// 把对话框程序的输出翻译成答案：没成功退出（用户点了取消、或程序出了错）或没选东西都算取消。
fn parse_answer(req: &Request, success: bool, stdout: &str) -> Answer {
    let line = stdout.lines().next().unwrap_or("").trim_end_matches('\r');
    if !success || line.is_empty() {
        return Answer::Cancelled;
    }
    match req {
        Request::Open { .. } => Answer::Path(PathBuf::from(line)),
        // macOS 的文件夹路径带结尾的斜杠；去掉，免得显示与拼接出两个斜杠
        Request::Folder { .. } => {
            let trimmed = line.trim_end_matches('/');
            Answer::Path(PathBuf::from(if trimmed.is_empty() {
                "/"
            } else {
                trimmed
            }))
        }
        // 这些程序不会说用户在对话框里换了哪个过滤项：按预填的默认格式算，
        // 用户在文件名里写了扩展名的话以扩展名为准（见 `app::save::resolve_target`）
        Request::Save { selected, .. } => Answer::Save {
            path: PathBuf::from(line),
            filter: *selected,
        },
    }
}

/// 外部程序跑完的结果。
#[derive(Debug, PartialEq, Eq)]
enum Run {
    Exited {
        success: bool,
        stdout: String,
    },
    /// 被叫停了（程序已被杀掉）。
    Killed,
}

/// 运行 `cmd` 直到它退出或 `cancel` 被置位（置位就杀掉它）。
fn run_command(cmd: &mut Command, cancel: &AtomicBool) -> io::Result<Run> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Run::Killed);
        }
        if let Some(status) = child.try_wait()? {
            let mut bytes = Vec::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_to_end(&mut bytes);
            }
            return Ok(Run::Exited {
                success: status.success(),
                stdout: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        thread::sleep(POLL);
    }
}

/// 弹出对话框并等答案（阻塞，应当在后台线程里调用）。`parent` 是主窗口在窗口系统里的编号
/// （X11 的 window id），有的话对话框会挂在主窗口上；`cancel` 置位会杀掉对话框程序。
pub fn run(req: &Request, parent: Option<u64>, cancel: &AtomicBool) -> Answer {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let Some(backend) = detect(cfg!(target_os = "macos"), &desktop, &path, is_program) else {
        return Answer::Unavailable(missing_hint());
    };
    match run_command(&mut command(backend, req, parent), cancel) {
        Ok(Run::Exited { success, stdout }) => parse_answer(req, success, &stdout),
        Ok(Run::Killed) => Answer::Cancelled,
        Err(e) => Answer::Unavailable(tr_fmt!(
            "无法启动 {backend}：{e}",
            backend = backend.program(),
            e = e
        )),
    }
}

#[cfg(test)]
mod tests;
