//! 操作一览（`F1`）的内容：把现在生效的快捷键与鼠标操作整理成一页清单，给新用户看。
//!
//! 清单是照眼下的按键表现算出来的，不是写死的文字：用户改过的键位、拖动的含义，这里跟着变；
//! 取消了绑定的命令就不出现。格式与“详细信息”面板的清单一样（分组的“名称：内容”，见 [`crate::sheet`]），
//! 排版、滚动与绘制都交给 [`crate::ui::sheet`]。
//!
//! 鼠标放在第一组：新用户最不容易发现的就是它们（比如按住右键拖动可以滚动图像）。

#[cfg(test)]
mod tests;

use crate::keymap::{Button, DragRole, Keymap, Mods, Trigger, Wheel};
use crate::sheet::{Group, Row, Sheet};
use crate::ui::toolbar::Action;

/// 键盘上的命令按用途分组：（组名，这一组里的命令）。没有键盘按键的命令不出现。
const KEY_GROUPS: &[(&str, &[Action])] = &[
    (
        "翻页",
        &[
            Action::Prev,
            Action::Next,
            Action::First,
            Action::Last,
            Action::PrevFolder,
            Action::NextFolder,
            Action::FileList,
            Action::Strip,
            Action::Gallery,
        ],
    ),
    (
        "缩放与视图",
        &[
            Action::ZoomIn,
            Action::ZoomOut,
            Action::Fit,
            Action::Actual,
            Action::FitWidth,
            Action::FitHeight,
            Action::Fill,
            Action::PanLeft,
            Action::PanRight,
            Action::PanUp,
            Action::PanDown,
            Action::Fullscreen,
            Action::Slideshow,
            Action::OnTop,
            Action::CenterWindow,
            Action::Info,
            Action::Exif,
            Action::PickColor,
            Action::ChannelNext,
        ],
    ),
    (
        "动画与多页",
        &[Action::Pause, Action::FramePrev, Action::FrameNext],
    ),
    (
        "编辑",
        &[
            Action::EditView,
            Action::Compare,
            Action::SetReference,
            Action::RotateLeft,
            Action::RotateRight,
            Action::RotateAny,
            Action::FlipH,
            Action::FlipV,
            Action::Crop,
            Action::Resize,
            Action::Adjust,
            Action::Undo,
            Action::Redo,
        ],
    ),
    (
        "文件",
        &[
            Action::Open,
            Action::NewWindow,
            Action::Paste,
            Action::Reload,
            Action::Save,
            Action::SaveOver,
            Action::Convert,
            Action::Ocr,
            Action::Pin,
            Action::PinClipboard,
            Action::Copy,
            Action::CopyFile,
            Action::CutFile,
            Action::CopyPath,
            Action::Properties,
            Action::Rename,
            Action::BatchRename,
            Action::Delete,
            Action::Print,
        ],
    ),
    (
        "其他",
        &[
            Action::ShowMenu,
            Action::Palette,
            Action::Settings,
            Action::Help,
            Action::Escape,
            Action::Close,
        ],
    ),
];

/// 清单里各命令的叫法：比命令表里的说明短，两栏排版时名称那一栏才不会被撑宽。
/// 表里没有的命令（用户给别的命令绑了鼠标）退回命令自己的说明。
const SHORT: &[(Action, &str)] = &[
    (Action::Prev, "上一张"),
    (Action::Next, "下一张"),
    (Action::First, "第一张"),
    (Action::Last, "最后一张"),
    (Action::PrevFolder, "上一个文件夹"),
    (Action::NextFolder, "下一个文件夹"),
    (Action::FileList, "文件列表"),
    (Action::Strip, "缩略图条"),
    (Action::Gallery, "画廊"),
    (Action::ZoomIn, "放大"),
    (Action::ZoomOut, "缩小"),
    (Action::Fit, "适应窗口 / 实际大小"),
    (Action::Actual, "实际大小 100%"),
    (Action::FitWidth, "适应宽度"),
    (Action::FitHeight, "适应高度"),
    (Action::Fill, "填满窗口"),
    (Action::PanLeft, "向左平移"),
    (Action::PanRight, "向右平移"),
    (Action::PanUp, "向上平移"),
    (Action::PanDown, "向下平移"),
    (Action::Fullscreen, "全屏"),
    (Action::Slideshow, "幻灯片"),
    (Action::OnTop, "窗口置顶"),
    (Action::CenterWindow, "窗口居中"),
    (Action::Info, "信息条"),
    (Action::Exif, "详细信息"),
    (Action::PickColor, "取色"),
    (Action::ChannelNext, "颜色通道"),
    (Action::Pause, "暂停 / 继续"),
    (Action::FramePrev, "上一帧 / 页"),
    (Action::FrameNext, "下一帧 / 页"),
    (Action::EditView, "编辑视图"),
    (Action::Compare, "对比"),
    (Action::SetReference, "设为对比参照"),
    (Action::ClearReference, "取消对比参照"),
    (Action::CompareWith, "与另一张图对比"),
    (Action::RotateLeft, "向左旋转"),
    (Action::RotateRight, "向右旋转"),
    (Action::RotateAny, "任意角度旋转"),
    (Action::FlipH, "水平翻转"),
    (Action::FlipV, "垂直翻转"),
    (Action::Crop, "裁剪"),
    (Action::Resize, "缩放图像"),
    (Action::Adjust, "色彩校正"),
    (Action::Undo, "撤销"),
    (Action::Redo, "重做"),
    (Action::Open, "打开"),
    (Action::NewWindow, "新窗口"),
    (Action::Paste, "从剪贴板打开"),
    (Action::Reload, "重新载入"),
    (Action::Save, "另存为"),
    (Action::SaveOver, "覆盖保存"),
    (Action::Convert, "批量转换"),
    (Action::Ocr, "识别文字"),
    (Action::Pin, "贴图"),
    (Action::PinClipboard, "贴剪贴板里的图"),
    (Action::Copy, "复制图像"),
    (Action::CopyFile, "复制文件"),
    (Action::CutFile, "剪切文件"),
    (Action::CopyPath, "复制路径"),
    (Action::Properties, "文件属性"),
    (Action::Rename, "重命名"),
    (Action::BatchRename, "批量重命名"),
    (Action::Delete, "删除"),
    (Action::Print, "打印"),
    (Action::ShowMenu, "弹出菜单"),
    (Action::Palette, "命令面板"),
    (Action::Settings, "设置"),
    (Action::Help, "这一页"),
    (Action::Escape, "退出全屏 / 退出程序"),
    (Action::Close, "退出程序"),
];

/// 不能在设置里改的鼠标操作（位置触发的界面行为）：（名称，内容）。
const FIXED_MOUSE: &[(&str, &str)] = &[
    ("拖进窗口", "文件、文件夹或压缩包：打开它"),
    ("指针碰到顶边", "露出工具栏，离开后自己收起"),
    (
        "指针到右上角",
        "图比窗口大时弹出导航小窗：在小窗里拖动来滚动，按住右键上下拖动来缩放",
    ),
];

fn short(action: Action) -> &'static str {
    short_name(action).unwrap_or_else(|| action.about())
}

/// 这个命令在清单里的短名；没有的是 `None`（命令面板另有办法起名）。
pub(crate) fn short_name(action: Action) -> Option<&'static str> {
    SHORT
        .iter()
        .find(|(a, _)| *a == action)
        .map(|&(_, name)| name)
}

/// 鼠标触发在“鼠标一组”里的排位：先按种类（滚轮在前，然后是左键、双击、右键、中键、侧键），
/// 同一种里不带修饰键的在前。
type Rank = (u8, usize);

/// 鼠标触发的叫法；键盘触发不在这里（见 [`Trigger::label`]）。
fn mouse_name(trigger: &Trigger) -> Option<(Rank, String)> {
    let (rank, mods, what) = match trigger {
        Trigger::Key(..) => return None,
        Trigger::Wheel(Wheel::Up, mods) => (0, mods, "滚轮向上"),
        Trigger::Wheel(Wheel::Down, mods) => (1, mods, "滚轮向下"),
        Trigger::Click(Button::Left, mods) => (2, mods, "左键"),
        Trigger::DoubleClick(mods) => (3, mods, "左键双击"),
        Trigger::Click(Button::Right, mods) => (4, mods, "右键"),
        Trigger::Click(Button::Middle, mods) => (5, mods, "中键"),
        Trigger::Click(Button::Back, mods) => (6, mods, "侧键（后退）"),
        Trigger::Click(Button::Forward, mods) => (7, mods, "侧键（前进）"),
    };
    let held = [mods.ctrl, mods.shift, mods.alt, mods.logo]
        .into_iter()
        .filter(|&on| on)
        .count();
    Some(((rank, held), format!("{}{what}", mods.prefix())))
}

/// 拖框放大的说法（配置里的拖动角色与按住主修饰键的拖动都用它）。
const ZOOM_REGION_TEXT: &str = "拖出一个框，放大到框里的区域（拖的时候按 Esc 取消）";

/// 拖动的含义；什么也不做的不列。
fn drag_text(role: DragRole) -> Option<&'static str> {
    match role {
        DragRole::MoveWindow => Some("移动窗口（全屏时滚动图像）"),
        DragRole::Pan => Some("滚动图像（图比窗口大时）"),
        DragRole::ZoomRegion => Some(ZOOM_REGION_TEXT),
        DragRole::Nothing => None,
    }
}

fn row(label: &str, value: String) -> Row {
    Row {
        label: label.to_string(),
        value,
    }
}

/// 按下与滚轮：每个命令一行，内容是它的全部鼠标触发。按第一个触发的排位排，同位的保持绑定的先后。
fn click_rows(keymap: &Keymap) -> Vec<Row> {
    let mut by_action: Vec<(Action, Vec<(Rank, String)>)> = Vec::new();
    for (trigger, action) in keymap.bindings() {
        let Some(name) = mouse_name(&trigger) else {
            continue;
        };
        match by_action.iter_mut().find(|(a, _)| *a == action) {
            Some((_, names)) => names.push(name),
            None => by_action.push((action, vec![name])),
        }
    }
    for (_, names) in &mut by_action {
        names.sort();
    }
    by_action.sort_by_key(|(_, names)| names[0].0);
    by_action
        .into_iter()
        .map(|(action, names)| {
            let names: Vec<String> = names.into_iter().map(|(_, name)| name).collect();
            row(short(action), names.join("  "))
        })
        .collect()
}

fn mouse_group(keymap: &Keymap) -> Group {
    let mut rows = Vec::new();
    for (button, label) in [(Button::Left, "左键拖动"), (Button::Right, "右键拖动")] {
        if let Some(text) = drag_text(keymap.drag(button)) {
            rows.push(row(label, text.to_string()));
        }
    }
    // 按住主修饰键拖左键，总是拖框放大，不在配置里；左键拖动本来就是它时不再重复
    if keymap.drag(Button::Left) != DragRole::ZoomRegion {
        let label = format!("{}左键拖动", Mods::primary().prefix());
        rows.push(row(&label, ZOOM_REGION_TEXT.to_string()));
    }
    rows.extend(click_rows(keymap));
    rows.extend(
        FIXED_MOUSE
            .iter()
            .map(|(label, value)| row(label, (*value).to_string())),
    );
    // 拖窗口的角来缩放：macOS 上没有这项功能
    if cfg!(not(target_os = "macos")) {
        rows.push(row(
            "拖窗口的角",
            "图跟着缩放，松手后窗口收成图的形状（设置里可关）".to_string(),
        ));
    }
    Group {
        title: "鼠标",
        plot: None,
        rows,
    }
}

/// 一组键盘命令：每个命令一行，内容是它的全部按键（按绑定的先后排，默认的几个键里最常用的在前）。
fn key_group(keymap: &Keymap, title: &'static str, actions: &[Action]) -> Option<Group> {
    let rows: Vec<Row> = actions
        .iter()
        .filter_map(|&action| {
            let keys: Vec<String> = keymap
                .bindings()
                .filter(|&(_, a)| a == action)
                .filter_map(|(trigger, _)| trigger.label())
                .collect();
            (!keys.is_empty()).then(|| row(short(action), keys.join("  ")))
        })
        .collect();
    (!rows.is_empty()).then_some(Group {
        title,
        plot: None,
        rows,
    })
}

/// 最后一组：怎么再看这一页、怎么关、键位在哪里改。
fn tips_group(keymap: &Keymap) -> Group {
    let again = match keymap.hint(Action::Help) {
        Some(key) => format!("按 {key}，或右键菜单里的“操作一览”"),
        None => "右键菜单里的“操作一览”".to_string(),
    };
    let settings = match keymap.hint(Action::Settings) {
        Some(key) => format!("按 {key} 打开设置，在“快捷键”页里改（鼠标的写法也在那里）"),
        None => "右键菜单里的“设置…”，在“快捷键”页里改（鼠标的写法也在那里）".to_string(),
    };
    let mut rows = vec![
        row("再看这一页", again),
        row("关闭", "Esc".to_string()),
        row("改键位", settings),
    ];
    // 设为默认看图软件：各系统有各系统的说法
    rows.push(row("默认看图软件", default_viewer_tip().to_string()));
    Group {
        title: "提示",
        plot: None,
        rows,
    }
}

/// 怎么把 pikna 设成默认看图软件。
fn default_viewer_tip() -> &'static str {
    if cfg!(windows) {
        "右键菜单里的“设为默认看图软件…”：勾上格式点一下；系统不收就退回设置页，在那里点选"
    } else if cfg!(target_os = "macos") {
        "右键菜单里的“设为默认看图软件”会说明在访达里怎么设（默认程序归访达管）"
    } else {
        "右键菜单里的“设为默认看图软件”，点一下就设好"
    }
}

/// 操作一览的清单，照 `keymap` 现在的样子排。
pub fn sheet(keymap: &Keymap) -> Sheet {
    let mut groups = vec![mouse_group(keymap)];
    groups.extend(
        KEY_GROUPS
            .iter()
            .filter_map(|(title, actions)| key_group(keymap, title, actions)),
    );
    groups.push(tips_group(keymap));
    Sheet { groups }
}
