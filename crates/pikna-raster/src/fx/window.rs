//! 滑动窗口滤镜：中值（降噪）与油画。
//!
//! 窗口是以像素为中心、边长 `2·radius+1` 的方块，越出图像的取最近的边缘像素。窗口里的统计量
//! （直方图）随窗口向右滑一格只增删两列，每个像素的耗时与半径成正比，而不是与窗口面积成正比。
//! 每一行都从头建窗口，行与行之间互不依赖，可以放心地按行带切给多个线程。

use super::SHIFTS;
use crate::straight::{premultiply, unpremultiply};
use crate::{par, Bitmap};

/// 半径上限：界面最多给到 10，更大的值（命令行）也按这个封顶，免得手滑一下把大图算上半天。
pub(super) const MAX_RADIUS: usize = 16;

/// 油画的亮度档数上限（也是 [`Oil`] 里数组的长度）。
const MAX_LEVELS: usize = 64;

/// 窗口里的统计量：像素进、出窗口时更新，随时能给出窗口中心这个像素的新颜色。
trait Stats {
    fn add(&mut self, p: u32);
    fn remove(&mut self, p: u32);
    /// 窗口中心是 `center` 时的结果。
    fn result(&mut self, center: u32) -> u32;
}

/// 把 `i` 夹进 `0..n`（`n` 不为 0）。
#[inline]
fn clamp(i: isize, n: usize) -> usize {
    i.clamp(0, n as isize - 1) as usize
}

/// 算出 `src`（`w`×`h`）第 `y` 行的每个像素：窗口从行首滑到行尾，新进来的是右边一列，出去的是左边一列。
fn slide<S: Stats>(
    src: &[u32],
    (w, h): (usize, usize),
    radius: usize,
    y: usize,
    stats: &mut S,
    line: &mut [u32],
) {
    let r = radius as isize;
    let rows: Vec<&[u32]> = (-r..=r)
        .map(|dy| {
            let yy = clamp(y as isize + dy, h);
            &src[yy * w..(yy + 1) * w]
        })
        .collect();
    for dx in -r..=r {
        let x = clamp(dx, w);
        for row in &rows {
            stats.add(row[x]);
        }
    }
    for (x, o) in line.iter_mut().enumerate() {
        *o = stats.result(src[y * w + x]);
        let (gone, come) = (clamp(x as isize - r, w), clamp(x as isize + r + 1, w));
        for row in &rows {
            stats.remove(row[gone]);
            stats.add(row[come]);
        }
    }
}

/// 逐行跑 [`slide`]，每行一份新的统计量。
fn run<S, F>(src: &[u32], bmp: &Bitmap, radius: usize, new: F) -> Bitmap
where
    S: Stats,
    F: Fn() -> S + Sync,
{
    let (w, h) = (bmp.w, bmp.h);
    let mut px = vec![0u32; w * h];
    par::rows(&mut px, w, |y, line| {
        slide(src, (w, h), radius, y, &mut new(), line);
    });
    Bitmap {
        w,
        h,
        px,
        opaque: bmp.opaque,
    }
}

// ---------- 中值 ----------

/// 三个颜色通道各一张直方图，外加“中位数落在哪一档、比它小的有多少个”两个指针——窗口每动一格，
/// 指针只需挪一两档。全透明的像素没有颜色，不进直方图。
struct Median {
    hist: [[u32; 256]; 3],
    /// 当前中位数所在的档。
    at: [usize; 3],
    /// 比 `at` 小的像素个数。
    below: [u32; 3],
    /// 进了直方图的像素数。
    n: u32,
    /// 中值占的百分比，其余是原像素。
    amount: u32,
}

impl Median {
    fn new(amount: u32) -> Self {
        Self {
            hist: [[0; 256]; 3],
            at: [0; 3],
            below: [0; 3],
            n: 0,
            amount,
        }
    }

    /// 通道 `c` 的中位数（第 `rank` 小的值，从 0 数起）。
    fn median(&mut self, c: usize, rank: u32) -> u32 {
        let hist = &self.hist[c];
        let (mut at, mut below) = (self.at[c], self.below[c]);
        while below > rank {
            at -= 1;
            below -= hist[at];
        }
        while below + hist[at] <= rank {
            below += hist[at];
            at += 1;
        }
        self.at[c] = at;
        self.below[c] = below;
        at as u32
    }
}

impl Stats for Median {
    #[inline]
    fn add(&mut self, p: u32) {
        if p >> 24 == 0 {
            return;
        }
        self.n += 1;
        for (c, s) in SHIFTS[1..].iter().enumerate() {
            let v = ((p >> s) & 0xFF) as usize;
            self.hist[c][v] += 1;
            if v < self.at[c] {
                self.below[c] += 1;
            }
        }
    }

    #[inline]
    fn remove(&mut self, p: u32) {
        if p >> 24 == 0 {
            return;
        }
        self.n -= 1;
        for (c, s) in SHIFTS[1..].iter().enumerate() {
            let v = ((p >> s) & 0xFF) as usize;
            self.hist[c][v] -= 1;
            if v < self.at[c] {
                self.below[c] -= 1;
            }
        }
    }

    fn result(&mut self, center: u32) -> u32 {
        let a = center >> 24;
        if a == 0 {
            return 0;
        }
        // 中心像素自己在窗口里，所以 n ≥ 1
        let rank = self.n / 2;
        let mut out = a << 24;
        for (c, s) in SHIFTS[1..].iter().enumerate() {
            let own = (center >> s) & 0xFF;
            let med = self.median(c, rank);
            let v = (own * (100 - self.amount) + med * self.amount + 50) / 100;
            out |= premultiply(v, a) << s;
        }
        out
    }
}

/// 非预乘的 ARGB（颜色分量除过 alpha）；预乘的颜色在透明边缘会被透明的邻居拉黑，比大小得用它。
fn straight(bmp: &Bitmap) -> Vec<u32> {
    bmp.px
        .iter()
        .map(|&p| {
            let a = p >> 24;
            if a == 0 || a == 255 {
                return p;
            }
            a << 24
                | unpremultiply((p >> 16) & 0xFF, a) << 16
                | unpremultiply((p >> 8) & 0xFF, a) << 8
                | unpremultiply(p & 0xFF, a)
        })
        .collect()
}

/// 中值滤波：每个颜色通道各取窗口里的中位数，再按 `amount`（0..=100）%与原像素混合。
/// alpha 不动，全透明的像素不参与比较。
pub(super) fn median(bmp: &Bitmap, radius: usize, amount: u32) -> Bitmap {
    let (radius, amount) = (radius.min(MAX_RADIUS), amount.min(100));
    if radius == 0 || amount == 0 || bmp.w == 0 || bmp.h == 0 {
        return bmp.clone();
    }
    if bmp.opaque {
        run(&bmp.px, bmp, radius, || Median::new(amount))
    } else {
        run(&straight(bmp), bmp, radius, || Median::new(amount))
    }
}

// ---------- 油画 ----------

/// 窗口里的像素按亮度分成若干档，每档记个数与四个通道的和；结果取个数最多的那一档的平均色——
/// 笔触一样的色块就是这么来的。
struct Oil {
    levels: usize,
    count: [u32; MAX_LEVELS],
    sum: [[u32; 4]; MAX_LEVELS],
}

impl Oil {
    fn new(levels: usize) -> Self {
        Self {
            levels,
            count: [0; MAX_LEVELS],
            sum: [[0; 4]; MAX_LEVELS],
        }
    }

    /// 像素落在哪一档：亮度（权重同 W3C 的 `Lum`）均分成 `levels` 档。
    #[inline]
    fn level(&self, p: u32) -> usize {
        let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
        (((77 * r + 151 * g + 28 * b) >> 8) as usize * self.levels) >> 8
    }
}

impl Stats for Oil {
    #[inline]
    fn add(&mut self, p: u32) {
        let l = self.level(p);
        self.count[l] += 1;
        for (acc, s) in self.sum[l].iter_mut().zip(SHIFTS) {
            *acc += (p >> s) & 0xFF;
        }
    }

    #[inline]
    fn remove(&mut self, p: u32) {
        let l = self.level(p);
        self.count[l] -= 1;
        for (acc, s) in self.sum[l].iter_mut().zip(SHIFTS) {
            *acc -= (p >> s) & 0xFF;
        }
    }

    fn result(&mut self, _center: u32) -> u32 {
        let mut best = 0;
        for l in 1..self.levels {
            if self.count[l] > self.count[best] {
                best = l;
            }
        }
        let n = self.count[best];
        // 窗口里总有像素，最多的那档至少有一个；平均值不超过各自 alpha 的平均，预乘不变量保得住
        let mut out = 0;
        for (acc, s) in self.sum[best].iter().zip(SHIFTS) {
            out |= ((acc + n / 2) / n) << s;
        }
        out
    }
}

/// 油画：窗口半径 `radius`（笔触大小），亮度分成 `levels`（2..=64）档。
/// 直接在预乘分量上平均；笔触会把透明边缘也抹圆，alpha 因此会变。
pub(super) fn oil(bmp: &Bitmap, radius: usize, levels: u32) -> Bitmap {
    let radius = radius.min(MAX_RADIUS);
    if radius == 0 || bmp.w == 0 || bmp.h == 0 {
        return bmp.clone();
    }
    let levels = (levels as usize).clamp(2, MAX_LEVELS);
    run(&bmp.px, bmp, radius, || Oil::new(levels))
}

#[cfg(test)]
mod tests;
