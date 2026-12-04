//! TIFF：灰度 / RGB / 带透明的 RGBA（非关联 alpha），LZW 压缩加水平差分预测，各家软件都认。

use std::io::Cursor;

use pikna_raster::Bitmap;
use tiff::encoder::colortype::{Gray8, RGB8, RGBA8};
use tiff::encoder::{Compression, Predictor, TiffEncoder};
use tiff::tags::{ExtraSamples, Tag};
use tiff::TiffError;

use super::Options;
use crate::i18n::reason;

pub fn encode(bmp: &Bitmap, _opts: &Options) -> Result<Vec<u8>, String> {
    write(bmp).map_err(|e| format!("TIFF: {}", reason::library(&e.to_string())))
}

fn write(bmp: &Bitmap) -> Result<Vec<u8>, TiffError> {
    let (w, h) = (bmp.w as u32, bmp.h as u32);
    let mut out = Cursor::new(Vec::new());
    let mut enc = TiffEncoder::new(&mut out)?
        .with_compression(Compression::Lzw)
        .with_predictor(Predictor::Horizontal);
    if bmp.is_gray() {
        enc.write_image::<Gray8>(w, h, &bmp.to_gray8())?;
    } else if bmp.opaque {
        enc.write_image::<RGB8>(w, h, &bmp.to_rgb8_over(0))?;
    } else {
        // 用 RGBA8（四个样本，差分预测的步长才对），再亲手把第四个样本标成“非关联 alpha”：
        // 库的 `extra_samples` 是在颜色样本之外再加样本，会让数据长度对不上
        let mut image = enc.new_image::<RGBA8>(w, h)?;
        image
            .encoder()
            .write_tag(Tag::ExtraSamples, &[ExtraSamples::UnassociatedAlpha][..])?;
        image.write_data(&bmp.to_rgba8())?;
    }
    Ok(out.into_inner())
}
