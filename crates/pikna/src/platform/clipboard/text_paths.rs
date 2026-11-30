//! 剪贴板里的文字当文件路径读：从终端、编辑器、聊天窗口里复制来的一段路径，Ctrl+V 也能打开它。
//! 资源管理器的“复制为路径”会给路径套上引号，浏览器与文件管理器给的可能是 `file://` 地址，
//! 终端里常写 `~/图片/a.png`，这些都认。
//!
//! 这里只管把文字拆成路径，是不是真有这个文件由调用方去查磁盘（所以拆的规矩在任何平台上都能测）。

use std::path::{Path, PathBuf};

/// 最多看多少行：剪贴板里的文字最多读 1 MiB，没有哪份路径清单会长成这样，再长的是一篇文章。
const MAX_LINES: usize = 256;
/// 一行最长多少字节：Windows 的路径上限是 32767 个字符，再长的不是路径。
const MAX_LINE: usize = 1 << 16;

/// 文字里一行一个的文件路径，按原来的顺序；认不出是路径的行（相对路径、普通的句子……）略过。
/// 认的写法：本机的绝对路径（可带一对引号）、`file://` 地址、`~` 开头的主目录路径。
pub fn paths_in_text(text: &str) -> Vec<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|home| !home.as_os_str().is_empty());
    paths_in_text_as(text, cfg!(windows), home.as_deref())
}

/// 同 [`paths_in_text`]，规矩按 `windows` 选（Windows 的盘符、网络路径写法在别的系统上也能测），
/// `home` 是 `~` 指的主目录。
fn paths_in_text_as(text: &str, windows: bool, home: Option<&Path>) -> Vec<PathBuf> {
    text.lines()
        .take(MAX_LINES)
        .filter_map(|line| path_in_line(line, windows, home))
        .collect()
}

fn path_in_line(line: &str, windows: bool, home: Option<&Path>) -> Option<PathBuf> {
    let line = unquote(line.trim());
    if line.is_empty() || line.len() > MAX_LINE || line.contains('\0') {
        return None;
    }
    if line
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
    {
        return from_uri(line, windows);
    }
    if let Some(rest) = line.strip_prefix('~') {
        if rest.is_empty() || rest.starts_with('/') || (windows && rest.starts_with('\\')) {
            let relative = rest.trim_start_matches(['/', '\\']);
            return Some(home?.join(relative));
        }
    }
    is_absolute(line, windows).then(|| PathBuf::from(line))
}

/// 两头成对的引号去掉（直引号、单引号、弯引号都算）；不成对的原样留着。
fn unquote(text: &str) -> &str {
    const PAIRS: [(char, char); 4] = [('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’')];
    for (open, close) in PAIRS {
        if let Some(inner) = text
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            return inner.trim();
        }
    }
    text
}

/// 写出来的是绝对路径吗：Windows 上是盘符加反斜杠（或斜杠）、或者 `\\` 开头的网络路径；
/// 别处是 `/` 开头。相对路径没有起点可依，不收。
fn is_absolute(path: &str, windows: bool) -> bool {
    if !windows {
        return path.starts_with('/');
    }
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive || path.starts_with(r"\\")
}

/// `file://` 地址 → 路径。Windows 上 `file:///C:/图/a.png` 是盘符路径、`file://主机/共享/a.png`
/// （或 `file://///主机/共享/a.png`）是网络路径；别处只认本机（主机留空或 `localhost`）。
fn from_uri(uri: &str, windows: bool) -> Option<PathBuf> {
    if !windows {
        return path_from_uri(uri);
    }
    let rest = &uri[7..];
    let rest = rest
        .strip_prefix("localhost")
        .filter(|after| after.starts_with('/'))
        .unwrap_or(rest);
    let decoded = percent_decode(rest)?;
    let text = String::from_utf8_lossy(&decoded).replace('/', "\\");
    // 盘符路径：`/C:/图/a.png` 的第一个斜杠只是地址的写法（多写几个斜杠就是网络路径）
    if let Some(path) = text
        .strip_prefix('\\')
        .filter(|path| is_absolute(path, true))
    {
        return Some(PathBuf::from(path));
    }
    // 网络路径：主机名后面总得有共享名，`file://主机` 指不到文件
    (!text.starts_with('\\') && text.contains('\\')).then(|| PathBuf::from(format!(r"\\{text}")))
}

/// `file://` 地址里的本机路径：主机留空（`file:///路径`）或写 `localhost`；
/// 别的主机上的文件打不开，百分号编码的字节照原样还原。
pub(super) fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("file://"))
        .map(|_| &uri[7..])?;
    // `file:///路径`（主机留空）与 `file://localhost/路径`；别的主机上的文件打不开
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let bytes = percent_decode(path)?;
    Some(PathBuf::from(String::from_utf8_lossy(&bytes).into_owned()))
}

/// `%XX` 还原成字节；`%` 后面不是两个十六进制数字就是坏地址。
fn percent_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hi = char::from(bytes.next()?).to_digit(16)?;
        let lo = char::from(bytes.next()?).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

#[cfg(test)]
mod tests;
