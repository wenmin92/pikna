//! 使用说明（中文版是 `docs/usage.md`，别的语言的版本登记在 [`GUIDES`]）里由程序生成的几段：
//! 命令表、命令行说明、设置表、默认程序的组合表。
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
//! 每种语言的使用说明都按那种语言生成，再与文档比：命令的说明、设置的说明、`--help` 的全文来自程序，
//! 跟着语言走；表头和固定的几句话是文档自己的字，在 [`words`] 里各语言各写一份。中文版一直有；
//! 别的语言的版本写出来了才查，没写的跳过（补文档的事见 Issue #11、#31）。
//!
//! 生成的内容以 Windows 版为准（默认键位里的 `Mod` 是 Ctrl），
//! 所以只在 Windows 上比对；别的系统有差别的地方写在文档的正文里。
//! 另外一条检查在所有系统上都做：程序能打开的每一种扩展名，文档的“支持的格式”一节都得提到。

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use crate::archive;
use crate::cli;
use crate::codec;
use crate::config::setting::{show_value, Setting};
use crate::i18n::tests::has_cjk;
use crate::i18n::{lang, with_lang, Lang};
use crate::keymap::{Button, Keymap, Preset};
use crate::platform::assoc::choice::PRESETS;
use crate::ui::toolbar::Action;

/// 生成段的开头（后面跟名字）与结尾。
const BEGIN: &str = "<!-- generated:";
const END: &str = "<!-- /generated -->";

/// 各语言的使用说明在哪儿（相对仓库根）。写了新语言的使用说明，要在这里登记，它的生成段才会被核对；
/// 没登记、却有生成段标记的文档，下面有个测试会找出来。
const GUIDES: [(Lang, &str); 2] = [(Lang::Zh, "docs/usage.md"), (Lang::En, "docs/en/usage.md")];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// 已经写出来的使用说明：（语言，登记的相对路径，路径）。
fn guides() -> Vec<(Lang, &'static str, PathBuf)> {
    GUIDES
        .iter()
        .map(|&(lang, rel)| (lang, rel, repo_root().join(rel)))
        .filter(|(_, _, path)| path.is_file())
        .collect()
}

/// 文档的内容，换行统一成 `\n`（检出时的换行设置不该让比对失败）。
fn read_guide(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("读不了 {}：{e}", path.display()))
        .replace("\r\n", "\n")
}

/// 生成段里不来自程序、是文档自己的字：表头与固定的几句话。
struct Words {
    /// 命令没有默认按键时写的。
    none: &'static str,
    /// 只在这一套预设里才有的触发，标注在触发后面。
    only_vieas: &'static str,
    only_general: &'static str,
    keys_head: &'static str,
    settings_head: &'static str,
    presets_head: &'static str,
    /// 组合表最后一行：全部。
    all_row: &'static str,
    /// 命令表后面的一段：拖动的默认命令（左键拖、右键拖各是什么）。
    drag: fn(left: &str, right: &str) -> String,
}

fn words() -> Words {
    match lang() {
        Lang::Zh => Words {
            none: "（没有）",
            only_vieas: "（仅 vieas）",
            only_general: "（仅 general）",
            keys_head: "| 命令 | 说明 | 默认的按键与鼠标 |\n| --- | --- | --- |\n",
            settings_head: "| 名字 | 默认值 | 说明 |\n| --- | --- | --- |\n",
            presets_head: "| 名字 | 组合 | 包括 |\n| --- | --- | --- |\n",
            all_row: "| `all` | 以上全部 | 上面每一组（不含只放进“打开方式”的 PDF、设计软件的工程文件等） |",
            drag: |left, right| {
                format!(
                    "\n拖动的默认命令：`mouse:left-drag` 是 `{left}`，`mouse:right-drag` 是 `{right}`\
                     （这是 `vieas` 预设的底表；在 `[keys]` 里写 `preset = \"general\"` 就换成通用预设的底表：\
                     左键拖动 `pan`、双击左键 `fullscreen`，键盘绑定两边相同，你自己写过的绑定在预设之上照常生效）；\
                     拖动的命令可选 `move-window`、`pan`、`zoom-region`（拖出一个框，放大到框里的区域）和 `none`。\
                     另外按住 `Ctrl`（macOS 是 `Cmd`）拖左键，总是拖框放大，按住 `Alt` 拖左键总是移动窗口，\
                     这两个不用配置、也不随预设变。"
                )
            },
        },
        Lang::En => Words {
            none: "(none)",
            only_vieas: " (vieas only)",
            only_general: " (general only)",
            keys_head: "| Command | Description | Default keys and mouse |\n| --- | --- | --- |\n",
            settings_head: "| Name | Default | Description |\n| --- | --- | --- |\n",
            presets_head: "| Name | Group | Includes |\n| --- | --- | --- |\n",
            all_row: "| `all` | Everything above | Every group above (but not PDF, design-app project files, etc., which only go into “Open with”) |",
            drag: |left, right| {
                format!(
                    "\nThe default commands for dragging: `mouse:left-drag` is `{left}` and `mouse:right-drag` is `{right}` \
                     (this is the base table of the `vieas` preset; writing `preset = \"general\"` under `[keys]` switches \
                     to the base table of the general preset: left-drag `pan` and double-click `fullscreen`, with the keyboard \
                     bindings the same on both, and bindings you wrote yourself still apply on top of the preset); \
                     the choices are `move-window`, `pan`, `zoom-region` (drag out a box and zoom into it) and `none`. \
                     Also, holding `Ctrl` (`Cmd` on macOS) while dragging with the left button always drags out a box to zoom into, \
                     and holding `Alt` while dragging with the left button always moves the window; neither needs configuring \
                     nor changes with the preset."
                )
            },
        },
    }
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

/// 每个命令的名字、说明与默认绑定的按键和鼠标。键盘绑定两套预设相同，差在鼠标上
/// （左键拖动与双击左键）：两套都有的照写，只有一套有的在后面标注，表对两套用户都不撒谎。
fn keys() -> String {
    let words = words();
    let vieas = Keymap::defaults_for(Preset::Vieas);
    let general = Keymap::defaults_for(Preset::General);
    let mut out = String::from(words.keys_head);
    for action in Action::all() {
        let name = match action {
            Action::Tool(0) => "`tool1` … `tool8`".to_string(),
            Action::Tool(_) => continue,
            other => format!("`{}`", other.name()),
        };
        let v: Vec<String> = vieas
            .triggers_of(action)
            .iter()
            .map(|trigger| trigger.spec())
            .collect();
        let g: Vec<String> = general
            .triggers_of(action)
            .iter()
            .map(|trigger| trigger.spec())
            .collect();
        let mut triggers: Vec<String> = Vec::new();
        for spec in &v {
            if g.contains(spec) {
                triggers.push(format!("`{}`", capitalised(spec)));
            } else {
                triggers.push(format!("`{}`{}", capitalised(spec), words.only_vieas));
            }
        }
        for spec in &g {
            if !v.contains(spec) {
                triggers.push(format!("`{}`{}", capitalised(spec), words.only_general));
            }
        }
        let triggers = if triggers.is_empty() {
            words.none.to_string()
        } else {
            triggers.join(" ")
        };
        let _ = writeln!(out, "| {name} | {} | {triggers} |", action.about());
    }
    out.push_str(&(words.drag)(
        vieas.drag(Button::Left).name(),
        vieas.drag(Button::Right).name(),
    ));
    out
}

/// `pikna --help` 的全文。
fn help() -> String {
    format!("```text\n{}```", cli::help())
}

/// 每个普通设置的名字、默认值与说明。
fn settings() -> String {
    let mut out = String::from(words().settings_head);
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
    let words = words();
    let mut out = String::from(words.presets_head);
    for preset in PRESETS {
        let _ = writeln!(
            out,
            "| `{}` | {} | {} |",
            preset.id, preset.label, preset.members
        );
    }
    out.push_str(words.all_row);
    out
}

/// 把文档里每个生成段换成程序现在（当前语言）生成的内容，其余原样保留。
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
fn the_generated_parts_of_every_usage_guide_match_the_program() {
    for (lang, rel, path) in guides() {
        let current = read_guide(&path);
        let fresh = with_lang(lang, || regenerate(&current));
        if fresh == current {
            continue;
        }
        if std::env::var_os("PIKNA_UPDATE_DOCS").is_some() {
            fs::write(&path, &fresh).unwrap_or_else(|e| panic!("写不了 {rel}：{e}"));
            continue;
        }
        let (line, have, want) = current
            .lines()
            .zip(fresh.lines())
            .enumerate()
            .find(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| (i + 1, a.to_string(), b.to_string()))
            .unwrap_or((current.lines().count() + 1, String::new(), String::new()));
        panic!(
            "{rel} 里由程序生成的段落过期了（最先对不上的是第 {line} 行）：\n  文档里：{have}\n  程序里：{want}\n\
             更新办法：PIKNA_UPDATE_DOCS=1 cargo test docs_tests（PowerShell 里先 $env:PIKNA_UPDATE_DOCS = 1），\
             再把文档的改动一并提交。"
        );
    }
}

#[test]
fn the_chinese_guide_is_there_to_be_checked() {
    // 文档被删了或改了名，上面几条会因为“没有文档可查”而悄悄通过，所以单独盯着
    assert!(
        guides().iter().any(|(lang, _, _)| *lang == Lang::Zh),
        "找不到中文的使用说明（{}）",
        GUIDES[0].1
    );
}

#[test]
fn every_format_the_program_opens_is_named_in_every_usage_guide() {
    for (_, rel, path) in guides() {
        let guide = read_guide(&path);
        let missing: Vec<&str> = codec::image_exts()
            .chain(archive::archive_exts())
            .filter(|ext| !guide.contains(&format!("`{ext}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "{rel} 的“支持的格式”一节没有提到这些扩展名：{missing:?}\
             （用反引号括起来写进去，例如 `{}`）",
            missing.first().copied().unwrap_or("png")
        );
    }
}

#[test]
fn a_guide_with_generated_parts_is_always_registered_for_checking() {
    // 在 docs/（含子文件夹）与仓库根里找 Markdown：有生成段标记、却没登记在 GUIDES 里的，
    // 它的生成段没人核对，迟早过期
    let registered: Vec<PathBuf> = GUIDES
        .iter()
        .filter_map(|(_, rel)| repo_root().join(rel).canonicalize().ok())
        .collect();
    let mut folders = vec![repo_root().join("docs")];
    let mut files: Vec<PathBuf> = fs::read_dir(repo_root())
        .expect("读不了仓库根")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push(path);
            }
        }
    }
    let stray: Vec<String> = files
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .filter(|path| fs::read_to_string(path).is_ok_and(|text| text.contains(BEGIN)))
        .filter(|path| {
            path.canonicalize()
                .ok()
                .is_none_or(|real| !registered.contains(&real))
        })
        .map(|path| path.display().to_string())
        .collect();
    assert!(
        stray.is_empty(),
        "这些文档里有生成段标记，却没登记在 docs_tests 的 GUIDES 里：{stray:?}"
    );
}

#[test]
fn the_generated_parts_speak_the_language_they_are_asked_for() {
    for lang in Lang::ALL {
        let parts = with_lang(lang, || {
            [
                ("keys", keys()),
                ("help", help()),
                ("settings", settings()),
                ("presets", presets()),
            ]
        });
        for (name, body) in parts {
            assert!(
                body.lines().count() > 3,
                "{lang:?} 的 {name} 段太短了：{body}"
            );
            if lang == Lang::En {
                // “中文”是语言自己的名字，英文里也这样写
                let left_over = body.lines().find(|line| has_cjk(&line.replace("中文", "")));
                assert!(
                    left_over.is_none(),
                    "英文的 {name} 段里还有汉字：{}",
                    left_over.unwrap_or_default()
                );
            }
        }
    }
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
    let after = with_lang(Lang::Zh, || regenerate(before));
    assert!(after.starts_with("前\n<!-- generated:settings -->\n\n| 名字 |"));
    assert!(after.ends_with("\n\n<!-- /generated -->\n后\n"));
    assert!(!after.contains("旧的内容"));
    // 再生成一遍不会再变
    assert_eq!(with_lang(Lang::Zh, || regenerate(&after)), after);
}

#[test]
fn regenerating_in_english_writes_english_headings_and_leaves_the_rest_alone() {
    let before = "front\n<!-- generated:presets -->\nold\n<!-- /generated -->\n中文的前言\n";
    let after = with_lang(Lang::En, || regenerate(before));
    assert!(after.starts_with("front\n<!-- generated:presets -->\n\n| Name | Group | Includes |"));
    assert!(after.contains("| `all` | Everything above |"));
    assert!(after.ends_with("\n\n<!-- /generated -->\n中文的前言\n"));
    assert!(!after.contains("old\n"));
    assert_eq!(with_lang(Lang::En, || regenerate(&after)), after);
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
