use super::*;
use crate::config::Config;
use crate::i18n::tests::has_cjk;
use crate::i18n::{lookup, with_lang, Lang};

/// 各系统的主修饰键在清单里的写法（默认键位里的 `Mod+` 就是它）。
fn primary() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+"
    } else {
        "Ctrl+"
    }
}

/// 按配置文件的写法排出的键位（默认键位再加上文件里写的）。
fn keymap_of(config: &str) -> Keymap {
    let cfg = Config::parse(config);
    assert_eq!(cfg.problems, Vec::<String>::new(), "测试里的配置要写对");
    let (keymap, problems) = Keymap::from_config(&cfg);
    assert_eq!(problems, Vec::<String>::new());
    keymap
}

fn group<'a>(list: &'a Sheet, title: &str) -> &'a Group {
    list.groups
        .iter()
        .find(|g| g.title == title)
        .unwrap_or_else(|| panic!("没有“{title}”这一组：{:?}", titles(list)))
}

fn titles(list: &Sheet) -> Vec<&str> {
    list.groups.iter().map(|g| g.title).collect()
}

/// 这一组里叫 `label` 的那一行的内容。
fn value<'a>(group: &'a Group, label: &str) -> Option<&'a str> {
    group
        .rows
        .iter()
        .find(|r| r.label == label)
        .map(|r| r.value.as_str())
}

#[test]
fn the_mouse_comes_first_because_it_is_what_new_users_miss() {
    let list = sheet(&Keymap::defaults());
    assert_eq!(list.groups[0].title, "鼠标");
    assert_eq!(
        titles(&list),
        [
            "鼠标",
            "翻页",
            "缩放与视图",
            "动画与多页",
            "编辑",
            "文件",
            "其他",
            "提示"
        ]
    );
}

#[test]
fn the_default_mouse_group_says_what_every_button_does() {
    let list = sheet(&Keymap::defaults());
    let mouse = group(&list, "鼠标");
    // 按住右键拖动可以滚动图像：最容易被错过的一条，必须写明
    assert_eq!(value(mouse, "右键拖动"), Some("滚动图像（图比窗口大时）"));
    assert_eq!(value(mouse, "左键拖动"), Some("移动窗口（全屏时滚动图像）"));
    assert_eq!(
        value(mouse, "放大"),
        Some(format!("滚轮向上  {}滚轮向上", primary()).as_str()),
        "不带修饰键的写在前面"
    );
    assert_eq!(
        value(mouse, "缩小"),
        Some(format!("滚轮向下  {}滚轮向下", primary()).as_str())
    );
    assert_eq!(value(mouse, "退出全屏 / 退出程序"), Some("左键双击"));
    assert_eq!(value(mouse, "弹出菜单"), Some("右键"));
    assert_eq!(value(mouse, "适应窗口 / 实际大小"), Some("中键"));
    assert_eq!(value(mouse, "上一张"), Some("侧键（后退）"));
    assert_eq!(value(mouse, "下一张"), Some("侧键（前进）"));
}

#[test]
fn the_mouse_rows_run_from_the_wheel_through_the_buttons_to_the_screen_edges() {
    let list = sheet(&Keymap::defaults());
    let labels: Vec<&str> = group(&list, "鼠标")
        .rows
        .iter()
        .map(|r| r.label.as_str())
        .collect();
    let region = format!("{}左键拖动", primary());
    let mut expected = vec![
        "左键拖动",
        "右键拖动",
        region.as_str(),
        "放大",
        "缩小",
        "退出全屏 / 退出程序",
        "弹出菜单",
        "适应窗口 / 实际大小",
        "上一张",
        "下一张",
        "拖进窗口",
        "指针碰到顶边",
        "指针到右上角",
    ];
    // 拖窗口的角来缩放：macOS 上没有
    if cfg!(not(target_os = "macos")) {
        expected.push("拖窗口的角");
    }
    assert_eq!(labels, expected);
}

#[test]
fn dragging_a_region_with_the_primary_key_is_listed_even_though_it_is_not_configurable() {
    let list = sheet(&Keymap::defaults());
    let mouse = group(&list, "鼠标");
    let label = format!("{}左键拖动", primary());
    let text = value(mouse, &label).expect("按住主修饰键拖左键是内置的");
    assert!(text.contains("放大到框里的区域"), "{text}");
    assert!(text.contains("Esc"), "取消的办法要写明：{text}");
}

#[test]
fn a_left_drag_bound_to_zoom_region_is_not_listed_twice() {
    let list = sheet_for("[keys]\n\"mouse:left-drag\" = \"zoom-region\"\n");
    let mouse = group(&list, "鼠标");
    assert_eq!(
        value(mouse, "左键拖动"),
        Some("拖出一个框，放大到框里的区域（拖的时候按 Esc 取消）")
    );
    assert_eq!(
        value(mouse, &format!("{}左键拖动", primary())),
        None,
        "同一句话不必说两遍"
    );
}

#[test]
fn keys_are_listed_in_the_order_they_were_bound_so_the_usual_one_comes_first() {
    let list = sheet(&Keymap::defaults());
    let go = group(&list, "翻页");
    assert_eq!(value(go, "上一张"), Some("←  PgUp  Backspace"));
    assert_eq!(value(go, "下一张"), Some("→  PgDn  Space"));
    assert_eq!(value(go, "第一张"), Some("Home"));
    assert_eq!(value(go, "最后一张"), Some("End"));
    let view = group(&list, "缩放与视图");
    assert_eq!(value(view, "全屏"), Some("Enter  F11"));
}

#[test]
fn trigger_names_put_the_plain_ones_first_and_the_ones_with_modifier_keys_after() {
    // 地方不够时露出来的是最直接的几种：滚轮缩放、+ 与 =，不是 Ctrl+ 的变体
    let keymap = Keymap::defaults();
    let names = trigger_names(&keymap.triggers_of(Action::ZoomIn));
    assert_eq!(&names[..3], ["滚轮向上", "+", "="], "{names:?}");
    let held = format!("{}滚轮向上", primary());
    let at = |name: &str| names.iter().position(|n| n == name);
    assert!(at(&held) > at("="), "{names:?}");
    assert!(at(&held).is_some(), "{names:?}");
    // 配置里的写法一处也不露出来
    assert!(
        names
            .iter()
            .all(|n| !n.contains("wheel:") && !n.contains("mouse:")),
        "{names:?}"
    );
    // 后来加的、不带修饰键的键，也排在带修饰键的前面；各档之内：鼠标在前，键盘照绑定的先后
    // （用户自己绑的在默认的前面，同别处一样）
    let keymap = keymap_of(
        "[keys]\n\"Ctrl+K\" = \"blur\"\n\"mouse:middle\" = \"blur\"\n\"Ctrl+mouse:left\" = \"blur\"\n\"F9\" = \"blur\"\n",
    );
    assert_eq!(
        trigger_names(&keymap.triggers_of(Action::Blur)),
        ["中键", "F9", "B", "Ctrl+左键", "Ctrl+K"]
    );
    // 配置里的写法也按同一个顺序排：第几个名字对第几个写法
    let specs: Vec<String> = ordered(&keymap.triggers_of(Action::Blur))
        .iter()
        .map(Trigger::spec)
        .collect();
    assert_eq!(specs.len(), 5, "{specs:?}");
    assert_eq!(specs[0], "mouse:middle");
    assert_eq!(specs[1], "F9");
    assert!(specs[3].ends_with("mouse:left"), "{specs:?}");
    // 没有绑的命令：什么也没有
    assert!(trigger_names(&[]).is_empty());
}

#[test]
fn only_the_keyboard_goes_in_the_keyboard_groups() {
    let list = sheet(&Keymap::defaults());
    for title in ["翻页", "缩放与视图", "动画与多页", "编辑", "文件", "其他"] {
        for row in &group(&list, title).rows {
            assert!(
                !row.value.contains("滚轮") && !row.value.contains("左键"),
                "“{}”：{}",
                row.label,
                row.value
            );
        }
    }
    // 退出全屏的 Esc 在“其他”里，它的鼠标写法（左键双击）在“鼠标”里
    assert_eq!(
        value(group(&list, "其他"), "退出全屏 / 退出程序"),
        Some("Esc")
    );
}

#[test]
fn a_rebound_key_shows_up_and_the_key_it_took_over_no_longer_does() {
    // 把 G 绑给裁剪，把 Space 从“下一张”上拿走
    let map = keymap_of("[keys]\n\"G\" = \"crop\"\n\"Space\" = \"\"\n");
    let list = sheet(&map);
    assert_eq!(
        value(group(&list, "编辑"), "裁剪"),
        Some("C  G"),
        "默认的 C 还在，新绑的接在后面"
    );
    assert_eq!(
        value(group(&list, "翻页"), "下一张"),
        Some("→  PgDn"),
        "取消了绑定的键不再列出"
    );
}

#[test]
fn a_command_without_any_key_leaves_the_list() {
    let map = keymap_of("[keys]\n\"Mod+P\" = \"\"\n");
    let list = sheet(&map);
    let files = group(&list, "文件");
    assert_eq!(value(files, "打印"), None);
    assert!(value(files, "另存为").is_some(), "别的命令不受影响");
}

#[test]
fn a_group_whose_commands_all_lost_their_keys_goes_too() {
    let map = keymap_of(
        "[keys]\n\"P\" = \"\"\n\",\" = \"\"\n\"<\" = \"\"\n\".\" = \"\"\n\">\" = \"\"\n\"Mod+Shift+E\" = \"\"\n",
    );
    let list = sheet(&map);
    assert!(
        !titles(&list).contains(&"动画与多页"),
        "{:?}",
        titles(&list)
    );
    assert_eq!(list.groups.first().map(|g| g.title), Some("鼠标"));
    assert_eq!(list.groups.last().map(|g| g.title), Some("提示"));
}

#[test]
fn swapped_or_disabled_drags_are_described_as_they_are() {
    let map = keymap_of(
        "[keys]\n\"mouse:left-drag\" = \"pan\"\n\"mouse:right-drag\" = \"move-window\"\n",
    );
    let list = sheet(&map);
    let mouse = group(&list, "鼠标");
    assert_eq!(value(mouse, "左键拖动"), Some("滚动图像（图比窗口大时）"));
    assert_eq!(value(mouse, "右键拖动"), Some("移动窗口（全屏时滚动图像）"));

    let map = keymap_of("[keys]\n\"mouse:left-drag\" = \"none\"\n");
    let list = sheet(&map);
    let mouse = group(&list, "鼠标");
    assert_eq!(value(mouse, "左键拖动"), None, "什么也不做的拖动不列");
    assert!(value(mouse, "右键拖动").is_some());
}

#[test]
fn a_mouse_binding_for_any_command_is_listed_in_that_commands_own_words() {
    // 写 `Mod+`（各系统的主修饰键）而不是 `Ctrl+`：macOS 上写明的 Ctrl 清单里就是 Ctrl，不是 Cmd
    let map = keymap_of("[keys]\n\"Mod+mouse:left\" = \"crop\"\n\"mouse:left\" = \"sepia\"\n");
    let list = sheet(&map);
    let mouse = group(&list, "鼠标");
    assert_eq!(
        value(mouse, "裁剪"),
        Some(format!("{}左键", primary()).as_str())
    );
    // 清单里没有专门写法的命令，退回命令表里的说明
    assert_eq!(value(mouse, &Action::Sepia.about()), Some("左键"));
    // 左键排在滚轮之后、双击之前
    let labels: Vec<&str> = mouse.rows.iter().map(|r| r.label.as_str()).collect();
    let at = |label: &str| labels.iter().position(|l| *l == label).unwrap();
    assert!(at("缩小") < at(&Action::Sepia.about()));
    assert!(at(&Action::Sepia.about()) < at("退出全屏 / 退出程序"));
}

#[test]
fn the_tips_name_the_keys_the_user_really_has() {
    let list = sheet(&Keymap::defaults());
    let tips = group(&list, "提示");
    assert_eq!(
        value(tips, "再看这一页"),
        Some("按 F1，或右键菜单里的“更多 → 操作一览”")
    );
    assert_eq!(value(tips, "关闭"), Some("Esc"));
    assert!(
        value(tips, "改键位").unwrap().starts_with("按 "),
        "{:?}",
        value(tips, "改键位")
    );

    // 用户把这一页绑到了自己的键上：说的是那个键
    let list = sheet_for("[keys]\n\"G\" = \"help\"\n");
    assert_eq!(
        value(group(&list, "提示"), "再看这一页"),
        Some("按 G，或右键菜单里的“更多 → 操作一览”")
    );
    // 键都取消了：只剩菜单这条路，不能说“按”什么
    let list = sheet_for("[keys]\n\"F1\" = \"\"\n\"?\" = \"\"\n\"Mod+,\" = \"\"\n");
    let tips = group(&list, "提示");
    assert_eq!(
        value(tips, "再看这一页"),
        Some("右键菜单里的“更多 → 操作一览”")
    );
    assert!(value(tips, "改键位")
        .unwrap()
        .starts_with("右键菜单里的“设置…”"));
}

#[test]
fn the_tips_say_how_to_make_pikna_the_default_viewer() {
    let list = sheet(&Keymap::defaults());
    let tip = value(group(&list, "提示"), "默认看图软件").expect("三个系统的右键菜单里都有这一项");
    assert!(tip.contains("更多 → 设为默认看图软件"), "{tip}");
    // Windows 上最后一步在系统设置页里，要说在哪里点；macOS 上归访达管，要说是访达；Linux 上点一下就设好了
    assert_eq!(tip.contains("设置页"), cfg!(windows), "{tip}");
    assert_eq!(tip.contains("访达"), cfg!(target_os = "macos"), "{tip}");
}

fn sheet_for(config: &str) -> Sheet {
    sheet(&keymap_of(config))
}

#[test]
fn no_row_is_empty_and_no_group_is_empty() {
    let list = sheet(&Keymap::defaults());
    for group in &list.groups {
        assert!(!group.rows.is_empty(), "“{}”是空的", group.title);
        assert!(group.plot.is_none());
        for row in &group.rows {
            assert!(
                !row.label.trim().is_empty(),
                "{group:?}",
                group = group.title
            );
            assert!(
                !row.value.trim().is_empty(),
                "“{}”那一行没有内容",
                row.label
            );
        }
    }
}

#[test]
fn every_command_the_list_names_exists_and_has_a_deliberate_short_name() {
    for (_, actions) in KEY_GROUPS {
        for &action in *actions {
            assert!(
                SHORT.iter().any(|(a, _)| *a == action),
                "{}：清单里没有专门的叫法，会露出命令表里那句长说明",
                action.name()
            );
        }
    }
    for (action, name) in SHORT {
        assert!(
            name.zh().chars().count() <= 11,
            "“{name}”（{}）太长：会把名称那一栏撑宽，挤占内容",
            action.name()
        );
    }
}

#[test]
fn a_command_is_listed_in_one_keyboard_group_only() {
    let mut seen = Vec::new();
    for (title, actions) in KEY_GROUPS {
        for &action in *actions {
            assert!(
                !seen.contains(&action),
                "{}在“{title}”之前已经列过了",
                action.name()
            );
            seen.push(action);
        }
    }
}

#[test]
fn the_only_default_keys_left_off_the_list_are_the_rare_ones() {
    // 默认有键盘按键的命令里，没进清单的只能是故意不列的（冷门命令）
    let keymap = Keymap::defaults();
    let list = sheet(&keymap);
    let listed: Vec<&str> = list
        .groups
        .iter()
        .flat_map(|g| g.rows.iter().map(|r| r.label.as_str()))
        .collect();
    let named: Vec<Action> = KEY_GROUPS
        .iter()
        .flat_map(|(_, actions)| actions.iter().copied())
        .collect();
    let left_out: Vec<&str> = Action::all()
        .filter(|a| !named.contains(a))
        .filter(|a| keymap.hint(*a).is_some())
        .map(Action::name)
        .collect();
    // 想加新命令的默认键时，到这里看看要不要让新手知道
    assert_eq!(
        left_out,
        [
            "pan-to-left",
            "pan-to-right",
            "pan-to-top",
            "pan-to-bottom",
            "levels",
            "tone",
            "balance",
            "blur",
            "sharpen",
            "posterize",
            "denoise",
            "soft-focus",
            "diffuse",
            "oil-paint",
            "color-filter",
            "replace-color",
            "grayscale",
            "sepia",
            "invert",
            "emboss",
            "edges",
            "equalize",
            "auto-levels",
            "select-all",
            "channel-prev",
            "sort-name",
            "sort-date",
            "sort-size",
            "sort-ext",
            "sort-created",
            "sort-taken",
            "sort-random",
            "sort-reverse",
            "edit-config",
            "set-default",
        ],
        "这些命令有默认键，却没有进清单；{listed:?}"
    );
}

// ───────────── 英文界面 ─────────────

/// 清单里所有的文字：组名、行名与内容。
fn all_text(list: &Sheet) -> Vec<&str> {
    let mut out = Vec::new();
    for group in &list.groups {
        out.push(group.title);
        for row in &group.rows {
            out.push(&row.label);
            out.push(&row.value);
        }
    }
    out
}

/// 几种有代表性的键位：默认的；这一页与设置的键都取消了（只剩菜单这条路的句子）；
/// 左键绑了命令（鼠标触发的八种叫法就全用上了）；拖动换了角色。
fn representative_keymaps() -> Vec<Keymap> {
    vec![
        Keymap::defaults(),
        keymap_of("[keys]\n\"F1\" = \"\"\n\"?\" = \"\"\n\"Mod+,\" = \"\"\n"),
        keymap_of("[keys]\n\"mouse:left\" = \"crop\"\n\"Mod+mouse:left\" = \"flip-h\"\n"),
        keymap_of(
            "[keys]\n\"mouse:left-drag\" = \"zoom-region\"\n\"mouse:right-drag\" = \"move-window\"\n",
        ),
        keymap_of("[keys]\n\"mouse:left-drag\" = \"pan\"\n"),
    ]
}

#[test]
fn the_english_sheet_has_no_chinese_left_in_it() {
    with_lang(Lang::En, || {
        for keymap in representative_keymaps() {
            let list = sheet(&keymap);
            for text in all_text(&list) {
                assert!(!has_cjk(text), "英文清单里留着汉字：{text:?}");
            }
        }
    });
}

#[test]
fn every_text_in_the_tables_has_an_english_translation() {
    // 清单里没出现的命令也不能漏：直接查表里的每一条
    let mut missing = Vec::new();
    let mut check = |zh: &str| {
        if lookup(Lang::En, zh).is_none() {
            missing.push(zh.to_string());
        }
    };
    for (title, _) in KEY_GROUPS {
        check(title.zh());
    }
    for (_, name) in SHORT {
        check(name.zh());
    }
    for (label, text) in FIXED_MOUSE {
        check(label.zh());
        check(text.zh());
    }
    check(ZOOM_REGION_TEXT.zh());
    assert_eq!(missing, Vec::<String>::new(), "这些原文没有英文译文");
}

#[test]
fn the_english_sheet_has_the_same_shape_as_the_chinese_one() {
    for keymap in representative_keymaps() {
        let zh = sheet(&keymap);
        let en = with_lang(Lang::En, || sheet(&keymap));
        assert_eq!(zh.groups.len(), en.groups.len());
        for (z, e) in zh.groups.iter().zip(&en.groups) {
            assert_eq!(z.rows.len(), e.rows.len(), "“{}”这一组的行数变了", z.title);
        }
        // 键盘那几组：按键本身不分语言，行的内容两边一样
        for (z, e) in zh.groups.iter().zip(&en.groups).skip(1) {
            if z.title == "提示" {
                continue;
            }
            let keys = |g: &Group| g.rows.iter().map(|r| r.value.clone()).collect::<Vec<_>>();
            assert_eq!(keys(z), keys(e), "“{}”里的按键不该随语言变", z.title);
        }
    }
}

#[test]
fn the_english_sheet_reads_right() {
    with_lang(Lang::En, || {
        let list = sheet(&Keymap::defaults());
        assert_eq!(
            titles(&list),
            [
                "Mouse",
                "Navigation",
                "Zoom & view",
                "Animation & pages",
                "Edit",
                "File",
                "Other",
                "Tips"
            ]
        );
        let mouse = group(&list, "Mouse");
        // 最容易被错过的一条
        assert_eq!(
            value(mouse, "Right-drag"),
            Some("Pan the image (when it is larger than the window)")
        );
        assert_eq!(
            value(mouse, "Left-drag"),
            Some("Move the window (pans the image in fullscreen)")
        );
        assert_eq!(
            value(mouse, "Zoom in"),
            Some(format!("Wheel up  {}Wheel up", primary()).as_str()),
            "不带修饰键的写在前面，修饰键的前缀照旧"
        );
        assert_eq!(
            value(mouse, "Exit fullscreen / Quit"),
            Some("Left double-click")
        );
        assert_eq!(value(mouse, "Show menu"), Some("Right click"));
        assert_eq!(value(mouse, "Fit / actual size"), Some("Middle click"));
        assert_eq!(value(mouse, "Previous image"), Some("Back button"));
        assert_eq!(value(mouse, "Next image"), Some("Forward button"));
        let region = format!("{}Left-drag", primary());
        let text = value(mouse, &region).expect("按住主修饰键拖左键是内置的");
        assert!(text.contains("zoom into that area"), "{text}");
        assert!(text.contains("Esc"), "取消的办法要写明：{text}");
        assert_eq!(
            value(group(&list, "Navigation"), "Previous image"),
            Some("←  PgUp  Backspace")
        );
    });
}

#[test]
fn a_sentence_that_names_a_menu_item_uses_the_translation_of_that_menu_item() {
    // 引导页让你去找的菜单项，叫法必须与菜单里的一致：句子里引用的是同一个原文
    let menu_item = |zh: &'static str| with_lang(Lang::En, || tr(zh));
    assert_eq!(menu_item("操作一览"), "Controls");
    with_lang(Lang::En, || {
        let list = sheet_for("[keys]\n\"F1\" = \"\"\n\"?\" = \"\"\n\"Mod+,\" = \"\"\n");
        let tips = group(&list, "Tips");
        let again = value(tips, "Show this page again").unwrap();
        assert!(again.contains("“More → Controls”"), "{again}");
        let change = value(tips, "Change keys").unwrap();
        assert!(change.contains("“Settings…”"), "{change}");
        assert!(change.contains("“Shortcuts”"), "{change}");

        let list = sheet(&Keymap::defaults());
        let again = value(group(&list, "Tips"), "Show this page again").unwrap();
        assert_eq!(
            again,
            "Press F1, or use “More → Controls” in the right-click menu"
        );
    });
}

#[test]
fn the_english_tip_for_the_default_viewer_names_the_menu_item_and_the_system() {
    with_lang(Lang::En, || {
        let list = sheet(&Keymap::defaults());
        let tip =
            value(group(&list, "Tips"), "Default viewer").expect("三个系统的右键菜单里都有这一项");
        assert!(tip.contains("More → Set as default viewer"), "{tip}");
        // Windows 上最后一步在系统设置页里；macOS 上归访达（Finder）管；Linux 上点一下就设好了
        assert_eq!(tip.contains("Windows"), cfg!(windows), "{tip}");
        assert_eq!(tip.contains("Finder"), cfg!(target_os = "macos"), "{tip}");
    });
}

#[test]
fn english_names_are_kept_short_enough_for_the_name_column() {
    // 名称那一栏最多占版面的五分之二，约 11.3 个字宽；中文名最多 11 个字刚好放下。
    // 西文字母平均约半个字宽，所以英文名最多 22 个字符；再长就会被省略号截断
    // （实测：27 个字符的 “Pointer in top-right corner” 被截成了 “top-… corner”）
    with_lang(Lang::En, || {
        let mut names: Vec<(&str, &str)> = SHORT.iter().map(|(a, n)| (a.name(), n.tr())).collect();
        names.extend(
            FIXED_MOUSE
                .iter()
                .map(|(label, _)| ("固定的鼠标操作", label.tr())),
        );
        for (what, name) in names {
            assert!(
                name.chars().count() <= 22,
                "“{name}”（{what}）太长：名称那一栏会把它截断"
            );
        }
    });
}

#[test]
fn the_alt_left_drag_row_shows_only_when_left_drag_is_not_move_window() {
    // vieas（默认）：左键拖动就是移窗口，Alt 行不重复出现
    let list = sheet(&Keymap::defaults());
    let mouse = group(&list, "鼠标");
    assert_eq!(value(mouse, "Alt+左键拖动"), None);
    // general：左键拖动是平移，Alt 行补出来
    let list = sheet(&Keymap::defaults_for(crate::keymap::Preset::General));
    let mouse = group(&list, "鼠标");
    assert_eq!(value(mouse, "左键拖动"), Some("滚动图像（图比窗口大时）"));
    assert_eq!(
        value(mouse, "Alt+左键拖动"),
        Some("移动窗口（全屏时滚动图像）")
    );
}
