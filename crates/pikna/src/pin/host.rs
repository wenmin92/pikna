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
use crate::guard;
use crate::i18n::{tr, tr_fmt};
use crate::platform::{self, clipboard, opacity, popup};
use crate::touch::{self, TouchMouse};
use crate::view::{self, Rect, ZOOM_FACTOR};

/// 画面之外（取整留下的缝）露出来的底色。
const BACKDROP: u32 = 0xFF20_2020;
/// 边框的颜色：窗口有键盘焦点时亮一点。
const BORDER_FOCUSED: u32 = 0xFF3B_82F6;
const BORDER_IDLE: u32 = 0xFF9A_A0A6;
/// 指针按下之后走出这么多像素才算拖动（之前松手是一次点击）。
const DRAG_SLOP: f64 = 4.0;
/// 两次点击的位置相差不超过这么多像素才算双击。
const DOUBLE_CLICK_SLOP: f64 = 4.0;
/// 触摸板按像素给的滚动量，多少算滚轮的一格。
const PIXELS_PER_NOTCH: f64 = 40.0;
/// 窗口一边最长这么多像素（Windows 默认的最大尺寸是屏幕那么大，贴得比屏幕大的图要放开）。
#[cfg(windows)]
const WINDOW_LIMIT: u32 = 16_384;

/// 窗口是不是一创建就显示：Windows 上是，其他系统先藏着、画好第一帧再显示（免得闪一下空白）。
///
/// Windows 里一显示窗口，winit 就把窗口样式重写成带标题栏的样子，系统随即（异步地）把比最小尺寸小的窗口撑大，
/// 之后再换回弹出窗口的样式也追不回来；创建时显示发生在改样式之前，窗口随后换成弹出窗口的样式再缩小，
/// 小图才能保持原大小（见 [`popup`]）。
const SHOW_AT_CREATION: bool = cfg!(windows);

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
    let mut host = Host::new(pins, options);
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

/// macOS 上贴图进程不要 Dock 图标，也不抢菜单栏。
#[cfg(target_os = "macos")]
fn build_loop() -> Result<EventLoop<()>, EventLoopError> {
    EventLoop::builder()
        .with_activation_policy(ActivationPolicy::Accessory)
        .build()
}

#[cfg(not(target_os = "macos"))]
fn build_loop() -> Result<EventLoop<()>, EventLoopError> {
    EventLoop::new()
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
}

impl Host {
    fn new(pins: Vec<Pin>, options: Options) -> Self {
        Self {
            waiting: pins,
            options,
            started: false,
            pins: HashMap::new(),
            failure: None,
        }
    }

    fn fail(&mut self, el: &ActiveEventLoop, why: String) {
        say(&why);
        self.failure = Some(why);
        el.exit();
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

impl ApplicationHandler for Host {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.open_all(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(shown) = self.pins.get_mut(&id) else {
            return;
        };
        match shown.handle(event, &self.options) {
            Act::Stay => {}
            Act::Close => {
                self.pins.remove(&id);
            }
            Act::CloseAll => self.pins.clear(),
        }
        if self.pins.is_empty() {
            el.exit();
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
        .with_visible(SHOW_AT_CREATION)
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
    // Windows 给带标题栏样式的窗口定了最小尺寸（约 126×39），小图贴出来会被撑大拉伸（见 `popup`）；
    // 换成弹出窗口的样式，再要一次大小（创建的那一刻窗口已经被撑过了）
    popup::apply(&window);
    #[cfg(windows)]
    let _ = window.request_inner_size(PhysicalSize::new(size.0, size.1));
    let surface = Surface::new(context, window.clone())
        .map_err(|e| tr_fmt!("无法创建绘制表面：{e}", e = e))?;
    let mut shown = Shown {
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
    };
    shown.paint(options.border);
    if !SHOW_AT_CREATION {
        shown.window.set_visible(true);
    }
    // 显示窗口时 winit 会按它自己的窗口标志把系统的窗口样式重写一遍，所以不透明度要在显示之后再设
    shown.restyle();
    Ok(shown)
}

/// 一个贴图窗口。
struct Shown {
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
}

impl Shown {
    fn natural(&self) -> (usize, usize) {
        let base = self.pyramid.base();
        (base.w, base.h)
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
                if let Some(cmd) = keys::command_for(&event.logical_key.as_ref(), self.mods) {
                    return self.run(cmd);
                }
            }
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
        }
        Act::Stay
    }

    // ───────────── 鼠标 ─────────────

    fn pointer_moved(&mut self, at: (f64, f64)) {
        self.cursor = at;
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

    /// 图变了样（转了、翻了）：换上新的图，窗口以原来的中心为准改成新的大小。
    fn reshape(&mut self, change: impl FnOnce(&Bitmap) -> Bitmap) {
        let old = self.window.inner_size();
        let next = change(self.pyramid.base());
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
        if border {
            let color = if self.focused {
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
