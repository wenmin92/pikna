use super::*;

fn bitmap(w: usize, px: Vec<u32>) -> Bitmap {
    let h = px.len() / w;
    let opaque = px.iter().all(|p| p >> 24 == 255);
    Bitmap::from_argb(w, h, px, opaque)
}

/// 可重复的伪随机数（xorshift）。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 24) as u32
    }
}

/// 渐变加一点杂点的“照片”：三个分量互相有关联，颜色沿一条弯曲的带子分布。
fn photo(w: usize, h: usize) -> Bitmap {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let noise = (rng.next() % 17) as i32 - 8;
            let r = (x * 255 / w) as i32 + noise;
            let g = (y * 255 / h) as i32 + noise;
            let b = ((x + y) * 255 / (w + h)) as i32 - noise;
            let c = |v: i32| v.clamp(0, 255) as u32;
            0xFF00_0000 | c(r) << 16 | c(g) << 8 | c(b)
        })
        .collect();
    bitmap(w, px)
}

/// 没有杂点的平滑渐变。
fn ramp(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let r = (x * 255 / (w - 1)) as u32;
            let g = (y * 255 / (h - 1)) as u32;
            let b = ((x + y) * 255 / (w + h - 2)) as u32;
            0xFF00_0000 | r << 16 | g << 8 | b
        })
        .collect();
    bitmap(w, px)
}

/// 减色之后每个像素、每个分量与原图的平均差的平方。
fn mse(bmp: &Bitmap, q: &Quantized) -> f64 {
    let total: i64 = bmp
        .px
        .iter()
        .zip(&q.pixels)
        .map(|(&p, &k)| {
            let c = q.colors[usize::from(k)];
            [16, 8, 0]
                .iter()
                .map(|s| {
                    let d = i64::from(p >> s & 0xFF) - i64::from(c >> s & 0xFF);
                    d * d
                })
                .sum::<i64>()
        })
        .sum();
    total as f64 / (bmp.px.len() * 3) as f64
}

#[test]
fn a_palette_never_exceeds_the_limit_and_every_index_points_into_it() {
    let b = photo(120, 90);
    for limit in [2, 3, 5, 16, 64, 255, 256] {
        for dither in [false, true] {
            let q = b.quantize(limit, dither);
            assert!(
                (1..=limit).contains(&q.colors.len()),
                "{limit} 色：{}",
                q.colors.len()
            );
            assert_eq!(q.pixels.len(), b.px.len());
            assert!(
                q.pixels.iter().all(|&k| usize::from(k) < q.colors.len()),
                "{limit} 色，抖动 {dither}"
            );
            assert!(
                q.colors.iter().all(|&c| c >> 24 == 255),
                "没有透明时全是不透明色"
            );
        }
    }
}

#[test]
fn asking_for_fewer_than_two_or_more_than_256_is_clamped() {
    let b = photo(40, 30);
    assert!(b.quantize(0, false).colors.len() <= 2);
    assert!(b.quantize(1, false).colors.len() <= 2);
    assert!(b.quantize(1000, false).colors.len() <= 256);
}

#[test]
fn a_few_colours_far_apart_come_out_exactly() {
    let colours = [0xFFFF_0000u32, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF];
    let px: Vec<u32> = (0..400).map(|i| colours[i * 7 % 4]).collect();
    let b = bitmap(20, px.clone());
    for dither in [false, true] {
        let q = b.quantize(16, dither);
        assert_eq!(q.colors.len(), 4, "多出来的名额不会凭空造出颜色");
        let back: Vec<u32> = q.pixels.iter().map(|&k| q.colors[usize::from(k)]).collect();
        assert_eq!(back, px, "抖动 {dither}：一个像素也不该变");
    }
}

#[test]
fn each_palette_entry_is_the_average_of_what_it_stands_for() {
    // 暗的一堆、亮的一堆，各自内部有高低：两色的调色板就是两堆各自的平均
    let dark: Vec<u32> = (0..50u32)
        .map(|i| 0xFF00_0000 | ((i % 5) * 0x010101))
        .collect();
    let light: Vec<u32> = (0..50u32)
        .map(|i| 0xFF00_0000 | ((200 + i % 5) * 0x010101))
        .collect();
    let px: Vec<u32> = dark.iter().chain(&light).copied().collect();
    let q = bitmap(10, px.clone()).quantize(2, false);
    assert_eq!(q.colors.len(), 2);
    let mut got: Vec<u32> = q.colors.iter().map(|c| c & 0xFF).collect();
    got.sort_unstable();
    assert_eq!(got, vec![2, 202]);
    for (&p, &k) in px.iter().zip(&q.pixels) {
        assert_eq!(q.colors[usize::from(k)] & 0xFF == 2, p & 0xFF < 100);
    }
}

#[test]
fn more_colours_mean_less_error() {
    let b = photo(160, 120);
    let errors: Vec<f64> = [4, 16, 64, 256]
        .iter()
        .map(|&n| mse(&b, &b.quantize(n, false)))
        .collect();
    for pair in errors.windows(2) {
        assert!(pair[0] > pair[1], "{errors:?}");
    }
}

#[test]
fn on_a_smooth_ramp_the_error_shrinks_in_proportion_to_the_number_of_colours() {
    // 渐变的颜色铺满一张曲面：名额翻四倍，每个名额管的面积缩到四分之一，误差也该差不多缩到四分之一
    let b = ramp(200, 150);
    let (e64, e256) = (
        mse(&b, &b.quantize(64, false)),
        mse(&b, &b.quantize(256, false)),
    );
    assert!(e256 < 28.0, "256 色：平均每分量平方差 {e256}");
    assert!(e64 > 3.0 * e256, "64 色 {e64}，256 色 {e256}");
}

#[test]
fn it_beats_a_plain_colour_cube_of_the_same_size() {
    // 6×7×6 = 252 格的均匀色立方体：照片的颜色只沿一条带子分布，大半格子用不上
    let b = photo(160, 120);
    let levels = [6u32, 7, 6];
    let cube: f64 =
        b.px.iter()
            .map(|&p| {
                [16, 8, 0]
                    .iter()
                    .zip(levels)
                    .map(|(s, n)| {
                        let v = p >> s & 0xFF;
                        let step = 255.0 / (n - 1) as f64;
                        let snapped = (f64::from(v) / step).round() * step;
                        (f64::from(v) - snapped).powi(2)
                    })
                    .sum::<f64>()
            })
            .sum::<f64>()
            / (b.px.len() * 3) as f64;
    let wu = mse(&b, &b.quantize(252, false));
    assert!(wu < cube / 3.0, "量化器 {wu}，均匀色立方体 {cube}");
}

#[test]
fn the_k_means_rounds_never_make_the_palette_worse() {
    let b = photo(160, 120);
    let (histogram, _) = Histogram::of(&b);
    let error = |rounds: usize| {
        let rgb = histogram.palette(16, rounds);
        let mut lut = Nearest::new(&rgb);
        let pixels = plain(&b, &mut lut, 0);
        let colors = rgb
            .iter()
            .map(|c| 0xFF00_0000 | u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
            .collect();
        mse(&b, &Quantized { colors, pixels })
    };
    let (raw, refined) = (error(0), error(REFINE_ROUNDS));
    assert!(refined <= raw, "切块之后调整过的 {refined}，没调整的 {raw}");
}

#[test]
fn quantizing_is_deterministic() {
    let b = photo(100, 80);
    for dither in [false, true] {
        assert_eq!(b.quantize(32, dither), b.quantize(32, dither));
    }
}

#[test]
fn clear_pixels_stay_clear_in_the_last_entry() {
    let mut px: Vec<u32> = photo(30, 20).px;
    for p in px.iter_mut().step_by(7) {
        *p = 0;
    }
    let b = bitmap(30, px.clone());
    assert!(!b.opaque);
    for dither in [false, true] {
        let q = b.quantize(4, dither);
        let last = q.colors.len() - 1;
        assert_eq!(q.colors[last], 0, "最后一项是全透明");
        assert!(q.colors[..last].iter().all(|&c| c >> 24 == 255));
        assert!(q.colors.len() <= 4);
        for (&p, &k) in px.iter().zip(&q.pixels) {
            assert_eq!(
                p >> 24 == 0,
                usize::from(k) == last,
                "透明的、且只有透明的像素用最后一项"
            );
        }
    }
}

#[test]
fn the_clear_entry_counts_against_the_limit() {
    let px: Vec<u32> = (0..300u32)
        .map(|i| {
            if i % 10 == 0 {
                0
            } else {
                0xFF00_0000 | ((i * 3) & 0xFF) << 16 | ((i * 7) & 0xFF) << 8 | ((i * 11) & 0xFF)
            }
        })
        .collect();
    let q = bitmap(30, px).quantize(8, false);
    assert!(q.colors.len() <= 8, "{}", q.colors.len());
    assert_eq!(*q.colors.last().unwrap(), 0);
}

#[test]
fn nothing_visible_leaves_only_the_clear_entry() {
    let q = bitmap(2, vec![0; 6]).quantize(16, true);
    assert_eq!(q.colors, vec![0]);
    assert_eq!(q.pixels, vec![0; 6]);
    // 空图什么也没有
    let empty = Bitmap::from_argb(0, 0, Vec::new(), true).quantize(16, true);
    assert!(empty.colors.is_empty() && empty.pixels.is_empty());
}

#[test]
fn a_single_colour_is_a_one_entry_palette() {
    let q = bitmap(4, vec![0xFF12_3456; 16]).quantize(256, true);
    assert_eq!(q.colors, vec![0xFF12_3456]);
    assert!(q.pixels.iter().all(|&k| k == 0));
}

/// `region` 里的像素换成调色板颜色之后，蓝色分量的平均值（测试用的图都是灰的）。
fn mean_tone(q: &Quantized, rows: std::ops::Range<usize>, w: usize) -> f64 {
    let tones: Vec<f64> = q.pixels[rows.start * w..rows.end * w]
        .iter()
        .map(|&k| f64::from(q.colors[usize::from(k)] & 0xFF))
        .collect();
    tones.iter().sum::<f64>() / tones.len() as f64
}

/// 上面黑、下面白、中间一大片中灰。
fn bands() -> Bitmap {
    let w = 64;
    let mut px = vec![0xFF00_0000u32; w * 16];
    px.extend(vec![0xFF80_8080u32; w * 32]);
    px.extend(vec![0xFFFF_FFFFu32; w * 16]);
    bitmap(w, px)
}

#[test]
fn dithering_keeps_the_average_tone_of_a_flat_area_that_the_palette_cannot_match() {
    let b = bands();
    let plain = b.quantize(2, false);
    let dithered = b.quantize(2, true);
    // 两色调色板里没有中灰：不抖动，整片中灰只能是同一种颜色，离 128 差得远
    let (flat, mixed) = (
        mean_tone(&plain, 16..48, 64),
        mean_tone(&dithered, 16..48, 64),
    );
    assert!((flat - 128.0).abs() > 30.0, "不抖动：{flat}");
    // 抖动之后黑白点混着排，平均下来就是那片灰
    assert!((mixed - 128.0).abs() < 4.0, "抖动：{mixed}");
    // 抖出来的确实是两种颜色混着：这一片里两种都有
    let used: std::collections::BTreeSet<u8> =
        dithered.pixels[64 * 16..64 * 48].iter().copied().collect();
    assert_eq!(used.len(), 2);
}

#[test]
fn dithering_changes_nothing_when_every_pixel_already_has_its_exact_colour() {
    let colours = [0xFF20_2020u32, 0xFFE0_E0E0];
    let px: Vec<u32> = (0..200).map(|i| colours[i / 3 % 2]).collect();
    let b = bitmap(20, px);
    assert_eq!(b.quantize(2, true), b.quantize(2, false));
}

#[test]
fn the_tone_does_not_drift_from_one_end_of_a_dithered_area_to_the_other() {
    // 误差只往一个方向拖，就会一头深一头浅；蛇形扫描与误差的各路去向都对，上下两半该一样
    let b = bands();
    let q = b.quantize(2, true);
    for rows in [16..32, 32..48] {
        let tone = mean_tone(&q, rows.clone(), 64);
        assert!((tone - 128.0).abs() < 6.0, "第 {rows:?} 行：{tone}");
    }
    // 左右也一样：把每一行的左半与右半分开数
    let side = |from: usize| -> f64 {
        let tones: Vec<f64> = (16..48)
            .flat_map(|y| (from..from + 32).map(move |x| (y, x)))
            .map(|(y, x)| f64::from(q.colors[usize::from(q.pixels[y * 64 + x])] & 0xFF))
            .collect();
        tones.iter().sum::<f64>() / tones.len() as f64
    };
    let (left, right) = (side(0), side(32));
    assert!((left - right).abs() < 8.0, "左半 {left}，右半 {right}");
}

#[test]
fn the_nearest_colour_lookup_does_not_depend_on_the_order_of_questions() {
    let rgb = [
        [0u8, 0, 0],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 255],
    ];
    let asked = [
        [250, 10, 10],
        [3, 3, 3],
        [10, 240, 12],
        [200, 200, 220],
        [1, 2, 250],
    ];
    let mut forward = Nearest::new(&rgb);
    let first: Vec<usize> = asked.iter().map(|&c| forward.find(c)).collect();
    let mut backward = Nearest::new(&rgb);
    let mut second: Vec<usize> = asked.iter().rev().map(|&c| backward.find(c)).collect();
    second.reverse();
    assert_eq!(first, second);
    assert_eq!(first, vec![1, 0, 2, 4, 3]);
}

#[test]
fn prefix_sums_add_up_to_the_whole_picture() {
    let b = photo(50, 40);
    let (histogram, clear) = Histogram::of(&b);
    assert!(!clear);
    let whole = histogram.volume(&Cube::WHOLE);
    assert_eq!(whole.n, 2000);
    let red: i64 = b.px.iter().map(|&p| i64::from(p >> 16 & 0xFF)).sum();
    assert_eq!(whole.rgb[0], red);
    // 切成两块：个数与分量和都对得上
    let (low, high) = histogram.cut(&Cube::WHOLE).expect("这张图能切开");
    let (a, c) = (histogram.volume(&low), histogram.volume(&high));
    assert_eq!(a.n + c.n, whole.n);
    assert_eq!(a.rgb[1] + c.rgb[1], whole.rgb[1]);
    assert!(a.n > 0 && c.n > 0);
}

/// 手动测速：`cargo test --release -p pikna-raster quantize_speed -- --ignored --nocapture`。
#[test]
#[ignore = "手动测速用"]
fn quantize_speed() {
    let b = photo(6000, 4000);
    for (limit, dither) in [(256, false), (256, true), (16, true)] {
        let start = std::time::Instant::now();
        let q = b.quantize(limit, dither);
        eprintln!(
            "6000×4000，{limit} 色，抖动 {dither}：{:?}（{} 项）",
            start.elapsed(),
            q.colors.len()
        );
    }
}
