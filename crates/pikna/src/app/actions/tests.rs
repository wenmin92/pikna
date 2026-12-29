use super::*;
use crate::app::EMPTY_WIN;
use crate::config::{Binding, DEFAULT_FONT_SIZE};
use crate::folder::Order;
use crate::ui::menu::Menu;
use crate::ui::toolbar;

fn tool(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.to_string(),
        run: "x".to_string(),
        key: None,
        line: 1,
    }
}

/// `items` 里（含子菜单）所有固定的动作，按出现的顺序。
fn actions_in(items: &[Item]) -> Vec<Action> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Act(a, _) => out.push(*a),
            Item::Sub(_, sub) => out.extend(actions_in(sub)),
            Item::Tools | Item::Sep => {}
        }
    }
    out
}

/// 右键菜单（含子菜单）里所有固定的动作，按出现的顺序。
fn menu_actions() -> Vec<Action> {
    actions_in(MENU)
}

/// 分隔线不在最前、最后，也不连着出现；子菜单同理。
fn assert_tidy(items: &[Item]) {
    assert!(matches!(items.first(), Some(i) if !matches!(i, Item::Sep)));
    assert!(matches!(items.last(), Some(i) if !matches!(i, Item::Sep)));
    assert!(items
        .windows(2)
        .all(|w| !(matches!(w[0], Item::Sep) && matches!(w[1], Item::Sep))));
    for item in items {
        if let Item::Sub(_, sub) = item {
            assert_tidy(sub);
        }
    }
}

fn build(
    look: &Look,
    keymap: &Keymap,
    tools: &[ToolSpec],
) -> (Vec<MenuEntry<'static>>, Vec<Action>) {
    let cx = MenuCx {
        look,
        keymap,
        tools,
    };
    let mut actions = Vec::new();
    let entries = build_menu(MENU, &cx, &mut actions);
    (entries, actions)
}

/// 按菜单项编号找它的标签、是否可用。
fn find(entries: &[MenuEntry], wanted: u32) -> Option<(String, bool)> {
    for e in entries {
        match e {
            MenuEntry::Item {
                id, label, enabled, ..
            } if *id == wanted => return Some((label.to_string(), *enabled)),
            MenuEntry::Submenu { items, .. } => {
                if let Some(found) = find(items, wanted) {
                    return Some(found);
                }
            }
            MenuEntry::Item { .. } | MenuEntry::Separator => {}
        }
    }
    None
}

/// 动作在菜单里的标签。
fn label_of(entries: &[MenuEntry], actions: &[Action], action: Action) -> String {
    let id = actions.iter().position(|a| *a == action).unwrap() as u32 + 1;
    find(entries, id).unwrap().0
}

/// 按名字找子菜单：这一层没有就往里一层一层找。
fn submenu<'a, 'e>(entries: &'a [MenuEntry<'e>], name: &str) -> Option<&'a [MenuEntry<'e>]> {
    entries.iter().find_map(|e| match e {
        MenuEntry::Submenu { label, items } if label == name => Some(items.as_slice()),
        MenuEntry::Submenu { items, .. } => submenu(items, name),
        MenuEntry::Item { .. } | MenuEntry::Separator => None,
    })
}

/// 菜单有几层：只有一排项是 1 层，里面再有子菜单就多一层。
fn depth(entries: &[MenuEntry]) -> usize {
    1 + entries
        .iter()
        .map(|e| match e {
            MenuEntry::Submenu { items, .. } => depth(items),
            MenuEntry::Item { .. } | MenuEntry::Separator => 0,
        })
        .max()
        .unwrap_or(0)
}

/// 配满了外部工具（最多的情形）。
fn all_the_tools() -> Vec<ToolSpec> {
    (0..MAX_TOOLS).map(|i| tool(&format!("工具{i}"))).collect()
}

fn binding(trigger: &str, command: &str) -> Binding {
    Binding {
        trigger: trigger.to_string(),
        command: command.to_string(),
        line: 1,
    }
}

#[test]
fn menu_lists_each_action_once_and_ends_with_exit() {
    let actions = menu_actions();
    for (i, a) in actions.iter().enumerate() {
        assert!(!actions[..i].contains(a), "{a:?} 在菜单里重复了");
    }
    assert_eq!(actions.last(), Some(&Action::Close));
}

#[test]
fn menu_separators_are_never_leading_trailing_or_doubled() {
    assert_tidy(MENU);
    for n in 0..=u8::MAX {
        if let Some(items) = bar_menu(n) {
            assert_tidy(items);
        }
    }
}

/// Issue #3：主菜单上直接点得到的只有这几项，其余都按用途收在子菜单里。改它是一个决定，不是顺手的事：
/// 项多了默认的小窗口就放不下（见下一个测试）。
#[test]
fn the_main_menu_holds_only_the_everyday_items_and_the_groups() {
    let direct: Vec<Action> = MENU
        .iter()
        .filter_map(|item| match item {
            Item::Act(action, _) => Some(*action),
            Item::Sub(..) | Item::Tools | Item::Sep => None,
        })
        .collect();
    assert_eq!(
        direct,
        [
            Action::Open,
            Action::Prev,
            Action::Next,
            Action::Fullscreen,
            Action::Copy,
            Action::Settings,
            Action::Close
        ]
    );
    let (entries, _) = build(&Look::default(), &Keymap::defaults(), &all_the_tools());
    let groups: Vec<&str> = entries
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Submenu { label, .. } => Some(label.as_ref()),
            MenuEntry::Item { .. } | MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        groups,
        [
            "翻页",
            "文件",
            "编辑",
            "视图",
            "图像",
            "工具",
            "外部工具",
            "更多"
        ]
    );
    // 最深也只到“主菜单 → 子菜单 → 子菜单”三层（翻页 → 排序、视图 → 缩放到、图像 → 对比参照）
    assert_eq!(depth(&entries), 3);
}

/// 默认的空窗口只有 640×480：主菜单、每个子菜单（含配满外部工具时）都要在里面放得下，不用滚动。
#[test]
fn the_menus_fit_the_default_empty_window_without_scrolling() {
    fn check(entries: &[MenuEntry], name: &str, win: (i32, i32)) {
        assert!(
            !Menu::open(entries, (0, 0), win, DEFAULT_FONT_SIZE).root_scrolls(),
            "“{name}”在 {win:?} 的窗口里放不下，要滚动才看得全"
        );
        for e in entries {
            if let MenuEntry::Submenu { label, items } = e {
                check(items, label, win);
            }
        }
    }
    let (width, height) = EMPTY_WIN;
    let win = (width as i32, height as i32);
    let (entries, _) = build(&Look::default(), &Keymap::defaults(), &all_the_tools());
    check(&entries, "主菜单", win);
}

#[test]
fn built_menu_numbers_items_in_order_and_nests_submenus() {
    let look = Look {
        has_picture: true,
        ..Look::default()
    };
    let (entries, actions) = build(&look, &Keymap::defaults(), &[]);
    assert_eq!(actions, menu_actions(), "编号与动作一一对应");
    fn ids(entries: &[MenuEntry], out: &mut Vec<u32>) {
        for e in entries {
            match e {
                MenuEntry::Item { id, .. } => out.push(*id),
                MenuEntry::Submenu { items, .. } => ids(items, out),
                MenuEntry::Separator => {}
            }
        }
    }
    let mut got = Vec::new();
    ids(&entries, &mut got);
    assert_eq!(got, (1..=actions.len() as u32).collect::<Vec<_>>());
    assert!(submenu(&entries, "编辑").is_some());
    assert!(
        submenu(&entries, "外部工具").is_none(),
        "没配置工具就没有这一项"
    );
}

#[test]
fn the_zoom_to_submenu_has_one_item_per_preset_labelled_with_its_percent() {
    let mut next = 0;
    for item in ZOOM_MENU {
        if let Item::Act(Action::ZoomTo(n), label) = item {
            assert_eq!(usize::from(*n), next, "序号该按档位依次排");
            let zoom = ZOOM_PRESETS[usize::from(*n)];
            assert_eq!(
                label.tr(),
                format!("{}%", zoom * 100.0),
                "第 {n} 档的标签对不上倍率"
            );
            next += 1;
        }
    }
    assert_eq!(next, ZOOM_PRESETS.len(), "每一档都要有菜单项");
    assert!(menu_actions().contains(&Action::ZoomTo(0)));
    // 越界的序号没有倍率可对：什么也不做（见 `run_at`）
    assert!(ZOOM_PRESETS.get(usize::from(u8::MAX)).is_none());
}

#[test]
fn the_zoom_to_submenu_is_greyed_out_without_a_picture_and_usable_with_one() {
    let enabled_in = |look: &Look| {
        let (entries, actions) = build(look, &Keymap::defaults(), &[]);
        let items = submenu(&entries, "缩放到").expect("主菜单里有“缩放到”");
        let mut states = Vec::new();
        for action in [
            Action::ZoomTo(0),
            Action::ZoomTo(2),
            Action::FitWidth,
            Action::FitHeight,
            Action::Fill,
        ] {
            let id = actions.iter().position(|a| *a == action).unwrap() as u32 + 1;
            assert!(find(items, id).is_some(), "{action:?} 该在“缩放到”里");
            states.push(find(items, id).unwrap().1);
        }
        states
    };
    assert_eq!(enabled_in(&Look::default()), [false; 5]);
    let with_picture = Look {
        has_picture: true,
        ..Look::default()
    };
    assert_eq!(enabled_in(&with_picture), [true; 5]);
}

#[test]
fn the_colour_picker_needs_a_picture_and_an_open_one_can_always_be_closed() {
    let picture = Look {
        has_picture: true,
        ..Look::default()
    };
    let usable = |look: Look| look.enabled(Action::PickColor);
    assert!(!usable(Look::default()), "没有图没东西可取");
    assert!(usable(picture));
    // 面板开着（画面是它的预览）、对比原图时不能开
    assert!(!usable(Look {
        tool_open: true,
        ..picture
    }));
    assert!(!usable(Look {
        compare_on: true,
        ..picture
    }));
    // 已经开着的，什么时候都关得掉
    let opened = [
        Look {
            pick_on: true,
            ..Look::default()
        },
        Look {
            pick_on: true,
            tool_open: true,
            ..picture
        },
        Look {
            pick_on: true,
            compare_on: true,
            ..picture
        },
    ];
    for (n, look) in opened.into_iter().enumerate() {
        assert!(usable(look), "第 {n} 种开着的状态关不掉");
    }
    // 菜单项上打勾，跟着开关走
    assert!(!picture.active(Action::PickColor));
    assert!(Look {
        pick_on: true,
        ..picture
    }
    .active(Action::PickColor));
    // 右键菜单里有它：有图时能点，没有图时灰着；默认键是 K
    let (entries, actions) = build(&picture, &Keymap::defaults(), &[]);
    let id = actions
        .iter()
        .position(|a| *a == Action::PickColor)
        .expect("右键菜单里要有“取色”") as u32
        + 1;
    assert_eq!(find(&entries, id).map(|(_, on)| on), Some(true));
    let (entries, _) = build(&Look::default(), &Keymap::defaults(), &[]);
    assert_eq!(find(&entries, id).map(|(_, on)| on), Some(false));
    let (entries, _) = build(&picture, &Keymap::defaults(), &[]);
    let (label, _) = find(&entries, id).unwrap();
    assert!(
        label.starts_with("取色\t"),
        "标签后面该接着快捷键提示：{label:?}"
    );
    assert!(label.ends_with('K'), "{label:?}");
}

#[test]
fn the_channel_view_needs_a_picture_and_an_open_one_can_always_be_left() {
    let picture = Look {
        has_picture: true,
        ..Look::default()
    };
    for action in [Action::ChannelNext, Action::ChannelPrev] {
        let usable = |look: Look| look.enabled(action);
        assert!(!usable(Look::default()), "没有图没东西可看");
        assert!(usable(picture));
        // 面板开着（画面是它的预览）、对比原图时不能开
        assert!(!usable(Look {
            tool_open: true,
            ..picture
        }));
        assert!(!usable(Look {
            compare_on: true,
            ..picture
        }));
        // 已经开着的，什么时候都退得回彩色
        for (n, look) in [
            Look {
                channel_on: true,
                ..Look::default()
            },
            Look {
                channel_on: true,
                tool_open: true,
                ..picture
            },
            Look {
                channel_on: true,
                compare_on: true,
                ..picture
            },
        ]
        .into_iter()
        .enumerate()
        {
            assert!(usable(look), "{action:?} 第 {n} 种开着的状态退不回去");
        }
        // 菜单项上打勾，跟着开关走
        assert!(!picture.active(action));
        assert!(Look {
            channel_on: true,
            ..picture
        }
        .active(action));
    }
    // 对比时灰着，原因说得清；面板开着时原因看得见（先关面板），不用说
    let comparing = Look {
        compare_on: true,
        ..picture
    };
    let why = disabled_reason(Action::ChannelNext, &comparing).expect("对比时该说原因");
    assert!(why.contains("对比"), "{why}");
    assert_eq!(disabled_reason(Action::ChannelNext, &picture), None);
    let panel = Look {
        tool_open: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::ChannelPrev, &panel), None);
    // 右键菜单里有“颜色通道”（下一个），倒着切的只有快捷键；默认键是 X 与 Shift+X
    let (entries, actions) = build(&picture, &Keymap::defaults(), &[]);
    let id = actions
        .iter()
        .position(|a| *a == Action::ChannelNext)
        .expect("右键菜单里要有“颜色通道”") as u32
        + 1;
    assert!(
        !actions.contains(&Action::ChannelPrev),
        "倒着切不进右键菜单"
    );
    let (label, enabled) = find(&entries, id).unwrap();
    assert!(enabled);
    assert!(
        label.starts_with("颜色通道\t") && label.ends_with('X'),
        "标签后面该接着快捷键提示：{label:?}"
    );
    let keys = Keymap::defaults();
    assert_eq!(keys.hint(Action::ChannelPrev).as_deref(), Some("Shift+X"));
    let (entries, _) = build(&Look::default(), &Keymap::defaults(), &[]);
    assert_eq!(find(&entries, id).map(|(_, on)| on), Some(false));
}

#[test]
fn every_toolbar_button_has_a_menu_entry() {
    let actions = menu_actions();
    for cell in toolbar::layout(4000, 14).cells {
        assert!(
            actions.contains(&cell.action),
            "{:?} 只有按钮没有菜单项",
            cell.action
        );
    }
}

#[test]
fn every_edit_bar_button_has_a_menu_entry_and_every_drop_down_a_menu() {
    let main = menu_actions();
    let lay = toolbar::layout_for(toolbar::Bar::Edit, 4000, 14);
    assert!(
        lay.cells.len() >= 10,
        "编辑视图的按钮该排得下：{:?}",
        lay.cells
    );
    for cell in lay.cells {
        match cell.action {
            Action::EditMenu(n) => assert!(bar_menu(n).is_some(), "下拉按钮 {n} 没有菜单"),
            other => assert!(main.contains(&other), "{other:?} 只有按钮没有菜单项"),
        }
    }
    assert!(bar_menu(u8::MAX).is_none());
}

#[test]
fn the_drop_down_menus_hold_only_what_the_main_menu_has_and_each_thing_once() {
    let main = menu_actions();
    let mut seen: Vec<Action> = Vec::new();
    for n in 0..=u8::MAX {
        let Some(items) = bar_menu(n) else {
            continue;
        };
        for a in actions_in(items) {
            assert!(main.contains(&a), "{a:?} 在下拉菜单里，右键菜单里却没有");
            assert!(!seen.contains(&a), "{a:?} 在几个下拉菜单里重复了");
            seen.push(a);
        }
    }
    assert!(!seen.is_empty());
}

#[test]
fn everything_in_the_edit_menu_can_be_reached_from_the_edit_bar() {
    let lay = toolbar::layout_for(toolbar::Bar::Edit, 4000, 14);
    let mut reachable: Vec<Action> = Vec::new();
    for cell in &lay.cells {
        reachable.push(cell.action);
        if let Action::EditMenu(n) = cell.action {
            reachable.extend(actions_in(bar_menu(n).unwrap()));
        }
    }
    for a in actions_in(EDIT_MENU) {
        assert!(
            reachable.contains(&a),
            "{a:?} 在“编辑”菜单里，编辑视图的工具栏上却够不着"
        );
    }
}

#[test]
fn menu_items_show_the_keys_from_the_keymap() {
    let (entries, actions) = build(&Look::default(), &Keymap::defaults(), &[]);
    let label = |a| label_of(&entries, &actions, a);
    assert_eq!(label(Action::Prev), "上一张\t←");
    assert_eq!(label(Action::Next), "下一张\t→");
    assert_eq!(label(Action::First), "第一张\tHome");
    assert_eq!(
        label(Action::Save),
        "另存为…\tCtrl+S".replace(
            "Ctrl",
            if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            }
        )
    );
    let mod_shift = if cfg!(target_os = "macos") {
        "Shift+Cmd+"
    } else {
        "Ctrl+Shift+"
    };
    assert_eq!(label(Action::Close), "退出\tEsc");
    assert_eq!(
        label(Action::Reveal),
        format!("在文件管理器中显示\t{mod_shift}O")
    );
    assert_eq!(label(Action::Grayscale), format!("黑白\t{mod_shift}G"));
    // Unbinding a command omits the shortcut tab suffix.
    let mut problems = Vec::new();
    let unbound = Keymap::configured(
        &[binding("Mod+Shift+O", "")],
        &[],
        &mut problems,
        crate::keymap::Preset::Vieas,
    );
    assert!(problems.is_empty());
    let (u_entries, u_actions) = build(&Look::default(), &unbound, &[]);
    assert_eq!(
        label_of(&u_entries, &u_actions, Action::Reveal),
        "在文件管理器中显示",
        "没有键就不带提示"
    );
}

#[test]
fn a_rebound_key_shows_up_in_the_menu() {
    let mut problems = Vec::new();
    let keymap = Keymap::configured(
        &[binding("N", "next"), binding("G", "grayscale")],
        &[],
        &mut problems,
        crate::keymap::Preset::Vieas,
    );
    assert!(problems.is_empty());
    let (entries, actions) = build(&Look::default(), &keymap, &[]);
    assert_eq!(label_of(&entries, &actions, Action::Next), "下一张\tN");
    assert_eq!(label_of(&entries, &actions, Action::Grayscale), "黑白\tG");
}

/// 菜单项编号对应的“已勾选”状态。
fn checked_of(entries: &[MenuEntry], wanted: u32) -> Option<bool> {
    entries.iter().find_map(|e| match e {
        MenuEntry::Item { id, checked, .. } if *id == wanted => Some(*checked),
        MenuEntry::Submenu { items, .. } => checked_of(items, wanted),
        MenuEntry::Item { .. } | MenuEntry::Separator => None,
    })
}

#[test]
fn the_slideshow_and_on_top_items_show_their_keys_and_state() {
    let look = Look {
        can_navigate: true,
        can_pin: true,
        slideshow_on: true,
        ..Look::default()
    };
    let (entries, actions) = build(&look, &Keymap::defaults(), &[]);
    let id = |a: Action| actions.iter().position(|x| *x == a).unwrap() as u32 + 1;
    let mod_key = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    assert_eq!(
        find(&entries, id(Action::Slideshow)),
        Some(("幻灯片\tF5".to_string(), true))
    );
    assert_eq!(checked_of(&entries, id(Action::Slideshow)), Some(true));
    assert_eq!(
        find(&entries, id(Action::OnTop)),
        Some((format!("窗口置顶\t{mod_key}+T"), true))
    );
    assert_eq!(checked_of(&entries, id(Action::OnTop)), Some(false));
    // 只有一张图、窗口系统不让置顶：两项都灰掉
    let (entries, actions) = build(&Look::default(), &Keymap::defaults(), &[]);
    let id = |a: Action| actions.iter().position(|x| *x == a).unwrap() as u32 + 1;
    assert!(!find(&entries, id(Action::Slideshow)).unwrap().1);
    assert!(!find(&entries, id(Action::OnTop)).unwrap().1);
}

#[test]
fn the_copy_items_are_greyed_out_without_something_to_copy() {
    let (image_key, file_key) = if cfg!(target_os = "macos") {
        // macOS 的修饰键顺序是 Ctrl、Option、Shift、Cmd（⇧⌘C），Shift 排在 Cmd 前面
        ("Cmd+C", "Shift+Cmd+C")
    } else {
        ("Ctrl+C", "Ctrl+Shift+C")
    };
    let at = |look: &Look| {
        let (entries, actions) = build(look, &Keymap::defaults(), &[]);
        let id = |a: Action| actions.iter().position(|x| *x == a).unwrap() as u32 + 1;
        (
            find(&entries, id(Action::Copy)).unwrap(),
            find(&entries, id(Action::CopyFile)).unwrap(),
        )
    };
    let (image, file) = at(&Look::default());
    assert_eq!(image, (format!("复制图像\t{image_key}"), false));
    assert_eq!(file, (format!("复制文件\t{file_key}"), false));
    let (image, file) = at(&Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        ..Look::default()
    });
    assert!(image.1 && file.1);
    // 压缩包里的一页：能复制画面，没有自己的文件可复制
    let (image, file) = at(&Look {
        has_picture: true,
        has_file: true,
        ..Look::default()
    });
    assert!(image.1 && !file.1);
}

#[test]
fn the_cut_and_properties_items_show_their_keys_and_follow_the_file_state() {
    let command = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    let properties = if cfg!(target_os = "macos") {
        "显示简介"
    } else {
        "属性…"
    };
    let at = |look: &Look| {
        let (entries, actions) = build(look, &Keymap::defaults(), &[]);
        let place = |a: Action| actions.iter().position(|x| *x == a).unwrap();
        // 剪切紧跟在复制文件后面，属性在“在文件管理器中显示”后面
        assert_eq!(place(Action::CutFile), place(Action::CopyFile) + 1);
        assert_eq!(place(Action::Properties), place(Action::Reveal) + 1);
        let find_one = |a: Action| find(&entries, place(a) as u32 + 1).unwrap();
        (find_one(Action::CutFile), find_one(Action::Properties))
    };
    let (cut, props) = at(&Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        ..Look::default()
    });
    assert_eq!(cut, (format!("剪切文件\t{command}+X"), true));
    assert_eq!(props, (format!("{properties}\tAlt+Enter"), true));
    // 压缩包里的一页：没有自己的文件可剪，属性看的是压缩包
    let (cut, props) = at(&Look {
        has_picture: true,
        has_file: true,
        ..Look::default()
    });
    assert!(!cut.1 && props.1);
    // 什么也没打开：都灰着
    let (cut, props) = at(&Look::default());
    assert!(!cut.1 && !props.1);
}

#[test]
fn the_print_item_follows_save_shows_its_key_and_needs_only_a_picture() {
    let (entries, actions) = build(&Look::default(), &Keymap::defaults(), &[]);
    let at = |a: Action| actions.iter().position(|x| *x == a).unwrap();
    // 另存为、覆盖保存挨着，打印紧跟在这一对后面
    assert_eq!(at(Action::SaveOver), at(Action::Save) + 1);
    assert_eq!(at(Action::Print), at(Action::SaveOver) + 1);
    let id = at(Action::Print) as u32 + 1;
    let mod_key = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    assert_eq!(
        find(&entries, id),
        Some((format!("{PRINT_LABEL}\t{mod_key}+P"), false))
    );
    // 有图就行：压缩包里的一页也能打
    let look = Look {
        has_picture: true,
        ..Look::default()
    };
    let (entries, _) = build(&look, &Keymap::defaults(), &[]);
    assert_eq!(find(&entries, id).map(|(_, on)| on), Some(true));
}

#[test]
fn the_save_over_item_needs_a_changed_loose_file_and_shows_its_key() {
    let (entries, actions) = build(&Look::default(), &Keymap::defaults(), &[]);
    let id = actions.iter().position(|a| *a == Action::SaveOver).unwrap() as u32 + 1;
    // 提示里修饰键的次序是 Ctrl、Shift、Alt、Cmd，所以 macOS 上写成 Alt+Cmd+S
    let label = if cfg!(target_os = "macos") {
        "覆盖保存\tAlt+Cmd+S".to_owned()
    } else {
        "覆盖保存\tCtrl+Alt+S".to_owned()
    };
    assert_eq!(find(&entries, id), Some((label.clone(), false)));
    let edited = Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        unsaved: true,
        ..Look::default()
    };
    let (entries, _) = build(&edited, &Keymap::defaults(), &[]);
    assert_eq!(find(&entries, id), Some((label.clone(), true)));
    // 没有改动：灰着
    let clean = Look {
        unsaved: false,
        ..edited
    };
    let (entries, _) = build(&clean, &Keymap::defaults(), &[]);
    assert_eq!(find(&entries, id), Some((label, false)));
}

#[test]
fn a_greyed_out_action_says_why_only_when_the_screen_does_not_show_it() {
    let picture = Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        ..Look::default()
    };
    let pasted = Look {
        has_file: false,
        loose_file: false,
        ..picture
    };
    let in_archive = Look {
        loose_file: false,
        ..picture
    };
    // 对比：图还没改过、也没定参照；改过了或者定了参照才有得比。话要短：小窗口里信息条只放得下一行
    let why = disabled_reason(Action::Compare, &picture).unwrap();
    assert!(why.contains("没改过") && why.contains("对比参照"), "{why}");
    assert!(why.chars().count() <= 18, "信息条在小窗口里放不下：{why}");
    let compared = Look {
        has_original: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::Compare, &compared), None);
    let referenced = Look {
        has_reference: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::Compare, &referenced), None);
    // 取消参照：没有参照才没得取消；有就能取消，也没什么好说的
    let why = disabled_reason(Action::ClearReference, &picture).unwrap();
    assert!(why.contains("参照"), "{why}");
    assert_eq!(disabled_reason(Action::ClearReference, &referenced), None);
    // 路径：压缩包里的与粘贴来的各有说法
    let in_archive_why = disabled_reason(Action::CopyPath, &in_archive).unwrap();
    let pasted_why = disabled_reason(Action::CopyPath, &pasted).unwrap();
    assert!(in_archive_why.contains("压缩包"), "{in_archive_why}");
    assert!(pasted_why.contains("粘贴"), "{pasted_why}");
    // 重新载入：压缩包里的图是能重新读的（读压缩包），只有粘贴来的不行
    assert_eq!(disabled_reason(Action::Reload, &in_archive), None);
    assert_eq!(disabled_reason(Action::Reload, &pasted), Some(pasted_why));
    // 覆盖保存：三种原因说得不一样，都指向“另存为”或说明没改动
    let clean = disabled_reason(Action::SaveOver, &picture).unwrap();
    let pasted = disabled_reason(Action::SaveOver, &pasted).unwrap();
    let archived = disabled_reason(Action::SaveOver, &in_archive).unwrap();
    assert!(clean.contains("没有改动"), "{clean}");
    assert!(
        pasted.contains("粘贴") && pasted.contains("另存为"),
        "{pasted}"
    );
    assert!(
        archived.contains("压缩包") && archived.contains("另存为"),
        "{archived}"
    );
    // 有改动、是普通文件：本来就是能存的，没有什么要解释
    let edited = Look {
        unsaved: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::SaveOver, &edited), None);
    // 面板开着：原因看得见（先关面板），不啰嗦
    let panel = Look {
        tool_open: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::SaveOver, &panel), None);
    // 倒序：随机洗出来的牌没有正倒之分，说一声；别的排序倒序是能用的，面板开着时原因看得见
    let shuffled = Look {
        sort: Order {
            key: SortKey::Random,
            reverse: false,
        },
        ..picture
    };
    let why = disabled_reason(Action::SortReverse, &shuffled).unwrap();
    assert!(why.contains("随机") && why.contains("换一种"), "{why}");
    assert_eq!(disabled_reason(Action::SortReverse, &picture), None);
    assert_eq!(
        disabled_reason(
            Action::SortReverse,
            &Look {
                tool_open: true,
                ..shuffled
            }
        ),
        None
    );
    // 文件列表：只有一张图时没有别的可转到，说一声；有的翻、或面板开着时不说
    let why = disabled_reason(Action::FileList, &picture).unwrap();
    assert!(why.contains("只有一张"), "{why}");
    let several = Look {
        can_navigate: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::FileList, &several), None);
    assert_eq!(disabled_reason(Action::FileList, &panel), None);
    // 取色：对比时说一声；平时能开、面板开着时原因看得见，不说
    let comparing = Look {
        compare_on: true,
        has_original: true,
        ..picture
    };
    let why = disabled_reason(Action::PickColor, &comparing).unwrap();
    assert!(why.contains("对比") && why.contains("这张图"), "{why}");
    assert_eq!(disabled_reason(Action::PickColor, &picture), None);
    assert_eq!(disabled_reason(Action::PickColor, &panel), None);
    // 导出全部帧：单张的图说“不是动画”，多页文档指到批量转换；动画本身没有什么要解释，面板开着时不说
    let why = disabled_reason(Action::ExportFrames, &picture).unwrap();
    assert!(why.contains("不是动画"), "{why}");
    let document = Look {
        animated: true,
        ..picture
    };
    let why = disabled_reason(Action::ExportFrames, &document).unwrap();
    assert!(why.contains("批量转换") && why.contains("all"), "{why}");
    let animation = Look {
        animated: true,
        is_animation: true,
        ..picture
    };
    assert_eq!(disabled_reason(Action::ExportFrames, &animation), None);
    assert_eq!(disabled_reason(Action::ExportFrames, &panel), None);
    // 没有图：什么都不说
    for action in [
        Action::Compare,
        Action::CopyPath,
        Action::Reload,
        Action::SaveOver,
        Action::FileList,
        Action::PickColor,
        Action::ExportFrames,
    ] {
        assert_eq!(
            disabled_reason(action, &Look::default()),
            None,
            "{action:?}"
        );
    }
    // 与这几件事无关的动作不说话
    assert_eq!(disabled_reason(Action::Delete, &pasted_look()), None);
}

#[test]
fn while_the_gallery_is_open_the_commands_it_stops_say_so_and_the_others_keep_their_own_words() {
    let open = Look {
        gallery_on: true,
        has_picture: true,
        has_file: true,
        loose_file: true,
        ..Look::default()
    };
    // 对着画面的命令停着：说是画廊的缘故（底栏上面的信息条里看得见）
    for action in [Action::Next, Action::Crop, Action::Copy, Action::Strip] {
        assert_eq!(
            disabled_reason(action, &open),
            Some(GALLERY_WHY.tr()),
            "{action:?}"
        );
    }
    assert!(GALLERY_WHY.tr().contains("画廊") && GALLERY_WHY.tr().contains("Esc"));
    // 画廊里还能用的命令不说这句；它们自己该说的话照旧
    assert_eq!(disabled_reason(Action::Escape, &open), None);
    assert_eq!(disabled_reason(Action::SortName, &open), None);
    // 文件类命令对着选中的那一格，能用就什么也不说
    for action in [
        Action::Delete,
        Action::Reveal,
        Action::Properties,
        Action::Rename,
    ] {
        assert_eq!(disabled_reason(action, &open), None, "{action:?}");
    }
    // 选中的是压缩包里的一格：改名与删除一样有一句自己的话
    let packed = Look {
        loose_file: false,
        ..open
    };
    let why = disabled_reason(Action::Rename, &packed).unwrap();
    assert!(why.contains("压缩包"), "{why}");
    // “放大”“缩小”在画廊里调缩略图的大小，不在停着的命令里
    assert_eq!(disabled_reason(Action::ZoomIn, &open), None);
    assert_eq!(disabled_reason(Action::ZoomOut, &open), None);
    let shuffled = Look {
        sort: Order {
            key: SortKey::Random,
            reverse: false,
        },
        ..open
    };
    let why = disabled_reason(Action::SortReverse, &shuffled).unwrap();
    assert!(why.contains("随机"), "{why}");
    // 画廊关着：这句话不会冒出来
    let shut = Look {
        gallery_on: false,
        ..open
    };
    assert_eq!(disabled_reason(Action::Delete, &shut), None);
    assert_eq!(disabled_reason(Action::Next, &shut), None);
}

#[test]
fn a_picture_inside_an_archive_cannot_be_deleted_or_copied_as_a_file_and_says_so() {
    // 平时看压缩包里的一张，和画廊里选中的是压缩包里的一格，是同一回事
    for gallery_on in [false, true] {
        let in_archive = Look {
            gallery_on,
            has_picture: true,
            has_file: true,
            loose_file: false,
            ..Look::default()
        };
        let why = disabled_reason(Action::Delete, &in_archive).unwrap();
        assert!(why.contains("压缩包") && why.contains("删除"), "{why}");
        for action in [Action::CopyFile, Action::CutFile] {
            let why = disabled_reason(action, &in_archive).unwrap();
            assert!(why.contains("压缩包") && why.contains("复制"), "{why}");
        }
        // 路径同理（原有的说法）；压缩包本身有文件，看属性与显示位置没什么要解释的
        let why = disabled_reason(Action::CopyPath, &in_archive).unwrap();
        assert!(why.contains("压缩包"), "{why}");
        assert_eq!(disabled_reason(Action::Reveal, &in_archive), None);
        assert_eq!(disabled_reason(Action::Properties, &in_archive), None);
        // 没有图（眼前的打不开）时，选中的仍是压缩包里的一格，同样要说
        let blind = Look {
            has_picture: false,
            ..in_archive
        };
        assert!(disabled_reason(Action::Delete, &blind).is_some());
    }
    // 磁盘上的文件、粘贴来的图：删除、复制文件用不着解释（后者根本没有文件，原因一眼看得出）
    let on_disk = Look {
        has_picture: true,
        has_file: true,
        loose_file: true,
        ..Look::default()
    };
    for action in [Action::Delete, Action::CopyFile, Action::CutFile] {
        assert_eq!(disabled_reason(action, &on_disk), None, "{action:?}");
        assert_eq!(disabled_reason(action, &pasted_look()), None, "{action:?}");
    }
}

/// 粘贴来的一张图的样子：有画面，没有文件。
fn pasted_look() -> Look {
    Look {
        has_picture: true,
        ..Look::default()
    }
}

#[test]
fn the_wallpaper_item_follows_the_file_manager_one_and_is_greyed_out_without_a_picture() {
    let (entries, actions) = build(&Look::default(), &Keymap::defaults(), &[]);
    let at = |a: Action| actions.iter().position(|x| *x == a).unwrap();
    // 文件管理器、属性、壁纸三项挨着：都是“对着磁盘上这个文件做的事”
    assert_eq!(at(Action::Properties), at(Action::Reveal) + 1);
    assert_eq!(at(Action::Wallpaper), at(Action::Properties) + 1);
    let id = at(Action::Wallpaper) as u32 + 1;
    let mod_shift = if cfg!(target_os = "macos") {
        "Shift+Cmd+"
    } else {
        "Ctrl+Shift+"
    };
    assert_eq!(
        find(&entries, id),
        Some((format!("设为桌面壁纸\t{mod_shift}W"), false)),
        "壁纸项带默认快捷键提示"
    );

    let look = Look {
        has_picture: true,
        ..Look::default()
    };
    let (entries, _) = build(&look, &Keymap::defaults(), &[]);
    assert_eq!(find(&entries, id).map(|(_, on)| on), Some(true));
}

#[test]
fn external_tools_get_their_own_submenu_after_the_fixed_items() {
    let tools = [tool("画图"), tool("GIMP")];
    let look = Look {
        has_file: true,
        tool_count: 2,
        ..Look::default()
    };
    let (entries, actions) = build(&look, &Keymap::defaults(), &tools);
    let sub = submenu(&entries, "外部工具").expect("有外部工具就该有子菜单");
    assert_eq!(sub.len(), 2);
    let tool_ids: Vec<u32> = actions
        .iter()
        .enumerate()
        .filter(|(_, a)| matches!(a, Action::Tool(_)))
        .map(|(i, _)| i as u32 + 1)
        .collect();
    assert_eq!(tool_ids.len(), 2);
    assert_eq!(actions[tool_ids[0] as usize - 1], Action::Tool(0));
    assert_eq!(actions[tool_ids[1] as usize - 1], Action::Tool(1));
    assert_eq!(
        find(&entries, tool_ids[0]),
        Some(("画图".to_string(), true))
    );
    assert_eq!(
        find(&entries, tool_ids[1]),
        Some(("GIMP".to_string(), true))
    );
    assert_eq!(actions.last(), Some(&Action::Close), "退出仍在最后");
}

#[test]
fn external_tools_are_greyed_out_without_a_file_and_show_their_keys() {
    let tools = [ToolSpec {
        key: Some("Ctrl+E".to_string()),
        ..tool("画图")
    }];
    let mut problems = Vec::new();
    let keymap = Keymap::configured(&[], &tools, &mut problems, crate::keymap::Preset::Vieas);
    assert!(problems.is_empty());
    let (entries, actions) = build(&Look::default(), &keymap, &tools);
    let id = actions.iter().position(|a| *a == Action::Tool(0)).unwrap() as u32 + 1;
    assert_eq!(
        find(&entries, id),
        Some(("画图\tCtrl+E".to_string(), false))
    );
}

#[test]
fn only_eight_external_tools_are_listed() {
    let tools: Vec<ToolSpec> = (0..11).map(|i| tool(&format!("工具{i}"))).collect();
    let (_, actions) = build(&Look::default(), &Keymap::defaults(), &tools);
    let count = actions
        .iter()
        .filter(|a| matches!(a, Action::Tool(_)))
        .count();
    assert_eq!(count, MAX_TOOLS);
}

#[test]
fn tool_names_cannot_break_the_menu_label() {
    assert_eq!(tool_label("a\tb & c", false), "a b & c");
    assert_eq!(tool_label("a\tb & c", true), "a b && c");
}

#[test]
fn a_label_gets_its_hint_after_a_tab_only_when_there_is_one() {
    assert_eq!(with_hint("打开", Some("O".into())), "打开\tO");
    assert_eq!(with_hint("打开", None), "打开");
}
