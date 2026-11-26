//! 像素：解图块（未压缩 / RLE / zlib），并把一块区域换成浮点的 RGBA（不预乘）。
//!
//! 图块都是 64×64 的小块，按需要解：合成一个条带时，只解和这个条带相交的那几块。

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::read::ZlibDecoder;

use super::color::{tables, Trc};
use super::doc::{Base, Compression, Doc, Rect, Sample, Tiles, TILE};

/// 最后一块图块没有“下一块的地址”可以用来估压缩数据的长度，按最坏的情形多留的字节。
const SLACK: usize = 16;

/// 一个图层区域里的像素：浮点、不预乘，已经换成合成用的编码。
pub(super) struct Patch {
    pub rect: Rect,
    pub px: Vec<[f32; 4]>,
}

/// 把字节换成浮点像素的规则。
pub(super) struct Layout<'a> {
    base: Base,
    alpha: bool,
    sample: Sample,
    /// 存的值是线性光吗。
    stored_linear: bool,
    target: Trc,
    /// 多字节的采样值是大端吗（版本 12 起；更早的版本原样存内存里的小端值）。
    big: bool,
    lut8: &'static [f32; 256],
    palette: &'a [[f32; 3]],
}

/// 这个文件里多字节的采样值是大端吗。
fn is_big_endian(doc: &Doc) -> bool {
    doc.version >= 12
}

impl Doc<'_> {
    pub(super) fn layout(&self, alpha: bool) -> Layout<'_> {
        let t = tables();
        let lut8 = match (self.linear, self.target) {
            (true, Trc::Linear) | (false, Trc::Perceptual) => &t.unit8,
            (true, Trc::Perceptual) => &t.encode8,
            (false, Trc::Linear) => &t.decode8,
        };
        Layout {
            base: self.base,
            alpha,
            sample: self.sample,
            stored_linear: self.linear,
            target: self.target,
            big: is_big_endian(self),
            lut8,
            palette: &self.pal,
        }
    }
}

impl Layout<'_> {
    fn channels(&self) -> usize {
        let color = match self.base {
            Base::Rgb => 3,
            Base::Gray | Base::Indexed => 1,
        };
        color + usize::from(self.alpha)
    }

    /// 一行像素的字节 → 浮点像素。`src` 刚好是 `dst.len()` 个像素。
    pub fn convert_row(&self, src: &[u8], dst: &mut [[f32; 4]]) {
        if self.sample == Sample::U8 {
            self.row8(src, dst);
        } else {
            self.row_wide(src, dst);
        }
    }

    fn row8(&self, src: &[u8], dst: &mut [[f32; 4]]) {
        let lut = self.lut8;
        let unit = |b: u8| f32::from(b) / 255.0;
        let pal = |i: u8| {
            self.palette
                .get(usize::from(i))
                .copied()
                .unwrap_or([0.0; 3])
        };
        match (self.base, self.alpha) {
            (Base::Rgb, false) => {
                for (d, s) in dst.iter_mut().zip(src.chunks_exact(3)) {
                    *d = [
                        lut[usize::from(s[0])],
                        lut[usize::from(s[1])],
                        lut[usize::from(s[2])],
                        1.0,
                    ];
                }
            }
            (Base::Rgb, true) => {
                for (d, s) in dst.iter_mut().zip(src.chunks_exact(4)) {
                    *d = [
                        lut[usize::from(s[0])],
                        lut[usize::from(s[1])],
                        lut[usize::from(s[2])],
                        unit(s[3]),
                    ];
                }
            }
            (Base::Gray, false) => {
                for (d, s) in dst.iter_mut().zip(src.iter()) {
                    let v = lut[usize::from(*s)];
                    *d = [v, v, v, 1.0];
                }
            }
            (Base::Gray, true) => {
                for (d, s) in dst.iter_mut().zip(src.chunks_exact(2)) {
                    let v = lut[usize::from(s[0])];
                    *d = [v, v, v, unit(s[1])];
                }
            }
            (Base::Indexed, false) => {
                for (d, s) in dst.iter_mut().zip(src.iter()) {
                    let c = pal(*s);
                    *d = [c[0], c[1], c[2], 1.0];
                }
            }
            (Base::Indexed, true) => {
                for (d, s) in dst.iter_mut().zip(src.chunks_exact(2)) {
                    let c = pal(s[0]);
                    *d = [c[0], c[1], c[2], unit(s[1])];
                }
            }
        }
    }

    /// 位深更高的像素：逐个通道读，慢一些，但这种图少见。
    fn row_wide(&self, src: &[u8], dst: &mut [[f32; 4]]) {
        let size = self.sample.bytes();
        let channels = self.channels();
        let t = tables();
        let from = if self.stored_linear {
            Trc::Linear
        } else {
            Trc::Perceptual
        };
        for (d, px) in dst.iter_mut().zip(src.chunks_exact(size * channels)) {
            let read = |i: usize| read_sample(self.sample, &px[i * size..(i + 1) * size], self.big);
            let color = |v: f32| {
                if v.is_finite() {
                    t.convert(v, from, self.target)
                } else {
                    0.0
                }
            };
            let alpha = if self.alpha {
                finite_unit(read(channels - 1))
            } else {
                1.0
            };
            *d = match self.base {
                Base::Rgb => [color(read(0)), color(read(1)), color(read(2)), alpha],
                Base::Gray | Base::Indexed => {
                    let v = color(read(0));
                    [v, v, v, alpha]
                }
            };
        }
    }
}

/// 夹到 0..1，算不出的（NaN）当 0。
fn finite_unit(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 读一个采样值（`big`：大端，否则小端），归一到 0..1（浮点图像可以超出）。
/// `b` 必须刚好是 `sample.bytes()` 个字节。
fn read_sample(sample: Sample, b: &[u8], big: bool) -> f32 {
    // 统一成大端的字节序再读
    let mut ordered = [0u8; 8];
    let n = sample.bytes();
    ordered[..n].copy_from_slice(&b[..n]);
    if !big {
        ordered[..n].reverse();
    }
    let b = &ordered;
    match sample {
        Sample::U8 => f32::from(b[0]) / 255.0,
        Sample::U16 => f32::from(u16::from_be_bytes([b[0], b[1]])) / 65535.0,
        Sample::U32 => {
            (f64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) / 4_294_967_295.0) as f32
        }
        Sample::Half => half_to_f32(u16::from_be_bytes([b[0], b[1]])),
        Sample::Float => f32::from_bits(u32::from_be_bytes([b[0], b[1], b[2], b[3]])),
        Sample::Double => f64::from_bits(u64::from_be_bytes(*b)) as f32,
    }
}

/// IEEE 754 半精度 → 单精度。
fn half_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1f);
    let frac = u32::from(h & 0x3ff);
    let bits = match exp {
        0 if frac == 0 => sign,
        0 => {
            // 次正规数：把尾数左移到最高位是 1，指数相应减
            let mut e = 127 - 15 + 1;
            let mut f = frac;
            while f & 0x400 == 0 {
                f <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((f & 0x3ff) << 13)
        }
        31 => sign | 0x7f80_0000 | (frac << 13),
        _ => sign | ((exp + 127 - 15) << 23) | (frac << 13),
    };
    f32::from_bits(bits)
}

/// 解一个图块，得到 `宽×高×bpp` 个字节；数据坏了或被截断给 `None`。
fn decode_tile(doc: &Doc, t: &Tiles, index: usize, tw: usize, th: usize) -> Option<Vec<u8>> {
    let want = tw * th * t.bpp;
    let start = *t.offsets.get(index)?;
    let data = doc.data;
    if start == 0 || start >= data.len() {
        return None;
    }
    // 压缩的图块长度没有记，用下一块的起点估；最后一块（或顺序乱了）就按最坏的情形留够
    let limit = match t.offsets.get(index + 1) {
        Some(&next) if next > start => next,
        _ => start.saturating_add(want + want / 2 + SLACK),
    }
    .min(data.len());
    let mut out = vec![0u8; want];
    match doc.compression {
        Compression::None => {
            out.copy_from_slice(data.get(start..start + want)?);
        }
        Compression::Rle => {
            if !rle(&data[start..limit], &mut out, t.bpp) {
                return None;
            }
        }
        Compression::Zlib => {
            let mut zlib = ZlibDecoder::new(&data[start..limit]).take(want as u64);
            let mut got = 0;
            while got < want {
                match zlib.read(&mut out[got..]) {
                    Ok(0) | Err(_) => return None,
                    Ok(n) => got += n,
                }
            }
        }
    }
    Some(out)
}

/// RLE：每个字节位置单独一条流（先是所有像素的第一个字节，再是第二个字节……）。
/// 操作码 0–126：重复 n+1 次；127：长重复（后跟 2 字节次数）；128：长的原样拷贝（后跟 2 字节长度）；
/// 129–255：原样拷贝 256−n 个字节。
fn rle(src: &[u8], out: &mut [u8], bpp: usize) -> bool {
    let pixels = out.len() / bpp;
    let mut at = 0usize;
    let next = |at: &mut usize| -> Option<u8> {
        let b = *src.get(*at)?;
        *at += 1;
        Some(b)
    };
    for plane in 0..bpp {
        let mut left = pixels;
        let mut dst = plane;
        while left > 0 {
            let Some(op) = next(&mut at) else {
                return false;
            };
            let mut len = if op >= 128 {
                256 - usize::from(op)
            } else {
                usize::from(op) + 1
            };
            if len == 128 {
                let (Some(hi), Some(lo)) = (next(&mut at), next(&mut at)) else {
                    return false;
                };
                len = (usize::from(hi) << 8) | usize::from(lo);
            }
            if len > left {
                return false;
            }
            if op >= 128 {
                let Some(run) = src.get(at..at + len) else {
                    return false;
                };
                at += len;
                for &b in run {
                    out[dst] = b;
                    dst += bpp;
                }
            } else {
                let Some(v) = next(&mut at) else { return false };
                for _ in 0..len {
                    out[dst] = v;
                    dst += bpp;
                }
            }
            left -= len;
        }
    }
    true
}

/// 逐行走一遍 `rect` 覆盖的像素：解需要的图块，把每个图块里落在 `rect` 内的每一行交给 `f`
/// （这一行的字节、在 `rect` 里的横纵位置、像素个数）。`rect` 必须在这块像素阵列之内。
fn walk(
    doc: &Doc,
    t: &Tiles,
    origin: (i64, i64),
    rect: Rect,
    broken: &AtomicBool,
    mut f: impl FnMut(&[u8], usize, usize, usize),
) {
    if rect.is_empty() {
        return;
    }
    let x0 = (rect.x0 - origin.0) as usize;
    let y0 = (rect.y0 - origin.1) as usize;
    let x1 = x0 + rect.w();
    let y1 = y0 + rect.h();
    let across = t.across();
    for ty in y0 / TILE..=(y1 - 1) / TILE {
        for tx in x0 / TILE..=(x1 - 1) / TILE {
            let (tile_x, tile_y) = (tx * TILE, ty * TILE);
            let tw = (t.w - tile_x).min(TILE);
            let th = (t.h - tile_y).min(TILE);
            let Some(bytes) = decode_tile(doc, t, ty * across + tx, tw, th) else {
                broken.store(true, Ordering::Relaxed);
                continue;
            };
            let (cx0, cx1) = (x0.max(tile_x), x1.min(tile_x + tw));
            let (cy0, cy1) = (y0.max(tile_y), y1.min(tile_y + th));
            for y in cy0..cy1 {
                let from = ((y - tile_y) * tw + (cx0 - tile_x)) * t.bpp;
                let to = ((y - tile_y) * tw + (cx1 - tile_x)) * t.bpp;
                f(&bytes[from..to], cx0 - x0, y - y0, cx1 - cx0);
            }
        }
    }
}

/// 读图层在 `rect`（画布坐标，必须在图层范围内）里的像素。
pub(super) fn load_patch(
    doc: &Doc,
    t: &Tiles,
    origin: (i64, i64),
    alpha: bool,
    rect: Rect,
    broken: &AtomicBool,
) -> Patch {
    let layout = doc.layout(alpha);
    let w = rect.w();
    let mut px = vec![[0.0f32; 4]; w * rect.h()];
    walk(doc, t, origin, rect, broken, |src, dx, dy, n| {
        let at = dy * w + dx;
        layout.convert_row(src, &mut px[at..at + n]);
    });
    Patch { rect, px }
}

/// 读蒙版在 `rect` 里的值（0..1）；蒙版没盖到的地方是 0。
pub(super) fn load_mask(
    doc: &Doc,
    t: &Tiles,
    origin: (i64, i64),
    rect: Rect,
    broken: &AtomicBool,
) -> Vec<f32> {
    let w = rect.w();
    let mut out = vec![0.0f32; w * rect.h()];
    let inner = rect.intersect(&Rect::new(origin.0, origin.1, t.w, t.h));
    if inner.is_empty() {
        return out;
    }
    let sample = doc.sample;
    let big = is_big_endian(doc);
    walk(doc, t, origin, inner, broken, |src, dx, dy, n| {
        let at = (dy + (inner.y0 - rect.y0) as usize) * w + dx + (inner.x0 - rect.x0) as usize;
        for (slot, b) in out[at..at + n]
            .iter_mut()
            .zip(src.chunks_exact(sample.bytes()))
        {
            *slot = finite_unit(read_sample(sample, b, big));
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rle_decodes_runs_and_literals_per_plane() {
        // 2 个像素 × 2 字节：第一条流 [7,7]（长度 2 的重复），第二条流 [1,2]（长度 2 的原样）
        let mut out = [0u8; 4];
        assert!(rle(&[1, 7, 254, 1, 2], &mut out, 2));
        assert_eq!(out, [7, 1, 7, 2]);
        // 长重复：127 + 2 字节次数
        let mut long = vec![0u8; 300];
        assert!(rle(&[127, 1, 44, 9], &mut long, 1));
        assert!(long.iter().all(|&b| b == 9));
        // 长原样拷贝：128 + 2 字节长度
        let literal: Vec<u8> = (0..200u32).map(|i| i as u8).collect();
        let mut src = vec![128, 0, 200];
        src.extend_from_slice(&literal);
        let mut out = vec![0u8; 200];
        assert!(rle(&src, &mut out, 1));
        assert_eq!(out, literal);
    }

    #[test]
    fn rle_rejects_overruns_and_truncation() {
        let mut out = [0u8; 4];
        assert!(!rle(&[9, 1], &mut out, 1), "重复次数超过剩余像素");
        assert!(!rle(&[3], &mut out, 1), "缺少重复的值");
        assert!(!rle(&[254, 1], &mut out, 1), "原样拷贝被截断");
        assert!(!rle(&[], &mut out, 1));
        assert!(!rle(&[127, 1], &mut out, 1), "长重复缺次数");
    }

    #[test]
    fn half_floats_convert_exactly() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0), 0.0);
        assert_eq!(half_to_f32(0x0001), 2.0f32.powi(-24));
        assert_eq!(half_to_f32(0x0200), 2.0f32.powi(-15));
        assert_eq!(half_to_f32(0x7bff), 65504.0);
        assert!(half_to_f32(0x7c00).is_infinite());
        assert!(half_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn little_endian_samples_are_read_for_old_versions() {
        let half = 32768.0 / 65535.0;
        assert_eq!(read_sample(Sample::U16, &[0x80, 0x00], true), half);
        assert_eq!(read_sample(Sample::U16, &[0x00, 0x80], false), half);
        assert_eq!(read_sample(Sample::Half, &[0x00, 0x3c], false), 1.0);
        assert_eq!(
            read_sample(Sample::Float, &0.25f32.to_le_bytes(), false),
            0.25
        );
        assert_eq!(
            read_sample(Sample::Double, &0.125f64.to_le_bytes(), false),
            0.125
        );
        // 单字节没有字节序
        assert_eq!(
            read_sample(Sample::U8, &[128], false),
            read_sample(Sample::U8, &[128], true)
        );
    }

    #[test]
    fn samples_normalize_to_unit_range() {
        assert_eq!(read_sample(Sample::U8, &[255], true), 1.0);
        assert_eq!(read_sample(Sample::U16, &[0xff, 0xff], true), 1.0);
        assert_eq!(read_sample(Sample::U32, &[0xff; 4], true), 1.0);
        assert_eq!(
            read_sample(Sample::Float, &0.25f32.to_be_bytes(), true),
            0.25
        );
        assert_eq!(
            read_sample(Sample::Double, &0.125f64.to_be_bytes(), true),
            0.125
        );
        assert_eq!(finite_unit(f32::NAN), 0.0);
        assert_eq!(finite_unit(7.0), 1.0);
    }
}
