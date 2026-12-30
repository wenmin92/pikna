//! 像素热循环：位图、金字塔、缩放绘制、EXIF 方向变换。
//!
//! 约定：像素为预乘 alpha 的 `0xAARRGGBB`；不透明图像的 alpha 恒为 `0xFF`。
//! 本 crate 不依赖窗口系统，便于单元测试与基准测试。

mod annotate;
mod color;
mod difference;
mod expand;
mod fx;
mod par;
mod perspective;
mod plane;
mod quantize;
mod resize;
mod rotate;
mod sample;
mod stats;
mod straight;
mod transform;
mod watermark;

pub use annotate::{
    annotate_sheet, annotate_sheet_framed, apply_output_frame, auto_outline, dilated,
    erase_ellipse, erase_ellipse_rotated, erase_line, erase_rect, erase_rect_rotated,
    magnifier_patch, masked_patch, masked_patch_box, mosaic_region, outline_radius, rect_between,
    smooth_freehand, Annotation, CapStyle, CounterStyle, LineStyle, OutputFrame, PatchEffect,
    PatchMask,
};
pub use color::{Curve, ToSrgb};
pub use difference::difference;
pub use expand::Fill;
pub use fx::{auto_range, hue_of, Adjust, Channel, Fx};
pub use perspective::{is_valid_quad, Corners, UPRIGHT};
pub use plane::Plane;
pub use quantize::Quantized;
pub use resize::Filter;
pub use rotate::{rotated_size, Extent};
pub use stats::{Counter, Stats};
pub use watermark::{
    watermark_offset, ImageWatermark, TextWatermark, WatermarkPos, WatermarkScale,
};

use std::thread;

/// 预乘 alpha 的 ARGB 位图。
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    /// 全部像素不透明（绘制时可跳过合成）。
    pub opaque: bool,
}

impl Bitmap {
    pub fn from_argb(w: usize, h: usize, px: Vec<u32>, opaque: bool) -> Self {
        assert_eq!(px.len(), w * h, "像素数量与尺寸不符");
        Self { w, h, px, opaque }
    }

    /// 非预乘 RGBA8 → 预乘位图。
    pub fn from_rgba8(w: usize, h: usize, rgba: &[u8]) -> Self {
        Self::from_rgba8_rows(w, h, w * 4, rgba, false)
    }

    /// 已预乘 alpha 的 RGBA8（例如 TIFF 的 "associated alpha"）→ 位图。
    /// 颜色分量超过 alpha 的非法数据会被压到 alpha，保证预乘不变量。
    pub fn from_premul_rgba8(w: usize, h: usize, rgba: &[u8]) -> Self {
        Self::from_rgba8_rows(w, h, w * 4, rgba, true)
    }

    /// RGBA8 → 位图，相邻两行的起点相隔 `stride` 字节：系统解码器给的缓冲区常在行尾补齐字节。
    /// 最后一行后面的补齐可以不在 `rgba` 里。`premultiplied` 说明颜色分量是否已经乘过 alpha
    /// （规则见 [`Bitmap::from_premul_rgba8`]）。
    pub fn from_rgba8_rows(
        w: usize,
        h: usize,
        stride: usize,
        rgba: &[u8],
        premultiplied: bool,
    ) -> Self {
        let row_bytes = w * 4;
        assert!(stride >= row_bytes, "行距小于一行的字节数");
        let needed = if h == 0 {
            0
        } else {
            stride * (h - 1) + row_bytes
        };
        assert!(rgba.len() >= needed, "RGBA 数据不足");
        let (px, opaque) = if premultiplied {
            rgba_rows::<true>(w, h, stride, rgba)
        } else {
            rgba_rows::<false>(w, h, stride, rgba)
        };
        Self { w, h, px, opaque }
    }

    pub fn from_rgb8(w: usize, h: usize, rgb: &[u8]) -> Self {
        assert!(rgb.len() >= w * h * 3, "RGB 数据不足");
        let px = rgb[..w * h * 3]
            .chunks_exact(3)
            .map(|p| 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
            .collect();
        Self {
            w,
            h,
            px,
            opaque: true,
        }
    }

    pub fn from_gray8(w: usize, h: usize, gray: &[u8]) -> Self {
        assert!(gray.len() >= w * h, "灰度数据不足");
        let px = gray[..w * h]
            .iter()
            .map(|&g| 0xFF00_0000 | ((g as u32) * 0x0001_0101))
            .collect();
        Self {
            w,
            h,
            px,
            opaque: true,
        }
    }

    pub fn from_gray_alpha8(w: usize, h: usize, ga: &[u8]) -> Self {
        assert!(ga.len() >= w * h * 2, "灰度+Alpha 数据不足");
        let mut opaque = true;
        let px = ga[..w * h * 2]
            .chunks_exact(2)
            .map(|p| {
                let a = p[1] as u32;
                if a != 255 {
                    opaque = false;
                }
                let g = (p[0] as u32 * a + 127) / 255;
                (a << 24) | (g * 0x0001_0101)
            })
            .collect();
        Self { w, h, px, opaque }
    }

    /// 2×2 盒式滤波缩小一半（奇数尺寸时边缘取最近像素）。
    fn half(&self) -> Bitmap {
        let w2 = (self.w / 2).max(1);
        let h2 = (self.h / 2).max(1);
        let mut px = Vec::with_capacity(w2 * h2);
        for y in 0..h2 {
            let ya = (2 * y).min(self.h - 1) * self.w;
            let yb = (2 * y + 1).min(self.h - 1) * self.w;
            for x in 0..w2 {
                let xa = (2 * x).min(self.w - 1);
                let xb = (2 * x + 1).min(self.w - 1);
                px.push(avg4(
                    self.px[ya + xa],
                    self.px[ya + xb],
                    self.px[yb + xa],
                    self.px[yb + xb],
                ));
            }
        }
        Bitmap {
            w: w2,
            h: h2,
            px,
            opaque: self.opaque,
        }
    }
}

/// [`Bitmap::from_rgba8_rows`] 的逐像素转换；`PREMUL` 为真表示输入已经预乘（颜色压到不超过 alpha）。
/// 返回像素与“是否全部不透明”。调用方已核对过数据够长。
fn rgba_rows<const PREMUL: bool>(
    w: usize,
    h: usize,
    stride: usize,
    rgba: &[u8],
) -> (Vec<u32>, bool) {
    let mut opaque = true;
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = &rgba[y * stride..y * stride + w * 4];
        px.extend(row.chunks_exact(4).map(|p| {
            let a = p[3] as u32;
            if a == 255 {
                return 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
            }
            opaque = false;
            let c = |v: u8| {
                if PREMUL {
                    (v as u32).min(a)
                } else {
                    (v as u32 * a + 127) / 255
                }
            };
            a << 24 | c(p[0]) << 16 | c(p[1]) << 8 | c(p[2])
        }));
    }
    (px, opaque)
}

#[inline(always)]
fn avg4(a: u32, b: u32, c: u32, d: u32) -> u32 {
    const M: u32 = 0x00FF_00FF;
    let rb = (((a & M) + (b & M) + (c & M) + (d & M) + 0x0002_0002) >> 2) & M;
    let ag = ((((a >> 8) & M) + ((b >> 8) & M) + ((c >> 8) & M) + ((d >> 8) & M) + 0x0002_0002)
        >> 2)
        & M;
    rb | (ag << 8)
}

/// `t` 取 0..=256：返回 a*(256-t)/256 + b*t/256（逐通道，预乘 ARGB）。
#[inline(always)]
fn lerp(a: u32, b: u32, t: u32) -> u32 {
    const M: u32 = 0x00FF_00FF;
    let rb = (((a & M) * (256 - t) + (b & M) * t) >> 8) & M;
    let ag = (((a >> 8) & M) * (256 - t) + ((b >> 8) & M) * t) & 0xFF00_FF00;
    rb | ag
}

/// 预乘像素叠加到不透明背景上。
#[inline(always)]
fn composite(s: u32, bg: u32) -> u32 {
    let a = s >> 24;
    if a == 255 {
        return s;
    }
    let inv = 255 - a;
    let ch = |sh: u32| {
        let sc = (s >> sh) & 0xFF;
        let bc = (bg >> sh) & 0xFF;
        (sc + (bc * inv + 127) / 255).min(255)
    };
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

const CHECK_A: u32 = 0xFF30_3030;
const CHECK_B: u32 = 0xFF3C_3C3C;

/// 透明像素垫在目标坐标 (`x`, `y`) 处的棋盘格底色：16 像素一格，格子按目标的坐标定，
/// 所以不同的绘制方式画出来的透明区域接得上。
#[inline(always)]
fn checker(x: usize, y: usize) -> u32 {
    if ((x >> 4) ^ (y >> 4)) & 1 == 0 {
        CHECK_A
    } else {
        CHECK_B
    }
}

/// 多级金字塔（每级为上一级的一半），用于缩小显示时的高质量采样。
pub struct Pyramid {
    levels: Vec<Bitmap>,
}

impl Pyramid {
    pub fn new(base: Bitmap) -> Self {
        let mut levels = vec![base];
        loop {
            let last = levels.last().expect("至少有一级");
            if last.w.max(last.h) <= 16 {
                break;
            }
            let next = last.half();
            levels.push(next);
        }
        Self { levels }
    }

    /// 只有一级的“金字塔”：缩小显示时也直接采样这一级，不去建更小的各级。
    /// 预览这类算一次、画几下就扔的位图用它，省掉建各级的时间。
    pub fn flat(base: Bitmap) -> Self {
        Self { levels: vec![base] }
    }

    pub fn base(&self) -> &Bitmap {
        &self.levels[0]
    }

    /// 第 `i` 级（0 是原图，每高一级边长减半）；超出的取最小的一级。
    pub fn level(&self, i: usize) -> &Bitmap {
        &self.levels[i.min(self.levels.len() - 1)]
    }

    pub fn levels(&self) -> usize {
        self.levels.len()
    }

    /// 全部层级占用的像素内存（字节）。
    pub fn bytes(&self) -> usize {
        self.levels
            .iter()
            .map(|l| l.px.len() * std::mem::size_of::<u32>())
            .sum()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    /// 最近邻：交互（滚动/缩放）时使用。
    Fast,
    /// 双线性 + 金字塔：静止时使用；放大 ≥ 3 倍仍用最近邻以保持像素锐利。
    Good,
}

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    /// 图像左上角在目标缓冲中的位置（可为负）。
    pub ox: f64,
    pub oy: f64,
    pub zoom: f64,
}

#[derive(Clone, Copy)]
struct Col {
    a: u32,
    b: u32,
    w: u32,
}

/// 把一张图像坐标里的位图（标注的墨水覆盖层、马赛克补丁、进行中的一笔）按同一视图
/// 叠加到已经画好图的目标缓冲上：取样与 [`draw`] 是同一个坐标换算，笔画的落点与底下
/// 的图严格对齐；半透明像素 source-over 合成到目标已有的像素上（不是棋盘格），全透明
/// 的跳过。`img` 是这张位图左上角在图像坐标里的位置（可为负，出界部分不画）。
///
/// 没有金字塔：缩小时在基准级上双线性，位置不变、只是不如金字塔柔——覆盖层是交互期的
/// 过渡预览，烤进图里之后走的还是正式管线，最终以正式管线为准。
pub fn draw_overlay(
    dst: &mut [u32],
    dw: usize,
    dh: usize,
    bmp: &Bitmap,
    img: (i32, i32),
    p: Placement,
    q: Quality,
) {
    if dw == 0 || dh == 0 || bmp.w == 0 || bmp.h == 0 {
        return;
    }
    if p.zoom.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return;
    }
    assert!(dst.len() >= dw * dh, "目标缓冲过小");
    // 位图在屏幕上的范围：像素中心落在里面的整数行/列,范围外一点不碰
    let ox = p.ox + img.0 as f64 * p.zoom;
    let oy = p.oy + img.1 as f64 * p.zoom;
    let sw = bmp.w as f64 * p.zoom;
    let sh = bmp.h as f64 * p.zoom;
    let span = |o: f64, len: f64, max: usize| -> (usize, usize) {
        let a = (o - 0.5).ceil().max(0.0) as usize;
        let b = ((o + len - 0.5).ceil().max(0.0) as usize).min(max);
        (a.min(b), b)
    };
    let (x0, x1) = span(ox, sw, dw);
    let (y0, y1) = span(oy, sh, dh);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let nearest = q == Quality::Fast || p.zoom >= 3.0;
    let (maxx, maxy) = (bmp.w as isize - 1, bmp.h as isize - 1);
    // 屏幕像素中心 → 位图局部坐标的列换算表（与 draw_clipped 同一个 -0.5 中心约定）
    let cols: Vec<Col> = (x0..x1)
        .map(|x| {
            let f = (x as f64 + 0.5 - ox) / p.zoom;
            if nearest {
                let i = (f.floor() as isize).clamp(0, maxx) as u32;
                Col { a: i, b: i, w: 0 }
            } else {
                let g = (f - 0.5).clamp(0.0, maxx as f64);
                let i = g.floor();
                Col {
                    a: i as u32,
                    b: ((i as isize) + 1).min(maxx) as u32,
                    w: ((g - i) * 256.0) as u32,
                }
            }
        })
        .collect();
    for y in y0..y1 {
        let f = (y as f64 + 0.5 - oy) / p.zoom;
        let (ya, yb, wy) = if nearest {
            let i = (f.floor() as isize).clamp(0, maxy) as usize;
            (i, i, 0)
        } else {
            let g = (f - 0.5).clamp(0.0, maxy as f64);
            let i = g.floor();
            (
                i as usize,
                ((i as isize) + 1).min(maxy) as usize,
                ((g - i) * 256.0) as u32,
            )
        };
        let ra = &bmp.px[ya * bmp.w..(ya + 1) * bmp.w];
        let rb = &bmp.px[yb * bmp.w..(yb + 1) * bmp.w];
        let row = &mut dst[y * dw + x0..y * dw + x1];
        // 行头尾可能落在位图横向之外:中心在外面就跳过(与 draw 的裁边一致,列换算表已压住)
        for (i, o) in row.iter_mut().enumerate() {
            let c = cols[i];
            let s = if nearest {
                ra[c.a as usize]
            } else {
                let top = lerp(ra[c.a as usize], ra[c.b as usize], c.w);
                let bot = lerp(rb[c.a as usize], rb[c.b as usize], c.w);
                lerp(top, bot, wy)
            };
            if s >> 24 != 0 {
                *o = composite(s, *o);
            }
        }
    }
}

/// 把金字塔按 `p` 绘制到 `dst`（`dw`×`dh`，0xAARRGGBB）。图像之外的像素保持不变。
pub fn draw(dst: &mut [u32], dw: usize, dh: usize, pyr: &Pyramid, p: Placement, q: Quality) {
    draw_clipped(dst, dw, dh, 0..dw, 0..dh, pyr, p, q);
}

/// 同 [`draw`]，但只写 `cols` 与 `rows`（目标缓冲的列、行范围，含头不含尾）之内的像素，
/// 范围之外一点不碰。范围内每个像素的值与不裁剪时完全一样（取样只看它在图像里的位置，
/// 与裁剪范围无关），所以同一视图下，把两张图分别裁在分界线的两侧，拼出来的画面在线上是对得上的；
/// 并排对比的每一格也就是一个矩形裁剪。
#[allow(clippy::too_many_arguments)]
pub fn draw_clipped(
    dst: &mut [u32],
    dw: usize,
    dh: usize,
    cols: std::ops::Range<usize>,
    rows: std::ops::Range<usize>,
    pyr: &Pyramid,
    p: Placement,
    q: Quality,
) {
    if dw == 0 || dh == 0 || p.zoom.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return;
    }
    assert!(dst.len() >= dw * dh, "目标缓冲过小");
    let base = pyr.base();
    let sw = base.w as f64 * p.zoom;
    let sh = base.h as f64 * p.zoom;
    // 像素中心落在图像矩形内的整数范围
    let span = |o: f64, len: f64, max: usize| -> (usize, usize) {
        let a = (o - 0.5).ceil().max(0.0) as usize;
        let b = ((o + len - 0.5).ceil().max(0.0) as usize).min(max);
        (a.min(b), b)
    };
    let (x0, x1) = span(p.ox, sw, dw);
    let (y0, y1) = span(p.oy, sh, dh);
    // 再与要写的列、行范围取交集
    let (x0, x1) = (x0.max(cols.start), x1.min(cols.end));
    let (y0, y1) = (y0.max(rows.start), y1.min(rows.end));
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let lvl = if p.zoom < 1.0 {
        ((-p.zoom.log2()).floor() as usize).min(pyr.levels.len() - 1)
    } else {
        0
    };
    let src = &pyr.levels[lvl];
    let scale = p.zoom * (1usize << lvl) as f64; // 目标像素 / 本层像素
    let nearest = q == Quality::Fast || p.zoom >= 3.0;
    let maxx = src.w as isize - 1;
    let maxy = src.h as isize - 1;

    let cols: Vec<Col> = (x0..x1)
        .map(|x| {
            let f = (x as f64 + 0.5 - p.ox) / scale;
            if nearest {
                let i = (f.floor() as isize).clamp(0, maxx) as u32;
                Col { a: i, b: i, w: 0 }
            } else {
                let g = (f - 0.5).clamp(0.0, maxx as f64);
                let i = g.floor();
                Col {
                    a: i as u32,
                    b: ((i as isize) + 1).min(maxx) as u32,
                    w: ((g - i) * 256.0) as u32,
                }
            }
        })
        .collect();

    let src_opaque = src.opaque;
    let row = |y: usize, out: &mut [u32]| {
        let f = (y as f64 + 0.5 - p.oy) / scale;
        let (ya, yb, wy) = if nearest {
            let i = (f.floor() as isize).clamp(0, maxy) as usize;
            (i, i, 0)
        } else {
            let g = (f - 0.5).clamp(0.0, maxy as f64);
            let i = g.floor();
            (
                i as usize,
                ((i as isize) + 1).min(maxy) as usize,
                ((g - i) * 256.0) as u32,
            )
        };
        let ra = &src.px[ya * src.w..(ya + 1) * src.w];
        let rb = &src.px[yb * src.w..(yb + 1) * src.w];
        for (i, o) in out.iter_mut().enumerate() {
            let c = cols[i];
            let s = if nearest {
                ra[c.a as usize]
            } else {
                let top = lerp(ra[c.a as usize], ra[c.b as usize], c.w);
                let bot = lerp(rb[c.a as usize], rb[c.b as usize], c.w);
                lerp(top, bot, wy)
            };
            *o = if src_opaque {
                s
            } else {
                composite(s, checker(x0 + i, y))
            };
        }
    };

    let rows = y1 - y0;
    let region = &mut dst[y0 * dw..y1 * dw];
    let threads = if rows * (x1 - x0) >= 100_000 {
        thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(8)
    } else {
        1
    };
    if threads <= 1 {
        for (r, line) in region.chunks_mut(dw).enumerate() {
            row(y0 + r, &mut line[x0..x1]);
        }
    } else {
        let per = rows.div_ceil(threads);
        let row = &row;
        thread::scope(|s| {
            for (ci, chunk) in region.chunks_mut(per * dw).enumerate() {
                s.spawn(move || {
                    for (r, line) in chunk.chunks_mut(dw).enumerate() {
                        row(y0 + ci * per + r, &mut line[x0..x1]);
                    }
                });
            }
        });
    }
}

/// 把 `src` 原样（不缩放）摆到 `dst`（`dw`×`dh`，0xAARRGGBB）的 (`x`, `y`) 处，替换掉底下的像素；
/// 超出 `dst` 的部分裁掉。
///
/// 带透明的位图垫在与 [`draw`] 相同的棋盘格上，所以盖在 [`draw`] 画出来的同一块图像上，边缘接得上。
/// 矢量图放大之后按屏幕像素重新渲的那一块就是这样盖到放大的位图上的。
pub fn blit(dst: &mut [u32], dw: usize, dh: usize, src: &Bitmap, x: i64, y: i64) {
    assert!(dst.len() >= dw * dh, "目标缓冲过小");
    // 裁到目标之内的范围（目标坐标）
    let (x0, x1) = (x.max(0), (x + src.w as i64).min(dw as i64));
    let (y0, y1) = (y.max(0), (y + src.h as i64).min(dh as i64));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (from, n) = ((x0 - x) as usize, (x1 - x0) as usize);
    for dy in y0..y1 {
        let row = (dy - y) as usize * src.w;
        let s = &src.px[row + from..row + from + n];
        let at = dy as usize * dw + x0 as usize;
        let d = &mut dst[at..at + n];
        if src.opaque {
            d.copy_from_slice(s);
        } else {
            for (i, (o, &p)) in d.iter_mut().zip(s).enumerate() {
                *o = composite(p, checker(x0 as usize + i, dy as usize));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(w: usize, h: usize) -> Bitmap {
        let px = (0..w * h)
            .map(|i| 0xFF00_0000 | (i as u32 & 0xFFFFFF))
            .collect();
        Bitmap::from_argb(w, h, px, true)
    }

    #[test]
    fn rgba_premultiplies() {
        let b = Bitmap::from_rgba8(1, 1, &[200, 100, 50, 128]);
        assert!(!b.opaque);
        let p = b.px[0];
        assert_eq!(p >> 24, 128);
        assert_eq!((p >> 16) & 0xFF, (200 * 128 + 127) / 255);
    }

    #[test]
    fn premultiplied_input_is_kept_and_clamped() {
        let b = Bitmap::from_premul_rgba8(2, 1, &[64, 32, 0, 128, 10, 20, 30, 255]);
        assert!(!b.opaque);
        assert_eq!(b.px[0], 0x80402000);
        assert_eq!(b.px[1], 0xFF0A141E);
        // 颜色超过 alpha 的非法数据压到 alpha，且全不透明时标记为 opaque
        let b = Bitmap::from_premul_rgba8(1, 2, &[200, 0, 0, 100, 1, 2, 3, 255]);
        assert_eq!(b.px[0], 0x64640000);
        let b = Bitmap::from_premul_rgba8(1, 1, &[1, 2, 3, 255]);
        assert!(b.opaque);
    }

    /// 2×2，行距 12 字节：每行 8 字节像素加 4 字节补齐；最后一行后面没有补齐。
    const PADDED: [u8; 20] = [
        10, 20, 30, 255, 40, 50, 60, 128, 9, 9, 9, 9, //
        1, 2, 3, 255, 4, 5, 6, 0,
    ];

    #[test]
    fn padding_at_the_end_of_rows_is_skipped() {
        let b = Bitmap::from_rgba8_rows(2, 2, 12, &PADDED, false);
        assert_eq!(b.px, [0xFF0A141E, 0x8014191E, 0xFF010203, 0]);
        assert!(!b.opaque);
        // 没有补齐的紧凑数据，结果与老的入口一致
        let tight = [10, 20, 30, 255, 40, 50, 60, 128, 1, 2, 3, 255, 4, 5, 6, 0];
        assert_eq!(Bitmap::from_rgba8(2, 2, &tight).px, b.px);
        // 已预乘的：颜色压到 alpha 之内，alpha 为 0 的像素整个归零
        let b = Bitmap::from_rgba8_rows(2, 2, 12, &PADDED, true);
        assert_eq!(b.px, [0xFF0A141E, 0x8028323C, 0xFF010203, 0]);
        assert_eq!(Bitmap::from_premul_rgba8(2, 2, &tight).px, b.px);
    }

    #[test]
    fn rows_that_are_all_opaque_are_marked_opaque() {
        let data = [
            1, 2, 3, 255, 4, 5, 6, 255, 0, 0, 0, 0, 7, 8, 9, 255, 1, 1, 1, 255,
        ];
        let b = Bitmap::from_rgba8_rows(2, 2, 12, &data, false);
        assert!(b.opaque);
        assert_eq!(b.px, [0xFF010203, 0xFF040506, 0xFF070809, 0xFF010101]);
        // 空图像不读任何数据
        let empty = Bitmap::from_rgba8_rows(0, 0, 0, &[], false);
        assert!(empty.px.is_empty() && empty.opaque);
    }

    #[test]
    #[should_panic(expected = "行距小于一行")]
    fn a_stride_shorter_than_a_row_is_refused() {
        Bitmap::from_rgba8_rows(2, 1, 4, &[0; 8], false);
    }

    #[test]
    #[should_panic(expected = "RGBA 数据不足")]
    fn data_shorter_than_the_rows_need_is_refused() {
        // 两行、行距 12：至少要 12 + 8 = 20 字节
        Bitmap::from_rgba8_rows(2, 2, 12, &[0; 19], false);
    }

    #[test]
    fn half_averages_blocks() {
        let b = Bitmap::from_argb(
            2,
            2,
            vec![0xFF000000, 0xFF0000FF, 0xFF00FF00, 0xFF00FFFF],
            true,
        );
        let h = b.half();
        assert_eq!((h.w, h.h), (1, 1));
        // B: (0+255+0+255)/4 = 127.5 -> 128 (加 2 后右移)，G 同理
        assert_eq!(h.px[0] & 0xFF, 128);
        assert_eq!((h.px[0] >> 8) & 0xFF, 128);
    }

    #[test]
    fn pyramid_levels_shrink() {
        let p = Pyramid::new(ramp(1000, 500));
        assert!(p.levels() >= 6);
        assert_eq!(p.base().w, 1000);
        // 各层面积之和约为底层的 4/3
        let base = 1000 * 500 * 4;
        assert!(
            p.bytes() > base && p.bytes() < base * 3 / 2,
            "{}",
            p.bytes()
        );
    }

    #[test]
    fn level_picks_the_requested_size_and_clamps_to_the_smallest() {
        let p = Pyramid::new(ramp(100, 60));
        assert_eq!((p.level(0).w, p.level(0).h), (100, 60));
        assert_eq!((p.level(1).w, p.level(1).h), (50, 30));
        assert_eq!((p.level(2).w, p.level(2).h), (25, 15));
        let last = p.levels() - 1;
        assert_eq!(p.level(last).w, p.level(last + 5).w);
    }

    #[test]
    fn a_flat_pyramid_is_just_its_base_and_still_draws_when_zoomed_out() {
        let img = ramp(40, 40);
        let flat = Pyramid::flat(img.clone());
        assert_eq!(flat.levels(), 1);
        assert_eq!(flat.level(3).w, 40);
        assert_eq!(flat.bytes(), 40 * 40 * 4);
        // 缩到 30%：完整的金字塔会去取更小的一级，只有一级的就直接采样底层，哪样都不该越界或空着
        let mut dst = vec![0u32; 16 * 16];
        let place = Placement {
            ox: 2.0,
            oy: 2.0,
            zoom: 0.3,
        };
        draw(&mut dst, 16, 16, &flat, place, Quality::Good);
        assert_ne!(dst[8 * 16 + 8], 0);
        assert_eq!(dst[0], 0);
    }

    #[test]
    fn draw_identity_at_100_percent() {
        let img = ramp(8, 6);
        let pyr = Pyramid::new(img.clone());
        let mut dst = vec![0u32; 8 * 6];
        draw(
            &mut dst,
            8,
            6,
            &pyr,
            Placement {
                ox: 0.0,
                oy: 0.0,
                zoom: 1.0,
            },
            Quality::Good,
        );
        assert_eq!(dst, img.px);
    }

    #[test]
    fn draw_nearest_magnifies_by_replication() {
        let img = Bitmap::from_argb(2, 1, vec![0xFF111111, 0xFF222222], true);
        let pyr = Pyramid::new(img);
        let mut dst = vec![0u32; 4];
        draw(
            &mut dst,
            4,
            1,
            &pyr,
            Placement {
                ox: 0.0,
                oy: 0.0,
                zoom: 2.0,
            },
            Quality::Fast,
        );
        assert_eq!(dst, vec![0xFF111111, 0xFF111111, 0xFF222222, 0xFF222222]);
    }

    #[test]
    fn draw_leaves_outside_untouched_and_clips() {
        let img = Bitmap::from_argb(2, 2, vec![0xFFAAAAAA; 4], true);
        let pyr = Pyramid::new(img);
        let mut dst = vec![0xFF000000u32; 6 * 6];
        draw(
            &mut dst,
            6,
            6,
            &pyr,
            Placement {
                ox: 2.0,
                oy: 2.0,
                zoom: 1.0,
            },
            Quality::Good,
        );
        assert_eq!(dst[2 * 6 + 2], 0xFFAAAAAA);
        assert_eq!(dst[3 * 6 + 3], 0xFFAAAAAA);
        assert_eq!(dst[0], 0xFF000000);
        assert_eq!(dst[4 * 6 + 4], 0xFF000000);
        // 部分在窗口外也不应越界
        draw(
            &mut dst,
            6,
            6,
            &pyr,
            Placement {
                ox: -1.0,
                oy: 5.0,
                zoom: 1.0,
            },
            Quality::Good,
        );
    }

    /// 在 `w`×`h` 的黑底上按 `p` 画 `img`，只写 `cols` 之内的列。
    fn drawn_in(
        img: &Bitmap,
        (w, h): (usize, usize),
        cols: std::ops::Range<usize>,
        p: Placement,
        q: Quality,
    ) -> Vec<u32> {
        let pyr = Pyramid::new(img.clone());
        let mut dst = vec![0xFF000000u32; w * h];
        draw_clipped(&mut dst, w, h, cols, 0..h, &pyr, p, q);
        dst
    }

    #[test]
    fn a_clipped_draw_writes_only_its_columns_and_matches_the_full_draw_there() {
        let img = ramp(40, 30);
        // 放大、缩小、带偏移，最近邻与双线性都试一遍
        for (zoom, ox, oy) in [(1.0, 3.0, 2.0), (0.5, -4.0, 1.5), (2.5, -10.0, -7.25)] {
            for q in [Quality::Fast, Quality::Good] {
                let p = Placement { ox, oy, zoom };
                let full = drawn_in(&img, (50, 40), 0..50, p, q);
                let part = drawn_in(&img, (50, 40), 12..31, p, q);
                for y in 0..40 {
                    for x in 0..50 {
                        let i = y * 50 + x;
                        if (12..31).contains(&x) {
                            assert_eq!(part[i], full[i], "列 {x} 行 {y}，zoom {zoom}");
                        } else {
                            assert_eq!(part[i], 0xFF000000, "裁剪范围之外不该被写：列 {x}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn two_clipped_halves_make_the_same_picture_as_one_full_draw() {
        let img = ramp(37, 29);
        let p = Placement {
            ox: 2.0,
            oy: 3.0,
            zoom: 1.0,
        };
        let full = drawn_in(&img, (45, 36), 0..45, p, Quality::Good);
        let pyr = Pyramid::new(img.clone());
        let mut dst = vec![0xFF000000u32; 45 * 36];
        draw_clipped(&mut dst, 45, 36, 0..20, 0..36, &pyr, p, Quality::Good);
        draw_clipped(&mut dst, 45, 36, 20..45, 0..36, &pyr, p, Quality::Good);
        assert_eq!(dst, full, "分界线两侧不该有缝");
    }

    #[test]
    fn a_clip_wider_than_the_buffer_or_empty_is_harmless() {
        let img = ramp(8, 6);
        let p = Placement {
            ox: 0.0,
            oy: 0.0,
            zoom: 1.0,
        };
        // 超出缓冲宽度的部分按缓冲宽度算，与不裁剪一样
        let full = drawn_in(&img, (8, 6), 0..8, p, Quality::Good);
        assert_eq!(drawn_in(&img, (8, 6), 0..1000, p, Quality::Good), full);
        // 空范围、倒置的范围、整个在缓冲右边的范围：什么也不写
        let nothing = vec![0xFF000000u32; 8 * 6];
        assert_eq!(drawn_in(&img, (8, 6), 3..3, p, Quality::Good), nothing);
        #[allow(clippy::reversed_empty_ranges)]
        let backwards = 5..2;
        assert_eq!(drawn_in(&img, (8, 6), backwards, p, Quality::Good), nothing);
        assert_eq!(drawn_in(&img, (8, 6), 20..30, p, Quality::Good), nothing);
    }

    #[test]
    fn a_translucent_picture_keeps_the_same_checkerboard_when_clipped() {
        // 带透明的图垫在按缓冲坐标排的棋盘格上：裁剪不能让棋盘格错位
        let px = vec![0x80402000u32; 24 * 24];
        let img = Bitmap::from_argb(24, 24, px, false);
        let p = Placement {
            ox: 0.0,
            oy: 0.0,
            zoom: 1.0,
        };
        let full = drawn_in(&img, (24, 24), 0..24, p, Quality::Good);
        let part = drawn_in(&img, (24, 24), 7..19, p, Quality::Good);
        for y in 0..24 {
            for x in 7..19 {
                assert_eq!(part[y * 24 + x], full[y * 24 + x]);
            }
        }
    }

    #[test]
    fn blit_replaces_the_pixels_under_it_and_nothing_else() {
        let tile = Bitmap::from_argb(
            2,
            2,
            vec![0xFF010101, 0xFF020202, 0xFF030303, 0xFF040404],
            true,
        );
        let mut dst = vec![0xFF000000u32; 5 * 4];
        blit(&mut dst, 5, 4, &tile, 2, 1);
        let mut want = vec![0xFF000000u32; 5 * 4];
        want[5 + 2..5 + 4].copy_from_slice(&[0xFF010101, 0xFF020202]);
        want[10 + 2..10 + 4].copy_from_slice(&[0xFF030303, 0xFF040404]);
        assert_eq!(dst, want);
    }

    #[test]
    fn blit_clips_on_every_side_without_going_out_of_bounds() {
        let tile = Bitmap::from_argb(3, 3, (1..=9).map(|n| 0xFF00_0000 | n).collect(), true);
        // 左上角伸出去：只剩右下的 2×2（5 6 / 8 9）
        let mut dst = vec![0u32; 4 * 4];
        blit(&mut dst, 4, 4, &tile, -1, -1);
        assert_eq!(dst[0], 0xFF00_0005);
        assert_eq!(dst[1], 0xFF00_0006);
        assert_eq!(dst[4], 0xFF00_0008);
        assert_eq!(dst[5], 0xFF00_0009);
        assert_eq!(dst.iter().filter(|&&p| p != 0).count(), 4);
        // 右下角伸出去：只剩左上的 1×1
        let mut dst = vec![0u32; 4 * 4];
        blit(&mut dst, 4, 4, &tile, 3, 3);
        assert_eq!(dst[15], 0xFF00_0001);
        assert_eq!(dst.iter().filter(|&&p| p != 0).count(), 1);
        // 整块在外面：什么也不动，也不会因为坐标极端而出事
        for (x, y) in [
            (4, 0),
            (0, 4),
            (-3, 0),
            (0, -3),
            (i64::MAX / 2, 0),
            (i64::MIN / 2, 0),
        ] {
            let mut dst = vec![0u32; 4 * 4];
            blit(&mut dst, 4, 4, &tile, x, y);
            assert!(dst.iter().all(|&p| p == 0), "({x}, {y})");
        }
    }

    #[test]
    fn a_translucent_blit_sits_on_the_same_checkerboard_draw_uses() {
        // 半透明的红：画出来的与 draw 在同一位置、同一倍数下画出来的逐像素相同，
        // 盖在 draw 画的同一块图像上才接得上
        let (w, h) = (40, 36);
        let px = (0..w * h)
            .map(|i| match i % 3 {
                0 => 0,
                1 => 0x8080_0000,
                _ => 0xFFC0_2010,
            })
            .collect();
        let img = Bitmap::from_argb(w, h, px, false);
        let pyr = Pyramid::new(img.clone());
        let (dw, dh) = (70, 60);
        let mut drawn = vec![0xFF11_2233u32; dw * dh];
        let place = Placement {
            ox: 13.0,
            oy: 9.0,
            zoom: 1.0,
        };
        draw(&mut drawn, dw, dh, &pyr, place, Quality::Fast);
        let mut blitted = vec![0xFF11_2233u32; dw * dh];
        blit(&mut blitted, dw, dh, &img, 13, 9);
        assert_eq!(blitted, drawn);
    }

    #[test]
    fn an_empty_target_or_tile_is_a_no_op() {
        let tile = Bitmap::from_argb(1, 1, vec![0xFF010203], true);
        blit(&mut [], 0, 0, &tile, 0, 0);
        let empty = Bitmap::from_argb(0, 0, Vec::new(), true);
        let mut dst = vec![7u32; 4];
        blit(&mut dst, 2, 2, &empty, 0, 0);
        assert_eq!(dst, [7; 4]);
    }

    #[test]
    fn orientation_6_rotates_clockwise() {
        // 源 2x3：第一行 a b；第二行 c d；第三行 e f
        let src = Bitmap::from_argb(2, 3, vec![1, 2, 3, 4, 5, 6], true);
        let r = src.oriented(6);
        assert_eq!((r.w, r.h), (3, 2));
        // 顺时针 90°：第一行 = 最后一行自左向右反读后…即 e c a / f d b
        assert_eq!(r.px, vec![5, 3, 1, 6, 4, 2]);
    }

    #[test]
    fn orientation_3_is_180() {
        let src = Bitmap::from_argb(2, 2, vec![1, 2, 3, 4], true);
        assert_eq!(src.oriented(3).px, vec![4, 3, 2, 1]);
    }

    #[test]
    fn orientation_8_rotates_counter_clockwise() {
        let src = Bitmap::from_argb(2, 3, vec![1, 2, 3, 4, 5, 6], true);
        let r = src.oriented(8);
        assert_eq!((r.w, r.h), (3, 2));
        assert_eq!(r.px, vec![2, 4, 6, 1, 3, 5]);
    }

    #[test]
    fn orientation_invalid_is_noop() {
        let src = Bitmap::from_argb(2, 1, vec![1, 2], true);
        assert_eq!(src.oriented(0).px, vec![1, 2]);
    }
}
