//! FITS 的测试。样本在 `tests/fixtures/`：用一个小脚本照标准写成（所以没有谁替我们悄悄缩放过），再用 astropy 读回去，
//! 核对过形状、BITPIX、BZERO、BSCALE 与 BLANK；`starfield-ref.png` 是 astropy 读出数组、numpy 按同一个拉伸公式
//! 独立算出来的，翻转与拉伸在参考里另写了一遍。

use pikna_raster::Bitmap;

use super::*;
use crate::codec::fixture_tests::{assert_quads, still, OPAQUE};
use crate::codec::{decode_hint, sniff as sniff_any, Kind};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../../tests/fixtures/", $name)) as &[u8]
    };
}

fn open(data: &[u8]) -> Decoded {
    decode_hint(data, Some("fits")).unwrap_or_else(|why| panic!("解码失败: {why:?}"))
}

fn why(data: &[u8]) -> String {
    match decode_hint(data, Some("fits")) {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => panic!("该认得出是 FITS"),
        Ok(_) => panic!("本该失败"),
    }
}

/// 灰色的像素。
fn gray(v: u32) -> u32 {
    0xFF00_0000 | v << 16 | v << 8 | v
}

/// 四个象限中心点的像素：左上、右上、左下、右下（图是 16×8 的）。
fn corners(b: &Bitmap) -> [u32; 4] {
    assert_eq!((b.w, b.h), (16, 8));
    [(2, 1), (13, 1), (2, 6), (13, 6)].map(|(x, y)| b.px[y * b.w + x])
}

fn note(d: &Decoded) -> String {
    d.note.clone().unwrap_or_default()
}

/// 在内存里拼一个 HDU：`first` 是第一张卡片（`SIMPLE` 或 `XTENSION`），`extra` 是另外的卡片，
/// `data` 是数据（不用补齐）。
fn hdu(first: &str, bitpix: i64, dims: &[usize], extra: &[&str], data: &[u8]) -> Vec<u8> {
    let mut cards = vec![
        first.to_owned(),
        format!("BITPIX  = {bitpix:>20}"),
        format!("NAXIS   = {:>20}", dims.len()),
    ];
    for (i, size) in dims.iter().enumerate() {
        cards.push(format!("{:<8}= {size:>20}", format!("NAXIS{}", i + 1)));
    }
    cards.extend(extra.iter().map(|card| (*card).to_owned()));
    let mut out = Vec::new();
    for card in cards.iter().map(String::as_str).chain(["END"]) {
        let mut bytes = card.as_bytes().to_vec();
        bytes.resize(CARD, b' ');
        out.extend(bytes);
    }
    out.resize(out.len().div_ceil(BLOCK) * BLOCK, b' ');
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    out
}

/// 主 HDU。
fn simple(bitpix: i64, dims: &[usize], extra: &[&str], data: &[u8]) -> Vec<u8> {
    hdu("SIMPLE  =                    T", bitpix, dims, extra, data)
}

/// IMAGE 扩展。
fn image_extension(bitpix: i64, dims: &[usize], extra: &[&str], data: &[u8]) -> Vec<u8> {
    hdu("XTENSION= 'IMAGE   '", bitpix, dims, extra, data)
}

// ───────────────────────────── 样本 ─────────────────────────────

/// 四个象限的值是 0、1、2、3 的等差数列（左上、右上、左下、右下）。不管存成什么类型、怎么缩放，
/// 归一后都是 0、1/3、2/3、1：中位数 0.5，MAD 是 1/3，黑点落在 0 以下，中间调参数 0.75，
/// 所以拉伸出来是 0、36、102、255。
const STRETCHED: [u32; 4] = [0, 36, 102, 255];

#[test]
fn every_encoding_of_the_same_picture_looks_the_same() {
    for (name, data) in [
        ("quad-16bit", fixture!("quad-16bit.fits")),
        ("quad-16bit-signed", fixture!("quad-16bit-signed.fits")),
        ("quad-32bit", fixture!("quad-32bit.fits")),
        ("quad-64bit", fixture!("quad-64bit.fits")),
        ("quad-float32", fixture!("quad-float32.fits")),
        ("quad-float64", fixture!("quad-float64.fits")),
        ("cube", fixture!("cube.fits")),
        ("multi", fixture!("multi.fits")),
        ("bayer", fixture!("bayer.fits")),
    ] {
        let d = open(data);
        assert_eq!(d.format, "FITS", "{name}");
        let b = still(d);
        assert!(b.opaque, "{name}");
        assert_eq!(corners(&b), STRETCHED.map(gray), "{name}");
    }
}

#[test]
fn eight_bit_data_is_shown_as_it_is() {
    let d = open(fixture!("quad-8bit.fits"));
    assert!(d.note.is_none(), "8 位的不拉伸，没什么好说明的");
    assert_eq!(corners(&still(d)), [0, 85, 170, 255].map(gray));
}

#[test]
fn three_planes_are_red_green_and_blue() {
    // 16 位的（拉伸后只剩 0 与 255，三个通道共用一组参数）与 8 位的（原样）
    for data in [fixture!("quad-rgb.fits"), fixture!("quad-rgb-8bit.fits")] {
        assert_quads(&still(open(data)), OPAQUE, 0);
    }
}

#[test]
fn values_without_a_value_are_black_and_do_not_count() {
    // NaN 与 BLANK 都在右下角；剩下的 0、1、2 归一成 0、1/2、1，拉伸后是 0、64、255
    for data in [fixture!("quad-nan.fits"), fixture!("quad-blank.fits")] {
        assert_eq!(corners(&still(open(data))), [0, 64, 255, 0].map(gray));
    }
}

#[test]
fn a_made_up_sky_comes_out_as_the_independent_reference_says() {
    // 64×48，渐变加噪声加五颗星，16 位无符号；参考图是 astropy 读、numpy 算的
    let got = still(open(fixture!("starfield.fits")));
    let want = still(open_png(fixture!("starfield-ref.png")));
    assert_eq!((got.w, got.h), (64, 48));
    assert!(got.px == want.px, "与参考图不一样");
}

fn open_png(data: &[u8]) -> Decoded {
    decode_hint(data, Some("png")).unwrap()
}

// ───────────────────────────── 头里的信息 ─────────────────────────────

#[test]
fn the_notes_of_the_header_are_kept_for_the_info_sheet() {
    let d = open(fixture!("quad-16bit.fits"));
    let notes = &d.meta.notes;
    for (key, value) in [
        ("OBJECT", "M 42"),
        ("TELESCOP", "Test 60mm f/5"),
        ("DATE-OBS", "2026-11-27T20:15:00"),
        ("EXPTIME", "30"),
        ("FILTER", "L"),
    ] {
        assert!(
            notes.iter().any(|(k, v)| k == key && v == value),
            "{key}: {notes:?}"
        );
    }
    assert_eq!(note(&d), STRETCHED_NOTE.tr());
}

#[test]
fn an_extension_borrows_what_the_primary_header_knows() {
    // 主头里写着望远镜，图像在第一个扩展里，扩展头里写着自己的曝光时间
    let mut file = simple(
        8,
        &[],
        &["OBJECT  = 'from the primary'", "TELESCOP= 'Scope'"],
        &[],
    );
    file.extend(image_extension(
        8,
        &[2, 1],
        &[
            "EXPTIME =                 12.5",
            "OBJECT  = 'from the image'",
        ],
        &[1, 2],
    ));
    let notes = open(&file).meta.notes;
    let find = |key: &str| {
        notes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(find("OBJECT"), Some("from the image"));
    assert_eq!(find("EXPTIME"), Some("12.5"));
    assert_eq!(find("TELESCOP"), Some("Scope"));
}

#[test]
fn what_else_is_in_the_file_is_said() {
    assert!(note(&open(fixture!("multi.fits"))).contains("还有 1 个图像"));
    assert!(note(&open(fixture!("cube.fits"))).contains("共 5 层，只显示第一层"));
    assert!(note(&open(fixture!("bayer.fits"))).contains("BAYERPAT=RGGB"));
    let four = simple(8, &[4, 2, 2, 3], &[], &[7; 48]);
    assert!(note(&open(&four)).contains("4 维数据"));
}

#[test]
fn a_flat_picture_is_gray_and_says_so() {
    let file = simple(16, &[2, 1], &[], &[0, 5, 0, 5]);
    let d = open(&file);
    assert!(note(&d).contains("数值都是 5"), "{}", note(&d));
    assert_eq!(still(d).px, [gray(128), gray(128)]);
}

// ───────────────────────────── 格式的细节 ─────────────────────────────

#[test]
fn the_first_row_in_the_file_is_the_bottom_row() {
    let file = simple(8, &[2, 2], &[], &[10, 20, 30, 40]);
    assert_eq!(
        still(open(&file)).px,
        [gray(30), gray(40), gray(10), gray(20)]
    );
}

#[test]
fn headers_written_without_the_fixed_columns_are_read_too() {
    // 值紧跟在等号后面、Fortran 风格的指数 D、带注释；BZERO 把 int16 抬成 0、20000、40000、60000
    let data: Vec<u8> = [-32768i16, -12768, 7232, 27232]
        .into_iter()
        .flat_map(i16::to_be_bytes)
        .collect();
    let file = simple(
        16,
        &[4, 1],
        &["BZERO   =3.2768D+04 / offset", "BSCALE  = 1"],
        &data,
    );
    assert_eq!(
        still(open(&file)).px,
        STRETCHED.map(gray),
        "BZERO 没有按 D 指数读对"
    );
    // 字符串里的两个引号是一个引号
    let quoted = simple(8, &[1, 1], &["OBJECT  = 'Barnard''s Star'   / name"], &[9]);
    let notes = open(&quoted).meta.notes;
    assert!(notes.contains(&("OBJECT".to_owned(), "Barnard's Star".to_owned())));
}

#[test]
fn a_64_bit_blank_is_compared_exactly() {
    // 最小的 i64 加一在 f64 里会被舍入，要按整数比才认得出；它若被当成数，别的像素就全挤到最亮
    let values = [i64::MIN + 1, 100, 200, 300];
    let data: Vec<u8> = values.into_iter().flat_map(i64::to_be_bytes).collect();
    let file = simple(64, &[4, 1], &["BLANK   = -9223372036854775807"], &data);
    assert_eq!(
        still(open(&file)).px,
        [gray(0), gray(0), gray(64), gray(255)]
    );
}

#[test]
fn a_header_that_spans_several_blocks_is_fine() {
    let comments = vec!["COMMENT a long history of processing steps"; 100];
    let file = simple(8, &[2, 1], &comments, &[1, 2]);
    assert!(file.len() > 3 * BLOCK);
    assert_eq!(still(open(&file)).px, [gray(1), gray(2)]);
}

#[test]
fn the_picture_survives_what_follows_it() {
    // 尾巴上的杂物，以及一个头没写完的扩展：都不影响前面的图
    let original = fixture!("quad-16bit.fits");
    let alone = still(open(original)).px;
    let mut junk = original.to_vec();
    junk.extend_from_slice(&[0xAB; 100]);
    assert!(still(open(&junk)).px == alone);
    let mut unfinished = original.to_vec();
    assert_eq!(unfinished.len() % BLOCK, 0);
    let mut start = b"XTENSION= 'IMAGE   '".to_vec();
    start.resize(BLOCK, b' ');
    unfinished.extend_from_slice(&start);
    assert!(still(open(&unfinished)).px == alone);
}

// ───────────────────────────── 认得出与认不出 ─────────────────────────────

#[test]
fn fits_is_recognised_by_its_first_card() {
    let file = fixture!("quad-8bit.fits");
    assert_eq!(sniff_any(file, None), Some(Kind::Fits));
    assert_eq!(sniff_any(file, Some("fits")), Some(Kind::Fits));
    assert_eq!(sniff_any(b"SIMPLE =                    T", None), None);
    assert_eq!(sniff_any(b"plain text", Some("fits")), None);
    assert!(is_fits(b"SIMPLE  ="));
    assert!(!is_fits(b"SIMPLE  "));
}

#[test]
fn what_cannot_be_shown_is_refused_with_the_reason() {
    assert!(why(fixture!("spectrum.fits")).contains("一维"));
    assert!(why(fixture!("table-only.fits")).contains("没有图像"));
    assert!(why(fixture!("compressed.fits")).contains("分块压缩"));
    let odd_bitpix = simple(24, &[1, 1], &[], &[0; 3]);
    assert!(why(&odd_bitpix).contains("BITPIX"));
    let nothing = simple(-32, &[2, 1], &[], &[0x7F, 0xC0, 0, 0, 0x7F, 0xC0, 0, 0]);
    assert!(why(&nothing).contains("没有有效"));
}

#[test]
fn damaged_files_are_refused_not_crashed_on() {
    let file = fixture!("quad-16bit.fits");
    // 头里就断了、数据不够
    assert!(why(&file[..2000]).contains("截断"));
    assert!(why(&file[..BLOCK + 100]).contains("截断"));
    // 头没有 END
    let mut endless = file[..BLOCK].to_vec();
    let end = endless
        .chunks_exact(CARD)
        .position(|card| card.starts_with(b"END"))
        .unwrap();
    endless[end * CARD..(end + 1) * CARD].fill(b' ');
    assert!(why(&endless).contains("截断"));
    // 大得离谱、数据却只有几个字节
    for (w, h) in [
        (1_000_000, 1_000_000),
        (20_000, 13_000),
        (3, usize::MAX / 2),
    ] {
        let huge = simple(8, &[w, h], &[], &[0; 4]);
        assert!(decode_hint(&huge, Some("fits")).is_err(), "{w}×{h}");
    }
    // 一个字节都没有
    assert!(decode_hint(b"SIMPLE  =", Some("fits")).is_err());
}

// ───────────────────────────── 抽样 ─────────────────────────────

#[test]
fn the_sample_for_the_statistics_is_small_and_avoids_the_row_width() {
    assert_eq!(sample_stride(100, 10), 1);
    assert_eq!(sample_stride(SAMPLE_MAX, 4), 1);
    // 隔 2 个取一个，行宽也是 2 的倍数就总落在同一列：错开成 3
    assert_eq!(sample_stride(SAMPLE_MAX + 1, 2), 3);
    // 10 与宽 5 不互质，11 才行
    assert_eq!(sample_stride(10 * SAMPLE_MAX, 5), 11);
    assert_eq!(sample_stride(10 * SAMPLE_MAX, 7), 10);
}

#[test]
fn the_median_of_an_even_count_is_the_mean_of_the_middle_two() {
    assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
    assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), 2.5);
    assert_eq!(median(&mut [7.0]), 7.0);
}

#[test]
fn the_transfer_function_fixes_its_ends_and_the_midpoint() {
    for m in [0.1, 0.25, 0.5, 0.75, 0.9] {
        assert_eq!(mtf(m, 0.0), 0.0);
        assert_eq!(mtf(m, 1.0), 1.0);
        assert!((mtf(m, m) - 0.5).abs() < 1e-12, "m = {m}");
    }
    // m = 0.5 是恒等
    assert!((mtf(0.5, 0.3) - 0.3).abs() < 1e-12);
}
