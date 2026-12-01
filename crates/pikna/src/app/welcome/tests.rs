use super::*;
use crate::config::Config;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn keymap(config: &str) -> Keymap {
    let (keymap, problems) = Keymap::from_config(&Config::parse(config));
    assert!(problems.is_empty(), "{problems:#?}");
    keymap
}

/// 默认键位里去掉 `actions` 的全部键盘与鼠标绑定，拖动的角色另按 `drags` 改。
fn without(actions: &[Action], drags: &[(&str, &str)]) -> Keymap {
    let defaults = Keymap::defaults();
    let mut text = String::from("[keys]\n");
    for action in actions {
        for trigger in defaults.triggers_of(*action) {
            text += &format!("\"{}\" = \"\"\n", trigger.spec());
        }
    }
    for (spec, role) in drags {
        text += &format!("\"{spec}\" = \"{role}\"\n");
    }
    keymap(&text)
}

fn words(lang: Lang, keymap: &Keymap, toolbar: bool) -> Words {
    with_lang(lang, || Words::new(keymap, toolbar))
}

#[test]
fn the_card_lists_the_default_controls_in_both_languages() {
    let defaults = Keymap::defaults();
    let zh = words(Lang::Zh, &defaults, true);
    assert_eq!(zh.lead, "把图片、文件夹或压缩包拖进窗口，或者");
    assert_eq!(zh.open, "打开图片…");
    assert_eq!(zh.open_key.as_deref(), Some("O"));
    assert_eq!(
        zh.tips,
        [
            "左键拖动：移动窗口 · 右键拖动：平移图像",
            "指针碰到顶边：工具栏 · 右键：菜单",
            "F1：操作一览 · Esc：退出",
        ]
    );
    let en = words(Lang::En, &defaults, true);
    assert_eq!(
        en.lead,
        "Drag an image, folder or archive into the window, or"
    );
    assert_eq!(en.open, "Open an image…");
    assert_eq!(en.open_key.as_deref(), Some("O"));
    assert_eq!(
        en.tips,
        [
            "Left-drag: Move window · Right-drag: Pan image",
            "Pointer at top edge: Toolbar · Right click: Menu",
            "F1: Controls · Esc: Quit",
        ]
    );
    for s in [en.lead, en.open]
        .into_iter()
        .chain(en.tips.iter().map(String::as_str))
    {
        assert!(!has_cjk(s), "英文卡片里不该有汉字：{s}");
    }
}

#[test]
fn the_toolbar_tip_is_only_written_when_the_toolbar_pops_up() {
    let en = words(Lang::En, &Keymap::defaults(), false);
    assert_eq!(en.tips[1], "Right click: Menu");
}

#[test]
fn the_tips_follow_the_keymap_the_user_set() {
    // 左键改成框选放大、右键不再拖，F1 换成 H，“打开”换成 Ctrl+P，右键点一下不再弹菜单
    let mut text = String::from(
        "[keys]\n\"mouse:left-drag\" = \"zoom-region\"\n\"mouse:right-drag\" = \"none\"\n\
         \"mouse:right\" = \"\"\n\"F1\" = \"\"\n\"H\" = \"help\"\n\"O\" = \"\"\n\"Ctrl+P\" = \"open\"\n",
    );
    // 弹菜单的键盘键也都解开，只留下 Shift+F10（写一遍就够：同一个键写两遍是错）
    for trigger in Keymap::defaults().triggers_of(Action::ShowMenu) {
        if matches!(trigger, Trigger::Key(..)) && trigger.spec() != "Shift+F10" {
            text += &format!("\"{}\" = \"\"\n", trigger.spec());
        }
    }
    text += "\"Shift+F10\" = \"menu\"\n";
    let en = words(Lang::En, &keymap(&text), true);
    assert_eq!(en.open_key.as_deref(), Some("Ctrl+P"));
    assert_eq!(
        en.tips,
        [
            "Left-drag: Zoom to a box",
            "Pointer at top edge: Toolbar · Shift+F10: Menu",
            "H: Controls · Esc: Quit",
        ]
    );
}

#[test]
fn a_tip_with_nothing_to_say_is_left_out_and_the_card_still_has_its_button() {
    let nothing = without(
        &[
            Action::Open,
            Action::Help,
            Action::Close,
            Action::Escape,
            Action::ShowMenu,
        ],
        &[("mouse:left-drag", "none"), ("mouse:right-drag", "none")],
    );
    let zh = words(Lang::Zh, &nothing, false);
    assert!(zh.tips.is_empty(), "{:?}", zh.tips);
    assert_eq!(zh.open_key, None);
    assert!(!zh.lead.is_empty() && !zh.open.is_empty());
    // 提示一条都没有时，卡片照样排得出来
    let mut text = Text::new();
    if text.available() {
        let l = card::layout(&mut text, 14, (640, 480), &zh.content(), true).expect("排得下");
        assert!(l.tips.is_empty());
    }
}
