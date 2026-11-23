//! 各格式的解码测试，样本在 `tests/fixtures/`。
//!
//! 除特别说明外，样本都是同一张 16x8 的四象限图：左上红、右上蓝、左下绿、右下白；
//! 带 alpha 的版本里左下绿色 alpha=128、右下白色 alpha=0。

use pikna_raster::Bitmap;

use super::{decode, Decoded};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/fixtures/", $name)) as &[u8]
    };
}

pub(super) const RED: u32 = 0xFFFF0000;
pub(super) const BLUE: u32 = 0xFF0000FF;
pub(super) const GREEN: u32 = 0xFF00FF00;
pub(super) const WHITE: u32 = 0xFFFFFFFF;
#[cfg(any(feature = "legacy", feature = "tiff"))]
const BLACK: u32 = 0xFF000000;
/// 左下绿色、alpha=128（预乘后）。
const HALF_GREEN: u32 = 0x80008000;

pub(super) fn still(d: Decoded) -> Bitmap {
    assert_eq!(d.frames.len(), 1, "应为静态图像");
    d.frames.into_iter().next().unwrap().bmp
}

fn decode_still(data: &[u8]) -> Bitmap {
    still(decode(data).unwrap_or_else(|e| panic!("解码失败: {e:?}")))
}

/// 四个象限中心点的像素：左上、右上、左下、右下。
fn quads(b: &Bitmap) -> [u32; 4] {
    assert_eq!((b.w, b.h), (16, 8));
    let at = |x: usize, y: usize| b.px[y * b.w + x];
    [at(2, 1), at(13, 1), at(2, 6), at(13, 6)]
}

pub(super) fn near(a: u32, b: u32, tol: u32) -> bool {
    (0..4).all(|i| {
        let s = i * 8;
        ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF) <= tol
    })
}

pub(super) fn assert_quads(b: &Bitmap, expect: [u32; 4], tol: u32) {
    let got = quads(b);
    for (i, (g, e)) in got.iter().zip(expect).enumerate() {
        assert!(
            near(*g, e, tol),
            "象限 {i}: 得到 {g:#010X}，期望 {e:#010X}（容差 {tol}）"
        );
    }
}

pub(super) const OPAQUE: [u32; 4] = [RED, BLUE, GREEN, WHITE];
pub(super) const WITH_ALPHA: [u32; 4] = [RED, BLUE, HALF_GREEN, 0];

#[cfg(any(feature = "legacy", feature = "tiff", feature = "jxl"))]
fn is_gray(p: u32) -> bool {
    (p >> 16 & 0xFF) == (p >> 8 & 0xFF) && (p >> 8 & 0xFF) == (p & 0xFF)
}

#[test]
fn png_indexed_palette() {
    // IM 把只有 4 种颜色的图写成了 2 位调色板 PNG
    assert_quads(&decode_still(fixture!("quad.png")), OPAQUE, 0);
    let b = decode_still(fixture!("quad-a.png"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

// ---------- GIF ----------

#[test]
#[cfg(feature = "gif")]
fn gif_still() {
    assert_quads(&decode_still(fixture!("still.gif")), OPAQUE, 0);
}

#[test]
#[cfg(feature = "gif")]
fn gif_animation_frames_and_delays() {
    let d = decode(fixture!("anim.gif")).unwrap();
    assert_eq!(d.format, "GIF");
    assert_eq!(d.frames.len(), 3);
    let ms: Vec<u128> = d.frames.iter().map(|f| f.delay.as_millis()).collect();
    // 10 cs、20 cs、0（按浏览器惯例视为 100 ms）
    assert_eq!(ms, vec![100, 200, 100]);
    let colors = [RED, GREEN, BLUE];
    for (f, c) in d.frames.iter().zip(colors) {
        assert_eq!((f.bmp.w, f.bmp.h), (8, 8));
        assert!(
            f.bmp.px.iter().all(|&p| near(p, c, 0)),
            "颜色应为 {c:#010X}"
        );
    }
}

#[test]
#[cfg(feature = "gif")]
fn gif_truncated_keeps_decoded_frames() {
    let full = fixture!("anim.gif");
    // 截掉最后一帧的一部分（保留文件头与前两帧）
    for cut in [full.len() - 12, full.len() - 30] {
        match decode(&full[..cut]) {
            Ok(d) => assert!(!d.frames.is_empty() && d.frames.len() <= 3),
            Err(_) => panic!("截断后应保留已解出的帧（cut={cut}）"),
        }
    }
    assert!(decode(&full[..10]).is_err());
}

// ---------- WebP ----------

#[test]
#[cfg(feature = "webp")]
fn webp_lossless_with_alpha() {
    let b = decode_still(fixture!("lossless-alpha.webp"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
#[cfg(feature = "webp")]
fn webp_lossy() {
    let b = decode_still(fixture!("lossy.webp"));
    assert!(b.opaque);
    assert_quads(&b, OPAQUE, 24);
}

#[test]
#[cfg(feature = "webp")]
fn webp_animation() {
    let d = decode(fixture!("anim.webp")).unwrap();
    assert_eq!(d.frames.len(), 3);
    let ms: Vec<u128> = d.frames.iter().map(|f| f.delay.as_millis()).collect();
    assert_eq!(ms, vec![100, 200, 300]);
    for (f, c) in d.frames.iter().zip([RED, GREEN, BLUE]) {
        assert!(
            near(f.bmp.px[0], c, 24),
            "{:#010X} vs {c:#010X}",
            f.bmp.px[0]
        );
    }
}

// ---------- 传统格式 ----------

#[test]
#[cfg(feature = "legacy")]
fn bmp_24bit_and_palette() {
    assert_quads(&decode_still(fixture!("24bit.bmp")), OPAQUE, 0);
    assert_quads(&decode_still(fixture!("8bit.bmp")), OPAQUE, 0);
}

#[test]
#[cfg(feature = "legacy")]
fn bmp_32bit_keeps_alpha() {
    let b = decode_still(fixture!("32bit-alpha.bmp"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
#[cfg(feature = "legacy")]
fn ico_prefers_the_largest_entry() {
    let b = decode_still(fixture!("multi.ico"));
    assert_eq!((b.w, b.h), (32, 32), "应取分辨率最大的图标");
}

#[test]
#[cfg(feature = "legacy")]
fn tga_raw_and_rle() {
    // TGA 没有文件头，靠扩展名识别，所以走 decode_hint
    for data in [fixture!("raw.tga"), fixture!("rle.tga")] {
        let d = super::decode_hint(data, Some("tga")).unwrap();
        assert_eq!(d.format, "TGA");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "legacy")]
fn qoi_with_alpha() {
    let b = decode_still(fixture!("alpha.qoi"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
#[cfg(feature = "legacy")]
fn pnm_color_gray_and_bilevel() {
    assert_quads(&decode_still(fixture!("p6.ppm")), OPAQUE, 0);
    let g = decode_still(fixture!("p5.pgm"));
    assert!(quads(&g).iter().all(|&p| is_gray(p)));
    assert_eq!(quads(&g)[3], WHITE);
    // 位图里 1 表示黑：白色象限必须解成白色
    let bw = decode_still(fixture!("p4.pbm"));
    assert_eq!(quads(&bw)[3], WHITE);
    assert_eq!(quads(&bw)[0], BLACK);
}

// ---------- TIFF ----------

#[test]
#[cfg(feature = "tiff")]
fn tiff_lzw_and_deflate() {
    assert_quads(&decode_still(fixture!("lzw.tif")), OPAQUE, 0);
    assert_quads(&decode_still(fixture!("deflate.tif")), OPAQUE, 0);
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_jpeg_compressed() {
    assert_quads(&decode_still(fixture!("jpeg.tif")), OPAQUE, 24);
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_gray_depths_and_bilevel() {
    for data in [fixture!("gray8.tif"), fixture!("gray16.tif")] {
        let g = decode_still(data);
        assert!(quads(&g).iter().all(|&p| is_gray(p)));
        assert_eq!(quads(&g)[3], WHITE);
    }
    // CCITT Group 4 压缩的 1 位图
    let bw = decode_still(fixture!("bilevel-g4.tif"));
    assert_eq!(quads(&bw)[3], WHITE);
    assert_eq!(quads(&bw)[0], BLACK);
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_cmyk() {
    assert_quads(&decode_still(fixture!("cmyk.tif")), OPAQUE, 3);
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_alpha() {
    let b = decode_still(fixture!("alpha.tif"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

// ---------- JPEG XL ----------

#[test]
#[cfg(feature = "jxl")]
fn jxl_lossless_with_alpha() {
    let b = decode_still(fixture!("lossless-alpha.jxl"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 2);
}

#[test]
#[cfg(feature = "jxl")]
fn jxl_lossy_matches_libjxl_and_gray_stays_gray() {
    // 小图上有损编码的颜色误差很大，所以不拿"理想的红绿蓝"比，
    // 而是拿 libjxl（ImageMagick 的 JXL 解码）读出的值比：证明我们与参考解码器一致
    let libjxl = [0xFFFF1500, 0xFF0A00FF, 0xFF36FD00, 0xFFF7FFFF];
    assert_quads(&decode_still(fixture!("lossy.jxl")), libjxl, 3);
    let g = decode_still(fixture!("gray.jxl"));
    assert!(quads(&g).iter().all(|&p| is_gray(p)));
    assert_eq!(quads(&g)[3], WHITE);
}

/// 把裸码流包进 JPEG XL 容器，前后各塞一个 brotli 压缩的元数据盒子与一个 JPEG 重建盒子（内容是乱码）。
/// pikna 用的 jxl-oxide 副本不读这些盒子（见 `vendor/jxl-oxide/src/aux_box.rs`），
/// 图像却必须照样解得出来，而且与裸码流的结果一模一样。
#[test]
#[cfg(feature = "jxl")]
fn jxl_container_with_unreadable_metadata_boxes_still_decodes() {
    fn boxed(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut b = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(kind);
        b.extend(payload);
        b
    }
    let codestream = fixture!("lossy.jxl");
    let mut file = Vec::new();
    file.extend(boxed(b"JXL ", &[0x0D, 0x0A, 0x87, 0x0A]));
    file.extend(boxed(b"ftyp", b"jxl \0\0\0\0jxl "));
    // `brob` 的负载以真正的盒子类型开头，其后应是 brotli 数据
    file.extend(boxed(b"brob", b"Exif\x01\x02\x03\x04 not really brotli"));
    file.extend(boxed(b"jbrd", b"junk"));
    file.extend(boxed(b"jxlc", codestream));
    file.extend(boxed(b"brob", b"xml \xff\xff\xff\xff"));

    let bare = decode_still(codestream);
    let wrapped = decode_still(&file);
    assert_eq!(wrapped.px, bare.px);
}

// ---------- 色彩管理 ----------

/// 同一张图——四个象限是不饱和的颜色——标着 Display P3、存成各种格式；
/// `srgb-tagged.png` 是同样的颜色标着 sRGB。
const AS_STORED: [u32; 4] = [0xFFC86432, 0xFF1E78DC, 0xFF5AA05A, 0xFFDCBEA0];
/// 换成 sRGB 之后应有的颜色，黄金值来自 LittleCMS（相对色度、无黑点补偿）：
/// (200,100,50)→(215,93,31)，(30,120,220)→(0,122,227)，(90,160,90)→(61,162,81)，(220,190,160)→(226,189,156)。
const AS_SRGB: [u32; 4] = [0xFFD75D1F, 0xFF007AE3, 0xFF3DA251, 0xFFE2BD9C];

#[test]
fn display_p3_images_are_converted_to_srgb_when_loaded() {
    let cases: &[(&[u8], &str, u32)] = &[
        (fixture!("p3.png"), "p3.png", 1),
        // JPEG 有损，平色块上的误差也有几级
        (fixture!("p3.jpg"), "p3.jpg", 3),
        #[cfg(feature = "tiff")]
        (fixture!("p3.tif"), "p3.tif", 1),
        #[cfg(feature = "webp")]
        (fixture!("p3.webp"), "p3.webp", 1),
    ];
    for &(data, name, tolerance) in cases {
        let d = super::load_bytes(data, name).unwrap();
        assert!(d.meta.icc.is_none(), "{name}: 换算之后不该再带那份配置文件");
        assert!(
            d.meta.converted_from.is_some(),
            "{name}: 要记下原来的配置文件，详细信息里才说得清换算过"
        );
        assert_quads(&still(d), AS_SRGB, tolerance);
    }
    // 记下的是配置文件自己的名字（这张 PNG 里嵌的是 DisplayP3-v4）
    let png = super::load_bytes(fixture!("p3.png"), "p3.png").unwrap();
    assert_eq!(png.meta.converted_from.as_deref(), Some("sP3"));
}

#[test]
fn the_decoders_themselves_leave_colors_alone() {
    // 对照：只用内置解码器时，像素是文件里原样的数值，配置文件也还在——换算是 `load` 的事
    let d = decode(fixture!("p3.png")).unwrap();
    assert_eq!(d.meta.icc.as_deref().map(<[u8]>::len), Some(480));
    assert_eq!(d.meta.converted_from, None);
    assert_quads(&still(d), AS_STORED, 0);
}

#[test]
fn srgb_tagged_images_are_not_touched() {
    let d = super::load_bytes(fixture!("srgb-tagged.png"), "srgb-tagged.png").unwrap();
    assert!(
        d.meta.icc.is_some(),
        "sRGB 的配置文件照旧带着，存出去时还写进去"
    );
    assert_eq!(d.meta.converted_from, None, "没换算过，也就没有“原来的”");
    assert_quads(&still(d), AS_STORED, 0);
}

#[test]
fn translucent_p3_pixels_keep_their_alpha_and_stay_premultiplied() {
    let b = still(super::load_bytes(fixture!("p3-a.png"), "p3-a.png").unwrap());
    // 左下 (90,160,90) α=128 → 换成 (61,162,81) 再预乘；右下全透明；预乘与反预乘来回各有舍入，容差给 2
    assert_quads(&b, [AS_SRGB[0], AS_SRGB[1], 0x801F5129, 0], 2);
}

// ---------- 通用 ----------

#[test]
fn truncated_files_fail_instead_of_panicking() {
    let samples: &[&[u8]] = &[
        fixture!("quad.png"),
        fixture!("gradient.jpg"),
        #[cfg(feature = "gif")]
        fixture!("still.gif"),
        #[cfg(feature = "webp")]
        fixture!("lossy.webp"),
        #[cfg(feature = "legacy")]
        fixture!("24bit.bmp"),
        #[cfg(feature = "legacy")]
        fixture!("alpha.qoi"),
        #[cfg(feature = "tiff")]
        fixture!("lzw.tif"),
        #[cfg(feature = "tiff")]
        fixture!("jpeg.tif"),
        #[cfg(feature = "jxl")]
        fixture!("lossy.jxl"),
    ];
    for data in samples {
        // 任意位置截断都不应 panic（更全面的坏数据测试见 fuzz_tests）
        for cut in (0..data.len()).step_by(7).chain([data.len() - 1]) {
            let _ = decode(&data[..cut]);
        }
    }
}

// ---------- 动画画布上限 ----------

/// 解码应当在文件头就拒绝，并说明是画布太大。
#[cfg(any(feature = "gif", feature = "webp"))]
fn assert_canvas_refused(data: &[u8]) {
    match decode(data) {
        Err(super::Error::Failed(why)) => {
            assert!(why.contains("画布") && why.contains("过大"), "{why}");
        }
        Err(other) => panic!("应因画布过大而拒绝，实际：{other:?}"),
        Ok(_) => panic!("画布过大的动画不该解得出来"),
    }
}

#[cfg(feature = "gif")]
#[test]
fn a_gif_claiming_a_huge_canvas_is_refused_up_front() {
    let mut data = fixture!("anim.gif").to_vec();
    // 逻辑屏幕描述符：宽、高各 2 字节（小端）。16384×16384 过得了通用的尺寸校验，却不是动画该有的大小
    data[6..8].copy_from_slice(&16384u16.to_le_bytes());
    data[8..10].copy_from_slice(&16384u16.to_le_bytes());
    assert_canvas_refused(&data);
}

#[cfg(feature = "webp")]
#[test]
fn a_webp_animation_claiming_a_huge_canvas_is_refused_up_front() {
    let mut data = fixture!("anim.webp").to_vec();
    // VP8X 里的画布宽（减 1，3 字节小端，偏移 24 起）改成 800 多万：几百字节的文件就能这么声称
    data[24..27].copy_from_slice(&[0xFF, 0xFF, 0x7F]);
    assert_canvas_refused(&data);
}
