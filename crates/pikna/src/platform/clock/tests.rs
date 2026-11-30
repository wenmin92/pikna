use std::time::Duration;

use super::*;

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Civil {
    Civil {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }
}

/// 反过来：公历换成“距 1970 年多少秒”（Hinnant 的 `days_from_civil`）。
/// 和被测的 [`civil_from_unix`] 是两套独立写的算法，互相对得上才算数。
fn unix_from_civil(c: Civil) -> i64 {
    let year = i64::from(c.year) - i64::from(c.month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = (i64::from(c.month) + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(c.day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    days * 86_400 + i64::from(c.hour) * 3_600 + i64::from(c.minute) * 60 + i64::from(c.second)
}

#[test]
fn the_unix_epoch_is_the_first_second_of_1970() {
    assert_eq!(civil_from_unix(0), civil(1970, 1, 1, 0, 0, 0));
}

#[test]
fn well_known_instants_land_on_the_right_calendar_time() {
    let cases = [
        (1_000_000_000, civil(2001, 9, 9, 1, 46, 40)),
        (1_700_000_000, civil(2023, 11, 14, 22, 13, 20)),
        // 2000 年被 400 整除，是闰年：有 2 月 29 日
        (951_782_400, civil(2000, 2, 29, 0, 0, 0)),
        (951_868_800, civil(2000, 3, 1, 0, 0, 0)),
        (1_709_164_800, civil(2024, 2, 29, 0, 0, 0)),
        // 2100 年被 100 整除而不被 400 整除，不是闰年：2 月 28 日的下一秒就是 3 月 1 日
        (4_107_542_399, civil(2100, 2, 28, 23, 59, 59)),
        (4_107_542_400, civil(2100, 3, 1, 0, 0, 0)),
        (4_102_444_800, civil(2100, 1, 1, 0, 0, 0)),
        (86_399, civil(1970, 1, 1, 23, 59, 59)),
        (86_400, civil(1970, 1, 2, 0, 0, 0)),
    ];
    for (secs, expected) in cases {
        assert_eq!(civil_from_unix(secs), expected, "{secs}");
    }
}

#[test]
fn instants_before_1970_count_backwards() {
    let cases = [
        (-1, civil(1969, 12, 31, 23, 59, 59)),
        (-86_400, civil(1969, 12, 31, 0, 0, 0)),
        (-2_208_988_800, civil(1900, 1, 1, 0, 0, 0)),
        // 1900 年不是闰年
        (-2_203_891_201, civil(1900, 2, 28, 23, 59, 59)),
        (-2_203_891_200, civil(1900, 3, 1, 0, 0, 0)),
    ];
    for (secs, expected) in cases {
        assert_eq!(civil_from_unix(secs), expected, "{secs}");
    }
}

#[test]
fn converting_there_and_back_gives_the_same_instant() {
    // 从 1800 年扫到 2200 年，步长取个与天、小时都不整除的数，各种钟点都会碰到
    let mut secs: i64 = -5_364_662_400;
    while secs < 7_258_118_400 {
        let c = civil_from_unix(secs);
        assert!(
            (1..=12).contains(&c.month) && (1..=31).contains(&c.day),
            "{secs}: {c:?}"
        );
        assert!(
            c.hour < 24 && c.minute < 60 && c.second < 60,
            "{secs}: {c:?}"
        );
        assert_eq!(unix_from_civil(c), secs, "{c:?}");
        secs += 1_000_003;
    }
}

#[test]
fn the_date_and_time_are_written_without_separators_and_padded() {
    let c = civil(2026, 11, 30, 14, 25, 30);
    assert_eq!(c.date(), "20261130");
    assert_eq!(c.time(), "142530");
    let early = civil(987, 1, 2, 3, 4, 5);
    assert_eq!(early.date(), "09870102");
    assert_eq!(early.time(), "030405");
}

#[test]
fn the_minute_form_for_people_has_separators_and_drops_the_seconds() {
    assert_eq!(
        civil(2026, 11, 30, 14, 25, 59).to_minute(),
        "2026-11-30 14:25"
    );
    assert_eq!(civil(987, 1, 2, 3, 4, 5).to_minute(), "0987-01-02 03:04");
}

#[test]
fn local_time_is_a_whole_time_zone_away_from_utc() {
    let now = SystemTime::now();
    let local = local_civil(now).expect("本机能给出本地时间");
    let secs = i64::try_from(now.duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap();
    let offset = unix_from_civil(local) - unix_from_civil(civil_from_unix(secs));
    // 地球上的时区在 UTC-12 到 UTC+14 之间
    assert!(
        (-12 * 3_600..=14 * 3_600).contains(&offset),
        "与 UTC 差了 {offset} 秒"
    );
    // 差的是整数个 15 分钟（最零碎的时区是 +5:45 之类）
    assert_eq!(offset % 900, 0, "与 UTC 差了 {offset} 秒");
}

#[test]
fn instants_the_system_cannot_represent_never_panic() {
    // 太早太晚的时间：答得出就答，答不出是 `None`，但不能 panic
    // （有的系统连这样的 SystemTime 都造不出来，造不出来就不测这一条）
    if let Some(far_past) = UNIX_EPOCH.checked_sub(Duration::from_secs(13_000_000_000)) {
        let _ = local_civil(far_past);
    }
    if let Some(far_future) = UNIX_EPOCH.checked_add(Duration::from_secs(u64::MAX / 2)) {
        let _ = local_civil(far_future);
    }
    // 直接问系统那一层：最极端的秒数也只是答不出
    let _ = sys::local(i64::MIN);
    let _ = sys::local(i64::MAX);
    // Windows 的 SYSTEMTIME 只管 1601 年起，也管不到 30827 年之后
    #[cfg(windows)]
    {
        assert!(sys::local(-13_000_000_000).is_none());
        assert!(sys::local(1_000_000_000_000_000).is_none());
        assert!(sys::local(0).is_some());
    }
}
