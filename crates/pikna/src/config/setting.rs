//! 设置的统一入口：命令行（`pikna config set …`）、设置窗口与手改文件，读写的是同一份
//! `config.toml`。前两条路走这里，改的时候只动要改的那几行（见 [`super::edit`]），
//! 不冲掉用户写的注释，改完立刻读回来核对，对不上就一个字也不写。
//!
//! 每个设置有一个名字：
//! - 普通设置：`single_instance`、`view.background`、`slideshow.interval` 等，
//!   全部见 [`Setting::ALL`]；
//! - 按键与鼠标：`keys.<触发>`，值是命令名（写成 `""` 是取消它原来的绑定）；
//! - 外部工具：`tool.<第几个>.name`、`.run`、`.key`（第几个从 1 数起），
//!   `tool.<第几个>` 指整个工具。

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use super::edit::{self, At, Place};
use super::toml::Value;
use super::{
    parse_color, split_at_line, write_atomically, Config, ToolSpec, BORDER_WIDTH, CACHE_MB,
    CORNER_REACH, DEFAULT_BACKGROUND, DEFAULT_BORDER, DEFAULT_BORDER_WIDTH, DEFAULT_CACHE_MB,
    DEFAULT_CHANNEL_COLOR, DEFAULT_CORNER_REACH, DEFAULT_CORNER_ZOOM, DEFAULT_DIFF_GAIN,
    DEFAULT_EDIT_DOCK, DEFAULT_EDIT_STATUS, DEFAULT_FLASH_TIME, DEFAULT_FONT_SIZE,
    DEFAULT_GALLERY_NAMES, DEFAULT_GALLERY_SIZE, DEFAULT_NAVIGATOR, DEFAULT_NAVIGATOR_DELAY_MS,
    DEFAULT_ON_TOP, DEFAULT_PAN_STEP, DEFAULT_PASTE_PATH, DEFAULT_PRELOAD, DEFAULT_PRELOAD_MAX_MB,
    DEFAULT_RECENT_FILES, DEFAULT_RENAME_DIGITS, DEFAULT_RENAME_START,
    DEFAULT_SLIDESHOW_FULLSCREEN, DEFAULT_SLIDESHOW_INTERVAL, DEFAULT_SLIDESHOW_LOOP,
    DEFAULT_STRIP, DEFAULT_STRIP_SIZE, DEFAULT_THUMB_CACHE_MB, DEFAULT_TOOLBAR,
    DEFAULT_TOOLBAR_DELAY_MS, DEFAULT_UNDO_MB, DEFAULT_UNDO_STEPS, DEFAULT_WRAP, DEFAULT_ZOOM_STEP,
    DIFF_GAIN, FLASH_TIME, FONT_SIZE, GALLERY_SIZE, HIDE_DELAY_MS, MAX_TOOLS, PAN_STEP,
    PIN_OPACITY, PRELOAD_MAX_MB, RENAME_DIGITS, RENAME_START, SLIDESHOW_SECS, STRIP_SIZE,
    THUMB_CACHE_MB, UNDO_MB, UNDO_STEPS, ZOOM_STEP,
};
use crate::i18n::{n_, tr, tr_fmt, Msg, Pref};
use crate::keymap::{self, Keymap};
use crate::ocr::{langs, Engine};
use crate::pick::Format as PickFormat;
use crate::platform::assoc::choice;
use crate::rename::batch::{self, ExtCase};
use crate::view::OpenZoom;

/// 设置的值是什么类型（设置窗口据此选开关、颜色框还是数字框）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Color,
    Seconds,
    /// 一个整数，范围见 [`Setting::whole_range`]。
    Whole,
    /// 一段文字：要设成默认的格式表达式、识别语言的清单、tesseract 的位置、
    /// 批量重命名的模板（各自怎么检查见 [`Setting::parse`]）。
    Text,
    /// 几个固定写法里选一个（打开时的缩放、取色的写法、扩展名的大小写、识别引擎）：
    /// 都有哪些见 [`Setting::choices`]；文件与命令行里写的仍是文字（各自怎么检查同样见 [`Setting::parse`]）。
    Choice,
}

/// [`Kind::Choice`] 的一个选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// 配置文件与命令行里的写法。
    pub key: &'static str,
    /// 设置窗口里的名字。
    pub label: &'static str,
    /// 设置窗口里的一句话说明。
    pub about: &'static str,
}

/// 普通设置，按设置窗口上的顺序排。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Language,
    SingleInstance,
    OnTop,
    CornerZoom,
    CornerReach,
    Toolbar,
    ToolbarDelay,
    Navigator,
    NavigatorDelay,
    Strip,
    StripSize,
    GallerySize,
    GalleryNames,
    RecentFiles,
    FontSize,
    FlashTime,
    Background,
    Border,
    BorderWidth,
    ZoomStep,
    PanStep,
    OpenZoom,
    PickFormat,
    ChannelColor,
    DiffGain,
    Wrap,
    Preload,
    PreloadMax,
    CacheSize,
    ThumbCache,
    PastePath,
    RenamePattern,
    RenameStart,
    RenameDigits,
    RenameExt,
    UndoSteps,
    UndoMemory,
    EditDock,
    EditStatus,
    SlideshowInterval,
    SlideshowLoop,
    SlideshowFullscreen,
    OcrEngine,
    OcrLanguages,
    OcrTesseract,
    PinOpacity,
    PinBorder,
    PinOnTop,
    DefaultFormats,
}

impl Setting {
    pub const ALL: [Setting; 49] = [
        Setting::Language,
        Setting::SingleInstance,
        Setting::OnTop,
        Setting::CornerZoom,
        Setting::CornerReach,
        Setting::Toolbar,
        Setting::ToolbarDelay,
        Setting::Navigator,
        Setting::NavigatorDelay,
        Setting::Strip,
        Setting::StripSize,
        Setting::GallerySize,
        Setting::GalleryNames,
        Setting::RecentFiles,
        Setting::FontSize,
        Setting::FlashTime,
        Setting::Background,
        Setting::Border,
        Setting::BorderWidth,
        Setting::ZoomStep,
        Setting::PanStep,
        Setting::OpenZoom,
        Setting::PickFormat,
        Setting::ChannelColor,
        Setting::DiffGain,
        Setting::Wrap,
        Setting::Preload,
        Setting::PreloadMax,
        Setting::CacheSize,
        Setting::ThumbCache,
        Setting::PastePath,
        Setting::RenamePattern,
        Setting::RenameStart,
        Setting::RenameDigits,
        Setting::RenameExt,
        Setting::UndoSteps,
        Setting::UndoMemory,
        Setting::EditDock,
        Setting::EditStatus,
        Setting::SlideshowInterval,
        Setting::SlideshowLoop,
        Setting::SlideshowFullscreen,
        Setting::OcrEngine,
        Setting::OcrLanguages,
        Setting::OcrTesseract,
        Setting::PinOpacity,
        Setting::PinBorder,
        Setting::PinOnTop,
        Setting::DefaultFormats,
    ];

    /// 命令行里的名字（也是它在配置文件里的位置：`表.键`，根表的没有表名）。
    pub fn name(self) -> &'static str {
        match self {
            Setting::Language => "ui.language",
            Setting::SingleInstance => "single_instance",
            Setting::OnTop => "window.on_top",
            Setting::CornerZoom => "window.corner_zoom",
            Setting::CornerReach => "window.corner_reach",
            Setting::Toolbar => "ui.toolbar",
            Setting::ToolbarDelay => "ui.toolbar_delay",
            Setting::Navigator => "ui.navigator",
            Setting::NavigatorDelay => "ui.navigator_delay",
            Setting::Strip => "ui.strip",
            Setting::StripSize => "ui.strip_size",
            Setting::GallerySize => "ui.gallery_size",
            Setting::GalleryNames => "ui.gallery_names",
            Setting::RecentFiles => "ui.recent_files",
            Setting::FontSize => "ui.font_size",
            Setting::FlashTime => "ui.flash_time",
            Setting::Background => "view.background",
            Setting::Border => "view.border",
            Setting::BorderWidth => "view.border_width",
            Setting::ZoomStep => "view.zoom_step",
            Setting::PanStep => "view.pan_step",
            Setting::OpenZoom => "view.open_zoom",
            Setting::PickFormat => "view.pick_format",
            Setting::ChannelColor => "view.channel_color",
            Setting::DiffGain => "view.diff_gain",
            Setting::Wrap => "browse.wrap",
            Setting::Preload => "browse.preload",
            Setting::PreloadMax => "browse.preload_max",
            Setting::CacheSize => "cache.size",
            Setting::ThumbCache => "cache.thumbs",
            Setting::PastePath => "files.paste_path",
            Setting::RenamePattern => "files.rename_pattern",
            Setting::RenameStart => "files.rename_start",
            Setting::RenameDigits => "files.rename_digits",
            Setting::RenameExt => "files.rename_ext",
            Setting::UndoSteps => "edit.undo_steps",
            Setting::UndoMemory => "edit.undo_memory",
            Setting::EditDock => "edit.dock_panels",
            Setting::EditStatus => "edit.status_bar",
            Setting::SlideshowInterval => "slideshow.interval",
            Setting::SlideshowLoop => "slideshow.loop",
            Setting::SlideshowFullscreen => "slideshow.fullscreen",
            Setting::OcrEngine => "ocr.engine",
            Setting::OcrLanguages => "ocr.languages",
            Setting::OcrTesseract => "ocr.tesseract",
            Setting::PinOpacity => "pin.opacity",
            Setting::PinBorder => "pin.border",
            Setting::PinOnTop => "pin.on_top",
            Setting::DefaultFormats => "default_app.formats",
        }
    }

    /// 设置窗口上给设置分的组：同一组的挨着排。
    /// 返回 [`Msg`]：比较两个组是不是同一个看原文，不受界面语言影响（设置窗口开着时换了语言，
    /// 选中的组还认得）；要显示才 `.tr()`。
    pub fn group(self) -> Msg {
        match self {
            Setting::Language
            | Setting::SingleInstance
            | Setting::OnTop
            | Setting::CornerZoom
            | Setting::CornerReach
            | Setting::Toolbar
            | Setting::ToolbarDelay
            | Setting::Navigator
            | Setting::NavigatorDelay
            | Setting::Strip
            | Setting::StripSize
            | Setting::GallerySize
            | Setting::GalleryNames
            | Setting::RecentFiles
            | Setting::FontSize
            | Setting::FlashTime => n_("窗口与界面"),
            Setting::Background
            | Setting::Border
            | Setting::BorderWidth
            | Setting::ZoomStep
            | Setting::PanStep
            | Setting::OpenZoom
            | Setting::PickFormat
            | Setting::ChannelColor
            | Setting::DiffGain => n_("查看"),
            Setting::Wrap
            | Setting::Preload
            | Setting::PreloadMax
            | Setting::CacheSize
            | Setting::ThumbCache => n_("浏览与缓存"),
            Setting::PastePath
            | Setting::RenamePattern
            | Setting::RenameStart
            | Setting::RenameDigits
            | Setting::RenameExt => n_("文件"),
            Setting::UndoSteps | Setting::UndoMemory | Setting::EditDock | Setting::EditStatus => {
                n_("编辑")
            }
            Setting::SlideshowInterval | Setting::SlideshowLoop | Setting::SlideshowFullscreen => {
                n_("幻灯片")
            }
            Setting::OcrEngine | Setting::OcrLanguages | Setting::OcrTesseract => n_("文字识别"),
            Setting::PinOpacity | Setting::PinBorder | Setting::PinOnTop => n_("贴图"),
            Setting::DefaultFormats => n_("默认程序"),
        }
    }

    /// 设置窗口上的标签。
    pub fn label(self) -> &'static str {
        match self {
            Setting::Language => tr("界面语言"),
            Setting::SingleInstance => tr("只开一个窗口"),
            Setting::OnTop => tr("窗口总在最前"),
            Setting::CornerZoom => tr("拖窗口的角来缩放"),
            Setting::CornerReach => tr("拖角的判定范围（像素）"),
            Setting::Toolbar => tr("碰到顶边弹出工具栏"),
            Setting::ToolbarDelay => tr("工具栏收起的等待（毫秒）"),
            Setting::Navigator => tr("碰到右上角弹出导航小窗"),
            Setting::NavigatorDelay => tr("导航小窗收起的等待（毫秒）"),
            Setting::Strip => tr("启动时显示缩略图条"),
            Setting::StripSize => tr("缩略图条的缩略图大小（像素）"),
            Setting::GallerySize => tr("画廊的缩略图大小（像素）"),
            Setting::GalleryNames => tr("画廊里缩略图下面写名字"),
            Setting::RecentFiles => tr("记住最近打开的文件"),
            Setting::FontSize => tr("界面字号（像素）"),
            Setting::FlashTime => tr("提示停留的时间（%）"),
            Setting::Background => tr("画布底色"),
            Setting::Border => tr("边框颜色"),
            Setting::BorderWidth => tr("边框宽度（像素）"),
            Setting::ZoomStep => tr("滚轮每格缩放（%）"),
            Setting::PanStep => tr("键盘平移的幅度（%）"),
            Setting::OpenZoom => tr("打开图片时的缩放"),
            Setting::PickFormat => tr("取色时复制的写法"),
            Setting::ChannelColor => tr("看通道时用本色画"),
            Setting::DiffGain => tr("差异放大倍数"),
            Setting::Wrap => tr("翻到头后接着翻"),
            Setting::Preload => tr("预读相邻的图"),
            Setting::PreloadMax => tr("不预读的文件大小（MB）"),
            Setting::CacheSize => tr("解码缓存上限（MB）"),
            Setting::ThumbCache => tr("缩略图缓存上限（MB）"),
            Setting::PastePath => tr("粘贴时认文字里的路径"),
            Setting::RenamePattern => tr("批量重命名的模板"),
            Setting::RenameStart => tr("批量重命名的起始序号"),
            Setting::RenameDigits => tr("批量重命名的序号位数"),
            Setting::RenameExt => tr("批量重命名的扩展名"),
            Setting::UndoSteps => tr("撤销的步数"),
            Setting::UndoMemory => tr("撤销占内存的上限（MB）"),
            Setting::EditDock => tr("编辑面板钉在窗口右边"),
            Setting::EditStatus => tr("编辑视图里显示状态栏"),
            Setting::SlideshowInterval => tr("幻灯片间隔（秒）"),
            Setting::SlideshowLoop => tr("幻灯片循环播放"),
            Setting::SlideshowFullscreen => tr("幻灯片进入全屏"),
            Setting::OcrEngine => tr("识别引擎"),
            Setting::OcrLanguages => tr("识别语言"),
            Setting::OcrTesseract => tr("tesseract 的位置"),
            Setting::PinOpacity => tr("贴图的不透明度（%）"),
            Setting::PinBorder => tr("贴图画边框"),
            Setting::PinOnTop => tr("贴图总在最前"),
            Setting::DefaultFormats => tr("要设成默认的格式"),
        }
    }

    /// 一句话说明。
    pub fn about(self) -> &'static str {
        match self {
            Setting::Language => tr("界面用哪种语言（auto 跟着系统；zh 中文；en 英文），改了马上生效"),
            Setting::SingleInstance => tr("再次启动时把文件交给已经开着的窗口（true 或 false）"),
            Setting::OnTop => tr("窗口总在别的窗口前面，命令 on-top 可以临时切换（true 或 false）"),
            Setting::CornerZoom => {
                tr("拖窗口的四个角，图跟着缩放，松手后窗口收成图的形状（macOS 上没有；true 或 false）")
            }
            Setting::Toolbar => {
                tr("指针碰到窗口顶边时弹出工具栏；关掉就不弹，改用快捷键与右键菜单（true 或 false）")
            }
            Setting::CornerReach => {
                tr("窗口的角往里多大一块算在角上（4～40 像素，100% 缩放下；太大会吃掉边上的操作）")
            }
            Setting::ToolbarDelay => tr("指针离开工具栏后多久收起（0～5000 毫秒，0 是一离开就收）"),
            Setting::Navigator => tr("图比窗口大时，指针移到右上角弹出导航小窗（true 或 false）"),
            Setting::NavigatorDelay => {
                tr("指针离开导航小窗后多久收起（0～5000 毫秒，0 是一离开就收）")
            }
            Setting::Strip => {
                tr("窗口底部的缩略图条一启动就开着，点哪张看哪张（true 或 false；命令 strip 随时可切）")
            }
            Setting::StripSize => {
                tr("缩略图条上缩略图的最长边，100% 缩放下的像素数（48～256；越大看得越清，条也越高）")
            }
            Setting::GallerySize => {
                tr("画廊里缩略图的最长边，100% 缩放下的像素数（64～384；越大一屏放得越少，看得越清）")
            }
            Setting::GalleryNames => {
                tr("画廊里每张缩略图下面写文件名（true 或 false；底栏里总写着选中那张的名字）")
            }
            Setting::RecentFiles => {
                tr("欢迎页列出最近打开过的几个文件，点一下再打开（true 或 false；关掉就不记，已经记下的也清除）")
            }
            Setting::FontSize => tr("界面正文的字号，100% 缩放下的像素数（10～24）"),
            Setting::FlashTime => tr("信息条上各种提示停留时间的倍数（25～400，100 是默认，200 是两倍久）"),
            Setting::Background => tr("画布底色（#rrggbb）"),
            Setting::Border => tr("鼠标进入窗口时的边框色（#rrggbb）"),
            Setting::BorderWidth => tr("鼠标进入窗口时边框的宽度，0 是不画（0～8）"),
            Setting::ZoomStep => tr("滚轮滚一格放大或缩小百分之几（2～50）"),
            Setting::PanStep => tr("键盘平移一下看窗口宽或高的百分之几（1～100，Alt+方向键，长按连着滚）"),
            Setting::OpenZoom => {
                tr("打开一张图时怎么定缩放（auto 小图原大、大图适应；actual 原大；fit 小图也放大；\
                 fit-width/fit-height 宽/高占满；fill 盖满窗口；keep 沿用上一张）")
            }
            Setting::PickFormat => {
                tr("取色点一下复制的颜色写法（hex 如 #3a7bd5；rgb 如 rgb(58, 123, 213)；\
                 还有 hsl、hsv、cmyk）")
            }
            Setting::ChannelColor => {
                tr("颜色通道查看里，红、绿、蓝用各自的颜色画，不画成灰度（true 或 false；透明度总是灰度）")
            }
            Setting::DiffGain => {
                tr("对比的“差异”看法里，差别按这个倍数放大再画，差得越多越亮（1～64）")
            }
            Setting::Wrap => tr("翻到最后一张再往后翻，回到第一张（true 或 false）"),
            Setting::Preload => tr("提前解码前后相邻的图，翻页更快、多占内存（true 或 false）"),
            Setting::PreloadMax => tr("超过这个大小的文件不预读，免得白白吃掉内存（1～1024 MB）"),
            Setting::CacheSize => tr("已解码图像占内存的上限，超过了丢最久没看的（64～16384）"),
            Setting::ThumbCache => {
                tr("缩略图占内存的上限，超过了丢最久没看的；只存在内存里，关掉程序就没了（16～2048）")
            }
            Setting::PastePath => {
                tr("Ctrl+V 时，文字是已有文件的路径也打开它（含引号与 file:// 地址；true 或 false）")
            }
            Setting::RenamePattern => {
                tr("批量重命名时新名字的模板（{name} 原名 {n} 序号 {date} {time} 修改时间 {folder} 文件夹）")
            }
            Setting::RenameStart => tr("批量重命名时序号从几开始（0～999999，就是模板里的 {n}）"),
            Setting::RenameDigits => tr("批量重命名时序号补零到几位（1～9，3 位是 001，号码更长就照写）"),
            Setting::RenameExt => {
                tr("批量重命名时扩展名的大小写（keep 照原样、lower 小写、upper 大写）")
            }
            Setting::UndoSteps => tr("撤销历史最多保留多少步，超过了丢最老的（1～200）"),
            Setting::UndoMemory => {
                tr("撤销历史占内存的上限，超了先丢最老的（64～16384 MB，最近一步总留着）")
            }
            Setting::EditDock => {
                tr("编辑视图里的面板钉在窗口右边一列、不盖住图；关掉就浮在图上（true 或 false）")
            }
            Setting::EditStatus => {
                tr("编辑视图底部的状态栏：这张图的信息、改没改、能撤销几步、在对比什么（true 或 false）")
            }
            Setting::SlideshowInterval => tr("幻灯片每张停留几秒（0.5～3600，可带小数）"),
            Setting::SlideshowLoop => tr("幻灯片播到最后一张后回到第一张（true 或 false）"),
            Setting::SlideshowFullscreen => {
                tr("开始幻灯片时进入全屏、停下时退出；关掉就在当前窗口里放（true 或 false）")
            }
            Setting::OcrEngine => tr("文字识别用哪个引擎（auto、system 或 tesseract：auto 先用系统自带的）"),
            Setting::OcrLanguages => tr("要识别的语言，先写的优先（如 zh-Hans,en；不写就按系统语言）"),
            Setting::OcrTesseract => {
                tr("tesseract 程序的位置（不写就自己找：先看 PATH，再看常见的安装位置）")
            }
            Setting::PinOpacity => {
                tr("贴图刚贴出来的不透明度，100 是完全不透明（10～100，贴出来后按住 Ctrl 滚滚轮可再调）")
            }
            Setting::PinBorder => {
                tr("贴图的最外一圈画一道细边框，图和背景颜色相近时靠它找得到边（true 或 false）")
            }
            Setting::PinOnTop => {
                tr("贴图总在别的窗口前面；贴出来之后按 T 可以单张切换（true 或 false）")
            }
            Setting::DefaultFormats => {
                tr("set-default 与“默认程序”页要设成默认的格式（仅 Windows；组合名、格式名或扩展名，-gif 是去掉）")
            }
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Setting::SingleInstance
            | Setting::OnTop
            | Setting::CornerZoom
            | Setting::Toolbar
            | Setting::Navigator
            | Setting::Strip
            | Setting::GalleryNames
            | Setting::RecentFiles
            | Setting::Wrap
            | Setting::Preload
            | Setting::PastePath
            | Setting::SlideshowLoop
            | Setting::SlideshowFullscreen
            | Setting::EditDock
            | Setting::EditStatus
            | Setting::ChannelColor
            | Setting::PinBorder
            | Setting::PinOnTop => Kind::Bool,
            Setting::Background | Setting::Border => Kind::Color,
            Setting::SlideshowInterval => Kind::Seconds,
            Setting::Language
            | Setting::OpenZoom
            | Setting::PickFormat
            | Setting::RenameExt
            | Setting::OcrEngine => Kind::Choice,
            Setting::RenamePattern
            | Setting::OcrLanguages
            | Setting::OcrTesseract
            | Setting::DefaultFormats => Kind::Text,
            Setting::CornerReach
            | Setting::ToolbarDelay
            | Setting::NavigatorDelay
            | Setting::StripSize
            | Setting::GallerySize
            | Setting::FontSize
            | Setting::FlashTime
            | Setting::BorderWidth
            | Setting::ZoomStep
            | Setting::PanStep
            | Setting::PreloadMax
            | Setting::CacheSize
            | Setting::ThumbCache
            | Setting::RenameStart
            | Setting::RenameDigits
            | Setting::UndoSteps
            | Setting::UndoMemory
            | Setting::DiffGain
            | Setting::PinOpacity => Kind::Whole,
        }
    }

    /// [`Kind::Choice`] 设置的各个选项，按设置窗口里排的顺序；别的类型的设置没有选项（空的）。
    pub fn choices(self) -> Vec<Choice> {
        match self {
            Setting::Language => Pref::ALL
                .iter()
                .map(|pref| Choice {
                    key: pref.key(),
                    label: pref.label(),
                    about: pref.about(),
                })
                .collect(),
            Setting::OpenZoom => OpenZoom::ALL
                .iter()
                .map(|mode| Choice {
                    key: mode.key(),
                    label: mode.label(),
                    about: mode.about(),
                })
                .collect(),
            Setting::PickFormat => PickFormat::ALL
                .iter()
                .map(|format| Choice {
                    key: format.key(),
                    label: format.label(),
                    about: format.about(),
                })
                .collect(),
            Setting::RenameExt => ExtCase::ALL
                .iter()
                .map(|case| Choice {
                    key: case.key(),
                    label: case.label(),
                    about: case.about(),
                })
                .collect(),
            Setting::OcrEngine => Engine::ALL
                .iter()
                .map(|engine| Choice {
                    key: engine.key(),
                    label: engine.label(),
                    about: engine.about(),
                })
                .collect(),
            // 新添的选项类设置要在这里加一行（`kind()` 说它是 `Choice` 而这里没有选项，测试会拦住）
            _ => Vec::new(),
        }
    }

    /// 整数设置能填的范围；别的类型的设置没有。
    pub fn whole_range(self) -> Option<std::ops::RangeInclusive<i64>> {
        match self {
            Setting::CornerReach => Some(CORNER_REACH),
            Setting::ToolbarDelay | Setting::NavigatorDelay => Some(HIDE_DELAY_MS),
            Setting::StripSize => Some(STRIP_SIZE),
            Setting::GallerySize => Some(GALLERY_SIZE),
            Setting::FontSize => Some(FONT_SIZE),
            Setting::FlashTime => Some(FLASH_TIME),
            Setting::BorderWidth => Some(BORDER_WIDTH),
            Setting::ZoomStep => Some(ZOOM_STEP),
            Setting::PanStep => Some(PAN_STEP),
            Setting::PreloadMax => Some(PRELOAD_MAX_MB),
            Setting::CacheSize => Some(CACHE_MB),
            Setting::ThumbCache => Some(THUMB_CACHE_MB),
            Setting::RenameStart => Some(RENAME_START),
            Setting::RenameDigits => Some(RENAME_DIGITS),
            Setting::UndoSteps => Some(UNDO_STEPS),
            Setting::UndoMemory => Some(UNDO_MB),
            Setting::PinOpacity => Some(PIN_OPACITY),
            Setting::DiffGain => Some(DIFF_GAIN),
            Setting::Language
            | Setting::SingleInstance
            | Setting::OnTop
            | Setting::CornerZoom
            | Setting::Toolbar
            | Setting::Navigator
            | Setting::Strip
            | Setting::GalleryNames
            | Setting::RecentFiles
            | Setting::Background
            | Setting::Border
            | Setting::Wrap
            | Setting::Preload
            | Setting::PastePath
            | Setting::RenamePattern
            | Setting::RenameExt
            | Setting::OpenZoom
            | Setting::PickFormat
            | Setting::SlideshowInterval
            | Setting::SlideshowLoop
            | Setting::SlideshowFullscreen
            | Setting::EditDock
            | Setting::EditStatus
            | Setting::ChannelColor
            | Setting::OcrEngine
            | Setting::OcrLanguages
            | Setting::OcrTesseract
            | Setting::PinBorder
            | Setting::PinOnTop
            | Setting::DefaultFormats => None,
        }
    }

    /// 在文件里的位置：表名（根表是空串）与键名。
    fn place(self) -> (&'static str, &'static str) {
        let name = self.name();
        name.rsplit_once('.').unwrap_or(("", name))
    }

    /// 现在生效的值（文件里没写就是默认值），统一成 [`Kind`] 对应的写法：
    /// 开关是 `Bool`，颜色是 `Str("#rrggbb")`，秒数是 `Float`，整数是 `Int`。
    pub fn current(self, cfg: &Config) -> Value {
        let whole = |n: Option<u32>, default: u32| Value::Int(i64::from(n.unwrap_or(default)));
        let pin = cfg.pin_options();
        match self {
            Setting::Language => Value::Str(cfg.language.unwrap_or_default().key().to_string()),
            Setting::SingleInstance => Value::Bool(cfg.single_instance),
            Setting::OnTop => Value::Bool(cfg.on_top.unwrap_or(DEFAULT_ON_TOP)),
            Setting::CornerZoom => Value::Bool(cfg.corner_zoom.unwrap_or(DEFAULT_CORNER_ZOOM)),
            Setting::Toolbar => Value::Bool(cfg.toolbar.unwrap_or(DEFAULT_TOOLBAR)),
            Setting::CornerReach => whole(cfg.corner_reach, DEFAULT_CORNER_REACH),
            Setting::ToolbarDelay => whole(cfg.toolbar_delay, DEFAULT_TOOLBAR_DELAY_MS),
            Setting::Navigator => Value::Bool(cfg.navigator.unwrap_or(DEFAULT_NAVIGATOR)),
            Setting::NavigatorDelay => whole(cfg.navigator_delay, DEFAULT_NAVIGATOR_DELAY_MS),
            Setting::Strip => Value::Bool(cfg.strip.unwrap_or(DEFAULT_STRIP)),
            Setting::StripSize => whole(cfg.strip_size, DEFAULT_STRIP_SIZE),
            Setting::GallerySize => whole(cfg.gallery_size, DEFAULT_GALLERY_SIZE),
            Setting::GalleryNames => {
                Value::Bool(cfg.gallery_names.unwrap_or(DEFAULT_GALLERY_NAMES))
            }
            Setting::RecentFiles => Value::Bool(cfg.recent_files.unwrap_or(DEFAULT_RECENT_FILES)),
            Setting::FontSize => whole(cfg.font_size, DEFAULT_FONT_SIZE),
            Setting::FlashTime => whole(cfg.flash_time, DEFAULT_FLASH_TIME),
            Setting::Background => color_value(cfg.background.unwrap_or(DEFAULT_BACKGROUND)),
            Setting::Border => color_value(cfg.border.unwrap_or(DEFAULT_BORDER)),
            Setting::BorderWidth => whole(cfg.border_width, DEFAULT_BORDER_WIDTH),
            Setting::ZoomStep => whole(cfg.zoom_step, DEFAULT_ZOOM_STEP),
            Setting::PanStep => whole(cfg.pan_step, DEFAULT_PAN_STEP),
            Setting::OpenZoom => Value::Str(cfg.open_zoom.unwrap_or_default().key().to_string()),
            Setting::PickFormat => {
                Value::Str(cfg.pick_format.unwrap_or_default().key().to_string())
            }
            Setting::ChannelColor => {
                Value::Bool(cfg.channel_color.unwrap_or(DEFAULT_CHANNEL_COLOR))
            }
            Setting::DiffGain => Value::Int(i64::from(cfg.diff_gain.unwrap_or(DEFAULT_DIFF_GAIN))),
            Setting::Wrap => Value::Bool(cfg.wrap.unwrap_or(DEFAULT_WRAP)),
            Setting::Preload => Value::Bool(cfg.preload.unwrap_or(DEFAULT_PRELOAD)),
            Setting::PreloadMax => whole(cfg.preload_max, DEFAULT_PRELOAD_MAX_MB),
            Setting::CacheSize => whole(cfg.cache_mb, DEFAULT_CACHE_MB),
            Setting::ThumbCache => whole(cfg.thumb_cache_mb, DEFAULT_THUMB_CACHE_MB),
            Setting::PastePath => Value::Bool(cfg.paste_path.unwrap_or(DEFAULT_PASTE_PATH)),
            Setting::RenamePattern => Value::Str(
                cfg.rename_pattern
                    .clone()
                    .unwrap_or_else(|| batch::DEFAULT_PATTERN.to_string()),
            ),
            Setting::RenameStart => whole(cfg.rename_start, DEFAULT_RENAME_START),
            Setting::RenameDigits => whole(cfg.rename_digits, DEFAULT_RENAME_DIGITS),
            Setting::RenameExt => Value::Str(cfg.rename_ext.unwrap_or_default().key().to_string()),
            Setting::UndoSteps => whole(cfg.undo_steps, DEFAULT_UNDO_STEPS),
            Setting::UndoMemory => whole(cfg.undo_memory, DEFAULT_UNDO_MB),
            Setting::EditDock => Value::Bool(cfg.edit_dock.unwrap_or(DEFAULT_EDIT_DOCK)),
            Setting::EditStatus => Value::Bool(cfg.edit_status.unwrap_or(DEFAULT_EDIT_STATUS)),
            Setting::SlideshowInterval => {
                seconds_value(cfg.slideshow_interval.unwrap_or(DEFAULT_SLIDESHOW_INTERVAL))
            }
            Setting::SlideshowLoop => {
                Value::Bool(cfg.slideshow_loop.unwrap_or(DEFAULT_SLIDESHOW_LOOP))
            }
            Setting::SlideshowFullscreen => Value::Bool(
                cfg.slideshow_fullscreen
                    .unwrap_or(DEFAULT_SLIDESHOW_FULLSCREEN),
            ),
            Setting::OcrEngine => Value::Str(cfg.ocr_engine.unwrap_or_default().key().to_string()),
            Setting::OcrLanguages => {
                Value::Str(cfg.ocr_languages.as_deref().unwrap_or_default().join(","))
            }
            Setting::OcrTesseract => Value::Str(
                cfg.ocr_tesseract
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
            ),
            Setting::PinOpacity => Value::Int(i64::from(pin.opacity)),
            Setting::PinBorder => Value::Bool(pin.border),
            Setting::PinOnTop => Value::Bool(pin.on_top),
            Setting::DefaultFormats => Value::Str(
                cfg.default_formats
                    .clone()
                    .unwrap_or_else(|| choice::DEFAULT_FORMATS.to_string()),
            ),
        }
    }

    pub fn default_value(self) -> Value {
        self.current(&Config::default())
    }

    /// 把填写的文字读成值（写法同 [`Setting::current`]）；填得不合适就说为什么。
    pub fn parse(self, raw: &str) -> Result<Value, String> {
        let raw = raw.trim();
        match self.kind() {
            Kind::Bool => match raw.to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => Ok(Value::Bool(true)),
                "false" | "off" | "no" | "0" => Ok(Value::Bool(false)),
                _ => Err(tr_fmt!("“{raw}”不是开关，应写 true 或 false", raw = raw)),
            },
            Kind::Whole => {
                let range = self.whole_range().unwrap_or(0..=i64::MAX);
                let n: i64 = raw.parse().map_err(|_| {
                    tr_fmt!(
                        "“{raw}”不是整数（范围 {range}～{arg1}）",
                        range = range.start(),
                        arg1 = range.end(),
                        raw = raw
                    )
                })?;
                if range.contains(&n) {
                    Ok(Value::Int(n))
                } else {
                    Err(tr_fmt!(
                        "{n} 不合适，应在 {range}～{arg1} 之间",
                        range = range.start(),
                        arg1 = range.end(),
                        n = n
                    ))
                }
            }
            Kind::Color => {
                // 命令行里 # 开头的词常被当成注释吃掉，所以不写 # 也认
                let hex = if raw.starts_with('#') {
                    raw.to_string()
                } else {
                    format!("#{raw}")
                };
                parse_color(&hex)
                    .map(color_value)
                    .ok_or_else(|| tr_fmt!("“{raw}”不是颜色，应写成 #rrggbb 或 #rgb", raw = raw))
            }
            Kind::Seconds => {
                let secs: f64 = raw
                    .parse()
                    .map_err(|_| tr_fmt!("“{raw}”不是数字（单位是秒）", raw = raw))?;
                if !SLIDESHOW_SECS.contains(&secs) {
                    return Err(tr_fmt!(
                        "{secs} 秒不合适，应在 {start}～{end} 之间",
                        start = SLIDESHOW_SECS.start(),
                        end = SLIDESHOW_SECS.end(),
                        secs = secs
                    ));
                }
                Ok(seconds_value(Duration::from_secs_f64(secs)))
            }
            // 读得懂才收；存规范写法，读回来才对得上
            Kind::Choice | Kind::Text => match self {
                Setting::Language => Pref::from_key(raw)
                    .map(|pref| Value::Str(pref.key().to_string()))
                    .ok_or_else(|| tr_fmt!("“{raw}”不是界面语言，应写 auto、zh 或 en", raw = raw)),
                Setting::OpenZoom => OpenZoom::from_key(raw)
                    .map(|mode| Value::Str(mode.key().to_string()))
                    .ok_or_else(|| {
                        tr_fmt!(
                            "“{raw}”不是打开时的缩放方式，\
                             应写 auto、actual、fit、fit-width、fit-height、fill 或 keep",
                            raw = raw
                        )
                    }),
                Setting::PickFormat => PickFormat::from_key(raw)
                    .map(|format| Value::Str(format.key().to_string()))
                    .ok_or_else(|| {
                        tr_fmt!(
                            "“{raw}”不是颜色值的写法，应写 hex、rgb、hsl、hsv 或 cmyk",
                            raw = raw
                        )
                    }),
                // 空的当作 {name}（名字原样不动，只靠查找替换或扩展名大小写来改）
                Setting::RenamePattern => {
                    batch::check_pattern(raw)?;
                    Ok(Value::Str(raw.to_string()))
                }
                Setting::RenameExt => ExtCase::parse(raw)
                    .map(|case| Value::Str(case.key().to_string()))
                    .ok_or_else(|| {
                        tr_fmt!(
                            "“{raw}”不是扩展名的写法，应写 keep、lower 或 upper",
                            raw = raw
                        )
                    }),
                Setting::OcrEngine => Engine::from_key(raw)
                    .map(|engine| Value::Str(engine.key().to_string()))
                    .ok_or_else(|| {
                        tr_fmt!(
                            "“{raw}”不是识别引擎，应写 auto、system 或 tesseract",
                            raw = raw
                        )
                    }),
                // 空的是“按系统语言”
                Setting::OcrLanguages => {
                    langs::parse_list(raw).map(|list| Value::Str(list.join(",")))
                }
                // 空的是“自己去找”；位置对不对到用的时候才知道（文件可以之后再装）
                Setting::OcrTesseract => Ok(Value::Str(raw.to_string())),
                Setting::DefaultFormats => {
                    choice::parse(raw)?;
                    Ok(Value::Str(choice::normalize(raw)))
                }
                Setting::SingleInstance
                | Setting::OnTop
                | Setting::CornerZoom
                | Setting::CornerReach
                | Setting::Toolbar
                | Setting::ToolbarDelay
                | Setting::Navigator
                | Setting::NavigatorDelay
                | Setting::Strip
                | Setting::StripSize
                | Setting::GallerySize
                | Setting::GalleryNames
                | Setting::RecentFiles
                | Setting::FontSize
                | Setting::FlashTime
                | Setting::Background
                | Setting::Border
                | Setting::BorderWidth
                | Setting::ZoomStep
                | Setting::PanStep
                | Setting::Wrap
                | Setting::Preload
                | Setting::PreloadMax
                | Setting::CacheSize
                | Setting::ThumbCache
                | Setting::PastePath
                | Setting::RenameStart
                | Setting::RenameDigits
                | Setting::UndoSteps
                | Setting::UndoMemory
                | Setting::EditDock
                | Setting::EditStatus
                | Setting::ChannelColor
                | Setting::DiffGain
                | Setting::SlideshowInterval
                | Setting::SlideshowLoop
                | Setting::SlideshowFullscreen
                | Setting::PinOpacity
                | Setting::PinBorder
                | Setting::PinOnTop => Err(tr_fmt!("“{}”不是文字设置", self.name())),
            },
        }
    }

    /// 设置窗口的“常规”页要不要列它：默认程序有自己的一页（只在 Windows 上有），常规页不重复列。
    pub fn on_general_page(self) -> bool {
        self != Setting::DefaultFormats
    }
}

fn color_value(argb: u32) -> Value {
    Value::Str(format!("#{:06x}", argb & 0x00FF_FFFF))
}

/// 化成纳秒的整数倍再换回秒：读文件时也是这样走的，两边才对得上。
fn seconds_value(d: Duration) -> Value {
    Value::Float(d.as_secs_f64())
}

/// 给人看的写法：字符串不带引号，整数秒不带小数点。
pub fn show_value(value: &Value) -> String {
    match value {
        Value::Str(s) => s.clone(),
        Value::Float(x) if x.fract() == 0.0 => format!("{x:.0}"),
        other => other.render(),
    }
}

/// 一次修改：名字加值，或者取消。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Set(String, String),
    Unset(String),
}

impl Op {
    pub fn set(name: impl Into<String>, value: impl Into<String>) -> Op {
        Op::Set(name.into(), value.into())
    }

    pub fn unset(name: impl Into<String>) -> Op {
        Op::Unset(name.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolField {
    Name,
    Run,
    Key,
}

impl ToolField {
    fn key(self) -> &'static str {
        match self {
            ToolField::Name => "name",
            ToolField::Run => "run",
            ToolField::Key => "key",
        }
    }

    fn of(self, tool: &ToolSpec) -> String {
        match self {
            ToolField::Name => tool.name.clone(),
            ToolField::Run => tool.run.clone(),
            ToolField::Key => tool.key.clone().unwrap_or_default(),
        }
    }
}

/// 名字指的是什么。
enum Target {
    Plain(Setting),
    /// 一个按键或鼠标动作（它的写法）。
    Key(String),
    /// 第几个（从 0 数起）外部工具的哪一项。
    ToolField(usize, ToolField),
    /// 整个外部工具。
    Tool(usize),
}

fn parse_name(name: &str) -> Result<Target, String> {
    let name = name.trim();
    if let Some(setting) = Setting::ALL.iter().find(|s| s.name() == name) {
        return Ok(Target::Plain(*setting));
    }
    if let Some(spec) = name.strip_prefix("keys.") {
        let spec = spec.trim();
        return if spec.is_empty() {
            Err(tr("keys. 后面要写按键或鼠标动作，如 keys.Ctrl+S").to_string())
        } else {
            Ok(Target::Key(spec.to_string()))
        };
    }
    if let Some(rest) = name.strip_prefix("tool.") {
        let (n, field) = match rest.split_once('.') {
            Some((n, field)) => (n, Some(field)),
            None => (rest, None),
        };
        let slot = n
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_TOOLS).contains(n))
            .ok_or_else(|| {
                tr_fmt!(
                    "外部工具的序号应是 1 到 {MAX_TOOLS}，这里写的是“{n}”",
                    MAX_TOOLS = MAX_TOOLS,
                    n = n
                )
            })?
            - 1;
        return match field {
            None => Ok(Target::Tool(slot)),
            Some("name") => Ok(Target::ToolField(slot, ToolField::Name)),
            Some("run") => Ok(Target::ToolField(slot, ToolField::Run)),
            Some("key") => Ok(Target::ToolField(slot, ToolField::Key)),
            Some(other) => Err(tr_fmt!(
                "外部工具只有 name、run、key 三项，没有“{other}”",
                other = other
            )),
        };
    }
    // 漏写表名的（background 而不是 view.background）提醒一下
    let hint = Setting::ALL
        .iter()
        .find(|s| s.name().rsplit('.').next() == Some(name))
        .map(|s| tr_fmt!("，是不是想写 {}？", s.name()))
        .unwrap_or_default();
    Err(tr_fmt!(
        "不认识的设置“{name}”{hint}（pikna config list 可以看到全部）",
        name = name,
        hint = hint
    ))
}

/// 改完之后读回来，应该看到什么。
enum Expect {
    Nothing,
    Plain(Setting, Value),
    /// 触发的写法与命令的规范名字。
    Key(String, String),
    Tool(usize, ToolField, String),
}

fn verify(expect: &Expect, cfg: &Config, keymap: &Keymap) -> Result<(), String> {
    let mismatch = |what: String| {
        tr_fmt!(
            "改完读回来是 {what}，和要设的不一样，所以没有写入配置文件（遇到这种情况请报告）",
            what = what
        )
    };
    match expect {
        Expect::Nothing => Ok(()),
        Expect::Plain(setting, value) => {
            let got = setting.current(cfg);
            if got == *value {
                Ok(())
            } else {
                Err(mismatch(show_value(&got)))
            }
        }
        Expect::Key(spec, command) => {
            let got = keymap.command_of(spec)?;
            if got == *command {
                Ok(())
            } else {
                Err(mismatch(format!("“{got}”")))
            }
        }
        Expect::Tool(slot, field, value) => {
            let got = cfg
                .tools
                .get(*slot)
                .map(|t| field.of(t))
                .unwrap_or_default();
            if got == *value {
                Ok(())
            } else {
                Err(mismatch(format!("“{got}”")))
            }
        }
    }
}

fn tool_at(cfg: &Config, slot: usize) -> Result<&ToolSpec, String> {
    cfg.tools.get(slot).ok_or_else(|| {
        tr_fmt!(
            "第 {} 个外部工具还不存在（现在有 {} 个）",
            slot + 1,
            cfg.tools.len()
        )
    })
}

/// 外部工具的快捷键也是“触发 = 命令”，检查时拿第一个工具槽的命令名顶替。
const TOOL_COMMAND: &str = "tool1";

fn set_tool(
    text: &str,
    cfg: &Config,
    slot: usize,
    field: ToolField,
    raw: &str,
) -> Result<(String, Expect), String> {
    let raw = raw.trim();
    match field {
        ToolField::Run if raw.is_empty() => {
            return Err(tr("run 不能是空的（要执行的命令行）").to_string())
        }
        ToolField::Key if raw.is_empty() => return unset_tool_field(text, cfg, slot, field),
        ToolField::Key => {
            keymap::check_binding(raw, TOOL_COMMAND)?;
        }
        ToolField::Name | ToolField::Run => {}
    }
    let value = Value::Str(raw.to_string());
    let expect = Expect::Tool(slot, field, raw.to_string());
    let Some(tool) = cfg.tools.get(slot) else {
        let have = cfg.tools.len();
        if slot > have {
            return Err(tr_fmt!(
                "现在只有 {have} 个外部工具，新建的从 tool.{arg0} 开始",
                arg0 = have + 1,
                have = have
            ));
        }
        if field != ToolField::Run {
            let n = slot + 1;
            return Err(tr_fmt!(
                "第 {n} 个外部工具还不存在，先用 pikna config set tool.{n}.run <命令行> 建出来",
                n = n
            ));
        }
        return Ok((edit::append_tool(text, &[("run", &value)]), expect));
    };
    let at = At {
        place: Place::Tool(tool.line),
        key: field.key(),
        quote_key: false,
        same: None,
    };
    Ok((edit::set(text, &at, &value)?, expect))
}

fn unset_tool_field(
    text: &str,
    cfg: &Config,
    slot: usize,
    field: ToolField,
) -> Result<(String, Expect), String> {
    let tool = tool_at(cfg, slot)?;
    let at = At {
        place: Place::Tool(tool.line),
        key: field.key(),
        quote_key: false,
        same: None,
    };
    Ok((edit::unset(text, &at)?, Expect::Nothing))
}

fn set(text: &str, cfg: &Config, name: &str, raw: &str) -> Result<(String, Expect), String> {
    match parse_name(name)? {
        Target::Plain(setting) => {
            let value = setting
                .parse(raw)
                .map_err(|why| tr_fmt!("{setting}：{why}", setting = setting.name(), why = why))?;
            // 整数秒写成 3 而不是 3.0
            let written = match &value {
                Value::Float(x) if x.fract() == 0.0 => Value::Int(*x as i64),
                other => other.clone(),
            };
            let (table, key) = setting.place();
            let at = At {
                place: Place::Table(table),
                key,
                quote_key: false,
                same: None,
            };
            Ok((
                edit::set(text, &at, &written)?,
                Expect::Plain(setting, value),
            ))
        }
        Target::Key(spec) => {
            let command = keymap::check_binding(&spec, raw.trim())?;
            let same = |key: &str| keymap::same_trigger(key, &spec);
            let at = At {
                place: Place::Table("keys"),
                key: &spec,
                quote_key: true,
                same: Some(&same),
            };
            let next = edit::set(text, &at, &Value::Str(command.clone()))?;
            Ok((next, Expect::Key(spec.clone(), command)))
        }
        Target::ToolField(slot, field) => set_tool(text, cfg, slot, field, raw),
        Target::Tool(_) => Err(tr(
            "整个外部工具不能直接设值：分别设 tool.N.run、tool.N.name、tool.N.key；\
             不要了用 unset tool.N",
        )
        .to_string()),
    }
}

fn unset(text: &str, cfg: &Config, name: &str) -> Result<(String, Expect), String> {
    match parse_name(name)? {
        Target::Plain(setting) => {
            let (table, key) = setting.place();
            let at = At {
                place: Place::Table(table),
                key,
                quote_key: false,
                same: None,
            };
            Ok((edit::unset(text, &at)?, Expect::Nothing))
        }
        Target::Key(spec) => {
            let same = |key: &str| keymap::same_trigger(key, &spec);
            let at = At {
                place: Place::Table("keys"),
                key: &spec,
                quote_key: true,
                same: Some(&same),
            };
            Ok((edit::unset(text, &at)?, Expect::Nothing))
        }
        Target::ToolField(_, ToolField::Run) => {
            Err(tr("run 是外部工具必不可少的一项；不要这个工具了，用 unset tool.N").to_string())
        }
        Target::ToolField(slot, field) => unset_tool_field(text, cfg, slot, field),
        Target::Tool(slot) => {
            let tool = tool_at(cfg, slot)?;
            Ok((edit::remove_tool(text, tool.line)?, Expect::Nothing))
        }
    }
}

/// 去掉问题开头的“第 N 行：”，只剩说了什么（改动会让后面的行号挪位）。
fn bare(problem: &str) -> &str {
    split_at_line(problem).map_or(problem, |(_, what)| what)
}

/// 改完之后比改之前多出来的第一个问题；没有多出来就是 `None`。
/// 同一句话出现几次就算几个；问题多到几千条的文件也是线性的。
fn new_problem(before: &[String], after: &[String]) -> Option<String> {
    let mut old: HashMap<&str, usize> = HashMap::new();
    for problem in before {
        *old.entry(bare(problem)).or_default() += 1;
    }
    after
        .iter()
        .find(|problem| match old.get_mut(bare(problem)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .cloned()
}

fn apply_one(text: &str, op: &Op) -> Result<String, String> {
    let before = Config::parse(text);
    let (next, expect) = match op {
        Op::Set(name, raw) => set(text, &before, name, raw)?,
        Op::Unset(name) => unset(text, &before, name)?,
    };
    let after = Config::parse(&next);
    let (keymap, problems) = Keymap::from_config(&after);
    let (_, old_problems) = Keymap::from_config(&before);
    // 改完冒出新的问题，说明这一改把文件弄坏了
    if let Some(problem) = new_problem(&old_problems, &problems) {
        return Err(tr_fmt!(
            "改完配置文件会出问题（{problem}），所以没有写入",
            problem = problem
        ));
    }
    verify(&expect, &after, &keymap)?;
    Ok(next)
}

/// 把 `ops` 依次用在 `text` 上，返回改后的文本。任何一步出了问题（名字不对、值不合适、
/// 改完读不回来、文件里冒出新的问题）就整个不改。
pub fn apply(text: &str, ops: &[Op]) -> Result<String, String> {
    let mut text = text.to_string();
    for op in ops {
        text = apply_one(&text, op)?;
    }
    Ok(text)
}

/// 把 `ops` 写进 `path` 指的配置文件；文件还没有，就先照带说明的模板建出来再改。
/// 全有或全无；没有任何实际改动时不碰文件。返回文件是不是真的变了。
pub fn apply_to_file(path: &Path, ops: &[Op]) -> Result<bool, String> {
    let text = match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| tr_fmt!("{} 不是有效的 UTF-8 文本，没有改动它", path.display()))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => keymap::template(),
        Err(e) => return Err(tr_fmt!("读不了 {path}：{e}", path = path.display(), e = e)),
    };
    let next = apply(&text, ops)?;
    if next == text {
        return Ok(false);
    }
    write_atomically(path, &next)
        .map_err(|e| tr_fmt!("写不了 {path}：{e}", path = path.display(), e = e))?;
    Ok(true)
}

/// `pikna config get <名字>`：一个设置现在的值（开关、颜色、秒数、命令名、外部工具的某一项）。
pub fn get(cfg: &Config, name: &str) -> Result<String, String> {
    Ok(match parse_name(name)? {
        Target::Plain(setting) => show_value(&setting.current(cfg)),
        Target::Key(spec) => Keymap::from_config(cfg).0.command_of(&spec)?,
        Target::ToolField(slot, field) => field.of(tool_at(cfg, slot)?),
        Target::Tool(_) => {
            return Err(tr(
                "整个外部工具没有单一的值，请分别取 tool.N.name、tool.N.run、tool.N.key",
            )
            .to_string())
        }
    })
}

/// `pikna config list`：每个普通设置的现在值（和默认值不同的注明默认值），
/// 再列出用户在配置里写的按键与外部工具。
pub fn list(cfg: &Config) -> String {
    let mut out = String::new();
    for setting in Setting::ALL {
        let value = show_value(&setting.current(cfg));
        let default = show_value(&setting.default_value());
        let note = if value == default {
            String::new()
        } else {
            // 前面空一格：英文的 “(default x)” 要和上一句分开；中文里也无妨
            format!(" {}", tr_fmt!("（默认 {default}）", default = default))
        };
        out.push_str(&format!(
            "{:<20}{:<10}{}{note}\n",
            setting.name(),
            value,
            setting.about()
        ));
    }
    if !cfg.keys.is_empty() {
        out.push_str(tr(
            "\n你写的按键与鼠标动作（每个命令现在绑着什么见 pikna keys）：\n",
        ));
        for binding in &cfg.keys {
            let command = match binding.command.as_str() {
                "" => tr("\"\"（取消默认绑定）"),
                other => other,
            };
            out.push_str(&format!("keys.{:<20}{command}\n", binding.trigger));
        }
    }
    if !cfg.tools.is_empty() {
        out.push_str(tr("\n外部工具：\n"));
        for (i, tool) in cfg.tools.iter().enumerate() {
            let n = i + 1;
            out.push_str(&format!("tool.{n}.name  {}\n", tool.name));
            out.push_str(&format!("tool.{n}.run   {}\n", tool.run));
            if let Some(key) = &tool.key {
                out.push_str(&format!("tool.{n}.key   {key}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
