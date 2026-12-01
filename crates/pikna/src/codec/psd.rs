//! PSD / PSB（Photoshop 文档）：只读文件末尾那张合并好的合成图，不碰图层。
//!
//! Photoshop 保存时默认带上“最大兼容”：把所有图层合成一遍，当成一张普通图像放在文件最后，
//! 让不懂图层的软件也能预览。没勾那个选项的文件里这张图不是真的（图像资源里的版本信息会说明），
//! 要看得由懂图层的软件重新合成，这里不做：退而求其次，显示图像资源里存的缩略图（长边一百多像素，
//! 信息条里说明），连缩略图也没有就说明原因。
//!
//! 文件由五段按顺序排列：文件头、颜色模式数据（索引色的调色板）、图像资源（ICC、EXIF、XMP、IPTC……）、
//! 图层与蒙版信息、图像数据；整数一律大端。PSB（“大型文档”）与 PSD 只差几个长度字段从 4 字节变成 8 字节，
//! 以及图像边长的上限从 3 万提到 30 万。图像数据按通道一张一张平面存放，压缩方式只认“原始”与
//! “PackBits 行压缩”（Photoshop 自己写合成图只用这两种；ZIP 只用在图层里）。
//!
//! 读法：按通道逐行取出，直接装进最终的像素数组，每个颜色通道占像素里一个字节的位置，
//! 最后一遍再换成预乘的 ARGB，所以不需要另外一份整幅的中间图。

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::{check_size, exif, jpeg, tonemap, Decoded, Error};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::meta::{iptc, Metadata, MAX_IPTC_BYTES, MAX_XMP_BYTES};

/// 图像边长的上限（PSB 的规定；PSD 其实只到 3 万，更大的由 `check_size` 按像素总数挡）。
const MAX_EDGE: usize = 300_000;
/// 通道数的上限（规范：1 到 56）。
const MAX_CHANNELS: usize = 56;
/// ICC 配置文件最多留多少字节：真实的配置文件几百 KB 封顶，别把畸形的资源块整块搬进内存。
const MAX_ICC_BYTES: usize = 8 << 20;

/// 图像资源的编号。
const RES_THUMBNAIL: u16 = 0x040C;
const RES_ICC: u16 = 0x040F;
const RES_TRANSPARENCY_INDEX: u16 = 0x0417;
const RES_VERSION_INFO: u16 = 0x0421;
const RES_EXIF: u16 = 0x0422;
const RES_XMP: u16 = 0x0424;

fn bad(why: impl Display) -> Error {
    Error::Failed(format!("PSD: {why}"))
}

fn truncated() -> Error {
    bad(tr("文件被截断"))
}

/// 顺着字节串往后读。
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self.0.split_at_checked(n).ok_or_else(truncated)?;
        self.0 = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| truncated())
    }

    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    /// 一个长度字段：PSD 里 4 字节，PSB 里有些是 8 字节。
    fn size(&mut self, wide: bool) -> Result<usize, Error> {
        let n = if wide {
            u64::from_be_bytes(self.array()?)
        } else {
            u64::from(self.u32()?)
        };
        usize::try_from(n).map_err(|_| truncated())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Bitmap,
    Gray,
    Indexed,
    Rgb,
    Cmyk,
    Multichannel,
    Duotone,
    Lab,
}

impl Mode {
    fn from_code(code: u16) -> Option<Mode> {
        Some(match code {
            0 => Mode::Bitmap,
            1 => Mode::Gray,
            2 => Mode::Indexed,
            3 => Mode::Rgb,
            4 => Mode::Cmyk,
            7 => Mode::Multichannel,
            8 => Mode::Duotone,
            9 => Mode::Lab,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Bitmap => tr("位图"),
            Mode::Gray => tr("灰度"),
            Mode::Indexed => tr("索引色"),
            Mode::Rgb => "RGB",
            Mode::Cmyk => "CMYK",
            Mode::Multichannel => tr("多通道"),
            Mode::Duotone => tr("双色调"),
            Mode::Lab => "Lab",
        }
    }

    /// 组成颜色的通道数（多通道与双色调只取第一个，当灰度看）。
    fn colors(self) -> usize {
        match self {
            Mode::Bitmap | Mode::Gray | Mode::Indexed | Mode::Multichannel | Mode::Duotone => 1,
            Mode::Rgb | Mode::Lab => 3,
            Mode::Cmyk => 4,
        }
    }

    /// 各颜色通道装进像素的哪一段（左移位数）。RGB 直接放在 ARGB 的位置上，省掉最后一道换位。
    fn shifts(self) -> [u32; 4] {
        match self {
            Mode::Rgb | Mode::Lab => [16, 8, 0, 0],
            Mode::Cmyk => [24, 16, 8, 0],
            Mode::Bitmap | Mode::Gray | Mode::Indexed | Mode::Multichannel | Mode::Duotone => {
                [0; 4]
            }
        }
    }
}

/// 每个通道样本的位数。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Depth {
    Bit,
    Byte,
    Word,
    Float,
}

impl Depth {
    fn bits(self) -> usize {
        match self {
            Depth::Bit => 1,
            Depth::Byte => 8,
            Depth::Word => 16,
            Depth::Float => 32,
        }
    }

    /// 这种颜色模式允许的位数：位图只有 1 位，索引色只有 8 位，浮点只给灰度与 RGB。
    fn of(bits: u16, mode: Mode) -> Option<Depth> {
        Some(match (mode, bits) {
            (Mode::Bitmap, 1) => Depth::Bit,
            (Mode::Bitmap, _) | (_, 1) => return None,
            (_, 8) => Depth::Byte,
            (Mode::Indexed, _) => return None,
            (_, 16) => Depth::Word,
            (Mode::Gray | Mode::Rgb, 32) => Depth::Float,
            _ => return None,
        })
    }
}

struct Header {
    /// PSB（长度字段加宽）。
    wide: bool,
    channels: usize,
    w: usize,
    h: usize,
    depth: Depth,
    mode: Mode,
}

fn header(r: &mut Reader) -> Result<Header, Error> {
    if r.take(4)? != b"8BPS" {
        return Err(Error::Unrecognized);
    }
    let wide = match r.u16()? {
        1 => false,
        2 => true,
        version => return Err(bad(tr_fmt!("不认识的版本 {version}", version = version))),
    };
    r.take(6)?; // 保留
    let channels = usize::from(r.u16()?);
    let h = r.u32()? as usize;
    let w = r.u32()? as usize;
    let (depth, mode) = (r.u16()?, r.u16()?);
    let mode = Mode::from_code(mode)
        .ok_or_else(|| bad(tr_fmt!("不支持的颜色模式 {mode}", mode = mode)))?;
    let depth = Depth::of(depth, mode).ok_or_else(|| {
        bad(tr_fmt!(
            "{mode}模式没有 {depth} 位的图像",
            mode = mode.name(),
            depth = depth
        ))
    })?;
    if !(1..=MAX_CHANNELS).contains(&channels) || channels < mode.colors() {
        return Err(bad(tr_fmt!("通道数 {channels} 不对", channels = channels)));
    }
    if !(1..=MAX_EDGE).contains(&w) || !(1..=MAX_EDGE).contains(&h) {
        return Err(bad(tr_fmt!("图像尺寸 {w}×{h} 不对", w = w, h = h)));
    }
    check_size(w, h)?;
    Ok(Header {
        wide,
        channels,
        w,
        h,
        depth,
        mode,
    })
}

/// 图像资源里用得上的部分。
struct Resources<'a> {
    meta: Metadata,
    /// 文件里有没有真的合成图（没勾“最大兼容”就没有）。没有版本信息的资源就当有。
    has_composite: bool,
    /// 索引色里被指定为透明的那个序号。
    transparent: Option<u8>,
    /// 缩略图（JPEG 数据）：没有合成图的时候，这是文件里唯一能直接看的图。
    thumbnail: Option<&'a [u8]>,
}

/// 缩略图资源里 JPEG 数据之前的头：格式、宽、高、每行字节数、总字节数、压缩后的字节数
/// （各 4 字节），位深与平面数（各 2 字节）。Photoshop 4 的老资源（0x0409）把红蓝排反了，早已没人用，不认。
const THUMBNAIL_HEADER: usize = 28;
/// 头里“格式”字段的值：1 是 JPEG，0 是原始的 RGB（不认）。
const THUMBNAIL_IS_JPEG: u32 = 1;

/// 缩略图资源（`RES_THUMBNAIL`）里的 JPEG 数据；格式不是 JPEG 或头不完整就是 `None`。
/// 头里的宽、高、字节数都不去信：交给 JPEG 解码器按数据本身读（末尾补的那个字节它不管）。
fn thumbnail_jpeg(data: &[u8]) -> Option<&[u8]> {
    let format = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
    (format == THUMBNAIL_IS_JPEG)
        .then(|| data.get(THUMBNAIL_HEADER..))
        .flatten()
}

fn resources(block: &[u8], mode: Mode) -> Resources<'_> {
    let mut out = Resources {
        meta: Metadata::default(),
        has_composite: true,
        transparent: None,
        thumbnail: None,
    };
    for (id, data) in iptc::photoshop_resources(block) {
        match id {
            // Lab 的像素是按 D50 的 Lab 值换算的，不该再套任何配置文件
            RES_ICC if mode != Mode::Lab && data.len() <= MAX_ICC_BYTES => {
                out.meta.icc = Some(data.to_vec());
            }
            // 版本号（4 字节）之后的一个字节
            RES_VERSION_INFO => out.has_composite = data.get(4) != Some(&0),
            RES_THUMBNAIL => out.thumbnail = thumbnail_jpeg(data),
            RES_TRANSPARENCY_INDEX => {
                out.transparent = data
                    .get(..2)
                    .and_then(|b| u8::try_from(u16::from_be_bytes([b[0], b[1]])).ok());
            }
            // 图像本身没有“方向”，EXIF 里的方向标签与像素对不上，所以同样改成 1
            RES_EXIF => out.meta.exif = exif::portable(data),
            RES_XMP if data.len() <= MAX_XMP_BYTES => out.meta.xmp = Some(data.to_vec()),
            id if id == iptc::PHOTOSHOP_IPTC && data.len() <= MAX_IPTC_BYTES => {
                out.meta.iptc = Some(data.to_vec());
            }
            _ => {}
        }
    }
    out
}

/// 合成图带不带透明度：图层信息开头的图层数是负数，就是说合成图的第一个额外通道是透明度；
/// 否则额外的通道只是选区、专色之类的，不是画面的一部分。
fn merged_has_alpha(layers: &[u8], wide: bool) -> bool {
    let mut r = Reader(layers);
    // 先是图层信息的长度，然后才是图层数
    matches!(r.size(wide), Ok(n) if n >= 2) && r.u16().is_ok_and(|count| (count as i16) < 0)
}

/// 索引色的调色板：256 个红、256 个绿、256 个蓝依次排开；缺的当黑色。
fn palette(data: &[u8]) -> [u32; 256] {
    let at = |i: usize| u32::from(data.get(i).copied().unwrap_or(0));
    std::array::from_fn(|i| 0xFF00_0000 | at(i) << 16 | at(256 + i) << 8 | at(512 + i))
}

/// 通道的行从哪里取。
struct Source<'a> {
    h: usize,
    packing: Packing<'a>,
}

enum Packing<'a> {
    /// 各通道的各行原样依次排开。
    Raw(&'a [u8]),
    /// 先是每个通道每一行压缩后的字节数（PSD 两字节，PSB 四字节），然后各行依次排开。
    Rle {
        counts: &'a [u8],
        wide: bool,
        rows: &'a [u8],
        /// 已经用掉的行数据字节数：我们读行的顺序与存放的顺序一致，不必另外算每一行的位置。
        used: usize,
    },
}

impl<'a> Source<'a> {
    fn new(
        compression: u16,
        data: &'a [u8],
        hdr: &Header,
        row_bytes: usize,
        wanted: usize,
    ) -> Result<Self, Error> {
        let packing = match compression {
            0 => {
                let need = wanted as u64 * hdr.h as u64 * row_bytes as u64;
                if need > data.len() as u64 {
                    return Err(truncated());
                }
                Packing::Raw(data)
            }
            1 => {
                let table = hdr.channels * hdr.h * if hdr.wide { 4 } else { 2 };
                let (counts, rows) = data.split_at_checked(table).ok_or_else(truncated)?;
                Packing::Rle {
                    counts,
                    wide: hdr.wide,
                    rows,
                    used: 0,
                }
            }
            2 | 3 => return Err(bad(tr("合成图用了 ZIP 压缩，暂不支持"))),
            n => return Err(bad(tr_fmt!("不认识的压缩方式 {n}", n = n))),
        };
        Ok(Self { h: hdr.h, packing })
    }

    /// 第 `c` 个通道第 `y` 行的原始样本。
    fn row(&mut self, c: usize, y: usize, out: &mut [u8]) -> Result<(), Error> {
        let index = c * self.h + y;
        match &mut self.packing {
            Packing::Raw(data) => {
                let at = index * out.len();
                out.copy_from_slice(data.get(at..at + out.len()).ok_or_else(truncated)?);
                Ok(())
            }
            Packing::Rle {
                counts,
                wide,
                rows,
                used,
            } => {
                let size = if *wide { 4 } else { 2 };
                let count = counts
                    .get(index * size..(index + 1) * size)
                    .ok_or_else(truncated)?
                    .iter()
                    .fold(0usize, |n, &b| n << 8 | usize::from(b));
                let packed = used
                    .checked_add(count)
                    .and_then(|end| rows.get(*used..end))
                    .ok_or_else(truncated)?;
                *used += count;
                unpack(packed, out)
            }
        }
    }
}

/// PackBits：控制字节 n（按有符号数）：0..=127 是后面跟 n+1 个原样字节，-127..=-1 是后面一个字节重复 1-n 次，
/// -128 不做事。超出这一行的部分丢掉，不够这一行的算数据残缺。
fn unpack(mut src: &[u8], out: &mut [u8]) -> Result<(), Error> {
    let short = || bad(tr("行压缩的数据不完整"));
    let mut at = 0;
    while at < out.len() {
        let (&control, rest) = src.split_first().ok_or_else(short)?;
        src = rest;
        let n = control as i8;
        match n {
            -128 => {}
            0.. => {
                let len = n as usize + 1;
                let (literal, rest) = src.split_at_checked(len).ok_or_else(short)?;
                src = rest;
                let take = len.min(out.len() - at);
                out[at..at + take].copy_from_slice(&literal[..take]);
                at += take;
            }
            _ => {
                let (&byte, rest) = src.split_first().ok_or_else(short)?;
                src = rest;
                let take = ((1 - isize::from(n)) as usize).min(out.len() - at);
                out[at..at + take].fill(byte);
                at += take;
            }
        }
    }
    Ok(())
}

/// 一行原始样本换成每个像素一个 8 位的值。位图里 1 是黑；16 位取最接近的 8 位；
/// 32 位浮点按线性光编码成 sRGB（透明度本来就线性，不编码）。
fn samples8<'a>(depth: Depth, alpha: bool, row: &'a [u8], line: &'a mut [u8]) -> &'a [u8] {
    match depth {
        Depth::Byte => return &row[..line.len()],
        Depth::Bit => {
            for (x, o) in line.iter_mut().enumerate() {
                *o = if row[x / 8] >> (7 - x % 8) & 1 == 1 {
                    0
                } else {
                    255
                };
            }
        }
        Depth::Word => {
            for (o, s) in line.iter_mut().zip(row.chunks_exact(2)) {
                let v = u32::from(u16::from_be_bytes([s[0], s[1]]));
                *o = ((v * 255 + 32767) / 65535) as u8;
            }
        }
        Depth::Float => {
            for (o, s) in line.iter_mut().zip(row.chunks_exact(4)) {
                let v = f32::from_be_bytes([s[0], s[1], s[2], s[3]]);
                *o = if alpha {
                    tonemap::unit8(v)
                } else {
                    tonemap::srgb8(v)
                };
            }
        }
    }
    line
}

/// 读出所有要用的通道：颜色通道装进像素数组（每个占一个字节的位置），透明度单独一张平面。
fn read_planes(
    hdr: &Header,
    compression: u16,
    data: &[u8],
    with_alpha: bool,
) -> Result<(Vec<u32>, Option<Vec<u8>>), Error> {
    let Header { w, h, .. } = *hdr;
    let colors = hdr.mode.colors();
    let wanted = colors + usize::from(with_alpha);
    let row_bytes = (w * hdr.depth.bits()).div_ceil(8);
    let mut source = Source::new(compression, data, hdr, row_bytes, wanted)?;
    let mut px = vec![0u32; w * h];
    let mut alpha = with_alpha.then(|| vec![0u8; w * h]);
    let mut row = vec![0u8; row_bytes];
    let mut line = vec![0u8; w];
    let shifts = hdr.mode.shifts();
    for c in 0..wanted {
        // 只有最后一个通道（透明度）会超出：它不进像素里，用不上移位
        let shift = shifts.get(c).copied().unwrap_or(0);
        for y in 0..h {
            source.row(c, y, &mut row)?;
            let samples = samples8(hdr.depth, c == colors, &row, &mut line);
            let range = y * w..(y + 1) * w;
            match &mut alpha {
                Some(plane) if c == colors => plane[range].copy_from_slice(samples),
                _ => {
                    for (p, &v) in px[range].iter_mut().zip(samples) {
                        *p |= u32::from(v) << shift;
                    }
                }
            }
        }
    }
    Ok((px, alpha))
}

/// CMYK 的通道是反着存的（255 是没有油墨），读出来的值就是各色的“余量”，
/// 红 = 青的余量 × 黑的余量，其余同理。这是最朴素的换算，不经色彩配置文件，颜色会比 Photoshop 里的鲜。
fn cmyk(p: u32) -> u32 {
    let k = p & 0xFF;
    let mix = |v: u32| (v * k + 127) / 255;
    0xFF00_0000 | mix(p >> 24) << 16 | mix(p >> 16 & 0xFF) << 8 | mix(p >> 8 & 0xFF)
}

/// Lab（L 为 0..=255 对应 0..=100，a、b 存的是加了 128 的值，光源 D50）→ sRGB。
fn lab(p: u32) -> u32 {
    const DELTA: f32 = 6.0 / 29.0;
    let l = (p >> 16 & 0xFF) as f32 * (100.0 / 255.0);
    let a = (p >> 8 & 0xFF) as f32 - 128.0;
    let b = (p & 0xFF) as f32 - 128.0;
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (fy + a / 500.0, fy - b / 200.0);
    let inverse = |t: f32| {
        if t > DELTA {
            t * t * t
        } else {
            3.0 * DELTA * DELTA * (t - 4.0 / 29.0)
        }
    };
    // D50 白点的 XYZ
    let (x, y, z) = (0.9642 * inverse(fx), inverse(fy), 0.8249 * inverse(fz));
    // XYZ(D50) → 线性 sRGB：已经含了换到 D65 白点的 Bradford 适应
    let r = 3.133_856 * x - 1.616_867 * y - 0.490_615 * z;
    let g = -0.978_768 * x + 1.916_141 * y + 0.033_454 * z;
    let bl = 0.071_945 * x - 0.228_991 * y + 1.405_243 * z;
    let enc = |v: f32| u32::from(tonemap::srgb8(v));
    0xFF00_0000 | enc(r) << 16 | enc(g) << 8 | enc(bl)
}

/// 预乘。
fn premultiply(argb: u32, a: u32) -> u32 {
    let c = |shift: u32| ((argb >> shift & 0xFF) * a + 127) / 255;
    a << 24 | c(16) << 16 | c(8) << 8 | c(0)
}

/// 把装着各通道原始值的像素换成不透明的 ARGB。索引色里指定了透明序号的，那些像素变成全透明；
/// 返回是否全部不透明。
fn colorize(px: &mut [u32], mode: Mode, palette: &[u32; 256], transparent: Option<u8>) -> bool {
    match mode {
        Mode::Rgb => px.iter_mut().for_each(|p| *p |= 0xFF00_0000),
        Mode::Bitmap | Mode::Gray | Mode::Multichannel | Mode::Duotone => px
            .iter_mut()
            .for_each(|p| *p = 0xFF00_0000 | ((*p & 0xFF) * 0x0001_0101)),
        Mode::Cmyk => px.iter_mut().for_each(|p| *p = cmyk(*p)),
        Mode::Lab => px.iter_mut().for_each(|p| *p = lab(*p)),
        Mode::Indexed => {
            let mut opaque = true;
            for p in px.iter_mut() {
                let index = (*p & 0xFF) as u8;
                if transparent == Some(index) {
                    *p = 0;
                    opaque = false;
                } else {
                    *p = palette[usize::from(index)];
                }
            }
            return opaque;
        }
    }
    true
}

/// 没有合成图像的文件：退而求其次，给图像资源里的缩略图（Photoshop 默认都会存，长边只有一百多像素），
/// 并在信息条里说清楚这是缩略图、文档本身多大。连缩略图也没有（或解不开）才说“无法预览”。
fn thumbnail_instead(hdr: &Header, res: Resources<'_>) -> Result<Decoded, Error> {
    const WHY: Msg = n_("文件里没有合成图像（Photoshop 保存时没有勾选“最大兼容”）");
    let mut d = res
        .thumbnail
        .and_then(|jpeg_bytes| jpeg::decode(jpeg_bytes).ok())
        .ok_or_else(|| bad(tr_fmt!("{why}，无法预览", why = WHY)))?;
    d.format = if hdr.wide { "PSB" } else { "PSD" };
    d.note = Some(tr_fmt!(
        "{why}，显示的是文件里存的缩略图；文档本身是 {w}×{h}",
        w = hdr.w,
        h = hdr.h,
        why = WHY
    ));
    // 不能当作能无损存回去的 JPEG；文档自己的 EXIF、XMP、IPTC 照给，色彩配置文件不给：
    // 缩略图是 Photoshop 另外生成的，没有说明它按哪个配置文件算的
    d.jpeg_orientation = None;
    d.meta = Metadata {
        icc: None,
        ..res.meta
    };
    Ok(d)
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut r = Reader(data);
    let hdr = header(&mut r)?;
    let mode_data = {
        let n = r.size(false)?;
        r.take(n)?
    };
    let res = {
        let n = r.size(false)?;
        resources(r.take(n)?, hdr.mode)
    };
    if !res.has_composite {
        return thumbnail_instead(&hdr, res);
    }
    let layers = {
        let n = r.size(hdr.wide)?;
        r.take(n)?
    };
    let with_alpha = hdr.channels > hdr.mode.colors() && merged_has_alpha(layers, hdr.wide);
    let compression = r.u16()?;
    let (mut px, alpha) = read_planes(&hdr, compression, r.0, with_alpha)?;

    let mut opaque = colorize(&mut px, hdr.mode, &palette(mode_data), res.transparent);
    if let Some(alpha) = alpha {
        for (p, &a) in px.iter_mut().zip(&alpha) {
            if a != 255 {
                opaque = false;
                *p = premultiply(*p, u32::from(a));
            }
        }
    }
    let bmp = Bitmap::from_argb(hdr.w, hdr.h, px, opaque);
    let mut d = Decoded::still(if hdr.wide { "PSB" } else { "PSD" }, bmp);
    d.meta = res.meta;
    d.note = match hdr.mode {
        Mode::Duotone => Some(tr("双色调图像按灰度显示").into()),
        Mode::Multichannel => Some(tr("多通道图像只显示第一个通道").into()),
        Mode::Bitmap | Mode::Gray | Mode::Indexed | Mode::Rgb | Mode::Cmyk | Mode::Lab => None,
    };
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::exif;

    /// PackBits 编码：两个以上相同的字节压成一段重复，其余当原样段（每段至多 128 字节）。
    fn pack(row: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < row.len() {
            let run = row[i..]
                .iter()
                .take(128)
                .take_while(|&&b| b == row[i])
                .count();
            if run >= 2 {
                out.push((1 - run as i32) as i8 as u8);
                out.push(row[i]);
                i += run;
                continue;
            }
            let start = i;
            i += 1;
            while i < row.len() && i - start < 128 && row.get(i + 1) != Some(&row[i]) {
                i += 1;
            }
            out.push((i - start - 1) as u8);
            out.extend(&row[start..i]);
        }
        out
    }

    /// 一个图像资源块：8BIM、编号、空名字、长度、数据（补成偶数）。
    fn resource(id: u16, data: &[u8]) -> Vec<u8> {
        let mut out = b"8BIM".to_vec();
        out.extend(id.to_be_bytes());
        out.extend([0, 0]);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    /// 测试用的 PSD 拼装。
    struct Spec {
        wide: bool,
        w: usize,
        h: usize,
        channels: usize,
        depth: u16,
        mode: u16,
        mode_data: Vec<u8>,
        resources: Vec<u8>,
        /// 图层信息开头的图层数（负数：合成图带透明度）；`None` 是连图层信息都没有。
        layers: Option<i16>,
        compression: u16,
        /// 每个通道一整张平面（逐行，每行 `(w × 位数 + 7) / 8` 字节）。
        planes: Vec<Vec<u8>>,
    }

    impl Spec {
        /// 8 位、没有任何附属数据、不压缩的图。
        fn new(mode: u16, w: usize, h: usize, planes: Vec<Vec<u8>>) -> Spec {
            Spec {
                wide: false,
                w,
                h,
                channels: planes.len(),
                depth: 8,
                mode,
                mode_data: Vec::new(),
                resources: Vec::new(),
                layers: Some(1),
                compression: 0,
                planes,
            }
        }

        fn build(&self) -> Vec<u8> {
            let mut out = b"8BPS".to_vec();
            out.extend(if self.wide { 2u16 } else { 1 }.to_be_bytes());
            out.extend([0; 6]);
            out.extend((self.channels as u16).to_be_bytes());
            out.extend((self.h as u32).to_be_bytes());
            out.extend((self.w as u32).to_be_bytes());
            out.extend(self.depth.to_be_bytes());
            out.extend(self.mode.to_be_bytes());
            out.extend((self.mode_data.len() as u32).to_be_bytes());
            out.extend(&self.mode_data);
            out.extend((self.resources.len() as u32).to_be_bytes());
            out.extend(&self.resources);
            // 图层与蒙版信息：只放“图层信息的长度、图层数”，后面不真的跟图层
            let mut layers = Vec::new();
            if let Some(count) = self.layers {
                if self.wide {
                    layers.extend(2u64.to_be_bytes());
                } else {
                    layers.extend(2u32.to_be_bytes());
                }
                layers.extend(count.to_be_bytes());
            }
            if self.wide {
                out.extend((layers.len() as u64).to_be_bytes());
            } else {
                out.extend((layers.len() as u32).to_be_bytes());
            }
            out.extend(layers);
            out.extend(self.compression.to_be_bytes());
            let row_bytes = (self.w * usize::from(self.depth)).div_ceil(8);
            if self.compression == 1 {
                let rows: Vec<Vec<u8>> = self
                    .planes
                    .iter()
                    .flat_map(|plane| plane.chunks(row_bytes).map(pack))
                    .collect();
                for row in &rows {
                    if self.wide {
                        out.extend((row.len() as u32).to_be_bytes());
                    } else {
                        out.extend((row.len() as u16).to_be_bytes());
                    }
                }
                out.extend(rows.concat());
            } else {
                out.extend(self.planes.concat());
            }
            out
        }

        fn decode(&self) -> Decoded {
            decode(&self.build()).unwrap_or_else(|e| panic!("解码失败: {e:?}"))
        }

        fn bitmap(&self) -> Bitmap {
            self.decode().frames.into_iter().next().unwrap().bmp
        }
    }

    /// 逐像素的 N 个分量 → N 张平面。
    fn planes<const N: usize>(pixels: &[[u8; N]]) -> Vec<Vec<u8>> {
        (0..N)
            .map(|c| pixels.iter().map(|p| p[c]).collect())
            .collect()
    }

    fn argb(r: u8, g: u8, b: u8) -> u32 {
        0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
    }

    fn near(a: u32, b: u32, tol: u32) -> bool {
        (0..4).all(|i| ((a >> (8 * i)) & 0xFF).abs_diff((b >> (8 * i)) & 0xFF) <= tol)
    }

    /// 5×3：第一行一整段重复，第二行互不相同（原样段），第三行两种都有。
    fn rgb_5x3() -> (Vec<[u8; 3]>, Vec<u32>) {
        let pixels = vec![
            [255, 0, 0],
            [255, 0, 0],
            [255, 0, 0],
            [255, 0, 0],
            [255, 0, 0],
            [1, 2, 3],
            [4, 5, 6],
            [7, 8, 9],
            [10, 11, 12],
            [13, 14, 15],
            [9, 9, 9],
            [9, 9, 9],
            [0, 0, 255],
            [0, 255, 0],
            [0, 255, 0],
        ];
        let expect = pixels.iter().map(|&[r, g, b]| argb(r, g, b)).collect();
        (pixels, expect)
    }

    #[test]
    fn rgb_raw_and_packbits_agree() {
        let (pixels, expect) = rgb_5x3();
        for compression in [0, 1] {
            let mut spec = Spec::new(3, 5, 3, planes(&pixels));
            spec.compression = compression;
            let d = spec.decode();
            assert_eq!(d.format, "PSD");
            let b = d.frames.into_iter().next().unwrap().bmp;
            assert_eq!((b.w, b.h, b.opaque), (5, 3, true));
            assert_eq!(b.px, expect, "压缩方式 {compression}");
        }
    }

    #[test]
    fn large_documents_use_wide_fields() {
        let (pixels, expect) = rgb_5x3();
        for compression in [0, 1] {
            let mut spec = Spec::new(3, 5, 3, planes(&pixels));
            spec.wide = true;
            spec.compression = compression;
            let d = spec.decode();
            assert_eq!(d.format, "PSB");
            assert_eq!(d.frames[0].bmp.px, expect);
        }
    }

    #[test]
    fn packbits_cases() {
        // 空操作、重复三次、原样三个字节
        let mut out = [0u8; 6];
        unpack(&[0x80, 0xFE, 7, 2, 1, 2, 3], &mut out).unwrap();
        assert_eq!(out, [7, 7, 7, 1, 2, 3]);
        // 超出这一行的部分丢掉
        let mut out = [0u8; 2];
        unpack(&[0xFD, 9], &mut out).unwrap();
        assert_eq!(out, [9, 9]);
        let mut out = [0u8; 2];
        unpack(&[3, 1, 2, 3, 4], &mut out).unwrap();
        assert_eq!(out, [1, 2]);
        // 数据不够：原样段缺字节、重复段缺字节、什么都没有
        for short in [&[3u8, 1, 2][..], &[0xFE][..], &[][..]] {
            assert!(unpack(short, &mut [0u8; 4]).is_err());
        }
        // 只有空操作永远填不满
        assert!(unpack(&[0x80; 10], &mut [0u8; 1]).is_err());
    }

    #[test]
    fn extra_channels_are_alpha_only_when_the_layer_count_is_negative() {
        let pixels = [[10, 20, 30, 128], [40, 50, 60, 255], [70, 80, 90, 0]];
        let mut spec = Spec::new(3, 3, 1, planes(&pixels));
        // 负的图层数：第四个通道是透明度
        spec.layers = Some(-2);
        let b = spec.bitmap();
        assert!(!b.opaque);
        let half = |c: u32| (c * 128 + 127) / 255;
        assert_eq!(
            b.px,
            [
                128 << 24 | half(10) << 16 | half(20) << 8 | half(30),
                argb(40, 50, 60),
                0
            ]
        );
        // 正的图层数、没有图层信息：多出来的通道是选区、专色之类，画面不透明
        for layers in [Some(2), Some(0), None] {
            spec.layers = layers;
            let b = spec.bitmap();
            assert!(b.opaque, "{layers:?}");
            assert_eq!(b.px[0], argb(10, 20, 30));
        }
        // 负的图层数但根本没有多出来的通道：同样不透明
        let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
        spec.layers = Some(-1);
        assert!(spec.bitmap().opaque);
    }

    #[test]
    fn gray_16_bit_and_gray_with_alpha() {
        let mut spec = Spec::new(1, 3, 1, vec![vec![0x00, 0x00, 0x80, 0x00, 0xFF, 0xFF]]);
        spec.depth = 16;
        assert_eq!(
            spec.bitmap().px,
            [argb(0, 0, 0), argb(128, 128, 128), argb(255, 255, 255)]
        );
        let mut spec = Spec::new(1, 2, 1, planes(&[[200, 100], [255, 255]]));
        spec.layers = Some(-1);
        let b = spec.bitmap();
        assert!(!b.opaque);
        assert_eq!(b.px[0], (100 << 24) | (78 * 0x0001_0101));
        assert_eq!(b.px[1], argb(255, 255, 255));
    }

    #[test]
    fn indexed_palette_and_transparent_index() {
        let mut table = vec![0u8; 768];
        for (i, color) in [[255, 0, 0], [0, 255, 0], [0, 0, 255]].iter().enumerate() {
            for (c, &v) in color.iter().enumerate() {
                table[c * 256 + i] = v;
            }
        }
        let mut spec = Spec::new(2, 4, 1, vec![vec![0, 1, 2, 1]]);
        spec.mode_data = table;
        assert_eq!(
            spec.bitmap().px,
            [
                argb(255, 0, 0),
                argb(0, 255, 0),
                argb(0, 0, 255),
                argb(0, 255, 0)
            ]
        );
        // 指定了透明的序号：那些像素全透明
        spec.resources = resource(RES_TRANSPARENCY_INDEX, &[0, 1]);
        let b = spec.bitmap();
        assert!(!b.opaque);
        assert_eq!(b.px, [argb(255, 0, 0), 0, argb(0, 0, 255), 0]);
        // 调色板缺了：缺的颜色是黑色，不 panic
        spec.mode_data = Vec::new();
        assert!(spec
            .bitmap()
            .px
            .iter()
            .all(|&p| p == 0 || p == argb(0, 0, 0)));
    }

    #[test]
    fn cmyk_is_stored_inverted() {
        // 通道存的是“余量”：255 是没有油墨
        let pixels = [
            [255, 255, 255, 255], // 白纸
            [0, 255, 255, 255],   // 满版的青
            [255, 255, 255, 0],   // 满版的黑
            [128, 128, 128, 128],
        ];
        let b = Spec::new(4, 4, 1, planes(&pixels)).bitmap();
        let mid = (128 * 128 + 127) / 255;
        assert_eq!(
            b.px,
            [
                argb(255, 255, 255),
                argb(0, 255, 255),
                argb(0, 0, 0),
                argb(mid as u8, mid as u8, mid as u8)
            ]
        );
    }

    #[test]
    fn lab_white_black_and_middle_gray() {
        let pixels = [
            [255, 128, 128],
            [0, 128, 128],
            [128, 128, 128],
            [200, 190, 60],
        ];
        let b = Spec::new(9, 4, 1, planes(&pixels)).bitmap();
        assert!(near(b.px[0], argb(255, 255, 255), 1), "{:08X}", b.px[0]);
        assert!(near(b.px[1], argb(0, 0, 0), 0), "{:08X}", b.px[1]);
        // L* = 50 的中性灰约为 sRGB 119
        assert!(near(b.px[2], argb(119, 119, 119), 2), "{:08X}", b.px[2]);
        // a* > 0、b* < 0：偏洋红，红多于绿
        let p = b.px[3];
        assert!((p >> 16 & 0xFF) > (p >> 8 & 0xFF) + 40, "{p:08X}");
    }

    #[test]
    fn one_bit_bitmap_is_black_where_set() {
        // 宽 10：每行 2 字节，最后 6 位是填充
        let mut spec = Spec::new(0, 10, 2, vec![vec![0b1010_1010, 0b1000_0000, 0, 0]]);
        spec.depth = 1;
        let b = spec.bitmap();
        let (black, white) = (argb(0, 0, 0), argb(255, 255, 255));
        for x in 0..10 {
            assert_eq!(b.px[x], if x % 2 == 0 { black } else { white }, "x = {x}");
            assert_eq!(b.px[10 + x], white);
        }
    }

    #[test]
    fn float_channels_are_srgb_encoded() {
        let f = |v: f32| v.to_be_bytes().to_vec();
        let mut spec = Spec::new(
            3,
            2,
            1,
            vec![
                [f(0.0), f(2.0)].concat(),
                [f(0.5), f(f32::NAN)].concat(),
                [f(1.0), f(-1.0)].concat(),
            ],
        );
        spec.depth = 32;
        let b = spec.bitmap();
        let (r, g, bl) = (b.px[0] >> 16 & 0xFF, b.px[0] >> 8 & 0xFF, b.px[0] & 0xFF);
        assert_eq!((r, bl), (0, 255));
        assert!(g.abs_diff(188) <= 1, "{g}");
        // 超出范围的截断，NaN 当 0
        assert_eq!(b.px[1], argb(255, 0, 0));
        // 透明度不做编码
        let mut spec = Spec::new(1, 1, 1, vec![f(1.0), f(0.5)]);
        spec.depth = 32;
        spec.layers = Some(-1);
        assert_eq!(spec.bitmap().px[0] >> 24, 128);
    }

    #[test]
    fn duotone_and_multichannel_say_what_they_show() {
        for (mode, channels, note) in [(8, 1, "双色调"), (7, 2, "多通道")] {
            let spec = Spec::new(mode, 2, 1, vec![vec![50, 200]; channels]);
            let d = spec.decode();
            assert!(d.note.unwrap().contains(note));
            assert_eq!(d.frames[0].bmp.px, [argb(50, 50, 50), argb(200, 200, 200)]);
        }
    }

    #[test]
    fn missing_composite_is_explained() {
        let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
        // 版本信息：版本 1，hasRealMergedData = 0，两个空的 Unicode 字符串，文件版本 1
        let info = [&1u32.to_be_bytes()[..], &[0], &[0; 8], &1u32.to_be_bytes()].concat();
        spec.resources = resource(RES_VERSION_INFO, &info);
        let Err(Error::Failed(why)) = decode(&spec.build()) else {
            panic!("应当报错");
        };
        assert!(why.contains("最大兼容"), "{why}");
        // 有合成图的标记：照常解码
        let mut info = info;
        info[4] = 1;
        spec.resources = resource(RES_VERSION_INFO, &info);
        assert_eq!(spec.bitmap().px[0], argb(1, 2, 3));
    }

    /// 8×4 的 JPEG，当缩略图用。
    const THUMB: &[u8] = include_bytes!("../../tests/fixtures/thumb.jpg");

    /// 版本信息资源：版本 1，是否有真的合成图（`real`），两个空的 Unicode 字符串，文件版本 1。
    fn version_info(real: bool) -> Vec<u8> {
        let info = [
            &1u32.to_be_bytes()[..],
            &[u8::from(real)],
            &[0; 8],
            &1u32.to_be_bytes(),
        ]
        .concat();
        resource(RES_VERSION_INFO, &info)
    }

    /// 缩略图资源：28 字节的头（格式、宽、高、每行字节数、总字节数、压缩后字节数、位深、平面数）加数据。
    fn thumbnail_resource(format: u32, jpeg_bytes: &[u8]) -> Vec<u8> {
        let mut data = format.to_be_bytes().to_vec();
        data.extend([0, 0, 0, 8, 0, 0, 0, 4, 0, 0, 0, 24, 0, 0, 0, 96]);
        data.extend((jpeg_bytes.len() as u32).to_be_bytes());
        data.extend(24u16.to_be_bytes());
        data.extend(1u16.to_be_bytes());
        data.extend(jpeg_bytes);
        assert_eq!(data.len(), THUMBNAIL_HEADER + jpeg_bytes.len());
        resource(RES_THUMBNAIL, &data)
    }

    #[test]
    fn without_a_composite_the_thumbnail_is_shown_and_says_so() {
        for wide in [false, true] {
            let mut spec = Spec::new(3, 5, 3, planes(&[[1, 2, 3]; 15]));
            spec.wide = wide;
            spec.resources = [
                version_info(false),
                thumbnail_resource(1, THUMB),
                resource(RES_ICC, b"profile"),
                resource(RES_XMP, b"<x:xmpmeta/>"),
            ]
            .concat();
            let d = spec.decode();
            assert_eq!(d.format, if wide { "PSB" } else { "PSD" });
            let b = &d.frames[0].bmp;
            assert_eq!((b.w, b.h), (8, 4), "显示的是缩略图，不是 5×3 的填充");
            let note = d.note.as_deref().expect("要说明这是缩略图");
            assert!(note.contains("缩略图") && note.contains("5×3"), "{note}");
            // 文档自己的元数据照给；配置文件不给（缩略图不一定按它算的）；也不是能无损存回去的 JPEG
            assert_eq!(d.meta.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
            assert!(d.meta.icc.is_none());
            assert!(d.jpeg_orientation.is_none());
            // 有真的合成图就用合成图，缩略图不碍事
            spec.resources = [version_info(true), thumbnail_resource(1, THUMB)].concat();
            let b = spec.bitmap();
            assert_eq!((b.w, b.h), (5, 3));
        }
    }

    #[test]
    fn a_thumbnail_that_cannot_be_used_leaves_the_reason() {
        let cases = [
            ("没有缩略图", Vec::new()),
            ("原始 RGB 格式的缩略图", thumbnail_resource(0, THUMB)),
            ("数据不是 JPEG", thumbnail_resource(1, b"not a jpeg at all")),
            (
                "JPEG 被截断",
                thumbnail_resource(1, &THUMB[..THUMB.len() / 2]),
            ),
            ("头不完整", resource(RES_THUMBNAIL, &[0, 0, 0, 1, 0, 0])),
            ("没有数据", resource(RES_THUMBNAIL, &[0, 0, 0, 1])),
        ];
        for (what, thumbnail) in cases {
            let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
            spec.resources = [version_info(false), thumbnail].concat();
            let Err(Error::Failed(why)) = decode(&spec.build()) else {
                panic!("{what}：应当报错");
            };
            assert!(why.contains("最大兼容"), "{what}：{why}");
        }
    }

    #[test]
    fn resources_fill_the_metadata() {
        // 方向是 6 的最小 EXIF：像素没有转，带出去的方向标签要改成 1
        let mut exif_data = b"II*\0\x08\0\0\0\x01\0".to_vec();
        exif_data.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
        let iptc = [0x1C, 2, 5, 0, 2, b'h', b'i'];
        let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
        spec.resources = [
            resource(RES_ICC, b"profile"),
            resource(iptc::PHOTOSHOP_IPTC, &iptc),
            resource(RES_EXIF, &exif_data),
            resource(RES_XMP, b"<x:xmpmeta/>"),
            // 不认识的资源与未对齐的长度都不碍事
            resource(0x03ED, &[1, 2, 3]),
        ]
        .concat();
        let meta = spec.decode().meta;
        assert_eq!(meta.icc.as_deref(), Some(&b"profile"[..]));
        assert_eq!(meta.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
        assert_eq!(meta.iptc.as_deref(), Some(&iptc[..]));
        let exif_out = meta.exif.expect("EXIF");
        assert_eq!(exif::orientation(&exif_out), Some(1));
        // Lab 不带配置文件
        let mut lab = Spec::new(9, 1, 1, planes(&[[128, 128, 128]]));
        lab.resources = resource(RES_ICC, b"profile");
        assert!(lab.decode().meta.icc.is_none());
        // 资源块坏了：已经读到的照用，不 panic
        spec.resources.truncate(spec.resources.len() - 5);
        assert_eq!(spec.bitmap().px[0], argb(1, 2, 3));
    }

    #[test]
    fn every_truncation_is_an_error() {
        let (pixels, _) = rgb_5x3();
        for compression in [0, 1] {
            let mut spec = Spec::new(3, 5, 3, planes(&pixels));
            spec.compression = compression;
            spec.resources = resource(RES_XMP, b"<x/>");
            let full = spec.build();
            for len in 0..full.len() {
                assert!(decode(&full[..len]).is_err(), "截到 {len} 字节仍然解出来了");
            }
            assert!(decode(&full).is_ok());
        }
    }

    #[test]
    fn nonsense_headers_are_errors() {
        let ok = Spec::new(3, 2, 2, planes(&[[1, 2, 3]; 4]));
        assert!(decode(&ok.build()).is_ok());
        type Case = (&'static str, fn(&mut Spec));
        let cases: [Case; 9] = [
            ("宽为 0", |s| s.w = 0),
            ("高为 0", |s| s.h = 0),
            ("宽过大", |s| s.w = MAX_EDGE + 1),
            ("像素太多", |s| (s.w, s.h) = (MAX_EDGE, MAX_EDGE)),
            ("颜色通道不够", |s| s.channels = 2),
            ("通道太多", |s| s.channels = MAX_CHANNELS + 1),
            ("索引色 16 位", |s| (s.mode, s.depth) = (2, 16)),
            ("RGB 1 位", |s| s.depth = 1),
            ("未知的颜色模式", |s| s.mode = 5),
        ];
        for (what, change) in cases {
            let mut spec = Spec::new(3, 2, 2, planes(&[[1, 2, 3]; 4]));
            change(&mut spec);
            assert!(
                matches!(decode(&spec.build()), Err(Error::Failed(_))),
                "{what}"
            );
        }
        // 版本号不对
        let mut bytes = ok.build();
        bytes[5] = 3;
        assert!(matches!(decode(&bytes), Err(Error::Failed(_))));
        // 不是 PSD
        assert!(matches!(decode(b"8BPX"), Err(Error::Unrecognized)));
    }

    #[test]
    fn unsupported_compression_is_refused_by_name() {
        for compression in [2, 3, 9] {
            let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
            spec.compression = compression;
            let Err(Error::Failed(why)) = decode(&spec.build()) else {
                panic!("应当报错");
            };
            assert!(
                why.contains("ZIP") || why.contains("压缩方式"),
                "{compression}: {why}"
            );
        }
    }

    #[test]
    fn lying_row_counts_are_errors() {
        let (pixels, _) = rgb_5x3();
        let mut spec = Spec::new(3, 5, 3, planes(&pixels));
        spec.compression = 1;
        let mut bytes = spec.build();
        // 第一行的字节数改成远大于文件
        let counts = bytes.len() - spec.build().len();
        assert_eq!(counts, 0);
        let table = bytes.len()
            - (2 + 9 * 2)
            - spec
                .planes
                .iter()
                .flat_map(|p| p.chunks(5).map(|r| pack(r).len()))
                .sum::<usize>();
        bytes[table..table + 2].copy_from_slice(&u16::MAX.to_be_bytes());
        assert!(decode(&bytes).is_err());
    }
}
