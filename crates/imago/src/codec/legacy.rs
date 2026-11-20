//! 传统小格式：BMP / ICO / TGA / PNM / QOI，交给 image 库解码。

use ::image::{DynamicImage, ImageFormat};
use imago_raster::Bitmap;

use super::{check_size, fail, Decoded, Error};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Bmp,
    Ico,
    Tga,
    Pnm,
    Qoi,
}

impl Format {
    fn image_format(self) -> ImageFormat {
        match self {
            Format::Bmp => ImageFormat::Bmp,
            Format::Ico => ImageFormat::Ico,
            Format::Tga => ImageFormat::Tga,
            Format::Pnm => ImageFormat::Pnm,
            Format::Qoi => ImageFormat::Qoi,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Bmp => "BMP",
            Format::Ico => "ICO",
            Format::Tga => "TGA",
            Format::Pnm => "PNM",
            Format::Qoi => "QOI",
        }
    }
}

pub fn decode(data: &[u8], format: Format) -> Result<Decoded, Error> {
    let name = format.name();
    let img =
        ::image::load_from_memory_with_format(data, format.image_format()).map_err(fail(name))?;
    check_size(img.width() as usize, img.height() as usize)?;
    Ok(Decoded::still(name, to_bitmap(img)))
}

fn to_bitmap(img: DynamicImage) -> Bitmap {
    let (w, h) = (img.width() as usize, img.height() as usize);
    match img {
        DynamicImage::ImageLuma8(b) => Bitmap::from_gray8(w, h, b.as_raw()),
        DynamicImage::ImageLumaA8(b) => Bitmap::from_gray_alpha8(w, h, b.as_raw()),
        DynamicImage::ImageRgb8(b) => Bitmap::from_rgb8(w, h, b.as_raw()),
        DynamicImage::ImageRgba8(b) => Bitmap::from_rgba8(w, h, b.as_raw()),
        other if other.color().has_alpha() => Bitmap::from_rgba8(w, h, other.to_rgba8().as_raw()),
        other => Bitmap::from_rgb8(w, h, other.to_rgb8().as_raw()),
    }
}
