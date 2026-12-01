//! 改配置文件的文本：只动要改的那几行，注释、排版和不认识的内容原样留着。
//!
//! 程序不整份重写 `config.toml`（那会冲掉用户的注释）；设置窗口与 `pikna config set` 都走这里，
//! 一次改一个设置：
//! 1. 文件里已经有生效的一行，就只换掉它的值（行尾的注释留着）；
//! 2. 没有，但有被注释掉的示例行（模板里每个设置都是这样列出来的），就去掉 `#` 让它生效，再换值；
//! 3. 都没有，才在它该在的表里新写一行（表也没有就在文件末尾新开一个）。
//!
//! 取消一个设置不是删行，而是把那一行注释掉：值还留在文件里，想要回来再设一次（走第 2 步）。
//! 整个外部工具（`[[tool]]`）是例外：不要了就是不要了，连同它的各个键一起删掉。
//!
//! 文件开头的 BOM 与换行的写法（`\n` 还是 `\r\n`）都原样保留。

use std::ops::Range;

use super::toml::{self, Doc, Value};
use crate::i18n::tr_fmt;

/// 设置所在的地方。
#[derive(Clone, Copy, Debug)]
pub enum Place<'a> {
    /// `[名字]` 这张表；空串是根（第一个表头之前）。
    Table(&'a str),
    /// 表头在第几行的那个 `[[tool]]`。
    Tool(usize),
}

/// 要改的是哪个键。
pub struct At<'a> {
    pub place: Place<'a>,
    /// 新写一行时用的键名。
    pub key: &'a str,
    /// 新写一行时键名总用引号括起来（`[keys]` 里的触发带着 `+`、`:`，不括起来读不了）。
    pub quote_key: bool,
    /// 文件里已有的键名与要改的是不是同一个（`[keys]` 里 `ctrl+s` 与 `Ctrl+S` 是同一个触发）；
    /// `None` 是逐字相同才算。
    pub same: Option<&'a dyn Fn(&str) -> bool>,
}

impl At<'_> {
    fn is_same(&self, key: &str) -> bool {
        match self.same {
            Some(same) => same(key),
            None => key == self.key,
        }
    }

    /// 新写一行时键名的样子。
    fn key_text(&self) -> String {
        let bare = !self.key.is_empty()
            && self
                .key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        if bare && !self.quote_key {
            self.key.to_string()
        } else {
            toml::quote(self.key)
        }
    }
}

/// 开头的 BOM 与其余的文本（解析时的字节位置是从去掉 BOM 之后算的）。
fn split_bom(text: &str) -> (&str, &str) {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    }
}

/// 文件用的换行：出现过 `\r\n` 就都用它。
fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// `pos` 所在那一行的开头。
fn line_start(text: &str, pos: usize) -> usize {
    text[..pos].rfind('\n').map_or(0, |i| i + 1)
}

/// `pos` 所在那一行的末尾（换行符之后；最后一行没有换行就是文本末尾）。
fn line_end(text: &str, pos: usize) -> usize {
    text[pos..].find('\n').map_or(text.len(), |i| pos + i + 1)
}

/// 文本里从 `pos` 往前，上一行的开头；`pos` 必须是某一行的开头且不是文本的开头。
fn prev_line_start(text: &str, pos: usize) -> usize {
    line_start(text, pos - 1)
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// 写进文件里的字符串字面量：含反斜杠或双引号、又没有单引号和控制字符的，用单引号原样写
/// （Windows 路径里的反斜杠就不必成对写），其余用双引号。
fn str_literal(s: &str) -> String {
    let wants_literal = s.contains(['\\', '"']);
    let can_literal = !s.contains('\'') && !s.chars().any(char::is_control);
    if wants_literal && can_literal {
        format!("'{s}'")
    } else {
        toml::quote(s)
    }
}

/// 值写进文件里的样子。
fn render(value: &Value) -> String {
    match value {
        Value::Str(s) => str_literal(s),
        other => other.render(),
    }
}

/// `place` 对应的表在 `doc.tables` 里的位置。
fn find_table(doc: &Doc, place: Place) -> Option<usize> {
    match place {
        Place::Table("") => Some(0),
        // 同名的普通表只认第一个（和读配置时一样）
        Place::Table(name) => doc
            .tables
            .iter()
            .position(|t| !t.repeated && t.name == name),
        Place::Tool(line) => doc
            .tables
            .iter()
            .position(|t| t.repeated && t.name == "tool" && t.line == line),
    }
}

/// 第 `t` 张表的正文在文本里的范围：从表头那一行之后，到下一张表的表头那一行之前。
fn body_range(doc: &Doc, text: &str, t: usize) -> Range<usize> {
    let start = if t == 0 {
        0
    } else {
        line_end(text, doc.tables[t].header.end)
    };
    let end = doc
        .tables
        .get(t + 1)
        .map_or(text.len(), |next| line_start(text, next.header.start));
    start..end.max(start)
}

fn missing_tool(line: usize) -> String {
    tr_fmt!(
        "配置文件里第 {line} 行已经没有 [[tool]] 了（文件刚被改过？）",
        line = line
    )
}

/// 把 `at` 设成 `value`，返回改后的整份文本。
pub fn set(text: &str, at: &At, value: &Value) -> Result<String, String> {
    let (bom, body) = split_bom(text);
    let doc = toml::parse(body);
    let nl = newline(body);
    let new_value = render(value);
    let Some(t) = find_table(&doc, at.place) else {
        return match at.place {
            Place::Table(name) => Ok(format!(
                "{bom}{}",
                append_table(body, name, at, &new_value, nl)
            )),
            Place::Tool(line) => Err(missing_tool(line)),
        };
    };
    // 1. 已经有生效的一行：只换值（写了好几次的，最后一次才算数）
    if let Some(e) = doc.tables[t]
        .entries
        .iter()
        .rev()
        .find(|e| at.is_same(&e.key))
    {
        let r = e.value_span.clone();
        return Ok(format!(
            "{bom}{}{new_value}{}",
            &body[..r.start],
            &body[r.end..]
        ));
    }
    // 2. 被注释掉的示例行：去掉 # 让它生效
    let region = body_range(&doc, body, t);
    if let Some(done) = uncomment(body, region.clone(), at, &new_value) {
        return Ok(format!("{bom}{done}"));
    }
    // 3. 新写一行
    Ok(format!(
        "{bom}{}",
        insert(body, &doc, t, region, at, &new_value, nl)
    ))
}

/// 这一行是不是被注释掉的设置（`# 键 = 值 # 说明`）：去掉开头的 `#` 和空白之后当一条语句读，
/// 读得出来、只有这一条、没有问题才算（说明文字、被注释掉的表头都读不成这样）。
/// 返回读出的那一条，以及去掉 `#` 之后剩下的文本（条目里的位置是相对它的）。
fn as_example(line: &str) -> Option<(toml::Entry, &str)> {
    let rest = line
        .trim_start()
        .strip_prefix('#')?
        .trim_start_matches([' ', '\t']);
    let doc = toml::parse(rest);
    let ([root], true) = (doc.tables.as_slice(), doc.problems.is_empty()) else {
        return None;
    };
    let [entry] = root.entries.as_slice() else {
        return None;
    };
    Some((entry.clone(), rest))
}

/// 在 `region` 里找一行形如 `# 键 = 值 # 说明` 的示例：键对得上就去掉开头的 `# `，值换成 `new_value`，
/// 行尾的说明留着。
fn uncomment(text: &str, region: Range<usize>, at: &At, new_value: &str) -> Option<String> {
    let mut pos = region.start;
    while pos < region.end {
        let end = line_end(text, pos).min(region.end);
        let line = &text[pos..end];
        if let Some((e, rest)) = as_example(line).filter(|(e, _)| at.is_same(&e.key)) {
            let indent = &line[..line.len() - line.trim_start().len()];
            return Some(format!(
                "{}{indent}{}{new_value}{}{}",
                &text[..pos],
                &rest[..e.value_span.start],
                &rest[e.value_span.end..],
                &text[end..],
            ));
        }
        pos = end;
    }
    None
}

/// 第 `t` 张表里新写一行：接在它最后一个键的后面；一个键也没有的表，就在表头下面；
/// 没有表头的根表，放在第一张表的表头之前（表头上方紧挨着的注释是说它的，留在它那边）。
fn insert(
    text: &str,
    doc: &Doc,
    t: usize,
    region: Range<usize>,
    at: &At,
    new_value: &str,
    nl: &str,
) -> String {
    let line = format!("{} = {new_value}{nl}", at.key_text());
    let (pos, gap_after) = if let Some(last) = doc.tables[t].entries.last() {
        (line_end(text, last.span.end), false)
    } else if t > 0 {
        (region.start, false)
    } else if let Some(first) = doc.tables.get(1) {
        (attached_start(text, first.header.start), true)
    } else {
        (text.len(), false)
    };
    let mut out = String::with_capacity(text.len() + line.len() + 4);
    out.push_str(&text[..pos]);
    // 上一行没有换行就补上
    if pos > 0 && !text[..pos].ends_with('\n') {
        out.push_str(nl);
    }
    out.push_str(&line);
    // 放在第一张表之前时，和后面的内容隔一个空行
    if gap_after && !text[pos..].starts_with(['\n', '\r']) {
        out.push_str(nl);
    }
    out.push_str(&text[pos..]);
    out
}

/// 表头所在行往上，紧挨着它的注释行（中间没有空行）一起算，返回最上面那一行的开头。
fn attached_start(text: &str, header_start: usize) -> usize {
    let mut start = line_start(text, header_start);
    while start > 0 {
        let prev = prev_line_start(text, start);
        if text[prev..start].trim_start().starts_with('#') {
            start = prev;
        } else {
            break;
        }
    }
    start
}

/// 文件里还没有这张表：在末尾新开一个，和前面的内容隔一个空行。
fn append_table(text: &str, name: &str, at: &At, new_value: &str, nl: &str) -> String {
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    if !out.is_empty() && !ends_with_blank_line(&out) {
        out.push_str(nl);
    }
    out.push_str(&format!("[{name}]{nl}{} = {new_value}{nl}", at.key_text()));
    out
}

fn ends_with_blank_line(text: &str) -> bool {
    text.ends_with("\n\n") || text.ends_with("\n\r\n")
}

/// 取消 `at`：生效的那几行（同一个键写了好几行也一并）整行注释掉。本来就没有就原样返回。
pub fn unset(text: &str, at: &At) -> Result<String, String> {
    let (bom, body) = split_bom(text);
    let doc = toml::parse(body);
    let Some(t) = find_table(&doc, at.place) else {
        return match at.place {
            Place::Table(_) => Ok(text.to_string()),
            Place::Tool(line) => Err(missing_tool(line)),
        };
    };
    // 每条语句占的每一行，在缩进之后加上 `# `
    let mut marks: Vec<usize> = Vec::new();
    for e in doc.tables[t].entries.iter().filter(|e| at.is_same(&e.key)) {
        let last = line_start(body, e.span.end - 1);
        let mut pos = line_start(body, e.span.start);
        loop {
            let rest = &body[pos..];
            marks.push(pos + rest.len() - rest.trim_start_matches([' ', '\t']).len());
            if pos >= last {
                break;
            }
            pos = line_end(body, pos);
        }
    }
    marks.sort_unstable();
    marks.dedup();
    let mut out = body.to_string();
    for offset in marks.into_iter().rev() {
        out.insert_str(offset, "# ");
    }
    Ok(format!("{bom}{out}"))
}

/// 删掉表头在第 `line` 行的那个 `[[tool]]`，连同它的各个键；它后面隔开的一个空行也一并去掉。
pub fn remove_tool(text: &str, line: usize) -> Result<String, String> {
    let (bom, body) = split_bom(text);
    let doc = toml::parse(body);
    let t = find_table(&doc, Place::Tool(line)).ok_or_else(|| missing_tool(line))?;
    let table = &doc.tables[t];
    let mut start = line_start(body, table.header.start);
    let mut end = match table.entries.last() {
        Some(last) => line_end(body, last.span.end),
        None => line_end(body, table.header.end),
    };
    // 最后一个生效的键后面紧跟着的、被注释掉的 name、run、key（取消它们留下的），也是这个工具的
    while end < body.len() {
        let next = line_end(body, end);
        let ours = as_example(&body[end..next])
            .is_some_and(|(e, _)| matches!(e.key.as_str(), "name" | "run" | "key"));
        if !ours {
            break;
        }
        end = next;
    }
    let after = line_end(body, end);
    if end < body.len() && is_blank(&body[end..after]) {
        end = after;
    } else if end >= body.len() && start > 0 {
        // 它是文件里最后的内容：前面隔着的空行也不必留着
        let prev = prev_line_start(body, start);
        if is_blank(&body[prev..start]) {
            start = prev;
        }
    }
    Ok(format!("{bom}{}{}", &body[..start], &body[end..]))
}

/// 新添一个 `[[tool]]`：接在最后一个 `[[tool]]` 的后面，一个也没有就放在文件末尾。
pub fn append_tool(text: &str, fields: &[(&str, &Value)]) -> String {
    let (bom, body) = split_bom(text);
    let doc = toml::parse(body);
    let nl = newline(body);
    let mut block = format!("[[tool]]{nl}");
    for (key, value) in fields {
        block.push_str(&format!("{key} = {}{nl}", render(value)));
    }
    let last = doc
        .tables
        .iter()
        .rev()
        .find(|t| t.repeated && t.name == "tool");
    let pos = match last {
        Some(t) => match t.entries.last() {
            Some(e) => line_end(body, e.span.end),
            None => line_end(body, t.header.end),
        },
        None => body.len(),
    };
    let mut out = String::with_capacity(body.len() + block.len() + 4);
    out.push_str(bom);
    out.push_str(&body[..pos]);
    if pos > 0 && !body[..pos].ends_with('\n') {
        out.push_str(nl);
    }
    if pos > 0 && !ends_with_blank_line(&body[..pos]) {
        out.push_str(nl);
    }
    out.push_str(&block);
    // 后面还有内容时（别的表），和它隔一个空行
    if pos < body.len() && !body[pos..].starts_with(['\n', '\r']) {
        out.push_str(nl);
    }
    out.push_str(&body[pos..]);
    out
}

#[cfg(test)]
mod tests;
