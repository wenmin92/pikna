//! TIFF：tiff 解码（LZW / Deflate / JPEG / CCITT 传真压缩；8 位与 16 位；
//! 灰度 / RGB / RGBA / CMYK）。只取第一页；ICC 配置文件、相机与曝光（EXIF）、XMP、IPTC 也取第一页的
//! （后三样的取法见 [`super::exif::tiff_file`]）。
//!
//! 已知限制：tiff 库不支持调色板 TIFF 与浮点 TIFF，这两类在 Windows 上由系统解码器兜底。

use std::io::Cursor;

use ::tiff::decoder::{Decoder, DecodingResult, Limits};
use ::tiff::tags::Tag;
use ::tiff::ColorType;
use pikna_raster::Bitmap;

use super::exif::{portable, tiff_file};
use super::icc::MAX_PROFILE;
use super::{check, check_size, fail, Decoded, Error, MAX_PIXELS};

// `Limits` 带 #[non_exhaustive]，外部 crate 只能先取默认值再改字段
#[allow(clippy::field_reassign_with_default)]
fn limits() -> Limits {
    let mut limits = Limits::default();
    // 默认 256 MiB 装不下大幅面扫描件；按像素上限放宽（16 位 RGBA 每像素 8 字节）
    limits.decoding_buffer_size = MAX_PIXELS * 8;
    limits
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut dec = Decoder::new(Cursor::new(data))
        .map_err(fail("TIFF"))?
        .with_limits(limits());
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
    // 嵌入的 ICC 配置文件（标签 34675）；读不出或大得离谱就当没有
    let icc = dec
        .find_tag_unsigned_vec::<u8>(Tag::IccProfile)
        .ok()
        .flatten()
        .filter(|p| p.len() <= MAX_PROFILE);
    let samples = to_u8(dec.read_image().map_err(fail("TIFF"))?)?;
    let bmp = to_bitmap(w, h, color, &samples, premultiplied)?;
    let mut d = Decoded::still("TIFF", bmp.oriented(orientation));
    d.meta.icc = icc;
    // 相机与曝光（EXIF）、XMP、IPTC：像素已按方向摆正，带走的 EXIF 里方向就是 1
    let found = tiff_file::read(data);
    d.meta.exif = found.exif.as_deref().and_then(portable);
    d.meta.xmp = found.xmp;
    d.meta.iptc = found.iptc;
    Ok(d)
}

/// 采样值 → 8 位（16 位取高字节）。
fn to_u8(img: DecodingResult) -> Result<Vec<u8>, Error> {
    match img {
        DecodingResult::U8(v) => Ok(v),
        DecodingResult::U16(v) => Ok(v.into_iter().map(|s| (s >> 8) as u8).collect()),
        _ => Err(Error::Failed("TIFF: 暂不支持浮点或 32 位以上的采样".into())),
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
        return Err(Error::Failed(format!("TIFF: 不支持 {bits} 位采样")));
    }
    let bits = bits as usize;
    let stride = (w * bits).div_ceil(8);
    if samples.len() < stride * h {
        return Err(Error::Failed("解码数据不完整".into()));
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
        other => Err(Error::Failed(format!("TIFF: 暂不支持的像素格式 {other:?}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decode as decode_any;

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
