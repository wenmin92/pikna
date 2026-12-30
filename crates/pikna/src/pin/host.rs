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
use super::{wire, Options, Pin};
use crate::annotate::{GestureMods, HandleKind, Session, TextKey};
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
        session: None,
        raster: None,
        mark_from: None,
        undo: super::undo::Undo::new(),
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
    /// 标注会话（共享核心 [`Session`]）：`Some` 就是在标注模式里。会话期间位图不动——
    /// 墨水盖在覆盖层上、马赛克是补丁，退出模式时整个会话铺平烘焙进位图（一步快照撤销）。
    session: Option<Session>,
    /// 文字蒙版的栅格化器：第一次用到文字工具才建（字形用到才加载）。
    raster: Option<Box<Text>>,
    /// 正画着的一笔按下时的屏幕位置，量容差用；没在画是 `None`。
    mark_from: Option<(f64, f64)>,
    /// 本地撤销栈：每次位图整体变更（旋转、翻转、标注铺平）前的快照。
    undo: super::undo::Undo,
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
                // 标注模式里的裸 Esc 先给会话消化（定稿文字、丢活动图案、收折线）；
                // 没什么可消化了才退出模式。查表之前拦截——表里 Esc 是关窗
                if self.session.is_some()
                    && event.logical_key.as_ref()
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                    && self.mods.is_empty()
                {
                    let digested = self.session.as_mut().is_some_and(|s| s.escape());
                    if digested {
                        self.sync_ime();
                        self.window.request_redraw();
                    } else {
                        self.toggle_annotate();
                    }
                    return Act::Stay;
                }
                // 文字录入中：按键先归编辑（字母数字就是字符本身），Ctrl/Cmd 组合仍归命令
                if self.session.as_ref().is_some_and(|s| s.text_editing())
                    && self.text_key(&event.logical_key.as_ref())
                {
                    self.sync_ime();
                    self.window.request_redraw();
                    return Act::Stay;
                }
                if let Some(cmd) = keys::command_for(
                    &event.logical_key.as_ref(),
                    self.mods,
                    self.session.is_some(),
                ) {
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
            Cmd::Nudge(dx, dy) => {
                if self.session.as_ref().is_some_and(Session::has_selected) {
                    let base = self.pyramid.base().clone();
                    if let Some(session) = self.session.as_mut() {
                        session.nudge_selected(f64::from(dx), f64::from(dy), &base);
                    }
                    self.window.request_redraw();
                } else {
                    self.nudge(dx, dy);
                }
            }
            Cmd::DeleteSelected => {
                if self
                    .session
                    .as_mut()
                    .is_some_and(|s| s.delete_selected_with_base(self.pyramid.base()))
                {
                    self.window.request_redraw();
                }
            }
            Cmd::Rotate(clockwise) => self.reshape_keeping_session(|bitmap| {
                if clockwise {
                    bitmap.rotated_cw()
                } else {
                    bitmap.rotated_ccw()
                }
            }),
            Cmd::Flip(horizontal) => self.reshape_keeping_session(|bitmap| {
                if horizontal {
                    bitmap.flipped_h()
                } else {
                    bitmap.flipped_v()
                }
            }),
            // 复制/保存的是画面上看到的样子：会话先铺平（看着不变，位图跟上）
            Cmd::Copy => {
                self.flatten_session();
                self.copy();
            }
            Cmd::ToggleTop => self.toggle_top(),
            Cmd::Annotate => self.toggle_annotate(),
            Cmd::Tool(digit) => {
                if let Some(tool) = crate::annotate::Tool::from_digit(digit) {
                    if let Some(session) = self.session.as_mut() {
                        session.set_tool_with_base(tool, self.pyramid.base());
                    }
                    self.update_cursor();
                    self.window.request_redraw();
                }
            }
            Cmd::CycleColor => {
                if let Some(session) = self.session.as_mut() {
                    session.cycle_color();
                    self.window.request_redraw();
                }
            }
            Cmd::ParamStep(step) => {
                if let Some(session) = self.session.as_mut() {
                    let raster = self
                        .raster
                        .get_or_insert_with(|| Box::new(Text::new_gray()));
                    session.param_step_text(step, &mut **raster);
                    self.window.request_redraw();
                }
            }
            Cmd::ToggleLineArrow => {
                if let Some(session) = self.session.as_mut() {
                    if session.cycle_sub_mode() {
                        self.window.request_redraw();
                    }
                }
            }
            Cmd::Enter => {
                if let Some(session) = self.session.as_mut() {
                    session.enter();
                    self.window.request_redraw();
                }
            }
            // 会话里有可撤销的先撤会话（笔笔粒度）；会话空了才退位图快照（铺平/旋转/翻转）
            Cmd::Undo => {
                if !self.session_undo() {
                    self.undo_change();
                }
                self.sync_ime();
                self.window.request_redraw();
            }
            Cmd::Redo => {
                let redid = self
                    .session
                    .as_mut()
                    .is_some_and(|s| s.redo_with_base(Some(self.pyramid.base())));
                if !redid {
                    self.redo_change();
                }
                self.sync_ime();
                self.window.request_redraw();
            }
            Cmd::Save => {
                self.flatten_session();
                self.save();
            }
        }
        Act::Stay
    }

    // ───────────── 鼠标 ─────────────

    fn pointer_moved(&mut self, at: (f64, f64)) {
        self.cursor = at;
        // Brush ring follows the pointer for freehand brush tools.
        if self.session.as_ref().is_some_and(|s| s.shows_brush_ring()) {
            self.window.request_redraw();
        }
        // 标注模式里正交互着（画画、挪活动图案、拉手柄）：跟着走，其余拖窗口的逻辑一概让路
        if self.session.as_ref().is_some_and(|s| s.interacting()) {
            let moved = self.mark_from.map_or(0.0, |from| dist(from, at));
            let at_img = self.image_at(at);
            let mods = GestureMods {
                shift: self.mods.shift_key(),
                ctrl: self.mods.control_key() || self.mods.super_key(),
                space: false,
            };
            let raster = self
                .raster
                .get_or_insert_with(|| Box::new(Text::new_gray()));
            if let Some(session) = self.session.as_mut() {
                session.drag_to_with_mods(at_img, moved, mods, &mut **raster);
            }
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
        // 标注模式：左键落笔/收笔、右键定稿，双击关窗与拖窗口都让路（拖拽被画画占用，挪窗口用方向键）
        if self.session.is_some() {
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

    /// 标注模式下的鼠标：左键按下/拖动/松手都进会话（画画、挪活动图案、拉手柄、文字落点
    /// 都由会话的路由管），右键定稿活动图案、收尾折线；中键仍是复位（只动缩放与不透明度，
    /// 不碰图）。双击在这里什么也不是——它会吃掉画画的点击。
    fn mouse_marking(&mut self, state: ElementState, button: MouseButton) -> Act {
        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                let now = Instant::now();
                let interval = Duration::from_millis(platform::double_click_ms());
                let double = self.last_click.take().is_some_and(|(t, from)| {
                    now.duration_since(t) <= interval
                        && dist(from, self.cursor) <= DOUBLE_CLICK_SLOP
                });
                let clicks = if double { 2 } else { 1 };
                self.last_click = (!double).then_some((now, self.cursor));
                let at = self.image_at(self.cursor);
                // 手柄命中容差：屏幕 10 像素换算进图像坐标，缩得越狠图内容差越大
                let tol = 10.0 / self.effective_zoom().max(0.01);
                let mods = GestureMods {
                    shift: self.mods.shift_key(),
                    ctrl: self.mods.control_key() || self.mods.super_key(),
                    space: false,
                };
                self.mark_from = Some(self.cursor);
                let Some(session) = self.session.as_mut() else {
                    return Act::Stay;
                };
                let raster = self
                    .raster
                    .get_or_insert_with(|| Box::new(Text::new_gray()));
                session.press_with_mods_and_base(
                    at,
                    tol,
                    mods,
                    clicks,
                    &mut **raster,
                    Some(self.pyramid.base()),
                );
                self.sync_ime();
                self.window.request_redraw();
            }
            (MouseButton::Left, ElementState::Released) => {
                self.mark_from = None;
                if let Some(session) = self.session.as_mut() {
                    session.release(self.pyramid.base());
                }
                self.window.request_redraw();
            }
            (MouseButton::Right, ElementState::Pressed) => {
                if let Some(session) = self.session.as_mut() {
                    session.right_click_with_base(self.pyramid.base());
                }
                self.sync_ime();
                self.window.request_redraw();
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

    /// 录入会话里的按键；吃掉了（归编辑）是 true，放给命令表是 false。
    /// Ctrl/Cmd 按着时一概不吃：撤销、保存这些组合键在录入中也得能用。
    ///（裸 Esc 在查表之前的拦截里就处理了，到不了这里。）
    fn text_key(&mut self, key: &winit::keyboard::Key<&str>) -> bool {
        use winit::keyboard::{Key, NamedKey};
        let command = self.mods.control_key() || self.mods.super_key();
        let shift = self.mods.shift_key();
        if self.mods.alt_key() {
            return false;
        }
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        if !session.text_editing() {
            return false;
        }
        let raster = self
            .raster
            .get_or_insert_with(|| Box::new(Text::new_gray()));
        if command {
            if let Key::Character(text) = key {
                match text.to_ascii_lowercase().as_str() {
                    "a" => {
                        session.text_select_all();
                        return true;
                    }
                    "c" => {
                        if let Some(sel) = session.text_copy() {
                            let owner = platform::native_handle(&self.window);
                            let _ = clipboard::put_text(owner, &sel);
                        }
                        return true;
                    }
                    "x" => {
                        if let Some(sel) = session.text_cut(&mut **raster) {
                            let owner = platform::native_handle(&self.window);
                            let _ = clipboard::put_text(owner, &sel);
                        }
                        return true;
                    }
                    "v" => {
                        let owner = platform::native_handle(&self.window);
                        if let Ok(Some(txt)) = clipboard::get_text(owner) {
                            session.text_paste(&txt, &mut **raster);
                        }
                        return true;
                    }
                    _ => {}
                }
            }
            return false;
        }
        let tk = match key {
            // 组合中的键被输入法吃掉（Process），这里只看到编辑键与字符
            Key::Named(NamedKey::Process) => return true,
            Key::Named(NamedKey::Backspace) => Some(TextKey::Backspace),
            Key::Named(NamedKey::Delete) => Some(TextKey::Delete),
            Key::Named(NamedKey::ArrowLeft) => Some(TextKey::Left),
            Key::Named(NamedKey::ArrowRight) => Some(TextKey::Right),
            Key::Named(NamedKey::ArrowUp) => Some(TextKey::Up),
            Key::Named(NamedKey::ArrowDown) => Some(TextKey::Down),
            Key::Named(NamedKey::Home) => Some(TextKey::Home),
            Key::Named(NamedKey::End) => Some(TextKey::End),
            // 多行文字：回车是换行（定稿靠点别处、右键或 Esc——与看图窗口一致）
            Key::Named(NamedKey::Enter) => Some(TextKey::Enter),
            _ => None,
        };
        if let Some(tk) = tk {
            return session.text_key_ext(tk, shift, &mut **raster);
        }
        if let Key::Character(text) = key {
            if !text.chars().any(|c| c.is_control()) {
                session.text_insert(text, &mut **raster);
                return true;
            }
        }
        // 其余键（数字、字母快捷键）在录入时统统让位给文字
        !matches!(key, Key::Named(NamedKey::Tab))
    }

    /// 输入法的事件：未定稿的镜像进蒙版、定稿的写进正文。`Enabled`/`Disabled` 只是状态通报。
    fn ime_event(&mut self, ime: winit::event::Ime) {
        use winit::event::Ime;
        if !self.session.as_ref().is_some_and(|s| s.text_editing()) {
            return;
        }
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match ime {
            Ime::Preedit(text, _) => {
                session.text_preedit(&text);
                let raster = self
                    .raster
                    .get_or_insert_with(|| Box::new(Text::new_gray()));
                session.retext(&mut **raster);
            }
            Ime::Commit(text) => {
                session.text_preedit("");
                let raster = self
                    .raster
                    .get_or_insert_with(|| Box::new(Text::new_gray()));
                session.text_insert(&text, &mut **raster);
            }
            Ime::Enabled | Ime::Disabled => {}
        }
        self.window.request_redraw();
    }

    /// 输入法跟着文字录入开关：录入开着才允许，免得别处打字弹出候选窗。
    fn sync_ime(&self) {
        let editing = self.session.as_ref().is_some_and(|s| s.text_editing());
        self.window.set_ime_allowed(editing);
    }

    /// 光标跟着模式与工具走：模态全靠它与边框指示（贴图没有标题栏）。
    fn update_cursor(&self) {
        use winit::window::CursorIcon;
        let cursor = match &self.session {
            None => CursorIcon::Default,
            Some(session) if session.tool() == crate::annotate::Tool::Text => CursorIcon::Text,
            Some(_) => CursorIcon::Crosshair,
        };
        self.window.set_cursor(cursor);
    }

    /// 会话非空就铺平烘焙进位图（一步整图快照撤销，撤销一步退回标注前）；
    /// 空会话直接收掉，不留痕迹。返回是否发生了烘焙。
    fn flatten_session(&mut self) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        session.refresh_magnifier(self.pyramid.base());
        session.finalize_with_base(self.pyramid.base());
        let Some(flattened) = session.flatten() else {
            return false;
        };
        self.reshape(move |base| {
            pikna_raster::annotate_sheet_framed(
                base,
                &flattened.patches,
                flattened.ink.as_ref().map(|(x, y, b)| (*x, *y, b)),
                flattened.frame,
            )
        });
        true
    }

    /// 会话撤销一步（笔笔粒度）；没什么可撤是 `false`（调用方退位图快照栈）。
    fn session_undo(&mut self) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        if !session.undo_with_base(Some(self.pyramid.base())) {
            return false;
        }
        // 撤销可能把文字活动图案翻回来：按当前字号重栅格化（与看图面板同一章法）
        if let Some(raster) = self.raster.as_mut() {
            session.retext(&mut **raster);
        }
        true
    }

    /// 位图整体变形（旋转、翻转）：会话先铺平烘焙（它的坐标系要没了），变形后
    /// 还在标注模式就按新尺寸重开一个空会话——用户感觉不到模式断过。
    fn reshape_keeping_session(&mut self, change: impl FnOnce(&Bitmap) -> Bitmap) {
        let annotating = self.session.is_some();
        self.flatten_session();
        self.reshape(change);
        if annotating {
            let base = self.pyramid.base();
            self.session = Some(Session::new((base.w, base.h)));
        }
    }

    /// 进/出标注模式。进来按位图尺寸开新会话；出去把会话铺平烘焙进位图
    /// （一步撤销），工具与颜色粗细随会话一起去——再进来是全新的一套。
    fn toggle_annotate(&mut self) {
        if self.session.is_some() {
            self.flatten_session();
            self.session = None;
        } else {
            let base = self.pyramid.base();
            self.session = Some(Session::new((base.w, base.h)));
        }
        self.sync_ime();
        self.update_cursor();
        // 进出模式时按下/拖动的残迹清掉，免得模式外的拖动状态漏进模式里
        self.press = None;
        self.moving = None;
        self.mark_from = None;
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
    /// 标注模式里反过来：滚轮走当前工具的参数梯子（与看图窗口一致），Ctrl+滚轮才是缩放，
    /// 不透明度让位（PageUp/PageDown 在两个模式里都照样调）。
    fn wheel(&mut self, delta: MouseScrollDelta) {
        let notches = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / PIXELS_PER_NOTCH,
        };
        let command = self.mods.control_key() || self.mods.super_key();
        if self.session.is_some() {
            if command {
                self.zoom_by(notches, self.cursor);
                return;
            }
            // 滚轮事件碎，攒够一格才动一档（与看图面板的轮子同一章法）
            self.wheel += notches;
            let steps = self.wheel.trunc() as i32;
            self.wheel -= steps as f64;
            if steps != 0 {
                if let Some(session) = self.session.as_mut() {
                    let raster = self
                        .raster
                        .get_or_insert_with(|| Box::new(Text::new_gray()));
                    session.param_step_text(steps, &mut **raster);
                }
                self.window.request_redraw();
            }
            return;
        }
        if command {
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

    fn paint(&mut self, border: bool) {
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
        // 标注会话：马赛克补丁、墨水覆盖层、活动图案的 scratch 预览走与主图同一个
        // 坐标换算的管线（任何倍率下笔都压着底下的图，半透明按 source-over 合成）；
        // 矢量装饰（折线、马赛克橡皮筋、手柄、文字光标）屏幕空间直绘
        if let Some(session) = &self.session {
            let place = Placement {
                ox: 0.0,
                oy: 0.0,
                zoom,
            };
            // `session.ink_layer()` holds all committed patches, magnifiers, strokes, text, and
            // erasers in exact chronological z-order. Only composite active pending preview on top.
            pikna_raster::draw_overlay(
                &mut buf,
                w,
                h,
                session.ink_layer(),
                (0, 0),
                place,
                Quality::Good,
            );
            if let Some((mx, my, mpatch)) = session.pending_magnifier_patch(base) {
                pikna_raster::draw_overlay(
                    &mut buf,
                    w,
                    h,
                    &mpatch,
                    (mx as i32, my as i32),
                    place,
                    Quality::Good,
                );
            }
            if let Some((ox, oy, scratch)) = session.pending_scratch() {
                pikna_raster::draw_overlay(
                    &mut buf,
                    w,
                    h,
                    &scratch,
                    (ox, oy),
                    place,
                    Quality::Good,
                );
            }
            let mut c =
                crate::ui::canvas::Canvas::with_theme(&mut buf, w, h, &crate::ui::theme::DARK);
            let xy = |p: (f64, f64)| ((p.0 * zoom).round() as i32, (p.1 * zoom).round() as i32);
            // Open polyline segments plus live rubber-band to cursor.
            if let Some(points) = session.polyline_so_far() {
                let thick = (session.width() as f64 * zoom).max(1.0).round() as usize;
                for pair in points.windows(2) {
                    c.line(xy(pair[0]), xy(pair[1]), thick, session.color());
                }
                if let Some(&last) = points.last() {
                    let cur = (self.cursor.0.round() as i32, self.cursor.1.round() as i32);
                    c.line(xy(last), cur, thick, session.color());
                }
            }
            // Area rubber-band preview (mosaic, blur, or area eraser rendered live).
            if let Some((kind, anchor, now)) = session.area_rubber_band() {
                let (x0, y0) = (anchor.0.min(now.0), anchor.1.min(now.1));
                let (x1, y1) = (anchor.0.max(now.0), anchor.1.max(now.1));
                let sx = (x0 * zoom).round() as i32;
                let sy = (y0 * zoom).round() as i32;
                let sw = ((x1 - x0) * zoom).round().max(1.0) as i32;
                let sh = ((y1 - y0) * zoom).round().max(1.0) as i32;
                let edge = match kind {
                    crate::annotate::AreaWireKind::EraseRect
                    | crate::annotate::AreaWireKind::EraseEllipse => 0xFFE5_3935,
                    crate::annotate::AreaWireKind::BlurRect
                    | crate::annotate::AreaWireKind::BlurEllipse => 0xFF60_A5FA,
                    _ => 0xFF90_9090,
                };
                stroke_rect(&mut c, sx, sy, sw, sh, edge);
            }
            // Dashed rotated selection frame for active Text & Area annotations.
            if let Some(corners) = session.pending_dashed_corners() {
                for i in 0..4 {
                    draw_dashed_line(&mut c, xy(corners[i]), xy(corners[(i + 1) % 4]));
                }
            }
            // High-contrast rotation stem & handles matching the main viewer.
            let stem_img = 22.0 / zoom.max(0.01);
            if let Some((base_pt, top_pt)) = session.pending_rotate_stem(stem_img) {
                c.line(xy(base_pt), xy(top_pt), 3, 0xFFFF_FFFF);
                c.line(xy(base_pt), xy(top_pt), 1, 0xFF20_80F0);
            }
            for (kind, handle) in session.pending_handles_meta(stem_img) {
                let (hx, hy) = xy(handle);
                match kind {
                    HandleKind::Rotate => {
                        fill_disc(&mut c, hx, hy, 5.2, 0xFF20_80F0);
                        fill_disc(&mut c, hx, hy, 3.3, 0xFFFF_FFFF);
                    }
                    HandleKind::MagSource => {
                        let s: i32 = 7;
                        c.fill_rect(hx - s / 2, hy - s / 2, s as usize, s as usize, 0xFFFF_6D00);
                        stroke_rect(&mut c, hx - s / 2, hy - s / 2, s, s, 0xFF00_0000);
                    }
                    _ => {
                        let s: i32 = 7;
                        c.fill_rect(hx - s / 2, hy - s / 2, s as usize, s as usize, 0xFFFF_FFFF);
                        stroke_rect(&mut c, hx - s / 2, hy - s / 2, s, s, 0xFF20_80F0);
                    }
                }
            }
            // 文字光标：细细一根竖线；输入法的候选窗贴在它那一小块
            if session.text_editing() {
                if let Some((x, y)) = session.text_caret_hint() {
                    let sx = (x * zoom).round() as i32;
                    let sy = (y * zoom).round() as i32;
                    let ch = (f64::from(session.font_size()) * zoom * 1.25)
                        .round()
                        .max(6.0) as usize;
                    c.fill_rect(sx, sy, 1, ch, 0xFFFF_FFFF);
                    self.window.set_ime_cursor_area(
                        PhysicalPosition::new(sx, sy),
                        PhysicalSize::new(1u32, ch.max(1) as u32),
                    );
                }
            }
            // Brush ring preview for freehand brush tools.
            if session.shows_brush_ring() {
                let radius = session.width() as f64 / 2.0 * zoom;
                let color = if matches!(
                    session.tool(),
                    crate::annotate::Tool::Eraser | crate::annotate::Tool::Mosaic
                ) {
                    0xFFFF_FFFF
                } else {
                    session.color()
                };
                crate::ui::canvas::ring(
                    &mut c,
                    self.cursor.0.round() as i32,
                    self.cursor.1.round() as i32,
                    radius + 1.0,
                    0x9900_0000,
                );
                crate::ui::canvas::ring(
                    &mut c,
                    self.cursor.0.round() as i32,
                    self.cursor.1.round() as i32,
                    radius,
                    color,
                );
            }
        }
        if border {
            let color = if self.session.is_some() {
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

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// 细线矩形框（马赛克橡皮筋与活动图案手柄的边）。
fn stroke_rect(c: &mut crate::ui::canvas::Canvas, x: i32, y: i32, w: i32, h: i32, color: u32) {
    c.fill_rect(x, y, w.max(1) as usize, 1, color);
    c.fill_rect(x, y + h - 1, w.max(1) as usize, 1, color);
    c.fill_rect(x, y, 1, h.max(1) as usize, color);
    c.fill_rect(x + w - 1, y, 1, h.max(1) as usize, color);
}

fn draw_dashed_line(c: &mut crate::ui::canvas::Canvas, a: (i32, i32), b: (i32, i32)) {
    let dx = (b.0 - a.0) as f64;
    let dy = (b.1 - a.1) as f64;
    let len = dx.hypot(dy);
    if len < 1.0 {
        return;
    }
    let step = 5.0;
    let mut t = 0.0;
    let mut white = true;
    while t < len {
        let t1 = (t + step).min(len);
        let p0 = (
            (a.0 as f64 + dx * t / len).round() as i32,
            (a.1 as f64 + dy * t / len).round() as i32,
        );
        let p1 = (
            (a.0 as f64 + dx * t1 / len).round() as i32,
            (a.1 as f64 + dy * t1 / len).round() as i32,
        );
        c.line(p0, p1, 1, if white { 0xFFFF_FFFF } else { 0xFF1A_1A1A });
        t += step;
        white = !white;
    }
}

fn fill_disc(c: &mut crate::ui::canvas::Canvas, cx: i32, cy: i32, r: f32, color: u32) {
    let x0 = (cx as f32 - r - 1.0).floor() as i32;
    let y0 = (cy as f32 - r - 1.0).floor() as i32;
    let side = ((r + 1.0) * 2.0).ceil() as usize;
    let mut mask = vec![0u8; side * side];
    for yy in 0..side {
        for xx in 0..side {
            let px = (x0 + xx as i32) as f32;
            let py = (y0 + yy as i32) as f32;
            let d = (px - cx as f32).hypot(py - cy as f32);
            mask[yy * side + xx] = ((r + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    c.blit_mask(x0, y0, side, side, &mask, color);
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
