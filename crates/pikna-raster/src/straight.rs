//! 预乘 ARGB 与非预乘（straight）颜色之间的转换：编码器逐行取像素用。
//!
//! 大图不整块转换：24 MP 的 RGBA 就是 96 MB，编码器应当一行一行地要。

use crate::{composite, Bitmap};

/// 预乘分量 → 非预乘分量。alpha 为 0 时颜色没有意义，取 0。
#[inline]
pub(crate) fn unpremultiply(c: u32, a: u32) -> u32 {
    match a {
        255 => c,
        0 => 0,
        _ => ((c * 255 + a / 2) / a).min(255),
    }
}

/// 非预乘分量 → 预乘分量。
#[inline]
pub(crate) fn premultiply(c: u32, a: u32) -> u32 {
    if a == 255 {
        c
    } else {
        (c * a + 127) / 255
    }
}

impl Bitmap {
    /// 第 `y` 行转成非预乘的 RGBA8，追加到 `out`。
    pub fn push_rgba8_row(&self, y: usize, out: &mut Vec<u8>) {
        out.reserve(self.w * 4);
        for &p in &self.px[y * self.w..(y + 1) * self.w] {
            let a = p >> 24;
            out.extend_from_slice(&[
                unpremultiply((p >> 16) & 0xFF, a) as u8,
                unpremultiply((p >> 8) & 0xFF, a) as u8,
                unpremultiply(p & 0xFF, a) as u8,
                a as u8,
            ]);
        }
    }

    /// 第 `y` 行叠在不透明背景 `bg`（`0xRRGGBB`）上，转成 RGB8，追加到 `out`。
    pub fn push_rgb8_row_over(&self, y: usize, bg: u32, out: &mut Vec<u8>) {
        out.reserve(self.w * 3);
        let bg = 0xFF00_0000 | (bg & 0x00FF_FFFF);
        for &p in &self.px[y * self.w..(y + 1) * self.w] {
            let q = if p >> 24 == 255 { p } else { composite(p, bg) };
            out.extend_from_slice(&[(q >> 16) as u8, (q >> 8) as u8, q as u8]);
        }
    }

    /// 整幅图转成非预乘的 RGBA8。
    pub fn to_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for y in 0..self.h {
            self.push_rgba8_row(y, &mut out);
        }
        out
    }

    /// 整幅图叠在不透明背景 `bg` 上，转成 RGB8。
    pub fn to_rgb8_over(&self, bg: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 3);
        for y in 0..self.h {
            self.push_rgb8_row_over(y, bg, &mut out);
        }
        out
    }

    /// 叠在不透明背景 `bg`（`0xRRGGBB`）上，得到不透明的位图。
    pub fn flattened(&self, bg: u32) -> Bitmap {
        if self.opaque {
            return self.clone();
        }
        let bg = 0xFF00_0000 | (bg & 0x00FF_FFFF);
        let px = self.px.iter().map(|&p| composite(p, bg)).collect();
        Bitmap {
            w: self.w,
            h: self.h,
            px,
            opaque: true,
        }
    }

    /// 不透明且每个像素 R=G=B：可以存成灰度。
    pub fn is_gray(&self) -> bool {
        self.opaque
            && self
                .px
                .iter()
                .all(|&p| (p >> 16) & 0xFF == (p >> 8) & 0xFF && (p >> 8) & 0xFF == p & 0xFF)
    }

    /// 不透明灰度图的亮度字节（调用前先用 [`Bitmap::is_gray`] 确认）。
    pub fn to_gray8(&self) -> Vec<u8> {
        self.px.iter().map(|&p| p as u8).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_rows_undo_premultiplication() {
        let b = Bitmap::from_rgba8(
            4,
            1,
            &[
                200, 100, 50, 255, 200, 100, 50, 128, 10, 20, 30, 0, 255, 255, 255, 1,
            ],
        );
        let mut row = Vec::new();
        b.push_rgba8_row(0, &mut row);
        assert_eq!(&row[0..4], &[200, 100, 50, 255]);
        // 半透明：误差不超过 1（8 位预乘本身丢了精度）
        for (got, want) in row[4..7].iter().zip([200u8, 100, 50]) {
            assert!(got.abs_diff(want) <= 1, "{got} vs {want}");
        }
        assert_eq!(row[7], 128);
        // 全透明：颜色无意义，统一为 0
        assert_eq!(&row[8..12], &[0, 0, 0, 0]);
        assert_eq!(row[15], 1);
    }

    #[test]
    fn premultiplied_straight_premultiplied_is_stable() {
        // 任何预乘像素转成非预乘再预乘，必须还是它自己：保存再打开才不会越存越暗
        for a in 0..=255u32 {
            for c in 0..=a {
                let px = a << 24 | c << 16 | c << 8 | c;
                let b = Bitmap::from_argb(1, 1, vec![px], a == 255);
                let again = Bitmap::from_rgba8(1, 1, &b.to_rgba8());
                assert_eq!(again.px[0], px, "alpha {a} 颜色 {c}");
            }
        }
    }

    #[test]
    fn rgb_rows_composite_over_the_background() {
        let b = Bitmap::from_rgba8(3, 1, &[255, 0, 0, 255, 255, 0, 0, 0, 0, 0, 255, 128]);
        let rgb = b.to_rgb8_over(0xFFFFFF);
        assert_eq!(&rgb[0..3], &[255, 0, 0]);
        assert_eq!(&rgb[3..6], &[255, 255, 255], "全透明变成背景色");
        // 半透明蓝叠在白上：红绿各约 127，蓝 255
        assert!(rgb[6].abs_diff(127) <= 1 && rgb[7].abs_diff(127) <= 1 && rgb[8] == 255);
        // 换成黑色背景
        let rgb = b.to_rgb8_over(0x000000);
        assert_eq!(&rgb[3..6], &[0, 0, 0]);
        assert!(rgb[8].abs_diff(128) <= 1);
    }

    #[test]
    fn gray_detection_requires_opaque_equal_channels() {
        let gray = Bitmap::from_gray8(3, 1, &[0, 128, 255]);
        assert!(gray.is_gray());
        assert_eq!(gray.to_gray8(), vec![0, 128, 255]);
        let tinted = Bitmap::from_rgb8(2, 1, &[10, 10, 10, 10, 10, 11]);
        assert!(!tinted.is_gray());
        let see_through = Bitmap::from_gray_alpha8(1, 1, &[100, 200]);
        assert!(!see_through.is_gray());
    }
}
