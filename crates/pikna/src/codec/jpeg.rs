//! JPEG：zune-jpeg 解码，按 EXIF 方向校正，并带出 EXIF 与 ICC 配置文件。

use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
#[cfg(feature = "dds")]
use zune_jpeg::zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use pikna_raster::Bitmap;

use super::{check, check_size, exif, fail_debug, Decoded, Error};
use crate::i18n::{tr, tr_fmt};
use crate::lossless;
use crate::meta::{self, iptc, Metadata};

/// 解码出的 JPEG，方向尚未校正。
pub struct Unrotated {
    pub bmp: Bitmap,
    /// 文件自带的 EXIF 方向（没有则为 `None`）。
    pub orientation: Option<u8>,
    /// 元数据，其中 EXIF 的方向已按“像素摆正之后”改好（见 [`exif::portable`]）。
    pub meta: Metadata,
}

/// 文件里的注释段，读成文字（多数是 ASCII；不是合法的 UTF-8 就把坏字节换掉）。
fn comment_notes(data: &[u8]) -> Vec<(String, String)> {
    lossless::comments(data)
        .into_iter()
        .filter_map(|c| meta::note(tr("注释"), &String::from_utf8_lossy(c).replace('\0', "")))
        .take(meta::MAX_NOTES)
        .collect()
}

/// 注释读到这么多字节就不再往后收：一个注释段至多 64 KB，别让一堆注释段把内存吃光。
const COMMENT_BYTES: usize = 64 * 1024;

/// 文件里的注释合成一段文字（几段用换行隔开），保存时好原样带进新文件；
/// 一段也没有（或全是空白）就是 `None`。同样把坏字节换掉、去掉 NUL。
fn comment_text(data: &[u8]) -> Option<String> {
    let mut text = String::new();
    for part in lossless::comments(data) {
        let part = String::from_utf8_lossy(part).replace('\0', "");
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(part);
        if text.len() >= COMMENT_BYTES {
            break;
        }
    }
    (!text.is_empty()).then_some(text)
}

/// APP1 里 XMP 数据包的前缀。很大的 XMP 会拆出“扩展 XMP”（前缀不同），这里只要主包。
const XMP_PREFIX: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// APP13 里 Photoshop 图像资源的前缀，IPTC 就装在其中的 0x0404 号资源里。
const PHOTOSHOP_PREFIX: &[u8] = b"Photoshop 3.0\0";

/// 文件里的 XMP 数据包（不含前缀）；没有或大得离谱就是 `None`。
fn xmp_packet(data: &[u8]) -> Option<Vec<u8>> {
    lossless::segments(data, 0xE1)
        .into_iter()
        .find_map(|segment| segment.strip_prefix(XMP_PREFIX))
        .filter(|xmp| xmp.len() <= meta::MAX_XMP_BYTES)
        .map(<[u8]>::to_vec)
}

/// 文件里的 IPTC 数据（APP13 的 Photoshop 资源里取出来的）；没有或大得离谱就是 `None`。
fn iptc_stream(data: &[u8]) -> Option<Vec<u8>> {
    lossless::segments(data, 0xED)
        .into_iter()
        .find_map(|segment| iptc::in_photoshop(segment.strip_prefix(PHOTOSHOP_PREFIX)?))
        .filter(|iptc| iptc.len() <= meta::MAX_IPTC_BYTES)
        .map(<[u8]>::to_vec)
}

/// 一个字节至多装下多少个像素：JPEG 每个 8×8 的块至少要 1 位（直流系数），也就是 512 个像素；
/// 这里放宽一倍。头里写的尺寸比数据多出这么多，只能是头坏了（见 [`check_plausible`]）。
pub(super) const MAX_PIXELS_PER_BYTE: usize = 1024;

/// 头里声称的尺寸得和数据量对得上。位数据被截掉一截，解码器会照头里的尺寸把缺的部分填成灰色
/// ——头本身坏了（几个字节的位翻转就够）就成了几百 MiB、几秒钟的“灰图”，所以数据少到不可能的，
/// 一开始就说文件坏了。被截断的真文件不受影响：它头里的尺寸是对的，已有的数据足够多。
fn check_plausible(w: usize, h: usize, bytes: usize) -> Result<(), Error> {
    if w.saturating_mul(h) / MAX_PIXELS_PER_BYTE > bytes {
        return Err(Error::Failed(tr_fmt!(
            "JPEG: 文件已损坏（头里写着 {w}×{h}，整个文件却只有 {bytes} 字节）",
            w = w,
            h = h,
            bytes = bytes
        )));
    }
    Ok(())
}

/// 解码 JPEG，不做方向校正。
pub fn decode_unrotated(data: &[u8]) -> Result<Unrotated, Error> {
    // 有的编码器把子采样的基线 JPEG 写成“每个分量一个扫描”，zune-jpeg 解这种文件会把颜色错位：
    // 先整理成标准写法（单个交错扫描）再解；整理不了就按原样交给解码器。
    let repaired = lossless::needs_normalizing(data)
        .then(|| lossless::normalize(data).ok())
        .flatten();
    let data = repaired.as_deref().unwrap_or(data);
    let mut dec = JpegDecoder::new(ZCursor::new(data));
    dec.decode_headers().map_err(fail_debug("JPEG"))?;
    let info = dec
        .info()
        .ok_or_else(|| Error::Failed(tr("JPEG: 缺少头信息").into()))?;
    let (w, h) = (info.width as usize, info.height as usize);
    check_size(w, h)?;
    check_plausible(w, h, data.len())?;
    let pixels = dec.decode().map_err(fail_debug("JPEG"))?;
    let cs = dec
        .output_colorspace()
        .ok_or_else(|| Error::Failed(tr("JPEG: 未知色彩空间").into()))?;
    let bmp = match cs {
        ColorSpace::RGB => check(w, h, 3, pixels.len()).map(|_| Bitmap::from_rgb8(w, h, &pixels)),
        ColorSpace::RGBA => check(w, h, 4, pixels.len()).map(|_| Bitmap::from_rgba8(w, h, &pixels)),
        ColorSpace::Luma => check(w, h, 1, pixels.len()).map(|_| Bitmap::from_gray8(w, h, &pixels)),
        ColorSpace::LumaA => {
            check(w, h, 2, pixels.len()).map(|_| Bitmap::from_gray_alpha8(w, h, &pixels))
        }
        other => Err(Error::Failed(tr_fmt!(
            "JPEG: 暂不支持色彩空间 {other}",
            other = format!("{:?}", other)
        ))),
    }?;
    let raw_exif = dec.exif();
    let orientation = raw_exif.and_then(|e| exif::orientation(exif::tiff_data(e)));
    let meta = Metadata {
        exif: raw_exif.and_then(|e| exif::portable(e)),
        icc: dec.icc_profile(),
        notes: comment_notes(data),
        comment: comment_text(data),
        xmp: xmp_packet(data),
        iptc: iptc_stream(data),
        ..Metadata::default()
    };
    Ok(Unrotated {
        bmp,
        orientation,
        meta,
    })
}

/// 取出一个四分量 JPEG 里的原始数据（每个像素四个字节，按文件里分量的次序），不换算成 RGB。
/// 魔兽争霸 III 的 BLP 把 B、G、R、A 四个通道当作 JPEG 的四个分量存放：要原样拿到
/// 它们自己处理，走 [`decode_unrotated`] 就被当成 CMYK 换算掉了。返回 `(宽, 高, 像素)`。
#[cfg(feature = "dds")]
pub(super) fn decode_four_components(data: &[u8]) -> Result<(usize, usize, Vec<u8>), Error> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::CMYK);
    let mut dec = JpegDecoder::new_with_options(ZCursor::new(data), options);
    dec.decode_headers().map_err(fail_debug("JPEG"))?;
    let info = dec
        .info()
        .ok_or_else(|| Error::Failed(tr("JPEG: 缺少头信息").into()))?;
    if info.components != 4 {
        return Err(Error::Failed(tr_fmt!(
            "JPEG: 要四个分量，这个有 {} 个",
            info.components
        )));
    }
    let (w, h) = (info.width as usize, info.height as usize);
    check_size(w, h)?;
    check_plausible(w, h, data.len())?;
    let pixels = dec.decode().map_err(fail_debug("JPEG"))?;
    check(w, h, 4, pixels.len())?;
    Ok((w, h, pixels))
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let Unrotated {
        bmp,
        orientation,
        meta,
    } = decode_unrotated(data)?;
    let orientation = orientation.unwrap_or(1);
    let mut d = Decoded::still("JPEG", bmp.oriented(orientation));
    d.meta = meta;
    d.jpeg_orientation = Some(orientation);
    Ok(d)
}
