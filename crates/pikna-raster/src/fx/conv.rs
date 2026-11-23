//! 邻域滤镜：浮雕、边缘（3×3 卷积）、马赛克与扩散。
//!
//! 卷积直接在预乘分量上算，alpha 不动，颜色压在 0..=alpha 之间；图像边缘的邻居取最近的像素。

use super::SHIFTS;
use crate::{par, Bitmap};

/// 扩散距离的上限：界面最多给到 50，更大的值（命令行）也按这个封顶。
pub(super) const MAX_DIFFUSE: usize = 100;

/// 浮雕：每个像素减去左上角的邻居，再抬到中灰。
pub(super) fn emboss(bmp: &Bitmap) -> Bitmap {
    convolve(bmp, [-1, 0, 0, 0, 1, 0, 0, 0, 0], 1, 128)
}

/// 边缘：中心八倍减去八个邻居，平坦处为黑，边缘处发亮。
pub(super) fn edges(bmp: &Bitmap) -> Bitmap {
    convolve(bmp, [-1, -1, -1, -1, 8, -1, -1, -1, -1], 1, 0)
}

/// 3×3 卷积：`(Σ 核·像素) / scale + offset`，逐颜色通道。核按行排，第一个对应左上角。
fn convolve(bmp: &Bitmap, kernel: [i32; 9], scale: i32, offset: i32) -> Bitmap {
    let (w, h) = (bmp.w, bmp.h);
    let mut px = vec![0u32; w * h];
    par::rows(&mut px, w, |y, line| {
        let rows = [y.saturating_sub(1), y, (y + 1).min(h - 1)];
        let src: [&[u32]; 3] = rows.map(|r| &bmp.px[r * w..(r + 1) * w]);
        for (x, o) in line.iter_mut().enumerate() {
            let cols = [x.saturating_sub(1), x, (x + 1).min(w - 1)];
            let a = (src[1][x] >> 24) as i32;
            let mut out = (a as u32) << 24;
            for s in [16u32, 8, 0] {
                let mut sum = 0i32;
                for (j, row) in src.iter().enumerate() {
                    for (i, &cx) in cols.iter().enumerate() {
                        sum += kernel[j * 3 + i] * ((row[cx] >> s) & 0xFF) as i32;
                    }
                }
                out |= ((sum / scale + offset).clamp(0, a) as u32) << s;
            }
            *o = out;
        }
    });
    Bitmap {
        w,
        h,
        px,
        opaque: bmp.opaque,
    }
}

/// 马赛克：每个 `block`×`block` 的方块（图像边缘的方块可能小一些）换成它的平均色。
pub(super) fn pixelate(bmp: &Bitmap, block: usize) -> Bitmap {
    let (w, h) = (bmp.w, bmp.h);
    let block = block.max(1);
    let mut px = vec![0u32; w * h];
    for top in (0..h).step_by(block) {
        let bottom = (top + block).min(h);
        for left in (0..w).step_by(block) {
            let right = (left + block).min(w);
            let n = ((bottom - top) * (right - left)) as u64;
            let mut sum = [0u64; 4];
            for y in top..bottom {
                for &p in &bmp.px[y * w + left..y * w + right] {
                    for (acc, s) in sum.iter_mut().zip(SHIFTS) {
                        *acc += u64::from((p >> s) & 0xFF);
                    }
                }
            }
            let mut avg = 0u32;
            for (acc, s) in sum.iter().zip(SHIFTS) {
                avg |= (((acc + n / 2) / n) as u32) << s;
            }
            for y in top..bottom {
                px[y * w + left..y * w + right].fill(avg);
            }
        }
    }
    Bitmap {
        w,
        h,
        px,
        opaque: bmp.opaque,
    }
}

/// 整数哈希（lowbias32）：相邻的输入给出看不出规律的输出。
fn hash(mut v: u32) -> u32 {
    v ^= v >> 16;
    v = v.wrapping_mul(0x7FEB_352D);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846C_A68B);
    v ^ (v >> 16)
}

/// 位置 `(x, y)` 的随机偏移，在半径 `d` 的圆内均匀地取。只看坐标，不依赖线程怎么切行，
/// 同一张图每次算出来都一样。
fn scatter(x: usize, y: usize, d: i64) -> (i64, i64) {
    let mut v = hash((x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77));
    let side = 2 * d + 1;
    // 在外接方块里取，落到圆外就换一组随机数，几次不中就留在原地
    for _ in 0..4 {
        let dx = ((i64::from(v & 0xFFFF) * side) >> 16) - d;
        let dy = ((i64::from(v >> 16) * side) >> 16) - d;
        if dx * dx + dy * dy <= d * d {
            return (dx, dy);
        }
        v = hash(v);
    }
    (0, 0)
}

/// 扩散：每个像素换成附近（半径 `distance` 的圆内）随机的一个像素，图像像是隔着磨砂玻璃看的。
/// 只挪动整个像素，不改颜色；越出图像的取最近的边缘像素。
pub(super) fn diffuse(bmp: &Bitmap, distance: usize) -> Bitmap {
    if distance == 0 || bmp.w == 0 || bmp.h == 0 {
        return bmp.clone();
    }
    let (w, h) = (bmp.w, bmp.h);
    let d = distance.min(MAX_DIFFUSE) as i64;
    let mut px = vec![0u32; w * h];
    par::rows(&mut px, w, |y, line| {
        for (x, o) in line.iter_mut().enumerate() {
            let (dx, dy) = scatter(x, y, d);
            let sx = (x as i64 + dx).clamp(0, w as i64 - 1) as usize;
            let sy = (y as i64 + dy).clamp(0, h as i64 - 1) as usize;
            *o = bmp.px[sy * w + sx];
        }
    });
    Bitmap {
        w,
        h,
        px,
        opaque: bmp.opaque,
    }
}

#[cfg(test)]
mod tests;
