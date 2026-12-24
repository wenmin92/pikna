//! AVIF：ravif（rav1e + avif-serialize，纯 Rust；BSD-3-Clause）。
//! 选型与体积/速度测量见 issue #24 的评估，抬预算的拍板见 #30。
//!
//! 已知的遗漏：ravif 不写 ICC 配置文件（颜色空间只按 BT.709 系的矩阵系数标记），
//! 宽色域的图转成 AVIF 会丢配置文件；EXIF 能带。ICC 的缺口登记在 issue #24。

use ravif::{Encoder as RavEncoder, Img};
use rgb::FromSlice;

use super::Options;
use pikna_raster::Bitmap;

use crate::i18n::reason;

pub fn encode(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    let quality = f32::from(opts.avif_quality.clamp(1, 100));
    let mut enc = RavEncoder::new()
        .with_quality(quality)
        .with_alpha_quality(quality)
        .with_speed(opts.avif_speed.clamp(1, 10));
    if let Some(meta) = &opts.meta {
        if let Some(exif) = &meta.exif {
            enc = enc.with_exif(exif.clone());
        }
    }
    let (w, h) = (bmp.w, bmp.h);
    let done = if bmp.opaque {
        // 灰度位图也按 RGB 给：AV1 是 Y'CbCr，没有单独的灰度存法（与有损 WebP 同理）
        enc.encode_rgb(Img::new(bmp.to_rgb8_over(0).as_rgb(), w, h))
    } else {
        enc.encode_rgba(Img::new(bmp.to_rgba8().as_rgba(), w, h))
    };
    done.map(|out| out.avif_file)
        .map_err(|e| format!("AVIF: {}", reason::library(&e.to_string())))
}
