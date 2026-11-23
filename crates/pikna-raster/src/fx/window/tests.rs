use super::{median, oil, MAX_RADIUS};
use crate::fx::tests::{assert_premultiplied, noise, rgb_at, solid};
use crate::straight::{premultiply, unpremultiply};
use crate::Bitmap;

fn clamp(i: isize, n: usize) -> usize {
    i.clamp(0, n as isize - 1) as usize
}

/// 窗口里的所有像素，边缘外的取最近的。
fn window_of(bmp: &Bitmap, x: usize, y: usize, radius: usize) -> Vec<u32> {
    let r = radius as isize;
    let mut v = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let (xx, yy) = (clamp(x as isize + dx, bmp.w), clamp(y as isize + dy, bmp.h));
            v.push(bmp.px[yy * bmp.w + xx]);
        }
    }
    v
}

/// 按定义直接算的中值：窗口里每个有颜色的像素取非预乘颜色、排序取中间那个。
fn naive_median(bmp: &Bitmap, radius: usize, amount: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for y in 0..bmp.h {
        for x in 0..bmp.w {
            let center = bmp.px[y * bmp.w + x];
            let a = center >> 24;
            if a == 0 {
                out.push(0);
                continue;
            }
            let mut chans: [Vec<u32>; 3] = Default::default();
            for p in window_of(bmp, x, y, radius) {
                let pa = p >> 24;
                if pa == 0 {
                    continue;
                }
                for (chan, s) in chans.iter_mut().zip([16u32, 8, 0]) {
                    chan.push(unpremultiply((p >> s) & 0xFF, pa));
                }
            }
            let mut px = a << 24;
            for (chan, s) in chans.iter_mut().zip([16u32, 8, 0]) {
                chan.sort_unstable();
                let med = chan[chan.len() / 2];
                let own = unpremultiply((center >> s) & 0xFF, a);
                let v = (own * (100 - amount) + med * amount + 50) / 100;
                px |= premultiply(v, a) << s;
            }
            out.push(px);
        }
    }
    out
}

/// 按定义直接算的油画：窗口里的像素按亮度分档，个数最多（并列取亮度低的）的一档取平均。
fn naive_oil(bmp: &Bitmap, radius: usize, levels: usize) -> Vec<u32> {
    let mut out = Vec::new();
    for y in 0..bmp.h {
        for x in 0..bmp.w {
            let mut bins: Vec<(u32, [u32; 4])> = vec![(0, [0; 4]); levels];
            for p in window_of(bmp, x, y, radius) {
                let (r, g, b) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
                let l = ((77 * r + 151 * g + 28 * b) >> 8) as usize * levels / 256;
                bins[l].0 += 1;
                for (acc, s) in bins[l].1.iter_mut().zip([24u32, 16, 8, 0]) {
                    *acc += (p >> s) & 0xFF;
                }
            }
            let mut best = 0;
            for l in 1..levels {
                if bins[l].0 > bins[best].0 {
                    best = l;
                }
            }
            let (n, sums) = bins[best];
            let mut px = 0;
            for (sum, s) in sums.iter().zip([24u32, 16, 8, 0]) {
                px |= ((sum + n / 2) / n) << s;
            }
            out.push(px);
        }
    }
    out
}

// ---------- 中值 ----------

#[test]
fn median_matches_the_definition_on_noise() {
    for translucent in [false, true] {
        let img = noise(23, 17, 3, translucent);
        for radius in [1, 2, 4] {
            for amount in [100, 60] {
                assert_eq!(
                    median(&img, radius, amount).px,
                    naive_median(&img, radius, amount),
                    "半透明 {translucent} 半径 {radius} 强度 {amount}"
                );
            }
        }
    }
}

#[test]
fn median_matches_the_definition_on_thin_and_tiny_images() {
    for (w, h) in [(1, 1), (1, 9), (9, 1), (2, 2), (3, 2)] {
        let img = noise(w, h, 4, true);
        for radius in [1, 3] {
            assert_eq!(
                median(&img, radius, 100).px,
                naive_median(&img, radius, 100),
                "{w}×{h} 半径 {radius}"
            );
        }
    }
}

#[test]
fn median_gives_the_same_with_threads_as_without() {
    // 够大，会按行带切给多个线程
    let img = noise(420, 330, 5, true);
    assert_eq!(median(&img, 1, 100).px, naive_median(&img, 1, 100));
}

#[test]
fn median_removes_a_lone_speck_and_keeps_an_edge() {
    let mut img = solid(9, 9, 0xFF204060);
    img.px[4 * 9 + 4] = 0xFFFFFFFF;
    let out = median(&img, 1, 100);
    assert!(out.px.iter().all(|&p| p == 0xFF204060), "孤立的亮点被抹掉");

    // 左黑右白的竖直边：中值不会在边上产生灰
    let mut edge = solid(12, 6, 0xFF000000);
    for y in 0..6 {
        edge.px[y * 12 + 6..(y + 1) * 12].fill(0xFFFFFFFF);
    }
    let out = median(&edge, 2, 100);
    assert_eq!(out.px, edge.px);
}

#[test]
fn median_amount_blends_with_the_original() {
    let mut img = solid(7, 7, 0xFF000000);
    img.px[3 * 7 + 3] = 0xFFC8C8C8;
    let half = median(&img, 1, 50);
    // 中心：原 200、中值 0，各占一半
    assert_eq!(rgb_at(&half, 3, 3), (100, 100, 100));
    // 强度 0 什么也不改
    assert_eq!(median(&img, 1, 0).px, img.px);
    assert_eq!(median(&img, 0, 100).px, img.px);
}

#[test]
fn median_does_not_darken_the_edge_of_a_transparent_background() {
    // 透明底上一块不透明的红：预乘分量里透明邻居是 0，若直接比预乘分量，边上的红会被拉黑
    let mut img = Bitmap::from_argb(10, 10, vec![0; 100], false);
    for y in 3..7 {
        for x in 3..7 {
            img.px[y * 10 + x] = 0xFFFF0000;
        }
    }
    let out = median(&img, 2, 100);
    for y in 3..7 {
        for x in 3..7 {
            assert_eq!(out.px[y * 10 + x], 0xFFFF0000, "({x},{y})");
        }
    }
    // 透明的还是透明，alpha 一个也没动
    for (a, b) in img.px.iter().zip(&out.px) {
        assert_eq!(a >> 24, b >> 24);
    }
}

#[test]
fn median_radius_is_capped() {
    let img = noise(40, 30, 6, false);
    assert_eq!(
        median(&img, 1000, 100).px,
        median(&img, MAX_RADIUS, 100).px,
        "超大的半径按上限算"
    );
}

// ---------- 油画 ----------

#[test]
fn oil_matches_the_definition_on_noise() {
    for translucent in [false, true] {
        let img = noise(21, 15, 9, translucent);
        for (radius, levels) in [(1, 2), (2, 8), (3, 24), (4, 64)] {
            assert_eq!(
                oil(&img, radius, levels as u32).px,
                naive_oil(&img, radius, levels),
                "半透明 {translucent} 半径 {radius} 档数 {levels}"
            );
        }
    }
}

#[test]
fn oil_matches_the_definition_on_thin_and_tiny_images() {
    for (w, h) in [(1, 1), (1, 9), (9, 1), (2, 2), (3, 2)] {
        let img = noise(w, h, 10, true);
        assert_eq!(oil(&img, 2, 12).px, naive_oil(&img, 2, 12), "{w}×{h}");
    }
}

#[test]
fn oil_gives_the_same_with_threads_as_without() {
    let img = noise(420, 330, 11, true);
    assert_eq!(oil(&img, 1, 16).px, naive_oil(&img, 1, 16));
}

#[test]
fn oil_keeps_flat_areas_and_never_invents_colors_on_a_sharp_edge() {
    let flat = solid(11, 11, 0xFF336699);
    assert_eq!(oil(&flat, 3, 20).px, flat.px);

    // 左黑右白：每档只含纯黑或纯白，平均之后还是纯黑或纯白
    let mut edge = solid(16, 8, 0xFF000000);
    for y in 0..8 {
        edge.px[y * 16 + 8..(y + 1) * 16].fill(0xFFFFFFFF);
    }
    let out = oil(&edge, 3, 16);
    assert!(out.px.iter().all(|&p| p == 0xFF000000 || p == 0xFFFFFFFF));
    // 边界两侧远处的像素不受影响
    assert_eq!(out.px[0], 0xFF000000);
    assert_eq!(out.px[15], 0xFFFFFFFF);
}

#[test]
fn oil_keeps_the_premultiplied_invariant_and_opacity() {
    let translucent = noise(31, 19, 12, true);
    assert_premultiplied(&oil(&translucent, 3, 20));
    let opaque = noise(31, 19, 13, false);
    let out = oil(&opaque, 3, 20);
    assert!(out.opaque && out.px.iter().all(|p| p >> 24 == 255));
}

#[test]
fn oil_levels_and_radius_are_clamped() {
    let img = noise(30, 20, 14, true);
    // 档数至少 2、至多 64
    assert_eq!(oil(&img, 2, 0).px, oil(&img, 2, 2).px);
    assert_eq!(oil(&img, 2, 1).px, oil(&img, 2, 2).px);
    assert_eq!(oil(&img, 2, 10_000).px, oil(&img, 2, 64).px);
    // 半径 0 不动；超大半径按上限算
    assert_eq!(oil(&img, 0, 20).px, img.px);
    assert_eq!(oil(&img, 1000, 20).px, oil(&img, MAX_RADIUS, 20).px);
}
