/// 图像自己写的说明：标题、作者、关键词、评分、拍摄地……XMP 与 IPTC 记的是同一类东西，
/// 两边读出来都放进这里，由“详细信息”面板按 MWG（元数据工作组）的次序取舍。
///
/// 没有的字段是 `None` 或空表；文字都已去掉首尾空白，太长的已截断（见 [`super::tidy`]）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Descriptive {
    /// 标题（XMP 的 `dc:title`，IPTC 的 ObjectName）。
    pub title: Option<String>,
    /// 大标题（Headline）。
    pub headline: Option<String>,
    /// 描述，也就是题注（`dc:description`，Caption-Abstract）。
    pub description: Option<String>,
    /// 作者（`dc:creator`，By-line），可以有好几位。
    pub authors: Vec<String>,
    /// 版权声明（`dc:rights`，CopyrightNotice）。
    pub rights: Option<String>,
    /// 关键词（`dc:subject`，Keywords）。
    pub keywords: Vec<String>,
    /// 星级：-1 是“已拒绝”，1 到 5 是星数；0（没评过）与没写等同，都是 `None`。
    pub rating: Option<i8>,
    /// 颜色标签的名字（Lightroom、Bridge 的红黄绿蓝紫，也可以是自己起的）。
    pub label: Option<String>,
    /// 创作软件（`xmp:CreatorTool`）。
    pub tool: Option<String>,
    /// 拍摄时间，整理成 `2024-05-01 12:34:56` 的样子，带时区的把时区附在后面。
    pub taken: Option<String>,
    /// 拍摄地：国家、省州、城市、更具体的地点。
    pub country: Option<String>,
    pub state: Option<String>,
    pub city: Option<String>,
    pub place: Option<String>,
    /// 署名（Credit）与来源（Source），通讯社、图库的照片会写。
    pub credit: Option<String>,
    pub source: Option<String>,
}

/// 一个整数评分（XMP 的 `xmp:Rating` 可以带小数）换成 [`Descriptive::rating`] 的取值：
/// -1 是已拒绝，1 到 5 是星数，其余（包括 0）不算。
pub(super) fn rating(value: f64) -> Option<i8> {
    let n = value.round();
    if n == -1.0 {
        Some(-1)
    } else if (1.0..=5.0).contains(&n) {
        Some(n as i8)
    } else {
        None
    }
}

/// 年月日（数字已校验过是几位数字）凑成 `2024-05-01`；月日不像样的（`0000-00-00`、13 月）不要。
pub(super) fn day(year: &str, month: &str, day: &str) -> Option<String> {
    let (m, d) = (month.parse::<u8>().ok()?, day.parse::<u8>().ok()?);
    let sane = year != "0000" && (1..=12).contains(&m) && (1..=31).contains(&d);
    sane.then(|| format!("{year}-{month}-{day}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rejected_and_one_to_five_stars_count_as_a_rating() {
        assert_eq!(rating(-1.0), Some(-1));
        assert_eq!(rating(0.0), None);
        assert_eq!(rating(1.0), Some(1));
        assert_eq!(rating(5.0), Some(5));
        assert_eq!(rating(6.0), None);
        assert_eq!(rating(-2.0), None);
        // 带小数的四舍五入；非数不要
        assert_eq!(rating(3.6), Some(4));
        assert_eq!(rating(f64::NAN), None);
        assert_eq!(rating(f64::INFINITY), None);
    }

    #[test]
    fn a_day_must_look_like_one() {
        assert_eq!(day("2024", "05", "01").as_deref(), Some("2024-05-01"));
        assert_eq!(day("0000", "00", "00"), None);
        assert_eq!(day("2024", "13", "01"), None);
        assert_eq!(day("2024", "00", "10"), None);
        assert_eq!(day("2024", "05", "32"), None);
        assert_eq!(day("2024", "05", "00"), None);
    }
}
