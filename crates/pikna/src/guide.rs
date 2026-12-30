//! 操作一览（`F1`）的内容：把现在生效的快捷键与鼠标操作整理成一页清单，给新用户看。
//!
//! 清单是照眼下的按键表现算出来的，不是写死的文字：用户改过的键位、拖动的含义，这里跟着变；
//! 取消了绑定的命令就不出现。格式与“详细信息”面板的清单一样（分组的“名称：内容”，见 [`crate::sheet`]），
//! 排版、滚动与绘制都交给 [`crate::ui::sheet`]。
//!
//! 鼠标放在第一组：新用户最不容易发现的就是它们（比如按住右键拖动可以滚动图像）。

#[cfg(test)]
mod tests;

use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::keymap::{Button, DragRole, Keymap, Mods, Trigger, Wheel};
use crate::sheet::{Group, Row, Sheet};
use crate::ui::toolbar::Action;

/// 键盘上的命令按用途分组：（组名，这一组里的命令）。没有键盘按键的命令不出现。
const KEY_GROUPS: &[(Msg, &[Action])] = &[
    (
        n_("翻页"),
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
            Action::CompareSide,
        ],
    ),
    (
        n_("缩放与视图"),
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
            Action::Minimize,
            Action::ShowToolbar,
            Action::Info,
            Action::Exif,
            Action::PickColor,
            Action::ChannelNext,
        ],
    ),
    (
        n_("动画与多页"),
        &[
            Action::Pause,
            Action::FramePrev,
            Action::FrameNext,
            Action::ExportFrames,
        ],
    ),
    (
        n_("编辑"),
        &[
            Action::EditView,
            Action::Compare,
            Action::SetReference,
            Action::ClearReference,
            Action::CompareWith,
            Action::RotateLeft,
            Action::RotateRight,
            Action::RotateAny,
            Action::Perspective,
            Action::FlipH,
            Action::FlipV,
            Action::Crop,
            Action::Resize,
            Action::Expand,
            Action::Annotate,
            Action::Watermark,
            Action::Adjust,
            Action::Mosaic,
            Action::Undo,
            Action::Redo,
        ],
    ),
    (
        n_("文件"),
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
            Action::PinToggle,
            Action::PinRestore,
            Action::Copy,
            Action::CopyFile,
            Action::CutFile,
            Action::CopyPath,
            Action::Reveal,
            Action::Properties,
            Action::Wallpaper,
            Action::Rename,
            Action::BatchRename,
            Action::Delete,
            Action::Print,
        ],
    ),
    (
        n_("其他"),
        &[
            Action::ShowMenu,
            Action::Palette,
            Action::Settings,
            Action::CheckUpdate,
            Action::Help,
            Action::Escape,
            Action::Close,
        ],
    ),
];

/// 清单里各命令的叫法：比命令表里的说明短，两栏排版时名称那一栏才不会被撑宽。
/// 表里没有的命令（用户给别的命令绑了鼠标）退回命令自己的说明。
const SHORT: &[(Action, Msg)] = &[
    (Action::Prev, n_("上一张")),
    (Action::Next, n_("下一张")),
    (Action::First, n_("第一张")),
    (Action::Last, n_("最后一张")),
    (Action::PrevFolder, n_("上一个文件夹")),
    (Action::NextFolder, n_("下一个文件夹")),
    (Action::FileList, n_("文件列表")),
    (Action::Strip, n_("缩略图条")),
    (Action::Gallery, n_("画廊")),
    (Action::CompareSide, n_("并排对比")),
    (Action::ZoomIn, n_("放大")),
    (Action::ZoomOut, n_("缩小")),
    (Action::Fit, n_("适应窗口 / 实际大小")),
    (Action::Actual, n_("实际大小 100%")),
    (Action::FitWidth, n_("适应宽度")),
    (Action::FitHeight, n_("适应高度")),
    (Action::Fill, n_("填满窗口")),
    (Action::PanLeft, n_("向左平移")),
    (Action::PanRight, n_("向右平移")),
    (Action::PanUp, n_("向上平移")),
    (Action::PanDown, n_("向下平移")),
    (Action::Fullscreen, n_("全屏")),
    (Action::Slideshow, n_("幻灯片")),
    (Action::OnTop, n_("窗口置顶")),
    (Action::CenterWindow, n_("窗口居中")),
    (Action::Minimize, n_("窗口最小化")),
    (Action::ShowToolbar, n_("露出工具栏")),
    (Action::Info, n_("信息条")),
    (Action::Exif, n_("详细信息")),
    (Action::PickColor, n_("取色")),
    (Action::ChannelNext, n_("颜色通道")),
    (Action::Pause, n_("暂停 / 继续")),
    (Action::FramePrev, n_("上一帧 / 页")),
    (Action::FrameNext, n_("下一帧 / 页")),
    (Action::ExportFrames, n_("导出全部帧")),
    (Action::EditView, n_("编辑视图")),
    (Action::Compare, n_("对比")),
    (Action::SetReference, n_("设为对比参照")),
    (Action::ClearReference, n_("取消对比参照")),
    (Action::CompareWith, n_("与另一张图对比")),
    (Action::RotateLeft, n_("向左旋转")),
    (Action::RotateRight, n_("向右旋转")),
    (Action::RotateAny, n_("任意角度旋转")),
    (Action::Perspective, n_("透视校正")),
    (Action::FlipH, n_("水平翻转")),
    (Action::FlipV, n_("垂直翻转")),
    (Action::Crop, n_("裁剪")),
    (Action::Resize, n_("缩放图像")),
    (Action::Expand, n_("扩展画布")),
    (Action::Annotate, n_("标注")),
    (Action::Watermark, n_("水印")),
    (Action::Adjust, n_("色彩校正")),
    (Action::Mosaic, n_("马赛克")),
    (Action::Undo, n_("撤销")),
    (Action::Redo, n_("重做")),
    (Action::Open, n_("打开")),
    (Action::NewWindow, n_("新窗口")),
    (Action::Paste, n_("从剪贴板打开")),
    (Action::Reload, n_("重新载入")),
    (Action::Save, n_("另存为")),
    (Action::SaveOver, n_("覆盖保存")),
    (Action::Convert, n_("批量转换")),
    (Action::Ocr, n_("识别文字")),
    (Action::Pin, n_("贴图")),
    (Action::PinClipboard, n_("贴剪贴板里的图")),
    (Action::PinToggle, n_("显示/隐藏贴图")),
    (Action::PinRestore, n_("恢复已关贴图")),
    (Action::Copy, n_("复制图像")),
    (Action::CopyFile, n_("复制文件")),
    (Action::CutFile, n_("剪切文件")),
    (Action::CopyPath, n_("复制路径")),
    (Action::Reveal, n_("打开所在位置")),
    (Action::Properties, n_("文件属性")),
    (Action::Wallpaper, n_("设为壁纸")),
    (Action::Rename, n_("重命名")),
    (Action::BatchRename, n_("批量重命名")),
    (Action::Delete, n_("删除")),
    (Action::Print, n_("打印")),
    (Action::ShowMenu, n_("弹出菜单")),
    (Action::Palette, n_("命令面板")),
    (Action::Settings, n_("设置")),
    (Action::CheckUpdate, n_("检查更新")),
    (Action::Help, n_("这一页")),
    (Action::Escape, n_("退出全屏 / 退出程序")),
    (Action::Close, n_("退出程序")),
];

/// 不能在设置里改的鼠标操作（位置触发的界面行为）：（名称，内容）。
const FIXED_MOUSE: &[(Msg, Msg)] = &[
    (n_("拖进窗口"), n_("文件、文件夹或压缩包：打开它")),
    (n_("指针碰到顶边"), n_("露出工具栏，离开后自己收起")),
    (
        n_("指针到右上角"),
        n_("图比窗口大时弹出导航小窗：在小窗里拖动来滚动，按住右键上下拖动来缩放"),
    ),
];

fn short(action: Action) -> std::borrow::Cow<'static, str> {
    short_name(action).map_or_else(|| action.about(), std::borrow::Cow::Borrowed)
}

/// 这个命令在清单里的短名；没有的是 `None`（命令面板另有办法起名）。
pub(crate) fn short_name(action: Action) -> Option<&'static str> {
    SHORT
        .iter()
        .find(|(a, _)| *a == action)
        .map(|&(_, name)| name.tr())
}

/// 鼠标触发在“鼠标一组”里的排位：先按种类（滚轮在前，然后是左键、双击、右键、中键、侧键），
/// 同一种里不带修饰键的在前。
type Rank = (u8, usize);

/// 鼠标触发是哪一种、带着哪些修饰键、叫什么（不含修饰键）；键盘触发不在这里（见 [`Trigger::label`]）。
fn mouse_kind(trigger: &Trigger) -> Option<(Rank, Mods, &'static str)> {
    let (rank, mods, what) = match trigger {
        Trigger::Key(..) => return None,
        Trigger::Wheel(Wheel::Up, mods) => (0, mods, tr("滚轮向上")),
        Trigger::Wheel(Wheel::Down, mods) => (1, mods, tr("滚轮向下")),
        Trigger::Click(Button::Left, mods) => (2, mods, tr("左键")),
        Trigger::DoubleClick(mods) => (3, mods, tr("左键双击")),
        Trigger::Click(Button::Right, mods) => (4, mods, tr("右键")),
        Trigger::Click(Button::Middle, mods) => (5, mods, tr("中键")),
        Trigger::Click(Button::Back, mods) => (6, mods, tr("侧键（后退）")),
        Trigger::Click(Button::Forward, mods) => (7, mods, tr("侧键（前进）")),
    };
    let held = [mods.ctrl, mods.shift, mods.alt, mods.logo]
        .into_iter()
        .filter(|&on| on)
        .count();
    Some(((rank, held), *mods, what))
}

/// 鼠标触发的叫法（带修饰键，如“Ctrl+滚轮向上”）与排位；键盘触发不在这里。
fn mouse_name(trigger: &Trigger) -> Option<(Rank, String)> {
    let (rank, mods, what) = mouse_kind(trigger)?;
    Some((rank, format!("{}{what}", mods.prefix())))
}

/// 触发带着修饰键吗（Ctrl、Shift、Alt、Win/Cmd）。
fn modified(trigger: &Trigger) -> bool {
    let (Trigger::Key(_, mods)
    | Trigger::Click(_, mods)
    | Trigger::DoubleClick(mods)
    | Trigger::Wheel(_, mods)) = trigger;
    *mods != Mods::NONE
}

/// 一个命令的全部触发，按给人看的顺序排好：不带修饰键的在前、带的在后；各自之内鼠标与滚轮在前
/// （滚轮、左键、双击、右键、中键、侧键的顺序），键盘的按键在后（照绑定的先后）。
/// 地方不够只放得下前几个时，露出来的是最直接的那几种（滚轮缩放、一个字母键），不是 Ctrl+ 的变体。
pub(crate) fn ordered(triggers: &[Trigger]) -> Vec<Trigger> {
    let place = |trigger: &Trigger| {
        let rank = mouse_kind(trigger).map_or((0, 0), |(rank, _, _)| rank);
        (modified(trigger), matches!(trigger, Trigger::Key(..)), rank)
    };
    // 一个命令至多十来个触发，一个一个插进该在的位置就够了（稳定：同一档里保持绑定的先后）
    let mut sorted: Vec<Trigger> = Vec::with_capacity(triggers.len());
    for &trigger in triggers {
        let key = place(&trigger);
        let at = sorted
            .iter()
            .rposition(|other| place(other) <= key)
            .map_or(0, |i| i + 1);
        sorted.insert(at, trigger);
    }
    sorted
}

/// 一个命令的全部触发，写成给人看的样子（顺序见 [`ordered`]）。设置窗口的“快捷键”页与命令面板都用它，
/// 不让 `mouse:middle`、`Ctrl+wheel:up` 这样的配置写法露到界面上。
pub(crate) fn trigger_names(triggers: &[Trigger]) -> Vec<String> {
    ordered(triggers)
        .iter()
        .filter_map(|trigger| {
            mouse_name(trigger)
                .map(|(_, name)| name)
                .or_else(|| trigger.label())
        })
        .collect()
}

/// 拖框放大的说法（配置里的拖动角色与按住主修饰键的拖动都用它）。
const ZOOM_REGION_TEXT: Msg = n_("拖出一个框，放大到框里的区域（拖的时候按 Esc 取消）");

/// 拖动的含义；什么也不做的不列。
fn drag_text(role: DragRole) -> Option<&'static str> {
    match role {
        DragRole::MoveWindow => Some(tr("移动窗口（全屏时滚动图像）")),
        DragRole::Pan => Some(tr("滚动图像（图比窗口大时）")),
        DragRole::ZoomRegion => Some(ZOOM_REGION_TEXT.tr()),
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
            row(&short(action), names.join("  "))
        })
        .collect()
}

fn mouse_group(keymap: &Keymap) -> Group {
    let mut rows = Vec::new();
    for (button, label) in [
        (Button::Left, tr("左键拖动")),
        (Button::Right, tr("右键拖动")),
    ] {
        if let Some(text) = drag_text(keymap.drag(button)) {
            rows.push(row(label, text.to_string()));
        }
    }
    // 按住主修饰键拖左键，总是拖框放大，不在配置里；左键拖动本来就是它时不再重复
    if keymap.drag(Button::Left) != DragRole::ZoomRegion {
        let label = tr_fmt!("{}左键拖动", Mods::primary().prefix());
        rows.push(row(&label, ZOOM_REGION_TEXT.to_string()));
    }
    // 按住 Alt 拖左键总是移窗口，也是硬编码；左键拖动本来就是它时不再重复
    if keymap.drag(Button::Left) != DragRole::MoveWindow {
        if let Some(text) = drag_text(DragRole::MoveWindow) {
            rows.push(row(tr("Alt+左键拖动"), text.to_string()));
        }
    }
    rows.extend(click_rows(keymap));
    rows.extend(
        FIXED_MOUSE
            .iter()
            .map(|(label, value)| row(label.tr(), value.tr().to_string())),
    );
    // 拖窗口的角来缩放：macOS 上没有这项功能
    if cfg!(not(target_os = "macos")) {
        rows.push(row(
            tr("拖窗口的角"),
            tr("图跟着缩放，松手后窗口收成图的形状（设置里可关）").to_string(),
        ));
    }
    Group {
        title: tr("鼠标"),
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
            (!keys.is_empty()).then(|| row(&short(action), keys.join("  ")))
        })
        .collect();
    (!rows.is_empty()).then_some(Group {
        title,
        plot: None,
        rows,
    })
}

/// 收在右键菜单某个子菜单里的一项怎么指给人看：“子菜单 → 项”（两个名字都是菜单里的原文，译文跟着它们走）。
fn menu_path(submenu: &str, item: &str) -> String {
    format!("{submenu} → {item}")
}

/// 最后一组：怎么再看这一页、怎么关、键位在哪里改。
fn tips_group(keymap: &Keymap) -> Group {
    // 提到别处界面上的字（菜单项、设置页的名字）时用占位符引用同一个原文：译文跟着那里的叫法走，
    // 不会出现“引导页让你找‘A’，菜单里却叫‘B’”
    let again = match keymap.hint(Action::Help) {
        Some(key) => tr_fmt!(
            "按 {key}，或右键菜单里的“{menu}”",
            menu = menu_path(tr("更多"), tr("操作一览")),
            key = key
        ),
        None => tr_fmt!(
            "右键菜单里的“{menu}”",
            menu = menu_path(tr("更多"), tr("操作一览"))
        ),
    };
    let settings = match keymap.hint(Action::Settings) {
        Some(key) => tr_fmt!(
            "按 {key} 打开设置，在“{page}”页里改（鼠标的写法也在那里）",
            page = tr("快捷键"),
            key = key
        ),
        None => tr_fmt!(
            "右键菜单里的“{menu}”，在“{page}”页里改（鼠标的写法也在那里）",
            menu = tr("设置…"),
            page = tr("快捷键")
        ),
    };
    let mut rows = vec![
        row(tr("再看这一页"), again),
        row(tr("关闭"), "Esc".to_string()),
        row(tr("改键位"), settings),
    ];
    // 设为默认看图软件：各系统有各系统的说法
    rows.push(row(tr("默认看图软件"), default_viewer_tip()));
    Group {
        title: tr("提示"),
        plot: None,
        rows,
    }
}

/// 怎么把 pikna 设成默认看图软件。
fn default_viewer_tip() -> String {
    if cfg!(windows) {
        tr_fmt!(
            "右键菜单里的“{menu}”：勾上格式点一下；系统不收就退回设置页，在那里点选",
            menu = menu_path(tr("更多"), tr("设为默认看图软件…"))
        )
    } else if cfg!(target_os = "macos") {
        tr_fmt!(
            "右键菜单里的“{menu}”会说明在访达里怎么设（默认程序归访达管）",
            menu = menu_path(tr("更多"), tr("设为默认看图软件"))
        )
    } else {
        tr_fmt!(
            "右键菜单里的“{menu}”，点一下就设好",
            menu = menu_path(tr("更多"), tr("设为默认看图软件"))
        )
    }
}

/// 操作一览的清单，照 `keymap` 现在的样子排。
pub fn sheet(keymap: &Keymap) -> Sheet {
    let mut groups = vec![mouse_group(keymap)];
    groups.extend(
        KEY_GROUPS
            .iter()
            .filter_map(|(title, actions)| key_group(keymap, title.tr(), actions)),
    );
    groups.push(tips_group(keymap));
    Sheet { groups }
}
