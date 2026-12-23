//! 贴图进程：从标准输入读进要贴的图，每张开一个窗口，直到最后一张被关掉。
//!
//! 窗口里只有那张图：窗口大小就是“图 × 倍率”，没有标题栏、没有菜单，鼠标与按键直接作用在图上
//! （怎么用见 `docs/usage.md` 的“贴图”一节）。所有窗口在同一个事件循环里，进程里的贴图都关了就退出。

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pikna_raster::{Bitmap, Placement, Pyramid, Quality};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::error::EventLoopError;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, OwnedDisplayHandle};
use winit::keyboard::ModifiersState;
#[cfg(target_os = "macos")]
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
#[cfg(all(unix, not(target_os = "macos")))]
use winit::platform::wayland::WindowAttributesExtWayland;
#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;
#[cfg(all(unix, not(target_os = "macos")))]
use winit::platform::x11::{WindowAttributesExtX11, WindowType};
use winit::window::{Icon, Window, WindowAttributes, WindowId, WindowLevel};

use super::geom;
use super::keys::{self, Cmd};
use super::launch::{HOST, READY};
use super::mark::{Marking, Stroke, TextSession, Tool};
use super::{wire, Options, Pin};
use crate::encode::{self, Format};
use crate::guard;
use crate::i18n::{tr, tr_fmt};
use crate::platform::{self, clipboard, opacity, popup, Answer, FileFilter, Request};
use crate::touch::{self, TouchMouse};
use crate::ui::text::Text;
use crate::view::{self, Rect, ZOOM_FACTOR};

/// 画面之外（取整留下的缝）露出来的底色。
const BACKDROP: u32 = 0xFF20_2020;
/// 边框的颜色：窗口有键盘焦点时亮一点。
const BORDER_FOCUSED: u32 = 0xFF3B_82F6;
const BORDER_IDLE: u32 = 0xFF9A_A0A6;
/// 标注模式的边框颜色：贴图没有标题栏，模态全靠边框与光标指示。
const BORDER_MARK: u32 = 0xFFE5_3935;
/// 指针按下之后走出这么多像素才算拖动（之前松手是一次点击）。
const DRAG_SLOP: f64 = 4.0;
/// 两次点击的位置相差不超过这么多像素才算双击。
const DOUBLE_CLICK_SLOP: f64 = 4.0;
/// 触摸板按像素给的滚动量，多少算滚轮的一格。
const PIXELS_PER_NOTCH: f64 = 40.0;
/// 窗口一边最长这么多像素（Windows 默认的最大尺寸是屏幕那么大，贴得比屏幕大的图要放开）。
#[cfg(windows)]
const WINDOW_LIMIT: u32 = 16_384;

/// 本进程是不是被拉起来贴图的：是就贴到最后一张关掉，返回退出码；不是返回 `None`，照常往下走。
pub fn serve(args: &[OsString]) -> Option<i32> {
    if args.first().map(OsString::as_os_str) != Some(OsStr::new(HOST)) {
        return None;
    }
    Some(run())
}

fn run() -> i32 {
    let (pins, options) = match wire::read(&mut io::stdin().lock()) {
        Ok(got) => got,
        Err(why) => {
            say(&why);
            return 1;
        }
    };
    // 缺窗口系统的库时 build 是 panic 而不是返回错误：兜住，把原因说出来
    let event_loop = match guard::run(tr("连接窗口系统"), build_loop) {
        Ok(Ok(event_loop)) => event_loop,
        Ok(Err(e)) => {
            say(&tr_fmt!("无法创建事件循环：{e}", e = e));
            return 1;
        }
        Err(why) => {
            say(&tr_fmt!("无法连接窗口系统：{why}", why = why));
            return 1;
        }
    };
    let proxy = event_loop.create_proxy();
    let mut host = Host::new(pins, options, proxy);
    match guard::run(tr("运行"), || event_loop.run_app(&mut host)) {
        Ok(Ok(())) => i32::from(host.failure.is_some()),
        Ok(Err(e)) => {
            say(&e.to_string());
            1
        }
        Err(why) => {
            say(&why);
            101
        }
    }
}

/// Events delivered through the event loop proxy. Only the accessibility
/// adapter's for now (Issue #35): the variant exists exactly where the
/// adapters are linked, so on Linux this enum carries nothing — the loop type
/// is uniform everywhere, which keeps `build_loop` free of configuration
/// branches beyond the platform ones it already has.
#[derive(Debug)]
pub enum PinEvent {
    /// AccessKit's request: a client wants the initial tree, or went away
    /// (pins advertise no actions, so action requests cannot arrive).
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    A11y(accesskit_winit::Event),
}

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
impl From<accesskit_winit::Event> for PinEvent {
    fn from(ev: accesskit_winit::Event) -> Self {
        PinEvent::A11y(ev)
    }
}

/// macOS 上贴图进程不要 Dock 图标，也不抢菜单栏。
#[cfg(target_os = "macos")]
fn build_loop() -> Result<EventLoop<PinEvent>, EventLoopError> {
    EventLoop::<PinEvent>::with_user_event()
        .with_activation_policy(ActivationPolicy::Accessory)
        .build()
}

#[cfg(not(target_os = "macos"))]
fn build_loop() -> Result<EventLoop<PinEvent>, EventLoopError> {
    EventLoop::with_user_event().build()
}

/// 说一句话给拉起本进程的人看（它读着我们的错误输出）。人走了、管道关了也无妨。
fn say(text: &str) {
    let _ = writeln!(io::stderr(), "pikna: {text}");
}

/// 告诉拉起本进程的人：图收到了，窗口都出来了。
fn announce_ready() {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{READY}");
    let _ = out.flush();
}

struct Host {
    /// 还没开窗口的图（事件循环准备好之前先放在这里）。
    waiting: Vec<Pin>,
    options: Options,
    started: bool,
    pins: HashMap<WindowId, Shown>,
    /// 一个窗口也没开成时的原因。
    failure: Option<String>,
    /// 事件循环代理：无障碍适配器要靠它把客户端的请求送回循环（#35）。
    proxy: winit::event_loop::EventLoopProxy<PinEvent>,
}

impl Host {
    fn new(
        pins: Vec<Pin>,
        options: Options,
        proxy: winit::event_loop::EventLoopProxy<PinEvent>,
    ) -> Self {
        Self {
            waiting: pins,
            options,
            started: false,
            pins: HashMap::new(),
            failure: None,
            proxy,
        }
    }

    fn fail(&mut self, el: &ActiveEventLoop, why: String) {
        say(&why);
        self.failure = Some(why);
        el.exit();
    }

    /// An accessibility client asked something of one of the pin windows
    /// (Issue #35): route by the window it targets. Pins advertise no
    /// actions, so only the tree lifecycle events can arrive — an action
    /// request would mean the tree lied, and is dropped.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    fn on_a11y_event(&mut self, ev: accesskit_winit::Event) {
        use accesskit_winit::WindowEvent as A11yEvent;
        let Some(shown) = self.pins.get_mut(&ev.window_id) else {
            return;
        };
        match ev.window_event {
            A11yEvent::InitialTreeRequested => shown.a11y.initial_tree_requested(),
            A11yEvent::AccessibilityDeactivated => shown.a11y.deactivated(),
            A11yEvent::ActionRequested(_) => {}
        }
    }

    /// 给每一张等着的图开窗口；一个也没开成就带着原因退出，开成了就告诉拉起本进程的人。
    fn open_all(&mut self, el: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        let context = match Context::new(el.owned_display_handle()) {
            Ok(context) => context,
            Err(e) => return self.fail(el, tr_fmt!("无法创建绘制上下文：{e}", e = e)),
        };
        let area = platform::new_window_area(el.primary_monitor());
        let icon = platform::appicon::load().window;
        let mut first_error = None;
        for (index, pin) in std::mem::take(&mut self.waiting).into_iter().enumerate() {
            match open_one(
                el,
                &context,
                &self.options,
                pin,
                (index, area),
                icon.clone(),
                self.proxy.clone(),
            ) {
                Ok(shown) => {
                    self.pins.insert(shown.window.id(), shown);
                }
                Err(why) => {
                    say(&why);
                    first_error.get_or_insert(why);
                }
            }
        }
        if self.pins.is_empty() {
            let why = first_error.unwrap_or_else(|| tr("没有要贴的图").to_string());
            return self.fail(el, why);
        }
        announce_ready();
    }
}

impl ApplicationHandler<PinEvent> for Host {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.open_all(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(shown) = self.pins.get_mut(&id) else {
            return;
        };
        // The accessibility adapter watches focus and visibility; it must see
        // every event before the pin reacts to it (same discipline as the
        // main window).
        shown.a11y.process_event(&shown.window, &event);
        match shown.handle(event, &self.options) {
            Act::Stay => {}
            Act::Close => {
                self.pins.remove(&id);
            }
            Act::CloseAll => self.pins.clear(),
        }
        // Whatever the event did — rotation swaps the dimensions the tree
        // reports, and the snapshot's change detection decides whether
        // anything actually went out. Where no adapter is linked this folds
        // away: formatting a tree nobody can consume would be pure waste.
        if crate::a11y::HOST_ACTIVE {
            if let Some(shown) = self.pins.get_mut(&id) {
                let snap = shown.a11y_snap();
                shown.a11y.sync(snap);
            }
        }
        if self.pins.is_empty() {
            el.exit();
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: PinEvent) {
        match event {
            #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
            PinEvent::A11y(ev) => self.on_a11y_event(ev),
        }
    }
}

/// 一次事件处理完之后，对这个窗口还要做的事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Stay,
    /// 关掉这一张。
    Close,
    /// 关掉进程里所有的贴图。
    CloseAll,
}

/// 窗口的属性：没有边框与标题栏、不能拖边缘改大小（缩放走滚轮，窗口大小始终是图 × 倍率）、
/// 不占任务栏、不抢焦点、先藏着（第一帧画好再显示，免得闪一下空白）。
fn attributes(
    title: &str,
    size: (u32, u32),
    at: (i32, i32),
    on_top: bool,
    icon: Option<Icon>,
) -> WindowAttributes {
    let level = if on_top {
        WindowLevel::AlwaysOnTop
    } else {
        WindowLevel::Normal
    };
    let attrs = Window::default_attributes()
        .with_title(if title.is_empty() {
            tr("pikna 贴图")
        } else {
            title
        })
        .with_decorations(false)
        .with_resizable(false)
        .with_visible(false)
        .with_active(false)
        .with_window_icon(icon)
        .with_window_level(level)
        .with_inner_size(PhysicalSize::new(size.0, size.1))
        .with_position(PhysicalPosition::new(at.0, at.1));
    #[cfg(windows)]
    let attrs = attrs
        .with_skip_taskbar(true)
        .with_min_inner_size(PhysicalSize::new(1, 1))
        .with_max_inner_size(PhysicalSize::new(WINDOW_LIMIT, WINDOW_LIMIT));
    // 窗口类名（X11）与 app_id（Wayland）都叫 pikna，桌面环境才认得这是同一个程序；
    // “工具窗口”类型让大多数窗口管理器不在任务栏里列出它
    #[cfg(all(unix, not(target_os = "macos")))]
    let attrs = WindowAttributesExtWayland::with_name(
        WindowAttributesExtX11::with_name(
            attrs.with_x11_window_type(vec![WindowType::Utility]),
            "pikna",
            "pikna-pin",
        ),
        "pikna",
        "pikna-pin",
    );
    attrs
}

/// 给一张图开窗口、画好第一帧、显示出来。`place` 是这是第几张，以及放在哪块工作区里。
fn open_one(
    el: &ActiveEventLoop,
    context: &Context<OwnedDisplayHandle>,
    options: &Options,
    pin: Pin,
    place: (usize, Rect),
    icon: Option<Icon>,
    proxy: winit::event_loop::EventLoopProxy<PinEvent>,
) -> Result<Shown, String> {
    let (index, area) = place;
    let natural = (pin.bitmap.w, pin.bitmap.h);
    let zoom = geom::first_zoom(natural, pin.zoom, area);
    let size = geom::window_size(natural, zoom);
    let at = pin
        .at
        .unwrap_or_else(|| geom::cascaded(geom::centered(area, size), index));
    let opacity = pin.opacity.unwrap_or(options.opacity);
    let attrs = attributes(&pin.title, size, at, options.on_top, icon);
    let window = Rc::new(
        el.create_window(attrs)
            .map_err(|e| tr_fmt!("无法创建窗口：{e}", e = e))?,
    );
    crate::platform::colorspace::mark_srgb(&window);
    // Windows 给带标题栏样式的窗口定了最小尺寸（约 126×39），小图贴出来会被撑大拉伸（见 `popup`）；
    // 换成弹出窗口的样式，再要一次大小（创建的那一刻窗口已经被撑过了）
    popup::apply(&window);
    #[cfg(windows)]
    let _ = window.request_inner_size(PhysicalSize::new(size.0, size.1));
    let surface = Surface::new(context, window.clone())
        .map_err(|e| tr_fmt!("无法创建绘制表面：{e}", e = e))?;
    // The accessibility adapter must exist before the window is first shown
    // (winit panics otherwise); the tree itself is first pushed in the paint
    // below, the same convergence the main window redraws into.
    let a11y = crate::a11y::Host::new(el, &window, proxy, super::a11y::build);
    let mut shown = Shown {
        a11y,
        window,
        surface,
        pyramid: Pyramid::new(pin.bitmap),
        zoom,
        thumbnail: None,
        opacity,
        on_top: options.on_top,
        focused: false,
        mods: ModifiersState::empty(),
        cursor: (0.0, 0.0),
        press: None,
        moving: None,
        last_click: None,
        wheel: 0.0,
        touch: TouchMouse::default(),
        annotate: false,
        marking: Marking::new(),
        mark_from: None,
        text_session: None,
        text_fonts: None,
        undo: super::mark::Undo::new(),
    };
    shown.paint(options.border);
    // Hidden at creation on every platform now — the accessibility adapter
    // must exist before the first show (it panics otherwise), and painting
    // first spares the blank flash either way. The Windows style dance is
    // unaffected: winit rewrites the styles at this show exactly as it did at
    // the creation-time one, and `restyle` re-applies the popup style and
    // re-requests the size right after, as it always has.
    shown.window.set_visible(true);
    // 显示窗口时 winit 会按它自己的窗口标志把系统的窗口样式重写一遍，所以不透明度要在显示之后再设
    shown.restyle();
    // The first tree push: before any client attaches this only seeds the
    // change detection, but the initial-tree mechanism re-pushes on attach.
    if crate::a11y::HOST_ACTIVE {
        let snap = shown.a11y_snap();
        shown.a11y.sync(snap);
    }
    Ok(shown)
}

/// 一个贴图窗口。
struct Shown {
    /// The accessibility tree owner: adapter plus change detection, a no-op
    /// stub where the platform backends are not linked (Issue #35).
    a11y: crate::a11y::Host<super::a11y::PinSnap, ()>,
    window: Rc<Window>,
    surface: Surface<OwnedDisplayHandle, Rc<Window>>,
    /// 图本身（旋转、翻转之后的样子）。
    pyramid: Pyramid,
    zoom: f64,
    /// 缩成缩略图之前的倍率；`Some` 就是现在正是缩略图（再切一次回到这个倍率，自己改了倍率就不再是缩略图）。
    thumbnail: Option<f64>,
    /// 不透明度（百分数）。
    opacity: u8,
    on_top: bool,
    focused: bool,
    mods: ModifiersState,
    /// 指针在窗口里的位置。
    cursor: (f64, f64),
    /// 左键按下的位置：还没走出 [`DRAG_SLOP`] 就松手是一次点击，走出去了就交给系统拖窗口
    /// （手指拖的除外，见 [`Shown::moving`]）。
    press: Option<(f64, f64)>,
    /// 手指在拖窗口时按下的那一点（窗口里的位置）：`Some` 就是正在自己挪窗口。Windows 上系统的
    /// 窗口拖动只跟鼠标，手指拖要自己让窗口跟着走。
    moving: Option<(f64, f64)>,
    /// 上一次点击的时间与位置，认双击用。
    last_click: Option<(Instant, (f64, f64))>,
    /// 按 Ctrl 滚轮调不透明度时攒下的、还不够一格的滚动量。
    wheel: f64,
    /// 触屏上哪根手指在当鼠标（见 [`touch`]）。
    touch: TouchMouse,
    /// 在不在标注模式。工具与颜色粗细的记忆常驻在 `marking` 里：退出再进，上次用什么还是什么。
    annotate: bool,
    /// 标注的工具参数与正画着的一笔（不在模式里也留着，作记忆）。
    marking: Marking,
    /// 正画着的一笔按下时的屏幕位置，量容差用；没在画是 `None`。
    mark_from: Option<(f64, f64)>,
    /// 文字工具的录入会话：点击落点开始，回车落成、Esc 取消；不在录是 `None`。
    text_session: Option<TextSession>,
    /// 文字的字体管线：第一次用到文字工具才建（ construction 便宜，字形用到才加载）。
    text_fonts: Option<Box<Text>>,
    /// 本地撤销栈：每次位图变更（标注、旋转、翻转）前的快照。
    undo: super::mark::Undo,
}

/// 文字录入会话的绘制件（屏幕坐标），在借用 surface 之前备好。
struct TextOverlay {
    /// 蒙版与它的屏幕落点；空文字没有。
    mask: Option<(crate::ui::text::TextMask, i32, i32)>,
    caret_x: i32,
    caret_y: i32,
    caret_h: usize,
    color: u32,
    /// 描边（颜色，半径），与落成同一份参数。
    outline: Option<(u32, usize)>,
}

impl Shown {
    fn natural(&self) -> (usize, usize) {
        let base = self.pyramid.base();
        (base.w, base.h)
    }

    /// What the accessibility tree says about this window right now (Issue
    /// #35): the pin's identity and the bitmap's natural dimensions —
    /// rotation swaps them, and the tree must follow. Pure reading, cheap.
    fn a11y_snap(&self) -> super::a11y::PinSnap {
        let (w, h) = self.natural();
        super::a11y::PinSnap {
            title: self.window.title(),
            w,
            h,
        }
    }

    fn handle(&mut self, event: WindowEvent, options: &Options) -> Act {
        match event {
            WindowEvent::CloseRequested => return Act::Close,
            WindowEvent::RedrawRequested => self.paint(options.border),
            WindowEvent::Resized(_) => self.window.request_redraw(),
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                self.window.request_redraw();
            }
            // 窗口拖到另一块 DPI 不同的屏幕上：系统会想按新的比例改窗口大小，贴图的大小
            // 是图的像素乘倍率，跟屏幕的 DPI 无关，要把它按回去
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } => {
                let size = geom::window_size(self.natural(), self.zoom);
                let _ = inner_size_writer.request_inner_size(PhysicalSize::new(size.0, size.1));
            }
            WindowEvent::ModifiersChanged(mods) => self.mods = mods.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_moved((position.x, position.y))
            }
            WindowEvent::MouseInput { state, button, .. } => return self.mouse(state, button),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            // 触屏：窗口库只给 Touch，不会再合成鼠标事件（Issue #36）。
            // 第一根手指当鼠标用：翻成鼠标事件，再走上面原来的路
            WindowEvent::Touch(contact) => {
                for event in touch::as_mouse(&contact, &mut self.touch) {
                    let act = self.handle(event, options);
                    if !matches!(act, Act::Stay) {
                        return act;
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed => {
                // 文字录入中：按键先归编辑（字母数字就是字符本身），Ctrl/Cmd 组合仍归命令
                if self.text_session.is_some() && self.text_key(&event.logical_key.as_ref()) {
                    return Act::Stay;
                }
                if let Some(cmd) =
                    keys::command_for(&event.logical_key.as_ref(), self.mods, self.annotate)
                {
                    return self.run(cmd);
                }
            }
            // 输入法事件只在录入会话里有意义：未定稿的镜像出来，定稿的写进正文
            WindowEvent::Ime(ime) => self.ime_event(ime),
            _ => {}
        }
        Act::Stay
    }

    fn run(&mut self, cmd: Cmd) -> Act {
        match cmd {
            Cmd::Close => return Act::Close,
            Cmd::CloseAll => return Act::CloseAll,
            Cmd::Zoom(notches) => self.zoom_by(notches, self.centre()),
            Cmd::ActualSize => self.zoom_to(1.0, self.centre()),
            Cmd::Reset => self.reset(self.centre()),
            Cmd::Thumbnail => self.toggle_thumbnail(self.centre()),
            Cmd::Opacity(steps) => self.change_opacity(steps),
            Cmd::Nudge(dx, dy) => self.nudge(dx, dy),
            Cmd::Rotate(clockwise) => self.reshape(|bitmap| {
                if clockwise {
                    bitmap.rotated_cw()
                } else {
                    bitmap.rotated_ccw()
                }
            }),
            Cmd::Flip(horizontal) => self.reshape(|bitmap| {
                if horizontal {
                    bitmap.flipped_h()
                } else {
                    bitmap.flipped_v()
                }
            }),
            Cmd::Copy => self.copy(),
            Cmd::ToggleTop => self.toggle_top(),
            Cmd::Annotate => self.toggle_annotate(),
            Cmd::Tool(digit) => {
                if let Some(tool) = Tool::from_digit(digit) {
                    self.marking.tool = tool;
                    // 文字工具换 I 形光标：十字线说“拖画”，I 形才说“点一下开写”
                    self.window.set_cursor(if tool == Tool::Text {
                        winit::window::CursorIcon::Text
                    } else {
                        winit::window::CursorIcon::Crosshair
                    });
                }
            }
            Cmd::CycleColor => self.marking.cycle_color(),
            Cmd::ParamStep(step) => self.marking.param_step(step),
            Cmd::Undo => self.undo_change(),
            Cmd::Redo => self.redo_change(),
            Cmd::Save => self.save(),
        }
        Act::Stay
    }

    // ───────────── 鼠标 ─────────────

    fn pointer_moved(&mut self, at: (f64, f64)) {
        self.cursor = at;
        // 标注模式里正画着一笔：跟着延伸（容差由 mark 自己管），其余拖窗口的逻辑一概让路
        if self.annotate && self.marking.stroke().is_some() {
            let moved = self.mark_from.map_or(0.0, |from| dist(from, at));
            let at_img = self.image_at(at);
            self.marking.extend(at_img, moved);
            self.window.request_redraw();
            return;
        }
        // 手指正在拖：按下的那一点要始终在手指下面
        if let Some(grab) = self.moving {
            self.follow(at, grab);
            return;
        }
        if let Some(from) = self.press {
            if dist(from, at) > DRAG_SLOP {
                // 走出去了：不是点击。交给系统拖窗口（Wayland 与 X11 上也靠它）；
                // Windows 上手指拖的，系统的拖动不跟，自己挪
                self.press = None;
                self.last_click = None;
                if cfg!(windows) && self.touch.is_down() {
                    self.moving = Some(from);
                    self.follow(at, from);
                } else {
                    let _ = self.window.drag_window();
                }
            }
        }
    }

    /// 让窗口跟着手指走：按下时窗口里的 `grab` 点要始终在手指下面。窗口一动，手指在窗口里的坐标
    /// 跟着变，所以每次补上的是它与 `grab` 的差。
    fn follow(&self, at: (f64, f64), grab: (f64, f64)) {
        let Ok(origin) = self.window.outer_position() else {
            return;
        };
        let (dx, dy) = (
            (at.0 - grab.0).round() as i32,
            (at.1 - grab.1).round() as i32,
        );
        self.window
            .set_outer_position(PhysicalPosition::new(origin.x + dx, origin.y + dy));
    }

    fn mouse(&mut self, state: ElementState, button: MouseButton) -> Act {
        // 标注模式：左键落笔/收笔，双击关窗与拖窗口都让路（拖拽被画画占用，挪窗口用方向键）
        if self.annotate {
            return self.mouse_marking(state, button);
        }
        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                let now = Instant::now();
                let interval = Duration::from_millis(platform::double_click_ms());
                let double = self.last_click.take().is_some_and(|(at, from)| {
                    now.duration_since(at) <= interval
                        && dist(from, self.cursor) <= DOUBLE_CLICK_SLOP
                });
                if double {
                    // Shift+双击不是关，是缩成缩略图（再来一次放回去）
                    if self.mods.shift_key() {
                        self.toggle_thumbnail(self.cursor);
                        return Act::Stay;
                    }
                    return Act::Close;
                }
                self.press = Some(self.cursor);
                self.moving = None;
            }
            (MouseButton::Left, ElementState::Released) => {
                self.moving = None;
                // 按下之后没走出去：是一次点击，记下来等第二下
                if self.press.take().is_some() {
                    self.last_click = Some((Instant::now(), self.cursor));
                }
            }
            (MouseButton::Middle, ElementState::Pressed) => self.reset(self.cursor),
            _ => {}
        }
        Act::Stay
    }

    /// 标注模式下的鼠标：左键落笔开始画、松手落成一步标注（并进撤销栈）；
    /// 中键仍是复位（只动缩放与不透明度，不碰图）。双击在这里什么也不是——它会吃掉画画的点击。
    fn mouse_marking(&mut self, state: ElementState, button: MouseButton) -> Act {
        // 文字不是“一笔”：点击开写/挪窝，与拖画类工具完全两路
        if self.marking.tool == Tool::Text {
            if (button, state) == (MouseButton::Left, ElementState::Pressed) {
                self.text_click();
            }
            return Act::Stay;
        }
        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                let at = self.image_at(self.cursor);
                self.marking.begin(at);
                self.mark_from = Some(self.cursor);
                self.window.request_redraw();
            }
            (MouseButton::Left, ElementState::Released) => {
                self.mark_from = None;
                let img = self.natural();
                // 轻轻点一下（没走出容差）finish 什么也不给：与主窗口“点一下不落笔”一致
                let done = self.marking.finish(img);
                if let Some(annotation) = done {
                    let next = self.pyramid.base().annotated(&annotation);
                    self.reshape(|_| next);
                } else {
                    self.window.request_redraw();
                }
            }
            (MouseButton::Middle, ElementState::Pressed) => self.reset(self.cursor),
            _ => {}
        }
        Act::Stay
    }

    /// 窗口里的位置换算成图像坐标：贴图永远把图从 `(0, 0)` 画起、只有一倍率，除以倍率就是。
    /// 倍率与 `paint` 用同一个算法（窗口大小四舍五入留下的缝要算进去），画的与用户指的才不差。
    fn image_at(&self, at: (f64, f64)) -> (f64, f64) {
        let zoom = self.effective_zoom();
        (at.0 / zoom, at.1 / zoom)
    }

    /// 实际绘制用的倍率（与 `paint` 里同一个式子）。
    fn effective_zoom(&self) -> f64 {
        let size = self.window.inner_size();
        let base = self.pyramid.base();
        (size.width as f64 / base.w as f64).max(size.height as f64 / base.h as f64)
    }

    /// 文字工具下点了一下：有会话先把手上这段落定（非空），再在落点开新会话。
    fn text_click(&mut self) {
        if self.text_session.is_some() {
            self.text_commit();
        }
        let at = self.image_at(self.cursor);
        self.text_session = Some(TextSession::new(at));
        self.window.set_ime_allowed(true);
        self.window.request_redraw();
    }

    /// 录入会话里的按键；吃掉了（归编辑）是 true，放给命令表是 false。
    /// Ctrl/Cmd 按着时一概不吃：撤销、保存这些组合键在录入中也得能用。
    fn text_key(&mut self, key: &winit::keyboard::Key<&str>) -> bool {
        use winit::keyboard::{Key, NamedKey};
        let command = self.mods.control_key() || self.mods.super_key();
        if command || self.mods.alt_key() {
            return false;
        }
        let Some(session) = self.text_session.as_mut() else {
            return false;
        };
        let ate = match key {
            // 组合中的键被输入法吃掉（Process），这里只看到编辑键与字符
            Key::Named(NamedKey::Process) => true,
            Key::Named(NamedKey::Enter) => {
                self.text_commit();
                true
            }
            Key::Named(NamedKey::Escape) => {
                self.text_cancel();
                true
            }
            Key::Named(NamedKey::Backspace) => {
                session.backspace();
                true
            }
            Key::Named(NamedKey::Delete) => {
                session.delete();
                true
            }
            Key::Named(NamedKey::ArrowLeft) => {
                session.move_caret(-1);
                true
            }
            Key::Named(NamedKey::ArrowRight) => {
                session.move_caret(1);
                true
            }
            Key::Named(NamedKey::Home) => {
                session.caret_to_end(false);
                true
            }
            Key::Named(NamedKey::End) => {
                session.caret_to_end(true);
                true
            }
            Key::Character(text) => {
                session.insert(text);
                true
            }
            _ => false,
        };
        if ate {
            self.window.request_redraw();
        }
        ate
    }

    /// 输入法的事件：未定稿的镜像、定稿的进正文。`Enabled`/`Disabled` 只是状态通报。
    fn ime_event(&mut self, ime: winit::event::Ime) {
        use winit::event::Ime;
        let Some(session) = self.text_session.as_mut() else {
            return;
        };
        match ime {
            Ime::Preedit(text, _) => session.set_preedit(&text),
            Ime::Commit(text) => {
                session.set_preedit("");
                session.insert(&text);
            }
            Ime::Enabled | Ime::Disabled => {}
        }
        self.window.request_redraw();
    }

    /// 落成：非空就把正文栅格化成蒙版画进图（并进撤销栈），会话结束。
    fn text_commit(&mut self) {
        let Some(session) = self.text_session.take() else {
            return;
        };
        self.window.set_ime_allowed(false);
        if session.empty() {
            self.window.request_redraw();
            return;
        }
        let text = session.text();
        let size = self.marking.size();
        let fonts = self
            .text_fonts
            .get_or_insert_with(|| Box::new(Text::new_gray()));
        // 不做多行（#77 初版裁定）：反斜杠-n 就是字面两个字符，所见即所得；
        // 面板与 CLI 的转义是有意的多行入口，贴图要的话是独立的一档事
        let Some(mask) = fonts.mask(&text, size) else {
            self.window.request_redraw();
            return;
        };
        let Some(mask) = mask.trimmed() else {
            self.window.request_redraw();
            return;
        };
        let color = self.marking.color();
        // 贴图没有配置描边的界面：固定按面板的「自动」——亮字描黑、暗字描白，半径随字号。
        // 截图底色不可控，没有这一圈一半的字会化在背景里（#77 评估报告的拍板）
        let annotation = pikna_raster::Annotation::Mask {
            x: (session.anchor.0 + mask.x as f64).round() as i32,
            y: (session.anchor.1 + mask.y as f64).round() as i32,
            w: mask.w,
            h: mask.h,
            coverage: mask.coverage,
            color,
            outline: Some((
                pikna_raster::auto_outline(color),
                pikna_raster::outline_radius(size),
            )),
        };
        self.reshape(|base| base.annotated(&annotation));
    }

    /// 取消录入：写了的丢掉。
    fn text_cancel(&mut self) {
        if self.text_session.take().is_some() {
            self.window.set_ime_allowed(false);
            self.window.request_redraw();
        }
    }

    /// 进/出标注模式：光标换十字线作指示（贴图没有标题栏，模态全靠它与边框）。
    /// 退出时画到一半的一笔丢掉，但工具与颜色粗细留着：再进来还是上次那套。
    fn toggle_annotate(&mut self) {
        self.annotate = !self.annotate;
        self.window.set_cursor(if !self.annotate {
            winit::window::CursorIcon::Default
        } else if self.marking.tool == Tool::Text {
            winit::window::CursorIcon::Text
        } else {
            winit::window::CursorIcon::Crosshair
        });
        self.marking.discard();
        self.mark_from = None;
        self.text_cancel();
        // 进出模式时按下/拖动的残迹清掉，免得模式外的拖动状态漏进模式里
        self.press = None;
        self.moving = None;
        self.window.request_redraw();
    }

    /// 把现在的样子存成 PNG：系统保存对话框同步弹（贴图是静图，事件循环停这一会儿没有动画可丢）。
    fn save(&self) {
        let title = self.window.title();
        // 标题多半带着原来的扩展名（pinverify.png）：存出去的是 PNG，名字里留下图片扩展名会误导，
        // 剥掉再补 .png；剪贴板贴的没有扩展名，标题原样用
        let stem = std::path::Path::new(&title)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "pin".to_string());
        let request = Request::Save {
            filters: vec![FileFilter::new(Format::Png.label(), Format::Png.exts())],
            name: format!("{stem}.png"),
            start: None,
            selected: 0,
        };
        // Windows 用原生对话框（自带模态循环）；其他平台借系统程序（zenity 等）同步等它出来
        let answer = match platform::native_dialog(&self.window, &request) {
            Some(answer) => answer,
            None => {
                let parent = platform::parent_window_id(&self.window);
                let cancel = std::sync::atomic::AtomicBool::new(false);
                platform::external_dialog(&request, parent, &cancel)
            }
        };
        let path = match answer {
            Answer::Save { mut path, .. } => {
                // 没敲扩展名的补上 .png；敲了别的按用户说的算（与另存为的规矩不同：这里只有 PNG 一种，
                // 扩展名只是名字的一部分，存出来的永远是 PNG）
                if path.extension().is_none() {
                    path.set_extension("png");
                }
                path
            }
            Answer::Cancelled | Answer::Path(_) => return,
            Answer::Unavailable(why) => {
                say(&tr_fmt!("无法保存：{why}", why = why));
                return;
            }
        };
        let frame = encode::Frame {
            bmp: self.pyramid.base(),
            delay: Duration::ZERO,
        };
        let done = encode::encode(&[frame], Format::Png, &encode::Options::default())
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        if let Err(why) = done {
            say(&tr_fmt!("无法保存：{why}", why = why));
        }
    }

    /// 滚轮：缩放（指针下的那一点不动）；按着 Ctrl（macOS 上 Cmd）调不透明度。
    fn wheel(&mut self, delta: MouseScrollDelta) {
        let notches = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / PIXELS_PER_NOTCH,
        };
        if self.mods.control_key() || self.mods.super_key() {
            self.wheel += notches;
            let steps = self.wheel.trunc();
            self.wheel -= steps;
            if steps != 0.0 {
                self.change_opacity(steps as i32);
            }
        } else {
            self.zoom_by(notches, self.cursor);
        }
    }

    // ───────────── 动作 ─────────────

    /// 窗口里正中的点。
    fn centre(&self) -> (f64, f64) {
        let size = self.window.inner_size();
        (f64::from(size.width) / 2.0, f64::from(size.height) / 2.0)
    }

    fn zoom_by(&mut self, notches: f64, anchor: (f64, f64)) {
        let zoom = view::step_zoom_by(self.zoom, notches, ZOOM_FACTOR);
        self.zoom_to(zoom, anchor);
    }

    /// 缩放到 `zoom`：窗口改大小，同时挪位置，让 `anchor`（窗口内的点）下的画面不动。
    fn zoom_to(&mut self, zoom: f64, anchor: (f64, f64)) {
        self.zoom_within(zoom, anchor, false);
    }

    /// 同 [`Self::zoom_to`]；`in_view` 为真时再把窗口挪回它所在那块屏的工作区里（放大之后别有一截在屏幕外面）。
    fn zoom_within(&mut self, zoom: f64, anchor: (f64, f64), in_view: bool) {
        let natural = self.natural();
        let zoom = geom::clamp_zoom(natural, zoom);
        if (zoom - self.zoom).abs() < 1e-9 {
            return;
        }
        let old = self.window.inner_size();
        let new = geom::window_size(natural, zoom);
        self.zoom = zoom;
        // 自己改了倍率，就不再是缩略图了
        self.thumbnail = None;
        if let Ok(pos) = self.window.outer_position() {
            let mut at = geom::anchored((pos.x, pos.y), (old.width, old.height), new, anchor);
            if in_view {
                let area = platform::work_area(self.window.current_monitor());
                at = geom::keep_inside(at, new, area);
            }
            self.window
                .set_outer_position(PhysicalPosition::new(at.0, at.1));
        }
        let _ = self
            .window
            .request_inner_size(PhysicalSize::new(new.0, new.1));
    }

    /// 复位：回到 100% 的大小（`anchor` 下的画面不动）与完全不透明。
    fn reset(&mut self, anchor: (f64, f64)) {
        self.zoom_to(1.0, anchor);
        self.opacity = 100;
        self.apply_opacity();
    }

    /// 缩成缩略图（长边 [`geom::THUMBNAIL_SIDE`] 像素），再来一次放回缩之前的倍率。
    /// 已经没有缩略图那么大的小图，缩不动，什么也不做。
    fn toggle_thumbnail(&mut self, anchor: (f64, f64)) {
        match self.thumbnail.take() {
            Some(before) => self.zoom_within(before, anchor, true),
            None => {
                let before = self.zoom;
                let small = geom::thumbnail_zoom(self.natural(), before);
                if small < before - 1e-9 {
                    self.zoom_within(small, anchor, false);
                    self.thumbnail = Some(before);
                }
            }
        }
    }

    fn nudge(&mut self, dx: i32, dy: i32) {
        if let Ok(pos) = self.window.outer_position() {
            self.window.set_outer_position(PhysicalPosition::new(
                pos.x.saturating_add(dx),
                pos.y.saturating_add(dy),
            ));
        }
    }

    /// 图变了样（转了、翻了、画上了一笔）：变更前的图进撤销栈，再换上新的图。
    fn reshape(&mut self, change: impl FnOnce(&Bitmap) -> Bitmap) {
        self.undo.push(self.pyramid.base().clone());
        let next = change(self.pyramid.base());
        self.apply_bitmap(next);
    }

    /// 撤销上一步位图变更；没有可撤销的就算了。
    fn undo_change(&mut self) {
        if !self.undo.can_undo() {
            return;
        }
        let now = self.pyramid.base().clone();
        if let Some(before) = self.undo.undo(now) {
            self.apply_bitmap(before);
        }
    }

    /// 重做一步。
    fn redo_change(&mut self) {
        if !self.undo.can_redo() {
            return;
        }
        let now = self.pyramid.base().clone();
        if let Some(after) = self.undo.redo(now) {
            self.apply_bitmap(after);
        }
    }

    /// 换上新的图，窗口以原来的中心为准改成新的大小。不进撤销栈（调用方管）。
    fn apply_bitmap(&mut self, next: Bitmap) {
        let old = self.window.inner_size();
        let natural = (next.w, next.h);
        self.pyramid = Pyramid::new(next);
        self.zoom = geom::clamp_zoom(natural, self.zoom);
        let new = geom::window_size(natural, self.zoom);
        if let Ok(pos) = self.window.outer_position() {
            let centre = (
                i64::from(pos.x) + i64::from(old.width / 2),
                i64::from(pos.y) + i64::from(old.height / 2),
            );
            let at = (
                (centre.0 - i64::from(new.0 / 2)).clamp(i64::from(i32::MIN), i64::from(i32::MAX)),
                (centre.1 - i64::from(new.1 / 2)).clamp(i64::from(i32::MIN), i64::from(i32::MAX)),
            );
            self.window
                .set_outer_position(PhysicalPosition::new(at.0 as i32, at.1 as i32));
        }
        let _ = self
            .window
            .request_inner_size(PhysicalSize::new(new.0, new.1));
        // 大小没变的时候（翻转）不会有“改了大小”的事件，要自己叫重画
        self.window.request_redraw();
    }

    fn change_opacity(&mut self, steps: i32) {
        self.opacity = geom::step_opacity(self.opacity, steps);
        self.apply_opacity();
    }

    fn apply_opacity(&self) {
        // 系统做不到（Wayland，或没装 xprop）就算了：贴图照样能用，只是不能半透明
        let _ = opacity::set(&self.window, self.opacity);
    }

    /// winit 每次按自己的窗口标志重写系统的窗口样式（显示窗口、改层级）之后，我们加的样式要重新加上：
    /// 弹出窗口的样式与半透明。
    fn restyle(&self) {
        popup::apply(&self.window);
        // 样式被重写成带标题栏的那一刻，Windows 会把比最小尺寸小的窗口撑大，换回弹出窗口之后大小要再要一次
        #[cfg(windows)]
        {
            let size = geom::window_size(self.natural(), self.zoom);
            let _ = self
                .window
                .request_inner_size(PhysicalSize::new(size.0, size.1));
            self.window.request_redraw();
        }
        self.apply_opacity();
    }

    fn toggle_top(&mut self) {
        self.on_top = !self.on_top;
        self.window.set_window_level(if self.on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
        // 改窗口层级会让 winit 把窗口样式重写一遍
        self.restyle();
    }

    /// 把现在的样子（转过、翻过）复制到剪贴板。
    fn copy(&self) {
        let owner = platform::native_handle(&self.window);
        let done = clipboard::prepare(self.pyramid.base())
            .and_then(|image| clipboard::put_image(owner, &image));
        if let Err(why) = done {
            say(&tr_fmt!("无法复制到剪贴板：{why}", why = why));
        }
    }

    // ───────────── 绘制 ─────────────

    /// 备好文字录入会话的绘制件：蒙版（落成时那张）、光标线的位置；顺手把输入法的候选窗
    /// 位置贴到光标处。与笔画预览同一章法（屏幕空间直绘、不进位图），但文字不能近似。
    fn prepare_text_overlay(&mut self) -> Option<TextOverlay> {
        let session = self.text_session.as_ref()?;
        let zoom = self.effective_zoom();
        let size = self.marking.size();
        let color = self.marking.color();
        let anchor = session.anchor;
        let shown = session.shown();
        let before = session.caret_before();
        let fonts = self
            .text_fonts
            .get_or_insert_with(|| Box::new(Text::new_gray()));
        let mask = if shown.is_empty() {
            None
        } else {
            fonts.mask(&shown, size).and_then(|m| m.trimmed())
        };
        let caret_w = if before.is_empty() {
            0
        } else {
            fonts.width(&before, size)
        };
        let ox = (anchor.0 * zoom).round() as i32;
        let oy = (anchor.1 * zoom).round() as i32;
        // 光标线：1 屏幕像素宽、字号那么高（倍率换算后至少 1 像素）
        let caret_h = (size as f64 * zoom).max(1.0).round() as usize;
        let caret_x = ox + (caret_w as f64 * zoom).round() as i32;
        // 输入法的候选窗贴在光标那一小块（屏幕坐标）
        self.window.set_ime_cursor_area(
            PhysicalPosition::new(caret_x, oy),
            PhysicalSize::new(1u32, caret_h.max(1) as u32),
        );
        let mask = mask.map(|m| {
            let mx = ox + (m.x as f64 * zoom).round() as i32;
            let my = oy + (m.y as f64 * zoom).round() as i32;
            (m, mx, my)
        });
        Some(TextOverlay {
            mask,
            caret_x,
            caret_y: oy,
            caret_h,
            color,
            outline: Some((
                pikna_raster::auto_outline(color),
                pikna_raster::outline_radius(size),
            )),
        })
    }

    fn paint(&mut self, border: bool) {
        // 文字的蒙版与光标在借用 surface 之前备好（栅格化要动字体缓存，候选窗位置要动窗口）
        let mut text_overlay = self.prepare_text_overlay();
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if self.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = self.surface.buffer_mut() else {
            return;
        };
        let (w, h) = (w.get() as usize, h.get() as usize);
        let base = self.pyramid.base();
        // 窗口大小是四舍五入出来的，宽高各自的比例差不到一个像素：取大的那个，保证不留缝
        let zoom = (w as f64 / base.w as f64).max(h as f64 / base.h as f64);
        buf.fill(BACKDROP);
        pikna_raster::draw(
            &mut buf,
            w,
            h,
            &self.pyramid,
            Placement {
                ox: 0.0,
                oy: 0.0,
                zoom,
            },
            Quality::Good,
        );
        // 正画着的一笔：屏幕空间直绘的近似预览（不进位图；松手才由 raster 按图像坐标正式画）
        if self.annotate && self.marking.live() {
            if let Some(stroke) = self.marking.stroke() {
                preview(&mut buf, w, h, zoom, &self.marking, stroke);
            }
        }
        // 文字录入会话：蒙版按倍率叠在落点上，光标线在未定稿之后（准备早在借用 surface 前做好）
        if let Some(overlay) = text_overlay.take() {
            let mut c =
                crate::ui::canvas::Canvas::with_theme(&mut buf, w, h, &crate::ui::theme::DARK);
            if let Some((mask, mx, my)) = &overlay.mask {
                // 描边与落成同一章法：膨胀的蒙版先按描边色涂一遍，正文再盖上去
                if let Some((oc, radius)) = overlay.outline {
                    let spread = pikna_raster::dilated(&mask.coverage, mask.w, mask.h, radius);
                    let spread_mask = crate::ui::text::TextMask {
                        x: mask.x,
                        y: mask.y,
                        w: mask.w,
                        h: mask.h,
                        coverage: spread,
                    };
                    overlay_mask(&mut c, &spread_mask, *mx, *my, zoom, oc);
                }
                overlay_mask(&mut c, mask, *mx, *my, zoom, overlay.color);
            }
            c.fill_rect(
                overlay.caret_x,
                overlay.caret_y,
                1,
                overlay.caret_h,
                overlay.color,
            );
        }
        if border {
            let color = if self.annotate {
                BORDER_MARK
            } else if self.focused {
                BORDER_FOCUSED
            } else {
                BORDER_IDLE
            };
            outline(&mut buf, w, h, color);
        }
        let _ = buf.present();
    }
}

/// 把蒙版按倍率叠进画面：倍率 1 直贴（最常见的贴图情形），其余先最近邻重采样再贴。
/// 预览是瞬时的、落成走 raster 的精确管线，所以这里重采样粗一点无妨。
fn overlay_mask(
    c: &mut crate::ui::canvas::Canvas,
    mask: &crate::ui::text::TextMask,
    ox: i32,
    oy: i32,
    zoom: f64,
    color: u32,
) {
    if (zoom - 1.0).abs() < 1e-6 {
        c.blit_mask(ox, oy, mask.w, mask.h, &mask.coverage, color);
        return;
    }
    let sw = ((mask.w as f64 * zoom).ceil() as usize).max(1);
    let sh = ((mask.h as f64 * zoom).ceil() as usize).max(1);
    let mut scaled = vec![0u8; sw * sh];
    for sy in 0..sh {
        for sx in 0..sw {
            let mx = ((sx as f64 / zoom) as usize).min(mask.w - 1);
            let my = ((sy as f64 / zoom) as usize).min(mask.h - 1);
            scaled[sy * sw + sx] = mask.coverage[my * mask.w + mx];
        }
    }
    c.blit_mask(ox, oy, sw, sh, &scaled, color);
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// 画正在拖拽的这一笔的预览：与主窗口标注面板同一章法——屏幕空间的近似直绘，
/// 画笔与线按折线，矩形画边框，椭圆折线近似，马赛克把画面内容就地打码。
fn preview(buf: &mut [u32], w: usize, h: usize, zoom: f64, mark: &Marking, stroke: &Stroke) {
    // 贴图窗口的标注颜色还不属于界面主题；这里只是借用画布的直线画法，主题表用不到。
    let mut c = crate::ui::canvas::Canvas::with_theme(buf, w, h, &crate::ui::theme::DARK);
    let thick = ((mark.width() as f64) * zoom).max(1.0).round() as usize;
    let color = mark.color();
    let xy = |at: (f64, f64)| ((at.0 * zoom).round() as i32, (at.1 * zoom).round() as i32);
    match stroke {
        Stroke::Pen { points } => {
            for pair in points.windows(2) {
                c.line(xy(pair[0]), xy(pair[1]), thick, color);
            }
            // 只有一个点（按下还没拖）也画一小段，让人看见落笔了
            if let [only] = points.as_slice() {
                let at = xy(*only);
                c.line(at, at, thick, color);
            }
        }
        Stroke::Shape { anchor, now } if mark.tool == Tool::Line => {
            c.line(xy(*anchor), xy(*now), thick, color);
        }
        Stroke::Shape { anchor, now } if mark.tool == Tool::Arrow => {
            let (from, to) = (xy(*anchor), xy(*now));
            c.line(from, to, thick, color);
            preview_arrow_head(&mut c, from, to, thick, color);
        }
        Stroke::Shape { anchor, now } => {
            preview_region(&mut c, zoom, mark, *anchor, *now, thick, color);
        }
    }
}

/// 箭头的两翼（预览用；最终像素由 raster 的统一箭头画）。与主窗口面板同一个式子。
fn preview_arrow_head(
    c: &mut crate::ui::canvas::Canvas,
    from: (i32, i32),
    to: (i32, i32),
    thick: usize,
    color: u32,
) {
    let (dx, dy) = (from.0 - to.0, from.1 - to.1);
    let len = ((dx * dx + dy * dy) as f64).sqrt();
    if len < 1.0 {
        return;
    }
    let head = (thick as f64 * 3.0 + 6.0).min(len * 0.6);
    let ux = dx as f64 / len;
    let uy = dy as f64 / len;
    let px = -uy * head * 0.5;
    let py = ux * head * 0.5;
    let base = (to.0 as f64 + ux * head, to.1 as f64 + uy * head);
    for sign in [-1.0, 1.0] {
        c.line(
            to,
            (
                (base.0 + px * sign).round() as i32,
                (base.1 + py * sign).round() as i32,
            ),
            thick,
            color,
        );
    }
}

/// 矩形、椭圆与马赛克选区的预览。与主窗口面板同一章法，只是贴的图没有滚动偏移。
fn preview_region(
    c: &mut crate::ui::canvas::Canvas,
    zoom: f64,
    mark: &Marking,
    anchor: (f64, f64),
    now: (f64, f64),
    thick: usize,
    color: u32,
) {
    let (x, y, w, h) = pikna_raster::rect_between(anchor, now);
    let sx = |v: f64| (v * zoom).round() as i32;
    let sy = |v: f64| (v * zoom).round() as i32;
    let (x0, y0) = (sx(x), sy(y));
    // 右、下两端点也算入选区，预览框落到下一个像素边界
    let (x1, y1) = (sx(x + w), sy(y + h));
    let (rw, rh) = (
        (x1 - x0).abs().max(1) as usize,
        (y1 - y0).abs().max(1) as usize,
    );
    let (x, y) = (x0.min(x1), y0.min(y1));
    if mark.tool == Tool::Mosaic {
        // 与主窗口同一章法：预览铺的是画面内容被打码的样子，块按屏幕像素折算，
        // 块多大、遮没遮严实拖着就能看见（#67 D2；主窗口一侧是 cde9172）
        let block_screen = ((mark.block() as f64) * zoom).max(1.0).round() as usize;
        c.pixelate_rect(x, y, rw, rh, block_screen);
    }
    let edge = thick.max(1);
    if mark.tool != Tool::Ellipse {
        c.fill_rect(x, y, rw, edge, color);
        c.fill_rect(x, y + rh as i32 - edge as i32, rw, edge, color);
        c.fill_rect(x, y, edge, rh, color);
        c.fill_rect(x + rw as i32 - edge as i32, y, edge, rh, color);
    }
    if mark.tool == Tool::Ellipse {
        let n = 48;
        let mut prev = None;
        for i in 0..=n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            let p = (
                x + rw as i32 / 2 + (a.cos() * rw as f64 / 2.0).round() as i32,
                y + rh as i32 / 2 + (a.sin() * rh as f64 / 2.0).round() as i32,
            );
            if let Some(q) = prev {
                c.line(q, p, thick, color);
            }
            prev = Some(p);
        }
    }
}

/// 在 `w`×`h` 的画面最外一圈画一道 1 像素的线。太小（线会把整张图盖住）就不画。
fn outline(px: &mut [u32], w: usize, h: usize, color: u32) {
    if w < 3 || h < 3 || px.len() < w * h {
        return;
    }
    px[..w].fill(color);
    px[(h - 1) * w..h * w].fill(color);
    for row in 1..h - 1 {
        px[row * w] = color;
        px[row * w + w - 1] = color;
    }
}

#[cfg(test)]
mod tests;
