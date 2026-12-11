//! 水印：把一张小图按透明度叠到另一张图上，并给出九宫格摆放的位置。

use crate::Bitmap;

/// 九宫格位置。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatermarkPos {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// 水印在底图里的左上角。边距为负时按 0 算；水印比底图大时允许得到负数，
/// 叠图时自然会裁掉多出来的部分。
pub fn watermark_offset(
    base: (usize, usize),
    mark: (usize, usize),
    pos: WatermarkPos,
    margin: i32,
) -> (i32, i32) {
    let m = i64::from(margin.max(0));
    let (bw, bh) = (base.0 as i64, base.1 as i64);
    let (mw, mh) = (mark.0 as i64, mark.1 as i64);
    use WatermarkPos::*;
    let x = match pos {
        TopLeft | Left | BottomLeft => m,
        Top | Center | Bottom => (bw - mw) / 2,
        TopRight | Right | BottomRight => bw - mw - m,
    };
    let y = match pos {
        TopLeft | Top | TopRight => m,
        Left | Center | Right => (bh - mh) / 2,
        BottomLeft | Bottom | BottomRight => bh - mh - m,
    };
    (
        x.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        y.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
    )
}

/// 把预乘像素按 `opacity`（0..=255）再乘一层透明度。
fn scale_opacity(p: u32, opacity: u32) -> u32 {
    if opacity == 255 {
        return p;
    }
    let ch = |sh: u32| (((p >> sh) & 0xFF) * opacity + 127) / 255;
    ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// 预乘 alpha 的 source-over：`s` 盖在 `d` 上。
fn over(s: u32, d: u32) -> u32 {
    let sa = s >> 24;
    if sa == 0 {
        return d;
    }
    if sa == 255 {
        return s;
    }
    let inv = 255 - sa;
    let ch = |sh: u32| ((s >> sh) & 0xFF) + (((d >> sh) & 0xFF) * inv + 127) / 255;
    ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

impl Bitmap {
    /// 把 `mark` 以 `opacity`（0..=255） source-over 到 `(x, y)` 后的新位图；原图不变。
    /// 两边都是预乘 alpha，结果仍保持预乘不变量；越界部分裁掉。
    pub fn overlaid(&self, mark: &Bitmap, x: i32, y: i32, opacity: u8) -> Bitmap {
        let mut out = self.clone();
        let opacity = u32::from(opacity);
        if opacity == 0 || mark.w == 0 || mark.h == 0 {
            return out;
        }
        let x0 = x.max(0) as usize;
        let y0 = y.max(0) as usize;
        let x1 = (x as i64 + mark.w as i64).min(self.w as i64).max(0) as usize;
        let y1 = (y as i64 + mark.h as i64).min(self.h as i64).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            return out;
        }
        for py in y0..y1 {
            let my = (py as i64 - y as i64) as usize;
            for px in x0..x1 {
                let mx = (px as i64 - x as i64) as usize;
                let s = scale_opacity(mark.px[my * mark.w + mx], opacity);
                let i = py * self.w + px;
                out.px[i] = over(s, out.px[i]);
            }
        }
        out.opaque = out.px.iter().all(|p| p >> 24 == 0xFF);
        out
    }
}

#[cfg(test)]
#[path = "watermark/tests.rs"]
mod tests;
