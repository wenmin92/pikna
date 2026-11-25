//! 认 SVG：看根元素是不是 `<svg>`。

use super::source::GZIP;

/// 判断“是不是 SVG”时最多往前看多远（要跳过 XML 声明、注释与 DOCTYPE）。
pub(super) const PROLOG: usize = 64 << 10;

/// 是不是 SVG：去掉 BOM、空白、XML 声明、注释与 DOCTYPE 之后，根元素是 `<svg>`。
/// gzip 的数据（SVGZ）没法这样看，只在扩展名说是 SVG 的时候认。
pub fn is_svg(data: &[u8], ext: Option<&str>) -> bool {
    if data.starts_with(GZIP) {
        return matches!(ext, Some("svg" | "svgz"));
    }
    let mut rest = &data[..data.len().min(PROLOG)];
    rest = rest.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(rest);
    loop {
        rest = rest.trim_ascii_start();
        let skipped = if let Some(r) = rest.strip_prefix(b"<?") {
            after(r, b"?>")
        } else if let Some(r) = rest.strip_prefix(b"<!--") {
            after(r, b"-->")
        } else if let Some(r) = rest.strip_prefix(b"<!DOCTYPE") {
            after_doctype(r)
        } else {
            break;
        };
        match skipped {
            Some(r) => rest = r,
            None => return false,
        }
    }
    rest.strip_prefix(b"<svg")
        .is_some_and(|r| matches!(r.first(), Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')))
}

/// `end` 第一次出现之后的部分。
fn after<'a>(rest: &'a [u8], end: &[u8]) -> Option<&'a [u8]> {
    let at = rest.windows(end.len()).position(|w| w == end)?;
    Some(&rest[at + end.len()..])
}

/// `<!DOCTYPE` 之后：到与它配对的 `>` 为止。方括号里的内部子集有自己的 `>`；引号里的 `>` 与 `]` 不算。
fn after_doctype(rest: &[u8]) -> Option<&[u8]> {
    let mut quote = None;
    let mut depth = 0usize;
    for (i, &b) in rest.iter().enumerate() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'[') => depth += 1,
            (None, b']') => depth = depth.saturating_sub(1),
            (None, b'>') if depth == 0 => return Some(&rest[i + 1..]),
            _ => {}
        }
    }
    None
}
