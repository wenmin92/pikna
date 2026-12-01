//! 够用的 TOML 子集：`[表]`、`[[表数组]]`、`键 = 值`；值可以是字符串（`"…"` 与 `'…'`）、
//! 整数、小数、布尔与数组。不支持内联表、日期时间、多行字符串与带点的键——配置用不上这些。
//!
//! 读到有问题的地方不会停：记一条带行号的 [`Problem`]，跳过这一行接着往下读，
//! 免得一处手滑让整份配置作废。

use crate::i18n::{tr, tr_fmt};
use std::ops::Range;

/// 配置里的一个值。
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Array(Vec<Value>),
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Array(_) => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Str(_) | Value::Int(_) | Value::Float(_) | Value::Array(_) => None,
        }
    }

    /// 整数或小数都当数字读（`interval = 3` 与 `interval = 2.5` 都行）。
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Int(n) => Some(*n as f64),
            Value::Float(x) => Some(*x),
            Value::Str(_) | Value::Bool(_) | Value::Array(_) => None,
        }
    }

    /// 报错时说明“这是个什么”。
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Str(_) => tr("字符串"),
            Value::Int(_) => tr("整数"),
            Value::Float(_) => tr("小数"),
            Value::Bool(_) => tr("布尔值"),
            Value::Array(_) => tr("数组"),
        }
    }

    /// 写回文本。
    pub fn render(&self) -> String {
        match self {
            Value::Str(s) => quote(s),
            Value::Int(n) => n.to_string(),
            Value::Float(x) => {
                let text = x.to_string();
                // 整数值的小数也要带小数点，读回来才还是小数
                if text.contains(['.', 'e', 'E']) {
                    text
                } else {
                    format!("{text}.0")
                }
            }
            Value::Bool(b) => b.to_string(),
            Value::Array(items) => {
                let items: Vec<String> = items.iter().map(Value::render).collect();
                format!("[{}]", items.join(", "))
            }
        }
    }
}

/// 带引号与转义的字符串字面量。
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 一行 `键 = 值`。
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub value: Value,
    pub line: usize,
    /// 整条语句（`键 = 值`，不含行尾的注释）在文本里的字节范围；改写配置文件时用它定位
    /// （字节位置从去掉开头 BOM 之后的文本算起，见 [`parse`]）。
    pub span: Range<usize>,
    /// 其中值的那一段。
    pub value_span: Range<usize>,
}

/// 一个 `[表]`（或 `[[表数组]]` 的一项）；表头之前的内容属于名字为空的根表。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub name: String,
    /// 来自 `[[…]]`：同名的表可以出现很多次。
    pub repeated: bool,
    /// 表头所在行（根表是 0）。
    pub line: usize,
    /// 表头（`[名字]` 或 `[[名字]]`）在文本里的字节范围；根表没有表头，是空范围。
    pub header: Range<usize>,
    pub entries: Vec<Entry>,
}

impl Table {
    /// 某个键的条目；写了好几次的取最后一次。
    pub fn get(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().rev().find(|e| e.key == key)
    }
}

/// 读的时候遇到的一处问题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub what: String,
}

/// 读出来的整份文档。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    /// 第 0 个是根表，其余按在文件里出现的先后排。
    pub tables: Vec<Table>,
    pub problems: Vec<Problem>,
}

impl Doc {
    pub fn root(&self) -> &Table {
        &self.tables[0]
    }

    /// 第一个叫这个名字的普通表 `[name]`。
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| !t.repeated && t.name == name)
    }
}

/// 数组套数组最多这么深：防的是恶意或损坏的文件把栈吃光。
const MAX_DEPTH: usize = 16;

/// 读一份文本。
pub fn parse(text: &str) -> Doc {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut parser = Parser {
        src: text,
        pos: 0,
        line: 1,
    };
    let mut doc = Doc {
        tables: vec![Table::default()],
        problems: Vec::new(),
    };
    loop {
        parser.skip_blank();
        let Some(c) = parser.peek() else { break };
        let line = parser.line;
        let result = if c == '[' {
            parser.header(&mut doc)
        } else {
            parser.pair(&mut doc)
        };
        if let Err(what) = result {
            doc.problems.push(Problem { line, what });
            parser.skip_line();
        }
    }
    doc
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.bump();
        }
        found
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let start = self.pos;
        while self.peek().is_some_and(&keep) {
            self.bump();
        }
        &self.src[start..self.pos]
    }

    fn skip_inline_space(&mut self) {
        self.take_while(|c| matches!(c, ' ' | '\t' | '\r'));
    }

    fn skip_to_eol(&mut self) {
        self.take_while(|c| c != '\n');
    }

    /// 出了错就丢掉这一行的剩余部分。
    fn skip_line(&mut self) {
        self.skip_to_eol();
        self.bump();
    }

    /// 跳过空白（含换行）与注释。
    fn skip_blank(&mut self) {
        loop {
            self.take_while(char::is_whitespace);
            if self.peek() == Some('#') {
                self.skip_to_eol();
            } else {
                break;
            }
        }
    }

    /// 一条语句之后只许有空白与注释，直到行尾。
    fn end_of_statement(&mut self) -> Result<(), String> {
        self.skip_inline_space();
        match self.peek() {
            None | Some('\n') => Ok(()),
            Some('#') => {
                self.skip_to_eol();
                Ok(())
            }
            Some(_) => Err(tr_fmt!("行尾多出了“{}”", self.junk())),
        }
    }

    /// 当前位置起的一小段文字，报错时指给用户看。
    fn junk(&self) -> String {
        let text: String = self
            .rest()
            .chars()
            .take_while(|c| *c != '\n')
            .take(12)
            .collect();
        text.trim_end().to_string()
    }

    fn header(&mut self, doc: &mut Doc) -> Result<(), String> {
        let line = self.line;
        let start = self.pos;
        self.bump();
        let repeated = self.eat('[');
        self.skip_inline_space();
        let name = self.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        let name = name.to_string();
        self.skip_inline_space();
        let closed = self.eat(']') && (!repeated || self.eat(']'));
        if name.is_empty() || !closed {
            return Err(tr("表头应写成 [名字] 或 [[名字]]").into());
        }
        let header = start..self.pos;
        self.end_of_statement()?;
        if !repeated && doc.table(&name).is_some() {
            doc.problems.push(Problem {
                line,
                what: tr_fmt!("[{name}] 写了不止一次，后面的这一份会被忽略", name = name),
            });
        }
        doc.tables.push(Table {
            name,
            repeated,
            line,
            header,
            entries: Vec::new(),
        });
        Ok(())
    }

    fn pair(&mut self, doc: &mut Doc) -> Result<(), String> {
        let line = self.line;
        let start = self.pos;
        let key = self.key()?;
        self.skip_inline_space();
        if !self.eat('=') {
            return Err(tr_fmt!("“{key}”后面应该是 =", key = key));
        }
        self.skip_inline_space();
        let value_start = self.pos;
        let value = self.value(0)?;
        let end = self.pos;
        self.end_of_statement()?;
        let table = doc.tables.last_mut().expect("根表一直都在");
        if table.entries.iter().any(|e| e.key == key) {
            doc.problems.push(Problem {
                line,
                what: tr_fmt!("“{key}”写了不止一次，以最后一次为准", key = key),
            });
        }
        table.entries.push(Entry {
            key,
            value,
            line,
            span: start..end,
            value_span: value_start..end,
        });
        Ok(())
    }

    fn key(&mut self) -> Result<String, String> {
        match self.peek() {
            Some('"') => self.basic_string(),
            Some('\'') => self.literal_string(),
            _ => {
                let key = self.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
                if key.is_empty() {
                    Err(tr_fmt!("看不懂“{}”", self.junk()))
                } else {
                    Ok(key.to_string())
                }
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        match self.peek() {
            Some('"') => self.basic_string().map(Value::Str),
            Some('\'') => self.literal_string().map(Value::Str),
            Some('[') if depth >= MAX_DEPTH => Err(tr("数组套得太深").into()),
            Some('[') => self.array(depth + 1),
            Some('{') => Err(tr("不支持 { } 这种内联表").into()),
            Some(c) if c.is_ascii_digit() || matches!(c, '+' | '-') => self.number(),
            Some(c) if c.is_alphabetic() => {
                let word = self.take_while(char::is_alphanumeric);
                match word {
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    _ => Err(tr_fmt!("看不懂“{word}”（文字要加引号）", word = word)),
                }
            }
            _ => Err(tr("等号后面缺少值").into()),
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let text =
            self.take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-' | '.'));
        let bad = || tr_fmt!("“{text}”不是有效的数字", text = text);
        let clean: String = text.chars().filter(|c| *c != '_').collect();
        let (negative, digits) = match clean.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, clean.strip_prefix('+').unwrap_or(&clean)),
        };
        if let Some(hex) = digits.strip_prefix("0x") {
            let n = i64::from_str_radix(hex, 16).map_err(|_| bad())?;
            return Ok(Value::Int(if negative { -n } else { n }));
        }
        if digits.contains(['.', 'e', 'E']) {
            return clean
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .map(Value::Float)
                .ok_or_else(bad);
        }
        clean.parse::<i64>().map(Value::Int).map_err(|_| bad())
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_blank();
            match self.peek() {
                None => return Err(tr("数组没有结束的 ]").into()),
                Some(']') => {
                    self.bump();
                    break;
                }
                Some(_) => {}
            }
            items.push(self.value(depth)?);
            self.skip_blank();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {}
                None => return Err(tr("数组没有结束的 ]").into()),
                Some(c) => return Err(tr_fmt!("数组里多出了“{c}”，元素之间要用逗号隔开", c = c)),
            }
        }
        Ok(Value::Array(items))
    }

    /// `"…"`：支持转义。
    fn basic_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out = String::new();
        loop {
            // 出错时不能把换行吞掉，否则恢复时会连下一行一起跳过
            match self.peek() {
                None | Some('\n') => return Err(tr("字符串缺少结尾的引号").into()),
                Some('"') => {
                    self.bump();
                    break;
                }
                Some('\\') => {
                    self.bump();
                    out.push(self.escape()?);
                }
                Some(c) => {
                    self.bump();
                    out.push(c);
                }
            }
        }
        self.reject_multiline(&out, '"')?;
        Ok(out)
    }

    /// `'…'`：原样，不转义（Windows 路径用它省事）。
    fn literal_string(&mut self) -> Result<String, String> {
        self.bump();
        let start = self.pos;
        let text = loop {
            match self.peek() {
                None | Some('\n') => return Err(tr("字符串缺少结尾的引号").into()),
                Some('\'') => break self.src[start..self.pos].to_string(),
                Some(_) => {
                    self.bump();
                }
            }
        };
        self.bump();
        self.reject_multiline(&text, '\'')?;
        Ok(text)
    }

    /// 空串后面又跟着一个引号，那是 `"""` 开头的多行字符串。
    fn reject_multiline(&self, text: &str, quote: char) -> Result<(), String> {
        if text.is_empty() && self.peek() == Some(quote) {
            Err(tr("不支持多行字符串").into())
        } else {
            Ok(())
        }
    }

    /// 反斜杠之后（反斜杠已经读过了）。
    fn escape(&mut self) -> Result<char, String> {
        let Some(c) = self.peek().filter(|c| *c != '\n') else {
            return Err(tr("字符串缺少结尾的引号").into());
        };
        self.bump();
        match c {
            'n' => Ok('\n'),
            't' => Ok('\t'),
            'r' => Ok('\r'),
            'b' => Ok('\u{8}'),
            'f' => Ok('\u{c}'),
            '"' => Ok('"'),
            '\\' => Ok('\\'),
            'u' => self.unicode(4),
            'U' => self.unicode(8),
            other => Err(tr_fmt!("不认识的转义 \\{other}（Windows 路径请用单引号 '…' 括起来，或把每个反斜杠写成 \\\\）", other = other)),
        }
    }

    fn unicode(&mut self, digits: usize) -> Result<char, String> {
        let mut code = 0u32;
        for _ in 0..digits {
            let Some(d) = self.peek().and_then(|c| c.to_digit(16)) else {
                return Err(tr("\\u 后面应是十六进制数字").into());
            };
            self.bump();
            code = code * 16 + d;
        }
        char::from_u32(code).ok_or_else(|| tr("\\u 的数值不是有效的字符").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry<'a>(doc: &'a Doc, table: &str, key: &str) -> &'a Value {
        &doc.table(table)
            .unwrap_or_else(|| panic!("没有 [{table}]"))
            .get(key)
            .unwrap_or_else(|| panic!("[{table}] 里没有 {key}"))
            .value
    }

    #[test]
    fn reads_every_kind_of_value() {
        let doc = parse(
            r#"
            s = "你好\t\"世界\"\\"
            lit = 'C:\Program Files\x.exe'
            n = 42
            neg = -7
            big = 1_000_000
            hex = 0xFF
            f = 2.5
            e = 1e3
            yes = true
            no = false
            list = ["a", 'b', 3]
            "#,
        );
        assert_eq!(doc.problems, vec![]);
        let root = doc.root();
        let get = |k: &str| root.get(k).unwrap().value.clone();
        assert_eq!(get("s"), Value::Str("你好\t\"世界\"\\".into()));
        assert_eq!(get("lit"), Value::Str(r"C:\Program Files\x.exe".into()));
        assert_eq!(get("n"), Value::Int(42));
        assert_eq!(get("neg"), Value::Int(-7));
        assert_eq!(get("big"), Value::Int(1_000_000));
        assert_eq!(get("hex"), Value::Int(255));
        assert_eq!(get("f"), Value::Float(2.5));
        assert_eq!(get("e"), Value::Float(1000.0));
        assert_eq!(get("yes"), Value::Bool(true));
        assert_eq!(get("no"), Value::Bool(false));
        assert_eq!(
            get("list"),
            Value::Array(vec![
                Value::Str("a".into()),
                Value::Str("b".into()),
                Value::Int(3)
            ])
        );
    }

    #[test]
    fn tables_and_repeated_tables_keep_their_order() {
        let doc = parse(
            "top = 1\n[view]\ninfo = true\n[[tool]]\nname = \"a\"\n[[tool]]\nname = \"b\"\n[keys]\n\"Q\" = \"exit\"\n",
        );
        assert_eq!(doc.problems, vec![]);
        assert_eq!(doc.root().get("top").unwrap().value, Value::Int(1));
        assert_eq!(entry(&doc, "view", "info"), &Value::Bool(true));
        assert_eq!(entry(&doc, "keys", "Q"), &Value::Str("exit".into()));
        let names: Vec<&str> = doc
            .tables
            .iter()
            .filter(|t| t.repeated && t.name == "tool")
            .map(|t| t.get("name").unwrap().value.as_str().unwrap())
            .collect();
        assert_eq!(names, ["a", "b"]);
        // 数组表不算普通表
        assert!(doc.table("tool").is_none());
    }

    #[test]
    fn comments_blank_lines_crlf_and_a_bom_are_fine() {
        let doc = parse("\u{feff}# 开头\r\n\r\nkey = \"v\" # 行尾注释\r\n  # 缩进的注释\r\n[t] # 表后的注释\r\nk = 1\r\n");
        assert_eq!(doc.problems, vec![]);
        assert_eq!(doc.root().get("key").unwrap().value, Value::Str("v".into()));
        assert_eq!(entry(&doc, "t", "k"), &Value::Int(1));
        // 字符串里的 # 不是注释
        let doc = parse("k = \"a # b\"\n");
        assert_eq!(
            doc.root().get("k").unwrap().value,
            Value::Str("a # b".into())
        );
    }

    #[test]
    fn arrays_may_span_lines_nest_and_end_with_a_comma() {
        let doc = parse("a = [\n  \"x\", # 第一个\n  \"y\",\n]\nb = [[1, 2], []]\n");
        assert_eq!(doc.problems, vec![]);
        assert_eq!(
            doc.root().get("a").unwrap().value,
            Value::Array(vec![Value::Str("x".into()), Value::Str("y".into())])
        );
        assert_eq!(
            doc.root().get("b").unwrap().value,
            Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![])
            ])
        );
    }

    #[test]
    fn quoted_keys_may_contain_anything() {
        let doc = parse(
            "[keys]\n\"Ctrl+Shift+Z\" = \"redo\"\n'mouse:left-double' = \"exit\"\n\"Q\" = \"\"\n",
        );
        assert_eq!(doc.problems, vec![]);
        assert_eq!(
            entry(&doc, "keys", "Ctrl+Shift+Z"),
            &Value::Str("redo".into())
        );
        assert_eq!(
            entry(&doc, "keys", "mouse:left-double"),
            &Value::Str("exit".into())
        );
        // 空串（取消绑定）是合法的，不会被当成多行字符串
        assert_eq!(entry(&doc, "keys", "Q"), &Value::Str(String::new()));
    }

    #[test]
    fn a_bad_line_is_reported_with_its_line_number_and_the_rest_still_loads() {
        let doc = parse("a = 1\nb = \nc = oops\nd = \"open\ne = 5\nf 7\n[bad\ng = 9\n");
        let lines: Vec<usize> = doc.problems.iter().map(|p| p.line).collect();
        assert_eq!(lines, [2, 3, 4, 6, 7], "{:?}", doc.problems);
        let root = doc.root();
        assert_eq!(root.get("a").unwrap().value, Value::Int(1));
        assert_eq!(root.get("e").unwrap().value, Value::Int(5));
        // 表头坏了，后面的内容仍然读，只是没有归到新表里
        assert_eq!(root.get("g").unwrap().value, Value::Int(9));
    }

    #[test]
    fn problems_say_what_is_wrong() {
        let what = |text: &str| {
            parse(text)
                .problems
                .first()
                .map(|p| p.what.clone())
                .unwrap_or_default()
        };
        assert!(what("a = oops").contains("oops"));
        assert!(what("a = \"x").contains("引号"));
        assert!(what("a = 1 2").contains("行尾"));
        assert!(what("a = 99999999999999999999").contains("数字"));
        assert!(what("a = 1e999").contains("数字"));
        assert!(what("a = {x = 1}").contains("内联表"));
        assert!(what("a = \"\"\"x\"\"\"").contains("多行"));
        assert!(what("a = ''' x '''").contains("多行"));
        assert!(what("a = [1 2]").contains("逗号"));
        assert!(what("a = [1, 2").contains("]"));
        assert!(what("= 3").contains("看不懂"));
        assert!(what("[]").contains("表头"));
        assert!(what("[[a]").contains("表头"));
        // Windows 路径写在双引号里是最常见的错误，要点明怎么改
        let e = what(r#"run = "C:\Program Files\x.exe""#);
        assert!(e.contains("转义") && e.contains("单引号"), "{e}");
    }

    #[test]
    fn repeating_a_key_or_a_table_is_reported_and_the_last_value_wins() {
        let doc = parse("a = 1\na = 2\n[t]\n[t]\n");
        assert_eq!(doc.root().get("a").unwrap().value, Value::Int(2));
        assert_eq!(doc.problems.len(), 2, "{:?}", doc.problems);
        assert_eq!(doc.problems[0].line, 2);
        assert_eq!(doc.problems[1].line, 4);
    }

    #[test]
    fn unicode_escapes_work_and_bad_ones_are_rejected() {
        let doc = parse(r#"a = "\u4F60\U0001F600""#);
        assert_eq!(
            doc.root().get("a").unwrap().value,
            Value::Str("你😀".into())
        );
        assert!(!parse(r#"a = "\u12""#).problems.is_empty());
        assert!(!parse(r#"a = "\uD800""#).problems.is_empty());
        assert!(!parse(r#"a = "\U00110000""#).problems.is_empty());
    }

    #[test]
    fn deeply_nested_arrays_are_refused_instead_of_overflowing_the_stack() {
        let text = format!("a = {}{}\n", "[".repeat(5000), "]".repeat(5000));
        let doc = parse(&text);
        assert_eq!(doc.problems.len(), 1);
        assert!(doc.problems[0].what.contains("太深"));
    }

    #[test]
    fn rendering_reads_back_as_the_same_value() {
        let values = [
            Value::Str("带\"引号\"和\\反斜杠\n还有换行\t与制表\u{1}".into()),
            Value::Str(String::new()),
            Value::Int(-3),
            Value::Float(1.0),
            Value::Float(0.25),
            Value::Bool(true),
            Value::Array(vec![
                Value::Int(1),
                Value::Str("x".into()),
                Value::Array(vec![]),
            ]),
        ];
        for v in values {
            let doc = parse(&format!("k = {}\n", v.render()));
            assert_eq!(doc.problems, vec![], "{}", v.render());
            assert_eq!(doc.root().get("k").unwrap().value, v);
        }
    }

    #[test]
    fn accessors_only_answer_for_their_own_kind() {
        assert_eq!(Value::Str("a".into()).as_str(), Some("a"));
        assert_eq!(Value::Int(1).as_str(), None);
        assert_eq!(Value::Bool(true).as_bool(), Some(true));
        assert_eq!(Value::Int(1).as_bool(), None);
    }

    #[test]
    fn empty_and_garbage_input_never_panics() {
        assert_eq!(parse("").tables.len(), 1);
        for text in [
            "[", "[[", "\"", "'", "=", "a", "a =", "a = [", "a = \"\\", "\u{0}", "a = 0x", "a = -",
            "\\",
        ] {
            let _ = parse(text);
        }
    }
}
