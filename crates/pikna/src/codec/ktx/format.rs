//! KTX 里的像素格式：KTX1 用 OpenGL 的枚举，KTX2 用 Vulkan 的枚举，这里统一成 [`Texels`]，
//! 并负责把第一张图的数据解成位图。BC 系列、整数与浮点像素的解码借 `dds` 里的（两种容器装的是同一批 GPU 格式）。

use astc_decode::{astc_decode_block, Footprint};
use pikna_raster::Bitmap;

use super::super::dds::{bc6h_bitmap, block_rgba, float_bitmap, half, packed_rgba, Bc, Packed};
use super::etc::Etc;
use super::pvrtc;
use crate::i18n::{n_, tr_fmt, Msg};

/// 像素怎么存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Texels {
    /// BC1–BC5、BC7（每块 4×4 像素）。`opaque`：RGB 版的 BC1，没有透明色（三色模式的第四个下标是黑色）。
    Bc { kind: Bc, opaque: bool },
    /// BC6H（HDR）。
    Bc6h { signed: bool },
    /// ETC1、ETC2、EAC。
    Etc(Etc),
    /// ASTC（LDR），块的宽与高；每块 16 字节。
    Astc { block: (usize, usize) },
    /// PVRTC（第一代，见 [`pvrtc`]）：`two_bpp` 是每像素 2 位的（否则 4 位）；`opaque`：RGB 版，没有透明度。
    Pvrtc { two_bpp: bool, opaque: bool },
    /// 整数像素，按位掩码取各个通道。
    Packed(Packed),
    /// 半精度或单精度浮点，各通道依次排列。
    Float { half: bool, channels: usize },
    /// 三个通道挤在 32 位里的浮点。
    Shared(Shared),
}

/// 三个通道共用 32 位的浮点格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shared {
    /// B10G11R11：红、绿 11 位（5 位指数、6 位尾数），蓝 10 位（5 位指数、5 位尾数），都是无符号小浮点。
    B10G11R11,
    /// E5B9G9R9：三个 9 位尾数共用一个 5 位指数。
    E5B9G9R9,
}

/// ASTC 的块大小，顺序与 OpenGL（0x93B0 起）、Vulkan（157 起）的枚举一致。
const ASTC_BLOCKS: [(usize, usize); 14] = [
    (4, 4),
    (5, 4),
    (5, 5),
    (6, 5),
    (6, 6),
    (8, 5),
    (8, 6),
    (8, 8),
    (10, 5),
    (10, 6),
    (10, 8),
    (10, 10),
    (12, 10),
    (12, 12),
];

fn bc(kind: Bc) -> Result<Texels, String> {
    Ok(Texels::Bc {
        kind,
        opaque: false,
    })
}

fn bc1_rgb() -> Result<Texels, String> {
    Ok(Texels::Bc {
        kind: Bc::Bc1,
        opaque: true,
    })
}

fn etc(kind: Etc) -> Result<Texels, String> {
    Ok(Texels::Etc(kind))
}

/// 第 `n` 种块大小的 ASTC（按 OpenGL、Vulkan 与 PVR 共同的顺序，0 是 4×4，13 是 12×12）。
pub(super) fn astc(n: u32) -> Result<Texels, String> {
    ASTC_BLOCKS
        .get(n as usize)
        .map(|&block| Texels::Astc { block })
        .ok_or_else(|| why(&tr_fmt!("ASTC 的块大小编号 {n} 不认识", n = n)))
}

fn pvrtc(two_bpp: bool, opaque: bool) -> Result<Texels, String> {
    Ok(Texels::Pvrtc { two_bpp, opaque })
}

/// 块大小为 `bw`×`bh` 的 ASTC（LDR）；二维的块大小只有那十四种，别的组合不是合法的 ASTC。
pub(super) fn astc_block(bw: usize, bh: usize) -> Option<Texels> {
    ASTC_BLOCKS
        .contains(&(bw, bh))
        .then_some(Texels::Astc { block: (bw, bh) })
}

fn pixels(bytes: usize, r: u64, g: u64, b: u64, a: u64) -> Result<Texels, String> {
    Ok(Texels::Packed(Packed::color(bytes, r, g, b, a)))
}

fn gray(bytes: usize, v: u64) -> Result<Texels, String> {
    Ok(Texels::Packed(Packed::gray(bytes, v, 0)))
}

fn floats(half: bool, channels: usize) -> Result<Texels, String> {
    Ok(Texels::Float { half, channels })
}

/// 不认识的、或者认识但还画不了的格式，说一句人话。
fn why(what: &str) -> String {
    tr_fmt!("{what}，暂不支持", what = what)
}

fn unsupported(what: &str) -> Result<Texels, String> {
    Err(why(what))
}

pub(super) const PVRTC2: Msg = n_("PVRTC2（PowerVR 第二代的压缩）");
const ATC: Msg = n_("ATC（Adreno 的压缩）");
const ASTC_HDR: Msg = n_("HDR 的 ASTC");
const ASTC_3D: Msg = n_("三维的 ASTC");

/// KTX1 里的压缩格式（`glType` 为 0 时看 `glInternalFormat`）。
fn gl_compressed(code: u32) -> Result<Texels, String> {
    match code {
        // S3TC：RGB 版没有透明度；后四个是 sRGB 的同类
        0x83F0 | 0x8C4C => bc1_rgb(),
        0x83F1 | 0x8C4D => bc(Bc::Bc1),
        0x83F2 | 0x8C4E => bc(Bc::Bc2),
        0x83F3 | 0x8C4F => bc(Bc::Bc3),
        // RGTC
        0x8DBB => bc(Bc::Bc4),
        0x8DBC => bc(Bc::SnormBc4),
        0x8DBD => bc(Bc::Bc5),
        0x8DBE => bc(Bc::SnormBc5),
        // BPTC
        0x8E8C | 0x8E8D => bc(Bc::Bc7),
        0x8E8E => Ok(Texels::Bc6h { signed: true }),
        0x8E8F => Ok(Texels::Bc6h { signed: false }),
        // ETC1、ETC2 与 EAC
        0x8D64 | 0x9274 | 0x9275 => etc(Etc::Rgb),
        0x9276 | 0x9277 => etc(Etc::Rgba1),
        0x9278 | 0x9279 => etc(Etc::Rgba8),
        0x9270 => etc(Etc::R11 { signed: false }),
        0x9271 => etc(Etc::R11 { signed: true }),
        0x9272 => etc(Etc::Rg11 { signed: false }),
        0x9273 => etc(Etc::Rg11 { signed: true }),
        // ASTC：线性与 sRGB 各十四种块大小
        0x93B0..=0x93BD => astc(code - 0x93B0),
        0x93D0..=0x93DD => astc(code - 0x93D0),
        0x93C0..=0x93C9 | 0x93E0..=0x93E9 => unsupported(ASTC_3D.tr()),
        // PVRTC 第一代：RGB 版没有透明度；0x8A54 起的四个是 sRGB 的同类。第二代不支持
        0x8C00 | 0x8A55 => pvrtc(false, true),
        0x8C01 | 0x8A54 => pvrtc(true, true),
        0x8C02 | 0x8A57 => pvrtc(false, false),
        0x8C03 | 0x8A56 => pvrtc(true, false),
        0x9137 | 0x9138 => unsupported(PVRTC2.tr()),
        0x8C92 | 0x8C93 | 0x87EE => unsupported(ATC.tr()),
        _ => unsupported(&tr_fmt!(
            "压缩格式 0x{code} 不认识",
            code = format!("{:X}", code)
        )),
    }
}

/// KTX1 里每个通道一字节或两字节、按 `glFormat` 里的顺序依次排的整数像素。
fn gl_channels(format: u32, size: usize) -> Option<Texels> {
    // 第 i 个通道在一个像素里的位置（小端）
    let at = |i: usize| ((1u64 << (8 * size)) - 1) << (8 * size * i);
    let bytes = |channels: usize| channels * size;
    let texels = match format {
        // 红色与亮度：当灰度显示
        0x1903 | 0x1909 => Packed::gray(bytes(1), at(0), 0),
        0x8227 => Packed::color(bytes(2), at(0), at(1), 0, 0),
        0x1907 => Packed::color(bytes(3), at(0), at(1), at(2), 0),
        0x80E0 => Packed::color(bytes(3), at(2), at(1), at(0), 0),
        0x1908 => Packed::color(bytes(4), at(0), at(1), at(2), at(3)),
        0x80E1 => Packed::color(bytes(4), at(2), at(1), at(0), at(3)),
        0x190A => Packed::gray(bytes(2), at(0), at(1)),
        0x1906 => Packed::alpha(bytes(1), at(0)),
        _ => return None,
    };
    Some(Texels::Packed(texels))
}

/// KTX1 里把几个通道挤在一个 16 或 32 位整数里的格式（`glType` 是 `UNSIGNED_SHORT_5_6_5` 一类）。
/// 通道的位置按 OpenGL 的约定：不带 `_REV` 的，`glFormat` 里排第一的通道在最高位；带 `_REV` 的反过来。
fn gl_packed(format: u32, ty: u32) -> Option<Texels> {
    const RGB: u32 = 0x1907;
    const RGBA: u32 = 0x1908;
    const BGRA: u32 = 0x80E1;
    let packed = match (ty, format) {
        (0x8363, RGB) => Packed::color(2, 0xF800, 0x07E0, 0x001F, 0),
        (0x8364, RGB) => Packed::color(2, 0x001F, 0x07E0, 0xF800, 0),
        (0x8033, RGBA) => Packed::color(2, 0xF000, 0x0F00, 0x00F0, 0x000F),
        (0x8033, BGRA) => Packed::color(2, 0x00F0, 0x0F00, 0xF000, 0x000F),
        (0x8365, RGBA) => Packed::color(2, 0x000F, 0x00F0, 0x0F00, 0xF000),
        (0x8365, BGRA) => Packed::color(2, 0x0F00, 0x00F0, 0x000F, 0xF000),
        (0x8034, RGBA) => Packed::color(2, 0xF800, 0x07C0, 0x003E, 0x0001),
        (0x8034, BGRA) => Packed::color(2, 0x003E, 0x07C0, 0xF800, 0x0001),
        (0x8366, RGBA) => Packed::color(2, 0x001F, 0x03E0, 0x7C00, 0x8000),
        (0x8366, BGRA) => Packed::color(2, 0x7C00, 0x03E0, 0x001F, 0x8000),
        (0x8368, RGBA) => Packed::color(4, 0x3FF, 0xF_FC00, 0x3FF0_0000, 0xC000_0000),
        (0x8368, BGRA) => Packed::color(4, 0x3FF0_0000, 0xF_FC00, 0x3FF, 0xC000_0000),
        _ => return None,
    };
    Some(Texels::Packed(packed))
}

/// KTX1 里按 `glFormat` 排的几个通道的浮点像素有几个通道（亮度与红色当一个通道）。
fn gl_float_channels(format: u32) -> Option<usize> {
    match format {
        0x1903 | 0x1909 => Some(1),
        0x8227 => Some(2),
        0x1907 => Some(3),
        0x1908 => Some(4),
        _ => None,
    }
}

/// KTX1 里没压缩的像素（`glType` 不为 0）：按 `glFormat` 与 `glType` 定内存布局，`glInternalFormat` 只管 sRGB 之类的语义，用不着。
fn gl_plain(format: u32, ty: u32) -> Option<Texels> {
    match ty {
        // UNSIGNED_BYTE、UNSIGNED_SHORT
        0x1401 => gl_channels(format, 1),
        0x1403 => gl_channels(format, 2),
        // HALF_FLOAT、HALF_FLOAT_OES、FLOAT
        0x140B | 0x8D61 => gl_float_channels(format).map(|channels| Texels::Float {
            half: true,
            channels,
        }),
        0x1406 => gl_float_channels(format).map(|channels| Texels::Float {
            half: false,
            channels,
        }),
        // UNSIGNED_INT_10F_11F_11F_REV、UNSIGNED_INT_5_9_9_9_REV（都配 RGB）
        0x8C3B if format == 0x1907 => Some(Texels::Shared(Shared::B10G11R11)),
        0x8C3E if format == 0x1907 => Some(Texels::Shared(Shared::E5B9G9R9)),
        _ => gl_packed(format, ty),
    }
}

/// KTX1 的格式：`glInternalFormat`、`glFormat`、`glType`。
pub(super) fn from_gl(internal: u32, format: u32, ty: u32) -> Result<Texels, String> {
    if ty == 0 {
        return gl_compressed(internal);
    }
    gl_plain(format, ty).ok_or_else(|| {
        why(&tr_fmt!(
            "像素类型 0x{ty}（glFormat 0x{format}）不认识或还画不了",
            ty = format!("{:X}", ty),
            format = format!("{:X}", format)
        ))
    })
}

/// KTX2 的格式：`vkFormat`（不为 0）。
pub(super) fn from_vk(code: u32) -> Result<Texels, String> {
    match code {
        131 | 132 => bc1_rgb(),
        133 | 134 => bc(Bc::Bc1),
        135 | 136 => bc(Bc::Bc2),
        137 | 138 => bc(Bc::Bc3),
        139 => bc(Bc::Bc4),
        140 => bc(Bc::SnormBc4),
        141 => bc(Bc::Bc5),
        142 => bc(Bc::SnormBc5),
        143 => Ok(Texels::Bc6h { signed: false }),
        144 => Ok(Texels::Bc6h { signed: true }),
        145 | 146 => bc(Bc::Bc7),
        147 | 148 => etc(Etc::Rgb),
        149 | 150 => etc(Etc::Rgba1),
        151 | 152 => etc(Etc::Rgba8),
        153 => etc(Etc::R11 { signed: false }),
        154 => etc(Etc::R11 { signed: true }),
        155 => etc(Etc::Rg11 { signed: false }),
        156 => etc(Etc::Rg11 { signed: true }),
        // ASTC LDR：每种块大小两个枚举（UNORM、SRGB）
        157..=184 => astc((code - 157) / 2),
        1_000_066_000..=1_000_066_013 => unsupported(ASTC_HDR.tr()),
        // PVRTC：第一代的 2 位与 4 位（UNORM 与 SRGB 各一）；第二代不支持
        1_000_054_000 | 1_000_054_004 => pvrtc(true, false),
        1_000_054_001 | 1_000_054_005 => pvrtc(false, false),
        1_000_054_002 | 1_000_054_003 | 1_000_054_006 | 1_000_054_007 => unsupported(PVRTC2.tr()),
        // 挤在 16 位里的：Vulkan 的名字里排第一的通道在最高位
        2 => pixels(2, 0xF000, 0x0F00, 0x00F0, 0x000F),
        3 => pixels(2, 0x00F0, 0x0F00, 0xF000, 0x000F),
        4 => pixels(2, 0xF800, 0x07E0, 0x001F, 0),
        5 => pixels(2, 0x001F, 0x07E0, 0xF800, 0),
        6 => pixels(2, 0xF800, 0x07C0, 0x003E, 0x0001),
        7 => pixels(2, 0x003E, 0x07C0, 0xF800, 0x0001),
        8 => pixels(2, 0x7C00, 0x03E0, 0x001F, 0x8000),
        // 每通道 8 位（归一化、sRGB）
        9 | 15 => gray(1, 0xFF),
        16 | 22 => pixels(2, 0xFF, 0xFF00, 0, 0),
        23 | 29 => pixels(3, 0xFF, 0xFF00, 0xFF_0000, 0),
        30 | 36 => pixels(3, 0xFF_0000, 0xFF00, 0xFF, 0),
        37 | 43 | 51 | 57 => pixels(4, 0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000),
        44 | 50 => pixels(4, 0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000),
        // 10 位的颜色加 2 位的透明度
        58 => pixels(4, 0x3FF0_0000, 0xF_FC00, 0x3FF, 0xC000_0000),
        64 => pixels(4, 0x3FF, 0xF_FC00, 0x3FF0_0000, 0xC000_0000),
        // 每通道 16 位（归一化）
        70 => gray(2, 0xFFFF),
        77 => pixels(4, 0xFFFF, 0xFFFF_0000, 0, 0),
        84 => pixels(6, 0xFFFF, 0xFFFF_0000, 0xFFFF_0000_0000, 0),
        91 => pixels(
            8,
            0xFFFF,
            0xFFFF_0000,
            0xFFFF_0000_0000,
            0xFFFF_0000_0000_0000,
        ),
        // 浮点
        76 => floats(true, 1),
        83 => floats(true, 2),
        90 => floats(true, 3),
        97 => floats(true, 4),
        100 => floats(false, 1),
        103 => floats(false, 2),
        106 => floats(false, 3),
        109 => floats(false, 4),
        122 => Ok(Texels::Shared(Shared::B10G11R11)),
        123 => Ok(Texels::Shared(Shared::E5B9G9R9)),
        // 其余的整数格式：有符号归一化、不归一化（缩放）、纯整数，都没有统一的看法
        1..=123 => unsupported(&tr_fmt!(
            "VkFormat {code}（有符号、整数或缩放型的像素）没有可以直接看的样子",
            code = code
        )),
        _ => unsupported(&tr_fmt!("VkFormat {code} 不认识", code = code)),
    }
}

/// 每行补齐到 `align` 的倍数之后的行距。
fn stride(row: usize, align: usize) -> usize {
    row.next_multiple_of(align)
}

impl Texels {
    /// 这个尺寸的图这种格式解不解得了（PVRTC 的字按 Morton 序排，边长要是 2 的幂；别的格式什么尺寸都行）。
    pub(super) fn check(self, w: usize, h: usize) -> Result<(), String> {
        match self {
            Texels::Pvrtc { two_bpp, .. } => pvrtc::check(w, h, two_bpp),
            Texels::Bc { .. }
            | Texels::Bc6h { .. }
            | Texels::Etc(_)
            | Texels::Astc { .. }
            | Texels::Packed(_)
            | Texels::Float { .. }
            | Texels::Shared(_) => Ok(()),
        }
    }

    /// 第一张图的数据至少要这么多字节；`align` 是未压缩像素每行补齐到几字节的倍数（KTX1 是 4，KTX2 不补）。
    pub(super) fn image_bytes(self, w: usize, h: usize, align: usize) -> usize {
        let blocks = |bw: usize, bh: usize, bytes: usize| w.div_ceil(bw) * h.div_ceil(bh) * bytes;
        let rows = |row: usize| stride(row, align) * (h - 1) + row;
        match self {
            Texels::Bc { kind, .. } => blocks(4, 4, kind.bytes()),
            Texels::Bc6h { .. } => blocks(4, 4, 16),
            Texels::Etc(kind) => blocks(4, 4, kind.bytes()),
            Texels::Astc { block: (bw, bh) } => blocks(bw, bh, 16),
            Texels::Pvrtc { two_bpp, .. } => pvrtc::data_len(w, h, two_bpp),
            Texels::Packed(packed) => rows(w * packed.bytes),
            Texels::Float { half, channels } => rows(w * channels * if half { 2 } else { 4 }),
            Texels::Shared(_) => rows(w * 4),
        }
    }

    /// 把第一张图解成位图；数据不够就是 `None`。`premultiplied`：颜色已经乘过透明度。
    /// 第二个值说明亮度范围是否被压缩过（只有浮点的格式会）。
    pub(super) fn bitmap(
        self,
        w: usize,
        h: usize,
        align: usize,
        premultiplied: bool,
        body: &[u8],
    ) -> Option<(Bitmap, bool)> {
        let from_rgba = |rgba: Vec<u8>| {
            if premultiplied {
                Bitmap::from_premul_rgba8(w, h, &rgba)
            } else {
                Bitmap::from_rgba8(w, h, &rgba)
            }
        };
        match self {
            Texels::Bc { kind, opaque } => {
                let mut rgba = block_rgba(kind, w, h, body)?;
                if opaque {
                    rgba.chunks_exact_mut(4).for_each(|px| px[3] = 255);
                }
                Some((from_rgba(rgba), false))
            }
            Texels::Bc6h { signed } => bc6h_bitmap(w, h, body, signed),
            Texels::Etc(kind) => Some((from_rgba(kind.rgba(w, h, body)?), false)),
            Texels::Astc { block } => Some((from_rgba(astc_rgba(w, h, block, body)?), false)),
            Texels::Pvrtc { two_bpp, opaque } => {
                let mut rgba = pvrtc::rgba(w, h, two_bpp, body)?;
                if opaque {
                    rgba.chunks_exact_mut(4).for_each(|px| px[3] = 255);
                }
                Some((from_rgba(rgba), false))
            }
            Texels::Packed(packed) => {
                let rgba = packed_rgba(packed, w, h, stride(w * packed.bytes, align), body)?;
                Some((from_rgba(rgba), false))
            }
            Texels::Float {
                half: is_half,
                channels,
            } => {
                let size = if is_half { 2 } else { 4 };
                let row = stride(w * channels * size, align);
                let body = body.get(..row * (h - 1) + w * channels * size)?;
                let sample = |x: usize, y: usize, c: usize| {
                    let at = y * row + (x * channels + c) * size;
                    if is_half {
                        half(u16::from_le_bytes([body[at], body[at + 1]]))
                    } else {
                        f32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]])
                    }
                };
                Some(float_bitmap(w, h, channels == 4, |x, y| match channels {
                    1 => [sample(x, y, 0), sample(x, y, 0), sample(x, y, 0), 1.0],
                    2 => [sample(x, y, 0), sample(x, y, 1), 0.0, 1.0],
                    3 => [sample(x, y, 0), sample(x, y, 1), sample(x, y, 2), 1.0],
                    _ => [
                        sample(x, y, 0),
                        sample(x, y, 1),
                        sample(x, y, 2),
                        sample(x, y, 3),
                    ],
                }))
            }
            Texels::Shared(kind) => {
                let row = stride(w * 4, align);
                let body = body.get(..row * (h - 1) + w * 4)?;
                Some(float_bitmap(w, h, false, |x, y| {
                    let at = y * row + x * 4;
                    let v =
                        u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
                    let [r, g, b] = kind.rgb(v);
                    [r, g, b, 1.0]
                }))
            }
        }
    }
}

impl Shared {
    /// 一个 32 位的值里的三个通道（线性光）。
    fn rgb(self, v: u32) -> [f32; 3] {
        match self {
            Shared::B10G11R11 => [
                small_float(v & 0x7FF, 6),
                small_float(v >> 11 & 0x7FF, 6),
                small_float(v >> 22, 5),
            ],
            Shared::E5B9G9R9 => {
                // 尾数是 9 位的整数，值 = 尾数 × 2^(指数 − 偏置 15 − 尾数位数 9)
                let scale = ((v >> 27) as f32 - 24.0).exp2();
                [
                    (v & 0x1FF) as f32 * scale,
                    (v >> 9 & 0x1FF) as f32 * scale,
                    (v >> 18 & 0x1FF) as f32 * scale,
                ]
            }
        }
    }
}

/// 无符号的小浮点：5 位指数（偏置 15）加 `mantissa` 位尾数，没有符号位。
fn small_float(bits: u32, mantissa: u32) -> f32 {
    let (exp, frac) = (bits >> mantissa, bits & ((1 << mantissa) - 1));
    let unit = (1 << mantissa) as f32;
    match exp {
        // 非规格数：frac / 2^尾数位数 × 2⁻¹⁴
        0 => frac as f32 / unit * (-14f32).exp2(),
        31 if frac == 0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + frac as f32 / unit) * (e as f32 - 15.0).exp2(),
    }
}

/// ASTC 的整张图，摆成直通透明度的 RGBA8；数据不够就是 `None`。
/// 块里有非法编码时库给的是洋红色（错误色），照样画出来。
fn astc_rgba(w: usize, h: usize, (bw, bh): (usize, usize), body: &[u8]) -> Option<Vec<u8>> {
    let (cols, rows) = (w.div_ceil(bw), h.div_ceil(bh));
    let blocks = body.get(..cols * rows * 16)?;
    let footprint = Footprint::new(bw as u32, bh as u32);
    let mut rgba = vec![0; w * h * 4];
    for (n, block) in blocks.chunks_exact(16).enumerate() {
        let (x0, y0) = (n % cols * bw, n / cols * bh);
        let block: &[u8; 16] = block.try_into().ok()?;
        astc_decode_block(block, footprint, |x, y, texel| {
            let (x, y) = (x0 + x as usize, y0 + y as usize);
            if x < w && y < h {
                rgba[(y * w + x) * 4..][..4].copy_from_slice(&texel);
            }
        });
    }
    Some(rgba)
}
