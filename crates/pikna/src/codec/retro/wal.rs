//! WAL：Quake II 的贴图（墙面、地面、天空……）。
//!
//! 文件头 100 个字节：名字（32，以 0 结尾）、宽与高（各 4）、四级 mip 的偏移（各 4）、
//! 动画里下一张贴图的名字（32）、标志、内容、值（各 4）；像素是 8 位的调色板编号，最大那一级（第一级）紧跟在后面，
//! 没有压缩。**调色板不在文件里**：Quake II 所有的贴图共用一份，存在游戏的 `pics/colormap.pcx` 里。
//!
//! 这份调色板是 id Software 的游戏数据，不放进本程序，到文件周围去找：贴图所在的文件夹和往上几层的文件夹里，
//! 有 `colormap.pcx`、`pics/colormap.pcx`，或者（模组的文件夹挨着游戏本体的 `baseq2` 时）`baseq2/pics/colormap.pcx`。
//! 找不到就说清楚缺什么、怎么办，不拿别的颜色糊弄人。
//!
//! 255 号色是透明的：Quake II 自己的渲染器就这样处理所有 8 位的贴图。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{bad, truncated};
use crate::codec::{check_size, read_file, Decoded, Error};
use crate::i18n::{n_, tr, Msg};
use pikna_raster::Bitmap;

const NAME: &str = "WAL";

/// 头的长度。
const HEADER: usize = 100;

/// 贴图宽与高的上限：Quake II 自带的最大是 256，模组里见过 1024 与 2048。
const MAX_EDGE: usize = 8192;

/// 往上找几层文件夹。
const LEVELS: usize = 8;

/// 在每一层里依次试的位置。
const CANDIDATES: [&str; 3] = [
    "colormap.pcx",
    "pics/colormap.pcx",
    "baseq2/pics/colormap.pcx",
];

/// 256 色的调色板：按 RGB 顺序排的 768 个字节。
pub type Palette = [u8; 768];

fn le32(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
}

struct Header {
    w: usize,
    h: usize,
    /// 第一级（最大的那一级）像素的位置。
    offset: usize,
}

impl Header {
    /// 头像不像 WAL 的头：名字是以 0 结尾的可见 ASCII，尺寸合理，像素在头的后面。
    /// 像素是否装得下文件在解码时再查，免得被截断的文件被说成“不是 WAL”。
    fn parse(data: &[u8]) -> Option<Header> {
        let head = data.get(..HEADER)?;
        let name = head[..32].split(|&b| b == 0).next()?;
        if name.len() == 32 || !name.iter().all(|b| (b' '..=b'~').contains(b)) {
            return None;
        }
        let (w, h, offset) = (le32(head, 32)?, le32(head, 36)?, le32(head, 40)?);
        if !(1..=MAX_EDGE).contains(&w) || !(1..=MAX_EDGE).contains(&h) || offset < HEADER {
            return None;
        }
        Some(Header { w, h, offset })
    }
}

/// 是 WAL：没有魔数，要扩展名，再加头的检查。
pub fn is_wal(data: &[u8], ext: Option<&str>) -> bool {
    ext == Some("wal") && Header::parse(data).is_some()
}

/// 用 `palette` 把一份 WAL 解成位图。
pub fn decode(data: &[u8], palette: &Palette) -> Result<Decoded, Error> {
    let head = Header::parse(data).ok_or_else(|| bad(NAME, tr("文件头不对")))?;
    check_size(head.w, head.h)?;
    let pixels = head
        .offset
        .checked_add(head.w * head.h)
        .and_then(|end| data.get(head.offset..end))
        .ok_or_else(|| truncated(NAME))?;
    let px = pixels
        .iter()
        .map(|&i| match i {
            255 => 0,
            _ => {
                let at = usize::from(i) * 3;
                0xFF00_0000
                    | (u32::from(palette[at]) << 16)
                    | (u32::from(palette[at + 1]) << 8)
                    | u32::from(palette[at + 2])
            }
        })
        .collect();
    let opaque = !pixels.contains(&255);
    Ok(Decoded::still(
        NAME,
        Bitmap::from_argb(head.w, head.h, px, opaque),
    ))
}

/// 只有字节、不知道文件在哪的时候（压缩包里的条目）：找不到调色板，只能说明白。
pub fn decode_alone(data: &[u8]) -> Result<Decoded, Error> {
    Header::parse(data).ok_or_else(|| bad(NAME, tr("文件头不对")))?;
    Err(bad(NAME, NO_PALETTE_IN_MEMORY))
}

const NO_PALETTE_IN_MEMORY: Msg = n_("贴图文件里没有调色板，要用 Quake II 的 colormap.pcx；压缩包里的 WAL 没处可找，请先解压到有 colormap.pcx 的文件夹里再打开");

/// 从一份 256 色 PCX 里取调色板：文件末尾是 0x0C 加 768 个字节。
fn palette_of(pcx: &mut File) -> Option<Palette> {
    const TAIL: usize = 769;
    let len = usize::try_from(pcx.metadata().ok()?.len()).ok()?;
    if len < 128 + TAIL {
        return None;
    }
    let mut head = [0u8; 128];
    pcx.read_exact(&mut head).ok()?;
    // 厂商标志 0x0A、每色面 8 位、1 个色面；其余（尺寸、压缩）这里不管
    if head[0] != 0x0A || head[3] != 8 || head[65] != 1 {
        return None;
    }
    pcx.seek(SeekFrom::End(-(TAIL as i64))).ok()?;
    let mut tail = [0u8; TAIL];
    pcx.read_exact(&mut tail).ok()?;
    if tail[0] != 0x0C {
        return None;
    }
    let mut palette = [0u8; 768];
    palette.copy_from_slice(&tail[1..]);
    Some(palette)
}

/// 到 `wal` 周围找 Quake II 的调色板：先看它所在的文件夹，再一层层往上。
fn find_palette(wal: &Path) -> Option<Palette> {
    wal.ancestors()
        .skip(1)
        .take(LEVELS)
        .flat_map(|dir| CANDIDATES.iter().map(move |rel| dir.join(rel)))
        .find_map(|candidate| palette_of(&mut File::open(candidate).ok()?))
}

/// 读一个 WAL 文件：贴图加上到周围找来的调色板。内容不像 WAL（改了扩展名的别的文件）是 `Unrecognized`，
/// 让调用方照常往下认。
pub fn load(path: &Path) -> Result<Decoded, Error> {
    let data = read_file(path).map_err(Error::Failed)?;
    if !is_wal(&data, Some("wal")) {
        return Err(Error::Unrecognized);
    }
    let palette = find_palette(path).ok_or_else(|| bad(NAME, NO_PALETTE))?;
    decode(&data, &palette)
}

const NO_PALETTE: Msg = n_("贴图文件里没有调色板，要用 Quake II 的 colormap.pcx；在它的文件夹和往上几层的文件夹里，都没找到 colormap.pcx（也没有 pics 或 baseq2/pics 里的）。把它从游戏的 pak0.pak 里解出来（pics/colormap.pcx），放在贴图旁边或游戏文件夹的 pics 里就行");

#[cfg(test)]
mod tests;
