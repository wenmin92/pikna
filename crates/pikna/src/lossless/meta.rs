//! 变换之后，随图带走的各种元数据要跟着改：方向、尺寸、分辨率，以及不再适用的缩略图。

use crate::codec::exif;

use super::{Jpeg, Orient, Segment};

const JFIF: &[u8] = b"JFIF\0";
const JFXX: &[u8] = b"JFXX\0";
const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const MPF: &[u8] = b"MPF\0";

/// 按刚做过的变换整理 `jpeg.segments`（尺寸取 `jpeg` 里现在的）。
pub fn adjust(jpeg: &mut Jpeg, orient: Orient) {
    let (width, height) = (jpeg.width, jpeg.height);
    jpeg.segments
        .retain_mut(|segment| keep(segment, orient, width, height));
}

/// 整理一个段，返回要不要留下。
fn keep(segment: &mut Segment, orient: Orient, width: usize, height: usize) -> bool {
    let data = &segment.data;
    match segment.marker {
        0xE0 if data.starts_with(JFIF) => {
            jfif(&mut segment.data, orient);
            true
        }
        // JFXX 扩展里装的是缩略图，转了之后就不对了
        0xE0 if data.starts_with(JFXX) => orient.is_none(),
        0xE1 if data.starts_with(EXIF) => exif_segment(segment, width, height),
        0xE1 if data.starts_with(XMP) => {
            xmp_upright(&mut segment.data);
            true
        }
        // 多图格式的索引：指向的后续图像我们不带走，索引留着只会指错
        0xE2 if data.starts_with(MPF) => false,
        _ => true,
    }
}

/// JFIF 头：横竖分辨率（密度）跟着转置对调，自带的缩略图去掉。
fn jfif(data: &mut Vec<u8>, orient: Orient) {
    if orient.is_none() || data.len() < 14 {
        return;
    }
    if orient.swaps_axes() {
        data.swap(8, 10);
        data.swap(9, 11);
    }
    data.truncate(14);
    data[12] = 0;
    data[13] = 0;
}

/// Exif：方向改成 1、尺寸标签改成现在的、掐断缩略图的链接。
/// 整理不了、又带着不是 1 的方向，就整段丢掉：留着只会让别的软件再转一次。
fn exif_segment(segment: &mut Segment, width: usize, height: usize) -> bool {
    match exif::portable(&segment.data) {
        Some(mut tiff) => {
            if exif::orientation(&tiff).is_some_and(|o| o != 1) {
                return false;
            }
            exif::set_pixel_dimensions(
                &mut tiff,
                u32::try_from(width).unwrap_or(u32::MAX),
                u32::try_from(height).unwrap_or(u32::MAX),
            );
            segment.data = [EXIF, &tiff].concat();
            true
        }
        None => exif::orientation(exif::tiff_data(&segment.data)).is_none_or(|o| o == 1),
    }
}

/// XMP 里也有一份方向（`tiff:Orientation`）：图像摆正之后改成 1，免得被认成还要转。
/// 只改那一个数字，长度不变。
fn xmp_upright(data: &mut [u8]) {
    const NAME: &[u8] = b"tiff:Orientation";
    let mut from = 0;
    while let Some(found) = find(&data[from..], NAME) {
        let mut at = from + found + NAME.len();
        // 属性写法 tiff:Orientation="6"，或元素写法 <tiff:Orientation>6</tiff:Orientation>
        match data.get(at) {
            Some(b'=') => {
                at += 1;
                if matches!(data.get(at), Some(b'"' | b'\'')) {
                    at += 1;
                } else {
                    from = at;
                    continue;
                }
            }
            Some(b'>') => at += 1,
            _ => {
                from = at;
                continue;
            }
        }
        if let (Some(&digit), Some(&after)) = (data.get(at), data.get(at + 1)) {
            if (b'2'..=b'8').contains(&digit) && !after.is_ascii_digit() {
                data[at] = b'1';
            }
        }
        from = at;
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// 把位置信息从序列化好的 JPEG 里原地抹掉（无损保存把原文件的元数据段原样带走，
/// 隐私敏感的部分在这里过一遍）：APP1 里 EXIF 的 GPS 子表、XMP 的位置字段，
/// APP13（Photoshop）里 IPTC 的地点字段。全部长度不变，扫不动了就停手。
pub fn strip_location(data: &mut [u8]) {
    if data.get(..2) != Some(&[0xFF, 0xD8]) {
        return;
    }
    // 先走出各段的位置（与 parse::Cursor 同一个走法），再逐段动手——读与写分开。
    let mut segments = Vec::new();
    let mut pos = 2;
    loop {
        while data.get(pos).is_some_and(|&b| b != 0xFF) {
            pos += 1;
        }
        while data.get(pos + 1) == Some(&0xFF) {
            pos += 1;
        }
        let Some(&m) = data.get(pos + 1) else {
            break;
        };
        pos += 2;
        if m == 0x00 || m == 0x01 || (0xD0..=0xD7).contains(&m) {
            continue;
        }
        // 扫描开始（0xDA）之后是熵编码的数据，元数据段不会再出现
        if m == 0xDA || m == 0xD9 {
            break;
        }
        let Some(len) = data
            .get(pos..pos + 2)
            .map(|b| usize::from(b[0]) << 8 | usize::from(b[1]))
            .filter(|&n| n >= 2)
        else {
            break;
        };
        let (start, end) = (pos + 2, pos + len);
        if data.get(start..end).is_none() {
            break;
        }
        segments.push((m, start, end));
        pos += len;
    }
    for (m, start, end) in segments {
        let body = &mut data[start..end];
        match m {
            // APP1：EXIF 或 XMP
            0xE1 if body.starts_with(EXIF) => {
                exif::strip_gps(&mut body[EXIF.len()..]);
            }
            0xE1 if body.starts_with(XMP) => {
                crate::meta::xmp::strip_location(&mut body[XMP.len()..]);
            }
            // APP13：Photoshop 资源里的 IPTC
            0xED if body.starts_with(b"Photoshop 3.0\0") => {
                crate::meta::iptc::strip_location_in_photoshop(
                    &mut body[b"Photoshop 3.0\0".len()..],
                );
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(marker: u8, data: &[u8]) -> Segment {
        Segment {
            marker,
            data: data.to_vec(),
        }
    }

    fn jfif_segment() -> Vec<u8> {
        // 版本 1.1，单位 1（dpi），横向 300、纵向 72，带一张 1×1 的缩略图（3 字节）
        let mut d = b"JFIF\0".to_vec();
        d.extend([1, 1, 1, 0x01, 0x2C, 0x00, 0x48, 1, 1, 9, 9, 9]);
        d
    }

    #[test]
    fn jfif_density_follows_a_transpose_and_the_thumbnail_goes() {
        let mut d = jfif_segment();
        jfif(&mut d, Orient::ROTATE_CW);
        assert_eq!(&d[8..12], &[0x00, 0x48, 0x01, 0x2C], "横竖分辨率对调");
        assert_eq!(d.len(), 14);
        assert_eq!(&d[12..14], &[0, 0], "缩略图尺寸清零");
        // 不转置的变换：分辨率不动，缩略图还是去掉
        let mut d = jfif_segment();
        jfif(&mut d, Orient::FLIP_H);
        assert_eq!(&d[8..12], &[0x01, 0x2C, 0x00, 0x48]);
        assert_eq!(d.len(), 14);
        // 什么都没变：原样
        let mut d = jfif_segment();
        jfif(&mut d, Orient::NONE);
        assert_eq!(d, jfif_segment());
    }

    #[test]
    fn exif_comes_out_upright_with_the_new_size() {
        // IFD0 有一个方向标签（6）
        let mut tiff = b"II".to_vec();
        tiff.extend([
            42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ]);
        let mut s = segment(0xE1, &[EXIF, &tiff].concat());
        assert!(exif_segment(&mut s, 100, 50));
        assert!(s.data.starts_with(EXIF));
        assert_eq!(exif::orientation(&s.data[6..]), Some(1));
    }

    #[test]
    fn exif_we_cannot_interpret_is_kept_as_it_is() {
        // 方向标签的类型是 BYTE（1）：读不懂，谁也不会据此旋转，原样留着
        let mut tiff = b"II".to_vec();
        tiff.extend([
            42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 1, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ]);
        assert_eq!(exif::orientation(&tiff), None);
        let mut s = segment(0xE1, &[EXIF, &tiff].concat());
        assert!(exif_segment(&mut s, 1, 1));
        assert!(s.data.starts_with(EXIF));
        // 垃圾数据：同样原样留着
        let mut junk = segment(0xE1, b"Exif\0\0not a tiff");
        assert!(exif_segment(&mut junk, 1, 1));
        assert_eq!(junk.data, b"Exif\0\0not a tiff");
    }

    #[test]
    fn xmp_orientation_is_set_to_upright_in_place() {
        let mut attr = b"<x tiff:Orientation=\"6\" a=\"1\"/>".to_vec();
        xmp_upright(&mut attr);
        assert_eq!(attr, b"<x tiff:Orientation=\"1\" a=\"1\"/>");
        let mut single = b"<x tiff:Orientation='8'/>".to_vec();
        xmp_upright(&mut single);
        assert_eq!(single, b"<x tiff:Orientation='1'/>");
        let mut element = b"<tiff:Orientation>3</tiff:Orientation>".to_vec();
        xmp_upright(&mut element);
        assert_eq!(element, b"<tiff:Orientation>1</tiff:Orientation>");
        // 已经是 1、不是数字、没有这个标签：都不动
        for same in [
            &b"<tiff:Orientation>1</tiff:Orientation>"[..],
            &b"<tiff:Orientation>x</tiff:Orientation>"[..],
            &b"<tiff:Orientation>12</tiff:Orientation>"[..],
            &b"<tiff:Orientation"[..],
            &b"nothing here"[..],
        ] {
            let mut copy = same.to_vec();
            xmp_upright(&mut copy);
            assert_eq!(copy, same);
        }
        // 多处出现都改
        let mut twice = b"tiff:Orientation=\"6\" tiff:Orientation=\"5\"".to_vec();
        xmp_upright(&mut twice);
        assert_eq!(twice, b"tiff:Orientation=\"1\" tiff:Orientation=\"1\"");
    }

    #[test]
    fn mpf_and_embedded_thumbnails_are_dropped_the_rest_is_kept() {
        let mut j = Jpeg {
            width: 10,
            height: 10,
            components: Vec::new(),
            planes: Vec::new(),
            quant: [None; 4],
            segments: vec![
                segment(0xE0, &jfif_segment()),
                segment(0xE0, b"JFXX\0\x10thumbnail"),
                segment(0xE2, b"MPF\0whatever"),
                segment(0xE2, b"ICC_PROFILE\0\x01\x01profile"),
                segment(
                    0xE1,
                    b"http://ns.adobe.com/xap/1.0/\0<x tiff:Orientation=\"6\"/>",
                ),
                segment(0xED, b"Photoshop 3.0\0"),
                segment(0xFE, b"a comment"),
            ],
        };
        adjust(&mut j, Orient::ROTATE_CW);
        let markers: Vec<(u8, &[u8])> = j
            .segments
            .iter()
            .map(|s| (s.marker, &s.data[..4.min(s.data.len())]))
            .collect();
        assert_eq!(
            markers,
            vec![
                (0xE0, &b"JFIF"[..]),
                (0xE2, &b"ICC_"[..]),
                (0xE1, &b"http"[..]),
                (0xED, &b"Phot"[..]),
                (0xFE, &b"a co"[..]),
            ]
        );
        assert!(j.segments[2].data.ends_with(b"tiff:Orientation=\"1\"/>"));
        // 什么都不变的“变换”（整理文件）不丢缩略图扩展
        let mut same = Jpeg {
            segments: vec![segment(0xE0, b"JFXX\0\x10thumbnail")],
            ..j
        };
        adjust(&mut same, Orient::NONE);
        assert_eq!(same.segments.len(), 1);
    }

    /// 序列化 JPEG 的段级抹除：EXIF 的 GPS、XMP 的位置、IPTC 的地点，全部原地消失。
    #[test]
    fn strip_location_in_a_serialized_jpeg() {
        // 段：FF xx 长度(2be，含长度自己) 内容
        fn seg(marker: u8, body: &[u8]) -> Vec<u8> {
            let mut s = vec![0xFF, marker];
            s.extend(((body.len() + 2) as u16).to_be_bytes());
            s.extend(body);
            s
        }
        let (tiff, _) = crate::meta::testkit::gps_exif();
        let exif_seg = seg(0xE1, &[EXIF, &tiff].concat());
        let xmp = b"http://ns.adobe.com/xap/1.0/\0<rdf:Description exif:GPSLatitude=\"31.23\" photoshop:City=\"Shanghai\"/>";
        let xmp_seg = seg(0xE1, xmp);
        // APP13：Photoshop 3.0\0 + 8BIM 0x0404 资源，里头一个 IPTC 城市
        let mut app13 = b"Photoshop 3.0\0".to_vec();
        let iptc = [0x1C, 2, 90, 0, 6, b'S', b'h', b'a', b'n', b'g', b'h'];
        app13.extend(b"8BIM");
        app13.extend(0x0404u16.to_be_bytes());
        app13.push(0); // 空名字（补成偶数）
        app13.push(0);
        app13.extend((iptc.len() as u32).to_be_bytes());
        app13.extend(iptc);
        app13.extend([0]); // 偶数填充
        let iptc_seg = seg(0xED, &app13);
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(&exif_seg);
        jpeg.extend(&xmp_seg);
        jpeg.extend(&iptc_seg);
        jpeg.extend(seg(0xDA, &[1, 2, 3])); // SOS
        jpeg.extend([0xFF, 0xD9]);
        let len = jpeg.len();
        strip_location(&mut jpeg);
        assert_eq!(jpeg.len(), len, "长度不变");
        assert!(
            !jpeg.windows(2).any(|w| w == [0x25, 0x88]),
            "GPS 指针标签没了"
        );
        assert!(!jpeg.windows(4).any(|w| w == [35, 0, 0, 0]), "纬度没了");
        assert!(!jpeg.windows(5).any(|w| w == b"31.23"), "XMP 的坐标没了");
        assert!(
            !jpeg.windows(8).any(|w| w == b"Shanghai"),
            "XMP 与 IPTC 的城市都没了"
        );
        assert!(jpeg.windows(3).any(|w| w == b"Cam"), "别的 EXIF 字段还在");
        // SOS 之后的字节不碰
        assert!(jpeg.windows(2).any(|w| w == [0xFF, 0xD9]));
    }

    #[test]
    fn strip_location_survives_broken_jpegs() {
        strip_location(&mut []);
        strip_location(&mut b"junk".to_vec());
        strip_location(&mut [0xFF, 0xD8, 0xFF]); // 截断
    }
}
