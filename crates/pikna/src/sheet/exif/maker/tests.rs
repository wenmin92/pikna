use super::super::groups;
use super::*;
use crate::codec::exif::maker::tests::{
    ascii, canon_footer, canon_mark, fujifilm, long, nikon, olympus, olympus_e1, olympus_old,
    prefixed, rationals, shorts, table, tiff, tiff_with, undefined, Entry, Order,
};
use crate::codec::exif::tags;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::meta::Descriptive;
use crate::sheet::Group;

const LE: Order = Order::LE;

/// 读 `raw` 里的 MakerNote，机型取主表里的。
fn facts_of(raw: &[u8]) -> Facts {
    let t = tags::parse(raw).expect("合法的数据");
    let note = t.maker.as_ref().expect("认得出的 MakerNote");
    facts(note, t.main.text(0x0110))
}

/// Canon 的“机身设置”：第 0 项是字节数，其余按位置填。
fn settings(fill: &[(usize, u16)]) -> Entry {
    let mut v = [0u16; 46];
    v[0] = 92;
    for &(at, value) in fill {
        v[at] = value;
    }
    shorts(LE, 0x0001, &v)
}

fn canon_with(model: &str, entries: &[Entry]) -> Vec<u8> {
    tiff(LE, "Canon", model, |at| table(LE, at, 0, entries))
}

#[test]
fn an_old_canon_has_a_focal_range_a_serial_an_owner_and_a_firmware() {
    let raw = canon_with(
        "Canon EOS 20D",
        &[
            settings(&[(3, 3), (7, 1), (23, 85), (24, 17), (25, 1)]),
            ascii(0x0007, "Firmware Version 1.0.7"),
            ascii(0x0009, "Taro"),
            long(LE, 0x000C, 330_113_864),
        ],
    );
    assert_eq!(
        facts_of(&raw),
        Facts {
            lens: Some("17-85 mm".into()),
            serial: Some("0330113864".into()),
            owner: Some("Taro".into()),
            firmware: Some("1.0.7".into()),
            focus: Some("连续自动对焦 (AI Servo AF)".into()),
            quality: Some("精细".into()),
            ..Facts::default()
        }
    );
}

#[test]
fn canon_settings_must_start_with_their_own_size() {
    // 第 0 项不是字节数：读的多半是别处的数据，一概不信
    let mut v = [0u16; 46];
    v[0] = 1;
    for (at, value) in [(3, 3), (7, 1), (23, 85), (24, 17), (25, 1)] {
        v[at] = value;
    }
    let raw = canon_with(
        "Canon EOS 20D",
        &[shorts(LE, 0x0001, &v), ascii(0x0009, "Taro")],
    );
    let f = facts_of(&raw);
    assert_eq!((f.lens, f.focus, f.quality), (None, None, None));
    assert_eq!(f.owner.as_deref(), Some("Taro"), "别的字段不受牵连");
    // 个数不一定是 46，第 0 项是字节数就行
    let short = canon_with("Canon EOS 20D", &[shorts(LE, 0x0001, &[8, 0, 0, 3])]);
    assert_eq!(facts_of(&short).quality.as_deref(), Some("精细"));
}

#[test]
fn a_moved_canon_note_still_gives_its_facts() {
    for moved in [4086, -20] {
        let mut v = [0u16; 46];
        v[0] = 92;
        v[3] = 3;
        v[7] = 2;
        let entries = [
            shorts(LE, 0x0001, &v),
            ascii(0x0007, "Firmware Version 1.0.8"),
        ];
        let raw = canon_footer(LE, LE, &entries, moved, moved, canon_mark(LE));
        let f = facts_of(&raw);
        assert_eq!(f.quality.as_deref(), Some("精细"), "moved {moved}");
        assert_eq!(f.focus.as_deref(), Some("智能自动对焦 (AI Focus AF)"));
        assert_eq!(f.firmware.as_deref(), Some("1.0.8"));
    }
}

#[test]
fn firmware_versions_that_say_nothing_are_dropped() {
    assert_eq!(version("Firmware Version 1.0.7").as_deref(), Some("1.0.7"));
    assert_eq!(version("Firmware 1.0.2").as_deref(), Some("1.0.2"));
    assert_eq!(version("Firmware Version 1.00").as_deref(), Some("1.00"));
    assert_eq!(version("Firmware Version 00.00"), None);
    assert_eq!(version("0.0.0"), None);
    assert_eq!(version("beta"), None);
    assert_eq!(version(""), None);
}

#[test]
fn a_canon_lens_model_beats_the_focal_range() {
    let raw = canon_with(
        "Canon EOS 5D Mark III",
        &[
            settings(&[(23, 105), (24, 24), (25, 1)]),
            ascii(0x0095, "EF24-105mm f/4L IS USM"),
        ],
    );
    assert_eq!(
        facts_of(&raw).lens.as_deref(),
        Some("EF24-105mm f/4L IS USM")
    );
}

#[test]
fn canon_focal_lengths_are_divided_by_the_units_and_must_make_sense() {
    // 单位是 1000 份/毫米的机型
    let raw = canon_with(
        "Canon PowerShot S95",
        &[settings(&[(23, 18_000), (24, 6_000), (25, 1000)])],
    );
    assert_eq!(facts_of(&raw).lens.as_deref(), Some("6-18 mm"));
    // 定焦
    let prime = canon_with("Canon EOS 5D", &[settings(&[(23, 50), (24, 50), (25, 1)])]);
    assert_eq!(facts_of(&prime).lens.as_deref(), Some("50 mm"));
    // 单位是 0、最长比最短还短、全是 0：都不要
    for bad in [
        &[(23, 85), (24, 17), (25, 0)][..],
        &[(23, 17), (24, 85), (25, 1)],
        &[],
    ] {
        let raw = canon_with("Canon EOS 20D", &[settings(bad)]);
        assert_eq!(facts_of(&raw).lens, None, "{bad:?}");
    }
}

#[test]
fn canon_serials_are_written_the_way_the_model_shows_them() {
    let serial = |model: &str| {
        let raw = canon_with(model, &[long(LE, 0x000C, 0x0102_0003)]);
        facts_of(&raw).serial
    };
    assert_eq!(serial("Canon EOS 20D").as_deref(), Some("0016908291"));
    assert_eq!(serial("Canon EOS-1D Mark II").as_deref(), Some("16908291"));
    assert_eq!(serial("Canon EOS D30").as_deref(), Some("010200003"));
    // 没填就是 0
    let raw = canon_with("Canon EOS 20D", &[long(LE, 0x000C, 0)]);
    assert_eq!(facts_of(&raw).serial, None);
}

#[test]
fn a_canon_owner_that_says_unknown_is_not_an_owner() {
    let raw = canon_with("Canon EOS 20D", &[ascii(0x0009, "unknown")]);
    assert_eq!(facts_of(&raw).owner, None);
}

#[test]
fn canon_focus_and_quality_names() {
    let of = |focus: u16, quality: u16| {
        let raw = canon_with("Canon EOS 20D", &[settings(&[(3, quality), (7, focus)])]);
        let f = facts_of(&raw);
        (f.focus, f.quality)
    };
    let (focus, quality) = of(0, 4);
    assert_eq!(focus.as_deref(), Some("单次自动对焦 (One-Shot AF)"));
    assert_eq!(quality.as_deref(), Some("RAW"));
    assert_eq!(of(3, 2).0.as_deref(), Some("手动对焦"));
    assert_eq!(of(257, 5).0.as_deref(), Some("连续自动对焦（实时取景）"));
    // 表里没有的值不列
    assert_eq!(of(9999, 9999), (None, None));
}

#[test]
fn a_nikon_reads_lens_serial_shutter_count_focus_quality_and_picture_control() {
    let mut control = b"0100".to_vec();
    control.extend(b"STANDARD");
    control.resize(24, 0);
    control.extend(b"STANDARD");
    control.resize(58, 0);
    for note in [LE, Order::BE] {
        let raw = nikon(
            LE,
            note,
            &[
                shorts(note, 0x0003, &[1]),
                ascii(0x0004, "FINE"),
                ascii(0x0007, "AF-S"),
                ascii(0x001D, "No= 00002539"),
                undefined(0x0023, &control),
                rationals(note, 0x0084, &[(18, 1), (70, 1), (7, 2), (9, 2)]),
                long(note, 0x00A7, 5062),
            ],
        );
        assert_eq!(
            facts_of(&raw),
            Facts {
                lens: Some("18-70 mm f/3.5-4.5".into()),
                serial: Some("00002539".into()),
                shutter_count: Some(5062),
                focus: Some("单次自动对焦 (AF-S)".into()),
                quality: Some("精细".into()),
                style: Some("Standard".into()),
                ..Facts::default()
            },
            "note le={}",
            note.0
        );
    }
}

#[test]
fn nikon_prime_lenses_and_focus_words() {
    let raw = nikon(
        LE,
        LE,
        &[rationals(
            LE,
            0x0084,
            &[(50, 1), (50, 1), (18, 10), (18, 10)],
        )],
    );
    assert_eq!(facts_of(&raw).lens.as_deref(), Some("50 mm f/1.8"));
    let focus = |s: &str| facts_of(&nikon(LE, LE, &[ascii(0x0007, s)])).focus;
    assert_eq!(focus("AF-C").as_deref(), Some("连续自动对焦 (AF-C)"));
    assert_eq!(focus("AF-A").as_deref(), Some("自动选择自动对焦 (AF-A)"));
    assert_eq!(focus("MANUAL").as_deref(), Some("手动对焦"));
    assert_eq!(focus("Manual").as_deref(), Some("手动对焦"));
    assert_eq!(focus("whatever"), None);
}

#[test]
fn a_nikon_lens_with_no_data_is_not_a_lens() {
    for pairs in [
        [(0, 1), (0, 1), (0, 1), (0, 1)],
        // 分母为 0
        [(18, 0), (70, 1), (7, 2), (9, 2)],
        // 最长比最短还短
        [(70, 1), (18, 1), (7, 2), (9, 2)],
    ] {
        let raw = nikon(LE, LE, &[rationals(LE, 0x0084, &pairs)]);
        assert_eq!(facts_of(&raw).lens, None, "{pairs:?}");
    }
}

#[test]
fn an_old_nikon_keeps_its_serial_in_the_other_tag() {
    for text in ["No= 00002539", "NO= 00002539", "no=00002539", "00002539"] {
        let raw = nikon(LE, LE, &[ascii(0x00A0, text)]);
        assert_eq!(facts_of(&raw).serial.as_deref(), Some("00002539"), "{text}");
    }
    // 两个都有：以 0x001D 为准
    let both = nikon(LE, LE, &[ascii(0x001D, "3000311"), ascii(0x00A0, "No= 1")]);
    assert_eq!(facts_of(&both).serial.as_deref(), Some("3000311"));
    // 只有空白的不算
    let blank = nikon(LE, LE, &[ascii(0x001D, "No="), ascii(0x00A0, "No= 7")]);
    assert_eq!(facts_of(&blank).serial, None);
}

#[test]
fn the_nikon_shutter_count_ignores_the_placeholders() {
    let count = |v: u32| facts_of(&nikon(LE, LE, &[long(LE, 0x00A7, v)])).shutter_count;
    assert_eq!(count(1), Some(1));
    assert_eq!(count(123_456), Some(123_456));
    assert_eq!(count(0), None);
    assert_eq!(count(4_294_965_247), None, "相机用它表示没有");
}

#[test]
fn picture_control_names_by_version() {
    let name = |control: &[u8]| facts_of(&nikon(LE, LE, &[undefined(0x0023, control)])).style;
    // 版本 02：与 01 一样
    let mut v2 = b"0200".to_vec();
    v2.extend(b"VIVID\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
    v2.resize(58, 0);
    assert_eq!(name(&v2).as_deref(), Some("Vivid"));
    // 版本 03：名字挪到第 8 个字节
    let mut v3 = b"0300".to_vec();
    v3.extend([0; 4]);
    v3.extend(b"MY PICTURE 2");
    v3.resize(68, 0);
    assert_eq!(name(&v3).as_deref(), Some("My Picture 2"));
    // 不认识的版本、太短的、没有名字的、名字里有控制字符的
    let mut v9 = v2.clone();
    v9[1] = b'9';
    assert_eq!(name(&v9), None);
    assert_eq!(name(&v2[..20]), None);
    assert_eq!(name(b"01"), None);
    let mut blank = b"0100".to_vec();
    blank.resize(58, 0);
    assert_eq!(name(&blank), None);
    let mut junk = b"0100".to_vec();
    junk.extend(b"AB\x01CD");
    junk.resize(58, 0);
    assert_eq!(name(&junk), None);
}

#[test]
fn fujifilm_shows_quality_focus_and_the_film_simulation() {
    for outer in [LE, Order::BE] {
        let raw = fujifilm(
            outer,
            &[
                ascii(0x1000, "FINE"),
                shorts(LE, 0x1021, &[1]),
                shorts(LE, 0x1401, &[0x600]),
            ],
        );
        assert_eq!(
            facts_of(&raw),
            Facts {
                focus: Some("手动对焦".into()),
                quality: Some("精细".into()),
                style: Some("Classic Chrome".into()),
                ..Facts::default()
            }
        );
    }
    let unknown = fujifilm(
        LE,
        &[shorts(LE, 0x1401, &[0x7FFF]), shorts(LE, 0x1021, &[65535])],
    );
    let f = facts_of(&unknown);
    assert_eq!((f.style, f.focus), (None, None));
}

#[test]
fn a_panasonic_has_a_lens_a_firmware_a_quality_and_a_focus_mode() {
    let raw = prefixed(
        LE,
        "Panasonic",
        b"Panasonic\0\0\0",
        &[
            shorts(LE, 0x0001, &[2]),
            undefined(0x0002, &[0, 0, 2, 0]),
            shorts(LE, 0x0007, &[7]),
            ascii(0x0051, "LUMIX G VARIO 12-32/F3.5-5.6"),
        ],
    );
    assert_eq!(
        facts_of(&raw),
        Facts {
            lens: Some("LUMIX G VARIO 12-32/F3.5-5.6".into()),
            firmware: Some("0.0.2.0".into()),
            focus: Some("连续自动对焦 (AF-C)".into()),
            quality: Some("高".into()),
            ..Facts::default()
        }
    );
}

#[test]
fn a_panasonic_firmware_may_be_text_and_must_be_sensible() {
    let firmware = |entry: Entry| {
        let raw = prefixed(LE, "Panasonic", b"Panasonic\0\0\0", &[entry]);
        facts_of(&raw).firmware
    };
    assert_eq!(firmware(ascii(0x0002, "0120")).as_deref(), Some("0120"));
    assert_eq!(
        firmware(undefined(0x0002, b"0120")).as_deref(),
        Some("0120")
    );
    assert_eq!(
        firmware(undefined(0x0002, &[1, 0, 7, 3])).as_deref(),
        Some("1.0.7.3")
    );
    assert_eq!(
        firmware(undefined(0x0002, &[0xFF, 0xFE, 0xFD, 0xFC, 0xFB])),
        None
    );
}

#[test]
fn a_sony_has_a_quality_and_a_creative_style() {
    let raw = prefixed(
        LE,
        "SONY",
        b"SONY DSC \0\0\0",
        &[long(LE, 0x0102, 6), ascii(0xB020, "Nightview")],
    );
    assert_eq!(
        facts_of(&raw),
        Facts {
            quality: Some("RAW + JPEG/HEIF".into()),
            style: Some("Night View".into()),
            ..Facts::default()
        }
    );
    let plain = prefixed(
        LE,
        "SONY",
        b"SONY DSC \0\0\0",
        &[long(LE, 0x0102, 0xFFFF_FFFF), ascii(0xB020, "Cinema")],
    );
    let f = facts_of(&plain);
    assert_eq!(f.quality, None, "n/a 不列");
    assert_eq!(f.style.as_deref(), Some("Cinema"), "不认识的风格原样写");
}

#[test]
fn an_olympus_serial_firmware_and_lens_come_from_the_equipment_table() {
    let raw = olympus(
        LE,
        &[ascii(0x0209, "OLYMPUS DIGITAL CAMERA")],
        &[
            ascii(0x0101, "BHP200301"),
            long(LE, 0x0104, 0x1004),
            ascii(0x0203, "OLYMPUS M.75mm F1.8"),
        ],
    );
    assert_eq!(
        facts_of(&raw),
        Facts {
            lens: Some("OLYMPUS M.75mm F1.8".into()),
            serial: Some("BHP200301".into()),
            firmware: Some("1.004".into()),
            ..Facts::default()
        }
    );
}

#[test]
fn an_olympus_firmware_is_a_number_written_in_hex() {
    let firmware = |v: u32| {
        let raw = olympus(LE, &[ascii(0x0209, "ID")], &[long(LE, 0x0104, v)]);
        facts_of(&raw).firmware
    };
    assert_eq!(firmware(0x1004).as_deref(), Some("1.004"));
    assert_eq!(firmware(0x1100).as_deref(), Some("1.100"));
    assert_eq!(firmware(0x12345).as_deref(), Some("12.345"));
    assert_eq!(firmware(0x301).as_deref(), Some("0.301"));
    assert_eq!(firmware(0), None);
}

#[test]
fn an_olympus_e1_gives_its_equipment_too() {
    let raw = olympus_e1(
        LE,
        &[
            ascii(0x0101, "143008611"),
            long(LE, 0x0104, 0x1300),
            ascii(0x0203, "ZUIKO DIGITAL ED 14-54mm F2.8-3.5"),
        ],
    );
    assert_eq!(
        facts_of(&raw),
        Facts {
            lens: Some("ZUIKO DIGITAL ED 14-54mm F2.8-3.5".into()),
            serial: Some("143008611".into()),
            firmware: Some("1.300".into()),
            ..Facts::default()
        }
    );
}

#[test]
fn an_old_olympus_serial_is_in_the_main_table() {
    for tag in [0x101A, 0x0404] {
        let raw = olympus_old(LE, &[ascii(tag, "1013117")]);
        assert_eq!(
            facts_of(&raw).serial.as_deref(),
            Some("1013117"),
            "{tag:#x}"
        );
        let newer = olympus(LE, &[ascii(tag, "1013117")], &[]);
        assert_eq!(facts_of(&newer).serial.as_deref(), Some("1013117"));
    }
    // 设备信息表里有的，以它为准
    let both = olympus(LE, &[ascii(0x101A, "OLD")], &[ascii(0x0101, "BHP200301")]);
    assert_eq!(facts_of(&both).serial.as_deref(), Some("BHP200301"));
}

#[test]
fn the_quality_words_are_translated_one_by_one() {
    assert_eq!(quality_words("FINE"), "精细");
    assert_eq!(quality_words("RAW + NORMAL"), "RAW + 标准");
    assert_eq!(quality_words("  basic "), "基本");
    assert_eq!(quality_words("JPEG (8-bit) Fine"), "JPEG (8-bit) 精细");
}

/// 整个面板：EXIF 里有的字段以 EXIF 为准，没有的才用 MakerNote 里的。
fn rows_of(raw: &[u8]) -> Vec<(String, String)> {
    let all: Vec<Group> = groups(raw, &Descriptive::default(), &Descriptive::default());
    all.into_iter()
        .flat_map(|g| g.rows)
        .map(|r| (r.label, r.value))
        .collect()
}

fn row(rows: &[(String, String)], label: &str) -> Option<String> {
    rows.iter()
        .find(|(l, _)| l == label)
        .map(|(_, v)| v.clone())
}

#[test]
fn the_panel_fills_what_exif_left_out_from_the_maker_note() {
    let entries = [
        settings(&[(3, 3), (7, 0), (23, 85), (24, 17), (25, 1)]),
        ascii(0x0007, "Firmware Version 1.0.7"),
        ascii(0x0009, "Taro"),
        long(LE, 0x000C, 330_113_864),
    ];
    let raw = tiff(LE, "Canon", "Canon EOS 20D", |at| {
        table(LE, at, 0, &entries)
    });
    let rows = rows_of(&raw);
    assert_eq!(row(&rows, "机型").as_deref(), Some("Canon EOS 20D"));
    assert_eq!(row(&rows, "镜头").as_deref(), Some("17-85 mm"));
    assert_eq!(row(&rows, "机身序号").as_deref(), Some("0330113864"));
    assert_eq!(row(&rows, "机主").as_deref(), Some("Taro"));
    assert_eq!(row(&rows, "固件").as_deref(), Some("1.0.7"));
    assert_eq!(
        row(&rows, "对焦模式").as_deref(),
        Some("单次自动对焦 (One-Shot AF)")
    );
    assert_eq!(row(&rows, "画质").as_deref(), Some("精细"));
    assert_eq!(row(&rows, "快门次数"), None);
}

#[test]
fn exif_wins_over_the_maker_note_for_lens_serial_and_owner() {
    let entries = [
        settings(&[(23, 85), (24, 17), (25, 1)]),
        ascii(0x0009, "Taro"),
        long(LE, 0x000C, 330_113_864),
        ascii(0x0007, "Firmware Version 1.0.7"),
    ];
    let raw = tiff_with(
        LE,
        "Canon",
        "Canon EOS 20D",
        vec![
            ascii(0xA430, "Hanako"),
            ascii(0xA431, "022021005794"),
            ascii(0xA434, "EF-S17-85mm f/4-5.6 IS USM"),
        ],
        |at| table(LE, at, 0, &entries),
    );
    let rows = rows_of(&raw);
    assert_eq!(
        row(&rows, "镜头").as_deref(),
        Some("EF-S17-85mm f/4-5.6 IS USM")
    );
    assert_eq!(row(&rows, "机身序号").as_deref(), Some("022021005794"));
    assert_eq!(row(&rows, "机主").as_deref(), Some("Hanako"));
    // EXIF 里没有的照常补上
    assert_eq!(row(&rows, "固件").as_deref(), Some("1.0.7"));
}

#[test]
fn the_shutter_count_is_grouped_by_thousands() {
    let raw = nikon(LE, LE, &[long(LE, 0x00A7, 123_456)]);
    assert_eq!(
        row(&rows_of(&raw), "快门次数").as_deref(),
        Some("123,456 次")
    );
    let few = nikon(LE, LE, &[long(LE, 0x00A7, 5062)]);
    assert_eq!(row(&rows_of(&few), "快门次数").as_deref(), Some("5,062 次"));
}

#[test]
fn a_note_with_nothing_to_show_adds_nothing() {
    let raw = canon_with("Canon EOS 20D", &[ascii(0x0006, "Canon EOS 20D")]);
    let rows = rows_of(&raw);
    for label in [
        "镜头",
        "机身序号",
        "机主",
        "固件",
        "对焦模式",
        "画质",
        "照片风格",
        "快门次数",
    ] {
        assert_eq!(row(&rows, label), None, "{label}");
    }
}

#[test]
fn the_maker_note_words_read_in_english() {
    with_lang(Lang::En, || {
        let canon = |focus: u16, quality: u16| {
            let raw = canon_with("Canon EOS 20D", &[settings(&[(3, quality), (7, focus)])]);
            let f = facts_of(&raw);
            (f.focus, f.quality)
        };
        let (focus, quality) = canon(0, 4);
        assert_eq!(focus.as_deref(), Some("One-Shot AF"));
        assert_eq!(quality.as_deref(), Some("RAW"));
        assert_eq!(canon(3, 2).0.as_deref(), Some("Manual focus"));
        assert_eq!(
            canon(257, 5).0.as_deref(),
            Some("Continuous AF (Live View)")
        );

        let nikon_focus = |s: &str| facts_of(&nikon(LE, LE, &[ascii(0x0007, s)])).focus;
        assert_eq!(nikon_focus("AF-S").as_deref(), Some("Single AF (AF-S)"));
        assert_eq!(nikon_focus("AF-C").as_deref(), Some("Continuous AF (AF-C)"));
        assert_eq!(
            nikon_focus("AF-A").as_deref(),
            Some("Auto-select AF (AF-A)")
        );
        assert_eq!(nikon_focus("MANUAL").as_deref(), Some("Manual focus"));

        let fuji = fujifilm(LE, &[ascii(0x1000, "FINE"), shorts(LE, 0x1021, &[1])]);
        let f = facts_of(&fuji);
        assert_eq!(f.focus.as_deref(), Some("Manual focus"));
        assert_eq!(f.quality.as_deref(), Some("Fine"));

        assert_eq!(quality_words("FINE"), "Fine");
        assert_eq!(quality_words("RAW + NORMAL"), "RAW + Standard");
        assert_eq!(quality_words("  basic "), "Basic");
        assert_eq!(quality_words("JPEG (8-bit) Fine"), "JPEG (8-bit) Fine");

        // 整个面板：标签与值都是英文，快门次数只剩数字
        let raw = nikon(LE, LE, &[long(LE, 0x00A7, 123_456), ascii(0x0007, "AF-S")]);
        let rows = rows_of(&raw);
        assert_eq!(row(&rows, "Shutter count").as_deref(), Some("123,456"));
        assert_eq!(
            row(&rows, "Focus mode").as_deref(),
            Some("Single AF (AF-S)")
        );
        for (label, value) in &rows {
            assert!(!has_cjk(label) && !has_cjk(value), "{label:?}：{value:?}");
        }
    });
}
