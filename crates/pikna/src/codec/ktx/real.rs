//! KTX 的真实文件：Khronos 自己的测试资源（`tests/fixtures/ktx/`），以及 ARM 的参考编码器做的 ASTC 样本。
//!
//! 没压缩的文件拿另一段独立的代码（几行 Python 手工解容器、Pillow 存 PNG）解出的 `reference-*.png` 来比，要一模一样；
//! 压缩的文件没有这样的参考，就比它们的“双胞胎”（同一张图的不同写法）、ARM 参考解码器的位图（ASTC），
//! 以及画面本身一眼看得出的特征（EAC 的测试图案）。

use std::path::{Path, PathBuf};

use super::samples::{pkm_file, Ktx1, Ktx2};
use super::*;
use crate::codec::fixture_tests::still;
use crate::codec::{self, png};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ktx")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join(name)).unwrap_or_else(|e| panic!("读不了 {name}：{e}"))
}

fn open(name: &str) -> Decoded {
    decode(&read(name)).unwrap_or_else(|e| panic!("{name} 应当打得开：{e:?}"))
}

fn picture(name: &str) -> Bitmap {
    still(open(name))
}

fn reference(name: &str) -> Bitmap {
    let data = read(&format!("reference-{name}.png"));
    still(png::decode(&data).unwrap_or_else(|e| panic!("参考图 {name} 读不出来：{e:?}")))
}

fn refused(name: &str) -> String {
    match decode(&read(name)) {
        Err(Error::Failed(why)) => why,
        other => panic!("{name} 本该被拒绝，却是 {:?}", other.map(|d| d.format)),
    }
}

/// 一个像素的 RGB。
fn rgb(bitmap: &Bitmap, x: usize, y: usize) -> [u8; 3] {
    let p = bitmap.px[y * bitmap.w + x];
    [(p >> 16) as u8, (p >> 8) as u8, p as u8]
}

/// 两张图红绿蓝三个通道的峰值信噪比（分贝）。
fn psnr(a: &Bitmap, b: &Bitmap) -> f64 {
    assert_eq!((a.w, a.h), (b.w, b.h));
    let (mut sum, mut n) = (0.0, 0.0);
    for (p, q) in a.px.iter().zip(&b.px) {
        for shift in [0, 8, 16] {
            let d = f64::from(p >> shift & 0xFF) - f64::from(q >> shift & 0xFF);
            sum += d * d;
            n += 1.0;
        }
    }
    let mse = sum / n;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0f64.powi(2) / mse).log10()
    }
}

// ───────────────────────────── 没压缩的 ─────────────────────────────

#[test]
fn uncompressed_files_match_the_pictures_taken_out_independently() {
    // 文件、参考图。同一张参考图对应的几个文件，是同一幅画的不同写法：
    // KTX1 与 KTX2、RGB 与 RGBA、数据正着存与倒着存（由键值对里的方向说明）、没压缩与 Zstandard 压缩
    let cases = [
        ("r8g8b8a8_srgb_mip.ktx2", "r8g8b8a8_srgb_mip"),
        ("r8g8b8_srgb_mip.ktx", "r8g8b8_srgb_mip"),
        ("r8g8b8_srgb_mip.ktx2", "r8g8b8_srgb_mip"),
        ("l8_unorm_metadata.ktx", "l8_unorm_metadata"),
        ("orient_down_metadata.ktx", "orient"),
        ("orient_up_metadata.ktx", "orient"),
        ("orient_down_metadata.ktx2", "orient"),
        ("orient_up_metadata.ktx2", "orient"),
        ("unicode.ktx", "unicode"),
        ("unicode.ktx2", "unicode"),
        ("unicode_zstd.ktx2", "unicode"),
        // 三维纹理与纹理数组：第一层
        ("r8g8b8a8_srgb_3d_7.ktx2", "3d_7"),
        ("r8g8b8a8_srgb_array_7_mip.ktx2", "array_7_mip"),
    ];
    for (file, name) in cases {
        let decoded = open(file);
        assert_eq!(
            decoded.format,
            if file.ends_with('2') { "KTX2" } else { "KTX" }
        );
        let (got, want) = (still(decoded), reference(name));
        assert_eq!((got.w, got.h), (want.w, want.h), "{file}");
        assert_eq!(got.px, want.px, "{file}");
        assert_eq!(got.opaque, want.opaque, "{file}");
    }
}

#[test]
fn only_the_largest_mipmap_is_shown_wherever_the_file_keeps_it() {
    // 这两个文件的七级 mipmap 各是一种颜色（红、橙、黄、绿、蓝、青、品红）；KTX2 把小的级放在文件前面，
    // 红色的第 0 级在最后：按级别索引找，才找得到
    for file in [
        "r8g8b8a8_srgb_mip.ktx2",
        "r8g8b8_srgb_mip.ktx",
        "r8g8b8_srgb_mip.ktx2",
    ] {
        let bitmap = picture(file);
        assert_eq!((bitmap.w, bitmap.h), (64, 64), "{file}");
        assert!(bitmap.px.iter().all(|&p| p == 0xFFFF_0000), "{file}");
    }
}

#[test]
fn volumes_arrays_and_zstd_say_what_they_are() {
    let note = |file: &str| open(file).note;
    assert_eq!(
        note("r8g8b8a8_srgb_3d_7.ktx2").as_deref(),
        Some("三维纹理，只显示第一层")
    );
    assert_eq!(
        note("r8g8b8a8_srgb_array_7_mip.ktx2").as_deref(),
        Some("纹理数组，只显示第一张")
    );
    assert_eq!(note("unicode_zstd.ktx2"), None);
    assert_eq!(note("orient_up_metadata.ktx"), None);
}

#[test]
fn a_file_goes_through_the_normal_entry_point_too() {
    let path = fixtures().join("orient_up_metadata.ktx2");
    let decoded = codec::load(&path).unwrap();
    assert_eq!(decoded.format, "KTX2");
    assert_eq!(still(decoded).px, reference("orient").px);
}

// ───────────────────────────── 压缩的 ─────────────────────────────

#[test]
fn etc_files_are_the_toddler_in_every_variant() {
    // 同一张照片的七种写法。sRGB 的与线性的只差一个枚举，块是同一批，画面要一模一样
    for (linear, srgb) in [
        ("etc2_rgb.ktx", "etc2_srgb.ktx"),
        ("etc2_rgba1.ktx", "etc2_srgba1.ktx"),
        ("etc2_rgba8.ktx", "etc2_srgba8.ktx"),
    ] {
        let (a, b) = (picture(linear), picture(srgb));
        assert_eq!((a.w, a.h), (128, 128), "{linear}");
        assert_eq!(a.px, b.px, "{linear} 与 {srgb}");
        assert_eq!(a.opaque, b.opaque);
    }
    // ETC1 与 ETC2 的 RGB 是两个编码器做的，各有各的误差，但还是同一张照片
    let (etc1, etc2) = (picture("etc1.ktx"), picture("etc2_rgb.ktx"));
    assert!(etc1.opaque && etc2.opaque);
    let similarity = psnr(&etc1, &etc2);
    assert!(
        similarity > 30.0,
        "ETC1 与 ETC2 差得太多：{similarity:.1} dB"
    );
    assert_ne!(etc1.px, etc2.px);
    // 带 1 位透明度的：四个角是圆外面，全透明；圆心不透明
    let punch = picture("etc2_rgba1.ktx");
    assert!(!punch.opaque);
    assert_eq!(punch.px[0], 0);
    assert_eq!(punch.px[127], 0);
    assert_eq!(punch.px[127 * 128], 0);
    assert_eq!(punch.px[127 * 128 + 127], 0);
    assert_eq!(punch.px[64 * 128 + 64] >> 24, 255);
    // 带 8 位透明度的：边缘渐变（既有半透明的，也有全透明与不透明的），圆心不透明
    let soft = picture("etc2_rgba8.ktx");
    let alphas: Vec<u32> = soft.px.iter().map(|p| p >> 24).collect();
    assert_eq!(alphas[64 * 128 + 64], 255);
    assert!(alphas.contains(&0) && alphas.iter().any(|&a| a > 0 && a < 255));
    // 圆心的颜色与不带透明度的那张差不多
    let center = |bitmap: &Bitmap| rgb(bitmap, 64, 64).map(i32::from);
    let (a, b) = (center(&soft), center(&etc2));
    assert!((0..3).all(|c| (a[c] - b[c]).abs() < 24), "{a:?} 与 {b:?}");
}

#[test]
fn ktx2_files_in_astc_and_etc2_are_the_same_red_as_the_plain_one() {
    // ASTC 能把纯红存得一丝不差；ETC2 的那个是 `ktx transcode` 从 ETC1S 转出来的，转换有损，红色差几级
    let red = reference("r8g8b8a8_srgb_mip");
    let astc = open("r8g8b8a8_srgb_mip_astc.ktx2");
    assert_eq!(astc.note, None);
    assert_eq!(still(astc).px, red.px);

    let etc2 = open("r8g8b8a8_srgb_mip_etc2.ktx2");
    assert_eq!(etc2.note, None);
    let bitmap = still(etc2);
    assert_eq!((bitmap.w, bitmap.h), (64, 64));
    let [r, g, b] = rgb(&bitmap, 32, 32);
    assert!(r >= 250 && g <= 4 && b <= 4, "{r} {g} {b}");
    assert!(bitmap.px.iter().all(|&p| p == bitmap.px[0]));
}

#[test]
fn eac_test_patterns_have_the_patches_they_are_made_of() {
    // 64×32 的测试图案：16×8 一块的格子，左边两列是平的（灰、白、黑），右边两列是条纹。
    // 无符号的从上到下是：灰、(白 黑)、灰、(黑 白)；有符号的是同一组错开一行：(白 黑)、灰、(黑 白)、灰。
    // 有符号的灰是 0，白是 +1，黑是 −1，都摆在 0 到 255 上：灰在 128 左右，白与黑在两端
    let at = |bitmap: &Bitmap, row: usize, col: usize| rgb(bitmap, 8 + 16 * col, 4 + 8 * row)[0];
    let gray = |v: u8| (116..=140).contains(&v);
    let white = |v: u8| v >= 240;
    let black = |v: u8| v <= 15;
    let unsigned = picture("eac_r11.ktx");
    assert_eq!((unsigned.w, unsigned.h), (64, 32));
    assert!(gray(at(&unsigned, 0, 0)) && gray(at(&unsigned, 0, 1)));
    assert!(white(at(&unsigned, 1, 0)) && black(at(&unsigned, 1, 1)));
    assert!(gray(at(&unsigned, 2, 0)) && gray(at(&unsigned, 2, 1)));
    assert!(black(at(&unsigned, 3, 0)) && white(at(&unsigned, 3, 1)));
    let signed = picture("eac_r11_signed.ktx");
    assert!(white(at(&signed, 0, 0)) && black(at(&signed, 0, 1)));
    assert!(gray(at(&signed, 1, 0)) && gray(at(&signed, 1, 1)));
    assert!(black(at(&signed, 2, 0)) && white(at(&signed, 2, 1)));
    assert!(gray(at(&signed, 3, 0)) && gray(at(&signed, 3, 1)));
    // 单通道的是灰度
    for bitmap in [&unsigned, &signed] {
        assert!(bitmap
            .px
            .iter()
            .all(|&p| p >> 16 & 0xFF == p >> 8 & 0xFF && p >> 8 & 0xFF == p & 0xFF));
    }
}

#[test]
fn the_two_channel_eac_files_are_the_one_channel_ones_plus_a_normal_map() {
    for (one, two) in [
        ("eac_r11.ktx", "eac_rg11.ktx"),
        ("eac_r11_signed.ktx", "eac_rg11_signed.ktx"),
    ] {
        let (gray, pair) = (picture(one), picture(two));
        assert_eq!((pair.w, pair.h), (gray.w, gray.h));
        // 红色通道就是单通道文件里的那张图（两个文件的第一块是同一批数据）
        for (i, (g, p)) in gray.px.iter().zip(&pair.px).enumerate() {
            assert_eq!(g >> 16 & 0xFF, p >> 16 & 0xFF, "{two} 的第 {i} 个像素");
        }
    }
    // 法线贴图：红绿都在中间附近的格子，法线朝上，蓝色（z）接近满值；
    // 红绿都在一端的格子（+1、+1 或 −1、−1），长度已经超过 1，z 只能是 0，摆在中间（128）
    let pair = picture("eac_rg11.ktx");
    let [r, g, b] = rgb(&pair, 8, 4);
    assert!(
        (116..=140).contains(&r) && (100..=140).contains(&g) && b >= 240,
        "{r} {g} {b}"
    );
    let [r, g, b] = rgb(&pair, 8, 12);
    assert!(
        r >= 240 && g >= 200 && (120..=136).contains(&b),
        "{r} {g} {b}"
    );
    let [r, g, b] = rgb(&pair, 24, 12);
    assert!(
        r <= 15 && g <= 15 && (120..=136).contains(&b),
        "{r} {g} {b}"
    );
}

// ───────────────────────────── ASTC：ARM 的参考解码器 ─────────────────────────────

/// ASTC 的 14 种块大小，顺序与两种枚举一致。
const ASTC_BLOCKS: [(u32, u32); 14] = [
    (4, 4),
    (5, 4),
    (5, 5),
    (6, 5),
    (6, 6),
    (8, 5),
    (8, 6),
    (8, 8),
    (10, 5),
    (10, 6),
    (10, 8),
    (10, 10),
    (12, 10),
    (12, 12),
];

#[test]
fn astc_made_by_the_reference_encoder_looks_like_the_reference_decoders_picture() {
    for (n, (bw, bh)) in ASTC_BLOCKS.into_iter().enumerate() {
        let n = n as u32;
        let astc = read(&format!("astc/footprint_{bw}x{bh}.astc"));
        // .astc 文件：魔数 0x5CA1AB13（小端），块大小，三维的块深（1），图的宽高各三个字节，共 16 字节的头
        assert_eq!(astc[..4], [0x13, 0xAB, 0xA1, 0x5C]);
        assert_eq!((astc[4], astc[5], astc[6]), (bw as u8, bh as u8, 1));
        assert_eq!((astc[7], astc[10]), (32, 32));
        let blocks = &astc[16..];
        let reference_bmp = read(&format!("astc/footprint_{bw}x{bh}.bmp"));
        let want = still(codec::load_bytes(&reference_bmp, "reference.bmp").unwrap());
        assert_eq!((want.w, want.h), (32, 32));

        // 两种容器、线性与 sRGB 两种枚举：四个文件，解出来要一样，也要与参考位图差不过 1 级
        // （参考解码器与这个库的取整方式略有不同）。参考位图是 BMP，行从下往上存，
        // 编码器吃的是没翻过来的行，所以拿它比的时候要上下颠倒（astc-decode 自己的测试也是这样比的）
        let files = [
            Ktx2::new(157 + 2 * n, 32, 32).build(blocks),
            Ktx2::new(158 + 2 * n, 32, 32).build(blocks),
            Ktx1::compressed(0x93B0 + n, 32, 32).build(blocks),
            Ktx1::compressed(0x93D0 + n, 32, 32).build(blocks),
        ];
        let pictures: Vec<Bitmap> = files
            .iter()
            .map(|file| still(decode(file).unwrap()))
            .collect();
        // 原样的 .astc 文件（头里写着块大小与图像尺寸）：与装进容器的块解出来一样
        let loose = decode(&astc).unwrap();
        assert_eq!((loose.format, &loose.note), ("ASTC", &None));
        assert_eq!(still(loose).px, pictures[0].px, "{bw}×{bh} 的 .astc");
        for got in &pictures {
            assert_eq!(got.px, pictures[0].px, "{bw}×{bh}");
            for (i, a) in got.px.iter().enumerate() {
                let b = want.px[(31 - i / 32) * 32 + i % 32];
                for shift in [0, 8, 16, 24] {
                    let (a, b) = (i32::from((a >> shift) as u8), i32::from((b >> shift) as u8));
                    assert!(
                        (a - b).abs() <= 1,
                        "{bw}×{bh} 第 {i} 个像素的通道 {shift}：{a} 与 {b}"
                    );
                }
            }
        }
    }
}

// ───────────────────────────── PKM：Khronos 样本里的 ETC 块 ─────────────────────────────

/// KTX1 文件里第一级的块（在 64 字节的头、键值对与 4 字节的 imageSize 之后），以及图的宽高。
fn ktx1_blocks(name: &str) -> (Vec<u8>, (u16, u16)) {
    let file = read(name);
    let word = |at: usize| u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
    let start = 64 + word(60) as usize + 4;
    let size = word(start - 4) as usize;
    (
        file[start..start + size].to_vec(),
        (word(36) as u16, word(40) as u16),
    )
}

#[test]
fn pkm_files_made_of_the_etc_blocks_of_the_khronos_samples_show_what_those_samples_show() {
    // 每个 ETC1、ETC2、EAC 样本的块，配上 PKM 的头（格式编号见 etcpack 源码里的表）：
    // 画面与 KTX 版本一模一样，补齐的边上没有图的那几行几列被裁掉
    let cases = [
        ("etc1", 0),
        ("etc2_rgb", 1),
        ("etc2_srgb", 9),
        ("etc2_rgba8", 3),
        ("etc2_srgba8", 10),
        ("etc2_rgba1", 4),
        ("etc2_srgba1", 11),
        ("eac_r11", 5),
        ("eac_rg11", 6),
        ("eac_r11_signed", 7),
        ("eac_rg11_signed", 8),
    ];
    for (name, kind) in cases {
        let ktx = format!("{name}.ktx");
        let (blocks, (w, h)) = ktx1_blocks(&ktx);
        let want = picture(&ktx);
        assert_eq!((want.w, want.h), (w.into(), h.into()), "{name}");

        let pkm = pkm_file(b"20", kind, (w, h), (w, h), &blocks);
        let got = open_as(&pkm, "PKM", name);
        assert_eq!(got.px, want.px, "{name}");

        // 真实的宽高比补齐后的小一点点
        let (cut_w, cut_h) = (w - 3, h - 2);
        let cut_pkm = pkm_file(b"20", kind, (w, h), (cut_w, cut_h), &blocks);
        let cut = open_as(&cut_pkm, "PKM", name);
        assert_eq!((cut.w, cut.h), (cut_w.into(), cut_h.into()), "{name}");
        for y in 0..cut.h {
            assert_eq!(
                cut.px[y * cut.w..(y + 1) * cut.w],
                want.px[y * want.w..y * want.w + cut.w],
                "{name} 第 {y} 行"
            );
        }
    }
    // ETC1 的老版本头（版本 10，只有 ETC1）也一样
    let (blocks, (w, h)) = ktx1_blocks("etc1.ktx");
    let old = pkm_file(b"10", 0, (w, h), (w, h), &blocks);
    assert_eq!(
        open_as(&old, "PKM", "etc1 的 10 版").px,
        picture("etc1.ktx").px
    );
}

#[test]
fn the_loose_files_in_the_fixtures_show_what_their_ktx_twins_show() {
    // red.astc 与 etc1.pkm 是放在磁盘上的两个单文件（冒烟测试拿它们当真文件用）：块取自 Khronos 的
    // r8g8b8a8_srgb_mip_astc.ktx2 的第一级与 etc1.ktx，配上 .astc 与 PKM 1.0 的头（各十六个字节）
    for (loose, format, twin) in [
        ("red.astc", "ASTC", "r8g8b8a8_srgb_mip_astc.ktx2"),
        ("etc1.pkm", "PKM", "etc1.ktx"),
    ] {
        let got = open_as(&read(loose), format, loose);
        assert_eq!(got.px, picture(twin).px, "{loose}");
    }
}

/// 解码内存里的数据，要求是静态图、格式名与说明都对。
fn open_as(data: &[u8], format: &str, what: &str) -> Bitmap {
    let decoded = decode(data).unwrap_or_else(|e| panic!("{what} 应当打得开：{e:?}"));
    assert_eq!((decoded.format, &decoded.note), (format, &None), "{what}");
    still(decoded)
}

// ───────────────────────────── 拒绝 ─────────────────────────────

#[test]
fn the_basislz_sample_shows_the_flat_red_its_encoder_stored() {
    // Khronos 的 BasisLZ（ETC1S）样本：第一级是 64×64 的纯红。ETC1S 是有损的，255 量化成了 253，
    // Basis Universal 2.10 自己的转码器转出来也是 (253, 0, 0)，透明度 255（`reference-blze.png` 就是它的输出）
    let decoded = open("r8g8b8a8_srgb_mip_blze.ktx2");
    assert_eq!((decoded.format, &decoded.note), ("KTX2", &None));
    let bitmap = still(decoded);
    assert_eq!((bitmap.w, bitmap.h), (64, 64));
    assert!(bitmap.opaque);
    assert!(bitmap.px.iter().all(|&p| p == 0xFFFD_0000));
    assert_eq!(bitmap.px, reference("blze").px);
}

#[test]
fn files_that_cannot_be_shown_are_refused_with_the_reason() {
    // 数据比图需要的短：Khronos 的“不合规”样本之一，不能画出东西来
    let why = refused("invalid_zstd_level0_padding.ktx2");
    assert!(why.contains("短"), "{why}");
}
