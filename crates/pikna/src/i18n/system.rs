//! 系统的界面语言：用户在系统里选的显示语言有哪几种、谁先谁后。
//!
//! 各系统放它的地方不一样：
//! - Windows：`GetUserPreferredUILanguages` 给出“首选的用户界面语言”清单（`zh-CN`、`en-US`……）；
//! - macOS：全局偏好 `AppleLanguages`。从访达启动的程序没有 `LANG`，终端里的 `LANG` 也不跟着界面
//!   语言走，所以先问 `defaults`，问不到才看环境变量；
//! - 其余（Linux 与各种 BSD）：照 gettext 的规矩看 `LANGUAGE`、`LC_ALL`、`LC_MESSAGES`、`LANG`。
//!
//! 这里只给出语言标记的清单；挑哪一个由 [`pick`] 定。Windows 以外的两条路没有在真机上验证过。

use super::Lang;

#[cfg(test)]
mod tests;

/// 系统界面语言的清单，偏好的在前；问不出来就是空的。
// 测试里不问系统（结果不能随机器变，见 `resolve`），只有 Windows 的测试直接叫它
#[cfg_attr(all(test, not(windows)), allow(dead_code))]
pub(super) fn tags() -> Vec<String> {
    #[cfg(windows)]
    {
        windows_tags()
    }
    #[cfg(target_os = "macos")]
    {
        let tags = macos_tags();
        if tags.is_empty() {
            env_tags(&|name| std::env::var(name).ok())
        } else {
            tags
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        env_tags(&|name| std::env::var(name).ok())
    }
}

/// 清单里第一个我们有界面的语言；一个也没有（法语、日语……）就用英文：
/// 面向全球，认不出的语言，英文总比中文看得懂。
pub(super) fn pick<S: AsRef<str>>(tags: &[S]) -> Lang {
    tags.iter()
        .find_map(|tag| Lang::parse(tag.as_ref()))
        .unwrap_or(Lang::En)
}

/// 把环境变量读成语言清单（`get` 取环境变量，测试里换成假的）。
///
/// 照 gettext：`LC_ALL`、`LC_MESSAGES`、`LANG` 里先设了的那个定下“用哪种语言环境”；
/// 它是 `C` 或 `POSIX`（含 `C.UTF-8`）就是不要翻译，连 `LANGUAGE` 也不看。
/// 否则 `LANGUAGE`（冒号隔开的清单）在前，语言环境本身殿后。
#[cfg(any(not(windows), test))]
fn env_tags(get: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let value = |name: &str| {
        get(name)
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let Some(locale) = value("LC_ALL")
        .or_else(|| value("LC_MESSAGES"))
        .or_else(|| value("LANG"))
    else {
        return Vec::new();
    };
    let name = locale.split(['.', '@']).next().unwrap_or(&locale);
    if name == "C" || name == "POSIX" {
        return Vec::new();
    }
    let mut tags: Vec<String> = value("LANGUAGE")
        .map(|list| {
            list.split(':')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    tags.push(locale);
    tags
}

/// `defaults read -g AppleLanguages` 的输出读成清单。输出长这样：
///
/// ```text
/// (
///     "zh-Hans-CN",
///     "en-CN"
/// )
/// ```
///
/// 只有字母数字的写法不带引号，两种都认。
#[cfg(any(target_os = "macos", test))]
fn parse_apple_languages(text: &str) -> Vec<String> {
    text.split([',', '\n'])
        .map(|item| item.trim().trim_matches(['(', ')', '"', ';']).trim())
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(target_os = "macos")]
fn macos_tags() -> Vec<String> {
    std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_apple_languages(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

/// Windows 给的是一串以 NUL 结尾的字符串，再以一个空串收尾（`zh-CN\0en-US\0\0`）。
#[cfg(any(windows, test))]
fn split_wide_list(buf: &[u16]) -> Vec<String> {
    buf.split(|&unit| unit == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(windows)]
fn windows_tags() -> Vec<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    let mut count = 0u32;
    let mut len = 0u32;
    // SAFETY: 缓冲区给空指针时，函数只把需要的长度（以 u16 计，含结尾的两个 NUL）写进 `len`；
    // `count` 与 `len` 都是本函数里的局部变量，调用期间有效。
    let sized = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut len,
        )
    };
    if sized == 0 || len == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` 正好有 `len` 个 u16，系统最多写这么多，并把实际写了多少回写进 `len`。
    let done = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len)
    };
    if done == 0 {
        return Vec::new();
    }
    split_wide_list(&buf[..(len as usize).min(buf.len())])
}
