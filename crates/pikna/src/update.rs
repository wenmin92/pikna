//! 检查更新：只有用户点了才查一次。请系统的 curl 向 GitHub 发一个 GET，
//! 把最新发布的版本标签拿来和自己的版本比。程序自己没有网络代码，
//! 联网的是 curl（Windows、macOS 与桌面 Linux 都自带）；除了那一次 GET
//! 本身，什么也不上传——没有版本遥测、没有统计、没有自动检查（Issue #34）。

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::io;
use std::process::{Command, Stdio};

use crate::i18n::{tr, tr_fmt};

/// 发布页（检查失败时的退路；预发布版不会被 /latest 重定向，指到目录页）。
pub const RELEASES_PAGE: &str = "https://github.com/wenmin92/pikna/releases";
/// 最新一条发布（含预发布）的元数据；只要一条，应答最小。
const API: &str = "https://api.github.com/repos/wenmin92/pikna/releases?per_page=1";
/// 一次检查最多等这么久（秒）。
const TIMEOUT: &str = "15";

/// 某一标签自己的发布页（找到新版本时直接领过去）。
pub fn tag_page(tag: &str) -> String {
    format!("https://github.com/wenmin92/pikna/releases/tag/{tag}")
}

/// 检查的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 已经是最新（或比任何发布版都新：本地构建跑在发布前头）。
    Current,
    /// 有更新的版本，是它的标签（形如 `v0.2.0`）。
    Newer(String),
    /// 查不了；原因是已经组织好、给用户看的话。
    Failed(String),
}

/// 跑一次检查：取回最新发布的标签，与自己的版本比。会阻塞（curl 最长等十几秒），
/// 调用处要在后台线程里跑。
pub fn check() -> Outcome {
    match fetch_latest_tag() {
        Ok(tag) => compare_versions(env!("CARGO_PKG_VERSION"), &tag),
        Err(why) => Outcome::Failed(why),
    }
}

/// 自己的版本与最新标签谁新。标签解析不出来时回退到字符串比较：
/// 不一样就当有新版——让用户自己去看一眼，比悄悄说“已经最新”诚实。
fn compare_versions(current: &str, latest_tag: &str) -> Outcome {
    let tag = latest_tag.to_string();
    match (parse_semver(current), parse_semver(latest_tag)) {
        (Some(mine), Some(theirs)) => {
            if theirs.ordering(&mine) == Ordering::Greater {
                Outcome::Newer(tag)
            } else {
                Outcome::Current
            }
        }
        _ => {
            if strip_v(latest_tag) == strip_v(current) {
                Outcome::Current
            } else {
                Outcome::Newer(tag)
            }
        }
    }
}

/// 语义化版本的排序键。`pre` 是 `None` 表示正式版：按 semver 规范，
/// 正式版比同核心的任何预发布都新（`0.1.0` > `0.1.0-rc.1`），
/// 所以不能直接用 `Option` 的序（`None` 默认排前，正好相反），在 `ordering` 里特判。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Semver {
    core: (u64, u64, u64),
    pre: Option<Vec<Pre>>,
}

impl Semver {
    /// 排序：`Greater` 表示 self 更新。
    fn ordering(&self, other: &Self) -> Ordering {
        match self.core.cmp(&other.core) {
            Ordering::Equal => {}
            ord => return ord,
        }
        match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(mine), Some(theirs)) => cmp_pre(mine, theirs),
        }
    }
}

/// 预发布标识逐段比（semver 规范第 11 条）：数字段按数值、字母段按字典序，
/// 数字段排在字母段前；一段都不差时，段少的排前。
fn cmp_pre(mine: &[Pre], theirs: &[Pre]) -> Ordering {
    for (a, b) in mine.iter().zip(theirs.iter()) {
        match a.ordering(b) {
            Ordering::Equal => {}
            ord => return ord,
        }
    }
    mine.len().cmp(&theirs.len())
}

/// 预发布标识的一段。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pre {
    Num(u64),
    Alpha(String),
}

impl Pre {
    fn ordering(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Pre::Num(a), Pre::Num(b)) => a.cmp(b),
            (Pre::Num(_), Pre::Alpha(_)) => Ordering::Less,
            (Pre::Alpha(_), Pre::Num(_)) => Ordering::Greater,
            (Pre::Alpha(a), Pre::Alpha(b)) => a.cmp(b),
        }
    }
}

fn strip_v(text: &str) -> &str {
    text.strip_prefix('v').unwrap_or(text)
}

/// 把 `v0.1.0-rc.1` 这样的标签解析成可排序的结构；不合法返回 `None`。
fn parse_semver(text: &str) -> Option<Semver> {
    let text = strip_v(text.trim());
    let (core, pre) = match text.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (text, None),
    };
    let mut parts = core.split('.');
    let mut number = || parts.next()?.parse::<u64>().ok();
    let core = (number()?, number()?, number()?);
    // 核心必须恰好三段
    if parts.next().is_some() {
        return None;
    }
    let pre = pre.map(|p| {
        p.split('.')
            .map(|part| match part.parse::<u64>() {
                Ok(n) => Pre::Num(n),
                Err(_) => Pre::Alpha(part.to_string()),
            })
            .collect()
    });
    Some(Semver { core, pre })
}

/// 从 GitHub 应答的 JSON 里抠出第一个 `"tag_name"` 的值。不引 JSON 库：
/// 应答是机器生成的稳定格式，而标签一定是简单字符串；抠不出来就算检查失败，
/// 不会错报。转义按 JSON 的规矩还原（标签里实际上不会有，但糊弄过去不等于对）。
fn extract_tag_name(json: &str) -> Option<String> {
    let after_key = json.split_once("\"tag_name\"")?.1;
    let after_colon = after_key.trim_start().strip_prefix(':')?;
    let mut chars = after_colon.trim_start().chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut value = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(value),
            '\\' => match chars.next()? {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                'r' => value.push('\r'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    value.push(char::from_u32(code)?);
                }
                other => value.push(other),
            },
            other => value.push(other),
        }
    }
}

/// 请系统的 curl 取回最新发布的标签；失败的原因是组织好给用户看的话。
fn fetch_latest_tag() -> Result<String, String> {
    let body = http_get(API)?;
    extract_tag_name(&body).ok_or_else(|| tr("回来的应答里找不到版本号").into())
}

/// 用系统 curl 做一次 GET，把应答正文拿回来。`-w` 让 curl 在正文后面再写一行
/// 状态码：不靠 `-f` 自己判，HTTP 错误也能说出是哪个码。
fn http_get(url: &str) -> Result<String, String> {
    let mut command = Command::new("curl");
    command
        .args([
            "-s",
            "-S",
            "--max-time",
            TIMEOUT,
            "-w",
            "\n%{http_code}",
            "-A",
            "pikna-update-check",
            url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    // Windows：图形程序生出控制台程序会闪出一个黑窗口；不许它有窗口
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let out = match command.output() {
        Ok(out) => out,
        Err(e) => return Err(describe_spawn_failure(&e)),
    };
    if !out.status.success() {
        return Err(describe_curl_failure(out.status.code().unwrap_or(-1)));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some((body, code)) = text.rsplit_once('\n') else {
        return Err(tr("curl 的应答格式不对").into());
    };
    match code.trim() {
        "200" => Ok(body.to_string()),
        other => Err(tr_fmt!("GitHub 回了错误（HTTP {code}）", code = other)),
    }
}

fn describe_spawn_failure(error: &io::Error) -> String {
    let name = OsStr::new("curl").to_string_lossy();
    match error.kind() {
        io::ErrorKind::NotFound => tr_fmt!("这台电脑上没有 {name}，没法联网检查", name = name),
        io::ErrorKind::PermissionDenied => tr_fmt!("没有权限运行 {name}", name = name),
        _ => tr_fmt!("启动 {name} 出错：{e}", name = name, e = error),
    }
}

/// curl 的退出码译成人话；只翻常见的几种，其余的带着号码原样说。
fn describe_curl_failure(code: i32) -> String {
    match code {
        6 | 7 => tr("连不上 GitHub（网络不通或被拦住）").into(),
        28 => tr_fmt!("等了 {secs} 秒 GitHub 没有回音", secs = TIMEOUT),
        35 | 60 => tr("加密连接没建成").into(),
        other => tr_fmt!("curl 出了错（退出码 {code}）", code = other),
    }
}

#[cfg(test)]
#[path = "update/tests.rs"]
mod tests;
