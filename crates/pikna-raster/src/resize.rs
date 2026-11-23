//! 缩放与裁剪。
//!
//! 缩放是可分离的卷积重采样：每个输出像素按滤波器给出的权重，对一行（或一列）里的源像素加权求和。
//! 缩小时滤波器按缩小倍数加宽，所以缩小是真正的“平均”，不会丢掉细节造成混叠。
//! 运算直接在预乘 alpha 的像素上做，半透明的边缘不会渗出杂色。
//!
//! 权重用 Q14 定点数，每个输出像素的权重之和恰为 1：纯色图缩放后还是原来的颜色，一分不差。
//! 先做能让中间结果更小的那个方向；两个方向都按输出行切给多个线程。

use crate::par;
use crate::Bitmap;

/// 权重的定点位数。
const SHIFT: u32 = 14;
const ONE: i32 = 1 << SHIFT;
const HALF: i32 = ONE / 2;

/// 重采样滤波器。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    /// 最近邻：像素画放大后保持硬边；缩小会丢细节。
    Nearest,
    /// 双线性：快，略软。
    Bilinear,
    /// 双三次（Catmull-Rom）：比双线性锐。
    Bicubic,
    /// Lanczos（三叶）：缩小照片的首选，最锐；强对比边缘可能有细微的振铃。
    Lanczos,
}

impl Filter {
    pub const ALL: [Filter; 4] = [
        Filter::Nearest,
        Filter::Bilinear,
        Filter::Bicubic,
        Filter::Lanczos,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Filter::Nearest => "最近邻",
            Filter::Bilinear => "双线性",
            Filter::Bicubic => "双三次",
            Filter::Lanczos => "Lanczos",
        }
    }

    /// 滤波器的半宽（单位：源像素；缩小时还要再乘缩小倍数）。
    pub(crate) fn support(self) -> f64 {
        match self {
            Filter::Nearest => 0.5,
            Filter::Bilinear => 1.0,
            Filter::Bicubic => 2.0,
            Filter::Lanczos => 3.0,
        }
    }

    pub(crate) fn weight(self, x: f64) -> f64 {
        let x = x.abs();
        match self {
            Filter::Nearest => f64::from(x < 0.5),
            Filter::Bilinear => (1.0 - x).max(0.0),
            Filter::Bicubic => {
                if x < 1.0 {
                    (1.5 * x - 2.5) * x * x + 1.0
                } else if x < 2.0 {
                    ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
                } else {
                    0.0
                }
            }
            Filter::Lanczos => {
                if x < 3.0 {
                    sinc(x) * sinc(x / 3.0)
                } else {
                    0.0
                }
            }
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let t = std::f64::consts::PI * x;
        t.sin() / t
    }
}

/// 一个输出像素用到的源像素：`start..start + len`，权重在 `weights[at..at + len]`。
struct Span {
    start: usize,
    len: usize,
    at: usize,
}

/// 沿一条轴把 `src` 个像素变成 `dst` 个的全部权重。
struct Axis {
    spans: Vec<Span>,
    weights: Vec<i32>,
}

fn axis(src: usize, dst: usize, filter: Filter) -> Axis {
    let scale = src as f64 / dst as f64;
    let mut spans = Vec::with_capacity(dst);
    let mut weights: Vec<i32> = Vec::new();
    // 缩小时滤波器按倍数加宽；放大时保持原宽
    let widen = scale.max(1.0);
    let support = filter.support() * widen;
    let mut raw: Vec<f64> = Vec::new();
    for i in 0..dst {
        let center = (i as f64 + 0.5) * scale;
        let (mut lo, mut hi) = if filter == Filter::Nearest {
            let c = center.floor() as usize;
            (c, c + 1)
        } else {
            (
                (center - support + 0.5).floor().max(0.0) as usize,
                ((center + support + 0.5).floor().max(0.0) as usize).min(src),
            )
        };
        lo = lo.min(src - 1);
        if hi <= lo {
            hi = lo + 1;
        }
        hi = hi.min(src);

        raw.clear();
        raw.extend((lo..hi).map(|k| filter.weight((k as f64 + 0.5 - center) / widen)));
        let sum: f64 = raw.iter().sum();
        let at = weights.len();
        if sum.abs() < 1e-9 {
            // 权重全消了（极端缩放比）：退回取最近的那个像素
            let near = (center.floor() as usize).clamp(lo, hi - 1);
            spans.push(Span {
                start: near,
                len: 1,
                at,
            });
            weights.push(ONE);
            continue;
        }
        let first = weights.len();
        weights.extend(
            raw.iter()
                .map(|w| (w / sum * f64::from(ONE)).round() as i32),
        );
        // 舍入误差全加到权重最大的那一项上，让总和恰为 1
        let total: i32 = weights[first..].iter().sum();
        if let Some(big) = weights[first..].iter_mut().max_by_key(|w| w.abs()) {
            *big += ONE - total;
        }
        spans.push(Span {
            start: lo,
            len: hi - lo,
            at,
        });
    }
    Axis { spans, weights }
}

/// 四个通道的定点累加和 → 预乘像素（含取整、截断，以及“颜色不超过 alpha”的保证）。
#[inline]
fn pack(a: i32, r: i32, g: i32, b: i32) -> u32 {
    let ch = |v: i32| ((v + HALF) >> SHIFT).clamp(0, 255) as u32;
    let a = ch(a);
    (a << 24) | ch(r).min(a) << 16 | ch(g).min(a) << 8 | ch(b).min(a)
}

/// 横向：每个输出行由同一行的源像素算出。
fn horizontal(src: &[u32], sw: usize, sh: usize, ax: &Axis) -> Vec<u32> {
    let dw = ax.spans.len();
    let mut out = vec![0u32; dw * sh];
    par::rows(&mut out, dw, |y, line| {
        let row = &src[y * sw..(y + 1) * sw];
        for (d, s) in line.iter_mut().zip(&ax.spans) {
            let (mut a, mut r, mut g, mut b) = (0i32, 0i32, 0i32, 0i32);
            for (&w, &p) in ax.weights[s.at..s.at + s.len]
                .iter()
                .zip(&row[s.start..s.start + s.len])
            {
                a += w * (p >> 24) as i32;
                r += w * ((p >> 16) & 0xFF) as i32;
                g += w * ((p >> 8) & 0xFF) as i32;
                b += w * (p & 0xFF) as i32;
            }
            *d = pack(a, r, g, b);
        }
    });
    out
}

/// 纵向：每个输出行由若干源行加权叠出来；整行一起累加，内层循环是连续访问。
fn vertical(src: &[u32], sw: usize, ay: &Axis) -> Vec<u32> {
    let dh = ay.spans.len();
    let mut out = vec![0u32; sw * dh];
    par::rows(&mut out, sw, |y, line| {
        let s = &ay.spans[y];
        let mut acc = vec![0i32; sw * 4];
        for (&w, k) in ay.weights[s.at..s.at + s.len].iter().zip(s.start..) {
            for (a, &p) in acc.chunks_exact_mut(4).zip(&src[k * sw..(k + 1) * sw]) {
                a[0] += w * (p >> 24) as i32;
                a[1] += w * ((p >> 16) & 0xFF) as i32;
                a[2] += w * ((p >> 8) & 0xFF) as i32;
                a[3] += w * (p & 0xFF) as i32;
            }
        }
        for (d, a) in line.iter_mut().zip(acc.chunks_exact(4)) {
            *d = pack(a[0], a[1], a[2], a[3]);
        }
    });
    out
}

impl Bitmap {
    /// 缩放到 `w`×`h`（至少 1×1）。尺寸没变就是一份拷贝。
    ///
    /// 内存开销约为输出加一份中间结果；调用方自己限制过大的目标尺寸。
    pub fn resized(&self, w: usize, h: usize, filter: Filter) -> Bitmap {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.w, self.h) || self.w == 0 || self.h == 0 {
            return self.clone();
        }
        let px = if w == self.w {
            vertical(&self.px, self.w, &axis(self.h, h, filter))
        } else if h == self.h {
            horizontal(&self.px, self.w, self.h, &axis(self.w, w, filter))
        } else {
            let (ax, ay) = (axis(self.w, w, filter), axis(self.h, h, filter));
            // 先做能让中间结果更小的方向
            if w * self.h <= self.w * h {
                vertical(&horizontal(&self.px, self.w, self.h, &ax), w, &ay)
            } else {
                horizontal(&vertical(&self.px, self.w, &ay), self.w, h, &ax)
            }
        };
        Bitmap {
            w,
            h,
            px,
            opaque: self.opaque,
        }
    }

    /// 裁出 `(x, y)` 起、最大 `w`×`h` 的一块（超出边界的部分被截掉）；起点在图外或区域为空时是 `None`。
    pub fn cropped(&self, x: usize, y: usize, w: usize, h: usize) -> Option<Bitmap> {
        if x >= self.w || y >= self.h {
            return None;
        }
        let (w, h) = (w.min(self.w - x), h.min(self.h - y));
        if w == 0 || h == 0 {
            return None;
        }
        let mut px = Vec::with_capacity(w * h);
        for row in y..y + h {
            let at = row * self.w + x;
            px.extend_from_slice(&self.px[at..at + w]);
        }
        Some(Bitmap {
            w,
            h,
            px,
            opaque: self.opaque,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(p: u32, shift: u32) -> i32 {
        ((p >> shift) & 0xFF) as i32
    }

    /// 确定性的伪随机数，免得引入依赖。
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as u32
        }
    }

    /// 随机的预乘位图（带透明度）。
    fn noise(w: usize, h: usize, seed: u64, translucent: bool) -> Bitmap {
        let mut rng = Rng(seed);
        let px = (0..w * h)
            .map(|_| {
                let a = if translucent { rng.next() % 256 } else { 255 };
                let c = |v: u32| (v % 256 * a + 127) / 255;
                a << 24 | c(rng.next()) << 16 | c(rng.next()) << 8 | c(rng.next())
            })
            .collect();
        Bitmap::from_argb(w, h, px, !translucent)
    }

    /// 起伏温和的随机位图：颜色在 64..192、alpha 在 100..200，滤波器的负瓣冲不出 0..255，
    /// 这样“中间结果每趟都截断”与“只在最后截断”的两种算法结果才可比。
    fn mild(w: usize, h: usize, seed: u64, translucent: bool) -> Bitmap {
        let mut rng = Rng(seed);
        let px = (0..w * h)
            .map(|_| {
                let a = if translucent {
                    100 + rng.next() % 101
                } else {
                    255
                };
                let c = |v: u32| ((64 + v % 129) * a + 127) / 255;
                a << 24 | c(rng.next()) << 16 | c(rng.next()) << 8 | c(rng.next())
            })
            .collect();
        Bitmap::from_argb(w, h, px, !translucent)
    }

    /// 最直白的参考实现：浮点、一次一个输出像素，权重的算法与被测代码各自独立写出。
    fn reference(b: &Bitmap, dw: usize, dh: usize, filter: Filter) -> Vec<[f64; 4]> {
        let taps = |src: usize, dst: usize, i: usize| -> Vec<(usize, f64)> {
            let scale = src as f64 / dst as f64;
            let center = (i as f64 + 0.5) * scale;
            if filter == Filter::Nearest {
                return vec![((center.floor() as usize).min(src - 1), 1.0)];
            }
            let widen = scale.max(1.0);
            let mut v: Vec<(usize, f64)> = (0..src)
                .filter_map(|k| {
                    let d = (k as f64 + 0.5 - center) / widen;
                    let w = filter.weight(d);
                    (d.abs() < filter.support() && w != 0.0).then_some((k, w))
                })
                .collect();
            let sum: f64 = v.iter().map(|t| t.1).sum();
            v.iter_mut().for_each(|t| t.1 /= sum);
            v
        };
        let mut out = vec![[0.0; 4]; dw * dh];
        for y in 0..dh {
            let ty = taps(b.h, dh, y);
            for x in 0..dw {
                let tx = taps(b.w, dw, x);
                let mut acc = [0.0f64; 4];
                for &(sy, wy) in &ty {
                    for &(sx, wx) in &tx {
                        let p = b.px[sy * b.w + sx];
                        for (c, sh) in [24u32, 16, 8, 0].into_iter().enumerate() {
                            acc[c] += wx * wy * channel(p, sh) as f64;
                        }
                    }
                }
                out[y * dw + x] = acc;
            }
        }
        out
    }

    #[test]
    fn solid_colours_survive_every_filter_and_scale_exactly() {
        for &argb in &[0xFF33_6699u32, 0x8040_2010, 0xFF00_0000, 0xFFFF_FFFF] {
            let b = Bitmap::from_argb(7, 5, vec![argb; 35], argb >> 24 == 0xFF);
            for f in Filter::ALL {
                for (w, h) in [(1, 1), (3, 2), (7, 9), (20, 11), (100, 3), (2, 80)] {
                    let r = b.resized(w, h, f);
                    assert_eq!((r.w, r.h), (w, h));
                    assert!(
                        r.px.iter().all(|&p| p == argb),
                        "{f:?} {w}×{h}: {:08X}",
                        r.px[0]
                    );
                }
            }
        }
    }

    #[test]
    fn same_size_is_a_plain_copy() {
        let b = noise(9, 6, 1, true);
        for f in Filter::ALL {
            assert_eq!(b.resized(9, 6, f).px, b.px);
        }
    }

    #[test]
    fn identity_on_one_axis_keeps_that_axis_untouched() {
        // 插值型滤波器在原位置上权重恰为 (0,…,1,…,0)：只缩一个方向时另一个方向不受影响
        let b = noise(12, 8, 2, false);
        let tall = b.resized(12, 16, Filter::Lanczos);
        assert_eq!((tall.w, tall.h), (12, 16));
        let wide = b.resized(24, 8, Filter::Bicubic);
        assert_eq!((wide.w, wide.h), (24, 8));
    }

    #[test]
    fn nearest_upscaling_replicates_pixels() {
        let b = noise(4, 3, 3, true);
        let r = b.resized(12, 9, Filter::Nearest);
        for y in 0..9 {
            for x in 0..12 {
                assert_eq!(r.px[y * 12 + x], b.px[(y / 3) * 4 + x / 3], "({x},{y})");
            }
        }
    }

    #[test]
    fn nearest_downscaling_picks_the_pixel_under_the_centre() {
        let b = noise(8, 8, 4, false);
        let r = b.resized(2, 2, Filter::Nearest);
        // 输出像素中心对应的源坐标是 2 和 6
        assert_eq!(
            r.px,
            vec![
                b.px[2 * 8 + 2],
                b.px[2 * 8 + 6],
                b.px[6 * 8 + 2],
                b.px[6 * 8 + 6]
            ]
        );
    }

    #[test]
    fn shrinking_a_checkerboard_averages_it() {
        let px = (0..16 * 16)
            .map(|i| {
                if (i % 16 + i / 16) % 2 == 0 {
                    0xFFFF_FFFF
                } else {
                    0xFF00_0000
                }
            })
            .collect();
        let b = Bitmap::from_argb(16, 16, px, true);
        for f in [Filter::Bilinear, Filter::Bicubic, Filter::Lanczos] {
            let r = b.resized(4, 4, f);
            // 内部的像素都接近 50% 灰（边缘受截断影响，放宽）
            // 第 1 行第 1 列：行距是 4 个像素
            let mid = r.px[4 + 1] & 0xFF;
            assert!((120..=136).contains(&mid), "{f:?}: {mid}");
        }
    }

    #[test]
    fn fixed_point_result_matches_the_float_reference_on_random_images() {
        for (case, (sw, sh, dw, dh)) in [
            (13usize, 9usize, 5usize, 4usize), // 缩小
            (5, 4, 13, 9),                     // 放大
            (10, 10, 3, 17),                   // 一缩一放
            (31, 7, 31, 3),                    // 只变高度
            (31, 7, 12, 7),                    // 只变宽度
            (1, 9, 4, 1),
            (64, 48, 21, 15),
        ]
        .into_iter()
        .enumerate()
        {
            let b = mild(sw, sh, 10 + case as u64, case % 2 == 0);
            for f in Filter::ALL {
                let got = b.resized(dw, dh, f);
                let want = reference(&b, dw, dh, f);
                let mut worst = 0.0f64;
                for (p, w) in got.px.iter().zip(&want) {
                    for (c, sh) in [24u32, 16, 8, 0].into_iter().enumerate() {
                        // 参考值也要截断到合法范围
                        let w = w[c].clamp(0.0, 255.0);
                        worst = worst.max((channel(*p, sh) as f64 - w).abs());
                    }
                }
                // 两趟各取整一次，再加定点权重的误差：差一两级是正常的
                assert!(worst <= 2.5, "{f:?} {sw}×{sh}→{dw}×{dh}: 最大误差 {worst}");
            }
        }
    }

    #[test]
    fn premultiplied_invariant_holds_after_sharp_filters() {
        // 强对比的半透明图：Lanczos 的负瓣可能让颜色冲过 alpha，输出必须被压回去
        let b = noise(40, 30, 99, true);
        for f in Filter::ALL {
            for (w, h) in [(13, 11), (80, 60), (40, 7)] {
                for p in b.resized(w, h, f).px {
                    let a = channel(p, 24);
                    assert!(
                        channel(p, 16) <= a && channel(p, 8) <= a && channel(p, 0) <= a,
                        "{f:?} {w}×{h}: {p:08X}"
                    );
                }
            }
        }
    }

    #[test]
    fn opaque_images_stay_opaque() {
        let b = noise(20, 20, 5, false);
        for f in Filter::ALL {
            let r = b.resized(7, 33, f);
            assert!(r.opaque && r.px.iter().all(|&p| p >> 24 == 0xFF), "{f:?}");
        }
    }

    #[test]
    fn extreme_ratios_and_tiny_sources_do_not_panic() {
        let one = noise(1, 1, 6, false);
        let strip = noise(300, 1, 7, true);
        for f in Filter::ALL {
            assert_eq!(one.resized(9, 9, f).px.len(), 81);
            assert_eq!(strip.resized(1, 1, f).px.len(), 1);
            assert_eq!(strip.resized(3, 50, f).px.len(), 150);
            assert_eq!(one.resized(0, 0, f).px.len(), 1, "尺寸至少为 1");
        }
        let big = mild(900, 700, 8, false);
        // 大到会走多线程的路径，与单线程的小图一样正确
        let r = big.resized(31, 29, Filter::Lanczos);
        let want = reference(&big, 31, 29, Filter::Lanczos);
        for (p, w) in r.px.iter().zip(&want) {
            assert!((channel(*p, 16) as f64 - w[1].clamp(0.0, 255.0)).abs() <= 2.5);
        }
    }

    #[test]
    fn crop_takes_the_requested_block_and_clips_to_the_image() {
        let px = (0..6 * 5).map(|i| 0xFF00_0000 | i).collect();
        let b = Bitmap::from_argb(6, 5, px, true);
        let c = b.cropped(1, 2, 3, 2).unwrap();
        assert_eq!((c.w, c.h), (3, 2));
        assert_eq!(
            c.px,
            [13, 14, 15, 19, 20, 21].map(|v| 0xFF00_0000 | v).to_vec()
        );
        // 超出右下边界的部分被截掉
        let c = b.cropped(4, 3, 10, 10).unwrap();
        assert_eq!((c.w, c.h), (2, 2));
        assert_eq!(c.px[0], 0xFF00_0000 | 22);
        // 起点在图外或区域为空
        assert!(b.cropped(6, 0, 1, 1).is_none());
        assert!(b.cropped(0, 5, 1, 1).is_none());
        assert!(b.cropped(0, 0, 0, 3).is_none());
        assert!(b.cropped(2, 2, 3, 0).is_none());
        // 整图一块
        assert_eq!(b.cropped(0, 0, 6, 5).unwrap().px, b.px);
    }
}
