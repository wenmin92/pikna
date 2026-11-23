//! 软件绘制的最小画布：矩形、圆角矩形、覆盖率蒙版。
//!
//! 目标缓冲是不透明的 `0xAARRGGBB`（alpha 恒为 FF）；绘制用的颜色同样写成 `0xAARRGGBB`，
//! 但 alpha 表示不透明度（非预乘），按它与覆盖率合成到目标上。

/// 把 `color`（`0xAARRGGBB`，alpha 为不透明度）以覆盖率 `coverage`（0..=255）合成到不透明像素 `dst` 上。
#[inline]
pub fn blend(dst: u32, color: u32, coverage: u32) -> u32 {
    let a = ((color >> 24) * coverage + 127) / 255;
    if a == 0 {
        return dst;
    }
    let ch = |sh: u32| {
        let d = ((dst >> sh) & 0xFF) as i32;
        let c = ((color >> sh) & 0xFF) as i32;
        (d + ((c - d) * a as i32 + if c >= d { 127 } else { -127 }) / 255) as u32
    };
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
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
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut [u32], w: usize, h: usize) -> Self {
        assert!(buf.len() >= w * h, "缓冲区小于画布尺寸");
        Self { buf, w, h }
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

    /// 沿画布边缘描一圈 `thickness` 像素的线。
    pub fn border(&mut self, thickness: usize, color: u32) {
        let t = thickness.min(self.w / 2).min(self.h / 2);
        let (w, h) = (self.w, self.h);
        self.fill_rect(0, 0, w, t, color);
        self.fill_rect(0, (h - t) as i32, w, t, color);
        self.fill_rect(0, t as i32, t, h - 2 * t, color);
        self.fill_rect((w - t) as i32, t as i32, t, h - 2 * t, color);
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

    #[test]
    fn border_draws_four_edges() {
        let mut buf = vec![0xFF000000; 10 * 8];
        let mut c = Canvas::new(&mut buf, 10, 8);
        c.border(2, 0xFFFFFFFF);
        let lit = |x: usize, y: usize| buf[y * 10 + x] == 0xFFFFFFFF;
        assert!(lit(0, 0) && lit(9, 7) && lit(5, 1) && lit(1, 4) && lit(8, 4) && lit(5, 6));
        assert!(!lit(5, 4) && !lit(2, 2));
    }
}
