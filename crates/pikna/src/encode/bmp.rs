//! BMP：默认存 24 位 BGR；灰度与不超过 256 色的存索引色（2 色 1 位、16 色以内 4 位、其余 8 位）。
//! 用户指定了颜色数（[`Options::colors`]）时，颜色比它多的画面先减色。自己写，不依赖任何库。
//!
//! BMP 没有通用的透明度：带透明的图像先叠到背景色上，免得不认 alpha 的程序把透明处显示成黑的。

use pikna_raster::Bitmap;

use super::{palette, Options};
use crate::i18n::tr;

const FILE_HEADER: usize = 14;
const INFO_HEADER: usize = 40;

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// 文件头 + 信息头；`palette_len` 是调色板项数，`image_bytes` 是像素数据占的字节数。
fn headers(bmp: &Bitmap, bits: u16, palette_len: usize, image_bytes: usize) -> Vec<u8> {
    let offset = FILE_HEADER + INFO_HEADER + palette_len * 4;
    let mut out = Vec::with_capacity(offset + image_bytes);
    out.extend_from_slice(b"BM");
    put_u32(&mut out, (offset + image_bytes) as u32);
    put_u32(&mut out, 0);
    put_u32(&mut out, offset as u32);
    put_u32(&mut out, INFO_HEADER as u32);
    put_u32(&mut out, bmp.w as u32);
    put_u32(&mut out, bmp.h as u32); // 正数：自下而上存放
    put_u16(&mut out, 1);
    put_u16(&mut out, bits);
    put_u32(&mut out, 0); // BI_RGB
    put_u32(&mut out, image_bytes as u32);
    put_u32(&mut out, 2835); // 72 DPI
    put_u32(&mut out, 2835);
    put_u32(&mut out, palette_len as u32);
    put_u32(&mut out, 0);
    out
}

/// `colors` 项的调色板，BMP 里每像素存几位：1、4 或 8（BMP 没有 2 位的索引色）。
fn bits_for(colors: usize) -> u8 {
    match palette::bits_for(colors) {
        1 => 1,
        2 | 4 => 4,
        _ => 8,
    }
}

pub fn encode(bmp: &Bitmap, opts: &Options) -> Result<Vec<u8>, String> {
    let flat;
    let bmp = if bmp.opaque {
        bmp
    } else {
        flat = bmp.flattened(opts.background);
        &flat
    };
    let (w, h) = (bmp.w, bmp.h);
    if w > i32::MAX as usize || h > i32::MAX as usize {
        return Err(tr("BMP: 图像尺寸过大").into());
    }
    let too_big = |bytes: usize| {
        (FILE_HEADER + INFO_HEADER + 1024)
            .checked_add(bytes)
            .is_none_or(|n| n > u32::MAX as usize)
    };
    // 没要求颜色数：不超过 256 色才用索引色；要求了就按要求减（已经够少的原样索引）
    let indexed = match opts.palette_limit() {
        None => palette::index(bmp, 256),
        Some(n) => Some(palette::fit(bmp, n, opts.dither, opts.background, false)),
    };
    if let Some(ix) = indexed {
        let bits = bits_for(ix.colors.len());
        let packed = palette::pack(&ix.pixels, w, bits);
        let row_bytes = (w * usize::from(bits)).div_ceil(8);
        let stride = row_bytes.div_ceil(4) * 4;
        if too_big(stride * h) {
            return Err(tr("BMP: 图像超过 4 GiB").into());
        }
        let entries = 1usize << bits;
        let mut out = headers(bmp, u16::from(bits), entries, stride * h);
        for i in 0..entries {
            let c = ix.colors.get(i).copied().unwrap_or(0);
            out.extend_from_slice(&[c as u8, (c >> 8) as u8, (c >> 16) as u8, 0]);
        }
        for y in (0..h).rev() {
            out.extend_from_slice(&packed[y * row_bytes..(y + 1) * row_bytes]);
            out.resize(out.len() + (stride - row_bytes), 0);
        }
        return Ok(out);
    }
    let stride = (w * 3).div_ceil(4) * 4;
    if too_big(stride * h) {
        return Err(tr("BMP: 图像超过 4 GiB").into());
    }
    let mut out = headers(bmp, 24, 0, stride * h);
    let mut row = Vec::with_capacity(stride);
    for y in (0..h).rev() {
        row.clear();
        bmp.push_rgb8_row_over(y, 0, &mut row);
        for px in row.chunks_exact_mut(3) {
            px.swap(0, 2); // RGB → BGR
        }
        row.resize(stride, 0);
        out.extend_from_slice(&row);
    }
    Ok(out)
}
