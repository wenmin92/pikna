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

/// 一段已经栅格化好的文字水印：单字节覆盖率蒙版，加上颜色、位置与透明度。
/// 位置不在这里固定成坐标；叠到每一帧时再按那一帧的尺寸计算。
#[derive(Clone, Debug, PartialEq)]
pub struct TextWatermark {
    pub w: usize,
    pub h: usize,
    /// 每像素一个 0..=255 的覆盖率，长度应是 `w * h`。
    pub coverage: Vec<u8>,
    /// 非预乘的 `0xAARRGGBB`。
    pub color: u32,
    /// 不透明度，百分数 0..=100；超出 100 的按 100 算。
    pub opacity: u8,
    pub pos: WatermarkPos,
    /// 距所在边的像素数；负数按 0 算。水印比底图大时允许居中裁切。
    pub margin: i32,
}

impl TextWatermark {
    /// 应用整体不透明度之后的颜色（仍是合成前的非预乘 ARGB）。
    pub fn effective_color(&self) -> u32 {
        let alpha = ((self.color >> 24) * u32::from(self.opacity.min(100)) + 50) / 100;
        (self.color & 0x00FF_FFFF) | (alpha.min(255) << 24)
    }
}

/// 图片水印的缩放方式：叠到每一帧时按那一帧的尺寸现算，不写死像素。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatermarkScale {
    /// 原样摆放，一个像素对一个像素。
    Original,
    /// 宽占底图宽度的百分之几（0 按 1 算），高按比例跟着走。
    WidthPercent(u32),
}

/// 一张解码好的图片水印：预乘 alpha 位图，加上缩放、位置与透明度。
/// 位置与缩放都不在这里固定成像素；叠到每一帧时再按那一帧的尺寸计算。
#[derive(Clone, Debug)]
pub struct ImageWatermark {
    /// 预乘 alpha 的水印图，原始尺寸。
    pub mark: Bitmap,
    pub scale: WatermarkScale,
    /// 不透明度，百分数 0..=100；超出 100 的按 100 算。
    pub opacity: u8,
    pub pos: WatermarkPos,
    /// 距所在边的像素数；负数按 0 算。水印比底图大时允许居中裁切。
    pub margin: i32,
}

impl PartialEq for ImageWatermark {
    /// 逐像素比较只发生在测试里（`EditOp` 派生了 `PartialEq`）；生产路径不比水印。
    fn eq(&self, other: &Self) -> bool {
        self.scale == other.scale
            && self.opacity == other.opacity
            && self.pos == other.pos
            && self.margin == other.margin
            && self.mark.w == other.mark.w
            && self.mark.h == other.mark.h
            && self.mark.opaque == other.mark.opaque
            && self.mark.px == other.mark.px
    }
}

impl ImageWatermark {
    /// 按底图尺寸算出缩放后的宽高：至少 1×1，保持宽高比。
    pub fn scaled_size(&self, base: (usize, usize)) -> (usize, usize) {
        match self.scale {
            WatermarkScale::Original => (self.mark.w, self.mark.h),
            WatermarkScale::WidthPercent(percent) => {
                let w = (base.0 * percent.max(1) as usize + 50) / 100;
                let w = w.max(1);
                let h = (self.mark.h * w + self.mark.w / 2) / self.mark.w.max(1);
                (w, h.max(1))
            }
        }
    }

    /// 整体不透明度换算成 [`Bitmap::overlaid`] 用的 0..=255。
    pub fn opacity255(&self) -> u8 {
        ((u32::from(self.opacity.min(100)) * 255 + 50) / 100) as u8
    }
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
    /// 把文字水印按这一帧的尺寸定位后合成进去；原图不变。
    /// 蒙版的合成规则与 [`crate::Annotation::Mask`] 相同，位置则在这里按当前位图现算。
    pub fn text_watermarked(&self, mark: &TextWatermark) -> Bitmap {
        let mut out = self.clone();
        if mark.w == 0 || mark.h == 0 || mark.coverage.len() < mark.w.saturating_mul(mark.h) {
            return out;
        }
        let (x, y) = watermark_offset((self.w, self.h), (mark.w, mark.h), mark.pos, mark.margin);
        crate::annotate::mask(
            &mut out,
            x,
            y,
            mark.w,
            mark.h,
            &mark.coverage,
            mark.effective_color(),
        );
        out.opaque = out.px.iter().all(|p| p >> 24 == 0xFF);
        out
    }

    /// 把图片水印按这一帧的尺寸缩放、定位后合成进去；原图不变。
    /// 缩放用 Lanczos 重采样（直接在预乘像素上做），合成规则与 [`Bitmap::overlaid`] 相同。
    pub fn image_watermarked(&self, watermark: &ImageWatermark) -> Bitmap {
        let (w, h) = watermark.scaled_size((self.w, self.h));
        let scaled;
        let mark = if (w, h) == (watermark.mark.w, watermark.mark.h) {
            &watermark.mark
        } else {
            scaled = watermark.mark.resized(w, h, crate::resize::Filter::Lanczos);
            &scaled
        };
        let (x, y) = watermark_offset((self.w, self.h), (w, h), watermark.pos, watermark.margin);
        self.overlaid(mark, x, y, watermark.opacity255())
    }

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
