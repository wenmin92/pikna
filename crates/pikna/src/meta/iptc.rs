//! IPTC-IIM：新闻与图库行业的老式图片说明，是一串“记录:数据集 = 值”。JPEG 把它装在 APP13 的
//! Photoshop 资源里（编号 0x0404），TIFF 有自己的标签。这里只读给人看的那些字段（见 [`Descriptive`]）。
//!
//! 数据来自外部文件，读不懂的地方一律跳过，不能 panic。

use std::borrow::Cow;

use super::descriptive::day;
use super::{tidy, Descriptive};

/// 一个字段（作者、关键词）最多收这么多项。
const MAX_ITEMS: usize = 256;

/// 每个数据集以 0x1C 开头。
const TAG_MARKER: u8 = 0x1C;
/// 记录 1 的 90 号数据集：编码用的字符集，`ESC % G` 就是 UTF-8。
const CHARSET: (u8, u8) = (1, 90);
const UTF8: &[u8] = b"\x1b%G";

/// 图片说明在记录 2（应用记录）里。
const APPLICATION: u8 = 2;
const OBJECT_NAME: u8 = 5;
const KEYWORDS: u8 = 25;
const DATE_CREATED: u8 = 55;
const TIME_CREATED: u8 = 60;
const BYLINE: u8 = 80;
const CITY: u8 = 90;
const SUBLOCATION: u8 = 92;
const STATE: u8 = 95;
const COUNTRY: u8 = 101;
const HEADLINE: u8 = 105;
const CREDIT: u8 = 110;
const SOURCE: u8 = 115;
const COPYRIGHT: u8 = 116;
const CAPTION: u8 = 120;

/// Photoshop 图像资源里装 IPTC 的那一种的编号。
pub const PHOTOSHOP_IPTC: u16 = 0x0404;

/// 国家/地区代码（记录 2 的 100 号数据集；名字是 101）。
const COUNTRY_CODE: u8 = 100;

/// 把地点类的数据集（城市、区内位置、省/州、国家代码与名字）的值原地清零，长度不变。
/// 数据集的头留着——读的人看到的是一个空字段，而不是半坏的结构。
pub fn strip_location(data: &mut [u8]) {
    const LOCATION: [u8; 5] = [CITY, SUBLOCATION, STATE, COUNTRY_CODE, COUNTRY];
    let mut at = 0;
    while let Some(rel) = data
        .get(at..)
        .and_then(|rest| rest.iter().position(|&b| b == TAG_MARKER))
    {
        let tag = at + rel;
        let Some(&[record, number, hi, lo]) = data.get(tag + 1..tag + 5) else {
            return;
        };
        let mut len = usize::from(u16::from_be_bytes([hi, lo]));
        let mut start = tag + 5;
        if len & 0x8000 != 0 {
            let width = len & 0x7FFF;
            if !(1..=4).contains(&width) {
                return;
            }
            let Some(bytes) = data.get(start..start + width) else {
                return;
            };
            len = bytes.iter().fold(0, |n, &b| n << 8 | usize::from(b));
            start += width;
        }
        let Some(end) = start.checked_add(len).filter(|&end| end <= data.len()) else {
            return;
        };
        if record == APPLICATION && LOCATION.contains(&number) {
            data[start..end].fill(0);
        }
        at = end;
    }
}

/// 读出 IPTC 数据里的说明字段；什么也没读到就是空的。
pub fn parse(data: &[u8]) -> Descriptive {
    let utf8 = datasets(data).any(|d| (d.record, d.number) == CHARSET && d.value == UTF8);
    let mut out = Descriptive::default();
    let (mut date, mut time) = (None, None);
    for set in datasets(data).filter(|d| d.record == APPLICATION) {
        let text = decode(set.value, utf8);
        // 单值的字段：第一次出现的算数
        let fill = |slot: &mut Option<String>| {
            if slot.is_none() {
                *slot = text.clone();
            }
        };
        let push = |list: &mut Vec<String>| {
            if list.len() < MAX_ITEMS {
                list.extend(text.clone());
            }
        };
        match set.number {
            OBJECT_NAME => fill(&mut out.title),
            KEYWORDS => push(&mut out.keywords),
            DATE_CREATED => date = date.or(Some(set.value)),
            TIME_CREATED => time = time.or(Some(set.value)),
            BYLINE => push(&mut out.authors),
            CITY => fill(&mut out.city),
            SUBLOCATION => fill(&mut out.place),
            STATE => fill(&mut out.state),
            COUNTRY => fill(&mut out.country),
            HEADLINE => fill(&mut out.headline),
            CREDIT => fill(&mut out.credit),
            SOURCE => fill(&mut out.source),
            COPYRIGHT => fill(&mut out.rights),
            CAPTION => fill(&mut out.description),
            _ => {}
        }
    }
    out.taken = date.and_then(|date| taken(date, time));
    out
}

/// 从 Photoshop 图像资源（一串 `8BIM` 块，JPEG 的 APP13 里 `Photoshop 3.0\0` 后面的部分，
/// PSD 文件里的“图像资源”段）里依次取出（资源号，数据）；块的结构不对就到此为止。
pub fn photoshop_resources(mut rest: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        if rest.get(..4)? != b"8BIM" {
            return None;
        }
        let id = u16::from_be_bytes([*rest.get(4)?, *rest.get(5)?]);
        // 资源名是个 Pascal 字符串（长度字节加内容），合起来补成偶数字节
        let name_len = usize::from(*rest.get(6)?);
        let size_at = 6 + ((name_len + 2) & !1);
        let size = rest.get(size_at..size_at + 4)?;
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let data_at = size_at + 4;
        let data = rest.get(data_at..data_at.checked_add(size)?)?;
        // 数据也补成偶数字节；最后一块缺了这个填充字节也无妨，到此为止
        rest = rest.get(data_at + size + (size & 1)..).unwrap_or_default();
        Some((id, data))
    })
}

/// 从 Photoshop 图像资源里取出 IPTC 数据；没有或者块的结构不对就是 `None`。
pub fn in_photoshop(rest: &[u8]) -> Option<&[u8]> {
    photoshop_resources(rest)
        .find(|&(id, _)| id == PHOTOSHOP_IPTC)
        .map(|(_, data)| data)
}

/// 在 Photoshop 图像资源（JPEG 的 APP13）里找到 IPTC 块，把地点类的数据集原地清零。
/// 与 [`photoshop_resources`] 同一个走法，只是带着位置、可以改；结构读不通就停手。
pub fn strip_location_in_photoshop(data: &mut [u8]) {
    let mut at = 0;
    loop {
        if data.get(at..at + 4) != Some(b"8BIM") {
            return;
        }
        let Some(&[hi, lo]) = data.get(at + 4..at + 6) else {
            return;
        };
        let id = u16::from_be_bytes([hi, lo]);
        let Some(&name_len) = data.get(at + 6) else {
            return;
        };
        let size_at = at + 6 + ((usize::from(name_len) + 2) & !1);
        let Some(size) = data.get(size_at..size_at + 4) else {
            return;
        };
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize;
        let data_at = size_at + 4;
        let Some(end) = data_at.checked_add(size).filter(|&end| end <= data.len()) else {
            return;
        };
        if id == PHOTOSHOP_IPTC {
            strip_location(&mut data[data_at..end]);
        }
        // 数据补成偶数字节；最后一块缺了填充字节就到此为止
        at = end + (size & 1);
        if at > data.len() {
            return;
        }
    }
}

/// 一个数据集。
struct Dataset<'a> {
    record: u8,
    number: u8,
    value: &'a [u8],
}

/// 逐个读出数据集；数据集之间的杂字节（结尾的填充）跳过，被截断的到此为止。
fn datasets(data: &[u8]) -> impl Iterator<Item = Dataset<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let tag = at + data.get(at..)?.iter().position(|&b| b == TAG_MARKER)?;
        let &[record, number, hi, lo] = data.get(tag + 1..tag + 5)? else {
            return None;
        };
        let mut len = usize::from(u16::from_be_bytes([hi, lo]));
        let mut start = tag + 5;
        if len & 0x8000 != 0 {
            // 长度的最高位是 1：低 15 位说的是“长度本身占几个字节”
            let width = len & 0x7FFF;
            if !(1..=4).contains(&width) {
                return None;
            }
            let bytes = data.get(start..start + width)?;
            len = bytes.iter().fold(0, |n, &b| n << 8 | usize::from(b));
            start += width;
        }
        let value = data.get(start..start.checked_add(len)?)?;
        at = start + len;
        Some(Dataset {
            record,
            number,
            value,
        })
    })
}

/// 字段的文字：声明了 UTF-8 的（或者碰巧是合法的 UTF-8）按 UTF-8 读，否则当 Latin-1。
fn decode(raw: &[u8], utf8: bool) -> Option<String> {
    let text = match std::str::from_utf8(raw) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) if utf8 => String::from_utf8_lossy(raw),
        Err(_) => Cow::Owned(raw.iter().map(|&b| char::from(b)).collect()),
    };
    tidy(&text)
}

/// 日期 `20240501` 与时间 `123456+0800`（时区可以没有）→ `2024-05-01 12:34:56 +08:00`；
/// 时间没有或不像样就只写日期，日期不像样就什么也不写。
fn taken(date: &[u8], time: Option<&[u8]>) -> Option<String> {
    let digits = |s: &[u8]| s.iter().all(u8::is_ascii_digit);
    if date.len() != 8 || !digits(date) {
        return None;
    }
    let date = std::str::from_utf8(date).ok()?;
    let day = day(&date[..4], &date[4..6], &date[6..])?;
    let clock = time
        .filter(|t| t.len() >= 6 && digits(&t[..6]))
        .and_then(|t| Some((std::str::from_utf8(&t[..6]).ok()?, &t[6..])));
    let Some((clock, zone)) = clock else {
        return Some(day);
    };
    let (h, m, s) = (&clock[..2], &clock[2..4], &clock[4..]);
    let in_range = |v: &str, max: u8| v.parse::<u8>().is_ok_and(|v| v <= max);
    if !in_range(h, 23) || !in_range(m, 59) || !in_range(s, 60) {
        return Some(day);
    }
    let zone = match zone {
        [sign @ (b'+' | b'-'), a, b, c, d] if digits(&[*a, *b, *c, *d]) => {
            format!(
                " {}{}{}:{}{}",
                char::from(*sign),
                char::from(*a),
                char::from(*b),
                char::from(*c),
                char::from(*d)
            )
        }
        _ => String::new(),
    };
    Some(format!("{day} {h}:{m}:{s}{zone}"))
}

#[cfg(test)]
mod tests;
