//! 应用状态与事件处理。
//!
//! 交互约定（沿用 Vieas 的手感）：
//! - 可以直接打开图像、文件夹与压缩包；压缩包里的图像和普通文件一样翻页、预读；
//! - 窗口随图像大小自动调整（超出工作区时才出现滚动）；
//! - 滚轮缩放，以光标下的图像点为锚点；中键在 100% / 适应屏幕之间切换；
//! - 左键拖动图像 = 移动窗口；右键拖动 = 滚动图像；右键单击 = 菜单；
//! - 左键双击 = 退出；菜单键（或 Shift+F10）弹出菜单；单按一下 Alt 也能弹，但默认不绑（见 [`crate::keymap`]）；
//! - 指针碰到窗口顶边时露出工具栏，离开后自动收起；
//! - 图比窗口大时，指针移到窗口右上角弹出导航小窗：左键拖动滚动图像，右键上下拖动缩放；
//! - 全屏时窗口固定为整块显示器，左键也能拖动图像，双击退出全屏；
//! - 交互期间用快速重采样，停手后补一次高质量重采样。
//!
//! 按键、鼠标与滚轮的动作都只是默认值：配置文件里可以逐条重新映射，还能挂接外部工具
//! （见 [`crate::keymap`]、[`crate::config`]）。
//!
//! 解码全在后台线程：翻页时先留着旧图，新图好了再换；相邻的图提前解码好放进缓存。
//! 窗口没有标题栏，文件信息、载入进度与错误都画在窗口里。

mod a11y;
mod actions;
mod animation;
mod browse;
mod channel;
mod chrome;
mod clicks;
mod clipboard;
mod content;
mod dates;
mod dialog;
mod draw;
mod edit_view;
mod editing;
mod files;
mod frame;
mod frames;
mod gallery;
mod handover;
mod help;
mod hints;
mod ime;
mod input;
mod modal;
mod navigator;
mod pages;
mod paste;
mod pick;
mod picture_file;
mod pin;
mod popup;
mod print;
mod recognize;
mod reference;
mod region;
mod reload;
mod resize;
mod revalidate;
mod save;
mod settings;
mod sheet;
mod sideby;
mod slideshow;
mod sorting;
mod strip;
mod thumbhub;
mod tools;
pub(crate) use crate::ui::popover as annotate_popup;
pub(crate) use tools::annotate::{PinAnnotate, PinOutcome};
pub(crate) use tools::{form_key, form_mods};
mod vector;
mod wallpaper;
mod welcome;
mod zoom;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pikna_raster::{Plane, Quality};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::ModifiersState;
#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;
#[cfg(all(unix, not(target_os = "macos")))]
use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use crate::cache::Cache;
use crate::compare::{self, Compare};
use crate::config::{
    Settings, DEFAULT_BACKGROUND, DEFAULT_CACHE_MB, DEFAULT_CHANNEL_COLOR, DEFAULT_CORNER_REACH,
    DEFAULT_CORNER_ZOOM, DEFAULT_DIFF_GAIN, DEFAULT_EDIT_DOCK, DEFAULT_EDIT_STATUS,
    DEFAULT_FLASH_TIME, DEFAULT_FONT_SIZE, DEFAULT_NAVIGATOR, DEFAULT_ON_TOP, DEFAULT_PAN_STEP,
    DEFAULT_PASTE_PATH, DEFAULT_PRELOAD, DEFAULT_PRELOAD_MAX_MB, DEFAULT_STRIP_SIZE,
    DEFAULT_THUMB_CACHE_MB, DEFAULT_WRAP,
};
use crate::edit::{EditOp, History};
use crate::folder::FileList;
use crate::i18n::{self, tr_fmt, Lang};
use crate::jobs::Jobs;
use crate::keymap::{Button, Keymap};
use crate::loader::Loader;
use crate::pick::Format as PickFormat;
use crate::picture::Picture;
use crate::platform;
use crate::rename::batch::Move as RenameMove;
use crate::source::{self, Source};
use crate::startup::Start;
use crate::touch::{self, TouchMouse};
use crate::ui::overlay::Tone;
use crate::ui::text::Text;
use crate::ui::theme::{SystemTheme, Theme, ThemeState};
use crate::ui::toolbar::Action;
use crate::view::{self, OpenZoom, View};

use self::chrome::Chrome;
use self::clicks::Clicks;
use self::dates::DateScan;
use self::dialog::Dialog;
use self::editing::{Modal, Pending};
use self::frame::Frame;
use self::gallery::{Gallery, Prefs as GalleryPrefs};
use self::help::HelpView;
use self::input::{AltTap, KeysDown};
use self::navigator::Navigator;
pub(crate) use self::paste::Picked;
use self::paste::Reading;
use self::popup::Popup;
use self::resize::CornerResize;
use self::sheet::SheetView;
use self::slideshow::Slideshow;
use self::strip::Strip;
use self::thumbhub::Hub;
use self::tools::tool_window::ToolWindow;
use self::tools::{Preview, SettingsWindow, Tool};
use self::vector::Tiles;

const HQ_DELAY: Duration = Duration::from_millis(140);
/// 动画落后于计划超过这个时间就放弃追赶，从当前时刻重新计时。
const CATCH_UP_LIMIT: Duration = Duration::from_millis(500);
const DRAG_THRESHOLD: f64 = 4.0;
const MIN_WIN: (f64, f64) = (160.0, 120.0);
const EMPTY_WIN: (f64, f64) = (640.0, 480.0);
/// 解码超过这个时间还没好，就告诉用户在载入。
const LOADING_HINT_DELAY: Duration = Duration::from_millis(250);
const INFO_TOAST: Duration = Duration::from_millis(2200);
const ZOOM_TOAST: Duration = Duration::from_millis(1100);
/// 操作做完了的提示停留多久。
const DONE_FLASH: Duration = Duration::from_millis(1600);
/// 失败的原因要读，留得久一点。
const FAILED_FLASH: Duration = Duration::from_millis(7000);
/// 需要读一段话的提示（配置文件的问题、打开了哪个文件）停留多久。
const PROBLEM_FLASH: Duration = Duration::from_secs(9);
/// 登记默认看图软件之后，系统设置页盖在窗口前面：用户在那边点完回来，该怎么点还得看得到。
const LAST_STEP_FLASH: Duration = Duration::from_secs(40);
/// 后台线程通过事件循环代理通知主线程。
#[derive(Debug)]
pub enum UserEvent {
    /// 有解码结果可取。
    Decoded,
    /// 有后台作业（保存、转换）做完了。
    JobDone,
    /// 有缩略图做好了（见 [`thumbhub`]）。
    Thumbs,
    /// Windows 的注册表 watch 或 Linux 上一次 xdg-desktop-portal 的明暗查询回来了。
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    SystemTheme(SystemTheme),
    /// 另一个 pikna 进程把文件交过来了（单实例，见 [`crate::instance`]）；
    /// `None` 是只要把窗口带到前面。后面是它命令行上的起始参数。
    Open(Option<PathBuf>, Start),
    /// 后台的检查更新跑完了，结果放在 `App::update_result` 里。
    UpdateChecked,
    /// 后台的列目录（打开文件、文件夹或压缩包）跑完了，结果放在 `App::open_result` 里。
    FileListed,
    /// 后台的同级扫描（跳文件夹）跑完了，结果放在 `App::hop_result` 里。
    FolderHopped,
    /// 后台的目录重枚举（刷新列表）跑完了，结果放在 `App::refresh_result` 里。
    ListRefreshed,
    /// 后台的缓存验活发现有文件变了，结果放在 `App::validation_results` 里。
    Validated,
    /// AccessKit 的请求：客户端要初始树、要来点按钮、或走了（#35）。
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    A11y(accesskit_winit::Event),
}

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
impl From<accesskit_winit::Event> for UserEvent {
    fn from(ev: accesskit_winit::Event) -> Self {
        UserEvent::A11y(ev)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    /// 文件名、序号、格式与缩放。
    Info,
    /// 只有缩放比例。
    Zoom,
}

#[derive(Clone, Copy)]
struct Toast {
    kind: ToastKind,
    until: Instant,
}

/// 信息条上的一条消息（保存进度与结果）：压过平时的文件信息，到期自动消失。
struct Flash {
    text: String,
    tone: Tone,
    /// 到期时刻；`None` 表示一直留到被新消息替换（例如“正在保存…”）。
    until: Option<Instant>,
}

/// 左键或右键按下之后的状态。这两个键既能“点”也能“拖”：按下时还分不出来，
/// 所以先等着，指针走出阈值就是拖（做什么由配置里的拖动角色定），
/// 没走出去就松开才算一次点击。
#[derive(Clone, Copy)]
enum Drag {
    Idle,
    /// 已按下，尚未超过拖动阈值。
    Pending {
        button: Button,
        start: (f64, f64),
    },
    /// 拖动中：滚动图像。
    Panning {
        button: Button,
        last: (f64, f64),
    },
    /// 拖动中：移动窗口。左键交给系统去拖（平滑，X11 与 Wayland 上也可用），不会进入这个状态；
    /// 系统的拖动只认左键，别的键就自己让窗口跟着指针走。
    Moving {
        button: Button,
        /// 按下时指针在窗口里的位置；窗口跟着挪，这个点始终该在指针下面。
        grab: (f64, f64),
    },
    /// 拖动中：拖出一个框，松开后放大到框里的区域（见 [`region`]）。
    Zooming {
        button: Button,
        /// 框的一角（按下的位置）与另一角（指针现在的位置），都在窗口之内。
        start: (f64, f64),
        now: (f64, f64),
    },
    /// 拖动中：画廊里框选（框的样子记在画廊身上，见 [`gallery`]）。
    Banding {
        button: Button,
    },
}

pub struct App {
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    /// 第一张图（或错误、占位）准备好之前窗口保持隐藏，免得先闪一下空窗口。
    visible: bool,
    list: FileList,
    loader: Loader,
    /// 保存、编辑这类耗时的事交给后台线程。
    jobs: Jobs,
    /// 当前图的撤销/重做历史与保存状态。
    history: History,
    /// 撤销删除的账：每一批是一次删除操作进了回收站的（原始路径，回收站位置）配对，
    /// 最新的在末尾。session 内有效，不持久化——回收站本身就是跨会话的后悔药。
    undo_deletions: Vec<Vec<(std::path::PathBuf, std::path::PathBuf)>>,
    /// 后台正在做的那一步编辑的开始时刻。
    edit_busy: Option<Instant>,
    /// 最近一次发出的编辑编号；只有编号对得上的结果才会被采用。
    edit_ticket: u64,
    /// “正在处理…”的提示是否已经出现过。
    busy_hinted: bool,
    /// 上一步还没做完时排着的后续编辑。
    edit_queue: VecDeque<EditOp>,
    /// 被“有未保存的修改”拦下的提问；开着时其他操作都不响应。
    modal: Option<Modal>,
    /// Interactive state and cached layout for the active modal dialog (#83).
    modal_ui: modal::State,
    /// 最近一次发出的打开（列目录）编号；只有编号对得上的结果才会被采用。
    open_ticket: u64,
    /// 后台列目录的结果：打开慢介质（网络盘）时界面不冻结的关键（Issue #63）。
    open_result: Arc<Mutex<Option<crate::app::content::OpenOutcome>>>,
    /// “正在打开…”常驻条的原文：结果回来时认得出来该不该收。
    opening_flash: Option<String>,
    /// 最近一次发出的文件夹跳转（同级扫描）编号；只有编号对得上的结果才会被采用。
    hop_ticket: u64,
    /// 后台同级扫描的结果：网络盘上跳文件夹不冻结界面的关键（Issue #71）。
    hop_result: Arc<Mutex<Option<crate::app::browse::HopOutcome>>>,
    /// “正在找…”常驻条的原文：结果回来时认得出来该不该收。
    hop_flash: Option<String>,
    /// 最近一次发出的目录重枚举（刷新列表）编号；只有编号对得上的结果才会被采用。
    refresh_ticket: u64,
    /// 后台目录重枚举的结果：网络盘上另存、回收站还原、重新载入不冻结界面的关键（Issue #71）。
    refresh_result: Arc<Mutex<Option<crate::app::dates::RefreshScan>>>,
    /// Verdicts of "the file changed" from background validation: the validating threads
    /// push (source, stamp the verdict is against) here, `finish_validated` collects them.
    validation_results: Arc<Mutex<Vec<(Source, crate::cache::Stamp)>>>,
    /// Sources with a validation in flight: never spawn twice for the same source (one stat
    /// on a network drive down is twenty-something seconds, duplicates buy nothing).
    validating: Arc<Mutex<std::collections::HashSet<Source>>>,
    /// 检查更新还在后台跑：再点同一个命令不另起一次。
    update_busy: bool,
    /// 检查更新的结果由后台线程放进这里，事件循环收到 `UpdateChecked` 来取。
    update_result: Arc<Mutex<Option<crate::update::Outcome>>>,
    /// 窗口内的右键菜单（Windows 上设了 `PIKNA_MENU=native` 时不用它）；开着时键盘与指针都归它。
    popup: Option<Popup>,
    /// 空窗口里的欢迎卡片：指针的悬停与按下、上次画出来的排布、缩好的图标。
    welcome: welcome::State,
    /// Toggleable bottom-left mode shortcut hint card (#84).
    hints: hints::State,
    /// Embedded tool form hover tooltip state (for edit-view / floating panels).
    embedded_tip: Option<(crate::ui::form::Rect, String)>,
    embedded_tip_at: Option<Instant>,
    embedded_tip_shown: bool,
    /// 这一次运行，欢迎卡片上要不要问键位预设：启动那一刻按状态文件定下来
    /// （`Some(false)` 才问），点上哪个按钮就翻成假。写着“问过了”不影响它——
    /// 那个标记管的是以后的每一次运行，见 `State::preset_prompted`。
    preset_question: bool,
    /// 开着的文件对话框；开着时窗口不响应指针与键盘（和原生的模态对话框一样）。
    dialog: Option<Dialog>,
    /// 最近一次弹出的对话框的编号；只有编号对得上的答案才会被采用。
    dialog_ids: u64,
    /// 打开着的编辑工具面板（缩放等）；开着时键盘与指针先给面板。
    tool: Option<Tool>,
    /// The owned system window used by picture-adjacent tool forms in normal viewing
    /// mode. The `Tool` state stays here in `App`; this is only its presentation shell.
    tool_win: Option<ToolWindow>,
    /// 打开着的设置窗口：它是自己的系统窗口，开着时主窗口照常使用。
    settings_win: Option<SettingsWindow>,
    /// Accessibility tree host (Issue #35): owns the AccessKit adapter once the window
    /// exists. Pure data on Linux (no platform adapters linked there), so this field
    /// is unconditional; the host itself is a no-op where it has nothing to talk to.
    a11y: Option<crate::a11y::Host<crate::a11y::Snapshot, crate::a11y::MainAct>>,
    /// 滤镜面板开着时，画面上按它预览的那一块（见 [`tools::Preview`]）。
    preview: Preview,
    /// 窗口现在用的光标（只有编辑工具会换）。
    cursor_icon: CursorIcon,
    /// 保存成功后要接着做的事（提问里选了“保存”）。
    after_save: Option<Pending>,
    cache: Cache,
    /// 缩略图的后台生成与内存缓存（缩略图条用，见 [`thumbhub`]）。
    thumbs: Hub,
    /// 窗口底部的缩略图条（见 [`strip`]）。
    strip: Strip,
    /// 画廊：整个窗口排成一面缩略图墙，开着时盖住画面（见 [`gallery`]）。
    gallery: Option<Gallery>,
    /// 并排对比：2～4 张整图各占一格同时看，开着时盖住画廊与画面（见 [`sideby`]）。
    sideby: Option<sideby::SidebyApp>,
    /// 画廊现在用的选项（缩略图大小、要不要写名字）：缩略图的大小可以在画廊里临时调（Ctrl+滚轮）。
    gallery_prefs: GalleryPrefs,
    /// 配置里画廊选项上一次的样子：只在配置里的值变了才去改 `gallery_prefs`，
    /// 临时调的大小不该被无关的设置改动冲掉（同条的开关，见 [`App::set_gallery_prefs`]）。
    gallery_config: GalleryPrefs,
    pic: Option<Arc<Picture>>,
    /// 屏幕上显示的图像（缓存淘汰时要留着它）。
    shown: Option<Source>,
    /// 当前动画帧；静态图像恒为 0。
    frame: usize,
    /// 当前列表项打不开：（标题，原因）。此时不显示图像。
    error: Option<(String, String)>,
    /// 正在等后台解码的图像。
    wanted: Option<Source>,
    waiting_since: Option<Instant>,
    /// “正在载入”的提示是否已经触发过。
    loading_shown: bool,
    view: View,
    /// 全屏中：窗口固定为整块显示器，缩放只改视图，不再调整窗口。
    fullscreen: bool,
    /// 幻灯片播放中。
    slideshow: Option<Slideshow>,
    /// 窗口置顶中。命令 `on-top` 的切换只在这次运行里有效；配置里的 `window.on_top` 一改，
    /// 就照它来（`on_top_config` 记着配置上次是什么，没改就不去动用户临时切换的结果）。
    on_top: bool,
    on_top_config: bool,
    /// 拖窗口的四个角能不能改缩放（`window.corner_zoom`）。
    corner_zoom: bool,
    /// 窗口的角往里多大一块算“在角上”（`window.corner_reach`，100% 缩放下的像素数）。
    corner_reach: f64,
    /// 图比窗口大时指针移到右上角弹不弹导航小窗（`ui.navigator`）；
    /// 工具栏的开关在 [`Chrome`] 里（`ui.toolbar`）。
    navigator_on: bool,
    /// 编辑视图里对着图调的参数面板钉在窗口右边一列（`edit.dock_panels`），关了就浮在画面上；
    /// 底部的状态栏要不要（`edit.status_bar`）。
    edit_dock: bool,
    edit_status: bool,
    /// 粘贴时剪贴板里的文字是已有文件的路径也打开它（`files.paste_path`）。
    paste_path: bool,
    /// 新打开一张图时怎么定缩放（`view.open_zoom`）。
    open_zoom: OpenZoom,
    /// 取色开着（见 [`pick`]）：指针下那一点的颜色显示在信息条里，点一下复制。
    picker: bool,
    /// 取色点一下复制哪种写法（`view.pick_format`）。
    pick_format: PickFormat,
    /// 正在只看一个颜色通道（见 [`channel`]）；`None` 是看彩色的原样。
    channel: Option<Plane>,
    /// 看通道时红、绿、蓝用各自的颜色画，而不是灰度（`view.channel_color`）。
    channel_tinted: bool,
    /// 正拖着窗口的角（见 [`resize`]）。
    resizing: Option<CornerResize>,
    /// 光标现在是角上的斜向箭头。
    corner_cursor: bool,
    /// 详细信息面板（`E` 键切换）；开着时跟着当前这张图更新。
    sheet: Option<SheetView>,
    /// 最近一块面板的编号（每块新面板加一）。
    sheet_serial: u64,
    /// 操作一览（`F1`）：列出现在生效的快捷键与鼠标操作；第一次启动时自己弹出一次。
    help: Option<HelpView>,
    /// 后台正在往剪贴板里放东西。
    copying: bool,
    /// 后台正在读剪贴板（Ctrl+V）。
    reading: Option<Reading>,
    /// 最近一次读剪贴板的编号；只有编号对得上的结果才会被采用。
    paste_ticket: u64,
    /// 后台正在把图交给系统去打印。
    printing: bool,
    /// 后台正在把动画的各帧写成文件（导出全部帧）。
    exporting_frames: bool,
    /// 后台正在把图交给贴图进程。
    pinning: bool,
    /// 后台正在把图设成桌面壁纸。
    wallpapering: bool,
    /// 视图还没被用户缩放或平移过：窗口大小变化（例如刚进入全屏）时可以放心重新居中。
    view_pristine: bool,
    /// 重新载入时记下的（文件，图的大小，视图）：重新解出来的图大小没变，就让视图保持原样，
    /// 不像刚打开那样重置缩放（见 [`reload`]）。
    keep_view: Option<(Source, (f64, f64), View)>,
    /// 自动隐藏的工具栏。
    chrome: Chrome,
    /// 编辑视图开着：工具栏换成编辑用的那一套，窗口里留出常驻的工具栏、状态栏与右边的参数面板
    /// （见 [`edit_view`]、[`frame`]）。
    edit_view: bool,
    /// 窗口现在的大小是按哪个框架（留的边、最小尺寸）排出来的：框架变了窗口就要重排（见 [`frame`]）。
    laid_frame: Frame,
    /// 眼前看的是这张图、另一幅（原图或参照图）、左右分屏，还是两幅的差异（见 [`crate::compare`]）。
    compare: Compare,
    /// 分屏时分界线在窗口宽度的几分之几。
    split: f32,
    /// 正拖着分屏的分界线。
    divider_drag: bool,
    /// 定着的对比参照（见 [`reference`]）；没有就只能和这张图改动之前的原图比。
    reference: Option<reference::Reference>,
    /// 载入对比参照的编号：每次定参照、取消、开始载入都加一，迟到的载入结果对不上就丢掉。
    reference_ticket: u64,
    /// 水印图片解码的编号：又挑了一张时，迟到的结果作废。
    watermark_image_ticket: u64,
    /// 差异看法的放大倍数（`view.diff_gain`）。
    diff_gain: u32,
    /// 图比窗口大时，右上角弹出的导航小窗。
    nav: Navigator,
    cursor: (f64, f64),
    inside: bool,
    mods: ModifiersState,
    drag: Drag,
    last_click: Option<(Instant, (f64, f64))>,
    /// 在工具面板上连着按了几下（文字框里双击选词、三击选整行）。
    panel_clicks: Clicks,
    /// 在画面上连着按了几下（识别文字时，双击选词、三击选整行）。
    canvas_clicks: Clicks,
    /// 面板的文字框里拖着选字、指针停在框外时，下一次把选区往外延伸的时刻。
    autoscroll_at: Option<Instant>,
    /// 画廊框选的自动滚动下一拍（见 [`gallery`] 里的 `tick_band_autoscroll`）。
    band_autoscroll_at: Option<Instant>,
    quality: Quality,
    hq_at: Option<Instant>,
    /// 矢量图放大之后补渲的清晰瓦片（见 [`vector`]）。
    tiles: Tiles,
    /// 动画下一帧的计划显示时刻；静态图像为 `None`，用户暂停了也是 `None`。
    anim_at: Option<Instant>,
    /// 用户把眼前的动画停住了（换一张图就清掉）。
    anim_paused: bool,
    /// 最近一次翻页的方向，预读先照顾这一侧。
    nav_dir: isize,
    text: Text,
    /// `text` 的字体表是按哪种界面语言排的（语言一变就得重排，见 `use_config`）。
    text_lang: Lang,
    scale: f64,
    toast: Option<Toast>,
    /// 保存进度与结果的提示。
    flash: Option<Flash>,
    /// 常驻信息条（`I` 键切换）。
    show_info: bool,
    /// 后台线程把结果送回事件循环（Linux 上是明暗查询；各平台都有检查更新）。
    proxy: EventLoopProxy<UserEvent>,
    /// Linux 上一次重新聚焦后的明暗查询还在路上。
    #[cfg(all(unix, not(target_os = "macos")))]
    system_theme_query: bool,
    /// 配置与状态（见 [`crate::config`]）。
    settings: Settings,
    /// 按键、鼠标与滚轮动作对应的命令，按配置生成。
    keymap: Keymap,
    /// 界面主题：目录、用户偏好、系统明暗与解析出来的颜色表。
    theme_state: ThemeState,
    /// 画布底色。
    bg: u32,
    /// 滚轮每格缩放乘的倍数（默认 1.1）。
    zoom_factor: f64,
    /// 界面正文的字号（100% 缩放下的像素数）。
    font_px: u32,
    /// 翻到头之后接着从另一头翻。
    wrap: bool,
    /// 提前解码相邻的图。
    preload: bool,
    /// 超过这么多字节的文件不预读（`browse.preload_max`；解出来动辄几百 MB）。
    preload_max: u64,
    /// 键盘平移一下看窗口的几分之几（`view.pan_step`，0.1 是十分之一）。
    pan_step: f64,
    /// 信息条上提示停留时间的倍数（`ui.flash_time`，1.0 是原样）。
    flash_scale: f64,
    /// 滚轮攒下还没触发动作的格数（触摸板的零碎滚动先攒够一格）。
    wheel_acc: f64,
    /// 单按一下 Alt 的判定（见 [`AltTap`]）。
    alt_tap: AltTap,
    /// 哪些键是在本窗口里按下的（见 [`KeysDown`]）。
    keys_down: KeysDown,
    /// 触屏上哪根手指在当鼠标（见 [`touch`]）。
    touch: TouchMouse,
    /// 别的进程交来的文件，等对话框关掉再打开（见 [`App::run_queued_open`]）。
    queued_open: Option<PathBuf>,
    /// 随 `queued_open` 一起交来的起始参数，文件打开时照办。
    queued_start: Start,
    /// 文件列表面板选定、等这一轮事件处理完再转过去的那一项（见 [`App::goto_file`]）。
    queued_goto: Option<usize>,
    /// 命令面板选定、等这一轮事件处理完再执行的命令（见 [App::run]）。
    queued_run: Option<Action>,
    /// 上一批批量改名做了哪些（旧路径与新路径），批量重命名面板上的“撤销”按钮用它改回去；
    /// 只记最近一批，也只在这次运行里记着（见 [`App::batch_rename_to`]）。
    rename_undo: Option<Vec<RenameMove>>,
    /// 命令行上的起始参数，窗口一建好就照办（见 [`App::apply_start`]）。
    start: Start,
    /// `--gallery` 来的时候第一张图还在载入：等它显示出来（或打不开）再开画廊，
    /// 免得它一到，窗口就缩成它的大小、把撑大了的画廊压回去（见 [`App::open_gallery_when_ready`]）。
    gallery_when_ready: bool,
    /// 这个窗口是别的窗口开出来的（`--new-window`）：第一次摆放时往右下错开一点，免得盖得严严实实。
    cascade: bool,
    /// 刚跳到的文件夹（或压缩包）的名字，以及是不是绕了一圈回来的：它的第一张图一显示出来，
    /// 就在信息条里说一声到了哪里（见 [`App::announce_arrival`]）。
    arrival: Option<(String, bool)>,
    /// 按拍摄日期排序时，后台读各文件拍摄日期的进展（见 [`App::scan_dates`]）。
    dates: DateScan,
    /// 窗口的输入法现在开着没有、候选框放在哪（见 [`ime::Plan`]）。
    ime: ime::Plan,
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// 文件、文件夹或压缩包整个打不开时错误面板的标题。
fn open_failed_title(path: &Path) -> String {
    tr_fmt!("无法打开 {}", source::file_name(path))
}

impl App {
    pub fn new(
        path: Option<PathBuf>,
        start: Start,
        proxy: EventLoopProxy<UserEvent>,
        settings: Settings,
    ) -> Self {
        let jobs_proxy = proxy.clone();
        let thumbs_proxy = proxy.clone();
        let app_proxy = proxy.clone();
        #[cfg(windows)]
        let theme_proxy = proxy.clone();
        let loader = Loader::new(move || {
            let _ = proxy.send_event(UserEvent::Decoded);
        });
        let jobs = Jobs::new(move || {
            let _ = jobs_proxy.send_event(UserEvent::JobDone);
        });
        // 落盘缓存的位置按环境解析（PIKNA_CACHE_DIR、独立环境、便携、平台默认）；
        // 找不到合适的位置就是 None——不落盘不是错误，内存层照旧
        let thumbs_disk = crate::thumbs::disk::locate().map(|dir| {
            crate::thumbs::disk::Disk::new(dir.join("thumbs"), settings.config.thumbs_disk_bytes())
        });
        let thumbs = Hub::new(
            move || {
                let _ = thumbs_proxy.send_event(UserEvent::Thumbs);
            },
            (DEFAULT_THUMB_CACHE_MB as usize) << 20,
            thumbs_disk,
        );
        let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
        // 看着像单个图像文件的：先发出解码请求，列目录与建窗口都跟它并行进行。
        // 像不像只看名字（是压缩包名的除外）——不能用 is_dir 问磁盘：够不着的网络盘上
        // 那一个探测就是二十几秒 SMB 超时，在这里做就是双击后程序像死了一样（Issue #71）。
        // 文件夹会被误发一次解码：打不开，悄悄进缓存，列表落定后真正的那张照样来，无害。
        let early = path
            .as_deref()
            .filter(|p| !crate::archive::is_archive(p))
            .map(Source::file);
        if let Some(src) = &early {
            loader.request(src);
        }
        // 列目录在后台线程做（`open_listed`），结果由 `finish_open_listed` 在事件循环里收下：
        // 本地固态盘上这一切都是亚毫秒，但够不着的网络盘一个探测就是二十几秒，
        // 在界面线程做就是窗口迟迟不出现（Issue #71）。打得开时记进“最近打开”也在那边。
        // 在那之前列表先空着，错误也还没有——窗口先藏着，超过宽限期就由载入提示的机制
        // 把说着“正在打开…”的占位窗口亮出来。
        let list = FileList::default();
        let error = None;
        let wanted = None;
        let show_info = settings.state.info;
        let preset_question = settings.state.preset_prompted == Some(false);
        #[cfg(windows)]
        let theme_state = {
            let mut state = ThemeState::new(
                settings.config.theme_catalog(),
                settings.config.theme.as_deref(),
                SystemTheme::Unknown,
            );
            // winit 在 Windows 上问的 uxtheme 缓存不会随系统切换刷新（本机实测：窗口保持启动时的明暗）。
            // 这里直接读 AppsUseLightTheme，并让一个线程靠注册表通知跟着它走；第一帧与之后的切换都不靠那份缓存。
            state.set_system(platform::theme::query_windows_color_scheme());
            std::thread::spawn(move || {
                platform::theme::watch_windows_color_scheme(move |system| {
                    let _ = theme_proxy.send_event(UserEvent::SystemTheme(system));
                });
            });
            state
        };
        #[cfg(not(windows))]
        let theme_state = ThemeState::new(
            settings.config.theme_catalog(),
            settings.config.theme.as_deref(),
            SystemTheme::Unknown,
        );
        let mut app = Self {
            window: None,
            surface: None,
            visible: false,
            list,
            loader,
            jobs,
            history: History::default(),
            undo_deletions: Vec::new(),
            edit_busy: None,
            edit_ticket: 0,
            tool: None,
            tool_win: None,
            settings_win: None,
            a11y: None,
            preview: Preview::default(),
            cursor_icon: CursorIcon::Default,
            busy_hinted: false,
            edit_queue: VecDeque::new(),
            modal: None,
            modal_ui: modal::State::default(),
            open_ticket: 0,
            open_result: Arc::new(Mutex::new(None)),
            opening_flash: None,
            hop_ticket: 0,
            hop_result: Arc::new(Mutex::new(None)),
            refresh_ticket: 0,
            refresh_result: Arc::new(Mutex::new(None)),
            validation_results: Arc::new(Mutex::new(Vec::new())),
            validating: Arc::new(Mutex::new(std::collections::HashSet::new())),
            hop_flash: None,
            update_busy: false,
            update_result: Arc::new(Mutex::new(None)),
            popup: None,
            welcome: welcome::State::default(),
            hints: hints::State::default(),
            embedded_tip: None,
            embedded_tip_at: None,
            embedded_tip_shown: false,
            preset_question,
            dialog: None,
            dialog_ids: 0,
            after_save: None,
            cache: Cache::new((DEFAULT_CACHE_MB as usize) << 20),
            thumbs,
            strip: Strip::new(DEFAULT_STRIP_SIZE),
            gallery: None,
            sideby: None,
            gallery_prefs: GalleryPrefs::default(),
            gallery_config: GalleryPrefs::default(),
            pic: None,
            shown: None,
            frame: 0,
            error,
            waiting_since: wanted.is_some().then(Instant::now),
            wanted,
            loading_shown: false,
            view: View {
                zoom: 1.0,
                ox: 0.0,
                oy: 0.0,
            },
            fullscreen: false,
            slideshow: None,
            on_top: DEFAULT_ON_TOP,
            on_top_config: DEFAULT_ON_TOP,
            corner_zoom: DEFAULT_CORNER_ZOOM,
            corner_reach: f64::from(DEFAULT_CORNER_REACH),
            navigator_on: DEFAULT_NAVIGATOR,
            edit_dock: DEFAULT_EDIT_DOCK,
            edit_status: DEFAULT_EDIT_STATUS,
            paste_path: DEFAULT_PASTE_PATH,
            open_zoom: OpenZoom::default(),
            picker: false,
            pick_format: PickFormat::default(),
            channel: None,
            channel_tinted: DEFAULT_CHANNEL_COLOR,
            resizing: None,
            corner_cursor: false,
            sheet: None,
            sheet_serial: 0,
            help: None,
            copying: false,
            reading: None,
            paste_ticket: 0,
            printing: false,
            exporting_frames: false,
            pinning: false,
            wallpapering: false,
            view_pristine: true,
            keep_view: None,
            chrome: Chrome::default(),
            edit_view: false,
            laid_frame: Frame::default(),
            compare: Compare::default(),
            split: compare::DEFAULT_SPLIT,
            divider_drag: false,
            reference: None,
            reference_ticket: 0,
            watermark_image_ticket: 0,
            diff_gain: DEFAULT_DIFF_GAIN,
            nav: Navigator::default(),
            cursor: (0.0, 0.0),
            inside: false,
            mods: ModifiersState::empty(),
            drag: Drag::Idle,
            last_click: None,
            panel_clicks: Clicks::default(),
            canvas_clicks: Clicks::default(),
            autoscroll_at: None,
            band_autoscroll_at: None,
            quality: Quality::Good,
            hq_at: None,
            tiles: Tiles::default(),
            anim_at: None,
            anim_paused: false,
            nav_dir: 1,
            text: Text::new(),
            text_lang: i18n::lang(),
            scale: 1.0,
            toast: None,
            flash: None,
            show_info,
            proxy: app_proxy,
            #[cfg(all(unix, not(target_os = "macos")))]
            system_theme_query: false,
            settings,
            keymap: Keymap::defaults(),
            theme_state,
            bg: DEFAULT_BACKGROUND,
            zoom_factor: view::ZOOM_FACTOR,
            font_px: DEFAULT_FONT_SIZE,
            wrap: DEFAULT_WRAP,
            preload: DEFAULT_PRELOAD,
            preload_max: u64::from(DEFAULT_PRELOAD_MAX_MB) << 20,
            pan_step: f64::from(DEFAULT_PAN_STEP) / 100.0,
            flash_scale: f64::from(DEFAULT_FLASH_TIME) / 100.0,
            wheel_acc: 0.0,
            alt_tap: AltTap::default(),
            keys_down: KeysDown::default(),
            touch: TouchMouse::default(),
            queued_open: None,
            queued_start: Start::default(),
            queued_goto: None,
            queued_run: None,
            rename_undo: None,
            cascade: start.new_window,
            arrival: None,
            dates: DateScan::default(),
            start,
            gallery_when_ready: false,
            ime: ime::Plan::default(),
        };
        app.apply_config(false);
        // 命令行点名的路径：列目录到后台线程去做，界面先亮“正在打开…”。
        // 打得开时记进“最近打开”在 finish_open_listed 里（那边才知道打没打得开）
        if let Some(p) = &path {
            app.open_listed(p, None);
        }
        app.welcome();
        // 按拍摄日期排的话，没读的日期在列表落定后去读（finish_open_listed 里的 scan_dates）；
        // 这里没有列表可扫——列目录在后台，构造结束时列表一定是空的
        app
    }

    fn em(&self) -> u32 {
        (f64::from(self.font_px) * self.scale).round().max(10.0) as u32
    }

    /// 这一帧界面用的颜色表。
    pub(super) fn theme(&self) -> &Theme {
        self.theme_state.theme()
    }

    /// 系统明暗变了：跟随系统时立即换表，固定主题时只记住，不动画面。
    fn apply_system_theme(&mut self, system: SystemTheme) {
        if self.theme_state.set_system(system) {
            self.sync_settings_window_theme();
            self.sync_tool_window_theme();
            self.request_redraw();
            self.settings_redraw_later();
        }
    }

    /// 回到窗口时重新看一次系统明暗。Windows 与 macOS 靠 ThemeChanged 实时送来，这里不用做。
    fn query_system_theme_on_focus(&mut self) {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if !self.theme_state.follows_system() || self.system_theme_query {
                return;
            }
            self.system_theme_query = true;
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let theme = platform::theme::query_portal_color_scheme();
                let _ = proxy.send_event(UserEvent::SystemTheme(theme));
            });
        }
    }
}

#[cfg(target_os = "macos")]
fn system_theme_of(theme: winit::window::Theme) -> SystemTheme {
    match theme {
        winit::window::Theme::Dark => SystemTheme::Dark,
        winit::window::Theme::Light => SystemTheme::Light,
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Linux：跟随系统时先同步问一次 portal（300 毫秒上限），免得窗口第一次露面就是错的明暗；
        // 固定主题根本不问。之后的重新聚焦在后台问（见 `query_system_theme_on_focus`）。
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.theme_state.follows_system() {
            let system = platform::theme::query_portal_color_scheme();
            self.theme_state.set_system(system);
        }
        let wa = platform::new_window_area(el.primary_monitor());
        let ((w, h), (x, y)) = self.layout_for_picture(wa);
        let icons = platform::appicon::load();
        let attrs = Window::default_attributes()
            .with_title(self.title())
            .with_decorations(false)
            .with_visible(false)
            .with_window_icon(icons.window)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_position(PhysicalPosition::new(x, y));
        #[cfg(windows)]
        let attrs = attrs
            .with_undecorated_shadow(true)
            .with_taskbar_icon(icons.taskbar);
        // 窗口类名（X11）与 app_id（Wayland）都叫 pikna，与桌面入口文件对得上：
        // 桌面环境才能把这个窗口、图标与“打开方式”里的菜单项认成同一个程序
        #[cfg(all(unix, not(target_os = "macos")))]
        let attrs = WindowAttributesExtWayland::with_name(
            WindowAttributesExtX11::with_name(attrs, "pikna", "pikna"),
            "pikna",
            "pikna",
        );
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("{}", tr_fmt!("pikna: 无法创建窗口: {e}", e = e));
                el.exit();
                return;
            }
        };
        crate::platform::colorspace::mark_srgb(&window);
        // Windows 与 macOS：窗口还藏着，先把 winit 报告的当前明暗吃进来，第一帧就不会画错主题。
        #[cfg(target_os = "macos")]
        if let Some(theme) = window.theme() {
            self.theme_state.set_system(system_theme_of(theme));
        }
        let ctx = match softbuffer::Context::new(window.clone()) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("{}", tr_fmt!("pikna: 无法创建绘制上下文: {e}", e = e));
                el.exit();
                return;
            }
        };
        let surface = match softbuffer::Surface::new(&ctx, window.clone()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{}", tr_fmt!("pikna: 无法创建绘制表面: {e}", e = e));
                el.exit();
                return;
            }
        };
        self.scale = window.scale_factor();
        // 配置里写了总在最前：窗口一建好就是（窗口还没有的时候 use_config 只能先记下来）
        if self.on_top {
            window.set_window_level(WindowLevel::AlwaysOnTop);
        }
        // AccessKit must be attached before the window is first shown; the window
        // starts invisible and `reveal`/`finish_present` show it later, so this is the
        // last moment. On Linux the host is a no-op stand-in (see crate::a11y).
        let a11y_host =
            crate::a11y::Host::new(el, &window, self.proxy.clone(), crate::a11y::build_main);
        self.a11y = Some(a11y_host);
        self.window = Some(window);
        self.surface = Some(surface);
        self.quality = Quality::Good;
        // 窗口建好之前后台可能已经解完了
        self.drain_loader();
        // 命令行上要求一开始就全屏、放幻灯片或进编辑视图。
        // 启动的打开还在路上就先不办（快照留在 self.start 里）：这会儿列表是空的，
        // 放幻灯片这类要看列表的照办会落空——打开落定后由 finish_open_listed 照办。
        if self.opening_flash.is_none() {
            let start = std::mem::take(&mut self.start);
            self.apply_start(start);
        }
        if self.wanted.is_none() && self.pic.is_none() {
            if self.error.is_some() {
                // 命令行给的文件夹或压缩包打不开：直接把原因亮出来
                self.relayout();
                self.finish_present();
            } else if self.opening_flash.is_none() {
                self.show_empty();
            }
            // 打开还在路上：窗口先藏着——结果先到就直接亮内容；过了宽限期还没到，
            // 载入提示的机制（on_loading_slow）会把说着“正在打开…”的占位窗口亮出来
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Decoded => self.drain_loader(),
            UserEvent::JobDone => self.drain_jobs(el),
            UserEvent::Thumbs => self.drain_thumbs(),
            #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
            UserEvent::SystemTheme(theme) => {
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    self.system_theme_query = false;
                }
                self.apply_system_theme(theme);
            }
            UserEvent::Open(file, start) => self.on_handover(el, file, start),
            UserEvent::UpdateChecked => self.finish_update_check(),
            UserEvent::FileListed => self.finish_open_listed(),
            UserEvent::FolderHopped => self.finish_hop_folder(el),
            UserEvent::ListRefreshed => self.finish_refresh_scan(),
            UserEvent::Validated => self.finish_validated(),
            #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
            UserEvent::A11y(ev) => self.on_a11y_event(el, ev),
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // 设置窗口是自己的窗口，事件不进主窗口的处理
        if self.is_settings_window(id) {
            self.settings_window_event(event);
            return;
        }
        if self.is_tool_window(id) {
            self.tool_window_event(event);
            return;
        }
        if self.is_sub_tool_window(id) {
            self.sub_tool_window_event(event);
            return;
        }
        if self.is_tip_window(id) {
            self.tip_window_event(event);
            return;
        }
        if self.is_popup_window(id) {
            self.popup_window_event(event);
            return;
        }
        // The accessibility adapter watches focus and visibility; it must see every
        // event before the app reacts to it.
        if let Some(host) = &mut self.a11y {
            if let Some(win) = self.window.as_deref() {
                host.process_event(win, &event);
            }
        }
        match event {
            WindowEvent::CloseRequested => {
                self.close_popup();
                // 开着的对话框是替这个窗口弹的，窗口要关了它就没有意义：先叫停
                self.cancel_dialog();
                self.attempt(el, Pending::Exit)
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(_) => {
                // 菜单是按旧的窗口大小摆的，窗口变了就收起来
                self.close_popup();
                self.on_resized();
                self.sync_tool_strip_anchor();
            }
            WindowEvent::Moved(_) => {
                self.sync_tool_strip_anchor();
            }
            // 切到别的窗口去了：菜单留在这里没人能操作，收起来；
            // 切走时 Alt 往往还按着（Alt+Tab），松开不会再发给本窗口，这次也不算“单按”
            WindowEvent::Focused(false) => {
                self.close_popup();
                self.welcome.forget_pointer();
                self.hints.forget_pointer();
                self.modal_ui.forget_pointer();
                self.clear_embedded_tip();
                self.alt_tap.interrupted();
                self.keys_down.reset();
                self.mods = ModifiersState::empty();
                // 拖着角、拖着框时被抢走了焦点：拖动到此为止（松开的消息收不到了）
                self.finish_corner_resize();
                self.cancel_band();
                if self.tool.as_ref().is_some_and(tools::Tool::canvas_dragging) {
                    self.tool_released();
                }
            }
            // 回来了：用户可能刚在编辑器里改完配置文件；
            // 此刻按着的键是在别处按下的（截图软件里的 Enter 刚关掉它的画面），不算本窗口的操作
            WindowEvent::Focused(true) => {
                self.keys_down.reset();
                self.reload_config_if_changed();
                self.query_system_theme_on_focus();
                self.strip_refocused();
            }
            #[cfg(target_os = "macos")]
            WindowEvent::ThemeChanged(theme) => self.apply_system_theme(system_theme_of(theme)),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor;
                self.request_redraw();
            }
            WindowEvent::CursorEntered { .. } => {
                self.inside = true;
                self.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                self.inside = false;
                self.welcome.forget_pointer();
                self.hints.forget_pointer();
                self.modal_ui.forget_pointer();
                self.clear_embedded_tip();
                self.corner_left();
                self.chrome.on_leave(Instant::now());
                self.nav.on_leave(Instant::now());
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.on_cursor_moved((position.x, position.y))
            }
            WindowEvent::MouseInput { state, button, .. } => self.on_mouse(el, state, button),
            WindowEvent::MouseWheel { delta, .. } => self.on_wheel(el, delta),
            // 触屏：窗口库只给 Touch，不会再合成鼠标事件（Issue #36）。
            // 第一根手指当鼠标用：翻成鼠标事件，再走上面原来的路
            WindowEvent::Touch(contact) => {
                for event in touch::as_mouse(&contact, &mut self.touch) {
                    self.window_event(el, id, event);
                }
            }
            WindowEvent::PinchGesture { delta, .. } => self.on_pinch(delta),
            WindowEvent::DoubleTapGesture { .. } => self.on_smart_zoom(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::Ime(event) => self.on_ime(event),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => self.on_key_event(el, &event, is_synthetic),
            WindowEvent::DroppedFile(path) => {
                // 对话框开着时窗口是“模态”的：拖进来的文件先不理
                if !self.dialog_open() {
                    self.close_popup();
                    self.attempt(el, Pending::Open(path));
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.run_queued_open(el);
        if let Some(index) = self.queued_goto.take() {
            self.goto_file(el, index);
        }
        if let Some(action) = self.queued_run.take() {
            self.run(el, action);
        }
        // Tool panels leave/enter their independent shell only here, after open, close
        // and edit-view transitions have settled. The shell is an implementation detail
        // of presentation; opening a tool must never rearrange the image window.
        self.ensure_tool_window(el);
        self.sync_tool_sub_window(el);
        let now = Instant::now();
        if self.anim_at.is_some_and(|t| now >= t) {
            self.advance_frame(now);
        }
        if self.hq_at.is_some_and(|t| now >= t) {
            self.hq_at = None;
            self.quality = Quality::Good;
            self.redraw();
        }
        if self.tile_due().is_some_and(|t| now >= t) {
            self.on_tile_due();
        }
        if self.corner_resize_due().is_some_and(|t| now >= t) {
            self.finish_corner_resize();
        }
        if self.toast.is_some_and(|t| now >= t.until) {
            self.toast = None;
            self.request_redraw();
        }
        if self.flash_until().is_some_and(|t| now >= t) {
            self.flash = None;
            self.request_redraw();
        }
        if self.chrome.tick(now) {
            self.request_redraw();
        }
        if self.embedded_tip_at.is_some_and(|t| now >= t) {
            self.embedded_tip_at = None;
            if self.embedded_tip.is_some() {
                self.embedded_tip_shown = true;
                self.request_redraw();
            }
        }
        self.sync_tool_window_tooltip(el, now);
        self.sync_tool_window_popup(el);
        if self.nav.tick(now) {
            self.request_redraw();
        }
        if self.loading_due().is_some_and(|t| now >= t) {
            self.on_loading_slow();
        }
        if self.busy_due().is_some_and(|t| now >= t) {
            self.on_busy_slow();
        }
        if self.reading_due().is_some_and(|t| now >= t) {
            self.on_reading_slow();
        }
        if self.slideshow_due().is_some_and(|t| now >= t) {
            self.on_slideshow_due(now);
        }
        self.tick_autoscroll(now);
        self.tick_settings_autoscroll(now);
        self.tick_tool_window_autoscroll(now);
        self.tick_band_autoscroll(now);
        // 动画、停手后的高质量重绘、矢量图补渲清晰的一块、提示条到期、载入提示、幻灯片翻页、
        // 文字框拖选的延伸、工具栏收起共用一个唤醒点
        let next = [
            self.hq_at,
            self.tile_due(),
            self.corner_resize_due(),
            self.anim_at,
            self.toast.map(|t| t.until),
            self.flash_until(),
            self.loading_due(),
            self.busy_due(),
            self.reading_due(),
            self.slideshow_due(),
            self.autoscroll_at,
            self.band_autoscroll_at,
            self.settings_autoscroll_at(),
            self.tool_window_autoscroll_at(),
            self.tool_window_tip_at(),
            self.embedded_tip_at,
            self.chrome.wake_at(),
            self.nav.wake_at(),
        ]
        .into_iter()
        .flatten()
        .min();
        el.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}
