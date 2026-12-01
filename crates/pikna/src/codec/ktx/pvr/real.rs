//! PVR 的真实文件：cocos2d-x 的测试资源与 PowerVR SDK 的示例资源（`tests/fixtures/ktx/pvr/`，来历见 `LICENSE-PVR-samples.txt`）。
//!
//! 没压缩的文件拿另一段独立的代码（几行 Python 切字节）得到的像素比；PVRTC 的文件拿另一个独立的 PVRTC 解码器
//! （Python 的 `texture2ddecoder`）解出的 `reference-*.png` 比，要一模一样；ASTC 的文件比它们的“双胞胎”
//! （同一张图的另一种写法）。
//!
//! 设计软件里“朝上”的图（`text-fri.pvr`）用肉眼验过：不处理朝向就是倒着的“Fri”。

use std::path::{Path, PathBuf};

use pikna_raster::Bitmap;

use super::*;
use crate::codec::fixture_tests::still;
use crate::codec::{self, png};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ktx/pvr")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join(name)).unwrap_or_else(|e| panic!("读不了 {name}：{e}"))
}

fn open(name: &str) -> Decoded {
    let data = read(name);
    let decoded = if is_ccz(&data) {
        decode_ccz(&data)
    } else {
        decode(&data)
    };
    decoded.unwrap_or_else(|e| panic!("{name} 应当打得开：{e:?}"))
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

/// PVR 3 文件里的数据：跳过头与元数据。
fn body(data: &[u8]) -> &[u8] {
    &data[HEADER + le32(data, 48).unwrap() as usize..]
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

fn channel(pixel: u32, shift: u32) -> i32 {
    (pixel >> shift & 0xFF) as i32
}

// ───────────────────────────── PVRTC ─────────────────────────────

#[test]
fn pvrtc_files_match_an_independent_decoder_exactly() {
    // 文件、参考图。PVR 3 与旧版的、两种位率的、带与不带透明度的、小到要补齐的（2×2 补成 8×8 再裁）都在里面；
    // rocks.pvr 的元数据说“朝上”，参考图是翻过来的。参考图的独立解码器，与 PowerVR SDK 自己的 PVRTDecompress.cpp
    // 编译出来的解码器，在这几个文件上逐字节一致
    let cases = [
        ("test_image_pvrtc4bpp_v3.pvr", "pvrtc4bpp"),
        ("test_image_pvrtc2bpp_v3.pvr", "pvrtc2bpp"),
        ("test_image_pvrtc4bpp.pvr", "test_image_pvrtc4bpp"),
        ("test_image_pvrtc2bpp.pvr", "test_image_pvrtc2bpp"),
        // 旧版的头里没写“有透明度”，而且表面数是 0
        ("test_image.pvr", "test_image"),
        ("rocks.pvr", "rocks"),
        ("roughness_2x2.pvr", "roughness_2x2"),
    ];
    for (file, name) in cases {
        let decoded = open(file);
        assert_eq!(decoded.format, "PVR", "{file}");
        assert_eq!(decoded.note, None, "{file}");
        let (got, want) = (still(decoded), reference(name));
        assert_eq!((got.w, got.h), (want.w, want.h), "{file}");
        assert_eq!(got.px, want.px, "{file}");
        assert_eq!(got.opaque, want.opaque, "{file}");
    }
}

#[test]
fn only_the_first_mipmap_level_is_shown() {
    // 这两个文件还跟着缩小的各级：256×256 的 PVRTC 只有一级，ASTC 的有九级
    for file in ["rocks.pvr", "rocks_astc.pvr", "test_image_rgba4444_v3.pvr"] {
        let bitmap = picture(file);
        let side = if file.starts_with("rocks") { 256 } else { 128 };
        assert_eq!((bitmap.w, bitmap.h), (side, side), "{file}");
    }
}

#[test]
fn pvrtc_without_alpha_in_the_format_is_opaque_whatever_the_words_say() {
    // 把带透明度的 4 位 PVRTC 的格式编号 3 改成不带透明度的 2：同样的数据，颜色相同，透明度一律不透明
    let name = "test_image_pvrtc4bpp_v3.pvr";
    let with_alpha = picture(name);
    assert!(!with_alpha.opaque);
    let mut data = read(name);
    assert_eq!(le64(&data, 8), Some(3));
    data[8..16].copy_from_slice(&2u64.to_le_bytes());
    let without = still(decode(&data).unwrap());
    assert!(without.opaque);
    let mut seen = 0;
    for (&a, &b) in with_alpha.px.iter().zip(&without.px) {
        assert_eq!(b >> 24, 0xFF);
        if a >> 24 == 0xFF {
            assert_eq!(a, b);
            seen += 1;
        } else {
            // 乘过透明度的颜色只会比不乘的暗
            for shift in [0, 8, 16] {
                assert!(channel(a, shift) <= channel(b, shift));
            }
        }
    }
    assert!(seen > 1000, "{seen}");
}

#[test]
fn pvrtc2_is_refused_by_name() {
    let why = refused("test_image_pvrtcii2bpp_v3.pvr");
    assert!(why.contains(PVRTC2.tr()), "{why}");
    assert!(why.contains("暂不支持"), "{why}");
}

// ───────────────────────────── 没压缩的 ─────────────────────────────

#[test]
fn plain_layouts_are_the_same_picture_as_the_8888_one() {
    // 同一幅图的 RGBA8888、BGRA8888、RGB565、RGBA4444、RGBA5551 五种写法（后面三种有量化误差：每个通道最多差一格）
    let truth = picture("test_image_rgba8888_v3.pvr");
    assert_eq!((truth.w, truth.h), (128, 128));
    assert!(!truth.opaque);
    assert_eq!(picture("test_image_bgra8888_v3.pvr").px, truth.px);

    // (文件, 每个通道允许的误差)，只比两边都完全不透明的像素：它们的颜色没被透明度改过。
    // 允许的误差是 Python 里按同样的排法展开后量出的最大值（565 差 7，5551 差 9，4444 差 18：转换时不是四舍五入）
    for (file, tolerance) in [
        ("test_image_rgb565.pvr", 9),
        ("test_image_rgba4444_v3.pvr", 18),
        ("test_image_rgba5551_v3.pvr", 9),
    ] {
        let bitmap = picture(file);
        assert_eq!((bitmap.w, bitmap.h), (128, 128), "{file}");
        let mut compared = 0;
        for (&p, &q) in bitmap.px.iter().zip(&truth.px) {
            if p >> 24 != 0xFF || q >> 24 != 0xFF {
                continue;
            }
            compared += 1;
            for shift in [0, 8, 16] {
                let off = (channel(p, shift) - channel(q, shift)).abs();
                assert!(off <= tolerance, "{file}：{off}");
            }
        }
        assert!(compared > 8000, "{file}：只比了 {compared} 个像素");
    }
}

#[test]
fn alpha_and_luminance_layouts_read_the_bytes_they_hold() {
    // A8：每个字节是一个像素的透明度；只有透明度的图当灰度图看（与 DDS 一致），不透明
    let data = read("test_image_a8_v3.pvr");
    let bitmap = picture("test_image_a8_v3.pvr");
    assert!(bitmap.opaque);
    for (&p, &byte) in bitmap.px.iter().zip(body(&data)) {
        assert_eq!(p, 0xFF00_0000 | (u32::from(byte) * 0x0001_0101));
    }
    // AI88：先亮度后透明度；透明度与 RGBA8888 的那幅图一样，不透明的地方亮度就是灰
    let truth = picture("test_image_rgba8888_v3.pvr");
    let data = read("test_image_ai88_v3.pvr");
    let bitmap = picture("test_image_ai88_v3.pvr");
    for ((&p, &q), pair) in bitmap.px.iter().zip(&truth.px).zip(body(&data).chunks(2)) {
        assert_eq!(p >> 24, q >> 24);
        if p >> 24 == 0xFF {
            assert_eq!(p & 0x00FF_FFFF, u32::from(pair[0]) * 0x0001_0101);
        }
    }
}

#[test]
fn the_legacy_rgba8888_file_is_what_it_says() {
    let (got, want) = (picture("fire_rgba8888.pvr"), reference("fire_rgba8888"));
    assert_eq!((got.w, got.h), (32, 32));
    assert_eq!(got.px, want.px);
}

#[test]
fn an_upward_picture_is_turned_over() {
    // 元数据说“朝上”：数据的第一行是画面最下面一行，参考图是翻过来的“Fri”
    let data = read("text-fri.pvr");
    assert_eq!(le64(&data, 8), Some(0x0808_0808_6162_6772));
    let (got, want) = (picture("text-fri.pvr"), reference("text-fri"));
    assert_eq!((got.w, got.h), (32, 16));
    assert_eq!(got.px, want.px);
}

// ───────────────────────────── ASTC ─────────────────────────────

#[test]
fn astc_in_pvr_agrees_with_its_twins() {
    // 色彩查找表：ASTC 的与没压缩的 RGB888 是同一幅图
    let (astc, truth) = (picture("lut_cool_16_astc.pvr"), picture("lut_cool_16.pvr"));
    assert_eq!((astc.w, astc.h), (256, 16));
    assert!(psnr(&astc, &truth) > 45.0);
    // 岩石的贴图：ASTC 的与 PVRTC 的是同一幅图的两种压法（独立的解码器量过 49 分贝）
    let (astc, pvrtc) = (picture("rocks_astc.pvr"), picture("rocks.pvr"));
    assert!(psnr(&astc, &pvrtc) > 40.0);
    // 2×2 的图放在一个 4×4 的块里，只取左上角
    let (astc, pvrtc) = (
        picture("roughness_2x2_astc.pvr"),
        reference("roughness_2x2"),
    );
    assert_eq!((astc.w, astc.h), (2, 2));
    assert_eq!(astc.px, pvrtc.px);
}

// ───────────────────────────── CCZ ─────────────────────────────

#[test]
fn a_cocos2d_ccz_file_holds_a_legacy_pvr() {
    // 里面是旧版头的 64×64 的 RGBA8888；参考图是 Python 的 zlib 解开后直接切字节得到的
    let data = read("nonencryptedAtlas.pvr.ccz");
    assert!(is_ccz(&data));
    assert!(!is_pvr(&data));
    let decoded = decode_ccz(&data).unwrap();
    assert_eq!(decoded.format, "PVR");
    let (got, want) = (still(decoded), reference("nonencryptedAtlas"));
    assert_eq!((got.w, got.h), (64, 64));
    assert_eq!(got.px, want.px);
}

#[test]
fn files_go_through_the_normal_entry_point_too() {
    for (file, want) in [
        ("nonencryptedAtlas.pvr.ccz", "nonencryptedAtlas"),
        ("test_image_pvrtc4bpp_v3.pvr", "pvrtc4bpp"),
        ("text-fri.pvr", "text-fri"),
    ] {
        let decoded = codec::load(&fixtures().join(file)).unwrap();
        assert_eq!(decoded.format, "PVR", "{file}");
        assert_eq!(still(decoded).px, reference(want).px, "{file}");
    }
}

#[test]
fn a_truncated_real_file_is_refused_not_guessed_at() {
    // 只拿只有一级的文件：多级的文件砍掉最后一点，第一级还是完整的，本来就该打得开
    for file in [
        "test_image_pvrtc4bpp_v3.pvr",
        "test_image_pvrtc4bpp.pvr",
        "test_image_rgba8888_v3.pvr",
        "fire_rgba8888.pvr",
    ] {
        let data = read(file);
        for cut in [10, 51, 60, data.len() / 2, data.len() - 1] {
            assert!(decode(&data[..cut]).is_err(), "{file} 在 {cut} 处截断");
        }
    }
    let data = read("nonencryptedAtlas.pvr.ccz");
    for cut in [3, 15, 16, 100, data.len() / 2] {
        assert!(decode_ccz(&data[..cut]).is_err(), "CCZ 在 {cut} 处截断");
    }
}
