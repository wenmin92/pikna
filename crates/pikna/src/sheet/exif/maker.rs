//! MakerNote 里挑出来给人看的几样：镜头、机身序号、机主、固件、快门次数、对焦模式、画质、照片风格。
//!
//! 只挑各家有公开资料、各型号之间含义一致的标签；自动对焦点、白平衡微调、加密的快门数据之类
//! 一概不列。枚举值翻成中文，品牌自己的专有名词（Picture Control、胶片模拟的名字）原样写。
//! EXIF 里有的字段以 EXIF 为准，这里只补它没有的（见 [`super::groups`]）。

use super::{trim, Names};
use crate::codec::exif::maker::{Brand, Note};
use crate::codec::exif::tags::Ifd;
use crate::i18n::{n_, tr, Msg};

/// 从 MakerNote 里读到的内容；读不到的是 `None`。
#[derive(Debug, Default, PartialEq)]
pub struct Facts {
    pub lens: Option<String>,
    pub serial: Option<String>,
    pub owner: Option<String>,
    pub firmware: Option<String>,
    pub shutter_count: Option<u32>,
    pub focus: Option<String>,
    pub quality: Option<String>,
    pub style: Option<String>,
}

/// 读 `note`；`model` 是主表里的机型（Canon 的序号怎么写，要看机型）。
pub fn facts(note: &Note, model: Option<&str>) -> Facts {
    match note.brand {
        Brand::Canon => canon(&note.main, model),
        Brand::Nikon => nikon(&note.main),
        Brand::Fujifilm => fujifilm(&note.main),
        Brand::Panasonic => panasonic(&note.main),
        Brand::Sony => sony(&note.main),
        Brand::Olympus => olympus(&note.main, &note.extra),
    }
}

/// 数值对应的名字；表里没有的不要。
fn named(v: Option<f64>, names: Names) -> Option<String> {
    let v = v?;
    names
        .iter()
        .find(|(k, _)| f64::from(*k) == v)
        .map(|(_, name)| name.tr().to_string())
}

/// 两头一样就写一个，不一样写 `a-b`。
fn span(a: f64, b: f64, decimals: usize) -> String {
    let (a, b) = (trim(a, decimals), trim(b, decimals));
    if a == b {
        a
    } else {
        format!("{a}-{b}")
    }
}

/// 焦距范围：`17-85 mm`、`50 mm`；不成样子的不要。
fn focal_range(min: f64, max: f64) -> Option<String> {
    let sane = min > 0.0 && max >= min && max <= 3000.0;
    sane.then(|| format!("{} mm", span(min, max, 1)))
}

/// 非空的字符串。
fn own(s: Option<&str>) -> Option<String> {
    s.map(str::to_string)
}

// 对焦方式的几种说法：各家都有，名字不同，意思相近。
const ONE_SHOT: Msg = n_("单次自动对焦");
const SERVO: Msg = n_("连续自动对焦");
const AUTO_FOCUS: Msg = n_("自动对焦");
const MANUAL_FOCUS: Msg = n_("手动对焦");

// ---------------------------------------------------------------- Canon

/// Canon 主表里的标签。
const CANON_SETTINGS: u16 = 0x0001;
const CANON_FIRMWARE: u16 = 0x0007;
const CANON_OWNER: u16 = 0x0009;
const CANON_SERIAL: u16 = 0x000C;
const CANON_LENS_MODEL: u16 = 0x0095;

/// “机身设置”（0x0001）是一串 16 位整数：第 0 项是整串的字节数，内容从第 1 项起，这是各项的位置。
const SETTING_QUALITY: usize = 3;
const SETTING_FOCUS: usize = 7;
const SETTING_MAX_FOCAL: usize = 23;
const SETTING_MIN_FOCAL: usize = 24;
const SETTING_FOCAL_UNITS: usize = 25;

const CANON_QUALITY: Names = &[
    (1, n_("经济")),
    (2, n_("标准")),
    (3, n_("精细")),
    (4, n_("RAW")),
    (5, n_("超精细")),
    (7, n_("CRAW")),
    (130, n_("RAW（轻量）")),
    (131, n_("RAW（标准）")),
];

const CANON_FOCUS: Names = &[
    (0, n_("单次自动对焦 (One-Shot AF)")),
    (1, n_("连续自动对焦 (AI Servo AF)")),
    (2, n_("智能自动对焦 (AI Focus AF)")),
    (3, MANUAL_FOCUS),
    (4, ONE_SHOT),
    (5, SERVO),
    (6, MANUAL_FOCUS),
    (16, n_("全景对焦")),
    (256, n_("单次自动对焦（实时取景）")),
    (257, n_("连续自动对焦（实时取景）")),
    (258, n_("智能自动对焦（实时取景）")),
    (512, n_("运动快拍对焦")),
    (519, n_("视频伺服自动对焦")),
];

fn canon(ifd: &Ifd, model: Option<&str>) -> Facts {
    // 第 0 项必须等于整串的字节数，否则读的是别处的数据（偏移被别的软件弄乱了）
    let settings = ifd
        .numbers(CANON_SETTINGS)
        .filter(|s| s.first() == Some(&(2.0 * s.len() as f64)))
        .unwrap_or_default();
    let setting = |i: usize| settings.get(i).copied().filter(|v| v.is_finite());
    // 新机型直接写了镜头型号；老机型只留下焦距范围（以及一个要查大表才知道名字的镜头编号）
    let lens = own(ifd.text(CANON_LENS_MODEL)).or_else(|| {
        let units = setting(SETTING_FOCAL_UNITS).filter(|&u| u > 0.0)?;
        focal_range(
            setting(SETTING_MIN_FOCAL)? / units,
            setting(SETTING_MAX_FOCAL)? / units,
        )
    });
    let model = model.unwrap_or_default();
    let serial = ifd
        .number(CANON_SERIAL)
        .filter(|v| (1.0..=f64::from(u32::MAX)).contains(v))
        .map(|v| v as u32)
        .map(|v| {
            if model.contains("EOS D30") {
                format!("{:04x}{:05}", v >> 16, v & 0xFFFF)
            } else if model.contains("EOS-1D") {
                format!("{v:06}")
            } else {
                format!("{v:010}")
            }
        });
    Facts {
        lens,
        serial,
        // 相机没设过机主时，有的型号写的是 unknown
        owner: own(ifd
            .text(CANON_OWNER)
            .filter(|s| !s.eq_ignore_ascii_case("unknown"))),
        firmware: ifd.text(CANON_FIRMWARE).and_then(version),
        focus: named(setting(SETTING_FOCUS), CANON_FOCUS),
        quality: named(setting(SETTING_QUALITY), CANON_QUALITY),
        ..Facts::default()
    }
}

/// `Firmware Version 1.0.7`、`Firmware 1.0.2` → 版本号那一段；一个数字也没有的、数字全是 0 的
/// （`00.00`，机内没填）不要。
fn version(text: &str) -> Option<String> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let version = text[start..].trim();
    version
        .contains(|c: char| matches!(c, '1'..='9'))
        .then(|| version.to_string())
}

// ---------------------------------------------------------------- Nikon

/// Nikon 主表里的标签。
const NIKON_QUALITY: u16 = 0x0004;
const NIKON_FOCUS: u16 = 0x0007;
const NIKON_SERIAL: u16 = 0x001D;
/// 老机型（D1、D100、D70 一代）把机身序号放在这里，写成 `No= 00002539`。
const NIKON_OLD_SERIAL: u16 = 0x00A0;
const NIKON_PICTURE_CONTROL: u16 = 0x0023;
const NIKON_LENS: u16 = 0x0084;
const NIKON_SHUTTER_COUNT: u16 = 0x00A7;

/// 快门次数一栏写着这个数，意思是“没有”。
const NIKON_NO_COUNT: f64 = 4_294_965_247.0;

fn nikon(ifd: &Ifd) -> Facts {
    Facts {
        lens: ifd.numbers(NIKON_LENS).and_then(lens_spec),
        serial: ifd
            .text(NIKON_SERIAL)
            .or_else(|| ifd.text(NIKON_OLD_SERIAL))
            .and_then(nikon_serial),
        shutter_count: ifd
            .number(NIKON_SHUTTER_COUNT)
            .filter(|&v| v >= 1.0 && v != NIKON_NO_COUNT)
            .map(|v| v as u32),
        focus: ifd.text(NIKON_FOCUS).and_then(nikon_focus),
        quality: ifd.text(NIKON_QUALITY).map(quality_words),
        style: ifd.bytes(NIKON_PICTURE_CONTROL).and_then(picture_control),
        ..Facts::default()
    }
}

/// 老机型把序号写成 `NO= 00002539`：去掉前缀；剩下的是空的就不要。
fn nikon_serial(text: &str) -> Option<String> {
    let text = match text.get(..3) {
        Some(prefix) if prefix.eq_ignore_ascii_case("no=") => &text[3..],
        _ => text,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// 镜头规格：最短焦距、最长焦距、最短焦距时的最大光圈、最长焦距时的最大光圈。
fn lens_spec(v: &[f64]) -> Option<String> {
    let &[short, long, wide, tele] = v else {
        return None;
    };
    let focal = focal_range(short, long)?;
    let sane = (0.0..=64.0).contains(&wide) && (0.0..=64.0).contains(&tele);
    (sane && wide > 0.0 && tele > 0.0).then(|| format!("{focal} f/{}", span(wide, tele, 1)))
}

fn nikon_focus(s: &str) -> Option<String> {
    let name = match s.to_ascii_uppercase().as_str() {
        "AF-S" => tr("单次自动对焦 (AF-S)"),
        "AF-C" => tr("连续自动对焦 (AF-C)"),
        "AF-A" => tr("自动选择自动对焦 (AF-A)"),
        "AF-F" => tr("全时自动对焦 (AF-F)"),
        "MANUAL" | "MF" => MANUAL_FOCUS.tr(),
        _ => return None,
    };
    Some(name.into())
}

/// Picture Control 的名字：版本 01、02 的名字在第 4 个字节起，03 在第 8 个字节起，共 20 个字节。
/// 机内写成全大写（`STANDARD`），改成每个词首字母大写。
fn picture_control(raw: &[u8]) -> Option<String> {
    let from = match raw.get(..2)? {
        b"01" | b"02" => 4,
        b"03" => 8,
        _ => return None,
    };
    let name = raw.get(from..from + 20)?;
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    let name = String::from_utf8_lossy(&name[..end]);
    if name.chars().any(char::is_control) {
        return None;
    }
    let words: Vec<String> = name
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// 机内写的画质是英文字（`FINE`、`RAW + NORMAL`）：精细、标准、基本译成中文，RAW 与别的原样。
fn quality_words(s: &str) -> String {
    s.split_whitespace()
        .map(|word| match word.to_ascii_uppercase().as_str() {
            "FINE" => tr("精细"),
            "NORMAL" => tr("标准"),
            "BASIC" => tr("基本"),
            _ => word,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------- Fujifilm

/// Fujifilm 主表里的标签。
const FUJI_QUALITY: u16 = 0x1000;
const FUJI_FOCUS: u16 = 0x1021;
const FUJI_FILM_MODE: u16 = 0x1401;

const FUJI_FOCUS_MODES: Names = &[(0, AUTO_FOCUS), (1, MANUAL_FOCUS)];

/// 胶片模拟：名字是品牌的专有名词，原样写，括号里是机内菜单的说法。
const FILM_MODES: Names = &[
    (0x000, n_("Provia（标准）")),
    (0x100, n_("Studio Portrait")),
    (0x110, n_("Studio Portrait（高饱和度）")),
    (0x120, n_("Astia（柔和）")),
    (0x130, n_("Studio Portrait（高锐度）")),
    (0x200, n_("Velvia（鲜艳）")),
    (0x300, n_("Studio Portrait Ex")),
    (0x400, n_("Velvia")),
    (0x500, n_("Pro Neg. Std")),
    (0x501, n_("Pro Neg. Hi")),
    (0x600, n_("Classic Chrome")),
    (0x700, n_("Eterna")),
    (0x800, n_("Classic Negative")),
    (0x900, n_("Bleach Bypass")),
    (0xA00, n_("Nostalgic Neg")),
    (0xB00, n_("Reala ACE")),
];

fn fujifilm(ifd: &Ifd) -> Facts {
    Facts {
        quality: ifd.text(FUJI_QUALITY).map(quality_words),
        focus: named(ifd.number(FUJI_FOCUS), FUJI_FOCUS_MODES),
        style: named(ifd.number(FUJI_FILM_MODE), FILM_MODES),
        ..Facts::default()
    }
}

// ---------------------------------------------------------------- Panasonic

/// Panasonic 主表里的标签。
const PANASONIC_QUALITY: u16 = 0x0001;
const PANASONIC_FIRMWARE: u16 = 0x0002;
const PANASONIC_FOCUS: u16 = 0x0007;
const PANASONIC_LENS: u16 = 0x0051;

const PANASONIC_QUALITIES: Names = &[
    (1, n_("TIFF")),
    (2, n_("高")),
    (3, n_("标准")),
    (6, n_("极高")),
    (7, n_("RAW")),
    (9, n_("视频")),
    (11, n_("全高清视频")),
    (12, n_("4K 视频")),
];

const PANASONIC_FOCUS_MODES: Names = &[
    (1, AUTO_FOCUS),
    (2, MANUAL_FOCUS),
    (4, AUTO_FOCUS),
    (5, SERVO),
    (6, n_("单次自动对焦 (AF-S)")),
    (7, n_("连续自动对焦 (AF-C)")),
    (8, n_("全时自动对焦 (AF-F)")),
];

fn panasonic(ifd: &Ifd) -> Facts {
    Facts {
        lens: own(ifd.text(PANASONIC_LENS)),
        firmware: panasonic_version(ifd),
        quality: named(ifd.number(PANASONIC_QUALITY), PANASONIC_QUALITIES),
        focus: named(ifd.number(PANASONIC_FOCUS), PANASONIC_FOCUS_MODES),
        ..Facts::default()
    }
}

/// 固件版本：多数机型写四个字节的数（`0 0 2 0` → `0.0.2.0`），也有直接写成文字的。
fn panasonic_version(ifd: &Ifd) -> Option<String> {
    let raw = ifd
        .bytes(PANASONIC_FIRMWARE)
        .or_else(|| ifd.text(PANASONIC_FIRMWARE).map(str::as_bytes))?;
    if raw.len() == 4 && raw.iter().any(|&b| b < 0x30) {
        let parts: Vec<String> = raw.iter().map(u8::to_string).collect();
        return Some(parts.join("."));
    }
    let text = std::str::from_utf8(raw).ok()?.trim();
    (!text.is_empty() && text.chars().all(|c| c.is_ascii_graphic() || c == ' '))
        .then(|| text.to_string())
}

// ---------------------------------------------------------------- Sony

/// Sony 主表里的标签。
const SONY_QUALITY: u16 = 0x0102;
const SONY_CREATIVE_STYLE: u16 = 0xB020;

const SONY_QUALITIES: Names = &[
    (0, n_("RAW")),
    (1, n_("超精细")),
    (2, n_("精细")),
    (3, n_("标准")),
    (4, n_("经济")),
    (5, n_("极精细")),
    (6, n_("RAW + JPEG/HEIF")),
    (7, n_("压缩 RAW")),
    (8, n_("压缩 RAW + JPEG")),
    (9, n_("轻量")),
];

fn sony(ifd: &Ifd) -> Facts {
    Facts {
        quality: named(ifd.number(SONY_QUALITY), SONY_QUALITIES),
        style: ifd.text(SONY_CREATIVE_STYLE).map(creative_style),
        ..Facts::default()
    }
}

/// 创意风格：机内写的是不带空格的英文名，补上空格；不认识的原样。
fn creative_style(s: &str) -> String {
    let name = match s {
        "BW" => "B&W",
        "AdobeRGB" => "Adobe RGB",
        "Nightview" => "Night View",
        "Autumnleaves" => "Autumn Leaves",
        "VV2" => "Vivid 2",
        other => other,
    };
    name.to_string()
}

// ---------------------------------------------------------------- Olympus

/// Olympus 设备信息表里的标签。
const OLYMPUS_SERIAL: u16 = 0x0101;
const OLYMPUS_FIRMWARE: u16 = 0x0104;
const OLYMPUS_LENS_MODEL: u16 = 0x0203;
/// 主表里的机身序号：没有设备信息表的老机型用这两个。
const OLYMPUS_OLD_SERIALS: [u16; 2] = [0x101A, 0x0404];

fn olympus(main: &Ifd, equipment: &Ifd) -> Facts {
    Facts {
        lens: own(equipment.text(OLYMPUS_LENS_MODEL)),
        serial: own(equipment
            .text(OLYMPUS_SERIAL)
            .or_else(|| OLYMPUS_OLD_SERIALS.iter().find_map(|&tag| main.text(tag)))),
        firmware: equipment
            .number(OLYMPUS_FIRMWARE)
            .and_then(olympus_firmware),
        ..Facts::default()
    }
}

/// 固件版本存成整数，按十六进制写、最后三位前加个点：`0x1004` → `1.004`。
fn olympus_firmware(v: f64) -> Option<String> {
    if !(1.0..=f64::from(u32::MAX)).contains(&v) {
        return None;
    }
    let v = v as u32;
    Some(format!("{:x}.{:03x}", v >> 12, v & 0xFFF))
}

#[cfg(test)]
mod tests;
