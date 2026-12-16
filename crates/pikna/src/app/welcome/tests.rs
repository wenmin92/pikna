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
    with_lang(lang, || Words::new(keymap, toolbar, &[], false))
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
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
            // 左键不再是移窗口：Alt+左键拖动那条硬编码提示补位写出来
            "Left-drag: Zoom to a box · Alt+Left-drag: Move window",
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

#[test]
fn the_recent_files_are_listed_in_the_order_given_and_only_the_first_few_show() {
    let all: Vec<String> = (1..=8)
        .map(|n| format!("/photos/trip/IMG_{n:04}.jpg"))
        .collect();
    let keymap = Keymap::defaults();
    let en = with_lang(Lang::En, || Words::new(&keymap, true, &all, false));
    assert_eq!((en.recent_title, en.recent_clear), ("Recent", "Clear"));
    assert_eq!(
        en.recent_labels,
        [
            "IMG_0001.jpg",
            "IMG_0002.jpg",
            "IMG_0003.jpg",
            "IMG_0004.jpg",
            "IMG_0005.jpg"
        ]
    );
    assert_eq!(en.recent_paths, all[..RECENT_SHOWN], "点哪一行打开哪个路径");
    assert_eq!(en.content().recent.items, en.recent_labels);
    for s in [en.recent_title, en.recent_clear] {
        assert!(!has_cjk(s), "英文卡片里不该有汉字：{s}");
    }
    let zh = with_lang(Lang::Zh, || Words::new(&keymap, true, &all, false));
    assert_eq!((zh.recent_title, zh.recent_clear), ("最近打开", "清除"));
    // 不够五个就有几个列几个；一个也没有就没有这一节
    let two = with_lang(Lang::En, || Words::new(&keymap, true, &all[..2], false));
    assert_eq!(two.recent_labels.len(), 2);
    let none = words(Lang::En, &keymap, true);
    assert!(none.recent_labels.is_empty() && none.recent_paths.is_empty());
    assert!(none.content().recent.items.is_empty());
}

#[test]
fn a_recent_file_is_named_by_its_file_name_and_a_folder_by_its_own_name() {
    assert_eq!(
        recent_labels(&paths(&[
            "/photos/trip/IMG_0001.jpg",
            "/photos/2024 夏天/",
            "/photos/trip.zip"
        ])),
        ["IMG_0001.jpg", "2024 夏天", "trip.zip"]
    );
    // 没有末一段（根目录）就写整个路径
    assert_eq!(recent_labels(&paths(&["/"])), ["/"]);
    assert!(recent_labels(&[]).is_empty());
}

#[test]
fn names_that_look_alike_are_told_apart_by_their_folder_and_then_by_the_whole_path() {
    // 重名：各自加上一级文件夹的名字，不重名的不动
    assert_eq!(
        recent_labels(&paths(&[
            "/a/summer/IMG_1.jpg",
            "/a/other.jpg",
            "/a/winter/IMG_1.jpg"
        ])),
        ["summer › IMG_1.jpg", "other.jpg", "winter › IMG_1.jpg"]
    );
    // 一级文件夹的名字也一样：写完整路径（路径总是各不相同的）
    assert_eq!(
        recent_labels(&paths(&[
            "/a/trip/IMG_1.jpg",
            "/b/trip/IMG_1.jpg",
            "/c/x.jpg"
        ])),
        ["/a/trip/IMG_1.jpg", "/b/trip/IMG_1.jpg", "x.jpg"]
    );
    // 加了文件夹名之后恰好和别的名字撞上（第三个文件本来就叫“x › p.png”）：撞上的两个也分开，
    // 没撞上的那个不动
    assert_eq!(
        recent_labels(&paths(&["/a/x/p.png", "/b/y/p.png", "/c/x › p.png"])),
        ["/a/x/p.png", "y › p.png", "/c/x › p.png"]
    );
}

#[test]
fn clicking_a_row_opens_it_if_it_is_still_there_and_otherwise_forgets_it() {
    let list = paths(&["/photos/a.jpg", "/photos/b.jpg"]);
    let seen = std::cell::RefCell::new(Vec::new());
    let there = |p: &Path| {
        seen.borrow_mut().push(p.to_path_buf());
        true
    };
    assert_eq!(
        pick(&list, 1, there),
        Pick::Open(PathBuf::from("/photos/b.jpg"))
    );
    assert_eq!(*seen.borrow(), [PathBuf::from("/photos/b.jpg")]);
    assert_eq!(
        pick(&list, 0, |_| false),
        Pick::Gone("/photos/a.jpg".into())
    );
    // 画出来的名单没有这一行：什么也不做，也不去查磁盘
    assert_eq!(
        pick(&list, 2, |_| panic!("没有这一行，不该去查")),
        Pick::Nothing
    );
    assert_eq!(pick(&[], 0, |_| true), Pick::Nothing);
}

#[test]
fn the_preset_question_is_written_in_both_languages_only_when_asked() {
    let keymap = Keymap::defaults();
    for (lang, caption) in [
        (Lang::Zh, "第一次用：键位习惯选哪套？以后可在设置里改。"),
        (
            Lang::En,
            "First time here: pick a key style. You can change it later in Settings.",
        ),
    ] {
        let asked = with_lang(lang, || Words::new(&keymap, true, &[], true));
        let ask = asked.content().preset.expect("问的时候卡片上有这一问");
        assert_eq!(ask.caption, caption);
        assert!(!ask.general_name.is_empty() && !ask.general_desc.is_empty());
        assert!(!ask.vieas_name.is_empty() && !ask.vieas_desc.is_empty());
        for s in [
            ask.caption,
            ask.general_name,
            ask.general_desc,
            ask.vieas_name,
            ask.vieas_desc,
        ] {
            if lang == Lang::En {
                assert!(!has_cjk(s), "英文不该有汉字：{s}");
            }
        }
        // 不问就没有这一节
        let plain = with_lang(lang, || Words::new(&keymap, true, &[], false));
        assert!(plain.content().preset.is_none());
    }
}
