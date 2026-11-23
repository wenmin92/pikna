//! JPEG：默认是基线编码，一段交错扫描，霍夫曼表按图像优化；透明处叠在背景色上，灰度图存单通道。
//! 可选渐进式（先模糊后清晰）、指定色度采样，以及“文件不超过多大”（在质量上二分，见 [`fit`]）。
//!
//! 霍夫曼表优化能让文件小 2%–40%（质量越低、画面越平滑省得越多），保存前预览要给的体积数字
//! 因此更有意义。但上游编码库一开这个选项，就改成每个颜色分量各写一段扫描（非交错）：
//! 合乎规范，可是不少解码器读不对——包括本程序自己用的 zune-jpeg：宽度不是 16 的倍数的
//! 4:2:0 图（质量低于 90 时用）会满屏绿色条纹。所以用的是 vendor/jpeg-encoder，
//! 它修补成与 libjpeg 的 -optimize 一样：表按图像做，仍然是一段交错扫描。
//! （渐进式本来就是每个分量各自成扫描，按规范写的，各解码器都读得对。）

use std::borrow::Cow;

use jpeg_encoder::{
    rgb_to_ycbcr, ChromaSubsamplingMethod, Encoder, ImageBuffer, JpegColorType, SamplingFactor,
};
use pikna_raster::Bitmap;

use super::{Options, Sampling};
use crate::lossless;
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

impl Sampling {
    /// 编码器里对应的采样因子；`Auto` 交给编码器自己按质量定。
    fn factor(self) -> Option<SamplingFactor> {
        match self {
            Sampling::Auto => None,
            Sampling::Full => Some(SamplingFactor::F_1_1),
            Sampling::Half => Some(SamplingFactor::F_2_1),
            Sampling::Quarter => Some(SamplingFactor::F_2_2),
        }
    }
}

/// 编码。设了大小上限（[`Options::jpeg_max_bytes`]）时同时交回实际用的质量。
pub fn encode(bmp: &Bitmap, opts: &Options) -> Result<(Vec<u8>, Option<u8>), String> {
    let bmp = prepared(bmp, opts)?;
    let top = opts.jpeg_quality.clamp(1, 100);
    match opts.jpeg_max_bytes {
        None => write(&bmp, opts, top, true).map(|bytes| (bytes, None)),
        Some(max) => fit(max, top, |q| write(&bmp, opts, q, true))
            .map(|(bytes, quality)| (bytes, Some(quality))),
    }
}

/// 用标准霍夫曼表编码：只拿来在测试里对照——两种写法解出来的像素必须一模一样。
#[cfg(test)]
pub(super) fn encode_with_standard_tables(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    let bmp = prepared(bmp, opts)?;
    write(&bmp, opts, opts.jpeg_quality.clamp(1, 100), false)
}

/// 找一个不超过 `max` 字节的最高质量（至多 `top`）：先试 `top`，行就用它；不行再在 1..`top` 里二分。
/// 文件大小随质量单调上升（偶有一两个质量打破，也只是少用了一点余量），所以最多编 8 回。
/// 连质量 1 也超出时，交回质量 1 的成品，由调用方拿它的大小去比。
pub(super) fn fit(
    max: u64,
    top: u8,
    mut encode_at: impl FnMut(u8) -> Result<Vec<u8>, String>,
) -> Result<(Vec<u8>, u8), String> {
    let fits = |bytes: &[u8]| bytes.len() as u64 <= max;
    let first = encode_at(top)?;
    if fits(&first) {
        return Ok((first, top));
    }
    // `last` 是最近一次超出的成品：一个都不合格时，最后试的就是质量 1，它就是答案
    let (mut last, mut best) = (first, None);
    let (mut lo, mut hi) = (1, top - 1);
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let bytes = encode_at(mid)?;
        if fits(&bytes) {
            best = Some((bytes, mid));
            lo = mid + 1;
        } else {
            last = bytes;
            hi = mid - 1;
        }
    }
    Ok(best.unwrap_or((last, 1)))
}

/// 检查尺寸，并把透明处叠到背景色上（JPEG 没有透明度；不透明的图不会复制）。
fn prepared<'a>(bmp: &'a Bitmap, opts: &Options) -> Result<Cow<'a, Bitmap>, String> {
    if bmp.w > u16::MAX as usize || bmp.h > u16::MAX as usize {
        return Err(format!(
            "JPEG 最大 65535×65535，这张图是 {}×{}",
            bmp.w, bmp.h
        ));
    }
    Ok(if bmp.opaque {
        Cow::Borrowed(bmp)
    } else {
        Cow::Owned(bmp.flattened(opts.background))
    })
}

fn write(bmp: &Bitmap, opts: &Options, quality: u8, optimize: bool) -> Result<Vec<u8>, String> {
    let gray = bmp.is_gray();
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, quality);
    enc.set_optimized_huffman_tables(optimize);
    enc.set_progressive(opts.jpeg_progressive);
    if let Some(factor) = opts.jpeg_sampling.factor() {
        enc.set_sampling_factor(factor);
    }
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
    // 注释：明说了的用明说的，没说就跟着元数据走。在这里写进去（而不是编完再补），
    // 大小上限（`fit`）量的就是真正存出来的文件
    let comment = opts
        .comment
        .as_deref()
        .or_else(|| opts.meta.as_ref().and_then(|m| m.comment.as_deref()));
    match comment.filter(|text| !text.is_empty()) {
        Some(text) => {
            lossless::with_comment(&out, text).map_err(|e| format!("JPEG: 无法写入注释：{e}"))
        }
        None => Ok(out),
    }
}
