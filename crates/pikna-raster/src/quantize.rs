//! 减色：把图像的颜色减到最多 N 种，得到索引图与调色板；可选误差扩散抖动。
//!
//! 调色板分三步：
//! 1. 把像素数进 32×32×32 的颜色直方图，做成三维前缀和——之后任何一个长方体颜色块里有多少像素、
//!    颜色总和与平方和多少，都只要八次查表（Wu 的方差最小化量化，Graphics Gems II，1991）；
//! 2. 反复把“方差最大”的块沿最合适的一根轴切成两块，直到凑够 N 块，每块的平均色是调色板的一项；
//! 3. 对着直方图再做几轮 k-means：每个格子归到离它最近的调色板项，再把各项挪到所属格子的平均上。
//!
//! 全程确定（同样的图永远得到同样的调色板），不抽样；两千四百万像素的照片也只要几百毫秒，
//! 颜色很少（2～16 种）时比聚类类的办法稳。像素映射到离它最近的调色板项，用一张懒填的 6 位查找表加速。
//!
//! 完全透明的像素不参与统计，映射到调色板的最后一项（`0`）；其余像素的 alpha 不看，
//! 半透明的颜色按它存着的（预乘）值算，所以调用方要先去掉半透明（GIF、索引色 PNG、BMP 都得这样）。

use std::ops::{Add, Sub};

use crate::Bitmap;

/// 直方图每根轴上的格数加上前缀和用的 0 号面：5 位一格，共 32 格。
const SIDE: usize = 33;
const CELLS: usize = SIDE * SIDE * SIDE;
/// 找最近颜色的查找表：每个分量取高 6 位。
const LUT_SIDE: usize = 64;
/// 对着直方图做几轮 k-means 调整调色板。
const REFINE_ROUNDS: usize = 3;
/// 误差扩散里误差放大的倍数（2 的幂，除法用移位）。
const ERROR_SHIFT: u32 = 4;

/// 减色的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quantized {
    /// 调色板：不透明颜色 `0xFFRRGGBB`；图里有完全透明的像素时，最后一项是 `0`（全透明）。
    pub colors: Vec<u32>,
    /// 每个像素的调色板下标，行优先。
    pub pixels: Vec<u8>,
}

impl Bitmap {
    /// 把颜色减到最多 `colors` 种（限制在 2..=256），`dither` 为真时用 Floyd–Steinberg 抖动，
    /// 让渐变不至于断成一条条色带。规则见模块说明。
    pub fn quantize(&self, colors: usize, dither: bool) -> Quantized {
        let limit = colors.clamp(2, 256);
        let (histogram, clear) = Histogram::of(self);
        let budget = limit - usize::from(clear);
        let rgb = histogram.palette(budget, REFINE_ROUNDS);
        let clear_at = u8::try_from(rgb.len()).unwrap_or(u8::MAX);
        let mut lut = Nearest::new(&rgb);
        let pixels = if dither {
            diffuse(self, &mut lut, clear_at)
        } else {
            plain(self, &mut lut, clear_at)
        };
        let mut colors: Vec<u32> = rgb
            .iter()
            .map(|c| 0xFF00_0000 | u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
            .collect();
        if clear {
            colors.push(0);
        }
        Quantized { colors, pixels }
    }
}

/// 一批像素的矩：个数、各分量之和、各分量平方之和。
#[derive(Clone, Copy, Default)]
struct Sum {
    n: i64,
    rgb: [i64; 3],
    sq: i64,
}

impl Add for Sum {
    type Output = Sum;

    fn add(self, o: Sum) -> Sum {
        Sum {
            n: self.n + o.n,
            rgb: std::array::from_fn(|i| self.rgb[i] + o.rgb[i]),
            sq: self.sq + o.sq,
        }
    }
}

impl Sub for Sum {
    type Output = Sum;

    fn sub(self, o: Sum) -> Sum {
        Sum {
            n: self.n - o.n,
            rgb: std::array::from_fn(|i| self.rgb[i] - o.rgb[i]),
            sq: self.sq - o.sq,
        }
    }
}

impl Sum {
    /// 各分量之和的平方和除以个数；`sq` 减去它，就是这批像素到平均色的距离平方和。
    fn energy(&self) -> f64 {
        if self.n == 0 {
            return 0.0;
        }
        let squares: f64 = self.rgb.iter().map(|&v| (v as f64) * (v as f64)).sum();
        squares / self.n as f64
    }

    /// 到平均色的距离平方和（方差乘个数）。
    fn spread(&self) -> f64 {
        self.sq as f64 - self.energy()
    }

    /// 平均色；没有像素时是黑。
    fn mean(&self) -> [f64; 3] {
        if self.n == 0 {
            return [0.0; 3];
        }
        std::array::from_fn(|i| self.rgb[i] as f64 / self.n as f64)
    }
}

#[inline]
fn cell(r: usize, g: usize, b: usize) -> usize {
    (r * SIDE + g) * SIDE + b
}

/// 长方体颜色块：每根轴上取 `(lo, hi]`，`lo` 不含、`hi` 含，都是前缀和里的格号。
#[derive(Clone, Copy)]
struct Cube {
    lo: [usize; 3],
    hi: [usize; 3],
}

impl Cube {
    const WHOLE: Cube = Cube {
        lo: [0; 3],
        hi: [SIDE - 1; 3],
    };
}

/// 颜色直方图：先是每格的原始计数，累加之后每格是“从原点到这一格”的前缀和。
struct Histogram {
    /// 前缀和（三维，见 [`cell`]）。
    sums: Vec<Sum>,
    /// 有像素的格子的原始计数：k-means 只看这些。
    populated: Vec<Sum>,
}

impl Histogram {
    /// 数一遍；第二个值是图里有没有完全透明的像素。
    fn of(bmp: &Bitmap) -> (Histogram, bool) {
        let mut sums = vec![Sum::default(); CELLS];
        let mut clear = false;
        for &p in &bmp.px {
            if p >> 24 == 0 {
                clear = true;
                continue;
            }
            let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
            let at = cell(
                (r >> 3) as usize + 1,
                (g >> 3) as usize + 1,
                (b >> 3) as usize + 1,
            );
            let s = &mut sums[at];
            s.n += 1;
            s.rgb[0] += i64::from(r);
            s.rgb[1] += i64::from(g);
            s.rgb[2] += i64::from(b);
            s.sq += i64::from(r * r + g * g + b * b);
        }
        let populated = sums.iter().filter(|s| s.n > 0).copied().collect();
        let mut histogram = Histogram { sums, populated };
        histogram.accumulate();
        (histogram, clear)
    }

    /// 原地做成三维前缀和：逐个 r 面、逐条 g 行累加，面内先沿 b、再沿 g，最后接上前一个 r 面。
    fn accumulate(&mut self) {
        for r in 1..SIDE {
            let mut area = [Sum::default(); SIDE];
            for g in 1..SIDE {
                let mut line = Sum::default();
                for b in 1..SIDE {
                    let i = cell(r, g, b);
                    line = line + self.sums[i];
                    area[b] = area[b] + line;
                    self.sums[i] = self.sums[cell(r - 1, g, b)] + area[b];
                }
            }
        }
    }

    /// 长方体里的矩：八个角按容斥加减。
    fn volume(&self, c: &Cube) -> Sum {
        let mut total = Sum::default();
        for k in 0..8u32 {
            let corner = |axis: usize| {
                if k >> axis & 1 == 1 {
                    c.hi[axis]
                } else {
                    c.lo[axis]
                }
            };
            let s = self.sums[cell(corner(0), corner(1), corner(2))];
            // 取下界的轴数是偶数就加，奇数就减
            total = if (3 - k.count_ones()) % 2 == 0 {
                total + s
            } else {
                total - s
            };
        }
        total
    }

    /// 垂直于 `axis`、位置在 `pos` 的那一面（另外两根轴取块的范围）上的四角之和。
    fn face(&self, c: &Cube, axis: usize, pos: usize) -> Sum {
        let (a, b) = match axis {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let mut total = Sum::default();
        for k in 0..4u32 {
            let mut at = [0usize; 3];
            at[axis] = pos;
            at[a] = if k & 1 == 1 { c.hi[a] } else { c.lo[a] };
            at[b] = if k & 2 == 2 { c.hi[b] } else { c.lo[b] };
            let s = self.sums[cell(at[0], at[1], at[2])];
            total = if (2 - k.count_ones()) % 2 == 0 {
                total + s
            } else {
                total - s
            };
        }
        total
    }

    /// 沿 `axis` 找最好的切点：返回（得分，切点）。切点 `pos` 把块分成 `(lo, pos]` 与 `(pos, hi]`，
    /// 两边都得有像素；得分是两半各自的 `energy` 之和，越大说明分得越开。
    fn best_cut(&self, c: &Cube, axis: usize, whole: Sum) -> Option<(f64, usize)> {
        let base = Sum::default() - self.face(c, axis, c.lo[axis]);
        let mut best: Option<(f64, usize)> = None;
        for pos in c.lo[axis] + 1..c.hi[axis] {
            let low = base + self.face(c, axis, pos);
            let high = whole - low;
            if low.n == 0 || high.n == 0 {
                continue;
            }
            let score = low.energy() + high.energy();
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, pos));
            }
        }
        best
    }

    /// 把块沿最好的一根轴切成两块；哪根轴都切不开（所有像素落在同一格）就是 `None`。
    fn cut(&self, c: &Cube) -> Option<(Cube, Cube)> {
        let whole = self.volume(c);
        let mut best: Option<(f64, usize, usize)> = None;
        for axis in 0..3 {
            if let Some((score, pos)) = self.best_cut(c, axis, whole) {
                if best.is_none_or(|(s, ..)| score > s) {
                    best = Some((score, axis, pos));
                }
            }
        }
        let (_, axis, pos) = best?;
        let (mut low, mut high) = (*c, *c);
        low.hi[axis] = pos;
        high.lo[axis] = pos;
        Some((low, high))
    }

    /// 切出至多 `budget` 块。
    fn boxes(&self, budget: usize) -> Vec<Cube> {
        let mut cubes = vec![Cube::WHOLE];
        let mut spread = vec![self.volume(&Cube::WHOLE).spread()];
        while cubes.len() < budget {
            // 方差最大的块先切；最大的也不到 0.5（每块都只剩一种颜色，或者切不开）就收工
            let (next, worst) =
                spread.iter().enumerate().fold(
                    (0, 0.0),
                    |best, (i, &v)| if v > best.1 { (i, v) } else { best },
                );
            if worst < 0.5 {
                break;
            }
            match self.cut(&cubes[next]) {
                Some((low, high)) => {
                    spread[next] = self.volume(&low).spread();
                    cubes[next] = low;
                    spread.push(self.volume(&high).spread());
                    cubes.push(high);
                }
                None => spread[next] = 0.0,
            }
        }
        cubes
    }

    /// 至多 `budget` 项的调色板（没有任何可见像素就是空的）：先切块，再做 `rounds` 轮 k-means。
    fn palette(&self, budget: usize, rounds: usize) -> Vec<[u8; 3]> {
        if self.populated.is_empty() {
            return Vec::new();
        }
        let mut centres: Vec<[f64; 3]> = self
            .boxes(budget.max(1))
            .iter()
            .map(|c| self.volume(c).mean())
            .collect();
        for _ in 0..rounds {
            self.refine(&mut centres);
        }
        centres
            .iter()
            .map(|c| std::array::from_fn(|i| c[i].round().clamp(0.0, 255.0) as u8))
            .collect()
    }

    /// 一轮 k-means：每个有像素的格子归到离它的平均色最近的一项，各项再挪到所属格子的加权平均上。
    /// 一个格子也没分到的项原地不动。
    fn refine(&self, centres: &mut [[f64; 3]]) {
        let mut members = vec![Sum::default(); centres.len()];
        for s in &self.populated {
            let mean = s.mean();
            let mut best = (f64::MAX, 0);
            for (k, c) in centres.iter().enumerate() {
                let d: f64 = (0..3).map(|i| (mean[i] - c[i]) * (mean[i] - c[i])).sum();
                if d < best.0 {
                    best = (d, k);
                }
            }
            members[best.1] = members[best.1] + *s;
        }
        for (c, m) in centres.iter_mut().zip(&members) {
            if m.n > 0 {
                *c = m.mean();
            }
        }
    }
}

/// 找离某个颜色最近的调色板项：每个分量取高 6 位当键，查过的记下来。
/// 同一格里的颜色一律按格子中心去比，所以结果只取决于颜色，与像素出现的先后无关。
struct Nearest<'a> {
    palette: &'a [[u8; 3]],
    /// 每格最近的下标；`u16::MAX` 是还没算过。
    cache: Vec<u16>,
}

impl<'a> Nearest<'a> {
    fn new(palette: &'a [[u8; 3]]) -> Nearest<'a> {
        Nearest {
            palette,
            cache: vec![u16::MAX; LUT_SIDE * LUT_SIDE * LUT_SIDE],
        }
    }

    /// 离 `rgb`（各分量 0..=255）最近的项的下标；调色板是空的时取 0。
    #[inline]
    fn find(&mut self, rgb: [i32; 3]) -> usize {
        let key = ((rgb[0] >> 2) as usize * LUT_SIDE + (rgb[1] >> 2) as usize) * LUT_SIDE
            + (rgb[2] >> 2) as usize;
        let known = self.cache[key];
        if known != u16::MAX {
            return usize::from(known);
        }
        let centre = rgb.map(|v| (v >> 2 << 2) + 2);
        let mut best = (i32::MAX, 0);
        for (k, p) in self.palette.iter().enumerate() {
            let d: i32 = (0..3)
                .map(|i| (centre[i] - i32::from(p[i])) * (centre[i] - i32::from(p[i])))
                .sum();
            if d < best.0 {
                best = (d, k);
            }
        }
        self.cache[key] = best.1 as u16;
        best.1
    }
}

#[inline]
fn components(p: u32) -> [i32; 3] {
    [
        (p >> 16 & 0xFF) as i32,
        (p >> 8 & 0xFF) as i32,
        (p & 0xFF) as i32,
    ]
}

/// 不抖动：每个像素取离它最近的一项；完全透明的像素取 `clear`。
fn plain(bmp: &Bitmap, lut: &mut Nearest<'_>, clear: u8) -> Vec<u8> {
    bmp.px
        .iter()
        .map(|&p| {
            if p >> 24 == 0 {
                clear
            } else {
                lut.find(components(p)) as u8
            }
        })
        .collect()
}

/// Floyd–Steinberg 误差扩散，逐行蛇形（奇数行从右往左），免得误差总往一个方向拖出纹路。
/// 误差放大 16 倍用整数存：右（或左）一格 7、下一行的另一侧 3、正下 5、前方 1。
/// 完全透明的像素不收也不传误差。
fn diffuse(bmp: &Bitmap, lut: &mut Nearest<'_>, clear: u8) -> Vec<u8> {
    let (w, h) = (bmp.w, bmp.h);
    let mut out = vec![0u8; w * h];
    // 误差两头各多留一格，免得判边界
    let mut here = vec![[0i32; 3]; w + 2];
    let mut below = vec![[0i32; 3]; w + 2];
    let half = 1 << (ERROR_SHIFT - 1);
    for y in 0..h {
        let forward = y % 2 == 0;
        for step in 0..w {
            let x = if forward { step } else { w - 1 - step };
            let p = bmp.px[y * w + x];
            if p >> 24 == 0 {
                out[y * w + x] = clear;
                continue;
            }
            let carried = here[x + 1];
            let mut want = components(p);
            for (v, e) in want.iter_mut().zip(carried) {
                *v = (*v + ((e + half) >> ERROR_SHIFT)).clamp(0, 255);
            }
            let k = lut.find(want);
            out[y * w + x] = k as u8;
            let got = lut.palette[k];
            let (ahead, behind) = if forward { (x + 2, x) } else { (x, x + 2) };
            for c in 0..3 {
                let miss = want[c] - i32::from(got[c]);
                here[ahead][c] += miss * 7;
                below[behind][c] += miss * 3;
                below[x + 1][c] += miss * 5;
                below[ahead][c] += miss;
            }
        }
        std::mem::swap(&mut here, &mut below);
        below.fill([0; 3]);
    }
    out
}

#[cfg(test)]
mod tests;
