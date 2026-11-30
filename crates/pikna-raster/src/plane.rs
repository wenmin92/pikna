//! 只看一个通道：把红、绿、蓝或透明度单独拿出来画成一张图（颜色通道查看用）。
//!
//! 只是换个看法，不改原图：结果是一张新位图，调用方拿它去画，原来的位图原样留着。

use crate::straight::unpremultiply;
use crate::{par, Bitmap};

/// 单独看哪个通道。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plane {
    Red,
    Green,
    Blue,
    /// 透明度：越不透明越白，全透明是黑的。
    Alpha,
}

impl Plane {
    /// 四个通道，红、绿、蓝、透明度的顺序。
    pub const ALL: [Plane; 4] = [Plane::Red, Plane::Green, Plane::Blue, Plane::Alpha];

    /// 这个通道在预乘 ARGB 里的移位。
    fn shift(self) -> u32 {
        match self {
            Plane::Alpha => 24,
            Plane::Red => 16,
            Plane::Green => 8,
            Plane::Blue => 0,
        }
    }
}

impl Bitmap {
    /// 把 `plane` 通道画成一张不透明的图：通道的值越大越亮，灰度的。`tinted` 为真时红、绿、蓝
    /// 三个通道改用各自的颜色画（只留这一路，别的两路是 0），透明度没有颜色，不受影响。
    ///
    /// 位图里存的是预乘的颜色，要先除回不透明度才是通道真正的值（半透明的像素才不会显得比实际暗）；
    /// 全透明的像素颜色早已丢了，红、绿、蓝都是 0。结果总是不透明的，透明的地方不会露出底色，
    /// 也就不会让人把底色错当成通道的内容。
    pub fn plane(&self, plane: Plane, tinted: bool) -> Bitmap {
        if self.w == 0 || self.h == 0 {
            return self.clone();
        }
        let (w, shift) = (self.w, plane.shift());
        let tint = tinted && plane != Plane::Alpha;
        let mut px = vec![0u32; self.px.len()];
        par::rows(&mut px, w, |y, line| {
            let src = &self.px[y * w..(y + 1) * w];
            for (o, &p) in line.iter_mut().zip(src) {
                let a = p >> 24;
                let level = match plane {
                    Plane::Alpha => a,
                    Plane::Red | Plane::Green | Plane::Blue => {
                        unpremultiply((p >> shift) & 0xFF, a)
                    }
                };
                *o = 0xFF00_0000
                    | if tint {
                        level << shift
                    } else {
                        level * 0x0001_0101
                    };
            }
        });
        Bitmap {
            w,
            h: self.h,
            px,
            opaque: true,
        }
    }
}

#[cfg(test)]
mod tests;
