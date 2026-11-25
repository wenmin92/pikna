//! SVG 的文本：解开 gzip（SVGZ），转成 UTF-8。

use std::borrow::Cow;
use std::io::Read;

use flate2::read::GzDecoder;

pub(super) const GZIP: &[u8] = &[0x1F, 0x8B];
/// 解压后的 SVG 文本上限：真实的 SVG 多是几十 KB 到几 MiB，个别地图与插画有几十 MiB。
pub(super) const MAX_TEXT: u64 = 128 << 20;

/// SVG 的文本：解开 gzip，转成 UTF-8。
pub(super) fn text_of(data: &[u8]) -> Result<Cow<'_, str>, String> {
    let bytes = if data.starts_with(GZIP) {
        Cow::Owned(gunzip(data)?)
    } else {
        Cow::Borrowed(data)
    };
    match bytes {
        Cow::Borrowed(b) => match std::str::from_utf8(b) {
            Ok(s) => Ok(Cow::Borrowed(s)),
            Err(_) => other_encoding(b).map(Cow::Owned),
        },
        Cow::Owned(v) => match String::from_utf8(v) {
            Ok(s) => Ok(Cow::Owned(s)),
            Err(e) => other_encoding(e.as_bytes()).map(Cow::Owned),
        },
    }
}

fn gunzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut plain = Vec::new();
    GzDecoder::new(data)
        .take(MAX_TEXT + 1)
        .read_to_end(&mut plain)
        .map_err(|e| format!("gzip 解压失败：{e}"))?;
    if plain.len() as u64 > MAX_TEXT {
        return Err(format!("解压后超过 {} MiB", MAX_TEXT >> 20));
    }
    Ok(plain)
}

/// 不是 UTF-8 的 SVG：带 BOM 的 UTF-16，或者声明了 Latin-1 / Windows-1252 的老文件（早年的 Illustrator）。
fn other_encoding(bytes: &[u8]) -> Result<String, String> {
    if let Some(units) = utf16_units(bytes) {
        return Ok(char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect());
    }
    if declares_latin1(bytes) {
        // Latin-1 的每个字节就是同值的码点；Windows-1252 在 0x80–0x9F 有几个不同的字符，这里不管它们
        return Ok(bytes.iter().map(|&b| char::from(b)).collect());
    }
    Err("不是 UTF-8 编码".into())
}

fn utf16_units(bytes: &[u8]) -> Option<impl Iterator<Item = u16> + '_> {
    let little = match bytes.get(..2)? {
        [0xFF, 0xFE] => true,
        [0xFE, 0xFF] => false,
        _ => return None,
    };
    Some(bytes[2..].chunks_exact(2).map(move |p| {
        if little {
            u16::from_le_bytes([p[0], p[1]])
        } else {
            u16::from_be_bytes([p[0], p[1]])
        }
    }))
}

fn declares_latin1(bytes: &[u8]) -> bool {
    let head = bytes[..bytes.len().min(256)].to_ascii_lowercase();
    ["iso-8859-1", "windows-1252", "latin1", "latin-1"]
        .iter()
        .any(|name| head.windows(name.len()).any(|w| w == name.as_bytes()))
}
