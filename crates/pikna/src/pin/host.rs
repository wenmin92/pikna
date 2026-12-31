//! Pin host process (`pikna __pin`): hosts one or more borderless topmost pin windows.
//!
//! Each pin keeps its clean base bitmap (`clean_base`) and a persistent, non-destructive
//! `PinAnnotate` scene (`ops` + undo/redo). Pressing `Space` (or `A`, or right-click → Annotate)
//! opens the exact same floating two-tier Snipaste annotation toolbar used by the viewer.
//! Exiting annotation mode, copying, saving, rotating/flipping, hiding/re-showing, or closing
//! and restoring a pin keeps every previously drawn annotation live and re-editable.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pikna_raster::{Bitmap, Placement, Pyramid, Quality};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::error::EventLoopError;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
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
use super::history;
use super::ipc::{self, IpcCmd};
use super::keys::{self, Cmd};
use super::launch::{HOST, READY};
use super::toolbar::{BarAction, PinContextMenu, PinToolbar};
use super::undo::PinSnapshot;
use super::{wire, Options, Pin};
use crate::annotate::{AnnotationScene, Dihedral, GestureMods};
use crate::app::{form_key, form_mods, PinAnnotate, PinOutcome};
use crate::encode::{self, Format};
use crate::guard;
use crate::i18n::{tr, tr_fmt};
use crate::platform::{self, clipboard, opacity, popup, Answer, FileFilter, MenuEntry, Request};
use crate::touch::{self, TouchMouse};
use crate::ui::canvas::Canvas;
use crate::ui::form::Event as FormEvent;
use crate::ui::menu::Outcome as MenuOutcome;
use crate::ui::text::Text;
use crate::ui::theme::{self, Theme};
use crate::view::{self, Rect, View, ZOOM_FACTOR};

const BACKDROP: u32 = 0xFF20_2020;
const BORDER_FOCUSED: u32 = 0xFF3B_82F6;
const BORDER_IDLE: u32 = 0xFF9A_A0A6;
const BORDER_MARK: u32 = 0xFFE5_3935;
const DRAG_SLOP: f64 = 4.0;
const DOUBLE_CLICK_SLOP: f64 = 4.0;
const PIXELS_PER_NOTCH: f64 = 40.0;
const HUD_DURATION: Duration = Duration::from_millis(1100);
#[cfg(windows)]
const WINDOW_LIMIT: u32 = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinHud {
    Zoom,
    Opacity,
    Reset,
}

const MENU_ANNOTATE: u32 = 1;
const MENU_SHOW_ANNO: u32 = 2;
const MENU_COPY: u32 = 3;
const MENU_SAVE: u32 = 4;
const MENU_THUMB: u32 = 5;
const MENU_TOP: u32 = 6;
const MENU_ROTATE_CW: u32 = 7;
const MENU_FLIP_H: u32 = 8;
const MENU_HIDE_ALL: u32 = 9;
const MENU_RESTORE: u32 = 10;
const MENU_CLOSE: u32 = 11;
const MENU_DESTROY: u32 = 12;
const MENU_COPY_TEXT: u32 = 13;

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
    let ipc_proxy = proxy.clone();
    let ipc_reg = ipc::serve(move |cmd| ipc_proxy.send_event(PinEvent::Ipc(cmd)).is_ok());
    let mut host = Host::new(pins, options, proxy, ipc_reg);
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

#[derive(Debug)]
pub enum PinEvent {
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    A11y(accesskit_winit::Event),
    Ipc(IpcCmd),
}

#[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
impl From<accesskit_winit::Event> for PinEvent {
    fn from(ev: accesskit_winit::Event) -> Self {
        PinEvent::A11y(ev)
    }
}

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

fn say(text: &str) {
    let _ = writeln!(io::stderr(), "pikna: {text}");
}

fn announce_ready() {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{READY}");
    let _ = out.flush();
}

struct Host {
    waiting: Vec<Pin>,
    options: Options,
    started: bool,
    context: Option<Context<OwnedDisplayHandle>>,
    pins: HashMap<WindowId, Shown>,
    failure: Option<String>,
    proxy: winit::event_loop::EventLoopProxy<PinEvent>,
    _ipc_reg: Option<ipc::Registration>,
    toolbar: PinToolbar,
    menu: PinContextMenu,
    active_anno: Option<WindowId>,
    active_menu: Option<WindowId>,
    toolbar_dirty: bool,
    toolbar_reposition: bool,
    theme: Theme,
    font_px: u32,
    text: Text,
}

impl Host {
    fn new(
        pins: Vec<Pin>,
        options: Options,
        proxy: winit::event_loop::EventLoopProxy<PinEvent>,
        ipc_reg: Option<ipc::Registration>,
    ) -> Self {
        Self {
            waiting: pins,
            options,
            started: false,
            context: None,
            pins: HashMap::new(),
            failure: None,
            proxy,
            _ipc_reg: ipc_reg,
            toolbar: PinToolbar::new(),
            menu: PinContextMenu::new(),
            active_anno: None,
            active_menu: None,
            toolbar_dirty: false,
            toolbar_reposition: false,
            theme: theme::DARK,
            font_px: 14,
            text: Text::new_gray(),
        }
    }

    fn fail(&mut self, el: &ActiveEventLoop, why: String) {
        say(&why);
        self.failure = Some(why);
        el.exit();
    }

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
                &mut self.text,
                self.font_px,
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
        self.context = Some(context);
        if self.pins.is_empty() {
            let why = first_error.unwrap_or_else(|| tr("没有要贴的图").to_string());
            return self.fail(el, why);
        }
        announce_ready();
    }

    fn open_ipc_pins(&mut self, el: &ActiveEventLoop, pins: Vec<Pin>, options: Options) {
        let Some(context) = &self.context else {
            return;
        };
        let area = platform::new_window_area(el.primary_monitor());
        let icon = platform::appicon::load().window;
        let base_idx = self.pins.len();
        for (offset, pin) in pins.into_iter().enumerate() {
            if let Ok(shown) = open_one(
                el,
                context,
                &options,
                pin,
                (base_idx + offset, area),
                icon.clone(),
                self.proxy.clone(),
                &mut self.text,
                self.font_px,
            ) {
                self.pins.insert(shown.window.id(), shown);
            }
        }
    }

    fn toggle_hide_all(&mut self) {
        let any_visible = self.pins.values().any(|s| !s.hidden_by_toggle);
        if any_visible {
            if let Some(id) = self.active_anno.take() {
                if let Some(s) = self.pins.get_mut(&id) {
                    s.commit_and_exit_annotate();
                }
            }
            self.toolbar.hide();
            self.menu.close();
            self.active_menu = None;
            for shown in self.pins.values_mut() {
                shown.hidden_by_toggle = true;
                shown.window.set_visible(false);
            }
        } else {
            for shown in self.pins.values_mut() {
                shown.hidden_by_toggle = false;
                shown.window.set_visible(true);
                shown.restyle();
                shown.window.request_redraw();
            }
        }
    }

    fn restore_closed(&mut self, el: &ActiveEventLoop) {
        if let Some(pin) = history::pop_latest() {
            self.open_ipc_pins(el, vec![pin], self.options);
        }
    }

    fn enter_annotate_for(&mut self, id: WindowId) {
        if self.active_anno == Some(id) {
            return;
        }
        if let Some(prev) = self.active_anno.take() {
            if let Some(s) = self.pins.get_mut(&prev) {
                s.commit_and_exit_annotate();
            }
        }
        if let Some(shown) = self.pins.get_mut(&id) {
            shown.enter_annotate();
            self.active_anno = Some(id);
            self.toolbar_dirty = true;
            self.toolbar_reposition = true;
            shown.window.request_redraw();
        }
    }

    fn exit_annotate_for(&mut self, id: WindowId, commit: bool) {
        if let Some(shown) = self.pins.get_mut(&id) {
            if commit {
                shown.commit_and_exit_annotate();
            } else {
                shown.discard_and_exit_annotate();
            }
            shown.window.request_redraw();
        }
        if self.active_anno == Some(id) {
            self.active_anno = None;
            self.toolbar.hide();
        }
    }

    fn apply_pin_act(&mut self, el: &ActiveEventLoop, id: WindowId, act: Act) {
        match act {
            Act::Stay => {}
            Act::Close => {
                if self.active_anno == Some(id) {
                    self.exit_annotate_for(id, true);
                }
                if self.active_menu == Some(id) {
                    self.menu.close();
                    self.active_menu = None;
                }
                if let Some(shown) = self.pins.remove(&id) {
                    history::push(shown.to_pin());
                }
            }
            Act::Destroy => {
                if self.active_anno == Some(id) {
                    self.active_anno = None;
                    self.toolbar.hide();
                }
                if self.active_menu == Some(id) {
                    self.menu.close();
                    self.active_menu = None;
                }
                self.pins.remove(&id);
            }
            Act::CloseAll => {
                self.active_anno = None;
                self.active_menu = None;
                self.toolbar.hide();
                self.menu.close();
                self.pins.clear();
            }
            Act::EnterAnnotate => self.enter_annotate_for(id),
            Act::ExitAnnotate(commit) => self.exit_annotate_for(id, commit),
            Act::OpenMenu(at_screen) => self.open_context_menu(el, id, at_screen),
            Act::ToggleHideAll => self.toggle_hide_all(),
            Act::RestoreClosed => self.restore_closed(el),
        }
    }

    fn open_context_menu(&mut self, el: &ActiveEventLoop, id: WindowId, at_screen: (i32, i32)) {
        let Some(shown) = self.pins.get(&id) else {
            return;
        };
        let has_anno = shown.anno.has_annotations();
        let has_text = shown.anno.annotation_text().is_some();
        let mut entries = vec![
            MenuEntry::Item {
                id: MENU_ANNOTATE,
                label: Cow::Owned(format!("{}\tSpace", tr("标注"))),
                checked: shown.annotating,
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_SHOW_ANNO,
                label: Cow::Borrowed(tr("显示标注")),
                checked: shown.annotations_visible,
                enabled: has_anno,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                id: MENU_COPY,
                label: Cow::Owned(format!("{}\tCtrl+C", tr("复制图像"))),
                checked: false,
                enabled: true,
            },
        ];
        if has_text {
            entries.push(MenuEntry::Item {
                id: MENU_COPY_TEXT,
                label: Cow::Borrowed(tr("复制标注文字")),
                checked: false,
                enabled: true,
            });
        }
        entries.extend([
            MenuEntry::Item {
                id: MENU_SAVE,
                label: Cow::Owned(format!("{}\tCtrl+S", tr("另存为…"))),
                checked: false,
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_THUMB,
                label: Cow::Owned(format!("{}\tM", tr("缩略图"))),
                checked: shown.thumbnail.is_some(),
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_TOP,
                label: Cow::Owned(format!("{}\tT", tr("窗口置顶"))),
                checked: shown.on_top,
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_ROTATE_CW,
                label: Cow::Owned(format!("{}\tR", tr("向右旋转"))),
                checked: false,
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_FLIP_H,
                label: Cow::Owned(format!("{}\tH", tr("水平翻转"))),
                checked: false,
                enabled: true,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                id: MENU_HIDE_ALL,
                label: Cow::Owned(format!("{}\tAlt+F3", tr("隐藏贴图"))),
                checked: false,
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_RESTORE,
                label: Cow::Owned(format!("{}\tCtrl+Shift+F3", tr("恢复已关贴图"))),
                checked: false,
                enabled: true,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                id: MENU_CLOSE,
                label: Cow::Owned(format!("{}\tEsc", tr("关闭贴图"))),
                checked: false,
                enabled: true,
            },
            MenuEntry::Item {
                id: MENU_DESTROY,
                label: Cow::Owned(format!("{}\tShift+Esc", tr("销毁贴图"))),
                checked: false,
                enabled: true,
            },
        ]);
        self.active_menu = Some(id);
        self.menu.open(
            el,
            &shown.window,
            at_screen,
            &entries,
            &self.theme,
            &mut self.text,
            self.font_px,
        );
    }

    fn run_menu_choice(&mut self, el: &ActiveEventLoop, id: WindowId, choice: u32) {
        let act = match choice {
            MENU_ANNOTATE => Act::EnterAnnotate,
            MENU_SHOW_ANNO => {
                if let Some(s) = self.pins.get_mut(&id) {
                    s.annotations_visible = !s.annotations_visible;
                    s.window.request_redraw();
                }
                Act::Stay
            }
            MENU_COPY => {
                if let Some(s) = self.pins.get(&id) {
                    s.copy(false);
                }
                Act::Stay
            }
            MENU_COPY_TEXT => {
                if let Some(s) = self.pins.get(&id) {
                    if let Some(txt) = s.anno.annotation_text() {
                        let owner = platform::native_handle(&s.window);
                        let _ = clipboard::put_text(owner, &txt);
                    }
                }
                Act::Stay
            }
            MENU_SAVE => {
                if let Some(s) = self.pins.get(&id) {
                    s.save(false);
                }
                Act::Stay
            }
            MENU_THUMB => {
                if let Some(s) = self.pins.get_mut(&id) {
                    s.toggle_thumbnail(s.centre());
                }
                Act::Stay
            }
            MENU_TOP => {
                if let Some(s) = self.pins.get_mut(&id) {
                    s.toggle_top();
                }
                Act::Stay
            }
            MENU_ROTATE_CW => {
                if let Some(s) = self.pins.get_mut(&id) {
                    s.apply_dihedral(Dihedral::RotateCw);
                }
                Act::Stay
            }
            MENU_FLIP_H => {
                if let Some(s) = self.pins.get_mut(&id) {
                    s.apply_dihedral(Dihedral::FlipH);
                }
                Act::Stay
            }
            MENU_HIDE_ALL => Act::ToggleHideAll,
            MENU_RESTORE => Act::RestoreClosed,
            MENU_CLOSE => Act::Close,
            MENU_DESTROY => Act::Destroy,
            _ => Act::Stay,
        };
        self.apply_pin_act(el, id, act);
    }
}

impl ApplicationHandler<PinEvent> for Host {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.open_all(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.menu.owns(id) {
            let outcome = self.menu.handle_event(event, &self.theme, &mut self.text);
            match outcome {
                MenuOutcome::Stay => {}
                MenuOutcome::Close => self.active_menu = None,
                MenuOutcome::Chosen(choice) => {
                    if let Some(target) = self.active_menu.take() {
                        self.run_menu_choice(el, target, choice);
                    }
                }
            }
            if self.pins.is_empty() {
                el.exit();
            }
            return;
        }

        if let Some(role) = self.toolbar.role_of(id) {
            let Some(pin_id) = self.active_anno else {
                return;
            };
            let Some(shown) = self.pins.get_mut(&pin_id) else {
                return;
            };
            let ctrl =
                self.toolbar.ctrl_held() || shown.mods.control_key() || shown.mods.super_key();
            let bar_act = self.toolbar.handle_event(
                role,
                event,
                &mut shown.anno,
                &mut self.text,
                self.font_px,
            );
            let mut pin_act = Act::Stay;
            match bar_act {
                BarAction::None => {}
                BarAction::FormEvent(ev) => match shown.anno.on_event(ev, ctrl) {
                    PinOutcome::Stay => {
                        shown.sync_ime();
                        shown.window.request_redraw();
                    }
                    PinOutcome::Finish => pin_act = Act::ExitAnnotate(true),
                    PinOutcome::Discard => pin_act = Act::ExitAnnotate(false),
                    PinOutcome::Copy(bmp) => {
                        let _ = clipboard::prepare(&bmp).and_then(|img| {
                            clipboard::put_image(platform::native_handle(&shown.window), &img)
                        });
                    }
                    PinOutcome::Save(bmp) => shown.save_bitmap(&bmp),
                    PinOutcome::NudgeCursor(dx, dy) => shown.nudge_cursor(dx, dy),
                },
                BarAction::Key(kev, mods) => {
                    shown.toolbar_mods = mods;
                    pin_act = shown.handle_key_event(&kev);
                }
                BarAction::Ime(ime) => shown.ime_event(ime),
                BarAction::PopupAction => {
                    shown.window.request_redraw();
                }
                BarAction::MoreHover(open) => {
                    shown.anno.hover_more(open);
                }
                BarAction::SplitPopover(btn_id) => {
                    shown.anno.right_click_bar_id(btn_id);
                }
            }
            if shown.repositioned {
                shown.repositioned = false;
                self.toolbar_reposition = true;
            }
            self.toolbar_dirty = true;
            self.apply_pin_act(el, pin_id, pin_act);
            if self.pins.is_empty() {
                el.exit();
            }
            return;
        }

        let Some(shown) = self.pins.get_mut(&id) else {
            return;
        };
        shown.toolbar_mods = self.toolbar.mods();
        let moved_or_resized = matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_));
        shown.a11y.process_event(&shown.window, &event);
        let act = shown.handle(event, &self.options, &mut self.text, self.font_px);
        if self.active_anno == Some(id) {
            self.toolbar_dirty = true;
            if moved_or_resized || shown.repositioned {
                shown.repositioned = false;
                self.toolbar_reposition = true;
            }
        }
        self.apply_pin_act(el, id, act);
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

    fn user_event(&mut self, el: &ActiveEventLoop, event: PinEvent) {
        match event {
            #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
            PinEvent::A11y(ev) => self.on_a11y_event(ev),
            PinEvent::Ipc(IpcCmd::Open(pins, options)) => self.open_ipc_pins(el, pins, options),
            PinEvent::Ipc(IpcCmd::ToggleHide) => self.toggle_hide_all(),
            PinEvent::Ipc(IpcCmd::RestoreClosed) => self.restore_closed(el),
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        let mut hud_due: Option<Instant> = None;
        for shown in self.pins.values_mut() {
            if let Some((_, until)) = shown.hud {
                if now >= until {
                    shown.hud = None;
                    shown.window.request_redraw();
                } else {
                    hud_due = Some(hud_due.map_or(until, |cur| cur.min(until)));
                }
            }
        }
        if let Some(pin_id) = self.active_anno {
            if let Some(shown) = self.pins.get_mut(&pin_id) {
                if self.toolbar.tick_timers(now, &mut shown.anno) {
                    self.toolbar_dirty = true;
                }
                if self.toolbar_dirty {
                    let repo = self.toolbar_reposition;
                    self.toolbar_dirty = false;
                    self.toolbar_reposition = false;
                    self.toolbar.sync(
                        el,
                        &shown.window,
                        shown.on_top,
                        &mut shown.anno,
                        &mut self.text,
                        &self.theme,
                        self.font_px,
                        repo,
                    );
                }
            }
        }
        let next = match (self.toolbar.next_deadline(), hud_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(due) = next {
            el.set_control_flow(ControlFlow::WaitUntil(due));
        } else {
            el.set_control_flow(ControlFlow::Wait);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Stay,
    Close,
    Destroy,
    CloseAll,
    EnterAnnotate,
    ExitAnnotate(bool),
    OpenMenu((i32, i32)),
    ToggleHideAll,
    RestoreClosed,
}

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

#[allow(clippy::too_many_arguments)]
fn open_one(
    el: &ActiveEventLoop,
    context: &Context<OwnedDisplayHandle>,
    options: &Options,
    pin: Pin,
    place: (usize, Rect),
    icon: Option<Icon>,
    proxy: winit::event_loop::EventLoopProxy<PinEvent>,
    text: &mut Text,
    font_px: u32,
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
    popup::apply(&window);
    #[cfg(windows)]
    let _ = window.request_inner_size(PhysicalSize::new(size.0, size.1));
    let surface = Surface::new(context, window.clone())
        .map_err(|e| tr_fmt!("无法创建绘制表面：{e}", e = e))?;
    let a11y = crate::a11y::Host::new(el, &window, proxy, super::a11y::build);
    let clean_base = Arc::new(pin.bitmap);
    let anno = PinAnnotate::new(clean_base.clone(), pin.scene.as_ref());
    let clean_pyramid = Pyramid::new((*clean_base).clone());
    let shown_pyramid = if anno.has_annotations() {
        Pyramid::new(anno.render_composite(false))
    } else {
        Pyramid::new((*clean_base).clone())
    };
    let mut shown = Shown {
        a11y,
        window,
        surface,
        title: pin.title,
        clean_base,
        clean_pyramid,
        shown_pyramid,
        anno,
        annotating: false,
        annotations_visible: true,
        entry_snapshot: None,
        hidden_by_toggle: false,
        zoom,
        thumbnail: None,
        opacity,
        on_top: options.on_top,
        focused: false,
        mods: ModifiersState::empty(),
        toolbar_mods: ModifiersState::empty(),
        cursor: (0.0, 0.0),
        press: None,
        moving: None,
        last_click: None,
        wheel: 0.0,
        touch: TouchMouse::default(),
        space_held: false,
        space_used: false,
        last_edit_was_dihedral: false,
        repositioned: false,
        hud: None,
        undo: super::undo::Undo::new(),
    };
    shown.paint(options.border, text, font_px);
    shown.window.set_visible(true);
    shown.restyle();
    if crate::a11y::HOST_ACTIVE {
        let snap = shown.a11y_snap();
        shown.a11y.sync(snap);
    }
    Ok(shown)
}

struct Shown {
    a11y: crate::a11y::Host<super::a11y::PinSnap, ()>,
    window: Rc<Window>,
    surface: Surface<OwnedDisplayHandle, Rc<Window>>,
    title: String,
    clean_base: Arc<Bitmap>,
    clean_pyramid: Pyramid,
    shown_pyramid: Pyramid,
    anno: PinAnnotate,
    annotating: bool,
    annotations_visible: bool,
    entry_snapshot: Option<AnnotationScene>,
    hidden_by_toggle: bool,
    zoom: f64,
    thumbnail: Option<f64>,
    opacity: u8,
    on_top: bool,
    focused: bool,
    mods: ModifiersState,
    toolbar_mods: ModifiersState,
    cursor: (f64, f64),
    press: Option<(f64, f64)>,
    moving: Option<(f64, f64)>,
    last_click: Option<(Instant, (f64, f64))>,
    wheel: f64,
    touch: TouchMouse,
    space_held: bool,
    space_used: bool,
    last_edit_was_dihedral: bool,
    repositioned: bool,
    hud: Option<(PinHud, Instant)>,
    undo: super::undo::Undo,
}

impl Shown {
    fn effective_mods(&self) -> ModifiersState {
        self.mods | self.toolbar_mods
    }

    fn show_hud(&mut self, kind: PinHud) {
        self.hud = Some((kind, Instant::now() + HUD_DURATION));
        self.window.request_redraw();
    }
    fn natural(&self) -> (usize, usize) {
        (self.clean_base.w, self.clean_base.h)
    }

    fn a11y_snap(&self) -> super::a11y::PinSnap {
        let (w, h) = self.natural();
        super::a11y::PinSnap {
            title: self.window.title(),
            w,
            h,
        }
    }

    fn to_pin(&self) -> Pin {
        let scene = self.anno.snapshot_scene();
        let mut pin = Pin::new((*self.clean_base).clone(), self.title.clone());
        pin.at = self.window.outer_position().ok().map(|p| (p.x, p.y));
        pin.zoom = Some(self.zoom);
        pin.opacity = Some(self.opacity);
        pin.scene = (!scene.is_empty()).then_some(scene);
        pin
    }

    fn view(&self) -> View {
        View {
            ox: 0.0,
            oy: 0.0,
            zoom: self.effective_zoom(),
        }
    }

    fn effective_zoom(&self) -> f64 {
        let size = self.window.inner_size();
        (size.width as f64 / self.clean_base.w.max(1) as f64)
            .max(size.height as f64 / self.clean_base.h.max(1) as f64)
    }

    fn enter_annotate(&mut self) {
        self.entry_snapshot = Some(self.anno.snapshot_scene());
        self.annotating = true;
        self.annotations_visible = true;
        self.last_edit_was_dihedral = false;
        self.press = None;
        self.moving = None;
        self.sync_ime();
        self.update_cursor();
        if (self.effective_zoom() - 1.0).abs() > 1e-3 {
            self.show_hud(PinHud::Zoom);
        }
        self.window.request_redraw();
    }

    fn commit_and_exit_annotate(&mut self) {
        self.anno.commit_pending();
        self.entry_snapshot = None;
        self.annotating = false;
        self.space_held = false;
        self.space_used = false;
        self.rebuild_shown();
        self.sync_ime();
        self.update_cursor();
        if (self.effective_zoom() - 1.0).abs() > 1e-3 {
            self.show_hud(PinHud::Zoom);
        }
        self.window.request_redraw();
    }

    fn discard_and_exit_annotate(&mut self) {
        if let Some(prev) = self.entry_snapshot.take() {
            self.anno.restore_scene(self.clean_base.clone(), &prev);
        }
        self.annotating = false;
        self.space_held = false;
        self.space_used = false;
        self.rebuild_shown();
        self.sync_ime();
        self.update_cursor();
        if (self.effective_zoom() - 1.0).abs() > 1e-3 {
            self.show_hud(PinHud::Zoom);
        }
        self.window.request_redraw();
    }

    fn rebuild_shown(&mut self) {
        self.shown_pyramid = if self.anno.has_annotations() {
            Pyramid::new(self.anno.render_composite(false))
        } else {
            Pyramid::new((*self.clean_base).clone())
        };
    }

    fn handle(
        &mut self,
        event: WindowEvent,
        options: &Options,
        text: &mut Text,
        font_px: u32,
    ) -> Act {
        match event {
            WindowEvent::CloseRequested => return Act::Close,
            WindowEvent::RedrawRequested => self.paint(options.border, text, font_px),
            WindowEvent::Resized(_) => self.window.request_redraw(),
            WindowEvent::Focused(focused) => {
                self.focused = focused;
                if !focused {
                    self.space_held = false;
                    self.mods = ModifiersState::empty();
                }
                self.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged {
                mut inner_size_writer,
                ..
            } => {
                let size = geom::window_size(self.natural(), self.zoom);
                let _ = inner_size_writer.request_inner_size(PhysicalSize::new(size.0, size.1));
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                if self.annotating {
                    let eff = self.effective_mods();
                    self.anno
                        .set_live_mods(eff.alt_key(), eff.shift_key(), self.space_held);
                    self.window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_moved((position.x, position.y));
            }
            WindowEvent::MouseInput { state, button, .. } => return self.mouse(state, button),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            WindowEvent::Touch(contact) => {
                for event in touch::as_mouse(&contact, &mut self.touch) {
                    let act = self.handle(event, options, text, font_px);
                    if !matches!(act, Act::Stay) {
                        return act;
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                if event.physical_key == PhysicalKey::Code(KeyCode::Space)
                    && event.state == ElementState::Released
                    && self.space_held
                {
                    let used = self.space_used;
                    self.space_held = false;
                    self.space_used = false;
                    if self.annotating && !used && !self.anno.wants_ime() {
                        return Act::ExitAnnotate(true);
                    }
                    return Act::Stay;
                }
                if event.state == ElementState::Pressed {
                    return self.handle_key_event(&event);
                }
            }
            WindowEvent::Ime(ime) => self.ime_event(ime),
            _ => {}
        }
        Act::Stay
    }

    fn handle_key_event(&mut self, event: &KeyEvent) -> Act {
        if self.annotating {
            if event.physical_key == PhysicalKey::Code(KeyCode::Space)
                && self.mods.is_empty()
                && !self.anno.wants_ime()
            {
                if !self.space_held {
                    self.space_held = true;
                    self.space_used = false;
                }
                return Act::Stay;
            }
            if event.logical_key.as_ref() == Key::Named(NamedKey::Escape) && self.mods.shift_key() {
                return Act::CloseAll;
            }
            if let Some(k) = form_key(&event.logical_key) {
                let mods = form_mods(
                    self.mods.shift_key(),
                    self.mods.control_key(),
                    self.mods.alt_key(),
                    self.mods.super_key(),
                    cfg!(target_os = "macos"),
                );
                if let Some(ev) = self.anno.canvas_event(k, mods) {
                    if ev != FormEvent::None {
                        let ctrl = self.mods.control_key() || self.mods.super_key();
                        match self.anno.on_event(ev, ctrl) {
                            PinOutcome::Stay => {}
                            PinOutcome::Finish => return Act::ExitAnnotate(true),
                            PinOutcome::Discard => return Act::ExitAnnotate(false),
                            PinOutcome::Copy(bmp) => {
                                let _ = clipboard::prepare(&bmp).and_then(|img| {
                                    clipboard::put_image(
                                        platform::native_handle(&self.window),
                                        &img,
                                    )
                                });
                            }
                            PinOutcome::Save(bmp) => self.save_bitmap(&bmp),
                            PinOutcome::NudgeCursor(dx, dy) => self.nudge_cursor(dx, dy),
                        }
                    }
                    self.sync_ime();
                    self.update_cursor();
                    self.window.request_redraw();
                    return Act::Stay;
                }
                if k == crate::ui::form::Key::Escape && self.mods.is_empty() {
                    return Act::ExitAnnotate(true);
                }
            }
        }

        if let Some(cmd) =
            keys::command_for(&event.logical_key.as_ref(), self.mods, self.annotating)
        {
            return self.run(cmd);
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
            Cmd::Rotate(cw) => {
                self.apply_dihedral(if cw {
                    Dihedral::RotateCw
                } else {
                    Dihedral::RotateCcw
                });
            }
            Cmd::Flip(horizontal) => {
                self.apply_dihedral(if horizontal {
                    Dihedral::FlipH
                } else {
                    Dihedral::FlipV
                });
            }
            Cmd::Copy => self.copy(self.mods.control_key() && self.mods.shift_key()),
            Cmd::ToggleTop => self.toggle_top(),
            Cmd::Annotate => {
                if self.annotating {
                    return Act::ExitAnnotate(true);
                }
                return Act::EnterAnnotate;
            }
            Cmd::Undo => {
                if self.last_edit_was_dihedral && self.undo.can_undo() {
                    self.undo_change();
                    if !self.undo.can_undo() {
                        self.last_edit_was_dihedral = false;
                    }
                } else if self.anno.undo() {
                    self.rebuild_shown();
                    self.window.request_redraw();
                } else {
                    self.undo_change();
                }
            }
            Cmd::Redo => {
                if self.last_edit_was_dihedral && self.undo.can_redo() {
                    self.redo_change();
                } else if self.anno.redo() {
                    self.rebuild_shown();
                    self.window.request_redraw();
                } else if !self.anno.can_redo() {
                    self.redo_change();
                }
            }
            Cmd::Save => self.save(false),
            _ => {}
        }
        Act::Stay
    }

    fn apply_dihedral(&mut self, kind: Dihedral) {
        let before = PinSnapshot {
            clean_base: self.clean_base.clone(),
            scene: self.anno.snapshot_scene(),
        };
        self.undo.push(before);
        self.last_edit_was_dihedral = true;
        let next_bmp = Arc::new(match kind {
            Dihedral::RotateCw => self.clean_base.rotated_cw(),
            Dihedral::RotateCcw => self.clean_base.rotated_ccw(),
            Dihedral::FlipH => self.clean_base.flipped_h(),
            Dihedral::FlipV => self.clean_base.flipped_v(),
        });
        self.clean_base = next_bmp.clone();
        self.clean_pyramid = Pyramid::new((*next_bmp).clone());
        self.anno.transform_dihedral(kind, next_bmp);
        self.rebuild_shown();
        self.resize_window_to_base();
    }

    fn resize_window_to_base(&mut self) {
        let old = self.window.inner_size();
        let natural = self.natural();
        self.zoom = geom::clamp_zoom(natural, self.zoom);
        let new = geom::window_size(natural, self.zoom);
        if let Ok(pos) = self.window.outer_position() {
            let cx = i64::from(pos.x) + i64::from(old.width / 2);
            let cy = i64::from(pos.y) + i64::from(old.height / 2);
            let at = (
                (cx - i64::from(new.0 / 2)).clamp(i64::from(i32::MIN), i64::from(i32::MAX)),
                (cy - i64::from(new.1 / 2)).clamp(i64::from(i32::MIN), i64::from(i32::MAX)),
            );
            self.window
                .set_outer_position(PhysicalPosition::new(at.0 as i32, at.1 as i32));
        }
        let _ = self
            .window
            .request_inner_size(PhysicalSize::new(new.0, new.1));
        self.window.request_redraw();
    }

    fn undo_change(&mut self) {
        if !self.undo.can_undo() {
            return;
        }
        let now = PinSnapshot {
            clean_base: self.clean_base.clone(),
            scene: self.anno.snapshot_scene(),
        };
        if let Some(prev) = self.undo.undo(now) {
            self.clean_base = prev.clean_base.clone();
            self.clean_pyramid = Pyramid::new((*prev.clean_base).clone());
            self.anno.restore_scene(prev.clean_base, &prev.scene);
            self.rebuild_shown();
            self.resize_window_to_base();
        }
    }

    fn redo_change(&mut self) {
        if !self.undo.can_redo() {
            return;
        }
        let now = PinSnapshot {
            clean_base: self.clean_base.clone(),
            scene: self.anno.snapshot_scene(),
        };
        if let Some(after) = self.undo.redo(now) {
            self.clean_base = after.clean_base.clone();
            self.clean_pyramid = Pyramid::new((*after.clean_base).clone());
            self.anno.restore_scene(after.clean_base, &after.scene);
            self.rebuild_shown();
            self.resize_window_to_base();
        }
    }

    fn pointer_moved(&mut self, at: (f64, f64)) {
        self.cursor = at;
        if let Some(grab) = self.moving {
            self.follow(at, grab);
            return;
        }
        if let Some(from) = self.press {
            if dist(from, at) > DRAG_SLOP {
                self.press = None;
                self.last_click = None;
                if self.annotating && self.space_held {
                    self.space_used = true;
                }
                if cfg!(windows) && self.touch.is_down() {
                    self.moving = Some(from);
                    self.follow(at, from);
                } else {
                    let _ = self.window.drag_window();
                }
            }
            return;
        }
        if self.annotating {
            if self.space_held && self.anno.dragging() {
                self.space_used = true;
            }
            let view = self.view();
            let eff = self.effective_mods();
            let mods = GestureMods {
                shift: eff.shift_key(),
                ctrl: eff.control_key() || eff.super_key(),
                space: self.space_held,
            };
            self.anno
                .set_live_mods(eff.alt_key(), eff.shift_key(), self.space_held);
            self.anno.drag_to(at, &view, mods);
            let icon = if self.space_held && !self.anno.dragging() && !self.anno.wants_ime() {
                winit::window::CursorIcon::Grab
            } else {
                self.anno.cursor(at, &view)
            };
            self.window.set_cursor(icon);
            if self.anno.dragging() || self.anno.ring_visible() {
                self.window.request_redraw();
            }
        }
    }

    fn nudge_cursor(&mut self, dx: i32, dy: i32) {
        let nx = (self.cursor.0 + f64::from(dx)).max(0.0);
        let ny = (self.cursor.1 + f64::from(dy)).max(0.0);
        self.cursor = (nx, ny);
        let _ = self
            .window
            .set_cursor_position(PhysicalPosition::new(nx, ny));
        self.pointer_moved((nx, ny));
    }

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
        if self.annotating {
            match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => {
                    if self.space_held && !self.anno.wants_ime() {
                        self.space_used = true;
                        self.press = Some(self.cursor);
                        self.moving = None;
                        self.window.set_cursor(winit::window::CursorIcon::Grabbing);
                        return Act::Stay;
                    }
                    let now = Instant::now();
                    let interval = Duration::from_millis(platform::double_click_ms());
                    let double = self.last_click.take().is_some_and(|(t, from)| {
                        now.duration_since(t) <= interval
                            && dist(from, self.cursor) <= DOUBLE_CLICK_SLOP
                    });
                    let clicks = if double { 2 } else { 1 };
                    self.last_click = (!double).then_some((now, self.cursor));
                    let view = self.view();
                    let eff = self.effective_mods();
                    let mods = GestureMods {
                        shift: eff.shift_key(),
                        ctrl: eff.control_key() || eff.super_key(),
                        space: self.space_held,
                    };
                    if !self.anno.press(self.cursor, &view, mods, clicks) {
                        self.press = Some(self.cursor);
                        self.moving = None;
                    }
                    self.sync_ime();
                    self.window.request_redraw();
                }
                (MouseButton::Left, ElementState::Released) => {
                    if self.moving.take().is_some() || self.press.take().is_some() {
                        self.update_cursor();
                        return Act::Stay;
                    }
                    self.anno.release();
                    self.window.request_redraw();
                }
                (MouseButton::Right, ElementState::Pressed) => {
                    let consumed = self.anno.right_click();
                    self.sync_ime();
                    self.window.request_redraw();
                    if !consumed {
                        if let Ok(origin) = self.window.outer_position() {
                            return Act::OpenMenu((
                                origin.x + self.cursor.0.round() as i32,
                                origin.y + self.cursor.1.round() as i32,
                            ));
                        }
                    }
                }
                (MouseButton::Middle, ElementState::Pressed) => {
                    if self.anno.wants_ime() {
                        if let Ok(Some(txt)) = clipboard::get_text(0) {
                            self.anno.paste_clipboard_text(&txt);
                            self.window.request_redraw();
                        }
                    } else {
                        self.reset(self.cursor);
                    }
                }
                _ => {}
            }
            return Act::Stay;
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
                if self.press.take().is_some() {
                    self.last_click = Some((Instant::now(), self.cursor));
                }
            }
            (MouseButton::Right, ElementState::Pressed) => {
                if let Ok(origin) = self.window.outer_position() {
                    return Act::OpenMenu((
                        origin.x + self.cursor.0.round() as i32,
                        origin.y + self.cursor.1.round() as i32,
                    ));
                }
            }
            (MouseButton::Middle, ElementState::Pressed) => self.reset(self.cursor),
            _ => {}
        }
        Act::Stay
    }

    fn ime_event(&mut self, ime: Ime) {
        if !self.annotating || !self.anno.wants_ime() {
            return;
        }
        match ime {
            Ime::Preedit(text, _) => self.anno.ime_preedit(&text),
            Ime::Commit(text) => {
                self.anno.ime_preedit("");
                self.anno.ime_insert(&text);
            }
            Ime::Enabled | Ime::Disabled => {}
        }
        self.window.request_redraw();
    }

    fn sync_ime(&self) {
        self.window
            .set_ime_allowed(self.annotating && self.anno.wants_ime());
    }

    fn update_cursor(&self) {
        if !self.annotating {
            self.window.set_cursor(winit::window::CursorIcon::Default);
            return;
        }
        let view = self.view();
        self.window.set_cursor(self.anno.cursor(self.cursor, &view));
    }

    fn wheel(&mut self, delta: MouseScrollDelta) {
        let notches = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / PIXELS_PER_NOTCH,
        };
        let eff = self.effective_mods();
        let command = eff.control_key() || eff.super_key();
        if self.annotating {
            if command {
                self.zoom_by(notches, self.cursor);
                return;
            }
            if !self.anno.wheel(notches, eff.shift_key()) {
                self.zoom_by(notches, self.cursor);
                return;
            }
            self.window.request_redraw();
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

    fn centre(&self) -> (f64, f64) {
        let size = self.window.inner_size();
        (f64::from(size.width) / 2.0, f64::from(size.height) / 2.0)
    }

    fn zoom_by(&mut self, notches: f64, anchor: (f64, f64)) {
        let zoom = view::step_zoom_by(self.zoom, notches, ZOOM_FACTOR);
        self.zoom_to(zoom, anchor);
    }

    fn zoom_to(&mut self, zoom: f64, anchor: (f64, f64)) {
        self.zoom_within(zoom, anchor, false);
    }

    fn zoom_within(&mut self, zoom: f64, anchor: (f64, f64), in_view: bool) {
        let natural = self.natural();
        let zoom = geom::clamp_zoom(natural, zoom);
        if (zoom - self.zoom).abs() < 1e-9 {
            return;
        }
        let old = self.window.inner_size();
        let new = geom::window_size(natural, zoom);
        self.zoom = zoom;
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
        self.repositioned = true;
        self.show_hud(PinHud::Zoom);
    }

    fn reset(&mut self, anchor: (f64, f64)) {
        self.zoom_to(1.0, anchor);
        self.opacity = 100;
        self.apply_opacity();
        self.show_hud(PinHud::Reset);
    }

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

    fn change_opacity(&mut self, steps: i32) {
        self.opacity = geom::step_opacity(self.opacity, steps);
        self.apply_opacity();
        self.show_hud(PinHud::Opacity);
    }

    fn apply_opacity(&self) {
        let _ = opacity::set(&self.window, self.opacity);
    }

    fn restyle(&self) {
        popup::apply(&self.window);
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
        self.restyle();
    }

    fn copy(&self, force_shadow: bool) {
        let bmp = self.anno.render_composite(force_shadow);
        let owner = platform::native_handle(&self.window);
        let done = clipboard::prepare(&bmp).and_then(|image| clipboard::put_image(owner, &image));
        if let Err(why) = done {
            say(&tr_fmt!("无法复制到剪贴板：{why}", why = why));
        }
    }

    fn save(&self, force_shadow: bool) {
        let bmp = self.anno.render_composite(force_shadow);
        self.save_bitmap(&bmp);
    }

    fn save_bitmap(&self, bmp: &Bitmap) {
        let title = self.window.title();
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
            bmp,
            delay: Duration::ZERO,
        };
        let done = encode::encode(&[frame], Format::Png, &encode::Options::default())
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        if let Err(why) = done {
            say(&tr_fmt!("无法保存：{why}", why = why));
        }
    }

    fn paint(&mut self, border: bool, text: &mut Text, font_px: u32) {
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
        let zoom = (w as f64 / self.clean_base.w.max(1) as f64)
            .max(h as f64 / self.clean_base.h.max(1) as f64);
        buf.fill(BACKDROP);
        let pyr = if self.annotating || !self.annotations_visible {
            &self.clean_pyramid
        } else {
            &self.shown_pyramid
        };
        pikna_raster::draw(
            &mut buf,
            w,
            h,
            pyr,
            Placement {
                ox: 0.0,
                oy: 0.0,
                zoom,
            },
            Quality::Good,
        );
        if self.annotating {
            let view = View {
                ox: 0.0,
                oy: 0.0,
                zoom,
            };
            let cur = (self.cursor.0.round() as i32, self.cursor.1.round() as i32);
            let mut c = Canvas::with_theme(&mut buf, w, h, &theme::DARK);
            self.anno.paint(&mut c, &view, cur);
            if let Some(rect) = self.anno.ime_caret(&view) {
                self.window.set_ime_cursor_area(
                    PhysicalPosition::new(rect.x, rect.y),
                    PhysicalSize::new(rect.w.max(1) as u32, rect.h.max(1) as u32),
                );
            }
        }
        if let Some((kind, until)) = self.hud {
            if Instant::now() < until {
                let em = (f64::from(font_px) * self.window.scale_factor())
                    .round()
                    .max(10.0) as u32;
                let zoom_line = format!("{}: {}%", tr("大小"), (zoom * 100.0).round());
                let opac_line = format!("{}: {}%", tr("不透明度"), self.opacity);
                let mut c = Canvas::with_theme(&mut buf, w, h, &theme::DARK);
                match kind {
                    PinHud::Zoom => {
                        crate::ui::overlay::hud_badge(&mut c, text, em, (4, 4), &[&zoom_line]);
                    }
                    PinHud::Opacity => {
                        crate::ui::overlay::hud_badge(&mut c, text, em, (4, 4), &[&opac_line]);
                    }
                    PinHud::Reset => {
                        crate::ui::overlay::hud_badge(
                            &mut c,
                            text,
                            em,
                            (4, 4),
                            &[&zoom_line, &opac_line],
                        );
                    }
                }
            } else {
                self.hud = None;
            }
        }
        if border {
            let color = if self.annotating {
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
