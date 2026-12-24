//! 元数据（EXIF、ICC）在编码与解码之间的往返。

use std::sync::Arc;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::{encode, Format, Frame, Options};
use crate::codec;
use crate::meta::testkit::icc_profile;
use crate::meta::Metadata;

/// 每个像素颜色都不同的不透明图（逼编码器走真彩色路径，而不是索引色）。
fn distinct(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn gray(w: usize, h: usize) -> Bitmap {
    Bitmap::from_gray8(
        w,
        h,
        &(0..w * h).map(|i| (i % 251) as u8).collect::<Vec<u8>>(),
    )
}

/// 只有一条“相机型号”之类的内容、方向已经是 1 的 EXIF（小端）：
/// 头 8 字节，1 个条目（方向 = 1），下一个 IFD 的偏移为 0，后面再跟一段私有数据。
fn exif(extra: usize) -> Vec<u8> {
    let mut t = vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    t.extend((0..extra).map(|i| (i % 253) as u8));
    t
}

fn meta(exif_extra: Option<usize>, icc: Option<Vec<u8>>) -> Arc<Metadata> {
    Arc::new(Metadata {
        exif: exif_extra.map(exif),
        icc,
        ..Metadata::default()
    })
}

fn with(meta: &Arc<Metadata>) -> Options {
    Options {
        meta: Some(meta.clone()),
        ..Options::default()
    }
}

fn bytes_of(bmp: &Bitmap, format: Format, opts: &Options) -> Vec<u8> {
    let frames = [Frame {
        bmp,
        delay: Duration::ZERO,
    }];
    encode(&frames, format, opts).unwrap()
}

fn decode(bytes: &[u8], format: Format) -> codec::Decoded {
    let name = format!("x.{}", format.exts()[0]);
    codec::load_bytes(bytes, &name).unwrap_or_else(|e| panic!("{format:?}: {e}"))
}

/// 能带 EXIF 与 ICC 的三种格式。
fn carriers() -> Vec<Format> {
    #[cfg_attr(not(feature = "webp"), allow(unused_mut))]
    let mut v = vec![Format::Png, Format::Jpeg];
    #[cfg(feature = "webp")]
    v.push(Format::Webp);
    v
}

#[test]
fn exif_and_profile_survive_the_trip_in_every_format_that_has_room() {
    let m = meta(Some(300), Some(icc_profile(b"RGB ", 3000, 0x5A)));
    let bmp = distinct(40, 30);
    for format in carriers() {
        let back = decode(&bytes_of(&bmp, format, &with(&m)), format);
        assert_eq!(back.meta.exif, m.exif, "{format:?}: EXIF");
        assert_eq!(back.meta.icc, m.icc, "{format:?}: ICC");
    }
}

#[cfg(feature = "webp")]
#[test]
fn lossy_webp_also_carries_exif_and_icc() {
    let m = meta(Some(300), Some(icc_profile(b"RGB ", 3000, 0x5A)));
    let mut opts = with(&m);
    opts.webp_lossless = false;
    let back = decode(
        &bytes_of(&distinct(40, 30), Format::Webp, &opts),
        Format::Webp,
    );
    assert_eq!(back.meta.exif, m.exif, "EXIF");
    assert_eq!(back.meta.icc, m.icc, "ICC");
}

#[cfg(feature = "avif-out")]
#[test]
fn avif_embeds_exif_verbatim_but_not_the_icc_profile() {
    let m = meta(Some(300), Some(icc_profile(b"RGB ", 3000, 0x5A)));
    let bytes = bytes_of(&distinct(40, 30), Format::Avif, &with(&m));
    // 解码走系统，有没有解码器各机器不一；直接在比特流里找载荷更稳。
    // EXIF 在 AVIF 里是一条 item：4 字节偏移头之后是 TIFF 原样字节。
    let exif = m.exif.as_ref().unwrap();
    assert!(
        bytes.windows(exif.len()).any(|w| w == exif.as_slice()),
        "EXIF 载荷没有原样进文件"
    );
    let icc = m.icc.as_ref().unwrap();
    assert!(
        !bytes.windows(icc.len()).any(|w| w == icc.as_slice()),
        "ICC 不该进文件：ravif 写不了，登记在 #24"
    );
}

#[test]
fn nothing_is_written_unless_asked() {
    let bmp = distinct(40, 30);
    for format in carriers() {
        let back = decode(&bytes_of(&bmp, format, &Options::default()), format);
        assert_eq!(back.meta, Metadata::default(), "{format:?}");
    }
}

#[test]
fn a_big_profile_is_split_over_several_jpeg_segments_and_comes_back_whole() {
    // 一段 APP2 最多装 64 KB：这份要拆成四段
    let icc = icc_profile(b"RGB ", 200_000, 0x33);
    let m = meta(None, Some(icc.clone()));
    let back = decode(
        &bytes_of(&distinct(24, 24), Format::Jpeg, &with(&m)),
        Format::Jpeg,
    );
    assert_eq!(back.meta.icc, Some(icc));
}

#[test]
fn an_exif_too_big_for_a_jpeg_segment_is_left_out_without_failing_the_save() {
    let m = meta(Some(70_000), Some(icc_profile(b"RGB ", 500, 1)));
    let back = decode(
        &bytes_of(&distinct(24, 24), Format::Jpeg, &with(&m)),
        Format::Jpeg,
    );
    assert_eq!(back.meta.exif, None);
    // 配置文件不受牵连
    assert_eq!(back.meta.icc, m.icc);
    // PNG 与 WebP 没有这个限制
    let png = decode(
        &bytes_of(&distinct(24, 24), Format::Png, &with(&m)),
        Format::Png,
    );
    assert_eq!(png.meta.exif, m.exif);
}

#[test]
fn a_profile_only_goes_with_a_picture_of_the_same_color_model() {
    let rgb_profile = meta(None, Some(icc_profile(b"RGB ", 400, 9)));
    let gray_profile = meta(None, Some(icc_profile(b"GRAY", 400, 9)));
    let cmyk_profile = meta(None, Some(icc_profile(b"CMYK", 400, 9)));
    for format in [Format::Png, Format::Jpeg] {
        let color = distinct(30, 30);
        let mono = gray(30, 30);
        let icc_of = |bmp: &Bitmap, m: &Arc<Metadata>| {
            decode(&bytes_of(bmp, format, &with(m)), format).meta.icc
        };
        assert_eq!(icc_of(&color, &rgb_profile), rgb_profile.icc, "{format:?}");
        assert_eq!(icc_of(&mono, &gray_profile), gray_profile.icc, "{format:?}");
        assert_eq!(
            icc_of(&mono, &rgb_profile),
            None,
            "{format:?}: 灰度图不配 RGB 配置文件"
        );
        assert_eq!(
            icc_of(&color, &gray_profile),
            None,
            "{format:?}: 彩色图不配灰度配置文件"
        );
        assert_eq!(
            icc_of(&color, &cmyk_profile),
            None,
            "{format:?}: CMYK 配置文件没有用武之地"
        );
    }
}

#[test]
fn an_indexed_png_still_carries_its_profile() {
    // 颜色不多的图在 PNG 里走索引色，那也是 RGB
    let px = (0..64u32)
        .map(|i| if i % 2 == 0 { 0xFF_FF0000 } else { 0xFF_0000FF })
        .collect();
    let bmp = Bitmap::from_argb(8, 8, px, true);
    let m = meta(Some(10), Some(icc_profile(b"RGB ", 400, 9)));
    let back = decode(&bytes_of(&bmp, Format::Png, &with(&m)), Format::Png);
    assert_eq!(back.meta.icc, m.icc);
    assert_eq!(back.meta.exif, m.exif);
}

#[test]
fn formats_without_room_for_metadata_still_save() {
    let m = meta(Some(100), Some(icc_profile(b"RGB ", 400, 9)));
    let bmp = distinct(20, 20);
    #[cfg_attr(not(any(feature = "gif", feature = "tiff")), allow(unused_mut))]
    let mut formats = vec![Format::Bmp];
    #[cfg(feature = "gif")]
    formats.push(Format::Gif);
    #[cfg(feature = "tiff")]
    formats.push(Format::Tiff);
    for format in formats {
        let back = decode(&bytes_of(&bmp, format, &with(&m)), format);
        assert_eq!(back.meta, Metadata::default(), "{format:?}");
    }
}

/// 把一段 JPEG 的 EXIF 方向标成 `orientation`（只带这一条标签）。
fn jpeg_turned(jpeg: &[u8], orientation: u16) -> Vec<u8> {
    codec::jpeg_with_orientation(jpeg, orientation)
}

#[test]
fn a_rotated_photo_is_not_rotated_a_second_time_after_conversion() {
    // 宽 40 高 24 的 JPEG，EXIF 方向 6（顺时针转 90°）：显示出来是 24 × 40
    let plain = bytes_of(&distinct(40, 24), Format::Jpeg, &Options::default());
    let tagged = jpeg_turned(&plain, 6);
    let first = decode(&tagged, Format::Jpeg);
    let shown = &first.frames[0].bmp;
    assert_eq!((shown.w, shown.h), (24, 40), "解码时已按方向摆正");

    // 带着元数据转成 PNG 与 JPEG：像素已经摆正，写出去的 EXIF 方向必须是 1
    let m = Arc::new(first.meta.clone());
    assert!(m.exif.is_some(), "EXIF 应当带出来了");
    for format in [Format::Png, Format::Jpeg] {
        let back = decode(&bytes_of(shown, format, &with(&m)), format);
        let b = &back.frames[0].bmp;
        assert_eq!((b.w, b.h), (24, 40), "{format:?}: 不能被再转一次");
    }
}

#[test]
fn keeps_metadata_says_what_the_encoders_really_do() {
    // 另存为面板靠它决定“保留 EXIF 与色彩配置”能不能勾：说有就得真有，说没有就是真没有
    let m = meta(Some(100), Some(icc_profile(b"RGB ", 400, 9)));
    let bmp = distinct(20, 20);
    for &format in Format::ALL {
        // AVIF 的解码走系统（WIC / ImageIO / libheif），EXIF 回不回得来取决于系统解码器，
        // 与写没写进去无关——写一侧的真相由 avif_embeds_exif_verbatim_but_not_the_icc_profile 验。
        #[cfg(feature = "avif-out")]
        if format == Format::Avif {
            continue;
        }
        let back = decode(&bytes_of(&bmp, format, &with(&m)), format);
        let kept = back.meta != Metadata::default();
        assert_eq!(kept, format.keeps_metadata(), "{format:?}");
    }
}

/// 去掉位置信息：写出的 EXIF 里没有 GPS，原图那份元数据原样不动。
#[test]
fn strip_location_erases_gps_but_keeps_the_rest() {
    let bmp = distinct(8, 8);
    let (tiff, _) = crate::meta::testkit::gps_exif();
    let m = Arc::new(Metadata {
        exif: Some(tiff.clone()),
        icc: Some(crate::meta::testkit::icc_profile(b"RGB ", 3000, 0x5A)),
        ..Metadata::default()
    });
    // 不抹：GPS 指针在写出的文件里
    let kept = bytes_of(&bmp, Format::Jpeg, &with(&m));
    assert!(
        kept.windows(2).any(|w| w == [0x25, 0x88]),
        "不抹时 GPS 指针标签（小端 0x8825→25 88）在"
    );
    // 抹：GPS 指针与坐标字节都不在，别的元数据还在
    let mut opts = with(&m);
    opts.strip_location = true;
    let stripped = bytes_of(&bmp, Format::Jpeg, &opts);
    assert_eq!(stripped.len(), kept.len(), "抹保长度");
    assert!(
        !stripped.windows(2).any(|w| w == [0x25, 0x88]),
        "GPS 指针标签（小端）没了"
    );
    assert!(
        !stripped.windows(4).any(|w| w == [35, 0, 0, 0]),
        "纬度数值没了"
    );
    assert!(
        stripped.windows(3).any(|w| w == b"Cam"),
        "别的 EXIF 字段还在"
    );
    assert!(
        stripped.windows(4).any(|w| w == b"acsp"),
        "ICC 配置文件还在"
    );
    // 原图那份元数据没动
    assert_eq!(m.exif.as_deref(), Some(tiff.as_slice()));
    // PNG 一样抹
    let stripped_png = bytes_of(&bmp, Format::Png, &opts);
    assert!(!stripped_png.windows(2).any(|w| w == [0x25, 0x88]));
}
