//! 扩展画布：四边各加上若干像素，新增的部分按指定的方式填。

use crate::Bitmap;

/// 新增的画布怎么填。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fill {
    /// 纯色，非预乘的 `0xAARRGGBB`；alpha 为 0 就是全透明。
    Color(u32),
    /// 复制最外一圈像素：把四边的像素原样向外拉开，四角取角上的像素。
    Edge,
}

impl Fill {
    pub const TRANSPARENT: Fill = Fill::Color(0);
    pub const WHITE: Fill = Fill::Color(0xFFFF_FFFF);
    pub const BLACK: Fill = Fill::Color(0xFF00_0000);
    pub const GRAY: Fill = Fill::Color(0xFF80_8080);
}

/// 非预乘 ARGB → 预乘（取整方式与 [`Bitmap::from_rgba8`] 一致）。
pub(crate) fn premultiplied(argb: u32) -> u32 {
    let a = argb >> 24;
    match a {
        255 => argb,
        0 => 0,
        _ => {
            let scale = |shift: u32| (((argb >> shift) & 0xFF) * a + 127) / 255;
            (a << 24) | (scale(16) << 16) | (scale(8) << 8) | scale(0)
        }
    }
}

impl Bitmap {
    /// 画布向四边各扩出 `left`、`top`、`right`、`bottom` 像素，原图放在 `(left, top)`，
    /// 新增的部分按 `fill` 填。四边都是 0 就是一份拷贝。
    ///
    /// 内存开销就是结果本身；调用方自己限制过大的尺寸。没有像素的空图没有边缘可延伸，
    /// `Fill::Edge` 对它按全透明填。
    pub fn expanded(
        &self,
        left: usize,
        top: usize,
        right: usize,
        bottom: usize,
        fill: Fill,
    ) -> Bitmap {
        if (left, top, right, bottom) == (0, 0, 0, 0) {
            return self.clone();
        }
        let (w, h) = (left + self.w + right, top + self.h + bottom);
        let fill = match fill {
            Fill::Edge if self.w == 0 || self.h == 0 => Fill::TRANSPARENT,
            other => other,
        };
        let (px, opaque) = match fill {
            Fill::Color(argb) => {
                let mut px = vec![premultiplied(argb); w * h];
                for (y, row) in self.px.chunks_exact(self.w.max(1)).enumerate() {
                    let at = (top + y) * w + left;
                    px[at..at + self.w].copy_from_slice(row);
                }
                (px, self.opaque && argb >> 24 == 255)
            }
            Fill::Edge => {
                let mut px = vec![0; w * h];
                for (y, dst) in px.chunks_exact_mut(w).enumerate() {
                    // 上面的行取第一行，下面的行取最后一行
                    let sy = y.saturating_sub(top).min(self.h - 1);
                    let src = &self.px[sy * self.w..(sy + 1) * self.w];
                    dst[..left].fill(src[0]);
                    dst[left..left + self.w].copy_from_slice(src);
                    dst[left + self.w..].fill(src[self.w - 1]);
                }
                (px, self.opaque)
            }
        };
        Bitmap { w, h, px, opaque }
    }
}

#[cfg(test)]
mod tests;
