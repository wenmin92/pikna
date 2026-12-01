//! 识别语言的写法。
//!
//! 各引擎说的不是一种话：Windows 与 macOS 用 BCP-47 的语言标签（`en-US`、`zh-Hans-CN`），
//! tesseract 用自己的三个字母（`eng`、`chi_sim`）。配置里与命令行上两种都收，
//! 内部统一成 BCP-47，再按引擎换回它认的写法。

use crate::i18n::{tr, tr_fmt};

/// BCP-47 的语言（或带文字的语言）与 tesseract 的名字，一一对应。
/// 只收有人用得上的常见语言；表里没有的，用户直接写 tesseract 的名字照样能用（原样透传）。
const TESSERACT: &[(&str, &str)] = &[
    ("en", "eng"),
    ("zh-Hans", "chi_sim"),
    ("zh-Hant", "chi_tra"),
    ("ja", "jpn"),
    ("ko", "kor"),
    ("de", "deu"),
    ("fr", "fra"),
    ("es", "spa"),
    ("it", "ita"),
    ("pt", "por"),
    ("ru", "rus"),
    ("nl", "nld"),
    ("pl", "pol"),
    ("tr", "tur"),
    ("ar", "ara"),
    ("hi", "hin"),
    ("th", "tha"),
    ("vi", "vie"),
    ("uk", "ukr"),
    ("cs", "ces"),
    ("sv", "swe"),
    ("da", "dan"),
    ("fi", "fin"),
    ("nb", "nor"),
    ("hu", "hun"),
    ("el", "ell"),
    ("he", "heb"),
    ("id", "ind"),
    ("ro", "ron"),
    ("bg", "bul"),
    ("hr", "hrv"),
    ("sk", "slk"),
    ("sl", "slv"),
    ("sr", "srp"),
    ("ca", "cat"),
    ("lt", "lit"),
    ("lv", "lav"),
    ("et", "est"),
    ("fa", "fas"),
    ("bn", "ben"),
    ("ta", "tam"),
    ("te", "tel"),
    ("ur", "urd"),
    ("ms", "msa"),
];

/// 简体中文通行的地区。
const HANS_REGIONS: [&str; 2] = ["CN", "SG"];
/// 繁体中文通行的地区。
const HANT_REGIONS: [&str; 3] = ["TW", "HK", "MO"];

/// 一个语言写法读成标准的 BCP-47 标签：大小写规整（`zh_cn` → `zh-CN`），
/// tesseract 的名字换成标签（`chi_sim` → `zh-Hans`），中文的地区换成文字（`zh-CN` → `zh-Hans`）。
/// 形式不对（不是语言标签，也不是 tesseract 的名字）报错；是不是真有这门语言由引擎说了算。
pub fn normalize(raw: &str) -> Result<String, String> {
    let token = raw.trim();
    if token.is_empty() {
        return Err(tr("语言的名字是空的").to_string());
    }
    let lower = token.to_ascii_lowercase();
    if let Some((tag, _)) = TESSERACT.iter().find(|(_, code)| *code == lower) {
        return Ok((*tag).to_string());
    }
    let bad = || {
        tr_fmt!(
            "“{token}”不像语言：应写成 en、en-US、zh-Hans、zh-TW 这样的标签，或 eng、chi_sim 这样的 tesseract 名字",
            token = token
        )
    };
    let parts: Vec<&str> = lower.split(['-', '_']).collect();
    let language = parts[0];
    if !(2..=3).contains(&language.len()) || !language.chars().all(|c| c.is_ascii_lowercase()) {
        return Err(bad());
    }
    let (mut script, mut region): (Option<String>, Option<String>) = (None, None);
    for part in &parts[1..] {
        let letters = part.chars().all(|c| c.is_ascii_lowercase());
        let digits = part.chars().all(|c| c.is_ascii_digit());
        if part.len() == 4 && letters && script.is_none() && region.is_none() {
            script = Some(titlecase(part));
        } else if ((part.len() == 2 && letters) || (part.len() == 3 && digits)) && region.is_none()
        {
            region = Some(part.to_ascii_uppercase());
        } else {
            return Err(bad());
        }
    }
    // 挪威语写 no 的也有：Windows 与 macOS 的标签是 nb（书面挪威语）
    let language = if language == "no" { "nb" } else { language };
    // 中文：地区决定文字（台湾、香港、澳门用繁体，大陆、新加坡用简体），文字写明了就以文字为准
    if language == "zh" && script.is_none() {
        let by = region.as_deref();
        if by.is_some_and(|r| HANS_REGIONS.contains(&r)) {
            return Ok("zh-Hans".to_string());
        }
        if by.is_some_and(|r| HANT_REGIONS.contains(&r)) {
            return Ok("zh-Hant".to_string());
        }
    }
    let mut tag = language.to_string();
    for part in script.iter().chain(region.iter()) {
        tag.push('-');
        tag.push_str(part);
    }
    Ok(tag)
}

fn titlecase(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

/// 一串语言（逗号、分号、加号或空白隔开，tesseract 的 `chi_sim+eng` 也行）读成标签的列表：
/// 去掉重复的，保持先后（先写的优先）。空串是空列表（让引擎按系统的语言来）。
pub fn parse_list(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for token in text.split(|c: char| c == ',' || c == ';' || c == '+' || c.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        let tag = normalize(token)?;
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    Ok(out)
}

/// 标签换成 tesseract 的名字。表里没有的：本来就是 tesseract 的三字母名字就原样用，否则没有。
pub fn to_tesseract(tag: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    // 带地区的（en-US）取不带地区的那一项；中文已经在 normalize 里换成了文字
    let base = match lower.split_once('-') {
        Some(("zh", rest)) => {
            let script = rest.split('-').next().unwrap_or_default();
            format!("zh-{}", titlecase(script))
        }
        Some((language, _)) => language.to_string(),
        None => lower.clone(),
    };
    if let Some((_, code)) = TESSERACT
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(&base))
    {
        return Some((*code).to_string());
    }
    // `zh` 单独写：按简体
    if base == "zh" {
        return Some("chi_sim".to_string());
    }
    // 三个字母的、表里没有的语言：当它就是 tesseract 的名字
    (lower.len() == 3 && lower.chars().all(|c| c.is_ascii_lowercase())).then_some(lower)
}

/// tesseract 的名字换成标签；认不得的（`osd`、`script/Latin`……）原样返回。
pub fn from_tesseract(code: &str) -> String {
    TESSERACT
        .iter()
        .find(|(_, known)| *known == code)
        .map_or_else(|| code.to_string(), |(tag, _)| (*tag).to_string())
}

/// 用系统的语言环境猜该用哪些语言（Linux 上没有配置语言时用）：
/// 取 `LC_ALL`、`LC_MESSAGES`、`LANG`、`LANGUAGE`（按这个顺序，`LANGUAGE` 里用冒号隔开几个），
/// 最后补上英文。`C` 与 `POSIX` 不算语言。
pub fn from_locale(vars: &[Option<&str>]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in vars.iter().flatten() {
        for entry in value.split(':') {
            // zh_CN.UTF-8@variant → zh_CN
            let name = entry.split(['.', '@']).next().unwrap_or_default();
            if name.is_empty() || name == "C" || name == "POSIX" {
                continue;
            }
            if let Ok(tag) = normalize(name) {
                if !out.contains(&tag) {
                    out.push(tag);
                }
            }
        }
    }
    let english = "en".to_string();
    if !out.iter().any(|t| t.split('-').next() == Some("en")) {
        out.push(english);
    }
    out
}

#[cfg(test)]
mod tests;
