//! 拼几个 TIFF 来试：目录一个个接在后面，值超过 4 字节的跟在各自的表后面。

use super::super::{orientation, tags, SHORT};
use super::*;
use crate::codec::decode;

const BYTE: u16 = 1;
const ASCII: u16 = 2;
const RATIONAL: u16 = 5;
const UNDEFINED: u16 = 7;

/// 一个条目：标签、类型、值的字节（个数由类型与字节数算出）。
type Item = (u16, u16, Vec<u8>);

struct Doc {
    little: bool,
    buf: Vec<u8>,
}

impl Doc {
    fn new(little: bool) -> Self {
        let mut buf = if little {
            b"II*\0".to_vec()
        } else {
            b"MM\0*".to_vec()
        };
        buf.extend([0; 4]);
        Self { little, buf }
    }

    fn short(&self, v: u16) -> Vec<u8> {
        if self.little {
            v.to_le_bytes().to_vec()
        } else {
            v.to_be_bytes().to_vec()
        }
    }

    fn long(&self, v: u32) -> Vec<u8> {
        if self.little {
            v.to_le_bytes().to_vec()
        } else {
            v.to_be_bytes().to_vec()
        }
    }

    fn rationals(&self, pairs: &[(u32, u32)]) -> Vec<u8> {
        pairs
            .iter()
            .flat_map(|&(n, d)| [self.long(n), self.long(d)].concat())
            .collect()
    }

    fn text(&self, tag: u16, s: &str) -> Item {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        (tag, ASCII, v)
    }

    fn short_item(&self, tag: u16, v: u16) -> Item {
        (tag, SHORT, self.short(v))
    }

    fn long_item(&self, tag: u16, v: u32) -> Item {
        (tag, LONG, self.long(v))
    }

    /// 追加一个目录，返回它的位置。
    fn ifd(&mut self, items: &[Item]) -> u32 {
        if self.buf.len() % 2 == 1 {
            self.buf.push(0);
        }
        let at = self.buf.len();
        let table = 2 + items.len() * 12 + 4;
        let mut tail = Vec::new();
        let count = self.short(items.len() as u16);
        self.buf.extend(count);
        for (tag, kind, value) in items {
            let width = match kind {
                1 | 2 | 7 => 1,
                3 | 8 => 2,
                4 | 9 => 4,
                5 | 10 => 8,
                _ => unreachable!("测试里用不到的类型"),
            };
            for field in [
                self.short(*tag),
                self.short(*kind),
                self.long((value.len() / width) as u32),
            ] {
                self.buf.extend(field);
            }
            if value.len() <= 4 {
                self.buf.extend(value);
                self.buf.extend(vec![0; 4 - value.len()]);
            } else {
                let offset = self.long((at + table + tail.len()) as u32);
                self.buf.extend(offset);
                tail.extend(value);
                if tail.len() % 2 == 1 {
                    tail.push(0);
                }
            }
        }
        self.buf.extend([0; 4]);
        self.buf.extend(tail);
        at as u32
    }

    /// 以 `ifd0` 为第一个目录收尾。
    fn finish(mut self, ifd0: u32) -> Vec<u8> {
        let at = self.long(ifd0);
        self.buf[4..8].copy_from_slice(&at);
        self.buf
    }
}

const XMP_PACKET: &[u8] = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";
/// IPTC 的 2:5（ObjectName）= “Sea”，8 字节，正好装进 2 个 LONG。
const IPTC_STREAM: [u8; 8] = [0x1C, 2, 5, 0, 3, b'S', b'e', b'a'];

/// 摄影师导出的那种 TIFF：2×1 的灰度像素，外加相机、曝光、GPS、XMP、IPTC。
/// 结构性的标签（尺寸、压缩、条带位置）与厂商的 MakerNote 也在，用来看它们有没有被带走。
pub(crate) fn photo(little: bool, orientation: u16) -> Vec<u8> {
    let mut d = Doc::new(little);
    let pixels = d.buf.len() as u32;
    d.buf.extend([0x80, 0x40]);
    let exif = d.ifd(&[
        (0x829A, RATIONAL, d.rationals(&[(1, 250)])),
        (0x829D, RATIONAL, d.rationals(&[(28, 10)])),
        d.short_item(0x8827, 400),
        d.text(0x9003, "2024:05:01 10:20:30"),
        (0x927C, UNDEFINED, vec![7; 600]),
        d.long_item(0xA005, 12345),
        d.text(0xA434, "RF24-105mm F4 L IS USM"),
    ]);
    let gps = d.ifd(&[
        d.text(0x0001, "N"),
        (0x0002, RATIONAL, d.rationals(&[(31, 1), (14, 1), (0, 1)])),
    ]);
    let ifd0 = d.ifd(&[
        d.long_item(256, 2),
        d.long_item(257, 1),
        d.short_item(258, 8),
        d.short_item(259, 1),
        d.short_item(262, 1),
        d.text(0x010E, "Sunset"),
        d.text(0x010F, "Canon"),
        d.text(0x0110, "Canon EOS R5"),
        d.short_item(0x0112, orientation),
        d.long_item(273, pixels),
        d.short_item(277, 1),
        d.long_item(278, 1),
        d.long_item(279, 2),
        d.text(0x0131, "Adobe Photoshop Lightroom"),
        d.text(0x013B, "Zhang San"),
        d.text(0x8298, "(c) 2024"),
        d.long_item(0x8769, exif),
        d.long_item(0x8825, gps),
        (700, BYTE, XMP_PACKET.to_vec()),
        (33723, LONG, IPTC_STREAM.to_vec()),
    ]);
    d.finish(ifd0)
}

/// 只有一个目录的 TIFF。
fn single(little: bool, items: &[Item]) -> Vec<u8> {
    let mut d = Doc::new(little);
    let ifd0 = d.ifd(items);
    d.finish(ifd0)
}

/// 8BIM 资源：（编号，数据），名字为空；数据补到偶数长度。
fn resources(blocks: &[(u16, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (id, data) in blocks {
        out.extend(b"8BIM");
        out.extend(id.to_be_bytes());
        out.extend([0, 0]);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(*data);
        if data.len() % 2 == 1 {
            out.push(0);
        }
    }
    out
}

#[test]
fn the_cameras_tables_are_carried_over_and_the_layout_is_left_behind() {
    for little in [true, false] {
        let found = read(&photo(little, 1));
        let t = tags::parse(&found.exif.expect("有相机数据")).unwrap();
        assert_eq!(t.little, little);
        // 主表：描述性的都在
        assert_eq!(t.main.text(0x010E), Some("Sunset"));
        assert_eq!(t.main.text(0x010F), Some("Canon"));
        assert_eq!(t.main.text(0x0110), Some("Canon EOS R5"));
        assert_eq!(t.main.number(0x0112), Some(1.0));
        assert_eq!(t.main.text(0x0131), Some("Adobe Photoshop Lightroom"));
        assert_eq!(t.main.text(0x013B), Some("Zhang San"));
        assert_eq!(t.main.text(0x8298), Some("(c) 2024"));
        // 主表：描述像素排布的不带，装着 XMP 与 IPTC 的标签也不留在 EXIF 里
        for layout in [256, 257, 258, 259, 262, 273, 277, 278, 279, 700, 33723] {
            assert!(t.main.get(layout).is_none(), "{layout}");
        }
        // Exif 子表：曝光与镜头；MakerNote 与指向别处的偏移不带
        assert_eq!(t.exif.number(0x829A), Some(1.0 / 250.0));
        assert_eq!(t.exif.number(0x829D), Some(2.8));
        assert_eq!(t.exif.number(0x8827), Some(400.0));
        assert_eq!(t.exif.text(0x9003), Some("2024:05:01 10:20:30"));
        assert_eq!(t.exif.text(0xA434), Some("RF24-105mm F4 L IS USM"));
        assert!(t.exif.get(0x927C).is_none());
        assert!(t.exif.get(0xA005).is_none());
        // GPS 子表
        assert_eq!(t.gps.text(0x0001), Some("N"));
        assert_eq!(t.gps.numbers(0x0002), Some(&[31.0, 14.0, 0.0][..]));
    }
}

#[test]
fn xmp_and_iptc_come_out_as_they_were_written() {
    // IPTC 声明成 LONG：字节原样给出，不因字节序换位
    for little in [true, false] {
        let found = read(&photo(little, 1));
        assert_eq!(found.xmp.as_deref(), Some(XMP_PACKET));
        assert_eq!(found.iptc.as_deref(), Some(&IPTC_STREAM[..]));
    }
}

#[test]
fn iptc_inside_the_photoshop_resources_is_found_when_there_is_no_direct_tag() {
    let inside = resources(&[(0x03ED, b"ab"), (0x0404, &IPTC_STREAM[..3]), (0x040C, b"x")]);
    let found = read(&single(true, &[(34377, BYTE, inside.clone())]));
    assert_eq!(found.iptc.as_deref(), Some(&IPTC_STREAM[..3]));
    // 两处都有，直接存的那份说了算
    let found = read(&single(
        true,
        &[(33723, BYTE, IPTC_STREAM.to_vec()), (34377, BYTE, inside)],
    ));
    assert_eq!(found.iptc.as_deref(), Some(&IPTC_STREAM[..]));
    // 资源里没有 IPTC
    let found = read(&single(
        true,
        &[(34377, BYTE, resources(&[(0x03ED, b"ab")]))],
    ));
    assert_eq!(found.iptc, None);
}

#[test]
fn a_tiff_with_nothing_to_say_gives_nothing() {
    let d = Doc::new(true);
    let found = read(&single(
        true,
        &[
            d.long_item(256, 2),
            d.long_item(257, 1),
            d.short_item(259, 1),
            d.long_item(273, 8),
        ],
    ));
    assert!(found.exif.is_none() && found.xmp.is_none() && found.iptc.is_none());
}

#[test]
fn a_table_pointer_alone_is_enough_to_make_a_copy() {
    let mut d = Doc::new(false);
    let gps = d.ifd(&[d.text(0x0001, "S")]);
    let ifd0 = d.ifd(&[d.long_item(0x8825, gps)]);
    let found = read(&d.finish(ifd0));
    let t = tags::parse(&found.exif.unwrap()).unwrap();
    assert_eq!(t.gps.text(0x0001), Some("S"));
}

#[test]
fn what_is_not_a_classic_tiff_gives_nothing() {
    let nothing = |data: &[u8]| {
        let found = read(data);
        found.exif.is_none() && found.xmp.is_none() && found.iptc.is_none()
    };
    assert!(nothing(b""));
    assert!(nothing(b"II"));
    assert!(nothing(b"not a tiff at all"));
    // BigTIFF（魔数 43）
    let mut big = photo(true, 1);
    big[2] = 43;
    assert!(nothing(&big));
    // 第一个目录在文件之外
    let mut far = photo(true, 1);
    far[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(nothing(&far));
}

/// 条目里的偏移、个数都是文件说了算：错了的只丢掉那一条，别的照常。
#[test]
fn damaged_entries_cost_only_themselves() {
    let good = read(&photo(true, 1));
    let mut data = photo(true, 1);
    // 找到 Make（0x010F）的条目，把值的偏移改到文件之外
    let at = (8..data.len() - 12)
        .find(|&i| data[i..i + 4] == [0x0F, 0x01, 2, 0] && data[i + 4] == 6)
        .expect("找得到 Make 的条目");
    data[at + 8..at + 12].copy_from_slice(&u32::MAX.to_le_bytes());
    let t = tags::parse(&read(&data).exif.unwrap()).unwrap();
    assert!(t.main.get(0x010F).is_none());
    assert_eq!(t.main.text(0x0110), Some("Canon EOS R5"));
    assert_eq!(read(&data).xmp, good.xmp);
}

/// 子表指回主表自己、或者指向文件之外：不死循环，不 panic。
#[test]
fn pointers_to_nowhere_and_to_themselves_are_harmless() {
    let d = Doc::new(true);
    let looped = {
        let mut d = Doc::new(true);
        let ifd0 = d.ifd(&[d.long_item(0x8769, 8), d.long_item(0x8825, 8)]);
        d.finish(ifd0)
    };
    let _ = read(&looped);
    let lost = single(
        true,
        &[d.long_item(0x8769, 1_000_000), d.text(0x010F, "Canon")],
    );
    let t = tags::parse(&read(&lost).exif.unwrap()).unwrap();
    assert_eq!(t.main.text(0x010F), Some("Canon"));
    assert!(t.exif.get(0xA434).is_none());
}

#[test]
fn what_is_copied_is_bounded() {
    // 二十条 4000 字节的值（共 80 KB）：超出预算的不要
    let d = Doc::new(true);
    let big: Vec<Item> = (0..20)
        .map(|i| (0x9000 + i, UNDEFINED, vec![1; 4000]))
        .collect();
    let mut doc = Doc::new(true);
    let exif = doc.ifd(&big);
    let ifd0 = doc.ifd(&[d.long_item(0x8769, exif)]);
    let copy = read(&doc.finish(ifd0)).exif.unwrap();
    assert!(copy.len() < MAX_COPIED + 1024, "{}", copy.len());
    let t = tags::parse(&copy).unwrap();
    assert_eq!(t.exif.get(0x9000), Some(&tags::Value::Bytes(vec![1; 4000])));
    // 二百多条小的：条数有上限，而且复制出来的表仍读得回去
    let many: Vec<Item> = (0..300)
        .map(|i| (0x9000 + i, BYTE, vec![i as u8]))
        .collect();
    let mut doc = Doc::new(true);
    let exif = doc.ifd(&many);
    let ifd0 = doc.ifd(&[d.long_item(0x8769, exif)]);
    let t = tags::parse(&read(&doc.finish(ifd0)).exif.unwrap()).unwrap();
    assert_eq!(t.exif.get(0x9000), Some(&tags::Value::Bytes(vec![0])));
    assert!(t.exif.get(0x9000 + 255).is_some());
    assert!(t.exif.get(0x9000 + 256).is_none());
}

/// 截断在任何位置、任何一个字节被翻转，都不能 panic。
#[test]
fn damage_anywhere_is_survived() {
    for little in [true, false] {
        let data = photo(little, 6);
        for n in 0..data.len() {
            let _ = read(&data[..n]);
        }
        for i in 0..data.len() {
            let mut broken = data.clone();
            broken[i] ^= 0xFF;
            let _ = read(&broken);
        }
    }
}

/// 一路接到解码：EXIF、XMP、IPTC 随图带出来，方向已经摆正，所以带出来的 EXIF 里方向是 1。
#[test]
fn a_decoded_tiff_carries_its_metadata() {
    for little in [true, false] {
        let d = decode(&photo(little, 6)).unwrap();
        // 2×1 的图转 90 度
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (1, 2));
        let exif = d.meta.exif.as_deref().expect("有 EXIF");
        assert_eq!(orientation(exif), Some(1));
        let t = tags::parse(exif).unwrap();
        assert_eq!(t.main.text(0x0110), Some("Canon EOS R5"));
        assert_eq!(t.exif.number(0x8827), Some(400.0));
        assert_eq!(d.meta.xmp.as_deref(), Some(XMP_PACKET));
        assert_eq!(d.meta.iptc.as_deref(), Some(&IPTC_STREAM[..]));
    }
}
