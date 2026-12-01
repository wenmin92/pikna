//! PVR（Imagination 的 PowerVR 贴图容器，`.pvr`），以及 cocos2d 游戏引擎给它套的 CCZ 压缩（`.pvr.ccz`）。
//!
//! 里面装的是与 KTX 一样的 GPU 像素格式（BC、ETC、ASTC、PVRTC……）与没压缩的像素，所以像素的解码借 [`format`] 的，
//! 这里只认文件头。只取第一张图的最大那一级。两种头：
//!
//! * **PVR 3**：52 字节的头——魔数 `PVR\x03`、标志（第 1 位：颜色已乘透明度）、64 位的像素格式、色彩空间、通道类型、
//!   高、宽、深、纹理数组的张数、面数、mipmap 级数、元数据的长度——后面是元数据块（图像朝向在里面），然后是数据。
//!   像素格式的高 32 位为 0 时，低 32 位是压缩格式的编号；否则是没压缩的像素：低 32 位是四个通道的名字
//!   （`r`、`g`、`b`、`a`、`l`），高 32 位是四个通道各占的位数。整个通道都是整字节的，通道按名字的顺序在内存里依次排；
//!   通道有不满一字节的（565、4444、5551、1010102），整个像素是一个小端整数，名字里排第一的通道在最高位。
//! * **旧版（PVR 1 与 2）**：52 字节的头，第一个字是头的长度，魔数 `PVR!` 在第 44 字节；像素格式是标志最低一个字节的编号
//!   （见 [`legacy_format`]），头里的通道掩码不可靠，不看。数据紧跟在头后面。PVR 1（44 字节的头）没有魔数，不认。
//!
//! 两个版本的数据排布都是最大的一级在最前面，所以第一张图总在数据的开头。
//! 立方体贴图、纹理数组与三维纹理只显示第一个面、第一张、第一层，并说明。
//!
//! CCZ 是 16 字节的头（魔数 `CCZ!`、压缩方式、版本、保留、解压后的长度，都是大端）加一段 zlib，解开就是 PVR。
//! 带密钥加密的（魔数 `CCZp`）不支持。

use std::fmt::Display;
use std::io::Read;

use flate2::read::ZlibDecoder;

use super::super::dds::{Bc, Packed};
use super::etc::Etc;
use super::format::{self, Shared, Texels, PVRTC2};
use super::{extent, Flip, Texture, MAX_IMAGE_BYTES};
use crate::codec::{Decoded, Error};
use crate::i18n::{tr, tr_fmt};
use crate::memory;

/// PVR 3 的魔数（小端的 32 位整数 `0x03525650`）；大端写的文件是反着的。
const MAGIC3: &[u8; 4] = b"PVR\x03";
const MAGIC3_BIG_ENDIAN: &[u8; 4] = b"\x03RVP";
/// 旧版头里第 44 字节的魔数。
const MAGIC_LEGACY: &[u8; 4] = b"PVR!";
const CCZ_MAGIC: &[u8; 4] = b"CCZ!";
const CCZ_ENCRYPTED: &[u8; 4] = b"CCZp";

/// PVR 3 的头，与旧版的头，都是 52 字节。
const HEADER: usize = 52;
/// CCZ 的头。
const CCZ_HEADER: usize = 16;

/// 元数据块的标识（四个字节，`PVR\x03`）与“图像朝向”的键。
const META_FOURCC: u32 = 0x0352_5650;
const META_ORIENTATION: u32 = 3;

/// 是 PVR 文件：PVR 3（含大端的），或者旧版的 PVR 2。
pub(super) fn is_pvr(data: &[u8]) -> bool {
    data.starts_with(MAGIC3)
        || data.starts_with(MAGIC3_BIG_ENDIAN)
        || (le32(data, 0) == Some(HEADER as u32) && data.get(44..48) == Some(MAGIC_LEGACY))
}

/// 是 cocos2d 的 CCZ 压缩（含加密的）。
pub(super) fn is_ccz(data: &[u8]) -> bool {
    data.starts_with(CCZ_MAGIC) || data.starts_with(CCZ_ENCRYPTED)
}

fn le32(data: &[u8], at: usize) -> Option<u32> {
    let b: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn le64(data: &[u8], at: usize) -> Option<u64> {
    let b: [u8; 8] = data.get(at..at.checked_add(8)?)?.try_into().ok()?;
    Some(u64::from_le_bytes(b))
}

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("PVR: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

/// 不认识的、或者认识但还画不了的格式，说一句人话。
fn refuse(what: impl Display) -> String {
    tr_fmt!("{what}，暂不支持", what = what)
}

/// 像素格式：压缩格式的编号，或者没压缩的像素（四个通道的名字与位数）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Compressed(u32),
    Plain { names: [u8; 4], bits: [u8; 4] },
}

/// 像素值的含义（PVR 3 里的“通道类型”）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sample {
    /// 无符号的归一化整数。
    Unorm,
    /// 有符号的归一化整数。
    Snorm,
    /// 浮点（有符号与无符号的都算）。
    Float,
    /// 不归一化的整数。
    Integer,
}

/// 通道类型的编号：0 UnsignedByteNorm、1 SignedByteNorm、2 UnsignedByte、3 SignedByte、4 UnsignedShortNorm、
/// 5 SignedShortNorm、6 UnsignedShort、7 SignedShort、8 UnsignedIntegerNorm、9 SignedIntegerNorm、
/// 10 UnsignedInteger、11 SignedInteger、12 SignedFloat、13 UnsignedFloat。
fn sample(channel_type: u32) -> Option<Sample> {
    Some(match channel_type {
        0 | 4 | 8 => Sample::Unorm,
        1 | 5 | 9 => Sample::Snorm,
        12 | 13 => Sample::Float,
        2 | 3 | 6 | 7 | 10 | 11 => Sample::Integer,
        _ => return None,
    })
}

/// 通道名字与位数的简写：`plain(b"rgb", [5, 6, 5])`。
fn plain(names: &[u8], bits: &[u8]) -> Format {
    let mut out = Format::Plain {
        names: [0; 4],
        bits: [0; 4],
    };
    if let Format::Plain { names: n, bits: b } = &mut out {
        n[..names.len()].copy_from_slice(names);
        b[..bits.len()].copy_from_slice(bits);
    }
    out
}

/// 压缩格式的编号（PVR 3 里 `pixelFormat` 的低 32 位）：0 与 1 是 PVRTC 2 位的 RGB 与 RGBA，2 与 3 是 4 位的，
/// 4 与 5 是 PVRTC2；6 ETC1；7 到 11 是 DXT1 到 DXT5（2 与 4 的颜色已乘透明度）；12 到 15 是 BC4 到 BC7；
/// 16、17 与 20、21 是 YUV 4:2:2；18 是 1 位的黑白；19 是 RGB9E5；22 到 24 是 ETC2 的 RGB、RGBA 与带 1 位透明度的 RGB；
/// 25、26 是 EAC；27 到 40 是十四种二维的 ASTC；41 到 50 是三维的 ASTC；51、52 是 Basis Universal。
fn compressed(id: u32, channel_type: u32) -> Result<(Texels, bool), String> {
    let signed = sample(channel_type) == Some(Sample::Snorm);
    let bc = |kind: Bc| Texels::Bc {
        kind,
        opaque: false,
    };
    let texels = match id {
        0..=3 => Texels::Pvrtc {
            two_bpp: id < 2,
            opaque: id.is_multiple_of(2),
        },
        4 | 5 => return Err(refuse(PVRTC2)),
        6 | 22 => Texels::Etc(Etc::Rgb),
        7 => bc(Bc::Bc1),
        8 | 9 => bc(Bc::Bc2),
        10 | 11 => bc(Bc::Bc3),
        12 => bc(if signed { Bc::SnormBc4 } else { Bc::Bc4 }),
        13 => bc(if signed { Bc::SnormBc5 } else { Bc::Bc5 }),
        14 => Texels::Bc6h {
            signed: channel_type == 12,
        },
        15 => bc(Bc::Bc7),
        16 | 17 | 20 | 21 => return Err(refuse(tr("YUV 4:2:2 的像素"))),
        18 => return Err(refuse(tr("1 位的黑白像素"))),
        19 => Texels::Shared(Shared::E5B9G9R9),
        23 => Texels::Etc(Etc::Rgba8),
        24 => Texels::Etc(Etc::Rgba1),
        25 => Texels::Etc(Etc::R11 { signed }),
        26 => Texels::Etc(Etc::Rg11 { signed }),
        27..=40 => format::astc(id - 27)?,
        41..=50 => return Err(refuse(tr("三维的 ASTC"))),
        51 | 52 => return Err(refuse("Basis Universal")),
        _ => return Err(refuse(tr_fmt!("压缩格式编号 {id} 不认识", id = id))),
    };
    // DXT2 与 DXT4 就是颜色乘过透明度的 DXT3 与 DXT5
    Ok((texels, matches!(id, 8 | 10)))
}

/// 通道的位置（`[r, g, b, a, 亮度]` 的掩码）。`bits` 里有一个通道不满一字节，就是挤在一个小端整数里，
/// 排第一的通道在最高位；否则按名字的顺序在内存里依次排，排第一的在最低字节。
fn masks(names: &[u8], bits: &[u8]) -> Result<[u64; 5], String> {
    let total: u32 = bits.iter().map(|&b| u32::from(b)).sum();
    let aligned = bits.iter().all(|b| b % 8 == 0);
    if total > 64 || bits.iter().any(|&b| b > 32) || (!aligned && ![8, 16, 32, 64].contains(&total))
    {
        return Err(refuse(tr_fmt!(
            "每像素 {total} 位、各通道 {bits} 位的排法",
            total = total,
            bits = format!("{:?}", bits)
        )));
    }
    let mut out = [0u64; 5];
    let mut used = 0;
    for (&name, &size) in names.iter().zip(bits) {
        let shift = if aligned {
            used
        } else {
            total - used - u32::from(size)
        };
        used += u32::from(size);
        let mask = ((1u64 << size) - 1) << shift;
        match name {
            b'r' => out[0] = mask,
            b'g' => out[1] = mask,
            b'b' => out[2] = mask,
            b'a' => out[3] = mask,
            // 亮度（`i` 是旧版里的叫法）
            b'l' | b'i' => out[4] = mask,
            // 填充
            b'x' => {}
            other => {
                return Err(refuse(tr_fmt!(
                    "通道“{}”不认识",
                    char::from(other).escape_default()
                )))
            }
        }
    }
    Ok(out)
}

/// 没压缩的像素。
fn plain_texels(names: [u8; 4], bits: [u8; 4], sample: Sample) -> Result<Texels, String> {
    let count = bits.iter().take_while(|&&b| b != 0).count();
    let (names, bits) = (&names[..count], &bits[..count]);
    if count == 0 {
        return Err(no_channels());
    }
    match sample {
        Sample::Snorm | Sample::Integer => {
            Err(refuse(tr("有符号归一化与纯整数的像素没有可以直接看的样子")))
        }
        Sample::Float => match (names, bits) {
            // 与 OpenGL 的 R11F_G11F_B10F 同一个排法
            (b"bgr", [10, 11, 11]) => Ok(Texels::Shared(Shared::B10G11R11)),
            (b"r" | b"rg" | b"rgb" | b"rgba", [16, ..] | [32, ..])
                if bits.iter().all(|&b| b == bits[0]) =>
            {
                Ok(Texels::Float {
                    half: bits[0] == 16,
                    channels: count,
                })
            }
            _ => Err(refuse(tr_fmt!("浮点像素 {} 的排法", describe(names, bits)))),
        },
        Sample::Unorm => {
            let [r, g, b, a, l] = masks(names, bits)?;
            let bytes = bits.iter().map(|&b| usize::from(b)).sum::<usize>() / 8;
            let packed = if names == b"r" {
                // 单个红色通道当灰度显示，与 KTX 一致
                Packed::gray(bytes, r, 0)
            } else if l != 0 {
                if (r | g | b) != 0 {
                    return Err(refuse(tr("亮度与颜色并存的像素")));
                }
                Packed::gray(bytes, l, a)
            } else if (r | g | b) != 0 {
                Packed::color(bytes, r, g, b, a)
            } else if a != 0 {
                Packed::alpha(bytes, a)
            } else {
                return Err(no_channels());
            };
            Ok(Texels::Packed(packed))
        }
    }
}

fn no_channels() -> String {
    refuse(tr("没有颜色通道的像素格式"))
}

/// 通道名字与位数的描述：`rgb 5-6-5`。
fn describe(names: &[u8], bits: &[u8]) -> String {
    let names: String = names.iter().map(|&n| char::from(n)).collect();
    let bits: Vec<String> = bits.iter().map(u8::to_string).collect();
    format!("{names} {}", bits.join("-"))
}

/// 文件头里的像素格式变成画法；第二个值说明颜色是否已乘过透明度（DXT2、DXT4）。
fn texels(format: Format, channel_type: u32) -> Result<(Texels, bool), String> {
    match format {
        Format::Compressed(id) => compressed(id, channel_type),
        Format::Plain { names, bits } => {
            let sample = sample(channel_type).ok_or_else(|| {
                refuse(tr_fmt!(
                    "通道类型 {channel_type} 不认识",
                    channel_type = channel_type
                ))
            })?;
            plain_texels(names, bits, sample).map(|texels| (texels, false))
        }
    }
}

/// 旧版头里的像素类型：格式、通道类型。认识的只有 OpenGL ES 年代 PVRTexTool 常写的那些
/// （没压缩的 565、4444、5551、8888、亮度与透明度，PVRTC，DXT，ETC），与 DXGI 的 RGBA8。
fn legacy_format(kind: u32) -> Option<(Format, u32)> {
    // 通道类型：8 位的是 UnsignedByteNorm，打包在 16 位里的是 UnsignedShortNorm
    const BYTE: u32 = 0;
    const SHORT: u32 = 4;
    Some(match kind {
        // MGL 的 PVRTC
        0x0C => (Format::Compressed(1), BYTE),
        0x0D => (Format::Compressed(3), BYTE),
        0x10 => (plain(b"rgba", &[4, 4, 4, 4]), SHORT),
        0x11 => (plain(b"rgba", &[5, 5, 5, 1]), SHORT),
        0x12 => (plain(b"rgba", &[8, 8, 8, 8]), BYTE),
        0x13 => (plain(b"rgb", &[5, 6, 5]), SHORT),
        0x14 => (plain(b"rgbx", &[5, 5, 5, 1]), SHORT),
        0x15 => (plain(b"rgb", &[8, 8, 8]), BYTE),
        0x16 => (plain(b"l", &[8]), BYTE),
        0x17 => (plain(b"la", &[8, 8]), BYTE),
        0x18 => (Format::Compressed(1), BYTE),
        0x19 => (Format::Compressed(3), BYTE),
        0x1A => (plain(b"bgra", &[8, 8, 8, 8]), BYTE),
        0x1B | 0x40 => (plain(b"a", &[8]), BYTE),
        0x1C => (Format::Compressed(5), BYTE),
        0x1D => (Format::Compressed(4), BYTE),
        // DXT1 到 DXT5
        0x20..=0x24 => (Format::Compressed(kind - 0x20 + 7), BYTE),
        0x36 => (Format::Compressed(6), BYTE),
        0x43 => (plain(b"l", &[8]), BYTE),
        0x61 | 0x62 => (plain(b"rgba", &[8, 8, 8, 8]), BYTE),
        _ => return None,
    })
}

/// 解过的文件头。
struct Header {
    format: Format,
    channel_type: u32,
    w: u32,
    h: u32,
    depth: u32,
    surfaces: u32,
    faces: u32,
    premultiplied: bool,
    flip: Flip,
    /// 第一张图的数据在文件里的位置。
    body_at: usize,
}

/// 元数据块里的“图像朝向”：三个字节，依次是横、纵、深的方向；横向的第 0 位说明朝左，纵向的第 1 位说明朝上。
/// 朝上，就是数据的第一行在画面最下面；朝左，就是第一列在最右边。
fn orientation(blocks: &[u8]) -> Flip {
    let mut at = 0;
    while let (Some(fourcc), Some(key), Some(size)) =
        (le32(blocks, at), le32(blocks, at + 4), le32(blocks, at + 8))
    {
        let from = at + 12;
        let Some(value) = (size as usize)
            .checked_add(from)
            .and_then(|to| blocks.get(from..to))
        else {
            break;
        };
        if fourcc == META_FOURCC && key == META_ORIENTATION && value.len() >= 2 {
            return Flip {
                horizontal: value[0] & 1 != 0,
                vertical: value[1] & 2 != 0,
            };
        }
        at = from + size as usize;
    }
    Flip::default()
}

fn header3(data: &[u8]) -> Result<Header, Error> {
    let field = |at: usize| le32(data, at).ok_or_else(truncated);
    let (flags, format) = (field(4)?, le64(data, 8).ok_or_else(truncated)?);
    let meta = field(48)? as usize;
    let blocks_end = HEADER.checked_add(meta).ok_or_else(truncated)?;
    let blocks = data.get(HEADER..blocks_end).ok_or_else(truncated)?;
    let format = if format >> 32 == 0 {
        Format::Compressed(format as u32)
    } else {
        Format::Plain {
            names: (format as u32).to_le_bytes(),
            bits: ((format >> 32) as u32).to_le_bytes(),
        }
    };
    Ok(Header {
        format,
        channel_type: field(20)?,
        h: field(24)?,
        w: field(28)?,
        depth: field(32)?,
        surfaces: field(36)?,
        faces: field(40)?,
        premultiplied: flags & 2 != 0,
        flip: orientation(blocks),
        body_at: blocks_end,
    })
}

fn header_legacy(data: &[u8]) -> Result<Header, Error> {
    let field = |at: usize| le32(data, at).ok_or_else(truncated);
    let flags = field(16)?;
    let kind = flags & 0xFF;
    let (format, channel_type) = legacy_format(kind).ok_or_else(|| {
        bad(refuse(tr_fmt!(
            "旧版的像素类型 0x{kind}",
            kind = format!("{:02X}", kind)
        )))
    })?;
    // 标志里：第 12 位立方体贴图、第 14 位三维纹理、第 16 位纵向翻转；头里的“表面数”是面与层的总数
    let (cube, volume) = (flags & 1 << 12 != 0, flags & 1 << 14 != 0);
    // 有些文件把表面数写成 0
    let count = (field(48)? / if cube { 6 } else { 1 }).max(1);
    Ok(Header {
        format,
        channel_type,
        h: field(4)?,
        w: field(8)?,
        depth: if volume { count } else { 1 },
        surfaces: if volume { 1 } else { count },
        faces: if cube { 6 } else { 1 },
        premultiplied: matches!(kind, 0x21 | 0x23),
        flip: Flip {
            horizontal: false,
            vertical: flags & 1 << 16 != 0,
        },
        body_at: HEADER,
    })
}

pub(super) fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if data.starts_with(MAGIC3_BIG_ENDIAN) {
        return Err(bad(refuse(tr("大端字节序的文件"))));
    }
    let head = if data.starts_with(MAGIC3) {
        header3(data)?
    } else if is_pvr(data) {
        header_legacy(data)?
    } else {
        return Err(Error::Unrecognized);
    };
    if head.w == 0 || head.h == 0 {
        return Err(bad(tr("图像尺寸不对")));
    }
    let (w, h) = extent(head.w, head.h)
        .map_err(|_| bad(tr_fmt!("图像尺寸 {w}×{h} 不对", w = head.w, h = head.h)))?;
    let (texels, premultiplied) = texels(head.format, head.channel_type).map_err(bad)?;
    let body = data.get(head.body_at..).ok_or_else(truncated)?;
    let mut texture = Texture {
        name: "PVR",
        texels,
        w,
        h,
        // 没压缩的像素每行不补齐
        align: 1,
        premultiplied: premultiplied || head.premultiplied,
        flip: head.flip,
        notes: Vec::new(),
    };
    texture.describe_extent(head.faces > 1, head.surfaces > 1, head.depth > 1);
    texture.finish(
        body.get(..texels.image_bytes(w, h, 1))
            .ok_or_else(truncated)?,
    )
}

/// CCZ：头里的数都是大端。
pub(super) fn decode_ccz(data: &[u8]) -> Result<Decoded, Error> {
    if data.starts_with(CCZ_ENCRYPTED) {
        return Err(bad(refuse(tr("带密钥加密的 CCZ（CCZp）"))));
    }
    let head = data.get(..CCZ_HEADER).ok_or_else(truncated)?;
    let method = u16::from_be_bytes([head[4], head[5]]);
    let len = u32::from_be_bytes([head[12], head[13], head[14], head[15]]) as usize;
    if method != 0 {
        return Err(bad(tr_fmt!(
            "CCZ 的压缩方式 {method} 不认识",
            method = method
        )));
    }
    if len > MAX_IMAGE_BYTES {
        return Err(bad(tr("CCZ 解压后的数据过大")));
    }
    memory::ensure(len as u64, tr("解压这个 CCZ")).map_err(Error::Failed)?;
    let mut out = Vec::with_capacity(len.min(1 << 24));
    ZlibDecoder::new(&data[CCZ_HEADER..])
        .take(len as u64)
        .read_to_end(&mut out)
        .map_err(|e| bad(tr_fmt!("CCZ 解压失败（{e}）", e = e)))?;
    if !is_pvr(&out) {
        return Err(bad(tr("CCZ 里装的不是 PVR")));
    }
    decode(&out)
}

#[cfg(test)]
mod real;
#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;
