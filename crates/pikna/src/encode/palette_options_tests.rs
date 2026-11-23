//! 颜色数、抖动与 PNG 压缩力度：PNG、GIF、BMP 这三种索引色格式怎么听这几项选项。

use std::collections::BTreeSet;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::{encode, Format, Frame, Options, PngLevel};
use crate::codec;

fn frames(bmp: &Bitmap) -> [Frame<'_>; 1] {
    [Frame {
        bmp,
        delay: Duration::ZERO,
    }]
}

fn save(bmp: &Bitmap, format: Format, opts: &Options) -> Vec<u8> {
    encode(&frames(bmp), format, opts).unwrap()
}

fn load(bytes: &[u8], format: Format) -> Bitmap {
    let name = format!("x.{}", format.exts()[0]);
    let decoded = codec::load_bytes(bytes, &name).unwrap_or_else(|e| panic!("{format:?}: {e}"));
    decoded.frames.into_iter().next().unwrap().bmp
}

fn assert_same(a: &Bitmap, b: &Bitmap, what: &str) {
    assert_eq!((a.w, a.h), (b.w, b.h), "{what}: 尺寸");
    assert_eq!(a.px, b.px, "{what}: 像素");
}

fn with_colors(n: u16) -> Options {
    Options {
        colors: Some(n),
        ..Options::default()
    }
}

fn distinct_colors(b: &Bitmap) -> usize {
    b.px.iter().copied().collect::<BTreeSet<u32>>().len()
}

/// 平滑渐变加几块纯色与一点杂点：既像照片又有硬边。
fn photo(w: usize, h: usize) -> Bitmap {
    let mut seed = 0x9E37_79B9_u32;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 24) as i32 % 20 - 10;
            let c = |v: usize, n: i32| (v as i32 + n).clamp(0, 255) as u8;
            let (mut r, mut g, mut b) = (
                c(x * 255 / w.max(1), noise),
                c(y * 255 / h.max(1), noise),
                c((x + y) * 255 / (w + h).max(1), -noise),
            );
            if (x / 8 + y / 8) % 5 == 0 {
                (r, g, b) = (250, 30, 30);
            }
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Bitmap::from_rgba8(w, h, &rgba)
}

/// 没有杂点的平滑渐变：红随横坐标、绿随纵坐标变。
fn ramp(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            0xFF00_0000 | (x * 255 / (w as u32 - 1)) << 16 | (y * 255 / (h as u32 - 1)) << 8 | 0x80
        })
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

/// 恰好 `n` 种互不相同的不透明颜色（`n <= 256`），每种都出现，`w`×`h` 要不小于 `n`。
fn exactly(n: usize, w: usize, h: usize) -> Bitmap {
    assert!(w * h >= n && n <= 256);
    let px = (0..w * h)
        .map(|i| {
            let k = (i % n) as u32;
            0xFF00_0000 | ((k * 37) & 0xFF) << 16 | ((k * 91) & 0xFF) << 8 | ((k * 53) & 0xFF)
        })
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

/// 两张同样大小的图，平均每个颜色分量差多少。
fn mean_error(a: &Bitmap, b: &Bitmap) -> f64 {
    let total: u64 =
        a.px.iter()
            .zip(&b.px)
            .map(|(&p, &q)| {
                [16, 8, 0]
                    .iter()
                    .map(|s| u64::from((p >> s & 0xFF).abs_diff(q >> s & 0xFF)))
                    .sum::<u64>()
            })
            .sum();
    total as f64 / (a.px.len() * 3) as f64
}

/// 把图切成 8×8 的块，比各块的平均色：看得见的色带，而不是逐像素的杂点。
fn block_error(a: &Bitmap, b: &Bitmap) -> f64 {
    let mean = |bmp: &Bitmap, bx: usize, by: usize| -> [f64; 3] {
        let mut sum = [0u64; 3];
        let mut n = 0u64;
        for y in by..(by + 8).min(bmp.h) {
            for x in bx..(bx + 8).min(bmp.w) {
                let p = bmp.px[y * bmp.w + x];
                for (c, s) in [16, 8, 0].iter().enumerate() {
                    sum[c] += u64::from(p >> s & 0xFF);
                }
                n += 1;
            }
        }
        sum.map(|v| v as f64 / n as f64)
    };
    let (mut total, mut blocks) = (0.0, 0);
    for by in (0..a.h).step_by(8) {
        for bx in (0..a.w).step_by(8) {
            let (p, q) = (mean(a, bx, by), mean(b, bx, by));
            total += (0..3).map(|c| (p[c] - q[c]).abs()).sum::<f64>() / 3.0;
            blocks += 1;
        }
    }
    total / f64::from(blocks)
}

/// PNG 头里的位深与颜色类型（3 是索引色，0 是灰度）。
fn png_depth_and_type(png: &[u8]) -> (u8, u8) {
    (png[24], png[25])
}

/// BMP 信息头里每像素的位数。
fn bmp_bits(bmp: &[u8]) -> u16 {
    u16::from_le_bytes([bmp[28], bmp[29]])
}

fn le32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

#[test]
fn the_colour_limit_is_clamped_into_what_an_index_can_hold() {
    let limit = |c| {
        Options {
            colors: c,
            ..Options::default()
        }
        .palette_limit()
    };
    assert_eq!(limit(None), None);
    assert_eq!(limit(Some(0)), Some(2));
    assert_eq!(limit(Some(1)), Some(2));
    assert_eq!(limit(Some(100)), Some(100));
    assert_eq!(limit(Some(9999)), Some(256));
}

// ───────────── PNG ─────────────

#[test]
fn png_index_depth_follows_the_palette_size() {
    for n in [2usize, 3, 4, 5, 16, 17, 200, 256] {
        let b = exactly(n, 33, 9);
        let want = match n {
            2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            _ => 8,
        };
        for opts in [Options::default(), with_colors(256)] {
            let bytes = save(&b, Format::Png, &opts);
            assert_eq!(png_depth_and_type(&bytes), (want, 3), "{n} 色");
            assert_same(&b, &load(&bytes, Format::Png), &format!("{n} 色"));
        }
    }
}

#[test]
fn packed_png_rows_stay_aligned_at_every_width() {
    for n in [2usize, 3, 16] {
        for w in [1usize, 2, 3, 4, 5, 7, 8, 9, 15, 17] {
            let h = n.div_ceil(w).max(3);
            let b = exactly(n, w, h);
            let bytes = save(&b, Format::Png, &Options::default());
            assert_same(&b, &load(&bytes, Format::Png), &format!("{n} 色，宽 {w}"));
        }
    }
}

#[test]
fn a_png_limited_to_n_colours_has_at_most_n_and_the_fewer_the_smaller() {
    let b = photo(96, 72);
    let full = save(&b, Format::Png, &Options::default()).len();
    let mut sizes = Vec::new();
    let mut errors = Vec::new();
    for n in [256u16, 64, 16, 4] {
        let bytes = save(&b, Format::Png, &with_colors(n));
        let back = load(&bytes, Format::Png);
        assert!(distinct_colors(&back) <= usize::from(n), "{n} 色");
        assert!(bytes.len() < full, "{n} 色：{} < 真彩 {full}", bytes.len());
        sizes.push(bytes.len());
        errors.push(mean_error(&b, &back));
    }
    assert!(sizes[3] < sizes[0], "4 色比 256 色小：{sizes:?}");
    assert!(
        errors.windows(2).all(|p| p[0] < p[1]),
        "越少越走样：{errors:?}"
    );
}

#[test]
fn an_image_that_already_fits_the_limit_is_kept_exactly() {
    // 含半透明的 5 色：限制 8 色放得下，一个像素也不动
    let px: Vec<u32> = (0..80u32)
        .map(|i| match i % 5 {
            0 => 0xFF_FF0000,
            1 => 0xFF_00FF00,
            2 => 0,
            3 => 0x80_400000,
            _ => 0xFF_0000FF,
        })
        .collect();
    let b = Bitmap::from_argb(10, 8, px, false);
    for dither in [false, true] {
        let opts = Options {
            dither,
            ..with_colors(8)
        };
        let bytes = save(&b, Format::Png, &opts);
        assert_same(&b, &load(&bytes, Format::Png), &format!("抖动 {dither}"));
    }
}

#[test]
fn gray_pngs_stay_gray_until_the_colours_are_limited() {
    let levels: Vec<u8> = (0..1200).map(|i| (i * 7 % 256) as u8).collect();
    let g = Bitmap::from_gray8(40, 30, &levels);
    let plain = save(&g, Format::Png, &Options::default());
    assert_eq!(png_depth_and_type(&plain), (8, 0), "8 位灰度");
    let roomy = save(&g, Format::Png, &with_colors(256));
    assert_eq!(png_depth_and_type(&roomy), (8, 0), "256 色放得下 256 级灰");
    let few = save(&g, Format::Png, &with_colors(16));
    assert_eq!(png_depth_and_type(&few), (4, 3), "16 色：4 位索引色");
    let back = load(&few, Format::Png);
    assert!(distinct_colors(&back) <= 16);
    assert!(back.is_gray(), "灰度图减色之后各项还是灰的");
}

#[test]
fn dithering_trades_smooth_tones_for_noise() {
    let b = ramp(96, 64);
    let plain = load(&save(&b, Format::Png, &with_colors(8)), Format::Png);
    let dithered_opts = Options {
        dither: true,
        ..with_colors(8)
    };
    let dithered = load(&save(&b, Format::Png, &dithered_opts), Format::Png);
    assert!(distinct_colors(&dithered) <= 8);
    assert_ne!(plain.px, dithered.px);
    // 一块一块的平均色：不抖动的是一条条色带，抖动的接近原图
    let (bands, smooth) = (block_error(&b, &plain), block_error(&b, &dithered));
    assert!(smooth < bands / 2.0, "色带 {bands}，抖动 {smooth}");
    // 代价：逐个像素看，抖动用的是更远的颜色
    assert!(mean_error(&b, &dithered) > mean_error(&b, &plain));
}

#[test]
fn reducing_a_translucent_png_mattes_semi_transparent_pixels_and_keeps_clear_ones() {
    let (w, h) = (40usize, 20usize);
    let px: Vec<u32> = (0..w * h)
        .map(|i| {
            let x = i % w;
            if x < 10 {
                return 0;
            }
            let a = 100 + x as u32 * 3;
            let c = |v: u32| v * a / 255;
            a << 24 | c(200) << 16 | c(x as u32 * 6) << 8 | c(30)
        })
        .collect();
    let b = Bitmap::from_argb(w, h, px, false);
    let back = load(&save(&b, Format::Png, &with_colors(8)), Format::Png);
    assert!(distinct_colors(&back) <= 8);
    for (i, p) in back.px.iter().enumerate() {
        let want = if i % w < 10 { 0 } else { 255 };
        assert_eq!(p >> 24, want, "第 {} 行第 {} 列", i / w, i % w);
    }
}

#[test]
fn png_levels_trade_time_for_size_and_never_change_a_pixel() {
    let b = photo(200, 150);
    let at = |level: PngLevel| {
        let opts = Options {
            png_level: level,
            ..Options::default()
        };
        let bytes = save(&b, Format::Png, &opts);
        (bytes.len(), load(&bytes, Format::Png))
    };
    let ((fast, a), (normal, b2), (best, c)) =
        (at(PngLevel::Fast), at(PngLevel::Normal), at(PngLevel::Best));
    assert_same(&b, &a, "快速");
    assert_same(&b, &b2, "标准");
    assert_same(&b, &c, "最小");
    assert!(fast > normal, "快速 {fast} > 标准 {normal}");
    assert!(normal >= best, "标准 {normal} >= 最小 {best}");
}

#[test]
fn the_default_level_is_the_one_used_before_levels_existed() {
    let b = photo(60, 40);
    let default = save(&b, Format::Png, &Options::default());
    let explicit = Options {
        png_level: PngLevel::Normal,
        ..Options::default()
    };
    assert_eq!(default, save(&b, Format::Png, &explicit));
}

// ───────────── GIF ─────────────

#[cfg(feature = "gif")]
#[test]
fn a_gif_with_a_colour_limit_uses_at_most_that_many_colours() {
    let b = photo(80, 60);
    for n in [256u16, 64, 16, 4, 2] {
        let back = load(&save(&b, Format::Gif, &with_colors(n)), Format::Gif);
        assert!(distinct_colors(&back) <= usize::from(n), "{n} 色");
    }
    // 不指定：照 GIF 的上限，最多 256 色，而且照片的颜色确实用得很满
    let back = load(&save(&b, Format::Gif, &Options::default()), Format::Gif);
    let used = distinct_colors(&back);
    assert!((100..=256).contains(&used), "{used} 色");
}

#[cfg(feature = "gif")]
#[test]
fn gif_dithering_changes_the_pixels_but_never_the_transparent_ones() {
    let (w, h) = (48usize, 32usize);
    let mut b = ramp(w, h);
    for (i, p) in b.px.iter_mut().enumerate() {
        if i % w < 8 {
            *p = 0;
        }
    }
    b.opaque = false;
    let plain = load(&save(&b, Format::Gif, &with_colors(6)), Format::Gif);
    let dithered_opts = Options {
        dither: true,
        ..with_colors(6)
    };
    let dithered = load(&save(&b, Format::Gif, &dithered_opts), Format::Gif);
    assert_ne!(plain.px, dithered.px);
    for img in [&plain, &dithered] {
        assert!(distinct_colors(img) <= 6);
        for (i, p) in img.px.iter().enumerate() {
            assert_eq!(p >> 24 == 0, i % w < 8, "第 {} 行第 {} 列", i / w, i % w);
        }
    }
}

#[cfg(feature = "gif")]
#[test]
fn a_gif_that_already_fits_ignores_dithering() {
    let b = exactly(4, 20, 10);
    let opts = Options {
        dither: true,
        ..Options::default()
    };
    assert_same(
        &b,
        &load(&save(&b, Format::Gif, &opts), Format::Gif),
        "4 色",
    );
}

// ───────────── BMP ─────────────

#[test]
fn bmp_index_depth_follows_the_palette_size_at_every_row_width() {
    for (n, bits) in [
        (2usize, 1u16),
        (3, 4),
        (4, 4),
        (5, 4),
        (16, 4),
        (17, 8),
        (256, 8),
    ] {
        for w in [1usize, 3, 7, 8, 9, 31, 33] {
            let h = n.div_ceil(w).max(3);
            let b = exactly(n, w, h);
            let bytes = save(&b, Format::Bmp, &Options::default());
            assert_eq!(bmp_bits(&bytes), bits, "{n} 色，宽 {w}");
            assert_same(&b, &load(&bytes, Format::Bmp), &format!("{n} 色，宽 {w}"));
        }
    }
}

#[test]
fn bmp_headers_describe_the_packed_file() {
    for (n, w) in [(2usize, 9usize), (13, 7), (200, 33)] {
        let b = exactly(n, w, n.div_ceil(w).max(3));
        let bytes = save(&b, Format::Bmp, &Options::default());
        let bits = usize::from(bmp_bits(&bytes));
        let entries = 1usize << bits;
        let stride = (w * bits).div_ceil(32) * 4;
        assert_eq!(le32(&bytes, 2), bytes.len(), "文件大小");
        assert_eq!(le32(&bytes, 10), 14 + 40 + entries * 4, "像素数据的位置");
        assert_eq!(le32(&bytes, 46), entries, "调色板项数");
        assert_eq!(
            bytes.len() - le32(&bytes, 10),
            stride * b.h,
            "每行补到 4 字节"
        );
    }
}

#[test]
fn a_bmp_limited_to_n_colours_is_packed_to_match() {
    let b = photo(70, 45);
    let plain = save(&b, Format::Bmp, &Options::default());
    assert_eq!(bmp_bits(&plain), 24);
    for (n, bits) in [(256u16, 8u16), (16, 4), (2, 1)] {
        let bytes = save(&b, Format::Bmp, &with_colors(n));
        assert_eq!(bmp_bits(&bytes), bits, "{n} 色");
        assert!(bytes.len() < plain.len());
        let back = load(&bytes, Format::Bmp);
        assert!(distinct_colors(&back) <= usize::from(n), "{n} 色");
    }
}

#[test]
fn a_translucent_picture_saved_as_a_reduced_bmp_is_flattened_first() {
    let px: Vec<u32> = (0..30 * 20u32)
        .map(|i| {
            let a = (i % 30) * 8 + 15;
            let c = |v: u32| v * a / 255;
            a << 24 | c(200) << 16 | c(i / 30 * 12) << 8 | c(40)
        })
        .collect();
    let b = Bitmap::from_argb(30, 20, px, false);
    let opts = Options {
        background: 0x00_FF00,
        ..with_colors(16)
    };
    let back = load(&save(&b, Format::Bmp, &opts), Format::Bmp);
    assert!(back.opaque);
    assert!(distinct_colors(&back) <= 16);
    // 最透明的一列几乎就是背景色（绿）
    let first = back.px[0];
    assert!(
        first >> 8 & 0xFF > 200 && first >> 16 & 0xFF < 80,
        "{first:08X}"
    );
}
