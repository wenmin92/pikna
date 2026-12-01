//! WebP：image-webp 解码（有损 / 无损 / 带 alpha / 动画）。

use std::io::Cursor;

use ::image_webp::{DecodingError, WebPDecoder};
use pikna_raster::Bitmap;

use super::anim::{check_canvas, Sink};
use super::{check_size, exif, fail, Decoded, Error};
use crate::i18n::tr;
use crate::meta::{Metadata, MAX_XMP_BYTES};

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut dec = WebPDecoder::new(Cursor::new(data)).map_err(fail("WebP"))?;
    // 取 ICC、EXIF、XMP 时解码器按块头里写的大小先要一整块内存，再去读：块头被改成 4 GiB 就真的要 4 GiB。
    // 块不可能比文件还大，用文件的大小当上限
    dec.set_memory_limit(data.len());
    let (w, h) = dec.dimensions();
    let (w, h) = (w as usize, h as usize);
    check_size(w, h)?;
    if dec.is_animated() {
        check_canvas(w, h)?;
    }
    let alpha = dec.has_alpha();
    let size = dec
        .output_buffer_size()
        .ok_or_else(|| Error::Failed(tr("WebP: 图像尺寸过大").into()))?;
    let exif_data = dec.exif_metadata().ok().flatten();
    let orientation = exif::orientation_or_default(exif_data.as_deref());
    // 随图带走的 EXIF，方向已按“像素摆正之后”改好
    let meta = Metadata {
        exif: exif_data.as_deref().and_then(exif::portable),
        icc: dec.icc_profile().ok().flatten(),
        xmp: dec
            .xmp_metadata()
            .ok()
            .flatten()
            .filter(|xmp| xmp.len() <= MAX_XMP_BYTES),
        ..Metadata::default()
    };
    let to_bitmap = |buf: &[u8]| {
        if alpha {
            Bitmap::from_rgba8(w, h, buf)
        } else {
            Bitmap::from_rgb8(w, h, buf)
        }
        .oriented(orientation)
    };
    let mut buf = vec![0u8; size];
    if !dec.is_animated() {
        dec.read_image(&mut buf).map_err(fail("WebP"))?;
        let mut d = Decoded::still("WebP", to_bitmap(&buf));
        d.meta = meta;
        return Ok(d);
    }
    let mut sink = Sink::new();
    for _ in 0..dec.num_frames() {
        // 解码器返回的已是合成后的整幅画面
        let ms = match dec.read_frame(&mut buf) {
            Ok(ms) => ms,
            Err(DecodingError::NoMoreFrames) => break,
            Err(e) if sink.is_empty() => return Err(fail("WebP")(e)),
            Err(_) => {
                sink.mark_incomplete();
                break;
            }
        };
        if !sink.push(to_bitmap(&buf), ms) {
            break;
        }
    }
    let mut d = sink
        .finish("WebP")
        .ok_or_else(|| Error::Failed(tr("WebP: 动画不含任何帧").into()))?;
    d.meta = meta;
    Ok(d)
}
