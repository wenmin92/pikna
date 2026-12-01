//! KTX 与 KTX2（Khronos 的 GPU 贴图容器，OpenGL、Vulkan 与各种游戏引擎的资源格式）：只取第一张图的最大那一级（mipmap 0）。
//!
//! 两个版本是两种文件，只是名字相近：
//! * **KTX 1.1**：64 字节的头（OpenGL 的枚举：`glType`、`glFormat`、`glInternalFormat`），一段键值对，
//!   然后是各级 mipmap，每级前面一个 `imageSize`。整数按文件头里的字节序标记，大端的文件也读。
//!   没压缩的像素每行补齐到 4 字节。
//! * **KTX 2.0**：80 字节的头加一张级别索引（Vulkan 的 `vkFormat`），数据格式描述符（DFD）与键值对在索引之后，
//!   各级的数据按“小的在前”存放，可以再用 Zstandard 或 zlib 压缩（逐级独立）；整数一律小端，像素每行不补齐。
//!   `vkFormat` 为 0、描述符里写着 ETC1S 或 UASTC 的是 Basis Universal，见 [`basis`]。
//!
//! 认得的像素格式见 [`format`]：BC1–BC7（含 BC6H）、ETC1、ETC2、EAC（见 [`etc`]）、ASTC（LDR）、PVRTC（第一代，见 [`pvrtc`]）、
//! 整数的 RGB / RGBA / 灰度、半精度与单精度浮点、B10G11R11 与 E5B9G9R9。浮点与 BC6H 的亮度范围超出屏幕时要压缩后才能显示，并说明。
//! 立方体贴图、纹理数组与三维纹理只显示第一个面、第一张、第一层，并说明。
//! 键值对里的 `KTXorientation` 说明数据是不是倒着存的，据此翻正；没写就按“第一行在上面”。
//!
//! 单个文件的 ASTC（`.astc`）与 PKM（`.pkm`，ETC）装的是同样的压缩块，没有容器，也只有一张图，见 [`loose`]。
//! PowerVR 的 PVR（含 cocos2d 的 `.pvr.ccz`）是另一种容器，装的也是这批像素格式，见 [`pvr`]。
//! Basis Universal 的 `.basis` 文件是 KTX2 之前的老容器，装的和 KTX2 里的 Basis 一样，也在 [`basis`]。

mod basis;
mod etc;
mod format;
mod loose;
mod pvr;
mod pvrtc;

use std::borrow::Cow;
use std::fmt::Display;
use std::io::Read;

use flate2::read::ZlibDecoder;
use pikna_raster::Bitmap;

use super::zstd::Frames;
use super::{check_size, tonemap, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt};
use crate::memory;
use format::Texels;

const KTX1_MAGIC: &[u8] = b"\xABKTX 11\xBB\r\n\x1A\n";
const KTX2_MAGIC: &[u8] = b"\xABKTX 20\xBB\r\n\x1A\n";

/// KTX1 的头：魔数、字节序标记，十二个 32 位整数。
const HEADER1: usize = 64;
/// KTX2 的头：魔数，九个 32 位整数，四个 32 位的索引项，两个 64 位的索引项；其后是级别索引。
const HEADER2: usize = 80;
/// 级别索引里一项的长度：偏移、压缩后的长度、压缩前的长度，各 64 位。
const LEVEL_ENTRY: usize = 24;

/// 单边长度的上限（常见的 GPU 上限是 16384，留一些余量）。
const MAX_EDGE: usize = 1 << 15;
/// 第一张图的数据（解压之后）至多这么大：再大的多半是损坏的头，或者存心要人去申请内存的。
const MAX_IMAGE_BYTES: usize = 1 << 31;

/// 是 KTX 或 KTX2 文件，单个文件的 ASTC 与 PKM（见 [`loose`]），PVR 与它的 CCZ 压缩（见 [`pvr`]），
/// 或者 Basis Universal 的 `.basis`（见 [`basis`]）。
pub fn is_ktx(data: &[u8]) -> bool {
    data.starts_with(KTX1_MAGIC)
        || data.starts_with(KTX2_MAGIC)
        || loose::is_astc(data)
        || loose::is_pkm(data)
        || pvr::is_pvr(data)
        || pvr::is_ccz(data)
        || basis::is_basis_file(data)
}

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("KTX: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if data.starts_with(KTX2_MAGIC) {
        decode2(data)
    } else if data.starts_with(KTX1_MAGIC) {
        decode1(data)
    } else if loose::is_astc(data) {
        loose::decode_astc(data)
    } else if loose::is_pkm(data) {
        loose::decode_pkm(data)
    } else if pvr::is_pvr(data) {
        pvr::decode(data)
    } else if pvr::is_ccz(data) {
        pvr::decode_ccz(data)
    } else if basis::is_basis_file(data) {
        basis::decode_file(data)
    } else {
        Err(Error::Unrecognized)
    }
}

/// 数据在文件里怎么摆：第一行在上面还是下面，第一列在左边还是右边。
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Flip {
    horizontal: bool,
    vertical: bool,
}

/// 一张贴图的第一张图，除了像素数据本身，解码需要知道的全部。
struct Texture {
    /// 容器的名字（“KTX”或“KTX2”）。
    name: &'static str,
    texels: Texels,
    w: usize,
    h: usize,
    /// 没压缩的像素每行补齐到几字节的倍数。
    align: usize,
    /// 颜色已经乘过透明度。
    premultiplied: bool,
    flip: Flip,
    notes: Vec<&'static str>,
}

/// 立方体贴图、纹理数组、三维纹理：只取第一个，并告知（说明记进 `notes`）。
fn describe_extent(notes: &mut Vec<&'static str>, cube: bool, array: bool, volume: bool) {
    if cube {
        notes.push(tr("立方体贴图，只显示第一个面"));
    } else if array {
        notes.push(tr("纹理数组，只显示第一张"));
    }
    if volume {
        notes.push(tr("三维纹理，只显示第一层"));
    }
}

impl Texture {
    /// 立方体贴图、纹理数组、三维纹理：只取第一个，并告知。
    fn describe_extent(&mut self, cube: bool, array: bool, volume: bool) {
        describe_extent(&mut self.notes, cube, array, volume);
    }

    /// 把第一张图的数据解成画面。
    fn finish(mut self, body: &[u8]) -> Result<Decoded, Error> {
        self.texels
            .check(self.w, self.h)
            .map_err(|why| Error::Failed(format!("{}: {why}", self.name)))?;
        let (mut bitmap, compressed) = self
            .texels
            .bitmap(self.w, self.h, self.align, self.premultiplied, body)
            .ok_or_else(truncated)?;
        flip(&mut bitmap, self.flip);
        if compressed {
            self.notes.push(tonemap::COMPRESSED_NOTE.tr());
        }
        let mut decoded = Decoded::still(self.name, bitmap);
        if !self.notes.is_empty() {
            decoded.note = Some(self.notes.join(clause_sep()));
        }
        Ok(decoded)
    }
}

/// 按文件里的摆法把位图翻正。
fn flip(bitmap: &mut Bitmap, how: Flip) {
    let w = bitmap.w;
    if how.horizontal {
        bitmap.px.chunks_exact_mut(w).for_each(<[u32]>::reverse);
    }
    if how.vertical {
        let h = bitmap.px.len() / w;
        for y in 0..h / 2 {
            let (top, bottom) = bitmap.px.split_at_mut((h - 1 - y) * w);
            top[y * w..(y + 1) * w].swap_with_slice(&mut bottom[..w]);
        }
    }
}

/// 读整数：KTX1 里按文件头的字节序标记，KTX2 里一律小端。
#[derive(Clone, Copy)]
struct Words<'a> {
    data: &'a [u8],
    big_endian: bool,
}

impl Words<'_> {
    fn u32(self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    fn u64(self, at: usize) -> Option<u64> {
        let b: [u8; 8] = self.data.get(at..at.checked_add(8)?)?.try_into().ok()?;
        Some(if self.big_endian {
            u64::from_be_bytes(b)
        } else {
            u64::from_le_bytes(b)
        })
    }
}

/// 在键值对里找 `KTXorientation`。每一项是 4 字节的长度，接着是“键、一个 0、值”，补齐到 4 字节的倍数。
/// 值在 KTX1 里写成 `S=r,T=d`，在 KTX2 里写成 `rd`：`r` 与 `l` 说明 s 轴朝右还是朝左，`d` 与 `u` 说明 t 轴朝下还是朝上。
/// 朝上，就是数据的第一行在画面的最下面；朝左，就是第一列在最右边。
fn orientation(pairs: &[u8], big_endian: bool) -> Flip {
    let words = Words {
        data: pairs,
        big_endian,
    };
    let mut at = 0usize;
    while let Some(size) = words.u32(at).map(|n| n as usize).filter(|&n| n > 0) {
        let from = at + 4;
        let Some(entry) = from.checked_add(size).and_then(|to| pairs.get(from..to)) else {
            break;
        };
        if let Some(nul) = entry.iter().position(|&b| b == 0) {
            if &entry[..nul] == b"KTXorientation" {
                return parse_orientation(&entry[nul + 1..]);
            }
        }
        match from.checked_add(size.next_multiple_of(4)) {
            Some(next) => at = next,
            None => break,
        }
    }
    Flip::default()
}

/// `KTXorientation` 的值：以 0 结尾的文字。
fn parse_orientation(value: &[u8]) -> Flip {
    let text = value.split(|&b| b == 0).next().unwrap_or_default();
    let text = std::str::from_utf8(text).unwrap_or_default();
    let (s, t) = if text.contains('=') {
        let axis = |name: &str| {
            text.split(',')
                .find_map(|part| part.trim().strip_prefix(name)?.strip_prefix('='))
                .and_then(|v| v.chars().next())
        };
        (axis("S"), axis("T"))
    } else {
        let mut letters = text.chars();
        (letters.next(), letters.next())
    };
    Flip {
        horizontal: s == Some('l'),
        vertical: t == Some('u'),
    }
}

/// 检查并取出宽高（高为 0 是一维纹理，当 1 行）。
fn extent(w: u32, h: u32) -> Result<(usize, usize), Error> {
    let (w, h) = (w as usize, (h as usize).max(1));
    if !(1..=MAX_EDGE).contains(&w) || h > MAX_EDGE {
        return Err(bad(tr_fmt!("图像尺寸 {w}×{h} 不对", w = w, h = h)));
    }
    check_size(w, h)?;
    Ok((w, h))
}

fn decode1(data: &[u8]) -> Result<Decoded, Error> {
    let head = data.get(..HEADER1).ok_or_else(truncated)?;
    let big_endian = match u32::from_le_bytes([head[12], head[13], head[14], head[15]]) {
        0x0403_0201 => false,
        0x0102_0304 => true,
        _ => return Err(bad(tr("字节序标记不对"))),
    };
    let words = Words { data, big_endian };
    // 头里的第 n 个整数（0 是字节序标记）；头的长度前面查过了
    let field = |n: usize| words.u32(12 + 4 * n).unwrap_or_default();
    let (gl_type, type_size, gl_format, gl_internal) = (field(1), field(2), field(3), field(4));
    let (w, h) = extent(field(6), field(7))?;
    let (depth, array, faces, kv_len) = (field(8), field(9), field(10), field(12) as usize);

    let texels = format::from_gl(gl_internal, gl_format, gl_type).map_err(bad)?;
    let pairs_end = HEADER1.checked_add(kv_len).ok_or_else(truncated)?;
    let pairs = data.get(HEADER1..pairs_end).ok_or_else(truncated)?;

    // 第一级的第一张图紧跟在 imageSize 之后（立方体贴图是每个面一个 imageSize）。
    // imageSize 本身不理会：数据够用就行，写入器算错了也不碍事；不够，就是被截断了
    let needed = texels.image_bytes(w, h, 4);
    let start = pairs_end.checked_add(4).ok_or_else(truncated)?;
    let body = start
        .checked_add(needed)
        .and_then(|end| data.get(start..end))
        .ok_or_else(truncated)?;
    // 大端的文件，每个多字节的样本要先换成小端
    let body = if big_endian && type_size > 1 && gl_type != 0 {
        let mut swapped = body.to_vec();
        swapped
            .chunks_exact_mut(type_size as usize)
            .for_each(<[u8]>::reverse);
        Cow::Owned(swapped)
    } else {
        Cow::Borrowed(body)
    };

    let mut texture = Texture {
        name: "KTX",
        texels,
        w,
        h,
        align: 4,
        premultiplied: false,
        flip: orientation(pairs, big_endian),
        notes: Vec::new(),
    };
    texture.describe_extent(faces == 6, array > 0, depth > 1);
    texture.finish(&body)
}

/// 取文件里 `[offset, offset + length)` 这一段。
fn slice(data: &[u8], offset: u64, length: u64) -> Result<&[u8], Error> {
    let from = usize::try_from(offset).map_err(|_| truncated())?;
    let to = usize::try_from(length)
        .ok()
        .and_then(|n| from.checked_add(n))
        .ok_or_else(truncated)?;
    data.get(from..to).ok_or_else(truncated)
}

/// 第一级的数据：没超压缩的直接是文件里的一段，Zstandard 与 zlib 的解出开头那 `needed` 字节
/// （后面是别的张、别的层，用不着，不解）。
fn first_image<'a>(
    level: &'a [u8],
    raw_len: u64,
    scheme: u32,
    needed: usize,
    what: &str,
) -> Result<Cow<'a, [u8]>, Error> {
    if scheme == 0 {
        return Ok(Cow::Borrowed(level));
    }
    // 解压后的长度写在索引里，对不上图像需要的，不必往下解
    if raw_len < needed as u64 {
        return Err(bad(tr("第一级的数据比这张图需要的短")));
    }
    if needed > MAX_IMAGE_BYTES {
        return Err(bad(tr("图像数据过大")));
    }
    memory::ensure(needed as u64, &tr_fmt!("解压{what}", what = what)).map_err(Error::Failed)?;
    let mut out = Vec::with_capacity(needed);
    let limit = needed as u64;
    let read = match scheme {
        2 => Frames::new(level).take(limit).read_to_end(&mut out),
        _ => ZlibDecoder::new(level).take(limit).read_to_end(&mut out),
    };
    read.map_err(|e| bad(tr_fmt!("解压失败（{e}）", e = e)))?;
    if out.len() < needed {
        return Err(truncated());
    }
    Ok(Cow::Owned(out))
}

/// 没有 vkFormat、描述符里也没有 Basis 的颜色模型：说明是怎么回事。
fn undefined_format(scheme: u32) -> Error {
    if scheme == 1 {
        bad(tr(
            "BasisLZ 压缩的贴图，但描述符里的颜色模型不是 ETC1S，认不出",
        ))
    } else {
        bad(tr("文件里没有说明像素格式（vkFormat 为 0）"))
    }
}

fn decode2(data: &[u8]) -> Result<Decoded, Error> {
    let words = Words {
        data,
        big_endian: false,
    };
    let word = |at: usize| words.u32(at).ok_or_else(truncated);
    let vk = word(12)?;
    let (w, h) = extent(word(20)?, word(24)?)?;
    let (depth, layers, faces) = (word(28)?, word(32)?, word(36)?);
    let scheme = word(44)?;
    let (dfd_at, dfd_len) = (word(48)?, word(52)?);
    let (kvd_at, kvd_len) = (word(56)?, word(60)?);
    // 级别索引的第一项就是最大的那一级（levelCount 为 0 时索引里仍有这一项）
    let level_at = HEADER2;
    if data.len() < level_at + LEVEL_ENTRY {
        return Err(truncated());
    }
    let (offset, length) = (
        words.u64(level_at).ok_or_else(truncated)?,
        words.u64(level_at + 8).ok_or_else(truncated)?,
    );
    let raw_len = words.u64(level_at + 16).ok_or_else(truncated)?;

    // 数据格式描述符：只看颜色模型（认出 Basis）与“颜色已乘透明度”的标志；没有它也不碍事
    let dfd = slice(data, dfd_at.into(), dfd_len.into()).unwrap_or_default();
    let model = dfd.get(12).copied();
    let premultiplied = dfd.get(15).is_some_and(|flags| flags & 1 != 0);
    let pairs = slice(data, kvd_at.into(), kvd_len.into()).unwrap_or_default();

    // Basis Universal 没有 vkFormat，颜色模型在描述符里；它的超压缩方式也有比 0 到 3 更多的几种（新版的 XUASTC），
    // 所以要赶在检查超压缩方式之前交出去，由它说明
    if vk == 0 && basis::is_model(model) {
        return basis::decode_ktx2(
            data,
            basis::Ktx2Layout {
                premultiplied,
                flip: orientation(pairs, false),
                cube: faces == 6,
                array: layers > 0,
            },
        );
    }
    if !matches!(scheme, 0..=3) {
        return Err(bad(tr_fmt!("不认识的超压缩方式 {scheme}", scheme = scheme)));
    }
    if vk == 0 {
        return Err(undefined_format(scheme));
    }
    if scheme == 1 {
        return Err(bad(tr(
            "BasisLZ 压缩要求像素格式为“未定义”，这个文件自相矛盾",
        )));
    }
    let texels = format::from_vk(vk).map_err(bad)?;

    let needed = texels.image_bytes(w, h, 1);
    let level = slice(data, offset, length)?;
    let body = first_image(
        level,
        raw_len,
        scheme,
        needed,
        &tr_fmt!("这张 {w}×{h} 的 KTX2", w = w, h = h),
    )?;

    let mut texture = Texture {
        name: "KTX2",
        texels,
        w,
        h,
        align: 1,
        premultiplied,
        flip: orientation(pairs, false),
        notes: Vec::new(),
    };
    texture.describe_extent(faces == 6, layers > 0, depth > 1);
    texture.finish(&body)
}

#[cfg(test)]
mod real;
#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;
