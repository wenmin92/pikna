//! Blizzard 的 BLP：魔兽争霸 III（BLP1）与魔兽世界（BLP2）的贴图。
//!
//! 头之后是 16 级 mipmap 的位置表与长度表（各 16 个 32 位小端整数），这里只取第一级，也就是最大的那张。
//!
//! - **BLP1**：头 28 字节（魔数、内容类型、透明度位数、宽、高、两个给游戏用的字段），然后是位置表与长度表，
//!   再往后是各级共用的数据。
//!   * 内容类型 0 是 JPEG：共用的是“一个 32 位的长度，加上那么长的 JPEG 头”；每一级的数据是缺了头的 JPEG
//!     （从 SOF 起），接在共用的头后面才是完整的 JPEG。它有四个分量，依次就是 B、G、R、A（原样，不是 CMYK，
//!     也没有 Adobe 的反相）；透明度位数是 0 时第四个分量没用，整张图不透明。
//!   * 内容类型 1 是调色板：共用的是 256 个 BGRA 色（第四个字节没用）。每一级先是每像素一个字节的索引，
//!     紧接着是透明度：1 位（低位在前）、4 位（低半字节在前）或 8 位，255 是不透明。
//! - **BLP2**：头 20 字节（魔数、类型，然后编码、透明度位数、透明度编码、有无 mipmap 各一个字节，最后是宽与高），
//!   然后是位置表与长度表，再是 256 色的调色板（不用调色板时也留着），最后才是各级数据。编码：1 调色板（排法同 BLP1）、
//!   2 DXT（透明度编码 0 是 DXT1，1 是 DXT3，7 是 DXT5）、3 未压缩的 BGRA。DXT1 只有透明度位数不是 0 时才有 1 位透明。
//!
//! 魔兽争霸 III 的测试版（BLP0）把各级 mipmap 放在旁边的 `.b00`、`.b01` 等文件里，单个文件读不了。

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::dds::{block_rgba, Bc};
use super::{check_size, jpeg, Decoded, Error};
use crate::i18n::{tr, tr_fmt};

/// BLP1 的位置表从这里起（魔数起共 28 字节的头之后）。
const BLP1_TABLES: usize = 28;
/// BLP2 的位置表从这里起。
const BLP2_TABLES: usize = 20;
/// 位置表与长度表各有这么多项。
const MIPS: usize = 16;
/// 256 色的调色板，每色 B、G、R、A 四个字节。
const PALETTE_BYTES: usize = 256 * 4;

pub fn is_blp(data: &[u8]) -> bool {
    matches!(data.get(..4), Some(b"BLP0" | b"BLP1" | b"BLP2"))
}

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("BLP: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

fn too_big() -> Error {
    bad(tr("头里的数太大"))
}

/// 文件里的一段：从 `at` 起 `len` 个字节。
#[derive(Clone, Copy)]
struct Span {
    at: usize,
    len: usize,
}

impl Span {
    fn of(self, data: &[u8]) -> Result<&[u8], Error> {
        let end = self.at.checked_add(self.len).ok_or_else(too_big)?;
        data.get(self.at..end).ok_or_else(truncated)
    }
}

/// 像素是怎么存的。
#[derive(Clone, Copy)]
enum Content {
    /// BLP1 的 JPEG：各级共用的 JPEG 头在这里。
    Jpeg { shared: Span },
    /// 256 色调色板在这个位置。
    Palette { at: usize },
    /// DXT 块压缩。
    Dxt(Bc),
    /// 未压缩的 BGRA。
    Bgra,
}

/// 解码用得到的头信息。
struct Head {
    w: usize,
    h: usize,
    /// 每个像素的透明度位数，0 表示没有透明度。
    alpha_bits: usize,
    /// 第一级（最大的）。
    mip: Span,
    content: Content,
}

/// 文件里 `at` 处的 32 位小端整数。
fn word(data: &[u8], at: usize) -> Result<usize, Error> {
    let bytes = data.get(at..at + 4).ok_or_else(truncated)?;
    usize::try_from(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .map_err(|_| too_big())
}

fn byte(data: &[u8], at: usize) -> Result<usize, Error> {
    data.get(at).map(|&b| usize::from(b)).ok_or_else(truncated)
}

fn blp1(data: &[u8]) -> Result<Head, Error> {
    let shared_at = BLP1_TABLES + 8 * MIPS;
    let content = match word(data, 4)? {
        0 => Content::Jpeg {
            shared: Span {
                at: shared_at + 4,
                len: word(data, shared_at)?,
            },
        },
        1 => Content::Palette { at: shared_at },
        other => return Err(bad(tr_fmt!("不认识的内容类型 {other}", other = other))),
    };
    Ok(Head {
        alpha_bits: word(data, 8)?,
        w: word(data, 12)?,
        h: word(data, 16)?,
        mip: Span {
            at: word(data, BLP1_TABLES)?,
            len: word(data, BLP1_TABLES + 4 * MIPS)?,
        },
        content,
    })
}

fn blp2(data: &[u8]) -> Result<Head, Error> {
    match word(data, 4)? {
        1 => {}
        0 => return Err(bad(tr("BLP2 的类型 0（JPEG）没见过实物，读不了"))),
        other => return Err(bad(tr_fmt!("不认识的类型 {other}", other = other))),
    }
    let content = match byte(data, 8)? {
        1 => Content::Palette {
            at: BLP2_TABLES + 8 * MIPS,
        },
        2 => Content::Dxt(match byte(data, 10)? {
            0 => Bc::Bc1,
            1 => Bc::Bc2,
            7 => Bc::Bc3,
            other => return Err(bad(tr_fmt!("不认识的 DXT 变体 {other}", other = other))),
        }),
        3 => Content::Bgra,
        other => return Err(bad(tr_fmt!("不认识的编码 {other}", other = other))),
    };
    Ok(Head {
        alpha_bits: byte(data, 9)?,
        w: word(data, 12)?,
        h: word(data, 16)?,
        mip: Span {
            at: word(data, BLP2_TABLES)?,
            len: word(data, BLP2_TABLES + 4 * MIPS)?,
        },
        content,
    })
}

/// 调色板型：先是 `w × h` 个索引，再是按 `alpha_bits` 位排的透明度。摆成直通透明度的 RGBA8。
fn indexed(
    palette: &[u8],
    body: &[u8],
    w: usize,
    h: usize,
    alpha_bits: usize,
) -> Result<Vec<u8>, Error> {
    let n = w * h;
    let plane = match alpha_bits {
        0 => 0,
        1 => n.div_ceil(8),
        4 => n.div_ceil(2),
        8 => n,
        other => {
            return Err(bad(tr_fmt!(
                "调色板型的透明度位数 {other} 不支持",
                other = other
            )))
        }
    };
    let indices = body.get(..n).ok_or_else(truncated)?;
    let alpha = body.get(n..n + plane).ok_or_else(truncated)?;
    let mut rgba = Vec::with_capacity(n * 4);
    for (p, &index) in indices.iter().enumerate() {
        let color = &palette[usize::from(index) * 4..][..3];
        let a = match alpha_bits {
            0 => 255,
            1 => ((alpha[p / 8] >> (p % 8)) & 1) * 255,
            4 => ((alpha[p / 2] >> (4 * (p % 2))) & 15) * 17,
            _ => alpha[p],
        };
        rgba.extend([color[2], color[1], color[0], a]);
    }
    Ok(rgba)
}

/// JPEG 型：共用的头接上这一级的数据，取出四个分量，依次就是 B、G、R、A。
/// 第二个值是要告诉用户的话（头里的尺寸与 JPEG 里的对不上时）。
fn jpeg_picture(
    data: &[u8],
    head: &Head,
    shared: Span,
    body: &[u8],
) -> Result<(Bitmap, Option<String>), Error> {
    let header = shared.of(data)?;
    let mut file = Vec::with_capacity(header.len() + body.len());
    file.extend_from_slice(header);
    file.extend_from_slice(body);
    let (w, h, components) = jpeg::decode_four_components(&file)?;
    let opaque = head.alpha_bits == 0;
    let rgba: Vec<u8> = components
        .chunks_exact(4)
        .flat_map(|c| [c[2], c[1], c[0], if opaque { 255 } else { c[3] }])
        .collect();
    let note = ((w, h) != (head.w, head.h)).then(|| {
        tr_fmt!(
            "头里写的尺寸是 {head_w}×{head_h}，JPEG 里的是 {w}×{h}，按 JPEG 里的显示",
            head_w = head.w,
            head_h = head.h,
            w = w,
            h = h
        )
    });
    Ok((Bitmap::from_rgba8(w, h, &rgba), note))
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let head = match data.get(..4) {
        Some(b"BLP1") => blp1(data)?,
        Some(b"BLP2") => blp2(data)?,
        Some(b"BLP0") => return Err(bad(tr(
            "BLP0（魔兽争霸 III 的测试版）把各级 mipmap 放在旁边的 .b00 等文件里，单个文件读不了",
        ))),
        _ => return Err(Error::Unrecognized),
    };
    let body = head.mip.of(data)?;
    let (w, h) = (head.w, head.h);
    // JPEG 的尺寸以 JPEG 自己为准（解码时另外检查）；别的类型靠头里的尺寸分配内存
    if !matches!(head.content, Content::Jpeg { .. }) {
        check_size(w, h)?;
    }
    let from_rgba = |rgba: Vec<u8>| (Bitmap::from_rgba8(w, h, &rgba), None);
    let (bitmap, note) = match head.content {
        Content::Jpeg { shared } => jpeg_picture(data, &head, shared, body)?,
        Content::Palette { at } => {
            let palette = Span {
                at,
                len: PALETTE_BYTES,
            }
            .of(data)?;
            from_rgba(indexed(palette, body, w, h, head.alpha_bits)?)
        }
        Content::Dxt(kind) => {
            let mut rgba = block_rgba(kind, w, h, body).ok_or_else(truncated)?;
            if matches!(kind, Bc::Bc1) && head.alpha_bits == 0 {
                rgba.chunks_exact_mut(4).for_each(|px| px[3] = 255);
            }
            from_rgba(rgba)
        }
        Content::Bgra => {
            let n = w * h * 4;
            let src = body.get(..n).ok_or_else(truncated)?;
            from_rgba(
                src.chunks_exact(4)
                    .flat_map(|px| [px[2], px[1], px[0], px[3]])
                    .collect(),
            )
        }
    };
    let mut decoded = Decoded::still("BLP", bitmap);
    decoded.note = note;
    Ok(decoded)
}

#[cfg(test)]
mod tests;
