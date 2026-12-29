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
use winit::platform::{
    wayland::WindowAttributesExtWayland,
    x11::{WindowAttributesExtX11, WindowType},
};
use winit::window::{Window, WindowButtons, WindowId, WindowLevel};

use super::annotate::popup::{PopupDrag, PopupSpec};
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
    tip_target: Option<(form::Rect, String)>,
    tip_at: Option<Instant>,
    tip_shown: bool,
    tip_popup: Option<TipPopup>,
    /// Hover dwell timers for auto-opening / auto-closing `⋮` OutputMenu.
    more_hover_at: Option<Instant>,
    more_close_at: Option<Instant>,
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

    /// Whether Ctrl/Cmd is currently held inside the independent tool window.
    pub(in crate::app) fn ctrl_held(&self) -> bool {
        self.mods.control_key() || self.mods.super_key()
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

    /// Handle events belonging to the interactive visual popup (`pikna-popup`).
    pub(in crate::app) fn popup_window_event(&mut self, event: WindowEvent) {
        let input_blocked = self.dialog_open() || self.modal.is_some();
        match event {
            WindowEvent::RedrawRequested => self.redraw_tool_popup(),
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

        let anchor = self
            .tool
            .as_ref()
            .and_then(|t| t.form.cell_rect_by_id(spec.anchor_id()));
        let Some(cell) = anchor else {
            return;
        };
        let theme = *self.theme();
        let font_px = self.font_px;
        let Some(win) = self.tool_win.as_mut() else {
            return;
        };
        let em = text_px(font_px, win.scale);
        let (pw, ph) = spec.size(em, cell.w);
        let Ok(origin) = win.window.inner_position() else {
            return;
        };
        let win_h = win.window.inner_size().height as i32;
        let area = platform::work_area(win.window.current_monitor());
        let (ax0, ay0, aw, ah) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let max_x = (ax0 + aw - pw as i32 - 4).max(ax0 + 4);
        let raw_x = if matches!(spec, PopupSpec::OutputMenu { .. }) {
            origin.x + cell.right() - pw as i32
        } else {
            origin.x + cell.x
        };
        let px = raw_x.clamp(ax0 + 4, max_x);
        let below = origin.y + win_h + 2;
        let above = origin.y - ph as i32 - 2;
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
                let mut a = attrs.with_skip_taskbar(true);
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
        let Some((cell, label)) = win.tip_target.clone() else {
            return;
        };
        let em = text_px(self.font_px, win.scale);
        let (tw, th) = overlay::tooltip_size(&mut self.text, em, &label);
        if tw <= 0 || th <= 0 {
            return;
        }
        let Ok(origin) = win.window.inner_position() else {
            return;
        };
        let area = platform::work_area(win.window.current_monitor());
        let (area_x, area_y, area_w, area_h) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let gap = ((em as f32 * 0.35).round() as i32).max(4);
        let win_h = win.window.inner_size().height as i32;
        let (ax, aw) = (origin.x + cell.x, cell.w);
        let max_x = (area_x + area_w - tw - 4).max(area_x + 4);
        let px = (ax + (aw - tw) / 2).clamp(area_x + 4, max_x);
        // Place outside the tool strip so tooltips never cover neighboring rows:
        // cells in the upper half prefer above the strip, lower half prefer below.
        let prefer_above = cell.y + cell.h / 2 < win_h / 2;
        let above_strip = origin.y - th - gap;
        let below_strip = origin.y + win_h + gap;
        let py = if prefer_above {
            if above_strip >= area_y + 4 {
                above_strip
            } else {
                below_strip.min(area_y + area_h - th - 4)
            }
        } else if below_strip + th <= area_y + area_h - 4 {
            below_strip
        } else {
            above_strip.max(area_y + 4)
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
                let mut a = attrs.with_skip_taskbar(true);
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
        let (x, y) = (position.x as i32, position.y as i32);
        let (ev, next_tip, over_more, output_open, more_hover_open) = {
            let Some(tool) = self.tool.as_mut() else {
                return;
            };
            let ev = tool.form.mouse_move(x, y);
            let tip = tool.form.hover_tip();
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
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        // Inspect the hit before the press consumes it: in list-like tools a double-click
        // activates the row, exactly as in an embedded panel.
        let part = tool.form.part_at(x, y);
        // 无边框的条没有系统标题栏：按在格子之外的空白处就是抓住条拖动
        if part.is_none() && tool.wants_frameless() && clicks <= 1 {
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
            win.tip_target = tool.form.hover_tip();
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
            win.tip_target = tool.form.hover_tip();
            if win.tip_target.is_some() {
                win.tip_shown = true;
                win.tip_at = None;
            }
        }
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
                    theme.primary_bg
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

        let title = format!("{} - pikna", tool.form.title());
        win.window.set_title(&title);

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
