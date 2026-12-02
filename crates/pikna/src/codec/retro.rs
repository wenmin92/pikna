//! 老式位图格式：PCX、DCX、SGI、Sun Raster、XBM、XPM、WBMP，以及 XWD、TIM、MSP、MacPaint、Amiga 的 IFF、Mac 的 PICT、柯达的 Photo CD、Autodesk 的 FLI 与 FLC 动画、Quake II 的 WAL 贴图。
//!
//! 都是自写的解码，没有额外依赖（PICT 里嵌的 QuickTime JPEG 与 PNG 借用本程序已有的解码器）。
//! 这些格式今天已经很少见，各自只做常见的变体：
//! PCX 的 1/2/4/8 位、多色面与 256 色调色板；DCX（多页的 PCX，见 [`dcx`]）；SGI 的 8/16 位、原始与 RLE 存储；
//! Sun Raster 的 1/8/24/32 位（含调色板与 RLE）；XBM；XPM（只认 XPM3，颜色名只认常见的几个）；
//! WBMP 的 0 型（黑白）；X 的截图 XWD（见 [`xwd`]）；PlayStation 的贴图 TIM（见 [`tim`]）；
//! Windows 1.x 与 2.x 的 MSP（见 [`msp`]）；经典 Mac 的 MacPaint（见 [`macpaint`]）；
//! Amiga 的 IFF 图像，含 HAM 与 EHB（见 [`ilbm`]）；经典 Mac 的 PICT，只画里面的位图（见 [`pict`]）；
//! 柯达的 Photo CD，最大的一份 3072×2048（见 [`pcd`]）；Autodesk Animator 的 FLI 与 Animator Pro 的 FLC 动画，每帧一整幅（见 [`flic`]）；
//! Quake II 的 WAL 贴图，调色板不在文件里，要到旁边找 Quake II 的 colormap.pcx（见 [`wal`]）。

mod dcx;
mod flic;
mod ilbm;
mod macpaint;
mod msp;
mod pcd;
mod pict;
mod tim;
mod wal;
mod xwd;

use std::collections::HashMap;
use std::fmt::Display;

use pikna_raster::Bitmap;

use super::{check_size, Decoded, Error};

use crate::i18n::{tr, tr_fmt};
pub use dcx::{decode_page, page_count};
pub use wal::load as load_wal;
/// 模糊测试要直接拿一份调色板去解 WAL 的像素（按字节解码的通路找不到调色板，到不了那一步）。
#[cfg(test)]
pub(crate) use wal::{decode as decode_wal, Palette};

/// 认得的老式格式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Pcx,
    /// 多页的 PCX：[`decode`] 只交出第一页，别的页用 [`decode_page`] 要。
    Dcx,
    Sgi,
    Sun,
    Xbm,
    Xpm,
    Wbmp,
    Xwd,
    Tim,
    Msp,
    MacPaint,
    /// Amiga 的 IFF：ILBM、PBM，以及 ANIM 的第一帧。
    Ilbm,
    /// 经典 Mac 的 PICT：只画里面的位图（含 QuickTime 的 JPEG），矢量绘图指令不画。
    Pict,
    /// 柯达的 Photo CD：一个文件里有五份清晰度，取最大的一份。
    Pcd,
    /// Autodesk 的 FLI 与 FLC 动画（8 位调色板的差分压缩）：每一帧是一整幅画面。
    Flic,
    /// Quake II 的 WAL 贴图：调色板不在文件里。按路径打开才找得到旁边的 colormap.pcx（见 [`load_wal`]），只有字节时说明白缺什么。
    Wal,
}

/// 按文件头认格式。XBM、WBMP 与 MacPaint 没有可靠的魔数，要扩展名帮忙。
pub fn sniff(data: &[u8], ext: Option<&str>) -> Option<Format> {
    match data {
        // FLIC 的魔数在偏移 4 处，开头是文件长度；长度的几个字节碰巧会像 PCX 的开头，所以先认 FLIC（它的检查严得多）
        _ if flic::is_flic(data) => Some(Format::Flic),
        // 厂商标志 0x0A，版本 0/2/3/4/5，编码 0/1，每色面位数 1/2/4/8
        [0x0A, 0 | 2..=5, 0 | 1, 1 | 2 | 4 | 8, ..] if data.len() >= 128 => Some(Format::Pcx),
        // 魔数 474，存储方式 0/1，每样本字节数 1/2
        [0x01, 0xDA, 0 | 1, 1 | 2, ..] => Some(Format::Sgi),
        [0x59, 0xA6, 0x6A, 0x95, ..] => Some(Format::Sun),
        _ if data.starts_with(&dcx::MAGIC) => Some(Format::Dcx),
        _ if ilbm::is_iff(data) => Some(Format::Ilbm),
        _ if msp::is_msp(data) => Some(Format::Msp),
        _ if tim::is_tim(data) => Some(Format::Tim),
        _ if xwd::is_xwd(data) => Some(Format::Xwd),
        // WAL 没有魔数，要扩展名帮忙，再看头像不像
        _ if wal::is_wal(data, ext) => Some(Format::Wal),
        // Photo CD 的标记在第二个扇区开头（0x800 处）；同一个扩展名 .pcd 还有 PCL 的点云文本，那个开头是 `# .PCD`
        _ if pcd::is_pcd(data) => Some(Format::Pcd),
        // PICT 开头有 512 字节留给应用程序的头（常是全零），后面的版本指令也很有特点；第一版要扩展名帮忙
        _ if pict::is_pict(data, ext) => Some(Format::Pict),
        // 从 Mac 传出来的 MacPaint 文件前面常带着 MacBinary 头，里面写着文件类型 PNTG；
        // 没有这个头的光看内容认不出，要扩展名帮忙
        _ if macpaint::is_macbinary(data) => Some(Format::MacPaint),
        _ if matches!(ext, Some("mac" | "pntg")) && macpaint::plausible(data) => {
            Some(Format::MacPaint)
        }
        [0, 0, ..] if ext == Some("wbmp") => Some(Format::Wbmp),
        _ if data.starts_with(b"/* XPM */") => Some(Format::Xpm),
        // 常见写法：开头是 #define，或先有一段 /* 注释 */
        _ if ext == Some("xbm") && (data.starts_with(b"#define") || data.starts_with(b"/*")) => {
            Some(Format::Xbm)
        }
        _ => None,
    }
}

pub fn decode(data: &[u8], format: Format) -> Result<Decoded, Error> {
    match format {
        Format::Pcx => pcx(data),
        Format::Dcx => dcx::decode_page(data, 0),
        Format::Sgi => sgi(data),
        Format::Sun => sun(data),
        Format::Xbm => xbm(data),
        Format::Xpm => xpm(data),
        Format::Wbmp => wbmp(data),
        Format::Xwd => xwd::decode(data),
        Format::Tim => tim::decode(data),
        Format::Msp => msp::decode(data),
        Format::MacPaint => macpaint::decode(data),
        Format::Ilbm => ilbm::decode(data),
        Format::Pict => pict::decode(data),
        Format::Pcd => pcd::decode(data),
        Format::Flic => flic::decode(data),
        Format::Wal => wal::decode_alone(data),
    }
}

fn bad(name: &str, why: impl Display) -> Error {
    Error::Failed(format!("{name}: {why}"))
}

fn truncated(name: &str) -> Error {
    bad(name, tr("文件被截断"))
}

fn be16(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])))
}

fn be32(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
}

/// 把 RGBA（非预乘）像素装成位图交出去。
fn finish(name: &'static str, w: usize, h: usize, rgba: &[u8]) -> Decoded {
    Decoded::still(name, Bitmap::from_rgba8(w, h, rgba))
}

// ---------- PCX ----------

/// 把 PCX 的 RLE 流解到 `total` 字节：0xC0 以上的字节低 6 位是重复次数，后面跟被重复的字节。
fn pcx_unpack(data: &[u8], total: usize, rle: bool) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut at = 0;
    while raw.len() < total {
        let b = *data.get(at)?;
        at += 1;
        if rle && b >= 0xC0 {
            let run = usize::from(b & 0x3F);
            let v = *data.get(at)?;
            at += 1;
            raw.resize((raw.len() + run).min(total), v);
        } else {
            raw.push(b);
        }
    }
    Some(raw)
}

fn pcx(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "PCX";
    let head = data.get(..128).ok_or_else(|| truncated(NAME))?;
    let field = |at: usize| usize::from(u16::from_le_bytes([head[at], head[at + 1]]));
    let (bpp, planes, bpl) = (usize::from(head[3]), usize::from(head[65]), field(66));
    let (x0, y0, x1, y1) = (field(4), field(6), field(8), field(10));
    if x1 < x0 || y1 < y0 {
        return Err(bad(NAME, tr("图像尺寸不对")));
    }
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    check_size(w, h)?;
    // 8 位只有 1 个色面（调色板）、3 个（RGB）或 4 个（RGBA）；不满 8 位的最多 16 色
    let supported = match bpp {
        8 => matches!(planes, 1 | 3 | 4),
        1 | 2 | 4 => (1..=4).contains(&planes) && bpp * planes <= 4,
        _ => false,
    };
    if !supported {
        return Err(bad(
            NAME,
            tr_fmt!(
                "不支持 {bpp} 位 × {planes} 个色面",
                bpp = bpp,
                planes = planes
            ),
        ));
    }
    // 每个色面每行占的字节数（补成偶数），不会比一行像素所需的大太多
    let needed = (w * bpp).div_ceil(8);
    if bpl < needed || bpl > 2 * needed + 2 {
        return Err(bad(NAME, tr("每行的字节数不对")));
    }
    let row = planes * bpl;
    let raw = pcx_unpack(&data[128..], row * h, head[2] == 1).ok_or_else(|| truncated(NAME))?;

    // 256 色的调色板在文件末尾：一个 0x0C，后面 768 字节
    let palette = (bpp == 8 && planes == 1)
        .then(|| data.len().checked_sub(769))
        .flatten()
        .filter(|&at| at >= 128 && data[at] == 0x0C)
        .map(|at| &data[at + 1..]);
    // 单色图（1 位 1 个色面）的调色板常常没填（Pillow 写全 0），或填的是垃圾（Photoshop 写两个差一点的暗灰）：
    // 两个颜色几乎分不出来，就当没有，按约定 0 黑 1 白；分得出来才照它画（有的软件写成 [白, 黑]，1 是黑墨水）
    let contrast: u16 = head[16..19]
        .iter()
        .zip(&head[19..22])
        .map(|(a, b)| u16::from(a.abs_diff(*b)))
        .sum();
    let unset = bpp == 1 && planes == 1 && contrast < 96;
    let value = |line: &[u8], plane: usize, x: usize| {
        let bit = x * bpp;
        usize::from(line[plane * bpl + bit / 8] >> (8 - bpp - bit % 8)) & ((1 << bpp) - 1)
    };

    let mut rgba = Vec::with_capacity(w * h * 4);
    for line in raw.chunks_exact(row).take(h) {
        for x in 0..w {
            let px = match (bpp, planes) {
                (8, 1) => {
                    let i = value(line, 0, x);
                    match palette {
                        Some(p) => [p[i * 3], p[i * 3 + 1], p[i * 3 + 2], 255],
                        None => [i as u8, i as u8, i as u8, 255],
                    }
                }
                (8, _) => {
                    let alpha = if planes == 4 { value(line, 3, x) } else { 255 };
                    let c = |p| value(line, p, x) as u8;
                    [c(0), c(1), c(2), alpha as u8]
                }
                _ => {
                    let i: usize = (0..planes).map(|p| value(line, p, x) << (p * bpp)).sum();
                    if unset {
                        let v = 255 * i as u8;
                        [v, v, v, 255]
                    } else {
                        let at = 16 + i * 3;
                        [head[at], head[at + 1], head[at + 2], 255]
                    }
                }
            };
            rgba.extend(px);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}

// ---------- SGI ----------

/// 解一行 RLE：控制字的低 7 位是个数，0 结束；最高的 0x80 位置位表示后面是这么多个原样的样本，
/// 否则后面是一个样本，重复这么多次。16 位的样本取高字节。
fn sgi_row(data: &[u8], mut at: usize, wide: bool, out: &mut [u8]) -> Option<()> {
    let size = if wide { 2 } else { 1 };
    let mut n = 0;
    while n < out.len() {
        let control = if wide {
            be16(data, at)?
        } else {
            usize::from(*data.get(at)?)
        };
        at += size;
        let count = control & 0x7F;
        if count == 0 {
            break;
        }
        let take = count.min(out.len() - n);
        if control & 0x80 != 0 {
            for i in 0..take {
                out[n + i] = *data.get(at + i * size)?;
            }
            // 超出这一行的样本也要读过去（数据损坏时让下面的检查报错，而不是悄悄错位）
            data.get(at..at.checked_add(count * size)?)?;
            at += count * size;
        } else {
            out[n..n + take].fill(*data.get(at)?);
            at += size;
        }
        n += take;
    }
    Some(())
}

fn sgi(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "SGI";
    let head = data.get(..512).ok_or_else(|| truncated(NAME))?;
    let rle = match head[2] {
        0 => false,
        1 => true,
        _ => return Err(bad(NAME, tr("不认识的存储方式"))),
    };
    let wide = match head[3] {
        1 => false,
        2 => true,
        _ => return Err(bad(NAME, tr("不认识的样本位数"))),
    };
    let (dim, w, rows, depth) = (
        be16(head, 4).unwrap_or(0),
        be16(head, 6).unwrap_or(0),
        be16(head, 8).unwrap_or(0),
        be16(head, 10).unwrap_or(0),
    );
    let (h, z) = match dim {
        1 => (1, 1),
        2 => (rows, 1),
        _ => (rows, depth),
    };
    if w == 0 || h == 0 || !(1..=4).contains(&z) {
        return Err(bad(NAME, tr("图像尺寸或通道数不对")));
    }
    check_size(w, h)?;
    if be32(head, 104) != Some(0) {
        return Err(bad(NAME, tr("不支持带颜色表的图像")));
    }
    let size = if wide { 2 } else { 1 };
    // 每个通道一整幅，每幅从最下面一行开始存
    let mut planes = vec![0u8; w * h * z];
    for c in 0..z {
        for y in 0..h {
            let dst = &mut planes[(c * h + y) * w..][..w];
            if rle {
                let start = be32(data, 512 + 4 * (y + c * h)).ok_or_else(|| truncated(NAME))?;
                sgi_row(data, start, wide, dst).ok_or_else(|| truncated(NAME))?;
            } else {
                let at = 512 + (c * h + y) * w * size;
                let src = data.get(at..at + w * size).ok_or_else(|| truncated(NAME))?;
                for (d, s) in dst.iter_mut().zip(src.chunks_exact(size)) {
                    *d = s[0];
                }
            }
        }
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for top in 0..h {
        let y = h - 1 - top;
        for x in 0..w {
            let s = |c: usize| planes[(c * h + y) * w + x];
            rgba.extend(match z {
                1 => [s(0), s(0), s(0), 255],
                2 => [s(0), s(0), s(0), s(1)],
                3 => [s(0), s(1), s(2), 255],
                _ => [s(0), s(1), s(2), s(3)],
            });
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}

// ---------- Sun Raster ----------

/// Sun 的 RLE：0x80 是转义，后面 0 表示一个字面的 0x80，否则是“个数减一”再跟被重复的字节。
fn sun_unpack(data: &[u8], total: usize) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut at = 0;
    while raw.len() < total {
        let b = *data.get(at)?;
        at += 1;
        if b != 0x80 {
            raw.push(b);
            continue;
        }
        let n = usize::from(*data.get(at)?);
        at += 1;
        if n == 0 {
            raw.push(0x80);
        } else {
            let v = *data.get(at)?;
            at += 1;
            raw.resize((raw.len() + n + 1).min(total), v);
        }
    }
    Some(raw)
}

fn sun(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "Sun Raster";
    if data.len() < 32 {
        return Err(truncated(NAME));
    }
    let field = |i: usize| be32(data, 4 * i).unwrap_or(0);
    let (w, h, depth) = (field(1), field(2), field(3));
    let (kind, map_kind, map_len) = (field(5), field(6), field(7));
    if !matches!(depth, 1 | 8 | 24 | 32) || !matches!(kind, 0..=3) {
        return Err(bad(
            NAME,
            tr_fmt!(
                "不支持 {depth} 位、类型 {kind} 的图像",
                depth = depth,
                kind = kind
            ),
        ));
    }
    check_size(w, h)?;
    let map = data
        .get(32..32usize.saturating_add(map_len))
        .ok_or_else(|| truncated(NAME))?;
    // 调色板按 R、G、B 三段排列
    let n = if map_kind == 1 { map_len / 3 } else { 0 };
    let color = |i: usize| (i < n).then(|| [map[i], map[n + i], map[2 * n + i]]);
    let stride = (w * depth).div_ceil(16) * 2;
    let body = &data[32 + map_len..];
    let raw;
    let body = if kind == 2 {
        raw = sun_unpack(body, stride * h).ok_or_else(|| truncated(NAME))?;
        &raw[..]
    } else {
        body
    };
    let body = body.get(..stride * h).ok_or_else(|| truncated(NAME))?;
    // 32 位的第一个字节，多数写入者当填充（全是 0），新一些的工具拿来放透明度：
    // 有非 0 的值就当透明度用，全是 0 就当不透明
    let alpha = depth == 32 && body.chunks_exact(4).any(|p| p[0] != 0);

    let mut rgba = Vec::with_capacity(w * h * 4);
    for line in body.chunks_exact(stride) {
        for x in 0..w {
            let [r, g, b] = match depth {
                // 1 是黑
                1 => {
                    let bit = usize::from(line[x / 8] >> (7 - x % 8) & 1);
                    color(bit).unwrap_or([255 * (1 - bit) as u8; 3])
                }
                8 => color(usize::from(line[x])).unwrap_or([line[x]; 3]),
                _ => {
                    let p = &line[x * depth / 8..];
                    let (c0, c1, c2) = if depth == 24 {
                        (p[0], p[1], p[2])
                    } else {
                        (p[1], p[2], p[3])
                    };
                    // 类型 3 是 RGB 次序，其余是 BGR 次序
                    if kind == 3 {
                        [c0, c1, c2]
                    } else {
                        [c2, c1, c0]
                    }
                }
            };
            rgba.extend([r, g, b, if alpha { line[x * 4] } else { 255 }]);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}

// ---------- XBM ----------

fn xbm(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "XBM";
    let text = String::from_utf8_lossy(data);
    let (mut w, mut h) = (None, None);
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("#define") {
            continue;
        }
        let (Some(name), Some(Ok(value))) = (parts.next(), parts.next().map(str::parse::<usize>))
        else {
            continue;
        };
        if name.ends_with("_width") {
            w = Some(value);
        } else if name.ends_with("_height") {
            h = Some(value);
        }
    }
    let (Some(w), Some(h)) = (w, h) else {
        return Err(bad(NAME, tr("找不到宽度与高度")));
    };
    check_size(w, h)?;
    let open = text.find('{').ok_or_else(|| bad(NAME, tr("找不到数据")))?;
    let stride = w.div_ceil(8);
    let list = text[open + 1..].split('}').next().unwrap_or_default();
    let mut bytes = Vec::new();
    for token in list
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .take(stride * h)
    {
        let value = match token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
        {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => token.parse(),
        };
        // 另一种写法按 16 位的字来存，不支持
        let byte = value
            .ok()
            .and_then(|v| u8::try_from(v).ok())
            .ok_or_else(|| bad(NAME, tr_fmt!("看不懂的数据 {token}", token = token)))?;
        bytes.push(byte);
    }
    if bytes.len() < stride * h {
        return Err(truncated(NAME));
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for line in bytes.chunks_exact(stride) {
        for x in 0..w {
            // 低位在左，1 是黑
            let v = 255 * (1 - (line[x / 8] >> (x % 8) & 1));
            rgba.extend([v, v, v, 255]);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}

// ---------- XPM ----------

/// 常见的颜色名（X11 的值）。更多的名字不认，报错说明是哪一个。
const COLOR_NAMES: [(&str, [u8; 3]); 17] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("red", [255, 0, 0]),
    ("green", [0, 255, 0]),
    ("blue", [0, 0, 255]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("magenta", [255, 0, 255]),
    ("gray", [190, 190, 190]),
    ("grey", [190, 190, 190]),
    ("darkgray", [169, 169, 169]),
    ("darkgrey", [169, 169, 169]),
    ("lightgray", [211, 211, 211]),
    ("lightgrey", [211, 211, 211]),
    ("orange", [255, 165, 0]),
    ("brown", [165, 42, 42]),
    ("pink", [255, 192, 203]),
];

/// XPM 里一个颜色的写法：`None`（透明）、`#RGB` / `#RRGGBB` / `#RRRGGGBBB` / `#RRRRGGGGBBBB`、
/// 常见的名字、`grayNN`（亮度百分比）。
fn xpm_color(value: &str) -> Option<[u8; 4]> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("none") {
        return Some([0; 4]);
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.is_ascii() || hex.is_empty() || hex.len() % 3 != 0 || hex.len() > 12 {
            return None;
        }
        let n = hex.len() / 3;
        let channel = |i: usize| {
            let v = u32::from_str_radix(&hex[i * n..(i + 1) * n], 16).ok()?;
            u8::try_from(match n {
                1 => v * 17,
                2 => v,
                3 => v >> 4,
                _ => v >> 8,
            })
            .ok()
        };
        return Some([channel(0)?, channel(1)?, channel(2)?, 255]);
    }
    let name: String = value
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if let Some((_, [r, g, b])) = COLOR_NAMES.iter().find(|(n, _)| *n == name) {
        return Some([*r, *g, *b, 255]);
    }
    let percent: u32 = name
        .strip_prefix("gray")
        .or_else(|| name.strip_prefix("grey"))?
        .parse()
        .ok()
        .filter(|p| *p <= 100)?;
    let v = ((percent * 255 + 50) / 100) as u8;
    Some([v, v, v, 255])
}

/// 取出文件里所有用双引号括起来的字符串（跳过 `/* */` 注释）。
fn xpm_strings(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'"' {
            let start = i + 1;
            i = start;
            while i < data.len() && data[i] != b'"' {
                i += if data[i] == b'\\' { 2 } else { 1 };
            }
            out.push(&data[start..i.min(data.len())]);
            i += 1;
        } else if data[i] == b'/' && data.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < data.len() && !(data[i] == b'*' && data[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn xpm(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "XPM";
    let strings = xpm_strings(data);
    let header = strings
        .first()
        .and_then(|s| std::str::from_utf8(s).ok())
        .ok_or_else(|| bad(NAME, tr("找不到文件头")))?;
    let numbers: Vec<usize> = header
        .split_whitespace()
        .map_while(|t| t.parse().ok())
        .collect();
    let [w, h, count, cpp, ..] = numbers[..] else {
        return Err(bad(NAME, tr("文件头不对")));
    };
    if !(1..=4).contains(&cpp) || count == 0 || count > 1 << 20 {
        return Err(bad(NAME, tr("文件头不对")));
    }
    check_size(w, h)?;
    if strings.len() < 1 + count + h {
        return Err(truncated(NAME));
    }

    // 颜色表：每行是代号，后面一串“键 值”；优先用彩色（c），没有就退而求其次
    let mut colors: HashMap<&[u8], [u8; 4]> = HashMap::new();
    for line in &strings[1..=count] {
        let (key, rest) = line
            .split_at_checked(cpp)
            .ok_or_else(|| bad(NAME, tr("颜色定义太短")))?;
        let rest = String::from_utf8_lossy(rest);
        let mut chosen: Option<(usize, String)> = None;
        let mut current: Option<(usize, String)> = None;
        let rank = |k: &str| ["c", "g4", "g", "m", "s"].iter().position(|x| *x == k);
        for token in rest.split_whitespace() {
            match rank(token) {
                // 新的键：把上一对收起来
                Some(r) if current.as_ref().is_none_or(|(_, v)| !v.is_empty()) => {
                    if let Some(done) = current.take() {
                        if chosen.as_ref().is_none_or(|(best, _)| done.0 < *best) {
                            chosen = Some(done);
                        }
                    }
                    current = Some((r, String::new()));
                }
                _ => {
                    if let Some((_, value)) = current.as_mut() {
                        if !value.is_empty() {
                            value.push(' ');
                        }
                        value.push_str(token);
                    }
                }
            }
        }
        if let Some(done) = current.take() {
            if chosen.as_ref().is_none_or(|(best, _)| done.0 < *best) {
                chosen = Some(done);
            }
        }
        let (_, value) = chosen.ok_or_else(|| bad(NAME, tr("颜色定义里没有颜色")))?;
        let rgba = xpm_color(&value)
            .ok_or_else(|| bad(NAME, tr_fmt!("不认识的颜色 {value}", value = value)))?;
        colors.insert(key, rgba);
    }

    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in &strings[1 + count..1 + count + h] {
        if row.len() < w * cpp {
            return Err(truncated(NAME));
        }
        for key in row.chunks_exact(cpp).take(w) {
            rgba.extend(
                colors
                    .get(key)
                    .ok_or_else(|| bad(NAME, tr("像素用了没有定义的颜色代号")))?,
            );
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}

// ---------- WBMP ----------

/// WBMP 的多字节整数：每字节 7 位，最高位表示后面还有。
fn wbmp_int(data: &[u8], at: &mut usize) -> Option<usize> {
    let mut v = 0usize;
    for _ in 0..4 {
        let b = *data.get(*at)?;
        *at += 1;
        v = v << 7 | usize::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

fn wbmp(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "WBMP";
    let mut at = 0;
    let kind = wbmp_int(data, &mut at).ok_or_else(|| truncated(NAME))?;
    // 固定头：0 表示没有扩展头
    let fixed = data.get(at).ok_or_else(|| truncated(NAME))?;
    at += 1;
    if kind != 0 || *fixed != 0 {
        return Err(bad(NAME, tr("只支持 0 型（黑白）、没有扩展头的图像")));
    }
    let w = wbmp_int(data, &mut at).ok_or_else(|| truncated(NAME))?;
    let h = wbmp_int(data, &mut at).ok_or_else(|| truncated(NAME))?;
    check_size(w, h)?;
    let stride = w.div_ceil(8);
    let body = data
        .get(at..)
        .and_then(|d| d.get(..stride * h))
        .ok_or_else(|| truncated(NAME))?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for line in body.chunks_exact(stride) {
        for x in 0..w {
            // 高位在左，1 是白
            let v = 255 * (line[x / 8] >> (7 - x % 8) & 1);
            rgba.extend([v, v, v, 255]);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}

#[cfg(test)]
mod tests;
