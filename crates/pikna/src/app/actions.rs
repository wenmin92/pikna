//! 用户意图的执行：工具栏按钮、右键菜单与快捷键最终都落到 `run`。

use std::borrow::Cow;
use std::path::Path;

use pikna_raster::Fx;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, WindowLevel};

use super::dialog::Purpose;
use super::tools::{FilterKind, SettingsLanding, Tool, ToolKind};
use super::{App, Drag, Pending, DONE_FLASH};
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
    Item::Act(Action::Annotate, n_("标注…")),
    Item::Act(Action::Watermark, n_("水印…")),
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
    Item::Act(Action::Minimize, n_("窗口最小化")),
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
    Item::Act(Action::SelectAll, n_("全选")),
    Item::Act(Action::CompareSide, n_("并排对比")),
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
    Item::Act(Action::PinToggle, n_("显示/隐藏贴图")),
    Item::Act(Action::PinRestore, n_("恢复已关贴图")),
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
    Item::Act(Action::CheckUpdate, n_("检查更新…")),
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

/// The delete entry's menu label: says where the file goes. `{trash}` becomes the platform's
/// bin name at render time (macOS 废纸篓, Windows 回收站, Linux 回收站/Trash —
/// see [`crate::platform::trash::trash_name`]).
const DELETE_LABEL: Msg = if cfg!(target_os = "macos") {
    n_("移到{trash}")
} else {
    n_("删除（放进{trash}）")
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
                    label: with_hint(
                        &platform::trash::with_trash(label.tr()),
                        cx.keymap.hint(*action),
                    ),
                    checked: cx.look.active(*action),
                    enabled: cx.look.enabled(*action),
                });
            }
            Item::Sub(label, sub) => out.push(MenuEntry::Submenu {
                label: platform::trash::with_trash(label.tr()),
                items: build_menu(sub, cx, actions),
            }),
            Item::Tools => out.extend(tools_entry(cx, actions)),
        }
    }
    out
}

/// 画廊开着时灰着的命令（见 [`Action::in_gallery`]）的原因：画廊盖着画面，对着画面的命令都停着。
pub(super) const GALLERY_WHY: Msg = n_("画廊开着：先打开一张图，或按 Esc 回到看图");

/// 并排对比开着时灰着的命令（见 [`Action::in_sideby`]）的原因：对比态是只读的，
/// 编辑、文件操作与对着“当前这一张”的动作都说不清是对谁，先退出对比再说。
pub(super) const SIDEBY_WHY: Msg = n_("并排对比开着：先按 Esc 退出对比");

/// 选区不够时的提示：加选、连选的修饰键在 macOS 上是 Cmd，其余是 Ctrl（与 [`PRINT_LABEL`] 一个手法）。
pub(super) const COMPARESIDE_HOW: Msg = if cfg!(target_os = "macos") {
    n_("并排对比要在画廊里选中 2～4 张：Cmd+点加选，Shift+点连选")
} else {
    n_("并排对比要在画廊里选中 2～4 张：Ctrl+点加选，Shift+点连选")
};

/// 动作灰着、又被点了（或按了快捷键）时该说的话。只有从界面上看不出原因的才说：
/// “对比”要等图有了改动或定了对比参照，取消参照要有参照才行；路径、重新载入与覆盖保存只对磁盘上的文件有用，
/// 压缩包里的图与粘贴来的图不行，覆盖保存还要有改动可存，删除与复制文件也要是磁盘上的独立文件；
/// 随机排序时倒序没有意义；只有一张图时没有别的可转到（文件列表）；对比时取不了色、看不了通道。
/// 画廊开着时，对着画面的命令都停着：按了没反应的，说一声原因（画廊的底栏上面留得出信息条的位置）。
/// 其余灰着的按钮（面板开着、没有图……），原因一眼就看得出，什么也不说（`None`）。
pub(super) fn disabled_reason(action: Action, look: &Look) -> Option<&'static str> {
    if look.sideby_on && !action.in_sideby() {
        return Some(SIDEBY_WHY.tr());
    }
    if look.gallery_on && !action.in_gallery() {
        return Some(GALLERY_WHY.tr());
    }
    if !look.gallery_on && action == Action::SelectAll {
        return Some(tr("全选是画廊里的动作：先开画廊（Shift+G）"));
    }
    // 并排对比从画廊的选区进：没开画廊、或选中的格数不对时说一声（2～4 才成局）
    if action == Action::CompareSide && !look.sideby_on {
        if !look.gallery_on {
            return Some(tr(
                "并排对比是画廊里的动作：先开画廊（Shift+G）选中 2～4 张",
            ));
        }
        return Some(COMPARESIDE_HOW.tr());
    }
    // 压缩包里的一张只是压缩包里的一份，没有单独的文件可删、可复制（画廊里选中的是压缩包里的一格时也一样）
    if look.has_file && !look.loose_file {
        match action {
            Action::Delete => return Some(tr("压缩包里的图不能单独删除")),
            Action::CopyFile | Action::CutFile => {
                return Some(tr("压缩包里的图没有单独的文件可复制"))
            }
            Action::Rename => return Some(tr("压缩包里的图不能单独改名")),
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
            // 画廊开着时 Ctrl+Z 对的是删除（编辑历史管不着文件）；看图界面先编辑后删除
            can_undo: if self.gallery.is_some() {
                !self.undo_deletions.is_empty()
            } else {
                self.history.can_undo() || !self.undo_deletions.is_empty()
            } && !self.editing(),
            can_redo: self.history.can_redo() && !self.editing(),
            unsaved: self.has_unsaved(),
            tool_open: self.tool.is_some(),
            tool_dockable: self.tool.as_ref().is_some_and(Tool::docks),
            tool_count: self.settings.config.tools.len().min(MAX_TOOLS),
            sort: self.list.order(),
            edit_view: self.edit_view,
            compare_on: self.compare_mode().is_comparing(),
            pick_on: self.picker,
            channel_on: self.channel.is_some(),
            has_original: self.has_original(),
            has_reference: self.reference.is_some(),
            tool_switchable: self.edit_view && self.tool.as_ref().is_some_and(Tool::edits_picture),
            // 并排对比：开着与否；进它要画廊里选中 2～4 格（画廊没开是 0）
            sideby_on: self.sideby.is_some(),
            compare_picks: self.gallery.as_ref().map_or(0, |g| g.marks_len()),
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
        if self.modal.is_some() && action != Action::Close {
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
            // 并排对比开着时缩放、适应、实际大小都对着格子：画廊在它底下开着，先问对比。
            // 键盘来的对着活跃格正中（`None`）；滚轮在 `wheel_notches` 里就改道了，走不到这里
            Action::ZoomOut if self.sideby.is_some() => self.sideby_zoom(-1.0, None),
            Action::ZoomIn if self.sideby.is_some() => self.sideby_zoom(1.0, None),
            Action::Fit if self.sideby.is_some() => self.sideby_fit(),
            Action::Actual if self.sideby.is_some() => self.sideby_actual(),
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
            Action::PanLeft if self.sideby.is_some() => self.sideby_pan_side(Side::Left, false),
            Action::PanRight if self.sideby.is_some() => self.sideby_pan_side(Side::Right, false),
            Action::PanUp if self.sideby.is_some() => self.sideby_pan_side(Side::Top, false),
            Action::PanDown if self.sideby.is_some() => self.sideby_pan_side(Side::Bottom, false),
            Action::PanToLeft if self.sideby.is_some() => self.sideby_pan_side(Side::Left, true),
            Action::PanToRight if self.sideby.is_some() => self.sideby_pan_side(Side::Right, true),
            Action::PanToTop if self.sideby.is_some() => self.sideby_pan_side(Side::Top, true),
            Action::PanToBottom if self.sideby.is_some() => {
                self.sideby_pan_side(Side::Bottom, true)
            }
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
            Action::PrevFolder => self.hop_folder(Way::Previous),
            Action::NextFolder => self.hop_folder(Way::Next),
            Action::Paste => self.paste_open(),
            Action::Save => self.save_as(),
            Action::SaveOver => self.save_over(),
            Action::Convert => self.open_tool(ToolKind::Convert),
            Action::Ocr => self.open_tool(ToolKind::Ocr),
            Action::Pin => self.pin_picture(),
            Action::PinClipboard => self.pin_clipboard(),
            Action::PinToggle => self.pin_toggle(),
            Action::PinRestore => self.pin_restore(),
            Action::RotateLeft => self.edit(EditOp::RotateLeft),
            Action::RotateRight => self.edit(EditOp::RotateRight),
            Action::FlipH => self.edit(EditOp::FlipH),
            Action::FlipV => self.edit(EditOp::FlipV),
            Action::RotateAny => self.open_tool(ToolKind::Rotate),
            Action::Perspective => self.open_tool(ToolKind::Perspective),
            Action::Crop => self.open_tool(ToolKind::Crop),
            Action::Resize => self.open_tool(ToolKind::Resize),
            Action::Expand => self.open_tool(ToolKind::Expand),
            Action::Annotate => self.open_tool(ToolKind::Annotate),
            Action::Watermark => self.open_tool(ToolKind::Watermark),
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
            Action::CompareSide => {
                if self.sideby.is_some() {
                    self.sideby_exit();
                } else {
                    self.sideby_enter();
                }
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
            Action::SelectAll => self.gallery_select_all(),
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
            Action::Minimize => self.minimize_window(),
            Action::ShowToolbar => {
                // A generous stay: discovery is the point — a screen-reader user arrows
                // through the buttons at their own pace, and can press the key again.
                self.chrome
                    .reveal_keyed(std::time::Instant::now(), std::time::Duration::from_secs(4));
                self.request_redraw();
            }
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
                // 一层层退：先放下画廊里拖到一半的框；并排对比盖在画廊上面，先退出它（回到画廊），
                // 再收画廊；再放下拖到一半的框，
                // 再退出取色、回到彩色（看通道），再停幻灯片，再收起面板（操作一览、详细信息），
                // 然后收起对比、退出编辑视图，再退出全屏，最后才退出程序
                if self.cancel_gallery_band()
                    || self.sideby_exit_check()
                    || self.close_gallery()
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
            Action::CheckUpdate => self.check_update(),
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
    /// 窗口内的菜单（默认）弹出就返回，选中的项由 `popup` 模块在之后执行；
    /// 原生菜单（只有 Windows 上设了 `PIKNA_MENU=native` 才用）会等到选完才返回，选中的项马上执行。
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
        self.sync_tool_window_level();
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
mod tests;
