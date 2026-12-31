//! 贴图窗口的按键：哪个键做什么。贴图只有一张图，用不着可改的键位表，这里写死就是文档里那一张表。

use winit::keyboard::{Key, ModifiersState, NamedKey};

/// 一次按键要做的事。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// 关掉这一张。
    Close,
    /// 关掉这个进程里的所有贴图。
    CloseAll,
    /// 缩放这么多格：正数放大，负数缩小。
    Zoom(f64),
    /// 回到 100%。
    ActualSize,
    /// 复位：回到 100%，也回到完全不透明（Snipaste 里的鼠标中键）。
    Reset,
    /// 缩成缩略图，再来一次回到原来的大小。
    Thumbnail,
    /// 不透明度加这么多格（负数是减）。
    Opacity(i32),
    /// 窗口挪动这么多像素（横、纵）。
    Nudge(i32, i32),
    /// 转 90°：真是顺时针。
    Rotate(bool),
    /// 翻转：真是水平，假是垂直。
    Flip(bool),
    /// 把图复制到剪贴板。
    Copy,
    /// 切换“总在最前”。
    ToggleTop,
    /// 进/出标注模式。
    Annotate,
    /// 标注模式里选工具（数字键 1–9，与看图窗口 Snipaste 对齐的九组工具一致）。
    Tool(u32),
    /// 标注模式里切子模式（Tab：矩形/椭圆、开关箭头、方头/圆头、区域/自由涂抹等）。
    ToggleLineArrow,
    /// Delete the currently selected annotation (`Delete`).
    DeleteSelected,
    /// 标注模式里的回车：连着的折线收尾（文字录入中的回车是换行，走文字层不到这里）。
    Enter,
    /// 标注模式里轮换颜色。
    CycleColor,
    /// 标注模式里工具的参数在梯子上走这么多格（负数往回）：笔画类工具是粗细，
    /// 马赛克是块大小（它没有粗细一说，与标注面板藏起「粗细」一行同理）。
    ParamStep(i32),
    /// 撤销上一步位图变更（标注、旋转、翻转）。
    Undo,
    /// 重做。
    Redo,
    /// 把现在的样子存成 PNG。
    Save,
}

/// 按方向键挪一下的像素数；按着 Shift 挪这么多。
const NUDGE: i32 = 1;
const NUDGE_FAR: i32 = 10;

/// 按下 `key`（此刻按着的修饰键是 `mods`）要做什么；没有对应的事是 `None`。
///
/// 单个字母的命令只在没按着 Ctrl（macOS 上是 Cmd）与 Alt 时生效，免得和别的组合键打架；
/// Ctrl（Cmd）在这里只用来复制（C）与关闭（W），以及配合 `+` `-` `0` 做缩放（浏览器里的习惯）。
pub fn command_for(key: &Key<&str>, mods: ModifiersState, marking: bool) -> Option<Cmd> {
    let shift = mods.shift_key();
    let command = mods.control_key() || mods.super_key();
    let plain = !command && !mods.alt_key();
    match key {
        Key::Named(named) => named_command(*named, shift, mods.alt_key(), marking),
        Key::Character(text) => {
            let lower = text.to_lowercase();
            match lower.as_str() {
                "+" | "=" if !mods.alt_key() => Some(Cmd::Zoom(1.0)),
                "-" | "_" if !mods.alt_key() => Some(Cmd::Zoom(-1.0)),
                // 标注模式里 1–9 是选工具，0 仍是回到 100%；不在模式里 0 与 1 都是回到 100%
                "0" if !mods.alt_key() => Some(Cmd::ActualSize),
                "1" if !mods.alt_key() && (!marking || command) => Some(Cmd::ActualSize),
                "c" if command && !mods.alt_key() => Some(Cmd::Copy),
                "w" if command && !mods.alt_key() => Some(Cmd::Close),
                "z" if command && !mods.alt_key() && !shift => Some(Cmd::Undo),
                "z" if command && !mods.alt_key() && shift => Some(Cmd::Redo),
                "y" if command && !mods.alt_key() => Some(Cmd::Redo),
                "s" if command && !mods.alt_key() => Some(Cmd::Save),
                // 标注模式里 [ ] 让位给粗细，不透明度出了模式再调
                "[" if plain && !marking => Some(Cmd::Opacity(-1)),
                "]" if plain && !marking => Some(Cmd::Opacity(1)),
                "[" if plain && marking => Some(Cmd::ParamStep(-1)),
                "]" if plain && marking => Some(Cmd::ParamStep(1)),
                "c" if plain && marking => Some(Cmd::CycleColor),
                "a" if plain => Some(Cmd::Annotate),
                "r" if plain => Some(Cmd::Rotate(!shift)),
                "h" if plain => Some(Cmd::Flip(true)),
                "v" if plain => Some(Cmd::Flip(false)),
                "t" if plain => Some(Cmd::ToggleTop),
                "m" if plain => Some(Cmd::Thumbnail),
                _ => {
                    if plain && marking {
                        if let Ok(digit) = lower.as_str().parse::<u32>() {
                            return digit_tool(digit);
                        }
                    }
                    None
                }
            }
        }
        _ => None,
    }
}

/// 标注模式里的数字键：1–9 选工具（编号与看图窗口的标注工具条一致）。
fn digit_tool(digit: u32) -> Option<Cmd> {
    (1..=9).contains(&digit).then_some(Cmd::Tool(digit))
}

fn named_command(key: NamedKey, shift: bool, alt: bool, marking: bool) -> Option<Cmd> {
    if alt {
        return None;
    }
    let step = if shift { NUDGE_FAR } else { NUDGE };
    match key {
        NamedKey::Escape if shift => Some(Cmd::CloseAll),
        // 标注模式里的裸 Esc 归 host 先消化（定稿文字、丢活动图案、收折线），
        // 没什么可消化了 host 自己退出模式——不走这张表
        NamedKey::Escape => Some(Cmd::Close),
        NamedKey::Space if !shift && !marking => Some(Cmd::Annotate),
        NamedKey::Delete if marking => Some(Cmd::DeleteSelected),
        // 标注模式里 Tab 直线箭头互切、回车收尾折线；模式外它们什么也不是
        NamedKey::Tab if marking => Some(Cmd::ToggleLineArrow),
        NamedKey::Enter if marking => Some(Cmd::Enter),
        NamedKey::ArrowLeft => Some(Cmd::Nudge(-step, 0)),
        NamedKey::ArrowRight => Some(Cmd::Nudge(step, 0)),
        NamedKey::ArrowUp => Some(Cmd::Nudge(0, -step)),
        NamedKey::ArrowDown => Some(Cmd::Nudge(0, step)),
        NamedKey::PageUp => Some(Cmd::Opacity(1)),
        NamedKey::PageDown => Some(Cmd::Opacity(-1)),
        NamedKey::Home => Some(Cmd::ActualSize),
        NamedKey::Backspace => Some(Cmd::Reset),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
