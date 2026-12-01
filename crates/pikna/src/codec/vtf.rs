//! Valve 的 VTF（Valve Texture Format）：Source 引擎（Half-Life 2、Portal、Counter-Strike、Team Fortress 2、
//! Garry's Mod……）的贴图。版本 7.0 到 7.5 都认。
//!
//! 头之后依次是缩略图（7.3 起由资源表指路）与各级 mipmap，**从最小的一级排到最大的**；一级之内按帧排，
//! 帧之内按面排（立方体贴图的六个面，版本低于 7.5 的有第七个“球面贴图”），面之内按层排（体积纹理）。
//! 这里只取最大那一级的第一帧、第一个面、第一层。
//!
//! 像素格式沿用 Valve 的叫法，名字里的通道顺序是“内存里从低字节（低位）到高字节（高位）”；
//! 唯一的怪处是 ARGB8888，内存里其实是 G、B、A、R（VTFLib 与 srctools 都这么读，样本文件也是这么存的）。
//! 5 位与 6 位的通道放大成 8 位时按“重复高位”的办法（`v << 3 | v >> 2`），与 VTFLib、srctools 逐位一致。

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::dds::{block_rgba, float_bitmap, half, Bc};
use super::{check_size, tonemap, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt};

const MAGIC: &[u8] = b"VTF\0";
/// 版本 7.0 与 7.1 的头：魔数、版本、头长度之后一直到缩略图的高度，共 63 字节（头长度字段里写的是补齐后的 64）。
const HEAD_FIXED: usize = 63;
/// 7.2 起多一个 16 位的“层数”。
const HEAD_WITH_DEPTH: usize = 65;
/// 7.3 起头里有资源表：资源个数在 68 字节处，表从 80 字节开始，每项 8 字节（三字节的标记、一字节的标志、四字节的位置）。
const RESOURCE_COUNT_AT: usize = 68;
const RESOURCE_TABLE_AT: usize = 80;
const RESOURCE_SIZE: usize = 8;
/// VTFLib 里资源表的上限。
const MAX_RESOURCES: usize = 32;
/// 资源表里“最大那张图”的标记。
const HIGH_RES_TAG: [u8; 3] = [0x30, 0, 0];
const FLAG_ENVMAP: u32 = 0x4000;
/// 版本低于 7.5 的立方体贴图有第七个面（球面贴图），除非“起始帧”写成这个值。
const NO_SPHERE_MAP: usize = 0xFFFF;

pub fn is_vtf(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("VTF: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

fn too_big() -> Error {
    bad(tr("头里的数太大"))
}

/// 通道在整数像素里的位置：从第几位起、占几位；`bits` 为 0 表示没有这个通道。
#[derive(Clone, Copy)]
struct Field {
    shift: u32,
    bits: u32,
}

const NONE: Field = Field { shift: 0, bits: 0 };

const fn field(shift: u32, bits: u32) -> Field {
    Field { shift, bits }
}

/// 把 `bits` 位的值放大成 8 位：把这几位重复摆下去，摆不下的部分取高位（VTFLib 的 `Expand`）。
fn expand(value: u32, bits: u32) -> u8 {
    let (mut out, mut room) = (0u32, 8u32);
    while room >= bits {
        out = out << bits | value;
        room -= bits;
    }
    if room > 0 {
        out = out << room | value >> (bits - room);
    }
    out as u8
}

/// 一个整数像素（一到四个字节，低字节在前）里的四个通道。
#[derive(Clone, Copy)]
struct Fields {
    bytes: usize,
    r: Field,
    g: Field,
    b: Field,
    a: Field,
}

impl Fields {
    /// 没有的颜色通道是 0，没有的透明度通道是 255。
    fn rgba(&self, word: u32) -> [u8; 4] {
        let get = |f: Field, absent: u8| match f.bits {
            0 => absent,
            bits => expand(word >> f.shift & ((1 << bits) - 1), bits),
        };
        [
            get(self.r, 0),
            get(self.g, 0),
            get(self.b, 0),
            get(self.a, 255),
        ]
    }
}

const fn fields(bytes: usize, r: Field, g: Field, b: Field, a: Field) -> Fields {
    Fields { bytes, r, g, b, a }
}

/// 灰度：三个颜色通道是同一个。
const fn grey(bytes: usize, v: Field, a: Field) -> Fields {
    fields(bytes, v, v, v, a)
}

/// 一种像素格式的读法。
#[derive(Clone, Copy)]
enum Layout {
    /// 整数像素。
    Fields(Fields),
    /// 24 位的 RGB 或 BGR，纯蓝（0, 0, 255）表示透明。
    Bluescreen(Fields),
    /// 块压缩。
    Block(Bc),
    /// DXT1：不带透明度（一块里“透明的黑色”那个下标按不透明的黑色算）。
    Dxt1,
    /// 半精度浮点的 RGBA（HDR 的立方体贴图与光照图）。
    Half,
}

impl Layout {
    /// 一张 `w × h` 的图占几个字节。
    fn bytes(self, w: usize, h: usize) -> Option<usize> {
        let blocks = |bytes: usize| w.div_ceil(4).checked_mul(h.div_ceil(4))?.checked_mul(bytes);
        match self {
            Layout::Fields(f) | Layout::Bluescreen(f) => w.checked_mul(h)?.checked_mul(f.bytes),
            Layout::Block(kind) => blocks(kind.bytes()),
            Layout::Dxt1 => blocks(Bc::Bc1.bytes()),
            Layout::Half => w.checked_mul(h)?.checked_mul(8),
        }
    }
}

/// 数字对应的名字，只在报错时用。
fn name(code: i32) -> &'static str {
    match code {
        7 => "P8",
        25 => "RGBA16161616",
        27 => "R32F",
        28 => "RGB323232F",
        29 => "RGBA32323232F",
        30..=36 => tr("深度缓冲格式"),
        _ => "?",
    }
}

/// 像素格式的编号（头里的 32 位有符号整数）：-1 是没有。
fn layout(code: i32) -> Result<Layout, Error> {
    let byte = |i: u32| field(8 * i, 8);
    Ok(match code {
        // RGBA8888、ABGR8888
        0 => Layout::Fields(fields(4, byte(0), byte(1), byte(2), byte(3))),
        1 => Layout::Fields(fields(4, byte(3), byte(2), byte(1), byte(0))),
        // RGB888、BGR888
        2 => Layout::Fields(fields(3, byte(0), byte(1), byte(2), NONE)),
        3 => Layout::Fields(fields(3, byte(2), byte(1), byte(0), NONE)),
        // RGB565：红在最低位
        4 => Layout::Fields(fields(2, field(0, 5), field(5, 6), field(11, 5), NONE)),
        // I8、IA88
        5 => Layout::Fields(grey(1, byte(0), NONE)),
        6 => Layout::Fields(grey(2, byte(0), byte(1))),
        // A8：只有透明度，颜色是黑的
        8 => Layout::Fields(fields(1, NONE, NONE, NONE, byte(0))),
        // RGB888_BLUESCREEN、BGR888_BLUESCREEN
        9 => Layout::Bluescreen(fields(3, byte(0), byte(1), byte(2), NONE)),
        10 => Layout::Bluescreen(fields(3, byte(2), byte(1), byte(0), NONE)),
        // ARGB8888：内存里是 G、B、A、R
        11 => Layout::Fields(fields(4, byte(3), byte(0), byte(1), byte(2))),
        // BGRA8888、BGRX8888
        12 => Layout::Fields(fields(4, byte(2), byte(1), byte(0), byte(3))),
        16 => Layout::Fields(fields(4, byte(2), byte(1), byte(0), NONE)),
        // DXT1、DXT3、DXT5
        13 => Layout::Dxt1,
        14 => Layout::Block(Bc::Bc2),
        15 => Layout::Block(Bc::Bc3),
        // BGR565：蓝在最低位
        17 => Layout::Fields(fields(2, field(11, 5), field(5, 6), field(0, 5), NONE)),
        // BGRX5551、BGRA4444、BGRA5551
        18 => Layout::Fields(fields(2, field(10, 5), field(5, 5), field(0, 5), NONE)),
        19 => Layout::Fields(fields(
            2,
            field(8, 4),
            field(4, 4),
            field(0, 4),
            field(12, 4),
        )),
        21 => Layout::Fields(fields(
            2,
            field(10, 5),
            field(5, 5),
            field(0, 5),
            field(15, 1),
        )),
        // DXT1_ONEBITALPHA
        20 => Layout::Block(Bc::Bc1),
        // UV88：U 当红、V 当绿
        22 => Layout::Fields(fields(2, byte(0), byte(1), NONE, NONE)),
        // UVWQ8888、UVLX8888：四个通道是凹凸数据，不是透明度，所以不透明地显示
        23 | 26 => Layout::Fields(fields(4, byte(0), byte(1), byte(2), NONE)),
        24 => Layout::Half,
        // ATI2N 与 ATI1N：2013 年的 SDK 里是 37 与 38，后来的引擎里是 34 与 35
        34 | 37 => Layout::Block(Bc::Bc5),
        35 | 38 => Layout::Block(Bc::Bc4),
        7 | 25 | 27..=33 | 36 => {
            return Err(bad(tr_fmt!(
                "不支持的像素格式 {name}（{code}）",
                name = name(code),
                code = code
            )));
        }
        -1 => return Err(bad(tr("头里没有写像素格式"))),
        _ => return Err(bad(tr_fmt!("不认识的像素格式 {other}", other = code))),
    })
}

/// 头里要用的几项。
struct Head {
    minor: u32,
    size: usize,
    w: usize,
    h: usize,
    flags: u32,
    frames: usize,
    start_frame: usize,
    format: i32,
    mips: usize,
    low_format: i32,
    low_w: usize,
    low_h: usize,
    depth: usize,
}

impl Head {
    fn read(data: &[u8]) -> Result<Head, Error> {
        if data.len() < HEAD_FIXED {
            return Err(truncated());
        }
        let u16_at = |at: usize| usize::from(u16::from_le_bytes([data[at], data[at + 1]]));
        let u32_at =
            |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
        let (major, minor) = (u32_at(4), u32_at(8));
        if major != 7 || minor > 5 {
            return Err(bad(tr_fmt!(
                "版本 {major}.{minor} 不支持（认 7.0 到 7.5）",
                major = major,
                minor = minor
            )));
        }
        let size = usize::try_from(u32_at(12)).map_err(|_| too_big())?;
        let least = match minor {
            0 | 1 => HEAD_FIXED,
            2 => HEAD_WITH_DEPTH,
            _ => RESOURCE_TABLE_AT,
        };
        if size < least {
            return Err(bad(tr("头的长度不对")));
        }
        if size > data.len() {
            return Err(truncated());
        }
        let depth = if minor >= 2 { u16_at(63).max(1) } else { 1 };
        Ok(Head {
            minor,
            size,
            w: u16_at(16),
            h: u16_at(18),
            flags: u32_at(20),
            frames: u16_at(24),
            start_frame: u16_at(26),
            format: u32_at(52) as i32,
            mips: usize::from(data[56]),
            low_format: u32_at(57) as i32,
            low_w: usize::from(data[61]),
            low_h: usize::from(data[62]),
            depth,
        })
    }

    /// 最大那张图的数据从哪里开始。
    fn image_at(&self, data: &[u8]) -> Result<usize, Error> {
        if self.minor < 3 {
            // 缩略图紧跟在头后面，大图的数据又紧跟在缩略图后面
            let low = match self.low_format {
                -1 => 0,
                code => layout(code)
                    .map_err(|_| bad(tr_fmt!("缩略图的像素格式 {code} 不对", code = code)))?
                    .bytes(self.low_w, self.low_h)
                    .ok_or_else(too_big)?,
            };
            return self.size.checked_add(low).ok_or_else(too_big);
        }
        let count = usize::try_from(u32::from_le_bytes([
            data[RESOURCE_COUNT_AT],
            data[RESOURCE_COUNT_AT + 1],
            data[RESOURCE_COUNT_AT + 2],
            data[RESOURCE_COUNT_AT + 3],
        ]))
        .map_err(|_| too_big())?;
        if count > MAX_RESOURCES {
            return Err(bad(tr_fmt!("资源表有 {count} 项，太多了", count = count)));
        }
        let table = data
            .get(RESOURCE_TABLE_AT..RESOURCE_TABLE_AT + count * RESOURCE_SIZE)
            .ok_or_else(truncated)?;
        table
            .chunks_exact(RESOURCE_SIZE)
            .find(|entry| entry[..3] == HIGH_RES_TAG)
            .map(|entry| u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]))
            .and_then(|at| usize::try_from(at).ok())
            .ok_or_else(|| bad(tr("资源表里没有图像数据")))
    }

    /// 每一级里有几个面。
    fn faces(&self) -> usize {
        if self.flags & FLAG_ENVMAP == 0 {
            1
        } else if self.start_frame != NO_SPHERE_MAP && self.minor < 5 {
            7
        } else {
            6
        }
    }
}

/// 第 `level` 级 mipmap 的边长：每级减半，最小是 1。
fn level_size(full: usize, level: usize) -> usize {
    u32::try_from(level)
        .ok()
        .and_then(|level| full.checked_shr(level))
        .unwrap_or(0)
        .max(1)
}

/// 整数像素的整张图，摆成直通透明度的 RGBA8。`body` 正好是 `w × h` 个像素。
fn fields_rgba(f: &Fields, body: &[u8], bluescreen: bool) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(body.len() / f.bytes * 4);
    for px in body.chunks_exact(f.bytes) {
        let mut raw = [0; 4];
        raw[..f.bytes].copy_from_slice(px);
        let mut p = f.rgba(u32::from_le_bytes(raw));
        if bluescreen && p[..3] == [0, 0, 255] {
            p = [0; 4];
        }
        rgba.extend(p);
    }
    rgba
}

/// 把一张图的数据摆成位图。第二个值说明亮度范围是否被压缩过（只有 HDR 会）。
fn picture(layout: Layout, w: usize, h: usize, body: &[u8]) -> Result<(Bitmap, bool), Error> {
    let straight = |rgba: Vec<u8>| (Bitmap::from_rgba8(w, h, &rgba), false);
    Ok(match layout {
        Layout::Fields(f) => straight(fields_rgba(&f, body, false)),
        Layout::Bluescreen(f) => straight(fields_rgba(&f, body, true)),
        Layout::Block(kind) => straight(block_rgba(kind, w, h, body).ok_or_else(truncated)?),
        Layout::Dxt1 => {
            let mut rgba = block_rgba(Bc::Bc1, w, h, body).ok_or_else(truncated)?;
            rgba.chunks_exact_mut(4).for_each(|px| px[3] = 255);
            straight(rgba)
        }
        Layout::Half => {
            let sample = |i: usize| half(u16::from_le_bytes([body[2 * i], body[2 * i + 1]]));
            // 透明度通道不用（立方体贴图与光照图里它不是透明度）
            float_bitmap(w, h, false, |x, y| {
                let i = (y * w + x) * 4;
                [sample(i), sample(i + 1), sample(i + 2), 1.0]
            })
        }
    })
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if !is_vtf(data) {
        return Err(Error::Unrecognized);
    }
    let head = Head::read(data)?;
    if head.frames == 0 {
        return Err(bad(tr("帧数是 0")));
    }
    if head.mips == 0 {
        return Err(bad(tr("没有 mipmap")));
    }
    let layout = layout(head.format)?;
    check_size(head.w, head.h)?;

    // 比最大那级小的各级排在前面：每一级里有 帧数 × 面数 张图，体积纹理的层数每级也减半
    let faces = head.faces();
    let mut at = head.image_at(data)?;
    for level in 1..head.mips {
        let slice = layout
            .bytes(level_size(head.w, level), level_size(head.h, level))
            .ok_or_else(too_big)?;
        let level_bytes = slice
            .checked_mul(level_size(head.depth, level))
            .and_then(|n| n.checked_mul(head.frames))
            .and_then(|n| n.checked_mul(faces))
            .ok_or_else(too_big)?;
        at = at.checked_add(level_bytes).ok_or_else(too_big)?;
    }
    let len = layout.bytes(head.w, head.h).ok_or_else(too_big)?;
    let body = data
        .get(at..at.checked_add(len).ok_or_else(too_big)?)
        .ok_or_else(truncated)?;

    let (bitmap, compressed) = picture(layout, head.w, head.h, body)?;
    let mut notes = Vec::new();
    if head.flags & FLAG_ENVMAP != 0 {
        notes.push(tr("立方体贴图，只显示第一个面").to_owned());
    } else if head.depth > 1 {
        notes.push(tr("体积纹理，只显示第一层").to_owned());
    }
    if head.frames > 1 {
        notes.push(tr_fmt!("共 {} 帧，只显示第一帧", head.frames));
    }
    if compressed {
        notes.push(tonemap::COMPRESSED_NOTE.tr().to_owned());
    }
    let mut decoded = Decoded::still("VTF", bitmap);
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests;
