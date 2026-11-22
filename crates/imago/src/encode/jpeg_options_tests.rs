//! JPEG 的可选项：渐进式、色度采样，以及“文件不超过多大”。

use std::sync::Arc;
use std::time::Duration;

use imago_raster::Bitmap;

use super::{encode, encode_frames, jpeg, Format, Frame, Options, Sampling};
use crate::codec;
use crate::meta::Metadata;

/// 平滑渐变加几块纯色与一点杂点：既像照片又有硬边，各种压缩设置下大小都有可比的差别。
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

/// 只有柔和的渐变和一团光晕、没有杂点：压得狠时几乎所有高频系数都是 0。
fn smooth(w: usize, h: usize) -> Bitmap {
    let (fw, fh) = (w as f32, h as f32);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - fw * 0.6, y as f32 - fh * 0.4);
            let glow = (-(dx * dx + dy * dy) / (fw * fw * 0.08)).exp();
            let c = |base: f32, k: f32| (base + k * glow).clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[
                c(x as f32 * 120.0 / fw, 120.0),
                c(40.0 + y as f32 * 100.0 / fh, 90.0),
                c(200.0 - x as f32 * 90.0 / fw, -40.0),
                255,
            ]);
        }
    }
    Bitmap::from_rgba8(w, h, &rgba)
}

fn gray(w: usize, h: usize) -> Bitmap {
    Bitmap::from_gray8(
        w,
        h,
        &(0..w * h)
            .map(|i| ((i % w) * 3 + (i / w) * 5) as u8)
            .collect::<Vec<u8>>(),
    )
}

fn frames(bmp: &Bitmap) -> [Frame<'_>; 1] {
    [Frame {
        bmp,
        delay: Duration::ZERO,
    }]
}

fn opts(quality: u8) -> Options {
    Options {
        jpeg_quality: quality,
        ..Options::default()
    }
}

fn bytes(bmp: &Bitmap, opts: &Options) -> Vec<u8> {
    encode(&frames(bmp), Format::Jpeg, opts).unwrap()
}

fn decode(jpeg: &[u8]) -> Bitmap {
    let d = codec::load_bytes(jpeg, "x.jpg").expect("能解码");
    d.frames.into_iter().next().unwrap().bmp
}

/// 帧头（SOF）里的：标记的类别（0xC0 基线、0xC2 渐进），以及各分量的采样字节（水平 << 4 | 垂直）。
fn frame_header(jpeg: &[u8]) -> (u8, Vec<u8>) {
    let mut i = 2;
    while i + 4 <= jpeg.len() {
        assert_eq!(jpeg[i], 0xFF, "段起点应是标记（位置 {i}）");
        let marker = jpeg[i + 1];
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let n = jpeg[i + 9] as usize;
            return (marker, (0..n).map(|k| jpeg[i + 10 + 3 * k + 1]).collect());
        }
        i += 2 + len;
    }
    panic!("没有找到 SOF");
}

/// 一份完整的 JPEG 里的扫描段数。
fn scan_count(jpeg: &[u8]) -> usize {
    let mut found = 0;
    let mut i = 2;
    while i + 4 <= jpeg.len() {
        assert_eq!(jpeg[i], 0xFF, "段起点应是标记（位置 {i}）");
        let marker = jpeg[i + 1];
        if marker == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        i += 2 + len;
        if marker == 0xDA {
            found += 1;
            while i + 1 < jpeg.len() {
                let (a, b) = (jpeg[i], jpeg[i + 1]);
                if a == 0xFF && b != 0 && !(0xD0..=0xD7).contains(&b) {
                    break;
                }
                i += 1;
            }
        }
    }
    found
}

fn mean_error(a: &Bitmap, b: &Bitmap) -> f64 {
    assert_eq!((a.w, a.h), (b.w, b.h), "尺寸");
    let total: u64 =
        a.px.iter()
            .zip(&b.px)
            .map(|(&p, &q)| {
                [16, 8, 0]
                    .iter()
                    .map(|&s| (((p >> s) & 0xFF) as i64 - ((q >> s) & 0xFF) as i64).unsigned_abs())
                    .sum::<u64>()
            })
            .sum();
    total as f64 / (a.px.len() * 3) as f64
}

// ——— 色度采样 ———

#[test]
fn sampling_names_round_trip_and_accept_the_usual_spellings() {
    for s in Sampling::ALL {
        assert_eq!(Sampling::parse(s.key()), Some(s), "{s:?}");
        assert_eq!(Sampling::parse(s.label()), Some(s), "{s:?}");
    }
    assert_eq!(Sampling::parse("4:2:0"), Some(Sampling::Quarter));
    assert_eq!(Sampling::parse(" 422 "), Some(Sampling::Half));
    assert_eq!(Sampling::parse("AUTO"), Some(Sampling::Auto));
    assert_eq!(Sampling::parse("411"), None);
    assert_eq!(Sampling::parse(""), None);
    assert_eq!(Sampling::default(), Sampling::Auto);
    let keys: Vec<_> = Sampling::ALL.iter().map(|s| s.key()).collect();
    assert_eq!(keys, ["auto", "444", "422", "420"]);
}

#[test]
fn the_sampling_choice_is_written_into_the_frame_header() {
    let b = photo(97, 61);
    for (sampling, want) in [
        (Sampling::Full, 0x11),
        (Sampling::Half, 0x21),
        (Sampling::Quarter, 0x22),
    ] {
        // 质量高低都照所选的来
        for q in [30, 95] {
            let o = Options {
                jpeg_sampling: sampling,
                ..opts(q)
            };
            let (marker, comps) = frame_header(&bytes(&b, &o));
            assert_eq!(marker, 0xC0, "默认仍是基线");
            assert_eq!(comps, [want, 0x11, 0x11], "{sampling:?} 质量 {q}");
        }
    }
}

#[test]
fn automatic_sampling_follows_the_quality() {
    let b = photo(64, 48);
    let comps = |q: u8| frame_header(&bytes(&b, &opts(q))).1;
    assert_eq!(comps(89), [0x22, 0x11, 0x11]);
    assert_eq!(comps(90), [0x11, 0x11, 0x11]);
    // 不选就是自动：和显式写“自动”一样
    assert_eq!(Options::default().jpeg_sampling, Sampling::Auto);
}

#[test]
fn coarser_chroma_makes_a_smaller_file_and_a_less_exact_picture() {
    let b = photo(200, 150);
    let at = |s: Sampling| {
        let o = Options {
            jpeg_sampling: s,
            ..opts(90)
        };
        let jpeg = bytes(&b, &o);
        (jpeg.len(), mean_error(&b, &decode(&jpeg)))
    };
    let (full, half, quarter) = (
        at(Sampling::Full),
        at(Sampling::Half),
        at(Sampling::Quarter),
    );
    assert!(
        full.0 > half.0 && half.0 > quarter.0,
        "大小 {full:?} {half:?} {quarter:?}"
    );
    assert!(
        full.1 <= half.1 && half.1 <= quarter.1,
        "误差 {full:?} {half:?} {quarter:?}"
    );
    // 即使是 4:2:0，也还是同一张图
    assert!(quarter.1 < 8.0, "{quarter:?}");
}

#[test]
fn every_sampling_decodes_at_awkward_sizes() {
    // 宽高不是 MCU 整数倍时，各种采样的块排布最容易出错
    for (w, h) in [(97, 61), (33, 17), (16, 16), (17, 1), (1, 17), (130, 9)] {
        let b = photo(w, h);
        for s in Sampling::ALL {
            let o = Options {
                jpeg_sampling: s,
                ..opts(80)
            };
            let back = decode(&bytes(&b, &o));
            assert_eq!((back.w, back.h), (w, h), "{s:?}");
            assert!(mean_error(&b, &back) < 30.0, "{w}×{h} {s:?}");
        }
    }
}

#[test]
fn gray_pictures_have_no_chroma_to_sample() {
    let g = gray(33, 17);
    let plain = bytes(&g, &opts(70));
    for s in Sampling::ALL {
        let o = Options {
            jpeg_sampling: s,
            ..opts(70)
        };
        assert_eq!(bytes(&g, &o), plain, "{s:?}：灰度图与采样无关");
    }
    assert_eq!(frame_header(&plain).1, [0x11]);
}

// ——— 渐进式 ———

fn progressive(q: u8) -> Options {
    Options {
        jpeg_progressive: true,
        ..opts(q)
    }
}

#[test]
fn progressive_files_say_so_and_have_several_scans() {
    let b = photo(64, 48);
    let base = bytes(&b, &opts(80));
    let prog = bytes(&b, &progressive(80));
    assert_eq!(frame_header(&base).0, 0xC0);
    assert_eq!(frame_header(&prog).0, 0xC2, "渐进式的帧标记是 SOF2");
    assert_eq!(scan_count(&base), 1);
    assert!(scan_count(&prog) > 3, "{}", scan_count(&prog));
}

#[test]
fn progressive_changes_only_the_packing_never_the_pixels() {
    // 系数一模一样，只是分几趟写：解出来必须逐像素相同。采样、灰度与各种尺寸都走一遍
    let mut pictures = vec![gray(33, 17), gray(8, 8)];
    for (w, h) in [(97, 61), (16, 16), (17, 1), (1, 17), (130, 9), (200, 120)] {
        pictures.push(photo(w, h));
    }
    for b in &pictures {
        for s in Sampling::ALL {
            for q in [5, 60, 95] {
                let base = Options {
                    jpeg_sampling: s,
                    ..opts(q)
                };
                let prog = Options {
                    jpeg_progressive: true,
                    ..base.clone()
                };
                let what = format!("{}×{} {s:?} 质量 {q}", b.w, b.h);
                let (a, p) = (decode(&bytes(b, &base)), decode(&bytes(b, &prog)));
                assert_eq!(a.px, p.px, "{what}");
            }
        }
    }
}

#[test]
fn progressive_is_smaller_on_a_smooth_picture() {
    // 画面平滑时，多数块的高频系数全是 0：渐进式把一连串空块并成一个“连续结束”符号，省得明显。
    // （真实照片实测：中低质量约省 2%–28%，高质量或满是噪点的照片反而多 1%–5%；
    // 文件小到几 KB 时，十几段扫描头和表的固定开销就盖过了收益，所以只测压得狠的几档）
    let b = smooth(400, 300);
    for q in [10, 20, 40] {
        let (base, prog) = (bytes(&b, &opts(q)).len(), bytes(&b, &progressive(q)).len());
        assert!(prog < base, "质量 {q}：渐进 {prog} 字节，基线 {base} 字节");
    }
}

#[test]
fn progressive_is_never_much_bigger_even_on_noise() {
    // 满是杂点的画面最吃亏（每趟扫描都有开销，空块又少），也不该比基线大出一成多
    let b = photo(400, 300);
    for q in [40, 75, 92] {
        let (base, prog) = (bytes(&b, &opts(q)).len(), bytes(&b, &progressive(q)).len());
        assert!(
            prog * 100 <= base * 115,
            "质量 {q}：渐进 {prog} 字节，基线 {base} 字节"
        );
    }
}

#[test]
fn progressive_keeps_metadata_and_flattens_transparency() {
    let rgba: Vec<u8> = (0..16 * 16).flat_map(|_| [10u8, 200, 30, 0]).collect();
    let clear = Bitmap::from_rgba8(16, 16, &rgba);
    let o = Options {
        background: 0x00_0000,
        meta: Some(Arc::new(Metadata {
            exif: Some(vec![
                b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0,
                0, 0, 0,
            ]),
            icc: None,
            ..Metadata::default()
        })),
        ..progressive(80)
    };
    let jpeg = bytes(&clear, &o);
    assert_eq!(frame_header(&jpeg).0, 0xC2);
    let back = codec::load_bytes(&jpeg, "x.jpg").unwrap();
    assert_eq!(back.meta.exif, o.meta.as_ref().unwrap().exif);
    let first = back.frames[0].bmp.px[0];
    assert!(((first >> 8) & 0xFF) <= 3, "背景是黑的：{first:08X}");
}

// ——— 文件大小上限 ———

/// 假装 `size_of(q)` 字节：只看二分找得对不对，不必真编码。
fn fit_with(max: u64, top: u8, size_of: impl Fn(u8) -> usize) -> (u8, usize) {
    let mut calls = 0;
    let (out, quality) = jpeg::fit(max, top, |q| {
        calls += 1;
        Ok(vec![q; size_of(q)])
    })
    .unwrap();
    // 交回的就是这个质量编出来的成品
    assert_eq!(out.len(), size_of(quality));
    assert!(out.iter().all(|&b| b == quality));
    (quality, calls)
}

#[test]
fn the_search_stops_at_once_when_the_top_quality_already_fits() {
    assert_eq!(fit_with(1000, 90, |q| q as usize * 10), (90, 1));
    // 刚好等于上限也算合格
    assert_eq!(fit_with(900, 90, |q| q as usize * 10), (90, 1));
    assert_eq!(fit_with(u64::MAX, 100, |q| q as usize), (100, 1));
}

#[test]
fn the_search_finds_the_highest_quality_that_fits() {
    // 每个质量 10 字节：上限 555 容得下质量 55
    assert_eq!(fit_with(555, 90, |q| q as usize * 10).0, 55);
    assert_eq!(fit_with(550, 90, |q| q as usize * 10).0, 55);
    assert_eq!(fit_with(549, 90, |q| q as usize * 10).0, 54);
    assert_eq!(fit_with(10, 90, |q| q as usize * 10).0, 1);
}

#[test]
fn the_search_takes_few_encodes_and_matches_a_brute_force_answer() {
    // 大小随质量单调上升（带一点台阶）：对每个质量上限、每个大小上限，答案都得和逐个试出来的一样
    let size = |q: u8| 40 + usize::from(q) * usize::from(q) / 3 + usize::from(q / 10) * 17;
    for top in 1..=100u8 {
        for max in (0..3500u64).step_by(37) {
            let brute = (1..=top)
                .rev()
                .find(|&q| size(q) as u64 <= max)
                .unwrap_or(1);
            let (got, calls) = fit_with(max, top, size);
            assert_eq!(got, brute, "上限 {top}，大小 {max}");
            assert!(calls <= 8, "试了 {calls} 回（上限 {top}，大小 {max}）");
        }
    }
}

#[test]
fn when_even_the_lowest_quality_is_too_big_it_gives_the_lowest_quality() {
    let (quality, _) = fit_with(5, 90, |q| 100 + q as usize);
    assert_eq!(quality, 1);
    // 质量上限本身就是 1：只试一回
    assert_eq!(fit_with(5, 1, |q| 100 + q as usize), (1, 1));
}

#[test]
fn a_search_that_cannot_encode_reports_the_error() {
    let err = jpeg::fit(10, 50, |_| Err("编码失败".to_string())).unwrap_err();
    assert_eq!(err, "编码失败");
    // 试到一半出的错也一样往外报
    let mut n = 0;
    let err = jpeg::fit(10, 50, |q| {
        n += 1;
        if n == 3 {
            Err("中途失败".into())
        } else {
            Ok(vec![0; usize::from(q) * 10])
        }
    })
    .unwrap_err();
    assert_eq!(err, "中途失败");
}

fn limited(quality: u8, max: u64) -> Options {
    Options {
        jpeg_max_bytes: Some(max),
        ..opts(quality)
    }
}

#[test]
fn a_size_limit_picks_the_highest_quality_under_it() {
    let b = photo(160, 120);
    let (big, small) = (bytes(&b, &opts(95)).len(), bytes(&b, &opts(20)).len());
    assert!(small < big);
    let max = ((big + small) / 2) as u64;
    let (jpeg, quality) = encode_frames(&frames(&b), Format::Jpeg, &limited(95, max)).unwrap();
    let q = quality.expect("设了上限就交回实际的质量");
    assert!(jpeg.len() as u64 <= max, "{} 字节，上限 {max}", jpeg.len());
    assert!((20..95).contains(&q), "质量 {q}");
    // 就是这个质量编出来的……
    assert_eq!(jpeg, bytes(&b, &opts(q)));
    // ……再高一档就超了
    assert!(bytes(&b, &opts(q + 1)).len() as u64 > max);
}

#[test]
fn a_roomy_limit_changes_nothing_and_the_slider_stays_the_ceiling() {
    let b = photo(96, 64);
    let plain = bytes(&b, &opts(70));
    let (jpeg, quality) = encode_frames(&frames(&b), Format::Jpeg, &limited(70, u64::MAX)).unwrap();
    assert_eq!(jpeg, plain);
    assert_eq!(quality, Some(70), "上限很宽松，也不会比滑块给的质量更高");
    // 没设上限：不报质量
    assert_eq!(
        encode_frames(&frames(&b), Format::Jpeg, &opts(70))
            .unwrap()
            .1,
        None
    );
}

#[test]
fn an_impossible_limit_gives_the_lowest_quality_and_the_caller_sees_it_is_over() {
    let b = photo(96, 64);
    let (jpeg, quality) = encode_frames(&frames(&b), Format::Jpeg, &limited(90, 10)).unwrap();
    assert_eq!(quality, Some(1));
    assert_eq!(jpeg, bytes(&b, &opts(1)));
    assert!(jpeg.len() > 10);
}

#[test]
fn the_limit_works_with_progressive_and_every_sampling() {
    let b = photo(120, 90);
    for s in Sampling::ALL {
        for prog in [false, true] {
            let base = Options {
                jpeg_sampling: s,
                jpeg_progressive: prog,
                ..opts(95)
            };
            let max = (bytes(&b, &base).len() * 2 / 3) as u64;
            let o = Options {
                jpeg_max_bytes: Some(max),
                ..base.clone()
            };
            let (jpeg, quality) = encode_frames(&frames(&b), Format::Jpeg, &o).unwrap();
            let q = quality.unwrap();
            assert!(jpeg.len() as u64 <= max, "{s:?} 渐进 {prog}");
            // 采样与渐进都照用，不因为在搜质量而丢掉
            assert_eq!(frame_header(&jpeg).0 == 0xC2, prog, "{s:?}");
            let again = Options {
                jpeg_quality: q,
                ..base
            };
            assert_eq!(jpeg, bytes(&b, &again), "{s:?} 渐进 {prog}");
        }
    }
}

#[test]
fn only_jpeg_cares_about_the_jpeg_options() {
    let b = photo(40, 30);
    let loud = Options {
        jpeg_sampling: Sampling::Half,
        jpeg_progressive: true,
        jpeg_max_bytes: Some(1),
        ..opts(10)
    };
    for &format in Format::ALL.iter().filter(|&&f| f != Format::Jpeg) {
        let (plain, loud_bytes) = (
            encode(&frames(&b), format, &Options::default()).unwrap(),
            encode_frames(&frames(&b), format, &loud).unwrap(),
        );
        assert_eq!(plain, loud_bytes.0, "{format:?}");
        assert_eq!(loud_bytes.1, None, "{format:?}");
    }
}
