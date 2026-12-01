//! DPX 与 Cineon 的测试：样本按标准拼出来（见 `samples`），逐项对照；真实文件的对照在 `real`。

use pikna_raster::Bitmap;

use super::samples::{files, noise, Cineon, Dpx};
use super::{sniff, Format};
use crate::codec::fixture_tests::still;
use crate::codec::{self, Decoded, Error, Kind};
use crate::i18n::{with_lang, Lang};

/// 走完整的入口（认格式、再解码），与用户打开文件时一样。
fn opened(file: &[u8]) -> Decoded {
    codec::decode_hint(file, None).unwrap_or_else(|e| panic!("应当打得开：{e:?}"))
}

fn refused(file: &[u8]) -> String {
    match codec::decode_hint(file, None) {
        Err(Error::Failed(why)) => why,
        other => panic!("本该被拒绝，却是 {:?}", other.map(|d| d.format)),
    }
}

fn patched(mut file: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    file[at..at + bytes.len()].copy_from_slice(bytes);
    file
}

/// 样本值缩放到 8 位，四舍五入（`bits` 位里的最大值对应 255）。
/// 255 与 `2^bits - 1` 都是奇数，乘出来不会正好落在一半上，浮点的写法与解码器里的整数写法必然一致。
fn to8(v: u16, bits: u8) -> u8 {
    let max = f64::from((1u32 << bits) - 1);
    (f64::from(v) * 255.0 / max).round() as u8
}

/// 样本（按像素类型的顺序排）对应的像素，不做任何数值转换。
fn plain_pixels(samples: &[u16], descriptor: u8, bits: u8, w: usize, h: usize) -> Vec<u32> {
    let count = match descriptor {
        6 => 1,
        50 => 3,
        _ => 4,
    };
    let mut rgba = Vec::new();
    for px in samples.chunks(count) {
        let c = |i: usize| to8(px[i], bits);
        let (r, g, b, a) = match descriptor {
            6 => (c(0), c(0), c(0), 255),
            50 => (c(0), c(1), c(2), 255),
            51 => (c(0), c(1), c(2), c(3)),
            52 => (c(3), c(2), c(1), c(0)),
            other => panic!("没有这种像素类型：{other}"),
        };
        rgba.extend([r, g, b, a]);
    }
    Bitmap::from_rgba8(w, h, &rgba).px
}

#[test]
fn both_formats_are_told_by_their_headers() {
    for (name, file) in files() {
        let want = if name.ends_with(".cin") {
            Format::Cineon
        } else {
            Format::Dpx
        };
        assert_eq!(sniff(&file), Some(want), "{name}");
        // 扩展名不参与：文件头说了算
        assert_eq!(codec::sniff(&file, None), Some(Kind::Film(want)), "{name}");
        assert_eq!(
            codec::sniff(&file, Some("png")),
            Some(Kind::Film(want)),
            "{name}"
        );
    }
    assert_eq!(sniff(b"SDP"), None);
    assert_eq!(sniff(&[0x80, 0x2A, 0x5F]), None);
    assert_eq!(sniff(b"GIF89a"), None);
}

#[test]
fn every_depth_packing_byte_order_and_pixel_type_comes_back_as_it_went_in() {
    let mut cases = 0;
    for (bits, packings) in [(8u8, &[0u16][..]), (10, &[1, 2]), (12, &[1, 2]), (16, &[0])] {
        for &packing in packings {
            for big in [true, false] {
                for descriptor in [6u8, 50, 51, 52] {
                    // 宽度有奇有偶，还有一行只有一个像素的：行的长度落在字边界上与不在字边界上的都要有
                    for (w, h) in [(1u32, 1u32), (7, 5), (16, 3), (5, 2)] {
                        for aligned in [true, false] {
                            let mut spec = Dpx::new(w, h, descriptor, bits);
                            spec.packing = packing;
                            spec.big = big;
                            spec.aligned = aligned;
                            let count = w as usize * h as usize * spec.components();
                            let samples = noise(count, bits, cases);
                            let file = spec.build(&samples);

                            let got = still(opened(&file));
                            assert_eq!((got.w, got.h), (w as usize, h as usize), "{spec:?}");
                            assert_eq!(
                                got.px,
                                plain_pixels(&samples, descriptor, bits, w as usize, h as usize),
                                "{spec:?}"
                            );
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 384);
}

#[test]
fn the_padding_at_the_end_of_each_line_is_skipped() {
    for bits in [8u8, 10, 12, 16] {
        let mut spec = Dpx::new(7, 5, 50, bits);
        spec.line_padding = 6;
        let samples = noise(7 * 5 * 3, bits, 99);
        let got = still(opened(&spec.build(&samples)));
        assert_eq!(got.px, plain_pixels(&samples, 50, bits, 7, 5), "{bits} 位");
    }
}

/// 一个灰度像素显示成几（样本是 `bits` 位的 `v`，传递特性的编号是 `transfer`）。
fn gray_level(bits: u8, v: u16, transfer: u8) -> u8 {
    let mut spec = Dpx::new(1, 1, 6, bits);
    spec.transfer = transfer;
    let px = still(opened(&spec.build(&[v]))).px[0];
    assert_eq!(px >> 24, 0xFF);
    px as u8
}

#[test]
fn log_samples_follow_the_cineon_curve() {
    // 两端：黑点 95 与白点 685
    assert_eq!(gray_level(10, 95, 3), 0);
    assert_eq!(gray_level(10, 0, 3), 0);
    assert_eq!(gray_level(10, 685, 3), 255);
    assert_eq!(gray_level(10, 1023, 3), 255);
    // 中间的值是拿 ImageMagick 的 Cineon 读入量出来的（一个 1024 像素的色阶条）：小的几乎一样，
    // 高的它高出一两级（两家取整与内部精度不同）
    for (code, magick) in [
        (150u16, 17u8),
        (200, 31),
        (300, 58),
        (374, 81),
        (400, 91),
        (509, 138),
        (568, 171),
        (600, 192),
        (650, 227),
        (682, 253),
    ] {
        let got = gray_level(10, code, 3);
        assert!(got.abs_diff(magick) <= 2, "码值 {code}：{got} 与 {magick}");
        // “打印密度”与“对数”是同一条曲线
        assert_eq!(gray_level(10, code, 1), got, "码值 {code}");
    }
    // 12 位与 16 位的样本按比例换成 10 位的码值再查
    assert_eq!(gray_level(10, 374, 3), 81);
    assert_eq!(gray_level(12, 1496, 3), 81);
    assert_eq!(gray_level(16, 23936, 3), 81);
}

#[test]
fn linear_samples_are_encoded_and_the_rest_are_left_alone() {
    assert_eq!(gray_level(8, 0, 2), 0);
    assert_eq!(gray_level(8, 255, 2), 255);
    // 0.502 的线性光编码成 sRGB 是 188
    assert_eq!(gray_level(8, 128, 2), 188);
    assert_eq!(gray_level(16, 32768, 2), 188);
    // 用户定义、未指定的视频、SMPTE 240M、Rec.709、ADX：已经是屏幕上的值
    for transfer in [0u8, 4, 5, 6, 13] {
        assert_eq!(gray_level(8, 128, transfer), 128, "编号 {transfer}");
        assert_eq!(gray_level(10, 512, transfer), 128, "编号 {transfer}");
    }
}

#[test]
fn alpha_is_never_run_through_the_curve() {
    let mut spec = Dpx::new(1, 1, 51, 10);
    spec.transfer = 3;
    let got = still(opened(&spec.build(&[95, 374, 685, 514]))).px;
    // 514 / 1023 × 255 = 128.1
    assert_eq!(got, Bitmap::from_rgba8(1, 1, &[0, 81, 255, 128]).px);
}

#[test]
fn what_was_changed_on_the_way_is_said() {
    let mut spec = Dpx::new(2, 2, 50, 8);
    let samples = noise(12, 8, 5);
    assert_eq!(opened(&spec.build(&samples)).note, None);

    spec.transfer = 3;
    let note = opened(&spec.build(&samples)).note.unwrap();
    assert!(note.contains("对数"), "{note}");
    spec.transfer = 2;
    let note = opened(&spec.build(&samples)).note.unwrap();
    assert!(note.contains("线性"), "{note}");

    spec.transfer = 0;
    spec.elements = 3;
    let note = opened(&spec.build(&samples)).note.unwrap();
    assert!(note.contains("还有 2 个图像元素"), "{note}");

    spec.elements = 1;
    spec.orientation = 2;
    let note = opened(&spec.build(&samples)).note.unwrap();
    assert!(note.contains("朝向 2"), "{note}");
}

#[test]
fn several_things_to_say_are_joined_in_the_language_of_the_window() {
    let mut spec = Dpx::new(2, 2, 50, 8);
    spec.transfer = 3;
    spec.elements = 3;
    spec.orientation = 2;
    let file = spec.build(&noise(12, 8, 5));
    assert_eq!(
        opened(&file).note.unwrap(),
        "对数编码，已转成屏幕色；文件里还有 2 个图像元素，只显示了第一个；文件头标着朝向 2，没有按它摆正"
    );
    with_lang(Lang::En, || {
        assert_eq!(
            opened(&file).note.unwrap(),
            "logarithmic encoding, converted to screen colors; \
             the file has 2 more image elements, only the first is shown; \
             the header says orientation 2, which wasn’t applied"
        );
    });
}

/// DPX 里各字段的位置（文件头里的）。
const SIGN: usize = 780;
const DESCRIPTOR: usize = 780 + 20;
const BITS: usize = 780 + 23;
const PACKING: usize = 780 + 24;
const ENCODING: usize = 780 + 26;
const ELEMENTS: usize = 770;
const WIDTH: usize = 772;

#[test]
fn what_cannot_be_shown_is_refused_with_the_reason() {
    let file = Dpx::new(3, 2, 50, 10).build(&noise(18, 10, 3));
    let file8 = Dpx::new(3, 2, 50, 8).build(&noise(18, 8, 3));
    let big = |at: usize, v: u32| (at, v.to_be_bytes().to_vec());
    let short = |at: usize, v: u16| (at, v.to_be_bytes().to_vec());

    for (what, source, (at, bytes), reason) in [
        ("RLE", &file, short(ENCODING, 1), "RLE"),
        ("有符号", &file, big(SIGN, 1), "有符号"),
        ("紧密排列的 10 位", &file, short(PACKING, 0), "紧密排列"),
        ("没见过的排列方式", &file, short(PACKING, 7), "排列方式"),
        ("1 位", &file, (BITS, vec![1]), "1 位"),
        ("32 位浮点", &file, (BITS, vec![32]), "32 位"),
        ("9 位", &file, (BITS, vec![9]), "9 位"),
        ("分平面的红", &file, (DESCRIPTOR, vec![1]), "分平面"),
        ("YCbCr", &file, (DESCRIPTOR, vec![102]), "YCbCr"),
        ("没见过的像素类型", &file, (DESCRIPTOR, vec![99]), "99"),
        ("零个图像元素", &file, short(ELEMENTS, 0), "元素"),
        ("九个图像元素", &file, short(ELEMENTS, 9), "元素"),
    ] {
        let why = refused(&patched(source.clone(), at, &bytes));
        assert!(why.contains(reason), "{what}：{why}");
        assert!(why.starts_with("DPX"), "{what}：{why}");
    }

    // 尺寸的毛病由统一的检查报，不带格式名
    let (at, bytes) = big(WIDTH, 0);
    assert_eq!(refused(&patched(file.clone(), at, &bytes)), "图像尺寸为 0");
    let (at, bytes) = big(WIDTH, 0x7FFF_FFFF);
    assert_eq!(refused(&patched(file8, at, &bytes)), "图像尺寸过大");

    // 12 位的紧密排列同样不认
    let file12 = Dpx::new(3, 2, 50, 12).build(&noise(18, 12, 3));
    let why = refused(&patched(file12, PACKING, &[0, 0]));
    assert!(why.contains("紧密排列") && why.contains("12 位"), "{why}");

    // 数据短了一个字节，或者连头都没有
    let why = refused(&file[..file.len() - 1]);
    assert!(why.contains("截断"), "{why}");
    let why = refused(&file[..100]);
    assert!(why.contains("截断"), "{why}");
    let why = refused(b"SDPX");
    assert!(why.contains("截断"), "{why}");
}

#[test]
fn a_file_that_claims_more_rows_than_it_has_is_refused_without_allocating_them() {
    // 四十亿行、一个字节的数据：先看数据够不够，再去申请像素的内存
    let file = Dpx::new(2, 2, 6, 8).build(&noise(4, 8, 1));
    let why = refused(&patched(file, 776, &0x00FF_FFFFu32.to_be_bytes()));
    assert!(
        why.contains("截断") || why.contains("过大") || why.contains("内存"),
        "{why}"
    );
}

#[test]
fn cineon_is_the_log_curve_with_its_own_header() {
    // 同样的样本装成 Cineon（一律对数）与装成标着“打印密度”的 DPX，得到同样的像素
    let mut cases = 0;
    for (bits, packing, dpx_packing) in [
        (10u8, 5u8, 1u16),
        (10, 6, 2),
        (12, 3, 1),
        (12, 4, 2),
        (8, 0, 0),
        (16, 0, 0),
    ] {
        for channels in [1u8, 3] {
            for (w, h) in [(1u32, 1u32), (7, 5), (9, 2)] {
                let count = w as usize * h as usize * usize::from(channels);
                let samples = noise(count, bits, cases);
                let mut cin = Cineon::new(w, h, channels, bits);
                cin.packing = packing;
                let mut dpx = Dpx::new(w, h, if channels == 1 { 6 } else { 50 }, bits);
                dpx.packing = dpx_packing;
                dpx.transfer = 1;

                let from_cin = still(opened(&cin.build(&samples)));
                let from_dpx = still(opened(&dpx.build(&samples)));
                assert_eq!((from_cin.w, from_cin.h), (w as usize, h as usize));
                assert_eq!(
                    from_cin.px, from_dpx.px,
                    "{bits} 位 {channels} 通道 {w}×{h}"
                );
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 36);
}

#[test]
fn cineon_line_padding_and_notes() {
    let mut cin = Cineon::new(5, 3, 3, 10);
    cin.line_padding = 8;
    let samples = noise(5 * 3 * 3, 10, 4);
    let padded = still(opened(&cin.build(&samples)));
    cin.line_padding = 0;
    let plain = still(opened(&cin.build(&samples)));
    assert_eq!(padded.px, plain.px);

    let note = opened(&cin.build(&samples)).note.unwrap();
    assert!(note.contains("对数"), "{note}");
    cin.orientation = 3;
    let note = opened(&cin.build(&samples)).note.unwrap();
    assert!(note.contains("朝向 3"), "{note}");
}

/// Cineon 的头里各字段的位置。
const CIN_CHANNELS: usize = 193;
const CIN_BITS: usize = 196 + 2;
const CIN_INTERLEAVE: usize = 680;
const CIN_PACKING: usize = 681;
const CIN_SIGN: usize = 682;

#[test]
fn cineon_that_cannot_be_shown_is_refused_with_the_reason() {
    let file = Cineon::new(3, 2, 3, 10).build(&noise(18, 10, 3));
    for (what, patch, reason) in [
        ("行交错", (CIN_INTERLEAVE, vec![1]), "交错"),
        ("通道交错", (CIN_INTERLEAVE, vec![2]), "交错"),
        ("两个通道", (CIN_CHANNELS, vec![2]), "2 个通道"),
        ("四个通道", (CIN_CHANNELS, vec![4]), "4 个通道"),
        ("有符号", (CIN_SIGN, vec![1]), "有符号"),
        ("各通道位数不一", (CIN_BITS, vec![8]), "位数或尺寸不一样"),
        (
            "各通道尺寸不一",
            (196 + 28 + 8, 5u32.to_be_bytes().to_vec()),
            "位数或尺寸不一样",
        ),
        ("10 位的 16 位对齐", (CIN_PACKING, vec![4]), "排列方式"),
        (
            "第一个通道的宽与别的不同",
            (196 + 4, vec![0, 0, 0, 0]),
            "不一样",
        ),
    ] {
        let (at, bytes) = patch;
        let why = refused(&patched(file.clone(), at, &bytes));
        assert!(why.contains(reason), "{what}：{why}");
        assert!(why.starts_with("Cineon"), "{what}：{why}");
    }
    // 尺寸的毛病由统一的检查报，不带格式名：三个通道的宽一起改成 0
    let mut empty = file.clone();
    for c in 0..3 {
        empty[196 + 28 * c + 4..196 + 28 * c + 8].fill(0);
    }
    assert_eq!(refused(&empty), "图像尺寸为 0");
    // 三个通道一起改成 9 位
    let mut nine = file.clone();
    for c in 0..3 {
        nine[196 + 28 * c + 2] = 9;
    }
    let why = refused(&nine);
    assert!(why.contains("9 位"), "{why}");
    // 数据短了一个字节，或者连头都没有
    let why = refused(&file[..file.len() - 1]);
    assert!(why.contains("截断"), "{why}");
    let why = refused(&[0x80, 0x2A, 0x5F, 0xD7, 0, 0]);
    assert!(why.contains("截断"), "{why}");
}

#[test]
fn the_seed_files_all_open() {
    // 模糊测试的种子要求个个读得出来
    for (name, file) in files() {
        let d = opened(&file);
        assert_eq!(d.frames.len(), 1, "{name}");
        let want = if name.ends_with(".cin") {
            "Cineon"
        } else {
            "DPX"
        };
        assert_eq!(d.format, want, "{name}");
    }
}
