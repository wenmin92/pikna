//! 按位置取样：任意角度旋转与透视校正都是“输出的每个像素回到源图上去取样”，
//! 共用这里的滤波器权重表与取样。
//!
//! 取样在预乘 alpha 的像素上算，半透明的边缘不会渗出杂色；双三次与 Lanczos 的负瓣
//! 可能让结果略超出范围，收回到合法的预乘像素。取样点落到图外的，用最边上的像素。

use crate::resize::Filter;
use crate::Bitmap;

/// 滤波器的权重表每单位距离取多少项：线性插值之后，误差远小于 8 位像素的精度。
const LUT_STEPS: f64 = 256.0;
/// 滤波器最多有几个取样点（Lanczos 三叶）。
const MAX_TAPS: usize = 6;

/// 一种滤波器的取样点数与权重表。
pub(crate) struct Kernel {
    /// 每个方向取几个点；最近邻是 1，直接取最近的那个像素，不用权重。
    pub(crate) taps: usize,
    /// 距离 `i / LUT_STEPS` 处的权重。
    table: Vec<f32>,
}

impl Kernel {
    pub(crate) fn new(filter: Filter) -> Self {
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

impl Bitmap {
    /// 取源图上 `(sx, sy)`（像素边角为整数的坐标，像素中心在 .5）处的颜色；
    /// 取样点落到图外的，用最边上的像素。
    pub(crate) fn sample(&self, kernel: &Kernel, sx: f64, sy: f64) -> u32 {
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
