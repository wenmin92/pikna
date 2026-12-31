//! Independent parameter windows for tools that are adjusted against the picture.
//!
//! The `Tool` itself stays owned by `App`: canvas gestures, previews, overlays and edit
//! view transitions all keep working on the same state. This window is only the form's
//! system-window shell. It owns presentation and window-local input state, while every
//! meaningful form event is handed back to the central [`App::tool_event`] handler.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;
#[cfg(windows)]
use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows, WindowExtWindows};
#[cfg(all(unix, not(target_os = "macos")))]
use winit::platform::{
    wayland::WindowAttributesExtWayland,
    x11::{WindowAttributesExtX11, WindowType},
};
use winit::window::{Window, WindowButtons, WindowId, WindowLevel};

use super::{room, settings_window::native_titlebar_theme, AUTOSCROLL_EVERY};
use crate::app::clicks::Clicks;
use crate::app::ime;
use crate::app::input::KeysDown;
#[cfg(target_os = "macos")]
use crate::app::system_theme_of;
use crate::app::{App, FAILED_FLASH};
use crate::i18n::tr_fmt;
use crate::platform;
use crate::touch::{self, TouchMouse};
use crate::ui::canvas::Canvas;
use crate::ui::form::{self, Event};
use crate::ui::overlay::{self, Tone};
use crate::ui::popover::{PopupDrag, PopupSpec};

/// Hover dwell before showing a floating tooltip over an icon cell (#84).
const TIP_DELAY: Duration = Duration::from_millis(280);

/// Tiny non-focusable floating tooltip popup owned by the independent tool shell
/// so short frameless strips (e.g. annotation toolbar) never clip tooltips (#84).
struct TipPopup {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    size: (u32, u32),
    visible: bool,
    shown_text: String,
    shown_pos: (i32, i32),
}

/// Interactive floating visual popup owned by the independent tool shell for
/// graphical dropdowns, corner-radius slider, 2D color picker, and `⋮` output menu (#82).
struct ToolPopup {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    size: (u32, u32),
    visible: bool,
    cursor: (i32, i32),
    hover: Option<(i32, i32)>,
    drag: PopupDrag,
    shown_spec: Option<PopupSpec>,
    shown_pos: (i32, i32),
}

/// Which strip bar owns the currently hovered tooltip target.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TipAnchor {
    Main(form::Rect),
    Sub(form::Rect),
}

/// Separate floating Row 2 sub-bar window (`pikna-tool-sub`) paired with Row 1 with a
/// crisp 2 px transparent gap and variable per-tool width (Snipaste 2.11 architecture).
struct ToolSubWindow {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    size: (u32, u32),
    pos: (i32, i32),
    visible: bool,
    dirty: bool,
    cursor: (f64, f64),
    clicks: Clicks,
}

/// Pending drag-from-anywhere state on Row 1 or Row 2 (`is_right`, `start_screen`, `start_main_pos`, `engaged`).
#[derive(Clone, Copy, Debug)]
struct StripDrag {
    is_right: bool,
    from_sub: bool,
    start_screen: (i32, i32),
    start_main: (i32, i32),
    press_local: (i32, i32),
    engaged: bool,
}

/// The system window and the window-local input state of one independent tool panel.
pub(in crate::app) struct ToolWindow {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// Scale factor of the monitor this window is currently on.
    scale: f64,
    cursor: (f64, f64),
    mods: ModifiersState,
    /// Consecutive click count (double-click selects a word, triple-click a line).
    clicks: Clicks,
    /// Keys that were pressed in this window (see [`KeysDown`]).
    keys: KeysDown,
    /// Which touch finger currently acts as the mouse (see [`touch`]).
    touch: TouchMouse,
    /// Whether this window's IME is enabled and where its candidate window belongs.
    ime: ime::Plan,
    /// Next selection-extension tick while text is dragged outside its input.
    autoscroll_at: Option<Instant>,
    /// Last minimum size reported to the window system.
    min: (u32, u32),
    /// Currently hovered segment cell (anchor rect + tooltip text) and dwell state.
    tip_target: Option<(TipAnchor, String)>,
    tip_at: Option<Instant>,
    tip_shown: bool,
    tip_popup: Option<TipPopup>,
    /// Hover dwell timers for auto-opening / auto-closing `⋮` OutputMenu.
    more_hover_at: Option<Instant>,
    more_close_at: Option<Instant>,
    /// Detached Row 2 floating strip window (variable width, hidden when tool deselected).
    sub_win: Option<ToolSubWindow>,
    /// Drag-from-anywhere state moving Row 1 + Row 2 as a locked unit.
    strip_drag: Option<StripDrag>,
    /// Whether the user manually dragged the annotation strip away from its default anchor.
    strip_user_moved: bool,
    /// Interactive floating visual popup (dropdown menu, corner radius, 2D color picker, `⋮`).
    popup: Option<ToolPopup>,
    /// Accessibility tree host for this window. A no-op where the platform adapters
    /// are not linked.
    a11y: crate::a11y::Host<crate::ui::form::a11y::FormSnapshot, crate::ui::form::a11y::FormAct>,
}

impl ToolWindow {
    /// Whether Space is currently held inside the independent tool window.
    pub(in crate::app) fn space_held(&self) -> bool {
        self.keys.contains_code(winit::keyboard::KeyCode::Space)
    }

    /// Modifier state last observed by the independent tool window.
    pub(in crate::app) fn mods(&self) -> ModifiersState {
        self.mods
    }
}

/// Tool forms use the same text size as they did inside the image window.
fn text_px(font_px: u32, scale: f64) -> u32 {
    (f64::from(font_px) * scale).round().max(10.0) as u32
}

impl App {
    /// Whether the currently open tool should leave the image window alone and put its
    /// parameter form into a small owned system window.
    pub(in crate::app) fn tool_in_own_window(&self) -> bool {
        self.tool
            .as_ref()
            .is_some_and(|tool| tool.uses_own_window(self.edit_view))
    }

    /// Create the independent shell for the current tool when it needs one, or destroy
    /// the shell when the same tool has become embedded/docked again. This is invoked
    /// lazily from `about_to_wait`, after tool opening/closing and edit-view transitions
    /// have settled, so transient states cannot leak a window.
    pub(in crate::app) fn ensure_tool_window(&mut self, el: &ActiveEventLoop) {
        if !self.tool_in_own_window() {
            self.close_tool_window();
            return;
        }
        if self.tool_win.is_some() {
            return;
        }
        let Some(main) = self.window.clone() else {
            return;
        };
        let em = text_px(self.font_px, main.scale_factor());
        let area = platform::work_area(main.current_monitor());

        // Measure the natural size of the whole-window form. Enable split-strip mode first
        // for frameless annotation strips so Row 1 sizes tightly to its single row (577×34 px).
        let mut size = (1, 1);
        let title = {
            let Some(tool) = self.tool.as_mut() else {
                return;
            };
            if tool.wants_frameless() && tool.form.is_strip() {
                tool.set_split_strip(true);
            }
            tool.form.set_dock(0.0);
            for _ in 0..4 {
                tool.form.layout(size.0, size.1, em);
                let next = {
                    let (w, h) = tool.form.min_window();
                    (w.max(1), h.max(1))
                };
                if next == size {
                    break;
                }
                size = next;
            }
            tool.form.title().to_string()
        };
        let min = (size.0.max(1) as u32, size.1.max(1) as u32);

        let icons = platform::appicon::load();
        let title_theme = native_titlebar_theme(
            self.theme_state.follows_system(),
            self.theme_state.polarity(),
        );
        let frameless = self
            .tool
            .as_ref()
            .is_some_and(|tool| tool.wants_frameless());
        let attrs = Window::default_attributes()
            .with_theme(title_theme)
            .with_title(format!("{} - pikna", title))
            .with_window_icon(icons.window)
            .with_decorations(!frameless)
            .with_inner_size(PhysicalSize::new(min.0, min.1))
            .with_min_inner_size(PhysicalSize::new(min.0, min.1))
            .with_resizable(false)
            // A utility panel is not a document window: maximizing a fixed-size form is
            // meaningless, and a minimized owned panel would shrink to an obscure title
            // strip without a taskbar button of its own. Closing remains the cancel action.
            .with_enabled_buttons(WindowButtons::CLOSE)
            .with_visible(false);
        // Owned by the image window on Windows: always above it, without a second
        // taskbar button — the same desktop behavior as the settings window.
        #[cfg(windows)]
        let attrs = {
            let mut a = attrs
                .with_owner_window(platform::native_handle(&main) as isize)
                .with_taskbar_icon(icons.taskbar);
            if frameless {
                a = a.with_corner_preference(CornerPreference::DoNotRound);
            }
            a
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let attrs = WindowAttributesExtWayland::with_name(
            WindowAttributesExtX11::with_name(attrs, "pikna", "pikna-tool"),
            "pikna",
            "pikna-tool",
        );
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                self.flash(
                    tr_fmt!("无法打开工具窗口：{e}", e = e),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
                self.tool_event(Event::Cancel);
                return;
            }
        };
        platform::colorspace::mark_srgb(&window);
        let surface = match softbuffer::Context::new(window.clone())
            .and_then(|ctx| softbuffer::Surface::new(&ctx, window.clone()))
        {
            Ok(s) => s,
            Err(e) => {
                self.flash(
                    tr_fmt!("无法打开工具窗口：{e}", e = e),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
                self.tool_event(Event::Cancel);
                return;
            }
        };
        // AccessKit must be attached before the window is first shown, exactly like the
        // main and settings windows; the first visible frame is inspectable immediately.
        let a11y = crate::a11y::Host::new(
            el,
            &window,
            self.proxy.clone(),
            crate::ui::form::a11y::build_form,
        );

        // Place horizontal frameless strips centered below the image window (Snipaste UX);
        // vertical parameter panels keep the right-side / left-side placement.
        if let Ok(at) = main.outer_position() {
            let over = main.outer_size();
            let mine = window.outer_size();
            let gap = (em / 2).max(4);
            let is_strip = frameless && self.tool.as_ref().is_some_and(|t| t.form.is_strip());
            let (x, y) = if is_strip {
                room::tool_strip_pos(
                    ((over.width, over.height), (at.x, at.y)),
                    (mine.width, mine.height),
                    gap,
                    area,
                )
            } else {
                room::tool_window_pos(
                    ((over.width, over.height), (at.x, at.y)),
                    (mine.width, mine.height),
                    gap,
                    area,
                )
            };
            window.set_outer_position(PhysicalPosition::new(x, y));
        }
        window.set_visible(true);
        window.focus_window();
        self.tool_win = Some(ToolWindow {
            window: window.clone(),
            surface,
            scale: window.scale_factor(),
            cursor: (0.0, 0.0),
            mods: ModifiersState::empty(),
            clicks: Clicks::default(),
            keys: KeysDown::default(),
            touch: TouchMouse::default(),
            ime: ime::Plan::default(),
            autoscroll_at: None,
            min,
            tip_target: None,
            tip_at: None,
            tip_shown: false,
            tip_popup: None,
            more_hover_at: None,
            more_close_at: None,
            sub_win: None,
            strip_drag: None,
            strip_user_moved: false,
            popup: None,
            a11y,
        });
        window.request_redraw();
    }

    /// Destroy the independent shell and put its form back into embedded-panel mode.
    /// The form state itself belongs to the open `Tool`, so moving between this shell
    /// and the edit-view dock does not lose parameters.
    pub(in crate::app) fn close_tool_window(&mut self) {
        let Some(win) = self.tool_win.take() else {
            return;
        };
        if let Some(tool) = self.tool.as_mut() {
            tool.set_split_strip(false);
            tool.form.clear_dock();
        }
        drop(win);
        if let Some(main) = &self.window {
            main.focus_window();
        }
    }

    /// Is this window the independent tool shell?
    pub(in crate::app) fn is_tool_window(&self, id: WindowId) -> bool {
        self.tool_win
            .as_ref()
            .is_some_and(|win| win.window.id() == id)
    }

    /// Is this window the detached Row 2 sub-bar floating window (`pikna-tool-sub`)?
    pub(in crate::app) fn is_sub_tool_window(&self, id: WindowId) -> bool {
        self.tool_win
            .as_ref()
            .and_then(|win| win.sub_win.as_ref())
            .is_some_and(|sub| sub.window.id() == id)
    }

    /// Is this window the floating tooltip popup owned by the tool shell?
    pub(in crate::app) fn is_tip_window(&self, id: WindowId) -> bool {
        self.tool_win
            .as_ref()
            .and_then(|win| win.tip_popup.as_ref())
            .is_some_and(|tip| tip.window.id() == id)
    }

    /// Is this window the interactive visual dropdown/color/output popup owned by the tool shell?
    pub(in crate::app) fn is_popup_window(&self, id: WindowId) -> bool {
        self.tool_win
            .as_ref()
            .and_then(|win| win.popup.as_ref())
            .is_some_and(|pop| pop.window.id() == id)
    }

    /// Synchronize the detached Row 2 floating strip (`pikna-tool-sub`) with the
    /// annotation tool's currently active sub-bar. Hidden when no tool is selected.
    pub(in crate::app) fn sync_tool_sub_window(&mut self, el: &ActiveEventLoop) {
        if self.tool_win.is_none() {
            return;
        }
        let has_sub = self
            .tool
            .as_ref()
            .is_some_and(|t| t.annotate_sub_form().is_some());
        if !has_sub {
            if let Some(sub) = self.tool_win.as_mut().and_then(|w| w.sub_win.as_mut()) {
                if sub.visible {
                    sub.window.set_visible(false);
                    sub.visible = false;
                }
            }
            return;
        }
        let theme = *self.theme();
        let font_px = self.font_px;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let Some(sub_form) = self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) else {
            return;
        };
        let (sub_w, sub_h) = measure_strip(sub_form, em);
        let (sx, sy) = sub_strip_pos(&win.window, (sub_w, sub_h));

        if win.sub_win.is_none() {
            let attrs = Window::default_attributes()
                .with_title("pikna-tool-sub")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_active(false)
                .with_window_level(if self.on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                })
                .with_inner_size(PhysicalSize::new(sub_w, sub_h))
                .with_position(PhysicalPosition::new(sx, sy));
            #[cfg(windows)]
            let attrs = attrs
                .with_skip_taskbar(true)
                .with_min_inner_size(PhysicalSize::new(1, 1))
                .with_corner_preference(CornerPreference::DoNotRound)
                .with_owner_window(platform::native_handle(&win.window) as isize);
            #[cfg(all(unix, not(target_os = "macos")))]
            let attrs = WindowAttributesExtWayland::with_name(
                WindowAttributesExtX11::with_name(
                    attrs.with_x11_window_type(vec![WindowType::Utility]),
                    "pikna",
                    "pikna-tool-sub",
                ),
                "pikna",
                "pikna-tool-sub",
            );
            let Ok(sub_win) = el.create_window(attrs).map(Rc::new) else {
                return;
            };
            platform::colorspace::mark_srgb(&sub_win);
            platform::popup::apply(&sub_win);
            #[cfg(windows)]
            let _ = sub_win.request_inner_size(PhysicalSize::new(sub_w, sub_h));
            let Ok(surface) = softbuffer::Context::new(sub_win.clone())
                .and_then(|ctx| softbuffer::Surface::new(&ctx, sub_win.clone()))
            else {
                return;
            };
            win.sub_win = Some(ToolSubWindow {
                window: sub_win,
                surface,
                size: (sub_w, sub_h),
                pos: (sx, sy),
                visible: false,
                dirty: true,
                cursor: (0.0, 0.0),
                clicks: Clicks::default(),
            });
        }
        let Some(sub) = win.sub_win.as_mut() else {
            return;
        };
        let need_resize = sub.size != (sub_w, sub_h);
        if need_resize {
            sub.size = (sub_w, sub_h);
            let _ = sub
                .window
                .request_inner_size(PhysicalSize::new(sub_w, sub_h));
        }
        if sub.pos != (sx, sy) {
            sub.pos = (sx, sy);
            sub.window.set_outer_position(PhysicalPosition::new(sx, sy));
        }
        if !sub.visible || need_resize || sub.dirty {
            paint_sub_strip(sub, sub_form, &mut self.text, &theme, em);
        }
        if !sub.visible {
            sub.window.set_visible(true);
            platform::popup::apply(&sub.window);
            #[cfg(windows)]
            let _ = sub
                .window
                .request_inner_size(PhysicalSize::new(sub.size.0, sub.size.1));
            sub.visible = true;
        }
        let wants_ime = self
            .tool
            .as_ref()
            .is_some_and(super::Tool::annotate_wants_ime);
        sub.window.set_ime_allowed(wants_ime);
    }

    fn reposition_tool_sub_window(&mut self) {
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        if let Some(sub) = win.sub_win.as_mut() {
            if sub.visible {
                let (sx, sy) = sub_strip_pos(&win.window, sub.size);
                if sub.pos != (sx, sy) {
                    sub.pos = (sx, sy);
                    sub.window.set_outer_position(PhysicalPosition::new(sx, sy));
                }
            }
        }
    }

    /// Keep a floating frameless annotation strip anchored beneath the main window after
    /// zooming or moving, unless the user explicitly dragged the strip somewhere else.
    pub(in crate::app) fn sync_tool_strip_anchor(&mut self) {
        let is_strip = self
            .tool
            .as_ref()
            .is_some_and(|t| t.wants_frameless() && t.form.is_strip());
        if !is_strip {
            return;
        }
        let Some(main) = self.window.as_ref() else {
            return;
        };
        let Ok(at) = main.outer_position() else {
            return;
        };
        let over = main.outer_size();
        let area = platform::work_area(main.current_monitor());
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        if win.strip_user_moved {
            return;
        }
        let em = text_px(self.font_px, main.scale_factor());
        let gap = (em / 2).max(4);
        let mine = win.window.outer_size();
        let stack_h = mine.height
            + win
                .sub_win
                .as_ref()
                .filter(|s| s.visible)
                .map_or(0, |s| 2 + s.size.1);
        let (x, y) = room::tool_strip_pos(
            ((over.width, over.height), (at.x, at.y)),
            (mine.width, stack_h),
            gap,
            area,
        );
        let clamped = room::clamp_inside((x, y), (mine.width, mine.height), area);
        win.window
            .set_outer_position(PhysicalPosition::new(clamped.0, clamped.1));
        self.reposition_tool_sub_window();
    }

    fn redraw_tool_sub_window(&mut self) {
        let theme = *self.theme();
        let font_px = self.font_px;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let Some(sub_form) = self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) else {
            return;
        };
        let (sub_w, sub_h) = measure_strip(sub_form, em);
        let (sx, sy) = sub_strip_pos(&win.window, (sub_w, sub_h));
        let Some(sub) = win.sub_win.as_mut() else {
            return;
        };
        if !sub.visible {
            return;
        }
        if sub.size != (sub_w, sub_h) {
            sub.size = (sub_w, sub_h);
            let _ = sub
                .window
                .request_inner_size(PhysicalSize::new(sub_w, sub_h));
        }
        if sub.pos != (sx, sy) {
            sub.pos = (sx, sy);
            sub.window.set_outer_position(PhysicalPosition::new(sx, sy));
        }
        paint_sub_strip(sub, sub_form, &mut self.text, &theme, em);
    }

    /// Handle input and redraw events belonging to Row 2 (`pikna-tool-sub`).
    pub(in crate::app) fn sub_tool_window_event(&mut self, event: WindowEvent) {
        let input_blocked = self.dialog_open() || self.modal.is_some();
        match event {
            WindowEvent::RedrawRequested => self.redraw_tool_sub_window(),
            WindowEvent::CloseRequested if !input_blocked => self.tool_event(Event::Cancel),
            WindowEvent::ScaleFactorChanged { .. } => self.redraw_tool_sub_window(),
            WindowEvent::Focused(false) => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.keys.reset();
                    win.mods = ModifiersState::empty();
                }
                if let Some(sub_form) = self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) {
                    sub_form.cancel_drag();
                    sub_form.mouse_leave();
                }
                self.hide_tool_window_tooltip();
                self.redraw_tool_sub_window();
            }
            WindowEvent::Ime(event) if !input_blocked => self.tool_window_ime(event),
            WindowEvent::ModifiersChanged(mods) => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.mods = mods.state();
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if !input_blocked => match event.state {
                ElementState::Pressed => {
                    let counts = self.tool_win.as_mut().is_some_and(|win| {
                        win.keys
                            .pressed(event.physical_key, event.repeat, is_synthetic)
                    });
                    if counts {
                        self.tool_window_key(&event);
                        self.redraw_tool_sub_window();
                    }
                }
                ElementState::Released => {
                    if let Some(win) = self.tool_win.as_mut() {
                        win.keys.released(event.physical_key);
                    }
                }
            },
            WindowEvent::CursorLeft { .. } => {
                if let Some(sub_form) = self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) {
                    sub_form.mouse_leave();
                }
                self.hide_tool_window_tooltip();
                self.redraw_tool_sub_window();
            }
            WindowEvent::CursorMoved { position, .. } if !input_blocked => {
                let (x, y) = (position.x as i32, position.y as i32);
                let screen_pt = {
                    let Some(win) = self.tool_win.as_mut() else {
                        return;
                    };
                    let Some(sub) = win.sub_win.as_mut() else {
                        return;
                    };
                    sub.cursor = (position.x, position.y);
                    (sub.pos.0 + x, sub.pos.1 + y)
                };
                if self.advance_strip_drag(screen_pt) {
                    return;
                }
                let (ev, next_tip) = {
                    let Some(sub_form) = self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut())
                    else {
                        return;
                    };
                    let ev = sub_form.mouse_move(x, y);
                    (
                        ev,
                        sub_form.hover_tip().map(|(r, s)| (TipAnchor::Sub(r), s)),
                    )
                };
                self.tool_event(map_sub_event(ev));
                self.update_tip_target(next_tip);
                self.redraw_tool_sub_window();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } if !input_blocked => match state {
                ElementState::Pressed => self.begin_strip_drag(true, true),
                ElementState::Released => {
                    self.end_strip_drag(true, true);
                }
            },
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !input_blocked => {
                self.hide_tool_window_tooltip();
                let interval = Duration::from_millis(platform::double_click_ms());
                let (at, clicks) = {
                    let Some(sub) = self.tool_win.as_mut().and_then(|w| w.sub_win.as_mut()) else {
                        return;
                    };
                    (
                        sub.cursor,
                        sub.clicks.press(Instant::now(), sub.cursor, interval),
                    )
                };
                let (x, y) = (at.0 as i32, at.1 as i32);
                // Check 1-click bottom-right `▾` split-popover corner first.
                let corner_id = self.tool.as_ref().and_then(|t| {
                    let f = t.annotate_sub_form()?;
                    for id in ["shape_rect", "mag_rect"] {
                        if let Some(r) = f.cell_rect_by_id(id) {
                            if r.contains(x, y) && x >= r.right() - 12 && y >= r.bottom() - 12 {
                                return Some(id);
                            }
                        }
                    }
                    None
                });
                if let Some(id) = corner_id {
                    if let Some(tool) = self.tool.as_mut() {
                        tool.annotate_open_split_popover(id);
                    }
                    self.request_redraw();
                    self.redraw_tool_window_later();
                    self.redraw_tool_sub_window();
                    return;
                }
                // Arm drag-from-anywhere only when not pressing an inline slider or palette swatch.
                let over_drag_free = self.tool.as_ref().is_none_or(|t| {
                    t.annotate_sub_form().is_none_or(|f| {
                        let Some(seg) = f.segments(0) else {
                            return true;
                        };
                        let Some((_, flat)) = f.part_at(x, y) else {
                            return true;
                        };
                        let Some((si, _)) = seg.locate(flat) else {
                            return true;
                        };
                        !matches!(
                            seg.segs.get(si),
                            Some(form::Seg::InlineSlider { .. } | form::Seg::Palette { .. })
                        )
                    })
                });
                if over_drag_free && clicks <= 1 {
                    self.begin_strip_drag(false, true);
                }
                let ev = match self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) {
                    Some(sub_form) => sub_form.mouse_down_n(x, y, clicks),
                    None => return,
                };
                self.tool_event(map_sub_event(ev));
                self.redraw_tool_sub_window();
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if self.end_strip_drag(false, true) {
                    if let Some(sub_form) =
                        self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut())
                    {
                        sub_form.cancel_drag();
                        sub_form.mouse_leave();
                    }
                    self.redraw_tool_sub_window();
                    return;
                }
                let at = self
                    .tool_win
                    .as_ref()
                    .and_then(|w| w.sub_win.as_ref())
                    .map(|s| s.cursor)
                    .unwrap_or((0.0, 0.0));
                let ev = match self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) {
                    Some(sub_form) if sub_form.captures_mouse() => {
                        sub_form.mouse_up(at.0 as i32, at.1 as i32)
                    }
                    _ => return,
                };
                self.tool_event(map_sub_event(ev));
                if let (Some(win), Some(sub_form)) = (
                    self.tool_win.as_mut(),
                    self.tool.as_ref().and_then(|t| t.annotate_sub_form()),
                ) {
                    win.tip_target = sub_form.hover_tip().map(|(r, s)| (TipAnchor::Sub(r), s));
                }
                self.redraw_tool_sub_window();
            }
            WindowEvent::MouseWheel { delta, .. } if !input_blocked => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                if steps == 0.0 {
                    return;
                }
                let Some((x, y)) = self
                    .tool_win
                    .as_ref()
                    .and_then(|w| w.sub_win.as_ref())
                    .map(|s| (s.cursor.0 as i32, s.cursor.1 as i32))
                else {
                    return;
                };
                let ev = match self.tool.as_mut().and_then(|t| t.annotate_sub_form_mut()) {
                    Some(sub_form) => sub_form.wheel(x, y, steps),
                    None => return,
                };
                self.tool_event(map_sub_event(ev));
                if let (Some(win), Some(sub_form)) = (
                    self.tool_win.as_mut(),
                    self.tool.as_ref().and_then(|t| t.annotate_sub_form()),
                ) {
                    win.tip_target = sub_form.hover_tip().map(|(r, s)| (TipAnchor::Sub(r), s));
                    if win.tip_target.is_some() {
                        win.tip_shown = true;
                        win.tip_at = None;
                    }
                }
                self.redraw_tool_sub_window();
            }
            _ => {}
        }
    }

    fn begin_strip_drag(&mut self, is_right: bool, from_sub: bool) {
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let Ok(main_pos) = win.window.outer_position() else {
            return;
        };
        let (lx, ly, origin_x, origin_y) = if from_sub {
            let Some(sub) = win.sub_win.as_ref() else {
                return;
            };
            (
                sub.cursor.0 as i32,
                sub.cursor.1 as i32,
                sub.pos.0,
                sub.pos.1,
            )
        } else {
            (
                win.cursor.0 as i32,
                win.cursor.1 as i32,
                main_pos.x,
                main_pos.y,
            )
        };
        win.strip_drag = Some(StripDrag {
            is_right,
            from_sub,
            start_screen: (origin_x + lx, origin_y + ly),
            start_main: (main_pos.x, main_pos.y),
            press_local: (lx, ly),
            engaged: false,
        });
    }

    fn advance_strip_drag(&mut self, screen_pt: (i32, i32)) -> bool {
        let (newly_engaged, nx, ny) = {
            let Some(win) = self.tool_win.as_mut() else {
                return false;
            };
            let Some(mut d) = win.strip_drag else {
                return false;
            };
            let dx = screen_pt.0 - d.start_screen.0;
            let dy = screen_pt.1 - d.start_screen.1;
            let mut newly_engaged = false;
            if !d.engaged && (dx.abs() >= 5 || dy.abs() >= 5) {
                d.engaged = true;
                newly_engaged = true;
                win.strip_user_moved = true;
            }
            win.strip_drag = Some(d);
            if !d.engaged {
                return false;
            }
            (newly_engaged, d.start_main.0 + dx, d.start_main.1 + dy)
        };
        if newly_engaged {
            // Cancel any armed form press/drag so toolbar drags never leak captures onto clicks/canvas.
            if let Some(tool) = self.tool.as_mut() {
                tool.form.cancel_drag();
                tool.form.mouse_leave();
                if let Some(sub_form) = tool.annotate_sub_form_mut() {
                    sub_form.cancel_drag();
                    sub_form.mouse_leave();
                }
                tool.annotate_dismiss_popup();
            }
        }
        let Some(win) = self.tool_win.as_mut() else {
            return false;
        };
        win.window.set_outer_position(PhysicalPosition::new(nx, ny));
        if let Some(sub) = win.sub_win.as_mut() {
            if sub.visible {
                let (sx, sy) = sub_strip_pos(&win.window, sub.size);
                sub.pos = (sx, sy);
                sub.window.set_outer_position(PhysicalPosition::new(sx, sy));
            }
        }
        true
    }

    /// Finish a strip drag. Returns `true` if a drag move occurred (suppressing click action).
    fn end_strip_drag(&mut self, is_right: bool, from_sub: bool) -> bool {
        let d = {
            let Some(win) = self.tool_win.as_mut() else {
                return false;
            };
            match win.strip_drag {
                Some(d) if d.is_right == is_right && d.from_sub == from_sub => {
                    win.strip_drag.take()
                }
                _ => return false,
            }
        };
        let Some(d) = d else { return false };
        if d.engaged {
            return true;
        }
        // Right-click (without drag) on a bar button opens its configuration popover directly.
        if is_right {
            let (x, y) = d.press_local;
            let hit_id = self.tool.as_ref().and_then(|t| {
                let f = if from_sub {
                    t.annotate_sub_form()?
                } else {
                    &t.form
                };
                f.action_id_at(x, y)
            });
            if let Some(id) = hit_id {
                let opened = self
                    .tool
                    .as_mut()
                    .is_some_and(|tool| tool.annotate_right_click_bar_id(id));
                if opened {
                    self.request_redraw();
                    self.redraw_tool_window_later();
                    self.redraw_tool_sub_window();
                }
            }
        }
        false
    }

    fn update_tip_target(&mut self, next_tip: Option<(TipAnchor, String)>) {
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        if win.tip_target != next_tip {
            let was_shown = win.tip_shown;
            win.tip_target = next_tip;
            match &win.tip_target {
                Some(_) if was_shown => {
                    win.tip_shown = true;
                    win.tip_at = None;
                }
                Some(_) => {
                    win.tip_shown = false;
                    win.tip_at = Some(Instant::now() + TIP_DELAY);
                }
                None => {
                    win.tip_shown = false;
                    win.tip_at = None;
                    if let Some(tip) = win.tip_popup.as_mut() {
                        if tip.visible {
                            tip.window.set_visible(false);
                            tip.visible = false;
                        }
                    }
                }
            }
        }
    }
    /// Handle events belonging to the interactive visual popup (`pikna-popup`).
    pub(in crate::app) fn popup_window_event(&mut self, event: WindowEvent) {
        let input_blocked = self.dialog_open() || self.modal.is_some();
        match event {
            WindowEvent::RedrawRequested => self.redraw_tool_popup(),
            WindowEvent::ModifiersChanged(mods) => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.mods = mods.state();
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if !input_blocked => match event.state {
                ElementState::Pressed => {
                    let counts = self.tool_win.as_mut().is_some_and(|win| {
                        win.keys
                            .pressed(event.physical_key, event.repeat, is_synthetic)
                    });
                    if counts {
                        self.tool_window_key(&event);
                    }
                }
                ElementState::Released => {
                    if let Some(win) = self.tool_win.as_mut() {
                        win.keys.released(event.physical_key);
                    }
                }
            },
            WindowEvent::CursorLeft { .. } => {
                let is_more_hover = self
                    .tool
                    .as_ref()
                    .is_some_and(super::Tool::annotate_more_is_hover_open);
                if let Some(win) = self.tool_win.as_mut() {
                    if let Some(pop) = win.popup.as_mut() {
                        pop.hover = None;
                        pop.window.request_redraw();
                    }
                    if is_more_hover {
                        win.more_close_at = Some(Instant::now() + Duration::from_millis(180));
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } if !input_blocked => {
                let (x, y) = (position.x as i32, position.y as i32);
                let (drag, size, scale) = {
                    let Some(win) = self.tool_win.as_mut() else {
                        return;
                    };
                    let scale = win.scale;
                    win.more_close_at = None;
                    let Some(pop) = win.popup.as_mut() else {
                        return;
                    };
                    pop.cursor = (x, y);
                    pop.hover = Some((x, y));
                    pop.window.request_redraw();
                    (pop.drag, pop.size, scale)
                };
                if drag != PopupDrag::None {
                    let em = text_px(self.font_px, scale);
                    let spec = self.tool.as_ref().and_then(|t| t.annotate_popup_spec());
                    if let Some(spec) = spec {
                        if let Some(act) = spec.mouse_drag(
                            drag,
                            (x, y),
                            (size.0 as i32, size.1 as i32),
                            em,
                            &mut self.text,
                        ) {
                            if let Some(tool) = self.tool.as_mut() {
                                tool.annotate_popup_action(act);
                            }
                            self.redraw_tool_window_later();
                            self.request_redraw();
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if !input_blocked => {
                let Some((x, y, size, scale)) = self.tool_win.as_ref().and_then(|w| {
                    w.popup
                        .as_ref()
                        .map(|p| (p.cursor.0, p.cursor.1, p.size, w.scale))
                }) else {
                    return;
                };
                let em = text_px(self.font_px, scale);
                let Some(spec) = self.tool.as_ref().and_then(|t| t.annotate_popup_spec()) else {
                    return;
                };
                let (act, drag) =
                    spec.mouse_down(x, y, size.0 as i32, size.1 as i32, em, &mut self.text);
                if let Some(pop) = self.tool_win.as_mut().and_then(|w| w.popup.as_mut()) {
                    pop.drag = drag;
                }
                if let Some(act) = act {
                    if let Some(tool) = self.tool.as_mut() {
                        tool.annotate_popup_action(act);
                    }
                    self.redraw_tool_window_later();
                    self.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(pop) = self.tool_win.as_mut().and_then(|w| w.popup.as_mut()) {
                    pop.drag = PopupDrag::None;
                }
            }
            WindowEvent::MouseWheel { delta, .. } if !input_blocked => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                let dir = if steps > 0.0 {
                    1
                } else if steps < 0.0 {
                    -1
                } else {
                    return;
                };
                let Some((y, scale)) = self
                    .tool_win
                    .as_ref()
                    .and_then(|w| w.popup.as_ref().map(|p| (p.cursor.1, w.scale)))
                else {
                    return;
                };
                let em = text_px(self.font_px, scale);
                if let Some(spec) = self.tool.as_ref().and_then(|t| t.annotate_popup_spec()) {
                    if let Some(act) = spec.wheel(dir, y, em) {
                        if let Some(tool) = self.tool.as_mut() {
                            tool.annotate_popup_action(act);
                        }
                        self.redraw_tool_window_later();
                        self.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }

    fn redraw_tool_popup(&mut self) {
        let theme = *self.theme();
        let font_px = self.font_px;
        let spec = self.tool.as_ref().and_then(|t| t.annotate_popup_spec());
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let Some(pop) = win.popup.as_mut() else {
            return;
        };
        let Some(spec) = spec.filter(|_| pop.visible) else {
            return;
        };
        let (pw, ph) = pop.size;
        let (Some(nw), Some(nh)) = (NonZeroU32::new(pw), NonZeroU32::new(ph)) else {
            return;
        };
        if pop.surface.resize(nw, nh).is_ok() {
            if let Ok(mut buf) = pop.surface.buffer_mut() {
                let mut c = Canvas::with_theme(&mut buf, pw as usize, ph as usize, &theme);
                spec.paint(&mut c, &mut self.text, em, pop.hover);
                let _ = buf.present();
            }
        }
    }

    /// Synchronize the owned floating visual popup window (`pikna-popup`) with the
    /// annotation tool's currently open dropdown / slider / 2D color picker / output menu.
    pub(in crate::app) fn sync_tool_window_popup(&mut self, el: &ActiveEventLoop) {
        if self.tool_win.is_none() {
            return;
        }
        let spec = if self.modal.is_some() || self.dialog_open() {
            None
        } else {
            self.tool.as_ref().and_then(|t| t.annotate_popup_spec())
        };
        let Some(spec) = spec else {
            if let Some(pop) = self.tool_win.as_mut().and_then(|w| w.popup.as_mut()) {
                if pop.visible {
                    pop.window.set_visible(false);
                    pop.visible = false;
                    pop.drag = PopupDrag::None;
                    pop.hover = None;
                    pop.shown_spec = None;
                }
            }
            return;
        };
        // Suppress tooltip while an interactive dropdown/popover is open.
        self.hide_tool_window_tooltip();

        let (anchor, on_sub) = match self.tool.as_ref() {
            Some(t) => {
                if let Some(r) = t.form.cell_rect_by_id(spec.anchor_id()) {
                    (r, false)
                } else if let Some(r) = t
                    .annotate_sub_form()
                    .and_then(|f| f.cell_rect_by_id(spec.anchor_id()))
                {
                    (r, true)
                } else {
                    return;
                }
            }
            None => return,
        };
        let cell = anchor;
        let theme = *self.theme();
        let font_px = self.font_px;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let (pw, ph) = spec.size(em, cell.w);
        let (origin_x, origin_y, bar_h) = if on_sub {
            let Some(sub) = win.sub_win.as_ref() else {
                return;
            };
            (sub.pos.0, sub.pos.1, sub.size.1 as i32)
        } else {
            let Ok(origin) = win.window.inner_position() else {
                return;
            };
            (origin.x, origin.y, win.window.inner_size().height as i32)
        };
        let area = platform::work_area(win.window.current_monitor());
        let (ax0, ay0, aw, ah) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let max_x = (ax0 + aw - pw as i32 - 4).max(ax0 + 4);
        let raw_x = if matches!(spec, PopupSpec::OutputMenu { .. }) {
            origin_x + cell.right() + 1 - pw as i32
        } else {
            origin_x + cell.x
        };
        let px = raw_x.clamp(ax0 + 4, max_x);
        let below = origin_y + bar_h + 1;
        let above = if on_sub {
            win.window.outer_position().map_or(origin_y, |p| p.y) - ph as i32 - 1
        } else {
            origin_y - ph as i32 - 1
        };
        let py = if below + ph as i32 <= ay0 + ah - 4 {
            below
        } else if above >= ay0 + 4 {
            above
        } else {
            below.min(ay0 + ah - ph as i32 - 4).max(ay0 + 4)
        };

        if win.popup.is_none() {
            let attrs = Window::default_attributes()
                .with_title("pikna-popup")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_inner_size(PhysicalSize::new(pw, ph))
                .with_position(PhysicalPosition::new(px, py));
            #[cfg(windows)]
            let attrs = {
                let corners = if spec.is_compact_list() {
                    CornerPreference::RoundSmall
                } else {
                    CornerPreference::Round
                };
                let mut a = attrs
                    .with_skip_taskbar(true)
                    .with_min_inner_size(PhysicalSize::new(1, 1))
                    .with_corner_preference(corners);
                if let Some(main) = &self.window {
                    a = a.with_owner_window(platform::native_handle(main) as isize);
                }
                a
            };
            #[cfg(all(unix, not(target_os = "macos")))]
            let attrs = WindowAttributesExtWayland::with_name(
                WindowAttributesExtX11::with_name(
                    attrs.with_x11_window_type(vec![WindowType::DropdownMenu]),
                    "pikna",
                    "pikna-popup",
                ),
                "pikna",
                "pikna-popup",
            );
            let Ok(pop_win) = el.create_window(attrs).map(Rc::new) else {
                return;
            };
            platform::colorspace::mark_srgb(&pop_win);
            platform::popup::apply(&pop_win);
            #[cfg(windows)]
            let _ = pop_win.request_inner_size(PhysicalSize::new(pw, ph));
            let Ok(surface) = softbuffer::Context::new(pop_win.clone())
                .and_then(|ctx| softbuffer::Surface::new(&ctx, pop_win.clone()))
            else {
                return;
            };
            win.popup = Some(ToolPopup {
                window: pop_win,
                surface,
                size: (pw, ph),
                visible: false,
                cursor: (0, 0),
                hover: None,
                drag: PopupDrag::None,
                shown_spec: None,
                shown_pos: (i32::MIN, i32::MIN),
            });
        }

        let Some(pop) = win.popup.as_mut() else {
            return;
        };
        let need_paint =
            !pop.visible || pop.size != (pw, ph) || pop.shown_spec.as_ref() != Some(&spec);
        #[cfg(windows)]
        let kind_changed = !pop.visible
            || pop
                .shown_spec
                .as_ref()
                .is_none_or(|prev| prev.is_compact_list() != spec.is_compact_list());
        #[cfg(windows)]
        if kind_changed {
            pop.window.set_corner_preference(if spec.is_compact_list() {
                CornerPreference::RoundSmall
            } else {
                CornerPreference::Round
            });
            platform::popup::apply(&pop.window);
        }
        if pop.size != (pw, ph) {
            pop.size = (pw, ph);
            let _ = pop.window.request_inner_size(PhysicalSize::new(pw, ph));
        }
        if pop.shown_pos != (px, py) {
            pop.shown_pos = (px, py);
            pop.window.set_outer_position(PhysicalPosition::new(px, py));
        }
        if need_paint {
            if let (Some(nw), Some(nh)) = (NonZeroU32::new(pw), NonZeroU32::new(ph)) {
                if pop.surface.resize(nw, nh).is_ok() {
                    if let Ok(mut buf) = pop.surface.buffer_mut() {
                        let mut c = Canvas::with_theme(&mut buf, pw as usize, ph as usize, &theme);
                        spec.paint(&mut c, &mut self.text, em, pop.hover);
                        let _ = buf.present();
                    }
                }
            }
            pop.shown_spec = Some(spec);
        }
        if !pop.visible {
            pop.window.set_visible(true);
            platform::popup::apply(&pop.window);
            #[cfg(windows)]
            let _ = pop
                .window
                .request_inner_size(PhysicalSize::new(pop.size.0, pop.size.1));
            pop.visible = true;
        }
    }

    /// Handle events for the floating tooltip popup (only repainting on RedrawRequested).
    pub(in crate::app) fn tip_window_event(&mut self, event: WindowEvent) {
        if !matches!(event, WindowEvent::RedrawRequested) {
            return;
        }
        let theme = *self.theme();
        let font_px = self.font_px;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let Some(tip) = win.tip_popup.as_mut() else {
            return;
        };
        if !tip.visible || tip.shown_text.is_empty() {
            return;
        }
        let (tw, th) = tip.size;
        let (Some(nw), Some(nh)) = (NonZeroU32::new(tw), NonZeroU32::new(th)) else {
            return;
        };
        if tip.surface.resize(nw, nh).is_ok() {
            if let Ok(mut buf) = tip.surface.buffer_mut() {
                buf.fill(theme.menu.panel_bg);
                let mut c = Canvas::with_theme(&mut buf, tw as usize, th as usize, &theme);
                overlay::tooltip_at(&mut c, &mut self.text, em, 0, 0, &tip.shown_text, false);
                let _ = buf.present();
            }
        }
    }

    /// Hide the tool shell's floating tooltip immediately and clear dwell state.
    pub(in crate::app) fn hide_tool_window_tooltip(&mut self) {
        if let Some(win) = self.tool_win.as_mut() {
            win.tip_target = None;
            win.tip_at = None;
            win.tip_shown = false;
            if let Some(tip) = win.tip_popup.as_mut() {
                if tip.visible {
                    tip.window.set_visible(false);
                    tip.visible = false;
                }
            }
        }
    }

    /// Next wake deadline for the tool shell's tooltip / `⋮` hover dwell timers.
    pub(in crate::app) fn tool_window_tip_at(&self) -> Option<Instant> {
        let win = self.tool_win.as_ref()?;
        [win.tip_at, win.more_hover_at, win.more_close_at]
            .into_iter()
            .flatten()
            .min()
    }

    /// Advance the tool shell's tooltip and `⋮` hover dwell timers and create/move/paint/hide
    /// its floating non-focusable popup window as needed.
    pub(in crate::app) fn sync_tool_window_tooltip(&mut self, el: &ActiveEventLoop, now: Instant) {
        if self.tool_win.is_none() {
            return;
        }
        // Handle `⋮` OutputMenu hover-open and grace auto-close.
        let (open_due, close_due) = {
            let win = self.tool_win.as_mut().unwrap();
            let o = win.more_hover_at.is_some_and(|t| now >= t);
            if o {
                win.more_hover_at = None;
            }
            let c = win.more_close_at.is_some_and(|t| now >= t);
            if c {
                win.more_close_at = None;
            }
            (o, c)
        };
        if open_due {
            if let Some(tool) = self.tool.as_mut() {
                tool.annotate_hover_more(true);
            }
            self.redraw_tool_window_later();
        }
        if close_due {
            let inside_pop = self
                .tool_win
                .as_ref()
                .and_then(|w| w.popup.as_ref())
                .is_some_and(|p| p.hover.is_some());
            if !inside_pop {
                if let Some(tool) = self.tool.as_mut() {
                    tool.annotate_hover_more(false);
                }
                self.redraw_tool_window_later();
            }
        }
        if self.modal.is_some()
            || self.dialog_open()
            || self
                .tool
                .as_ref()
                .is_some_and(|t| t.annotate_popup_spec().is_some())
        {
            self.hide_tool_window_tooltip();
            return;
        }
        let theme = *self.theme();
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        if win.tip_at.is_some_and(|t| now >= t) {
            win.tip_at = None;
            if win.tip_target.is_some() {
                win.tip_shown = true;
            }
        }
        if !win.tip_shown {
            if let Some(tip) = win.tip_popup.as_mut() {
                if tip.visible {
                    tip.window.set_visible(false);
                    tip.visible = false;
                }
            }
            return;
        }
        let Some((anchor, label)) = win.tip_target.clone() else {
            return;
        };
        let em = text_px(self.font_px, win.scale);
        let (tw, th) = overlay::tooltip_size(&mut self.text, em, &label);
        if tw <= 0 || th <= 0 {
            return;
        }
        let Ok(main_origin) = win.window.inner_position() else {
            return;
        };
        let main_h = win.window.inner_size().height as i32;
        let area = platform::work_area(win.window.current_monitor());
        let (area_x, area_y, area_w, area_h) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let gap = ((em as f32 * 0.35).round() as i32).max(4);
        let (ax, aw, prefer_above, above_y, below_y) = match anchor {
            TipAnchor::Main(cell) => (
                main_origin.x + cell.x,
                cell.w,
                true,
                main_origin.y - th - gap,
                win.sub_win
                    .as_ref()
                    .filter(|s| s.visible)
                    .map_or(main_origin.y + main_h + gap, |s| {
                        s.pos.1 + s.size.1 as i32 + gap
                    }),
            ),
            TipAnchor::Sub(cell) => {
                let (sx, sy, sh) = win
                    .sub_win
                    .as_ref()
                    .map_or((main_origin.x, main_origin.y, main_h), |s| {
                        (s.pos.0, s.pos.1, s.size.1 as i32)
                    });
                (
                    sx + cell.x,
                    cell.w,
                    false,
                    main_origin.y - th - gap,
                    sy + sh + gap,
                )
            }
        };
        let max_x = (area_x + area_w - tw - 4).max(area_x + 4);
        let px = (ax + (aw - tw) / 2).clamp(area_x + 4, max_x);
        let py = if prefer_above {
            if above_y >= area_y + 4 {
                above_y
            } else {
                below_y.min(area_y + area_h - th - 4)
            }
        } else if below_y + th <= area_y + area_h - 4 {
            below_y
        } else {
            above_y.max(area_y + 4)
        };

        // Lazily create the tiny non-focusable tooltip window on first hover.
        if win.tip_popup.is_none() {
            let attrs = Window::default_attributes()
                .with_title("pikna-tip")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_inner_size(PhysicalSize::new(tw as u32, th as u32))
                .with_position(PhysicalPosition::new(px, py));
            #[cfg(windows)]
            let attrs = {
                let mut a = attrs
                    .with_skip_taskbar(true)
                    .with_min_inner_size(PhysicalSize::new(1, 1))
                    .with_corner_preference(CornerPreference::RoundSmall);
                if let Some(main) = &self.window {
                    a = a.with_owner_window(platform::native_handle(main) as isize);
                }
                a
            };
            #[cfg(all(unix, not(target_os = "macos")))]
            let attrs = WindowAttributesExtWayland::with_name(
                WindowAttributesExtX11::with_name(
                    attrs.with_x11_window_type(vec![WindowType::Tooltip]),
                    "pikna",
                    "pikna-tip",
                ),
                "pikna",
                "pikna-tip",
            );
            let Ok(tip_win) = el.create_window(attrs).map(Rc::new) else {
                return;
            };
            platform::colorspace::mark_srgb(&tip_win);
            platform::popup::apply(&tip_win);
            #[cfg(windows)]
            let _ = tip_win.request_inner_size(PhysicalSize::new(tw as u32, th as u32));
            let Ok(surface) = softbuffer::Context::new(tip_win.clone())
                .and_then(|ctx| softbuffer::Surface::new(&ctx, tip_win.clone()))
            else {
                return;
            };
            win.tip_popup = Some(TipPopup {
                window: tip_win,
                surface,
                size: (tw as u32, th as u32),
                visible: false,
                shown_text: String::new(),
                shown_pos: (i32::MIN, i32::MIN),
            });
        }

        let Some(tip) = win.tip_popup.as_mut() else {
            return;
        };
        let want_size = (tw as u32, th as u32);
        let need_paint = !tip.visible || tip.shown_text != label || tip.size != want_size;
        if tip.size != want_size {
            tip.size = want_size;
            let _ = tip
                .window
                .request_inner_size(PhysicalSize::new(want_size.0, want_size.1));
        }
        if tip.shown_pos != (px, py) {
            tip.shown_pos = (px, py);
            tip.window.set_outer_position(PhysicalPosition::new(px, py));
        }
        if need_paint {
            let (Some(nw), Some(nh)) = (NonZeroU32::new(want_size.0), NonZeroU32::new(want_size.1))
            else {
                return;
            };
            if tip.surface.resize(nw, nh).is_ok() {
                if let Ok(mut buf) = tip.surface.buffer_mut() {
                    buf.fill(theme.menu.panel_bg);
                    let mut c = Canvas::with_theme(&mut buf, tw as usize, th as usize, &theme);
                    overlay::tooltip_at(&mut c, &mut self.text, em, 0, 0, &label, false);
                    let _ = buf.present();
                }
            }
            tip.shown_text = label;
        }
        if !tip.visible {
            tip.window.set_visible(true);
            platform::popup::apply(&tip.window);
            #[cfg(windows)]
            let _ = tip
                .window
                .request_inner_size(PhysicalSize::new(tip.size.0, tip.size.1));
            tip.visible = true;
        }
    }

    /// The tool shell's half of accessibility events. Every advertised action lands on
    /// the same form translation used by embedded panels and the settings window.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub(in crate::app) fn tool_a11y_event(&mut self, event: accesskit_winit::WindowEvent) {
        use accesskit_winit::WindowEvent as A11yEvent;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        match event {
            A11yEvent::InitialTreeRequested => win.a11y.initial_tree_requested(),
            A11yEvent::AccessibilityDeactivated => win.a11y.deactivated(),
            A11yEvent::ActionRequested(req) => {
                let Some(act) = win.a11y.action_for(req.target_node, req.action) else {
                    return;
                };
                let Some(tool) = self.tool.as_mut() else {
                    return;
                };
                let ev = crate::ui::form::a11y::act(&mut tool.form, act, req.data.as_ref());
                self.tool_event(ev);
                if let Some(win) = self.tool_win.as_mut() {
                    win.window.request_redraw();
                }
            }
        }
    }

    /// Apply the app theme to the shell's native title bar without recreating it.
    pub(in crate::app) fn sync_tool_window_theme(&self) {
        if let Some(win) = &self.tool_win {
            win.window.set_theme(native_titlebar_theme(
                self.theme_state.follows_system(),
                self.theme_state.polarity(),
            ));
            win.window.request_redraw();
        }
    }

    /// Keep the detached tool shell and Row 2 sub-bar synchronized with the main window's on-top state.
    pub(in crate::app) fn sync_tool_window_level(&self) {
        let level = if self.on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        if let Some(win) = &self.tool_win {
            win.window.set_window_level(level);
            if let Some(sub) = &win.sub_win {
                sub.window.set_window_level(level);
                platform::popup::apply(&sub.window);
            }
        }
    }

    /// Dispatch one event belonging to the independent tool shell.
    pub(in crate::app) fn tool_window_event(&mut self, event: WindowEvent) {
        // The accessibility adapter tracks focus and visibility from the same events.
        if let Some(win) = self.tool_win.as_mut() {
            let window = win.window.clone();
            win.a11y.process_event(&window, &event);
        }
        // Modal states belong to the application, not only to the image window. A
        // separate parameter shell must not become a back door through a file dialog
        // or the unsaved-changes question; its close button and inputs wait with it.
        let input_blocked = self.dialog_open() || self.modal.is_some();
        match event {
            WindowEvent::CloseRequested if !input_blocked => self.tool_event(Event::Cancel),
            WindowEvent::CloseRequested => {}
            WindowEvent::RedrawRequested => self.redraw_tool_window(),
            WindowEvent::Resized(_) => self.redraw_tool_window_later(),
            WindowEvent::Moved(_) => self.reposition_tool_sub_window(),
            #[cfg(target_os = "macos")]
            WindowEvent::ThemeChanged(theme) => self.apply_system_theme(system_theme_of(theme)),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.scale = scale_factor;
                }
                self.redraw_tool_window_later();
            }
            WindowEvent::Focused(true) => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.keys.reset();
                }
                // Users often keep the editor open while typing in this utility window;
                // focus returning here is the only reliable signal that the configuration
                // may have changed, just as with the settings window.
                self.reload_config_if_changed();
                self.query_system_theme_on_focus();
            }
            WindowEvent::Focused(false) => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.keys.reset();
                    win.mods = ModifiersState::empty();
                }
                if let Some(tool) = self.tool.as_mut() {
                    tool.form.cancel_drag();
                    tool.form.mouse_leave();
                }
                self.hide_tool_window_tooltip();
                self.redraw_tool_window_later();
            }
            WindowEvent::CursorMoved { position, .. } if !input_blocked => {
                self.tool_window_pointer_moved(position)
            }
            WindowEvent::CursorMoved { .. } => {}
            WindowEvent::CursorLeft { .. } => {
                let is_more_hover = self
                    .tool
                    .as_ref()
                    .is_some_and(super::Tool::annotate_more_is_hover_open);
                if let Some(tool) = self.tool.as_mut() {
                    tool.form.mouse_leave();
                }
                if let Some(win) = self.tool_win.as_mut() {
                    win.more_hover_at = None;
                    if is_more_hover {
                        win.more_close_at = Some(Instant::now() + Duration::from_millis(180));
                    }
                }
                self.hide_tool_window_tooltip();
                self.redraw_tool_window_later();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } if !input_blocked => match state {
                ElementState::Pressed => self.begin_strip_drag(true, false),
                ElementState::Released => {
                    self.end_strip_drag(true, false);
                }
            },
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if !input_blocked => match state {
                ElementState::Pressed => self.tool_window_pressed(),
                ElementState::Released => self.tool_window_released(),
            },
            WindowEvent::MouseInput { .. } => {}
            WindowEvent::MouseWheel { delta, .. } if !input_blocked => {
                self.tool_window_wheel(delta)
            }
            WindowEvent::MouseWheel { .. } => {}
            // winit does not synthesize mouse events for touch. The first finger acts as
            // the mouse and follows the same path as a real pointer.
            WindowEvent::Touch(contact) if !input_blocked => {
                let Some(win) = self.tool_win.as_mut() else {
                    return;
                };
                for event in touch::as_mouse(&contact, &mut win.touch) {
                    self.tool_window_event(event);
                }
            }
            WindowEvent::Touch(_) => {}
            WindowEvent::ModifiersChanged(mods) => {
                if let Some(win) = self.tool_win.as_mut() {
                    win.mods = mods.state();
                }
            }
            WindowEvent::Ime(event) if !input_blocked => self.tool_window_ime(event),
            WindowEvent::Ime(_) => {}
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if !input_blocked => match event.state {
                ElementState::Pressed => {
                    let counts = self.tool_win.as_mut().is_some_and(|win| {
                        win.keys
                            .pressed(event.physical_key, event.repeat, is_synthetic)
                    });
                    if counts {
                        self.tool_window_key(&event);
                    }
                }
                ElementState::Released => {
                    if let Some(win) = self.tool_win.as_mut() {
                        win.keys.released(event.physical_key);
                    }
                }
            },
            // The system handles the close button and moving; files dropped here are not
            // meaningful input for a parameter panel.
            _ => {}
        }
    }

    pub(in crate::app) fn redraw_tool_window_later(&self) {
        if let Some(win) = &self.tool_win {
            win.window.request_redraw();
            if let Some(sub) = &win.sub_win {
                if sub.visible {
                    sub.window.request_redraw();
                }
            }
        }
    }

    fn tool_window_pointer_moved(&mut self, position: PhysicalPosition<f64>) {
        let screen_pt = {
            let Some(win) = self.tool_win.as_mut() else {
                return;
            };
            win.cursor = (position.x, position.y);
            let origin = win.window.outer_position().map_or((0, 0), |p| (p.x, p.y));
            (origin.0 + position.x as i32, origin.1 + position.y as i32)
        };
        if self.advance_strip_drag(screen_pt) {
            return;
        }
        let (x, y) = (position.x as i32, position.y as i32);
        let (ev, next_tip, over_more, output_open, more_hover_open) = {
            let Some(tool) = self.tool.as_mut() else {
                return;
            };
            let ev = tool.form.mouse_move(x, y);
            let tip = tool.form.hover_tip().map(|(r, s)| (TipAnchor::Main(r), s));
            let over_more = tool
                .form
                .cell_rect_by_id("more")
                .is_some_and(|r| r.contains(x, y));
            let output_open = tool.annotate_output_menu_open();
            let more_hover_open = tool.annotate_more_is_hover_open();
            (ev, tip, over_more, output_open, more_hover_open)
        };
        self.tool_event(ev);
        if let Some(win) = self.tool_win.as_mut() {
            if over_more {
                win.more_close_at = None;
                if !output_open && win.more_hover_at.is_none() {
                    win.more_hover_at = Some(Instant::now() + Duration::from_millis(120));
                }
            } else {
                win.more_hover_at = None;
                if more_hover_open && win.more_close_at.is_none() {
                    win.more_close_at = Some(Instant::now() + Duration::from_millis(180));
                }
            }
        }
        self.update_tip_target(next_tip);
    }

    fn tool_window_pressed(&mut self) {
        self.hide_tool_window_tooltip();
        let interval = Duration::from_millis(platform::double_click_ms());
        let (at, clicks) = {
            let Some(win) = self.tool_win.as_mut() else {
                return;
            };
            (
                win.cursor,
                win.clicks.press(Instant::now(), win.cursor, interval),
            )
        };
        let (x, y) = (at.0 as i32, at.1 as i32);
        let frameless_strip = self
            .tool
            .as_ref()
            .is_some_and(|t| t.wants_frameless() && t.form.is_strip());
        if frameless_strip && clicks <= 1 {
            self.begin_strip_drag(false, false);
        }
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        // Inspect the hit before the press consumes it: in list-like tools a double-click
        // activates the row, exactly as in an embedded panel.
        let part = tool.form.part_at(x, y);
        // Blank area on a frameless non-strip panel drags the window directly.
        if part.is_none() && tool.wants_frameless() && !tool.form.is_strip() && clicks <= 1 {
            tool.annotate_dismiss_popup();
            if let Some(win) = self.tool_win.as_ref() {
                let _ = win.window.drag_window();
            }
            return;
        }
        let confirms = clicks >= 2 && tool.double_click_acts(part);
        let ev = tool.form.mouse_down_n(x, y, clicks);
        self.tool_event(ev);
        if confirms {
            self.tool_event(Event::Button("go"));
        }
    }

    fn tool_window_released(&mut self) {
        if self.end_strip_drag(false, false) {
            if let Some(tool) = self.tool.as_mut() {
                tool.form.cancel_drag();
                tool.form.mouse_leave();
            }
            self.redraw_tool_window_later();
            return;
        }
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        if !tool.form.captures_mouse() {
            return;
        }
        let at = self
            .tool_win
            .as_ref()
            .map(|win| win.cursor)
            .unwrap_or((0.0, 0.0));
        let ev = tool.form.mouse_up(at.0 as i32, at.1 as i32);
        self.tool_event(ev);
        if let (Some(win), Some(tool)) = (self.tool_win.as_mut(), self.tool.as_ref()) {
            win.tip_target = tool.form.hover_tip().map(|(r, s)| (TipAnchor::Main(r), s));
        }
    }

    fn tool_window_wheel(&mut self, delta: MouseScrollDelta) {
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
        };
        if steps == 0.0 {
            return;
        }
        let Some((x, y)) = self
            .tool_win
            .as_ref()
            .map(|win| (win.cursor.0 as i32, win.cursor.1 as i32))
        else {
            return;
        };
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let ev = tool.form.wheel(x, y, steps);
        self.tool_event(ev);
        // Refresh tooltip text live so wheel-adjusted values (e.g. px width, zoom,
        // strength, font size) update in place while the pointer stays hovered.
        if let (Some(win), Some(tool)) = (self.tool_win.as_mut(), self.tool.as_ref()) {
            win.tip_target = tool.form.hover_tip().map(|(r, s)| (TipAnchor::Main(r), s));
            if win.tip_target.is_some() {
                win.tip_shown = true;
                win.tip_at = None;
            }
        }
    }

    /// IME events: preedit text is shown at the caret, committed text enters the input.
    /// When canvas text editing is active on the annotation session, forward IME there so
    /// clicking Row 1 or Row 2 formatting buttons never drops Chinese composition.
    fn tool_window_ime(&mut self, event: Ime) {
        if self
            .tool
            .as_ref()
            .is_some_and(super::Tool::annotate_wants_ime)
        {
            match event {
                Ime::Enabled => {}
                Ime::Preedit(text, _) => self.tool_preedit(&text),
                Ime::Commit(text) => self.tool_text(&text),
                Ime::Disabled => self.tool_preedit(""),
            }
            return;
        }
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let ev = match event {
            Ime::Enabled => return,
            Ime::Preedit(text, _) => tool.form.set_preedit(&text),
            Ime::Commit(text) => tool.form.insert_text(&text),
            // Switching away disables the IME: discard the uncommitted text.
            Ime::Disabled => tool.form.set_preedit(""),
        };
        self.tool_event(ev);
    }

    fn tool_window_key(&mut self, event: &KeyEvent) {
        let Some(mods) = self.tool_win.as_ref().map(|win| win.mods) else {
            return;
        };
        self.tool_key_with_mods(&event.logical_key, mods);
    }

    /// Extend an active text selection while the pointer is held outside its input.
    pub(in crate::app) fn tick_tool_window_autoscroll(&mut self, now: Instant) {
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        if !self
            .tool
            .as_ref()
            .is_some_and(|tool| tool.form.autoscrolling())
        {
            win.autoscroll_at = None;
            return;
        }
        let due = *win.autoscroll_at.get_or_insert(now + AUTOSCROLL_EVERY);
        if now < due {
            return;
        }
        win.autoscroll_at = Some(now + AUTOSCROLL_EVERY);
        if self
            .tool
            .as_mut()
            .is_some_and(|tool| tool.form.autoscroll())
        {
            win.window.request_redraw();
        }
    }

    /// Next selection-extension tick in the independent shell.
    pub(in crate::app) fn tool_window_autoscroll_at(&self) -> Option<Instant> {
        self.tool_win.as_ref().and_then(|win| win.autoscroll_at)
    }

    /// Paint the form as the shell's whole contents. The dock layout has no in-form
    /// floating-panel chrome: the native title bar and border are the window chrome.
    fn redraw_tool_window(&mut self) {
        let theme = *self.theme();
        let font_px = self.font_px;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let mut size = win.window.inner_size();
        // Layout once before painting so dynamic sub-bar width/height changes resize the
        // shell synchronously BEFORE we allocate and paint the softbuffer (zero black edge!).
        tool.form
            .layout(size.width.max(1) as i32, size.height.max(1) as i32, em);
        let (min_w, min_h) = tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        if min != win.min || size.width != min.0 || size.height != min.1 {
            win.min = min;
            win.window
                .set_min_inner_size(Some(PhysicalSize::new(min.0, min.1)));
            if let Some(new_sz) = win
                .window
                .request_inner_size(PhysicalSize::new(min.0, min.1))
            {
                size = new_sz;
            } else {
                size = win.window.inner_size();
                if size.width != min.0 || size.height != min.1 {
                    win.window.request_redraw();
                }
            }
            // Pull back inside the monitor's work area when a wider sub-bar (e.g. Magnifier)
            // would otherwise extend past the right or bottom screen edge.
            if let Ok(pos) = win.window.outer_position() {
                let outer = win.window.outer_size();
                let target_outer = (outer.width.max(min.0), outer.height.max(min.1));
                let area = platform::work_area(win.window.current_monitor());
                let clamped = room::clamp_inside((pos.x, pos.y), target_outer, area);
                if clamped != (pos.x, pos.y) {
                    win.window
                        .set_outer_position(PhysicalPosition::new(clamped.0, clamped.1));
                }
            }
        }
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if win.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = win.surface.buffer_mut() else {
            return;
        };
        {
            let (cw, ch) = (w.get() as usize, h.get() as usize);
            let mut canvas = Canvas::with_theme(&mut buf, cw, ch, &theme);
            tool.paint_form(&mut canvas, &mut self.text, em, None);
            // Frameless strip shells draw a crisp 1px accent frame (Snipaste signature)
            // so the toolbar separates sharply against dark and light images alike.
            if tool.wants_frameless() && cw > 0 && ch > 0 {
                let edge = if tool.form.is_strip() {
                    form::StripColors::from_theme(&theme).accent
                } else {
                    theme.panel_edge
                };
                canvas.fill_rect(0, 0, cw, 1, edge);
                canvas.fill_rect(0, ch as i32 - 1, cw, 1, edge);
                canvas.fill_rect(0, 0, 1, ch, edge);
                canvas.fill_rect(cw as i32 - 1, 0, 1, ch, edge);
            }
        }
        let _ = buf.present();

        // Keep detached Row 2 sub-bar visuals synchronized whenever Row 1 repaints.
        self.redraw_tool_sub_window();
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let Some(tool) = self.tool.as_mut() else {
            return;
        };

        let title = format!("{} - pikna", tool.form.title());
        win.window.set_title(&title);

        // The caret was just laid out: keep the IME switch and candidate position exact.
        let wants = tool.form.wants_text() || tool.annotate_wants_ime();
        let at = if tool.form.wants_text() {
            tool.form.caret_rect()
        } else {
            None
        };
        for step in win.ime.update(wants, at) {
            match step {
                ime::Step::Allow(on) => win.window.set_ime_allowed(on),
                ime::Step::Area(r) => win.window.set_ime_cursor_area(
                    PhysicalPosition::new(r.x, r.y),
                    PhysicalSize::new(r.w.max(1) as u32, r.h.max(1) as u32),
                ),
            }
        }
        // The form was just laid out and painted: the tree is as fresh as the pixels.
        if crate::a11y::HOST_ACTIVE {
            let snap = tool.form.a11y_snapshot(&title);
            win.a11y.sync(snap);
        }
    }
}

/// Iterate layout up to 4 times until a strip form's minimum size stabilizes.
fn measure_strip(form: &mut form::Form, em: u32) -> (u32, u32) {
    let mut size = (1i32, 1i32);
    for _ in 0..4 {
        form.layout(size.0, size.1, em);
        let (w, h) = form.min_window();
        let next = (w.max(1), h.max(1));
        if next == size {
            break;
        }
        size = next;
    }
    (size.0 as u32, size.1 as u32)
}

/// Place Row 2 left-aligned 2 px below Row 1 (flipping above if clipped by the work area).
fn sub_strip_pos(main: &Window, sub_size: (u32, u32)) -> (i32, i32) {
    let Ok(pos) = main.outer_position() else {
        return (0, 0);
    };
    let main_h = main.inner_size().height as i32;
    let (sw, sh) = (sub_size.0 as i32, sub_size.1 as i32);
    let area = platform::work_area(main.current_monitor());
    let (ax0, ay0, aw, ah) = (
        area.x.round() as i32,
        area.y.round() as i32,
        area.w.round() as i32,
        area.h.round() as i32,
    );
    let max_x = (ax0 + aw - sw - 2).max(ax0 + 2);
    let x = pos.x.clamp(ax0 + 2, max_x);
    let below = pos.y + main_h + 2;
    let above = pos.y - sh - 2;
    let y = if below + sh <= ay0 + ah - 2 {
        below
    } else if above >= ay0 + 2 {
        above
    } else {
        below.min(ay0 + ah - sh - 2).max(ay0 + 2)
    };
    (x, y)
}

/// Paint the detached Row 2 floating strip with its crisp 1 px accent border.
fn paint_sub_strip(
    sub: &mut ToolSubWindow,
    sub_form: &mut form::Form,
    text: &mut crate::ui::text::Text,
    theme: &crate::ui::theme::Theme,
    em: u32,
) {
    let (pw, ph) = sub.size;
    let (Some(nw), Some(nh)) = (NonZeroU32::new(pw), NonZeroU32::new(ph)) else {
        return;
    };
    if sub.surface.resize(nw, nh).is_err() {
        return;
    }
    let Ok(mut buf) = sub.surface.buffer_mut() else {
        return;
    };
    let (cw, ch) = (pw as usize, ph as usize);
    let mut canvas = Canvas::with_theme(&mut buf, cw, ch, theme);
    sub_form.layout(pw as i32, ph as i32, em);
    sub_form.draw(&mut canvas, text, em);
    if cw > 0 && ch > 0 {
        let edge = form::StripColors::from_theme(theme).accent;
        canvas.fill_rect(0, 0, cw, 1, edge);
        canvas.fill_rect(0, ch as i32 - 1, cw, 1, edge);
        canvas.fill_rect(0, 0, 1, ch, edge);
        canvas.fill_rect(cw as i32 - 1, 0, 1, ch, edge);
    }
    sub.dirty = false;
    let _ = buf.present();
}

/// Map Row 2 sub-form events (`field: 0`) onto `ROW_PARAM` (`field: 2`) for `Tool::event`.
fn map_sub_event(ev: Event) -> Event {
    match ev {
        Event::Changed(0) => Event::Changed(2),
        Event::Wheel {
            field: 0,
            sub,
            delta,
        } => Event::Wheel {
            field: 2,
            sub,
            delta,
        },
        Event::PaletteSwap { field: 0, a, b } => Event::PaletteSwap { field: 2, a, b },
        other => other,
    }
}
