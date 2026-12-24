//! 量一量：按给定的格式与参数真编码一遍，得到保存时会写出的文件大小；
//! 画面会因此改变的格式（JPEG 的压缩损失、GIF 的 256 色……）再解码回来，
//! 让用户在动手保存之前就看到压缩之后的样子。

use super::{encode_picture, Encoded, Format, Options};
use crate::codec;
use crate::picture::Picture;

/// 超过这个像素数的图不做“压缩之后的样子”：多一份解码出来的图（连同缩略金字塔）
/// 要吃掉几百兆内存。大小照量不误。
const MAX_PREVIEW_PIXELS: usize = 40_000_000;

/// 量出来的结果。
pub struct Measured {
    /// 编码出来的字节数，就是真保存时会写出的文件大小。
    pub bytes: u64,
    /// 编码再解码回来的图（尺寸与原图相同）；没要、这种格式不改变画面、或图太大时没有。
    pub preview: Option<Picture>,
    /// 无损保存时，为了让变换不留破绽而切掉的宽、高（像素，按画面上看到的方向）；没切或不是无损保存为 `None`。
    pub cut: Option<(usize, usize)>,
    /// 设了 JPEG 大小上限时实际用的质量（见 [`Encoded::quality`]）；没设为 `None`。
    pub quality: Option<u8>,
}

/// 按 `opts` 存成这种格式，画面会变吗？
///
/// JPEG 有压缩损失、GIF 要量化成 256 色，一定会变；PNG 与 BMP 只在要求了颜色数
/// （[`Options::colors`]）时才会变——颜色多的画面要减色；BMP 另外不支持透明，
/// 图里真有透明处（`translucent`）时也会变（透明处要垫上背景色）。
pub fn changes_pixels(format: Format, translucent: bool, opts: &Options) -> bool {
    match format {
        Format::Jpeg => true,
        #[cfg(feature = "gif")]
        Format::Gif => true,
        Format::Bmp => translucent || opts.colors.is_some(),
        Format::Png => opts.colors.is_some(),
        #[cfg(feature = "webp")]
        Format::Webp => !opts.webp_lossless,
        #[cfg(feature = "tiff")]
        Format::Tiff => false,
        // AVIF 输出目前只有有损（ravif 的 q100 也不是数学无损）
        #[cfg(feature = "avif-out")]
        Format::Avif => true,
    }
}

/// 这张图值不值得（内存上担不担得起）再解码一份来预览。
fn small_enough_to_preview(pic: &Picture) -> bool {
    (pic.w * pic.h) as usize <= MAX_PREVIEW_PIXELS
}

/// 把 `pic` 按 `format` 与 `opts` 编码（和真保存走同一条路，所以大小分毫不差），
/// `preview` 为真且画面会变时顺带解码回来。
///
/// 解码回来的那一步出了岔子（不该发生）不算失败：大小还是量到了，只是没有预览。
pub fn measure(
    pic: &Picture,
    frame: usize,
    format: Format,
    opts: &Options,
    preview: bool,
) -> Result<Measured, String> {
    let Encoded {
        bytes,
        cut,
        quality,
    } = encode_picture(pic, frame, format, opts)?;
    let len = bytes.len() as u64;
    // 无损保存量的就是重做出来的那个文件：画面一个像素也不变，没有“压缩之后的样子”可看
    let lossless = opts.lossless && format == Format::Jpeg;
    let wanted = preview
        && !lossless
        && changes_pixels(format, pic.translucent(), opts)
        && small_enough_to_preview(pic);
    if !wanted {
        return Ok(Measured {
            bytes: len,
            preview: None,
            cut,
            quality,
        });
    }
    let name = format!("preview.{}", format.exts()[0]);
    let preview = codec::load_bytes(&bytes, &name)
        .ok()
        .map(Picture::from_decoded)
        // 尺寸对不上的图盖不到原图上，宁可不要
        .filter(|back| (back.w, back.h) == (pic.w, pic.h));
    Ok(Measured {
        bytes: len,
        preview,
        cut: None,
        quality,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use pikna_raster::Bitmap;

    use super::*;
    use crate::codec::{Decoded, Frame};
    use crate::i18n::{with_lang, Lang};
    use crate::picture;

    /// 渐变加一点杂点的“照片”：JPEG 的质量高低会让它的大小差出一大截。
    fn photo(w: usize, h: usize, opaque: bool) -> Picture {
        let mut seed = 0x9E37_79B9_u32;
        let px = (0..w * h)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 24) as i32 % 24 - 12;
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let r = (x * 255 / w as i32 + noise).clamp(0, 255) as u32;
                let g = (y * 255 / h as i32 + noise).clamp(0, 255) as u32;
                let b = ((x + y) * 255 / (w + h) as i32 - noise).clamp(0, 255) as u32;
                let a = if opaque { 255 } else { 200 };
                // 预乘：颜色分量先乘以不透明度
                let m = |c: u32| c * a / 255;
                (a << 24) | (m(r) << 16) | (m(g) << 8) | m(b)
            })
            .collect();
        still(Bitmap::from_argb(w, h, px, opaque))
    }

    fn still(bmp: Bitmap) -> Picture {
        Picture::from_decoded(Decoded::of(
            vec![Frame {
                bmp,
                delay: Duration::ZERO,
            }],
            "TEST",
            None,
        ))
    }

    fn jpeg_at(quality: u8) -> Options {
        Options {
            jpeg_quality: quality,
            ..Options::default()
        }
    }

    /// 两张同样大小的图平均每个像素的色差（0..=255）。
    fn mean_error(a: &Picture, b: &Picture) -> f64 {
        let (a, b) = (a.frames[0].pyr.base(), b.frames[0].pyr.base());
        let total: u64 =
            a.px.iter()
                .zip(&b.px)
                .map(|(&p, &q)| {
                    [16, 8, 0]
                        .iter()
                        .map(|s| ((p >> s) & 255).abs_diff((q >> s) & 255) as u64)
                        .sum::<u64>()
                })
                .sum();
        total as f64 / (a.px.len() * 3) as f64
    }

    #[test]
    fn the_size_is_exactly_what_saving_would_write() {
        let pic = photo(64, 48, true);
        for &format in Format::ALL {
            let measured = measure(&pic, 0, format, &Options::default(), true).unwrap();
            let written = encode_picture(&pic, 0, format, &Options::default())
                .unwrap()
                .bytes;
            assert_eq!(measured.bytes, written.len() as u64, "{format:?}");
        }
    }

    #[test]
    fn formats_that_keep_every_pixel_have_no_preview() {
        let pic = photo(40, 30, true);
        let mut lossless = vec![Format::Png];
        #[cfg(feature = "webp")]
        lossless.push(Format::Webp);
        #[cfg(feature = "tiff")]
        lossless.push(Format::Tiff);
        // 不透明的图存成 BMP 也一个像素都不变
        lossless.push(Format::Bmp);
        for format in lossless {
            let measured = measure(&pic, 0, format, &Options::default(), true).unwrap();
            assert!(measured.preview.is_none(), "{format:?}");
            assert!(
                !changes_pixels(format, false, &Options::default()),
                "{format:?}"
            );
        }
    }

    #[cfg(feature = "webp")]
    #[test]
    fn lossy_webp_has_a_preview_because_it_changes_pixels() {
        let pic = photo(40, 30, true);
        let lossy = Options {
            webp_lossless: false,
            ..Options::default()
        };
        assert!(changes_pixels(Format::Webp, false, &lossy));
        let measured = measure(&pic, 0, Format::Webp, &lossy, true).unwrap();
        assert!(measured.preview.is_some());
        assert!(!changes_pixels(Format::Webp, false, &Options::default()));
    }

    fn colors(n: u16) -> Options {
        Options {
            colors: Some(n),
            ..Options::default()
        }
    }

    #[test]
    fn asking_for_fewer_colours_is_what_makes_png_and_bmp_change_the_picture() {
        let pic = photo(48, 36, true);
        for format in [Format::Png, Format::Bmp] {
            assert!(changes_pixels(format, false, &colors(16)), "{format:?}");
            let measured = measure(&pic, 0, format, &colors(16), true).unwrap();
            let back = measured.preview.expect("减了色，画面变了");
            assert!(mean_error(&pic, &back) > 1.0, "{format:?}：16 色该看得出");
            // 颜色数越少，文件越小
            let few = measure(&pic, 0, format, &colors(4), false).unwrap().bytes;
            let many = measure(&pic, 0, format, &colors(256), false).unwrap().bytes;
            assert!(few < many, "{format:?}：{few} < {many}");
        }
        // GIF 本来就总是会变，与颜色数无关
        #[cfg(feature = "gif")]
        assert!(changes_pixels(Format::Gif, false, &Options::default()));
        // 不透明的 BMP 不要求颜色数就不变；要求了才变
        assert!(!changes_pixels(Format::Bmp, false, &Options::default()));
    }

    #[test]
    fn a_preview_of_a_reduced_png_has_at_most_that_many_colours() {
        let pic = photo(60, 40, true);
        let measured = measure(&pic, 0, Format::Png, &colors(8), true).unwrap();
        let back = measured.preview.unwrap();
        let mut seen: Vec<u32> = back.frames[0].pyr.base().px.clone();
        seen.sort_unstable();
        seen.dedup();
        assert!(seen.len() <= 8, "{} 种颜色", seen.len());
    }

    #[test]
    fn a_jpeg_preview_shows_the_picture_after_compression() {
        let pic = photo(96, 64, true);
        let rough = measure(&pic, 0, Format::Jpeg, &jpeg_at(5), true).unwrap();
        let fine = measure(&pic, 0, Format::Jpeg, &jpeg_at(95), true).unwrap();
        assert!(rough.bytes < fine.bytes, "{} < {}", rough.bytes, fine.bytes);
        let (rough_pic, fine_pic) = (rough.preview.unwrap(), fine.preview.unwrap());
        assert_eq!((rough_pic.w, rough_pic.h), (96.0, 64.0));
        // 压得越狠离原图越远，而且确实和原图不一样
        let (e_rough, e_fine) = (mean_error(&pic, &rough_pic), mean_error(&pic, &fine_pic));
        assert!(e_rough > e_fine, "{e_rough} > {e_fine}");
        assert!(e_rough > 1.0, "质量 5 应该肉眼可见地失真：{e_rough}");
    }

    #[test]
    fn no_preview_is_decoded_unless_asked_for() {
        let pic = photo(32, 32, true);
        let measured = measure(&pic, 0, Format::Jpeg, &jpeg_at(50), false).unwrap();
        assert!(measured.preview.is_none());
        assert!(measured.bytes > 0);
    }

    #[test]
    fn bmp_only_changes_the_picture_where_there_is_transparency() {
        assert!(!changes_pixels(Format::Bmp, false, &Options::default()));
        assert!(changes_pixels(Format::Bmp, true, &Options::default()));
        let clear = photo(24, 24, false);
        assert!(clear.translucent());
        let measured = measure(&clear, 0, Format::Bmp, &Options::default(), true).unwrap();
        let back = measured.preview.expect("透明处垫上背景色，画面变了");
        assert!(back.frames[0].pyr.base().opaque);
        assert!(mean_error(&clear, &back) > 0.0);
    }

    #[cfg(feature = "gif")]
    #[test]
    fn an_animation_saved_as_gif_previews_every_frame() {
        let frame = |argb: u32| Frame {
            bmp: Bitmap::from_argb(8, 6, vec![argb; 48], true),
            delay: Duration::from_millis(80),
        };
        let anim = Picture::from_decoded(Decoded::of(
            vec![frame(0xFFFF0000), frame(0xFF00FF00), frame(0xFF0000FF)],
            "TEST",
            None,
        ));
        let measured = measure(&anim, 1, Format::Gif, &Options::default(), true).unwrap();
        assert_eq!(measured.preview.unwrap().frames.len(), 3);
        // 存成静态格式只算当前那一帧
        let one = measure(&anim, 1, Format::Png, &Options::default(), true).unwrap();
        let three = measure(&anim, 1, Format::Gif, &Options::default(), false).unwrap();
        assert!(one.bytes > 0 && three.bytes > 0);
    }

    #[test]
    fn a_format_that_cannot_hold_the_picture_reports_why() {
        // JPEG 最大 65535 像素宽
        let wide = picture::blank(65_536, 1);
        let err = measure(&wide, 0, Format::Jpeg, &Options::default(), true)
            .err()
            .expect("装不下");
        assert!(err.contains("65535"), "{err}");
    }

    #[test]
    fn the_reasons_a_format_refuses_are_given_in_english_when_asked_to() {
        with_lang(Lang::En, || {
            let why = |pic: &Picture, format: Format, opts: &Options| {
                measure(pic, 0, format, opts, false)
                    .err()
                    .expect("装不下或存不了")
            };
            let wide = picture::blank(65_536, 1);
            assert_eq!(
                why(&wide, Format::Jpeg, &Options::default()),
                "JPEG images can be at most 65535×65535, but this one is 65536×1"
            );
            #[cfg(feature = "gif")]
            assert_eq!(
                why(&wide, Format::Gif, &Options::default()),
                "GIF images can be at most 65535×65535, but this one is 65536×1"
            );
            #[cfg(feature = "webp")]
            assert_eq!(
                why(
                    &picture::blank(16_385, 1),
                    Format::Webp,
                    &Options::default()
                ),
                "WebP images can be at most 16384×16384, but this one is 16385×1"
            );
            // 要求无损，却没有 JPEG 来源
            assert_eq!(
                why(&photo(64, 48, true), Format::Jpeg, &lossless()),
                "this image isn’t a JPEG that has only been rotated or flipped"
            );
        });
    }

    #[test]
    fn huge_pictures_are_measured_without_a_preview() {
        let small = picture::blank(100, 100);
        assert!(small_enough_to_preview(&small));
        // 不真去分配：只验证门槛按像素数算
        let w = (MAX_PREVIEW_PIXELS / 1000 + 1) as f64;
        let mut huge = picture::blank(1, 1);
        (huge.w, huge.h) = (w, 1000.0);
        assert!(!small_enough_to_preview(&huge));
    }

    fn lossless() -> Options {
        Options {
            lossless: true,
            ..Options::default()
        }
    }

    /// 把 fixture 存成临时文件并像程序那样打开（带 JPEG 来源）。
    fn opened(tag: &str, bytes: &[u8]) -> (std::path::PathBuf, Picture) {
        let dir = std::env::temp_dir().join(format!("pikna-measure-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jpg");
        std::fs::write(&path, bytes).unwrap();
        let pic = Picture::load(&crate::source::Source::file(&path)).expect("能打开");
        (dir, pic)
    }

    #[test]
    fn lossless_needs_a_jpeg_origin_and_says_so_otherwise() {
        let plain = photo(64, 48, true);
        let err = measure(&plain, 0, Format::Jpeg, &lossless(), true)
            .err()
            .expect("没有来源，没法无损");
        assert!(err.contains("不是只经过旋转"), "{err}");
        assert!(encode_picture(&plain, 0, Format::Jpeg, &lossless()).is_err());
        // 目标不是 JPEG 时这个要求不适用：照常编码
        let png = measure(&plain, 0, Format::Png, &lossless(), false).unwrap();
        assert!(png.bytes > 0 && png.cut.is_none());
    }

    #[test]
    fn a_lossless_measurement_is_the_rewritten_file_and_has_no_preview() {
        let (dir, pic) = opened(
            "size",
            include_bytes!("../../tests/lossless/b420-48x32.jpg"),
        );
        let measured = measure(&pic, 0, Format::Jpeg, &lossless(), true).unwrap();
        assert!(measured.preview.is_none(), "无损保存没有“压缩之后的样子”");
        assert_eq!(measured.cut, None, "48×32 整块对齐，一点不切");
        let written = encode_picture(&pic, 0, Format::Jpeg, &lossless())
            .unwrap()
            .bytes;
        assert_eq!(measured.bytes, written.len() as u64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lossless_measurement_reports_how_much_the_picture_loses() {
        let (dir, pic) = opened("cut", include_bytes!("../../tests/lossless/b420-61x45.jpg"));
        let flipped = crate::edit::EditOp::FlipH.apply_to(&pic);
        let measured = measure(&flipped, 0, Format::Jpeg, &lossless(), false).unwrap();
        assert_eq!(measured.cut, Some((13, 0)));
        // 转 90° 之后宽高对调，切掉的是画面上的宽或高，按看到的方向说
        let turned = crate::edit::EditOp::RotateRight.apply_to(&pic);
        let measured = measure(&turned, 0, Format::Jpeg, &lossless(), false).unwrap();
        assert_eq!(measured.cut, Some((13, 0)), "{:?}", measured.cut);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
