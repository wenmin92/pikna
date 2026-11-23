//! 方向变换：EXIF 的八种方向（旋转、翻转、转置）。
//!
//! 按输出行切给多个线程；需要转置的（读一列写一行）按小方块分块，避免整列跳读缓存。
//!
//! 方向编号与 EXIF 一致：1 原样，2 水平翻转，3 旋转 180°，4 垂直翻转，
//! 5 转置（沿左上-右下对角线翻转），6 顺时针转 90°，7 反转置，8 逆时针转 90°。

use crate::par;
use crate::Bitmap;

/// 转置时一次处理的方块边长（像素）：32×32 个 u32 正好落在一级缓存里。
const TILE: usize = 32;

impl Bitmap {
    /// 按 EXIF 方向（1..=8）变换；非法值按 1 处理。
    pub fn oriented(self, orientation: u8) -> Bitmap {
        if (2..=8).contains(&orientation) {
            self.transformed(orientation)
        } else {
            self
        }
    }

    /// 同 [`Bitmap::oriented`]，但不消耗自身（方向 1 与非法值返回一份拷贝）。
    pub fn transformed(&self, orientation: u8) -> Bitmap {
        let (w, h) = (self.w, self.h);
        let swap = matches!(orientation, 5..=8);
        let (ow, oh) = if swap { (h, w) } else { (w, h) };
        let src = &self.px[..];
        let mut px = vec![0u32; ow * oh];
        if ow > 0 && oh > 0 {
            match orientation {
                2 => par::rows(&mut px, ow, |y, out| {
                    copy_reversed(&src[y * w..(y + 1) * w], out)
                }),
                3 => par::rows(&mut px, ow, |y, out| {
                    copy_reversed(&src[(h - 1 - y) * w..(h - y) * w], out)
                }),
                4 => par::rows(&mut px, ow, |y, out| {
                    out.copy_from_slice(&src[(h - 1 - y) * w..(h - y) * w])
                }),
                5 => par_tiles(src, &mut px, ow, |x, y| x * w + y),
                6 => par_tiles(src, &mut px, ow, |x, y| (h - 1 - x) * w + y),
                7 => par_tiles(src, &mut px, ow, |x, y| (h - 1 - x) * w + (w - 1 - y)),
                8 => par_tiles(src, &mut px, ow, |x, y| x * w + (w - 1 - y)),
                _ => px.copy_from_slice(src),
            }
        }
        Bitmap {
            w: ow,
            h: oh,
            px,
            opaque: self.opaque,
        }
    }

    /// 顺时针旋转 90°。
    pub fn rotated_cw(&self) -> Bitmap {
        self.transformed(6)
    }

    /// 逆时针旋转 90°。
    pub fn rotated_ccw(&self) -> Bitmap {
        self.transformed(8)
    }

    /// 左右翻转。
    pub fn flipped_h(&self) -> Bitmap {
        self.transformed(2)
    }

    /// 上下翻转。
    pub fn flipped_v(&self) -> Bitmap {
        self.transformed(4)
    }
}

fn copy_reversed(src: &[u32], out: &mut [u32]) {
    for (d, s) in out.iter_mut().zip(src.iter().rev()) {
        *d = *s;
    }
}

/// 转置类变换：输出 (x, y) 取源数组下标 `idx(x, y)`；按方块遍历，读写两侧都不会整列跳。
fn par_tiles<F>(src: &[u32], out: &mut [u32], ow: usize, idx: F)
where
    F: Fn(usize, usize) -> usize + Sync,
{
    par::bands(out, ow, |y0, band| {
        let rows = band.len() / ow;
        for yb in (0..rows).step_by(TILE) {
            let ye = (yb + TILE).min(rows);
            for xb in (0..ow).step_by(TILE) {
                let xe = (xb + TILE).min(ow);
                for y in yb..ye {
                    let line = &mut band[y * ow..(y + 1) * ow];
                    for (x, d) in line.iter_mut().enumerate().take(xe).skip(xb) {
                        *d = src[idx(x, y0 + y)];
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个像素值各不相同的位图，便于核对位置。
    fn labelled(w: usize, h: usize) -> Bitmap {
        let px = (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect();
        Bitmap::from_argb(w, h, px, true)
    }

    /// 最直白的逐像素实现：由输出坐标求源坐标。
    fn naive(b: &Bitmap, o: u8) -> Bitmap {
        let (w, h) = (b.w, b.h);
        type Map = fn(usize, usize, usize, usize) -> (usize, usize);
        let (ow, oh, map): (usize, usize, Map) = match o {
            2 => (w, h, |x, y, w, _| (w - 1 - x, y)),
            3 => (w, h, |x, y, w, h| (w - 1 - x, h - 1 - y)),
            4 => (w, h, |x, y, _, h| (x, h - 1 - y)),
            5 => (h, w, |x, y, _, _| (y, x)),
            6 => (h, w, |x, y, _, h| (y, h - 1 - x)),
            7 => (h, w, |x, y, w, h| (w - 1 - y, h - 1 - x)),
            8 => (h, w, |x, y, w, _| (w - 1 - y, x)),
            _ => (w, h, |x, y, _, _| (x, y)),
        };
        let mut px = Vec::with_capacity(ow * oh);
        for y in 0..oh {
            for x in 0..ow {
                let (sx, sy) = map(x, y, w, h);
                px.push(b.px[sy * w + sx]);
            }
        }
        Bitmap::from_argb(ow, oh, px, b.opaque)
    }

    #[test]
    fn every_orientation_matches_the_naive_mapping_on_awkward_sizes() {
        // 含 1 行/1 列、不是方块边长整数倍、以及大到会走多线程的尺寸
        for (w, h) in [
            (1, 1),
            (1, 7),
            (9, 1),
            (3, 5),
            (33, 31),
            (64, 64),
            (70, 45),
            (400, 350),
        ] {
            let b = labelled(w, h);
            for o in 1..=8u8 {
                let got = b.transformed(o);
                let want = naive(&b, o);
                assert_eq!((got.w, got.h), (want.w, want.h), "{w}x{h} o={o}");
                assert!(got.px == want.px, "{w}x{h} o={o} 像素不一致");
                assert_eq!(got.opaque, b.opaque);
            }
        }
    }

    #[test]
    fn invalid_orientations_leave_the_image_alone() {
        let b = labelled(5, 3);
        for o in [0u8, 9, 200] {
            let got = b.clone().oriented(o);
            assert!(got.px == b.px && (got.w, got.h) == (5, 3), "o={o}");
            let copy = b.transformed(o);
            assert!(copy.px == b.px && (copy.w, copy.h) == (5, 3), "o={o}");
        }
    }

    #[test]
    fn named_helpers_agree_with_exif_numbers() {
        let b = labelled(6, 4);
        assert!(b.rotated_cw().px == b.transformed(6).px);
        assert!(b.rotated_ccw().px == b.transformed(8).px);
        assert!(b.flipped_h().px == b.transformed(2).px);
        assert!(b.flipped_v().px == b.transformed(4).px);
        // 小例子：2×1 的 [A B] 顺时针转 90° 得到竖着的 [A; B]
        let ab = Bitmap::from_argb(2, 1, vec![0xFF00_00AA, 0xFF00_00BB], true);
        let cw = ab.rotated_cw();
        assert_eq!((cw.w, cw.h), (1, 2));
        assert_eq!(cw.px, vec![0xFF00_00AA, 0xFF00_00BB]);
        // 逆时针得到竖着的 [B; A]
        assert_eq!(ab.rotated_ccw().px, vec![0xFF00_00BB, 0xFF00_00AA]);
    }

    #[test]
    fn inverse_operations_restore_the_original() {
        let b = labelled(37, 21);
        assert!(b.rotated_cw().rotated_ccw().px == b.px);
        assert!(b.rotated_ccw().rotated_cw().px == b.px);
        assert!(b.flipped_h().flipped_h().px == b.px);
        assert!(b.flipped_v().flipped_v().px == b.px);
        let four = b.rotated_cw().rotated_cw().rotated_cw().rotated_cw();
        assert!(four.px == b.px && (four.w, four.h) == (37, 21));
        // 转 180° = 先左右再上下
        assert!(b.transformed(3).px == b.flipped_h().flipped_v().px);
    }

    #[test]
    fn transparency_flag_survives() {
        let b = Bitmap::from_rgba8(
            2,
            2,
            &[1, 2, 3, 100, 4, 5, 6, 255, 7, 8, 9, 255, 1, 1, 1, 255],
        );
        assert!(!b.opaque);
        assert!(!b.rotated_cw().opaque);
        assert!(!b.flipped_h().opaque);
    }
}
