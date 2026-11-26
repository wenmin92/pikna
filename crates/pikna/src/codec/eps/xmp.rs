//! Adobe 软件写进 XMP 的缩略图：`<xmpGImg:image>` 元素里是 base64 编码的 JPEG（最长边至多 256 像素）。
//! Illustrator、Photoshop、InDesign 存的 EPS 与 AI 文件里都有，别的预览都没有的时候拿它顶用。
//!
//! base64 的换行在 XML 里写成字符实体（`&#xA;`），这里的解码器把空白与实体都跳过。

use super::super::{jpeg, Decoded};
use super::{find, FORMAT};

/// 最多试几份缩略图（有的文件里是好几个尺寸），取其中最大的。
const MAX_TRIED: usize = 8;
/// 缩略图的 base64 文本至多这么长（最长边 256 像素的 JPEG 通常不到 100 KB）；更长的不是缩略图，不去解。
pub(super) const MAX_ELEMENT: usize = 4 << 20;
const TAG: &[u8] = b"<xmpGImg:image>";
const NOTE: &str =
    "没有找到更大的预览，显示的是文件里 XMP 元数据附带的缩略图（最长边至多 256 像素），很小";

/// 文件里最大的那张 XMP 缩略图；没有，或者解不开，就是 `None`。
/// XMP 数据包可能在文件的任何地方（有放在正文中间或末尾的），所以整个文件都扫。
pub(super) fn thumbnail(data: &[u8]) -> Option<Decoded> {
    let area = |d: &Decoded| d.frames[0].bmp.w * d.frames[0].bmp.h;
    let mut best: Option<Decoded> = None;
    let mut from = 0;
    for _ in 0..MAX_TRIED {
        let Some(found) = find(&data[from..], TAG) else {
            break;
        };
        let start = from + found + TAG.len();
        // base64 里没有 `<`：元素的内容到下一个 `<` 为止；超过上限还没有，这个元素就不要了
        let limit = data.len().min(start + MAX_ELEMENT + 1);
        let end = data[start..limit]
            .iter()
            .position(|&b| b == b'<')
            .map_or(limit, |n| start + n);
        from = end;
        if end - start > MAX_ELEMENT {
            continue;
        }
        let Some(jpeg_bytes) = base64(&data[start..end]) else {
            continue;
        };
        let Ok(mut decoded) = jpeg::decode(&jpeg_bytes) else {
            continue;
        };
        // 这些像素是缩略图的，不是这个文件里的 JPEG：不能当作能无损存回去的 JPEG，EXIF 之类也不是这份文件的
        decoded.format = FORMAT;
        decoded.jpeg_orientation = None;
        decoded.meta = Default::default();
        decoded.note = Some(NOTE.into());
        if best.as_ref().is_none_or(|b| area(&decoded) > area(b)) {
            best = Some(decoded);
        }
    }
    best
}

/// 标准字母表的 base64；空白与 XML 字符实体（`&#xA;`）跳过，遇到 `=` 结束，不要求补齐；别的字符算损坏。
pub(super) fn base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        let sextet = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\n' | b'\r' => continue,
            b'&' => {
                // 字符实体：跳到分号（实体都很短，也不会是空的）
                let n = text[i..].iter().take(8).position(|&b| b == b';')?;
                if n == 0 {
                    return None;
                }
                i += n + 1;
                continue;
            }
            _ => return None,
        };
        acc = acc << 6 | u32::from(sextet);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}
