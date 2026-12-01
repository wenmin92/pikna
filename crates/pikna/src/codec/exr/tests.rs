use exr::prelude::{Blocks, Compression, Encoding, Vec2};

use super::samples::{
    aces_cg, channels_file, encoding, layers_file, rec2020, rec709, rgb_file, rgba_file, SCANLINES,
};
use super::*;

fn decoded(data: &[u8]) -> Decoded {
    decode(data).unwrap_or_else(|why| panic!("{why:?}"))
}

fn first_pixel(d: &Decoded) -> u32 {
    d.frames[0].bmp.px[0]
}

// ───────────────────────────── 像素 ─────────────────────────────

#[test]
fn ordinary_colors_come_out_as_their_srgb_encoding() {
    let colors = [
        (1.0, 0.0, 0.0),
        (0.0, 1.0, 0.0),
        (0.0, 0.0, 1.0),
        (0.5, 0.5, 0.5),
    ];
    let data = rgba_file((4, 1), SCANLINES, move |p| {
        let (r, g, b) = colors[p.x()];
        (r, g, b, 1.0)
    });
    let d = decoded(&data);
    assert_eq!(d.format, "EXR");
    let bmp = &d.frames[0].bmp;
    assert_eq!((bmp.w, bmp.h), (4, 1));
    assert!(bmp.opaque);
    let half = 0xFF00_0000 | (u32::from(tonemap::srgb8(0.5)) * 0x01_0101);
    assert_eq!(bmp.px, [0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, half]);
    assert!(d.note.is_none(), "{:?}", d.note);
}

#[test]
fn a_file_without_an_alpha_channel_is_opaque() {
    let d = decoded(&rgb_file((3, 2), |_| (0.25, 0.5, 0.75)));
    let bmp = &d.frames[0].bmp;
    assert!(bmp.opaque);
    assert!(bmp.px.iter().all(|&p| p >> 24 == 0xFF));
}

#[test]
fn alpha_is_taken_as_already_multiplied_into_the_color() {
    // 半透明的纯红：颜色是预乘过的 (0.5, 0, 0)，透明度 0.5
    let data = rgba_file((2, 1), SCANLINES, |p| {
        if p.x() == 0 {
            (0.5, 0.0, 0.0, 0.5)
        } else {
            (0.0, 0.0, 0.0, 0.0)
        }
    });
    let d = decoded(&data);
    let bmp = &d.frames[0].bmp;
    assert!(!bmp.opaque);
    // 还原成直通的红 (1, 0, 0) 编码后是 255，再乘 128/255 回到预乘的 ARGB
    assert_eq!(bmp.px[0], 0x8080_0000);
    // 完全透明的像素什么颜色都没有
    assert_eq!(bmp.px[1], 0);
}

#[test]
fn a_range_far_above_one_is_squeezed_into_the_screen_and_says_so() {
    // 一排灰：亮度从 1 一路翻倍到 128
    let data = rgb_file((8, 8), |p| {
        let v = 2.0_f32.powi(p.x() as i32 - 1);
        (v, v, v)
    });
    let d = decoded(&data);
    assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
    let row = &d.frames[0].bmp.px[..8];
    let level = |p: u32| p & 0xFF;
    assert!(
        row.windows(2).all(|w| level(w[0]) <= level(w[1])),
        "越亮的越白：{row:x?}"
    );
    assert!(level(row[0]) < 100, "最暗的不该被提亮到白：{row:x?}");
    assert!(level(row[4]) < 255, "中间的不该被压成纯白：{row:x?}");
}

#[test]
fn nan_and_negative_samples_do_not_break_the_picture() {
    let data = rgba_file((3, 1), SCANLINES, |p| match p.x() {
        0 => (f32::NAN, 0.5, 0.5, 1.0),
        1 => (-3.0, f32::INFINITY, 0.5, 1.0),
        _ => (0.5, 0.5, 0.5, f32::NAN),
    });
    let d = decoded(&data);
    assert_eq!(d.frames[0].bmp.px.len(), 3);
}

#[test]
fn every_compression_method_gives_the_same_picture() {
    let pixel = |p: Vec2<usize>| {
        (
            p.x() as f32 / 32.0,
            p.y() as f32 / 16.0,
            0.25 + (p.x() + p.y()) as f32 / 64.0,
            1.0,
        )
    };
    let reference = decoded(&rgba_file(
        (33, 17),
        encoding(Compression::Uncompressed),
        pixel,
    ));
    // 无损的必须一模一样；有损的（B44 是 4×4 一块，DWA 是 DCT）每个颜色分量差不到几个色阶
    let methods = [
        (Compression::RLE, 0),
        (Compression::ZIP1, 0),
        (Compression::ZIP16, 0),
        (Compression::PIZ, 0),
        (Compression::PXR24, 2),
        (Compression::B44, 6),
        (Compression::B44A, 6),
        (Compression::DWAA(None), 12),
        (Compression::DWAB(None), 12),
    ];
    for (method, tolerance) in methods {
        let name = format!("{method:?}");
        let d = decoded(&rgba_file((33, 17), encoding(method), pixel));
        let (a, b) = (&reference.frames[0].bmp, &d.frames[0].bmp);
        assert_eq!((a.w, a.h), (b.w, b.h), "{name}");
        for (i, (&x, &y)) in a.px.iter().zip(&b.px).enumerate() {
            for shift in [0, 8, 16] {
                let (x, y) = ((x >> shift) & 0xFF, (y >> shift) & 0xFF);
                assert!(
                    x.abs_diff(y) <= tolerance,
                    "{name}：第 {i} 个像素的分量 {shift} 差得太多：{x} 对 {y}"
                );
            }
        }
    }
}

#[test]
fn a_tiled_file_reads_the_same_as_a_scan_line_one() {
    let pixel = |p: Vec2<usize>| (p.x() as f32 / 40.0, p.y() as f32 / 30.0, 0.5, 1.0);
    let lines = decoded(&rgba_file((41, 29), SCANLINES, pixel));
    let tiled = Encoding {
        blocks: Blocks::Tiles(Vec2(16, 16)),
        ..SCANLINES
    };
    let tiles = decoded(&rgba_file((41, 29), tiled, pixel));
    assert_eq!(lines.frames[0].bmp.px, tiles.frames[0].bmp.px);
}

#[test]
fn a_big_picture_is_read_whole() {
    let data = rgb_file((700, 300), |p| {
        (p.x() as f32 / 700.0, 0.0, p.y() as f32 / 300.0)
    });
    let d = decoded(&data);
    let bmp = &d.frames[0].bmp;
    assert_eq!((bmp.w, bmp.h), (700, 300));
    // 左上角黑，右下角偏品红
    assert_eq!(bmp.px[0], 0xFF00_0000);
    assert!(bmp.px[700 * 300 - 1] & 0x00FF_00FF > 0x00F0_00F0);
}

// ───────────────────────────── 挑通道 ─────────────────────────────

#[test]
fn a_multi_pass_render_shows_the_combined_pass() {
    // 漫反射层放在名字排前面的位置也不影响：认的是“Combined”
    let data = channels_file(
        (2, 2),
        &[
            ("ViewLayer.Combined.R", 1.0),
            ("ViewLayer.Combined.G", 0.0),
            ("ViewLayer.Combined.B", 0.0),
            ("ViewLayer.Combined.A", 1.0),
            ("ViewLayer.DiffCol.R", 0.0),
            ("ViewLayer.DiffCol.G", 1.0),
            ("ViewLayer.DiffCol.B", 0.0),
            ("ViewLayer.Depth.V", 7.0),
        ],
        None,
    );
    let d = decoded(&data);
    assert_eq!(first_pixel(&d), 0xFFFF_0000);
    assert_eq!(
        d.note.as_deref(),
        Some("共 2 组彩色通道，显示的是“ViewLayer.Combined”")
    );
}

#[test]
fn a_multi_part_file_skips_the_parts_without_color() {
    // 第一部分只有深度，图在第二部分里
    let data = layers_file(
        (2, 2),
        &[
            ("depth", &[("Z", 3.0)]),
            ("beauty", &[("R", 1.0), ("G", 0.0), ("B", 0.0), ("A", 1.0)]),
        ],
    );
    let d = decoded(&data);
    assert_eq!(first_pixel(&d), 0xFFFF_0000);
    assert!(d.note.is_none(), "{:?}", d.note);
}

#[test]
fn a_multi_part_file_with_several_pictures_shows_the_first_and_names_it() {
    let red = |r: f32| [("R", r), ("G", 0.0), ("B", 0.0)];
    let data = layers_file((2, 2), &[("diffuse", &red(1.0)), ("specular", &red(0.5))]);
    let d = decoded(&data);
    assert_eq!(first_pixel(&d), 0xFFFF_0000);
    assert_eq!(
        d.note.as_deref(),
        Some("共 2 组彩色通道，显示的是“diffuse”")
    );
}

#[test]
fn plain_rgb_beats_prefixed_groups() {
    let data = channels_file(
        (2, 2),
        &[
            ("R", 0.0),
            ("G", 0.0),
            ("B", 1.0),
            ("aaa.R", 1.0),
            ("aaa.G", 0.0),
            ("aaa.B", 0.0),
        ],
        None,
    );
    let d = decoded(&data);
    assert_eq!(first_pixel(&d), 0xFF00_00FF);
    assert!(d.note.as_deref().unwrap().contains("不带名字的那一组"));
}

#[test]
fn red_green_blue_spelled_out_and_any_case_are_found() {
    let data = channels_file(
        (2, 1),
        &[("rgba.red", 0.0), ("rgba.green", 1.0), ("rgba.blue", 0.0)],
        None,
    );
    assert_eq!(first_pixel(&decoded(&data)), 0xFF00_FF00);
    let data = channels_file((2, 1), &[("r", 0.0), ("g", 0.0), ("b", 1.0)], None);
    assert_eq!(first_pixel(&decoded(&data)), 0xFF00_00FF);
}

#[test]
fn a_luminance_file_is_gray() {
    let data = channels_file((2, 2), &[("Y", 0.5)], None);
    let d = decoded(&data);
    let gray = 0xFF00_0000 | (u32::from(tonemap::srgb8(0.5)) * 0x01_0101);
    assert_eq!(d.frames[0].bmp.px, [gray; 4]);
    assert!(d.note.is_none(), "{:?}", d.note);
}

#[test]
fn luminance_and_alpha_together_make_a_translucent_gray() {
    let data = channels_file((1, 1), &[("Y", 0.5), ("A", 0.5)], None);
    let d = decoded(&data);
    let bmp = &d.frames[0].bmp;
    assert!(!bmp.opaque);
    assert_eq!(bmp.px[0] >> 24, 128);
}

#[test]
fn a_file_with_only_a_depth_channel_is_shown_as_gray_with_an_explanation() {
    let data = channels_file((2, 2), &[("Z", 0.5)], None);
    let d = decoded(&data);
    assert_eq!(first_pixel(&d) & 0xFF, u32::from(tonemap::srgb8(0.5)));
    let note = d.note.expect("该有说明");
    assert!(
        note.contains("没有彩色通道") && note.contains("“Z”"),
        "{note}"
    );
}

#[test]
fn color_beats_luminance_even_when_the_luminance_comes_first() {
    let data = channels_file(
        (1, 1),
        &[("A", 1.0), ("B", 0.0), ("G", 0.0), ("R", 1.0), ("Y", 0.5)],
        None,
    );
    assert_eq!(first_pixel(&decoded(&data)), 0xFFFF_0000);
}

// ───────────────────────────── 色度坐标 ─────────────────────────────

fn close(a: &Matrix, b: &Matrix, tolerance: f64) -> bool {
    (0..3).all(|i| (0..3).all(|j| (a[i][j] - b[i][j]).abs() <= tolerance))
}

#[test]
fn rec709_needs_no_conversion() {
    assert!(to_srgb(&rec709()).is_none());
}

#[test]
fn aces_cg_converts_to_srgb_by_the_published_matrix() {
    let m = to_srgb(&aces_cg()).expect("色域不同，要换算");
    let published = [
        [1.705_05, -0.621_79, -0.083_26],
        [-0.130_26, 1.140_80, -0.010_55],
        [-0.024_00, -0.128_97, 1.152_97],
    ];
    assert!(close(&m, &published, 2e-3), "{m:?}");
}

#[test]
fn rec2020_converts_to_srgb_by_the_published_matrix() {
    let m = to_srgb(&rec2020()).expect("色域不同，要换算");
    let published = [
        [1.660_49, -0.587_64, -0.072_85],
        [-0.124_55, 1.132_90, -0.008_35],
        [-0.018_15, -0.100_58, 1.118_73],
    ];
    assert!(close(&m, &published, 2e-3), "{m:?}");
}

#[test]
fn a_whitepoint_keeps_being_white() {
    for primaries in [aces_cg(), rec2020()] {
        let m = to_srgb(&primaries).unwrap();
        let white = apply(&m, [1.0, 1.0, 1.0]);
        assert!(white.iter().all(|c| (c - 1.0).abs() < 2e-3), "{white:?}");
    }
}

#[test]
fn nonsense_chromaticities_are_ignored() {
    let broken = Chromaticities {
        red: Vec2(0.0, 0.0),
        ..rec709()
    };
    assert!(to_srgb(&broken).is_none());
    let flat = Chromaticities {
        red: Vec2(0.3, 0.3),
        green: Vec2(0.3, 0.3),
        blue: Vec2(0.3, 0.3),
        white: Vec2(0.3127, 0.3290),
    };
    assert!(to_srgb(&flat).is_none());
    let nan = Chromaticities {
        white: Vec2(f32::NAN, 0.3),
        ..rec709()
    };
    assert!(to_srgb(&nan).is_none());
}

#[test]
fn a_file_in_another_gamut_is_converted_and_says_so() {
    let data = channels_file(
        (2, 2),
        &[("R", 0.2), ("G", 0.4), ("B", 0.6)],
        Some(aces_cg()),
    );
    let d = decoded(&data);
    let linear = [
        1.705_05 * 0.2 - 0.621_79 * 0.4 - 0.083_26 * 0.6,
        -0.130_26 * 0.2 + 1.140_80 * 0.4 - 0.010_55 * 0.6,
        -0.024_00 * 0.2 - 0.128_97 * 0.4 + 1.152_97 * 0.6,
    ];
    let expected = linear.map(tonemap::srgb8);
    let px = first_pixel(&d);
    let got = [(px >> 16) & 0xFF, (px >> 8) & 0xFF, px & 0xFF];
    for (g, e) in got.iter().zip(expected) {
        assert!(g.abs_diff(u32::from(e)) <= 1, "{got:?} 对 {expected:?}");
    }
    assert!(d.note.as_deref().unwrap().contains("色度坐标"));
    // Rec.709 的（含没写的）不换算，也不提
    let plain = decoded(&channels_file(
        (2, 2),
        &[("R", 0.2), ("G", 0.4), ("B", 0.6)],
        Some(rec709()),
    ));
    assert!(plain.note.is_none(), "{:?}", plain.note);
}

// ───────────────────────────── 坏文件 ─────────────────────────────

#[test]
fn other_data_is_not_an_exr() {
    assert!(!is_exr(b""));
    assert!(!is_exr(b"\x76\x2f\x31"));
    assert!(is_exr(&MAGIC));
    assert!(matches!(decode(b"PNG data"), Err(Error::Unrecognized)));
}

#[test]
fn a_cut_off_file_is_reported_as_cut_off() {
    let data = rgba_file((64, 64), SCANLINES, |p| {
        (p.x() as f32, p.y() as f32, 0.0, 1.0)
    });
    for keep in [4, 8, 40, data.len() / 3, data.len() - 1] {
        match decode(&data[..keep]) {
            Err(Error::Failed(why)) => assert!(why.starts_with("EXR: "), "{keep}: {why}"),
            Err(Error::Unrecognized) => panic!("{keep}: 认得出是 EXR"),
            Ok(_) => panic!("{keep}: 被截断的文件不该解得出来"),
        }
    }
    let Err(Error::Failed(why)) = decode(&data[..data.len() - 1]) else {
        panic!("缺最后一个字节也不行")
    };
    assert!(why.contains("截断") || why.contains("有问题"), "{why}");
}

#[test]
fn garbage_after_the_magic_is_refused_not_crashed_on() {
    let mut data = MAGIC.to_vec();
    data.extend((0..4000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
    assert!(matches!(decode(&data), Err(Error::Failed(_))));
}

#[test]
fn a_header_claiming_a_huge_picture_is_refused_before_any_pixel_is_allocated() {
    // 把真实文件头里的数据窗口改成 2 亿 × 2 亿：只有头部，没有像素
    let mut data = rgb_file((8, 8), |_| (0.0, 0.0, 0.0));
    let at = data
        .windows(b"dataWindow\0box2i\0".len())
        .position(|w| w == b"dataWindow\0box2i\0")
        .expect("有 dataWindow 属性");
    let value = at + b"dataWindow\0box2i\0".len() + 4; // 跳过 4 字节的属性长度
                                                       // xMin yMin xMax yMax：0 0 → 2 亿
    data[value + 8..value + 12].copy_from_slice(&200_000_000_i32.to_le_bytes());
    data[value + 12..value + 16].copy_from_slice(&200_000_000_i32.to_le_bytes());
    let started = std::time::Instant::now();
    assert!(decode(&data).is_err());
    assert!(started.elapsed().as_secs() < 5, "应当马上放弃");
}

#[test]
fn a_header_claiming_a_giant_block_is_refused() {
    // 图只有 16×8，图块却声称是 16384×16384：一块解压出来要 4 GiB，不照单全收
    let tiles = Encoding {
        blocks: Blocks::Tiles(Vec2(16384, 16384)),
        ..SCANLINES
    };
    let data = rgba_file((16, 8), tiles, |_| (0.5, 0.5, 0.5, 1.0));
    match decode(&data) {
        Err(Error::Failed(why)) => assert!(why.contains("一块数据"), "{why}"),
        Err(Error::Unrecognized) => panic!("认得出是 EXR"),
        Ok(_) => panic!("不该解得出来"),
    }
}

// ───────────────────────────── 条带 ─────────────────────────────

fn mark(x: usize, y: usize) -> [f32; 4] {
    [x as f32, y as f32, (x + y) as f32, 1.0]
}

#[test]
fn every_pixel_reads_back_what_was_written_whatever_the_shape() {
    // 很窄、很宽、一行、恰好整数个条带、最后一个条带不满
    for (w, h) in [
        (1, 1),
        (1, 70_000),
        (3, 5),
        (100, 1300),
        (65_536, 2),
        (70_000, 3),
        (256, 256),
    ] {
        let mut pixels = Pixels::new(w, h);
        for y in (0..h).step_by(h.div_ceil(40)).chain([h - 1]) {
            for x in (0..w).step_by(w.div_ceil(40)).chain([w - 1]) {
                pixels.set(x, y, mark(x, y));
            }
        }
        for y in (0..h).step_by(h.div_ceil(40)).chain([h - 1]) {
            for x in (0..w).step_by(w.div_ceil(40)).chain([w - 1]) {
                assert_eq!(pixels.get(x, y), mark(x, y), "{w}×{h} 的 ({x}, {y})");
            }
        }
    }
}

#[test]
fn a_strip_is_allocated_only_when_something_is_written_into_it() {
    // 声称 2^18 × 4000（约 10 亿像素，浮点要 16 GiB）；只写了一个像素，就只该占一个条带
    let mut pixels = Pixels::new(1 << 18, 4000);
    pixels.set(7, 2500, mark(7, 2500));
    let filled: Vec<usize> = pixels
        .strips
        .iter()
        .map(Vec::len)
        .filter(|&n| n > 0)
        .collect();
    assert_eq!(filled, [1 << 18], "一个条带，一行（行宽 2^18，每条带一行）");
    assert_eq!(pixels.get(7, 2500), mark(7, 2500));
    // 没写过的地方读得出来，是黑色不透明，不会越界
    assert_eq!(pixels.get(0, 0), BLANK);
    assert_eq!(pixels.get((1 << 18) - 1, 3999), BLANK);
}

#[test]
fn the_last_strip_is_only_as_tall_as_the_picture() {
    let mut pixels = Pixels::new(100, 1300);
    let rows = 1_usize << pixels.strip_shift;
    assert!((2..1300).contains(&rows), "{rows}");
    pixels.set(0, 1299, mark(0, 1299));
    let last = pixels.strips.last().expect("有条带");
    assert_eq!(last.len(), (1300 - (1300 / rows) * rows) * 100);
}
