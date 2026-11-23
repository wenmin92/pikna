//! 数一遍颜色：直方图与不同颜色的个数（详细信息面板用）。
//!
//! 在非预乘颜色上数，完全透明的像素没有颜色，不算；半透明的先还原再数。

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
}

impl Bitmap {
    /// 数一遍；`stop` 在数的途中被反复问起，答真就放弃，返回 `None`。
    pub fn stats(&self, stop: impl Fn() -> bool) -> Option<Stats> {
        let mut bins = [[0u64; 256]; 3];
        // 2^24 种颜色，每种一位：2 MiB，数完数一数置了几位
        let mut seen = vec![0u64; 1 << 18];
        let mut pixels = 0u64;
        for rows in self.px.chunks(self.w.max(1) * ROWS_PER_CHECK) {
            if stop() {
                return None;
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
                bins[0][r as usize] += 1;
                bins[1][g as usize] += 1;
                bins[2][b as usize] += 1;
                let key = (r << 16 | g << 8 | b) as usize;
                seen[key >> 6] |= 1 << (key & 63);
                pixels += 1;
            }
        }
        let colors = seen.iter().map(|w| w.count_ones()).sum();
        Some(Stats {
            bins,
            colors,
            pixels,
        })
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
