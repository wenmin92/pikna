//! 把 EXIF 读成“标签 → 值”的表：给“详细信息”面板看，不改动数据。
//!
//! 读三张表：主表（相机、软件、版权……）、Exif 子表（曝光、镜头……）、GPS 子表，
//! 外加相机厂商私有的 MakerNote（认得出版式的才读，见 [`super::maker`]）。
//! 数据来自外部文件，要容忍任何畸形：越界的偏移、荒唐的个数、绕圈的链接一律当作没有，不能 panic。

use super::maker::{self, Note};
use super::{tiff_data, Reader, EXIF_IFD, GPS_IFD};

/// 一个值最多多少字节：更大的（缩略图、整块的 MakerNote 本身）不是给人看的，不读；
/// MakerNote 里的内容另有读法。
pub(super) const MAX_VALUE_BYTES: usize = 4096;

/// 主表里的相机厂商：没有前缀的 MakerNote 靠它认牌子。
const MAKE: u16 = 0x010F;

/// 一个值。
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// ASCII 字符串（已去掉结尾的 NUL 与首尾空白）。
    Text(String),
    /// BYTE 与 UNDEFINED：版本号、用户注释、Windows 的 UTF-16 字段……由用的人解释。
    Bytes(Vec<u8>),
    /// 各种整数与有理数（分母为 0 的有理数是非数）。
    Numbers(Vec<f64>),
}

/// 一张表：（标签，值），按文件里的顺序。
#[derive(Default, Debug)]
pub struct Ifd(Vec<(u16, Value)>);

impl Ifd {
    pub fn get(&self, tag: u16) -> Option<&Value> {
        self.0.iter().find(|(t, _)| *t == tag).map(|(_, v)| v)
    }

    /// 非空的字符串。
    pub fn text(&self, tag: u16) -> Option<&str> {
        match self.get(tag)? {
            Value::Text(s) if !s.is_empty() => Some(s),
            _ => None,
        }
    }

    pub fn bytes(&self, tag: u16) -> Option<&[u8]> {
        match self.get(tag)? {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    /// 全部数值。
    pub fn numbers(&self, tag: u16) -> Option<&[f64]> {
        match self.get(tag)? {
            Value::Numbers(n) if !n.is_empty() => Some(n),
            _ => None,
        }
    }

    /// 第一个数值；非数（分母为 0）不算。
    pub fn number(&self, tag: u16) -> Option<f64> {
        self.numbers(tag)?
            .first()
            .copied()
            .filter(|n| n.is_finite())
    }
}

/// EXIF 里的三张表，和认得出的 MakerNote。
#[derive(Default, Debug)]
pub struct Tags {
    pub main: Ifd,
    pub exif: Ifd,
    pub gps: Ifd,
    /// 相机厂商私有的那一块；没有、版式不认得或者读不出来就是 `None`。
    pub maker: Option<Note>,
    /// 数据的字节序：UNICODE 的用户注释按它读。
    pub little: bool,
}

/// 读 EXIF（可以带 `Exif\0\0` 前缀）；不是合法的 TIFF 数据返回 `None`。
pub fn parse(exif: &[u8]) -> Option<Tags> {
    let r = Reader::new(tiff_data(exif))?;
    if r.u16(2)? != 42 {
        return None;
    }
    let main = r.ifd(r.u32(4)? as usize);
    let sub = |tag: u16| {
        main.number(tag)
            .map_or_else(Ifd::default, |at| r.ifd(at as usize))
    };
    let maker = main
        .number(EXIF_IFD)
        .and_then(|at| maker::read(&r, at as usize, main.text(MAKE)));
    Some(Tags {
        exif: sub(EXIF_IFD),
        gps: sub(GPS_IFD),
        maker,
        little: r.little,
        main,
    })
}

/// Exif 子表里的拍摄时间与数字化时间，以及各自的亚秒。
const ORIGINAL: u16 = 0x9003;
const DIGITIZED: u16 = 0x9004;
const ORIGINAL_SUB: u16 = 0x9291;
const DIGITIZED_SUB: u16 = 0x9292;

/// 按拍摄日期排序要的几个字段：原样的字符串，怎么解释是用的人的事（见 `crate::folder::taken`）。
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Stamps {
    /// 拍摄时间（DateTimeOriginal）：快门按下的那一刻。
    pub original: Option<String>,
    /// 拍摄时间的亚秒（SubSecTimeOriginal）：连拍时同一秒里的几张靠它分先后。
    pub original_sub: Option<String>,
    /// 数字化时间（DateTimeDigitized）：没有拍摄时间时的退路。
    pub digitized: Option<String>,
    pub digitized_sub: Option<String>,
}

/// 只读拍摄日期这几项：比 [`parse`] 少读 GPS 与 MakerNote，一个文件夹里几千张图过一遍时快得多。
/// `exif` 可以带 `Exif\0\0` 前缀；不是合法的 TIFF 数据返回 `None`。
pub fn stamps(exif: &[u8]) -> Option<Stamps> {
    let r = Reader::new(tiff_data(exif))?;
    if r.u16(2)? != 42 {
        return None;
    }
    let main = r.ifd(r.u32(4)? as usize);
    let sub = main
        .number(EXIF_IFD)
        .map_or_else(Ifd::default, |at| r.ifd(at as usize));
    let own = |tag: u16| sub.text(tag).map(str::to_owned);
    Some(Stamps {
        original: own(ORIGINAL),
        original_sub: own(ORIGINAL_SUB),
        digitized: own(DIGITIZED),
        digitized_sub: own(DIGITIZED_SUB),
    })
}

/// ASCII 类型的字段里，实际放的多半是 UTF-8，也常有按 Windows-1252 写的西欧文字
/// （版权符号 `©` 是 0xA9）：合法的 UTF-8 照原样，否则逐字节按 Windows-1252 读。
fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
    }
}

/// Windows-1252 的一个字节：0x80–0x9F 是标点与几个带符号的字母，其余同 Latin-1；
/// 没有定义的 5 个读成 U+FFFD。
fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{FFFD}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{FFFD}', 'Ž',
        '\u{FFFD}', '\u{FFFD}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
        '\u{FFFD}', 'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[usize::from(b - 0x80)],
        _ => char::from(b),
    }
}

impl Reader<'_> {
    pub(super) fn ifd(&self, at: usize) -> Ifd {
        Ifd(self
            .positions(at)
            .filter_map(|entry| self.entry_value(entry))
            .collect())
    }

    /// 位置 `entry` 处的条目：标签与读出来的值。
    fn entry_value(&self, entry: usize) -> Option<(u16, Value)> {
        let e = self.raw_entry(entry, MAX_VALUE_BYTES)?;
        Some((e.tag, self.value(e.kind, e.value)))
    }

    fn value(&self, kind: u16, raw: &[u8]) -> Value {
        let numbers = |width: usize, f: &dyn Fn(&[u8]) -> f64| {
            Value::Numbers(raw.chunks_exact(width).map(f).collect())
        };
        let ratio = |num: f64, den: f64| if den == 0.0 { f64::NAN } else { num / den };
        match kind {
            2 => {
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                Value::Text(decode_text(&raw[..end]).trim().to_string())
            }
            1 | 7 => Value::Bytes(raw.to_vec()),
            3 => numbers(2, &|b| f64::from(self.from2(b))),
            8 => numbers(2, &|b| f64::from(self.from2(b) as i16)),
            // 13 是 IFD（子表的偏移），当 LONG 读
            4 | 13 => numbers(4, &|b| f64::from(self.from4(b))),
            9 => numbers(4, &|b| f64::from(self.from4(b) as i32)),
            5 => numbers(8, &|b| {
                ratio(
                    f64::from(self.from4(&b[..4])),
                    f64::from(self.from4(&b[4..])),
                )
            }),
            // 10：SRATIONAL（`unit` 已经把别的类型挡在外面）
            _ => numbers(8, &|b| {
                ratio(
                    f64::from(self.from4(&b[..4]) as i32),
                    f64::from(self.from4(&b[4..]) as i32),
                )
            }),
        }
    }

    /// 按数据的字节序读 `b` 开头的 2 或 4 个字节；调用的人保证 `b` 够长。
    fn from2(&self, b: &[u8]) -> u16 {
        let a = [b[0], b[1]];
        if self.little {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        }
    }

    fn from4(&self, b: &[u8]) -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        if self.little {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::ENTRY, *};

    fn w16(little: bool, v: u16) -> [u8; 2] {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    fn w32(little: bool, v: u32) -> [u8; 4] {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    /// 拼一个 TIFF：主表里是 `entries`（标签，类型，个数，值的字节）；
    /// 值不超过 4 字节的放在条目里，更长的接在表后面。
    fn tiff(little: bool, entries: &[(u16, u16, u32, &[u8])]) -> Vec<u8> {
        let mut t = if little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        t.extend(w16(little, 42));
        t.extend(w32(little, 8));
        t.extend(w16(little, entries.len() as u16));
        let mut tail_at = 8 + 2 + entries.len() * ENTRY + 4;
        let mut tail: Vec<u8> = Vec::new();
        for &(tag, kind, count, value) in entries {
            t.extend(w16(little, tag));
            t.extend(w16(little, kind));
            t.extend(w32(little, count));
            if value.len() <= 4 {
                t.extend(value);
                t.extend(vec![0; 4 - value.len()]);
            } else {
                t.extend(w32(little, tail_at as u32));
                tail.extend(value);
                tail_at += value.len();
            }
        }
        t.extend(w32(little, 0));
        t.extend(tail);
        t
    }

    #[test]
    fn values_of_every_type_are_read_in_both_byte_orders() {
        for little in [true, false] {
            let pair = |a: u32, b: u32| [w32(little, a), w32(little, b)].concat();
            let data = tiff(
                little,
                &[
                    (0x0100, 2, 6, b"Canon\0"),
                    (0x0101, 3, 1, &w16(little, 400)),
                    (0x0102, 4, 1, &w32(little, 70_000)),
                    (0x0103, 5, 1, &pair(1, 250)),
                    (0x0104, 10, 1, &pair((-2i32) as u32, 3)),
                    (0x0105, 8, 1, &w16(little, (-5i16) as u16)),
                    (0x0106, 7, 4, b"0231"),
                    (0x0107, 5, 1, &pair(5, 0)),
                    (0x0108, 9, 1, &w32(little, (-7i32) as u32)),
                    (
                        0x0109,
                        3,
                        3,
                        &[w16(little, 1), w16(little, 2), w16(little, 3)].concat(),
                    ),
                ],
            );
            let t = parse(&data).expect("合法的数据");
            assert_eq!(t.little, little);
            assert_eq!(t.main.text(0x0100), Some("Canon"));
            assert_eq!(t.main.number(0x0101), Some(400.0));
            assert_eq!(t.main.number(0x0102), Some(70_000.0));
            assert_eq!(t.main.number(0x0103), Some(1.0 / 250.0));
            assert_eq!(t.main.number(0x0104), Some(-2.0 / 3.0));
            assert_eq!(t.main.number(0x0105), Some(-5.0));
            assert_eq!(t.main.bytes(0x0106), Some(&b"0231"[..]));
            assert_eq!(t.main.number(0x0107), None, "分母为 0 的有理数不算数");
            assert!(t.main.numbers(0x0107).is_some_and(|n| n[0].is_nan()));
            assert_eq!(t.main.number(0x0108), Some(-7.0));
            assert_eq!(t.main.numbers(0x0109), Some(&[1.0, 2.0, 3.0][..]));
        }
    }

    /// 主表有两个条目，分别指向 Exif 子表与 GPS 子表（各有一个 ASCII 条目）。
    fn with_sub_tables(exif: (u16, &[u8; 4]), gps: (u16, &[u8; 4])) -> Vec<u8> {
        let mut t = b"II".to_vec();
        t.extend(42u16.to_le_bytes());
        t.extend(8u32.to_le_bytes());
        t.extend(2u16.to_le_bytes());
        let exif_at = 8 + 2 + 2 * ENTRY + 4;
        let sub_len = 2 + ENTRY + 4;
        for (tag, at) in [(EXIF_IFD, exif_at), (GPS_IFD, exif_at + sub_len)] {
            t.extend(tag.to_le_bytes());
            t.extend(4u16.to_le_bytes());
            t.extend(1u32.to_le_bytes());
            t.extend((at as u32).to_le_bytes());
        }
        t.extend(0u32.to_le_bytes());
        for (tag, text) in [exif, gps] {
            t.extend(1u16.to_le_bytes());
            t.extend(tag.to_le_bytes());
            t.extend(2u16.to_le_bytes());
            t.extend(4u32.to_le_bytes());
            t.extend(text);
            t.extend(0u32.to_le_bytes());
        }
        t
    }

    #[test]
    fn the_exif_and_gps_tables_are_followed() {
        let t = with_sub_tables((0xA434, b"Abc\0"), (0x0001, b"N\0\0\0"));
        let tags = parse(&t).unwrap();
        assert_eq!(tags.exif.text(0xA434), Some("Abc"));
        assert_eq!(tags.gps.text(0x0001), Some("N"));
        assert!(tags.main.get(0xA434).is_none(), "子表的标签不在主表里");
        assert!(tags.exif.get(0x0001).is_none());
    }

    #[test]
    fn a_pointer_to_nowhere_gives_an_empty_table() {
        let mut t = with_sub_tables((0xA434, b"Abc\0"), (0x0001, b"N\0\0\0"));
        // Exif 指针改成指到数据之外
        t[18..22].copy_from_slice(&1_000_000u32.to_le_bytes());
        let tags = parse(&t).unwrap();
        assert!(tags.exif.get(0xA434).is_none());
        assert_eq!(tags.gps.text(0x0001), Some("N"), "另一张表不受影响");
    }

    #[test]
    fn the_exif_prefix_is_accepted() {
        let mut data = b"Exif\0\0".to_vec();
        data.extend(tiff(true, &[(0x010F, 2, 5, b"Sony\0")]));
        assert_eq!(parse(&data).unwrap().main.text(0x010F), Some("Sony"));
    }

    #[test]
    fn broken_data_is_survived() {
        assert!(parse(b"").is_none());
        assert!(parse(b"garbage").is_none());
        // 魔数不是 42
        let mut bigtiff = tiff(true, &[(1, 3, 1, &[1, 0])]);
        bigtiff[2] = 43;
        assert!(parse(&bigtiff).is_none());
        // 主表在数据之外：空表，不 panic
        let mut far = tiff(true, &[(1, 3, 1, &[1, 0])]);
        far[4..8].copy_from_slice(&1_000_000u32.to_le_bytes());
        assert!(parse(&far).unwrap().main.get(1).is_none());
        // 值的偏移在数据之外 / 个数大得离谱 / 类型不认识：只丢掉那一个条目
        let ok = (0x0200, 3, 1, &[7u8, 0][..]);
        let mut data = tiff(true, &[(0x0100, 2, 9, b"toolong!!"), ok]);
        data[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        let t = parse(&data).unwrap();
        assert!(t.main.get(0x0100).is_none());
        assert_eq!(t.main.number(0x0200), Some(7.0));
        for bad in [
            (0x0100, 3, u32::MAX, &[0u8, 0, 0, 0][..]),
            (0x0100, 99, 1, &[0, 0, 0, 0]),
        ] {
            let t = parse(&tiff(true, &[bad, ok])).unwrap();
            assert!(t.main.get(0x0100).is_none());
            assert_eq!(t.main.number(0x0200), Some(7.0));
        }
        // 条目表被截断
        let full = tiff(true, &[(0x0100, 3, 1, &[1, 0]), ok]);
        let t = parse(&full[..full.len() - 20]).unwrap();
        assert!(t.main.get(0x0200).is_none());
    }

    #[test]
    fn a_link_to_itself_does_not_loop() {
        // 主表的 Exif 指针指回主表自己：当作子表读一遍就完，不递归
        let t = tiff(true, &[(EXIF_IFD, 4, 1, &8u32.to_le_bytes())]);
        let tags = parse(&t).unwrap();
        assert!(tags.exif.get(EXIF_IFD).is_some());
        assert!(tags.gps.get(EXIF_IFD).is_none());
    }

    #[test]
    fn text_is_cut_at_the_nul_and_trimmed() {
        let data = tiff(
            true,
            &[
                (0x0100, 2, 13, b"  Nikon \0xyz\0"),
                (0x0101, 2, 1, b"\0"),
                // 不是合法的 UTF-8：按 Windows-1252 读，不丢整个值
                (0x0102, 2, 6, b"ab\xFFcd\0"),
                (0x0103, 2, 14, b"\xA9 2010 Ren\xE9\x92s\0"),
                (0x0104, 2, 7, b"\x81\x8D\x8F\x90\x9D\x80\0"),
                (0x0105, 2, 7, "©é\u{4E2D}".as_bytes()),
            ],
        );
        let t = parse(&data).unwrap();
        assert_eq!(t.main.text(0x0100), Some("Nikon"));
        assert_eq!(t.main.text(0x0101), None, "空字符串不算有");
        assert_eq!(t.main.text(0x0102), Some("abÿcd"));
        assert_eq!(t.main.text(0x0103), Some("© 2010 René’s"));
        assert_eq!(
            t.main.text(0x0104),
            Some("\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}€")
        );
        assert_eq!(t.main.text(0x0105), Some("©é中"));
    }
}
