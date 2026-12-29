use winit::keyboard::NativeKey;

use super::*;
use crate::config::Config;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

const CTRL: Mods = Mods {
    ctrl: true,
    ..Mods::NONE
};
const SHIFT: Mods = Mods {
    shift: true,
    ..Mods::NONE
};
/// 默认设置里写成 `Mod+…` 的，在各系统上实际对应的修饰键。
const PRIMARY: Mods = Mods::primary();

fn key(c: char, mods: Mods) -> Trigger {
    Trigger::Key(KeyName::Char(c), mods)
}

fn named(n: NamedKey, mods: Mods) -> Trigger {
    Trigger::Key(KeyName::Named(n), mods)
}

fn spec(text: &str) -> Spec {
    parse_spec(text).unwrap_or_else(|why| panic!("{text}：{why}"))
}

fn trigger(text: &str) -> Trigger {
    match spec(text) {
        Spec::Trigger(t) => t,
        Spec::Drag(b) => panic!("{text} 是拖动 {b:?}"),
    }
}

fn binding(trigger: &str, command: &str, line: usize) -> Binding {
    Binding {
        trigger: trigger.to_string(),
        command: command.to_string(),
        line,
    }
}

// ---------- 命令名 ----------

#[test]
fn every_action_has_a_unique_name_that_reads_back() {
    let all: Vec<Action> = Action::all().collect();
    assert_eq!(all.len(), FIXED.len() + MAX_TOOLS);
    for (i, a) in all.iter().enumerate() {
        assert_eq!(Action::from_name(a.name()), Some(*a), "{}", a.name());
        assert!(!a.about().is_empty(), "{} 没有说明", a.name());
        assert!(
            a.name()
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{} 不是小写加连字符",
            a.name()
        );
        for b in &all[..i] {
            assert_ne!(a, b);
            assert_ne!(a.name(), b.name(), "名字重复");
        }
    }
    assert_eq!(Action::Tool(0).name(), "tool1");
    assert_eq!(Action::Tool(7).name(), "tool8");
}

#[test]
fn names_ignore_case_and_surrounding_spaces() {
    assert_eq!(Action::from_name(" Zoom-In "), Some(Action::ZoomIn));
    assert_eq!(Action::from_name("EXIT"), Some(Action::Close));
    assert_eq!(Action::from_name("zoom in"), None);
    assert_eq!(Action::from_name(""), None);
    assert_eq!(Action::from_name("tool9"), None);
}

#[test]
fn every_fixed_command_is_in_exactly_one_group() {
    let mut seen: Vec<Action> = Vec::new();
    for (title, actions) in GROUPS {
        assert!(!title.tr().is_empty());
        assert!(!actions.is_empty(), "{title} 是空的");
        for action in *actions {
            assert!(
                !seen.contains(action),
                "{} 出现在不止一个组里",
                action.name()
            );
            seen.push(*action);
        }
    }
    for action in FIXED {
        assert!(seen.contains(action), "{} 没有归到任何组", action.name());
    }
    assert_eq!(seen.len(), FIXED.len());
    // 组名彼此不同，设置窗口里才分得清
    let mut titles: Vec<&str> = GROUPS.iter().map(|(t, _)| t.tr()).collect();
    titles.sort_unstable();
    titles.dedup();
    assert_eq!(titles.len(), GROUPS.len());
}

// ---------- 写法 ----------

#[test]
fn single_characters_are_case_insensitive_keys() {
    assert_eq!(trigger("S"), key('s', Mods::NONE));
    assert_eq!(trigger("s"), key('s', Mods::NONE));
    assert_eq!(trigger("1"), key('1', Mods::NONE));
    assert_eq!(trigger("é"), key('é', Mods::NONE));
    assert_eq!(trigger("+"), key('+', Mods::NONE));
    assert_eq!(trigger("-"), key('-', Mods::NONE));
    assert_eq!(trigger("="), key('=', Mods::NONE));
}

#[test]
fn named_keys_and_their_aliases() {
    assert_eq!(trigger("Right"), named(NamedKey::ArrowRight, Mods::NONE));
    assert_eq!(
        trigger("arrowright"),
        named(NamedKey::ArrowRight, Mods::NONE)
    );
    assert_eq!(trigger("PageDown"), named(NamedKey::PageDown, Mods::NONE));
    assert_eq!(trigger("pgdn"), named(NamedKey::PageDown, Mods::NONE));
    assert_eq!(trigger("ESC"), named(NamedKey::Escape, Mods::NONE));
    assert_eq!(trigger("Return"), named(NamedKey::Enter, Mods::NONE));
    assert_eq!(trigger("space"), named(NamedKey::Space, Mods::NONE));
    assert_eq!(trigger("F11"), named(NamedKey::F11, Mods::NONE));
    assert_eq!(trigger("f1"), named(NamedKey::F1, Mods::NONE));
    assert_eq!(trigger("Menu"), named(NamedKey::ContextMenu, Mods::NONE));
    assert_eq!(trigger("Del"), named(NamedKey::Delete, Mods::NONE));
}

#[test]
fn a_lone_alt_is_a_key_and_still_a_modifier_before_a_plus() {
    // 不带 `+`：单按一下 Alt；带 `+`：Alt 是修饰键
    assert_eq!(trigger("Alt"), Trigger::bare_alt());
    assert_eq!(trigger("alt"), Trigger::bare_alt());
    assert_eq!(trigger("Alt"), named(NamedKey::Alt, Mods::NONE));
    let alt = Mods {
        alt: true,
        ..Mods::NONE
    };
    assert_eq!(trigger("Alt+Enter"), named(NamedKey::Enter, alt));
    assert_eq!(trigger("Alt+x"), key('x', alt));
    // 写回配置的写法能读回同一个触发
    assert_eq!(trigger(&Trigger::bare_alt().spec()), Trigger::bare_alt());
    assert_eq!(Trigger::bare_alt().spec(), "Alt");
}

#[test]
fn pressing_alt_itself_never_fires_anything_by_key_press() {
    // 按下 Alt 这个键（带着 alt 修饰）翻出来的触发，与“单按 Alt”的触发不同：
    // 单按 Alt 是在松开时由 app 层判定后专门查表的
    let pressed = Trigger::from_key(
        &Key::Named(NamedKey::Alt),
        Mods {
            alt: true,
            ..Mods::NONE
        },
    )
    .unwrap();
    assert_ne!(pressed, Trigger::bare_alt());
}

#[test]
fn a_bare_alt_is_left_alone_by_default_on_every_system_but_can_be_bound() {
    // 别的程序的全局快捷键（Alt+A 之类）会让这里只看到 Alt 按下又松开：默认不能拿它弹菜单
    assert_eq!(Keymap::defaults().get(&Trigger::bare_alt()), None);
    // 想要的话和别的绑定一样，写进配置
    let mut problems = Vec::new();
    let keymap = Keymap::configured(
        &[binding("Alt", "menu", 1)],
        &[],
        &mut problems,
        Preset::Vieas,
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(keymap.get(&Trigger::bare_alt()), Some(Action::ShowMenu));
    // 绑过又想取消，命令写成空串
    let keymap = Keymap::configured(
        &[binding("Alt", "menu", 1), binding("Alt", "", 2)],
        &[],
        &mut problems,
        Preset::Vieas,
    );
    assert_eq!(keymap.get(&Trigger::bare_alt()), None);
}

#[test]
fn modifiers_combine_in_any_order_and_case() {
    let both = Mods {
        ctrl: true,
        shift: true,
        ..Mods::NONE
    };
    assert_eq!(trigger("Ctrl+Shift+Z"), key('z', both));
    assert_eq!(trigger("shift+CTRL+z"), key('z', both));
    assert_eq!(trigger("Control+Z"), key('z', CTRL));
    let alt = Mods {
        alt: true,
        ..Mods::NONE
    };
    assert_eq!(trigger("Alt+Enter"), named(NamedKey::Enter, alt));
    assert_eq!(trigger("Option+Enter"), named(NamedKey::Enter, alt));
    let logo = Mods {
        logo: true,
        ..Mods::NONE
    };
    assert_eq!(trigger("Cmd+Q"), key('q', logo));
    assert_eq!(trigger("Super+Q"), key('q', logo));
    assert_eq!(trigger("Win+Q"), key('q', logo));
}

#[test]
fn mod_is_the_platform_primary_modifier() {
    let expected = if cfg!(target_os = "macos") {
        key(
            's',
            Mods {
                logo: true,
                ..Mods::NONE
            },
        )
    } else {
        key('s', CTRL)
    };
    assert_eq!(trigger("Mod+S"), expected);
    assert_eq!(trigger("Mod+S"), key('s', PRIMARY));
}

#[test]
fn a_plus_sign_can_be_the_key_itself() {
    assert_eq!(trigger("Ctrl++"), key('+', CTRL));
    assert_eq!(trigger("Mod++"), key('+', PRIMARY));
    assert_eq!(trigger("+"), key('+', Mods::NONE));
}

#[test]
fn shift_does_not_count_for_punctuation_but_does_for_letters_and_digits() {
    // + 在多数键盘上要按着 Shift 才打得出来，所以不论写不写 Shift 都一样
    assert_eq!(trigger("Shift++"), key('+', Mods::NONE));
    assert_eq!(trigger("Ctrl+Shift++"), key('+', CTRL));
    assert_eq!(trigger("Shift+Z"), key('z', SHIFT));
    assert_eq!(trigger("Shift+1"), key('1', SHIFT));
    // 具名键的 Shift 当然算
    assert_eq!(trigger("Shift+F10"), named(NamedKey::F10, SHIFT));
}

#[test]
fn mouse_and_wheel_triggers() {
    assert_eq!(
        trigger("mouse:left"),
        Trigger::Click(Button::Left, Mods::NONE)
    );
    assert_eq!(
        trigger("Mouse:Right"),
        Trigger::Click(Button::Right, Mods::NONE)
    );
    assert_eq!(
        trigger("mouse:middle"),
        Trigger::Click(Button::Middle, Mods::NONE)
    );
    assert_eq!(
        trigger("mouse:back"),
        Trigger::Click(Button::Back, Mods::NONE)
    );
    assert_eq!(
        trigger("mouse:forward"),
        Trigger::Click(Button::Forward, Mods::NONE)
    );
    assert_eq!(
        trigger("mouse:left-double"),
        Trigger::DoubleClick(Mods::NONE)
    );
    assert_eq!(
        trigger("Ctrl+mouse:left"),
        Trigger::Click(Button::Left, CTRL)
    );
    assert_eq!(
        trigger("Shift+mouse:left-double"),
        Trigger::DoubleClick(SHIFT)
    );
    assert_eq!(trigger("wheel:up"), Trigger::Wheel(Wheel::Up, Mods::NONE));
    assert_eq!(
        trigger("Ctrl+wheel:down"),
        Trigger::Wheel(Wheel::Down, CTRL)
    );
}

#[test]
fn drags_are_their_own_kind_of_spec() {
    assert_eq!(spec("mouse:left-drag"), Spec::Drag(Button::Left));
    assert_eq!(spec("mouse:right-drag"), Spec::Drag(Button::Right));
}

#[test]
fn bad_specs_say_what_is_wrong() {
    let why = |text: &str| parse_spec(text).unwrap_err();
    assert!(why("").contains("缺少"));
    assert!(why("Ctrl+").contains("缺少"));
    assert!(why("Banana").contains("不认识的按键"));
    assert!(why("Foo+S").contains("修饰键"));
    assert!(why("mouse:purple").contains("鼠标键"));
    assert!(why("mouse:right-double").contains("左键"));
    assert!(why("mouse:middle-drag").contains("左键和右键"));
    assert!(why("Ctrl+mouse:left-drag").contains("修饰键"));
    assert!(why("mouse:left-hold").contains("double"));
    assert!(why("wheel:sideways").contains("up"));
    assert!(why("F13").contains("不认识的按键"));
}

// ---------- 按键事件 ----------

#[test]
fn key_events_become_triggers() {
    let ch = |s: &str| Key::Character(s.into());
    assert_eq!(
        Trigger::from_key(&ch("s"), Mods::NONE),
        Some(key('s', Mods::NONE))
    );
    // Caps Lock 或 Shift 让字母变大写：统一成小写，Shift 另算
    assert_eq!(
        Trigger::from_key(&ch("S"), Mods::NONE),
        Some(key('s', Mods::NONE))
    );
    assert_eq!(
        Trigger::from_key(
            &ch("Z"),
            Mods {
                ctrl: true,
                shift: true,
                ..Mods::NONE
            }
        ),
        Some(key(
            'z',
            Mods {
                ctrl: true,
                shift: true,
                ..Mods::NONE
            }
        ))
    );
    // Shift+= 打出 +：Shift 不算
    assert_eq!(
        Trigger::from_key(&ch("+"), SHIFT),
        Some(key('+', Mods::NONE))
    );
    assert_eq!(
        Trigger::from_key(&Key::Named(NamedKey::ArrowRight), Mods::NONE),
        Some(named(NamedKey::ArrowRight, Mods::NONE))
    );
    assert_eq!(
        Trigger::from_key(&Key::Named(NamedKey::F10), SHIFT),
        Some(named(NamedKey::F10, SHIFT))
    );
    // 认不出的
    assert_eq!(Trigger::from_key(&ch("ab"), Mods::NONE), None);
    assert_eq!(Trigger::from_key(&ch(""), Mods::NONE), None);
    assert_eq!(Trigger::from_key(&Key::Dead(None), Mods::NONE), None);
    assert_eq!(
        Trigger::from_key(&Key::Unidentified(NativeKey::Unidentified), Mods::NONE),
        None
    );
}

#[test]
fn modifier_states_translate_to_mods() {
    let state = ModifiersState::CONTROL | ModifiersState::SHIFT;
    assert_eq!(
        Mods::from(state),
        Mods {
            ctrl: true,
            shift: true,
            ..Mods::NONE
        }
    );
    assert_eq!(Mods::from(ModifiersState::empty()), Mods::NONE);
    assert_eq!(
        Mods::from(ModifiersState::ALT | ModifiersState::SUPER),
        Mods {
            alt: true,
            logo: true,
            ..Mods::NONE
        }
    );
}

#[test]
fn mouse_buttons_translate() {
    assert_eq!(Button::from_winit(MouseButton::Left), Some(Button::Left));
    assert_eq!(Button::from_winit(MouseButton::Back), Some(Button::Back));
    assert_eq!(Button::from_winit(MouseButton::Other(7)), None);
}

// ---------- 默认设置 ----------

#[test]
fn alt_with_an_arrow_pans_and_adding_the_primary_key_goes_all_the_way() {
    let map = Keymap::defaults();
    let alt = Mods {
        alt: true,
        ..Mods::NONE
    };
    let primary_alt = Mods {
        alt: true,
        ..PRIMARY
    };
    for (key, step, edge) in [
        (NamedKey::ArrowLeft, Action::PanLeft, Action::PanToLeft),
        (NamedKey::ArrowRight, Action::PanRight, Action::PanToRight),
        (NamedKey::ArrowUp, Action::PanUp, Action::PanToTop),
        (NamedKey::ArrowDown, Action::PanDown, Action::PanToBottom),
    ] {
        assert_eq!(map.get(&named(key, alt)), Some(step), "{key:?}");
        assert_eq!(map.get(&named(key, primary_alt)), Some(edge), "{key:?}");
        // 单按方向键还是翻页与缩放，不受影响
        assert!(
            matches!(
                map.get(&named(key, Mods::NONE)),
                Some(Action::Prev | Action::Next | Action::ZoomIn | Action::ZoomOut)
            ),
            "{key:?}"
        );
        // 两个键都说得出来（菜单、设置里的快捷键页要显示）
        assert!(map.hint(step).is_some(), "{step:?}");
        assert!(map.hint(edge).is_some(), "{edge:?}");
    }
    // 命令名也读得回来：配置里写 pan-down 就是向下平移
    assert_eq!(Action::from_name("pan-down"), Some(Action::PanDown));
    assert_eq!(
        Action::from_name("pan-to-bottom"),
        Some(Action::PanToBottom)
    );
}

#[test]
fn the_defaults_keep_the_original_hand_feel() {
    let map = Keymap::defaults();
    let at = |t: Trigger| map.get(&t);
    let none = Mods::NONE;
    // 来自改成可重映射之前写死的键位
    assert_eq!(at(named(NamedKey::Escape, none)), Some(Action::Escape));
    assert_eq!(at(named(NamedKey::Enter, none)), Some(Action::Fullscreen));
    assert_eq!(at(named(NamedKey::F11, none)), Some(Action::Fullscreen));
    assert_eq!(at(named(NamedKey::F5, none)), Some(Action::Slideshow));
    for k in [NamedKey::ArrowRight, NamedKey::PageDown, NamedKey::Space] {
        assert_eq!(at(named(k, none)), Some(Action::Next), "{k:?}");
    }
    for k in [NamedKey::ArrowLeft, NamedKey::PageUp, NamedKey::Backspace] {
        assert_eq!(at(named(k, none)), Some(Action::Prev), "{k:?}");
    }
    assert_eq!(at(named(NamedKey::Home, none)), Some(Action::First));
    assert_eq!(at(named(NamedKey::End, none)), Some(Action::Last));
    // 删除只绑一个键，而且要单按：Shift+Delete 之类留给用户自己想怎么配就怎么配
    assert_eq!(at(named(NamedKey::Delete, none)), Some(Action::Delete));
    assert_eq!(
        at(named(
            NamedKey::Delete,
            Mods {
                shift: true,
                ..none
            }
        )),
        None
    );
    // 老式的剪贴板键：Shift+Insert 粘贴、Ctrl+Insert 复制（单按 Insert 不做事）
    let shift = Mods {
        shift: true,
        ..none
    };
    assert_eq!(at(named(NamedKey::Insert, shift)), Some(Action::Paste));
    assert_eq!(at(named(NamedKey::Insert, PRIMARY)), Some(Action::Copy));
    assert_eq!(at(named(NamedKey::Insert, none)), None);
    // 属性：Alt+Enter（资源管理器的习惯），与单按 Enter 的全屏各管各的
    let alt = Mods { alt: true, ..none };
    assert_eq!(at(named(NamedKey::Enter, alt)), Some(Action::Properties));
    assert_eq!(at(named(NamedKey::ArrowUp, none)), Some(Action::ZoomIn));
    assert_eq!(at(named(NamedKey::ArrowDown, none)), Some(Action::ZoomOut));
    let primary_shift = Mods {
        shift: true,
        ..PRIMARY
    };
    for (c, mods, action) in [
        ('s', PRIMARY, Action::Save),
        ('t', none, Action::Convert),
        ('t', PRIMARY, Action::OnTop),
        ('c', PRIMARY, Action::Copy),
        ('c', primary_shift, Action::CopyFile),
        ('x', PRIMARY, Action::CutFile),
        ('i', PRIMARY, Action::Properties),
        // 与单按的 V（上下翻转）各管各的
        ('v', PRIMARY, Action::Paste),
        ('z', primary_shift, Action::Redo),
        ('z', PRIMARY, Action::Undo),
        ('y', PRIMARY, Action::Redo),
        ('l', none, Action::RotateLeft),
        ('r', none, Action::RotateRight),
        ('r', PRIMARY, Action::Resize),
        ('c', none, Action::Crop),
        ('a', none, Action::Adjust),
        ('b', none, Action::Blur),
        ('s', none, Action::Sharpen),
        ('h', none, Action::FlipH),
        ('v', none, Action::FlipV),
        ('+', none, Action::ZoomIn),
        ('=', none, Action::ZoomIn),
        ('-', none, Action::ZoomOut),
        ('_', none, Action::ZoomOut),
        ('1', none, Action::Actual),
        ('0', none, Action::Fit),
        ('f', none, Action::Fit),
        ('i', none, Action::Info),
        ('e', none, Action::Exif),
        ('o', none, Action::Open),
        ('o', PRIMARY, Action::Open),
        ('g', none, Action::FileList),
        ('q', none, Action::Close),
    ] {
        assert_eq!(at(key(c, mods)), Some(action), "{c:?} {mods:?}");
    }
    // 鼠标与滚轮
    assert_eq!(at(Trigger::DoubleClick(none)), Some(Action::Escape));
    assert_eq!(
        at(Trigger::Click(Button::Right, none)),
        Some(Action::ShowMenu)
    );
    assert_eq!(at(Trigger::Click(Button::Middle, none)), Some(Action::Fit));
    assert_eq!(at(Trigger::Wheel(Wheel::Up, none)), Some(Action::ZoomIn));
    assert_eq!(
        at(Trigger::Wheel(Wheel::Down, PRIMARY)),
        Some(Action::ZoomOut)
    );
    assert_eq!(map.drag(Button::Left), DragRole::MoveWindow);
    assert_eq!(map.drag(Button::Right), DragRole::Pan);
    // 单击左键默认什么也不做
    assert_eq!(at(Trigger::Click(Button::Left, none)), None);
}

#[test]
fn rename_is_f2_and_batch_rename_is_shift_f2() {
    let map = Keymap::defaults();
    let shift = Mods {
        shift: true,
        ..Mods::NONE
    };
    assert_eq!(
        map.get(&named(NamedKey::F2, Mods::NONE)),
        Some(Action::Rename)
    );
    assert_eq!(
        map.get(&named(NamedKey::F2, shift)),
        Some(Action::BatchRename)
    );
    assert_eq!(map.hint(Action::BatchRename).as_deref(), Some("Shift+F2"));
}

#[test]
fn every_default_trigger_reads_back_from_its_own_spec() {
    let map = Keymap::defaults();
    assert!(!map.order.is_empty());
    for b in &map.order {
        assert_eq!(
            parse_spec(&b.trigger.spec()),
            Ok(Spec::Trigger(b.trigger)),
            "{}",
            b.trigger.spec()
        );
    }
}

#[test]
fn no_trigger_is_listed_twice_in_the_defaults() {
    let mut seen = Vec::new();
    for (text, _) in DEFAULTS {
        let s = spec(text);
        assert!(!seen.contains(&s), "{text} 重复了");
        seen.push(s);
    }
}

#[test]
fn every_fixed_action_has_a_default_shortcut() {
    let map = Keymap::defaults();
    for &action in FIXED {
        assert!(
            map.hint(action).is_some(),
            "Action `{}` is missing a default keyboard shortcut",
            action.name()
        );
    }
}

// ---------- 用户的改动 ----------

fn configured(bindings: &[Binding]) -> (Keymap, Vec<String>) {
    let mut problems = Vec::new();
    let map = Keymap::configured(bindings, &[], &mut problems, Preset::Vieas);
    (map, problems)
}

#[test]
fn a_user_binding_replaces_the_default_one() {
    let (map, problems) = configured(&[binding("Space", "fullscreen", 3)]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        map.get(&named(NamedKey::Space, Mods::NONE)),
        Some(Action::Fullscreen)
    );
    // 别的没动
    assert_eq!(
        map.get(&named(NamedKey::ArrowRight, Mods::NONE)),
        Some(Action::Next)
    );
}

#[test]
fn an_empty_command_removes_a_binding() {
    let (map, problems) = configured(&[binding("Q", "", 1), binding("mouse:left-double", "", 2)]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(map.get(&key('q', Mods::NONE)), None);
    assert_eq!(map.get(&Trigger::DoubleClick(Mods::NONE)), None);
    assert_eq!(map.hint(Action::Fit).as_deref(), Some("F"));
    let (map, _) = configured(&[
        binding("F", "", 1),
        binding("0", "", 2),
        binding("Mod+0", "", 3),
    ]);
    assert_eq!(map.hint(Action::Fit), None, "菜单上也不再显示已经取消的键");
}

#[test]
fn removing_a_binding_that_was_never_there_is_fine() {
    let (map, problems) = configured(&[binding("Ctrl+Alt+F9", "", 1)]);
    assert!(problems.is_empty());
    assert_eq!(
        map.get(&named(
            NamedKey::F9,
            Mods {
                ctrl: true,
                alt: true,
                ..Mods::NONE
            }
        )),
        None
    );
}

#[test]
fn drag_roles_can_be_swapped() {
    let (map, problems) = configured(&[
        binding("mouse:left-drag", "pan", 1),
        binding("mouse:right-drag", "move-window", 2),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(map.drag(Button::Left), DragRole::Pan);
    assert_eq!(map.drag(Button::Right), DragRole::MoveWindow);
    let (map, _) = configured(&[binding("mouse:left-drag", "none", 1)]);
    assert_eq!(map.drag(Button::Left), DragRole::Nothing);
    let (map, _) = configured(&[binding("mouse:left-drag", "", 1)]);
    assert_eq!(map.drag(Button::Left), DragRole::Nothing, "空串也是不拖");
}

#[test]
fn a_drag_can_be_made_to_zoom_into_a_region() {
    let (map, problems) = configured(&[
        binding("mouse:left-drag", "zoom-region", 1),
        binding("mouse:right-drag", "Zoom-Region", 2),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(map.drag(Button::Left), DragRole::ZoomRegion);
    assert_eq!(map.drag(Button::Right), DragRole::ZoomRegion, "不分大小写");
    assert_eq!(DragRole::ZoomRegion.name(), "zoom-region");
    // 名字能原样读回来
    assert_eq!(
        DragRole::from_name(DragRole::ZoomRegion.name()),
        Some(DragRole::ZoomRegion)
    );
}

#[test]
fn a_bad_drag_command_names_the_roles_that_exist() {
    let (_, problems) = configured(&[binding("mouse:left-drag", "fly", 6)]);
    assert_eq!(problems.len(), 1, "{problems:#?}");
    for name in ["move-window", "pan", "zoom-region", "none"] {
        assert!(problems[0].contains(name), "{}", problems[0]);
    }
}

#[test]
fn the_primary_modifier_is_what_the_region_drag_waits_for() {
    assert_eq!(
        Mods::primary(),
        if cfg!(target_os = "macos") {
            Mods {
                logo: true,
                ..Mods::NONE
            }
        } else {
            Mods {
                ctrl: true,
                ..Mods::NONE
            }
        }
    );
}

#[test]
fn problems_name_the_line_and_the_bad_part_and_the_rest_still_applies() {
    let (map, problems) = configured(&[
        binding("Banana", "next", 4),
        binding("N", "no-such-command", 5),
        binding("mouse:left-drag", "fly", 6),
        binding("G", "info", 7),
    ]);
    assert_eq!(problems.len(), 3, "{problems:#?}");
    assert!(problems[0].starts_with("第 4 行") && problems[0].contains("Banana"));
    assert!(problems[1].starts_with("第 5 行") && problems[1].contains("no-such-command"));
    assert!(problems[1].contains("pikna keys"));
    assert!(problems[2].starts_with("第 6 行") && problems[2].contains("fly"));
    assert_eq!(map.get(&key('g', Mods::NONE)), Some(Action::Info));
    assert_eq!(map.get(&key('n', Mods::NONE)), None);
}

#[test]
fn a_tool_can_carry_its_own_shortcut() {
    let tools = [
        ToolSpec {
            name: "A".into(),
            run: "a".into(),
            key: Some("Ctrl+E".into()),
            line: 10,
        },
        ToolSpec {
            name: "B".into(),
            run: "b".into(),
            key: None,
            line: 14,
        },
        ToolSpec {
            name: "C".into(),
            run: "c".into(),
            key: Some("Nonsense".into()),
            line: 18,
        },
    ];
    let mut problems = Vec::new();
    let map = Keymap::configured(&[], &tools, &mut problems, Preset::Vieas);
    assert_eq!(map.get(&key('e', CTRL)), Some(Action::Tool(0)));
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("第 18 行"), "{}", problems[0]);
}

#[test]
fn a_user_binding_can_start_a_tool_by_name() {
    let (map, problems) = configured(&[binding("F2", "tool2", 1)]);
    assert!(problems.is_empty());
    assert_eq!(
        map.get(&named(NamedKey::F2, Mods::NONE)),
        Some(Action::Tool(1))
    );
}

// ---------- 菜单上的提示 ----------

#[test]
fn menu_hints_show_the_first_default_key_of_each_action() {
    let map = Keymap::defaults();
    let hint = |a| map.hint(a).unwrap_or_default();
    assert_eq!(hint(Action::Next), "→");
    assert_eq!(hint(Action::Prev), "←");
    assert_eq!(hint(Action::ZoomIn), "+");
    assert_eq!(hint(Action::ZoomOut), "-");
    assert_eq!(hint(Action::Fit), "F");
    assert_eq!(hint(Action::Actual), "1");
    assert_eq!(hint(Action::Open), "O");
    assert_eq!(hint(Action::Save), format!("{}S", PRIMARY.prefix()));
    assert_eq!(hint(Action::Fullscreen), "Enter");
    assert_eq!(hint(Action::Convert), "T");
    let mod_shift = if cfg!(target_os = "macos") {
        "Shift+Cmd+"
    } else {
        "Ctrl+Shift+"
    };
    assert_eq!(hint(Action::Reveal), format!("{mod_shift}O"));
    assert_eq!(hint(Action::Tool(0)), "", "没有键的动作没有提示");
}

#[test]
fn the_exit_hint_follows_the_escape_key_until_that_is_unbound() {
    // 不在全屏时 Esc 就是退出，菜单上的“退出”标 Esc（和 Vieas 一样）
    assert_eq!(
        Keymap::defaults().hint(Action::Close).as_deref(),
        Some("Esc")
    );
    let (map, _) = configured(&[binding("Escape", "", 1)]);
    assert_eq!(map.hint(Action::Close).as_deref(), Some("Q"));
    let (map, _) = configured(&[binding("Escape", "", 1), binding("Q", "", 2)]);
    assert_eq!(map.hint(Action::Close), None);
    // 用户专门给“退出”绑的键最优先
    let (map, _) = configured(&[binding("Ctrl+W", "exit", 1)]);
    assert_eq!(map.hint(Action::Close).as_deref(), Some("Ctrl+W"));
}

#[test]
fn a_users_own_key_wins_the_menu_hint() {
    let (map, _) = configured(&[binding("N", "next", 1), binding("M", "next", 2)]);
    assert_eq!(
        map.hint(Action::Next).as_deref(),
        Some("M"),
        "用户绑的里面取最后一条"
    );
    // 鼠标触发不会出现在菜单提示里
    let (map, _) = configured(&[binding("mouse:left", "tool1", 1)]);
    assert_eq!(map.hint(Action::Tool(0)), None);
}

#[test]
fn rebinding_a_default_key_moves_its_hint_with_it() {
    // Space 本来是“下一张”，改给“全屏”之后，“下一张”的提示还是 →（它自己的键没动）
    let (map, _) = configured(&[binding("Space", "fullscreen", 1)]);
    assert_eq!(map.hint(Action::Next).as_deref(), Some("→"));
    // 全屏有了两个键，提示用用户绑的
    assert_eq!(map.hint(Action::Fullscreen).as_deref(), Some("Space"));
}

// ---------- 模板与命令表 ----------

#[test]
fn the_template_is_a_valid_config_that_changes_nothing_until_uncommented() {
    let cfg = Config::parse(&template());
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert!(cfg.keys.is_empty());
    assert!(cfg.tools.is_empty());
    assert!(!cfg.single_instance);
}

#[test]
fn uncommenting_every_binding_in_the_template_gives_the_same_keymap() {
    let text: String = template()
        .lines()
        .map(|l| {
            l.strip_prefix("# \"")
                .map_or_else(|| l.to_string(), |rest| format!("\"{rest}"))
        })
        .map(|l| l + "\n")
        .collect();
    let cfg = Config::parse(&text);
    assert_eq!(cfg.problems, Vec::<String>::new());
    assert_eq!(cfg.keys.len(), DEFAULTS.len());
    let mut problems = Vec::new();
    let from_template = Keymap::configured(&cfg.keys, &[], &mut problems, Preset::Vieas);
    assert!(problems.is_empty(), "{problems:?}");
    let defaults = Keymap::defaults();
    assert_eq!(from_template.map, defaults.map);
    assert_eq!(from_template.drags, defaults.drags);
}

#[test]
fn the_template_offers_a_commented_custom_theme_example() {
    let text = template();
    for line in [
        "# [[theme]]",
        "# name = ",
        "# base = \"light\"",
        "# accent = ",
        "#rrggbbaa",
    ] {
        assert!(text.contains(line), "模板里没有 {line}");
    }
    // 示例仍是注释：模板本身不该凭空多出一套主题
    assert!(Config::parse(&text).themes.is_empty());
}

#[test]
fn the_template_documents_every_command() {
    let text = template();
    for action in Action::all() {
        assert!(text.contains(action.name()), "模板里没有 {}", action.name());
    }
}

/// 模板里设置窗口与 `pikna config set` 要靠着找的行：`[节]` 标题与 `# 名字 = 值` 的示例行（不带行尾的说明；
/// 外部工具示例里的 `name` 是个人起的名字，不比值）。说明可以随语言变，这些行不能变，顺序也不能变。
fn template_skeleton(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('[') {
            out.push(line.to_string());
            continue;
        }
        let Some((name, value)) = line.strip_prefix("# ").and_then(|r| r.split_once(" = ")) else {
            continue;
        };
        // 示例行的名字是一个词；说明文字里碰巧有“ = ”的不算
        if name.contains(' ') {
            continue;
        }
        let value = value.split(" # ").next().unwrap_or(value).trim_end();
        out.push(if name == "name" {
            name.to_string()
        } else {
            format!("{name} = {value}")
        });
    }
    out
}

#[test]
fn every_language_of_the_template_has_the_same_lines_to_edit() {
    let zh = template_skeleton(&template());
    // 没认错：11 个节标题，加上每个设置与每个默认绑定的示例行
    assert!(zh.len() > 100, "{}", zh.len());
    let en = template_skeleton(&with_lang(Lang::En, template));
    for (i, (zh, en)) in zh.iter().zip(&en).enumerate() {
        assert_eq!(en, zh, "第 {i} 个要找的行不一样");
    }
    assert_eq!(en.len(), zh.len());
}

#[test]
fn the_english_template_is_a_valid_config_without_chinese_left_over() {
    with_lang(Lang::En, || {
        let text = template();
        let cfg = Config::parse(&text);
        assert_eq!(cfg.problems, Vec::<String>::new());
        assert!(cfg.keys.is_empty() && cfg.tools.is_empty());
        for action in Action::all() {
            assert!(text.contains(action.name()), "模板里没有 {}", action.name());
        }
        let left: Vec<&str> = text.lines().filter(|l| has_cjk(l)).collect();
        assert!(left.is_empty(), "{left:#?}");
    });
}

#[test]
fn about_substitutes_the_platforms_bin_name_in_both_languages() {
    // every action: no `{trash}` residue survives, in either language
    for action in Action::all() {
        assert!(
            !action.about().contains("{trash}"),
            "{}：{}",
            action.name(),
            action.about()
        );
    }
    // the delete description names the platform's bin: 回收站/废纸篓 in zh, Trash/Recycle Bin in en
    let zh = Action::Delete.about();
    assert!(zh.contains(crate::platform::trash::trash_name()), "{zh}");
    with_lang(Lang::En, || {
        let en = Action::Delete.about();
        assert!(en.contains(crate::platform::trash::trash_name()), "{en}");
        assert!(!en.contains("回收站") && !en.contains("废纸篓"), "{en}");
    });
}

#[test]
fn commands_their_groups_and_the_listing_have_english_text() {
    with_lang(Lang::En, || {
        for action in Action::all() {
            assert!(
                !has_cjk(&action.about()),
                "{}：{}",
                action.name(),
                action.about()
            );
        }
        for (title, _) in GROUPS {
            assert!(!has_cjk(title.tr()), "{}", title.zh());
        }
        let text = listing(&Keymap::defaults());
        let left: Vec<&str> = text.lines().filter(|l| has_cjk(l)).collect();
        assert!(left.is_empty(), "{left:#?}");
        assert!(text.starts_with("Command "), "{text}");
    });
}

#[test]
fn the_listing_shows_each_command_with_its_triggers() {
    let text = listing(&Keymap::defaults());
    for action in Action::all() {
        assert!(text.contains(action.name()), "{}", action.name());
    }
    let next = text.lines().find(|l| l.starts_with("next ")).unwrap();
    assert!(
        next.contains("Right") && next.contains("Space") && next.contains("mouse:forward"),
        "{next}"
    );
    // 没绑任何触发的命令也列出来，让人知道可以绑
    let reveal = text.lines().find(|l| l.starts_with("reveal")).unwrap();
    assert!(reveal.contains("在文件管理器中显示"));
}

// ---------- 从读好的配置生成 ----------

#[test]
fn from_config_merges_both_kinds_of_problems_in_line_order() {
    let cfg = Config::parse(
        "nonsense\n[keys]\n\"G\" = \"grayscale\"\n\"X\" = \"nope\"\n\"Banana\" = \"next\"\n",
    );
    let (map, problems) = Keymap::from_config(&cfg);
    // 第 1 行是文件本身的语法错误，第 4、5 行是绑定里读不懂的
    let lines: Vec<usize> = problems.iter().map(|p| line_of(p)).collect();
    assert_eq!(lines, [1, 4, 5], "{problems:#?}");
    assert_eq!(map.get(&key('g', Mods::NONE)), Some(Action::Grayscale));
}

#[test]
fn a_clean_config_has_no_problems_and_the_defaults_apply() {
    let (map, problems) = Keymap::from_config(&Config::default());
    assert!(problems.is_empty());
    assert_eq!(map.get(&key('q', Mods::NONE)), Some(Action::Close));
}

#[test]
fn a_problem_without_a_line_number_sorts_first() {
    assert_eq!(line_of("读不了配置文件 x：被拒绝"), 0);
    assert_eq!(line_of("第 12 行：甲"), 12);
    assert_eq!(line_of("第 x 行"), 0);
}

#[test]
fn problems_are_sorted_by_line_in_english_too() {
    with_lang(Lang::En, || {
        let cfg = Config::parse(
            "nonsense\n[keys]\n\"G\" = \"grayscale\"\n\"X\" = \"nope\"\n\"Banana\" = \"next\"\n",
        );
        let (_, problems) = Keymap::from_config(&cfg);
        let lines: Vec<usize> = problems.iter().map(|p| line_of(p)).collect();
        assert_eq!(lines, [1, 4, 5], "{problems:#?}");
        assert!(problems[0].starts_with("Line 1: "), "{problems:#?}");
        assert_eq!(line_of("Cannot read the config file x: refused"), 0);
        for p in &problems {
            assert!(!has_cjk(p), "{p}");
        }
    });
}

#[test]
fn every_way_a_binding_can_be_wrong_is_explained_in_english_too() {
    with_lang(Lang::En, || {
        let specs = [
            ("Banana", "next"),
            ("Foo+X", "next"),
            ("", "next"),
            ("X", "nope"),
            ("wheel:sideways", "next"),
            ("mouse:thumb", "next"),
            ("mouse:right-double", "next"),
            ("Ctrl+mouse:left-drag", "pan"),
            ("mouse:middle-drag", "pan"),
            ("mouse:left-click", "next"),
            ("mouse:left-drag", "next"),
        ];
        let bindings: Vec<Binding> = specs
            .iter()
            .enumerate()
            .map(|(i, (spec, command))| binding(spec, command, i + 1))
            .collect();
        let (_, problems) = configured(&bindings);
        assert!(problems.len() >= specs.len() - 1, "{problems:#?}");
        for p in &problems {
            assert!(!has_cjk(p), "{p}");
        }
    });
}

// ---------- 键位预设（#29） ----------

#[test]
fn both_presets_apply_cleanly_and_share_the_keyboard() {
    for preset in [Preset::Vieas, Preset::General] {
        // defaults_for 里 apply 失败会直接 panic：能建出来就是没有冲突、没有写错的行
        let map = Keymap::defaults_for(preset);
        assert_eq!(map.preset(), preset);
        // 键盘绑定两套相同：抽查几个方向键、功能键与字母键
        assert_eq!(
            map.get(&named(NamedKey::ArrowRight, Mods::NONE)),
            Some(Action::Next),
            "{preset:?}"
        );
        assert_eq!(
            map.get(&key('c', Mods::NONE)),
            Some(Action::Crop),
            "{preset:?}"
        );
        assert_eq!(
            map.get(&named(NamedKey::F11, Mods::NONE)),
            Some(Action::Fullscreen),
            "{preset:?}"
        );
        // 右键拖动两套都是平移
        assert_eq!(map.drag(Button::Right), DragRole::Pan, "{preset:?}");
    }
}

#[test]
fn the_two_presets_differ_only_in_left_drag_and_double_click() {
    let vieas = Keymap::defaults_for(Preset::Vieas);
    assert_eq!(vieas.drag(Button::Left), DragRole::MoveWindow);
    assert_eq!(
        vieas.get(&trigger("mouse:left-double")),
        Some(Action::Escape)
    );
    let general = Keymap::defaults_for(Preset::General);
    assert_eq!(general.drag(Button::Left), DragRole::Pan);
    assert_eq!(
        general.get(&trigger("mouse:left-double")),
        Some(Action::Fullscreen)
    );
    // 逐行对比：两套表只有这两处不同（表生成自同一份 DEFAULTS，顺序一致）
    let v = table(Preset::Vieas);
    let g = table(Preset::General);
    assert_eq!(v.len(), g.len());
    let diffs: Vec<_> = v
        .iter()
        .zip(g.iter())
        .filter(|(a, b)| a != b)
        .map(|(a, _)| a.0)
        .collect();
    assert_eq!(diffs, ["mouse:left-double", "mouse:left-drag"]);
}

#[test]
fn user_bindings_layer_over_the_general_preset() {
    let mut problems = Vec::new();
    // 用户把左键拖动改回移窗口：压住 general 的平移
    let map = Keymap::configured(
        &[binding("mouse:left-drag", "move-window", 1)],
        &[],
        &mut problems,
        Preset::General,
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(map.drag(Button::Left), DragRole::MoveWindow);
    // 双击没动过，仍是 general 的全屏
    assert_eq!(
        map.get(&trigger("mouse:left-double")),
        Some(Action::Fullscreen)
    );
    // 取消双击：写成空串，general 那一行也被揭掉
    let map = Keymap::configured(
        &[binding("mouse:left-double", "", 1)],
        &[],
        &mut problems,
        Preset::General,
    );
    assert_eq!(map.get(&trigger("mouse:left-double")), None);
}

#[test]
fn the_preset_line_in_config_is_not_a_binding() {
    let cfg = Config::parse("[keys]\npreset = \"general\"\n");
    assert_eq!(cfg.keys_preset.as_deref(), Some("general"));
    assert!(cfg.keys.is_empty(), "preset 不该进绑定列表");
    assert!(cfg.problems.is_empty(), "{:?}", cfg.problems);
    let (map, problems) = Keymap::from_config(&cfg);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(map.preset(), Preset::General);
    assert_eq!(map.drag(Button::Left), DragRole::Pan);
}

#[test]
fn an_unknown_preset_name_is_reported_and_falls_back_to_vieas() {
    let cfg = Config::parse("[keys]\npreset = \"dvorak\"\n");
    assert_eq!(cfg.keys_preset, None);
    assert_eq!(cfg.problems.len(), 1);
    assert!(cfg.problems[0].contains("vieas"), "{}", cfg.problems[0]);
    assert!(
        cfg.problems[0].starts_with("第 2 行"),
        "{}",
        cfg.problems[0]
    );
    let (map, _) = Keymap::from_config(&cfg);
    assert_eq!(map.preset(), Preset::Vieas);
    assert_eq!(map.drag(Button::Left), DragRole::MoveWindow);
}

#[test]
fn a_missing_preset_line_means_vieas() {
    // 升级上来的老配置没有这一行：行为与从前逐比特一致（#6 的决定）
    let cfg = Config::parse("[keys]\n\"Q\" = \"exit\"\n");
    assert_eq!(cfg.keys_preset, None);
    let (map, _) = Keymap::from_config(&cfg);
    assert_eq!(map.preset(), Preset::Vieas);
    assert_eq!(map.drag(Button::Left), DragRole::MoveWindow);
    assert_eq!(map.get(&trigger("mouse:left-double")), Some(Action::Escape));
}

#[test]
fn preset_names_round_trip() {
    assert_eq!(Preset::from_name("vieas"), Some(Preset::Vieas));
    assert_eq!(Preset::from_name("general"), Some(Preset::General));
    assert_eq!(Preset::from_name("Vieas"), None, "只认逐字小写");
    assert_eq!(Preset::from_name(""), None);
}
