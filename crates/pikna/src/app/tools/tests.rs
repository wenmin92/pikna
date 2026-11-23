use winit::keyboard::{Key, NamedKey, SmolStr};

use super::*;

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
