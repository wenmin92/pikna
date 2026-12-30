//! 按键、鼠标动作与命令的对应表，以及它们在配置文件里的写法。
//!
//! 一切输入都先翻成一个 [`Trigger`]，再到 [`Keymap`] 里查该执行哪个动作；默认的对应关系
//! 也是用配置里的写法列的（[`DEFAULTS`]），所以“默认设置”和“用户的改动”走同一条路。
//!
//! # 配置里的写法（`[keys]`，`"触发" = "命令"`）
//!
//! - 按键：`"Ctrl+Shift+Z"`、`"Right"`、`"Space"`、`"F11"`、`"+"`……
//!   修饰键有 Ctrl、Shift、Alt、Super（也叫 Win、Cmd）；`Mod` 是各系统的主修饰键
//!   （macOS 上是 Cmd，其余是 Ctrl），想让同一份配置在各系统上通用就用它。
//!   字母不分大小写；标点键写它打出来的字符（Shift+= 打出的是 `+`，就写 `"+"`）。
//! - 鼠标：`"mouse:left-double"`（双击，只有左键有）、`"mouse:right"`、`"mouse:middle"`、
//!   `"mouse:back"`、`"mouse:forward"`；前面可以加修饰键，如 `"Ctrl+mouse:left"`。
//! - 滚轮：`"wheel:up"`、`"wheel:down"`，同样可以加修饰键。
//! - 拖动：`"mouse:left-drag"`、`"mouse:right-drag"`，命令是 `move-window`（移动窗口）、
//!   `pan`（滚动图像）、`zoom-region`（拖出一个框，放大到框里的区域）或 `none`。
//!   此外按住主修饰键拖动左键，总是 `zoom-region`，不用配置。
//! - 命令见 [`action_names!`] 列的名字；写成 `""` 就是取消这个触发原有的绑定。

mod defaults;
mod spec;

use std::collections::HashMap;

use winit::event::MouseButton;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::config::{at_line, split_at_line, Binding, Config, ToolSpec, MAX_TOOLS};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::ui::toolbar::Action;

pub use defaults::template;
pub use spec::{check_binding, same_trigger};

use defaults::*;
use spec::*;

// ---------- 键位预设 ----------

/// 键位预设：一组现成的默认绑定（Issue #29）。`Vieas` 是 0.1.0 以来的经典默认；
/// `General` 面向没用过 Vieas 的人（左键拖动平移、双击全屏）。两者只差鼠标与拖动那几行，
/// 键盘绑定相同。配置里写在 `[keys]` 节：`preset = "general"`；没写就是 `Vieas`
/// ——升级上来的老配置一行不动，行为与从前逐比特一致。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Preset {
    #[default]
    Vieas,
    General,
}

impl Preset {
    /// 读配置里的写法；只认逐字的小写。
    /// （写出的 `name()` 到切片 4——设置窗口与 config set——用得着时再添。）
    pub fn from_name(name: &str) -> Option<Preset> {
        match name {
            "vieas" => Some(Preset::Vieas),
            "general" => Some(Preset::General),
            _ => None,
        }
    }

    /// 配置里写的名字（全小写）。
    pub fn name(self) -> &'static str {
        match self {
            Preset::Vieas => "vieas",
            Preset::General => "general",
        }
    }

    /// 全部预设，按设置窗口里排的顺序（缺省的在前）。
    pub const ALL: [Preset; 2] = [Preset::Vieas, Preset::General];

    /// 设置窗口里的名字（与欢迎卡片上的叫法一致）。
    pub fn label(self) -> &'static str {
        match self {
            Preset::Vieas => tr("Vieas 式"),
            Preset::General => tr("通用"),
        }
    }

    /// 设置窗口里的一句话说明：两套只差鼠标这两行，键盘绑定相同。
    pub fn about(self) -> &'static str {
        match self {
            Preset::Vieas => tr("左键拖动移动窗口，双击左键相当于按 Esc"),
            Preset::General => tr("左键拖动平移图像，双击左键切换全屏"),
        }
    }
}

// ---------- 命令的名字 ----------

/// 外部工具槽的命令名。
const TOOL_NAMES: [&str; MAX_TOOLS] = [
    "tool1", "tool2", "tool3", "tool4", "tool5", "tool6", "tool7", "tool8",
];

/// 列出每个动作在配置里的名字与一句说明。`name` 里的穷尽匹配保证新增动作时必须在这里补上，
/// 不会出现“有动作却没名字”。
macro_rules! action_names {
    ($($variant:ident => ($name:literal, $about:literal),)*) => {
        impl Action {
            /// 在配置文件里的名字。
            pub fn name(self) -> &'static str {
                match self {
                    $(Action::$variant => $name,)*
                    Action::Tool(n) => TOOL_NAMES.get(usize::from(n)).copied().unwrap_or("tool"),
                    // 只出现在编辑视图的工具栏上，没有配置里的名字（不在 `all()` 里，认不出、绑不了）
                    Action::EditMenu(_) => "edit-menu",
                    // 同样：只出现在右键菜单的“缩放到”里
                    Action::ZoomTo(_) => "zoom-to",
                }
            }

            /// One-line description: the command listing and the settings window both show it.
            /// `{trash}` becomes the platform's bin name (see [`crate::platform::trash::with_trash`]);
            /// descriptions without a placeholder — nearly all of them — are borrowed, zero allocation.
            pub fn about(self) -> std::borrow::Cow<'static, str> {
                match self {
                    $(Action::$variant => crate::platform::trash::with_trash(tr($about)),)*
                    Action::Tool(_) => crate::platform::trash::with_trash(tr("启动对应的外部工具")),
                    Action::EditMenu(_) => crate::platform::trash::with_trash(tr("编辑视图工具栏上的下拉菜单")),
                    Action::ZoomTo(_) => crate::platform::trash::with_trash(tr("缩放到固定的一档（右键菜单“视图 → 缩放到”里的各项）")),
                }
            }
        }

        /// 除外部工具槽以外的全部动作。
        pub const FIXED: &[Action] = &[$(Action::$variant,)*];
    };
}

action_names! {
    Prev => ("prev", "上一张"),
    Next => ("next", "下一张"),
    First => ("first", "第一张"),
    Last => ("last", "最后一张"),
    PrevFolder => ("prev-folder", "上一个文件夹：跳到同级的上一个装着图像的文件夹（没有图像的跳过），打开它的第一张；眼前是压缩包时在同一个文件夹的压缩包之间跳"),
    NextFolder => ("next-folder", "下一个文件夹：跳到同级的下一个装着图像的文件夹，打开它的第一张；眼前是压缩包时在同一个文件夹的压缩包之间跳"),
    FileList => ("file-list", "文件列表：列出这个文件夹（或压缩包）里的全部图像，按名字筛，选一张转到它"),
    ZoomOut => ("zoom-out", "缩小"),
    ZoomIn => ("zoom-in", "放大"),
    Fit => ("fit", "适应窗口，再按一次回到实际大小"),
    Actual => ("actual", "实际大小 (100%)"),
    FitWidth => ("fit-width", "适应宽度：宽刚好占满窗口，长图往下拖着看"),
    FitHeight => ("fit-height", "适应高度：高刚好占满窗口，宽图往右拖着看"),
    Fill => ("fill", "填满窗口：缩到不留空白，图的一条轴会超出去"),
    PanLeft => ("pan-left", "向左平移：图比窗口大时往图的左边看一段（窗口宽的十分之一），长按连续滚动"),
    PanRight => ("pan-right", "向右平移：往图的右边看一段"),
    PanUp => ("pan-up", "向上平移：往图的上边看一段（窗口高的十分之一）"),
    PanDown => ("pan-down", "向下平移：往图的下边看一段（长图往下读）"),
    PanToLeft => ("pan-to-left", "平移到最左边"),
    PanToRight => ("pan-to-right", "平移到最右边"),
    PanToTop => ("pan-to-top", "平移到最上边（长图从头看起）"),
    PanToBottom => ("pan-to-bottom", "平移到最下边（长图看到结尾）"),
    Open => ("open", "打开文件、文件夹或压缩包"),
    NewWindow => ("new-window", "新窗口：再开一个 pikna 窗口，打开眼前这张图所在的文件夹，两边各看各的（开着单实例时也不交给已有的窗口）"),
    Paste => ("paste", "从剪贴板打开（里面是文件就打开文件，是图像就直接看图）"),
    Save => ("save", "另存为"),
    Convert => ("convert", "批量转换"),
    Ocr => ("ocr", "识别文字（认出图里的字，在图上框出来，选好复制或存成文本）"),
    Pin => ("pin", "贴图：把正在看的图（裁剪时是框出的选区）钉在屏幕最上层，可拖动、缩放、调透明度"),
    PinClipboard => ("pin-clipboard", "贴图：把剪贴板里的图（截图、复制的图像文件）钉在屏幕最上层"),
    PinToggle => ("pin-toggle", "显示/隐藏所有贴图（没有活着的贴图时恢复最近关闭的贴图）"),
    PinRestore => ("pin-restore", "恢复最近关闭的贴图（保留全部可编辑标注）"),
    RotateLeft => ("rotate-left", "向左旋转"),
    RotateRight => ("rotate-right", "向右旋转"),
    FlipH => ("flip-h", "水平翻转"),
    FlipV => ("flip-v", "垂直翻转"),
    RotateAny => ("rotate-any", "任意角度旋转（可以拉直歪了的照片）"),
    Perspective => ("perspective", "透视校正（拖四个角，把拍歪的建筑、文档拉正）"),
    Crop => ("crop", "裁剪"),
    Resize => ("resize", "缩放"),
    Expand => ("expand", "扩展画布（四边加边，或补成某个宽高比）"),
    Annotate => ("annotate", "标注（画笔、记号笔、文字、箭头、形状、马赛克与橡皮擦；画完可微调，关闭时一步进历史）"),
    Watermark => ("watermark", "水印（单行文字或图片、不透明度、九宫格位置与边距）"),
    Adjust => ("adjust", "色彩校正"),
    Levels => ("levels", "色阶（按通道调黑点、白点与伽马，可以自动取）"),
    Tone => ("tone", "明暗域（分别调暗部与亮部的明度）"),
    Balance => ("balance", "色彩平衡（青—红、洋红—绿、黄—蓝）"),
    Blur => ("blur", "模糊"),
    Sharpen => ("sharpen", "锐化"),
    Mosaic => ("mosaic", "马赛克"),
    Posterize => ("posterize", "色调分离"),
    Denoise => ("denoise", "降噪（中值滤波）"),
    SoftFocus => ("soft-focus", "柔焦"),
    Diffuse => ("diffuse", "扩散"),
    OilPaint => ("oil-paint", "油画"),
    ColorFilter => ("color-filter", "颜色滤镜（蒙一层色调，明暗不变）"),
    ReplaceColor => ("replace-color", "替换颜色（可在图上点选要替换的颜色）"),
    Grayscale => ("grayscale", "黑白"),
    Sepia => ("sepia", "棕褐色"),
    Invert => ("invert", "反色"),
    Emboss => ("emboss", "浮雕"),
    Edges => ("edges", "提取边缘"),
    Equalize => ("equalize", "均衡化（把明暗分布拉匀）"),
    AutoLevels => ("auto-levels", "自动色阶（各通道把最暗与最亮的 0.5% 以外的范围拉满，一点即用）"),
    Undo => ("undo", "撤销"),
    Redo => ("redo", "重做"),
    Info => ("info", "常驻信息条开关"),
    Exif => ("exif", "详细信息面板开关（EXIF、色彩配置、文件里夹带的文字）"),
    Strip => ("strip", "缩略图条开关：窗口底部一排缩略图，点哪张看哪张，在条上滚滚轮是翻页"),
    Gallery => ("gallery", "画廊开关：整个窗口排成一面缩略图墙，方向键选、回车或点一下打开，Esc 回到看图"),
    SelectAll => ("select-all", "全选：画廊里选中全部格子（只在画廊里能用）"),
    CompareSide => ("compare-side", "并排对比：画廊里选中的 2～4 张各占一格同时看，缩放平移联动（L 锁定/解锁，Tab 换活跃格，Esc 退出）；再按一次退出"),
    PickColor => ("pick-color", "取色开关：指针下那一点的颜色显示在信息条里，点一下复制颜色值（写法见 view.pick_format）"),
    ChannelNext => ("channel-next", "颜色通道：依次只看红、绿、蓝（有透明度的图再加透明度），再按一次回到彩色；只是换个看法，不改图"),
    ChannelPrev => ("channel-prev", "上一个颜色通道：倒着切，从彩色回到最后一个通道"),
    ShowToolbar => ("toolbar", "把工具栏亮出来几秒钟（键盘与读屏用户发现按钮的入口，与指针碰到窗口顶边同一个效果）"),
    Fullscreen => ("fullscreen", "全屏开关"),
    Slideshow => ("slideshow", "幻灯片开关（自动翻页，会进入全屏）"),
    Pause => ("pause", "动画暂停 / 继续播放"),
    FramePrev => ("frame-prev", "动画退一帧（会暂停）；多页文档退一页"),
    FrameNext => ("frame-next", "动画进一帧（会暂停）；多页文档进一页"),
    ExportFrames => ("export-frames", "导出全部帧：把动画的每一帧各存成一个 PNG，放进所选文件夹里新建的“名字-frames”文件夹"),
    OnTop => ("on-top", "窗口置顶开关"),
    Copy => ("copy", "复制图像到剪贴板"),
    SaveOver => ("save-over", "覆盖保存：把改过的图写回原文件，格式与质量照另存为上次的选项（原文件先进{trash}）"),
    CopyFile => ("copy-file", "复制文件到剪贴板"),
    CutFile => ("cut-file", "剪切文件：放进剪贴板，到文件管理器里粘贴时才移动（macOS 是复制，访达里按 Option+Command+V 移动）"),
    CopyPath => ("copy-path", "复制文件路径到剪贴板（文字）"),
    Reveal => ("reveal", "在文件管理器中显示"),
    Properties => ("properties", "文件属性：打开系统自带的属性窗口（Windows 的“属性”、macOS 的“显示简介”）"),
    Reload => ("reload", "重新载入：重新读文件夹，再从文件里重新解码这一张（文件在别处改过之后用，没存的修改会放弃）"),
    CenterWindow => ("center-window", "把窗口挪到屏幕工作区的正中"),
    Minimize => ("minimize", "窗口最小化"),
    Wallpaper => ("wallpaper", "把正在看的图设为桌面壁纸（没改动过的 JPEG、PNG、BMP 原样拷一份用，其余转成 PNG）"),
    Print => ("print", "打印（Windows 打开“打印图片”向导，其他系统送到默认打印机）"),
    SortName => ("sort-name", "翻页顺序：按名称排"),
    SortDate => ("sort-date", "翻页顺序：按修改时间排"),
    SortSize => ("sort-size", "翻页顺序：按大小排"),
    SortExt => ("sort-ext", "翻页顺序：按扩展名排（同一种格式排在一起）"),
    SortCreated => ("sort-created", "翻页顺序：按创建时间排"),
    SortTaken => ("sort-taken", "翻页顺序：按拍摄日期排（EXIF，没有日期的排在最后）"),
    SortRandom => ("sort-random", "翻页顺序：随机（每按一次重新洗牌）"),
    SortReverse => ("sort-reverse", "翻页顺序：倒序开关"),
    Delete => ("delete", "删除当前文件（放进{trash}）"),
    Rename => ("rename", "重命名当前文件"),
    BatchRename => ("batch-rename", "批量重命名：按规则给这个文件夹里的全部图像改名，先预览，改完可撤销"),
    Close => ("exit", "退出程序"),
    Escape => ("escape", "退出全屏；不在全屏时退出程序"),
    ShowMenu => ("menu", "弹出菜单"),
    Settings => ("settings", "设置窗口（常规、快捷键、外部工具）"),
    Help => ("help", "操作一览：现在生效的快捷键与鼠标操作（新手看这个）"),
    Palette => ("palette", "命令面板：搜索全部命令（名称、说明、命令名、按键都能搜），回车执行"),
    EditConfig => ("edit-config", "用文本编辑器打开配置文件"),
    SetDefault => ("set-default", "设为默认看图软件"),
    CheckUpdate => ("check-update", "检查更新：请系统的 curl 向 GitHub 查一次有没有新版本，有就领去下载页；只有点了才查，什么也不上传"),
    EditView => ("edit-view", "编辑视图开关：工具栏换成编辑用的那一套，随时能对比原图"),
    Compare => ("compare", "对比：这张图、原图（定着参照时是参照图）、左右分屏（拖中间的线调位置）、差异轮流切换"),
    SetReference => ("set-reference", "把眼前这张图定为对比参照：翻到别的图上也留着，按对比的键就能和它比"),
    ClearReference => ("clear-reference", "取消对比参照：对比又只和这张图改动之前的原图比"),
    CompareWith => ("compare-with", "与另一张图对比：挑一个图像文件定为对比参照，立刻左右分屏"),
}

impl Action {
    /// 全部动作，外部工具槽排在最后。
    pub fn all() -> impl Iterator<Item = Action> {
        FIXED
            .iter()
            .copied()
            .chain((0..MAX_TOOLS as u8).map(Action::Tool))
    }

    /// 按配置里的名字找动作（不分大小写）。
    pub fn from_name(name: &str) -> Option<Action> {
        let name = name.trim();
        Action::all().find(|a| a.name().eq_ignore_ascii_case(name))
    }
}

/// 命令按用途分的组：设置窗口的“快捷键”页照它分层。每个固定命令（[`FIXED`]）恰好在一组里
/// （有测试保证）；组内的顺序就是列表里的顺序。
pub const GROUPS: &[(Msg, &[Action])] = &[
    (
        n_("翻页与排序"),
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
            Action::SelectAll,
            Action::CompareSide,
            Action::SortName,
            Action::SortDate,
            Action::SortSize,
            Action::SortExt,
            Action::SortCreated,
            Action::SortTaken,
            Action::SortRandom,
            Action::SortReverse,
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
            Action::PanToLeft,
            Action::PanToRight,
            Action::PanToTop,
            Action::PanToBottom,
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
            Action::ChannelPrev,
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
            Action::Undo,
            Action::Redo,
        ],
    ),
    (
        n_("滤镜与调色"),
        &[
            Action::Adjust,
            Action::Levels,
            Action::Tone,
            Action::Balance,
            Action::Blur,
            Action::Sharpen,
            Action::Mosaic,
            Action::Posterize,
            Action::Denoise,
            Action::SoftFocus,
            Action::Diffuse,
            Action::OilPaint,
            Action::ColorFilter,
            Action::ReplaceColor,
            Action::Grayscale,
            Action::Sepia,
            Action::Invert,
            Action::Emboss,
            Action::Edges,
            Action::Equalize,
            Action::AutoLevels,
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
            Action::Rename,
            Action::BatchRename,
            Action::Delete,
            Action::Print,
            Action::Wallpaper,
        ],
    ),
    (
        n_("程序"),
        &[
            Action::ShowMenu,
            Action::Palette,
            Action::Settings,
            Action::Help,
            Action::EditConfig,
            Action::SetDefault,
            Action::CheckUpdate,
            Action::Escape,
            Action::Close,
        ],
    ),
];

/// 拖动鼠标时发生什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragRole {
    /// 拖着窗口走（全屏时窗口动不了，就当滚动图像）。
    MoveWindow,
    /// 滚动图像。
    Pan,
    /// 拖出一个框，放大到框里的区域。
    ZoomRegion,
    /// 什么也不做。
    Nothing,
}

impl DragRole {
    /// 在配置文件里的名字。
    pub fn name(self) -> &'static str {
        match self {
            DragRole::MoveWindow => "move-window",
            DragRole::Pan => "pan",
            DragRole::ZoomRegion => "zoom-region",
            DragRole::Nothing => "none",
        }
    }

    fn from_name(name: &str) -> Option<DragRole> {
        match name.trim().to_ascii_lowercase().as_str() {
            "move-window" => Some(DragRole::MoveWindow),
            "pan" => Some(DragRole::Pan),
            "zoom-region" => Some(DragRole::ZoomRegion),
            "none" | "" => Some(DragRole::Nothing),
            _ => None,
        }
    }
}

// ---------- 触发 ----------

/// 同时按着的修饰键。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Windows 键、Cmd 键。
    pub logo: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
        logo: false,
    };

    /// 各系统的主修饰键：macOS 是 Cmd，其余是 Ctrl。
    pub(crate) const fn primary() -> Mods {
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
    }

    fn or(self, other: Mods) -> Mods {
        Mods {
            ctrl: self.ctrl || other.ctrl,
            shift: self.shift || other.shift,
            alt: self.alt || other.alt,
            logo: self.logo || other.logo,
        }
    }

    /// 显示时放在键名前面：`Ctrl+Shift+`。
    pub(crate) fn prefix(self) -> String {
        let logo = if cfg!(target_os = "macos") {
            "Cmd+"
        } else if cfg!(windows) {
            "Win+"
        } else {
            "Super+"
        };
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.shift, "Shift+"),
            (self.alt, "Alt+"),
            (self.logo, logo),
        ] {
            if on {
                out.push_str(name);
            }
        }
        out
    }
}

impl From<ModifiersState> for Mods {
    fn from(m: ModifiersState) -> Mods {
        Mods {
            ctrl: m.control_key(),
            shift: m.shift_key(),
            alt: m.alt_key(),
            logo: m.super_key(),
        }
    }
}

/// 鼠标键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Left,
    Right,
    Middle,
    /// 侧键（后退、前进）。
    Back,
    Forward,
}

impl Button {
    pub fn from_winit(button: MouseButton) -> Option<Button> {
        match button {
            MouseButton::Left => Some(Button::Left),
            MouseButton::Right => Some(Button::Right),
            MouseButton::Middle => Some(Button::Middle),
            MouseButton::Back => Some(Button::Back),
            MouseButton::Forward => Some(Button::Forward),
            MouseButton::Other(_) => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Button::Left => "left",
            Button::Right => "right",
            Button::Middle => "middle",
            Button::Back => "back",
            Button::Forward => "forward",
        }
    }

    fn from_name(name: &str) -> Option<Button> {
        [
            Button::Left,
            Button::Right,
            Button::Middle,
            Button::Back,
            Button::Forward,
        ]
        .into_iter()
        .find(|b| b.name() == name)
    }
}

/// 滚轮的方向（向上、向下）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wheel {
    Up,
    Down,
}

/// 键盘上的一个键。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyName {
    /// 字符键：统一成小写。
    Char(char),
    Named(NamedKey),
}

/// 能触发命令的一件事。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trigger {
    Key(KeyName, Mods),
    Click(Button, Mods),
    /// 双击（只有左键）。
    DoubleClick(Mods),
    Wheel(Wheel, Mods),
}

/// 标点符号这类键，Shift 只是“打出这个字符”的手段，不算修饰键；字母和数字的 Shift 才算。
fn normalize(key: KeyName, mods: Mods) -> Mods {
    match key {
        KeyName::Char(c) if !c.is_alphanumeric() => Mods {
            shift: false,
            ..mods
        },
        KeyName::Char(_) | KeyName::Named(_) => mods,
    }
}

impl Trigger {
    /// 单按一下 Alt（按下到松开之间没有碰别的键、鼠标键与滚轮）。
    /// 判定在 `app::input`，这里只给出查按键表用的触发。
    pub fn bare_alt() -> Trigger {
        Trigger::Key(KeyName::Named(NamedKey::Alt), Mods::NONE)
    }

    /// 按键事件翻成触发；认不出的键（死键、没有字符的）是 `None`。
    pub fn from_key(key: &Key, mods: Mods) -> Option<Trigger> {
        let name = match key {
            Key::Named(n) => KeyName::Named(*n),
            Key::Character(s) => {
                let mut chars = s.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                KeyName::Char(c.to_lowercase().next().unwrap_or(c))
            }
            Key::Unidentified(_) | Key::Dead(_) => return None,
        };
        Some(Trigger::Key(name, normalize(name, mods)))
    }

    /// 给菜单看的写法（`Ctrl+S`、`→`）；只有键盘触发有。
    pub(crate) fn label(&self) -> Option<String> {
        match self {
            Trigger::Key(key, mods) => Some(format!("{}{}", mods.prefix(), key_label(*key))),
            Trigger::Click(..) | Trigger::DoubleClick(_) | Trigger::Wheel(..) => None,
        }
    }

    /// 配置文件里的写法，读回来得到同一个触发。
    pub fn spec(&self) -> String {
        match self {
            Trigger::Key(key, mods) => format!("{}{}", mods.prefix(), key_spec(*key)),
            Trigger::Click(button, mods) => format!("{}mouse:{}", mods.prefix(), button.name()),
            Trigger::DoubleClick(mods) => format!("{}mouse:left-double", mods.prefix()),
            Trigger::Wheel(dir, mods) => {
                let dir = match dir {
                    Wheel::Up => "up",
                    Wheel::Down => "down",
                };
                format!("{}wheel:{dir}", mods.prefix())
            }
        }
    }
}

/// 一条绑定，记着先后顺序与来历。
#[derive(Clone, Copy, Debug)]
struct Bound {
    trigger: Trigger,
    action: Action,
    /// 用户在配置里写的（不是默认的）。
    user: bool,
}

/// 问题开头“第 N 行”里的 N；没有行号的（比如读不了文件）算 0，排在最前。
fn line_of(problem: &str) -> usize {
    split_at_line(problem).map_or(0, |(line, _)| line)
}

/// 触发到动作的对应表。
pub struct Keymap {
    map: HashMap<Trigger, Action>,
    drags: HashMap<Button, DragRole>,
    /// 绑定的先后顺序：菜单上给每个动作显示哪个键，要看它。
    order: Vec<Bound>,
    /// 这张表是在哪个预设的底子上建的：设置里“解除/恢复默认”要知道“默认”是哪一套。
    preset: Preset,
}

impl Keymap {
    /// 只有默认设置（`vieas` 预设——0.1.0 以来的经典默认）。
    pub fn defaults() -> Keymap {
        Keymap::defaults_for(Preset::Vieas)
    }

    /// 只有某个预设的默认设置。
    pub fn defaults_for(preset: Preset) -> Keymap {
        let mut keymap = Keymap {
            map: HashMap::new(),
            drags: HashMap::new(),
            order: Vec::new(),
            preset,
        };
        for (spec, command) in table(preset) {
            keymap
                .apply(spec, command, false)
                .unwrap_or_else(|why| panic!("默认绑定“{spec}” = “{command}”有误：{why}"));
        }
        keymap
    }

    /// 这张表是在哪个预设的底子上建的。
    pub fn preset(&self) -> Preset {
        self.preset
    }

    /// 按读好的配置生成按键表，连同全部问题（配置文件本身的，以及绑定里读不懂的），
    /// 按行号排好。
    pub fn from_config(config: &Config) -> (Keymap, Vec<String>) {
        let mut problems = config.problems.clone();
        // 配置读取时已经验过（写错名字会报问题、不进这里），认不出的按 vieas
        let preset = config
            .keys_preset
            .as_deref()
            .and_then(Preset::from_name)
            .unwrap_or_default();
        let keymap = Keymap::configured(&config.keys, &config.tools, &mut problems, preset);
        // 稳定排序：同一行的问题保持原来的先后
        problems.sort_by_key(|p| line_of(p));
        (keymap, problems)
    }

    /// 预设的默认设置加上用户配置里的改动。读不懂的绑定跳过，原因记进 `problems`。
    pub fn configured(
        bindings: &[Binding],
        tools: &[ToolSpec],
        problems: &mut Vec<String>,
        preset: Preset,
    ) -> Keymap {
        let mut keymap = Keymap::defaults_for(preset);
        // 外部工具顺手绑的键，等于在 [keys] 里写了一条
        let tool_keys = tools.iter().enumerate().filter_map(|(i, tool)| {
            let key = tool.key.as_deref()?;
            Some((key.to_string(), TOOL_NAMES.get(i)?.to_string(), tool.line))
        });
        let user_keys = bindings
            .iter()
            .map(|b| (b.trigger.clone(), b.command.clone(), b.line));
        for (spec, command, line) in tool_keys.chain(user_keys) {
            if let Err(why) = keymap.apply(&spec, &command, true) {
                problems.push(at_line(line, &why));
            }
        }
        keymap
    }

    /// 执行一条“触发 = 命令”。
    fn apply(&mut self, spec: &str, command: &str, user: bool) -> Result<(), String> {
        match parse_binding(spec, command)? {
            Parsed::Drag(button, role) => {
                self.drags.insert(button, role);
            }
            Parsed::Clear(trigger) => {
                self.map.remove(&trigger);
                self.order.retain(|b| b.trigger != trigger);
            }
            Parsed::Bind(trigger, action) => {
                self.order.retain(|b| b.trigger != trigger);
                self.order.push(Bound {
                    trigger,
                    action,
                    user,
                });
                self.map.insert(trigger, action);
            }
        }
        Ok(())
    }

    pub fn get(&self, trigger: &Trigger) -> Option<Action> {
        self.map.get(trigger).copied()
    }

    /// 这个触发现在对应的命令名：没有绑定是空串；拖动的触发是 move-window、pan、zoom-region 或 none。
    pub fn command_of(&self, spec: &str) -> Result<String, String> {
        Ok(match parse_spec(spec)? {
            Spec::Drag(button) => self.drag(button).name().to_string(),
            Spec::Trigger(trigger) => self
                .get(&trigger)
                .map(|action| action.name().to_string())
                .unwrap_or_default(),
        })
    }

    /// 现在生效的全部绑定（触发，动作），按绑定的先后排（拖动不算）。
    pub fn bindings(&self) -> impl Iterator<Item = (Trigger, Action)> + '_ {
        self.order.iter().map(|b| (b.trigger, b.action))
    }

    /// 这个动作现在绑着的全部触发，按写法排好序（拖动不算）。
    pub fn triggers_of(&self, action: Action) -> Vec<Trigger> {
        let mut triggers: Vec<Trigger> = self
            .order
            .iter()
            .filter(|b| b.action == action)
            .map(|b| b.trigger)
            .collect();
        triggers.sort_by_cached_key(Trigger::spec);
        triggers
    }

    pub fn drag(&self, button: Button) -> DragRole {
        self.drags
            .get(&button)
            .copied()
            .unwrap_or(DragRole::Nothing)
    }

    /// 菜单里显示在这个动作旁边的快捷键：用户自己绑的优先（最后一条），
    /// 否则是默认设置里排最前的键。没有键盘触发就是 `None`。
    ///
    /// “退出”也算上“后退”（Esc 等）的键：不在全屏时它们做的就是退出。
    pub fn hint(&self, action: Action) -> Option<String> {
        let counts = |a: Action| a == action || (action == Action::Close && a == Action::Escape);
        let keys = self
            .order
            .iter()
            .filter(|b| counts(b.action) && matches!(b.trigger, Trigger::Key(..)));
        keys.clone()
            .rfind(|b| b.user)
            .or_else(|| keys.clone().next())
            .and_then(|b| b.trigger.label())
    }
}

/// `pikna keys` 的输出：每个命令的名字、说明与现在绑着的触发。
pub fn listing(keymap: &Keymap) -> String {
    let mut out = String::from(tr("命令              说明                          触发\n"));
    for action in Action::all() {
        let mut triggers: Vec<String> = keymap
            .order
            .iter()
            .filter(|b| b.action == action)
            .map(|b| b.trigger.spec())
            .collect();
        triggers.sort();
        // 说明常常比这一栏长：栏后再空两格，触发才不会和说明的末尾粘在一起
        out.push_str(&format!(
            "{:<18}{:<28}  {}\n",
            action.name(),
            action.about(),
            triggers.join("  ")
        ));
    }
    out.push_str(tr(
        "\n改绑：pikna config set keys.<触发> <命令>（命令写 \"\" 是取消），\
         pikna config unset keys.<触发> 恢复默认；也可以在窗口菜单的“设置…”里改。\n",
    ));
    out
}

#[cfg(test)]
mod tests;
