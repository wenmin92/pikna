//! GBR 与 PAT 的测试：头的各种写法（版本 1 与 2，各种每像素字节数）与各种坏法，
//! 以及 `tests/fixtures/` 里的样本（四象限图，另有 GIMP 自带数据里取来的真文件）。

use pikna_raster::Bitmap;

use super::*;
use crate::codec::fixture_tests::{assert_quads, near, still, OPAQUE, WITH_ALPHA};
use crate::codec::{decode, sniff, Kind};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../../tests/fixtures/", $name)) as &[u8]
    };
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// 版本 2 的笔刷：头长 28 加名字。
fn brush_v2(w: u32, h: u32, bytes: u32, pixels: &[u8]) -> Vec<u8> {
    let name = b"t\0";
    let mut v = words(&[28 + name.len() as u32, 2, w, h, bytes]);
    v.extend(b"GIMP");
    v.extend(words(&[25]));
    v.extend(name);
    v.extend(pixels);
    v
}

/// 版本 1 的笔刷：头只有五个字，名字紧接着。
fn brush_v1(w: u32, h: u32, bytes: u32, pixels: &[u8]) -> Vec<u8> {
    let name = b"t\0";
    let mut v = words(&[20 + name.len() as u32, 1, w, h, bytes]);
    v.extend(name);
    v.extend(pixels);
    v
}

fn pattern(w: u32, h: u32, bytes: u32, pixels: &[u8]) -> Vec<u8> {
    let name = b"t\0";
    let mut v = words(&[24 + name.len() as u32, 1, w, h, bytes]);
    v.extend(b"GPAT");
    v.extend(name);
    v.extend(pixels);
    v
}

fn reason(result: Result<Decoded, Error>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "没认出来".into(),
        Ok(_) => panic!("本该失败"),
    }
}

fn pixels(d: &Decoded) -> &[u32] {
    &d.frames[0].bmp.px
}

#[test]
fn a_colour_brush_keeps_its_straight_alpha() {
    let rgba = [200, 100, 50, 255, 255, 0, 0, 128, 10, 20, 30, 0];
    let d = decode(&brush_v2(3, 1, 4, &rgba)).unwrap();
    assert_eq!(d.format, "GBR");
    assert!(d.note.is_none());
    assert_eq!(pixels(&d), Bitmap::from_rgba8(3, 1, &rgba).px);
    assert_eq!(pixels(&d)[0], 0xFFC8_6432);
    assert_eq!(pixels(&d)[2], 0);
}

#[test]
fn a_grey_brush_is_a_mask_drawn_as_black_ink() {
    let d = decode(&brush_v2(4, 1, 1, &[0, 64, 128, 255])).unwrap();
    assert_eq!(d.format, "GBR");
    assert_eq!(
        pixels(&d),
        [0x0000_0000, 0x4000_0000, 0x8000_0000, 0xFF00_0000]
    );
    assert!(!d.frames[0].bmp.opaque);
    // 要让人知道眼前的不是一张灰度图
    assert!(d.note.as_deref().is_some_and(|n| n.contains("蒙版")));
}

#[test]
fn version_one_brushes_have_no_magic_or_spacing() {
    let rgba = [1, 2, 3, 255, 4, 5, 6, 255];
    let file = brush_v1(2, 1, 4, &rgba);
    // 没有魔数，只在扩展名是 gbr 时认
    assert_eq!(
        sniff(&file, Some("gbr")),
        Some(Kind::GimpData(Format::Brush))
    );
    assert_eq!(sniff(&file, None), None);
    assert_eq!(sniff(&file, Some("png")), None);
    let d = brush(&file).unwrap();
    assert_eq!(pixels(&d), Bitmap::from_rgba8(2, 1, &rgba).px);
    let mask = brush(&brush_v1(2, 1, 1, &[7, 200])).unwrap();
    assert_eq!(pixels(&mask), [0x0700_0000, 0xC800_0000]);
}

#[test]
fn a_version_one_header_is_believed_only_when_the_sizes_add_up() {
    let good = brush_v1(2, 2, 1, &[1, 2, 3, 4]);
    assert_eq!(
        sniff(&good, Some("gbr")),
        Some(Kind::GimpData(Format::Brush))
    );
    // 像素不够、多余的无妨
    assert_eq!(sniff(&good[..good.len() - 1], Some("gbr")), None);
    let mut padded = good.clone();
    padded.extend([9; 10]);
    assert_eq!(
        sniff(&padded, Some("gbr")),
        Some(Kind::GimpData(Format::Brush))
    );
    // 不认的每像素字节数、零尺寸、头长太小
    assert_eq!(sniff(&brush_v1(2, 2, 2, &[0; 8]), Some("gbr")), None);
    assert_eq!(sniff(&brush_v1(0, 2, 1, &[]), Some("gbr")), None);
    let mut short = good.clone();
    short[..4].copy_from_slice(&20u32.to_be_bytes());
    assert_eq!(sniff(&short, Some("gbr")), None);
    // 随便什么字节，叫 gbr 也不会认
    assert_eq!(sniff(&[0u8; 64], Some("gbr")), None);
}

#[test]
fn patterns_come_in_four_depths() {
    // 2×1 的图案
    let gray = decode(&pattern(2, 1, 1, &[10, 250])).unwrap();
    assert_eq!(gray.format, "PAT");
    assert_eq!(pixels(&gray), [0xFF0A_0A0A, 0xFFFA_FAFA]);
    assert!(gray.frames[0].bmp.opaque);

    let ga = [100, 255, 200, 128];
    let gray_alpha = decode(&pattern(2, 1, 2, &ga)).unwrap();
    let want = Bitmap::from_rgba8(2, 1, &[100, 100, 100, 255, 200, 200, 200, 128]);
    assert_eq!(pixels(&gray_alpha), want.px);

    let rgb = decode(&pattern(2, 1, 3, &[1, 2, 3, 4, 5, 6])).unwrap();
    assert_eq!(pixels(&rgb), [0xFF01_0203, 0xFF04_0506]);

    let rgba = [9, 8, 7, 255, 60, 50, 40, 64];
    let with_alpha = decode(&pattern(2, 1, 4, &rgba)).unwrap();
    assert_eq!(pixels(&with_alpha), Bitmap::from_rgba8(2, 1, &rgba).px);
    assert!(!with_alpha.frames[0].bmp.opaque);
}

#[test]
fn sniffing_tells_brushes_patterns_and_strangers_apart() {
    let brush = brush_v2(1, 1, 1, &[0]);
    let pattern = pattern(1, 1, 1, &[0]);
    assert_eq!(sniff(&brush, None), Some(Kind::GimpData(Format::Brush)));
    assert_eq!(sniff(&pattern, None), Some(Kind::GimpData(Format::Pattern)));
    // 扩展名不管事（有魔数的不靠它）
    assert_eq!(
        sniff(&brush, Some("png")),
        Some(Kind::GimpData(Format::Brush))
    );
    // CinePaint 的第 3 版认得出来是笔刷，解码时再说明不支持
    let mut v3 = brush.clone();
    v3[4..8].copy_from_slice(&3u32.to_be_bytes());
    assert_eq!(sniff(&v3, None), Some(Kind::GimpData(Format::Brush)));
    // 版本不对的、魔数对不上的不认
    let mut v9 = brush.clone();
    v9[4..8].copy_from_slice(&9u32.to_be_bytes());
    assert_eq!(sniff(&v9, None), None);
    let mut bad_magic = pattern.clone();
    bad_magic[20..24].copy_from_slice(b"GPAX");
    assert_eq!(sniff(&bad_magic, None), None);
    // 图案的版本只有 1
    let mut pat2 = pattern.clone();
    pat2[4..8].copy_from_slice(&2u32.to_be_bytes());
    assert_eq!(sniff(&pat2, None), None);
    // 太短的、别的格式
    assert_eq!(sniff(&brush[..19], None), None);
    assert_eq!(sniff(&[], None), None);
    assert_eq!(sniff(fixture!("quad.png"), None), Some(Kind::Png));
}

#[test]
fn a_long_name_does_not_make_a_brush_look_like_an_icon() {
    // 头长恰好是 256 时第一个字是 00 00 01 00，和 ICO 的魔数一样；笔刷的魔数在后面，认得出来
    let mut file = words(&[256, 2, 1, 1, 1]);
    file.extend(b"GIMP");
    file.extend(words(&[25]));
    file.resize(256, b'x');
    file.extend([128]);
    assert!(file.starts_with(&[0, 0, 1, 0]));
    let d = decode(&file).unwrap();
    assert_eq!((d.format, pixels(&d)), ("GBR", &[0x8000_0000][..]));
}

#[test]
fn damaged_files_are_refused_with_a_reason() {
    // CinePaint 的第 3 版
    let mut v3 = brush_v2(1, 1, 1, &[0]);
    v3[4..8].copy_from_slice(&3u32.to_be_bytes());
    assert!(reason(brush(&v3)).contains("CinePaint"));
    let mut v7 = brush_v2(1, 1, 1, &[0]);
    v7[4..8].copy_from_slice(&7u32.to_be_bytes());
    assert!(reason(brush(&v7)).contains("不认识的版本 7"));
    // 笔刷只有 1 与 4 字节；图案是 1 到 4
    assert!(reason(brush(&brush_v2(1, 1, 2, &[0, 0]))).contains("不支持每个像素 2 字节"));
    assert!(reason(brush(&brush_v2(1, 1, 3, &[0; 3]))).contains("不支持每个像素 3 字节"));
    assert!(reason(pattern_of(&pattern(1, 1, 5, &[0; 5]))).contains("不支持每个像素 5 字节"));
    assert!(reason(pattern_of(&pattern(1, 1, 0, &[]))).contains("不支持每个像素 0 字节"));
    // 尺寸为 0 与过大
    assert_eq!(reason(brush(&brush_v2(0, 4, 1, &[]))), "图像尺寸为 0");
    assert_eq!(reason(brush(&brush_v2(4, 0, 1, &[]))), "图像尺寸为 0");
    assert_eq!(
        reason(pattern_of(&pattern(40_000, 40_000, 1, &[]))),
        "图像尺寸过大"
    );
    // 像素被截断
    let good = brush_v2(4, 4, 1, &[0; 16]);
    assert!(reason(brush(&good[..good.len() - 1])).contains("截断"));
    let pat = pattern(4, 4, 3, &[0; 48]);
    assert!(reason(pattern_of(&pat[..pat.len() - 1])).contains("截断"));
    // 头不完整、头长不对
    assert!(reason(brush(&good[..10])).contains("截断"));
    let mut short_header = good.clone();
    short_header[..4].copy_from_slice(&27u32.to_be_bytes());
    assert!(reason(brush(&short_header)).contains("头的长度不对"));
    let mut huge_header = good.clone();
    huge_header[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(reason(brush(&huge_header)).contains("头的长度不对"));
    // 魔数不对
    let mut no_magic = good.clone();
    no_magic[20..24].copy_from_slice(b"NOPE");
    assert!(reason(brush(&no_magic)).contains("魔数"));
    let mut no_gpat = pat.clone();
    no_gpat[20..24].copy_from_slice(b"NOPE");
    assert!(reason(pattern_of(&no_gpat)).contains("魔数"));
}

/// `pattern` 在这个模块里是解码函数，与上面造样本的同名函数撞了，所以另起一个名字。
fn pattern_of(data: &[u8]) -> Result<Decoded, Error> {
    super::pattern(data)
}

#[test]
fn the_header_may_carry_extra_bytes_before_the_pixels() {
    // 头长说了算：名字之后还有别的东西，像素从头长的位置起
    let mut file = words(&[28 + 6, 2, 2, 1, 1]);
    file.extend(b"GIMP");
    file.extend(words(&[25]));
    file.extend(b"name\0\0");
    file.extend([40, 240]);
    let d = decode(&file).unwrap();
    assert_eq!(pixels(&d), [0x2800_0000, 0xF000_0000]);
}

// ---- 样本 ----

#[test]
fn colour_brushes_in_both_versions() {
    // quad.gbr（版本 2）与 quad-v1.gbr（版本 1）是按 GIMP 的文档写的四象限图，Pillow 与另一份纯 Python 的实现读出来也是这样
    for data in [fixture!("quad.gbr"), fixture!("quad-v1.gbr")] {
        let d = crate::codec::decode_hint(data, Some("gbr")).unwrap();
        assert_eq!(d.format, "GBR");
        assert_quads(&still(d), WITH_ALPHA, 0);
    }
}

#[test]
fn a_grey_brush_sample_is_a_mask() {
    let d = decode(fixture!("mask.gbr")).unwrap();
    assert!(d.note.is_some());
    assert_quads(
        &still(d),
        [0xFF00_0000, 0xAA00_0000, 0x5500_0000, 0x0000_0000],
        0,
    );
}

#[test]
fn pattern_samples_in_every_depth() {
    for (data, want) in [
        (fixture!("quad.pat"), OPAQUE),
        (fixture!("quad-a.pat"), WITH_ALPHA),
        // 灰度：红、蓝、绿、白的亮度 76、29、150、255
        (
            fixture!("quad-gray.pat"),
            [0xFF4C_4C4C, 0xFF1D_1D1D, 0xFF96_9696, 0xFFFF_FFFF],
        ),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "PAT");
        assert_quads(&still(d), want, 0);
    }
    // 灰度加透明度：左下灰 150、alpha 128，右下 alpha 0
    let half = Bitmap::from_rgba8(1, 1, &[150, 150, 150, 128]).px[0];
    let b = still(decode(fixture!("quad-ga.pat")).unwrap());
    assert_quads(&b, [0xFF4C_4C4C, 0xFF1D_1D1D, half, 0], 0);
    // 预乘之后是 150 × 128 / 255 ≈ 75
    assert!(near(half, 0x804B_4B4B, 1));
}

/// GIMP 自带的数据（gimp-data 仓库，笔刷与图案按它的许可说明可以当 CC0 用）里取的真文件，
/// 旁边的 PNG 是另一份纯 Python 的实现（gimpformats）读出来的，灰度笔刷的 PNG 是那张蒙版本身。
#[test]
fn files_gimp_itself_ships() {
    // 笔刷（版本 2、灰度）：蒙版当不透明度，墨水是黑的
    for (data, reference) in [
        (
            fixture!("gimp-data/confetti.gbr"),
            fixture!("gimp-data/confetti.png"),
        ),
        (
            fixture!("gimp-data/charcoal-01.gbr"),
            fixture!("gimp-data/charcoal-01.png"),
        ),
    ] {
        let brush = still(decode(data).unwrap());
        let mask = still(decode(reference).unwrap());
        assert_eq!((brush.w, brush.h), (mask.w, mask.h));
        let alphas: Vec<u32> = brush.px.iter().map(|p| p >> 24).collect();
        let grays: Vec<u32> = mask.px.iter().map(|p| p & 0xFF).collect();
        assert_eq!(alphas, grays);
        assert!(brush.px.iter().all(|p| p & 0x00FF_FFFF == 0));
    }
    // 图案：灰度、RGB 与 RGBA 各一份，与参考逐像素相同
    for (data, reference) in [
        (
            fixture!("gimp-data/recessed.pat"),
            fixture!("gimp-data/recessed.png"),
        ),
        (
            fixture!("gimp-data/warning.pat"),
            fixture!("gimp-data/warning.png"),
        ),
        (
            fixture!("gimp-data/stripes2px.pat"),
            fixture!("gimp-data/stripes2px.png"),
        ),
    ] {
        let got = still(decode(data).unwrap());
        let want = still(decode(reference).unwrap());
        assert_eq!((got.w, got.h), (want.w, want.h));
        assert!(got.px == want.px);
    }
}

#[test]
fn the_extensions_are_listed() {
    assert!(crate::codec::is_image_ext("gbr") && crate::codec::is_image_ext("pat"));
}
