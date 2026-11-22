//! JPEG 注释：写进去的、跟着元数据带走的、被明说的覆盖的，以及它和文件大小上限的关系。

use std::sync::Arc;
use std::time::Duration;

use imago_raster::Bitmap;

use super::{encode, jpeg, Format, Frame, Options};
use crate::codec;
use crate::meta::Metadata;

/// 每个像素颜色都不同的不透明图：压出来的文件有些分量，大小随质量变化明显。
fn photo(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn bytes_of(format: Format, opts: &Options) -> Vec<u8> {
    let bmp = photo(40, 30);
    let frames = [Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    }];
    encode(&frames, format, opts).unwrap()
}

/// 读回来的注释原文。
fn comment_of(bytes: &[u8]) -> Option<String> {
    codec::load_bytes(bytes, "x.jpg").unwrap().meta.comment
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

#[test]
fn a_comment_that_is_given_is_written_and_read_back_whole() {
    for text in ["hello", "拍于海边，2026 年夏", "第一行\n第二行", "a"] {
        let bytes = bytes_of(Format::Jpeg, &says(text));
        assert_eq!(comment_of(&bytes).as_deref(), Some(text), "{text:?}");
    }
    // 看图软件的“说明”里也看得到
    let bytes = bytes_of(Format::Jpeg, &says("拍于海边"));
    let notes = codec::load_bytes(&bytes, "x.jpg").unwrap().meta.notes;
    assert_eq!(notes, [("注释".to_string(), "拍于海边".to_string())]);
}

#[test]
fn nothing_is_written_unless_there_is_a_comment_to_write() {
    assert_eq!(
        comment_of(&bytes_of(Format::Jpeg, &Options::default())),
        None
    );
    // 空串是“不要”，不会写出一个空的段
    let plain = bytes_of(Format::Jpeg, &Options::default());
    let empty = bytes_of(Format::Jpeg, &says(""));
    assert_eq!(empty, plain);
}

#[test]
fn a_comment_goes_along_with_the_metadata_when_none_is_given() {
    let kept = Options {
        meta: carrying("原来的注释"),
        ..Options::default()
    };
    assert_eq!(
        comment_of(&bytes_of(Format::Jpeg, &kept)).as_deref(),
        Some("原来的注释")
    );
    // 不带元数据，注释也就不带
    assert_eq!(
        comment_of(&bytes_of(Format::Jpeg, &Options::default())),
        None
    );
}

#[test]
fn a_comment_that_is_given_beats_the_one_the_metadata_carries() {
    let replaced = Options {
        meta: carrying("旧的"),
        comment: Some("新的".to_string()),
        ..Options::default()
    };
    assert_eq!(
        comment_of(&bytes_of(Format::Jpeg, &replaced)).as_deref(),
        Some("新的")
    );
    // 明说“不要”：元数据里的也不带
    let removed = Options {
        meta: carrying("旧的"),
        comment: Some(String::new()),
        ..Options::default()
    };
    assert_eq!(comment_of(&bytes_of(Format::Jpeg, &removed)), None);
    // 没带元数据也能写
    assert_eq!(
        comment_of(&bytes_of(Format::Jpeg, &says("光秃秃的图"))).as_deref(),
        Some("光秃秃的图")
    );
}

#[test]
fn only_jpeg_has_a_comment_to_write() {
    for format in Format::ALL.iter().copied().filter(|&f| f != Format::Jpeg) {
        let with = bytes_of(format, &says("别处用不上"));
        let without = bytes_of(format, &Options::default());
        assert_eq!(with, without, "{format:?}");
    }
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
        codec::load_bytes(&bytes_of(Format::Jpeg, &plain), "x.jpg").unwrap(),
        codec::load_bytes(&bytes_of(Format::Jpeg, &noted), "x.jpg").unwrap(),
    );
    assert_eq!(a.meta.exif, Some(exif));
    assert_eq!(b.meta.exif, a.meta.exif);
    assert_eq!(a.frames[0].bmp.px, b.frames[0].bmp.px);
}
