//! PNG 的别的文字块（作者、标题、描述、AI 绘图的提示词……）：随元数据写回，读回来一字不差。

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::{encode, Format, Frame, Options};
use crate::codec;
use crate::meta::Metadata;

/// 每个像素颜色都不同的不透明图（逼编码器走真彩色路径，而不是索引色）。
fn photo(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn pair(keyword: &str, text: &str) -> (String, String) {
    (keyword.to_string(), text.to_string())
}

/// 带着这些文字块（别的元数据都没有）的编码参数。
fn carrying(texts: &[(&str, &str)]) -> Options {
    Options {
        meta: Some(Arc::new(Metadata {
            texts: texts.iter().map(|(k, v)| pair(k, v)).collect(),
            ..Metadata::default()
        })),
        ..Options::default()
    }
}

fn png_of(bmp: &Bitmap, opts: &Options) -> Vec<u8> {
    let frames = [Frame {
        bmp,
        delay: Duration::ZERO,
    }];
    encode(&frames, Format::Png, opts).unwrap()
}

fn decoded(bytes: &[u8], name: &str) -> codec::Decoded {
    codec::load_bytes(bytes, name).unwrap()
}

/// 读回来的别的文字块，按关键字排好（同一个文件里三种块是分开存的，顺序不作数）。
fn texts_of(bytes: &[u8]) -> Vec<(String, String)> {
    let mut texts = decoded(bytes, "x.png").meta.texts;
    texts.sort();
    texts
}

fn sorted(mut texts: Vec<(String, String)>) -> Vec<(String, String)> {
    texts.sort();
    texts
}

#[test]
fn other_text_chunks_come_back_whole() {
    let long_latin = "a long description, ".repeat(40);
    let long_cjk = "春眠不觉晓，处处闻啼鸟。".repeat(60);
    let given = [
        ("Title", "Sunset"),
        ("Author", "山田太郎"),
        ("Description", long_latin.as_str()),
        ("Copyright", "© 2026 café"),
        ("workflow", long_cjk.as_str()),
        ("multi", "第一行\n第二行\r\n第三行"),
    ];
    let bytes = png_of(&photo(24, 16), &carrying(&given));
    let want = given.iter().map(|(k, v)| pair(k, v)).collect();
    assert_eq!(texts_of(&bytes), sorted(want));
}

#[test]
fn text_goes_into_the_chunk_kind_that_suits_it() {
    let long_latin = "plain words ".repeat(40);
    let long_cjk = "春眠不觉晓".repeat(100);
    let bytes = png_of(
        &photo(24, 16),
        &carrying(&[
            ("Title", "Sunset"),          // 短的拉丁文字：tEXt
            ("Description", &long_latin), // 长的：zTXt，压缩
            ("Author", "山田太郎"),       // 装不进 Latin-1：iTXt
            ("Notes", &long_cjk),         // 又长又是中文：iTXt，压缩
        ]),
    );
    let reader = ::png::Decoder::new(Cursor::new(&bytes))
        .read_info()
        .unwrap();
    let info = reader.info();
    let plain: Vec<&str> = info
        .uncompressed_latin1_text
        .iter()
        .map(|c| c.keyword.as_str())
        .collect();
    let zipped: Vec<&str> = info
        .compressed_latin1_text
        .iter()
        .map(|c| c.keyword.as_str())
        .collect();
    let utf8: Vec<(&str, bool)> = info
        .utf8_text
        .iter()
        .map(|c| (c.keyword.as_str(), c.compressed))
        .collect();
    assert_eq!(plain, ["Title"]);
    assert_eq!(zipped, ["Description"]);
    assert_eq!(utf8, [("Author", false), ("Notes", true)]);
    // 压缩是真的：重复的文字压下去，文件比文字本身小得多
    assert!(bytes.len() < long_latin.len() + long_cjk.len() / 2);
}

#[test]
fn text_is_written_only_when_the_metadata_comes_along() {
    let bmp = photo(24, 16);
    let with = png_of(&bmp, &carrying(&[("Title", "Sunset")]));
    assert_eq!(texts_of(&with), [pair("Title", "Sunset")]);

    // 不带元数据（“保留 EXIF 与色彩配置”没勾）：一块也不写；注释是另一条路，照样能单独写
    let without = png_of(
        &bmp,
        &Options {
            comment: Some("note".to_string()),
            ..Options::default()
        },
    );
    let back = decoded(&without, "x.png");
    assert!(back.meta.texts.is_empty());
    assert_eq!(back.meta.comment.as_deref(), Some("note"));

    let plain = png_of(&bmp, &Options::default());
    assert_eq!(decoded(&plain, "x.png").meta, Metadata::default());
}

#[test]
fn the_comment_is_not_written_twice() {
    let opts = Options {
        meta: Some(Arc::new(Metadata {
            comment: Some("the real one".to_string()),
            texts: vec![
                pair("Comment", "stale"),
                pair("comment", "stale too"),
                pair("Title", "t"),
            ],
            ..Metadata::default()
        })),
        ..Options::default()
    };
    let back = decoded(&png_of(&photo(24, 16), &opts), "x.png");
    assert_eq!(back.meta.comment.as_deref(), Some("the real one"));
    assert_eq!(back.meta.texts, [pair("Title", "t")]);
}

#[test]
fn a_keyword_png_cannot_hold_skips_that_block_not_the_save() {
    let too_long = "k".repeat(80);
    let just_fits = "k".repeat(79);
    let bytes = png_of(
        &photo(24, 16),
        &carrying(&[
            ("", "empty keyword"),
            (&too_long, "80 characters"),
            ("标题", "not Latin-1"),
            ("bad\0key", "a NUL inside"),
            ("Good", "kept"),
            (&just_fits, "79 characters"),
        ]),
    );
    assert_eq!(
        texts_of(&bytes),
        sorted(vec![
            pair("Good", "kept"),
            pair(&just_fits, "79 characters")
        ])
    );
}

#[test]
fn nul_characters_in_text_are_dropped() {
    let bytes = png_of(
        &photo(24, 16),
        &carrying(&[("Title", "a\0b"), ("Notes", "春\0眠")]),
    );
    assert_eq!(
        texts_of(&bytes),
        [pair("Notes", "春眠"), pair("Title", "ab")]
    );
}

#[test]
fn indexed_and_gray_pngs_carry_text_too() {
    // 颜色不多的走索引色，灰度图走灰度：写文字块的路是同一条
    let two_colors = (0..64u32)
        .map(|i| if i % 2 == 0 { 0xFF_FF0000 } else { 0xFF_0000FF })
        .collect();
    let indexed = Bitmap::from_argb(8, 8, two_colors, true);
    let gray = Bitmap::from_gray8(8, 8, &(0..64).map(|i| i as u8 * 4).collect::<Vec<u8>>());
    for bmp in [indexed, gray] {
        let bytes = png_of(&bmp, &carrying(&[("Title", "t")]));
        assert_eq!(texts_of(&bytes), [pair("Title", "t")]);
    }
}

#[test]
fn a_saved_copy_keeps_what_it_was_given_and_can_be_saved_again() {
    // 读出来的文字块再原样交给编码器，如此往返几遍也不走样
    let long = "kept as it was, ".repeat(30);
    let given = [("Title", "海边"), ("Description", long.as_str())];
    let mut bytes = png_of(&photo(24, 16), &carrying(&given));
    for _ in 0..3 {
        let first = decoded(&bytes, "x.png");
        let again = Options {
            meta: Some(Arc::new(first.meta)),
            ..Options::default()
        };
        bytes = png_of(&first.frames[0].bmp, &again);
    }
    let want = given.iter().map(|(k, v)| pair(k, v)).collect();
    assert_eq!(texts_of(&bytes), sorted(want));
}

#[test]
fn keeps_texts_says_what_the_encoders_really_do() {
    // 另存为面板靠它决定“保留 EXIF、色彩配置与文字说明”要不要为这种图亮着：说有就得真有
    let bmp = photo(20, 20);
    let opts = carrying(&[("Title", "t")]);
    for &format in Format::ALL {
        // AVIF 的解码走系统（WIC / ImageIO / libheif），codec 不一定在——商店的
        // AV1 扩展按用户安装，CI 的 runner 会话就没有。写一侧的真相（ravif 根本
        // 没有写文字块的机制）由 avif_output_is_not_affected_by_text_chunks 验。
        #[cfg(feature = "avif-out")]
        if format == Format::Avif {
            continue;
        }
        let frames = [Frame {
            bmp: &bmp,
            delay: Duration::ZERO,
        }];
        let bytes = encode(&frames, format, &opts).unwrap();
        let back = decoded(&bytes, &format!("x.{}", format.exts()[0]));
        assert_eq!(
            !back.meta.texts.is_empty(),
            format.keeps_texts(),
            "{format:?}"
        );
        if format.keeps_texts() {
            assert!(
                format.keeps_metadata(),
                "{format:?}: 文字块算元数据的一部分"
            );
        }
    }
}

#[cfg(feature = "avif-out")]
#[test]
fn avif_output_is_not_affected_by_text_chunks() {
    // ravif 没有写文字块的机制：带与不带，输出必须逐字节相同（ravif 的输出是
    // 确定的——16MP 级多线程编码两次逐字节一致，已实测）。比特流层面不依赖
    // 系统解码器。
    let bmp = photo(20, 20);
    let opts = carrying(&[("Title", "一段不会进文件的独特文字块标记zz42")]);
    let frames = [Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    }];
    let with = encode(&frames, Format::Avif, &opts).unwrap();
    let without = encode(&frames, Format::Avif, &Options::default()).unwrap();
    assert_eq!(with, without, "文字块不该影响 AVIF 输出");
}
