//! 注释（JPEG、PNG、GIF）：写进去的、跟着元数据带走的、被明说的覆盖的，以及它和文件大小上限的关系。

use std::sync::Arc;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::{encode, jpeg, Format, Frame, Options};
use crate::codec;
use crate::lossless::MAX_COMMENT_BYTES;
use crate::meta::Metadata;

/// 每个像素颜色都不同的不透明图：压出来的文件有些分量，大小随质量变化明显。
fn photo(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

/// 装得下注释的格式：下面的测试对每一种都做一遍。
fn formats() -> Vec<Format> {
    Format::ALL
        .iter()
        .copied()
        .filter(|f| f.keeps_comment())
        .collect()
}

fn bytes_of(format: Format, opts: &Options) -> Vec<u8> {
    let bmp = photo(40, 30);
    let frames = [Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    }];
    encode(&frames, format, opts).unwrap()
}

fn decoded(bytes: &[u8]) -> codec::Decoded {
    codec::load_bytes(bytes, "x").unwrap()
}

/// 读回来的注释原文。
fn comment_of(bytes: &[u8]) -> Option<String> {
    decoded(bytes).meta.comment
}

fn carrying(comment: &str) -> Option<Arc<Metadata>> {
    Some(Arc::new(Metadata {
        comment: Some(comment.to_string()),
        ..Metadata::default()
    }))
}

fn says(text: &str) -> Options {
    Options {
        comment: Some(text.to_string()),
        ..Options::default()
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_comment_that_is_given_is_written_and_read_back_whole() {
    for format in formats() {
        for text in [
            "hello",
            "拍于海边，2026 年夏",
            "第一行\n第二行",
            "a",
            "café — déjà vu",
        ] {
            let bytes = bytes_of(format, &says(text));
            assert_eq!(
                comment_of(&bytes).as_deref(),
                Some(text),
                "{format:?} {text:?}"
            );
        }
    }
}

#[test]
fn the_comment_also_shows_among_the_notes() {
    // 看图软件的“说明”里也看得到：JPEG 与 GIF 的叫“注释”，PNG 沿用文字块的关键字
    for (format, name) in [
        (Format::Jpeg, "注释"),
        (Format::Png, "Comment"),
        #[cfg(feature = "gif")]
        (Format::Gif, "注释"),
    ] {
        let notes = decoded(&bytes_of(format, &says("拍于海边"))).meta.notes;
        assert_eq!(
            notes,
            [(name.to_string(), "拍于海边".to_string())],
            "{format:?}"
        );
    }
}

#[test]
fn nothing_is_written_unless_there_is_a_comment_to_write() {
    for format in formats() {
        let plain = bytes_of(format, &Options::default());
        assert_eq!(comment_of(&plain), None, "{format:?}");
        // 空串是“不要”，不会写出一个空的块
        assert_eq!(bytes_of(format, &says("")), plain, "{format:?}");
        // 只有空白也一样读不出来，而不是读出一条空白的注释
        assert_eq!(comment_of(&bytes_of(format, &says("  \n "))), None);
    }
}

#[test]
fn a_comment_goes_along_with_the_metadata_when_none_is_given() {
    for format in formats() {
        let kept = Options {
            meta: carrying("原来的注释"),
            ..Options::default()
        };
        assert_eq!(
            comment_of(&bytes_of(format, &kept)).as_deref(),
            Some("原来的注释"),
            "{format:?}"
        );
        // 不带元数据，注释也就不带
        assert_eq!(
            comment_of(&bytes_of(format, &Options::default())),
            None,
            "{format:?}"
        );
    }
}

#[test]
fn a_comment_that_is_given_beats_the_one_the_metadata_carries() {
    for format in formats() {
        let replaced = Options {
            meta: carrying("旧的"),
            comment: Some("新的".to_string()),
            ..Options::default()
        };
        assert_eq!(
            comment_of(&bytes_of(format, &replaced)).as_deref(),
            Some("新的"),
            "{format:?}"
        );
        // 明说“不要”：元数据里的也不带
        let removed = Options {
            meta: carrying("旧的"),
            comment: Some(String::new()),
            ..Options::default()
        };
        assert_eq!(comment_of(&bytes_of(format, &removed)), None, "{format:?}");
        // 没带元数据也能写
        assert_eq!(
            comment_of(&bytes_of(format, &says("光秃秃的图"))).as_deref(),
            Some("光秃秃的图"),
            "{format:?}"
        );
    }
}

#[test]
fn only_the_formats_with_room_for_a_comment_get_one() {
    for format in Format::ALL.iter().copied() {
        let with = bytes_of(format, &says("别处用不上"));
        let without = bytes_of(format, &Options::default());
        if format.keeps_comment() {
            assert_ne!(with, without, "{format:?}");
        } else {
            // 字节相等即完整证明：输出与没带注释时逐字节相同，注释不可能在里面。
            // 不再解码核对——AVIF 的解码走系统，codec 不一定在（CI 的 runner
            // 会话就没有 AV1 扩展，商店扩展是按用户装的），而解码能加的信息是零。
            assert_eq!(with, without, "{format:?}");
        }
    }
    // 三种都在：JPEG、PNG，还有（编进来的话）GIF
    assert!(Format::Jpeg.keeps_comment() && Format::Png.keeps_comment());
    assert!(!Format::Bmp.keeps_comment());
}

#[test]
fn the_comment_travels_from_one_format_to_the_next() {
    // 带着元数据转来转去，注释一字不差；每一站都从上一站的文件读
    let text = "拍于海边\n© 2026 某某摄影";
    let mut bytes = bytes_of(formats()[0], &says(text));
    for format in formats().into_iter().cycle().take(7) {
        let meta = Arc::new(decoded(&bytes).meta);
        let next = Options {
            meta: Some(meta),
            ..Options::default()
        };
        bytes = bytes_of(format, &next);
        assert_eq!(comment_of(&bytes).as_deref(), Some(text), "{format:?}");
    }
}

#[test]
fn a_comment_too_long_is_cut_on_a_character_the_same_way_everywhere() {
    // 一个字 3 字节：65533 不是 3 的倍数，只能留 21844 个字
    let long = "字".repeat(MAX_COMMENT_BYTES / 3 + 10);
    for format in formats() {
        let kept = comment_of(&bytes_of(format, &says(&long))).unwrap();
        assert_eq!(kept, "字".repeat(MAX_COMMENT_BYTES / 3), "{format:?}");
    }
    // NUL 装不进文件，去掉
    for format in formats() {
        let kept = comment_of(&bytes_of(format, &says("a\0b"))).unwrap();
        assert_eq!(kept, "ab", "{format:?}");
    }
}

#[test]
fn a_png_comment_is_a_text_chunk_named_comment() {
    // 西文用 tEXt：哪个读图软件都认
    let latin = bytes_of(Format::Png, &says("café"));
    assert!(contains(&latin, b"tEXt"));
    assert!(contains(&latin, b"Comment\0caf\xE9"));
    assert!(!contains(&latin, b"iTXt"));
    // 装不进 Latin-1 的（中文……）用 iTXt，UTF-8 原文
    let chinese = bytes_of(Format::Png, &says("拍于海边"));
    assert!(contains(&chinese, b"iTXt"));
    assert!(contains(&chinese, "拍于海边".as_bytes()));
    assert!(!contains(&chinese, b"tEXt"));
    // 没有注释就一个文字块也没有
    let plain = bytes_of(Format::Png, &Options::default());
    assert!(!contains(&plain, b"tEXt") && !contains(&plain, b"iTXt"));
}

#[test]
fn a_png_comment_does_not_disturb_the_exif_the_profile_and_the_picture() {
    let exif = vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    let meta = Arc::new(Metadata {
        exif: Some(exif.clone()),
        ..Metadata::default()
    });
    let plain = Options {
        meta: Some(meta.clone()),
        ..Options::default()
    };
    let noted = Options {
        meta: Some(meta),
        comment: Some("备注".to_string()),
        ..Options::default()
    };
    let (a, b) = (
        decoded(&bytes_of(Format::Png, &plain)),
        decoded(&bytes_of(Format::Png, &noted)),
    );
    assert_eq!(a.meta.exif, Some(exif));
    assert_eq!(b.meta.exif, a.meta.exif);
    assert_eq!(b.meta.comment.as_deref(), Some("备注"));
    assert_eq!(a.frames[0].bmp.px, b.frames[0].bmp.px);
}

#[cfg(feature = "gif")]
#[test]
fn a_gif_comment_sits_between_the_loop_block_and_the_first_frame() {
    let first = photo(24, 16);
    let second = Bitmap::from_argb(24, 16, vec![0xFF33_66CC; 24 * 16], true);
    let frames = [
        Frame {
            bmp: &first,
            delay: Duration::from_millis(80),
        },
        Frame {
            bmp: &second,
            delay: Duration::from_millis(120),
        },
    ];
    let opts = says("动画的注释");
    let bytes = encode(&frames, Format::Gif, &opts).unwrap();
    let find = |needle: &[u8]| bytes.windows(needle.len()).position(|w| w == needle);
    let (looping, note, control) = (
        find(b"NETSCAPE2.0").unwrap(),
        find(&[0x21, 0xFE]).unwrap(),
        find(&[0x21, 0xF9]).unwrap(),
    );
    assert!(
        looping < note && note < control,
        "{looping} {note} {control}"
    );
    // 动画不受影响，注释读得回来
    let back = decoded(&bytes);
    assert_eq!(back.frames.len(), 2);
    assert_eq!(back.meta.comment.as_deref(), Some("动画的注释"));
    // 没有注释的动画不多出那一块：比带注释的短了整整一块（块头 2 字节、子块长度 1 字节、内容、结束 1 字节）
    let plain = encode(&frames, Format::Gif, &Options::default()).unwrap();
    assert_eq!(bytes.len() - plain.len(), 2 + 1 + "动画的注释".len() + 1);
    assert_eq!(decoded(&plain).frames.len(), 2);
    assert_eq!(comment_of(&plain), None);
}

#[cfg(feature = "gif")]
#[test]
fn a_long_gif_comment_is_split_into_sub_blocks_and_put_back_together() {
    let text = "海".repeat(1000); // 3000 字节，要分十二个子块
    let bytes = bytes_of(Format::Gif, &says(&text));
    assert_eq!(comment_of(&bytes).as_deref(), Some(text.as_str()));
}

#[test]
fn a_size_limit_counts_the_comment_too() {
    let bmp = photo(96, 96);
    let top = Options {
        jpeg_quality: 90,
        ..Options::default()
    };
    let (plain, _) = jpeg::encode(&bmp, &top).unwrap();
    // 上限比不带注释的成品只宽一点：不带注释刚好装得下，带上 300 字节的注释就装不下了
    let limit = plain.len() as u64 + 100;
    let text = "字".repeat(100);
    let limited = |comment: Option<&str>| Options {
        jpeg_max_bytes: Some(limit),
        comment: comment.map(str::to_string),
        ..top.clone()
    };
    let (_, quality) = jpeg::encode(&bmp, &limited(None)).unwrap();
    assert_eq!(quality, Some(90), "没有注释，原来的质量就装得下");
    let (bytes, quality) = jpeg::encode(&bmp, &limited(Some(&text))).unwrap();
    assert!(
        bytes.len() as u64 <= limit,
        "{} 字节超出了上限 {limit}",
        bytes.len()
    );
    assert!(quality.is_some_and(|q| q < 90), "{quality:?}");
    assert_eq!(comment_of(&bytes).as_deref(), Some(text.as_str()));
}

#[test]
fn the_comment_does_not_disturb_the_exif_and_the_picture() {
    let exif = vec![
        b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    let meta = Arc::new(Metadata {
        exif: Some(exif.clone()),
        ..Metadata::default()
    });
    let plain = Options {
        meta: Some(meta.clone()),
        ..Options::default()
    };
    let noted = Options {
        meta: Some(meta),
        comment: Some("备注".to_string()),
        ..Options::default()
    };
    let (a, b) = (
        decoded(&bytes_of(Format::Jpeg, &plain)),
        decoded(&bytes_of(Format::Jpeg, &noted)),
    );
    assert_eq!(a.meta.exif, Some(exif));
    assert_eq!(b.meta.exif, a.meta.exif);
    assert_eq!(a.frames[0].bmp.px, b.frames[0].bmp.px);
}
