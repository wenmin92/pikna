//! 用户意图的执行：工具栏按钮、右键菜单与快捷键最终都落到 `run`。

use std::borrow::Cow;
use std::path::Path;

use pikna_raster::Fx;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, WindowLevel};

use super::dialog::Purpose;
use super::tools::{FilterKind, SettingsLanding, Tool, ToolKind};
use super::{App, Drag, Modal, Pending, DONE_FLASH};
use crate::archive;
use crate::codec;
use crate::config::{ToolSpec, MAX_TOOLS};
use crate::edit::EditOp;
use crate::folder::{SortKey, Way};
use crate::i18n::{n_, tr, Msg};
use crate::keymap::Keymap;
use crate::platform::{self, assoc, FileFilter, MenuEntry, Request};
use crate::source::Source;
use crate::ui::overlay::Tone;
use crate::ui::toolbar::{Action, Look};
use crate::view::{OpenZoom, Side, ZOOM_PRESETS};

/// 右键菜单的一项。
enum Item {
    /// 一个动作；快捷键提示按当前的按键设置自动补在标签后面。
    Act(Action, Msg),
    /// 展开子菜单的一项。
    Sub(Msg, &'static [Item]),
    /// “外部工具”子菜单：配置里有外部工具才会出现。
    Tools,
    Sep,
}

/// “编辑”子菜单：编辑视图与对比，再按编辑视图工具栏上的分法收好（旋转、裁剪、缩放、画布、调色、滤镜），
/// 末尾是撤销与重做。旋转、调色、滤镜这三个子菜单就是工具栏上同名下拉按钮的菜单（见 [`bar_menu`]）。
const EDIT_MENU: &[Item] = &[
    Item::Act(Action::EditView, n_("编辑视图")),
    Item::Act(Action::Compare, n_("对比")),
    Item::Sep,
    Item::Sub(n_("旋转"), ROTATE_MENU),
    Item::Act(Action::Crop, n_("裁剪…")),
    Item::Act(Action::Resize, n_("缩放…")),
    Item::Act(Action::Expand, n_("扩展画布…")),
    Item::Sep,
    Item::Sub(n_("调色"), COLOR_MENU),
    Item::Sub(n_("滤镜"), FILTER_MENU),
    Item::Sep,
    Item::Act(Action::Undo, n_("撤销")),
    Item::Act(Action::Redo, n_("重做")),
];

/// 编辑视图工具栏上“旋转”按钮的下拉菜单。
const ROTATE_MENU: &[Item] = &[
    Item::Act(Action::RotateLeft, n_("向左旋转")),
    Item::Act(Action::RotateRight, n_("向右旋转")),
    Item::Act(Action::FlipH, n_("水平翻转")),
    Item::Act(Action::FlipV, n_("垂直翻转")),
    Item::Sep,
    Item::Act(Action::RotateAny, n_("任意角度旋转…")),
    Item::Act(Action::Perspective, n_("透视校正…")),
];

/// “调色”按钮的下拉菜单：改颜色的编辑。
const COLOR_MENU: &[Item] = &[
    Item::Act(Action::Adjust, n_("色彩校正…")),
    Item::Act(Action::Levels, n_("色阶…")),
    Item::Act(Action::Tone, n_("明暗域…")),
    Item::Act(Action::Balance, n_("色彩平衡…")),
    Item::Act(Action::ColorFilter, n_("颜色滤镜…")),
    Item::Act(Action::ReplaceColor, n_("替换颜色…")),
    Item::Sep,
    Item::Act(Action::Grayscale, n_("黑白")),
    Item::Act(Action::Sepia, n_("棕褐色")),
    Item::Act(Action::Invert, n_("反色")),
    Item::Act(Action::AutoLevels, n_("自动色阶")),
    Item::Act(Action::Equalize, n_("均衡化")),
];

/// “滤镜”按钮的下拉菜单：改质感与风格的编辑。
const FILTER_MENU: &[Item] = &[
    Item::Act(Action::Blur, n_("模糊…")),
    Item::Act(Action::Sharpen, n_("锐化…")),
    Item::Act(Action::Denoise, n_("降噪…")),
    Item::Sep,
    Item::Act(Action::Emboss, n_("浮雕")),
    Item::Act(Action::Edges, n_("提取边缘")),
    Item::Sep,
    Item::Act(Action::Mosaic, n_("马赛克…")),
    Item::Act(Action::Posterize, n_("色调分离…")),
    Item::Act(Action::OilPaint, n_("油画…")),
    Item::Act(Action::Diffuse, n_("扩散…")),
    Item::Act(Action::SoftFocus, n_("柔焦…")),
];

/// 编辑视图工具栏上第 `n` 个下拉按钮（见 [`Action::EditMenu`]）的菜单。
fn bar_menu(n: u8) -> Option<&'static [Item]> {
    match n {
        0 => Some(ROTATE_MENU),
        1 => Some(COLOR_MENU),
        2 => Some(FILTER_MENU),
        _ => None,
    }
}

/// “排序”子菜单：翻页的顺序。
const SORT_MENU: &[Item] = &[
    Item::Act(Action::SortName, n_("名称")),
    Item::Act(Action::SortDate, n_("修改时间")),
    Item::Act(Action::SortSize, n_("大小")),
    Item::Act(Action::SortExt, n_("扩展名")),
    Item::Act(Action::SortCreated, n_("创建时间")),
    Item::Act(Action::SortTaken, n_("拍摄日期")),
    Item::Act(Action::SortRandom, n_("随机（再选重新洗牌）")),
    Item::Sep,
    Item::Act(Action::SortReverse, n_("倒序")),
];

/// “对比参照”子菜单：拿一张图去比各张图（见 [`super::reference`]）。平时的“对比”在“编辑”菜单里。
const REFERENCE_MENU: &[Item] = &[
    Item::Act(Action::SetReference, n_("把这张图定为参照")),
    Item::Act(Action::CompareWith, n_("与另一张图对比…")),
    Item::Act(Action::ClearReference, n_("取消对比参照")),
];

/// “缩放到”子菜单：固定的几档倍率（序号对着 [`ZOOM_PRESETS`]，见 [`Action::ZoomTo`]），
/// 再加三种按窗口算的缩放。
const ZOOM_MENU: &[Item] = &[
    Item::Act(Action::ZoomTo(0), n_("25%")),
    Item::Act(Action::ZoomTo(1), n_("50%")),
    Item::Act(Action::ZoomTo(2), n_("100%")),
    Item::Act(Action::ZoomTo(3), n_("200%")),
    Item::Act(Action::ZoomTo(4), n_("400%")),
    Item::Act(Action::ZoomTo(5), n_("800%")),
    Item::Sep,
    Item::Act(Action::FitWidth, n_("适应宽度")),
    Item::Act(Action::FitHeight, n_("适应高度")),
    Item::Act(Action::Fill, n_("填满窗口")),
];

/// “文件”子菜单：新开、重新载入，保存与打印，对磁盘上这个文件做的事（复制、文件管理器、属性、设为壁纸），改名与删除。
const FILE_MENU: &[Item] = &[
    Item::Act(Action::NewWindow, n_("新窗口")),
    Item::Act(Action::Paste, n_("从剪贴板打开")),
    Item::Act(Action::Reload, n_("重新载入")),
    Item::Sep,
    Item::Act(Action::Save, n_("另存为…")),
    Item::Act(Action::SaveOver, n_("覆盖保存")),
    Item::Act(Action::Print, PRINT_LABEL),
    Item::Sep,
    Item::Act(Action::CopyFile, n_("复制文件")),
    Item::Act(Action::CutFile, n_("剪切文件")),
    Item::Act(Action::CopyPath, n_("复制文件路径")),
    Item::Act(Action::Reveal, n_("在文件管理器中显示")),
    Item::Act(Action::Properties, PROPERTIES_LABEL),
    Item::Act(Action::Wallpaper, n_("设为桌面壁纸")),
    Item::Sep,
    Item::Act(Action::Rename, n_("重命名…")),
    Item::Act(Action::Delete, DELETE_LABEL),
];

/// “视图”子菜单：缩放，幻灯片，窗口的摆放。全屏最常用，放在主菜单上。
const VIEW_MENU: &[Item] = &[
    Item::Act(Action::ZoomIn, n_("放大")),
    Item::Act(Action::ZoomOut, n_("缩小")),
    Item::Act(Action::Fit, n_("适应屏幕")),
    Item::Act(Action::Actual, n_("实际大小 (100%)")),
    Item::Sub(n_("缩放到"), ZOOM_MENU),
    Item::Sep,
    Item::Act(Action::Slideshow, n_("幻灯片")),
    Item::Act(Action::OnTop, n_("窗口置顶")),
    Item::Act(Action::CenterWindow, n_("窗口居中")),
];

/// “翻页”子菜单：上一张、下一张在主菜单上，这里是跳得更远的去处，以及翻页的顺序。
/// 组名与操作一览、命令面板里的一致。
const GO_MENU: &[Item] = &[
    Item::Act(Action::First, n_("第一张")),
    Item::Act(Action::Last, n_("最后一张")),
    Item::Sep,
    Item::Act(Action::PrevFolder, n_("上一个文件夹")),
    Item::Act(Action::NextFolder, n_("下一个文件夹")),
    Item::Sep,
    Item::Act(Action::FileList, n_("文件列表…")),
    Item::Act(Action::Strip, n_("缩略图条")),
    Item::Act(Action::Gallery, n_("画廊")),
    Item::Sep,
    Item::Sub(n_("排序"), SORT_MENU),
];

/// “图像”子菜单：看这张图的信息、取色与颜色通道，动画与多页的帧，拿另一张图来对比。
const IMAGE_MENU: &[Item] = &[
    Item::Act(Action::Info, n_("显示信息")),
    Item::Act(Action::Exif, n_("详细信息（EXIF）")),
    Item::Act(Action::PickColor, n_("取色")),
    Item::Act(Action::ChannelNext, n_("颜色通道")),
    Item::Sep,
    Item::Act(Action::Pause, n_("暂停动画")),
    Item::Act(Action::FramePrev, n_("上一帧 / 上一页")),
    Item::Act(Action::FrameNext, n_("下一帧 / 下一页")),
    Item::Act(Action::ExportFrames, n_("导出全部帧…")),
    Item::Sep,
    Item::Sub(n_("对比参照"), REFERENCE_MENU),
];

/// “工具”子菜单：识别文字、贴图，批量处理。用户自己配置的外部工具另在主菜单上（见 [`Item::Tools`]）。
const TOOLS_MENU: &[Item] = &[
    Item::Act(Action::Ocr, n_("识别文字…")),
    Item::Act(Action::Pin, n_("贴图")),
    Item::Act(Action::PinClipboard, n_("贴剪贴板里的图")),
    Item::Sep,
    Item::Act(Action::Convert, n_("批量转换…")),
    Item::Act(Action::BatchRename, n_("批量重命名…")),
];

/// “更多”子菜单：找命令与看操作一览，改配置文件，设为默认看图软件。
const MORE_MENU: &[Item] = &[
    Item::Act(Action::Palette, n_("命令面板…")),
    Item::Act(Action::Help, n_("操作一览")),
    Item::Sep,
    Item::Act(Action::EditConfig, n_("编辑配置文件…")),
    Item::Act(Action::SetDefault, SET_DEFAULT_LABEL),
];

/// 右键菜单：主菜单只放最常用的几项和各个子菜单，默认的 640×480 窗口里放得下、不用滚动
/// （有测试看着）；每个命令只出现一次，罕用的收进子菜单，找不到就用命令面板。
const MENU: &[Item] = &[
    Item::Act(Action::Open, n_("打开…")),
    Item::Act(Action::Prev, n_("上一张")),
    Item::Act(Action::Next, n_("下一张")),
    Item::Sub(n_("翻页"), GO_MENU),
    Item::Sep,
    Item::Act(Action::Fullscreen, n_("全屏")),
    Item::Act(Action::Copy, n_("复制图像")),
    Item::Sep,
    Item::Sub(n_("文件"), FILE_MENU),
    Item::Sub(n_("编辑"), EDIT_MENU),
    Item::Sub(n_("视图"), VIEW_MENU),
    Item::Sub(n_("图像"), IMAGE_MENU),
    Item::Sub(n_("工具"), TOOLS_MENU),
    Item::Tools,
    Item::Sep,
    Item::Act(Action::Settings, n_("设置…")),
    Item::Sub(n_("更多"), MORE_MENU),
    Item::Act(Action::Close, n_("退出")),
];

/// Windows 上点了会打开向导（所以有省略号）；其他系统点一下就送去打印了。
const PRINT_LABEL: Msg = if cfg!(windows) {
    n_("打印…")
} else {
    n_("打印（默认打印机）")
};

/// 属性这一项在菜单里的字：macOS 的访达里叫“显示简介”；别处点开的是系统的对话框（所以有省略号）。
const PROPERTIES_LABEL: Msg = if cfg!(target_os = "macos") {
    n_("显示简介")
} else {
    n_("属性…")
};

/// 删除这一项在菜单里的字：说明文件去了哪里。
const DELETE_LABEL: Msg = if cfg!(target_os = "macos") {
    n_("移到废纸篓")
} else {
    n_("删除（放进回收站）")
};

/// Windows 上要打开“默认程序”页、最后一步到系统设置页里点选（所以有省略号）；
/// Linux 上点一下就设好了；macOS 上点一下是说明在访达里怎么设（默认程序归访达管）。
const SET_DEFAULT_LABEL: Msg = if cfg!(windows) {
    n_("设为默认看图软件…")
} else {
    n_("设为默认看图软件")
};

/// 建菜单时要参照的现状。
struct MenuCx<'a> {
    look: &'a Look,
    keymap: &'a Keymap,
    tools: &'a [ToolSpec],
}

/// 标签后面接上快捷键提示（`\t` 后面的是提示，菜单把它靠右排）。
fn with_hint(label: &str, hint: Option<String>) -> Cow<'static, str> {
    match hint {
        Some(hint) => Cow::Owned(format!("{label}\t{hint}")),
        None => Cow::Owned(label.to_string()),
    }
}

/// 外部工具的名字当菜单标签用：制表符会被当成快捷键提示的分隔，原生菜单里的 `&` 是加速键标记。
fn tool_label(name: &str, native: bool) -> String {
    let name = name.replace('\t', " ");
    if native {
        name.replace('&', "&&")
    } else {
        name
    }
}

/// “外部工具”子菜单；一个工具也没配置就没有这一项。
fn tools_entry(cx: &MenuCx, actions: &mut Vec<Action>) -> Option<MenuEntry<'static>> {
    if cx.tools.is_empty() {
        return None;
    }
    let native = platform::native_menu();
    let items = cx
        .tools
        .iter()
        .take(MAX_TOOLS)
        .enumerate()
        .map(|(i, tool)| {
            let action = Action::Tool(i as u8);
            actions.push(action);
            MenuEntry::Item {
                id: actions.len() as u32,
                label: with_hint(&tool_label(&tool.name, native), cx.keymap.hint(action)),
                checked: false,
                enabled: cx.look.enabled(action),
            }
        })
        .collect();
    Some(MenuEntry::Submenu {
        label: Cow::Borrowed(tr("外部工具")),
        items,
    })
}

/// 把菜单定义变成平台菜单项；菜单项的编号从 1 起，依次对应 `actions` 里的动作。
fn build_menu(items: &[Item], cx: &MenuCx, actions: &mut Vec<Action>) -> Vec<MenuEntry<'static>> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Item::Sep => out.push(MenuEntry::Separator),
            Item::Act(action, label) => {
                actions.push(*action);
                out.push(MenuEntry::Item {
                    id: actions.len() as u32,
                    label: with_hint(label.tr(), cx.keymap.hint(*action)),
                    checked: cx.look.active(*action),
                    enabled: cx.look.enabled(*action),
                });
            }
            Item::Sub(label, sub) => out.push(MenuEntry::Submenu {
                label: Cow::Borrowed(label.tr()),
                items: build_menu(sub, cx, actions),
            }),
            Item::Tools => out.extend(tools_entry(cx, actions)),
        }
    }
    out
}

/// 画廊开着时灰着的命令（见 [`Action::in_gallery`]）的原因：画廊盖着画面，对着画面的命令都停着。
pub(super) const GALLERY_WHY: Msg = n_("画廊开着：先打开一张图，或按 Esc 回到看图");

/// 动作灰着、又被点了（或按了快捷键）时该说的话。只有从界面上看不出原因的才说：
/// “对比”要等图有了改动或定了对比参照，取消参照要有参照才行；路径、重新载入与覆盖保存只对磁盘上的文件有用，
/// 压缩包里的图与粘贴来的图不行，覆盖保存还要有改动可存，删除与复制文件也要是磁盘上的独立文件；
/// 随机排序时倒序没有意义；只有一张图时没有别的可转到（文件列表）；对比时取不了色、看不了通道。
/// 画廊开着时，对着画面的命令都停着：按了没反应的，说一声原因（画廊的底栏上面留得出信息条的位置）。
/// 其余灰着的按钮（面板开着、没有图……），原因一眼就看得出，什么也不说（`None`）。
pub(super) fn disabled_reason(action: Action, look: &Look) -> Option<&'static str> {
    if look.gallery_on && !action.in_gallery() {
        return Some(GALLERY_WHY.tr());
    }
    // 压缩包里的一张只是压缩包里的一份，没有单独的文件可删、可复制（画廊里选中的是压缩包里的一格时也一样）
    if look.has_file && !look.loose_file {
        match action {
            Action::Delete => return Some(tr("压缩包里的图不能单独删除")),
            Action::CopyFile | Action::CutFile => {
                return Some(tr("压缩包里的图没有单独的文件可复制"))
            }
            _ => {}
        }
    }
    if !look.has_picture {
        return None;
    }
    match action {
        // 画廊要站在文件夹里，而且编辑视图、幻灯片与对比都不在；面板开着时原因看得见（先关面板）
        Action::Gallery if look.tool_open => None,
        Action::Gallery if !look.has_file => Some(tr("粘贴来的图不在文件夹里，排不成画廊")),
        Action::Gallery if look.edit_view => Some(tr("编辑视图里不开画廊，先回到看图")),
        Action::Gallery if look.slideshow_on => Some(tr("放映幻灯片时不开画廊，先停下来")),
        Action::Gallery if look.compare_on => Some(tr("对比时不开画廊，先切回这张图自己的画面")),
        Action::Compare if !look.tool_open && !look.has_original && !look.has_reference => {
            Some(tr("没有可对比的：没改过，也没定对比参照"))
        }
        // 取消参照：没有参照就没得取消（面板开着时也能取消，所以这里不看面板）
        Action::ClearReference if !look.has_reference => Some(tr("没有定着对比参照")),
        Action::CopyPath if look.has_file => Some(tr("压缩包里的图没有单独的文件路径")),
        Action::CopyPath | Action::Reload if !look.has_file => Some(tr("粘贴来的图没有对应的文件")),
        // 面板开着时灰着的原因看得见：先关面板
        Action::SaveOver if look.tool_open => None,
        Action::SaveOver if !look.has_file => Some(tr("粘贴来的图还没有文件，请用“另存为”")),
        Action::SaveOver if !look.loose_file => Some(tr("压缩包里的图不能改写，请用“另存为”")),
        Action::SaveOver if !look.unsaved => Some(tr("这张图还没有改动，没有可存的")),
        // 洗出来的牌没有正倒之分：别让人以为是坏了
        Action::SortReverse if !look.tool_open && look.sort.key == SortKey::Random => {
            Some(tr("随机排序没有顺序可倒，要倒序请先换一种排序"))
        }
        Action::FileList if !look.tool_open && !look.can_navigate => {
            Some(tr("这里只有一张图，没有别的可转到"))
        }
        // 粘贴来的图不站在哪个文件夹里；面板开着时原因看得见（先关面板）
        Action::PrevFolder | Action::NextFolder if !look.tool_open && !look.has_file => {
            Some(tr("粘贴来的图不在文件夹里"))
        }
        // 对比时画面上的不是现在这张的像素；面板开着时原因看得见（先关面板）
        Action::PickColor if !look.tool_open && look.compare_on => {
            Some(tr("对比时取不了色，先切回这张图自己的画面"))
        }
        // 同理：对比时画面是另一幅、分屏或差异，看通道换的是这张图自己的画面
        Action::ChannelNext | Action::ChannelPrev if !look.tool_open && look.compare_on => {
            Some(tr("对比时看不了通道，先切回这张图自己的画面"))
        }
        // 多页文档（多页 TIFF、PDF……）的页有批量转换管着；单张的图没有帧可导。
        // 面板开着时原因看得见（先关面板）
        Action::ExportFrames if !look.tool_open && !look.is_animation => Some(if look.animated {
            tr("多页文档的页请用“批量转换”导出，页码写 all")
        } else {
            tr("这张图不是动画，没有帧可导出")
        }),
        _ => None,
    }
}

impl App {
    /// 动作点了没反应（灰着）时，说一声为什么（见 [`disabled_reason`]）。
    pub(super) fn explain_disabled(&mut self, action: Action) {
        if let Some(why) = disabled_reason(action, &self.toolbar_look()) {
            self.flash(why.into(), Tone::Normal, Some(DONE_FLASH));
        }
    }

    /// 各动作当前是否可用、哪些处于开启状态（悬停与按下由工具栏自己补上）。
    pub(super) fn toolbar_look(&self) -> Look {
        Look {
            info_on: self.show_info,
            exif_on: self.sheet_is_open(),
            help_on: self.help_is_open(),
            strip_on: self.strip.on,
            gallery_on: self.gallery.is_some(),
            fullscreen_on: self.fullscreen,
            slideshow_on: self.slideshow.is_some(),
            animated: self.pic.as_ref().is_some_and(|p| p.flippable()),
            paged: self.pic.as_ref().is_some_and(|p| p.paged),
            is_animation: self.pic.as_ref().is_some_and(|p| p.animated()),
            paused: self.anim_paused,
            on_top_on: self.on_top,
            can_pin: self.window.as_deref().is_some_and(platform::can_pin),
            can_navigate: self.list.len() > 1,
            has_picture: self.pic.is_some(),
            // 文件类命令对着的那一项（画廊开着是选中的那一格，见 [`App::file_target`]）：
            // 磁盘上有它的文件（或压缩包）；粘贴来的图没有
            has_file: self.file_target().is_some_and(|s| s.container().is_some()),
            loose_file: matches!(self.file_target(), Some(Source::File(_))),
            can_undo: self.history.can_undo() && !self.editing(),
            can_redo: self.history.can_redo() && !self.editing(),
            unsaved: self.has_unsaved(),
            tool_open: self.tool.is_some(),
            tool_count: self.settings.config.tools.len().min(MAX_TOOLS),
            sort: self.list.order(),
            edit_view: self.edit_view,
            compare_on: self.compare_mode().is_comparing(),
            pick_on: self.picker,
            channel_on: self.channel.is_some(),
            has_original: self.has_original(),
            has_reference: self.reference.is_some(),
            tool_switchable: self.edit_view && self.tool.as_ref().is_some_and(Tool::edits_picture),
            ..Look::default()
        }
    }

    /// 执行动作；缩放类动作以窗口里画面那一块的中心为不动点（键盘与工具栏触发；平时就是窗口中心）。
    pub(super) fn run(&mut self, el: &ActiveEventLoop, action: Action) {
        let center = self.area_center();
        self.run_at(el, action, center);
    }

    /// 执行动作；缩放类动作以 `anchor`（窗口内的位置）为不动点：
    /// 鼠标与滚轮触发的用指针所在处，别的用画面那一块的中心。
    pub(super) fn run_at(&mut self, el: &ActiveEventLoop, action: Action, anchor: (f64, f64)) {
        // 提问开着时只认提问自己的按键；窗口的关闭按钮例外（等于再提一次退出）
        if matches!(self.modal, Some(Modal::Unsaved(_))) && action != Action::Close {
            return;
        }
        if !self.toolbar_look().enabled(action) {
            self.explain_disabled(action);
            return;
        }
        // 编辑视图里改图的面板开着，又点了别的编辑：先收起面板（等于点了它的“取消”），再做新的
        if action.edits_picture() && self.tool.as_ref().is_some_and(Tool::edits_picture) {
            self.close_tool();
        }
        match action {
            Action::Prev => self.step_file(el, -1),
            Action::Next => self.step_file(el, 1),
            // 画廊开着时画面看不见，“放大”“缩小”调的是缩略图的大小
            Action::ZoomOut if self.gallery.is_some() => self.gallery_zoom(-1.0),
            Action::ZoomIn if self.gallery.is_some() => self.gallery_zoom(1.0),
            Action::ZoomOut => self.zoom_steps(-1.0, anchor),
            Action::ZoomIn => self.zoom_steps(1.0, anchor),
            Action::Fit => self.toggle_fit(anchor),
            Action::Actual => self.zoom_to(1.0, anchor),
            Action::FitWidth => self.fit_to(OpenZoom::FitWidth),
            Action::FitHeight => self.fit_to(OpenZoom::FitHeight),
            Action::Fill => self.fit_to(OpenZoom::Fill),
            Action::PanLeft => self.pan_side(Side::Left, false),
            Action::PanRight => self.pan_side(Side::Right, false),
            Action::PanUp => self.pan_side(Side::Top, false),
            Action::PanDown => self.pan_side(Side::Bottom, false),
            Action::PanToLeft => self.pan_side(Side::Left, true),
            Action::PanToRight => self.pan_side(Side::Right, true),
            Action::PanToTop => self.pan_side(Side::Top, true),
            Action::PanToBottom => self.pan_side(Side::Bottom, true),
            Action::ZoomTo(n) => {
                if let Some(zoom) = ZOOM_PRESETS.get(usize::from(n)) {
                    self.zoom_to(*zoom, anchor);
                }
            }
            Action::Open => self.open_dialog(),
            Action::NewWindow => self.new_window(),
            Action::PrevFolder => self.hop_folder(el, Way::Previous),
            Action::NextFolder => self.hop_folder(el, Way::Next),
            Action::Paste => self.paste_open(),
            Action::Save => self.save_as(),
            Action::SaveOver => self.save_over(),
            Action::Convert => self.open_tool(ToolKind::Convert),
            Action::Ocr => self.open_tool(ToolKind::Ocr),
            Action::Pin => self.pin_picture(),
            Action::PinClipboard => self.pin_clipboard(),
            Action::RotateLeft => self.edit(EditOp::RotateLeft),
            Action::RotateRight => self.edit(EditOp::RotateRight),
            Action::FlipH => self.edit(EditOp::FlipH),
            Action::FlipV => self.edit(EditOp::FlipV),
            Action::RotateAny => self.open_tool(ToolKind::Rotate),
            Action::Perspective => self.open_tool(ToolKind::Perspective),
            Action::Crop => self.open_tool(ToolKind::Crop),
            Action::Resize => self.open_tool(ToolKind::Resize),
            Action::Expand => self.open_tool(ToolKind::Expand),
            Action::Adjust => self.open_tool(ToolKind::Filter(FilterKind::Adjust)),
            Action::Blur => self.open_tool(ToolKind::Filter(FilterKind::Blur)),
            Action::Sharpen => self.open_tool(ToolKind::Filter(FilterKind::Sharpen)),
            Action::Mosaic => self.open_tool(ToolKind::Filter(FilterKind::Mosaic)),
            Action::Posterize => self.open_tool(ToolKind::Filter(FilterKind::Posterize)),
            Action::Denoise => self.open_tool(ToolKind::Filter(FilterKind::Denoise)),
            Action::SoftFocus => self.open_tool(ToolKind::Filter(FilterKind::SoftFocus)),
            Action::Diffuse => self.open_tool(ToolKind::Filter(FilterKind::Diffuse)),
            Action::OilPaint => self.open_tool(ToolKind::Filter(FilterKind::OilPaint)),
            Action::Levels => self.open_tool(ToolKind::Filter(FilterKind::Levels)),
            Action::Tone => self.open_tool(ToolKind::Filter(FilterKind::Tone)),
            Action::Balance => self.open_tool(ToolKind::Filter(FilterKind::Balance)),
            Action::ColorFilter => self.open_tool(ToolKind::Filter(FilterKind::ColorFilter)),
            Action::ReplaceColor => self.open_tool(ToolKind::Filter(FilterKind::ReplaceColor)),
            Action::Grayscale => self.edit(EditOp::Effect(Fx::Grayscale)),
            Action::Sepia => self.edit(EditOp::Effect(Fx::Sepia)),
            Action::Invert => self.edit(EditOp::Effect(Fx::Invert)),
            Action::Emboss => self.edit(EditOp::Effect(Fx::Emboss)),
            Action::Edges => self.edit(EditOp::Effect(Fx::Edges)),
            Action::Equalize => self.edit(EditOp::Effect(Fx::Equalize)),
            Action::AutoLevels => self.edit(EditOp::Effect(Fx::AutoLevels)),
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::EditView => self.toggle_edit_view(),
            Action::Compare => {
                // 对比时看的不是现在这张的像素，取色、看通道都让位
                self.pick_off();
                self.channel_off();
                self.cycle_compare();
            }
            Action::SetReference => self.set_reference(),
            Action::ClearReference => self.clear_reference(),
            Action::CompareWith => self.compare_with(),
            Action::EditMenu(n) => self.show_bar_menu(el, n),
            Action::Info => {
                self.show_info = !self.show_info;
                // 下次启动还是这样
                self.settings.state.info = self.show_info;
                self.settings.save_state();
                self.request_redraw();
            }
            Action::Exif => self.toggle_sheet(),
            Action::Strip => self.toggle_strip(),
            Action::Gallery => self.toggle_gallery(),
            Action::PickColor => self.toggle_pick(),
            Action::ChannelNext => self.step_channel(1),
            Action::ChannelPrev => self.step_channel(-1),
            Action::Help => self.toggle_help(),
            Action::Fullscreen => self.toggle_fullscreen(),
            Action::Slideshow => self.toggle_slideshow(),
            Action::Pause => self.toggle_pause(),
            Action::FramePrev => self.step_frame(el, -1),
            Action::FrameNext => self.step_frame(el, 1),
            Action::ExportFrames => self.export_frames(),
            Action::OnTop => self.toggle_on_top(),
            Action::Copy => self.copy_image(),
            Action::CopyFile => self.copy_file(),
            Action::CutFile => self.cut_file(),
            Action::CopyPath => self.copy_path(),
            Action::Properties => self.show_properties(),
            Action::Reload => self.reload(el),
            Action::CenterWindow => self.center_window(),
            Action::Reveal => {
                if let Some(file) = self.file_target().and_then(Source::container) {
                    platform::reveal_in_file_manager(file);
                }
            }
            Action::Print => self.print(),
            Action::Wallpaper => self.set_wallpaper(),
            Action::Delete => self.delete_target(),
            Action::Rename => self.open_tool(ToolKind::Rename),
            Action::BatchRename => self.open_tool(ToolKind::BatchRename),
            Action::SortName => self.sort_by(SortKey::Name),
            Action::SortDate => self.sort_by(SortKey::Modified),
            Action::SortSize => self.sort_by(SortKey::Size),
            Action::SortExt => self.sort_by(SortKey::Extension),
            Action::SortCreated => self.sort_by(SortKey::Created),
            Action::SortTaken => self.sort_by(SortKey::Taken),
            Action::SortRandom => self.sort_by(SortKey::Random),
            Action::SortReverse => self.reverse_sort(),
            Action::Close => self.attempt(el, Pending::Exit),
            Action::First => self.attempt(el, Pending::First),
            Action::Last => self.attempt(el, Pending::Last),
            Action::FileList => self.open_tool(ToolKind::Files),
            Action::Escape => {
                // 一层层退：画廊盖在最上面，先收它；再放下拖到一半的框，再退出取色、回到彩色（看通道），
                // 再停幻灯片，再收起面板（操作一览、详细信息），然后收起对比、退出编辑视图，再退出全屏，
                // 最后才退出程序
                if self.close_gallery()
                    || self.cancel_band()
                    || self.pick_off()
                    || self.channel_off()
                {
                    // 画廊、框、取色、通道收起来就是这一下 Esc 的全部
                } else if self.slideshow.is_some() {
                    self.stop_slideshow();
                } else if self.close_help() || self.close_sheet() {
                    // 面板收起来就是这一下 Esc 的全部
                } else if self.close_compare() || self.leave_edit_view() {
                    // 对比、编辑视图收起来同理
                } else if self.fullscreen {
                    self.toggle_fullscreen();
                } else {
                    self.attempt(el, Pending::Exit);
                }
            }
            Action::ShowMenu => self.show_menu(el),
            Action::Settings => self.open_settings(el, SettingsLanding::General),
            Action::Palette => self.open_tool(ToolKind::Palette),
            Action::EditConfig => self.edit_config(),
            // Windows 上有一页专门挑格式、一键设成默认；别的系统登记一下就是了
            Action::SetDefault if assoc::CAN_CLAIM => {
                self.open_settings(el, SettingsLanding::DefaultApps)
            }
            Action::SetDefault => {
                // 结果已经在信息条里说了
                let _ = self.set_default_viewer();
            }
            Action::Tool(n) => self.run_tool(n),
        }
    }

    /// 弹出“打开文件”对话框，选中后打开该图像（及其同目录的图像）或压缩包。
    fn open_dialog(&mut self) {
        let images: Vec<&str> = codec::image_exts().collect();
        let archives: Vec<&str> = archive::archive_exts().collect();
        let both: Vec<&str> = images.iter().chain(&archives).copied().collect();
        let filters = vec![
            FileFilter::new(tr("图像与压缩包"), &both),
            FileFilter::new(tr("图像文件"), &images),
            FileFilter::new(tr("压缩包"), &archives),
        ];
        // 从当前图像（或压缩包）所在的文件夹开始浏览
        let current = self
            .list
            .current()
            .and_then(Source::container)
            .map(Path::to_path_buf);
        self.ask(Purpose::Open, Request::Open { filters, current });
    }

    /// 菜单或对话框开着的时候鼠标事件都被吃掉了，别留下过期的悬停与按下状态。
    pub(super) fn forget_pointer_state(&mut self) {
        self.drag = Drag::Idle;
        self.divider_drag = false;
        self.welcome.forget_pointer();
        self.chrome.release();
    }

    /// 在光标处弹出右键菜单（指针不在窗口里——例如按菜单键——就在窗口中心）。
    /// 原生菜单（Windows）会等到选完才返回，选中的项马上执行；
    /// 窗口内的菜单（其他平台）弹出就返回，选中的项由 `popup` 模块在之后执行。
    pub(super) fn show_menu(&mut self, el: &ActiveEventLoop) {
        let anchor = if self.inside {
            self.cursor
        } else {
            self.area_center()
        };
        self.pop_menu(el, MENU, anchor);
    }

    /// 编辑视图工具栏上第 `n` 个下拉按钮被点了：在按钮正下方弹出它的菜单。
    pub(super) fn show_bar_menu(&mut self, el: &ActiveEventLoop, n: u8) {
        let Some(items) = bar_menu(n) else {
            return;
        };
        let lay = self.toolbar_layout();
        let Some(cell) = lay.cells.iter().find(|c| c.action == Action::EditMenu(n)) else {
            return;
        };
        let anchor = (f64::from(cell.x), f64::from(lay.bar_h));
        self.pop_menu(el, items, anchor);
    }

    /// 在窗口内的 `anchor` 处弹出 `items` 这份菜单（做法见 [`App::show_menu`]）。
    fn pop_menu(&mut self, el: &ActiveEventLoop, items: &[Item], anchor: (f64, f64)) {
        let Some(win) = self.window.clone() else {
            return;
        };
        let look = self.toolbar_look();
        let tools = self.settings.config.tools.clone();
        let cx = MenuCx {
            look: &look,
            keymap: &self.keymap,
            tools: &tools,
        };
        let mut actions = Vec::new();
        let entries = build_menu(items, &cx, &mut actions);
        if !platform::native_menu() {
            self.forget_pointer_state();
            self.open_popup(&entries, actions, (anchor.0 as i32, anchor.1 as i32));
            return;
        }
        let origin = win.inner_position().unwrap_or_default();
        let at = (origin.x + anchor.0 as i32, origin.y + anchor.1 as i32);
        let chosen = platform::popup_menu(&win, at, &entries);
        self.forget_pointer_state();
        if let Some(id) = chosen {
            if let Some(&action) = actions.get((id as usize).wrapping_sub(1)) {
                self.run(el, action);
            }
        }
        self.request_redraw();
    }

    /// 窗口置顶开关：开着时总在别的窗口前面。只在这次运行里有效（要每次启动都这样，改配置里的
    /// `window.on_top`）。
    fn toggle_on_top(&mut self) {
        if self.window.is_none() {
            return;
        }
        self.set_on_top(!self.on_top);
        let text = if self.on_top {
            tr("窗口已置顶")
        } else {
            tr("已取消置顶")
        };
        self.flash(text.into(), Tone::Normal, Some(DONE_FLASH));
    }

    /// 让窗口总在最前（或取消）。窗口还没建出来就只记下来，建窗口时照办。
    pub(super) fn set_on_top(&mut self, on: bool) {
        self.on_top = on;
        if let Some(win) = &self.window {
            win.set_window_level(if on {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        }
    }

    /// 进出全屏。进入时窗口铺满当前显示器并重新适应；退出时按图像重新排布窗口。
    pub(super) fn toggle_fullscreen(&mut self) {
        let Some(win) = self.window.clone() else {
            return;
        };
        self.fullscreen = !self.fullscreen;
        if self.fullscreen {
            // 窗口变成整块显示器后会收到 Resized，到时按新尺寸重新居中
            self.view_pristine = true;
            win.set_fullscreen(Some(Fullscreen::Borderless(None)));
        } else {
            win.set_fullscreen(None);
            self.relayout();
        }
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(label(Action::Close), "退出\tEsc");
        assert_eq!(
            label(Action::Reveal),
            "在文件管理器中显示",
            "没有键就不带提示"
        );
        assert_eq!(label(Action::Grayscale), "黑白");
    }

    #[test]
    fn a_rebound_key_shows_up_in_the_menu() {
        let mut problems = Vec::new();
        let keymap = Keymap::configured(
            &[binding("N", "next"), binding("G", "grayscale")],
            &[],
            &mut problems,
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
    fn while_the_gallery_is_open_the_commands_it_stops_say_so_and_the_others_keep_their_own_words()
    {
        let open = Look {
            gallery_on: true,
            has_picture: true,
            has_file: true,
            loose_file: true,
            ..Look::default()
        };
        // 对着画面的命令停着：说是画廊的缘故（底栏上面的信息条里看得见）
        for action in [
            Action::Rename,
            Action::Next,
            Action::Crop,
            Action::Copy,
            Action::Strip,
        ] {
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
        for action in [Action::Delete, Action::Reveal, Action::Properties] {
            assert_eq!(disabled_reason(action, &open), None, "{action:?}");
        }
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
        assert_eq!(
            find(&entries, id),
            Some(("设为桌面壁纸".to_string(), false)),
            "没有默认键，所以没有提示"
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
        let keymap = Keymap::configured(&[], &tools, &mut problems);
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
}
