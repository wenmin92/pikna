//! TIM：索尼 PlayStation（PS1）的贴图，游戏的纹理与精灵常用它。
//!
//! 文件头 8 个字节：魔数 `10 00 00 00`，标志（小端 32 位）：低 2 位是像素格式（0 是 4 位、1 是 8 位、2 是 16 位、
//! 3 是 24 位），第 4 位（值 8）表示有调色板（CLUT）。有调色板的话，接着是调色板块：块长（连头在内）、
//! 它在显存里的位置 x、y，尺寸 w（每套几个颜色）与 h（几套），各 16 位，然后是 w×h 个 16 位的颜色。
//! 之后是图像块：块长、显存位置 x、y、宽 w（以 16 位的字为单位，所以 4 位的图一个字是 4 个像素，8 位的是 2 个，
//! 16 位的是 1 个，24 位的是三分之二个）、高 h，然后是像素（4 位的低半字节在前）。
//!
//! 标志只有低字节有意义，上面三个字节有的工具没清零（PSn00bSDK 的示例里就有这样的文件），不看。
//! 找下一个块照块长来，与索尼的 SDK 一致。
//!
//! 16 位的颜色是 `S BBBBB GGGGG RRRRR`（红在低位）。0x0000 在 PS1 的 GPU 里表示“透明”，这里照办；
//! 其余的不透明（S 位是半透明，怎么混合取决于游戏当时设的模式，画不出来）。
//! 有多套调色板的只用第一套。

use super::{bad, finish, truncated};
use crate::codec::{check_size, Decoded, Error};
use crate::i18n::tr;

const NAME: &str = "TIM";

/// 标志低字节里的“有调色板”位，与像素格式的两位（还有一个“混合”的格式 4，不认）。
const HAS_CLUT: u8 = 8;
const KNOWN_FLAGS: u8 = HAS_CLUT | 3;

/// 一个块的头：块长、显存位置（两个 16 位）、宽、高，共 12 个字节。
const BLOCK_HEADER: usize = 12;

fn le32(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
}

fn le16(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
}

/// 魔数对、标志的低字节合规，第一个块的头在、块长装得下。
pub fn is_tim(data: &[u8]) -> bool {
    data.len() >= 8 + BLOCK_HEADER
        && data.starts_with(&[0x10, 0, 0, 0])
        && data[4] & !KNOWN_FLAGS == 0
        && le32(data, 8).is_some_and(|block| (BLOCK_HEADER..=data.len() - 8).contains(&block))
}

/// 一个 16 位的颜色换成 RGBA。
fn color(value: usize) -> [u8; 4] {
    let wide = |c: usize| ((c << 3) | (c >> 2)) as u8;
    [
        wide(value & 31),
        wide(value >> 5 & 31),
        wide(value >> 10 & 31),
        if value == 0 { 0 } else { 255 },
    ]
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let flags = *data.get(4).ok_or_else(|| truncated(NAME))?;
    let mode = flags & 3;
    let mut at = 8;

    // 调色板块：只取第一套，也就是前 w 个颜色
    let mut palette: Option<Vec<usize>> = None;
    if flags & HAS_CLUT != 0 {
        let block = le32(data, at).ok_or_else(|| truncated(NAME))?;
        let (w, h) = (
            le16(data, at + 8).ok_or_else(|| truncated(NAME))?,
            le16(data, at + 10).ok_or_else(|| truncated(NAME))?,
        );
        let size = w * h * 2;
        if block < BLOCK_HEADER + size {
            return Err(bad(NAME, tr("调色板块的长度装不下它说的颜色")));
        }
        let bytes = data
            .get(at + BLOCK_HEADER..at + BLOCK_HEADER + size)
            .ok_or_else(|| truncated(NAME))?;
        // 一套都没有（h 是 0）就当调色板是空的
        let first = bytes.get(..w * 2).unwrap_or_default();
        palette = Some(
            first
                .chunks_exact(2)
                .map(|c| usize::from(u16::from_le_bytes([c[0], c[1]])))
                .collect(),
        );
        at += block;
    }
    if mode < 2 && palette.is_none() {
        return Err(bad(NAME, tr("4 位与 8 位的图要有调色板，这个没有")));
    }

    // 图像块
    let (words, h) = (
        le16(data, at + 8).ok_or_else(|| truncated(NAME))?,
        le16(data, at + 10).ok_or_else(|| truncated(NAME))?,
    );
    let w = match mode {
        0 => words * 4,
        1 => words * 2,
        2 => words,
        _ => words * 2 / 3,
    };
    check_size(w, h)?;
    let row_bytes = words * 2;
    let pixels = data
        .get(at + BLOCK_HEADER..at + BLOCK_HEADER + row_bytes * h)
        .ok_or_else(|| truncated(NAME))?;

    let lookup = |index: usize| -> [u8; 4] {
        palette
            .as_ref()
            .and_then(|p| p.get(index))
            .map_or([0, 0, 0, 0], |&c| color(c))
    };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in pixels.chunks_exact(row_bytes) {
        for x in 0..w {
            let px = match mode {
                0 => lookup(usize::from(row[x / 2] >> (4 * (x % 2)) & 15)),
                1 => lookup(usize::from(row[x])),
                2 => color(usize::from(u16::from_le_bytes([
                    row[x * 2],
                    row[x * 2 + 1],
                ]))),
                _ => [row[x * 3], row[x * 3 + 1], row[x * 3 + 2], 255],
            };
            rgba.extend(px);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}
