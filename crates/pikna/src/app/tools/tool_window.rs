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
use winit::platform::windows::WindowAttributesExtWindows;
#[cfg(all(unix, not(target_os = "macos")))]
use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
use winit::window::{Window, WindowButtons, WindowId};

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
use crate::ui::form::Event;
use crate::ui::overlay::Tone;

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
    /// Accessibility tree host for this window. A no-op where the platform adapters
    /// are not linked.
    a11y: crate::a11y::Host<crate::ui::form::a11y::FormSnapshot, crate::ui::form::a11y::FormAct>,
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

        // Measure the natural size of the whole-window form. Width and wrapped height
        // depend on each other, so iterate the layout a few times until it stabilizes.
        let mut size = (1, 1);
        let title = {
            let Some(tool) = self.tool.as_mut() else {
                return;
            };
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
        let attrs = attrs
            .with_owner_window(platform::native_handle(&main) as isize)
            .with_taskbar_icon(icons.taskbar);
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

        // Prefer the right side of the image window, then the left side; overlap is only
        // the fallback when the work area has no room on either side.
        if let Ok(at) = main.outer_position() {
            let over = main.outer_size();
            let mine = window.outer_size();
            let gap = (em / 2).max(4);
            let (x, y) = room::tool_window_pos(
                ((over.width, over.height), (at.x, at.y)),
                (mine.width, mine.height),
                gap,
                area,
            );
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
                }
                if let Some(tool) = self.tool.as_mut() {
                    tool.form.mouse_leave();
                }
                self.redraw_tool_window_later();
            }
            WindowEvent::CursorMoved { position, .. } if !input_blocked => {
                self.tool_window_pointer_moved(position)
            }
            WindowEvent::CursorMoved { .. } => {}
            WindowEvent::CursorLeft { .. } => {
                if let Some(tool) = self.tool.as_mut() {
                    tool.form.mouse_leave();
                }
                self.redraw_tool_window_later();
            }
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
        }
    }

    fn tool_window_pointer_moved(&mut self, position: PhysicalPosition<f64>) {
        if let Some(win) = self.tool_win.as_mut() {
            win.cursor = (position.x, position.y);
        }
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let ev = tool.form.mouse_move(position.x as i32, position.y as i32);
        self.tool_event(ev);
    }

    fn tool_window_pressed(&mut self) {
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
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        // Inspect the hit before the press consumes it: in list-like tools a double-click
        // activates the row, exactly as in an embedded panel.
        let part = tool.form.part_at(x, y);
        // 无边框的条没有系统标题栏：按在格子之外的空白处就是抓住条拖动
        if part.is_none() && tool.wants_frameless() && clicks <= 1 {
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
    }

    /// IME events: preedit text is shown at the caret, committed text enters the input.
    fn tool_window_ime(&mut self, event: Ime) {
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
        let size = win.window.inner_size();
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
            // Frameless shells have no system window border; draw a 1px edge so the
            // strip separates cleanly from dark and light backgrounds alike.
            if tool.wants_frameless() && cw > 0 && ch > 0 {
                let edge = theme.panel_edge;
                canvas.fill_rect(0, 0, cw, 1, edge);
                canvas.fill_rect(0, ch as i32 - 1, cw, 1, edge);
                canvas.fill_rect(0, 0, 1, ch, edge);
                canvas.fill_rect(cw as i32 - 1, 0, 1, ch, edge);
            }
        }
        let _ = buf.present();

        let title = format!("{} - pikna", tool.form.title());
        win.window.set_title(&title);
        // Hidden rows and font metrics can change the natural height. The shell is not
        // user-resizable, so it follows the form's current minimum size itself.
        let (min_w, min_h) = tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        if min != win.min {
            win.min = min;
            win.window
                .set_min_inner_size(Some(PhysicalSize::new(min.0, min.1)));
            let _ = win
                .window
                .request_inner_size(PhysicalSize::new(min.0, min.1));
        }

        // The caret was just laid out: keep the IME switch and candidate position exact.
        let wants = tool.form.wants_text();
        let at = if wants { tool.form.caret_rect() } else { None };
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
