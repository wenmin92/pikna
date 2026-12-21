//! XMP：照片软件把标题、作者、关键词、评分……写成一段 RDF/XML。这里不是完整的 XML 解析器，
//! 只认 XMP 的惯用写法，挑出给人看的那些字段（见 [`Descriptive`]）。
//!
//! 数据来自外部文件，读不懂的地方一律跳过，不能 panic，也不能被一个畸形的文件拖垮：
//! 嵌套深度与列表项数都有上限，遍历只往前走一遍。

use std::borrow::Cow;

use super::descriptive::{day, rating};
use super::{tidy, Descriptive};

/// 元素嵌套超过这么深就不再往里看：标准写法里我们要的字段不会比这更深。
const MAX_DEPTH: usize = 24;
/// 一个属性（作者、关键词）最多收这么多项。
const MAX_ITEMS: usize = 256;

/// 用得上的命名空间：（地址，规范前缀）。文件里的前缀可以随便取，认的时候先按地址换成规范前缀。
const NAMESPACES: &[(&str, &str)] = &[
    ("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "rdf"),
    ("http://purl.org/dc/elements/1.1/", "dc"),
    ("http://ns.adobe.com/xap/1.0/", "xmp"),
    ("http://ns.adobe.com/photoshop/1.0/", "photoshop"),
    ("http://ns.adobe.com/exif/1.0/", "exif"),
    (
        "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/",
        "Iptc4xmpCore",
    ),
];

/// 读出 XMP 数据包里的说明字段。不是 UTF-8 的字节按替换字符处理；什么也没读到就是空的。
pub fn parse(xml: &[u8]) -> Descriptive {
    let text = String::from_utf8_lossy(xml);
    let mut reader = Reader::default();
    for token in Tokens(&text) {
        match token {
            Token::Open { name, attrs, empty } => reader.open(name, attrs, empty),
            Token::Close => reader.close(),
            Token::Text(text) => reader.text(&text),
        }
        if reader.done {
            break;
        }
    }
    reader.finish()
}

/// XML 里的一个记号。
enum Token<'a> {
    /// 开始标签；`empty` 是写成 `<x/>` 的（没有结束标签）。
    Open {
        name: &'a str,
        attrs: &'a str,
        empty: bool,
    },
    Close,
    Text(Cow<'a, str>),
}

/// 把文本切成记号：注释、`<?…?>`、`<!…>` 跳过，CDATA 当文字。
struct Tokens<'a>(&'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let rest = self.0;
            if rest.is_empty() {
                return None;
            }
            let Some(tag) = rest.strip_prefix('<') else {
                let end = rest.find('<').unwrap_or(rest.len());
                let (text, after) = rest.split_at(end);
                self.0 = after;
                return Some(Token::Text(unescape(text)));
            };
            if let Some(after) = tag.strip_prefix("!--") {
                self.0 = after.split_once("-->")?.1;
            } else if let Some(after) = tag.strip_prefix("![CDATA[") {
                let (text, after) = after.split_once("]]>").unwrap_or((after, ""));
                self.0 = after;
                return Some(Token::Text(Cow::Borrowed(text)));
            } else if tag.starts_with('?') {
                self.0 = tag.split_once("?>")?.1;
            } else if tag.starts_with('!') {
                self.0 = tag.split_once('>')?.1;
            } else if let Some(after) = tag.strip_prefix('/') {
                self.0 = after.split_once('>')?.1;
                return Some(Token::Close);
            } else {
                let (inner, after) = split_tag(tag)?;
                self.0 = after;
                let (inner, empty) = match inner.strip_suffix('/') {
                    Some(inner) => (inner, true),
                    None => (inner, false),
                };
                let (name, attrs) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
                return Some(Token::Open { name, attrs, empty });
            }
        }
    }
}

/// 标签的内容（`<` 之后、`>` 之前）与余下的文字；属性值里的 `>` 不算结尾。
fn split_tag(s: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (None, '>') => return Some((&s[..i], &s[i + 1..])),
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            _ => {}
        }
    }
    None
}

/// 标签里的属性：（名字，已还原实体的值）。碰到写坏的就到此为止。
fn attributes(attrs: &str) -> impl Iterator<Item = (&str, Cow<'_, str>)> {
    let mut rest = attrs;
    std::iter::from_fn(move || {
        let (name, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let body = &after[1..];
        let end = body.find(quote)?;
        rest = &body[end + 1..];
        Some((name.trim(), unescape(&body[..end])))
    })
}

/// 还原 XML 的五个预定义实体与 `&#…;`、`&#x…;` 字符引用；不认识的原样留着。
fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest
            .find(';')
            .filter(|&end| end <= 10)
            .and_then(|end| Some((end, entity(&rest[1..end])?)));
        match decoded {
            Some((end, c)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// `amp`、`#65`、`#x41` 这样的实体名所指的字符。
fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// 文件里声明的前缀 → 规范前缀。
#[derive(Default)]
struct Prefixes(Vec<(String, &'static str)>);

impl Prefixes {
    /// 属性 `xmlns:前缀="地址"`：地址是认识的就记下来（同一前缀后声明的算数）。
    fn declare(&mut self, attr: &str, uri: &str) {
        let Some(prefix) = attr.strip_prefix("xmlns:") else {
            return;
        };
        if let Some(&(_, canonical)) = NAMESPACES.iter().find(|(known, _)| *known == uri) {
            self.0.retain(|(p, _)| p != prefix);
            self.0.push((prefix.to_string(), canonical));
        }
    }

    /// `d:title`（`d` 绑在 Dublin Core 的地址上）→ `dc:title`；没声明过的前缀原样保留，
    /// 所以漏写 `xmlns` 的残缺片段里标准的前缀照样认得。
    fn canonical(&self, name: &str) -> String {
        name.split_once(':')
            .and_then(|(prefix, local)| {
                let (_, canonical) = self.0.iter().find(|(p, _)| p == prefix)?;
                Some(format!("{canonical}:{local}"))
            })
            .unwrap_or_else(|| name.to_string())
    }
}

/// 列表里的一项（或者一个单值），带着 `xml:lang`。
struct Item {
    lang: String,
    text: String,
}

/// 正在读的属性元素（`rdf:Description` 的直接子元素）。
struct Prop {
    key: String,
    /// 它在元素栈里的深度（自己算在内）。
    depth: usize,
    /// 直接写在元素里的文字（单值的写法）。
    text: String,
    /// `rdf:Alt`、`rdf:Seq`、`rdf:Bag` 里的 `rdf:li`。
    items: Vec<Item>,
    /// 正在读的那个 `rdf:li`。
    li: Option<Item>,
}

#[derive(Default)]
struct Reader {
    prefixes: Prefixes,
    /// 已打开的元素（规范名）。
    stack: Vec<String>,
    /// 当前这份 `rdf:Description` 的深度。
    description: Option<usize>,
    prop: Option<Prop>,
    out: Descriptive,
    /// 拍摄时间有好几个来源：（优先级，值），取优先级最高的。
    taken: Option<(u8, String)>,
    /// 嵌套太深，后面的不读了。
    done: bool,
}

impl Reader {
    fn open(&mut self, name: &str, attrs: &str, empty: bool) {
        let attrs: Vec<(&str, Cow<str>)> = attributes(attrs).collect();
        for (key, value) in &attrs {
            self.prefixes.declare(key, value);
        }
        let name = self.prefixes.canonical(name);
        let depth = self.stack.len() + 1;
        if name == "rdf:Description" && self.stack.last().is_some_and(|p| p == "rdf:RDF") {
            // 简写：属性直接挂在 rdf:Description 上
            for (key, value) in &attrs {
                if !key.starts_with("xmlns") {
                    let key = self.prefixes.canonical(key);
                    self.apply(&key, vec![(String::new(), value.to_string())]);
                }
            }
            if !empty {
                self.description = Some(depth);
            }
        } else if self.description.is_some_and(|d| depth == d + 1) {
            self.prop = (!empty).then(|| Prop {
                key: name.clone(),
                depth,
                text: String::new(),
                items: Vec::new(),
                li: None,
            });
        } else if let Some(prop) = self.prop.as_mut() {
            if name == "rdf:li" && depth == prop.depth + 2 && !empty {
                let lang = attrs.iter().find(|(key, _)| *key == "xml:lang");
                prop.li = Some(Item {
                    lang: lang.map(|(_, v)| v.to_string()).unwrap_or_default(),
                    text: String::new(),
                });
            }
        }
        if !empty {
            if depth > MAX_DEPTH {
                self.done = true;
            }
            self.stack.push(name);
        }
    }

    fn text(&mut self, text: &str) {
        let depth = self.stack.len();
        let Some(prop) = self.prop.as_mut() else {
            return;
        };
        if depth == prop.depth + 2 {
            if let Some(li) = prop.li.as_mut() {
                li.text.push_str(text);
            }
        } else if depth == prop.depth {
            prop.text.push_str(text);
        }
    }

    fn close(&mut self) {
        let depth = self.stack.len();
        self.stack.pop();
        if let Some(prop) = self.prop.as_mut() {
            if depth == prop.depth + 2 {
                if let Some(li) = prop.li.take() {
                    if prop.items.len() < MAX_ITEMS {
                        prop.items.push(li);
                    }
                }
            }
        }
        if let Some(prop) = self.prop.take_if(|p| p.depth == depth) {
            let mut entries: Vec<(String, String)> = prop
                .items
                .into_iter()
                .map(|item| (item.lang, item.text))
                .collect();
            if entries.is_empty() {
                entries.push((String::new(), prop.text));
            }
            self.apply(&prop.key, entries);
        }
        if self.description == Some(depth) {
            self.description = None;
        }
    }

    /// 一个属性读完了：按名字放进对应的字段；`entries` 是（语言，文字），单值只有一项。
    fn apply(&mut self, key: &str, entries: Vec<(String, String)>) {
        // 多语言的取 x-default，没有就取第一项
        let pick = || {
            let chosen = entries.iter().find(|(lang, _)| lang == "x-default");
            chosen.or(entries.first()).and_then(|(_, text)| tidy(text))
        };
        let all = || {
            entries
                .iter()
                .filter_map(|(_, text)| tidy(text))
                .collect::<Vec<_>>()
        };
        let out = &mut self.out;
        let fill = |slot: &mut Option<String>, value: Option<String>| {
            if slot.is_none() {
                *slot = value;
            }
        };
        match key {
            "dc:title" => fill(&mut out.title, pick()),
            "photoshop:Headline" => fill(&mut out.headline, pick()),
            "dc:description" => fill(&mut out.description, pick()),
            "dc:rights" => fill(&mut out.rights, pick()),
            "dc:creator" if out.authors.is_empty() => out.authors = all(),
            "dc:subject" if out.keywords.is_empty() => out.keywords = all(),
            "xmp:Rating" if out.rating.is_none() => {
                out.rating = pick().and_then(|v| rating(v.parse().ok()?));
            }
            "xmp:Label" => fill(&mut out.label, pick()),
            "xmp:CreatorTool" => fill(&mut out.tool, pick()),
            "photoshop:Country" => fill(&mut out.country, pick()),
            "photoshop:State" => fill(&mut out.state, pick()),
            "photoshop:City" => fill(&mut out.city, pick()),
            "Iptc4xmpCore:Location" => fill(&mut out.place, pick()),
            "photoshop:Credit" => fill(&mut out.credit, pick()),
            "photoshop:Source" => fill(&mut out.source, pick()),
            "exif:DateTimeOriginal" => self.take_date(3, pick()),
            "photoshop:DateCreated" => self.take_date(2, pick()),
            "xmp:CreateDate" => self.take_date(1, pick()),
            _ => {}
        }
    }

    fn take_date(&mut self, rank: u8, value: Option<String>) {
        let Some(date) = value.as_deref().and_then(date) else {
            return;
        };
        if self.taken.as_ref().is_none_or(|(best, _)| rank > *best) {
            self.taken = Some((rank, date));
        }
    }

    fn finish(mut self) -> Descriptive {
        self.out.taken = self.taken.map(|(_, date)| date);
        self.out
    }
}

/// ISO 8601 的日期时间 → `2024-05-01 12:34:56`：`T` 换成空格，去掉小数秒，
/// 时区附在后面（`Z` 写成 UTC，`+08:00` 照写）；只有日期就只写日期；不像样的不要。
fn date(s: &str) -> Option<String> {
    let digits = |part: &str, n: usize| part.len() == n && part.bytes().all(|b| b.is_ascii_digit());
    let (whole_day, time) = match s.trim().split_once(['T', ' ']) {
        Some((whole_day, time)) => (whole_day, Some(time)),
        None => (s.trim(), None),
    };
    let mut parts = whole_day.split('-');
    let (year, month, dom) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !digits(year, 4) || !digits(month, 2) || !digits(dom, 2) {
        return None;
    }
    let whole_day = day(year, month, dom)?;
    let Some(time) = time else {
        return Some(whole_day);
    };
    // 时间与时区：`12:34:56.789+08:00`
    let zone_at = time.find(['Z', '+', '-']).unwrap_or(time.len());
    let (clock, zone) = time.split_at(zone_at);
    let clock = clock.split_once('.').map_or(clock, |(whole, _)| whole);
    let mut hms = clock.split(':');
    let (h, m) = (hms.next()?, hms.next()?);
    let s = hms.next().unwrap_or("00");
    let ok = digits(h, 2) && digits(m, 2) && digits(s, 2) && hms.next().is_none();
    let in_range = |v: &str, max: u8| v.parse::<u8>().is_ok_and(|v| v <= max);
    if !ok || !in_range(h, 23) || !in_range(m, 59) || !in_range(s, 60) {
        return None;
    }
    let zone = match zone.as_bytes() {
        [] => String::new(),
        [b'Z'] => " UTC".to_string(),
        [b'+' | b'-', a, b, b':', c, d] if [a, b, c, d].iter().all(|x| x.is_ascii_digit()) => {
            format!(" {zone}")
        }
        _ => return None,
    };
    Some(format!("{whole_day} {h}:{m}:{s}{zone}"))
}

/// 把位置信息从 XMP 包里原地抹掉：`exif:GPS` 一家的所有字段，以及 IPTC 一系的地点字段
/// （城市、省/州、国家、地点）。值的字节改写成空格，长度不变——XML 的结构原样，
/// 读的人看到空字段。前缀按规范的认（相机与 Adobe 的软件都这么写）；值藏在 RDF 列表
/// 之类的非常规写法里时认不全，是尽力而为（见 #39 的边界）。
pub fn strip_location(data: &mut [u8]) {
    /// `exif:GPS` 是一家子（GPSLatitude、GPSLongitude……），前缀匹配；其余照全名。
    const NEEDLES: &[&[u8]] = &[
        b"exif:GPS",
        b"photoshop:City",
        b"photoshop:State",
        b"photoshop:Country",
        b"Iptc4xmpCore:Location",
        b"Iptc4xmpCore:CountryCode",
    ];
    let mut at = 0;
    while at < data.len() {
        // 最近的一处匹配（几个名字互不为前缀，除了 GPS 与 GPSxxx——本就要一起认）
        let hit = NEEDLES
            .iter()
            .filter_map(|n| find(&data[at..], n).map(|rel| at + rel))
            .min();
        let Some(hit) = hit else {
            return;
        };
        // 闭合标签里的名字（</exif:GPSLatitude>）不是字段：跳过，免得把标签之间的
        // 空白甚至别的东西当值抹掉
        if hit > 0 && data[hit - 1] == b'/' {
            at = hit + 1;
            continue;
        }
        // 字段名余下的字母数字（GPSLongitude 的 ongitude 部分；全名命中的这里一般没有）。
        // 基部取命中的最长的针——`exif:GPS` 与全名同时命中时名字的全长才算对。
        let base = NEEDLES
            .iter()
            .filter(|n| data[hit..].starts_with(n))
            .map(|n| n.len())
            .max()
            .unwrap_or(1);
        let mut cur = hit + base;
        while data.get(cur).is_some_and(|&b| b.is_ascii_alphanumeric()) {
            cur += 1;
        }
        // 两种写法：属性 `名字="值"`，或元素 `<名字>值<`
        match data.get(cur) {
            Some(b'=') => {
                let q = cur + 1;
                let Some(&quote) = data.get(q) else {
                    return;
                };
                if quote != b'"' && quote != b'\'' {
                    at = q;
                    continue;
                }
                let Some(end) = data[q + 1..]
                    .iter()
                    .position(|&b| b == quote)
                    .map(|rel| q + 1 + rel)
                else {
                    return;
                };
                data[q + 1..end].fill(b' ');
                at = end;
            }
            Some(b'>') => {
                let start = cur + 1;
                let end = data[start..]
                    .iter()
                    .position(|&b| b == b'<')
                    .map(|rel| start + rel)
                    .unwrap_or(data.len());
                data[start..end].fill(b' ');
                at = end;
            }
            _ => {
                at = cur.max(hit + 1);
            }
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests;
