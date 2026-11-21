//! JPEG：基线编码，一段交错扫描，霍夫曼表按图像优化；透明处叠在背景色上，灰度图存单通道。
//!
//! 霍夫曼表优化能让文件小 2%–40%（质量越低、画面越平滑省得越多），保存前预览要给的体积数字
//! 因此更有意义。但上游编码库一开这个选项，就改成每个颜色分量各写一段扫描（非交错）：
//! 合乎规范，可是不少解码器读不对——包括本程序自己用的 zune-jpeg：宽度不是 16 的倍数的
//! 4:2:0 图（质量低于 90 时用）会满屏绿色条纹。所以用的是 vendor/jpeg-encoder，
//! 它修补成与 libjpeg 的 -optimize 一样：表按图像做，仍然是一段交错扫描。

use imago_raster::Bitmap;
use jpeg_encoder::{rgb_to_ycbcr, ChromaSubsamplingMethod, Encoder, ImageBuffer, JpegColorType};

use super::Options;
use crate::meta::Model;

/// 逐行把位图交给编码器，不必先整块转成 RGB。
struct Rows<'a> {
    bmp: &'a Bitmap,
    gray: bool,
}

impl ImageBuffer for Rows<'_> {
    fn get_jpeg_color_type(&self) -> JpegColorType {
        if self.gray {
            JpegColorType::Luma
        } else {
            JpegColorType::Ycbcr
        }
    }

    fn width(&self) -> u16 {
        self.bmp.w as u16
    }

    fn height(&self) -> u16 {
        self.bmp.h as u16
    }

    fn fill_buffers(&self, y: u16, buffers: &mut [Vec<u8>; 4]) {
        let w = self.bmp.w;
        let row = &self.bmp.px[y as usize * w..(y as usize + 1) * w];
        if self.gray {
            buffers[0].extend(row.iter().map(|&p| p as u8));
            return;
        }
        for &p in row {
            let (luma, cb, cr) = rgb_to_ycbcr((p >> 16) as u8, (p >> 8) as u8, p as u8);
            buffers[0].push(luma);
            buffers[1].push(cb);
            buffers[2].push(cr);
        }
    }
}

pub fn encode(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    write(bmp, opts, true)
}

/// 用标准霍夫曼表编码：只拿来在测试里对照——两种写法解出来的像素必须一模一样。
#[cfg(test)]
pub(super) fn encode_with_standard_tables(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    write(bmp, opts, false)
}

fn write(bmp: &Bitmap, opts: &Options, optimize: bool) -> Result<Vec<u8>, String> {
    if bmp.w > u16::MAX as usize || bmp.h > u16::MAX as usize {
        return Err(format!(
            "JPEG 最大 65535×65535，这张图是 {}×{}",
            bmp.w, bmp.h
        ));
    }
    // JPEG 没有透明度：先叠到背景色上（不透明的图不会复制）
    let flat;
    let bmp = if bmp.opaque {
        bmp
    } else {
        flat = bmp.flattened(opts.background);
        &flat
    };
    let gray = bmp.is_gray();
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, opts.jpeg_quality.clamp(1, 100));
    enc.set_optimized_huffman_tables(optimize);
    enc.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
    if let Some(meta) = &opts.meta {
        // 装不下的（单个 APP 段最多 64 KB）就不带：元数据丢了不该让整张图保存失败
        if let Some(exif) = &meta.exif {
            let _ = enc.add_exif_metadata(exif);
        }
        let model = if gray { Model::Gray } else { Model::Rgb };
        if let Some(icc) = meta.icc_for(model) {
            let _ = enc.add_icc_profile(icc);
        }
    }
    enc.encode_image(Rows { bmp, gray })
        .map_err(|e| format!("JPEG: {e}"))?;
    Ok(out)
}
