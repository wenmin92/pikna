//! 数一遍颜色：直方图与不同颜色的个数（详细信息面板用）。
//!
//! 在非预乘颜色上数，完全透明的像素没有颜色，不算；半透明的先还原再数。
//! 动画有很多帧：用 [`Counter`] 一帧一帧往里加，直方图与颜色数是全部帧合起来的。

use crate::straight::unpremultiply;
use crate::Bitmap;

/// 每处理这么多行，问一次要不要放弃：大图数一遍要几百毫秒，用户翻走了就不必数完。
const ROWS_PER_CHECK: usize = 64;

/// 位图的颜色统计。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    /// 红、绿、蓝各 256 档：第 `v` 档是这个分量恰为 `v` 的像素有多少个。
    pub bins: [[u64; 256]; 3],
    /// 不同的颜色有多少种（红绿蓝三个分量都一样才算同一种，不看 alpha）。
    pub colors: u32,
    /// 算进去的像素数（不含完全透明的）。
    pub pixels: u64,
    /// 一共数了几张位图（动画的帧数；静止的图是 1）。
    pub frames: u32,
}

/// 逐张累计的颜色统计：每加一张，直方图与颜色数就是到目前为止所有张合起来的。
pub struct Counter {
    bins: [[u64; 256]; 3],
    /// 2^24 种颜色，每种一位：2 MiB；数完数一数置了几位
    seen: Vec<u64>,
    pixels: u64,
    frames: u32,
}

impl Default for Counter {
    fn default() -> Self {
        Self::new()
    }
}

impl Counter {
    pub fn new() -> Self {
        Self {
            bins: [[0; 256]; 3],
            seen: vec![0; 1 << 18],
            pixels: 0,
            frames: 0,
        }
    }

    /// 把 `bmp` 数进来；`stop` 在数的途中被反复问起，答真就放弃并返回假：
    /// 这一张只数了一半，统计不完整，别再取用（[`Counter::finish`] 会照样给出，但那是半截的数）。
    pub fn add(&mut self, bmp: &Bitmap, stop: impl Fn() -> bool) -> bool {
        for rows in bmp.px.chunks(bmp.w.max(1) * ROWS_PER_CHECK) {
            if stop() {
                return false;
            }
            for &p in rows {
                let a = p >> 24;
                if a == 0 {
                    continue;
                }
                let (r, g, b) = (p >> 16 & 0xFF, p >> 8 & 0xFF, p & 0xFF);
                let (r, g, b) = if a == 255 {
                    (r, g, b)
                } else {
                    (
                        unpremultiply(r, a),
                        unpremultiply(g, a),
                        unpremultiply(b, a),
                    )
                };
                self.bins[0][r as usize] += 1;
                self.bins[1][g as usize] += 1;
                self.bins[2][b as usize] += 1;
                let key = (r << 16 | g << 8 | b) as usize;
                self.seen[key >> 6] |= 1 << (key & 63);
                self.pixels += 1;
            }
        }
        self.frames += 1;
        true
    }

    /// 到目前为止的统计。
    pub fn finish(self) -> Stats {
        Stats {
            bins: self.bins,
            colors: self.seen.iter().map(|w| w.count_ones()).sum(),
            pixels: self.pixels,
            frames: self.frames,
        }
    }
}

impl Bitmap {
    /// 数一遍；`stop` 在数的途中被反复问起，答真就放弃，返回 `None`。
    pub fn stats(&self, stop: impl Fn() -> bool) -> Option<Stats> {
        let mut counter = Counter::new();
        counter.add(self, stop).then(|| counter.finish())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn never() -> bool {
        false
    }

    fn bitmap(w: usize, px: &[u32]) -> Bitmap {
        let opaque = px.iter().all(|p| p >> 24 == 255);
        Bitmap::from_argb(w, px.len() / w, px.to_vec(), opaque)
    }

    #[test]
    fn every_pixel_lands_in_one_bin_per_channel() {
        let b = bitmap(
            2,
            &[
                0xFF102030, 0xFF102030, 0xFF000000, 0xFFFFFFFF, 0xFF102031, 0xFF00FF00,
            ],
        );
        let s = b.stats(never).unwrap();
        assert_eq!(s.pixels, 6);
        for channel in &s.bins {
            assert_eq!(
                channel.iter().sum::<u64>(),
                6,
                "每个通道的各档加起来就是像素数"
            );
        }
        assert_eq!(s.bins[0][0x10], 3);
        assert_eq!(s.bins[1][0x20], 3);
        assert_eq!(s.bins[2][0x30], 2);
        assert_eq!(s.bins[2][0x31], 1);
        assert_eq!((s.bins[0][0], s.bins[0][255]), (2, 1));
        assert_eq!((s.bins[1][0], s.bins[1][255]), (1, 2));
    }

    #[test]
    fn colors_are_counted_once_however_often_they_repeat() {
        let b = bitmap(
            3,
            &[
                0xFF102030, 0xFF102030, 0xFF102030, // 一种
                0xFF102031, 0xFF112030, 0xFF102130, // 各差一个分量：三种新的
                0xFF000000, 0xFFFFFFFF, 0xFF000000, // 两种
            ],
        );
        assert_eq!(b.stats(never).unwrap().colors, 6);
    }

    #[test]
    fn the_whole_colour_space_is_told_apart() {
        // 最小与最大的键、同一个 64 位字里相邻的键，都不会被混成一种
        let b = bitmap(4, &[0xFF000000, 0xFF000001, 0xFF00003F, 0xFFFFFFFF]);
        assert_eq!(b.stats(never).unwrap().colors, 4);
        let b = bitmap(2, &[0xFFFFFFFE, 0xFFFFFFFF]);
        assert_eq!(b.stats(never).unwrap().colors, 2);
    }

    #[test]
    fn fully_transparent_pixels_have_no_colour_and_are_left_out() {
        let b = bitmap(2, &[0x00000000, 0xFF0000FF, 0x00000000, 0x00000000]);
        let s = b.stats(never).unwrap();
        assert_eq!((s.pixels, s.colors), (1, 1));
        assert_eq!(s.bins[2][255], 1);
        assert_eq!(s.bins[0][0], 1, "没有被它们拉高 0 档");

        let all_clear = bitmap(2, &[0, 0, 0, 0]);
        let s = all_clear.stats(never).unwrap();
        assert_eq!((s.pixels, s.colors), (0, 0));
        assert!(s.bins.iter().all(|c| c.iter().all(|&n| n == 0)));
    }

    #[test]
    fn translucent_pixels_are_counted_by_their_real_colour() {
        // 红 (200, 100, 50)，alpha 128：预乘之后存的是约一半的分量
        let b = Bitmap::from_rgba8(2, 1, &[200, 100, 50, 128, 200, 100, 50, 255]);
        assert!(!b.opaque);
        let s = b.stats(never).unwrap();
        assert_eq!(s.pixels, 2);
        // 还原回来与原色至多差 1（8 位预乘本身丢了精度），不会落在一半的位置上
        let at = |channel: usize, want: usize| {
            (want - 1..=want + 1)
                .map(|v| s.bins[channel][v])
                .sum::<u64>()
        };
        assert_eq!(at(0, 200), 2);
        assert_eq!(at(1, 100), 2);
        assert_eq!(at(2, 50), 2);
        assert!(s.colors <= 2);
    }

    #[test]
    fn counting_can_be_given_up_part_way() {
        // 一千多行，每 64 行问一次：第三次问起时放弃
        let b = Bitmap::from_argb(4, 1000, vec![0xFF123456; 4000], true);
        let asked = Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() >= 3
        };
        assert!(b.stats(stop).is_none());
        assert_eq!(asked.get(), 3);
        assert!(b.stats(never).is_some(), "放弃只是这一次，位图本身没动");
    }

    #[test]
    fn frames_add_up_and_a_colour_seen_in_two_of_them_counts_once() {
        let one = bitmap(2, &[0xFF102030, 0xFF000000]);
        let two = bitmap(2, &[0xFF102030, 0xFFFFFFFF]);
        let mut counter = Counter::new();
        assert!(counter.add(&one, never));
        assert!(counter.add(&two, never));
        let sum = counter.finish();
        assert_eq!((sum.frames, sum.pixels, sum.colors), (2, 4, 3));
        assert_eq!(sum.bins[0][0x10], 2, "两帧里的同一个像素各算一次");

        // 与把两帧拼成一张再数，直方图、颜色数、像素数一模一样；只有帧数不同
        let joined = bitmap(2, &[0xFF102030, 0xFF000000, 0xFF102030, 0xFFFFFFFF]);
        let whole = joined.stats(never).unwrap();
        assert_eq!(whole.frames, 1);
        assert_eq!(
            (sum.bins, sum.colors, sum.pixels),
            (whole.bins, whole.colors, whole.pixels)
        );
    }

    #[test]
    fn a_still_picture_is_one_frame_and_nothing_added_is_none() {
        let b = bitmap(1, &[0xFF010203]);
        assert_eq!(b.stats(never).unwrap().frames, 1);
        let none = Counter::default().finish();
        assert_eq!((none.frames, none.pixels, none.colors), (0, 0, 0));
        assert!(none.bins.iter().all(|c| c.iter().all(|&n| n == 0)));
    }

    #[test]
    fn giving_up_in_a_later_frame_is_reported_and_that_frame_is_not_counted() {
        let first = bitmap(2, &[0xFF102030, 0xFF405060]);
        let big = Bitmap::from_argb(4, 1000, vec![0xFF123456; 4000], true);
        let mut counter = Counter::new();
        assert!(counter.add(&first, never));
        let asked = Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() >= 2
        };
        assert!(!counter.add(&big, stop), "第二张数到一半被叫停");
        assert_eq!(counter.finish().frames, 1, "只数了一半的那一张不算一帧");
    }

    /// 手动测速：`cargo test --release -p pikna-raster stats_speed -- --ignored --nocapture`。
    #[test]
    #[ignore = "手动测速用"]
    fn stats_speed() {
        let (w, h) = (6000usize, 4000usize);
        let mut seed = 0x2545F4914F6CDD1Du64;
        let px: Vec<u32> = (0..w * h)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                0xFF00_0000 | (seed >> 20) as u32 & 0x00FF_FFFF
            })
            .collect();
        let b = Bitmap::from_argb(w, h, px, true);
        let start = std::time::Instant::now();
        let s = b.stats(never).unwrap();
        eprintln!(
            "{w}×{h}（{} 万像素）：{:?}，{} 种颜色",
            w * h / 10_000,
            start.elapsed(),
            s.colors
        );
    }

    #[test]
    fn an_empty_bitmap_is_just_nothing_to_count() {
        let b = Bitmap::from_argb(0, 0, Vec::new(), true);
        let s = b.stats(never).unwrap();
        assert_eq!((s.pixels, s.colors), (0, 0));
    }
}
