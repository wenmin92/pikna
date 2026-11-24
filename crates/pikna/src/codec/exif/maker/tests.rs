//! MakerNote 各家的版式：用拼出来的数据检查认得出来、读得对，坏数据不出事。
//! 拼数据的这几个函数也给 `sheet::exif` 的测试用。

use super::*;
use crate::codec::exif::tags;

/// 字节序。
#[derive(Clone, Copy)]
pub(crate) struct Order(pub(crate) bool);

impl Order {
    pub(crate) const LE: Order = Order(true);
    pub(crate) const BE: Order = Order(false);

    fn u16(self, v: u16) -> [u8; 2] {
        if self.0 {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    fn u32(self, v: u32) -> [u8; 4] {
        if self.0 {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    fn mark(self) -> &'static [u8] {
        if self.0 {
            b"II"
        } else {
            b"MM"
        }
    }
}

/// 一个条目：标签、字段类型、个数、值的字节（已经是目标字节序）。
pub(crate) struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    value: Vec<u8>,
}

pub(crate) fn ascii(tag: u16, s: &str) -> Entry {
    let mut value = s.as_bytes().to_vec();
    value.push(0);
    Entry {
        tag,
        kind: 2,
        count: value.len() as u32,
        value,
    }
}

pub(crate) fn shorts(o: Order, tag: u16, v: &[u16]) -> Entry {
    Entry {
        tag,
        kind: 3,
        count: v.len() as u32,
        value: v.iter().flat_map(|&x| o.u16(x)).collect(),
    }
}

pub(crate) fn long(o: Order, tag: u16, v: u32) -> Entry {
    Entry {
        tag,
        kind: 4,
        count: 1,
        value: o.u32(v).to_vec(),
    }
}

pub(crate) fn rationals(o: Order, tag: u16, pairs: &[(u32, u32)]) -> Entry {
    Entry {
        tag,
        kind: 5,
        count: pairs.len() as u32,
        value: pairs
            .iter()
            .flat_map(|&(n, d)| [o.u32(n), o.u32(d)].concat())
            .collect(),
    }
}

pub(crate) fn undefined(tag: u16, bytes: &[u8]) -> Entry {
    Entry {
        tag,
        kind: 7,
        count: bytes.len() as u32,
        value: bytes.to_vec(),
    }
}

/// 指向子表的偏移（字段类型 13，Olympus 用）。
pub(crate) fn sub_table(o: Order, tag: u16, at: u32) -> Entry {
    Entry {
        tag,
        kind: 13,
        count: 1,
        value: o.u32(at).to_vec(),
    }
}

/// 表的字节：表放在整块数据的 `at` 处，值的偏移从 `base` 算起；放不进条目的值接在表后面。
pub(crate) fn table(o: Order, at: usize, base: usize, entries: &[Entry]) -> Vec<u8> {
    table_by(o, at, base as i64, entries)
}

/// 同 [`table`]，偏移的零点 `base` 可以是负的（值的偏移比实际位置大）。
fn table_by(o: Order, at: usize, base: i64, entries: &[Entry]) -> Vec<u8> {
    let mut out = o.u16(entries.len() as u16).to_vec();
    let mut tail_at = at + 2 + entries.len() * 12 + 4;
    let mut tail: Vec<u8> = Vec::new();
    for e in entries {
        out.extend(o.u16(e.tag));
        out.extend(o.u16(e.kind));
        out.extend(o.u32(e.count));
        if e.value.len() <= 4 {
            out.extend(&e.value);
            out.extend(vec![0; 4 - e.value.len()]);
        } else {
            out.extend(o.u32((tail_at as i64 - base) as u32));
            tail.extend(&e.value);
            tail_at += e.value.len();
        }
    }
    out.extend(o.u32(0));
    out.extend(tail);
    out
}

/// 整块 EXIF（TIFF）：主表里有厂商、机型，和指向 Exif 子表的指针；子表里只有 MakerNote。
/// `note` 拿到 MakerNote 将放在整块数据里的位置，返回它的字节。
pub(crate) fn tiff(
    o: Order,
    make: &str,
    model: &str,
    note: impl FnOnce(usize) -> Vec<u8>,
) -> Vec<u8> {
    tiff_with(o, make, model, Vec::new(), note)
}

/// 同 [`tiff`]，Exif 子表里在 MakerNote 之前还有 `extra` 这几个条目。
pub(crate) fn tiff_with(
    o: Order,
    make: &str,
    model: &str,
    extra: Vec<Entry>,
    note: impl FnOnce(usize) -> Vec<u8>,
) -> Vec<u8> {
    let main = |exif_at: u32| {
        table(
            o,
            8,
            0,
            &[
                ascii(0x010F, make),
                ascii(0x0110, model),
                long(o, 0x8769, exif_at),
            ],
        )
    };
    let exif_at = 8 + main(0).len();
    // MakerNote 的条目排在最后，它的值接在前面各条目放不下的值之后
    let before: usize = extra
        .iter()
        .filter(|e| e.value.len() > 4)
        .map(|e| e.value.len())
        .sum();
    let note_at = exif_at + 2 + (extra.len() + 1) * 12 + 4 + before;
    let note = note(note_at);
    let mut entries = extra;
    entries.push(Entry {
        tag: 0x927C,
        kind: 7,
        count: note.len() as u32,
        value: note,
    });
    let exif = table(o, exif_at, 0, &entries);
    let mut out = o.mark().to_vec();
    out.extend(o.u16(42));
    out.extend(o.u32(8));
    out.extend(main(exif_at as u32));
    out.extend(exif);
    out
}

// 以下各家的 MakerNote（版式见 `layout`）。

/// Canon：没有前缀，表从头开始，偏移从整块数据的开头算。
pub(crate) fn canon(outer: Order, note: Order, entries: &[Entry]) -> Vec<u8> {
    tiff(outer, "Canon", "Canon EOS 20D", |at| {
        table(note, at, 0, entries)
    })
}

/// Canon 的 MakerNote 被别的软件挪过位置：值的偏移还是原来的（比现在小 `stored`），
/// 末尾的 8 个字节说这块原先在 `at - claimed`；`stored` 与 `claimed` 一致才是一份正常的“重存过”的数据。
/// 前面垫了 5000 个字节，好让原位置在前面。
pub(crate) fn canon_footer(
    outer: Order,
    note: Order,
    entries: &[Entry],
    stored: i64,
    claimed: i64,
    mark: &[u8],
) -> Vec<u8> {
    let padding = vec![undefined(0x9286, &[0; 5000])];
    tiff_with(outer, "Canon", "Canon EOS 20D", padding, |at| {
        let mut out = table_by(note, at, stored, entries);
        out.extend(mark);
        out.extend(note.u32((at as i64 - claimed) as u32));
        out
    })
}

/// Canon 的尾巴标记：和 MakerNote 同字节序的 TIFF 头。
pub(crate) fn canon_mark(note: Order) -> &'static [u8] {
    if note.0 {
        b"II*\0"
    } else {
        b"MM\0*"
    }
}

/// Nikon（版本 2）：前缀之后自带一个 TIFF 头，表与偏移都从那个头算起。
pub(crate) fn nikon(outer: Order, note: Order, entries: &[Entry]) -> Vec<u8> {
    tiff(outer, "NIKON CORPORATION", "NIKON D70", |at| {
        let base = at + 10;
        let mut out = b"Nikon\0\x02\x10\0\0".to_vec();
        out.extend(note.mark());
        out.extend(note.u16(42));
        out.extend(note.u32(8));
        out.extend(table(note, base + 8, base, entries));
        out
    })
}

/// Fujifilm：一律小端，4 个字节说明表的位置，偏移从这一块的开头算。
pub(crate) fn fujifilm(outer: Order, entries: &[Entry]) -> Vec<u8> {
    tiff(outer, "FUJIFILM", "FinePix X100", |at| {
        let mut out = b"FUJIFILM".to_vec();
        out.extend(12u32.to_le_bytes());
        out.extend(table(Order::LE, at + 12, at, entries));
        out
    })
}

/// Panasonic、Sony：12 个字节的前缀，偏移从整块数据的开头算。
pub(crate) fn prefixed(outer: Order, make: &str, prefix: &[u8], entries: &[Entry]) -> Vec<u8> {
    tiff(outer, make, "X", |at| {
        let mut out = prefix.to_vec();
        out.extend(table(outer, at + prefix.len(), 0, entries));
        out
    })
}

/// Olympus（新）：前缀里有字节序，偏移从这一块的开头算；主表里的 0x2010 指向设备信息子表。
pub(crate) fn olympus(outer: Order, entries: &[Entry], equipment: &[Entry]) -> Vec<u8> {
    tiff(outer, "OLYMPUS IMAGING CORP.", "E-M1", |at| {
        let o = Order::LE;
        let mut main_entries = vec![sub_table(o, 0x2010, 0)];
        main_entries.extend(entries.iter().map(|e| Entry {
            tag: e.tag,
            kind: e.kind,
            count: e.count,
            value: e.value.clone(),
        }));
        // 子表紧跟在主表（连同它的值）后面
        let main_len = table(o, at + 12, at, &main_entries).len();
        main_entries[0] = sub_table(o, 0x2010, (12 + main_len) as u32);
        let mut out = b"OLYMPUS\0II\x03\0".to_vec();
        out.extend(table(o, at + 12, at, &main_entries));
        out.extend(table(o, at + 12 + main_len, at, equipment));
        out
    })
}

/// Olympus（老）：8 个字节的前缀，偏移从整块数据的开头算。
pub(crate) fn olympus_old(outer: Order, entries: &[Entry]) -> Vec<u8> {
    prefixed(outer, "OLYMPUS OPTICAL CO.,LTD", b"OLYMP\0\x01\0", entries)
}

/// Olympus E-1 一代：老前缀，设备信息子表写成 UNDEFINED，内容就是子表本身，偏移从整块数据的开头算。
pub(crate) fn olympus_e1(outer: Order, equipment: &[Entry]) -> Vec<u8> {
    tiff(outer, "OLYMPUS CORPORATION", "E-1", |at| {
        // 主表有两个条目，设备信息接在它后面
        let sub_at = at + 8 + 2 + 2 * 12 + 4;
        let sub = table(outer, sub_at, 0, equipment);
        let main = [ascii(0x0209, "ID"), undefined(0x2010, &sub)];
        let mut out = b"OLYMP\0\x02\0".to_vec();
        out.extend(table(outer, at + 8, 0, &main));
        out
    })
}

fn maker_of(raw: &[u8]) -> Option<Note> {
    tags::parse(raw).and_then(|t| t.maker)
}

#[test]
fn canon_has_no_prefix_and_is_recognised_by_the_make() {
    for outer in [Order::LE, Order::BE] {
        let raw = canon(
            outer,
            outer,
            &[
                shorts(outer, 0x0001, &[8, 0, 0, 3]),
                ascii(0x0009, "Taro"),
                long(outer, 0x000C, 123_456),
            ],
        );
        let note = maker_of(&raw).expect("认得出 Canon");
        assert_eq!(note.brand, Brand::Canon);
        assert_eq!(note.main.text(0x0009), Some("Taro"));
        assert_eq!(note.main.number(0x000C), Some(123_456.0));
        assert_eq!(note.main.numbers(0x0001), Some(&[8.0, 0.0, 0.0, 3.0][..]));
        assert!(note.extra.get(0x0009).is_none());
    }
}

#[test]
fn a_canon_note_in_the_other_byte_order_is_still_read() {
    // 图被别的软件重存过：外层改成了大端，MakerNote 原样带着，还是小端
    for (outer, note) in [(Order::BE, Order::LE), (Order::LE, Order::BE)] {
        let raw = canon(
            outer,
            note,
            &[ascii(0x0009, "Taro"), long(note, 0x000C, 99)],
        );
        let found = maker_of(&raw).expect("字节序不同也认得");
        assert_eq!(found.main.text(0x0009), Some("Taro"));
        assert_eq!(found.main.number(0x000C), Some(99.0));
    }
}

fn canon_values() -> Vec<Entry> {
    vec![
        shorts(Order::LE, 0x0001, &[92, 1, 2, 3, 4, 5, 6, 7]),
        ascii(0x0009, "Taro"),
        long(Order::LE, 0x000C, 330_113_864),
    ]
}

#[test]
fn a_moved_canon_note_is_read_through_its_footer() {
    // 正的：MakerNote 挪到了更后面；负的：挪到了更前面
    for moved in [4086, 37, -20] {
        for (outer, note) in [
            (Order::LE, Order::LE),
            (Order::BE, Order::BE),
            (Order::BE, Order::LE),
        ] {
            let entries = [
                shorts(note, 0x0001, &[92, 1, 2, 3, 4, 5, 6, 7]),
                ascii(0x0009, "Taro"),
                long(note, 0x000C, 330_113_864),
            ];
            let raw = canon_footer(outer, note, &entries, moved, moved, canon_mark(note));
            let found = maker_of(&raw).expect("认得出 Canon");
            let ctx = format!("moved {moved} outer le={} note le={}", outer.0, note.0);
            assert_eq!(found.main.text(0x0009), Some("Taro"), "{ctx}");
            assert_eq!(
                found.main.numbers(0x0001),
                Some(&[92.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0][..]),
                "{ctx}"
            );
            assert_eq!(found.main.number(0x000C), Some(330_113_864.0), "{ctx}");
        }
    }
}

#[test]
fn a_stale_footer_is_ignored() {
    // 偏移本来就是对的（有的软件改了偏移，没改尾巴）：值正好排到尾巴跟前，不该再补
    let raw = canon_footer(
        Order::LE,
        Order::LE,
        &canon_values(),
        0,
        500,
        canon_mark(Order::LE),
    );
    let found = maker_of(&raw).expect("认得出 Canon");
    assert_eq!(found.main.text(0x0009), Some("Taro"));
    assert_eq!(found.main.numbers(0x0001).map(<[f64]>::len), Some(8));
}

#[test]
fn a_footer_that_is_not_a_tiff_mark_in_the_note_order_is_not_trusted() {
    let wrong: [&[u8]; 3] = [
        // 字节序反了、魔数不对、根本不是标记
        canon_mark(Order::BE),
        b"II+\0",
        b"\0\0\0\0",
    ];
    for mark in wrong {
        let raw = canon_footer(Order::LE, Order::LE, &canon_values(), 100, 100, mark);
        let found = maker_of(&raw).expect("表还是认得出的");
        // 偏移差了 100 又没有可信的尾巴：值读不对，但不能读出别的有模有样的东西来
        assert_ne!(found.main.text(0x0009), Some("Taro"), "{mark:?}");
    }
}

#[test]
fn a_footer_changes_nothing_when_the_note_was_not_moved() {
    let raw = canon_footer(
        Order::LE,
        Order::LE,
        &canon_values(),
        0,
        0,
        canon_mark(Order::LE),
    );
    let found = maker_of(&raw).expect("认得出 Canon");
    assert_eq!(found.main.text(0x0009), Some("Taro"));
}

#[test]
fn without_the_canon_make_a_prefixless_note_is_not_guessed() {
    let raw = tiff(Order::LE, "Acme", "X1", |at| {
        table(Order::LE, at, 0, &[ascii(0x0009, "Taro")])
    });
    assert!(maker_of(&raw).is_none());
}

#[test]
fn nikon_carries_its_own_tiff_header() {
    for outer in [Order::LE, Order::BE] {
        for note in [Order::LE, Order::BE] {
            let raw = nikon(
                outer,
                note,
                &[
                    ascii(0x001D, "No= 00002539"),
                    long(note, 0x00A7, 5062),
                    rationals(note, 0x0084, &[(18, 1), (70, 1), (7, 2), (9, 2)]),
                ],
            );
            let found = maker_of(&raw).expect("认得出 Nikon");
            assert_eq!(found.brand, Brand::Nikon);
            assert_eq!(found.main.text(0x001D), Some("No= 00002539"));
            assert_eq!(found.main.number(0x00A7), Some(5062.0));
            assert_eq!(
                found.main.numbers(0x0084),
                Some(&[18.0, 70.0, 3.5, 4.5][..]),
                "outer le={} note le={}",
                outer.0,
                note.0
            );
        }
    }
}

#[test]
fn the_old_nikon_layout_is_left_alone() {
    // 版本 1 是老卡片机的另一套标签
    let raw = tiff(Order::LE, "NIKON", "E775", |at| {
        let mut out = b"Nikon\0\x01\0".to_vec();
        out.extend(table(Order::LE, at + 8, 0, &[ascii(0x0007, "AF-S")]));
        out
    });
    assert!(maker_of(&raw).is_none());
    // 没有前缀的也不认
    let bare = tiff(Order::LE, "NIKON", "E775", |at| {
        table(Order::LE, at, 0, &[ascii(0x0007, "AF-S")])
    });
    assert!(maker_of(&bare).is_none());
}

#[test]
fn fujifilm_is_always_little_endian_with_offsets_from_the_note() {
    for outer in [Order::LE, Order::BE] {
        let raw = fujifilm(
            outer,
            &[
                ascii(0x1000, "FINE"),
                shorts(Order::LE, 0x1401, &[0x600]),
                ascii(0x0010, "FPX 20892021     Y-6224"),
            ],
        );
        let found = maker_of(&raw).expect("认得出 Fujifilm");
        assert_eq!(found.brand, Brand::Fujifilm);
        assert_eq!(found.main.text(0x1000), Some("FINE"));
        assert_eq!(found.main.number(0x1401), Some(1536.0));
        assert_eq!(found.main.text(0x0010), Some("FPX 20892021     Y-6224"));
    }
}

#[test]
fn panasonic_and_sony_have_a_twelve_byte_prefix() {
    for outer in [Order::LE, Order::BE] {
        let raw = prefixed(
            outer,
            "Panasonic",
            b"Panasonic\0\0\0",
            &[
                ascii(0x0051, "LUMIX G VARIO 12-32/F3.5-5.6"),
                undefined(0x0002, &[0, 0, 2, 0]),
            ],
        );
        let found = maker_of(&raw).expect("认得出 Panasonic");
        assert_eq!(found.brand, Brand::Panasonic);
        assert_eq!(
            found.main.text(0x0051),
            Some("LUMIX G VARIO 12-32/F3.5-5.6")
        );
        assert_eq!(found.main.bytes(0x0002), Some(&[0, 0, 2, 0][..]));
        for prefix in [b"SONY DSC \0\0\0", b"SONY CAM \0\0\0"] {
            let raw = prefixed(outer, "SONY", prefix, &[ascii(0xB020, "Standard")]);
            let found = maker_of(&raw).expect("认得出 Sony");
            assert_eq!(found.brand, Brand::Sony);
            assert_eq!(found.main.text(0xB020), Some("Standard"));
        }
    }
}

#[test]
fn olympus_comes_in_two_layouts() {
    for outer in [Order::LE, Order::BE] {
        let raw = olympus(
            outer,
            &[ascii(0x0209, "OLYMPUS DIGITAL CAMERA")],
            &[
                ascii(0x0101, "BHP200301"),
                ascii(0x0203, "OLYMPUS M.75mm F1.8"),
            ],
        );
        let found = maker_of(&raw).expect("认得出新版 Olympus");
        assert_eq!(found.brand, Brand::Olympus);
        assert_eq!(found.main.text(0x0209), Some("OLYMPUS DIGITAL CAMERA"));
        assert_eq!(found.extra.text(0x0101), Some("BHP200301"));
        assert_eq!(found.extra.text(0x0203), Some("OLYMPUS M.75mm F1.8"));

        let old = olympus_old(outer, &[ascii(0x0209, "OLYMPUS DIGITAL CAMERA")]);
        let found = maker_of(&old).expect("认得出老版 Olympus");
        assert_eq!(found.brand, Brand::Olympus);
        assert_eq!(found.main.text(0x0209), Some("OLYMPUS DIGITAL CAMERA"));
        assert!(found.extra.get(0x0101).is_none());
    }
}

#[test]
fn an_olympus_e1_keeps_its_equipment_table_as_a_plain_value() {
    for outer in [Order::LE, Order::BE] {
        let equipment = [
            ascii(0x0101, "143008611"),
            long(outer, 0x0104, 0x1300),
            ascii(0x0203, "ZUIKO DIGITAL ED 14-54mm F2.8-3.5"),
        ];
        let raw = olympus_e1(outer, &equipment);
        let found = maker_of(&raw).expect("认得出 E-1 一代");
        assert_eq!(found.brand, Brand::Olympus);
        assert_eq!(found.extra.text(0x0101), Some("143008611"));
        assert_eq!(found.extra.number(0x0104), Some(4864.0));
        assert_eq!(
            found.extra.text(0x0203),
            Some("ZUIKO DIGITAL ED 14-54mm F2.8-3.5")
        );
    }
    // 值只有几个字节的 0x2010 不可能是一张表
    let tiny = tiff(Order::LE, "OLYMPUS CORPORATION", "E-1", |at| {
        let mut out = b"OLYMP\0\x02\0".to_vec();
        out.extend(table(
            Order::LE,
            at + 8,
            0,
            &[undefined(0x2010, &[1, 2, 3]), ascii(0x0209, "ID")],
        ));
        out
    });
    let found = maker_of(&tiny).expect("主表还是读得出");
    assert_eq!(found.main.text(0x0209), Some("ID"));
    assert!(found.extra.get(0x0101).is_none());
}

#[test]
fn a_pointer_to_a_sub_table_outside_the_data_gives_an_empty_one() {
    let raw = tiff(Order::LE, "OLYMPUS IMAGING CORP.", "E-M1", |at| {
        let mut out = b"OLYMPUS\0II\x03\0".to_vec();
        out.extend(table(
            Order::LE,
            at + 12,
            at,
            &[sub_table(Order::LE, 0x2010, 1_000_000), ascii(0x0209, "ID")],
        ));
        out
    });
    let found = maker_of(&raw).unwrap();
    assert_eq!(found.main.text(0x0209), Some("ID"));
    assert!(found.extra.get(0x0101).is_none());
}

#[test]
fn big_values_are_dropped_but_the_rest_of_the_table_is_kept() {
    let raw = canon(
        Order::LE,
        Order::LE,
        &[
            undefined(0x4001, &vec![7; tags::MAX_VALUE_BYTES + 1]),
            ascii(0x0009, "Taro"),
        ],
    );
    let found = maker_of(&raw).unwrap();
    assert!(found.main.get(0x4001).is_none());
    assert_eq!(found.main.text(0x0009), Some("Taro"));
}

#[test]
fn a_file_without_a_note_or_with_a_junk_one_gives_none() {
    // 子表里没有 MakerNote
    let no_note = {
        let main = table(Order::LE, 8, 0, &[ascii(0x010F, "Canon")]);
        let mut t = b"II".to_vec();
        t.extend(42u16.to_le_bytes());
        t.extend(8u32.to_le_bytes());
        t.extend(main);
        t
    };
    assert!(maker_of(&no_note).is_none());
    // 前缀对得上，后面是垃圾
    for prefix in [
        &b"Nikon\0\x02\x10\0\0"[..],
        b"FUJIFILM",
        b"Panasonic\0\0\0",
        b"OLYMPUS\0II\x03\0",
        b"OLYMP\0\x01\0",
    ] {
        let raw = tiff(Order::LE, "X", "Y", |_| prefix.to_vec());
        assert!(
            maker_of(&raw).is_none_or(|n| n.main.get(1).is_none()),
            "{prefix:?}"
        );
    }
}

/// 一点点伪随机：够把各个字节都弄坏一遍。
fn noise(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn damaged_notes_never_panic() {
    let o = Order::LE;
    let samples = [
        canon(o, o, &[ascii(0x0009, "Taro"), long(o, 0x000C, 1)]),
        canon_footer(o, o, &canon_values(), 100, 100, canon_mark(o)),
        canon_footer(o, o, &canon_values(), -20, -20, canon_mark(o)),
        nikon(o, o, &[ascii(0x001D, "123"), long(o, 0x00A7, 4)]),
        fujifilm(o, &[ascii(0x1000, "FINE")]),
        prefixed(o, "Panasonic", b"Panasonic\0\0\0", &[ascii(0x0051, "L")]),
        prefixed(o, "SONY", b"SONY DSC \0\0\0", &[ascii(0xB020, "Vivid")]),
        olympus(o, &[ascii(0x0209, "ID")], &[ascii(0x0101, "S")]),
        olympus_old(o, &[ascii(0x0209, "ID")]),
        olympus_e1(o, &[ascii(0x0101, "S")]),
    ];
    let mut state = 0x9E37_79B9_7F4A_7C15;
    for sample in &samples {
        // 在每个位置截断
        for len in 0..sample.len() {
            let _ = tags::parse(&sample[..len]);
        }
        // 随机改坏几个字节
        for _ in 0..400 {
            let mut bytes = sample.clone();
            for _ in 0..1 + noise(&mut state) % 4 {
                let at = noise(&mut state) as usize % bytes.len();
                bytes[at] = noise(&mut state) as u8;
            }
            let _ = tags::parse(&bytes);
        }
    }
}
