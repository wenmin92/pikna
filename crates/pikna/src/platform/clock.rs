//! 时间戳换成本地的年月日时分秒：批量重命名的 `{date}`、`{time}` 要写“文件是哪天改的”。
//!
//! 标准库只给“距 1970 年多少秒”（UTC）；换成用户墙上的钟点要问系统，因为本地时区带夏令时，
//! 同一个时区在一年里的偏移还会变。Windows 用 `SystemTimeToTzSpecificLocalTime`，别的系统用 `localtime_r`。

use std::time::{SystemTime, UNIX_EPOCH};

/// 日历上的一个时刻：没有时区，说的就是墙上的钟点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Civil {
    /// 日期，年月日连着写：`20261130`。
    pub fn date(&self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }

    /// 钟点，时分秒连着写：`142530`。
    pub fn time(&self) -> String {
        format!("{:02}{:02}{:02}", self.hour, self.minute, self.second)
    }

    /// 给人看的写法，精确到分：`2026-11-30 14:25`。
    pub fn to_minute(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

/// UTC 的“距 1970-01-01 零点多少秒”换成公历（负数是 1970 年以前）。
/// 算法是 Howard Hinnant 的 `civil_from_days`：把闰年的规律折进以 3 月为岁首的 400 年一轮里。
///
/// 只有 Windows 要自己先换成 UTC 的年月日（`SystemTimeToTzSpecificLocalTime` 吃的是这个），
/// 别的系统直接问 `localtime_r`；测试在哪都跑，算法的对错不挑平台。
#[cfg(any(windows, test))]
pub fn civil_from_unix(secs: i64) -> Civil {
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    // 以 0000-03-01 为起点的天数
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Civil {
        // 月 1～12、日 1～31、钟点都在小范围内；年份在 i64 里算的，超出 i32 的（亿年之外）就贴着边
        year: year.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        month: month as u8,
        day: day as u8,
        hour: (rest / 3_600) as u8,
        minute: (rest % 3_600 / 60) as u8,
        second: (rest % 60) as u8,
    }
}

/// `time` 在本地时区是几点几分；系统答不出来（时间太早或太晚、时区查询失败）是 `None`。
pub fn local_civil(time: SystemTime) -> Option<Civil> {
    let secs = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).ok()?,
        Err(before) => i64::try_from(before.duration().as_secs())
            .ok()?
            .checked_neg()?,
    };
    sys::local(secs)
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    use super::{civil_from_unix, Civil};

    /// `SYSTEMTIME` 能表示的年份范围（Windows 的文档：1601 到 30827）。
    const YEARS: std::ops::RangeInclusive<i32> = 1601..=30_827;

    pub fn local(secs: i64) -> Option<Civil> {
        let utc = civil_from_unix(secs);
        if !YEARS.contains(&utc.year) {
            return None;
        }
        let universal = SYSTEMTIME {
            wYear: utc.year as u16,
            wMonth: u16::from(utc.month),
            wDayOfWeek: 0,
            wDay: u16::from(utc.day),
            wHour: u16::from(utc.hour),
            wMinute: u16::from(utc.minute),
            wSecond: u16::from(utc.second),
            wMilliseconds: 0,
        };
        // SAFETY: 空指针表示“用系统当前的时区”；两个 SYSTEMTIME 都是本函数里的局部变量，
        // 调用期间有效，`local` 先清零再交给系统去填。
        let local = unsafe {
            let mut local: SYSTEMTIME = std::mem::zeroed();
            if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &universal, &mut local) == 0 {
                return None;
            }
            local
        };
        Some(Civil {
            year: i32::from(local.wYear),
            month: local.wMonth as u8,
            day: local.wDay as u8,
            hour: local.wHour as u8,
            minute: local.wMinute as u8,
            second: local.wSecond as u8,
        })
    }
}

#[cfg(not(windows))]
mod sys {
    use super::Civil;

    pub fn local(secs: i64) -> Option<Civil> {
        let seconds = libc::time_t::try_from(secs).ok()?;
        // SAFETY: localtime_r 按标准用法调用：`tm` 是本函数里的局部变量，全零是合法初值，
        // 出错时返回空指针（那就不用它）。
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&seconds, &mut tm).is_null() {
                return None;
            }
            tm
        };
        Some(Civil {
            year: tm.tm_year.checked_add(1900)?,
            month: u8::try_from(tm.tm_mon + 1).ok()?,
            day: u8::try_from(tm.tm_mday).ok()?,
            hour: u8::try_from(tm.tm_hour).ok()?,
            minute: u8::try_from(tm.tm_min).ok()?,
            // 闰秒时 tm_sec 可能是 60：当作 59 秒，免得写出不存在的钟点
            second: u8::try_from(tm.tm_sec.min(59)).ok()?,
        })
    }
}

#[cfg(test)]
mod tests;
