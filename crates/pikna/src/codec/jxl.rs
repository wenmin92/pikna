//! JPEG XL：jxl-oxide 解码。只取第一帧，统一转到 sRGB，并应用图像头里的方向。

use std::io::Cursor;
use std::sync::OnceLock;

use ::jxl_oxide::{EnumColourEncoding, JxlImage, JxlThreadPool, RenderingIntent};
use pikna_raster::Bitmap;

use super::{check, check_size, fail, Decoded, Error};
use crate::i18n::{tr, tr_fmt};

/// 全程序共用一个线程池：解码一张大图时各核并行，省得每次都新建线程。
fn pool() -> JxlThreadPool {
    static POOL: OnceLock<JxlThreadPool> = OnceLock::new();
    POOL.get_or_init(|| JxlThreadPool::rayon(None)).clone()
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let mut image = JxlImage::builder()
        .pool(pool())
        .read(Cursor::new(data))
        .map_err(fail("JPEG XL"))?;
    check_size(image.width() as usize, image.height() as usize)?;
    let format = image.pixel_format();
    if format.has_black() {
        return Err(Error::Failed(tr("JPEG XL: 暂不支持 CMYK").into()));
    }
    // 统一输出 sRGB；灰度图保持单通道
    if !format.is_grayscale() {
        image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
    }
    let render = image.render_frame(0).map_err(fail("JPEG XL"))?;
    let orientation = u8::try_from(render.orientation()).unwrap_or(1);
    let mut stream = render.stream();
    let (w, h) = (stream.width() as usize, stream.height() as usize);
    let channels = stream.channels() as usize;
    check_size(w, h)?;
    let mut buf = vec![0u8; w * h * channels];
    stream.write_to_buffer::<u8>(&mut buf);
    let bmp = match channels {
        1 => check(w, h, 1, buf.len()).map(|_| Bitmap::from_gray8(w, h, &buf)),
        2 => check(w, h, 2, buf.len()).map(|_| Bitmap::from_gray_alpha8(w, h, &buf)),
        3 => check(w, h, 3, buf.len()).map(|_| Bitmap::from_rgb8(w, h, &buf)),
        4 => check(w, h, 4, buf.len()).map(|_| Bitmap::from_rgba8(w, h, &buf)),
        n => Err(Error::Failed(tr_fmt!("JPEG XL: 不支持 {n} 个通道", n = n))),
    }?;
    Ok(Decoded::still("JPEG XL", bmp.oriented(orientation)))
}
