//! 模糊与锐化。
//!
//! 高斯模糊用三趟盒式模糊逼近，盒半径可以带小数——和 Pillow 的 `GaussianBlur` 是同一种做法，
//! 每趟的耗时与半径无关。反锐化掩模建在它上面。
//!
//! 四个通道（含 alpha）一视同仁地模糊：位图是预乘的，线性运算对预乘数据本来就对，
//! 而且权重总和恰为 1，颜色分量不会超过 alpha。

use super::SHIFTS;
use crate::{par, Bitmap};

/// 一趟盒式模糊的权重（定点 Q24，总和恰为 2^24）：窗口里 `2·radius+1` 个像素各 `ww`，
/// 窗口外紧挨着的左右两个像素各 `fw`（对应半径的小数部分）。
#[derive(Clone, Copy)]
pub(super) struct BoxPass {
    pub(super) radius: usize,
    pub(super) ww: u64,
    pub(super) fw: u64,
}

impl BoxPass {
    pub(super) fn new(float_radius: f64) -> Self {
        let radius = float_radius.floor() as usize;
        // 权重按 32 位浮点算，和 Pillow 的 `GaussianBlur` 逐像素一致：σ=1 这类权重恰是 2/3、1/6 的情形下，
        // 有大量像素的结果正好落在“差半格”上，往哪边进位全看权重末位的取整方式。
        let window = 2 * radius as u64 + 1;
        // 32 位浮点可能把商往上舍过一个整数；封顶，保证窗口权重加起来不超过 2^24
        let ww = (((1u32 << 24) as f32 / (float_radius as f32 * 2.0 + 1.0)) as u64)
            .min((1 << 24) / window);
        let fw = ((1 << 24) - window * ww) / 2;
        Self { radius, ww, fw }
    }
}

/// 比这还小的标准差，三趟盒式模糊就退化成原样了。
const MIN_SIGMA: f64 = 0.05;

/// 标准差为 `sigma` 的高斯模糊，一个像素的结果最远取决于多远的像素：三趟各看到盒半径加一。
/// 取一小块来算时四周带上这么宽，块里面的结果就和整幅图上算的完全一致。
pub(super) fn reach(sigma: f64) -> usize {
    if sigma.partial_cmp(&MIN_SIGMA) != Some(std::cmp::Ordering::Greater) {
        return 0;
    }
    3 * (box_radius(sigma, 3).floor() as usize + 1)
}

/// 让三趟盒式模糊合起来的方差等于标准差为 `sigma` 的高斯：每趟的盒半径。
/// 公式来自 Gwosdek 等人的《Theoretical foundations of Gaussian convolution by extended box filtering》。
pub(super) fn box_radius(sigma: f64, passes: u32) -> f64 {
    let sigma2 = sigma * sigma / f64::from(passes);
    let ideal_len = (12.0 * sigma2 + 1.0).sqrt();
    let l = ((ideal_len - 1.0) / 2.0).floor();
    let a =
        (2.0 * l + 1.0) * (l * (l + 1.0) - 3.0 * sigma2) / (6.0 * (sigma2 - (l + 1.0) * (l + 1.0)));
    l + a
}

#[inline(always)]
fn add(acc: &mut [u64; 4], p: u32) {
    for (a, s) in acc.iter_mut().zip(SHIFTS) {
        *a += u64::from((p >> s) & 0xFF);
    }
}

#[inline(always)]
fn sub(acc: &mut [u64; 4], p: u32) {
    for (a, s) in acc.iter_mut().zip(SHIFTS) {
        *a -= u64::from((p >> s) & 0xFF);
    }
}

/// 窗口累加和 `acc` 加上两侧的像素 `l`、`r`，按权重合成一个像素（四舍五入）。
#[inline(always)]
fn pack(acc: &[u64; 4], l: u32, r: u32, pass: BoxPass) -> u32 {
    let mut out = 0u32;
    for (a, s) in acc.iter().zip(SHIFTS) {
        let far = u64::from((l >> s) & 0xFF) + u64::from((r >> s) & 0xFF);
        let v = (a * pass.ww + far * pass.fw + (1 << 23)) >> 24;
        out |= (v.min(255) as u32) << s;
    }
    out
}

/// 一行的盒式模糊，边缘像素向外延伸。
fn box_row(row: &[u32], out: &mut [u32], pass: BoxPass) {
    let last = row.len() as isize - 1;
    let at = |i: isize| row[i.clamp(0, last) as usize];
    let rad = pass.radius as isize;
    let mut acc = [0u64; 4];
    for i in -rad..=rad {
        add(&mut acc, at(i));
    }
    for (x, o) in out.iter_mut().enumerate() {
        let x = x as isize;
        let right = at(x + rad + 1);
        *o = pack(&acc, at(x - rad - 1), right, pass);
        sub(&mut acc, at(x - rad));
        add(&mut acc, right);
    }
}

fn horizontal(src: &[u32], dst: &mut [u32], w: usize, pass: BoxPass) {
    par::rows(dst, w, |y, out| {
        box_row(&src[y * w..(y + 1) * w], out, pass)
    });
}

/// 纵向一趟：每列一个累加器，逐行往下滑，内存访问始终是整行整行的。
fn vertical(src: &[u32], dst: &mut [u32], w: usize, h: usize, pass: BoxPass) {
    par::bands(dst, w, |y0, band| {
        let rad = pass.radius as isize;
        let row_at = |y: isize| {
            let y = y.clamp(0, h as isize - 1) as usize;
            &src[y * w..(y + 1) * w]
        };
        let mut acc = vec![[0u64; 4]; w];
        for i in -rad..=rad {
            for (a, &p) in acc.iter_mut().zip(row_at(y0 as isize + i)) {
                add(a, p);
            }
        }
        for (dy, out) in band.chunks_mut(w).enumerate() {
            let y = (y0 + dy) as isize;
            let (up, down, gone) = (row_at(y - rad - 1), row_at(y + rad + 1), row_at(y - rad));
            for (x, o) in out.iter_mut().enumerate() {
                *o = pack(&acc[x], up[x], down[x], pass);
            }
            for (x, a) in acc.iter_mut().enumerate() {
                sub(a, gone[x]);
                add(a, down[x]);
            }
        }
    });
}

/// 标准差为 `sigma`（像素）的高斯模糊。
pub(super) fn gaussian(bmp: &Bitmap, sigma: f64) -> Bitmap {
    if sigma.partial_cmp(&MIN_SIGMA) != Some(std::cmp::Ordering::Greater) {
        return bmp.clone();
    }
    let (w, h) = (bmp.w, bmp.h);
    let pass = BoxPass::new(box_radius(sigma, 3));
    // 三趟横向、三趟纵向，在两块缓冲之间来回倒
    let mut a = vec![0u32; w * h];
    let mut b = vec![0u32; w * h];
    horizontal(&bmp.px, &mut a, w, pass);
    horizontal(&a, &mut b, w, pass);
    horizontal(&b, &mut a, w, pass);
    vertical(&a, &mut b, w, h, pass);
    vertical(&b, &mut a, w, h, pass);
    vertical(&a, &mut b, w, h, pass);
    Bitmap {
        w,
        h,
        px: b,
        opaque: bmp.opaque,
    }
}

/// 柔焦：像素与它的模糊版取较亮的，再按 `amount`（0..=100）% 混回去——亮处的光晕向四周晕开，
/// 暗处被周围的亮光照亮，亮部本身的细节还在，和柔焦镜头的效果一样。平坦的区域不变（不会整体提亮）。
/// alpha 不动；颜色分量压在 0..=alpha 之间，光晕不会漏到透明处。
pub(super) fn soft_focus(bmp: &Bitmap, sigma: f64, amount: u32) -> Bitmap {
    let blurred = gaussian(bmp, sigma);
    let amount = amount.min(100);
    let w = bmp.w;
    let mut px = vec![0u32; bmp.px.len()];
    par::rows(&mut px, w, |y, line| {
        let at = y * w;
        for (x, o) in line.iter_mut().enumerate() {
            let (p, q) = (bmp.px[at + x], blurred.px[at + x]);
            let a = p >> 24;
            let mut out = p & 0xFF00_0000;
            for s in [16u32, 8, 0] {
                let (c, glow) = ((p >> s) & 0xFF, (q >> s) & 0xFF);
                let v = if glow > c {
                    (c + (glow - c) * amount / 100).min(a)
                } else {
                    c
                };
                out |= v << s;
            }
            *o = out;
        }
    });
    Bitmap {
        w,
        h: bmp.h,
        px,
        opaque: bmp.opaque,
    }
}

/// 反锐化掩模：像素与它的模糊版之差超过 `threshold`，就把差值按 `amount`% 加回去。
/// alpha 不动；颜色分量压在 0..=alpha 之间。
pub(super) fn unsharp(bmp: &Bitmap, sigma: f64, amount: u32, threshold: u32) -> Bitmap {
    let blurred = gaussian(bmp, sigma);
    let (amount, threshold) = (amount as i32, threshold as i32);
    let w = bmp.w;
    let mut px = vec![0u32; bmp.px.len()];
    par::rows(&mut px, w, |y, line| {
        let at = y * w;
        for (x, o) in line.iter_mut().enumerate() {
            let (p, q) = (bmp.px[at + x], blurred.px[at + x]);
            let a = (p >> 24) as i32;
            let mut out = p & 0xFF00_0000;
            for s in [16u32, 8, 0] {
                let c = ((p >> s) & 0xFF) as i32;
                let diff = c - ((q >> s) & 0xFF) as i32;
                let v = if diff.abs() > threshold {
                    (c + diff * amount / 100).clamp(0, a)
                } else {
                    c
                };
                out |= (v as u32) << s;
            }
            *o = out;
        }
    });
    Bitmap {
        w,
        h: bmp.h,
        px,
        opaque: bmp.opaque,
    }
}

#[cfg(test)]
mod tests;
