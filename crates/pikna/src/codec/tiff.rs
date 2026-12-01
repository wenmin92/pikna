//! TIFF：tiff 解码（LZW / Deflate / JPEG / CCITT 传真压缩；8 位与 16 位；
//! 灰度 / 调色板 / RGB / RGBA / CMYK）。多页的文件把各页当作一串帧一次载入（见 [`PAGES_BUDGET`]）；
//! ICC 配置文件、相机与曝光（EXIF）、XMP、IPTC 取第一页的（后三样的取法见 [`super::exif::tiff_file`]）。
//!
//! 批量转换一页页地取（[`decode_page`]、[`page_count`]），不必一次载入全部。
//!
//! 已知限制：tiff 库不支持浮点 TIFF，这类在 Windows 上由系统解码器兜底。
//! 调色板 TIFF 库也不认，这里绕过去：读取时把“光度解释 = 调色板”改成“黑为零”，库就肯把它当灰度读出下标，
//! 颜色另从颜色表标签里取（见 [`Patched`]）。

use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::time::Duration;

use ::tiff::decoder::{Decoder, DecodingResult, Limits};
use ::tiff::tags::Tag;
use ::tiff::ColorType;
use pikna_raster::Bitmap;

use super::exif::{portable, tiff_file};
use super::icc::MAX_PROFILE;
use super::{check, check_size, fail, Decoded, DocPage, Error, Frame, MAX_PIXELS};
use crate::i18n::{tr, tr_fmt, trn};

// `Limits` 带 #[non_exhaustive]，外部 crate 只能先取默认值再改字段
#[allow(clippy::field_reassign_with_default)]
fn limits() -> Limits {
    let mut limits = Limits::default();
    // 默认 256 MiB 装不下大幅面扫描件；按像素上限放宽（16 位 RGBA 每像素 8 字节）
    limits.decoding_buffer_size = MAX_PIXELS * 8;
    limits
}

/// 最多看多少个目录（页与缩略图）：损坏的文件里目录链可以很长，甚至绕圈。
const MAX_IFDS: usize = 4096;
/// 各页（含缩放金字塔，约为位图的 4/3）合计可占用的内存。页是一次全载入的，所以很长的文档只载入前面一部分，
/// 并在信息条里说明；超出的部分要等将来按需解码。
const PAGES_BUDGET: usize = 512 << 20;

/// 一页（位图加金字塔）占多少内存。
fn page_cost(w: usize, h: usize) -> usize {
    w.saturating_mul(h).saturating_mul(16) / 3
}

/// 文件里每个目录（页）的概况，以及读取时要打的补丁。
#[derive(Default)]
struct Chain {
    /// 按目录先后：是不是调色板图像。
    palette: Vec<bool>,
    /// 把这些位置上的两个字节换掉：调色板的“光度解释”（3）改成“黑为零”（1）。
    patches: Vec<(u64, [u8; 2])>,
}

impl Chain {
    fn is_palette(&self, index: usize) -> bool {
        self.palette.get(index) == Some(&true)
    }
}

/// 沿目录链走一遍（只认经典的 TIFF），找出调色板图像。
fn chain(data: &[u8]) -> Chain {
    const PHOTOMETRIC: u16 = 262;
    const SHORT: u16 = 3;
    let mut out = Chain::default();
    let little = match data.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return out,
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    if u16_at(2) != Some(42) {
        return out;
    }
    let mut next = u32_at(4).unwrap_or(0) as usize;
    while next != 0 && out.palette.len() < MAX_IFDS {
        let Some(count) = u16_at(next).map(usize::from) else {
            break;
        };
        let mut palette = false;
        for i in 0..count {
            let at = next + 2 + 12 * i;
            if at + 12 > data.len() {
                break;
            }
            if u16_at(at) == Some(PHOTOMETRIC)
                && u16_at(at + 2) == Some(SHORT)
                && u32_at(at + 4) == Some(1)
                && u16_at(at + 8) == Some(3)
            {
                palette = true;
                let black_is_zero = if little {
                    1u16.to_le_bytes()
                } else {
                    1u16.to_be_bytes()
                };
                out.patches.push(((at + 8) as u64, black_is_zero));
            }
        }
        out.palette.push(palette);
        next = u32_at(next + 2 + 12 * count).unwrap_or(0) as usize;
    }
    out
}

/// 读文件时把几处两字节的值换成别的，不复制整个文件。
struct Patched<'a> {
    inner: Cursor<&'a [u8]>,
    patches: &'a [(u64, [u8; 2])],
}

impl Read for Patched<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let start = self.inner.position();
        let n = self.inner.read(buf)?;
        let span = start..start + n as u64;
        for &(at, bytes) in self.patches {
            for (i, byte) in bytes.iter().enumerate() {
                let place = at + i as u64;
                if span.contains(&place) {
                    buf[(place - start) as usize] = *byte;
                }
            }
        }
        Ok(n)
    }
}

impl Seek for Patched<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// 当前目录是缩小的副本或透明蒙版（不是一页内容）。
fn reduced<R: Read + Seek>(dec: &mut Decoder<R>) -> bool {
    dec.find_tag_unsigned::<u32>(Tag::NewSubfileType)
        .ok()
        .flatten()
        .is_some_and(|kind| kind & 0b101 != 0)
}

/// 把当前这一页解成位图（已按它自己的方向标签摆正）。
fn page<R: Read + Seek>(dec: &mut Decoder<R>, palette: bool) -> Result<Bitmap, Error> {
    let (w, h) = dec.dimensions().map_err(fail("TIFF"))?;
    let (w, h) = (w as usize, h as usize);
    check_size(w, h)?;
    let color = dec.colortype().map_err(fail("TIFF"))?;
    let orientation = dec
        .find_tag_unsigned::<u16>(Tag::Orientation)
        .ok()
        .flatten()
        .filter(|v| (1..=8).contains(v))
        .unwrap_or(1) as u8;
    // ExtraSamples 的第一项为 1 表示 alpha 已预乘（"associated alpha"）
    let premultiplied = dec
        .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
        .ok()
        .flatten()
        .is_some_and(|v| v.first() == Some(&1));
    let samples = to_u8(dec.read_image().map_err(fail("TIFF"))?)?;
    let bmp = match (palette, color) {
        (true, ColorType::Gray(bits)) => {
            let map = dec
                .find_tag_unsigned_vec::<u16>(Tag::ColorMap)
                .ok()
                .flatten()
                .unwrap_or_default();
            palette_bitmap(w, h, bits, &samples, &map)?
        }
        (true, other) => {
            return Err(Error::Failed(tr_fmt!(
                "TIFF: 暂不支持的调色板格式 {other}",
                other = format!("{:?}", other)
            )))
        }
        (false, _) => to_bitmap(w, h, color, &samples, premultiplied)?,
    };
    Ok(bmp.oriented(orientation))
}

/// 调色板图像：每个像素是颜色表的下标。颜色表是 红、绿、蓝 三段，每段 2^位深 个 16 位的值。
fn palette_bitmap(
    w: usize,
    h: usize,
    bits: u8,
    samples: &[u8],
    map: &[u16],
) -> Result<Bitmap, Error> {
    if !matches!(bits, 1 | 2 | 4 | 8) {
        return Err(Error::Failed(tr_fmt!(
            "TIFF: 不支持 {bits} 位的调色板",
            bits = bits
        )));
    }
    let n = 1usize << bits;
    let Some(map) = map.get(..3 * n) else {
        return Err(Error::Failed(tr("TIFF: 颜色表不完整").into()));
    };
    // 标准写法是 16 位的值（取高字节）；有的程序只写 0..=255，那就直接用
    let wide = map.iter().any(|&v| v > 255);
    let level = |v: u16| if wide { (v >> 8) as u8 } else { v as u8 };
    let mut rgb = Vec::with_capacity(w * h * 3);
    for index in unpack(w, h, bits, samples)? {
        let i = usize::from(index);
        rgb.extend([level(map[i]), level(map[n + i]), level(map[2 * n + i])]);
    }
    Ok(Bitmap::from_rgb8(w, h, &rgb))
}

/// 各页画布大小不一时，统一成最大的那一块，小的靠左上角放、其余透明。
fn same_canvas(pages: Vec<Bitmap>) -> Vec<Bitmap> {
    let (w, h) = pages
        .iter()
        .fold((0, 0), |(w, h), b| (w.max(b.w), h.max(b.h)));
    pages
        .into_iter()
        .map(|b| {
            if (b.w, b.h) == (w, h) {
                return b;
            }
            let mut px = vec![0u32; w * h];
            for (y, row) in b.px.chunks_exact(b.w).enumerate() {
                px[y * w..y * w + b.w].copy_from_slice(row);
            }
            Bitmap::from_argb(w, h, px, false)
        })
        .collect()
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    decode_within(data, PAGES_BUDGET)
}

/// 打开解码器，读的是打过补丁的文件（见 [`Patched`]）。
fn open<'a>(data: &'a [u8], chain: &'a Chain) -> Result<Decoder<Patched<'a>>, Error> {
    let reader = Patched {
        inner: Cursor::new(data),
        patches: &chain.patches,
    };
    Ok(Decoder::new(reader)
        .map_err(fail("TIFF"))?
        .with_limits(limits()))
}

/// 当前目录的嵌入 ICC 配置文件（标签 34675）；读不出或大得离谱就当没有。
fn embedded_profile<R: Read + Seek>(dec: &mut Decoder<R>) -> Option<Vec<u8>> {
    dec.find_tag_unsigned_vec::<u8>(Tag::IccProfile)
        .ok()
        .flatten()
        .filter(|p| p.len() <= MAX_PROFILE)
}

/// 每一页在目录链里的位置（缩小的副本与透明蒙版不算；第一个目录总是第一页）。只读各目录，不解像素。
fn page_directories<R: Read + Seek>(dec: &mut Decoder<R>) -> Vec<usize> {
    let mut found = vec![0];
    let mut index = 0;
    while dec.more_images() && index < MAX_IFDS {
        if dec.next_image().is_err() {
            break;
        }
        index += 1;
        if !reduced(dec) {
            found.push(index);
        }
    }
    found
}

/// 一共几页（数法与 [`decode`] 一致）。只读各页的目录，所以很长的文档也很快。
pub fn page_count(data: &[u8]) -> Result<usize, Error> {
    let chain = chain(data);
    let mut dec = open(data, &chain)?;
    Ok(page_directories(&mut dec).len())
}

/// 只解第 `page` 页（从 0 数起），不动别的页：一页页转换长文档时，不必每页都把全部页解一遍，
/// 也不受 [`PAGES_BUDGET`] 的限制。画布就是这一页自己的大小（[`decode`] 把各页统一成最大的那块，这里不做）；
/// ICC 配置文件取这一页自己的，相机与曝光、XMP、IPTC 只有第一页的才带。
pub fn decode_page(data: &[u8], page_number: usize) -> Result<Decoded, Error> {
    let chain = chain(data);
    let mut dec = open(data, &chain)?;
    let directories = page_directories(&mut dec);
    let count = directories.len();
    let Some(&index) = directories.get(page_number) else {
        return Err(Error::Failed(trn!(
            count,
            "只有 {count} 页，没有第 {page} 页",
            page = page_number + 1,
            count = count
        )));
    };
    dec.seek_to_image(index).map_err(fail("TIFF"))?;
    let icc = embedded_profile(&mut dec);
    let bmp = page(&mut dec, chain.is_palette(index))?;
    let frame = Frame {
        bmp,
        delay: Duration::ZERO,
    };
    let mut d = Decoded::of(vec![frame], "TIFF", None);
    if count > 1 {
        d.paged = true;
        d.doc = Some(DocPage {
            index: page_number,
            count,
        });
    }
    d.meta.icc = icc;
    if page_number == 0 {
        set_shot_metadata(&mut d, data);
    }
    Ok(d)
}

/// 相机与曝光（EXIF）、XMP、IPTC：像素已按方向摆正，带走的 EXIF 里方向就是 1。
fn set_shot_metadata(d: &mut Decoded, data: &[u8]) {
    let found = tiff_file::read(data);
    d.meta.exif = found.exif.as_deref().and_then(portable);
    d.meta.xmp = found.xmp;
    d.meta.iptc = found.iptc;
}

/// 各页合计最多占 `budget` 字节内存。
fn decode_within(data: &[u8], budget: usize) -> Result<Decoded, Error> {
    let chain = chain(data);
    let mut dec = open(data, &chain)?;
    let icc = embedded_profile(&mut dec);
    let first = page(&mut dec, chain.is_palette(0))?;
    let mut used = page_cost(first.w, first.h);
    let mut pages = vec![first];
    // 后面的页（缩小的副本与透明蒙版不算）：装不下或者有一页坏了，后面的就只数个数
    let (mut index, mut left_out, mut stopped, mut broken) = (0, 0usize, false, false);
    while dec.more_images() && index < MAX_IFDS {
        if dec.next_image().is_err() {
            break;
        }
        index += 1;
        if reduced(&mut dec) {
            continue;
        }
        if stopped {
            left_out += 1;
            continue;
        }
        let cost = dec
            .dimensions()
            .map_or(usize::MAX, |(w, h)| page_cost(w as usize, h as usize));
        if used.saturating_add(cost) > budget {
            (stopped, left_out) = (true, left_out + 1);
            continue;
        }
        match page(&mut dec, chain.is_palette(index)) {
            Ok(bmp) => {
                used += cost;
                pages.push(bmp);
            }
            Err(_) => (stopped, broken, left_out) = (true, true, left_out + 1),
        }
    }
    let mut pages = same_canvas(pages);
    // 统一画布之后每页都变大了：再按预算收一次
    let each = page_cost(pages[0].w, pages[0].h).max(1);
    let keep = (budget / each).max(1);
    if pages.len() > keep {
        left_out += pages.len() - keep;
        pages.truncate(keep);
    }
    let note = (left_out > 0).then(|| {
        let loaded = pages.len();
        if broken {
            trn!(
                loaded,
                "有一页打不开，仅载入前 {loaded} 页",
                loaded = loaded
            )
        } else {
            trn!(
                loaded,
                "页数太多，仅载入前 {loaded} 页（共 {total} 页）",
                total = loaded + left_out,
                loaded = loaded
            )
        }
    });
    let paged = pages.len() > 1;
    let frames = pages
        .into_iter()
        .map(|bmp| Frame {
            bmp,
            delay: Duration::ZERO,
        })
        .collect();
    let mut d = Decoded::of(frames, "TIFF", note);
    d.paged = paged;
    d.meta.icc = icc;
    set_shot_metadata(&mut d, data);
    Ok(d)
}

/// 采样值 → 8 位（16 位取高字节）。
fn to_u8(img: DecodingResult) -> Result<Vec<u8>, Error> {
    match img {
        DecodingResult::U8(v) => Ok(v),
        DecodingResult::U16(v) => Ok(v.into_iter().map(|s| (s >> 8) as u8).collect()),
        _ => Err(Error::Failed(
            tr("TIFF: 暂不支持浮点或 32 位以上的采样").into(),
        )),
    }
}

/// 取出灰度图的原始值（0..2^bits）。1/2/4 位的采样按行紧凑排列，每行补齐到整字节。
fn unpack(w: usize, h: usize, bits: u8, samples: &[u8]) -> Result<Vec<u8>, Error> {
    // 16 位已在 `to_u8` 里降成 8 位
    if bits == 8 || bits == 16 {
        check(w, h, 1, samples.len())?;
        return Ok(samples[..w * h].to_vec());
    }
    if !matches!(bits, 1 | 2 | 4) {
        return Err(Error::Failed(tr_fmt!(
            "TIFF: 不支持 {bits} 位采样",
            bits = bits
        )));
    }
    let bits = bits as usize;
    let stride = (w * bits).div_ceil(8);
    if samples.len() < stride * h {
        return Err(Error::Failed(tr("解码数据不完整").into()));
    }
    let mask = (1u8 << bits) - 1;
    let mut out = Vec::with_capacity(w * h);
    for row in samples.chunks_exact(stride).take(h) {
        for x in 0..w {
            let bit = x * bits;
            out.push((row[bit / 8] >> (8 - bits - bit % 8)) & mask);
        }
    }
    Ok(out)
}

fn to_bitmap(
    w: usize,
    h: usize,
    color: ColorType,
    samples: &[u8],
    premultiplied: bool,
) -> Result<Bitmap, Error> {
    match color {
        ColorType::Gray(bits) => {
            let max = if bits >= 8 { 255 } else { (1u32 << bits) - 1 };
            let gray: Vec<u8> = unpack(w, h, bits, samples)?
                .into_iter()
                .map(|v| (v as u32 * 255 / max) as u8)
                .collect();
            Ok(Bitmap::from_gray8(w, h, &gray))
        }
        ColorType::GrayA(8 | 16) => {
            check(w, h, 2, samples.len())?;
            if premultiplied {
                let rgba: Vec<u8> = samples[..w * h * 2]
                    .chunks_exact(2)
                    .flat_map(|p| [p[0], p[0], p[0], p[1]])
                    .collect();
                Ok(Bitmap::from_premul_rgba8(w, h, &rgba))
            } else {
                Ok(Bitmap::from_gray_alpha8(w, h, samples))
            }
        }
        ColorType::RGB(8 | 16) => {
            check(w, h, 3, samples.len())?;
            Ok(Bitmap::from_rgb8(w, h, samples))
        }
        ColorType::RGBA(8 | 16) => {
            check(w, h, 4, samples.len())?;
            Ok(if premultiplied {
                Bitmap::from_premul_rgba8(w, h, samples)
            } else {
                Bitmap::from_rgba8(w, h, samples)
            })
        }
        ColorType::CMYK(8 | 16) => {
            check(w, h, 4, samples.len())?;
            let rgb: Vec<u8> = samples[..w * h * 4]
                .chunks_exact(4)
                .flat_map(|p| {
                    let k = 255 - p[3] as u32;
                    [0, 1, 2].map(|i| ((255 - p[i] as u32) * k / 255) as u8)
                })
                .collect();
            Ok(Bitmap::from_rgb8(w, h, &rgb))
        }
        other => Err(Error::Failed(tr_fmt!(
            "TIFF: 暂不支持的像素格式 {other}",
            other = format!("{:?}", other)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decode as decode_any;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn unpack_reads_packed_rows() {
        // 宽 10、1 位：每行 2 字节，第二字节只用高 2 位
        let rows = [0b1010_1010, 0b1100_0000, 0b0101_0101, 0b0100_0000];
        let v = unpack(10, 2, 1, &rows).unwrap();
        assert_eq!(&v[..10], &[1, 0, 1, 0, 1, 0, 1, 0, 1, 1]);
        assert_eq!(&v[10..], &[0, 1, 0, 1, 0, 1, 0, 1, 0, 1]);
        // 4 位：宽 3 → 每行 2 字节
        let v = unpack(3, 1, 4, &[0x12, 0x30]).unwrap();
        assert_eq!(v, vec![1, 2, 3]);
        assert!(unpack(8, 2, 1, &[0xFF]).is_err());
        assert!(unpack(1, 1, 3, &[0]).is_err());
    }

    #[test]
    fn bilevel_scales_to_full_range() {
        let b = to_bitmap(2, 1, ColorType::Gray(1), &[0b0100_0000], false).unwrap();
        assert_eq!(b.px, vec![0xFF000000, 0xFFFFFFFF]);
    }

    #[test]
    fn cmyk_converts_to_rgb() {
        // 无油墨 = 白，纯 K = 黑，纯 C = 青
        let samples = [0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0];
        let b = to_bitmap(3, 1, ColorType::CMYK(8), &samples, false).unwrap();
        assert_eq!(b.px, vec![0xFFFFFFFF, 0xFF000000, 0xFF00FFFF]);
    }

    #[test]
    fn unsupported_layouts_are_reported() {
        assert!(to_bitmap(1, 1, ColorType::YCbCr(8), &[0, 0, 0], false).is_err());
        assert!(to_u8(DecodingResult::F32(vec![0.0])).is_err());
        assert_eq!(
            to_u8(DecodingResult::U16(vec![0xFF12, 0x0034])).unwrap(),
            vec![0xFF, 0x00]
        );
    }

    /// 手工拼一个未压缩、小端的 RGBA8 TIFF；`extra` 是 ExtraSamples 的取值
    /// （1 = alpha 已预乘，2 = 未预乘）。
    fn rgba_tiff(w: u32, h: u32, pixels: &[u8], extra: u16) -> Vec<u8> {
        const SHORT: u16 = 3;
        const LONG: u16 = 4;
        let entries = 10u32;
        let bits_at = 8 + 2 + entries * 12 + 4; // 位深数组紧跟在 IFD 之后
        let data_at = bits_at + 8;
        let mut t = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
        t.extend((entries as u16).to_le_bytes());
        let mut entry = |tag: u16, typ: u16, count: u32, value: u32| {
            t.extend(tag.to_le_bytes());
            t.extend(typ.to_le_bytes());
            t.extend(count.to_le_bytes());
            t.extend(value.to_le_bytes());
        };
        entry(256, LONG, 1, w);
        entry(257, LONG, 1, h);
        entry(258, SHORT, 4, bits_at);
        entry(259, SHORT, 1, 1); // 不压缩
        entry(262, SHORT, 1, 2); // RGB
        entry(273, LONG, 1, data_at);
        entry(277, SHORT, 1, 4);
        entry(278, LONG, 1, h);
        entry(279, LONG, 1, pixels.len() as u32);
        entry(338, SHORT, 1, extra as u32);
        t.extend([0, 0, 0, 0]); // 没有下一个 IFD
        for _ in 0..4 {
            t.extend(8u16.to_le_bytes());
        }
        t.extend_from_slice(pixels);
        t
    }

    /// 手工拼的一页：灰度或调色板，未压缩，小端。
    struct TestPage<'a> {
        w: u32,
        h: u32,
        bits: u16,
        /// 光度解释：1 是黑为零，3 是调色板。
        photometric: u16,
        pixels: &'a [u8],
        colors: Option<&'a [u16]>,
        /// 新子文件类型（254）：1 是缩小的副本。
        subfile: Option<u32>,
    }

    impl<'a> TestPage<'a> {
        fn gray(w: u32, h: u32, pixels: &'a [u8]) -> Self {
            TestPage {
                w,
                h,
                bits: 8,
                photometric: 1,
                pixels,
                colors: None,
                subfile: None,
            }
        }

        fn palette(w: u32, h: u32, bits: u16, pixels: &'a [u8], colors: &'a [u16]) -> Self {
            TestPage {
                photometric: 3,
                bits,
                colors: Some(colors),
                ..TestPage::gray(w, h, pixels)
            }
        }
    }

    /// 把几页接成一个 TIFF，目录一页接一页。
    fn tiff_of(pages: &[TestPage]) -> Vec<u8> {
        const SHORT: u16 = 3;
        const LONG: u16 = 4;
        let mut t = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
        for (n, p) in pages.iter().enumerate() {
            let entries = 9 + usize::from(p.subfile.is_some()) + usize::from(p.colors.is_some());
            let colors_at = t.len() + 2 + entries * 12 + 4;
            let data_at = colors_at + p.colors.map_or(0, |c| c.len() * 2);
            let end = data_at + p.pixels.len();
            t.extend((entries as u16).to_le_bytes());
            let mut entry = |tag: u16, typ: u16, count: u32, value: u32| {
                t.extend(tag.to_le_bytes());
                t.extend(typ.to_le_bytes());
                t.extend(count.to_le_bytes());
                t.extend(value.to_le_bytes());
            };
            if let Some(kind) = p.subfile {
                entry(254, LONG, 1, kind);
            }
            entry(256, LONG, 1, p.w);
            entry(257, LONG, 1, p.h);
            entry(258, SHORT, 1, p.bits.into());
            entry(259, SHORT, 1, 1); // 不压缩
            entry(262, SHORT, 1, p.photometric.into());
            entry(273, LONG, 1, data_at as u32);
            entry(277, SHORT, 1, 1);
            entry(278, LONG, 1, p.h);
            entry(279, LONG, 1, p.pixels.len() as u32);
            if let Some(colors) = p.colors {
                entry(320, SHORT, colors.len() as u32, colors_at as u32);
            }
            // 下一个目录紧跟在这一页的数据之后
            let next = if n + 1 < pages.len() { end as u32 } else { 0 };
            t.extend(next.to_le_bytes());
            for v in p.colors.unwrap_or(&[]) {
                t.extend(v.to_le_bytes());
            }
            t.extend_from_slice(p.pixels);
        }
        t
    }

    /// 颜色表：红、绿、蓝三段各 2^位深 个值。`wide` 是标准的 16 位写法（高字节就是 8 位的值），
    /// 否则值直接写 0..=255。
    fn color_map(bits: u32, colors: &[[u8; 3]], wide: bool) -> Vec<u16> {
        let n = 1usize << bits;
        let mut map = vec![0u16; 3 * n];
        for (i, c) in colors.iter().take(n).enumerate() {
            for (k, &v) in c.iter().enumerate() {
                map[k * n + i] = if wide {
                    u16::from(v) * 257
                } else {
                    u16::from(v)
                };
            }
        }
        map
    }

    fn rgb(r: u32, g: u32, b: u32) -> u32 {
        0xFF00_0000 | r << 16 | g << 8 | b
    }

    #[test]
    fn palette_pixels_go_through_the_color_map() {
        let colors = [[10, 20, 30], [200, 100, 50], [1, 2, 3], [4, 5, 6]];
        // 8 位；颜色表既可以是 16 位的值，也可以直接写 0..=255
        for wide in [true, false] {
            let map = color_map(8, &colors, wide);
            let t = tiff_of(&[TestPage::palette(2, 1, 8, &[1, 0], &map)]);
            let d = decode(&t).unwrap();
            assert_eq!(d.frames[0].bmp.px, vec![rgb(200, 100, 50), rgb(10, 20, 30)]);
            assert!(!d.paged);
        }
        // 4 位：一行 3 个像素装在 2 个字节里
        let map = color_map(4, &colors, true);
        let t = tiff_of(&[TestPage::palette(3, 1, 4, &[0x12, 0x30], &map)]);
        let d = decode(&t).unwrap();
        assert_eq!(
            d.frames[0].bmp.px,
            vec![rgb(200, 100, 50), rgb(1, 2, 3), rgb(4, 5, 6)]
        );
        // 1 位
        let map = color_map(1, &colors, true);
        let t = tiff_of(&[TestPage::palette(3, 1, 1, &[0b0100_0000], &map)]);
        let d = decode(&t).unwrap();
        assert_eq!(
            d.frames[0].bmp.px,
            vec![rgb(10, 20, 30), rgb(200, 100, 50), rgb(10, 20, 30)]
        );
    }

    #[test]
    fn a_short_color_map_is_an_error() {
        let map = color_map(8, &[[1, 2, 3]], true);
        let t = tiff_of(&[TestPage::palette(1, 1, 8, &[0], &map[..100])]);
        assert!(matches!(decode(&t), Err(Error::Failed(m)) if m.contains("颜色表")));
        // 16 位的调色板不存在
        let t = tiff_of(&[TestPage::palette(1, 1, 16, &[0, 0], &map)]);
        assert!(decode(&t).is_err());
    }

    #[test]
    fn every_page_is_a_frame_but_thumbnails_are_not() {
        let thumbnail = TestPage {
            subfile: Some(1),
            ..TestPage::gray(1, 1, &[99])
        };
        let t = tiff_of(&[
            TestPage::gray(2, 1, &[10, 20]),
            thumbnail,
            TestPage::gray(2, 1, &[50, 60]),
        ]);
        let d = decode(&t).unwrap();
        assert!(d.paged && d.note.is_none());
        let gray = |v: u32| rgb(v, v, v);
        assert_eq!(d.frames.len(), 2);
        assert_eq!(d.frames[0].bmp.px, vec![gray(10), gray(20)]);
        assert_eq!(d.frames[1].bmp.px, vec![gray(50), gray(60)]);
    }

    #[test]
    fn pages_are_counted_and_decoded_one_at_a_time() {
        let thumbnail = TestPage {
            subfile: Some(1),
            ..TestPage::gray(1, 1, &[99])
        };
        let t = tiff_of(&[
            TestPage::gray(2, 1, &[10, 20]),
            thumbnail,
            TestPage::gray(3, 2, &[1, 2, 3, 4, 5, 6]),
        ]);
        assert_eq!(page_count(&t).unwrap(), 2, "缩小的副本不算页");
        let gray = |v: u32| rgb(v, v, v);
        // 每页是自己的大小，不与别的页统一画布
        let first = decode_page(&t, 0).unwrap();
        assert_eq!(first.frames.len(), 1);
        let bmp = &first.frames[0].bmp;
        assert_eq!((bmp.w, bmp.h), (2, 1));
        assert_eq!(bmp.px, vec![gray(10), gray(20)]);
        assert!(first.paged);
        assert_eq!(first.doc, Some(DocPage { index: 0, count: 2 }));
        // 缩小的副本跳过去：第 2 页是最后那一页
        let second = decode_page(&t, 1).unwrap();
        let bmp = &second.frames[0].bmp;
        assert_eq!((bmp.w, bmp.h), (3, 2));
        assert_eq!(bmp.px[5], gray(6));
        assert_eq!(second.doc, Some(DocPage { index: 1, count: 2 }));
        // 越界：说清一共几页
        match decode_page(&t, 2) {
            Err(Error::Failed(why)) => assert_eq!(why, "只有 2 页，没有第 3 页"),
            other => panic!("{:?}", other.map(|_| ())),
        }
    }

    #[test]
    fn a_single_page_has_no_pages_to_turn() {
        let t = tiff_of(&[TestPage::gray(2, 1, &[10, 20])]);
        assert_eq!(page_count(&t).unwrap(), 1);
        let d = decode_page(&t, 0).unwrap();
        assert!(!d.paged && d.doc.is_none());
        match decode_page(&t, 1) {
            Err(Error::Failed(why)) => assert_eq!(why, "只有 1 页，没有第 2 页"),
            other => panic!("{:?}", other.map(|_| ())),
        }
        assert!(page_count(b"not a tiff").is_err());
        assert!(decode_page(b"not a tiff", 0).is_err());
    }

    #[test]
    fn the_notes_about_pages_agree_in_number() {
        let gray = || TestPage::gray(2, 1, &[10, 20]);
        // 库读不了的像素格式（CIE Lab）
        let lab = || TestPage {
            photometric: 8,
            ..TestPage::gray(2, 1, &[1, 2])
        };
        let refused = |file: &[u8], page: usize| match decode_page(file, page) {
            Err(Error::Failed(why)) => why,
            other => panic!("{:?}", other.map(|_| ())),
        };
        let note = |file: &[u8]| decode(file).unwrap().note.unwrap();
        with_lang(Lang::En, || {
            assert_eq!(
                refused(&tiff_of(&[gray(), gray()]), 2),
                "the file has only 2 pages, so there is no page 3"
            );
            assert_eq!(
                refused(&tiff_of(&[gray()]), 1),
                "the file has only 1 page, so there is no page 2"
            );
            assert_eq!(
                note(&tiff_of(&[gray(), lab(), gray()])),
                "a page couldn’t be opened, so only 1 page was loaded"
            );
            assert_eq!(
                note(&tiff_of(&[gray(), gray(), lab()])),
                "a page couldn’t be opened, so only the first 2 pages were loaded"
            );
        });
    }

    #[test]
    fn a_page_is_decoded_with_its_own_color_map() {
        let first = color_map(8, &[[10, 20, 30], [200, 100, 50]], true);
        let second = color_map(8, &[[1, 2, 3], [4, 5, 6]], true);
        let t = tiff_of(&[
            TestPage::gray(2, 1, &[10, 20]),
            TestPage::palette(2, 1, 8, &[1, 0], &first),
            TestPage::palette(2, 1, 8, &[1, 0], &second),
        ]);
        let gray = |v: u32| rgb(v, v, v);
        assert_eq!(
            decode_page(&t, 0).unwrap().frames[0].bmp.px,
            vec![gray(10), gray(20)]
        );
        assert_eq!(
            decode_page(&t, 1).unwrap().frames[0].bmp.px,
            vec![rgb(200, 100, 50), rgb(10, 20, 30)]
        );
        assert_eq!(
            decode_page(&t, 2).unwrap().frames[0].bmp.px,
            vec![rgb(4, 5, 6), rgb(1, 2, 3)]
        );
    }

    #[test]
    fn a_broken_page_does_not_spoil_the_others() {
        // 第二页是库读不了的像素格式（CIE Lab）：单独取别的页照常
        let lab = TestPage {
            photometric: 8,
            ..TestPage::gray(2, 1, &[1, 2])
        };
        let t = tiff_of(&[
            TestPage::gray(2, 1, &[10, 20]),
            lab,
            TestPage::gray(2, 1, &[7, 8]),
        ]);
        assert_eq!(page_count(&t).unwrap(), 3);
        assert!(decode_page(&t, 0).is_ok());
        assert!(decode_page(&t, 1).is_err());
        let third = decode_page(&t, 2).unwrap();
        assert_eq!(third.frames[0].bmp.px[0], rgb(7, 7, 7));
    }

    #[test]
    fn pages_of_different_sizes_share_the_biggest_canvas() {
        let t = tiff_of(&[
            TestPage::gray(2, 1, &[10, 20]),
            TestPage::gray(3, 2, &[1, 2, 3, 4, 5, 6]),
        ]);
        let d = decode(&t).unwrap();
        assert_eq!(d.frames.len(), 2);
        let (a, b) = (&d.frames[0].bmp, &d.frames[1].bmp);
        assert_eq!((a.w, a.h, b.w, b.h), (3, 2, 3, 2));
        // 小的靠左上角放，其余透明
        assert_eq!(a.px, vec![rgb(10, 10, 10), rgb(20, 20, 20), 0, 0, 0, 0]);
        assert!(!a.opaque && b.opaque);
    }

    #[test]
    fn a_page_that_cannot_be_read_ends_the_document() {
        // 第二页是库读不了的像素格式（CIE Lab）
        let lab = || TestPage {
            photometric: 8,
            ..TestPage::gray(2, 1, &[1, 2])
        };
        let t = tiff_of(&[
            TestPage::gray(2, 1, &[10, 20]),
            lab(),
            TestPage::gray(2, 1, &[7, 8]),
        ]);
        let d = decode(&t).unwrap();
        assert_eq!(d.frames.len(), 1);
        assert!(!d.paged);
        assert!(d.note.unwrap().contains("有一页打不开"));
        // 第一页坏了就是整个文件打不开
        assert!(decode(&tiff_of(&[lab()])).is_err());
    }

    #[test]
    fn too_many_pages_are_cut_off_and_counted() {
        let pixels = vec![0u8; 100 * 100];
        let page = || TestPage::gray(100, 100, &pixels);
        let t = tiff_of(&[page(), page(), page(), page()]);
        // 预算只够两页
        let d = decode_within(&t, page_cost(100, 100) * 2 + 1).unwrap();
        assert_eq!(d.frames.len(), 2);
        assert!(d.paged);
        let note = d.note.unwrap();
        assert!(
            note.contains("前 2 页") && note.contains("共 4 页"),
            "{note}"
        );
        // 预算再小，第一页总是要的
        let d = decode_within(&t, 1).unwrap();
        assert_eq!(d.frames.len(), 1);
        assert!(!d.paged);
    }

    #[test]
    fn a_directory_chain_that_loops_is_an_error_and_ours_is_bounded() {
        let mut t = tiff_of(&[TestPage::gray(2, 1, &[10, 20])]);
        // 第一个目录有 9 个条目：下一个目录的偏移在 8 + 2 + 9 × 12 处；让它指回自己
        let at = 8 + 2 + 9 * 12;
        t[at..at + 4].copy_from_slice(&8u32.to_le_bytes());
        assert!(decode(&t).is_err());
        assert_eq!(chain(&t).palette.len(), MAX_IFDS, "绕圈的链走到上限就停");
        assert!(chain(b"II").palette.is_empty());
        assert!(chain(b"MM\0*\xFF\xFF\xFF\xFF").palette.is_empty());
    }

    #[test]
    fn handmade_tiff_decodes() {
        let px = [255, 0, 0, 255, 0, 0, 255, 255];
        let d = decode_any(&rgba_tiff(2, 1, &px, 2)).unwrap();
        assert_eq!(d.frames[0].bmp.px, vec![0xFFFF0000, 0xFF0000FF]);
    }

    #[test]
    fn associated_alpha_is_not_premultiplied_twice() {
        // 同样的字节：声明"已预乘"时原样保留，声明"未预乘"时才做预乘
        let px = [64, 32, 0, 128, 10, 20, 30, 255];
        let assoc = decode_any(&rgba_tiff(2, 1, &px, 1)).unwrap();
        assert_eq!(assoc.frames[0].bmp.px, vec![0x80402000, 0xFF0A141E]);
        let straight = decode_any(&rgba_tiff(2, 1, &px, 2)).unwrap();
        assert_eq!(straight.frames[0].bmp.px[0], 0x80201000);
    }
}
