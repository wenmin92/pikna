//! 配置文件（`config.toml`）与状态文件（`state.toml`）的模糊测试。
//!
//! 这两份文件是用户手写、手改的：什么样的文本都可能出现（半截的引号、错位的括号、混着换行符、
//! 不认识的字符），程序读它们、改它们（设置窗口与 `pikna config set` 只动要改的那几行，靠的是
//! 解析时记下的字节位置去切文本）时，不能 panic、不能卡住、不能把文件改坏。
//!
//! 检查（见 [`check`]）对每份变异过的文本做五件事：
//! 1. 读：解析不 panic；记下的行号与字节位置都落在字符边界上、对得上文本；
//! 2. 按键表与外部工具的命令行照这份配置建出来、展开，不 panic；
//! 3. 状态文件的读法与写法互为逆运算（读出来的状态写成文本再读回来，一模一样）；
//! 4. 设置的各种改法（固定的一批，加上照着这份文本里现有的键现编的）全都走一遍：
//!    原文本没毛病时，改法本身不能说“改完读不回来”；改成功的再改一次，文本不再变；
//! 5. 另外拿几个怪名字、怪值试改法的把关。
//!
//! 文本格式再带一份词典（[`WORDS`]）：引号、方括号、转义、多字节字符之类插进去，比随机改字节
//! 更容易走到解析器的边角。

use std::path::Path;
use std::sync::OnceLock;

use super::setting::{self, Op};
use super::state::State;
use super::toml::{self, Doc, Value};
use super::Config;
use crate::external;
use crate::fuzz::{self, Sample};
use crate::keymap::{self, Keymap};

/// 文本格式里有分量的片段。
pub(crate) const WORDS: &[&[u8]] = &[
    b"\"",
    b"'",
    b"\"\"\"",
    b"'''",
    b"[",
    b"]",
    b"[[",
    b"]]",
    b"=",
    b" = ",
    b"\\",
    b"\\u",
    b"\\u00e9",
    b"\\U0001F600",
    b"\\n",
    b"\\\"",
    b"#",
    b"{",
    b"}",
    b",",
    b".",
    b"\n",
    b"\r\n",
    b"\r",
    b"\t",
    b"+",
    b"-",
    b"%",
    b"%f",
    b"1e999",
    b"9223372036854775808",
    b"-9223372036854775809",
    b"0x",
    b"inf",
    b"nan",
    b"true",
    b"false",
    "é".as_bytes(),
    "中".as_bytes(),
    "😀".as_bytes(),
    "\u{2028}".as_bytes(),
    b"\xEF\xBB\xBF",
    b"\xC3",
    b"\0",
    b"\x1b",
    b"[view]",
    b"[slideshow]",
    b"[keys]",
    b"[[tool]]",
    b"name = ",
    b"run = ",
    b"key = ",
];

fn text_sample(name: &str, text: &str) -> Sample {
    Sample::new(name, text.as_bytes().to_vec())
}

/// 带外部工具的配置：中文名、Windows 路径、引号与占位符。
const TOOLS: &str = "\
# 外部工具
[[tool]]
name = \"用 GIMP 打开\"
run = 'C:\\Program Files\\GIMP 2\\bin\\gimp-2.10.exe \"%f\"'
key = \"Ctrl+G\"

[[tool]]
name = \"Say \\\"hi\\\"\"
run = \"notepad %f %% %d %n %b\"   # 行尾的注释

[[tool]]
name = '单引号 名字'
run = \"echo\"
";

/// 各种写法的值：字符串（四种引号与转义）、数字、布尔、数组、内联表、日期。
const LITERALS: &str = "\
single_instance = true
title = \"a\\tb\\\\c\\\"d\\u00e9\\U0001F600\"
lit = 'C:\\no\\escapes'
n1 = 1_000
n2 = 0x10
n3 = -5
f1 = 1e3
f2 = inf
f3 = nan
b = false
arr = [1, 2, [3, [4]], \"x\", ]
multi = \"\"\"
line1
line2\"\"\"
raw = '''
原样
'''
date = 1979-05-27T07:32:00Z
inline = { a = 1, b = \"x\" }
\"quoted key\" = 3
[ spaced . name ]
y = 2
[a.b.c]
x = 1
[view]
background = \"#1b1b1b\"
[slideshow]
interval = 2.5
loop = false
[keys]
\"Ctrl+S\" = \"save\"
\"mouse:left-double\" = \"fit\"
\"wheel:up\" = \"\"
\"Ctrl++\" = \"zoom-in\"
";

/// 状态文件里常见的内容，取值和默认的不一样。
const STATE: &str = "\
info = true
sort = \"modified\"
sort_reverse = true

[convert]
format = \"webp\"
quality = 77
sampling = \"444\"
progressive = true
max_kb = 512
colors = 64
dither = false
png_level = \"best\"
shrink = true
limit = 1024
keep_metadata = false
to_folder = true
folder = 'D:\\照片\\导出'

[export]
quality = 60
keep_metadata = true
preview = false
lossless = false
colors = 16
";

fn seeds() -> Vec<Sample> {
    let template = keymap::template();
    let edited = setting::apply(
        &template,
        &[
            Op::set("single_instance", "true"),
            Op::set("view.background", "#102030"),
            Op::set("slideshow.interval", "7.5"),
            Op::set("keys.Ctrl+G", "fit"),
            Op::set("tool.1.run", "mspaint.exe \"%f\""),
            Op::set("tool.1.name", "画图"),
            Op::set("tool.1.key", "Ctrl+E"),
        ],
    )
    .expect("模板应能照这些改法改");
    vec![
        text_sample("config:template", &template),
        text_sample("config:template-crlf", &template.replace('\n', "\r\n")),
        text_sample("config:template-bom", &format!("\u{feff}{template}")),
        text_sample("config:edited", &edited),
        text_sample("config:tools", TOOLS),
        text_sample("config:literals", LITERALS),
        text_sample("state:default", &State::default().render()),
        text_sample("state:busy", STATE),
        text_sample("state:busy-rendered", &State::parse(STATE).render()),
    ]
}

/// 刁钻的文本：很长的一行、成千上万张表或键、很深的数组、没有收尾的引号、只有 `\r` 的换行……
fn hostile() -> Vec<Sample> {
    let mut samples = Vec::new();
    let mut add = |name: &str, text: String| samples.push(Sample::new(name, text.into_bytes()));
    add(
        "hostile:long-line",
        format!("key = \"{}\"\n", "x".repeat(20_000)),
    );
    add(
        "hostile:many-tools",
        "[[tool]]\nname = \"t\"\nrun = \"r\"\n".repeat(200),
    );
    add(
        "hostile:many-keys",
        (0..400).fold(String::from("[keys]\n"), |mut out, i| {
            out.push_str(&format!("\"F{i}\" = \"next\"\nk{i} = {i}\n"));
            out
        }),
    );
    add(
        "hostile:deep-arrays",
        format!("a = {}{}\n", "[".repeat(300), "]".repeat(300)),
    );
    add("hostile:open-arrays", format!("a = {}\n", "[".repeat(3000)));
    add(
        "hostile:unterminated",
        "a = \"never ends\nb = 2\n[view]\nbackground = \"#fff\n[slideshow\ninterval = \n"
            .to_string(),
    );
    add(
        "hostile:cr-only",
        "[view]\rbackground = \"#abc\"\r[keys]\r\"Ctrl+S\" = \"save\"\r".to_string(),
    );
    add(
        "hostile:control",
        "a = \"\u{0}\u{1b}\u{7f}\"\n\u{0}\n[\u{0}]\nb\u{0} = 1\n".to_string(),
    );
    add(
        "hostile:wide",
        "[view]\n\"中文键\" = \"😀\"\nbackground = \"é\"\n[[tool]]\nname = \"中\"\nrun = \"😀 %f é\"\n"
            .to_string(),
    );
    samples
}

// ───────────────────────────── 检查 ─────────────────────────────

/// 去掉开头 BOM 之后的文本：解析时记的字节位置是从它算起的。
fn body_of(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// `pos` 所在的行号（从 1 数起，只数 `\n`，和解析器一致）。
fn line_at(body: &str, pos: usize) -> usize {
    1 + body.as_bytes()[..pos]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// 解析出来的位置与行号，要对得上文本：改配置文件时就是拿它们去切的。
fn positions_are_sound(text: &str, doc: &Doc) -> Result<(), String> {
    let body = body_of(text);
    for (i, table) in doc.tables.iter().enumerate() {
        // 第 0 张是根表，没有表头
        if i > 0 {
            let header = body
                .get(table.header.clone())
                .ok_or_else(|| format!("表头 {:?} 不在字符边界上", table.header))?;
            let open = if table.repeated { "[[" } else { "[" };
            if !header.starts_with(open) {
                return Err(format!("表头 {header:?} 不是以 {open} 开头"));
            }
            let line = line_at(body, table.header.start);
            if table.line != line {
                return Err(format!(
                    "表 {:?} 记的行号是 {}，实际在第 {line} 行",
                    table.name, table.line
                ));
            }
        }
        for entry in &table.entries {
            let whole = body
                .get(entry.span.clone())
                .ok_or_else(|| format!("“{}”的范围 {:?} 不在字符边界上", entry.key, entry.span))?;
            let value = body.get(entry.value_span.clone()).ok_or_else(|| {
                format!(
                    "“{}”的值的范围 {:?} 不在字符边界上",
                    entry.key, entry.value_span
                )
            })?;
            if entry.value_span.start < entry.span.start || entry.value_span.end > entry.span.end {
                return Err(format!(
                    "“{}”的值 {value:?} 跑到整条语句 {whole:?} 外面了",
                    entry.key
                ));
            }
            let line = line_at(body, entry.span.start);
            if entry.line != line {
                return Err(format!(
                    "“{}”记的行号是 {}，实际在第 {line} 行",
                    entry.key, entry.line
                ));
            }
        }
    }
    Ok(())
}

/// 固定的一批改法：每个设置各设一次、取消一次，外部工具建、改、删，还有几组连着改的。
fn edits() -> &'static [Vec<Op>] {
    static EDITS: OnceLock<Vec<Vec<Op>>> = OnceLock::new();
    EDITS.get_or_init(|| {
        vec![
            vec![Op::set("single_instance", "true")],
            vec![
                Op::set("single_instance", "false"),
                Op::unset("single_instance"),
            ],
            vec![Op::set("view.background", "#102030")],
            vec![
                Op::set("view.zoom_step", "20"),
                Op::unset("view.background"),
            ],
            vec![Op::set("slideshow.interval", "2.5")],
            vec![
                Op::set("slideshow.loop", "false"),
                Op::unset("slideshow.interval"),
            ],
            vec![Op::set("keys.Ctrl+G", "fit")],
            vec![
                Op::set("keys.mouse:left-drag", "pan"),
                Op::unset("keys.Ctrl+G"),
            ],
            vec![Op::set("keys.Ctrl++", ""), Op::set("keys.wheel:up", "next")],
            vec![Op::set("keys.é", "next")],
            vec![Op::set("tool.1.run", "x.exe \"%f\"")],
            vec![Op::set("tool.1.name", "测试 \"工具\"")],
            vec![
                Op::set("tool.1.run", "C:\\a b\\x.exe %f"),
                Op::set("tool.1.name", "名字"),
                Op::set("tool.1.key", "Ctrl+1"),
                Op::set("tool.2.run", "y"),
            ],
            vec![Op::unset("tool.1.key"), Op::unset("tool.1")],
            vec![Op::unset("tool.2")],
            vec![Op::unset("tool.3.name")],
        ]
    })
}

/// 刁钻的名字与值。
const NAMES: &[&str] = &[
    "",
    ".",
    "keys.",
    "keys. ",
    "view.",
    "tool.",
    "tool.0.run",
    "tool.1.",
    "tool.9.run",
    "tool.1.é",
    "slideshow..interval",
    "view.background\n",
    "é",
];
const VALUES: &[&str] = &["", "\"", "\\", "é中😀", "\n", "#", "'", "\0", "  ", "%f"];

/// 数据的指纹：从固定的一大堆改法里“看数据下菜碟”挑几组，省得每份数据都全做一遍。
fn fingerprint(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// 照这份文本里现有的键现编几组改法：每条语句各有“把它设成原来的值”和“取消它”。
fn edits_of_the_entries(doc: &Doc) -> Vec<Vec<Op>> {
    let mut made = Vec::new();
    let mut tools = 0;
    for table in &doc.tables {
        let prefix = match (table.name.as_str(), table.repeated) {
            ("", _) => String::new(),
            ("tool", true) => {
                tools += 1;
                format!("tool.{tools}.")
            }
            (name, _) => format!("{name}."),
        };
        for entry in &table.entries {
            let name = format!("{prefix}{}", entry.key);
            let value = match &entry.value {
                Value::Str(s) => s.clone(),
                other => other.render(),
            };
            made.push(vec![Op::set(name.clone(), value)]);
            made.push(vec![Op::unset(name)]);
        }
    }
    made
}

/// 改法的结果得讲道理。
///
/// - 原文本没有毛病（`clean`）时，改法不该说“改完读不回来”“改完会出问题”这类自己的失误
///   （名字不对、值不合适之类用户的失误当然可以说）；
/// - 改成功了的，只有“设”的话再改一次文本应不再变（改法是幂等的）。
fn check_edit(text: &str, clean: bool, ops: &[Op]) -> Result<(), String> {
    match setting::apply(text, ops) {
        Ok(next) => {
            let sets_only = ops.iter().all(|op| matches!(op, Op::Set(..)));
            if sets_only {
                match setting::apply(&next, ops) {
                    Ok(again) if again == next => {}
                    Ok(_) => return Err(format!("{ops:?}：同样的改法改第二次，文本又变了")),
                    Err(why) => return Err(format!("{ops:?}：改成功之后再改一次却说：{why}")),
                }
            }
            Ok(())
        }
        Err(why) if clean && (why.contains("请报告") || why.contains("会出问题")) => Err(
            format!("{ops:?}：文本没有毛病，改法却说自己出了岔子：{why}"),
        ),
        Err(_) => Ok(()),
    }
}

fn check(_: &Sample, data: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(data);
    let text: &str = &text;

    // 读
    let doc = toml::parse(text);
    positions_are_sound(text, &doc)?;
    let config = Config::parse(text);
    for tool in &config.tools {
        if !doc
            .tables
            .iter()
            .any(|t| t.repeated && t.name == "tool" && t.line == tool.line)
        {
            return Err(format!(
                "外部工具记的行号 {} 对不上任何 [[tool]]",
                tool.line
            ));
        }
        let _ = external::expand(&tool.run, Path::new("C:\\图 片\\a b%c.jpg"));
        let _ = external::expand(&tool.run, Path::new("/tmp/é 中/x'\"y.png"));
    }
    let (keymap, _) = Keymap::from_config(&config);
    let _ = keymap::listing(&keymap);

    // 状态
    let state = State::parse(text);
    let again = State::parse(&state.render());
    if again != state {
        return Err(format!(
            "状态写成文本再读回来变了样：\n{state:?}\n{again:?}\n{}",
            state.render()
        ));
    }

    // 改
    let clean = config.problems.is_empty();
    let print = fingerprint(data);
    let fixed = edits();
    for k in 0..4 {
        let pick = ((print >> (k * 9)) % fixed.len() as u64) as usize;
        check_edit(text, clean, &fixed[pick])?;
    }
    let made = edits_of_the_entries(&doc);
    if !made.is_empty() {
        for k in 0..3 {
            let pick = ((print >> (k * 11 + 3)) % made.len() as u64) as usize;
            check_edit(text, clean, &made[pick])?;
        }
    }
    let name = NAMES[((print >> 5) % NAMES.len() as u64) as usize];
    let value = VALUES[((print >> 13) % VALUES.len() as u64) as usize];
    let _ = setting::apply(text, &[Op::set(name, value)]);
    let _ = setting::apply(text, &[Op::unset(name)]);
    let _ = keymap::check_binding(name, value);
    let _ = keymap::same_trigger(name, value);
    Ok(())
}

#[test]
fn the_seeds_are_clean_and_survive_every_edit() {
    // 模板、改过的模板与带外部工具的配置读起来没有任何毛病；其余样本里故意有不认识的内容
    let tidy = [
        "template",
        "template-crlf",
        "template-bom",
        "edited",
        "tools",
    ];
    for sample in seeds() {
        let text = String::from_utf8(sample.data.clone()).expect("样本是文本");
        let problems = Config::parse(&text).problems;
        if let Some(name) = sample.name.strip_prefix("config:") {
            assert_eq!(
                problems.is_empty(),
                tidy.contains(&name),
                "{}：{problems:?}",
                sample.name
            );
        }
        check(&sample, &sample.data).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        for ops in edits() {
            check_edit(&text, problems.is_empty(), ops)
                .unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        }
    }
}

#[test]
fn config_and_state_files_survive_mutation() {
    fuzz::campaign_with_words(&seeds(), 1, WORDS, &check);
}

#[test]
fn hostile_config_files_survive_mutation() {
    fuzz::campaign_with_words(&hostile(), 16, WORDS, &check);
}

#[test]
#[ignore = "重现一份存下来的数据：见 fuzz::replay 的说明"]
fn replay() {
    fuzz::replay(&check);
}
