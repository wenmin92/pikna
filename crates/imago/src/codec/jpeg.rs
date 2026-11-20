//! JPEG：zune-jpeg 解码，按 EXIF 方向校正。

use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::JpegDecoder;

use imago_raster::Bitmap;

use super::{check, check_size, exif, fail_debug, Decoded, Error};

/// 解码 JPEG，返回尚未做方向校正的位图，以及文件自带的 EXIF 方向（没有则为 `None`）。
pub fn decode_unrotated(data: &[u8]) -> Result<(Bitmap, Option<u8>), Error> {
    let mut dec = JpegDecoder::new(ZCursor::new(data));
    dec.decode_headers().map_err(fail_debug("JPEG"))?;
    let info = dec
        .info()
        .ok_or_else(|| Error::Failed("JPEG: 缺少头信息".into()))?;
    let (w, h) = (info.width as usize, info.height as usize);
    check_size(w, h)?;
    let pixels = dec.decode().map_err(fail_debug("JPEG"))?;
    let cs = dec
        .output_colorspace()
        .ok_or_else(|| Error::Failed("JPEG: 未知色彩空间".into()))?;
    let bmp = match cs {
        ColorSpace::RGB => check(w, h, 3, pixels.len()).map(|_| Bitmap::from_rgb8(w, h, &pixels)),
        ColorSpace::RGBA => check(w, h, 4, pixels.len()).map(|_| Bitmap::from_rgba8(w, h, &pixels)),
        ColorSpace::Luma => check(w, h, 1, pixels.len()).map(|_| Bitmap::from_gray8(w, h, &pixels)),
        ColorSpace::LumaA => {
            check(w, h, 2, pixels.len()).map(|_| Bitmap::from_gray_alpha8(w, h, &pixels))
        }
        other => Err(Error::Failed(format!("JPEG: 暂不支持色彩空间 {other:?}"))),
    }?;
    let orientation = dec
        .exif()
        .and_then(|e| exif::orientation(exif::tiff_data(e)));
    Ok((bmp, orientation))
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let (bmp, orientation) = decode_unrotated(data)?;
    Ok(Decoded::still(
        "JPEG",
        bmp.oriented(orientation.unwrap_or(1)),
    ))
}
