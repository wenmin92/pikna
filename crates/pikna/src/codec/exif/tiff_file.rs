//! TIFF 文件自己就是 EXIF 的容器：第一张图的目录（IFD0）里有相机、软件、版权……，
//! 还有指向 Exif 子表与 GPS 子表的标签，以及 XMP（700）、IPTC（33723）和 Photoshop 资源（34377）。
//! 可是这些条目的偏移都是相对整个文件的，不能像 JPEG 的 APP1 那样整段拿走。
//! 这里把值得留的条目连同它们的值按原样搬进一小块新的 TIFF 数据，描述像素排布的那些
//! （条带位置、压缩方式……）一概不要：带到别处只会误导。
//!
//! 厂商私有的 MakerNote 不搬：它里面的偏移是绝对的，换了位置就读不对了。

use super::tags::MAX_VALUE_BYTES;
use super::{unit, RawEntry, Reader, ENTRY, EXIF_IFD, GPS_IFD, LONG};
use crate::meta::{iptc, MAX_IPTC_BYTES, MAX_XMP_BYTES};

#[cfg(test)]
pub(crate) mod tests;

/// 主表里值得带走的：描述性的，与像素怎么排布无关。分辨率（DPI）不在其内：编码器常塞个占位的值，说明不了什么。
const KEEP: [u16; 16] = [
    0x010E, // ImageDescription
    0x010F, // Make
    0x0110, // Model
    0x0112, // Orientation
    0x0131, // Software
    0x0132, // DateTime
    0x013B, // Artist
    0x013C, // HostComputer
    0x4746, // Rating
    0x4749, // RatingPercent
    0x8298, // Copyright
    0x9C9B, // XPTitle
    0x9C9C, // XPComment
    0x9C9D, // XPAuthor
    0x9C9E, // XPKeywords
    0x9C9F, // XPSubject
];
/// XMP 数据包、IPTC 数据流、Photoshop 图像资源（IPTC 也可能装在里面）。
const XMP: u16 = 700;
const IPTC: u16 = 33723;
const PHOTOSHOP: u16 = 34377;
/// Exif 子表里不搬的：指向别的表的偏移（Interoperability）与 MakerNote。
const SKIPPED: [u16; 2] = [0xA005, 0x927C];
/// 每张表最多搬多少字节的值：畸形的文件别让这份副本比图还大。
const MAX_COPIED: usize = 64 << 10;

/// 从 TIFF 文件里取出的描述性元数据，都是空的就是文件里什么也没有。
#[derive(Debug, Default)]
pub struct Found {
    /// 新的一小块 EXIF 数据（TIFF 结构，字节序同原文件）：给 [`super::tags::parse`] 与 [`super::portable`] 用。
    pub exif: Option<Vec<u8>>,
    /// XMP 数据包（XML 原文）。
    pub xmp: Option<Vec<u8>>,
    /// IPTC-IIM 数据流。
    pub iptc: Option<Vec<u8>>,
}

/// 读第一个目录。不是经典的 TIFF（字节序标记、魔数 42 对不上；BigTIFF 也在此列）就什么也不取。
pub fn read(data: &[u8]) -> Found {
    let Some(r) = Reader::new(data) else {
        return Found::default();
    };
    let (Some(42), Some(ifd0)) = (r.u16(2), r.u32(4)) else {
        return Found::default();
    };
    let mut found = Found::default();
    let mut main = Vec::new();
    let (mut exif_at, mut gps_at) = (None, None);
    let (mut iptc_tag, mut photoshop) = (None, None);
    for at in r.positions(ifd0 as usize) {
        let Some(tag) = r.u16(at) else { continue };
        let max = match tag {
            XMP | PHOTOSHOP => MAX_XMP_BYTES,
            IPTC => MAX_IPTC_BYTES,
            // 指向子表的偏移是个 LONG，放在条目里
            EXIF_IFD | GPS_IFD => 4,
            _ if KEEP.contains(&tag) => MAX_VALUE_BYTES,
            _ => continue,
        };
        let Some(entry) = r.raw_entry(at, max) else {
            continue;
        };
        match tag {
            XMP => found.xmp = Some(entry.value.to_vec()),
            IPTC => iptc_tag = Some(entry.value),
            PHOTOSHOP => photoshop = Some(entry.value),
            EXIF_IFD => exif_at = r.scalar(at),
            GPS_IFD => gps_at = r.scalar(at),
            _ => main.push(entry),
        }
    }
    // 直接存的 IPTC 优先；没有再看 Photoshop 资源里有没有
    found.iptc = iptc_tag
        .or_else(|| photoshop.and_then(iptc::in_photoshop))
        .filter(|stream| stream.len() <= MAX_IPTC_BYTES)
        .map(<[u8]>::to_vec);
    let exif = sub_table(&r, exif_at, &SKIPPED);
    let gps = sub_table(&r, gps_at, &[]);
    found.exif = compact(r.little, main, exif, gps);
    found
}

/// 位于 `at` 的子表里值得搬的条目。
fn sub_table<'a>(r: &Reader<'a>, at: Option<u32>, skipped: &[u16]) -> Vec<RawEntry<'a>> {
    let Some(at) = at else {
        return Vec::new();
    };
    let mut budget = MAX_COPIED;
    r.positions(at as usize)
        .filter_map(|at| r.raw_entry(at, MAX_VALUE_BYTES))
        .filter(|e| !skipped.contains(&e.tag))
        .filter(|e| match budget.checked_sub(e.value.len()) {
            Some(left) => {
                budget = left;
                true
            }
            None => false,
        })
        .collect()
}

/// 把主表、Exif 子表与 GPS 子表的条目写成新的 TIFF 数据；三张表都是空的就是 `None`。
fn compact(
    little: bool,
    main: Vec<RawEntry<'_>>,
    exif: Vec<RawEntry<'_>>,
    gps: Vec<RawEntry<'_>>,
) -> Option<Vec<u8>> {
    if main.is_empty() && exif.is_empty() && gps.is_empty() {
        return None;
    }
    let mut out = if little {
        b"II*\0\0\0\0\0".to_vec()
    } else {
        b"MM\0*\0\0\0\0".to_vec()
    };
    let word = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    // 先写两张子表，主表里才有它们的位置可指
    let exif_at = (!exif.is_empty()).then(|| word(write_ifd(&mut out, little, items(&exif))));
    let gps_at = (!gps.is_empty()).then(|| word(write_ifd(&mut out, little, items(&gps))));
    let mut main = items(&main);
    for (tag, at) in [(EXIF_IFD, &exif_at), (GPS_IFD, &gps_at)] {
        if let Some(at) = at {
            main.push((tag, LONG, &at[..]));
        }
    }
    let ifd0 = write_ifd(&mut out, little, main);
    out[4..8].copy_from_slice(&word(ifd0));
    Some(out)
}

/// 条目的（标签，类型，值）。
fn items<'a>(entries: &[RawEntry<'a>]) -> Vec<(u16, u16, &'a [u8])> {
    entries.iter().map(|e| (e.tag, e.kind, e.value)).collect()
}

/// 在 `out` 末尾写一张表（条目按标签排序，值超过 4 字节的接在表后面，没有下一张表），返回表的位置。
fn write_ifd(out: &mut Vec<u8>, little: bool, mut items: Vec<(u16, u16, &[u8])>) -> u32 {
    let short = |v: u16| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let word = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    items.sort_by_key(|&(tag, ..)| tag);
    let at = out.len();
    let table = 2 + items.len() * ENTRY + 4;
    let mut tail: Vec<u8> = Vec::new();
    out.extend(short(items.len() as u16));
    for (tag, kind, value) in items {
        out.extend(short(tag));
        out.extend(short(kind));
        out.extend(word((value.len() / unit(kind).unwrap_or(1)) as u32));
        if value.len() <= 4 {
            out.extend(value);
            out.extend(&[0; 4][value.len()..]);
        } else {
            out.extend(word((at + table + tail.len()) as u32));
            tail.extend(value);
            // 值从偶数位置开始
            if tail.len() % 2 == 1 {
                tail.push(0);
            }
        }
    }
    out.extend([0; 4]);
    out.extend(tail);
    at as u32
}
