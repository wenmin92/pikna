//! DDS（DirectDraw Surface，游戏与图形程序的贴图）：只取第一张图的最大那一级（mipmap 0）。
//!
//! 认得的像素格式：块压缩 BC1–BC5（DXT1–DXT5、ATI1、ATI2，含有符号的 BC4S、BC5S）、BC6H（HDR）与 BC7，
//! 按位掩码描述的整数像素（RGB、RGBA、灰度、灰度加透明、只有透明度，8 到 64 位），半精度与单精度浮点；
//! 新式的 DX10 扩展头里对应的 DXGI 格式也认。浮点与 BC6H 的亮度范围超出屏幕时要压缩后才能显示，并说明。
//! 立方体贴图、体积纹理与纹理数组只显示第一个面、第一层、第一张，并说明。
//!
//! 文件由魔数 `DDS `、124 字节的头、可选的 20 字节 DX10 头和像素数据组成，整数一律小端；
//! 头里的像素格式一项要么给 FourCC（压缩格式的代号），要么给位数与各颜色通道的位掩码。
//! 数据按“每张图依次排列它的各级 mipmap”存放，所以第一张图的第一级就在数据的最前面。

mod bc6h;
mod bc7;

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::{check_size, tonemap, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt};

const MAGIC: &[u8] = b"DDS ";
/// 魔数 + 头（124）。
const HEADER_END: usize = 128;
/// DX10 扩展头的长度。
const DX10_LEN: usize = 20;
/// 单边长度的上限（D3D 的贴图最大 16384，留一些余量）。
const MAX_EDGE: usize = 1 << 15;

/// 是 DDS 文件。
pub fn is_dds(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("DDS: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

/// 一个颜色通道在整数像素里的位置。
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Mask {
    shift: u32,
    /// 通道能取到的最大值（右移之后的掩码）；0 表示没有这个通道。
    max: u64,
}

impl Mask {
    fn new(mask: u64) -> Mask {
        if mask == 0 {
            return Mask::default();
        }
        let shift = mask.trailing_zeros();
        Mask {
            shift,
            max: mask >> shift,
        }
    }

    /// 取出通道值并放大到 0..=255；通道不存在时给 `absent`。
    fn get(self, pixel: u64, absent: u8) -> u8 {
        match self.max {
            0 => absent,
            255 => (pixel >> self.shift) as u8,
            max => ((((pixel >> self.shift) & max) * 255 + max / 2) / max) as u8,
        }
    }
}

/// 按位掩码描述的整数像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Packed {
    /// 每个像素占几个字节。
    pub(super) bytes: usize,
    r: Mask,
    g: Mask,
    b: Mask,
    a: Mask,
    /// `r` 是亮度：灰色。
    luminance: bool,
    /// 只有透明度：当作灰度显示。
    alpha_only: bool,
}

impl Packed {
    pub(super) fn color(bytes: usize, r: u64, g: u64, b: u64, a: u64) -> Packed {
        Packed {
            bytes,
            r: Mask::new(r),
            g: Mask::new(g),
            b: Mask::new(b),
            a: Mask::new(a),
            luminance: false,
            alpha_only: false,
        }
    }

    pub(super) fn gray(bytes: usize, v: u64, a: u64) -> Packed {
        Packed {
            luminance: true,
            ..Packed::color(bytes, v, 0, 0, a)
        }
    }

    pub(super) fn alpha(bytes: usize, a: u64) -> Packed {
        Packed {
            alpha_only: true,
            ..Packed::color(bytes, 0, 0, 0, a)
        }
    }

    fn rgba(&self, pixel: u64) -> [u8; 4] {
        let a = self.a.get(pixel, 255);
        if self.alpha_only {
            return [a, a, a, 255];
        }
        let r = self.r.get(pixel, 0);
        if self.luminance {
            return [r, r, r, a];
        }
        [r, self.g.get(pixel, 0), self.b.get(pixel, 0), a]
    }
}

/// 块压缩的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bc {
    /// DXT1：RGB，可有 1 位透明。
    Bc1,
    /// DXT2/3：RGB 加 4 位透明度。
    Bc2,
    /// DXT4/5：RGB 加插值的透明度。
    Bc3,
    /// ATI1：单通道。
    Bc4,
    /// ATI2：双通道（法线贴图）。
    Bc5,
    /// BC4S：有符号的单通道，−1 到 1 摆进 0 到 255（0 是中灰）。
    SnormBc4,
    /// BC5S：有符号的双通道（法线贴图）。
    SnormBc5,
    /// BPTC：8 种模式，高质量的 RGB 或 RGBA。
    Bc7,
}

impl Bc {
    /// 一块（4×4 像素）占几个字节。
    pub(super) fn bytes(self) -> usize {
        match self {
            Bc::Bc1 | Bc::Bc4 | Bc::SnormBc4 => 8,
            Bc::Bc2 | Bc::Bc3 | Bc::Bc5 | Bc::SnormBc5 | Bc::Bc7 => 16,
        }
    }

    /// 一块解出来的 16 个像素（按行排，RGBA，直通透明度）。
    pub(super) fn texels(self, block: &[u8]) -> [[u8; 4]; 16] {
        match self {
            Bc::Bc1 => bc1(block, true),
            Bc::Bc2 => {
                let mut texels = bc1(&block[8..], false);
                for (i, t) in texels.iter_mut().enumerate() {
                    t[3] = (block[i / 2] >> (4 * (i % 2)) & 15) * 17;
                }
                texels
            }
            Bc::Bc3 => {
                let mut texels = bc1(&block[8..], false);
                for (t, a) in texels.iter_mut().zip(channel(block)) {
                    t[3] = a;
                }
                texels
            }
            Bc::Bc4 => channel(block).map(|v| [v, v, v, 255]),
            Bc::Bc5 => {
                let (x, y) = (channel(block), channel(&block[8..]));
                std::array::from_fn(|i| [x[i], y[i], normal_z(x[i], y[i]), 255])
            }
            Bc::SnormBc4 => signed_channel(block).map(|v| [v, v, v, 255]),
            Bc::SnormBc5 => {
                let (x, y) = (signed_channel(block), signed_channel(&block[8..]));
                std::array::from_fn(|i| [x[i], y[i], normal_z(x[i], y[i]), 255])
            }
            Bc::Bc7 => bc7::texels(block),
        }
    }
}

/// 565 的颜色放大成 8 位（高位补到低位，满值恰好是 255）。
fn rgb565(v: u16) -> [u8; 3] {
    let (r, g, b) = ((v >> 11) & 31, (v >> 5) & 63, v & 31);
    [
        (r << 3 | r >> 2) as u8,
        (g << 2 | g >> 4) as u8,
        (b << 3 | b >> 2) as u8,
    ]
}

/// BC1 的颜色块（8 字节）：两个 565 端点与每像素 2 位的下标。
/// `c0 > c1` 时调色板是端点加两个三等分点；否则是端点、中点和一个全透明的黑色（只有 `punch` 时才有这个透明色，
/// BC2/BC3 的颜色块没有它，永远按四色处理）。
fn bc1(block: &[u8], punch: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (p, q) = (rgb565(c0), rgb565(c1));
    let mix = |wp: u16, wq: u16| {
        let f = |i: usize| ((wp * u16::from(p[i]) + wq * u16::from(q[i])) / (wp + wq)) as u8;
        [f(0), f(1), f(2), 255]
    };
    let palette = if c0 > c1 || !punch {
        [
            [p[0], p[1], p[2], 255],
            [q[0], q[1], q[2], 255],
            mix(2, 1),
            mix(1, 2),
        ]
    } else {
        [
            [p[0], p[1], p[2], 255],
            [q[0], q[1], q[2], 255],
            mix(1, 1),
            [0; 4],
        ]
    };
    let indices = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    std::array::from_fn(|i| palette[(indices >> (2 * i) & 3) as usize])
}

/// BC4 的单通道块（8 字节）：两个端点与每像素 3 位的下标。
/// `a0 > a1` 时是端点加六个七等分点；否则是端点加四个五等分点，再加 0 与 255。
fn channel(block: &[u8]) -> [u8; 16] {
    let (a0, a1) = (u32::from(block[0]), u32::from(block[1]));
    let table: [u32; 8] = if a0 > a1 {
        [
            a0,
            a1,
            (6 * a0 + a1) / 7,
            (5 * a0 + 2 * a1) / 7,
            (4 * a0 + 3 * a1) / 7,
            (3 * a0 + 4 * a1) / 7,
            (2 * a0 + 5 * a1) / 7,
            (a0 + 6 * a1) / 7,
        ]
    } else {
        [
            a0,
            a1,
            (4 * a0 + a1) / 5,
            (3 * a0 + 2 * a1) / 5,
            (2 * a0 + 3 * a1) / 5,
            (a0 + 4 * a1) / 5,
            0,
            255,
        ]
    };
    let bits = channel_indices(block);
    std::array::from_fn(|i| table[(bits >> (3 * i) & 7) as usize] as u8)
}

/// BC4 单通道块后 6 个字节里的 16 个 3 位下标（低位在前）。
fn channel_indices(block: &[u8]) -> u64 {
    let mut bits = 0u64;
    for (i, &b) in block[2..8].iter().enumerate() {
        bits |= u64::from(b) << (8 * i);
    }
    bits
}

/// BC4S 的单通道块：端点是有符号字节（−128 按 −127 算，即 −1），插值同 BC4，
/// 结果 −1 到 1 摆进 0 到 255（0 是中灰）。
fn signed_channel(block: &[u8]) -> [u8; 16] {
    let snorm = |b: u8| f32::from(i8::from_le_bytes([b]).max(-127)) / 127.0;
    let (a0, a1) = (snorm(block[0]), snorm(block[1]));
    let mix = |w0: f32, w1: f32| (w0 * a0 + w1 * a1) / (w0 + w1);
    let table: [f32; 8] = if a0 > a1 {
        [
            a0,
            a1,
            mix(6.0, 1.0),
            mix(5.0, 2.0),
            mix(4.0, 3.0),
            mix(3.0, 4.0),
            mix(2.0, 5.0),
            mix(1.0, 6.0),
        ]
    } else {
        [
            a0,
            a1,
            mix(4.0, 1.0),
            mix(3.0, 2.0),
            mix(2.0, 3.0),
            mix(1.0, 4.0),
            -1.0,
            1.0,
        ]
    };
    let bits = channel_indices(block);
    std::array::from_fn(|i| {
        let v = table[(bits >> (3 * i) & 7) as usize];
        ((v * 0.5 + 0.5) * 255.0 + 0.5) as u8
    })
}

/// 法线贴图只存了 x、y：z 由单位长度还原，再摆进 0..=255。
pub(super) fn normal_z(x: u8, y: u8) -> u8 {
    let (x, y) = (f32::from(x) / 127.5 - 1.0, f32::from(y) / 127.5 - 1.0);
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    ((z * 0.5 + 0.5) * 255.0 + 0.5) as u8
}

/// 半精度浮点 → f32。
pub(super) fn half(bits: u16) -> f32 {
    let (exp, frac) = (u32::from(bits >> 10 & 31), u32::from(bits & 0x3FF));
    let v = match exp {
        // 非规格数：frac × 2⁻²⁴，乘以 2 的幂是精确的
        0 => frac as f32 * (-24f32).exp2(),
        31 if frac == 0 => f32::INFINITY,
        31 => f32::NAN,
        // 规格数：指数从偏置 15 换成 127，尾数左移到 23 位里，直接拼出 f32 的位（比算 2 的幂快得多，高分辨率的 BC6H 与浮点图每像素要转好几次）
        e => f32::from_bits((e + 112) << 23 | frac << 13),
    };
    if bits >> 15 == 1 {
        -v
    } else {
        v
    }
}

/// 像素数据怎么解读。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Block {
        kind: Bc,
        /// 颜色已经乘过透明度（DXT2、DXT4，或 DX10 头里标明了）。
        premultiplied: bool,
    },
    Packed(Packed),
    /// BC6H：HDR 的块压缩，每块 16 字节、4×4 像素，只有 RGB。
    Bc6h {
        /// 有符号版本（`BC6H_SF16`）：亮度可以是负数。
        signed: bool,
    },
    Float {
        half: bool,
        channels: usize,
    },
}

fn plain(kind: Bc) -> Result<Format, Error> {
    Ok(Format::Block {
        kind,
        premultiplied: false,
    })
}

fn unsupported(what: impl Display) -> Error {
    bad(tr_fmt!("不支持的像素格式：{what}", what = what))
}

/// 老式头：FourCC 或位掩码。
fn legacy_format(
    pf_flags: u32,
    fourcc: [u8; 4],
    bits: u32,
    masks: [u32; 4],
) -> Result<Format, Error> {
    const ALPHAPIXELS: u32 = 0x1;
    const ALPHA: u32 = 0x2;
    const FOURCC: u32 = 0x4;
    const RGB: u32 = 0x40;
    const LUMINANCE: u32 = 0x2_0000;
    if pf_flags & FOURCC != 0 {
        let premultiplied = |kind| {
            Ok(Format::Block {
                kind,
                premultiplied: true,
            })
        };
        return match &fourcc {
            b"DXT1" => plain(Bc::Bc1),
            b"DXT2" => premultiplied(Bc::Bc2),
            b"DXT3" => plain(Bc::Bc2),
            b"DXT4" => premultiplied(Bc::Bc3),
            b"DXT5" => plain(Bc::Bc3),
            b"ATI1" | b"BC4U" => plain(Bc::Bc4),
            b"ATI2" | b"BC5U" => plain(Bc::Bc5),
            b"BC4S" => plain(Bc::SnormBc4),
            b"BC5S" => plain(Bc::SnormBc5),
            b"DX10" => Err(bad(tr("DX10 扩展头的位置不对"))),
            // 老式 D3DFMT 的数字代号
            _ => match u32::from_le_bytes(fourcc) {
                36 => Ok(Format::Packed(Packed::color(
                    8,
                    0xFFFF,
                    0xFFFF_0000,
                    0xFFFF_0000_0000,
                    0xFFFF_0000_0000_0000,
                ))),
                111 => Ok(Format::Float {
                    half: true,
                    channels: 1,
                }),
                112 => Ok(Format::Float {
                    half: true,
                    channels: 2,
                }),
                113 => Ok(Format::Float {
                    half: true,
                    channels: 4,
                }),
                114 => Ok(Format::Float {
                    half: false,
                    channels: 1,
                }),
                115 => Ok(Format::Float {
                    half: false,
                    channels: 2,
                }),
                116 => Ok(Format::Float {
                    half: false,
                    channels: 4,
                }),
                _ => Err(unsupported(format!(
                    "FourCC {}",
                    String::from_utf8_lossy(&fourcc).escape_default()
                ))),
            },
        };
    }
    if !(8..=64).contains(&bits) || !bits.is_multiple_of(8) {
        return Err(unsupported(tr_fmt!("{bits} 位的像素", bits = bits)));
    }
    let bytes = (bits / 8) as usize;
    let [r, g, b, a] = masks.map(u64::from);
    let a = if pf_flags & ALPHAPIXELS != 0 { a } else { 0 };
    if pf_flags & LUMINANCE != 0 {
        Ok(Format::Packed(Packed::gray(bytes, r, a)))
    } else if pf_flags & RGB != 0 {
        Ok(Format::Packed(Packed::color(bytes, r, g, b, a)))
    } else if pf_flags & ALPHA != 0 {
        Ok(Format::Packed(Packed::alpha(bytes, masks[3].into())))
    } else {
        Err(unsupported(tr_fmt!(
            "标志 {pf_flags}（YUV 等）",
            pf_flags = format!("{:#X}", pf_flags)
        )))
    }
}

/// DX10 头里的 DXGI 格式。无类型（TYPELESS）的整数与压缩格式按 UNORM 理解。
fn dxgi_format(code: u32) -> Result<Format, Error> {
    let color = |bytes, r, g, b, a| Ok(Format::Packed(Packed::color(bytes, r, g, b, a)));
    let float = |half, channels| Ok(Format::Float { half, channels });
    match code {
        // R32G32B32A32_FLOAT / R32G32B32_FLOAT / R32G32_FLOAT / R32_FLOAT
        2 => float(false, 4),
        6 => float(false, 3),
        16 => float(false, 2),
        41 => float(false, 1),
        // R16G16B16A16_FLOAT / R16G16_FLOAT / R16_FLOAT
        10 => float(true, 4),
        34 => float(true, 2),
        54 => float(true, 1),
        // R16G16B16A16_UNORM
        9 | 11 => color(
            8,
            0xFFFF,
            0xFFFF_0000,
            0xFFFF_0000_0000,
            0xFFFF_0000_0000_0000,
        ),
        // R16G16_UNORM / R16_UNORM
        33 | 35 => color(4, 0xFFFF, 0xFFFF_0000, 0, 0),
        53 | 56 => Ok(Format::Packed(Packed::gray(2, 0xFFFF, 0))),
        // R10G10B10A2_UNORM
        23 | 24 => color(4, 0x3FF, 0xF_FC00, 0x3FF0_0000, 0xC000_0000),
        // R8G8B8A8_UNORM / _SRGB
        27..=29 => color(4, 0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000),
        // R8G8_UNORM / R8_UNORM / A8_UNORM
        48 | 49 => color(2, 0xFF, 0xFF00, 0, 0),
        60 | 61 => Ok(Format::Packed(Packed::gray(1, 0xFF, 0))),
        65 => Ok(Format::Packed(Packed::alpha(1, 0xFF))),
        // B5G6R5_UNORM / B5G5R5A1_UNORM
        85 => color(2, 0xF800, 0x07E0, 0x001F, 0),
        86 => color(2, 0x7C00, 0x03E0, 0x001F, 0x8000),
        // B8G8R8A8_UNORM / B8G8R8X8_UNORM 及各自的 _SRGB
        87 | 90 | 91 => color(4, 0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000),
        88 | 92 | 93 => color(4, 0xFF_0000, 0xFF00, 0xFF, 0),
        // B4G4R4A4_UNORM
        115 => color(2, 0x0F00, 0x00F0, 0x000F, 0xF000),
        // BC1 / BC2 / BC3 / BC4 / BC5（81 与 84 是有符号的）、BC6H 与 BC7
        70..=72 => plain(Bc::Bc1),
        73..=75 => plain(Bc::Bc2),
        76..=78 => plain(Bc::Bc3),
        79 | 80 => plain(Bc::Bc4),
        81 => plain(Bc::SnormBc4),
        82 | 83 => plain(Bc::Bc5),
        84 => plain(Bc::SnormBc5),
        // BC6H_TYPELESS 与 BC6H_UF16 是无符号的，BC6H_SF16 有符号
        94 | 95 => Ok(Format::Bc6h { signed: false }),
        96 => Ok(Format::Bc6h { signed: true }),
        97..=99 => plain(Bc::Bc7),
        _ => Err(unsupported(tr_fmt!("DXGI 格式 {code}", code = code))),
    }
}
fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

// 下面几个把“一整张图”的几种像素排布摆成位图。DDS 与 KTX 的贴图共用：
// 两种容器装的是同一批 GPU 格式，只是文件头不一样。数据不够整张图时返回 `None`，
// 由调用方说“数据被截断”；多出来的数据不理会（后面通常是更小的 mipmap）。

/// 块压缩（BC1–BC5、BC7）的整张图，摆成直通透明度的 RGBA8。
pub(super) fn block_rgba(kind: Bc, w: usize, h: usize, body: &[u8]) -> Option<Vec<u8>> {
    quad_rgba(w, h, kind.bytes(), body, |block| kind.texels(block))
}

/// 每块 4×4 像素、`bytes` 字节的块压缩（BC 系列、ETC 系列）的整张图：`texels` 把一块解成 16 个像素（按行排），
/// 这里负责按块的顺序摆进整张图，边缘的块多出来的像素丢掉。
pub(super) fn quad_rgba(
    w: usize,
    h: usize,
    bytes: usize,
    body: &[u8],
    texels: impl Fn(&[u8]) -> [[u8; 4]; 16],
) -> Option<Vec<u8>> {
    let (cols, rows) = (w.div_ceil(4), h.div_ceil(4));
    let blocks = body.get(..cols * rows * bytes)?;
    let mut rgba = vec![0; w * h * 4];
    for (n, block) in blocks.chunks_exact(bytes).enumerate() {
        let (x0, y0) = (n % cols * 4, n / cols * 4);
        for (i, texel) in texels(block).iter().enumerate() {
            let (x, y) = (x0 + i % 4, y0 + i / 4);
            if x < w && y < h {
                rgba[(y * w + x) * 4..][..4].copy_from_slice(texel);
            }
        }
    }
    Some(rgba)
}

/// BC6H 的整张图。第二个值说明亮度范围是否被压缩过。
pub(super) fn bc6h_bitmap(w: usize, h: usize, body: &[u8], signed: bool) -> Option<(Bitmap, bool)> {
    let (cols, rows) = (w.div_ceil(4), h.div_ceil(4));
    let blocks = body.get(..cols * rows * 16)?;
    let (px, compressed) = bc6h::render(blocks, w, h, signed);
    Some((Bitmap::from_argb(w, h, px, true), compressed))
}

/// 按位掩码描述的整数像素的整张图，摆成直通透明度的 RGBA8。`stride` 是行距（字节），不小于一行；
/// 比一行大时，行末是补齐的字节。
pub(super) fn packed_rgba(
    packed: Packed,
    w: usize,
    h: usize,
    stride: usize,
    body: &[u8],
) -> Option<Vec<u8>> {
    let row = w * packed.bytes;
    let stride = stride.max(row);
    let body = body.get(..stride * (h - 1) + row)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for line in body.chunks(stride) {
        for px in line[..row].chunks_exact(packed.bytes) {
            let mut raw = [0; 8];
            raw[..packed.bytes].copy_from_slice(px);
            rgba.extend(packed.rgba(u64::from_le_bytes(raw)));
        }
    }
    Some(rgba)
}

/// 浮点像素的整张图：`pixel(x, y)` 给出线性光的 RGBA。RGB 压缩亮度范围后摆进 8 位；
/// `translucent` 时 A 不参与压缩，乘进颜色里。第二个值说明亮度范围是否被压缩过。
pub(super) fn float_bitmap(
    w: usize,
    h: usize,
    translucent: bool,
    pixel: impl Fn(usize, usize) -> [f32; 4],
) -> (Bitmap, bool) {
    let (mut px, compressed) = tonemap::render(w, h, |x, y| {
        let p = pixel(x, y);
        [p[0], p[1], p[2]]
    });
    if translucent {
        for (i, p) in px.iter_mut().enumerate() {
            let a = u32::from(tonemap::unit8(pixel(i % w, i / w)[3]));
            let c = |shift: u32| ((*p >> shift & 0xFF) * a + 127) / 255;
            *p = a << 24 | c(16) << 16 | c(8) << 8 | c(0);
        }
    }
    (Bitmap::from_argb(w, h, px, !translucent), compressed)
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if !is_dds(data) {
        return Err(Error::Unrecognized);
    }
    if data.len() < HEADER_END {
        return Err(truncated());
    }
    if u32_at(data, 4) != 124 || u32_at(data, 76) != 32 {
        return Err(bad(tr("文件头的大小不对")));
    }
    let flags = u32_at(data, 8);
    let (h, w) = (u32_at(data, 12) as usize, u32_at(data, 16) as usize);
    let pitch = u32_at(data, 20) as usize;
    let depth = u32_at(data, 24);
    let pf_flags = u32_at(data, 80);
    let fourcc = [data[84], data[85], data[86], data[87]];
    let masks = [92, 96, 100, 104].map(|at| u32_at(data, at));
    let caps2 = u32_at(data, 112);
    if !(1..=MAX_EDGE).contains(&w) || !(1..=MAX_EDGE).contains(&h) {
        return Err(bad(tr_fmt!("图像尺寸 {w}×{h} 不对", w = w, h = h)));
    }

    let mut notes = Vec::new();
    let (format, body_at) = if pf_flags & 0x4 != 0 && &fourcc == b"DX10" {
        if data.len() < HEADER_END + DX10_LEN {
            return Err(truncated());
        }
        let dxgi = u32_at(data, HEADER_END);
        let (misc, array_size, misc2) = (
            u32_at(data, HEADER_END + 8),
            u32_at(data, HEADER_END + 12),
            u32_at(data, HEADER_END + 16),
        );
        if misc & 4 != 0 {
            notes.push(tr("立方体贴图，只显示第一个面"));
        } else if array_size > 1 {
            notes.push(tr("纹理数组，只显示第一张"));
        }
        let mut format = dxgi_format(dxgi)?;
        // 透明度模式 2：预乘
        if let Format::Block { premultiplied, .. } = &mut format {
            *premultiplied = misc2 & 7 == 2;
        }
        (format, HEADER_END + DX10_LEN)
    } else {
        if caps2 & 0x200 != 0 {
            notes.push(tr("立方体贴图，只显示第一个面"));
        }
        (
            legacy_format(pf_flags, fourcc, u32_at(data, 88), masks)?,
            HEADER_END,
        )
    };
    if caps2 & 0x20_0000 != 0 && depth > 1 {
        notes.push(tr("体积纹理，只显示第一层"));
    }
    check_size(w, h)?;
    let body = &data[body_at..];

    let (bitmap, compressed) = match format {
        Format::Block {
            kind,
            premultiplied,
        } => {
            let rgba = block_rgba(kind, w, h, body).ok_or_else(truncated)?;
            let bmp = if premultiplied {
                Bitmap::from_premul_rgba8(w, h, &rgba)
            } else {
                Bitmap::from_rgba8(w, h, &rgba)
            };
            (bmp, false)
        }
        Format::Bc6h { signed } => bc6h_bitmap(w, h, body, signed).ok_or_else(truncated)?,
        Format::Packed(packed) => {
            let row = w * packed.bytes;
            // 头里给了行距就按它走（有的写入器把行补齐到 4 字节）
            let stride = if flags & 0x8 != 0 && pitch >= row {
                pitch
            } else {
                row
            };
            let rgba = packed_rgba(packed, w, h, stride, body).ok_or_else(truncated)?;
            (Bitmap::from_rgba8(w, h, &rgba), false)
        }
        Format::Float {
            half: is_half,
            channels,
        } => {
            let size = if is_half { 2 } else { 4 };
            let body = body.get(..w * h * channels * size).ok_or_else(truncated)?;
            let sample = |i: usize| {
                let at = i * size;
                if is_half {
                    half(u16::from_le_bytes([body[at], body[at + 1]]))
                } else {
                    f32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]])
                }
            };
            float_bitmap(w, h, channels == 4, |x, y| {
                let i = (y * w + x) * channels;
                match channels {
                    1 => [sample(i), sample(i), sample(i), 1.0],
                    2 => [sample(i), sample(i + 1), 0.0, 1.0],
                    3 => [sample(i), sample(i + 1), sample(i + 2), 1.0],
                    _ => [sample(i), sample(i + 1), sample(i + 2), sample(i + 3)],
                }
            })
        }
    };
    if compressed {
        notes.push(tonemap::COMPRESSED_NOTE.tr());
    }
    let mut decoded = Decoded::still("DDS", bitmap);
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::super::tonemap::srgb8;
    use super::*;

    const FOURCC: u32 = 0x4;
    const RGB: u32 = 0x40;
    const ALPHAPIXELS: u32 = 0x1;
    const ALPHA: u32 = 0x2;
    const LUMINANCE: u32 = 0x2_0000;

    /// 魔数加 124 字节的头。
    fn header(
        w: u32,
        h: u32,
        pf_flags: u32,
        fourcc: &[u8; 4],
        bits: u32,
        masks: [u32; 4],
    ) -> Vec<u8> {
        let mut v = b"DDS ".to_vec();
        v.extend(124u32.to_le_bytes());
        v.extend(0x1007u32.to_le_bytes()); // 标志：CAPS | HEIGHT | WIDTH | PIXELFORMAT
        v.extend(h.to_le_bytes());
        v.extend(w.to_le_bytes());
        v.extend(0u32.to_le_bytes()); // 行距 / 线性大小
        v.extend(1u32.to_le_bytes()); // 深度
        v.extend(1u32.to_le_bytes()); // mipmap 级数
        v.extend([0; 44]);
        v.extend(32u32.to_le_bytes());
        v.extend(pf_flags.to_le_bytes());
        v.extend(fourcc);
        v.extend(bits.to_le_bytes());
        for m in masks {
            v.extend(m.to_le_bytes());
        }
        v.extend(0x1000u32.to_le_bytes()); // caps：TEXTURE
        v.extend([0; 16]); // caps2..4、保留
        assert_eq!(v.len(), 128);
        v
    }

    fn compressed(w: u32, h: u32, code: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut f = header(w, h, FOURCC, code, 0, [0; 4]);
        f.extend(payload);
        f
    }

    fn dx10(
        w: u32,
        h: u32,
        dxgi: u32,
        misc: u32,
        array: u32,
        misc2: u32,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut f = header(w, h, FOURCC, b"DX10", 0, [0; 4]);
        for v in [dxgi, 3, misc, array, misc2] {
            f.extend(v.to_le_bytes());
        }
        f.extend(payload);
        f
    }

    fn decoded(data: &[u8]) -> Decoded {
        decode(data).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn message(data: &[u8]) -> String {
        match decode(data) {
            Err(Error::Failed(msg)) => msg,
            Err(Error::Unrecognized) => "Unrecognized".into(),
            Ok(_) => panic!("本该失败"),
        }
    }

    fn pixels(d: &Decoded) -> Vec<u32> {
        d.frames[0].bmp.px.clone()
    }

    /// 非预乘的 RGBA 像素 → 位图里的预乘 ARGB。
    fn argb(rgba: [u8; 4]) -> u32 {
        Bitmap::from_rgba8(1, 1, &rgba).px[0]
    }

    /// 一个 BC1 颜色块：两个端点，16 个像素的下标按 `index(i)` 取。
    fn bc1_block(c0: u16, c1: u16, index: impl Fn(usize) -> u32) -> Vec<u8> {
        let mut b = c0.to_le_bytes().to_vec();
        b.extend(c1.to_le_bytes());
        let indices: u32 = (0..16).map(|i| (index(i) & 3) << (2 * i)).sum();
        b.extend(indices.to_le_bytes());
        b
    }

    /// 一个 BC4 单通道块。
    fn bc4_block(a0: u8, a1: u8, index: impl Fn(usize) -> u64) -> Vec<u8> {
        let bits: u64 = (0..16).map(|i| (index(i) & 7) << (3 * i)).sum();
        let mut b = vec![a0, a1];
        b.extend(&bits.to_le_bytes()[..6]);
        b
    }

    const RED565: u16 = 0xF800;
    const BLUE565: u16 = 0x001F;

    #[test]
    fn bc1_four_colors_and_the_transparent_one() {
        // c0 > c1：端点加两个三等分点
        let f = compressed(4, 4, b"DXT1", &bc1_block(RED565, BLUE565, |i| i as u32 % 4));
        let d = decoded(&f);
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (4, 4));
        assert!(d.frames[0].bmp.opaque);
        let want = [[255, 0, 0], [0, 0, 255], [170, 0, 85], [85, 0, 170]]
            .map(|[r, g, b]| argb([r, g, b, 255]));
        assert_eq!(&pixels(&d)[..4], &want);
        assert_eq!(&pixels(&d)[12..], &want);

        // c0 <= c1：端点、中点和全透明
        let f = compressed(4, 4, b"DXT1", &bc1_block(BLUE565, RED565, |i| i as u32 % 4));
        let d = decoded(&f);
        assert!(!d.frames[0].bmp.opaque);
        assert_eq!(
            &pixels(&d)[..4],
            &[
                argb([0, 0, 255, 255]),
                argb([255, 0, 0, 255]),
                argb([127, 0, 127, 255]),
                0
            ]
        );
    }

    #[test]
    fn the_color_part_of_bc2_and_bc3_has_no_transparent_color() {
        // c0 < c1，下标 3：BC1 里是透明，BC2 / BC3 里是第二个三等分点 (170, 0, 85)
        let color = bc1_block(BLUE565, RED565, |_| 3);
        let mut bc2 = vec![0xFF; 8];
        bc2.extend(&color);
        let mut bc3 = bc4_block(255, 255, |_| 0);
        bc3.extend(&color);
        for (code, block) in [(b"DXT3", bc2), (b"DXT5", bc3)] {
            let d = decoded(&compressed(4, 4, code, &block));
            assert!(d.frames[0].bmp.opaque);
            assert!(
                pixels(&d).iter().all(|&p| p == argb([170, 0, 85, 255])),
                "{code:?}"
            );
        }
    }

    #[test]
    fn bc2_has_explicit_four_bit_alpha() {
        // 像素 i 的透明度是 i·17；颜色是纯红，预乘之后红色分量等于透明度
        let mut block: Vec<u8> = (0..8).map(|k| (2 * k) | (2 * k + 1) << 4).collect();
        block.extend(bc1_block(RED565, RED565, |_| 0));
        let d = decoded(&compressed(4, 4, b"DXT3", &block));
        for (i, p) in pixels(&d).into_iter().enumerate() {
            let a = (i * 17) as u32;
            assert_eq!(p, a << 24 | a << 16, "像素 {i}");
        }
    }

    #[test]
    fn bc3_alpha_interpolates_in_both_modes() {
        let red = bc1_block(RED565, RED565, |_| 0);
        for (a0, a1, table) in [
            // a0 > a1：端点加六个七等分点
            (255, 0, [255, 0, 218, 182, 145, 109, 72, 36]),
            // a0 <= a1：端点加四个五等分点，再加 0 与 255
            (0, 255, [0, 255, 51, 102, 153, 204, 0, 255]),
        ] {
            let mut block = bc4_block(a0, a1, |i| i as u64 % 8);
            block.extend(&red);
            let d = decoded(&compressed(4, 4, b"DXT5", &block));
            for (i, p) in pixels(&d).into_iter().enumerate() {
                assert_eq!(p >> 24, table[i % 8], "a0={a0} 像素 {i}");
            }
        }
    }

    #[test]
    fn premultiplied_variants_keep_their_colors() {
        // DXT4 的颜色已经乘过透明度：半透明的 (64, 0, 0) 就是 (64, 0, 0, 128)，而 DXT5 里要先乘
        let mut block = bc4_block(128, 128, |_| 0);
        block.extend(bc1_block(0x4000, 0x4000, |_| 0)); // 565 的 (66, 0, 0)
        let straight = pixels(&decoded(&compressed(4, 4, b"DXT5", &block)))[0];
        let premul = pixels(&decoded(&compressed(4, 4, b"DXT4", &block)))[0];
        assert_eq!(premul >> 16 & 0xFF, 66);
        assert!(straight >> 16 & 0xFF < 66);
    }

    #[test]
    fn bc4_is_gray_and_bc5_rebuilds_the_normal() {
        let d = decoded(&compressed(4, 4, b"ATI1", &bc4_block(200, 100, |_| 0)));
        assert!(pixels(&d).iter().all(|&p| p == argb([200, 200, 200, 255])));

        // x = y = 128 即 (+0.004, +0.004)：z 几乎是 1
        let mut block = bc4_block(128, 128, |_| 0);
        block.extend(bc4_block(128, 128, |_| 0));
        let d = decoded(&compressed(4, 4, b"ATI2", &block));
        assert!(pixels(&d).iter().all(|&p| p == argb([128, 128, 255, 255])));
        // x = 255、y = 127：长度已超过 1，z 取 0 → 128
        let mut block = bc4_block(255, 255, |_| 0);
        block.extend(bc4_block(127, 127, |_| 0));
        let d = decoded(&compressed(4, 4, b"BC5U", &block));
        assert_eq!(pixels(&d)[0], argb([255, 127, 128, 255]));
    }

    #[test]
    fn signed_bc4_and_bc5_map_minus_one_to_one_onto_the_byte_range() {
        let gray = |v: u8| argb([v, v, v, 255]);
        let check = |d: &Decoded, expect: [u8; 8]| {
            for (i, p) in pixels(d).iter().enumerate() {
                assert_eq!(*p, gray(expect[i % 8]), "像素 {i}");
            }
        };
        // 端点 +127（+1.0）与 −127（−1.0）：a0 > a1，八个值是端点加六个七等分点；下标依次是 0 到 7
        let ramp = bc4_block(127, 0x81, |i| i as u64 % 8);
        let d = decoded(&compressed(4, 4, b"BC4S", &ramp));
        check(&d, [255, 0, 219, 182, 146, 109, 73, 36]);
        // −128 与 −127 一样都是 −1.0
        let same = decoded(&compressed(
            4,
            4,
            b"BC4S",
            &bc4_block(127, 0x80, |i| i as u64 % 8),
        ));
        assert_eq!(pixels(&same), pixels(&d));
        // a0 <= a1：六个值（四个五等分点），下标 6、7 是 −1.0 与 +1.0
        let d = decoded(&dx10(
            4,
            4,
            81,
            0,
            1,
            0,
            &bc4_block(0x81, 127, |i| i as u64 % 8),
        ));
        check(&d, [0, 255, 51, 102, 153, 204, 0, 255]);
        // BC5S：全 0 是平坦的法线 (0, 0, 1)，摆进字节就是 (128, 128, 255)
        for d in [
            decoded(&compressed(4, 4, b"BC5S", &[0; 16])),
            decoded(&dx10(4, 4, 84, 0, 1, 0, &[0; 16])),
        ] {
            assert!(pixels(&d).iter().all(|&p| p == argb([128, 128, 255, 255])));
        }
        // x = +1、y = −1：长度已超过 1，z 取 0 → 128
        let mut block = bc4_block(127, 127, |_| 0);
        block.extend(bc4_block(0x81, 0x81, |_| 0));
        let d = decoded(&compressed(4, 4, b"BC5S", &block));
        assert_eq!(pixels(&d)[0], argb([255, 0, 128, 255]));
    }

    #[test]
    fn bc6h_blocks_are_decoded_and_tone_mapped() {
        // 模式 11（无符号）：第一个端点 (495, 0, 0) 恰好是半精度的 (1.0, 0, 0)，下标全 0，整块纯红；
        // 5×3 的图占两块，超出图像的像素丢掉。TYPELESS 与 UF16 都按无符号读
        let red = (0b00011 | 495u128 << 5).to_le_bytes();
        for dxgi in [94, 95] {
            let d = decoded(&dx10(5, 3, dxgi, 0, 1, 0, &[red, red].concat()));
            assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (5, 3));
            assert!(d.note.is_none(), "普通范围的图像不该被压缩");
            assert_eq!(pixels(&d), [argb([255, 0, 0, 255]); 15]);
        }
        // 满幅的白（65504）远超普通范围：压缩后显示，并说明
        let white = (0b00011 | 1023u128 << 5 | 1023 << 15 | 1023 << 25).to_le_bytes();
        let d = decoded(&dx10(4, 4, 95, 0, 1, 0, &white));
        assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
        // 有符号（SF16）的版本：保留的模式（低 5 位 10011）解成黑
        let mut reserved = [0xFF; 16];
        reserved[0] = 0b1111_0011;
        let d = decoded(&dx10(4, 4, 96, 0, 1, 0, &reserved));
        assert!(pixels(&d).iter().all(|&p| p == argb([0, 0, 0, 255])));
    }

    #[test]
    fn sizes_that_are_not_multiples_of_four_are_clipped() {
        // 5×3：两块，左边红、右边蓝，右边那块只有第一列在图里
        let mut data = bc1_block(RED565, RED565, |_| 0);
        data.extend(bc1_block(BLUE565, BLUE565, |_| 0));
        let d = decoded(&compressed(5, 3, b"DXT1", &data));
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (5, 3));
        let (red, blue) = (argb([255, 0, 0, 255]), argb([0, 0, 255, 255]));
        for row in pixels(&d).chunks(5) {
            assert_eq!(row, [red, red, red, red, blue]);
        }
    }

    /// 一个像素的整数格式：(标志, 位数, 四个掩码, 像素字节, 期望的非预乘 RGBA)。
    #[test]
    fn integer_formats_follow_their_masks() {
        type Case = (u32, u32, [u32; 4], &'static [u8], [u8; 4]);
        let cases: [Case; 9] = [
            // B8G8R8A8
            (
                RGB | ALPHAPIXELS,
                32,
                [0xFF0000, 0xFF00, 0xFF, 0xFF00_0000],
                &[0, 0, 255, 128],
                [255, 0, 0, 128],
            ),
            // X8R8G8B8：有 Alpha 掩码但没有 ALPHAPIXELS 标志，透明度不算数
            (
                RGB,
                32,
                [0xFF0000, 0xFF00, 0xFF, 0xFF00_0000],
                &[10, 20, 30, 77],
                [30, 20, 10, 255],
            ),
            // R8G8B8
            (
                RGB,
                24,
                [0xFF0000, 0xFF00, 0xFF, 0],
                &[1, 2, 3],
                [3, 2, 1, 255],
            ),
            // R5G6B5
            (
                RGB,
                16,
                [0xF800, 0x07E0, 0x001F, 0],
                &[0x1F, 0xF8],
                [255, 0, 255, 255],
            ),
            // A4R4G4B4
            (
                RGB | ALPHAPIXELS,
                16,
                [0x0F00, 0x00F0, 0x000F, 0xF000],
                &[0x00, 0x8F],
                [255, 0, 0, 136],
            ),
            // L8
            (LUMINANCE, 8, [0xFF, 0, 0, 0], &[77], [77, 77, 77, 255]),
            // L8A8
            (
                LUMINANCE | ALPHAPIXELS,
                16,
                [0x00FF, 0, 0, 0xFF00],
                &[100, 200],
                [100, 100, 100, 200],
            ),
            // A8：当作灰度看
            (ALPHA, 8, [0, 0, 0, 0xFF], &[150], [150, 150, 150, 255]),
            // 每个通道 5 位：满值 31 → 255，中间值按比例
            (
                RGB,
                16,
                [0x7C00, 0x03E0, 0x001F, 0],
                &[0x0F, 0x3C],
                [123, 0, 123, 255],
            ),
        ];
        for (flags, bits, masks, payload, want) in cases {
            let mut f = header(1, 1, flags, b"\0\0\0\0", bits, masks);
            f.extend(payload);
            assert_eq!(
                pixels(&decoded(&f)),
                [argb(want)],
                "标志 {flags:#X}，{bits} 位"
            );
        }
    }

    #[test]
    fn a_header_row_pitch_larger_than_the_row_is_honored() {
        // 2×2 的 24 位图，行距 8（每行补 2 字节），补的字节里放不同的值，不该被当成像素
        let mut f = header(2, 2, RGB, b"\0\0\0\0", 24, [0xFF0000, 0xFF00, 0xFF, 0]);
        f[8..12].copy_from_slice(&0x100Fu32.to_le_bytes()); // 标志里加上 PITCH
        f[20..24].copy_from_slice(&8u32.to_le_bytes());
        f.extend([1, 2, 3, 4, 5, 6, 0xEE, 0xEE, 7, 8, 9, 10, 11, 12]);
        assert_eq!(
            pixels(&decoded(&f)),
            [[3, 2, 1], [6, 5, 4], [9, 8, 7], [12, 11, 10]].map(|[r, g, b]| argb([r, g, b, 255]))
        );
    }

    #[test]
    fn typeless_formats_are_read_as_unorm() {
        let red = [argb([255, 0, 0, 255]); 16];
        for code in [70, 71, 72] {
            let f = dx10(4, 4, code, 0, 1, 0, &bc1_block(RED565, RED565, |_| 0));
            assert_eq!(pixels(&decoded(&f)), red, "DXGI {code}");
        }
        // R8G8B8A8_TYPELESS、B8G8R8A8_TYPELESS
        let f = dx10(1, 1, 27, 0, 1, 0, &[10, 20, 30, 255]);
        assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
        let f = dx10(1, 1, 90, 0, 1, 0, &[30, 20, 10, 255]);
        assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
    }

    #[test]
    fn ten_bit_colors_with_two_bit_alpha() {
        // R10G10B10A2_UNORM：红 1023、绿 0、蓝 512（→ 127.6，四舍五入为 128）、透明度 3（满）
        let v: u32 = 1023 | 512 << 20 | 3 << 30;
        let f = dx10(1, 1, 24, 0, 1, 0, &v.to_le_bytes());
        assert_eq!(pixels(&decoded(&f)), [argb([255, 0, 128, 255])]);
        // 透明度 1（1/3）
        let v: u32 = 1023 | 1 << 30;
        let f = dx10(1, 1, 24, 0, 1, 0, &v.to_le_bytes());
        assert_eq!(pixels(&decoded(&f)), [argb([255, 0, 0, 85])]);
    }
    #[test]
    fn dx10_header_formats() {
        // R8G8B8A8_UNORM
        let f = dx10(1, 1, 28, 0, 1, 0, &[10, 20, 30, 255]);
        assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
        // B8G8R8A8_UNORM_SRGB
        let f = dx10(1, 1, 91, 0, 1, 0, &[30, 20, 10, 255]);
        assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
        // R8_UNORM
        let f = dx10(1, 1, 61, 0, 1, 0, &[99]);
        assert_eq!(pixels(&decoded(&f)), [argb([99, 99, 99, 255])]);
        // BC1_UNORM_SRGB，并且数据在 DX10 头之后
        let f = dx10(4, 4, 72, 0, 1, 0, &bc1_block(RED565, RED565, |_| 0));
        assert!(pixels(&decoded(&f))
            .iter()
            .all(|&p| p == argb([255, 0, 0, 255])));
        // BC5_UNORM
        let mut block = bc4_block(128, 128, |_| 0);
        block.extend(bc4_block(128, 128, |_| 0));
        let f = dx10(4, 4, 83, 0, 1, 0, &block);
        assert_eq!(pixels(&decoded(&f))[0], argb([128, 128, 255, 255]));
    }

    #[test]
    fn dx10_alpha_mode_and_multiple_surfaces() {
        let mut block = bc4_block(128, 128, |_| 0);
        block.extend(bc1_block(0x4000, 0x4000, |_| 0));
        let straight = pixels(&decoded(&dx10(4, 4, 77, 0, 1, 0, &block)))[0];
        // 透明度模式 2：颜色已经乘过透明度
        let premul = pixels(&decoded(&dx10(4, 4, 77, 0, 1, 2, &block)))[0];
        assert!(straight >> 16 & 0xFF < premul >> 16 & 0xFF);

        let array = decoded(&dx10(1, 1, 28, 0, 3, 0, &[1, 2, 3, 255, 4, 5, 6, 255]));
        assert_eq!(array.note.as_deref(), Some("纹理数组，只显示第一张"));
        assert_eq!(pixels(&array), [argb([1, 2, 3, 255])]);
        let cube = decoded(&dx10(1, 1, 28, 4, 6, 0, &[1, 2, 3, 255]));
        assert_eq!(cube.note.as_deref(), Some("立方体贴图，只显示第一个面"));
        assert!(decoded(&dx10(1, 1, 28, 0, 1, 0, &[1, 2, 3, 255]))
            .note
            .is_none());
    }

    #[test]
    fn legacy_cubemap_and_volume_notes() {
        let mut f = compressed(4, 4, b"DXT1", &bc1_block(RED565, RED565, |_| 0));
        f[112..116].copy_from_slice(&0x200u32.to_le_bytes());
        assert_eq!(
            decoded(&f).note.as_deref(),
            Some("立方体贴图，只显示第一个面")
        );
        f[112..116].copy_from_slice(&0x20_0000u32.to_le_bytes());
        f[24..28].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(decoded(&f).note.as_deref(), Some("体积纹理，只显示第一层"));
    }

    #[test]
    fn half_floats_convert_exactly() {
        assert_eq!(half(0x3C00), 1.0);
        assert_eq!(half(0xC000), -2.0);
        assert_eq!(half(0x3800), 0.5);
        assert_eq!(half(0x7BFF), 65504.0);
        assert_eq!(half(0x0001), (-24f32).exp2());
        assert_eq!(half(0x0400), (-14f32).exp2());
        assert_eq!(half(0x8000), 0.0);
        assert_eq!(half(0x7C00), f32::INFINITY);
        assert_eq!(half(0xFC00), f32::NEG_INFINITY);
        assert!(half(0x7E00).is_nan());
    }

    #[test]
    fn float_formats_are_encoded_and_alpha_is_kept() {
        // R16G16B16A16_FLOAT：(0.5, 0.5, 0.5, 1.0) 与 (0.25, 0, 0, 0.5)
        let mut data = Vec::new();
        for v in [0x3800u16, 0x3800, 0x3800, 0x3C00, 0x3400, 0, 0, 0x3800] {
            data.extend(v.to_le_bytes());
        }
        let d = decoded(&dx10(2, 1, 10, 0, 1, 0, &data));
        assert!(d.note.is_none());
        let half_red = (u32::from(srgb8(0.25)) * 128 + 127) / 255;
        let gray = srgb8(0.5);
        assert_eq!(
            pixels(&d),
            [argb([gray, gray, gray, 255]), 128 << 24 | half_red << 16]
        );
        assert!(!d.frames[0].bmp.opaque);

        // 老式代号 114：单通道 R32F，灰度；数值超出 1 时压缩并说明
        let mut data = Vec::new();
        for v in [0.01f32, 0.5, 2.0, 400.0] {
            data.extend(v.to_le_bytes());
        }
        let d = decoded(&compressed(4, 1, &114u32.to_le_bytes(), &data));
        assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
        let gray: Vec<u32> = pixels(&d).iter().map(|p| p & 0xFF).collect();
        assert!(gray.windows(2).all(|w| w[0] < w[1]), "{gray:?}");

        // R32G32B32_FLOAT（DXGI 6）：三个通道
        let mut data = Vec::new();
        for v in [1.0f32, 0.0, 0.5] {
            data.extend(v.to_le_bytes());
        }
        assert_eq!(
            pixels(&decoded(&dx10(1, 1, 6, 0, 1, 0, &data))),
            [argb([255, 0, srgb8(0.5), 255])]
        );
    }

    #[test]
    fn sixteen_bit_integer_channels() {
        // 老式代号 36：A16B16G16R16，每通道 16 位
        let mut data = Vec::new();
        for v in [0xFFFFu16, 0x8080, 0, 0xFFFF] {
            data.extend(v.to_le_bytes());
        }
        let d = decoded(&compressed(1, 1, &36u32.to_le_bytes(), &data));
        assert_eq!(pixels(&d), [argb([255, 128, 0, 255])]);
    }

    #[test]
    fn bc7_blocks_are_decoded() {
        // 模式 6：端点 0 = (100, 50, 25, 127) 加 p 位 1（→ 201, 101, 51, 255），端点 1 全 0；
        // 下标全 0，整块都是端点 0。
        let mut v: u128 = 1 << 6;
        let mut at = 7;
        for (value, bits) in [
            (100u128, 7),
            (0, 7),
            (50, 7),
            (0, 7),
            (25, 7),
            (0, 7),
            (127, 7),
            (0, 7),
            (1, 1),
            (0, 1),
        ] {
            v |= value << at;
            at += bits;
        }
        let d = decoded(&dx10(4, 4, 98, 0, 1, 0, &v.to_le_bytes()));
        assert_eq!(pixels(&d), [argb([201, 101, 51, 255]); 16]);
        // 第一个字节为 0 的块是保留模式，解成透明的黑
        let d = decoded(&dx10(4, 4, 99, 0, 1, 0, &[0; 16]));
        assert_eq!(pixels(&d), [0; 16]);
    }

    #[test]
    fn unsupported_and_broken_files_are_errors_not_panics() {
        // YUV、不认识的 FourCC 与 DXGI 格式：说明原因
        assert!(message(&compressed(4, 4, b"UYVY", &[0; 32])).contains("UYVY"));
        assert!(message(&dx10(4, 4, 999, 0, 1, 0, &[0; 16])).contains("999"));
        assert!(message(&header(1, 1, 0x200, b"\0\0\0\0", 16, [0; 4])).contains("YUV"));
        assert!(message(&header(1, 1, RGB, b"\0\0\0\0", 12, [0; 4])).contains("12 位"));
        // 头部、尺寸、数据不够
        assert!(message(b"DDS ").contains("截断"));
        let mut f = compressed(4, 4, b"DXT1", &[0; 8]);
        f[4] = 100;
        assert!(message(&f).contains("头的大小"));
        for (w, h) in [(0, 4), (4, 0), (1 << 20, 4)] {
            assert!(
                message(&compressed(w, h, b"DXT1", &[0; 8])).contains("尺寸"),
                "{w}×{h}"
            );
        }
        assert!(message(&compressed(8, 8, b"DXT1", &[0; 8])).contains("截断"));
        assert!(message(&dx10(2, 2, 28, 0, 1, 0, &[0; 15])).contains("截断"));
        assert!(message(&compressed(4, 4, b"DXT5", &[0; 8])).contains("截断"));
        assert!(message(&dx10(4, 4, 95, 0, 1, 0, &[0; 15])).contains("截断"));
        assert!(message(&compressed(4, 4, b"BC4S", &[0; 7])).contains("截断"));
        let mut f = compressed(4, 4, b"DX10", &[]);
        assert!(message(&f).contains("截断"), "DX10 头缺失");
        f.truncate(60);
        assert!(message(&f).contains("截断"));
        // 声称很大、数据却没有：在申请内存之前就被拒绝
        assert!(matches!(
            decode(&compressed(30000, 30000, b"DXT1", &[0; 8])),
            Err(Error::Failed(_))
        ));
        // 行距大得离谱：算出的数据量远超文件
        let mut f = header(2, 2, RGB, b"\0\0\0\0", 24, [0xFF0000, 0xFF00, 0xFF, 0]);
        f[8..12].copy_from_slice(&0x100Fu32.to_le_bytes());
        f[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        f.extend([0; 12]);
        assert!(message(&f).contains("截断"));
    }

    #[test]
    fn sniffing() {
        assert!(is_dds(b"DDS |"));
        assert!(!is_dds(b"DDS"));
        assert!(matches!(decode(b"nope"), Err(Error::Unrecognized)));
    }
}
