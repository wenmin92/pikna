//! 只取文件里事先存好的预览图的几种格式（EPS，设计软件的工程文件）共用的零件：
//! 在字节里找东西、base64、XMP 里的缩略图、把预览当作“这个文件的图”交出去。
//!
//! 这些文件都按不可信的数据对待：全程只读字节，声明的长度只拿来限定范围，不据此预留内存。

use super::{jpeg, Decoded};
use crate::i18n::{n_, Msg};
use crate::meta::Metadata;

/// 最多试几份 XMP 缩略图（有的文件里是好几个尺寸），取其中最大的。
const MAX_XMP_TRIED: usize = 8;
/// 缩略图的 base64 文本至多这么长（最长边 256 像素的 JPEG 通常不到 100 KB）；更长的不是缩略图，不去解。
pub(super) const MAX_XMP_ELEMENT: usize = 4 << 20;
const XMP_TAG: &[u8] = b"<xmpGImg:image>";
const XMP_NOTE: Msg =
    n_("没有找到更大的预览，显示的是文件里 XMP 元数据附带的缩略图（最长边至多 256 像素），很小");

/// 在 `hay` 里找 `needle` 第一次出现的位置：先扫首字节，对上了再比其余的，比逐个窗口比快得多
/// （PostScript 正文、设计软件的工程文件可能有几百 MB）。
pub(super) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let mut from = 0;
    while let Some(at) = hay[from..].iter().position(|&b| b == first) {
        let start = from + at;
        if hay[start + 1..].starts_with(rest) {
            return Some(start);
        }
        from = start + 1;
    }
    None
}

/// 内层的预览图解出来之后，改成“这个文件的图”：只留第一帧；预览附带的 EXIF、XMP、文字块之类
/// 是预览自己的、不是这个文件的，不带；色彩配置文件描述的是这些像素，留着；
/// 也不能当作能无损存回去的 JPEG。`note` 是信息条里说明“这是预览”的话。
pub(super) fn adopt(mut decoded: Decoded, format: &'static str, note: &str) -> Decoded {
    decoded.format = format;
    decoded.frames.truncate(1);
    decoded.paged = false;
    decoded.jpeg_orientation = None;
    decoded.meta = Metadata {
        icc: decoded.meta.icc.take(),
        ..Metadata::default()
    };
    decoded.note = Some(note.into());
    decoded
}

/// 文件里最大的那张 XMP 缩略图（`<xmpGImg:image>` 里 base64 编码的 JPEG）；没有，或者解不开，就是 `None`。
/// Adobe 软件写的 EPS、AI、InDesign 文件里都有。XMP 数据包可能在文件的任何地方
/// （有放在正文中间或末尾的），所以整个文件都扫。
pub(super) fn xmp_thumbnail(data: &[u8], format: &'static str) -> Option<Decoded> {
    let area = |d: &Decoded| d.frames[0].bmp.w * d.frames[0].bmp.h;
    let mut best: Option<Decoded> = None;
    let mut from = 0;
    for _ in 0..MAX_XMP_TRIED {
        let Some(found) = find(&data[from..], XMP_TAG) else {
            break;
        };
        let start = from + found + XMP_TAG.len();
        // base64 里没有 `<`：元素的内容到下一个 `<` 为止；超过上限还没有，这个元素就不要了
        let limit = data.len().min(start + MAX_XMP_ELEMENT + 1);
        let end = data[start..limit]
            .iter()
            .position(|&b| b == b'<')
            .map_or(limit, |n| start + n);
        from = end;
        if end - start > MAX_XMP_ELEMENT {
            continue;
        }
        let Some(jpeg_bytes) = base64(&data[start..end]) else {
            continue;
        };
        let Ok(decoded) = jpeg::decode(&jpeg_bytes) else {
            continue;
        };
        let decoded = adopt(decoded, format, XMP_NOTE.tr());
        if best.as_ref().is_none_or(|b| area(&decoded) > area(b)) {
            best = Some(decoded);
        }
    }
    best
}

/// 标准字母表的 base64；空白与 XML 字符实体（`&#xA;`，XMP 里 base64 的换行就是这么写的）跳过，
/// 遇到 `=` 结束，不要求补齐；别的字符算损坏。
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
