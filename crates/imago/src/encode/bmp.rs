//! BMP：存 24 位 BGR；灰度与不超过 256 色的存 8 位索引色。自己写，不依赖任何库。
//!
//! BMP 没有通用的透明度：带透明的图像先叠到背景色上，免得不认 alpha 的程序把透明处显示成黑的。

use imago_raster::Bitmap;

use super::{palette, Options};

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
        return Err("BMP: 图像尺寸过大".into());
    }
    let too_big = |bytes: usize| {
        (FILE_HEADER + INFO_HEADER + 1024)
            .checked_add(bytes)
            .is_none_or(|n| n > u32::MAX as usize)
    };
    if let Some(ix) = palette::index(bmp, 256) {
        let stride = w.div_ceil(4) * 4;
        if too_big(stride * h) {
            return Err("BMP: 图像超过 4 GiB".into());
        }
        let mut out = headers(bmp, 8, 256, stride * h);
        for i in 0..256 {
            let c = ix.colors.get(i).copied().unwrap_or(0);
            out.extend_from_slice(&[c as u8, (c >> 8) as u8, (c >> 16) as u8, 0]);
        }
        for y in (0..h).rev() {
            out.extend_from_slice(&ix.pixels[y * w..(y + 1) * w]);
            out.resize(out.len() + (stride - w), 0);
        }
        return Ok(out);
    }
    let stride = (w * 3).div_ceil(4) * 4;
    if too_big(stride * h) {
        return Err("BMP: 图像超过 4 GiB".into());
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
