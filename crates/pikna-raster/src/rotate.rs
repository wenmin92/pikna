//! 任意角度旋转：绕图像中心转，输出的每个像素逆着转回源图上取样。
//!
//! 取样用缩放用的那几种滤波器（最近邻、双线性、双三次、Lanczos），在预乘 alpha 的像素上算，
//! 半透明的边缘不会渗出杂色；双三次与 Lanczos 的负瓣可能让结果略超出范围，收回到合法的预乘像素。
//! 图边之外按 [`Fill`] 处理：纯色的，图边那一圈按覆盖程度与底色混合，所以斜着的边不带锯齿；
//! 边缘延伸的，取样位置超出图边时取最边上的像素。
//!
//! 角度以顺时针为正（屏幕坐标，y 向下）。整 90° 的倍数而且画布随之改变时，只是挪动像素，不取样。

use crate::expand::premultiplied;
use crate::resize::Filter;
use crate::{lerp, par, Bitmap, Fill};

/// 旋转之后的画布取多大。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Extent {
    /// 放大到刚好装下整张转过的图，四角留出空白。
    Expand,
    /// 与原来一样大：转出去的角被截掉，露出来的地方按 [`Fill`] 填。
    Keep,
    /// 裁成转过的图里最大的、与原图同比例的矩形（居中）：不留空白，拉直歪了的照片用它。
    Crop,
}

/// 算大小时容许的误差：`ceil(100.00000000001)` 不该是 101。
const EPS: f64 = 1e-6;
/// 滤波器的权重表每单位距离取多少项：线性插值之后，误差远小于 8 位像素的精度。
const LUT_STEPS: f64 = 256.0;
/// 滤波器最多有几个取样点（Lanczos 三叶）。
const MAX_TAPS: usize = 6;

/// `degrees` 正好是 90° 的几倍（0..4）；不是整倍数是 `None`。
fn quarter_turns(degrees: f64) -> Option<u8> {
    let turns = degrees / 90.0;
    let nearest = turns.round();
    ((turns - nearest).abs() < 1e-9).then(|| (nearest as i64).rem_euclid(4) as u8)
}

/// 角度的正弦与余弦；整 90° 的倍数给精确的 0 与 ±1（`cos(90°)` 的 6e-17 会把画布多算出一个像素）。
fn sin_cos(degrees: f64) -> (f64, f64) {
    match quarter_turns(degrees) {
        Some(0) => (0.0, 1.0),
        Some(1) => (1.0, 0.0),
        Some(2) => (0.0, -1.0),
        Some(_) => (-1.0, 0.0),
        None => degrees.to_radians().sin_cos(),
    }
}

/// 把 `w`×`h` 的图转 `degrees` 度（顺时针为正）之后，画布的大小。每边至少 1 像素；空图不变。
pub fn rotated_size((w, h): (usize, usize), degrees: f64, extent: Extent) -> (usize, usize) {
    if w == 0 || h == 0 || extent == Extent::Keep {
        return (w, h);
    }
    let (sin, cos) = sin_cos(degrees);
    let (sin, cos) = (sin.abs(), cos.abs());
    let (wf, hf) = (w as f64, h as f64);
    match extent {
        Extent::Keep => (w, h),
        Extent::Expand => (
            ((wf * cos + hf * sin - EPS).ceil() as usize).max(1),
            ((wf * sin + hf * cos - EPS).ceil() as usize).max(1),
        ),
        Extent::Crop => {
            // 居中、与原图同比例的矩形，四个角都要落在转过的图里：
            // 它的半宽半高分别是 s·w/2、s·h/2，转回原图的坐标系后要不超出 w/2、h/2
            let s = (wf / (wf * cos + hf * sin)).min(hf / (wf * sin + hf * cos));
            (
                ((wf * s + EPS).floor() as usize).clamp(1, w),
                ((hf * s + EPS).floor() as usize).clamp(1, h),
            )
        }
    }
}

/// 一种滤波器的取样点数与权重表。
struct Kernel {
    /// 每个方向取几个点；最近邻是 1，由 [`Bitmap::pick`] 直接取，不用权重。
    taps: usize,
    /// 距离 `i / LUT_STEPS` 处的权重。
    table: Vec<f32>,
}

impl Kernel {
    fn new(filter: Filter) -> Self {
        let support = filter.support();
        let entries = (support * LUT_STEPS) as usize + 2;
        Self {
            taps: if filter == Filter::Nearest {
                1
            } else {
                (support * 2.0) as usize
            },
            table: (0..entries)
                .map(|i| filter.weight(i as f64 / LUT_STEPS) as f32)
                .collect(),
        }
    }

    /// 距离 `d`（源像素）处的权重：表里相邻两项之间线性插值；超出滤波器的范围是 0。
    fn weight(&self, d: f64) -> f32 {
        let at = d.abs() * LUT_STEPS;
        let i = at as usize;
        match (self.table.get(i), self.table.get(i + 1)) {
            (Some(&a), Some(&b)) => a + (b - a) * (at - i as f64) as f32,
            _ => 0.0,
        }
    }
}

/// 位置 `s` 的像素在一条长 `len` 的轴上有多大一部分在图里：离边半个像素以上算全在，
/// 刚好在边上算一半，离开半个像素以上算全不在。两条轴的积就是斜边上的抗锯齿。
fn coverage(s: f64, len: f64) -> f64 {
    (s.min(len - s) + 0.5).clamp(0.0, 1.0)
}

impl Bitmap {
    /// 绕中心旋转 `degrees` 度（顺时针为正），画布按 `extent` 定，图外的部分按 `fill` 填，
    /// 取样用 `filter`。大小见 [`rotated_size`]，调用方自己限制过大的尺寸。
    pub fn rotated_by(&self, degrees: f64, extent: Extent, fill: Fill, filter: Filter) -> Bitmap {
        if self.w == 0 || self.h == 0 {
            return self.clone();
        }
        // 整圈的倍数什么也没变；转 90° 的倍数而画布随之变，只要挪动像素
        match (quarter_turns(degrees), extent) {
            (Some(0), _) => return self.clone(),
            (Some(1), Extent::Expand) => return self.rotated_cw(),
            (Some(2), Extent::Expand) => return self.transformed(3),
            (Some(3), Extent::Expand) => return self.rotated_ccw(),
            _ => {}
        }
        let (ow, oh) = rotated_size((self.w, self.h), degrees, extent);
        self.rotated_region(degrees, extent, fill, filter, (0, 0, ow, oh))
    }

    /// 转过之后的整张图里，左上角在 `(x, y)`、大小 `w`×`h` 的那一块（整张图多大见 [`rotated_size`]）。
    /// 超出整张图的部分截掉，所以结果可能比要的小，全在图外就是空的。
    ///
    /// 实时预览用它：只算屏幕上露出的那一块，放大着看也是原图分辨率上的真实结果，
    /// 与整张转完再取这一块逐像素相同（整 90° 的倍数也一样，只是不走挪动像素的捷径）。
    pub fn rotated_region(
        &self,
        degrees: f64,
        extent: Extent,
        fill: Fill,
        filter: Filter,
        (x0, y0, w, h): (usize, usize, usize, usize),
    ) -> Bitmap {
        if self.w == 0 || self.h == 0 {
            return self.clone();
        }
        let (ow, oh) = rotated_size((self.w, self.h), degrees, extent);
        let (x0, y0) = (x0.min(ow), y0.min(oh));
        let (bw, bh) = (w.min(ow - x0), h.min(oh - y0));
        let (sin, cos) = sin_cos(degrees);
        let kernel = Kernel::new(filter);
        let (edge, color) = match fill {
            Fill::Color(argb) => (false, premultiplied(argb)),
            Fill::Edge => (true, 0),
        };
        let (wf, hf) = (self.w as f64, self.h as f64);
        // 输出的中心对着源图的中心
        let (cx, cy) = (wf / 2.0, hf / 2.0);
        let (mx, my) = (ow as f64 / 2.0, oh as f64 / 2.0);
        let mut px = vec![0u32; bw * bh];
        par::rows(&mut px, bw, |y, line| {
            let dy = (y0 + y) as f64 + 0.5 - my;
            for (x, out) in line.iter_mut().enumerate() {
                let dx = (x0 + x) as f64 + 0.5 - mx;
                // 输出的像素中心转回源图上的位置
                let sx = cx + dx * cos + dy * sin;
                let sy = cy - dx * sin + dy * cos;
                let cover = if edge {
                    1.0
                } else if kernel.taps == 1 {
                    // 最近邻要的是硬边：像素中心在图里就是图，不在就是底色
                    f64::from((0.0..wf).contains(&sx) && (0.0..hf).contains(&sy))
                } else {
                    coverage(sx, wf) * coverage(sy, hf)
                };
                *out = if cover <= 0.0 {
                    color
                } else {
                    let sampled = self.sample(&kernel, sx, sy);
                    if cover >= 1.0 {
                        sampled
                    } else {
                        lerp(color, sampled, (cover * 256.0).round() as u32)
                    }
                };
            }
        });
        let opaque = px.iter().all(|&p| p >> 24 == 255);
        Bitmap {
            w: bw,
            h: bh,
            px,
            opaque,
        }
    }

    /// 取源图上 `(sx, sy)`（像素边角为整数的坐标，像素中心在 .5）处的颜色；
    /// 取样点落到图外的，用最边上的像素。
    fn sample(&self, kernel: &Kernel, sx: f64, sy: f64) -> u32 {
        let (last_x, last_y) = (self.w as isize - 1, self.h as isize - 1);
        let col = |i: isize| i.clamp(0, last_x) as usize;
        let row = |i: isize| i.clamp(0, last_y) as usize;
        if kernel.taps == 1 {
            return self.px[row(sy.floor() as isize) * self.w + col(sx.floor() as isize)];
        }
        // 取样点在“像素中心为整数”的坐标里的位置，以及第一个取样点的编号
        let (tx, ty) = (sx - 0.5, sy - 0.5);
        let back = (kernel.taps / 2 - 1) as isize;
        let (x0, y0) = (tx.floor() as isize - back, ty.floor() as isize - back);
        let weights = |t: f64, first: isize| {
            let mut w = [0f32; MAX_TAPS];
            for (k, slot) in w.iter_mut().enumerate().take(kernel.taps) {
                *slot = kernel.weight(t - (first + k as isize) as f64);
            }
            // 权重之和归一：双三次与 Lanczos 在小数位置上的和不恰好是 1
            let sum: f32 = w.iter().sum();
            if sum.abs() > f32::EPSILON {
                w.iter_mut().for_each(|v| *v /= sum);
            }
            w
        };
        let (wx, wy) = (weights(tx, x0), weights(ty, y0));
        let mut total = [0f32; 4];
        for (j, &weight_y) in wy.iter().enumerate().take(kernel.taps) {
            let line = &self.px[row(y0 + j as isize) * self.w..][..self.w];
            let mut along = [0f32; 4];
            for (i, &weight_x) in wx.iter().enumerate().take(kernel.taps) {
                let p = line[col(x0 + i as isize)];
                for (sum, shift) in along.iter_mut().zip([24, 16, 8, 0]) {
                    *sum += weight_x * ((p >> shift) & 0xFF) as f32;
                }
            }
            for (sum, part) in total.iter_mut().zip(along) {
                *sum += weight_y * part;
            }
        }
        // 预乘像素的颜色不能超过 alpha
        let alpha = total[0].round().clamp(0.0, 255.0) as u32;
        let channel = |v: f32| (v.round().clamp(0.0, 255.0) as u32).min(alpha);
        alpha << 24 | channel(total[1]) << 16 | channel(total[2]) << 8 | channel(total[3])
    }
}

#[cfg(test)]
mod tests;
