//! 把 EXIF 整理成给人看的清单：只挑常用的标签，枚举值翻成中文，数值带上单位。
//! 不认识的标签一概不列；厂商私有的 MakerNote 只认几个牌子的几样（见 [`maker`]）。
//!
//! 标题、作者、关键词、拍摄时间这类字段 EXIF、IPTC、XMP 里都可能有，一个字段只列一次，
//! 按 MWG（元数据工作组）读取时的次序取舍：描述、作者、版权、拍摄时间是 EXIF、IPTC、XMP；
//! 关键词是 IPTC、XMP；标题与拍摄地没有三方的规矩，XMP 优先。前面的没有才轮到后面的。
//! 镜头、机身序号、机主这几样，EXIF 没写才用 MakerNote 里的。

mod maker;

use super::{thousands, Group};
use crate::codec::exif::tags::{self, Ifd};
use crate::i18n::{list_sep, n_, tr, tr_fmt, trn, Msg};
use crate::meta::Descriptive;

// 主表
const DESCRIPTION: u16 = 0x010E;
const MAKE: u16 = 0x010F;
const MODEL: u16 = 0x0110;
const SOFTWARE: u16 = 0x0131;
const MODIFIED: u16 = 0x0132;
const ARTIST: u16 = 0x013B;
/// Windows 资源管理器里的星级，0 到 5（0 是没评过）。
const RATING: u16 = 0x4746;
const COPYRIGHT: u16 = 0x8298;
/// Windows 资源管理器“详细信息”里的标题、注释、作者、关键词、主题：UTF-16LE。
const XP_TITLE: u16 = 0x9C9B;
const XP_COMMENT: u16 = 0x9C9C;
const XP_AUTHOR: u16 = 0x9C9D;
const XP_KEYWORDS: u16 = 0x9C9E;
const XP_SUBJECT: u16 = 0x9C9F;

// Exif 子表
const EXPOSURE_TIME: u16 = 0x829A;
const F_NUMBER: u16 = 0x829D;
const EXPOSURE_PROGRAM: u16 = 0x8822;
const ISO: u16 = 0x8827;
const TAKEN: u16 = 0x9003;
const DIGITIZED: u16 = 0x9004;
const EXPOSURE_BIAS: u16 = 0x9204;
const SUBJECT_DISTANCE: u16 = 0x9206;
const METERING: u16 = 0x9207;
const FLASH: u16 = 0x9209;
const FOCAL_LENGTH: u16 = 0x920A;
const USER_COMMENT: u16 = 0x9286;
const COLOR_SPACE: u16 = 0xA001;
const EXPOSURE_MODE: u16 = 0xA402;
const WHITE_BALANCE: u16 = 0xA403;
const DIGITAL_ZOOM: u16 = 0xA404;
const FOCAL_35MM: u16 = 0xA405;
const SCENE_TYPE: u16 = 0xA406;
const CONTRAST: u16 = 0xA408;
const SATURATION: u16 = 0xA409;
const SHARPNESS: u16 = 0xA40A;
const OWNER: u16 = 0xA430;
const BODY_SERIAL: u16 = 0xA431;
const LENS_MAKE: u16 = 0xA433;
const LENS_MODEL: u16 = 0xA434;

// GPS 子表
const GPS_LAT_REF: u16 = 0x01;
const GPS_LAT: u16 = 0x02;
const GPS_LON_REF: u16 = 0x03;
const GPS_LON: u16 = 0x04;
const GPS_ALT_REF: u16 = 0x05;
const GPS_ALT: u16 = 0x06;
const GPS_TIME: u16 = 0x07;
const GPS_DATE: u16 = 0x1D;

/// 枚举值与名字的对照表；名字用 [`Msg`] 存，显示时才翻译。
type Names = &'static [(u32, Msg)];

const PROGRAMS: Names = &[
    (1, n_("手动")),
    (2, n_("程序自动")),
    (3, n_("光圈优先")),
    (4, n_("快门优先")),
    (5, n_("创意（景深优先）")),
    (6, n_("动作（高速快门）")),
    (7, n_("人像")),
    (8, n_("风景")),
];
const METERINGS: Names = &[
    (1, n_("平均")),
    (2, n_("中央重点")),
    (3, n_("点测光")),
    (4, n_("多点测光")),
    (5, n_("评价测光")),
    (6, n_("局部测光")),
];
const EXPOSURE_MODES: Names = &[(0, n_("自动")), (1, n_("手动")), (2, n_("自动包围"))];
const WHITE_BALANCES: Names = &[(0, n_("自动")), (1, n_("手动"))];
const SCENES: Names = &[
    (0, n_("标准")),
    (1, n_("风景")),
    (2, n_("人像")),
    (3, n_("夜景")),
];
const COLOR_SPACES: Names = &[
    (1, n_("sRGB")),
    (2, n_("Adobe RGB")),
    (0xFFFF, n_("未校准")),
];
const LEVELS: Names = &[(0, n_("正常")), (1, n_("低")), (2, n_("高"))];
const SHARPNESSES: Names = &[(0, n_("正常")), (1, n_("柔和")), (2, n_("锐利"))];

/// 把 EXIF 整理成几组，并并入 XMP、IPTC 里读到的同类字段（次序见模块说明）。
/// `raw` 读不懂（不是合法的 TIFF 数据）就当没有 EXIF；三处都没有可列的内容就是空的。
pub fn groups(raw: &[u8], xmp: &Descriptive, iptc: &Descriptive) -> Vec<Group> {
    let t = tags::parse(raw).unwrap_or_default();
    let (main, sub, gps) = (&t.main, &t.exif, &t.gps);
    let own = |s: Option<&str>| s.map(str::to_string);
    let note = t
        .maker
        .as_ref()
        .map(|n| maker::facts(n, main.text(MODEL)))
        .unwrap_or_default();

    let mut camera = Group::new(tr("相机"));
    camera.add(tr("机型"), name_of(main.text(MAKE), main.text(MODEL)));
    camera.add(
        tr("镜头"),
        name_of(sub.text(LENS_MAKE), sub.text(LENS_MODEL)).or(note.lens),
    );
    camera.add(tr("机身序号"), own(sub.text(BODY_SERIAL)).or(note.serial));
    camera.add(
        tr("快门次数"),
        note.shutter_count
            .map(|n| tr_fmt!("{} 次", thousands(n.into()))),
    );
    camera.add(tr("机主"), own(sub.text(OWNER)).or(note.owner));
    camera.add(tr("固件"), note.firmware);
    camera.add(
        tr("软件"),
        first([main.text(SOFTWARE), xmp.tool.as_deref()]),
    );
    camera.add(tr("修改时间"), main.text(MODIFIED).and_then(date));

    let mut shot = Group::new(tr("拍摄"));
    shot.add(
        tr("拍摄时间"),
        sub.text(TAKEN)
            .or(sub.text(DIGITIZED))
            .and_then(date)
            .or_else(|| first([iptc.taken.as_deref(), xmp.taken.as_deref()])),
    );
    shot.add(
        tr("曝光时间"),
        sub.number(EXPOSURE_TIME).and_then(exposure_time),
    );
    shot.add(
        tr("光圈"),
        sub.number(F_NUMBER)
            .filter(|&v| v > 0.0)
            .map(|v| format!("f/{}", trim(v, 2))),
    );
    shot.add(
        "ISO",
        sub.number(ISO)
            .filter(|&v| v >= 1.0)
            .map(|v| format!("{}", v.round() as u32)),
    );
    shot.add(tr("曝光补偿"), sub.number(EXPOSURE_BIAS).map(exposure_bias));
    shot.add(
        tr("焦距"),
        focal_length(sub.number(FOCAL_LENGTH), sub.number(FOCAL_35MM)),
    );
    shot.add(
        tr("对焦距离"),
        sub.number(SUBJECT_DISTANCE).and_then(distance),
    );
    shot.add(tr("曝光程序"), pick(sub, EXPOSURE_PROGRAM, PROGRAMS));
    shot.add(tr("曝光模式"), pick(sub, EXPOSURE_MODE, EXPOSURE_MODES));
    shot.add(tr("测光模式"), pick(sub, METERING, METERINGS));
    shot.add(tr("白平衡"), pick(sub, WHITE_BALANCE, WHITE_BALANCES));
    shot.add(tr("闪光灯"), sub.number(FLASH).map(|v| flash(v as u32)));
    shot.add(tr("场景"), pick(sub, SCENE_TYPE, SCENES));
    shot.add(
        tr("数码变焦"),
        sub.number(DIGITAL_ZOOM)
            .filter(|&v| v > 1.0)
            .map(|v| format!("{}×", trim(v, 2))),
    );
    shot.add(tr("对比度"), pick(sub, CONTRAST, LEVELS));
    shot.add(tr("饱和度"), pick(sub, SATURATION, LEVELS));
    shot.add(tr("锐度"), pick(sub, SHARPNESS, SHARPNESSES));
    shot.add(tr("色彩空间"), pick(sub, COLOR_SPACE, COLOR_SPACES));
    shot.add(tr("对焦模式"), note.focus);
    shot.add(tr("画质"), note.quality);
    shot.add(tr("照片风格"), note.style);

    let mut place = Group::new(tr("位置"));
    place.add(tr("地点"), place_name(xmp, iptc));
    if let Some((lat, lon)) = coordinates(gps) {
        place.add(
            tr("位置"),
            Some(format!("{}  {}", dms(lat, 'N', 'S'), dms(lon, 'E', 'W'))),
        );
        place.add(tr("坐标"), Some(format!("{lat:.6}, {lon:.6}")));
    }
    place.add(tr("海拔"), altitude(gps));
    place.add(tr("GPS 时间"), gps_time(gps));

    let mut words = Group::new(tr("说明"));
    words.add(
        tr("标题"),
        first([
            xmp.title.as_deref(),
            iptc.title.as_deref(),
            utf16(main.bytes(XP_TITLE)).as_deref(),
        ]),
    );
    words.add(
        tr("大标题"),
        first([iptc.headline.as_deref(), xmp.headline.as_deref()]),
    );
    words.add(
        tr("描述"),
        first([
            main.text(DESCRIPTION),
            iptc.description.as_deref(),
            xmp.description.as_deref(),
        ]),
    );
    words.add(
        tr("注释"),
        user_comment(sub.bytes(USER_COMMENT), t.little).or_else(|| utf16(main.bytes(XP_COMMENT))),
    );
    words.add(
        tr("作者"),
        first([
            main.text(ARTIST),
            names(&iptc.authors).as_deref(),
            names(&xmp.authors).as_deref(),
            utf16(main.bytes(XP_AUTHOR)).as_deref(),
        ]),
    );
    words.add(
        tr("署名"),
        first([iptc.credit.as_deref(), xmp.credit.as_deref()]),
    );
    words.add(
        tr("来源"),
        first([iptc.source.as_deref(), xmp.source.as_deref()]),
    );
    words.add(
        tr("版权"),
        first([
            main.text(COPYRIGHT),
            iptc.rights.as_deref(),
            xmp.rights.as_deref(),
        ]),
    );
    words.add(
        tr("关键词"),
        first([
            names(&iptc.keywords).as_deref(),
            names(&xmp.keywords).as_deref(),
            utf16(main.bytes(XP_KEYWORDS)).as_deref(),
        ]),
    );
    words.add(tr("主题"), utf16(main.bytes(XP_SUBJECT)));
    let rating = xmp
        .rating
        .map(i32::from)
        .or_else(|| main.number(RATING).map(|v| v as i32));
    words.add(tr("评分"), rating.and_then(stars));
    words.add(tr("色标"), own(xmp.label.as_deref()));

    [camera, shot, place, words]
        .into_iter()
        .filter(|g| !g.rows.is_empty())
        .collect()
}

/// 第一个有内容的。
fn first<'a>(candidates: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    candidates.into_iter().flatten().next().map(str::to_string)
}

/// 好几项（作者、关键词）连成一句；没有就是 `None`。
fn names(items: &[String]) -> Option<String> {
    (!items.is_empty()).then(|| items.join(list_sep()))
}

/// 拍摄地：国家、省州、城市、具体地点由大到小连起来，相邻重复的（上海市、上海）只写一次。
/// XMP 与 IPTC 都有时以 XMP 为准。
fn place_name(xmp: &Descriptive, iptc: &Descriptive) -> Option<String> {
    let parts = [
        (&xmp.country, &iptc.country),
        (&xmp.state, &iptc.state),
        (&xmp.city, &iptc.city),
        (&xmp.place, &iptc.place),
    ];
    let mut line: Vec<String> = Vec::new();
    for (preferred, fallback) in parts {
        if let Some(part) = first([preferred.as_deref(), fallback.as_deref()]) {
            if line.last() != Some(&part) {
                line.push(part);
            }
        }
    }
    (!line.is_empty()).then(|| line.join(" · "))
}

/// 星级的说法：1 到 5 写“N 星”，-1 是“已拒绝”，0（没评过）与别的数不写。
fn stars(rating: i32) -> Option<String> {
    match rating {
        -1 => Some(tr("已拒绝").into()),
        1..=5 => Some(trn!(rating, "{rating} 星", rating = rating)),
        _ => None,
    }
}

/// 保留 `decimals` 位小数并去掉多余的 0：`4.0` → `4`，`2.80` → `2.8`。
fn trim(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// 品牌加型号；型号里已经带着品牌（“Canon” 与 “Canon EOS R5”，“NIKON CORPORATION” 与
/// “NIKON D850”）就不重复。
fn name_of(make: Option<&str>, model: Option<&str>) -> Option<String> {
    match (make, model) {
        (Some(make), Some(model)) => {
            let brand = make.split_whitespace().next().unwrap_or(make);
            let repeated = model.to_lowercase().starts_with(&brand.to_lowercase());
            Some(if repeated {
                model.into()
            } else {
                format!("{make} {model}")
            })
        }
        (Some(only), None) | (None, Some(only)) => Some(only.into()),
        (None, None) => None,
    }
}

/// `2024:05:01 12:34:56` → `2024-05-01 12:34:56`；全是空白或零的（相机没设时间）不算。
fn date(s: &str) -> Option<String> {
    let (day, rest) = s.trim().split_at_checked(10)?;
    let shape = day.char_indices().all(|(i, c)| match i {
        4 | 7 => c == ':' || c == '-',
        _ => c.is_ascii_digit(),
    });
    if !shape || day.starts_with("0000") {
        return None;
    }
    Some(format!("{}{rest}", day.replace(':', "-")))
}

/// 曝光时间：快于 0.4 秒的写成 `1/250 s`，其余写秒数（`0.8 s`、`30 s`）。
fn exposure_time(v: f64) -> Option<String> {
    if v <= 0.0 {
        return None;
    }
    Some(if v >= 0.4 {
        format!("{} s", trim(v, 1))
    } else {
        format!("1/{} s", (1.0 / v).round() as u32)
    })
}

fn exposure_bias(v: f64) -> String {
    if v.abs() < 0.005 {
        return "0 EV".into();
    }
    format!("{}{} EV", if v < 0.0 { '-' } else { '+' }, trim(v.abs(), 2))
}

/// 焦距，有 35 mm 等效的一并写上。
fn focal_length(real: Option<f64>, equivalent: Option<f64>) -> Option<String> {
    let real = real.filter(|&v| v > 0.0);
    let equivalent = equivalent.filter(|&v| v > 0.0);
    match (real, equivalent) {
        (Some(r), Some(e)) => Some(tr_fmt!("{} mm（等效 {} mm）", trim(r, 1), trim(e, 0))),
        (Some(r), None) => Some(format!("{} mm", trim(r, 1))),
        (None, Some(e)) => Some(tr_fmt!("等效 {} mm", trim(e, 0))),
        (None, None) => None,
    }
}

/// 对焦距离（米）。相机用 0xFFFFFFFF 表示无穷远，0 表示没记。
fn distance(v: f64) -> Option<String> {
    if v <= 0.0 {
        None
    } else if v >= f64::from(u32::MAX) {
        Some(tr("无穷远").into())
    } else {
        Some(format!("{} m", trim(v, 2)))
    }
}

/// 枚举值换成名字；表里没有的值不列。
fn pick(ifd: &Ifd, tag: u16, names: Names) -> Option<String> {
    let v = ifd.number(tag)?;
    names
        .iter()
        .find(|(k, _)| f64::from(*k) == v)
        .map(|(_, name)| name.tr().to_string())
}

/// 闪光灯状态字：第 0 位是否闪光，第 3、4 位模式，第 5 位没有闪光灯，第 6 位红眼消除。
fn flash(v: u32) -> String {
    if v & 0x20 != 0 {
        return tr("没有闪光灯").into();
    }
    let mut s = String::from(if v & 1 != 0 {
        tr("已闪光")
    } else {
        tr("未闪光")
    });
    match (v >> 3) & 3 {
        1 => s.push_str(tr("，强制闪光")),
        2 => s.push_str(tr("，强制关闭")),
        3 => s.push_str(tr("，自动")),
        _ => {}
    }
    if v & 0x40 != 0 {
        s.push_str(tr("，红眼消除"));
    }
    s
}

/// 度分秒（三个数）→ 带正负的十进制度；`negative` 是南纬、西经；超出 `limit` 或不成样子的不要。
fn degrees(dms: &[f64], negative: bool, limit: f64) -> Option<f64> {
    let [d, m, s] = dms else {
        return None;
    };
    let sane = [d, m, s].iter().all(|v| v.is_finite() && **v >= 0.0) && *m < 60.0 && *s < 61.0;
    let v = d + m / 60.0 + s / 3600.0;
    (sane && v <= limit).then_some(if negative { -v } else { v })
}

/// 纬度与经度（十进制度，北纬、东经为正）。
fn coordinates(gps: &Ifd) -> Option<(f64, f64)> {
    let south = gps.text(GPS_LAT_REF)?.eq_ignore_ascii_case("S");
    let west = gps.text(GPS_LON_REF)?.eq_ignore_ascii_case("W");
    let lat = degrees(gps.numbers(GPS_LAT)?, south, 90.0)?;
    let lon = degrees(gps.numbers(GPS_LON)?, west, 180.0)?;
    Some((lat, lon))
}

/// 十进制度 → `31°13′49.5″N`；秒取到 0.1，先化成整数的 0.1 秒再拆，免得进位出个 `60.0″`。
fn dms(v: f64, positive: char, negative: char) -> String {
    let tenths = (v.abs() * 36000.0).round() as u64;
    let (d, m, s) = (tenths / 36000, tenths % 36000 / 600, tenths % 600);
    let hemisphere = if v < 0.0 { negative } else { positive };
    format!("{d}°{m:02}′{}.{}″{hemisphere}", s / 10, s % 10)
}

/// 海拔（米）；参考值为 1 表示在海平面以下。
fn altitude(gps: &Ifd) -> Option<String> {
    let v = gps.number(GPS_ALT)?;
    let below = gps.bytes(GPS_ALT_REF).and_then(|b| b.first()) == Some(&1);
    let sign = if below && v > 0.0 { "-" } else { "" };
    Some(format!("{sign}{} m", trim(v, 1)))
}

/// GPS 的时间是 UTC 的时、分、秒三个数，日期另有一个字符串。
fn gps_time(gps: &Ifd) -> Option<String> {
    let [h, m, s] = gps.numbers(GPS_TIME)? else {
        return None;
    };
    let ok = [h, m, s].iter().all(|v| v.is_finite() && **v >= 0.0);
    if !ok || *h >= 24.0 || *m >= 60.0 || *s >= 61.0 {
        return None;
    }
    let clock = format!("{:02}:{:02}:{:02} UTC", *h as u32, *m as u32, *s as u32);
    Some(match gps.text(GPS_DATE).and_then(date) {
        Some(day) => format!("{day} {clock}"),
        None => clock,
    })
}

/// Windows 写的字段：UTF-16LE，以 NUL 结尾。
fn utf16(raw: Option<&[u8]>) -> Option<String> {
    let units: Vec<u16> = raw?
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    clean(String::from_utf16_lossy(&units))
}

/// 用户注释：前 8 个字节说明字符集（ASCII、UNICODE，空的就当 UTF-8），其余是文字。
fn user_comment(raw: Option<&[u8]>, little: bool) -> Option<String> {
    let (charset, text) = raw?.split_at_checked(8)?;
    let text = if charset == b"UNICODE\0" {
        let units: Vec<u16> = text
            .chunks_exact(2)
            .map(|c| {
                let pair = [c[0], c[1]];
                if little {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(text).into_owned()
    };
    clean(text)
}

/// 去掉 NUL 与首尾空白；空的不要。
fn clean(s: String) -> Option<String> {
    let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!s.is_empty()).then(|| s.to_string())
}

#[cfg(test)]
pub(super) mod tests;
