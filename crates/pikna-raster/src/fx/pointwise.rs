//! 逐像素改色的滤镜：色彩校正、黑白、棕褐色、反色、色调分离、均衡化。
//!
//! 都在非预乘颜色上做：不透明像素直接改，半透明像素先还原、改完再预乘回去，alpha 不动。

use super::Adjust;
use crate::straight::{premultiply, unpremultiply};
use crate::{par, Bitmap};

/// 对每个像素的非预乘颜色做 `f`（输入输出都是 0..=255），alpha 不变。
pub(super) fn map_rgb<F>(bmp: &Bitmap, f: F) -> Bitmap
where
    F: Fn(u32, u32, u32) -> (u32, u32, u32) + Sync,
{
    let w = bmp.w;
    let mut px = vec![0u32; bmp.px.len()];
    par::rows(&mut px, w, |y, line| {
        let src = &bmp.px[y * w..(y + 1) * w];
        for (o, &p) in line.iter_mut().zip(src) {
            let a = p >> 24;
            *o = match a {
                // 全透明像素没有颜色可言
                0 => 0,
                255 => {
                    let (r, g, b) = f((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
                    0xFF00_0000 | r.min(255) << 16 | g.min(255) << 8 | b.min(255)
                }
                _ => {
                    let (r, g, b) = f(
                        unpremultiply((p >> 16) & 0xFF, a),
                        unpremultiply((p >> 8) & 0xFF, a),
                        unpremultiply(p & 0xFF, a),
                    );
                    a << 24
                        | premultiply(r.min(255), a) << 16
                        | premultiply(g.min(255), a) << 8
                        | premultiply(b.min(255), a)
                }
            };
        }
    });
    Bitmap {
        w,
        h: bmp.h,
        px,
        opaque: bmp.opaque,
    }
}

/// 色彩校正。顺序：亮度 → 对比度 → 伽马（一张查找表），再饱和度 → 色相（一个 3×3 矩阵）。
pub(super) fn adjust(bmp: &Bitmap, a: Adjust) -> Bitmap {
    let lut = tone_lut(a);
    let matrix = color_matrix(a);
    map_rgb(bmp, |r, g, b| {
        let (r, g, b) = match &lut {
            Some(l) => (
                u32::from(l[r as usize]),
                u32::from(l[g as usize]),
                u32::from(l[b as usize]),
            ),
            None => (r, g, b),
        };
        match &matrix {
            Some(m) => apply_matrix(m, r, g, b),
            None => (r, g, b),
        }
    })
}

/// 亮度、对比度、伽马合成的查找表；三项都是中性值时没有。
///
/// - 亮度 ±100 对应加减 127.5 个色阶；
/// - 对比度用常见的 `259·(C+255) / (255·(259−C))` 系数绕 128 拉伸，`C` 取 ±200；
/// - 伽马 `g`：`255·(v/255)^(1/g)`。
fn tone_lut(a: Adjust) -> Option<[u8; 256]> {
    let brightness = a.brightness.clamp(-100, 100);
    let contrast = a.contrast.clamp(-100, 100);
    let gamma = a.gamma.clamp(10, 300);
    if brightness == 0 && contrast == 0 && gamma == 100 {
        return None;
    }
    let offset = f64::from(brightness) * 255.0 / 200.0;
    let c = f64::from(contrast) * 2.0;
    let factor = 259.0 * (c + 255.0) / (255.0 * (259.0 - c));
    let inv_gamma = 100.0 / f64::from(gamma);
    let mut lut = [0u8; 256];
    for (v, o) in lut.iter_mut().enumerate() {
        let t = (factor * (v as f64 + offset - 128.0) + 128.0).clamp(0.0, 255.0);
        *o = (255.0 * (t / 255.0).powf(inv_gamma))
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    Some(lut)
}

/// 饱和度与色相合成的 3×3 矩阵（定点 Q16）；两项都是 0 时没有。
/// 矩阵取自 CSS 滤镜规范的 `saturate()` 与 `hue-rotate()`，先饱和度、后色相。
fn color_matrix(a: Adjust) -> Option<[[i32; 3]; 3]> {
    let saturation = a.saturation.clamp(-100, 100);
    let hue = a.hue.clamp(-180, 180);
    if saturation == 0 && hue == 0 {
        return None;
    }
    let s = 1.0 + f64::from(saturation) / 100.0;
    let (sin, cos) = f64::from(hue).to_radians().sin_cos();
    let sat = [
        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
    ];
    let rot = [
        [
            0.213 + cos * 0.787 - sin * 0.213,
            0.715 - cos * 0.715 - sin * 0.715,
            0.072 - cos * 0.072 + sin * 0.928,
        ],
        [
            0.213 - cos * 0.213 + sin * 0.143,
            0.715 + cos * 0.285 + sin * 0.140,
            0.072 - cos * 0.072 - sin * 0.283,
        ],
        [
            0.213 - cos * 0.213 - sin * 0.787,
            0.715 - cos * 0.715 + sin * 0.715,
            0.072 + cos * 0.928 + sin * 0.072,
        ],
    ];
    Some(std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let v: f64 = (0..3).map(|k| rot[i][k] * sat[k][j]).sum();
            (v * 65536.0).round() as i32
        })
    }))
}

#[inline]
fn apply_matrix(m: &[[i32; 3]; 3], r: u32, g: u32, b: u32) -> (u32, u32, u32) {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let ch = |row: &[i32; 3]| {
        ((row[0] * r + row[1] * g + row[2] * b + 0x8000) >> 16).clamp(0, 255) as u32
    };
    (ch(&m[0]), ch(&m[1]), ch(&m[2]))
}

/// 黑白：亮度取 ITU-R 601 的权重（与 Pillow 的 `convert("L")` 一致）。
pub(super) fn grayscale(bmp: &Bitmap) -> Bitmap {
    map_rgb(bmp, |r, g, b| {
        let l = (19595 * r + 38470 * g + 7471 * b + 0x8000) >> 16;
        (l, l, l)
    })
}

/// 棕褐色：常见的旧照片色调矩阵。
pub(super) fn sepia(bmp: &Bitmap) -> Bitmap {
    map_rgb(bmp, |r, g, b| {
        (
            ((393 * r + 769 * g + 189 * b + 500) / 1000).min(255),
            ((349 * r + 686 * g + 168 * b + 500) / 1000).min(255),
            ((272 * r + 534 * g + 131 * b + 500) / 1000).min(255),
        )
    })
}

pub(super) fn invert(bmp: &Bitmap) -> Bitmap {
    map_rgb(bmp, |r, g, b| (255 - r, 255 - g, 255 - b))
}

/// 色调分离：每个通道只保留 `levels` 个均匀分布的色阶。
pub(super) fn posterize(bmp: &Bitmap, levels: u32) -> Bitmap {
    let n = levels.clamp(2, 255) - 1;
    let mut lut = [0u32; 256];
    for (v, o) in lut.iter_mut().enumerate() {
        let k = (v as u32 * n + 127) / 255;
        *o = (k * 255 + n / 2) / n;
    }
    map_rgb(bmp, |r, g, b| {
        (lut[r as usize], lut[g as usize], lut[b as usize])
    })
}

/// 均衡化：把明度（最大的那个分量，即 HSV 的 V）的分布拉匀——累积分布当作映射表，
/// 最暗的明度落到 0、最亮的落到 255，中间按像素数均摊。三个分量按同一比例缩放，色相与饱和度不变，
/// 也不会越界。全透明的像素没有颜色，不进统计；整幅图只有一种明度时无从均衡，原样返回。
pub(super) fn equalize(bmp: &Bitmap) -> Bitmap {
    let mut hist = [0u64; 256];
    for &p in &bmp.px {
        let a = p >> 24;
        if a == 0 {
            continue;
        }
        let top = ((p >> 16) & 0xFF).max((p >> 8) & 0xFF).max(p & 0xFF);
        hist[unpremultiply(top, a) as usize] += 1;
    }
    let total: u64 = hist.iter().sum();
    let Some(first) = hist.iter().position(|&n| n > 0) else {
        return bmp.clone();
    };
    let (floor, span) = (hist[first], total - hist[first]);
    if span == 0 {
        return bmp.clone();
    }
    let mut lut = [0u32; 256];
    let mut seen = 0;
    for (v, n) in hist.iter().enumerate().skip(first) {
        seen += n;
        lut[v] = ((((seen - floor) * 255) + span / 2) / span) as u32;
    }
    map_rgb(bmp, |r, g, b| {
        let v = r.max(g).max(b);
        if v == 0 {
            return (0, 0, 0);
        }
        let t = lut[v as usize];
        (
            (r * t + v / 2) / v,
            (g * t + v / 2) / v,
            (b * t + v / 2) / v,
        )
    })
}

#[cfg(test)]
mod tests;
