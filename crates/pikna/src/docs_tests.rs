//! 使用说明（`docs/usage.md`）里由程序生成的几段：命令表、命令行说明、设置表、默认程序的组合表。
//!
//! 这些内容手写进文档，迟早会和程序对不上。所以文档里用标记圈出它们，由本模块的测试生成并比对：
//! 对不上就失败，并说明怎么更新。标记的写法：
//!
//! ```text
//! <!-- generated:名字 -->
//! ……这里的内容由程序生成，不要手改……
//! <!-- /generated -->
//! ```
//!
//! 更新：`PIKNA_UPDATE_DOCS=1 cargo test docs_tests`（PowerShell 里先 `$env:PIKNA_UPDATE_DOCS = 1`），
//! 之后把文档的改动一并提交。
//!
//! 生成的内容以 Windows 版为准（默认键位里的 `Mod` 是 Ctrl），
//! 所以只在 Windows 上比对；别的系统有差别的地方写在文档的正文里。
//! 另外一条检查在所有系统上都做：程序能打开的每一种扩展名，文档的“支持的格式”一节都得提到。

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use crate::archive;
use crate::cli;
use crate::codec;
use crate::config::setting::{show_value, Setting};
use crate::keymap::{Button, Keymap};
use crate::platform::assoc::choice::PRESETS;
use crate::ui::toolbar::Action;

/// 生成段的开头（后面跟名字）与结尾。
const BEGIN: &str = "<!-- generated:";
const END: &str = "<!-- /generated -->";

fn usage_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/usage.md")
}

/// 文档的内容，换行统一成 `\n`（检出时的换行设置不该让比对失败）。
fn read_usage() -> String {
    let path = usage_path();
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("读不了 {}：{e}", path.display()))
        .replace("\r\n", "\n")
}

/// 触发的写法里，单独的字母显示成大写（程序里是 `Ctrl+o`，文档里写 `Ctrl+O` 更好认）。
fn capitalised(spec: &str) -> String {
    let mut chars: Vec<char> = spec.chars().collect();
    let n = chars.len();
    let alone = n == 1 || (n >= 2 && chars[n - 2] == '+');
    if alone && chars[n - 1].is_ascii_lowercase() {
        chars[n - 1] = chars[n - 1].to_ascii_uppercase();
    }
    chars.into_iter().collect()
}

/// 每个命令的名字、说明与默认绑定的按键和鼠标。
fn keys() -> String {
    let keymap = Keymap::defaults();
    let mut out = String::from("| 命令 | 说明 | 默认的按键与鼠标 |\n| --- | --- | --- |\n");
    for action in Action::all() {
        let name = match action {
            Action::Tool(0) => "`tool1` … `tool8`".to_string(),
            Action::Tool(_) => continue,
            other => format!("`{}`", other.name()),
        };
        let triggers: Vec<String> = keymap
            .triggers_of(action)
            .iter()
            .map(|trigger| format!("`{}`", capitalised(&trigger.spec())))
            .collect();
        let triggers = if triggers.is_empty() {
            "（没有）".to_string()
        } else {
            triggers.join(" ")
        };
        let _ = writeln!(out, "| {name} | {} | {triggers} |", action.about());
    }
    let _ = write!(
        out,
        "\n拖动的默认命令：`mouse:left-drag` 是 `{}`，`mouse:right-drag` 是 `{}`；\
         可选的有 `move-window`、`pan`、`zoom-region`（拖出一个框，放大到框里的区域）和 `none`。\
         另外按住 `Ctrl`（macOS 是 `Cmd`）拖左键，总是拖框放大，不用配置。",
        keymap.drag(Button::Left).name(),
        keymap.drag(Button::Right).name()
    );
    out
}

/// `pikna --help` 的全文。
fn help() -> String {
    format!("```text\n{}```", cli::help())
}

/// 每个普通设置的名字、默认值与说明。
fn settings() -> String {
    let mut out = String::from("| 名字 | 默认值 | 说明 |\n| --- | --- | --- |\n");
    for setting in Setting::ALL {
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {} |",
            setting.name(),
            show_value(&setting.default_value()),
            setting.about()
        );
    }
    out.trim_end().to_string()
}

/// 一键设为默认时能勾的几组常见格式：名字、说明与成员。
fn presets() -> String {
    let mut out = String::from("| 名字 | 组合 | 包括 |\n| --- | --- | --- |\n");
    for preset in PRESETS {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} |",
            preset.id, preset.label, preset.members
        );
    }
    out.push_str(
        "| `all` | 以上全部 | 上面每一组（不含只放进“打开方式”的 PDF、设计软件的工程文件等） |",
    );
    out
}

/// 把文档里每个生成段换成程序现在生成的内容，其余原样保留。
fn regenerate(text: &str) -> String {
    let mut out = String::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        let Some(name) = line
            .trim()
            .strip_prefix(BEGIN)
            .and_then(|rest| rest.strip_suffix("-->"))
            .map(str::trim)
        else {
            continue;
        };
        let body = match name {
            "keys" => keys(),
            "help" => help(),
            "settings" => settings(),
            "presets" => presets(),
            other => {
                panic!("文档里有不认识的生成段“{other}”（认得 keys、help、settings、presets）")
            }
        };
        loop {
            match lines.next() {
                Some(old) if old.trim() == END => break,
                Some(_) => {}
                None => panic!("生成段“{name}”没有结束标记 {END}"),
            }
        }
        out.push('\n');
        out.push_str(&body);
        out.push_str("\n\n");
        out.push_str(END);
        out.push('\n');
    }
    out
}

#[test]
#[cfg(windows)]
fn the_generated_parts_of_the_usage_guide_match_the_program() {
    let current = read_usage();
    let fresh = regenerate(&current);
    if fresh == current {
        return;
    }
    if std::env::var_os("PIKNA_UPDATE_DOCS").is_some() {
        fs::write(usage_path(), &fresh).expect("写不了 docs/usage.md");
        return;
    }
    let (line, have, want) = current
        .lines()
        .zip(fresh.lines())
        .enumerate()
        .find(|(_, (a, b))| a != b)
        .map(|(i, (a, b))| (i + 1, a.to_string(), b.to_string()))
        .unwrap_or((current.lines().count() + 1, String::new(), String::new()));
    panic!(
        "docs/usage.md 里由程序生成的段落过期了（最先对不上的是第 {line} 行）：\n  文档里：{have}\n  程序里：{want}\n\
         更新办法：PIKNA_UPDATE_DOCS=1 cargo test docs_tests（PowerShell 里先 $env:PIKNA_UPDATE_DOCS = 1），\
         再把文档的改动一并提交。"
    );
}

#[test]
fn every_format_the_program_opens_is_named_in_the_usage_guide() {
    let guide = read_usage();
    let missing: Vec<&str> = codec::image_exts()
        .chain(archive::archive_exts())
        .filter(|ext| !guide.contains(&format!("`{ext}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/usage.md 的“支持的格式”一节没有提到这些扩展名：{missing:?}\
         （用反引号括起来写进去，例如 `{}`）",
        missing.first().copied().unwrap_or("png")
    );
}

#[test]
fn single_letters_are_shown_in_capitals() {
    for (spec, shown) in [
        ("o", "O"),
        ("Ctrl+o", "Ctrl+O"),
        ("Ctrl+Shift+z", "Ctrl+Shift+Z"),
        ("Ctrl++", "Ctrl++"),
        ("mouse:back", "mouse:back"),
        ("wheel:up", "wheel:up"),
        ("Alt", "Alt"),
        ("+", "+"),
    ] {
        assert_eq!(capitalised(spec), shown, "{spec}");
    }
}

#[test]
fn regenerating_replaces_only_what_sits_between_the_markers() {
    let before = "前\n<!-- generated:settings -->\n旧的内容\n还有一行\n<!-- /generated -->\n后\n";
    let after = regenerate(before);
    assert!(after.starts_with("前\n<!-- generated:settings -->\n\n| 名字 |"));
    assert!(after.ends_with("\n\n<!-- /generated -->\n后\n"));
    assert!(!after.contains("旧的内容"));
    // 再生成一遍不会再变
    assert_eq!(regenerate(&after), after);
}

#[test]
#[should_panic(expected = "不认识的生成段")]
fn an_unknown_block_name_is_reported() {
    regenerate("<!-- generated:nope -->\n<!-- /generated -->\n");
}

#[test]
#[should_panic(expected = "没有结束标记")]
fn a_block_without_an_end_marker_is_reported() {
    regenerate("<!-- generated:keys -->\n内容\n");
}
