//! 配置里按键与鼠标的写法：键名表，读一个触发的写法，以及检查“触发 = 命令”读不读得懂。

use super::*;

// ---------- 键名 ----------

/// 具名键：（键，配置里的写法，菜单里显示的字）。
const NAMED: &[(NamedKey, &str, &str)] = &[
    (NamedKey::Enter, "Enter", "Enter"),
    (NamedKey::Escape, "Escape", "Esc"),
    (NamedKey::Space, "Space", "Space"),
    (NamedKey::Tab, "Tab", "Tab"),
    (NamedKey::Backspace, "Backspace", "Backspace"),
    (NamedKey::Delete, "Delete", "Del"),
    (NamedKey::Insert, "Insert", "Ins"),
    (NamedKey::Home, "Home", "Home"),
    (NamedKey::End, "End", "End"),
    (NamedKey::PageUp, "PageUp", "PgUp"),
    (NamedKey::PageDown, "PageDown", "PgDn"),
    (NamedKey::ArrowUp, "Up", "↑"),
    (NamedKey::ArrowDown, "Down", "↓"),
    (NamedKey::ArrowLeft, "Left", "←"),
    (NamedKey::ArrowRight, "Right", "→"),
    (NamedKey::ContextMenu, "Menu", "Menu"),
    // 单按一下 Alt（见 `app::input` 的 `on_key_event`）；Alt 当修饰键时写在 `+` 前面
    (NamedKey::Alt, "Alt", "Alt"),
    (NamedKey::F1, "F1", "F1"),
    (NamedKey::F2, "F2", "F2"),
    (NamedKey::F3, "F3", "F3"),
    (NamedKey::F4, "F4", "F4"),
    (NamedKey::F5, "F5", "F5"),
    (NamedKey::F6, "F6", "F6"),
    (NamedKey::F7, "F7", "F7"),
    (NamedKey::F8, "F8", "F8"),
    (NamedKey::F9, "F9", "F9"),
    (NamedKey::F10, "F10", "F10"),
    (NamedKey::F11, "F11", "F11"),
    (NamedKey::F12, "F12", "F12"),
];

/// 写配置时也认的别名。
const ALIASES: &[(&str, NamedKey)] = &[
    ("return", NamedKey::Enter),
    ("esc", NamedKey::Escape),
    ("del", NamedKey::Delete),
    ("ins", NamedKey::Insert),
    ("pgup", NamedKey::PageUp),
    ("pgdn", NamedKey::PageDown),
    ("arrowup", NamedKey::ArrowUp),
    ("arrowdown", NamedKey::ArrowDown),
    ("arrowleft", NamedKey::ArrowLeft),
    ("arrowright", NamedKey::ArrowRight),
    ("contextmenu", NamedKey::ContextMenu),
    ("apps", NamedKey::ContextMenu),
];

pub(super) fn key_spec(key: KeyName) -> String {
    match key {
        KeyName::Char(c) => c.to_string(),
        KeyName::Named(n) => NAMED
            .iter()
            .find(|(k, _, _)| *k == n)
            .map_or_else(|| format!("{n:?}"), |(_, spec, _)| (*spec).to_string()),
    }
}

pub(super) fn key_label(key: KeyName) -> String {
    match key {
        KeyName::Char(c) => c.to_uppercase().collect(),
        KeyName::Named(n) => NAMED
            .iter()
            .find(|(k, _, _)| *k == n)
            .map_or_else(|| format!("{n:?}"), |(_, _, label)| (*label).to_string()),
    }
}

fn named_key(name: &str) -> Option<NamedKey> {
    let lower = name.to_ascii_lowercase();
    NAMED
        .iter()
        .find(|(_, spec, _)| spec.eq_ignore_ascii_case(&lower))
        .map(|(k, _, _)| *k)
        .or_else(|| {
            ALIASES
                .iter()
                .find(|(alias, _)| *alias == lower)
                .map(|(_, k)| *k)
        })
}

// ---------- 读配置里的写法 ----------

/// 一个触发的写法读出来是什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Spec {
    Trigger(Trigger),
    Drag(Button),
}

fn modifier(name: &str) -> Option<Mods> {
    match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(Mods {
            ctrl: true,
            ..Mods::NONE
        }),
        "shift" => Some(Mods {
            shift: true,
            ..Mods::NONE
        }),
        "alt" | "option" | "opt" => Some(Mods {
            alt: true,
            ..Mods::NONE
        }),
        "super" | "win" | "cmd" | "command" | "meta" => Some(Mods {
            logo: true,
            ..Mods::NONE
        }),
        "mod" => Some(Mods::primary()),
        _ => None,
    }
}

pub(super) fn parse_spec(text: &str) -> Result<Spec, String> {
    let text = text.trim();
    let mut mods = Mods::NONE;
    let mut rest = text;
    // 先剥修饰键；剩下的是键名（它自己可以是 `+`，所以 `Ctrl++` 是 Ctrl 加 +）
    while let Some(i) = rest.find('+').filter(|&i| i > 0) {
        let part = &rest[..i];
        let Some(m) = modifier(part) else {
            return Err(tr_fmt!(
                "不认识的修饰键“{part}”（可用：Ctrl Shift Alt Super Mod）",
                part = part
            ));
        };
        mods = mods.or(m);
        rest = &rest[i + 1..];
    }
    let lower = rest.to_ascii_lowercase();
    if let Some(what) = lower.strip_prefix("mouse:") {
        return parse_mouse(what, mods);
    }
    if let Some(dir) = lower.strip_prefix("wheel:") {
        return match dir {
            "up" => Ok(Spec::Trigger(Trigger::Wheel(Wheel::Up, mods))),
            "down" => Ok(Spec::Trigger(Trigger::Wheel(Wheel::Down, mods))),
            other => Err(tr_fmt!("滚轮方向“{other}”应是 up 或 down", other = other)),
        };
    }
    let key = if let Some(named) = named_key(rest) {
        KeyName::Named(named)
    } else {
        let mut chars = rest.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => KeyName::Char(c.to_lowercase().next().unwrap_or(c)),
            _ => {
                return Err(if rest.is_empty() {
                    tr("缺少按键名").to_string()
                } else {
                    tr_fmt!("不认识的按键“{rest}”（单个字符，或 Enter Space Right PageUp F5 之类的名字）", rest = rest)
                })
            }
        }
    };
    Ok(Spec::Trigger(Trigger::Key(key, normalize(key, mods))))
}

fn parse_mouse(what: &str, mods: Mods) -> Result<Spec, String> {
    let (name, kind) = match what.split_once('-') {
        Some((name, kind)) => (name, Some(kind)),
        None => (what, None),
    };
    let Some(button) = Button::from_name(name) else {
        return Err(tr_fmt!(
            "不认识的鼠标键“{name}”（可用：left right middle back forward）",
            name = name
        ));
    };
    match kind {
        None => Ok(Spec::Trigger(Trigger::Click(button, mods))),
        Some("double") if button == Button::Left => Ok(Spec::Trigger(Trigger::DoubleClick(mods))),
        Some("double") => Err(tr("只有左键支持双击").to_string()),
        Some("drag") if mods != Mods::NONE => Err(tr("拖动不能带修饰键").to_string()),
        Some("drag") if matches!(button, Button::Left | Button::Right) => Ok(Spec::Drag(button)),
        Some("drag") => Err(tr("只有左键和右键支持拖动").to_string()),
        Some(other) => Err(tr_fmt!(
            "鼠标动作“{other}”应是 double 或 drag，或者不写",
            other = other
        )),
    }
}

/// 一条“触发 = 命令”读出来是什么。
pub(super) enum Parsed {
    /// 拖动鼠标时做什么。
    Drag(Button, DragRole),
    /// 取消这个触发的绑定。
    Clear(Trigger),
    Bind(Trigger, Action),
}

pub(super) fn parse_binding(spec: &str, command: &str) -> Result<Parsed, String> {
    match parse_spec(spec)? {
        Spec::Drag(button) => {
            let role = DragRole::from_name(command).ok_or_else(|| {
                tr_fmt!(
                    "拖动的命令“{command}”应是 move-window、pan、zoom-region 或 none",
                    command = command
                )
            })?;
            Ok(Parsed::Drag(button, role))
        }
        Spec::Trigger(trigger) if command.trim().is_empty() => Ok(Parsed::Clear(trigger)),
        Spec::Trigger(trigger) => {
            let action = Action::from_name(command).ok_or_else(|| {
                tr_fmt!(
                    "不认识的命令“{command}”（在命令行运行 pikna keys 可以看到全部命令）",
                    command = command
                )
            })?;
            Ok(Parsed::Bind(trigger, action))
        }
    }
}

/// 检查“触发 = 命令”读不读得懂，不改任何东西；读得懂就返回命令的规范名字
/// （取消绑定是空串）。改配置文件之前用它把关。
pub fn check_binding(spec: &str, command: &str) -> Result<String, String> {
    Ok(match parse_binding(spec, command)? {
        Parsed::Drag(_, role) => role.name().to_string(),
        Parsed::Clear(_) => String::new(),
        Parsed::Bind(_, action) => action.name().to_string(),
    })
}

/// 两种写法是不是同一个触发（`ctrl+s` 与 `Ctrl+S`，`Mod+O` 与 `Ctrl+O`）；
/// 有一边读不懂就逐字比。
pub fn same_trigger(a: &str, b: &str) -> bool {
    match (parse_spec(a), parse_spec(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.trim() == b.trim(),
    }
}
