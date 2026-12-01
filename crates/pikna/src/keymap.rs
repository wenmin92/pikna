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

use std::collections::HashMap;

use winit::event::MouseButton;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::config::{at_line, split_at_line, Binding, Config, ToolSpec, MAX_TOOLS};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::ui::toolbar::Action;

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

            /// 一句话说明：列命令表、设置窗口里的命令清单都用它。
            pub fn about(self) -> &'static str {
                match self {
                    $(Action::$variant => tr($about),)*
                    Action::Tool(_) => tr("启动对应的外部工具"),
                    Action::EditMenu(_) => tr("编辑视图工具栏上的下拉菜单"),
                    Action::ZoomTo(_) => tr("缩放到固定的一档（右键菜单“视图 → 缩放到”里的各项）"),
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
    RotateLeft => ("rotate-left", "向左旋转"),
    RotateRight => ("rotate-right", "向右旋转"),
    FlipH => ("flip-h", "水平翻转"),
    FlipV => ("flip-v", "垂直翻转"),
    RotateAny => ("rotate-any", "任意角度旋转（可以拉直歪了的照片）"),
    Perspective => ("perspective", "透视校正（拖四个角，把拍歪的建筑、文档拉正）"),
    Crop => ("crop", "裁剪"),
    Resize => ("resize", "缩放"),
    Expand => ("expand", "扩展画布（四边加边，或补成某个宽高比）"),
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
    PickColor => ("pick-color", "取色开关：指针下那一点的颜色显示在信息条里，点一下复制颜色值（写法见 view.pick_format）"),
    ChannelNext => ("channel-next", "颜色通道：依次只看红、绿、蓝（有透明度的图再加透明度），再按一次回到彩色；只是换个看法，不改图"),
    ChannelPrev => ("channel-prev", "上一个颜色通道：倒着切，从彩色回到最后一个通道"),
    Fullscreen => ("fullscreen", "全屏开关"),
    Slideshow => ("slideshow", "幻灯片开关（自动翻页，会进入全屏）"),
    Pause => ("pause", "动画暂停 / 继续播放"),
    FramePrev => ("frame-prev", "动画退一帧（会暂停）；多页文档退一页"),
    FrameNext => ("frame-next", "动画进一帧（会暂停）；多页文档进一页"),
    ExportFrames => ("export-frames", "导出全部帧：把动画的每一帧各存成一个 PNG，放进所选文件夹里新建的“名字-frames”文件夹"),
    OnTop => ("on-top", "窗口置顶开关"),
    Copy => ("copy", "复制图像到剪贴板"),
    SaveOver => ("save-over", "覆盖保存：把改过的图写回原文件，格式与质量照另存为上次的选项（原文件先进回收站）"),
    CopyFile => ("copy-file", "复制文件到剪贴板"),
    CutFile => ("cut-file", "剪切文件：放进剪贴板，到文件管理器里粘贴时才移动（macOS 是复制，访达里按 Option+Command+V 移动）"),
    CopyPath => ("copy-path", "复制文件路径到剪贴板（文字）"),
    Reveal => ("reveal", "在文件管理器中显示"),
    Properties => ("properties", "文件属性：打开系统自带的属性窗口（Windows 的“属性”、macOS 的“显示简介”）"),
    Reload => ("reload", "重新载入：重新读文件夹，再从文件里重新解码这一张（文件在别处改过之后用，没存的修改会放弃）"),
    CenterWindow => ("center-window", "把窗口挪到屏幕工作区的正中"),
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
    Delete => ("delete", "删除当前文件（放进回收站）"),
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

fn key_spec(key: KeyName) -> String {
    match key {
        KeyName::Char(c) => c.to_string(),
        KeyName::Named(n) => NAMED
            .iter()
            .find(|(k, _, _)| *k == n)
            .map_or_else(|| format!("{n:?}"), |(_, spec, _)| (*spec).to_string()),
    }
}

fn key_label(key: KeyName) -> String {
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
enum Spec {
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

fn parse_spec(text: &str) -> Result<Spec, String> {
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
enum Parsed {
    /// 拖动鼠标时做什么。
    Drag(Button, DragRole),
    /// 取消这个触发的绑定。
    Clear(Trigger),
    Bind(Trigger, Action),
}

fn parse_binding(spec: &str, command: &str) -> Result<Parsed, String> {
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

// ---------- 默认设置 ----------

/// 默认的对应关系，用的就是配置里的写法。同一个动作有几个键时，排在前面的显示在菜单上。
const DEFAULTS: &[(&str, &str)] = &[
    ("Escape", "escape"),
    ("Enter", "fullscreen"),
    ("F11", "fullscreen"),
    ("Right", "next"),
    ("PageDown", "next"),
    ("Space", "next"),
    ("Left", "prev"),
    ("PageUp", "prev"),
    ("Backspace", "prev"),
    ("Home", "first"),
    ("End", "last"),
    // 文件夹之间跳：浏览器里 Ctrl+PageUp/PageDown 是前后一个标签页，这里是前后一个文件夹
    ("Mod+PageUp", "prev-folder"),
    ("Mod+PageDown", "next-folder"),
    ("G", "file-list"),
    ("Shift+T", "strip"),
    ("Shift+G", "gallery"),
    ("+", "zoom-in"),
    ("=", "zoom-in"),
    ("Up", "zoom-in"),
    ("Mod++", "zoom-in"),
    ("Mod+=", "zoom-in"),
    ("-", "zoom-out"),
    ("_", "zoom-out"),
    ("Down", "zoom-out"),
    ("Mod+-", "zoom-out"),
    ("F", "fit"),
    ("0", "fit"),
    ("Mod+0", "fit"),
    ("1", "actual"),
    ("Mod+1", "actual"),
    // 平移：Alt+方向键看一段，再加 Mod（Ctrl，macOS 的 Cmd）一口气到边（ImageGlass 的默认也是这样）
    ("Alt+Left", "pan-left"),
    ("Alt+Right", "pan-right"),
    ("Alt+Up", "pan-up"),
    ("Alt+Down", "pan-down"),
    ("Mod+Alt+Left", "pan-to-left"),
    ("Mod+Alt+Right", "pan-to-right"),
    ("Mod+Alt+Up", "pan-to-top"),
    ("Mod+Alt+Down", "pan-to-bottom"),
    ("O", "open"),
    ("Mod+O", "open"),
    ("Mod+N", "new-window"),
    ("Mod+V", "paste"),
    ("Shift+Insert", "paste"),
    ("Mod+S", "save"),
    ("Mod+Alt+S", "save-over"),
    ("Mod+P", "print"),
    ("T", "convert"),
    ("Mod+Shift+T", "ocr"),
    ("F3", "pin"),
    ("Shift+F3", "pin-clipboard"),
    ("L", "rotate-left"),
    ("R", "rotate-right"),
    ("Shift+R", "rotate-any"),
    ("H", "flip-h"),
    ("V", "flip-v"),
    ("C", "crop"),
    ("Mod+R", "resize"),
    ("Tab", "edit-view"),
    ("D", "compare"),
    ("Shift+D", "set-reference"),
    ("A", "adjust"),
    ("B", "blur"),
    ("S", "sharpen"),
    ("Mod+Z", "undo"),
    ("Mod+Y", "redo"),
    ("Mod+Shift+Z", "redo"),
    ("I", "info"),
    ("E", "exif"),
    ("K", "pick-color"),
    ("X", "channel-next"),
    ("Shift+X", "channel-prev"),
    ("F5", "slideshow"),
    ("P", "pause"),
    (",", "frame-prev"),
    ("<", "frame-prev"),
    (".", "frame-next"),
    (">", "frame-next"),
    ("Mod+T", "on-top"),
    ("Mod+C", "copy"),
    ("Mod+Insert", "copy"),
    ("Mod+Shift+C", "copy-file"),
    ("Mod+X", "cut-file"),
    ("Mod+L", "copy-path"),
    ("Alt+Enter", "properties"),
    ("Mod+I", "properties"),
    ("Mod+Shift+R", "reload"),
    ("Delete", "delete"),
    ("F2", "rename"),
    ("Shift+F2", "batch-rename"),
    ("Q", "exit"),
    ("Mod+,", "settings"),
    ("Mod+Shift+P", "palette"),
    ("F1", "help"),
    ("?", "help"),
    ("Menu", "menu"),
    ("Shift+F10", "menu"),
    // 单按一下 Alt 默认不绑菜单：别的程序的全局快捷键常带 Alt（截图软件的 Alt+A 之类），
    // 系统把字母键直接交给了那个程序，这里只看到孤零零的 Alt 按下又松开，认不出那是组合键；
    // 误判成单按，弹出的菜单还会抢走那个程序刚拿到的焦点。想要的话在配置里写 "Alt" = "menu"。
    ("mouse:left-double", "escape"),
    ("mouse:right", "menu"),
    ("mouse:middle", "fit"),
    ("mouse:back", "prev"),
    ("mouse:forward", "next"),
    ("wheel:up", "zoom-in"),
    ("wheel:down", "zoom-out"),
    ("Mod+wheel:up", "zoom-in"),
    ("Mod+wheel:down", "zoom-out"),
    ("mouse:left-drag", "move-window"),
    ("mouse:right-drag", "pan"),
];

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
}

impl Keymap {
    /// 只有默认设置。
    pub fn defaults() -> Keymap {
        let mut keymap = Keymap {
            map: HashMap::new(),
            drags: HashMap::new(),
            order: Vec::new(),
        };
        for (spec, command) in DEFAULTS {
            keymap
                .apply(spec, command, false)
                .unwrap_or_else(|why| panic!("默认绑定“{spec}” = “{command}”有误：{why}"));
        }
        keymap
    }

    /// 按读好的配置生成按键表，连同全部问题（配置文件本身的，以及绑定里读不懂的），
    /// 按行号排好。
    pub fn from_config(config: &Config) -> (Keymap, Vec<String>) {
        let mut problems = config.problems.clone();
        let keymap = Keymap::configured(&config.keys, &config.tools, &mut problems);
        // 稳定排序：同一行的问题保持原来的先后
        problems.sort_by_key(|p| line_of(p));
        (keymap, problems)
    }

    /// 默认设置加上用户配置里的改动。读不懂的绑定跳过，原因记进 `problems`。
    pub fn configured(
        bindings: &[Binding],
        tools: &[ToolSpec],
        problems: &mut Vec<String>,
    ) -> Keymap {
        let mut keymap = Keymap::defaults();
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

/// 带说明的默认配置文件：每个设置都以注释的形式列出，去掉行首的 `# ` 才生效。
/// 默认的绑定与命令表都是从代码里生成的，永远和程序的实际行为一致。
pub fn template() -> String {
    // 一节一条译文：改了哪一节的中文，只有那一节要重译。译文要原样保留每个 `[节]` 标题与
    // `# 名字 = 值` 的示例行：设置窗口与 `pikna config set` 靠它们找到要改的那一行。
    let mut out = [
        tr("\
# pikna 的配置文件。改完保存，回到 pikna 窗口时会自动重新载入。
# 以 # 开头的行是注释；想改哪个设置，就去掉那一行开头的 # 再改。
# 不想手改也行：窗口里菜单的“设置…”与命令行的 pikna config set 改的是这同一个文件，
# 只动要改的那几行，你写的注释和排版都留着。

# 再次启动 pikna 时，把文件交给已经开着的窗口，而不是另开一个（下次启动起生效）
# single_instance = true
"),
        tr("
[window]
# on_top = false   # 窗口总在别的窗口前面；命令 on-top 可以临时切换
# corner_zoom = true   # 拖窗口的四个角，图跟着缩放，松手后窗口收成图的形状（macOS 上没有）
# corner_reach = 14   # 窗口的角往里多大一块算“在角上”，100% 缩放下的像素数（4～40）
"),
        tr("
[ui]
# language = \"auto\"   # 界面用哪种语言：auto 跟着系统；zh 中文；en 英文。改了马上生效
# toolbar = true   # 指针碰到窗口顶边时弹出工具栏；关掉就不弹，改用快捷键与右键菜单
# toolbar_delay = 500   # 指针离开工具栏后多久收起，毫秒；0 是一离开就收（0～5000）
# navigator = true   # 图比窗口大时，指针移到右上角弹出导航小窗
# navigator_delay = 400   # 指针离开导航小窗后多久收起，毫秒；0 是一离开就收（0～5000）
# font_size = 14   # 界面正文的字号，100% 缩放下的像素数（10～24）
# flash_time = 100   # 信息条上各种提示停留时间的倍数，百分数：200 是停留两倍久，50 是一半（25～400）
# strip = false   # 窗口底部的缩略图条一启动就开着；命令 strip（Shift+T）随时可以切
# strip_size = 96   # 缩略图条上缩略图的最长边，100% 缩放下的像素数（48～256）；越大看得越清，条也越高
# gallery_size = 160   # 画廊里缩略图的最长边，100% 缩放下的像素数（64～384）；越大一屏放得越少
# gallery_names = true   # 画廊里每张缩略图下面写文件名；命令 gallery（Shift+G）打开画廊
# recent_files = true   # 欢迎页列出最近打开过的几个文件，点一下再打开；关掉就不记，已经记下的也清除
"),
        tr("
[view]
# background = \"#1b1b1b\"   # 画布底色
# border = \"#4c9aff\"       # 鼠标进入窗口时的边框色
# border_width = 2         # 边框宽度（像素），0 是不画（0～8）
# zoom_step = 10           # 滚轮滚一格放大或缩小百分之几（2～50）
# pan_step = 10            # 键盘平移（Alt+方向键）一下看窗口宽（上下是高）的百分之几（1～100）
# open_zoom = \"auto\"       # 打开图片时的缩放：auto 放得下 100%、放不下缩小；actual 总是 100%；fit 总是适应窗口；
#                          # fit-width 宽占满（长图从上看起）；fit-height 高占满；fill 盖满窗口；keep 沿用上一张
# pick_format = \"hex\"      # 取色点一下复制的写法：hex 如 #3a7bd5；rgb 如 rgb(58, 123, 213)；hsl 如 hsl(215, 65%, 53%)；
#                          # hsv 如 hsv(215, 73%, 84%)；cmyk 如 cmyk(73%, 42%, 0%, 16%)
# channel_color = false    # 颜色通道查看（按 X）里红、绿、蓝用各自的颜色画；false 是灰度（透明度总是灰度）
# diff_gain = 8            # 对比的“差异”看法（按 D 切到）把差别放大几倍再画（1～64）；越大越容易看出细微的不同
"),
        tr("
[browse]
# wrap = true      # 翻到最后一张再往后翻，回到第一张；改成 false 就停在头尾
# preload = true   # 提前解码前后相邻的图，翻页更快、多占些内存
# preload_max = 48   # 超过这个大小（MB）的文件不预读，免得翻页时白白吃掉内存（1～1024）
"),
        tr("
[cache]
# size = 512       # 已解码图像占内存的上限（MB，64～16384），超过了丢最久没看的
# thumbs = 128     # 缩略图占内存的上限（MB，16～2048），超过了丢最久没看的；只存在内存里，关掉程序就没了
"),
        tr("
[files]
# paste_path = true   # Ctrl+V 时，剪贴板里没有图像与文件、但有一段文字是已有文件或文件夹的路径（可带引号，也认 file:// 地址），就打开它
# rename_pattern = \"{name}\"   # 批量重命名（Shift+F2、pikna rename）新名字的模板：{name} 原名、{n} 序号、{date} {time} 修改日期与时间、{folder} 文件夹名；花括号本身写成 {{ 与 }}
# rename_start = 1       # 批量重命名时序号从几开始（0～999999）
# rename_digits = 3      # 序号补零到几位（1～9），3 位是 001
# rename_ext = \"keep\"    # 扩展名的大小写：keep 照原样、lower 小写、upper 大写
"),
        tr("
[edit]
# undo_steps = 32    # 撤销历史最多保留多少步，超过了丢最老的（1～200）
# undo_memory = 768  # 撤销历史占内存的上限（MB，64～16384），大图编辑得多时先丢最老的；最近一步总是留着
# dock_panels = true # 编辑视图（Tab）里，缩放、裁剪、滤镜这些面板钉在窗口右边一列、不盖住图；改成 false 就浮在图上
# status_bar = true  # 编辑视图底部的状态栏（这张图的信息、改没改、能撤销几步）；改成 false 就不要
"),
        tr("
[slideshow]
# interval = 3     # 幻灯片每张停留几秒（0.5～3600，可以带小数）
# loop = true      # 播到最后一张之后回到第一张；改成 false 就播完即停
# fullscreen = true   # 开始幻灯片时进入全屏、停下时退出；改成 false 就在当前窗口里放
"),
        tr("
[ocr]
# engine = \"auto\"       # 文字识别用的引擎：auto（系统自带的优先，不行换 tesseract）、system、tesseract
# languages = \"zh-Hans,en\"   # 要识别的语言，先写的优先；不写就按系统的语言（也认 chi_sim,eng 这样的 tesseract 名字）
# tesseract = \"\"        # tesseract 程序的位置；不写就自己找（先看 PATH，再看常见的安装位置）
"),
        tr("
[pin]
# opacity = 100    # 贴图刚贴出来时的不透明度（10～100）；贴出来之后按住 Ctrl 滚滚轮可以再调
# border = true    # 贴图的最外一圈画一道细边框，图和背景颜色相近时靠它找得到边
# on_top = true    # 贴图总在别的窗口前面；贴出来之后按 T 可以单张切换
"),
        tr("
[default_app]
# formats = \"photos\"   # 设成默认看图软件的格式（仅 Windows）：组合名、格式或扩展名，空格隔开，-gif 是去掉
"),
        tr("
# 按键与鼠标：左边是按键或鼠标动作，右边是命令；命令写成 \"\" 就是取消它原来的绑定。
# 下面列的是默认设置。按键写法：Ctrl+Shift+Z、Right、Space、F11、+ ……
# （Mod 在 macOS 上是 Cmd，其余是 Ctrl；单独按一下 Alt、中间不碰别的键就写 Alt）；鼠标：mouse:left-double、mouse:right、
# mouse:middle、mouse:back、mouse:forward；滚轮：wheel:up、wheel:down；
# 拖动：mouse:left-drag、mouse:right-drag（命令是 move-window、pan、zoom-region 或 none；
# 另外按住 Mod 拖动左键，总是拖出一个框、放大到框里的区域）。
[keys]
"),
    ]
    .concat();
    for (spec, command) in DEFAULTS {
        out.push_str(&format!("# \"{spec}\" = \"{command}\"\n"));
    }
    out.push_str(tr("
# 外部工具（最多 8 个）：从右键菜单的“外部工具”或快捷键启动。
# run 是命令行：%f 当前文件的完整路径，%d 所在的文件夹，%n 文件名，%b 不含扩展名的文件名，
# %% 是一个百分号；命令行里没有 % 时，当前文件的路径会加在最后。路径含反斜杠时用单引号括起来。
# [[tool]]
# name = \"画图\"
# run = 'mspaint.exe \"%f\"'
# key = \"Ctrl+E\"     # 可省略：顺手绑个快捷键
"));
    out.push_str(tr("
# 可用的命令：
"));
    for action in Action::all() {
        out.push_str(&format!("#   {:<13}{}\n", action.name(), action.about()));
    }
    out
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
