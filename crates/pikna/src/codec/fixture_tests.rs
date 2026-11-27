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
#[cfg(any(feature = "legacy", feature = "tiff", feature = "retro"))]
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
    quads_scaled(b, 1)
}

/// 同 [`quads`]，图被放大过 `scale` 倍的（矢量图），点跟着放大。
fn quads_scaled(b: &Bitmap, scale: usize) -> [u32; 4] {
    assert_eq!((b.w, b.h), (16 * scale, 8 * scale));
    let at = |x: usize, y: usize| b.px[(y * scale + scale / 2) * b.w + x * scale + scale / 2];
    [at(2, 1), at(13, 1), at(2, 6), at(13, 6)]
}

pub(super) fn near(a: u32, b: u32, tol: u32) -> bool {
    (0..4).all(|i| {
        let s = i * 8;
        ((a >> s) & 0xFF).abs_diff((b >> s) & 0xFF) <= tol
    })
}

pub(super) fn assert_quads(b: &Bitmap, expect: [u32; 4], tol: u32) {
    check_quads(quads(b), expect, tol);
}

/// 同 [`assert_quads`]，图被放大过 `scale` 倍。
#[cfg(any(feature = "svg", feature = "pdf"))]
fn assert_quads_scaled(b: &Bitmap, scale: usize, expect: [u32; 4], tol: u32) {
    check_quads(quads_scaled(b, scale), expect, tol);
}

fn check_quads(got: [u32; 4], expect: [u32; 4], tol: u32) {
    for (i, (g, e)) in got.iter().zip(expect).enumerate() {
        assert!(
            near(*g, e, tol),
            "象限 {i}: 得到 {g:#010X}，期望 {e:#010X}（容差 {tol}）"
        );
    }
}

pub(super) const OPAQUE: [u32; 4] = [RED, BLUE, GREEN, WHITE];
pub(super) const WITH_ALPHA: [u32; 4] = [RED, BLUE, HALF_GREEN, 0];

#[cfg(any(
    feature = "legacy",
    feature = "tiff",
    feature = "jxl",
    feature = "psd",
    feature = "exr"
))]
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
fn ico_with_png_entry_without_alpha() {
    // Pillow 写的图标：条目是不带 alpha 的 RGB PNG（image 库只认 RGBA 的 PNG 条目），目录里却写着 32 位
    let d = decode(fixture!("png-rgb.ico")).unwrap();
    assert_eq!(d.format, "ICO");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
#[cfg(feature = "legacy")]
fn cursor_with_dib_entries() {
    // 光标就是类型为 2 的图标文件：image 库只认类型 1，要由我们重新拼
    let mut cur = fixture!("multi.ico").to_vec();
    cur[2] = 2;
    let d = super::decode_hint(&cur, Some("cur")).unwrap();
    assert_eq!(d.format, "ICO");
    let b = still(d);
    assert_eq!((b.w, b.h), (32, 32));
}

/// 图标夹具的图案（方形，边长 `edge`）：左上红、右上蓝、左下半透明绿、右下全透明。
/// 夹具是脚本照格式说明拼出来的（PNG 元素由 Pillow 编码）；`quad.icns` 与 `quad-rle.icns` 用 Pillow 自己的
/// ICNS 读取器读过，像素与这里一致。Pillow 不认 ARGB 元素，`quad-argb.icns` 只能靠说明里的示例另测
/// （见 `icns.rs` 里的 `the_documented_argb_example_is_opaque_blue`）。
#[cfg(feature = "legacy")]
fn assert_icon(d: Decoded, edge: usize) {
    assert_eq!(d.format, "ICNS");
    let b = still(d);
    assert_eq!((b.w, b.h), (edge, edge));
    assert!(!b.opaque);
    let at = |x: usize, y: usize| b.px[y * edge + x];
    let (near_start, near_end) = (edge / 4, edge * 3 / 4);
    check_quads(
        [
            at(near_start, near_start),
            at(near_end, near_start),
            at(near_start, near_end),
            at(near_end, near_end),
        ],
        WITH_ALPHA,
        1,
    );
}

#[test]
#[cfg(feature = "legacy")]
fn icns_new_style_png_elements_largest_wins() {
    // ic11（32×32）与 ic12（64×64），都是 PNG
    let d = decode(fixture!("quad.icns")).unwrap();
    assert!(d.note.is_none());
    assert_icon(d, 64);
}

#[test]
#[cfg(feature = "legacy")]
fn icns_old_style_rgb_with_separate_masks() {
    // is32 / il32 / ih32（16、32、48 像素）加上各自的 8 位掩码，RGB 通道用 PackBits 变体压缩
    assert_icon(decode(fixture!("quad-rle.icns")).unwrap(), 48);
}

#[test]
#[cfg(feature = "legacy")]
fn icns_argb_elements() {
    // ic04 / ic05：以 ARGB 开头，A、R、G、B 四个通道各自压缩
    assert_icon(decode(fixture!("quad-argb.icns")).unwrap(), 32);
}

#[test]
#[cfg(feature = "legacy")]
fn ani_follows_its_sequence_and_rates() {
    // 三帧 16×16 的光标（32 位 DIB，像 Windows 自带的那样），顺序 0,1,2,1，时长 6、12、3、60 个 1/60 秒；
    // Windows 自己的 LoadCursorFromFile 能加载这份夹具
    let d = decode(fixture!("quad.ani")).unwrap();
    assert_eq!(d.format, "ANI");
    assert!(!d.paged);
    assert_eq!(d.frames.len(), 4);
    let delays: Vec<_> = d.frames.iter().map(|f| f.delay).collect();
    assert_eq!(
        delays,
        [100, 200, 50, 1000].map(std::time::Duration::from_millis)
    );
    assert_eq!(
        d.meta.notes,
        [
            ("标题".to_owned(), "Quad".to_owned()),
            ("作者".to_owned(), "Pikna".to_owned())
        ]
    );
    // 左上角随帧变色：红、绿、蓝、绿；其余三个象限不变（右上蓝、左下半透明绿、右下全透明）
    let corners = [RED, GREEN, BLUE, GREEN];
    for (frame, corner) in d.frames.iter().zip(corners) {
        let b = &frame.bmp;
        assert_eq!((b.w, b.h), (16, 16));
        assert!(!b.opaque);
        let at = |x: usize, y: usize| b.px[y * 16 + x];
        check_quads(
            [at(4, 4), at(12, 4), at(4, 12), at(12, 12)],
            [corner, BLUE, HALF_GREEN, 0],
            1,
        );
    }
}

#[test]
#[cfg(feature = "legacy")]
fn icns_is_listed_and_recognised_without_its_extension() {
    assert!(super::is_image_ext("icns"));
    assert_eq!(
        super::sniff(fixture!("quad.icns"), None),
        Some(super::Kind::Icns)
    );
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
fn the_tga_aliases_open_but_only_when_the_extension_says_so() {
    // ICB、VDA、VST 是 TGA 的别名：同样没有文件头，只能靠扩展名；没有扩展名帮忙就认不出
    for ext in ["tga", "icb", "vda", "vst"] {
        assert!(super::is_image_ext(ext), "{ext}");
        let d = super::decode_hint(fixture!("rle.tga"), Some(ext)).unwrap();
        assert_eq!(d.format, "TGA");
        assert_quads(&still(d), OPAQUE, 0);
    }
    assert!(matches!(
        super::decode_hint(fixture!("rle.tga"), Some("dat")),
        Err(super::Error::Unrecognized)
    ));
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

// ---------- PSD ----------

#[test]
#[cfg(feature = "psd")]
fn psd_raw_packbits_16_bit_and_psb() {
    // ImageMagick 写的：RLE、原始、16 位，以及“大型文档”PSB
    for (data, format) in [
        (fixture!("quad.psd"), "PSD"),
        (fixture!("quad-raw.psd"), "PSD"),
        (fixture!("quad16.psd"), "PSD"),
        (fixture!("quad.psb"), "PSB"),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, format);
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "psd")]
fn psd_templates_and_photodeluxe_documents_are_psd_files() {
    // PSDT（Photoshop 模板）与 PDD（Adobe PhotoDeluxe）的文件头与 PSD 相同：认文件头就行，扩展名只管进文件夹的列表
    for ext in ["psdt", "pdd"] {
        assert!(super::is_image_ext(ext), "{ext}");
        let d = super::decode_hint(fixture!("quad.psd"), Some(ext)).unwrap();
        assert_eq!(d.format, "PSD");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "psd")]
fn psd_alpha_comes_from_the_merged_transparency_channel() {
    let b = decode_still(fixture!("quad-a.psd"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
#[cfg(feature = "psd")]
fn psd_cmyk_and_gray() {
    assert_quads(&decode_still(fixture!("quad-cmyk.psd")), OPAQUE, 3);
    let g = decode_still(fixture!("quad-gray.psd"));
    assert!(quads(&g).iter().all(|&p| is_gray(p)));
    assert_eq!(quads(&g)[3], WHITE);
}

#[test]
#[cfg(feature = "psd")]
fn psd_saved_without_maximize_compatibility_shows_its_thumbnail() {
    // nomax.psd：64×32 的文档，版本信息说末尾那张不是真的合成图（里面是灰色填充，Pillow 读出来就是灰的）；
    // 缩略图资源里是 16×8 的四象限图（Pillow 写的 JPEG）：显示它，并说明
    let d = decode(fixture!("nomax.psd")).unwrap();
    assert_eq!(d.format, "PSD");
    let note = d.note.clone().expect("要说明这是缩略图");
    assert!(note.contains("缩略图") && note.contains("64×32"), "{note}");
    let b = still(d);
    assert_eq!((b.w, b.h), (16, 8));
    assert_quads(&b, OPAQUE, 6);
}

// ---------- HDR / PFM ----------

#[test]
#[cfg(feature = "hdr")]
fn radiance_from_two_independent_writers() {
    // quad.hdr 是 ImageMagick 写的（带 GAMMA、PRIMARIES 两行多余的头部），quad-own.hdr 是另一个写入器
    for data in [fixture!("quad.hdr"), fixture!("quad-own.hdr")] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "HDR");
        assert!(d.note.is_none(), "普通范围的图像不该被压缩");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "hdr")]
fn pfm_in_both_byte_orders() {
    // quad.pfm 是 ImageMagick 写的大端（比例 1.0），quad-le.pfm 是小端（-1.0）
    for data in [fixture!("quad.pfm"), fixture!("quad-le.pfm")] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "PFM");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "hdr")]
fn a_high_dynamic_range_is_compressed_alike_in_both_formats() {
    let (hdr, pfm) = (decode(fixture!("sun.hdr")), decode(fixture!("sun.pfm")));
    let (hdr, pfm) = (hdr.unwrap(), pfm.unwrap());
    assert!(hdr.note.is_some() && pfm.note.is_some());
    let (hdr, pfm) = (still(hdr), still(pfm));
    // RGBE 的尾数只有 8 位，与浮点有微小差别，压缩后也不过差几级
    for (a, b) in hdr.px.iter().zip(&pfm.px) {
        assert!(near(*a, *b, 8), "{a:#010X} {b:#010X}");
    }
    // 暗处（左上）有细节，不是全黑；太阳（右上）红绿两个通道已经到顶，蓝色按比例低一些（色相不变）
    let dim = pfm.px[16 + 2];
    let sun = pfm.px[16 + 13];
    assert!(dim & 0xFF > 20 && dim >> 16 & 0xFF < 100, "{dim:#010X}");
    assert!(
        sun >> 16 & 0xFF >= 250 && sun >> 8 & 0xFF >= 250,
        "{sun:#010X}"
    );
    assert!(sun & 0xFF < 250, "{sun:#010X}");
}

// ---------- OpenEXR ----------

/// 同一张 64×40 的渐变（r = x/63，g = y/39，b = 0.25 + 0.5·(x+y)/102，半精度线性光），
/// 由 ImageMagick（链接 OpenEXR 的 C++ 实现）按每种压缩方式各写一份。
#[cfg(feature = "exr")]
const RAMPS: [(&str, &[u8]); 10] = [
    ("none", fixture!("ramp-none.exr")),
    ("rle", fixture!("ramp-rle.exr")),
    ("zips", fixture!("ramp-zips.exr")),
    ("zip", fixture!("ramp-zip.exr")),
    ("piz", fixture!("ramp-piz.exr")),
    ("pxr24", fixture!("ramp-pxr24.exr")),
    ("b44", fixture!("ramp-b44.exr")),
    ("b44a", fixture!("ramp-b44a.exr")),
    ("dwaa", fixture!("ramp-dwaa.exr")),
    ("dwab", fixture!("ramp-dwab.exr")),
];

/// 线性光编码成 8 位 sRGB（按公式写的，不借用被测的代码）。
#[cfg(feature = "exr")]
fn srgb_level(linear: f64) -> u32 {
    let v = if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0 + 0.5) as u32
}

/// 两幅图逐像素逐通道最大差几级。
#[cfg(any(feature = "exr", feature = "dds"))]
fn worst_difference(a: &Bitmap, b: &Bitmap) -> u32 {
    assert_eq!((a.w, a.h), (b.w, b.h));
    a.px.iter()
        .zip(&b.px)
        .flat_map(|(p, q)| (0..4).map(move |i| (p >> (i * 8) & 0xFF).abs_diff(q >> (i * 8) & 0xFF)))
        .max()
        .unwrap_or(0)
}

#[test]
#[cfg(feature = "exr")]
fn openexr_ramp_matches_its_formula() {
    let b = decode_still(fixture!("ramp-none.exr"));
    assert_eq!((b.w, b.h), (64, 40));
    assert!(b.opaque);
    for (x, y) in [
        (0, 0),
        (63, 0),
        (0, 39),
        (63, 39),
        (31, 20),
        (10, 30),
        (50, 7),
    ] {
        let r = x as f64 / 63.0;
        let g = y as f64 / 39.0;
        let blue = 0.25 + 0.5 * ((x + y) as f64 / 102.0);
        let expect = 0xFF00_0000 | srgb_level(r) << 16 | srgb_level(g) << 8 | srgb_level(blue);
        let got = b.px[y * 64 + x];
        assert!(
            near(got, expect, 1),
            "({x}, {y}): 得到 {got:#010X}，期望 {expect:#010X}"
        );
    }
}

#[test]
#[cfg(feature = "exr")]
fn openexr_every_compression_shows_the_same_picture() {
    let reference = decode_still(fixture!("ramp-none.exr"));
    for (name, data) in RAMPS {
        let d = decode(data).unwrap_or_else(|e| panic!("{name}: 解码失败 {e:?}"));
        assert_eq!(d.format, "EXR");
        assert!(d.note.is_none(), "{name}: {:?}", d.note);
        // 无损的（含对半精度无损的 PXR24）与不压缩的逐像素一致；B44 与 DWA 是有损的，平滑渐变上差一两级
        let tolerance = match name {
            "b44" | "b44a" | "dwaa" | "dwab" => 2,
            _ => 0,
        };
        let worst = worst_difference(&still(d), &reference);
        assert!(
            worst <= tolerance,
            "{name}: 最大差 {worst} 级，容差 {tolerance}"
        );
    }
}

#[test]
#[cfg(feature = "exr")]
fn openexr_luminance_only_file_is_shown_as_gray() {
    let d = decode(fixture!("ramp-gray.exr")).unwrap();
    assert!(
        d.note.is_none(),
        "亮度通道 Y 是灰度图的标准存法，不必说明：{:?}",
        d.note
    );
    let b = still(d);
    assert_eq!((b.w, b.h), (64, 40));
    for (x, y) in [(0, 0), (63, 5), (31, 20), (10, 30), (50, 39)] {
        let level = srgb_level(x as f64 / 63.0);
        let got = b.px[y * 64 + x];
        assert!(is_gray(got), "({x}, {y}): {got:#010X}");
        assert!(
            near(got, 0xFF00_0000 | level << 16 | level << 8 | level, 1),
            "({x}, {y}): 得到 {got:#010X}，期望灰度 {level}"
        );
    }
}

#[test]
#[cfg(feature = "exr")]
fn openexr_quad_and_premultiplied_alpha() {
    // quad.exr 是 quad.png 的原样转换；quad-a.exr 里颜色已乘上透明度（EXR 的惯例），所以与 quad-a.png 的显示一样
    assert_quads(&decode_still(fixture!("quad.exr")), OPAQUE, 0);
    let d = decode(fixture!("quad-a.exr")).unwrap();
    assert!(d.note.is_none(), "{:?}", d.note);
    let b = still(d);
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
#[cfg(all(feature = "exr", feature = "hdr"))]
fn a_high_dynamic_range_is_compressed_alike_in_exr_and_pfm() {
    let (exr, pfm) = (
        decode(fixture!("sun.exr")).unwrap(),
        decode(fixture!("sun.pfm")).unwrap(),
    );
    assert!(exr.note.is_some() && pfm.note.is_some());
    // 半精度只有 11 位有效数字，与单精度比起来压缩后也不过差几级
    let worst = worst_difference(&still(exr), &still(pfm));
    assert!(worst <= 2, "最大差 {worst} 级");
}

// ---------- DDS ----------

#[test]
#[cfg(feature = "dds")]
fn dds_block_compression_from_independent_writers() {
    // DXT1、DXT5 是 ImageMagick 写的；DXT3 与 BC3（DX10 头，类型是 TYPELESS）是 Pillow 写的
    assert_quads(&decode_still(fixture!("quad-dxt1.dds")), OPAQUE, 0);
    assert_quads(&decode_still(fixture!("quad-dxt5.dds")), WITH_ALPHA, 0);
    assert_quads(&decode_still(fixture!("quad-bc3.dds")), WITH_ALPHA, 0);
    // DXT3 只有 4 位透明度：128 只能存成 136
    assert_quads(&decode_still(fixture!("quad-dxt3.dds")), WITH_ALPHA, 8);
}

#[test]
#[cfg(feature = "dds")]
fn dds_uncompressed_bc7_and_half_float() {
    // quad-rgba 是 ImageMagick 写的 A8R8G8B8；quad-bc7（模式 5）与 quad-half（R16G16B16A16_FLOAT）是自写的
    assert_quads(&decode_still(fixture!("quad-rgba.dds")), WITH_ALPHA, 0);
    assert_quads(&decode_still(fixture!("quad-bc7.dds")), WITH_ALPHA, 0);
    let d = decode(fixture!("quad-half.dds")).unwrap();
    assert_eq!(d.format, "DDS");
    assert!(d.note.is_none(), "普通范围的图像不该被压缩");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
#[cfg(feature = "dds")]
fn dds_bc6h_from_a_real_encoder() {
    // 这几个都是 texture-compressor 的 BC6H 编码器写的（DX10 头）。
    // quad-bc6h 是无符号（DXGI 95，一个区域的模式 11），quad-bc6h-s 是有符号（DXGI 96，模式 12），
    // 颜色都在普通范围内：该原样显示，不说明
    for data in [fixture!("quad-bc6h.dds"), fixture!("quad-bc6h-s.dds")] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "DDS");
        assert!(d.note.is_none(), "{:?}", d.note);
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "dds")]
fn dds_bc6h_ramp_matches_the_picture_it_was_encoded_from() {
    // 38×18（宽高不是 4 的倍数）的指数渐变加一条斜边，编码器给每个块挑的模式不同（两个区域的与一个区域的都有）。
    // 画面的公式在这里重写一遍，经同一个色调映射后就是应有的样子；BC6H 是有损的，差的级数是实测的上限
    let (w, h) = (38, 18);
    let (px, _) = super::tonemap::render(w, h, |x, y| {
        let l = 0.02 * 200f32.powf(x as f32 / (w - 1) as f32);
        if x as i32 - 2 * y as i32 > 10 {
            [l, l * 0.6, l * 0.3]
        } else {
            [l * 0.2, l * 0.5, l]
        }
    });
    let reference = Bitmap::from_argb(w, h, px, true);
    for (name, data) in [
        ("ramp-bc6h", fixture!("ramp-bc6h.dds")),
        ("ramp-bc6h-s", fixture!("ramp-bc6h-s.dds")),
    ] {
        let d = decode(data).unwrap();
        assert!(d.note.is_some(), "{name}：亮度跨越普通范围，要压缩");
        let worst = worst_difference(&still(d), &reference);
        assert!(worst <= WORST_RAMP, "{name}: 最大差 {worst} 级");
    }
}

#[test]
#[cfg(all(feature = "dds", feature = "hdr"))]
fn a_high_dynamic_range_is_compressed_alike_in_bc6h_and_pfm() {
    // sun-bc6h（无符号）与 sun-bc6h-s（有符号）是把 sun.pfm 原样交给 BC6H 编码器的结果：
    // 暗处是小幅度的渐变，右边四列是亮度上千的太阳，块里用到的模式有 1、2、6、7、11、12、13
    let pfm = decode(fixture!("sun.pfm")).unwrap();
    assert!(pfm.note.is_some());
    let pfm = still(pfm);
    for (name, data) in [
        ("sun-bc6h", fixture!("sun-bc6h.dds")),
        ("sun-bc6h-s", fixture!("sun-bc6h-s.dds")),
    ] {
        let d = decode(data).unwrap();
        assert!(d.note.is_some(), "{name}");
        // BC6H 是有损压缩，暗处的渐变每块只用两个端点，压缩后还是会差一些（实测的上限）
        let worst = worst_difference(&still(d), &pfm);
        assert!(worst <= 4, "{name}: 最大差 {worst} 级");
    }
}

/// BC6H 的渐变夹具与原画面最多差几级（实测）。
#[cfg(feature = "dds")]
const WORST_RAMP: u32 = 8;

// ---------- JPEG 2000 ----------

#[test]
#[cfg(feature = "jp2")]
fn jpeg_2000_from_two_independent_writers() {
    // quad.jp2、quad-a.jp2、quad.j2k（裸码流）与有损的 quad-lossy.jp2 是 Pillow（OpenJPEG）写的；
    // quad-im.jp2（带调色板）、quad-a-im.jp2 是 ImageMagick 写的
    for data in [
        fixture!("quad.jp2"),
        fixture!("quad.j2k"),
        fixture!("quad-im.jp2"),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "JPEG 2000");
        assert_quads(&still(d), OPAQUE, 0);
    }
    assert_quads(&decode_still(fixture!("quad-a.jp2")), WITH_ALPHA, 0);
    // ImageMagick 把这张图存成了每通道 2 位：透明度 128 只能存成 1/3（即 85），满值仍是 255（不是左移后的 192）
    let two_bit = decode_still(fixture!("quad-a-im.jp2"));
    assert_quads(&two_bit, [RED, BLUE, 0x55005500, 0], 0);
    // 9-7 小波的有损压缩：纯色块只差一两级
    assert_quads(&decode_still(fixture!("quad-lossy.jp2")), OPAQUE, 3);
}

#[test]
#[cfg(feature = "jp2")]
fn jpeg_2000_gray() {
    // 灰度：红 76、蓝 29、绿 150、白 255（Pillow 转成 L 时的亮度）
    let gray = |v: u32| 0xFF00_0000 | v << 16 | v << 8 | v;
    let b = decode_still(fixture!("quad-gray.jp2"));
    assert_quads(&b, [gray(76), gray(29), gray(150), gray(255)], 0);
}

// ---------- 老式位图 ----------

/// 双色棋盘（16×8）：左上与右下黑，另两块白。
#[cfg(feature = "retro")]
const CHECKER: [u32; 4] = [BLACK, WHITE, WHITE, BLACK];

#[test]
#[cfg(feature = "retro")]
fn pcx_in_every_layout() {
    // quad.pcx 是 ImageMagick 写的（8 位，256 色调色板在文件尾），quad-rgb.pcx 是 Pillow 写的（24 位，三个色面）；
    // quad-ega.pcx（4 个 1 位色面）、quad-4bit.pcx、quad-2bit.pcx 按规范用小脚本写出，
    // 再由 ImageMagick 独立读回核对（EGA 那份 Pillow 也读得出）
    for data in [
        fixture!("quad.pcx"),
        fixture!("quad-rgb.pcx"),
        fixture!("quad-ega.pcx"),
        fixture!("quad-4bit.pcx"),
        fixture!("quad-2bit.pcx"),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "PCX");
        assert_quads(&still(d), OPAQUE, 0);
    }
    // 1 位：Pillow 写的（调色板没填，约定 0 黑 1 白）
    assert_quads(&decode_still(fixture!("bilevel.pcx")), CHECKER, 0);
}

#[test]
#[cfg(feature = "retro")]
fn dcx_pages_one_at_a_time() {
    // pages3.dcx 的三页是三份 PCX：16×8 的 32 色调色板图与 7×5 的真彩色（ImageMagick 写），24×10 的单色（Pillow 写），
    // 页偏移表按 DCX 的布局拼；每页另有 Pillow 的 PCX 解码器解出来的参考 PNG（前两页 ImageMagick 读出来也一样）
    let dcx = fixture!("pages3.dcx");
    let pages = [
        (fixture!("pages3-dcx-1.png"), (16, 8)),
        (fixture!("pages3-dcx-2.png"), (7, 5)),
        (fixture!("pages3-dcx-3.png"), (24, 10)),
    ];
    assert_eq!(super::page_count_bytes(dcx, "x.dcx"), Ok(3));
    for (n, (reference, size)) in pages.into_iter().enumerate() {
        let page = super::load_bytes_page(dcx, "x.dcx", n).unwrap();
        assert_eq!(page.format, "DCX");
        assert_eq!(page.doc.map(|d| (d.index, d.count)), Some((n, 3)));
        let (got, want) = (still(page), decode_still(reference));
        assert_eq!((got.w, got.h), size, "第 {} 页的尺寸", n + 1);
        assert_eq!((want.w, want.h), size);
        assert!(got.px == want.px, "第 {} 页的像素与参考不一样", n + 1);
    }
    // 整份文件打开看到的是第一页，并知道一共有几页
    let first = decode(dcx).unwrap();
    assert!(first.paged);
    assert_eq!(first.doc.map(|d| (d.index, d.count)), Some((0, 3)));
    assert_eq!(first.frames.len(), 1);
    // 页码越界说清一共几页；叫 DCX 的 PCX 不是文档，只有一页
    let why = super::load_bytes_page(dcx, "x.dcx", 3).err().unwrap();
    assert_eq!(why, "只有 3 页，没有第 4 页");
    assert_eq!(
        super::page_count_bytes(fixture!("quad.pcx"), "x.dcx"),
        Ok(1)
    );
    // 页数按文件头认，扩展名不是 DCX 的不去数
    assert_eq!(super::page_count_bytes(dcx, "x.png"), Ok(1));
}

#[test]
#[cfg(feature = "retro")]
fn sgi_verbatim_and_run_length() {
    // quad.sgi 与 quad-a-im.sgi 是 ImageMagick 写的（RLE），quad-raw.sgi 与 quad-a.sgi 是 Pillow 写的
    for data in [fixture!("quad.sgi"), fixture!("quad-raw.sgi")] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "SGI");
        assert_quads(&still(d), OPAQUE, 0);
    }
    for data in [fixture!("quad-a.sgi"), fixture!("quad-a-im.sgi")] {
        assert_quads(&decode_still(data), WITH_ALPHA, 0);
    }
}

#[test]
#[cfg(feature = "retro")]
fn sun_raster_palette_true_color_run_length_and_alpha() {
    // quad.ras（8 位调色板）、quad-24.ras（24 位 RGB）、quad-a.ras（32 位，第一个字节是透明度）是 ImageMagick 写的；
    // quad-rle.ras 是按规范用小脚本写的 RLE（类型 2，BGR 次序），Pillow 读出来与此一致
    for data in [
        fixture!("quad.ras"),
        fixture!("quad-24.ras"),
        fixture!("quad-rle.ras"),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "Sun Raster");
        assert_quads(&still(d), OPAQUE, 0);
    }
    assert_quads(&decode_still(fixture!("quad-a.ras")), WITH_ALPHA, 0);
}

#[test]
#[cfg(feature = "retro")]
fn xbm_xpm_and_wbmp() {
    // 三个都是 ImageMagick 写的。XBM 里 1 是黑（Pillow 反过来，所以不拿它对照；Tk 自带的 XBM 图标目测无误）
    let d = super::decode_hint(fixture!("bilevel.xbm"), Some("xbm")).unwrap();
    assert_eq!(d.format, "XBM");
    assert_quads(&still(d), CHECKER, 0);
    let d = super::decode_hint(fixture!("bilevel.wbmp"), Some("wbmp")).unwrap();
    assert_eq!(d.format, "WBMP");
    assert_quads(&still(d), CHECKER, 0);
    // XPM：颜色写成名字；None 是透明（半透明表达不了，绿色按不透明存）
    let d = decode(fixture!("quad.xpm")).unwrap();
    assert_eq!(d.format, "XPM");
    assert_quads(&still(d), OPAQUE, 0);
    assert_quads(
        &decode_still(fixture!("quad-a.xpm")),
        [RED, BLUE, GREEN, 0],
        0,
    );
}

/// 把 XWD 的头与颜色表改写成小端（几乎没有真文件是这样的，只为验证两种字节序都认）。
#[cfg(feature = "retro")]
fn xwd_with_little_endian_header(data: &[u8]) -> Vec<u8> {
    let word = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    let (header_size, colors) = (word(0), word(76));
    let mut out = data.to_vec();
    for field in out[..100].chunks_exact_mut(4) {
        field.reverse();
    }
    for entry in out[header_size..header_size + colors * 12].chunks_exact_mut(12) {
        entry[..4].reverse();
        for part in [4, 6, 8] {
            entry[part..part + 2].reverse();
        }
    }
    out
}

#[test]
#[cfg(feature = "retro")]
fn xwd_from_a_real_x_server_and_from_netpbm() {
    // quad.xwd（24 位 TrueColor）、quad-16.xwd（565）、quad-15.xwd（555）、quad-8.xwd（256 色 PseudoColor）是 Xvfb 开的
    // 假屏幕上用 xwd 截的；quad-xy.xwd 与 quad-xy-8.xwd 是同样的屏幕用 xwd -xy 截的位平面（XYPixmap）。
    // quad-direct.xwd（DirectColor）、quad-netpbm.xwd（4 色 PseudoColor）与 bilevel.xwd 是 netpbm 的 pnmtoxwd 写的；
    // 两个 4 位的是按 Xlib 取像素的规矩手写的（高位先与低位先各一份），netpbm 的 xwdtopnm 读出来与此一致
    for data in [
        fixture!("quad.xwd"),
        fixture!("quad-16.xwd"),
        fixture!("quad-15.xwd"),
        fixture!("quad-8.xwd"),
        fixture!("quad-xy.xwd"),
        fixture!("quad-xy-8.xwd"),
        fixture!("quad-direct.xwd"),
        fixture!("quad-netpbm.xwd"),
        fixture!("quad-4bit.xwd"),
        fixture!("quad-4bit-lsb.xwd"),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "XWD");
        assert_quads(&still(d), OPAQUE, 0);
    }
    assert_quads(&decode_still(fixture!("bilevel.xwd")), CHECKER, 0);
    // 同一块屏幕，整像素地截与按位平面地截，看到的是同一幅画
    for (whole, planes) in [
        (fixture!("quad.xwd"), fixture!("quad-xy.xwd")),
        (fixture!("quad-8.xwd"), fixture!("quad-xy-8.xwd")),
    ] {
        assert!(decode_still(whole).px == decode_still(planes).px);
    }
    // 头是小端的也认
    for data in [fixture!("quad-netpbm.xwd"), fixture!("quad-direct.xwd")] {
        let little = xwd_with_little_endian_header(data);
        assert_eq!(little[4..8], [7, 0, 0, 0]);
        assert_quads(&decode_still(&little), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "retro")]
fn xwd_a_real_file_from_imagemagicks_tests() {
    // 70×46 的 24 位 DirectColor，颜色表是空的，每行 212 字节（210 字节的像素补到 32 位的边界），像素按 3 字节一个排；
    // 参考图是 ImageMagick 6 的 convert 读出来的
    let (got, want) = (
        decode_still(fixture!("imagemagick-input.xwd")),
        decode_still(fixture!("imagemagick-input-xwd-ref.png")),
    );
    assert_eq!((got.w, got.h), (70, 46));
    assert!(got.px == want.px, "像素与 ImageMagick 的不一样");
}

#[test]
#[cfg(feature = "retro")]
fn broken_xwd_files_are_refused() {
    let whole = fixture!("quad.xwd");
    // 像素被截掉、尺寸大得离谱、每行的字节数小于一行的像素、位深不认识
    assert!(decode(&whole[..whole.len() - 1]).is_err());
    let mut huge = whole.to_vec();
    huge[16..24].fill(0xFF);
    assert!(decode(&huge).is_err());
    let mut short_rows = whole.to_vec();
    short_rows[48..52].copy_from_slice(&4u32.to_be_bytes());
    assert!(decode(&short_rows).is_err());
    let mut odd_depth = whole.to_vec();
    odd_depth[44..48].copy_from_slice(&7u32.to_be_bytes());
    assert!(decode(&odd_depth).is_err());
    // TrueColor 的图没有颜色掩码
    let mut no_masks = whole.to_vec();
    no_masks[56..68].fill(0);
    assert!(decode(&no_masks).is_err());
}

#[test]
#[cfg(feature = "retro")]
fn tim_in_every_depth() {
    // 四个 TIM 都是按规范用小脚本写的（4 位与 8 位带调色板，16 位直接是 5-5-5 的颜色，24 位是 RGB 字节），
    // ImageMagick 的 TIM 解码器读出来与此一致
    for data in [
        fixture!("quad-4bit.tim"),
        fixture!("quad-8bit.tim"),
        fixture!("quad-16bit.tim"),
        fixture!("quad-24bit.tim"),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "TIM");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "retro")]
fn tim_two_real_files_from_a_ps1_sdk() {
    // 取自 PSn00bSDK 的示例：4 位的小球（16×16，球外是 0x0000，也就是透明）与 8 位的图块（256×256，
    // 标志的高三个字节没清零）。参考图是 ImageMagick 读出来的，它不认 0x0000 的透明，整张不透明：
    // 不透明的像素必须与它逐点相同，透明的像素是 ImageMagick 画成黑色的那些
    for (tim, reference, transparent) in [
        (
            fixture!("psn00b-ball-4bit.tim"),
            fixture!("psn00b-ball-4bit-ref.png"),
            48,
        ),
        (
            fixture!("psn00b-tiles-8bit.tim"),
            fixture!("psn00b-tiles-8bit-ref.png"),
            8592,
        ),
    ] {
        let (got, want) = (decode_still(tim), decode_still(reference));
        assert_eq!((got.w, got.h), (want.w, want.h));
        let mut clear = 0;
        for (g, w) in got.px.iter().zip(&want.px) {
            if *g == 0 {
                clear += 1;
                assert_eq!(*w, BLACK, "透明的像素在参考图里应该是黑的");
            } else {
                assert_eq!(g, w);
            }
        }
        assert_eq!(clear, transparent);
    }
}

/// 拼一个 TIM：`clut` 是（颜色，每套几个），一套之后的都是别的调色板；图像的宽 `words` 以 16 位的字为单位。
#[cfg(feature = "retro")]
fn tim_file(flags: u32, clut: Option<(&[u16], u16)>, words: u16, h: u16, pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(*b"\x10\0\0\0");
    out.extend(flags.to_le_bytes());
    if let Some((colors, per_set)) = clut {
        out.extend((12 + colors.len() as u32 * 2).to_le_bytes());
        out.extend([0, 0, 0, 0]); // 显存里的位置
        out.extend(per_set.to_le_bytes());
        out.extend((colors.len() as u16 / per_set).to_le_bytes());
        out.extend(colors.iter().flat_map(|c| c.to_le_bytes()));
    }
    out.extend((12 + pixels.len() as u32).to_le_bytes());
    out.extend([0, 0, 0, 0]);
    out.extend(words.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend(pixels);
    out
}

#[test]
#[cfg(feature = "retro")]
fn tim_zero_is_transparent_and_only_the_first_palette_is_used() {
    // 16 位：0x0000 是透明，0x8000（只有半透明位）是不透明的黑，0x7FFF 是白
    let direct = tim_file(2, None, 3, 1, &[0, 0, 0, 0x80, 0xFF, 0x7F]);
    let b = decode_still(&direct);
    assert_eq!((b.w, b.h), (3, 1));
    assert_eq!(b.px, [0, BLACK, WHITE]);
    // 4 位，两套调色板各 16 色：只看第一套（0 号是红），第二套（0 号是蓝）不用
    let mut colors = vec![0u16; 32];
    colors[0] = 0x001F; // 红
    colors[16] = 0x7C00; // 蓝
    let b = decode_still(&tim_file(8, Some((&colors, 16)), 1, 1, &[0, 0]));
    assert_eq!((b.w, b.h), (4, 1));
    assert_eq!(b.px, [RED; 4], "4 个像素都取第一套的 0 号");
    // 调色板里 0x0000 的那一项也是透明的；调色板之外的编号也是透明的
    colors[1] = 0;
    let b = decode_still(&tim_file(8, Some((&colors[..2], 2)), 1, 1, &[0x10, 0x32]));
    assert_eq!(b.px, [RED, 0, 0, 0]);
}

#[test]
#[cfg(feature = "retro")]
fn tim_flags_above_the_low_byte_are_ignored_and_block_lengths_are_followed() {
    // 有的工具不清标志的高三个字节（PSn00bSDK 示例里的 tiles_256.tim 就是），索尼的 SDK 也只看低字节
    let pixels = [0x1F, 0x00, 0xE0, 0x03];
    let plain = tim_file(2, None, 2, 1, &pixels);
    let mut junk = plain.clone();
    junk[5..8].copy_from_slice(&[0xF6, 0x28, 0x00]);
    assert!(decode_still(&junk).px == decode_still(&plain).px);
    assert_eq!(decode_still(&plain).px, [RED, GREEN]);
    // 调色板块的长度比里面的颜色大：下一块从块长指的地方开始，中间多的字节跳过
    let colors = [0x001Fu16, 0x03E0];
    let mut padded = tim_file(8, Some((&colors, 2)), 1, 1, &[0x10, 0x10]);
    let at = 8 + 12 + colors.len() * 2;
    padded.splice(at..at, [0xEE; 4]);
    padded[8..12].copy_from_slice(&(12 + colors.len() as u32 * 2 + 4).to_le_bytes());
    assert_eq!(decode_still(&padded).px, [RED, GREEN, RED, GREEN]);
    // 块长装不下它说的颜色就是坏文件
    let mut short = tim_file(8, Some((&colors, 2)), 1, 1, &[0x10, 0x10]);
    short[8..12].copy_from_slice(&14u32.to_le_bytes());
    assert!(decode(&short).is_err());
}

#[test]
#[cfg(feature = "retro")]
fn broken_tim_files_are_refused() {
    let good = fixture!("quad-8bit.tim");
    assert!(decode(good).is_ok());
    // 像素被截掉、调色板被截掉
    assert!(decode(&good[..good.len() - 1]).is_err());
    assert!(decode(&good[..100]).is_err());
    // 4 位与 8 位的图没有调色板
    assert!(decode(&tim_file(1, None, 2, 1, &[0; 4])).is_err());
    // “混合”的格式（4）与未知的标志不认
    assert!(decode(&tim_file(4, None, 2, 1, &[0; 4])).is_err());
    assert!(decode(&tim_file(0x12, None, 2, 1, &[0; 4])).is_err());
    // 宽或高是 0
    assert!(decode(&tim_file(2, None, 0, 1, &[])).is_err());
    assert!(decode(&tim_file(2, None, 1, 0, &[])).is_err());
}

#[test]
#[cfg(feature = "retro")]
fn msp_both_versions() {
    // bilevel.msp 是 Pillow 写的旧版（DanM，原样的位图）；stripes-rle.msp 是按规范用小脚本写的新版
    // （LinS，游程压缩，30×10，宽度不是 8 的倍数，最后一行的长度为 0，也就是空白），
    // 参考图 stripes-rle-msp-ref.png 是 Pillow 的 MSP 解码器读出来的
    let d = decode(fixture!("bilevel.msp")).unwrap();
    assert_eq!(d.format, "MSP");
    assert_quads(&still(d), CHECKER, 0);
    let (got, want) = (
        decode_still(fixture!("stripes-rle.msp")),
        decode_still(fixture!("stripes-rle-msp-ref.png")),
    );
    assert_eq!((got.w, got.h), (30, 10));
    assert!(got.px == want.px, "新版的像素与参考不一样");
}

#[test]
#[cfg(feature = "retro")]
fn broken_msp_files_are_refused() {
    let v1 = fixture!("bilevel.msp");
    let v2 = fixture!("stripes-rle.msp");
    // 旧版少了一行；新版行长表被截掉、行数据被截掉、一行里的游程跑出了行尾
    assert!(decode(&v1[..v1.len() - 1]).is_err());
    assert!(decode(&v2[..40]).is_err());
    assert!(decode(&v2[..v2.len() - 1]).is_err());
    let mut bad_run = v2.to_vec();
    // 第一行：行长表后面第一个字节是控制字节，改成要照抄 200 个字节
    bad_run[32 + 2 * 10] = 200;
    assert!(decode(&bad_run).is_err());
    // 头里的宽与高大得离谱：不能先照它预留内存，也不能 panic
    let mut huge = v1.to_vec();
    huge[4..8].fill(0xFF);
    assert!(decode(&huge).is_err());
}

#[test]
#[cfg(feature = "retro")]
fn macpaint_from_netpbm_with_and_without_macbinary() {
    // 两个 MacPaint 都是 netpbm 的 pbmtomacp 写的（画布 576×720，图摆在正中，其余是白）。
    // dither.mac 是抖动的渐变加一条黑带与两条斜线，参考图是 netpbm 的 macptopbm 读回来的（ImageMagick 读出来也一样）
    let mac = fixture!("dither.mac");
    let d = super::decode_hint(mac, Some("mac")).unwrap();
    assert_eq!(d.format, "MacPaint");
    let (got, want) = (still(d), decode_still(fixture!("dither-mac-ref.png")));
    assert_eq!((got.w, got.h), (576, 720));
    assert!(got.px == want.px, "像素与 macptopbm 的不一样");
    // 棋盘：正中 16×8 的四块（左上角在 280,356），其余全白
    let b = still(super::decode_hint(fixture!("bilevel.mac"), Some("pntg")).unwrap());
    assert_eq!((b.w, b.h), (576, 720));
    let at = |x: usize, y: usize| b.px[y * b.w + x];
    assert_eq!(
        [at(282, 357), at(293, 357), at(282, 362), at(293, 362)],
        CHECKER
    );
    assert!([
        (0, 0),
        (575, 719),
        (279, 356),
        (296, 356),
        (280, 364),
        (100, 100)
    ]
    .into_iter()
    .all(|(x, y)| at(x, y) == WHITE));
    // 前面带着 MacBinary 头（文件类型 PNTG）的，不看扩展名也认得
    let mut wrapped = vec![0u8; 128];
    wrapped[1] = 4;
    wrapped[2..6].copy_from_slice(b"test");
    wrapped[65..69].copy_from_slice(b"PNTG");
    wrapped[69..73].copy_from_slice(b"MPNT");
    wrapped[83..87].copy_from_slice(&(mac.len() as u32).to_be_bytes());
    wrapped.extend(mac);
    assert!(decode_still(&wrapped).px == want.px);
}

#[test]
#[cfg(feature = "retro")]
fn macpaint_needs_its_extension_and_a_plausible_header() {
    let mac = fixture!("dither.mac");
    // 光看内容认不出，不给扩展名就不认
    assert!(matches!(decode(mac), Err(super::Error::Unrecognized)));
    // 叫 .mac 的别的东西（Maxima 的脚本、PDP-11 的汇编）不能当画来画
    let text = b"kill(all);\nf(x) := x^2;\n".repeat(60);
    assert!(super::decode_hint(&text, Some("mac")).is_err());
    // 被截断的、只剩头的都报错
    assert!(super::decode_hint(&mac[..mac.len() - 1], Some("mac")).is_err());
    assert!(super::decode_hint(&mac[..512], Some("mac")).is_err());
}

// ---------- Amiga 的 IFF ----------

/// IFF 的块：标识、大端长度、数据，长度是奇数的后面补一个字节。
#[cfg(feature = "retro")]
fn iff_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = tag.to_vec();
    v.extend((payload.len() as u32).to_be_bytes());
    v.extend(payload);
    if payload.len() % 2 == 1 {
        v.push(0);
    }
    v
}

#[cfg(feature = "retro")]
type IffChunks = Vec<([u8; 4], Vec<u8>)>;

/// 把一份 `FORM` 拆成类型与各个块（只拆一层）。
#[cfg(feature = "retro")]
fn iff_parts(data: &[u8]) -> ([u8; 4], IffChunks) {
    let kind = data[8..12].try_into().unwrap();
    let mut chunks = Vec::new();
    let mut at = 12;
    while at + 8 <= data.len() {
        let len = u32::from_be_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
        chunks.push((
            data[at..at + 4].try_into().unwrap(),
            data[at + 8..at + 8 + len].to_vec(),
        ));
        at += 8 + len + (len & 1);
    }
    (kind, chunks)
}

#[cfg(feature = "retro")]
fn iff_build(kind: &[u8; 4], chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = kind.to_vec();
    for (tag, payload) in chunks {
        body.extend(iff_chunk(tag, payload));
    }
    let mut v = b"FORM".to_vec();
    v.extend((body.len() as u32).to_be_bytes());
    v.extend(body);
    v
}

/// 对一份现成的 IFF 里叫 `tag` 的块动手：`edit` 收到块的数据，给出新的数据；给 `None` 就是把这个块去掉。
#[cfg(feature = "retro")]
fn iff_edit(data: &[u8], tag: &[u8; 4], edit: impl Fn(&[u8]) -> Option<Vec<u8>>) -> Vec<u8> {
    let (kind, chunks) = iff_parts(data);
    let chunks: IffChunks = chunks
        .into_iter()
        .filter_map(|(t, payload)| {
            if &t == tag {
                edit(&payload).map(|new| (t, new))
            } else {
                Some((t, payload))
            }
        })
        .collect();
    iff_build(&kind, &chunks)
}

/// 20 个字节的 BMHD。
#[cfg(feature = "retro")]
fn iff_bmhd(w: u16, h: u16, planes: u8, masking: u8, compression: u8, aspect: (u8, u8)) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend(w.to_be_bytes());
    v.extend(h.to_be_bytes());
    v.extend([0; 4]);
    v.extend([planes, masking, compression, 0]);
    v.extend([0, 0, aspect.0, aspect.1]);
    v.extend(w.to_be_bytes());
    v.extend(h.to_be_bytes());
    v
}

/// 解不出来时的原话。
#[cfg(feature = "retro")]
fn iff_error(data: &[u8]) -> String {
    match decode(data) {
        Err(super::Error::Failed(why)) => why,
        Err(super::Error::Unrecognized) => panic!("该认得这是 IFF，却说认不出"),
        Ok(_) => panic!("本该解不出来"),
    }
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_indexed_with_and_without_compression() {
    // 两份都是 netpbm 的 ppmtoilbm 写的 2 位面调色板图（一份 ByteRun1 压缩，一份原样），netpbm 的 ilbmtoppm 读回来是这张四象限图
    for (name, data) in [
        ("quad.iff", fixture!("quad.iff")),
        ("quad-raw.iff", fixture!("quad-raw.iff")),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "IFF ILBM", "{name}");
        // 10:11 的像素宽高比（netpbm 的默认）不值得说
        assert!(d.note.is_none(), "{name}");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_true_color_in_24_and_32_planes() {
    // 24 位的是 netpbm 写的；32 位的（后 8 个位面是透明度：绿 128、白 0）是按规范手写的，netpbm 不认 32 个位面，没有第三方的参照
    assert_quads(&decode_still(fixture!("quad-24bit.iff")), OPAQUE, 0);
    let b = decode_still(fixture!("quad-32bit.iff"));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_ham_in_6_and_8_planes() {
    // 渐变图是 netpbm 写的 HAM（灰度调色板，靠改分量上色），手写的一份按“高 4 位有值”的调色板、四种动作都用上；
    // 参考图是另外照规范写的 Python 读法解出来的（6 位的分量按 v*255/63 放大，4 位的按 v*17）。
    // netpbm 的 ilbmtoppm 读这三份，高 4 位（HAM8 是高 6 位）逐像素相同，只是它的放大办法略有出入
    for (name, data, reference) in [
        (
            "gradient-ham6",
            fixture!("gradient-ham6.iff"),
            fixture!("gradient-ham6-ref.png"),
        ),
        (
            "gradient-ham8",
            fixture!("gradient-ham8.iff"),
            fixture!("gradient-ham8-ref.png"),
        ),
        (
            "ham6-hand",
            fixture!("ham6-hand.iff"),
            fixture!("ham6-hand-ref.png"),
        ),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "IFF ILBM", "{name}");
        let (got, want) = (still(d), decode_still(reference));
        assert_eq!((got.w, got.h), (16, 8), "{name}");
        assert!(got.px == want.px, "{name}: 像素与参考不一样");
    }
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_extra_half_brite_computes_the_second_half_itself() {
    // 16×4 的图用满 64 个序号，调色板 32 种颜色；参考图是 netpbm 的 ilbmtoppm 读出来的
    let ehb = fixture!("ehb-all.iff");
    let want = decode_still(fixture!("ehb-all-ref.png"));
    let got = decode_still(ehb);
    assert_eq!((got.w, got.h), (16, 4));
    assert!(got.px == want.px, "与 ilbmtoppm 的不一样");
    // 后一半是前一半的一半亮度（左边两行是前 32 种，右边两行是后 32 种）
    let channel = |p: u32, shift: u32| (p >> shift) & 0xFF;
    for i in 0..32 {
        let (first, second) = (got.px[i], got.px[i + 32]);
        for shift in [0, 8, 16] {
            assert_eq!(
                channel(second, shift),
                channel(first, shift) >> 1,
                "序号 {i}"
            );
        }
    }
    // 有的程序把 64 种颜色都存进了 CMAP，后一半不一定是前一半的一半（这个文件就是），还是以前 32 种为准
    let padded = iff_edit(ehb, b"CMAP", |palette| {
        let mut v = palette.to_vec();
        v.extend([0xFF; 32 * 3]);
        Some(v)
    });
    assert!(decode_still(&padded).px == got.px);
    // 没有 CAMG 的老文件：6 个位面、调色板只有 32 种，只可能是 EHB
    let old = iff_edit(ehb, b"CAMG", |_| None);
    assert!(decode_still(&old).px == got.px);
    // 同样没有 CAMG 但调色板有 64 种，就是一张普通的 64 色图
    let plain = iff_edit(&padded, b"CAMG", |_| None);
    assert!(decode_still(&plain).px != got.px);
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_both_kinds_of_transparency() {
    // 遮罩位面（1 是不透明）与 BMHD 里的透明色序号，都是右下角的白色不要。
    // netpbm 的 ilbmtoppm -maskfile 写出来的遮罩与这里的透明像素是同一批
    for data in [fixture!("quad-mask.iff"), fixture!("quad-transparent.iff")] {
        let b = decode_still(data);
        assert!(!b.opaque);
        assert_quads(&b, [RED, BLUE, GREEN, 0], 0);
    }
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_pbm_from_deluxe_paint_on_the_pc() {
    // 逐像素一个字节的 PBM，压缩与原样各一份（按规范手写的；netpbm 的 ilbmtoppm 读出来也是这张四象限图）
    for data in [fixture!("quad-pbm.iff"), fixture!("quad-pbm-raw.iff")] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "IFF PBM");
        // 5:6 的像素宽高比（DOS 上 320×200 的常见值）不到值得说的程度
        assert!(d.note.is_none());
        assert_quads(&still(d), OPAQUE, 0);
    }
    // PBM 一行补到偶数个字节：宽 3，每行 3 个像素 + 1 个补位
    let pbm = |body: &[u8]| {
        iff_build(
            b"PBM ",
            &[
                (*b"BMHD", iff_bmhd(3, 2, 8, 0, 0, (1, 1))),
                (*b"CMAP", [0, 0, 0, 255, 0, 0, 0, 255, 0].to_vec()),
                (*b"BODY", body.to_vec()),
            ],
        )
    };
    let b = decode_still(&pbm(&[0, 1, 2, 9, 2, 1, 0, 9]));
    assert_eq!(b.px, [BLACK, RED, GREEN, GREEN, RED, BLACK]);
    // 补位的字节少了就是被截断
    assert!(iff_error(&pbm(&[0, 1, 2, 9, 2, 1, 0])).contains("截断"));
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_widens_a_4bit_palette_only_when_all_of_it_is_shifted() {
    // 早年的程序把 4 位的颜色存成 0xF0（高 4 位有值），整个调色板都是这样才放大成 0xFF
    assert_quads(&decode_still(fixture!("quad-shifted.iff")), OPAQUE, 0);
    // 有一个字节的低 4 位不是 0，说明这是 8 位的调色板，原样用
    let honest = iff_edit(fixture!("quad-shifted.iff"), b"CMAP", |palette| {
        let mut v = palette.to_vec();
        v[11] = 0xF1;
        Some(v)
    });
    let b = decode_still(&honest);
    assert_eq!(b.px[(6 * b.w) + 2], 0xFF00F000);
    assert_eq!(b.px[(6 * b.w) + 13], 0xFFF0F0F1);
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_width_that_is_not_a_multiple_of_16_and_the_pixel_aspect_note() {
    // 宽 13 的 3 位面图（每个位面行补到 2 个字节）；参考图是 netpbm 的 ilbmtoppm 读出来的。
    // 像素宽高比 44:26，信息条要说明按方形像素显示
    let d = decode(fixture!("odd-width.iff")).unwrap();
    let note = d.note.clone().expect("宽高比 44:26 该有说明");
    assert!(note.contains("44:26"), "{note}");
    let (got, want) = (still(d), decode_still(fixture!("odd-width-ref.png")));
    assert_eq!((got.w, got.h), (13, 5));
    assert!(got.px == want.px);
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_anim_shows_its_first_frame_and_says_so() {
    // ANIM 的第一帧是完整的 ILBM，后面的帧只是与前一帧的差，不去还原
    let d = decode(fixture!("frames.anim")).unwrap();
    assert_eq!(d.frames.len(), 1);
    assert!(d.note.as_deref().is_some_and(|n| n.contains("第一帧")));
    assert_quads(&still(d), OPAQUE, 0);
    // 里面没有 ILBM 的 ANIM
    let empty = iff_build(b"ANIM", &[(*b"ANHD", vec![0; 4])]);
    assert!(iff_error(&empty).contains("第一帧"));
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_warns_that_per_line_palettes_are_not_applied() {
    let d = decode(fixture!("quad-pchg.iff")).unwrap();
    let note = d.note.clone().expect("PCHG 该有说明");
    assert!(note.contains("PCHG"), "{note}");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_survives_the_oddities_real_files_have() {
    let quad = fixture!("quad.iff");
    let want = decode_still(quad).px;
    // 块的长度是奇数、后面补了字节；FORM 的长度比文件小（后面还跟着别的）；文件后面拖着没用的字节
    let mut odd = iff_parts(quad).1;
    odd.insert(1, (*b"NAME", b"abc".to_vec()));
    let mut data = iff_build(b"ILBM", &odd);
    data[4..8].copy_from_slice(&40u32.to_be_bytes());
    data.extend([0xAB; 7]);
    assert!(decode_still(&data).px == want);
    // BODY 比要用的长（后面多了几个字节）
    let longer = iff_edit(quad, b"BODY", |body| {
        let mut v = body.to_vec();
        v.extend([1, 2, 3]);
        Some(v)
    });
    assert!(decode_still(&longer).px == want);
    // BODY 在 CMAP 之前也行
    let (kind, mut chunks) = iff_parts(quad);
    chunks.reverse();
    assert!(decode_still(&iff_build(&kind, &chunks)).px == want);
    // 没有调色板：按序号给一把灰度（0、85、170、255）
    let gray = iff_edit(fixture!("quad-raw.iff"), b"CMAP", |_| None);
    let b = decode_still(&gray);
    assert_eq!(
        [b.px[0], b.px[15], b.px[6 * b.w], b.px[6 * b.w + 13]],
        [0xFF000000, 0xFF555555, 0xFFAAAAAA, 0xFFFFFFFF]
    );
    // 序号比调色板里的颜色数大：画成黑色
    let short = iff_edit(fixture!("quad-raw.iff"), b"CMAP", |palette| {
        Some(palette[..6].to_vec())
    });
    let b = decode_still(&short);
    assert_eq!(
        [b.px[0], b.px[15], b.px[6 * b.w], b.px[6 * b.w + 13]],
        [RED, BLUE, BLACK, BLACK]
    );
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_byte_run_may_run_across_the_end_of_a_row() {
    // 规范说游程不跨位面行，个别程序写出来的文件会跨：1 个位面、宽 8（一行 2 个字节）、2 行，
    // 一个游程把 4 个字节都填成 0xFF，两行全是 1
    let file = |compression: u8, body: &[u8]| {
        iff_build(
            b"ILBM",
            &[
                (*b"BMHD", iff_bmhd(8, 2, 1, 0, compression, (1, 1))),
                (*b"CMAP", vec![0, 0, 0, 255, 255, 255]),
                (*b"BODY", body.to_vec()),
            ],
        )
    };
    let b = decode_still(&file(1, &[0xFD, 0xFF]));
    assert!(b.px.iter().all(|&p| p == WHITE));
    // 控制字节 -128 什么也不做；字节不够就是被截断
    let b = decode_still(&file(1, &[0x80, 0xFD, 0xFF, 0x80]));
    assert!(b.px.iter().all(|&p| p == WHITE));
    assert!(iff_error(&file(1, &[0xFE, 0xFF])).contains("截断"));
    assert!(iff_error(&file(0, &[0xFF, 0xFF, 0xFF])).contains("截断"));
}

#[test]
#[cfg(feature = "retro")]
fn ilbm_refuses_what_it_cannot_show() {
    let quad = fixture!("quad.iff");
    let (kind, chunks) = iff_parts(quad);
    // ACBM 认得，说明为什么打不开；别的 IFF（声音之类）不是图
    assert!(iff_error(&iff_build(b"ACBM", &chunks)).contains("ACBM"));
    assert!(matches!(
        decode(&iff_build(b"8SVX", &chunks)),
        Err(super::Error::Unrecognized)
    ));
    // 直接色、不认的压缩与遮罩方式、位面数
    let mut dcol = chunks.clone();
    dcol.push((*b"DCOL", vec![0; 4]));
    assert!(iff_error(&iff_build(&kind, &dcol)).contains("DCOL"));
    let with_bmhd = |edit: &dyn Fn(&mut Vec<u8>)| {
        iff_edit(quad, b"BMHD", |bmhd| {
            let mut v = bmhd.to_vec();
            edit(&mut v);
            Some(v)
        })
    };
    assert!(iff_error(&with_bmhd(&|v| v[10] = 2)).contains("压缩方式 2"));
    assert!(iff_error(&with_bmhd(&|v| v[9] = 4)).contains("遮罩方式 4"));
    assert!(iff_error(&with_bmhd(&|v| v[8] = 12)).contains("12 个位面"));
    assert!(iff_error(&with_bmhd(&|v| v[8] = 0)).contains("只有调色板"));
    // 零宽、巨大的尺寸（不能照着它先去占内存，也不能 panic）
    assert!(decode(&with_bmhd(&|v| v[0..2].fill(0))).is_err());
    assert!(decode(&with_bmhd(&|v| v[0..4].fill(0xFF))).is_err());
    // 20000×13000 没超过像素数的上限，可是几十个字节的数据撑不起它：不会先去占内存
    // （内存紧张的机器上会在更前面就被挡下，所以只看有没有报错）
    assert!(decode(&with_bmhd(
        &|v| v[0..4].copy_from_slice(&[0x4E, 0x20, 0x32, 0xC8])
    ))
    .is_err());
    // PBM 每像素只能是 8 位
    let pbm = iff_edit(fixture!("quad-pbm.iff"), b"BMHD", |bmhd| {
        let mut v = bmhd.to_vec();
        v[8] = 4;
        Some(v)
    });
    assert!(iff_error(&pbm).contains("PBM"));
    // 缺块
    assert!(iff_error(&iff_edit(quad, b"BMHD", |_| None)).contains("BMHD"));
    assert!(iff_error(&iff_edit(quad, b"BODY", |_| None)).contains("BODY"));
    assert!(iff_error(&iff_edit(quad, b"BMHD", |b| Some(b[..19].to_vec()))).contains("BMHD"));
    // 被截断：BODY 的数据不够、整份只剩一个头
    let cut = &quad[..quad.len() - 3];
    assert!(iff_error(cut).contains("截断"));
    assert!(decode(&quad[..20]).is_err());
    assert!(decode(&quad[..12]).is_err());
}

// ---------- Mac PICT ----------

#[test]
#[cfg(feature = "retro")]
fn pict_written_by_imagemagick_and_netpbm() {
    // 两份都是只有 4 种颜色的 8 位调色板图（PackBitsRect）：一份 ImageMagick 7 写的，一份 netpbm 的 ppmtopict 写的。
    // ImageMagick 读自己写的那份、读出来与这里一样
    for (name, data) in [
        ("quad.pict", fixture!("quad.pict")),
        ("quad-netpbm.pict", fixture!("quad-netpbm.pict")),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "PICT", "{name}");
        assert!(d.note.is_none(), "{name}");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "retro")]
fn pict_direct_pixels_with_and_without_alpha() {
    // ImageMagick 7 写的 32×16 渐变图（颜色多于 256 种，所以是 DirectBitsRect、按分量打包），一份不透明、一份带渐变的 Alpha。
    // ImageMagick 读不了 Alpha，带 Alpha 的这份靠它写出来的结构核对：Alpha 在最前面的一个色面里。
    // 参考图是写成 PICT 之前的 PNG，一个像素也不差
    for (name, data, reference) in [
        (
            "gradient-24bit",
            fixture!("gradient-24bit.pict"),
            fixture!("gradient-pict-ref.png"),
        ),
        (
            "gradient-alpha",
            fixture!("gradient-alpha.pict"),
            fixture!("gradient-a-pict-ref.png"),
        ),
    ] {
        let got = decode_still(data);
        let want = decode_still(reference);
        assert_eq!((got.w, got.h), (32, 16), "{name}");
        assert_eq!(got.opaque, want.opaque, "{name}");
        assert_eq!(got.px, want.px, "{name}");
    }
    assert!(!decode_still(fixture!("gradient-alpha.pict")).opaque);
}

#[test]
#[cfg(feature = "retro")]
fn pict_with_a_quicktime_jpeg() {
    // ImageMagick 的 `-compress JPEG`：先是 QuickTime 的 JPEG（指令 0x8200），后面跟一块像素全是 0 的空白位图，
    // 给不认 QuickTime 的程序看。这块空白不能盖掉 JPEG；ImageMagick 读这份，像素与这里逐个相同
    let d = decode(fixture!("quad-jpeg.pict")).unwrap();
    assert_eq!(d.format, "PICT");
    assert!(d.note.is_none());
    assert_quads(&still(d), OPAQUE, 6);
}

#[test]
#[cfg(feature = "retro")]
fn pict_hand_written_pixel_layouts() {
    // 现成的工具不会写的像素排列，按规范用小脚本手写：2 位调色板、不打包的 4 位（BitsRect）、每行字节数占 2 个字节的 8 位、
    // 16 位（原样与按字打包）、32 位（原样、去掉空位的 24 位）、没有 512 字节的头的。像素都是那张四象限图
    for (name, data) in [
        ("hand-2bit.pict", fixture!("hand-2bit.pict")),
        ("hand-4bit-raw.pict", fixture!("hand-4bit-raw.pict")),
        ("hand-8bit-wide.pict", fixture!("hand-8bit-wide.pict")),
        ("hand-16bit.pict", fixture!("hand-16bit.pict")),
        ("hand-16bit-raw.pict", fixture!("hand-16bit-raw.pict")),
        ("hand-32bit-raw.pict", fixture!("hand-32bit-raw.pict")),
        ("hand-24bit-packed.pict", fixture!("hand-24bit-packed.pict")),
        ("hand-24bit-nohdr.pict", fixture!("hand-24bit-nohdr.pict")),
    ] {
        let d = decode(data).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(d.format, "PICT", "{name}");
        assert!(d.note.is_none(), "{name}");
        assert_quads(&still(d), OPAQUE, 0);
    }
    // 黑白位图（1 是黑）：2×2 一格的棋盘、左上角是黑的；一份 96 宽打包的，一份 16 宽第一版的
    for (name, data, width) in [
        ("hand-bilevel.pict", fixture!("hand-bilevel.pict"), 96),
        ("hand-bilevel-v1.pict", fixture!("hand-bilevel-v1.pict"), 16),
    ] {
        let d = decode(data).unwrap();
        assert_eq!(d.format, "PICT", "{name}");
        let b = still(d);
        assert_eq!((b.w, b.h), (width, 8), "{name}");
        for (i, &p) in b.px.iter().enumerate() {
            let (x, y) = (i % b.w, i / b.w);
            let want = if (x / 2 + y / 2) % 2 == 0 {
                BLACK
            } else {
                WHITE
            };
            assert_eq!(p, want, "{name}: ({x}, {y})");
        }
    }
    // 带 Alpha 的 32 位：按分量打包（Alpha 的色面在最前）与原样的（每个像素 Alpha、红、绿、蓝）
    for data in [fixture!("hand-alpha.pict"), fixture!("hand-alpha-raw.pict")] {
        let b = decode_still(data);
        assert!(!b.opaque);
        assert_quads(&b, WITH_ALPHA, 1);
    }
}

// ---------- 柯达 Photo CD ----------

#[test]
#[cfg(feature = "retro")]
fn photo_cd_base_level_from_pillows_tests() {
    // Pillow 测试图里的 hopper.pcd：只有 Base 一级（768×512）。颜色本来就是花的，Pillow 与 ImageMagick 解出来也一样。
    // 参考是另写的独立实现（numpy，按柯达的公式算颜色）算出来的一块：从 (224, 96) 起 96×64，逐像素相同
    let d = decode(fixture!("hopper.pcd")).unwrap();
    assert_eq!(d.format, "PCD");
    assert!(d.note.is_none());
    let got = still(d);
    assert_eq!((got.w, got.h), (768, 512));
    assert!(got.opaque);
    let want = decode_still(fixture!("hopper-pcd-crop.png"));
    assert_eq!((want.w, want.h), (96, 64));
    for y in 0..want.h {
        let start = (96 + y) * got.w + 224;
        assert_eq!(
            got.px[start..start + want.w],
            want.px[y * want.w..(y + 1) * want.w],
            "第 {y} 行"
        );
    }
}

#[test]
#[cfg(feature = "retro")]
fn photo_cd_cut_short_shows_the_levels_that_are_whole() {
    // Base/16 从 0x2000 起 192×128×3/2 字节，Base/4 从 0xB800 起 384×256×3/2 字节，Base 从 0x30000 起
    let data = fixture!("hopper.pcd");
    for (keep, w, h) in [
        (0x30000, 384, 256),
        (0xB800 + 147_456 - 1, 192, 128),
        (0x2000 + 36_864, 192, 128),
    ] {
        let d = decode(&data[..keep]).unwrap();
        assert!(
            d.note.as_deref().is_some_and(|n| n.contains("截断")),
            "{keep}：{:?}",
            d.note
        );
        let b = still(d);
        assert_eq!((b.w, b.h), (w, h), "{keep}");
    }
    // 连最小的一级都不全，或者连旋转的字节都没读到
    for keep in [0, 100, 0x800, 0xE02, 0x2000, 0x2000 + 36_864 - 1] {
        assert!(decode(&data[..keep]).is_err(), "{keep}");
    }
}

// ---------- SVG ----------

/// 矢量图按长边 2048 渲染：这张 16x8 的图放大 128 倍。
#[cfg(any(feature = "svg", feature = "pdf"))]
const SVG_SCALE: usize = 128;

#[test]
#[cfg(feature = "svg")]
fn svg_from_hand_illustrator_and_inkscape() {
    // 手写的；照 Illustrator 导出的样子（BOM、外部 DTD 的 DOCTYPE、CSS 类、enable-background）；
    // Inkscape 1.4 写的（sodipodi/inkscape 命名空间与 namedview）
    for (name, data) in [
        ("quad.svg", fixture!("quad.svg")),
        ("quad-illustrator.svg", fixture!("quad-illustrator.svg")),
        ("quad-inkscape.svg", fixture!("quad-inkscape.svg")),
    ] {
        let d = decode(data).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert_eq!(d.format, "SVG", "{name}");
        assert!(d.note.is_none(), "{name}");
        assert_quads_scaled(&still(d), SVG_SCALE, OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "svg")]
fn svg_keeps_transparency() {
    let b = decode_still(fixture!("quad-a.svg"));
    assert!(!b.opaque);
    assert_quads_scaled(&b, SVG_SCALE, WITH_ALPHA, 1);
}

#[test]
#[cfg(feature = "svg")]
fn svgz_from_python_and_inkscape() {
    for (name, data) in [
        ("quad.svgz", fixture!("quad.svgz")),
        ("quad-inkscape.svgz", fixture!("quad-inkscape.svgz")),
    ] {
        let d = super::decode_hint(data, Some("svgz")).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert_eq!(d.format, "SVG", "{name}");
        assert_quads_scaled(&still(d), SVG_SCALE, OPAQUE, 0);
    }
    // 压缩过的 SVG 看不出内容，只在扩展名说它是 SVG 时才认
    assert!(super::decode_hint(fixture!("quad.svgz"), None).is_err());
    assert!(super::decode_hint(fixture!("quad.svgz"), Some("gz")).is_err());
}

#[test]
#[cfg(feature = "svg")]
fn a_designers_svg_matches_inkscape() {
    // design.svg（200x100 的画布，渐变、径向渐变、剪切路径、遮罩、图案、高斯模糊、虚线描边、
    // 内嵌 PNG、符号复用）用 Inkscape 1.4 渲染成 2048x1024：整张图与我们的平均差不到 0.2/255，
    // 差得多的只有边缘的抗锯齿；下面的点是在 Inkscape 的图上读的（预乘 ARGB）
    const POINTS: &[(&str, usize, usize, u32)] = &[
        ("线性渐变 12%", 102, 256, 0xFFDF0020),
        ("线性渐变 50%", 256, 256, 0xFF7F0080),
        ("线性渐变 88%", 409, 256, 0xFF2000DF),
        ("径向渐变中心", 768, 256, 0xFFFEFEFE),
        ("径向渐变半程", 870, 256, 0xFF7F7F7F),
        ("圆外", 532, 20, 0),
        ("剪切路径之内", 1280, 256, 0xFFFFCC00),
        ("剪切路径之外", 1095, 71, 0),
        ("遮罩左端", 1556, 256, 0x0A00000A),
        ("遮罩中间", 1792, 256, 0x80000080),
        ("遮罩右端", 2027, 256, 0xF40000F4),
        ("图案的条纹", 122, 768, 0xFF00A000),
        ("图案的空隙", 71, 768, 0),
        ("模糊的中心", 768, 768, 0xFE000000),
        ("模糊之外", 532, 532, 0),
        ("虚线的一段", 1107, 908, 0xFFFF0000),
        ("内嵌 PNG 左上", 1669, 655, 0xFFFF0000),
        ("内嵌 PNG 右上", 1832, 655, 0xFF0000FF),
        ("内嵌 PNG 左下", 1669, 737, 0xFF00FF00),
        ("内嵌 PNG 右下", 1832, 737, 0xFFFFFFFF),
        ("符号复用", 1914, 870, 0xFFFF00FF),
        ("空白处", 20, 20, 0),
    ];
    let b = decode_still(fixture!("design.svg"));
    assert_eq!((b.w, b.h), (2048, 1024));
    for &(what, x, y, expect) in POINTS {
        let got = b.px[y * b.w + x];
        assert!(
            near(got, expect, 2),
            "{what}：得到 {got:#010X}，期望 {expect:#010X}"
        );
    }
}

// ---------- PDF ----------

#[test]
#[cfg(feature = "pdf")]
fn pdf_vector_art_from_inkscape_and_a_jpeg_from_pillow() {
    // quad.pdf：Inkscape 1.4 写的矢量图；img-rgb.pdf：Pillow 写的，里面是一张 JPEG 图像（有损，所以放宽容差）
    for (name, data, tol) in [
        ("quad.pdf", fixture!("quad.pdf"), 0),
        ("img-rgb.pdf", fixture!("img-rgb.pdf"), 10),
    ] {
        let d = decode(data).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert_eq!(d.format, "PDF", "{name}");
        assert!(d.note.is_none(), "{name}：{:?}", d.note);
        assert!(!d.paged, "{name}");
        let b = still(d);
        assert!(b.opaque, "{name}：PDF 的页面是纸白底，不透明");
        assert_quads_scaled(&b, SVG_SCALE, OPAQUE, tol);
    }
}

#[test]
#[cfg(feature = "pdf")]
fn pdf_cmyk_jpeg_is_converted_like_pdfium() {
    // img-cmyk.pdf：Pillow 写的 CMYK JPEG（Adobe 那样反着存，PDF 里带 /Decode [1 0 1 0 1 0 1 0]）。
    // PDFium 画出来是 (238,29,35) (46,48,146) (0,164,79) (253,253,254)，我们差不到 3 级
    let b = decode_still(fixture!("img-cmyk.pdf"));
    assert_quads_scaled(
        &b,
        SVG_SCALE,
        [0xFFEE1D23, 0xFF2E3092, 0xFF00A44F, 0xFFFDFDFE],
        4,
    );
}

#[test]
#[cfg(feature = "pdf")]
fn a_designers_pdf_matches_pdfium() {
    // design.pdf 是 Inkscape 1.4 把上面那张 design.svg 导出的（渐变、径向渐变、剪切路径、遮罩、图案、
    // 模糊、虚线描边、内嵌 PNG、符号复用，纸的大小 150×75 点）。下面的点取自 PDFium 画的 2048×1024 的图，
    // 我们的差不到 2 级；透明处在 PDF 里是纸白
    const POINTS: &[(&str, usize, usize, u32)] = &[
        ("线性渐变 12%", 102, 256, 0xFFE0001F),
        ("线性渐变 50%", 256, 256, 0xFF80007F),
        ("线性渐变 88%", 409, 256, 0xFF2200DD),
        ("径向渐变中心", 768, 256, WHITE),
        ("径向渐变半程", 870, 256, 0xFF808080),
        ("圆外", 532, 20, WHITE),
        ("剪切路径之内", 1280, 256, 0xFFFFCC00),
        ("剪切路径之外", 1095, 71, WHITE),
        ("遮罩左端", 1556, 256, 0xFFF5F5FF),
        ("遮罩中间", 1792, 256, 0xFF8080FF),
        ("遮罩右端", 2027, 256, 0xFF0B0BFF),
        ("图案的条纹", 122, 768, 0xFF00A000),
        ("图案的空隙", 71, 768, WHITE),
        ("模糊的中心", 768, 768, 0xFF000000),
        ("模糊之外", 532, 532, WHITE),
        ("虚线的一段", 1107, 908, RED),
        ("内嵌 PNG 左上", 1669, 655, RED),
        ("内嵌 PNG 右上", 1832, 655, BLUE),
        ("内嵌 PNG 左下", 1669, 737, GREEN),
        ("内嵌 PNG 右下", 1832, 737, WHITE),
        ("符号复用", 1914, 870, 0xFFFF00FF),
        ("空白处", 20, 20, WHITE),
    ];
    let b = decode_still(fixture!("design.pdf"));
    assert_eq!((b.w, b.h), (2048, 1024));
    for &(what, x, y, expect) in POINTS {
        let got = b.px[y * b.w + x];
        assert!(
            near(got, expect, 3),
            "{what}：得到 {got:#010X}，期望 {expect:#010X}"
        );
    }
}

#[test]
#[cfg(feature = "pdf")]
fn pdf_text_with_embedded_cjk_and_latin_fonts() {
    // cjk.pdf 是 Edge（Chromium）打印出来的，嵌了微软雅黑与 Times New Roman 的子集。
    // 下面几块区域里深色（亮度低于 100）像素的个数是 PDFium 数的，我们差不到 2%：字形一样，只是抗锯齿不同
    let d = decode(fixture!("cjk.pdf")).unwrap();
    assert_eq!(d.format, "PDF");
    assert!(
        d.note.is_none(),
        "字体都嵌在文件里，不该有缺字的说明：{:?}",
        d.note
    );
    let b = still(d);
    assert_eq!((b.w, b.h), (2048, 1028));
    let ink = |(x0, y0, x1, y1): (usize, usize, usize, usize)| {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| (b.px[y * b.w + x] >> 16 & 0xFF) < 100)
            .count()
    };
    for (what, area, expect) in [
        ("第一行的拉丁字母", (120, 190, 400, 330), 6068),
        ("“看图”两个汉字", (415, 200, 625, 320), 8041),
        ("第二行的 Times", (120, 420, 860, 520), 9876),
    ] {
        let got = ink(area);
        assert!(
            got.abs_diff(expect) * 100 <= expect * 8,
            "{what}：深色像素 {got} 个，PDFium 数出 {expect} 个"
        );
    }
    assert_eq!(ink((0, 640, 2048, 1028)), 0, "下半页是空白");
}

#[test]
#[cfg(feature = "pdf")]
fn pdf_encryption_an_open_password_is_refused_an_owner_password_is_not() {
    // 两份都是手工按 RC4-40 的标准安全处理器写的（PDFium 核对过）：locked.pdf 的打开密码是 secret，
    // owner-only.pdf 只设了所有者密码（限制权限），打开密码是空的
    match decode(fixture!("locked.pdf")) {
        Err(super::Error::Failed(why)) => {
            assert!(
                why.starts_with("PDF: ") && why.contains("打开密码"),
                "{why}"
            );
        }
        other => panic!("{:?}", other.map(|d| d.format)),
    }
    let b = decode_still(fixture!("owner-only.pdf"));
    assert_eq!((b.w, b.h), (2048, 1024));
    // 左下角 100×50 点的红块
    assert_eq!(b.px[800 * b.w + 500], RED);
    assert_eq!(b.px[200 * b.w + 1500], WHITE);
}

// ---------- EPS ----------

#[test]
#[cfg(feature = "eps")]
fn eps_tiff_preview_behind_a_dos_header() {
    // quad-tiff.eps：ImageMagick 的 EPT: 写的（DOS 二进制头、PostScript、调色板 TIFF 预览）
    let d = decode(fixture!("quad-tiff.eps")).unwrap();
    assert_eq!(d.format, "EPS");
    assert!(
        d.note.as_deref().is_some_and(|note| note.contains("预览")),
        "{:?}",
        d.note
    );
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
#[cfg(feature = "eps")]
fn eps_epsi_previews_in_the_styles_of_ghostscript_and_netpbm() {
    // quad-epsi.eps：照 Ghostscript 的 ps2epsi.ps 写的（8 位，0 是白，一行数据一行十六进制）；
    // quad-epsi1.eps：照 netpbm 的 pbmtoepsi.c 写的（1 位，1 是黑，一行折成两行，数据后面带 %%EndImage）。
    // 都是灰度图，自上而下：红、蓝、绿的亮度分别是 76、29、150
    let b = decode_still(fixture!("quad-epsi.eps"));
    assert_quads(&b, [0xFF4C4C4C, 0xFF1D1D1D, 0xFF969696, WHITE], 0);
    let b = decode_still(fixture!("quad-epsi1.eps"));
    assert_quads(&b, [BLACK, BLACK, WHITE, WHITE], 0);
}

#[test]
#[cfg(feature = "eps")]
fn eps_xmp_thumbnail_is_the_last_resort() {
    // quad-xmp.eps：照 Illustrator 的写法，XMP 里带一张 16×8 的 JPEG 缩略图（base64 里的换行是 &#xA;）
    let d = decode(fixture!("quad-xmp.eps")).unwrap();
    assert_eq!(d.format, "EPS");
    assert!(
        d.note
            .as_deref()
            .is_some_and(|note| note.contains("缩略图")),
        "{:?}",
        d.note
    );
    assert!(d.jpeg_orientation.is_none());
    assert_quads(&still(d), OPAQUE, 16);
}

#[test]
#[cfg(feature = "eps")]
fn eps_without_any_preview_is_refused_with_the_reason() {
    // quad-noprev.eps：ImageMagick 的 EPS: 写的纯 PostScript，没有预览
    match decode(fixture!("quad-noprev.eps")) {
        Err(super::Error::Failed(why)) => {
            assert!(
                why.starts_with("EPS: ") && why.contains("没有预览"),
                "{why}"
            );
        }
        other => panic!("{:?}", other.map(|d| d.format)),
    }
}

// ---------- TIFF ----------

#[test]
#[cfg(feature = "tiff")]
fn tiff_lzw_and_deflate() {
    assert_quads(&decode_still(fixture!("lzw.tif")), OPAQUE, 0);
    assert_quads(&decode_still(fixture!("deflate.tif")), OPAQUE, 0);
}

#[test]
fn a_tbi_is_a_jpeg_under_another_name() {
    // 淘宝图片（TBI）本质是改了后缀的 JPEG：扩展名只管让它进得了文件夹的列表，打开靠文件头
    assert!(super::is_image_ext("TBI"));
    let d = super::decode_hint(fixture!("p3.jpg"), Some("tbi")).unwrap();
    assert_eq!(d.format, "JPEG");
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (16, 8));
}

#[test]
fn an_mpo_shows_its_first_jpeg_and_the_old_jfif_names_open() {
    // quad.mpo 是 Pillow 写的立体照片：两张 16×8 的 JPEG 首尾相接，第一张（主图）是四象限图，第二张全黑
    let mpo = fixture!("quad.mpo");
    assert_eq!(
        mpo.windows(3).filter(|w| *w == [0xFF, 0xD8, 0xFF]).count(),
        2
    );
    for ext in ["mpo", "jif", "jfi", "jpg"] {
        assert!(super::is_image_ext(ext), "{ext}");
        let d = super::decode_hint(mpo, Some(ext)).unwrap();
        assert_eq!(d.format, "JPEG");
        // 只显示主图：后面那张全黑的不是第二帧，也不会盖掉主图
        assert_quads(&still(d), OPAQUE, 8);
    }
    // 认的是文件头，不看扩展名
    assert_quads(&decode_still(mpo), OPAQUE, 8);
}

#[test]
fn a_lossless_rotation_of_an_mpo_leaves_one_plain_jpeg() {
    // MPO 里的“多图索引”记着第二张图的位置，转了第一张之后那些位置就不对了：无损变换要把它扔掉，
    // 写出来的是单张的普通 JPEG（见 `lossless::meta`），不能留着一个指向别处的索引
    let out = crate::lossless::transform(fixture!("quad.mpo"), crate::lossless::Orient::ROTATE_CW)
        .unwrap()
        .data;
    assert_eq!(
        out.windows(3).filter(|w| *w == [0xFF, 0xD8, 0xFF]).count(),
        1
    );
    assert!(!out.windows(4).any(|w| w == b"MPF\0"));
    let b = decode_still(&out);
    assert_eq!((b.w, b.h), (8, 16));
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_palette() {
    // Pillow 写的 8 位调色板（未压缩与 LZW）。tiff 库不认调色板，由我们自己读颜色表
    for data in [fixture!("quad-pal.tif"), fixture!("quad-pal-lzw.tif")] {
        let d = super::tiff::decode(data).unwrap();
        assert_eq!(d.format, "TIFF");
        assert_quads(&still(d), OPAQUE, 0);
    }
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_pages() {
    // 都是 Pillow 写的：三页 RGB、三页 1 位 Group 4（传真常见）、两页尺寸不同
    let d = decode(fixture!("pages3.tif")).unwrap();
    assert!(d.paged);
    let firsts: Vec<u32> = d.frames.iter().map(|f| f.bmp.px[0]).collect();
    assert_eq!(firsts, [RED, GREEN, BLUE]);

    let d = decode(fixture!("pages-bilevel.tif")).unwrap();
    assert!(d.paged);
    let firsts: Vec<u32> = d.frames.iter().map(|f| f.bmp.px[0]).collect();
    assert_eq!(firsts, [BLACK, WHITE, BLACK]);

    // 16×8 的红页与 32×24 的绿页：统一成 32×24，小的靠左上角
    let d = decode(fixture!("pages-mixed.tif")).unwrap();
    assert!(d.paged);
    let (a, b) = (&d.frames[0].bmp, &d.frames[1].bmp);
    assert_eq!((a.w, a.h, b.w, b.h), (32, 24, 32, 24));
    assert_eq!((a.px[0], a.px[16], a.px[8 * 32]), (RED, 0, 0));
    assert!(b.px.iter().all(|&p| p == GREEN));
}

#[test]
#[cfg(feature = "tiff")]
fn tiff_pages_can_be_taken_one_at_a_time() {
    // 单独取一页：画布是这一页自己的大小（整份载入时才统一成最大的）
    let mixed = fixture!("pages-mixed.tif");
    assert_eq!(super::page_count_bytes(mixed, "x.tif"), Ok(2));
    let first = super::load_bytes_page(mixed, "x.tif", 0).unwrap();
    let second = super::load_bytes_page(mixed, "x.tif", 1).unwrap();
    let (a, b) = (&first.frames[0].bmp, &second.frames[0].bmp);
    assert_eq!((a.w, a.h, b.w, b.h), (16, 8, 32, 24));
    assert!(a.px.iter().all(|&p| p == RED));
    assert!(b.px.iter().all(|&p| p == GREEN));
    assert_eq!(second.doc.map(|d| (d.index, d.count)), Some((1, 2)));

    let firsts = |data: &[u8]| -> Vec<u32> {
        (0..3)
            .map(|n| {
                super::load_bytes_page(data, "x.tif", n).unwrap().frames[0]
                    .bmp
                    .px[0]
            })
            .collect()
    };
    assert_eq!(firsts(fixture!("pages3.tif")), [RED, GREEN, BLUE]);
    assert_eq!(firsts(fixture!("pages-bilevel.tif")), [BLACK, WHITE, BLACK]);

    // 越界说清一共几页；单页的 TIFF 没有第二页
    let why = super::load_bytes_page(mixed, "x.tif", 2).err().unwrap();
    assert_eq!(why, "只有 2 页，没有第 3 页");
    let single = fixture!("lzw.tif");
    assert_eq!(super::page_count_bytes(single, "x.tif"), Ok(1));
    assert!(super::load_bytes_page(single, "x.tif", 0)
        .unwrap()
        .doc
        .is_none());
    let why = super::load_bytes_page(single, "x.tif", 1).err().unwrap();
    assert_eq!(why, "只有 1 页，没有第 2 页");

    // 页数按文件头认，不是只看扩展名：叫 TIFF 的 JPEG 就是一页
    assert_eq!(
        super::page_count_bytes(fixture!("gradient.jpg"), "x.tif"),
        Ok(1)
    );
    // 扩展名不是分页的格式就不去读它，算 1 页
    for name in ["x.png", "x.dng", "x.cr2", "x"] {
        let pages = super::page_count_bytes(fixture!("pages3.tif"), name);
        assert_eq!(pages, Ok(1), "{name}");
    }
    // 交给系统解码的相机原片多半是 TIFF 的壳，不当文档：要不到别的页
    for name in ["x.dng", "x.cr2"] {
        let why = super::load_bytes_page(fixture!("pages3.tif"), name, 1);
        assert_eq!(
            why.err().as_deref(),
            Some("这个文件不是分页的文档"),
            "{name}"
        );
    }
    // 带 ICC 配置文件的页（Display P3）：单独取页同样换成 sRGB，与整份载入的结果一致
    let whole = super::load_bytes(fixture!("p3.tif"), "x.tif").unwrap();
    let page = super::load_bytes_page(fixture!("p3.tif"), "x.tif", 0).unwrap();
    assert_eq!(whole.frames[0].bmp.px, page.frames[0].bmp.px);
    assert!(
        page.meta.icc.is_none(),
        "换成 sRGB 之后不再带原来的配置文件"
    );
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
