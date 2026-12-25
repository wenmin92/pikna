use std::path::PathBuf;

use winit::keyboard::{Key, NamedKey, SmolStr};

use super::*;
use crate::config::{Config, ConvertPrefs, ExportPrefs};
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::keymap::Keymap;
use crate::picture::blank;
use crate::rename::batch::Rule;
use crate::source::Source;
use crate::ui::form::layout::{text_width, PANEL_MAX_EM};
use crate::ui::form::Field;
use crate::ui::toolbar::Look;

#[test]
fn the_keys_a_form_understands_come_through() {
    assert_eq!(
        form_key(&Key::Named(NamedKey::Insert)),
        Some(form::Key::Insert)
    );
    assert_eq!(
        form_key(&Key::Named(NamedKey::Delete)),
        Some(form::Key::Delete)
    );
    assert_eq!(
        form_key(&Key::Character(SmolStr::new("好"))),
        Some(form::Key::Char('好'))
    );
    // 一次来了好几个字符（输入法之类）不是按键；功能键、死键表单用不到
    assert_eq!(form_key(&Key::Character(SmolStr::new("ab"))), None);
    assert_eq!(form_key(&Key::Named(NamedKey::F5)), None);
}

#[test]
fn the_plain_modifiers_pass_through_unchanged() {
    for mac in [false, true] {
        let none = form_mods(false, false, false, false, mac);
        assert_eq!(none, form::Mods::default());
        let shift = form_mods(true, false, false, false, mac);
        assert_eq!(
            shift,
            form::Mods {
                shift: true,
                ..form::Mods::default()
            }
        );
        let alt = form_mods(false, false, true, false, mac);
        assert_eq!(
            alt,
            form::Mods {
                alt: true,
                ..form::Mods::default()
            }
        );
    }
}

#[test]
fn ctrl_is_the_command_key_on_windows_and_linux() {
    let ctrl = form_mods(false, true, false, false, false);
    assert_eq!(
        ctrl,
        form::Mods {
            ctrl: true,
            ..form::Mods::default()
        }
    );
    // Ctrl+Shift 两个都留着（Ctrl+Shift+Insert 之类不能被当成 Ctrl+Insert）
    let both = form_mods(true, true, false, false, false);
    assert_eq!(
        both,
        form::Mods {
            shift: true,
            ctrl: true,
            alt: false
        }
    );
    // Win 键的组合当成 Alt：不是快捷键，也不打字
    let win = form_mods(false, false, false, true, false);
    assert_eq!(
        win,
        form::Mods {
            alt: true,
            ..form::Mods::default()
        }
    );
}

#[test]
fn ctrl_with_alt_is_altgr_and_types_instead_of_acting_as_a_shortcut() {
    for mac in [false, true] {
        let altgr = form_mods(false, true, true, false, mac);
        assert_eq!(altgr, form::Mods::default(), "mac = {mac}");
        let altgr_shift = form_mods(true, true, true, false, mac);
        assert_eq!(
            altgr_shift,
            form::Mods {
                shift: true,
                ..form::Mods::default()
            },
            "mac = {mac}"
        );
    }
}

#[test]
fn cmd_is_the_command_key_on_macos_only() {
    // macOS：Cmd+C/V/A 在面板里就是 Ctrl+C/V/A
    let cmd = form_mods(false, false, false, true, true);
    assert_eq!(
        cmd,
        form::Mods {
            ctrl: true,
            ..form::Mods::default()
        }
    );
    let cmd_shift = form_mods(true, false, false, true, true);
    assert_eq!(
        cmd_shift,
        form::Mods {
            shift: true,
            ctrl: true,
            alt: false
        }
    );
    // Cmd+Option：既不是 Cmd 也不是 Option 单按，两个标记都在，表单不会把它当快捷键或字符
    let cmd_option = form_mods(false, false, true, true, true);
    assert_eq!(
        cmd_option,
        form::Mods {
            shift: false,
            ctrl: true,
            alt: true
        }
    );
    // 老办法接着可用：macOS 上的 Ctrl 也还是 Ctrl
    let ctrl = form_mods(false, true, false, false, true);
    assert_eq!(
        ctrl,
        form::Mods {
            ctrl: true,
            ..form::Mods::default()
        }
    );
}

#[test]
fn panels_that_leave_the_picture_alone_open_in_the_middle() {
    let pic = blank(200, 100);
    let mut centered = vec![
        ("重命名", rename::open(std::path::Path::new("a.png"))),
        ("缩放", resize::open(&pic)),
        ("扩展画布", expand::open(&pic)),
    ];
    for (name, tool) in &mut centered {
        assert!(!tool.needs_picture(), "{name}");
        assert!(!tool.uses_own_window(false), "{name}");
        tool.form.layout(1200, 900, 14);
        let r = tool.form.rect();
        assert_eq!(r.x, (1200 - r.w) / 2, "{name}：该在正中 {r:?}");
        assert_eq!(r.y, (900 - r.h) / 2, "{name}：该在正中 {r:?}");
    }
}

#[test]
fn panels_adjusted_against_the_picture_use_their_own_window_only_outside_the_edit_view() {
    let pic = blank(200, 100);
    let shared = std::sync::Arc::new(blank(200, 100));
    let beside = vec![
        ("旋转", rotate::open(&pic)),
        ("裁剪", crop::open(&pic)),
        ("标注", annotate::open(&shared)),
        ("水印", watermark::open(&pic)),
        ("透视", perspective::open(&pic)),
        ("色彩校正", filter::open(filter::Kind::Adjust, &shared, 0)),
        (
            "另存为",
            export::open(
                shared.clone(),
                0,
                crate::encode::Format::Png,
                None,
                &ExportPrefs::default(),
            ),
        ),
        ("识别文字", ocr::open(&shared, 0, Default::default())),
    ];
    for (name, mut tool) in beside {
        assert!(tool.needs_picture(), "{name}");
        assert!(
            tool.uses_own_window(false),
            "{name}：普通看图界面该用独立窗口"
        );
        assert!(
            !tool.uses_own_window(true),
            "{name}：编辑视图里不用独立窗口，哪怕停靠被设置关掉"
        );
        // The form itself is no longer laid out beside the picture inside the main window:
        // when it is embedded again (the edit-view dock), docking supplies its position.
        tool.form.layout(1200, 900, 14);
        assert!(tool.form.rect().right() <= 1200, "{name}");
    }
}

/// 每一种面板都开一个（试用的是最普通的内容）；名字是给失败信息看的。
fn every_panel() -> Vec<(String, Tool)> {
    let pic = blank(200, 100);
    let shared = std::sync::Arc::new(blank(200, 100));
    let mut panels: Vec<(String, Tool)> = vec![
        ("rename".into(), rename::open(std::path::Path::new("a.png"))),
        ("resize".into(), resize::open(&pic)),
        ("expand".into(), expand::open(&pic)),
        ("rotate".into(), rotate::open(&pic)),
        ("crop".into(), crop::open(&pic)),
        ("annotate".into(), annotate::open(&shared)),
        ("perspective".into(), perspective::open(&pic)),
        ("ocr".into(), ocr::open(&shared, 0, Default::default())),
        (
            "files".into(),
            files::open(vec!["a.png".to_string(), "b.png".to_string()], 0),
        ),
        (
            "batch rename".into(),
            batch_rename::open(
                vec![PathBuf::from("pics/a.png"), PathBuf::from("pics/b.png")],
                Vec::new(),
                &Rule::default(),
                Some(2),
                false,
            ),
        ),
        (
            "convert".into(),
            convert::open(
                vec![Source::File(PathBuf::from("pics/a.png"))],
                true,
                false,
                &ConvertPrefs::default(),
            ),
        ),
        (
            "palette".into(),
            palette::open(
                palette::entries(&Look::default(), &Keymap::defaults(), &[]),
                Vec::new(),
            ),
        ),
        (
            "settings".into(),
            settings::open(&Config::parse(""), settings::Landing::General),
        ),
    ];
    for kind in [
        filter::Kind::Adjust,
        filter::Kind::Levels,
        filter::Kind::Tone,
        filter::Kind::Balance,
        filter::Kind::Blur,
        filter::Kind::Sharpen,
        filter::Kind::Mosaic,
        filter::Kind::Posterize,
        filter::Kind::Denoise,
        filter::Kind::SoftFocus,
        filter::Kind::Diffuse,
        filter::Kind::OilPaint,
        filter::Kind::ColorFilter,
        filter::Kind::ReplaceColor,
    ] {
        panels.push((format!("{kind:?}"), filter::open(kind, &shared, 0)));
    }
    panels
}

#[test]
fn every_panel_reads_in_english_without_chinese_left_over() {
    with_lang(Lang::En, || {
        // 面板上还剩汉字的那几行（没翻译的字段），按面板列出来
        let left_over: Vec<String> = every_panel()
            .iter()
            .flat_map(|(name, tool)| {
                // “中文”是语言自己的名字，英文界面里也这样写（设置里选语言的那一项）
                tool.form
                    .dump()
                    .replace("中文", "")
                    .lines()
                    .filter(|line| has_cjk(line))
                    .map(|line| format!("{name}：{}", line.chars().take(160).collect::<String>()))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(left_over.is_empty(), "{}", left_over.join("\n"));
    });
}

#[test]
fn every_panel_gives_its_labels_and_options_the_room_they_need_in_both_languages() {
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            for (name, mut tool) in every_panel() {
                tool.form.layout(1600, 1000, 14);
                // 紧凑排布的字号比传进去的小一点：文字按排布实际用的字号量
                let em = tool.form.em();
                let panel = tool.form.rect();
                // 面板会随标签与选项撑宽（英文比中文长得多），但有个上限；设置窗口是铺满窗口的，不在此列
                if name != "settings" {
                    assert!(
                        panel.w <= (PANEL_MAX_EM * em as f32).round() as i32,
                        "{lang:?} {name}：面板撑到了 {} em",
                        panel.w as f32 / em as f32
                    );
                }
                let room = tool.form.label_room();
                let content = panel.w - 2 * em;
                for i in 0..tool.form.field_count() {
                    let label = match tool.form.field(i) {
                        Some(Field::Slider(s)) => s.label,
                        Some(Field::Number(n)) => n.label,
                        Some(Field::Input(t)) => t.label,
                        Some(Field::Choice(c)) => c.label,
                        _ => "",
                    };
                    assert!(
                        text_width(label, em) <= room,
                        "{lang:?} {name}：标签“{label}”放不进标签列（{room} 像素）"
                    );
                    // 复选框右边的文字只有一行，要放得下（方块与留白共 1.8 个字）
                    if let Some(Field::Check(c)) = tool.form.field(i) {
                        assert!(
                            text_width(&c.label, em) <= content - em * 9 / 5,
                            "{lang:?} {name}：复选框的字“{}”一行放不下",
                            c.label
                        );
                    }
                }
            }
        });
    }
}
