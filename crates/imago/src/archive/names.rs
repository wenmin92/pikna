//! 压缩包里的文件名解码。
//!
//! 现代压缩工具写 UTF-8 并设置标志；老工具（尤其是东亚地区的 Windows 资源管理器与 WinRAR）
//! 直接写系统代码页的字节而不加标志。认不出来就按常见代码页逐个试，取第一个能无错解码的。

#[cfg(windows)]
use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MB_ERR_INVALID_CHARS};

/// 把压缩包里的原始名字字节转成字符串。
pub fn decode(raw: &[u8], utf8_flag: bool) -> String {
    if utf8_flag || raw.is_ascii() {
        return String::from_utf8_lossy(raw).into_owned();
    }
    // 没设标志的 UTF-8 也很常见（macOS、Linux 上的压缩工具）；合法的 UTF-8 几乎不可能是别的编码
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_owned();
    }
    legacy(raw)
}

/// 打包 `.` 时每个名字都带 `./`，有的还是绝对路径：去掉前导的 `./` 与 `/`。
pub fn normalize(name: &str) -> String {
    let mut rest = name;
    while let Some(next) = rest.strip_prefix("./").or_else(|| rest.strip_prefix('/')) {
        rest = next;
    }
    rest.to_owned()
}

/// 依次尝试系统 ANSI 代码页与常见东亚代码页（GBK、Shift-JIS、EUC-KR、Big5）。
#[cfg(windows)]
fn legacy(raw: &[u8]) -> String {
    [CP_ACP, 936, 932, 949, 950]
        .into_iter()
        .find_map(|cp| code_page_to_string(cp, raw))
        .unwrap_or_else(|| String::from_utf8_lossy(raw).into_owned())
}

/// 其他平台暂无内置的代码页表（等 Linux / macOS 里程碑再补），先按 UTF-8 宽容解码。
#[cfg(not(windows))]
fn legacy(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).into_owned()
}

/// 用指定代码页解码；有任何无法解码的字节就返回 `None`。
#[cfg(windows)]
fn code_page_to_string(code_page: u32, raw: &[u8]) -> Option<String> {
    let len = i32::try_from(raw.len()).ok()?;
    // SAFETY: 输入缓冲区与长度一致；第一次调用只查询所需的宽字符数，第二次写入刚好那么大的缓冲区。
    unsafe {
        let n = MultiByteToWideChar(
            code_page,
            MB_ERR_INVALID_CHARS,
            raw.as_ptr(),
            len,
            std::ptr::null_mut(),
            0,
        );
        if n <= 0 {
            return None;
        }
        let mut wide = vec![0u16; n as usize];
        let written = MultiByteToWideChar(
            code_page,
            MB_ERR_INVALID_CHARS,
            raw.as_ptr(),
            len,
            wide.as_mut_ptr(),
            n,
        );
        (written == n).then(|| String::from_utf16_lossy(&wide))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_and_utf8_pass_through() {
        assert_eq!(decode(b"plain/name.png", false), "plain/name.png");
        assert_eq!(decode("图/一.png".as_bytes(), true), "图/一.png");
        // 没设 UTF-8 标志但内容是合法 UTF-8
        assert_eq!(decode("日本語.png".as_bytes(), false), "日本語.png");
    }

    #[test]
    fn flagged_utf8_never_goes_through_code_pages() {
        // 设了标志就老老实实按 UTF-8（坏字节变替换符），不去猜代码页
        assert!(decode(&[0x93, 0xFA, b'.', b'p'], true).contains('\u{FFFD}'));
    }

    #[test]
    fn undecodable_bytes_never_panic() {
        let junk: Vec<u8> = (0x80..=0xFF).collect();
        let s = decode(&junk, false);
        assert!(!s.is_empty());
    }

    #[test]
    fn leading_dot_slash_and_slashes_are_stripped_but_nothing_else() {
        for (raw, tidy) in [
            ("./a.png", "a.png"),
            ("/a.png", "a.png"),
            ("././/a/b.png", "a/b.png"),
            ("a/./b.png", "a/./b.png"),
            (".hidden/a.png", ".hidden/a.png"),
            ("a.png", "a.png"),
            ("./", ""),
            ("", ""),
        ] {
            assert_eq!(normalize(raw), tidy, "{raw}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn east_asian_code_pages_decode_on_windows() {
        // “日本” 的 Shift-JIS 与 GBK 字节
        assert_eq!(
            code_page_to_string(932, &[0x93, 0xFA, 0x96, 0x7B]).as_deref(),
            Some("日本")
        );
        assert_eq!(
            code_page_to_string(936, &[0xC8, 0xD5, 0xB1, 0xBE]).as_deref(),
            Some("日本")
        );
        // 单独的 0xFF 在 Shift-JIS 里不合法
        assert_eq!(code_page_to_string(932, &[0xFF]), None);
    }
}
