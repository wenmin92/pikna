//! 单个文件的 GPU 贴图：ASTC（`.astc`，ARM 的 astcenc 写的）与 PKM（`.pkm`，Ericsson 的 etcpack 定的 ETC 容器，
//! Android 的 etc1tool 与各家的 ETC 编码器也写它）。
//!
//! 里面装的是与 KTX 一样的压缩块，所以像素的解码借 [`format`] 与 [`etc`] 的，这里只认文件头。
//!
//! * **ASTC**：16 字节的头——魔数 `13 AB A1 5C`，块的宽、高、深（各 1 字节），图的宽、高、深（各 3 字节，小端）——
//!   后面是一块接一块的 16 字节压缩块，先横着数，再竖着数，再按层。文件里不说是 LDR 还是 HDR，一律按 LDR 解。
//!   三维的不支持。
//! * **PKM**：16 字节的头——`PKM `，版本（`10` 或 `20`），格式（2 字节），补成 4 的倍数的宽与高，真实的宽与高
//!   （都是大端的 16 位）——后面是压缩块，先横着数。版本 `10` 只有 ETC1；`20` 还有 ETC2 与 EAC 的各种，
//!   格式的编号见 etcpack 源码里的注释。

use std::fmt::Display;

use super::etc::Etc;
use super::format::{self, Texels};
use super::{extent, Flip, Texture};
use crate::codec::{Decoded, Error};
use crate::i18n::{tr, tr_fmt};

const ASTC_MAGIC: [u8; 4] = [0x13, 0xAB, 0xA1, 0x5C];
const PKM_MAGIC: &[u8; 4] = b"PKM ";

/// 两种文件的头都是 16 字节。
const HEADER: usize = 16;

/// 是 `.astc` 文件。
pub(super) fn is_astc(data: &[u8]) -> bool {
    data.starts_with(&ASTC_MAGIC)
}

/// 是 `.pkm` 文件：魔数之后是版本 `10` 或 `20`。
pub(super) fn is_pkm(data: &[u8]) -> bool {
    data.starts_with(PKM_MAGIC) && matches!(data.get(4..6), Some(b"10" | b"20"))
}

fn bad(name: &str, why: impl Display) -> Error {
    Error::Failed(format!("{name}: {why}"))
}

fn truncated(name: &str) -> Error {
    bad(name, tr("文件被截断"))
}

pub(super) fn decode_astc(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "ASTC";
    let head = data.get(..HEADER).ok_or_else(|| truncated(NAME))?;
    let (bw, bh, bd) = (head[4], head[5], head[6]);
    // 三个字节的小端整数
    let size = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], 0]);
    let (w, h, d) = (size(7), size(10), size(13));
    if bd != 1 || d != 1 {
        return Err(bad(NAME, tr("三维的 ASTC，暂不支持")));
    }
    let texels = format::astc_block(bw.into(), bh.into()).ok_or_else(|| {
        bad(
            NAME,
            tr_fmt!("块大小 {bw}×{bh} 不是 ASTC 的二维块大小", bw = bw, bh = bh),
        )
    })?;
    if w == 0 || h == 0 {
        return Err(bad(NAME, tr("图像尺寸不对")));
    }
    let (w, h) =
        extent(w, h).map_err(|_| bad(NAME, tr_fmt!("图像尺寸 {w}×{h} 不对", w = w, h = h)))?;
    let body = data[HEADER..]
        .get(..texels.image_bytes(w, h, 1))
        .ok_or_else(|| truncated(NAME))?;
    Texture {
        name: NAME,
        texels,
        w,
        h,
        align: 1,
        premultiplied: false,
        flip: Flip::default(),
        notes: Vec::new(),
    }
    .finish(body)
}

/// PKM 头里的格式编号对应的像素格式；`None` 是不认识的编号。
fn pkm_texels(kind: usize) -> Option<Result<Texels, &'static str>> {
    Some(match kind {
        // ETC1，ETC2 的 RGB（线性与 sRGB 解出来一样，同 KTX 里的做法）
        0 | 1 | 9 => Ok(Texels::Etc(Etc::Rgb)),
        // 早期版本的 ETC2 RGBA，把透明度块放在颜色块后面，etcpack 自己也已经弃用
        2 => Err(tr("早期版本的 ETC2 RGBA（etcpack 已弃用）")),
        3 | 10 => Ok(Texels::Etc(Etc::Rgba8)),
        4 | 11 => Ok(Texels::Etc(Etc::Rgba1)),
        5 => Ok(Texels::Etc(Etc::R11 { signed: false })),
        6 => Ok(Texels::Etc(Etc::Rg11 { signed: false })),
        7 => Ok(Texels::Etc(Etc::R11 { signed: true })),
        8 => Ok(Texels::Etc(Etc::Rg11 { signed: true })),
        _ => return None,
    })
}

pub(super) fn decode_pkm(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "PKM";
    let head = data.get(..HEADER).ok_or_else(|| truncated(NAME))?;
    let word = |at: usize| usize::from(u16::from_be_bytes([head[at], head[at + 1]]));
    let kind = word(6);
    let texels = match pkm_texels(kind) {
        Some(Ok(texels)) => texels,
        Some(Err(what)) => return Err(bad(NAME, tr_fmt!("{what}，暂不支持", what = what))),
        None => return Err(bad(NAME, tr_fmt!("不认识的格式编号 {kind}", kind = kind))),
    };
    let padded = (word(8), word(10));
    // 真实的宽高：有的写入器没填，当作没有补过
    let (w, h) = match (word(12), word(14)) {
        (0, 0) => padded,
        shown => shown,
    };
    // 块是按补过的宽高排的，解码按真实的宽高数块：两边的块数对得上才行
    if w == 0 || h == 0 || padded != (w.next_multiple_of(4), h.next_multiple_of(4)) {
        return Err(bad(
            NAME,
            tr_fmt!(
                "头里的尺寸对不上（补齐后 {padded_w}×{padded_h}，真实 {w}×{h}）",
                padded_w = padded.0,
                padded_h = padded.1,
                w = w,
                h = h
            ),
        ));
    }
    // 头里的字段只有 16 位，转成 32 位不会丢；边长与总像素数的上限由 `extent` 查
    let (w, h) = extent(w as u32, h as u32)
        .map_err(|_| bad(NAME, tr_fmt!("图像尺寸 {w}×{h} 不对", w = w, h = h)))?;
    let body = data[HEADER..]
        .get(..texels.image_bytes(w, h, 1))
        .ok_or_else(|| truncated(NAME))?;
    Texture {
        name: NAME,
        texels,
        w,
        h,
        align: 1,
        premultiplied: false,
        flip: Flip::default(),
        notes: Vec::new(),
    }
    .finish(body)
}
