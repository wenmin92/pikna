//! XMP 与 IPTC 从文件里取出来：存放的位置因格式而异（JPEG 的 APP 段、WebP 的 `XMP ` 块……），
//! 取出来的原文一样，并且一路接到“详细信息”面板上。

use std::time::Duration;

#[cfg(feature = "webp")]
use image_webp::{ColorType, WebPEncoder};
use pikna_raster::Bitmap;

use super::jpeg;
#[cfg(feature = "webp")]
use super::webp;
use crate::encode::{encode, Format, Frame, Options};
use crate::meta::Metadata;
use crate::sheet::{self, File};

/// 一份带评分与标题的 XMP。
const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="5">
<dc:title><rdf:Alt><rdf:li xml:lang="x-default">XMP 里的标题</rdf:li></rdf:Alt></dc:title>
</rdf:Description></rdf:RDF></x:xmpmeta>"#;

/// IPTC：ObjectName（2:5）= “IPTC 里的标题”，Keywords（2:25）= “海”。
fn iptc() -> Vec<u8> {
    let mut out = Vec::new();
    for (number, value) in [(5u8, "IPTC 里的标题"), (25, "海")] {
        out.extend([0x1C, 2, number]);
        out.extend((value.len() as u16).to_be_bytes());
        out.extend(value.as_bytes());
    }
    out
}

/// APP13 的内容：`Photoshop 3.0` 加上一个装着 IPTC 的 `8BIM` 资源（0x0404）。
fn photoshop(iptc: &[u8]) -> Vec<u8> {
    let mut out = b"Photoshop 3.0\0".to_vec();
    out.extend(b"8BIM");
    out.extend(0x0404u16.to_be_bytes());
    out.extend([0, 0]);
    out.extend((iptc.len() as u32).to_be_bytes());
    out.extend(iptc);
    if iptc.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn small_jpeg() -> Vec<u8> {
    let bmp = Bitmap::from_argb(8, 8, vec![0xFF33_6699; 64], true);
    let frames = [Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    }];
    encode(&frames, Format::Jpeg, &Options::default()).unwrap()
}

/// 在文件头（SOI）后面插一个段。
fn with_segment(jpeg: &[u8], marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, marker]);
    out.extend((body.len() as u16 + 2).to_be_bytes());
    out.extend(body);
    out.extend(&jpeg[2..]);
    out
}

fn xmp_segment() -> Vec<u8> {
    [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), XMP.as_bytes()].concat()
}

/// 一段合法的扩展 XMP：前缀、32 位的标识、总长、本段的偏移，然后是内容。
fn extended_xmp_segment() -> Vec<u8> {
    let payload = b"<more/>";
    let mut out = b"http://ns.adobe.com/xmp/extension/\0".to_vec();
    out.extend([b'0'; 32]);
    out.extend((payload.len() as u32).to_be_bytes());
    out.extend(0u32.to_be_bytes());
    out.extend(payload);
    out
}

/// 只用内置的 JPEG 解码器：Windows 上它失败了系统解码器会兜底，那样测试就瞎了。
fn meta_of(jpeg: &[u8]) -> Metadata {
    jpeg::decode(jpeg).unwrap().meta
}

#[test]
fn a_jpeg_gives_up_its_xmp_and_iptc() {
    let jpeg = with_segment(&small_jpeg(), 0xE1, &xmp_segment());
    let jpeg = with_segment(&jpeg, 0xED, &photoshop(&iptc()));
    let meta = meta_of(&jpeg);
    assert_eq!(meta.xmp.as_deref(), Some(XMP.as_bytes()));
    assert_eq!(meta.iptc, Some(iptc()));
}

#[test]
fn a_jpeg_without_them_has_none() {
    let meta = meta_of(&small_jpeg());
    assert_eq!((meta.xmp, meta.iptc), (None, None));
}

#[test]
fn other_app_segments_are_not_mistaken_for_them() {
    let mut jpeg = small_jpeg();
    // 扩展 XMP 的前缀不同；别的 APP1 与没有 Photoshop 前缀的 APP13 也不是
    for (marker, body) in [
        (0xE1, extended_xmp_segment()),
        (0xE1, b"Exif\0\0II*\0".to_vec()),
        (0xED, [b"Adobe_CM".as_slice(), b"\0\0"].concat()),
        // Photoshop 的资源里没有 IPTC
        (
            0xED,
            [
                b"Photoshop 3.0\0".as_slice(),
                b"8BIM\x03\xED\0\0\0\0\0\x02ab",
            ]
            .concat(),
        ),
    ] {
        jpeg = with_segment(&jpeg, marker, &body);
    }
    let meta = meta_of(&jpeg);
    assert_eq!((meta.xmp, meta.iptc), (None, None));
}

#[test]
fn the_first_of_several_xmp_segments_is_the_one_that_counts() {
    let other = [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), b"<other/>"].concat();
    let jpeg = with_segment(&small_jpeg(), 0xE1, &other);
    let jpeg = with_segment(&jpeg, 0xE1, &xmp_segment());
    // 后插进去的排在前面
    let meta = meta_of(&jpeg);
    assert_eq!(meta.xmp.as_deref(), Some(XMP.as_bytes()));
}

#[cfg(feature = "webp")]
#[test]
fn a_webp_gives_up_its_xmp() {
    let mut out = Vec::new();
    let mut enc = WebPEncoder::new(&mut out);
    enc.set_xmp_metadata(XMP.as_bytes().to_vec());
    enc.encode(&[0x40; 8 * 8 * 3], 8, 8, ColorType::Rgb8)
        .unwrap();
    let meta = webp::decode(&out).unwrap().meta;
    assert_eq!(meta.xmp.as_deref(), Some(XMP.as_bytes()));
    assert_eq!(meta.iptc, None);
}

/// 一路接到面板：JPEG 里的 XMP 与 IPTC 变成“说明”一组里的行。
#[test]
fn what_a_jpeg_says_shows_up_in_the_details_panel() {
    let jpeg = with_segment(&small_jpeg(), 0xE1, &xmp_segment());
    let jpeg = with_segment(&jpeg, 0xED, &photoshop(&iptc()));
    let meta = meta_of(&jpeg);
    let file = File {
        name: "x.jpg",
        summary: "JPEG 8×8",
        bytes: None,
    };
    let panel = sheet::build(&file, &meta);
    let words = panel.groups.iter().find(|g| g.title == "说明").unwrap();
    let rows: Vec<(&str, &str)> = words
        .rows
        .iter()
        .map(|r| (r.label.as_str(), r.value.as_str()))
        .collect();
    // 标题以 XMP 为准；关键词只有 IPTC 有；评分只有 XMP 有
    assert_eq!(
        rows,
        [("标题", "XMP 里的标题"), ("关键词", "海"), ("评分", "5 星")]
    );
}
