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
mod tests;
