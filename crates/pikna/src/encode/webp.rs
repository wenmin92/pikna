//! WebP：无损走 VP8L（`image-webp`），有损走 VP8（`webp-lossy`）。

use image_webp::{ColorType, WebPEncoder};
use webp_lossy::{Config, Encoder};

use super::Options;
use pikna_raster::Bitmap;

use crate::i18n::{reason, tr_fmt};
use crate::meta::Model;

/// WebP 单边最大像素数。
const MAX_EDGE: usize = 16384;

pub fn encode(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    if !opts.webp_lossless {
        return lossy(bmp, opts);
    }
    if bmp.w > MAX_EDGE || bmp.h > MAX_EDGE {
        return Err(tr_fmt!(
            "WebP 最大 {MAX_EDGE}×{MAX_EDGE}，这张图是 {w}×{h}",
            MAX_EDGE = MAX_EDGE,
            w = bmp.w,
            h = bmp.h
        ));
    }
    let (w, h) = (bmp.w as u32, bmp.h as u32);
    let mut out = Vec::new();
    let mut enc = WebPEncoder::new(&mut out);
    if let Some(meta) = &opts.meta {
        // 解码 WebP 得到的总是 RGB(A)，灰度图也一样，所以只带 RGB 的配置文件
        if let Some(icc) = meta.icc_for(Model::Rgb) {
            enc.set_icc_profile(icc.to_vec());
        }
        if let Some(exif) = &meta.exif {
            enc.set_exif_metadata(exif.clone());
        }
    }
    let done = if bmp.is_gray() {
        enc.encode(&bmp.to_gray8(), w, h, ColorType::L8)
    } else if bmp.opaque {
        enc.encode(&bmp.to_rgb8_over(0), w, h, ColorType::Rgb8)
    } else {
        enc.encode(&bmp.to_rgba8(), w, h, ColorType::Rgba8)
    };
    done.map_err(|e| format!("WebP: {}", reason::library(&e.to_string())))?;
    Ok(out)
}

/// VP8 比特流的单边上限（比 VP8L 少一）。
const MAX_LOSSY_EDGE: usize = webp_lossy::MAX_DIMENSION as usize;

/// 有损 WebP：转成 VP8 要求的 4:2:0，透明信息单独装进 ALPH。
fn lossy(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    if bmp.w > MAX_LOSSY_EDGE || bmp.h > MAX_LOSSY_EDGE {
        return Err(tr_fmt!(
            "有损 WebP 最大 {MAX_EDGE}×{MAX_EDGE}，这张图是 {w}×{h}",
            MAX_EDGE = MAX_LOSSY_EDGE,
            w = bmp.w,
            h = bmp.h
        ));
    }
    let mut enc = Encoder::new(Config::new(f32::from(opts.webp_quality.clamp(1, 100))));
    if let Some(meta) = &opts.meta {
        if let Some(icc) = meta.icc_for(Model::Rgb) {
            enc.set_icc_profile(icc.to_vec());
        }
        if let Some(exif) = &meta.exif {
            enc.set_exif(exif.clone());
        }
    }
    let (w, h) = (bmp.w as u32, bmp.h as u32);
    let done = if bmp.opaque {
        // 灰度位图也按 RGB 给：VP8 本身是 Y'CbCr，没有单独的灰度存法
        enc.encode_rgb(w, h, &bmp.to_rgb8_over(0))
    } else {
        enc.encode_rgba(w, h, &bmp.to_rgba8())
    };
    done.map_err(|e| format!("WebP: {}", reason::library(&e.to_string())))
}
