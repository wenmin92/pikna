//! 透视（歪斜）校正：把整张图的四个角挪到指定的位置，图随之被拉成一个四边形，
//! 拍歪了的建筑、文档、屏幕就这样拉正。画布大小不变，四边形之外的空白按 [`Fill`] 填。
//!
//! 四个角的位置用图宽、图高的几分之几表示（`(0, 0)` 是图的左上角，`(1, 1)` 是右下角），
//! 所以同一组角用在不同大小的图上（缩小了的预览、动画的各帧）得到的是同样的形状。
//!
//! 做法同 [`crate::rotate`]：输出的每个像素回到源图上取样（滤波器见 [`crate::sample`]）。
//! 先算出把图的矩形映到四边形上的单应性变换，再取它的逆；四边形的边那一圈按覆盖程度与底色混合，
//! 所以斜着的边不带锯齿。

use crate::expand::premultiplied;
use crate::resize::Filter;
use crate::sample::Kernel;
use crate::{lerp, par, Bitmap, Fill};

/// 四个角的位置：左上、右上、右下、左下，用图宽、图高的几分之几表示（y 向下）。
pub type Corners = [(f64, f64); 4];

/// 四个角都在原处。
pub const UPRIGHT: Corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

/// 每个角的转折至少多尖：相邻两条边夹角的正弦。再小，三个角就几乎排成一条直线，
/// 变换趋于奇异，图被拉得没法看。
const MIN_TURN: f64 = 0.1;
/// 四边形至少占整张图面积的多大一部分。
const MIN_AREA: f64 = 0.005;

/// 角的位置（图宽、图高的几分之几）换成 `w`×`h` 的图上的像素坐标。
fn pixels(corners: &Corners, (w, h): (usize, usize)) -> [(f64, f64); 4] {
    corners.map(|(x, y)| (x * w as f64, y * h as f64))
}

/// 这四个角（用在 `w`×`h` 的图上）拉出的四边形能不能用：顺序与原来一样（没有翻过去，没有打结），
/// 每个角都是凸的而且不近乎平直，面积不小于整张图的 0.5%，坐标都是有限的数。
/// 界面拖动四个角时靠它挡住拉坏了的位置。
pub fn is_valid_quad(corners: &Corners, (w, h): (usize, usize)) -> bool {
    if w == 0
        || h == 0
        || corners
            .iter()
            .any(|&(x, y)| !x.is_finite() || !y.is_finite())
    {
        return false;
    }
    let p = pixels(corners, (w, h));
    let mut twice_area = 0.0;
    for i in 0..4 {
        let (a, b, c) = (p[i], p[(i + 1) % 4], p[(i + 2) % 4]);
        let (ab, bc) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        // 与原来的矩形转向相同（y 向下，顺时针）的转折才是正的
        let cross = ab.0 * bc.1 - ab.1 * bc.0;
        let lengths = ab.0.hypot(ab.1) * bc.0.hypot(bc.1);
        if lengths <= 0.0 || cross / lengths < MIN_TURN {
            return false;
        }
        twice_area += a.0 * b.1 - b.0 * a.1;
    }
    twice_area / 2.0 >= MIN_AREA * w as f64 * h as f64
}

/// 输出像素的位置回到图上去的变换（把图的矩形映到四边形上的那个单应性变换的逆）。
struct Back {
    /// 逆变换的 3×3 矩阵（伴随矩阵，与逆差一个常数倍，在齐次坐标里一样用）。
    m: [[f64; 3]; 3],
    /// 原变换行列式的符号：四边形里面的点算出来的齐次分量与它同号。
    flip: f64,
}

impl Back {
    /// 单位正方形的四个角 (0,0)、(1,0)、(1,1)、(0,1) 映到 `q` 的四个点（Heckbert 的公式）：
    /// `x = (a·u + b·v + c) / (g·u + h·v + 1)`，`y = (d·u + e·v + f) / (g·u + h·v + 1)`。
    /// 四个点排成一条直线、算出来的数不是有限的，就没有这个变换。
    fn new(q: &[(f64, f64); 4]) -> Option<Self> {
        let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = *q;
        let (dx1, dx2, dx3) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
        let (dy1, dy2, dy3) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
        // 平行四边形没有透视，只有 g = h = 0 的仿射变换
        let (g, h) = if dx3 == 0.0 && dy3 == 0.0 {
            (0.0, 0.0)
        } else {
            let den = dx1 * dy2 - dx2 * dy1;
            if den == 0.0 {
                return None;
            }
            ((dx3 * dy2 - dx2 * dy3) / den, (dx1 * dy3 - dx3 * dy1) / den)
        };
        let (a, b, c) = (x1 - x0 + g * x1, x3 - x0 + h * x3, x0);
        let (d, e, f) = (y1 - y0 + g * y1, y3 - y0 + h * y3, y0);
        let det = a * (e - f * h) - b * (d - f * g) + c * (d * h - e * g);
        let m = [
            [e - f * h, c * h - b, b * f - c * e],
            [f * g - d, a - c * g, c * d - a * f],
            [d * h - e * g, b * g - a * h, a * e - b * d],
        ];
        let finite = det.is_finite() && m.iter().flatten().all(|v| v.is_finite());
        (finite && det != 0.0).then(|| Self {
            m,
            flip: det.signum(),
        })
    }

    /// 输出上 `(x, y)` 处回到图上的位置，单位是图宽、图高（图里面是 0 到 1）。
    /// 这一点落在“地平线”的另一侧（图被拉得无限远的地方），没有对应的位置，是 `None`。
    fn at(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let m = &self.m;
        let t = m[2][0] * x + m[2][1] * y + m[2][2];
        (t * self.flip > 0.0).then(|| {
            (
                (m[0][0] * x + m[0][1] * y + m[0][2]) / t,
                (m[1][0] * x + m[1][1] * y + m[1][2]) / t,
            )
        })
    }
}

/// 四边形的一条边：像素中心 `(x, y)` 到这条边所在直线的有符号距离是 `nx·x + ny·y + c`，
/// 在四边形里面是正的。
struct Edge {
    nx: f64,
    ny: f64,
    c: f64,
}

/// 一次校正：输出回到图上去的变换，和四边形的四条边。
struct Warp {
    back: Back,
    edges: [Edge; 4],
}

impl Warp {
    fn new(corners: &Corners, size: (usize, usize)) -> Option<Self> {
        let q = pixels(corners, size);
        let back = Back::new(&q)?;
        let mut edges = Vec::with_capacity(4);
        for i in 0..4 {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            let (ex, ey) = (b.0 - a.0, b.1 - a.1);
            let len = ex.hypot(ey);
            if !(len > 0.0 && len.is_finite()) {
                return None;
            }
            edges.push(Edge {
                nx: -ey / len,
                ny: ex / len,
                c: (ey * a.0 - ex * a.1) / len,
            });
        }
        Some(Self {
            back,
            edges: edges.try_into().ok()?,
        })
    }

    /// 像素中心 `(x, y)` 有多大一部分在四边形里（0 到 1）：离边半个像素以上算全在，
    /// 刚好在边上算一半，离开半个像素以上算全不在，四条边的积就是斜边上的抗锯齿。
    /// `hard` 是最近邻要的硬边：中心在里面就是 1，不在就是 0。
    fn cover(&self, x: f64, y: f64, hard: bool) -> f64 {
        let mut cover = 1.0;
        for e in &self.edges {
            let d = e.nx * x + e.ny * y + e.c;
            if hard {
                if d < 0.0 {
                    return 0.0;
                }
            } else {
                cover *= (d + 0.5).clamp(0.0, 1.0);
            }
        }
        cover
    }
}

impl Bitmap {
    /// 把整张图的四个角挪到 `corners`（图宽、图高的几分之几，见 [`Corners`]），画布不变。
    /// 四边形之外按 `fill` 填，取样用 `filter`。四个角都在原处就是一份拷贝；
    /// 四个角排成一条直线、不是有限的数这类做不出变换的，按没动处理。
    /// 能不能用见 [`is_valid_quad`]，调用方自己把关。
    pub fn warped(&self, corners: &Corners, fill: Fill, filter: Filter) -> Bitmap {
        self.warped_region(corners, fill, filter, (0, 0, self.w, self.h))
    }

    /// 校正之后的整张图里，左上角在 `(x, y)`、大小 `w`×`h` 的那一块。超出整张图的部分截掉，
    /// 所以结果可能比要的小，全在图外就是空的。
    ///
    /// 实时预览用它：只算屏幕上露出的那一块，放大着看也是原图分辨率上的真实结果，
    /// 与整张算完再取这一块逐像素相同。
    pub fn warped_region(
        &self,
        corners: &Corners,
        fill: Fill,
        filter: Filter,
        (x0, y0, w, h): (usize, usize, usize, usize),
    ) -> Bitmap {
        if self.w == 0 || self.h == 0 {
            return self.clone();
        }
        let (x0, y0) = (x0.min(self.w), y0.min(self.h));
        let (bw, bh) = (w.min(self.w - x0), h.min(self.h - y0));
        let warp = match Warp::new(corners, (self.w, self.h)) {
            Some(warp) if corners != &UPRIGHT => warp,
            _ => return self.region(x0, y0, bw, bh),
        };
        let kernel = Kernel::new(filter);
        let (edge, color) = match fill {
            Fill::Color(argb) => (false, premultiplied(argb)),
            Fill::Edge => (true, 0),
        };
        let hard = kernel.taps == 1;
        let (wf, hf) = (self.w as f64, self.h as f64);
        let mut px = vec![0u32; bw * bh];
        par::rows(&mut px, bw, |y, line| {
            let cy = (y0 + y) as f64 + 0.5;
            for (x, out) in line.iter_mut().enumerate() {
                let cx = (x0 + x) as f64 + 0.5;
                // 边缘延伸：四边形之外也按同一个变换回到图上去取（取样自己收到图边上）
                let cover = if edge { 1.0 } else { warp.cover(cx, cy, hard) };
                *out = match warp.back.at(cx, cy) {
                    Some((u, v)) if cover > 0.0 => {
                        let sampled = self.sample(&kernel, u * wf, v * hf);
                        if cover >= 1.0 {
                            sampled
                        } else {
                            lerp(color, sampled, (cover * 256.0).round() as u32)
                        }
                    }
                    _ => color,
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

    /// 原样取出左上角在 `(x, y)`、大小 `w`×`h` 的一块（已经收在图内）。
    fn region(&self, x: usize, y: usize, w: usize, h: usize) -> Bitmap {
        let mut px = Vec::with_capacity(w * h);
        for row in y..y + h {
            px.extend_from_slice(&self.px[row * self.w + x..row * self.w + x + w]);
        }
        Bitmap {
            w,
            h,
            px,
            opaque: self.opaque,
        }
    }
}

#[cfg(test)]
mod tests;
