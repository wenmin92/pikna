//! 软件绘制的最小画布：矩形、圆角矩形、覆盖率蒙版。
//!
//! 目标缓冲是不透明的 `0xAARRGGBB`（alpha 恒为 FF）；绘制用的颜色同样写成 `0xAARRGGBB`，
//! 但 alpha 表示不透明度（非预乘），按它与覆盖率合成到目标上。

use super::theme::Theme;
#[cfg(test)]
use super::theme::DARK;

/// 一个颜色分量：把 `c` 以不透明度 `a`（0..=255）合成到 `d` 上。
#[inline]
fn mix(d: i32, c: i32, a: u32) -> u32 {
    (d + ((c - d) * a as i32 + if c >= d { 127 } else { -127 }) / 255) as u32
}

/// 把 `color`（`0xAARRGGBB`，alpha 为不透明度）以覆盖率 `coverage`（0..=255）合成到不透明像素 `dst` 上。
#[inline]
pub fn blend(dst: u32, color: u32, coverage: u32) -> u32 {
    let a = ((color >> 24) * coverage + 127) / 255;
    if a == 0 {
        return dst;
    }
    let ch = |sh: u32| {
        mix(
            ((dst >> sh) & 0xFF) as i32,
            ((color >> sh) & 0xFF) as i32,
            a,
        )
    };
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// 同 [`blend`]，但红、绿、蓝三个分量各用各的覆盖率 `cov`（`[R, G, B]`）：LCD 子像素渲染的字形，
/// 一个像素里三个发光点各盖住字形的不同部分。三个覆盖率相等时与 [`blend`] 的结果一样。
#[inline]
pub fn blend_rgb(dst: u32, color: u32, cov: [u32; 3]) -> u32 {
    let alpha = color >> 24;
    let ch = |sh: u32, cov: u32| {
        let a = (alpha * cov + 127) / 255;
        let d = ((dst >> sh) & 0xFF) as i32;
        if a == 0 {
            d as u32
        } else {
            mix(d, ((color >> sh) & 0xFF) as i32, a)
        }
    };
    0xFF00_0000 | ch(16, cov[0]) << 16 | ch(8, cov[1]) << 8 | ch(0, cov[2])
}

/// 不透明像素 `dst` 各分量加上 `rgb` 的对应分量，封顶 255；分量之间互不进位。
#[inline]
fn add_rgb(dst: u32, rgb: u32) -> u32 {
    let ch = |sh: u32| ((dst >> sh & 0xFF) + (rgb >> sh & 0xFF)).min(0xFF) << sh;
    0xFF00_0000 | ch(16) | ch(8) | ch(0)
}

/// 圆角矩形（`w`×`h`，圆角半径 `r`）内局部坐标 `(lx, ly)` 处像素的覆盖率 0..=255。
fn round_coverage(lx: usize, ly: usize, w: usize, h: usize, r: usize) -> u32 {
    if r == 0 {
        return 255;
    }
    let rf = r as f32;
    // 只有四个角上的 r×r 方块需要算距离
    let cx = if lx < r {
        Some(rf - lx as f32 - 0.5)
    } else if lx >= w - r {
        Some(lx as f32 + 0.5 - (w - r) as f32)
    } else {
        None
    };
    let cy = if ly < r {
        Some(rf - ly as f32 - 0.5)
    } else if ly >= h - r {
        Some(ly as f32 + 0.5 - (h - r) as f32)
    } else {
        None
    };
    match (cx, cy) {
        (Some(dx), Some(dy)) => {
            let d = (dx * dx + dy * dy).sqrt();
            ((rf - d + 0.5).clamp(0.0, 1.0) * 255.0).round() as u32
        }
        _ => 255,
    }
}

pub struct Canvas<'a> {
    pub buf: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    /// 这一帧画界面用的颜色表。窗口重画时才换主题，所以一整块画布只带一张表。
    pub theme: &'a Theme,
}

impl<'a> Canvas<'a> {
    /// 测试里图省事用的深色画布；窗口与面板都必须用 [`Canvas::with_theme`] 带当前主题。
    #[cfg(test)]
    pub fn new(buf: &'a mut [u32], w: usize, h: usize) -> Self {
        Self::with_theme(buf, w, h, &DARK)
    }

    pub fn with_theme(buf: &'a mut [u32], w: usize, h: usize, theme: &'a Theme) -> Self {
        assert!(buf.len() >= w * h, "缓冲区小于画布尺寸");
        Self { buf, w, h, theme }
    }

    /// 与画布相交的部分：`(x0, y0, x1, y1)`，不相交时为 `None`。
    fn clip(&self, x: i32, y: i32, w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
        let x0 = x.max(0) as i64;
        let y0 = y.max(0) as i64;
        let x1 = (x as i64 + w as i64).min(self.w as i64);
        let y1 = (y as i64 + h as i64).min(self.h as i64);
        (x1 > x0 && y1 > y0).then_some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
    }

    /// 在 `(x, y)` 处按覆盖率蒙版 `mask`（`w`×`h`，每像素 0..=255）涂上 `color`。
    pub fn blit_mask(&mut self, x: i32, y: i32, w: usize, h: usize, mask: &[u8], color: u32) {
        debug_assert!(mask.len() >= w * h);
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        for py in y0..y1 {
            let my = (py as i64 - y as i64) as usize;
            for px in x0..x1 {
                let cov = mask[my * w + (px as i64 - x as i64) as usize] as u32;
                if cov != 0 {
                    let d = &mut self.buf[py * self.w + px];
                    *d = blend(*d, color, cov);
                }
            }
        }
    }

    /// 同 [`Canvas::blit_mask`]，但蒙版是 LCD 子像素的：每像素三个字节，依次是红、绿、蓝三个分量的覆盖率
    /// （`mask` 共 `w * h * 3` 字节）。Windows 上字形来自 GDI 的 ClearType 时用它。
    pub fn blit_lcd_mask(&mut self, x: i32, y: i32, w: usize, h: usize, mask: &[u8], color: u32) {
        debug_assert!(mask.len() >= w * h * 3);
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        for py in y0..y1 {
            let my = (py as i64 - y as i64) as usize;
            for px in x0..x1 {
                let i = (my * w + (px as i64 - x as i64) as usize) * 3;
                let cov = [mask[i] as u32, mask[i + 1] as u32, mask[i + 2] as u32];
                if cov != [0, 0, 0] {
                    let d = &mut self.buf[py * self.w + px];
                    *d = blend_rgb(*d, color, cov);
                }
            }
        }
    }

    /// 把不透明的像素块（`w`×`h`，`0xAARRGGBB`）原样拷到 `(x, y)`，超出画布的部分裁掉。
    pub fn blit(&mut self, x: i32, y: i32, w: usize, h: usize, px: &[u32]) {
        debug_assert!(px.len() >= w * h);
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        let sx = (x0 as i64 - x as i64) as usize;
        for py in y0..y1 {
            let sy = (py as i64 - y as i64) as usize;
            let src = sy * w + sx;
            self.buf[py * self.w + x0..py * self.w + x1].copy_from_slice(&px[src..src + (x1 - x0)]);
        }
    }

    /// 把带透明度的像素块（`w`×`h`，`0xAARRGGBB`，alpha 是不透明度、非预乘）合成到 `(x, y)`，
    /// 超出画布的部分裁掉。图标这类边缘半透明的图用它，不能像 [`Canvas::blit`] 那样原样拷。
    pub fn blit_alpha(&mut self, x: i32, y: i32, w: usize, h: usize, px: &[u32]) {
        debug_assert!(px.len() >= w * h);
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        let sx = (x0 as i64 - x as i64) as usize;
        for py in y0..y1 {
            let sy = (py as i64 - y as i64) as usize;
            let src = &px[sy * w + sx..sy * w + sx + (x1 - x0)];
            for (d, &s) in self.buf[py * self.w + x0..py * self.w + x1]
                .iter_mut()
                .zip(src)
            {
                *d = blend(*d, s, 255);
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: usize, h: usize, color: u32) {
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        for py in y0..y1 {
            for d in &mut self.buf[py * self.w + x0..py * self.w + x1] {
                *d = blend(*d, color, 255);
            }
        }
    }

    /// 加色：把 `rgb`（`0x00RRGGBB`）的三个分量各自加到矩形里的像素上，每个分量封顶 255。
    /// 直方图里三条曲线叠在一起，要的是相加，不是后画的盖住先画的。
    pub fn add_rect(&mut self, x: i32, y: i32, w: usize, h: usize, rgb: u32) {
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        for py in y0..y1 {
            for d in &mut self.buf[py * self.w + x0..py * self.w + x1] {
                *d = add_rgb(*d, rgb);
            }
        }
    }

    /// 把矩形区域就地打成马赛克：`block` 像素见方的块各自取平均色填满。标注的拖动预览用，
    /// 让“马赛克块”的大小在松手前就能对着画面内容看出来。这里是屏幕像素意义上的块，
    /// 与落笔时图像像素意义上的 `Fx::Pixelate` 只是近似（缩放不是 100% 时块对不上）。
    pub fn pixelate_rect(&mut self, x: i32, y: i32, w: usize, h: usize, block: usize) {
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        let block = block.max(1);
        let mut by = y0;
        while by < y1 {
            let hy = (by + block).min(y1);
            let mut bx = x0;
            while bx < x1 {
                let hx = (bx + block).min(x1);
                let (mut a, mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
                for py in by..hy {
                    for &p in &self.buf[py * self.w + bx..py * self.w + hx] {
                        a += u64::from(p >> 24);
                        r += u64::from((p >> 16) & 0xFF);
                        g += u64::from((p >> 8) & 0xFF);
                        b += u64::from(p & 0xFF);
                        n += 1;
                    }
                }
                let half = n / 2;
                let ch = |v: u64, sh: u32| (((v + half) / n) as u32) << sh;
                let avg = ch(a, 24) | ch(r, 16) | ch(g, 8) | ch(b, 0);
                for py in by..hy {
                    for d in &mut self.buf[py * self.w + bx..py * self.w + hx] {
                        *d = avg;
                    }
                }
                bx = hx;
            }
            by = hy;
        }
    }

    /// 圆角矩形，圆角边缘做抗锯齿。
    pub fn fill_round_rect(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        radius: usize,
        color: u32,
    ) {
        let r = radius.min(w / 2).min(h / 2);
        if r == 0 {
            return self.fill_rect(x, y, w, h, color);
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        for py in y0..y1 {
            let ly = (py as i64 - y as i64) as usize;
            for px in x0..x1 {
                let lx = (px as i64 - x as i64) as usize;
                let cov = round_coverage(lx, ly, w, h, r);
                if cov != 0 {
                    let d = &mut self.buf[py * self.w + px];
                    *d = blend(*d, color, cov);
                }
            }
        }
    }

    /// 圆角矩形的轮廓：沿边向内 `thickness` 像素的一圈。
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round_rect(
        &mut self,
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        radius: usize,
        thickness: usize,
        color: u32,
    ) {
        let r = radius.min(w / 2).min(h / 2);
        let t = thickness.min(w / 2).min(h / 2);
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        let (iw, ih) = (w - 2 * t, h - 2 * t);
        let ri = r.saturating_sub(t);
        for py in y0..y1 {
            let ly = (py as i64 - y as i64) as usize;
            for px in x0..x1 {
                let lx = (px as i64 - x as i64) as usize;
                let outer = round_coverage(lx, ly, w, h, r);
                let inner_hit = lx >= t && ly >= t && lx < w - t && ly < h - t;
                let inner = if inner_hit && iw > 0 && ih > 0 {
                    round_coverage(lx - t, ly - t, iw, ih, ri)
                } else {
                    0
                };
                let cov = outer.saturating_sub(inner);
                if cov != 0 {
                    let d = &mut self.buf[py * self.w + px];
                    *d = blend(*d, color, cov);
                }
            }
        }
    }

    /// 从 `from` 到 `to` 画一条粗 `thickness` 像素的直线（两头都含）：沿着长的那条轴一格一格走，
    /// 每格盖一个 `thickness`×`thickness` 的方块，斜线也不会断。只走落在画布（连同线的粗细）里的
    /// 那一段，端点离画布再远也不会卡。`color` 要不透明：半透明的话相邻方块重叠的地方会叠深。
    pub fn line(&mut self, from: (i32, i32), to: (i32, i32), thickness: usize, color: u32) {
        let t = thickness.max(1);
        let margin = t as f64;
        let (x0, y0) = (f64::from(from.0), f64::from(from.1));
        let (dx, dy) = (f64::from(to.0) - x0, f64::from(to.1) - y0);
        // Liang–Barsky：把线段（参数 0..=1）裁到画布外扩一圈粗细的矩形里
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        let edges = [
            (-dx, x0 + margin),
            (dx, self.w as f64 + margin - x0),
            (-dy, y0 + margin),
            (dy, self.h as f64 + margin - y0),
        ];
        for (p, q) in edges {
            if p == 0.0 {
                if q < 0.0 {
                    return;
                }
                continue;
            }
            let r = q / p;
            if p < 0.0 {
                lo = lo.max(r);
            } else {
                hi = hi.min(r);
            }
            if lo > hi {
                return;
            }
        }
        let (ax, ay) = (x0 + dx * lo, y0 + dy * lo);
        let (sx, sy) = (dx * (hi - lo), dy * (hi - lo));
        let steps = sx.abs().max(sy.abs()).round() as usize;
        let half = (t / 2) as i32;
        for i in 0..=steps {
            let f = if steps == 0 {
                0.0
            } else {
                i as f64 / steps as f64
            };
            let x = (ax + sx * f).round() as i32;
            let y = (ay + sy * f).round() as i32;
            self.fill_rect(x - half, y - half, t, t, color);
        }
    }
}

/// 笔刷圈：黑边夹心的圆环——先画粗的黑环，再压细的色环，任何底色上都看得清。
/// 圈太小时环糊成一团，改画一个实心小点，仍然诚实反映落笔的大小。
/// 标注的画笔/记号笔/橡皮擦把它画在指针尖上：画下去多大，没画就先看得见。
pub fn ring(c: &mut Canvas, cx: i32, cy: i32, radius: f64, color: u32) {
    if radius < 2.0 {
        c.fill_rect(cx - 1, cy - 1, 2, 2, 0xFF00_0000);
        c.fill_rect(cx, cy, 1, 1, color);
        return;
    }
    circle(c, cx, cy, radius, 3, 0xC000_0000);
    circle(c, cx, cy, radius, 1, color);
}

/// 用短线段拼的圆环：`radius` 到环的中心线，`thickness` 是线的粗。
fn circle(c: &mut Canvas, cx: i32, cy: i32, radius: f64, thickness: usize, color: u32) {
    use std::f64::consts::TAU;
    // 线段密到接头看不出棱：一周的长度每 1.5 像素一段，最少 24 段
    let n = ((TAU * radius) / 1.5).ceil().clamp(24.0, 200.0) as usize;
    let at = |i: usize| {
        let a = TAU * i as f64 / n as f64;
        (
            (cx as f64 + radius * a.cos()).round() as i32,
            (cy as f64 + radius * a.sin()).round() as i32,
        )
    };
    for i in 0..n {
        c.line(at(i), at(i + 1), thickness, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BG: u32 = 0xFF204060;

    #[test]
    fn blend_extremes() {
        assert_eq!(blend(BG, 0xFFFFFFFF, 255), 0xFFFFFFFF);
        assert_eq!(blend(BG, 0xFFFFFFFF, 0), BG);
        assert_eq!(blend(BG, 0x00FFFFFF, 255), BG, "alpha 0 不改变目标");
        // 50% 白叠在黑上
        let mid = blend(0xFF000000, 0x80FFFFFF, 255);
        assert_eq!(mid & 0xFF, 128);
        // 覆盖率与 alpha 相乘
        assert_eq!(blend(0xFF000000, 0xFFFFFFFF, 128) & 0xFF, 128);
        // 变暗方向对称，不出现下溢
        assert_eq!(blend(0xFFFFFFFF, 0xFF000000, 255), 0xFF000000);
        assert_eq!(blend(0xFFFFFFFF, 0x80000000, 255) & 0xFF, 127);
    }

    #[test]
    fn fill_rect_clips_to_canvas() {
        let mut buf = vec![BG; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.fill_rect(-2, -2, 4, 4, 0xFFFFFFFF);
        c.fill_rect(5, 3, 10, 10, 0xFFFFFFFF);
        c.fill_rect(100, 100, 5, 5, 0xFFFFFFFF); // 完全在外面
        c.fill_rect(0, 0, 0, 3, 0xFFFFFFFF); // 空矩形
        assert_eq!(buf[0], 0xFFFFFFFF);
        assert_eq!(buf[buf.len() - 1], 0xFFFFFFFF);
        assert_eq!(buf[5], BG);
        assert_eq!(buf[2 * 6 + 3], BG);
    }

    #[test]
    fn pixelate_rect_averages_each_block() {
        // 4×2 的区，左半黑右半白：块 2 时左边一块黑、右边一块白，各自不变
        let mut buf = vec![0xFF00_0000; 4 * 2];
        for py in 0..2 {
            for px in 2..4 {
                buf[py * 4 + px] = 0xFFFF_FFFF;
            }
        }
        let mut c = Canvas::new(&mut buf, 4, 2);
        c.pixelate_rect(0, 0, 4, 2, 2);
        assert_eq!(buf[0], 0xFF00_0000);
        assert_eq!(buf[3], 0xFFFF_FFFF);

        // 块盖住整个 4×2：两黑两白平均成中灰
        let mut buf = vec![0xFF00_0000; 4 * 2];
        for px in 2..4 {
            buf[px] = 0xFFFF_FFFF;
            buf[4 + px] = 0xFFFF_FFFF;
        }
        let mut c = Canvas::new(&mut buf, 4, 2);
        c.pixelate_rect(0, 0, 4, 2, 99);
        for p in &buf {
            assert_eq!(*p, 0xFF80_8080, "整块平均成中灰");
        }
    }

    #[test]
    fn pixelate_rect_clips_and_leaves_outside_untouched() {
        let mut buf = vec![BG; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.pixelate_rect(100, 100, 4, 4, 2); // 完全在外面
        c.pixelate_rect(0, 0, 0, 2, 2); // 空矩形
        assert!(buf.iter().all(|&p| p == BG));

        // 只有一角在画布内：画布外的不动，画布内的按交到的部分平均
        let mut buf = vec![0xFF00_0000; 4 * 2];
        buf[0] = 0xFFFF_FFFF; // 只有 (0,0) 是白
        let mut c = Canvas::new(&mut buf, 4, 2);
        c.pixelate_rect(0, 0, 2, 2, 2);
        let px = buf[0];
        assert_eq!(
            px >> 16 & 0xFF,
            64,
            "一白三黑平均出四分之一白，得到 {px:08X}"
        );
        assert_eq!(buf[3], 0xFF00_0000, "选区外的像素不动");
    }

    #[test]
    fn blit_alpha_composites_each_pixel_by_its_own_opacity_and_clips() {
        // 4 列 × 2 行：全透明、半透明的白、不透明的红，再一个全透明
        let block = [
            0x00FF_FFFF,
            0x80FF_FFFF,
            0xFFFF_0000,
            0x0000_0000,
            0xFFFF_FFFF,
            0xFFFF_FFFF,
            0xFFFF_FFFF,
            0xFFFF_FFFF,
        ];
        let mut buf = vec![0xFF00_0000; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.blit_alpha(1, 1, 4, 2, &block);
        assert_eq!(buf[6 + 1], 0xFF00_0000, "全透明的像素不改变目标");
        assert_eq!(buf[6 + 2] & 0xFF, 128, "半透明的白叠在黑上是半灰");
        assert_eq!(buf[6 + 3], 0xFFFF_0000, "不透明的像素盖住目标");
        assert_eq!(buf[2 * 6 + 1], 0xFFFF_FFFF);
        assert_eq!(buf[0], 0xFF00_0000, "块外面的像素不动");

        // 左上角超出画布：落在画布里的部分仍对得上块里的像素
        let mut buf = vec![0xFF00_0000; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.blit_alpha(-2, -1, 4, 2, &block);
        // 完全在外面：什么也不改
        c.blit_alpha(100, 100, 4, 2, &block);
        assert_eq!(buf[0], 0xFFFF_FFFF, "块的 (2,1) 落在画布的 (0,0)");
        assert_eq!(buf[1], 0xFFFF_FFFF, "块的 (3,1) 落在画布的 (1,0)");
        assert_eq!(buf[2], 0xFF00_0000, "再往右没有块的像素");
        assert_eq!(buf[2 * 6], 0xFF00_0000);
    }

    #[test]
    fn blit_copies_pixels_and_clips_to_canvas() {
        let block: Vec<u32> = (0..12).map(|i| 0xFF000000 | i).collect(); // 4 列 × 3 行
        let mut buf = vec![BG; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.blit(1, 1, 4, 3, &block);
        assert_eq!(buf[6 + 1], 0xFF000000, "块的第一个像素落在 (1,1)");
        assert_eq!(buf[3 * 6 + 4], 0xFF00000B, "块的最后一个像素落在 (4,3)");
        assert_eq!(buf[0], BG, "块外面的像素不动");

        // 左上角超出画布：只留下落在画布里的那部分，且对得上块里的像素
        let mut buf = vec![BG; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.blit(-2, -1, 4, 3, &block);
        assert_eq!(buf[0], 0xFF000006, "块的第 2 行第 3 列落在画布 (0,0)");
        assert_eq!(buf[6 + 1], 0xFF00000B);
        assert_eq!(buf[2], BG);

        // 右下角超出画布，以及完全在外面，都不 panic
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.blit(4, 3, 4, 3, &block);
        c.blit(50, 50, 4, 3, &block);
        assert_eq!(buf[3 * 6 + 4], 0xFF000000);
        assert_eq!(buf[3 * 6 + 5], 0xFF000001);
    }

    #[test]
    fn round_rect_cuts_corners_but_fills_middle() {
        let mut buf = vec![0xFF000000; 20 * 12];
        let mut c = Canvas::new(&mut buf, 20, 12);
        c.fill_round_rect(0, 0, 20, 12, 5, 0xFFFFFFFF);
        assert_eq!(buf[0], 0xFF000000, "左上角被切掉");
        assert_eq!(buf[19], 0xFF000000, "右上角被切掉");
        assert_eq!(buf[11 * 20], 0xFF000000, "左下角被切掉");
        assert_eq!(buf[11 * 20 + 19], 0xFF000000, "右下角被切掉");
        assert_eq!(buf[6 * 20 + 10], 0xFFFFFFFF, "中间填满");
        assert_eq!(buf[6 * 20], 0xFFFFFFFF, "直边不受圆角影响");
        assert_eq!(buf[10], 0xFFFFFFFF);
    }

    #[test]
    fn stroke_draws_a_ring_and_leaves_the_inside_alone() {
        let mut buf = vec![0xFF000000; 20 * 12];
        let mut c = Canvas::new(&mut buf, 20, 12);
        c.stroke_round_rect(0, 0, 20, 12, 4, 2, 0xFFFFFFFF);
        let at = |x: usize, y: usize| buf[y * 20 + x];
        assert_eq!(at(0, 0), 0xFF000000, "圆角处被切掉");
        assert_eq!(at(10, 0), 0xFFFFFFFF, "上边在圈上");
        assert_eq!(at(10, 1), 0xFFFFFFFF, "圈厚两像素");
        assert_eq!(at(10, 2), 0xFF000000, "圈里面不画");
        assert_eq!(at(0, 6), 0xFFFFFFFF);
        assert_eq!(at(19, 6), 0xFFFFFFFF);
        assert_eq!(at(10, 6), 0xFF000000, "中心不画");
        // 比轮廓还厚也不 panic：退化成实心
        let mut c = Canvas::new(&mut buf, 20, 12);
        c.stroke_round_rect(0, 0, 4, 4, 9, 30, 0xFF00FF00);
        c.stroke_round_rect(-5, -5, 0, 0, 1, 1, 0xFF00FF00);
    }

    #[test]
    fn mask_is_clipped_and_scaled_by_coverage() {
        let mut buf = vec![0xFF000000; 4 * 4];
        let mut c = Canvas::new(&mut buf, 4, 4);
        let mask = [255u8, 128, 0, 255, 255, 255];
        // 3×2 的蒙版，左边超出画布一列
        c.blit_mask(-1, 0, 3, 2, &mask, 0xFFFFFFFF);
        assert_eq!(buf[0] & 0xFF, 128, "蒙版第二列落在画布第 0 列");
        assert_eq!(buf[1], 0xFF000000, "覆盖率为 0 不绘制");
        assert_eq!(buf[4], 0xFFFFFFFF);
        assert_eq!(buf[5], 0xFFFFFFFF);
    }

    #[test]
    fn per_channel_blend_agrees_with_the_plain_one_when_the_coverages_are_equal() {
        for cov in [0, 1, 64, 127, 128, 200, 255] {
            for color in [0xFFFF_FFFF, 0xFF10_2030, 0x80FF_8000, 0x0000_0000] {
                assert_eq!(
                    blend_rgb(BG, color, [cov; 3]),
                    blend(BG, color, cov),
                    "cov {cov} color {color:08X}"
                );
            }
        }
    }

    #[test]
    fn per_channel_blend_gives_each_component_its_own_coverage() {
        // 白字叠在黑底上：红 255、绿 128、蓝 0 → 三个分量各取各的
        let out = blend_rgb(0xFF00_0000, 0xFFFF_FFFF, [255, 128, 0]);
        assert_eq!(out >> 16 & 0xFF, 255);
        assert_eq!(out >> 8 & 0xFF, 128);
        assert_eq!(out & 0xFF, 0);
        assert_eq!(out >> 24, 0xFF, "结果仍是不透明的");
        // 覆盖率全为 0：原样不动
        assert_eq!(blend_rgb(BG, 0xFFFF_FFFF, [0; 3]), BG);
    }

    #[test]
    fn lcd_mask_is_clipped_and_each_pixel_uses_its_three_bytes() {
        let mut buf = vec![0xFF00_0000; 4 * 4];
        let mut c = Canvas::new(&mut buf, 4, 4);
        // 3×2 的蒙版：第一行三个像素，第二行三个像素；左边超出画布一列
        let mask = [
            255u8, 0, 0, /* */ 0, 128, 255, /* */ 0, 0, 0, //
            255, 255, 255, /* */ 255, 255, 255, /* */ 0, 0, 0,
        ];
        c.blit_lcd_mask(-1, 0, 3, 2, &mask, 0xFFFF_FFFF);
        assert_eq!(
            buf[0], 0xFF00_80FF,
            "蒙版第二列落在画布第 0 列：红 0、绿 128、蓝 255"
        );
        assert_eq!(buf[1], 0xFF00_0000, "三个覆盖率都是 0 不绘制");
        assert_eq!(buf[4], 0xFFFF_FFFF);
        assert_eq!(buf[5], 0xFF00_0000);
        // 完全在外面也不 panic
        let mut c = Canvas::new(&mut buf, 4, 4);
        c.blit_lcd_mask(50, 50, 3, 2, &mask, 0xFFFF_FFFF);
    }

    #[test]
    fn adding_colour_sums_each_component_without_carrying_into_the_next() {
        let mut buf = vec![0xFF102030; 4 * 2];
        let mut c = Canvas::new(&mut buf, 4, 2);
        c.add_rect(0, 0, 4, 2, 0x00010203);
        assert_eq!(buf[0], 0xFF112233);
        // 封顶：红超过 255 也不会溢进 alpha 或别的分量
        let mut buf = vec![0xFFF0F0F0; 4 * 2];
        Canvas::new(&mut buf, 4, 2).add_rect(0, 0, 4, 2, 0x00D00000);
        assert_eq!(buf[0], 0xFFFFF0F0);
        Canvas::new(&mut buf, 4, 2).add_rect(0, 0, 4, 2, 0x000000D0);
        assert_eq!(buf[0], 0xFFFFF0FF);
        // 三条等量的叠在一起是灰
        let mut buf = vec![0xFF000000; 1];
        for add in [0x00D00000, 0x0000D000, 0x000000D0] {
            Canvas::new(&mut buf, 1, 1).add_rect(0, 0, 1, 1, add);
        }
        assert_eq!(buf[0], 0xFFD0D0D0);
    }

    #[test]
    fn adding_colour_stays_inside_the_canvas_and_the_rectangle() {
        let mut buf = vec![0xFF000000; 6 * 4];
        let mut c = Canvas::new(&mut buf, 6, 4);
        c.add_rect(-2, -2, 4, 4, 0x00000080);
        c.add_rect(5, 3, 10, 10, 0x00000080);
        c.add_rect(100, 100, 5, 5, 0x00000080);
        c.add_rect(0, 0, 0, 3, 0x00000080);
        let lit: Vec<usize> = (0..buf.len()).filter(|&i| buf[i] != 0xFF000000).collect();
        assert_eq!(lit, [0, 1, 6, 7, 23], "左上角两列两行，与右下角一个像素");
    }

    /// 画布里亮着的像素（`x, y`），按行排。
    fn lit(buf: &[u32], w: usize) -> Vec<(usize, usize)> {
        (0..buf.len())
            .filter(|&i| buf[i] != BG)
            .map(|i| (i % w, i / w))
            .collect()
    }

    #[test]
    fn a_line_is_continuous_and_includes_both_ends() {
        let mut buf = vec![BG; 12 * 8];
        Canvas::new(&mut buf, 12, 8).line((1, 1), (10, 6), 1, 0xFFFFFFFF);
        let on = lit(&buf, 12);
        assert!(on.contains(&(1, 1)) && on.contains(&(10, 6)));
        // 沿着长轴（x）每一列都有，且相邻两列的 y 最多差一格：没有断口
        for x in 1..=10 {
            assert!(on.iter().any(|&(px, _)| px == x), "第 {x} 列断了");
        }
        let mut last = 1;
        for x in 1..=10 {
            let y = on.iter().find(|&&(px, _)| px == x).unwrap().1;
            assert!(y >= last && y - last <= 1, "第 {x} 列跳了：{last} → {y}");
            last = y;
        }
        // 一像素粗：每列只有一个
        assert_eq!(on.len(), 10);
    }

    #[test]
    fn horizontal_vertical_and_reversed_lines() {
        let mut buf = vec![BG; 10 * 6];
        Canvas::new(&mut buf, 10, 6).line((2, 3), (7, 3), 1, 0xFFFFFFFF);
        assert_eq!(
            lit(&buf, 10),
            [(2, 3), (3, 3), (4, 3), (5, 3), (6, 3), (7, 3)]
        );
        let mut buf = vec![BG; 10 * 6];
        Canvas::new(&mut buf, 10, 6).line((4, 1), (4, 4), 1, 0xFFFFFFFF);
        assert_eq!(lit(&buf, 10), [(4, 1), (4, 2), (4, 3), (4, 4)]);
        // 起点终点换过来画出同样的线
        let mut a = vec![BG; 10 * 6];
        let mut b = vec![BG; 10 * 6];
        Canvas::new(&mut a, 10, 6).line((1, 0), (8, 5), 1, 0xFFFFFFFF);
        Canvas::new(&mut b, 10, 6).line((8, 5), (1, 0), 1, 0xFFFFFFFF);
        assert_eq!(lit(&a, 10), lit(&b, 10));
    }

    #[test]
    fn a_dot_and_a_thick_line() {
        let mut buf = vec![BG; 9 * 9];
        Canvas::new(&mut buf, 9, 9).line((4, 4), (4, 4), 3, 0xFFFFFFFF);
        assert_eq!(lit(&buf, 9).len(), 9, "一个点就是一个 3×3 的方块");
        let mut buf = vec![BG; 9 * 9];
        Canvas::new(&mut buf, 9, 9).line((1, 4), (7, 4), 3, 0xFFFFFFFF);
        let on = lit(&buf, 9);
        assert!(on.contains(&(1, 3)) && on.contains(&(1, 5)) && on.contains(&(7, 3)));
        assert!(
            !on.contains(&(4, 2)) && !on.contains(&(4, 6)),
            "只有三像素粗"
        );
        // 粗细 0 当 1
        let mut buf = vec![BG; 9 * 9];
        Canvas::new(&mut buf, 9, 9).line((1, 4), (7, 4), 0, 0xFFFFFFFF);
        assert_eq!(lit(&buf, 9).len(), 7);
    }

    #[test]
    fn a_line_leaving_the_canvas_is_clipped_and_far_ends_do_not_hang() {
        let mut buf = vec![BG; 10 * 6];
        // 一头在画布外面：只画落在里面的那段
        Canvas::new(&mut buf, 10, 6).line((-5, 2), (4, 2), 1, 0xFFFFFFFF);
        assert_eq!(lit(&buf, 10), [(0, 2), (1, 2), (2, 2), (3, 2), (4, 2)]);
        // 完全在外面：什么也不画
        let mut buf = vec![BG; 10 * 6];
        let mut c = Canvas::new(&mut buf, 10, 6);
        c.line((-20, -20), (-3, -9), 1, 0xFFFFFFFF);
        c.line((30, 0), (30, 50), 1, 0xFFFFFFFF);
        c.line((0, -8), (9, -8), 1, 0xFFFFFFFF);
        assert!(lit(&buf, 10).is_empty());
        // 端点在几十亿开外，穿过画布：很快画完，对角线上有像素
        let mut buf = vec![BG; 10 * 6];
        Canvas::new(&mut buf, 10, 6).line(
            (-2_000_000_000, -2_000_000_000),
            (2_000_000_000, 2_000_000_000),
            3,
            0xFFFFFFFF,
        );
        assert!(lit(&buf, 10).contains(&(3, 3)));
        // 画布是空的也不 panic
        let mut empty: Vec<u32> = Vec::new();
        Canvas::new(&mut empty, 0, 0).line((0, 0), (5, 5), 3, 0xFFFFFFFF);
    }
}
