//! 任意角度旋转：绕图像中心转，输出的每个像素逆着转回源图上取样。
//!
//! 取样用缩放用的那几种滤波器（最近邻、双线性、双三次、Lanczos），见 [`crate::sample`]。
//! 图边之外按 [`Fill`] 处理：纯色的，图边那一圈按覆盖程度与底色混合，所以斜着的边不带锯齿；
//! 边缘延伸的，取样位置超出图边时取最边上的像素。
//!
//! 角度以顺时针为正（屏幕坐标，y 向下）。整 90° 的倍数而且画布随之改变时，只是挪动像素，不取样。

use crate::expand::premultiplied;
use crate::resize::Filter;
use crate::sample::Kernel;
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
}

#[cfg(test)]
mod tests;
