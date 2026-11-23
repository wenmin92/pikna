use super::*;

/// 一个条目：标签、字段类型、个数、值的字节（小端）。
struct E(u16, u16, u32, Vec<u8>);

fn ascii(tag: u16, s: &str) -> E {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    E(tag, 2, b.len() as u32, b)
}

fn short(tag: u16, v: u16) -> E {
    E(tag, 3, 1, v.to_le_bytes().to_vec())
}

fn long(tag: u16, v: u32) -> E {
    E(tag, 4, 1, v.to_le_bytes().to_vec())
}

fn byte(tag: u16, v: u8) -> E {
    E(tag, 1, 1, vec![v])
}

fn raw_bytes(tag: u16, v: &[u8]) -> E {
    E(tag, 7, v.len() as u32, v.to_vec())
}

fn rationals(tag: u16, pairs: &[(u32, u32)]) -> E {
    let bytes = pairs
        .iter()
        .flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat())
        .collect();
    E(tag, 5, pairs.len() as u32, bytes)
}

fn rational(tag: u16, n: u32, d: u32) -> E {
    rationals(tag, &[(n, d)])
}

fn srational(tag: u16, n: i32, d: i32) -> E {
    let bytes = [n.to_le_bytes(), d.to_le_bytes()].concat();
    E(tag, 10, 1, bytes)
}

/// 拼出完整的 EXIF（小端）：主表、Exif 子表、GPS 子表，放不进条目的值接在三张表之后。
fn exif(mut main: Vec<E>, sub: Vec<E>, gps: Vec<E>) -> Vec<u8> {
    const ENTRY: usize = 12;
    if !sub.is_empty() {
        main.push(long(0x8769, 0));
    }
    if !gps.is_empty() {
        main.push(long(0x8825, 0));
    }
    let size = |t: &[E]| {
        if t.is_empty() {
            0
        } else {
            2 + t.len() * ENTRY + 4
        }
    };
    let sub_at = 8 + size(&main);
    let gps_at = sub_at + size(&sub);
    let mut data_at = gps_at + size(&gps);
    for e in &mut main {
        match e.0 {
            0x8769 => e.3 = (sub_at as u32).to_le_bytes().to_vec(),
            0x8825 => e.3 = (gps_at as u32).to_le_bytes().to_vec(),
            _ => {}
        }
    }
    let mut out = b"II".to_vec();
    out.extend(42u16.to_le_bytes());
    out.extend(8u32.to_le_bytes());
    let mut tail: Vec<u8> = Vec::new();
    for table in [&main, &sub, &gps] {
        if table.is_empty() {
            continue;
        }
        out.extend((table.len() as u16).to_le_bytes());
        for E(tag, kind, count, value) in table {
            out.extend(tag.to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(count.to_le_bytes());
            if value.len() <= 4 {
                out.extend(value);
                out.extend(vec![0; 4 - value.len()]);
            } else {
                out.extend((data_at as u32).to_le_bytes());
                tail.extend(value);
                data_at += value.len();
            }
        }
        out.extend(0u32.to_le_bytes());
    }
    out.extend(tail);
    out
}

/// 一组的各行（名称，内容）；没有这一组就是空的。
fn rows<'a>(groups: &'a [Group], title: &str) -> Vec<(&'a str, &'a str)> {
    groups
        .iter()
        .find(|g| g.title == title)
        .map(|g| {
            g.rows
                .iter()
                .map(|r| (r.label.as_str(), r.value.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

fn titles(groups: &[Group]) -> Vec<&str> {
    groups.iter().map(|g| g.title).collect()
}

#[test]
fn a_phone_photo_reads_like_a_camera_screen() {
    let data = exif(
        vec![
            ascii(MAKE, "Apple"),
            ascii(MODEL, "iPhone 15 Pro"),
            ascii(SOFTWARE, "17.4.1"),
            ascii(MODIFIED, "2024:05:01 12:34:56"),
        ],
        vec![
            rational(EXPOSURE_TIME, 1, 250),
            rational(F_NUMBER, 178, 100),
            short(ISO, 80),
            ascii(TAKEN, "2024:05:01 12:30:00"),
            srational(EXPOSURE_BIAS, 0, 1),
            rational(FOCAL_LENGTH, 6765, 1000),
            short(FOCAL_35MM, 24),
            short(METERING, 5),
            short(FLASH, 0x10),
            short(WHITE_BALANCE, 0),
            short(EXPOSURE_PROGRAM, 2),
            short(COLOR_SPACE, 0xFFFF),
            ascii(
                LENS_MODEL,
                "iPhone 15 Pro back triple camera 6.765mm f/1.78",
            ),
        ],
        vec![
            ascii(GPS_LAT_REF, "N"),
            rationals(GPS_LAT, &[(31, 1), (13, 1), (495, 10)]),
            ascii(GPS_LON_REF, "E"),
            rationals(GPS_LON, &[(121, 1), (28, 1), (2532, 100)]),
            byte(GPS_ALT_REF, 0),
            rational(GPS_ALT, 1234, 100),
            rationals(GPS_TIME, &[(8, 1), (30, 1), (15, 1)]),
            ascii(GPS_DATE, "2024:05:01"),
        ],
    );
    let g = groups(&data);
    assert_eq!(titles(&g), ["相机", "拍摄", "位置"]);
    assert_eq!(
        rows(&g, "相机"),
        [
            ("机型", "Apple iPhone 15 Pro"),
            ("镜头", "iPhone 15 Pro back triple camera 6.765mm f/1.78"),
            ("软件", "17.4.1"),
            ("修改时间", "2024-05-01 12:34:56"),
        ]
    );
    assert_eq!(
        rows(&g, "拍摄"),
        [
            ("拍摄时间", "2024-05-01 12:30:00"),
            ("曝光时间", "1/250 s"),
            ("光圈", "f/1.78"),
            ("ISO", "80"),
            ("曝光补偿", "0 EV"),
            ("焦距", "6.8 mm（等效 24 mm）"),
            ("曝光程序", "程序自动"),
            ("测光模式", "评价测光"),
            ("白平衡", "自动"),
            ("闪光灯", "未闪光，强制关闭"),
            ("色彩空间", "未校准"),
        ]
    );
    assert_eq!(
        rows(&g, "位置"),
        [
            ("位置", "31°13′49.5″N  121°28′25.3″E"),
            ("坐标", "31.230417, 121.473700"),
            ("海拔", "12.3 m"),
            ("GPS 时间", "2024-05-01 08:30:15 UTC"),
        ]
    );
}

#[test]
fn text_fields_come_from_exif_or_the_windows_fields() {
    let utf16 = |s: &str| {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>()
    };
    let mut comment = b"UNICODE\0".to_vec();
    comment.extend("很美".encode_utf16().flat_map(u16::to_le_bytes));
    let data = exif(
        vec![
            ascii(DESCRIPTION, "  海边  "),
            ascii(ARTIST, "小王"),
            ascii(COPYRIGHT, "© 2024"),
            raw_bytes(XP_TITLE, &utf16("日落")),
            raw_bytes(XP_KEYWORDS, &utf16("海;日落")),
        ],
        vec![raw_bytes(USER_COMMENT, &comment)],
        vec![],
    );
    assert_eq!(
        rows(&groups(&data), "说明"),
        [
            ("标题", "日落"),
            ("描述", "海边"),
            ("注释", "很美"),
            ("作者", "小王"),
            ("版权", "© 2024"),
            ("关键词", "海;日落"),
        ]
    );
    // 作者与注释只有 Windows 的字段时用它们
    let data = exif(
        vec![
            raw_bytes(XP_AUTHOR, &utf16("老李")),
            raw_bytes(XP_COMMENT, &utf16("备注")),
        ],
        vec![],
        vec![],
    );
    assert_eq!(
        rows(&groups(&data), "说明"),
        [("注释", "备注"), ("作者", "老李")]
    );
}

#[test]
fn nothing_worth_listing_gives_no_groups_and_garbage_gives_none_either() {
    assert!(groups(b"garbage").is_empty());
    assert!(groups(&[]).is_empty());
    // 只有不认识的标签（与厂商私有的 MakerNote）
    let data = exif(
        vec![short(0x1234, 5)],
        vec![raw_bytes(0x927C, b"maker")],
        vec![],
    );
    assert!(groups(&data).is_empty());
    // 枚举值表里没有的值不列；空的字符串也不列
    let data = exif(
        vec![ascii(MAKE, "   ")],
        vec![short(EXPOSURE_PROGRAM, 99), short(METERING, 0)],
        vec![],
    );
    assert!(groups(&data).is_empty());
}

#[test]
fn bad_coordinates_are_not_shown_but_the_rest_of_the_place_is() {
    let place = |lat_ref: &str, lat: [(u32, u32); 3], alt_ref: u8| {
        let data = exif(
            vec![],
            vec![],
            vec![
                ascii(GPS_LAT_REF, lat_ref),
                rationals(GPS_LAT, &lat),
                ascii(GPS_LON_REF, "W"),
                rationals(GPS_LON, &[(10, 1), (0, 1), (0, 1)]),
                byte(GPS_ALT_REF, alt_ref),
                rational(GPS_ALT, 50, 1),
            ],
        );
        let g = groups(&data);
        rows(&g, "位置")
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
    };
    // 南纬、西经、海平面以下
    assert_eq!(
        place("S", [(33, 1), (51, 1), (0, 1)], 1),
        [
            "位置=33°51′0.0″S  10°00′0.0″W",
            "坐标=-33.850000, -10.000000",
            "海拔=-50 m"
        ]
    );
    // 纬度超过 90 度、分钟不小于 60：整个坐标不要，海拔照列
    for bad in [
        [(91, 1), (0, 1), (0, 1)],
        [(10, 1), (60, 1), (0, 1)],
        [(10, 1), (0, 1), (5, 0)],
    ] {
        assert_eq!(place("N", bad, 0), ["海拔=50 m"]);
    }
}

#[test]
fn numbers_are_written_the_way_cameras_write_them() {
    assert_eq!(trim(4.0, 1), "4");
    assert_eq!(trim(2.80, 1), "2.8");
    assert_eq!(trim(1.78, 2), "1.78");
    assert_eq!(trim(100.0, 0), "100");
    assert_eq!(trim(0.5, 2), "0.5");

    assert_eq!(exposure_time(1.0 / 250.0).as_deref(), Some("1/250 s"));
    assert_eq!(exposure_time(1.0 / 3.0).as_deref(), Some("1/3 s"));
    assert_eq!(exposure_time(2.0).as_deref(), Some("2 s"));
    assert_eq!(exposure_time(1.3).as_deref(), Some("1.3 s"));
    assert_eq!(exposure_time(0.8).as_deref(), Some("0.8 s"));
    assert_eq!(exposure_time(0.5).as_deref(), Some("0.5 s"));
    assert_eq!(exposure_time(30.0).as_deref(), Some("30 s"));
    assert_eq!(exposure_time(1e-12).as_deref(), Some("1/4294967295 s"));
    assert_eq!(exposure_time(0.0), None);
    assert_eq!(exposure_time(-1.0), None);

    assert_eq!(exposure_bias(0.0), "0 EV");
    assert_eq!(exposure_bias(-0.001), "0 EV");
    assert_eq!(exposure_bias(2.0 / 3.0), "+0.67 EV");
    assert_eq!(exposure_bias(-1.0), "-1 EV");
    assert_eq!(exposure_bias(-4.0 / 3.0), "-1.33 EV");

    assert_eq!(focal_length(Some(35.0), None).as_deref(), Some("35 mm"));
    assert_eq!(
        focal_length(Some(6.765), Some(24.0)).as_deref(),
        Some("6.8 mm（等效 24 mm）")
    );
    assert_eq!(
        focal_length(None, Some(50.0)).as_deref(),
        Some("等效 50 mm")
    );
    assert_eq!(focal_length(Some(0.0), Some(0.0)), None);
    assert_eq!(focal_length(None, None), None);

    assert_eq!(distance(1.5).as_deref(), Some("1.5 m"));
    assert_eq!(distance(f64::from(u32::MAX)).as_deref(), Some("无穷远"));
    assert_eq!(distance(0.0), None);
}

#[test]
fn flash_describes_what_the_camera_did() {
    assert_eq!(flash(0x00), "未闪光");
    assert_eq!(flash(0x01), "已闪光");
    assert_eq!(flash(0x08), "未闪光，强制闪光");
    assert_eq!(flash(0x10), "未闪光，强制关闭");
    assert_eq!(flash(0x18), "未闪光，自动");
    assert_eq!(flash(0x19), "已闪光，自动");
    assert_eq!(flash(0x41), "已闪光，红眼消除");
    assert_eq!(flash(0x20), "没有闪光灯");
    assert_eq!(flash(0x30), "没有闪光灯");
}

#[test]
fn dates_come_out_iso_style_and_unset_clocks_are_dropped() {
    assert_eq!(
        date("2024:05:01 12:34:56").as_deref(),
        Some("2024-05-01 12:34:56")
    );
    assert_eq!(date("2024:05:01").as_deref(), Some("2024-05-01"));
    assert_eq!(
        date("  2024:05:01 12:34:56  ").as_deref(),
        Some("2024-05-01 12:34:56")
    );
    assert_eq!(
        date("2024-05-01 12:34:56").as_deref(),
        Some("2024-05-01 12:34:56")
    );
    // 相机没设时钟：全零或全是空白
    assert_eq!(date("0000:00:00 00:00:00"), None);
    assert_eq!(date("    :  :     :  :  "), None);
    assert_eq!(date("2024"), None);
    assert_eq!(date(""), None);
    assert_eq!(date("2024/05/01 12:00:00"), None);
    // 不是 ASCII：不在字符边界上切开
    assert_eq!(date("二〇二四年五月一日十二时"), None);
}

#[test]
fn coordinates_never_roll_over_to_sixty_seconds() {
    assert_eq!(dms(31.5, 'N', 'S'), "31°30′0.0″N");
    assert_eq!(dms(-33.85, 'N', 'S'), "33°51′0.0″S");
    assert_eq!(dms(0.0, 'E', 'W'), "0°00′0.0″E");
    // 31.99999° 四舍五入到 0.1 秒是整 32 度，而不是 31°59′60.0″
    assert_eq!(dms(31.99999, 'N', 'S'), "32°00′0.0″N");
    assert_eq!(dms(121.4737, 'E', 'W'), "121°28′25.3″E");

    assert_eq!(degrees(&[10.0, 30.0, 0.0], false, 90.0), Some(10.5));
    assert_eq!(degrees(&[10.0, 30.0, 0.0], true, 90.0), Some(-10.5));
    assert_eq!(degrees(&[91.0, 0.0, 0.0], false, 90.0), None);
    assert_eq!(degrees(&[10.0, 60.0, 0.0], false, 90.0), None);
    assert_eq!(degrees(&[10.0, 0.0, f64::NAN], false, 90.0), None);
    assert_eq!(degrees(&[-1.0, 0.0, 0.0], false, 90.0), None);
    assert_eq!(
        degrees(&[10.0, 0.0], false, 90.0),
        None,
        "要度、分、秒三个数"
    );
}

#[test]
fn camera_and_lens_names_do_not_repeat_the_maker() {
    assert_eq!(
        name_of(Some("Canon"), Some("Canon EOS R5")).as_deref(),
        Some("Canon EOS R5")
    );
    assert_eq!(
        name_of(Some("NIKON CORPORATION"), Some("NIKON D850")).as_deref(),
        Some("NIKON D850")
    );
    assert_eq!(
        name_of(Some("SONY"), Some("sony ILCE-7M4")).as_deref(),
        Some("sony ILCE-7M4")
    );
    assert_eq!(
        name_of(Some("FUJIFILM"), Some("X-T4")).as_deref(),
        Some("FUJIFILM X-T4")
    );
    assert_eq!(name_of(Some("Apple"), None).as_deref(), Some("Apple"));
    assert_eq!(name_of(None, Some("X100V")).as_deref(), Some("X100V"));
    assert_eq!(name_of(None, None), None);
}

#[test]
fn user_comments_honour_the_declared_character_set() {
    assert_eq!(
        user_comment(Some(b"ASCII\0\0\0Hello \0"), true).as_deref(),
        Some("Hello")
    );
    let units = |s: &str, little: bool| -> Vec<u8> {
        let mut v = b"UNICODE\0".to_vec();
        for u in s.encode_utf16() {
            v.extend(if little {
                u.to_le_bytes()
            } else {
                u.to_be_bytes()
            });
        }
        v
    };
    assert_eq!(
        user_comment(Some(&units("你好", true)), true).as_deref(),
        Some("你好")
    );
    assert_eq!(
        user_comment(Some(&units("你好", false)), false).as_deref(),
        Some("你好")
    );
    // 没声明字符集的当 UTF-8
    let mut undefined = vec![0u8; 8];
    undefined.extend("好".as_bytes());
    assert_eq!(user_comment(Some(&undefined), true).as_deref(), Some("好"));
    // 只有字符集、没有文字，或者连字符集都不全
    assert_eq!(user_comment(Some(b"ASCII\0\0\0"), true), None);
    assert_eq!(user_comment(Some(b"ASCII"), true), None);
    assert_eq!(user_comment(None, true), None);
}

#[test]
fn windows_fields_are_utf16_with_a_nul() {
    let bytes: Vec<u8> = "日落\0\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(utf16(Some(&bytes)).as_deref(), Some("日落"));
    assert_eq!(utf16(Some(&[0, 0])), None);
    assert_eq!(utf16(Some(&[])), None);
    assert_eq!(utf16(None), None);
    // 奇数个字节：最后那个落单的字节丢掉
    assert_eq!(utf16(Some(&[b'a', 0, b'b'])).as_deref(), Some("a"));
}
