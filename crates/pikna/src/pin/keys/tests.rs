use winit::keyboard::NativeKey;

use super::*;

const NONE: ModifiersState = ModifiersState::empty();

fn named(key: NamedKey, mods: ModifiersState) -> Option<Cmd> {
    command_for(&Key::Named(key), mods)
}

fn typed(text: &str, mods: ModifiersState) -> Option<Cmd> {
    command_for(&Key::Character(text), mods)
}

#[test]
fn escape_closes_one_pin_and_shift_escape_closes_them_all() {
    assert_eq!(named(NamedKey::Escape, NONE), Some(Cmd::Close));
    assert_eq!(
        named(NamedKey::Escape, ModifiersState::SHIFT),
        Some(Cmd::CloseAll)
    );
    // Ctrl+W 也是关（Cmd+W 同理）
    assert_eq!(typed("w", ModifiersState::CONTROL), Some(Cmd::Close));
    assert_eq!(typed("W", ModifiersState::SUPER), Some(Cmd::Close));
    // 不按 Ctrl 的 W 什么也不是
    assert_eq!(typed("w", NONE), None);
}

#[test]
fn plus_minus_and_zero_zoom_with_or_without_ctrl() {
    for mods in [NONE, ModifiersState::CONTROL, ModifiersState::SHIFT] {
        assert_eq!(typed("+", mods), Some(Cmd::Zoom(1.0)));
        assert_eq!(typed("=", mods), Some(Cmd::Zoom(1.0)));
        assert_eq!(typed("-", mods), Some(Cmd::Zoom(-1.0)));
        assert_eq!(typed("_", mods), Some(Cmd::Zoom(-1.0)));
        assert_eq!(typed("0", mods), Some(Cmd::ActualSize));
        assert_eq!(typed("1", mods), Some(Cmd::ActualSize));
    }
    assert_eq!(named(NamedKey::Home, NONE), Some(Cmd::ActualSize));
    // Alt 配着的是系统与窗口管理器的组合键，不抢
    assert_eq!(typed("+", ModifiersState::ALT), None);
    assert_eq!(typed("0", ModifiersState::ALT), None);
}

#[test]
fn brackets_and_page_keys_change_the_opacity() {
    assert_eq!(typed("[", NONE), Some(Cmd::Opacity(-1)));
    assert_eq!(typed("]", NONE), Some(Cmd::Opacity(1)));
    assert_eq!(named(NamedKey::PageUp, NONE), Some(Cmd::Opacity(1)));
    assert_eq!(named(NamedKey::PageDown, NONE), Some(Cmd::Opacity(-1)));
    // 配着 Ctrl 的不算
    assert_eq!(typed("[", ModifiersState::CONTROL), None);
}

#[test]
fn arrows_nudge_one_pixel_and_ten_with_shift() {
    assert_eq!(named(NamedKey::ArrowLeft, NONE), Some(Cmd::Nudge(-1, 0)));
    assert_eq!(named(NamedKey::ArrowRight, NONE), Some(Cmd::Nudge(1, 0)));
    assert_eq!(named(NamedKey::ArrowUp, NONE), Some(Cmd::Nudge(0, -1)));
    assert_eq!(named(NamedKey::ArrowDown, NONE), Some(Cmd::Nudge(0, 1)));
    assert_eq!(
        named(NamedKey::ArrowDown, ModifiersState::SHIFT),
        Some(Cmd::Nudge(0, 10))
    );
    assert_eq!(named(NamedKey::ArrowLeft, ModifiersState::ALT), None);
}

#[test]
fn r_rotates_h_and_v_flip_and_t_toggles_the_top() {
    assert_eq!(typed("r", NONE), Some(Cmd::Rotate(true)));
    // Shift+R 打出来的是大写 R，转向反过来
    assert_eq!(typed("R", ModifiersState::SHIFT), Some(Cmd::Rotate(false)));
    assert_eq!(typed("h", NONE), Some(Cmd::Flip(true)));
    assert_eq!(typed("v", NONE), Some(Cmd::Flip(false)));
    assert_eq!(typed("t", NONE), Some(Cmd::ToggleTop));
    // 配着 Ctrl 的字母不是这些命令：Ctrl+V 是粘贴，不是翻转
    for letter in ["r", "h", "v", "t"] {
        assert_eq!(typed(letter, ModifiersState::CONTROL), None, "{letter}");
        assert_eq!(typed(letter, ModifiersState::ALT), None, "{letter}");
    }
}

#[test]
fn backspace_resets_and_m_toggles_the_thumbnail() {
    assert_eq!(named(NamedKey::Backspace, NONE), Some(Cmd::Reset));
    assert_eq!(typed("m", NONE), Some(Cmd::Thumbnail));
    // 大写（Caps Lock 或 Shift）一样
    assert_eq!(typed("M", ModifiersState::SHIFT), Some(Cmd::Thumbnail));
    // 配着 Ctrl（Cmd）或 Alt 的 M 是别的组合键，不抢
    assert_eq!(typed("m", ModifiersState::CONTROL), None);
    assert_eq!(typed("m", ModifiersState::SUPER), None);
    assert_eq!(typed("m", ModifiersState::ALT), None);
    assert_eq!(named(NamedKey::Backspace, ModifiersState::ALT), None);
}

#[test]
fn ctrl_c_copies_and_a_bare_c_does_not() {
    assert_eq!(typed("c", ModifiersState::CONTROL), Some(Cmd::Copy));
    assert_eq!(typed("C", ModifiersState::SUPER), Some(Cmd::Copy));
    assert_eq!(typed("c", NONE), None);
    assert_eq!(
        typed("c", ModifiersState::CONTROL | ModifiersState::ALT),
        None
    );
}

#[test]
fn unrelated_keys_do_nothing() {
    assert_eq!(typed("q", NONE), None);
    assert_eq!(typed("", NONE), None);
    assert_eq!(typed("贴", NONE), None);
    assert_eq!(named(NamedKey::Enter, NONE), None);
    assert_eq!(named(NamedKey::F1, NONE), None);
    assert_eq!(command_for(&Key::Dead(None), NONE), None);
    assert_eq!(
        command_for(&Key::Unidentified(NativeKey::Unidentified), NONE),
        None
    );
}
