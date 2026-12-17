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

mod ops;

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use super::edit::{self, At, Place};
use super::toml::Value;
use super::{
    parse_color, split_at_line, write_atomically, Config, ToolSpec, CACHE_MB, CORNER_REACH,
    DEFAULT_BACKGROUND, DEFAULT_CACHE_MB, DEFAULT_CHANNEL_COLOR, DEFAULT_CORNER_REACH,
    DEFAULT_CORNER_ZOOM, DEFAULT_DIFF_GAIN, DEFAULT_EDIT_DOCK, DEFAULT_EDIT_STATUS,
    DEFAULT_FLASH_TIME, DEFAULT_FONT_SIZE, DEFAULT_GALLERY_NAMES, DEFAULT_GALLERY_SIZE,
    DEFAULT_NAVIGATOR, DEFAULT_NAVIGATOR_DELAY_MS, DEFAULT_ON_TOP, DEFAULT_PAN_STEP,
    DEFAULT_PASTE_PATH, DEFAULT_PRELOAD, DEFAULT_PRELOAD_MAX_MB, DEFAULT_RECENT_FILES,
    DEFAULT_RENAME_DIGITS, DEFAULT_RENAME_START, DEFAULT_SLIDESHOW_FULLSCREEN,
    DEFAULT_SLIDESHOW_INTERVAL, DEFAULT_SLIDESHOW_LOOP, DEFAULT_STRIP, DEFAULT_STRIP_SIZE,
    DEFAULT_THUMBS_DISK_MB, DEFAULT_THUMB_CACHE_MB, DEFAULT_TOOLBAR, DEFAULT_TOOLBAR_DELAY_MS,
    DEFAULT_UNDO_MB, DEFAULT_UNDO_STEPS, DEFAULT_WRAP, DEFAULT_ZOOM_STEP, DIFF_GAIN, FLASH_TIME,
    FONT_SIZE, GALLERY_SIZE, HIDE_DELAY_MS, MAX_TOOLS, PAN_STEP, PIN_OPACITY, PRELOAD_MAX_MB,
    RENAME_DIGITS, RENAME_START, SLIDESHOW_SECS, STRIP_SIZE, THUMBS_DISK_MB, THUMB_CACHE_MB,
    UNDO_MB, UNDO_STEPS, ZOOM_STEP,
};
use crate::i18n::{n_, tr, tr_fmt, Msg, Pref};
use crate::keymap::{self, Keymap};
use crate::ocr::{langs, Engine};
use crate::pick::Format as PickFormat;
use crate::platform::assoc::choice;
use crate::rename::batch::{self, ExtCase};
use crate::view::OpenZoom;

pub use ops::{apply_to_file, get, list, Op};
// 只有测试直接用到的（成品里别处走的是 `apply_to_file`）
#[cfg(test)]
pub use ops::apply;
#[cfg(test)]
use ops::new_problem;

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
    /// 界面主题：写法仍是文字，但候选项由运行时的主题目录决定（内置主题之外，
    /// 配置文件还能添自定义主题），所以不能列在固定的 [`Setting::choices`] 里。
    Theme,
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
    Theme,
    KeysPreset,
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
    ThumbDiskCache,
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
    pub const ALL: [Setting; 50] = [
        Setting::Language,
        Setting::Theme,
        Setting::KeysPreset,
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
        Setting::ThumbDiskCache,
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
            Setting::Theme => "ui.theme",
            Setting::KeysPreset => "keys.preset",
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
            Setting::ThumbDiskCache => "cache.thumbs_disk",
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
            | Setting::Theme
            | Setting::KeysPreset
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
            | Setting::ThumbCache
            | Setting::ThumbDiskCache => n_("浏览与缓存"),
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
            Setting::Theme => tr("界面主题"),
            Setting::KeysPreset => tr("键位预设"),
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
            Setting::ThumbDiskCache => tr("缩略图落盘缓存上限（MB）"),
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
            Setting::Language => tr("界面用哪种语言（auto 先按 PIKNA_LANG，没设或认不出再跟着系统；zh 中文；en 英文），改了马上生效"),
            Setting::Theme => tr("界面用哪套颜色（system 跟着系统，也可以写内置或自定义主题的名字），改了马上生效"),
            Setting::KeysPreset => tr("按键与鼠标的默认含义（vieas 或 general），改了马上生效；你自己写过的绑定不受影响"),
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
            Setting::ThumbDiskCache => {
                tr("缩略图落盘的上限，超过了删最久没用的；关上程序也还在，重开不用再解码（0～4096，0 是不落盘）")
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
            Setting::Background => Kind::Color,
            Setting::SlideshowInterval => Kind::Seconds,
            Setting::Language
            | Setting::KeysPreset
            | Setting::OpenZoom
            | Setting::PickFormat
            | Setting::RenameExt
            | Setting::OcrEngine => Kind::Choice,
            Setting::Theme => Kind::Theme,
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
            | Setting::ZoomStep
            | Setting::PanStep
            | Setting::PreloadMax
            | Setting::CacheSize
            | Setting::ThumbCache
            | Setting::ThumbDiskCache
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
            Setting::KeysPreset => crate::keymap::Preset::ALL
                .iter()
                .map(|preset| Choice {
                    key: preset.name(),
                    label: preset.label(),
                    about: preset.about(),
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
            Setting::ZoomStep => Some(ZOOM_STEP),
            Setting::PanStep => Some(PAN_STEP),
            Setting::PreloadMax => Some(PRELOAD_MAX_MB),
            Setting::CacheSize => Some(CACHE_MB),
            Setting::ThumbCache => Some(THUMB_CACHE_MB),
            Setting::ThumbDiskCache => Some(THUMBS_DISK_MB),
            Setting::RenameStart => Some(RENAME_START),
            Setting::RenameDigits => Some(RENAME_DIGITS),
            Setting::UndoSteps => Some(UNDO_STEPS),
            Setting::UndoMemory => Some(UNDO_MB),
            Setting::PinOpacity => Some(PIN_OPACITY),
            Setting::DiffGain => Some(DIFF_GAIN),
            Setting::Language
            | Setting::Theme
            | Setting::KeysPreset
            | Setting::SingleInstance
            | Setting::OnTop
            | Setting::CornerZoom
            | Setting::Toolbar
            | Setting::Navigator
            | Setting::Strip
            | Setting::GalleryNames
            | Setting::RecentFiles
            | Setting::Background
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
            Setting::Theme => Value::Str(cfg.theme.clone().unwrap_or_else(|| "system".to_string())),
            Setting::KeysPreset => Value::Str(
                cfg.keys_preset
                    .clone()
                    .unwrap_or_else(|| "vieas".to_string()),
            ),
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
            Setting::ThumbDiskCache => whole(cfg.thumbs_disk_mb, DEFAULT_THUMBS_DISK_MB),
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

    /// 把填写的文字读成值；主题这类候选项随配置变化的设置，用 `cfg` 里现在有效的
    /// 自定义主题来检查。其余设置与 [`Setting::parse`] 相同。
    pub fn parse_in_config(self, raw: &str, cfg: &Config) -> Result<Value, String> {
        if self != Setting::Theme {
            return self.parse(raw);
        }
        let raw = raw.trim();
        if cfg.themes.iter().any(|theme| theme.entry.id == raw) {
            return Ok(Value::Str(raw.to_string()));
        }
        let lower = raw.to_ascii_lowercase();
        if lower == "system" || crate::ui::theme::is_builtin_theme(&lower) {
            return Ok(Value::Str(lower));
        }
        Err(tr_fmt!(
            "“{raw}”不是界面主题，应写 {choices}",
            raw = raw,
            choices = cfg.theme_choice_list()
        ))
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
            Kind::Choice | Kind::Text | Kind::Theme => match self {
                Setting::Language => Pref::from_key(raw)
                    .map(|pref| Value::Str(pref.key().to_string()))
                    .ok_or_else(|| tr_fmt!("“{raw}”不是界面语言，应写 auto、zh 或 en", raw = raw)),
                Setting::Theme => {
                    let lower = raw.to_ascii_lowercase();
                    if lower == "system" || crate::ui::theme::is_builtin_theme(&lower) {
                        Ok(Value::Str(lower))
                    } else {
                        Err(tr_fmt!(
                            "“{raw}”不是界面主题，应写 {choices}",
                            raw = raw,
                            choices = crate::ui::theme::theme_choice_list()
                        ))
                    }
                }
                Setting::KeysPreset => crate::keymap::Preset::from_name(raw)
                    .map(|preset| Value::Str(preset.name().to_string()))
                    .ok_or_else(|| {
                        tr_fmt!("“{raw}”不是键位预设，应写 vieas 或 general", raw = raw)
                    }),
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
                | Setting::ZoomStep
                | Setting::PanStep
                | Setting::Wrap
                | Setting::Preload
                | Setting::PreloadMax
                | Setting::CacheSize
                | Setting::ThumbCache
                | Setting::ThumbDiskCache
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

#[cfg(test)]
mod tests;
