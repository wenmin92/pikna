//! Floating two-tier Snipaste annotation toolbar (`Row 1` + variable-width `Row 2` +
//! visual popup + hover tooltips) and floating context menu owned by the `pikna __pin` host.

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
use winit::window::{Window, WindowId, WindowLevel};

use crate::app::annotate_popup::{PopupDrag, PopupSpec};
use crate::app::{form_key, PinAnnotate};
use crate::platform::{self, MenuEntry};
use crate::ui::canvas::Canvas;
use crate::ui::form::{self, Event};
use crate::ui::menu::{Menu, Outcome as MenuOutcome};
use crate::ui::overlay;
use crate::ui::text::Text;
use crate::ui::theme::Theme;

const TIP_DELAY: Duration = Duration::from_millis(280);

/// Which floating toolbar surface received an event.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SurfaceRole {
    Main,
    Sub,
    Popup,
}

/// Actions sent from [`PinToolbar`] back to the owning `Shown` pin window.
pub enum BarAction {
    None,
    FormEvent(Event),
    Key(KeyEvent, ModifiersState),
    Ime(Ime),
    PopupAction,
    MoreHover(bool),
    SplitPopover(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TipAnchor {
    Main(form::Rect),
    Sub(form::Rect),
}

#[derive(Clone, Copy, Debug)]
struct StripDrag {
    is_right: bool,
    from_sub: bool,
    start_screen: (i32, i32),
    start_main: (i32, i32),
    press_local: (i32, i32),
    engaged: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WinCorners {
    Sharp,
    Small,
    Round,
}

struct OwnedSurface {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    size: (u32, u32),
    pos: (i32, i32),
    visible: bool,
    cursor: (f64, f64),
    corners: WinCorners,
}

impl OwnedSurface {
    #[allow(clippy::too_many_arguments)]
    fn create(
        el: &ActiveEventLoop,
        title: &str,
        owner: &Window,
        size: (u32, u32),
        pos: (i32, i32),
        on_top: bool,
        corners: WinCorners,
        #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(unused_variables))]
        class_name: &str,
    ) -> Option<Self> {
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_active(false)
            .with_window_level(if on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            })
            .with_inner_size(PhysicalSize::new(size.0.max(1), size.1.max(1)))
            .with_position(PhysicalPosition::new(pos.0, pos.1));
        #[cfg(windows)]
        let attrs = {
            let pref = match corners {
                WinCorners::Sharp => CornerPreference::DoNotRound,
                WinCorners::Small => CornerPreference::RoundSmall,
                WinCorners::Round => CornerPreference::Round,
            };
            attrs
                .with_skip_taskbar(true)
                .with_min_inner_size(PhysicalSize::new(1, 1))
                .with_corner_preference(pref)
                .with_owner_window(platform::native_handle(owner) as isize)
        };
        #[cfg(not(windows))]
        let _ = owner;
        #[cfg(all(unix, not(target_os = "macos")))]
        let attrs = WindowAttributesExtWayland::with_name(
            WindowAttributesExtX11::with_name(
                attrs.with_x11_window_type(vec![WindowType::Utility]),
                "pikna",
                class_name,
            ),
            "pikna",
            class_name,
        );
        let window = el.create_window(attrs).ok().map(Rc::new)?;
        platform::colorspace::mark_srgb(&window);
        platform::popup::apply(&window);
        #[cfg(windows)]
        let _ = window.request_inner_size(PhysicalSize::new(size.0.max(1), size.1.max(1)));
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|ctx| softbuffer::Surface::new(&ctx, window.clone()))
            .ok()?;
        Some(Self {
            window,
            surface,
            size: (size.0.max(1), size.1.max(1)),
            pos,
            visible: false,
            cursor: (0.0, 0.0),
            corners,
        })
    }

    fn set_corners(&mut self, corners: WinCorners) {
        if self.corners == corners {
            return;
        }
        self.corners = corners;
        #[cfg(windows)]
        {
            let pref = match corners {
                WinCorners::Sharp => CornerPreference::DoNotRound,
                WinCorners::Small => CornerPreference::RoundSmall,
                WinCorners::Round => CornerPreference::Round,
            };
            self.window.set_corner_preference(pref);
            platform::popup::apply(&self.window);
        }
    }

    fn set_level(&mut self, on_top: bool) {
        self.window.set_window_level(if on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
        platform::popup::apply(&self.window);
    }

    fn set_geometry(&mut self, pos: (i32, i32), size: (u32, u32)) -> bool {
        let resized = self.size != size;
        if resized {
            self.size = size;
            let _ = self
                .window
                .request_inner_size(PhysicalSize::new(size.0.max(1), size.1.max(1)));
        }
        if self.pos != pos {
            self.pos = pos;
            self.window
                .set_outer_position(PhysicalPosition::new(pos.0, pos.1));
        }
        resized
    }

    fn hide(&mut self) {
        if self.visible {
            self.window.set_visible(false);
            self.visible = false;
        }
    }

    fn show(&mut self) {
        if !self.visible {
            self.window.set_visible(true);
            platform::popup::apply(&self.window);
            #[cfg(windows)]
            let _ = self
                .window
                .request_inner_size(PhysicalSize::new(self.size.0.max(1), self.size.1.max(1)));
            self.visible = true;
        }
    }
}

/// Floating two-tier annotation toolbar shared across all Pin windows.
pub struct PinToolbar {
    main: Option<OwnedSurface>,
    sub: Option<OwnedSurface>,
    popup: Option<OwnedSurface>,
    tip: Option<OwnedSurface>,
    mods: ModifiersState,
    scale: f64,
    drag: Option<StripDrag>,
    popup_drag: PopupDrag,
    popup_hover: Option<(i32, i32)>,
    tip_target: Option<(TipAnchor, String)>,
    tip_at: Option<Instant>,
    tip_shown: bool,
    more_hover_at: Option<Instant>,
    more_close_at: Option<Instant>,
    last_main_pos: Option<(i32, i32)>,
}

impl PinToolbar {
    pub fn new() -> Self {
        Self {
            main: None,
            sub: None,
            popup: None,
            tip: None,
            mods: ModifiersState::empty(),
            scale: 1.0,
            drag: None,
            popup_drag: PopupDrag::None,
            popup_hover: None,
            tip_target: None,
            tip_at: None,
            tip_shown: false,
            more_hover_at: None,
            more_close_at: None,
            last_main_pos: None,
        }
    }

    pub fn role_of(&self, id: WindowId) -> Option<SurfaceRole> {
        if self.main.as_ref().is_some_and(|w| w.window.id() == id) {
            return Some(SurfaceRole::Main);
        }
        if self.sub.as_ref().is_some_and(|w| w.window.id() == id) {
            return Some(SurfaceRole::Sub);
        }
        if self.popup.as_ref().is_some_and(|w| w.window.id() == id) {
            return Some(SurfaceRole::Popup);
        }
        None
    }

    pub fn hide(&mut self) {
        self.drag = None;
        self.popup_drag = PopupDrag::None;
        self.popup_hover = None;
        self.tip_target = None;
        self.tip_at = None;
        self.tip_shown = false;
        self.more_hover_at = None;
        self.more_close_at = None;
        self.last_main_pos = None;
        if let Some(w) = &mut self.tip {
            w.hide();
        }
        if let Some(w) = &mut self.popup {
            w.hide();
        }
        if let Some(w) = &mut self.sub {
            w.hide();
        }
        if let Some(w) = &mut self.main {
            w.hide();
        }
    }

    pub fn ctrl_held(&self) -> bool {
        self.mods.control_key() || self.mods.super_key()
    }

    /// Last modifier state observed by any floating Pin toolbar surface.
    pub fn mods(&self) -> ModifiersState {
        self.mods
    }

    /// Ensure the toolbar matches the active Pin window's position, tool sub-bar, and popup.
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        el: &ActiveEventLoop,
        pin_win: &Window,
        on_top: bool,
        anno: &mut PinAnnotate,
        text: &mut Text,
        theme: &Theme,
        font_px: u32,
        reposition: bool,
    ) {
        self.scale = pin_win.scale_factor();
        let em = text_px(font_px, self.scale);
        let (mw, mh) = measure_strip(&mut anno.form, em);
        let main_pos = if !reposition {
            if let Some(p) = self.last_main_pos {
                p
            } else {
                anchor_bar_pos(pin_win, (mw, mh))
            }
        } else {
            let p = anchor_bar_pos(pin_win, (mw, mh));
            self.last_main_pos = Some(p);
            p
        };

        if self.main.is_none() {
            self.main = OwnedSurface::create(
                el,
                "pikna-pin-bar",
                pin_win,
                (mw, mh),
                main_pos,
                on_top,
                WinCorners::Sharp,
                "pikna-pin-bar",
            );
        }
        if let Some(m) = &mut self.main {
            m.set_level(on_top);
            m.set_geometry(main_pos, (mw, mh));
            paint_strip(m, &mut anno.form, text, theme, em);
            m.show();
            m.window.set_ime_allowed(anno.wants_ime());
        }

        // Row 2 variable-width floating strip.
        let main_ref = self.main.as_ref().map(|m| (m.pos, m.size));
        if let (Some((mx, my)), Some(sub_form)) = (main_ref.map(|(p, _)| p), anno.sub_form_mut()) {
            let (_, mh_now) = main_ref.map(|(_, s)| s).unwrap_or((mw, mh));
            let (sw, sh) = measure_strip(sub_form, em);
            let sub_pos = sub_strip_pos(pin_win, (mx, my), mh_now, (sw, sh));
            if self.sub.is_none() {
                if let Some(m) = &self.main {
                    self.sub = OwnedSurface::create(
                        el,
                        "pikna-pin-sub",
                        &m.window,
                        (sw, sh),
                        sub_pos,
                        on_top,
                        WinCorners::Sharp,
                        "pikna-pin-sub",
                    );
                }
            }
            if let Some(s) = &mut self.sub {
                s.set_level(on_top);
                s.set_geometry(sub_pos, (sw, sh));
                paint_strip(s, sub_form, text, theme, em);
                s.show();
                s.window.set_ime_allowed(anno.wants_ime());
            }
        } else if let Some(s) = &mut self.sub {
            s.hide();
        }

        self.sync_popup(el, pin_win, on_top, anno, text, theme, em);
        self.sync_tip(el, pin_win, on_top, text, theme, em);
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_popup(
        &mut self,
        el: &ActiveEventLoop,
        pin_win: &Window,
        on_top: bool,
        anno: &PinAnnotate,
        text: &mut Text,
        theme: &Theme,
        em: u32,
    ) {
        let Some(spec) = anno.popup_spec() else {
            self.popup_drag = PopupDrag::None;
            self.popup_hover = None;
            if let Some(p) = &mut self.popup {
                p.hide();
            }
            return;
        };
        if let Some(t) = &mut self.tip {
            t.hide();
        }
        let (cell, on_sub) = if let Some(r) = anno.form.cell_rect_by_id(spec.anchor_id()) {
            (r, false)
        } else if let Some(r) = anno
            .sub_form()
            .and_then(|f| f.cell_rect_by_id(spec.anchor_id()))
        {
            (r, true)
        } else {
            return;
        };
        let (pw, ph) = spec.size(em, cell.w);
        let (ox, oy, bar_h) = if on_sub {
            let Some(s) = &self.sub else { return };
            (s.pos.0, s.pos.1, s.size.1 as i32)
        } else {
            let Some(m) = &self.main else { return };
            (m.pos.0, m.pos.1, m.size.1 as i32)
        };
        let area = platform::work_area(pin_win.current_monitor());
        let (ax0, ay0, aw, ah) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let max_x = (ax0 + aw - pw as i32 - 4).max(ax0 + 4);
        let raw_x = if matches!(spec, PopupSpec::OutputMenu { .. }) {
            ox + cell.right() + 1 - pw as i32
        } else {
            ox + cell.x
        };
        let px = raw_x.clamp(ax0 + 4, max_x);
        let below = oy + bar_h + 1;
        let above = self.main.as_ref().map_or(oy, |m| m.pos.1) - ph as i32 - 1;
        let py = if below + ph as i32 <= ay0 + ah - 4 {
            below
        } else if above >= ay0 + 4 {
            above
        } else {
            below.min(ay0 + ah - ph as i32 - 4).max(ay0 + 4)
        };
        let corners = if spec.is_compact_list() {
            WinCorners::Small
        } else {
            WinCorners::Round
        };
        if self.popup.is_none() {
            if let Some(m) = &self.main {
                self.popup = OwnedSurface::create(
                    el,
                    "pikna-pin-popup",
                    &m.window,
                    (pw, ph),
                    (px, py),
                    on_top,
                    corners,
                    "pikna-pin-popup",
                );
            }
        }
        if let Some(p) = &mut self.popup {
            p.set_corners(corners);
            p.set_level(on_top);
            p.set_geometry((px, py), (pw, ph));
            paint_popup(p, &spec, text, theme, em, self.popup_hover);
            p.show();
        }
    }

    fn sync_tip(
        &mut self,
        el: &ActiveEventLoop,
        pin_win: &Window,
        on_top: bool,
        text: &mut Text,
        theme: &Theme,
        em: u32,
    ) {
        if !self.tip_shown || self.popup.as_ref().is_some_and(|p| p.visible) {
            if let Some(t) = &mut self.tip {
                t.hide();
            }
            return;
        }
        let Some((anchor, label)) = self.tip_target.clone() else {
            if let Some(t) = &mut self.tip {
                t.hide();
            }
            return;
        };
        let (tw, th) = overlay::tooltip_size(text, em, &label);
        if tw <= 0 || th <= 0 {
            return;
        }
        let Some((mx, my, mh)) = self
            .main
            .as_ref()
            .map(|m| (m.pos.0, m.pos.1, m.size.1 as i32))
        else {
            return;
        };
        let gap = ((em as f32 * 0.35).round() as i32).max(4);
        let (ax, aw, prefer_above, above_y, below_y) = match anchor {
            TipAnchor::Main(cell) => (
                mx + cell.x,
                cell.w,
                true,
                my - th - gap,
                self.sub
                    .as_ref()
                    .filter(|s| s.visible)
                    .map_or(my + mh + gap, |s| s.pos.1 + s.size.1 as i32 + gap),
            ),
            TipAnchor::Sub(cell) => {
                let (sx, sy, sh) = self
                    .sub
                    .as_ref()
                    .map_or((mx, my, mh), |s| (s.pos.0, s.pos.1, s.size.1 as i32));
                (sx + cell.x, cell.w, false, my - th - gap, sy + sh + gap)
            }
        };
        let area = platform::work_area(pin_win.current_monitor());
        let (ax0, ay0, area_w, area_h) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let tx = (ax + aw / 2 - tw / 2).clamp(ax0 + 4, (ax0 + area_w - tw - 4).max(ax0 + 4));
        let ty = if prefer_above && above_y >= ay0 + 4 {
            above_y
        } else if below_y + th <= ay0 + area_h - 4 {
            below_y
        } else {
            above_y.max(ay0 + 4)
        };
        if self.tip.is_none() {
            if let Some(m) = &self.main {
                self.tip = OwnedSurface::create(
                    el,
                    "pikna-pin-tip",
                    &m.window,
                    (tw as u32, th as u32),
                    (tx, ty),
                    on_top,
                    WinCorners::Small,
                    "pikna-pin-tip",
                );
            }
        }
        if let Some(t) = &mut self.tip {
            t.set_geometry((tx, ty), (tw as u32, th as u32));
            let (Some(nw), Some(nh)) = (NonZeroU32::new(tw as u32), NonZeroU32::new(th as u32))
            else {
                return;
            };
            if t.surface.resize(nw, nh).is_ok() {
                if let Ok(mut buf) = t.surface.buffer_mut() {
                    let mut c = Canvas::with_theme(&mut buf, tw as usize, th as usize, theme);
                    overlay::tooltip_at(&mut c, text, em, 0, 0, &label, false);
                    let _ = buf.present();
                }
            }
            t.show();
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let mut due: Option<Instant> = None;
        for t in [self.tip_at, self.more_hover_at, self.more_close_at]
            .into_iter()
            .flatten()
        {
            due = Some(due.map_or(t, |cur| cur.min(t)));
        }
        due
    }

    pub fn tick_timers(&mut self, now: Instant, anno: &mut PinAnnotate) -> bool {
        let mut changed = false;
        if self.tip_at.is_some_and(|at| now >= at) {
            self.tip_at = None;
            if self.tip_target.is_some() {
                self.tip_shown = true;
                changed = true;
            }
        }
        if self.more_hover_at.is_some_and(|at| now >= at) {
            self.more_hover_at = None;
            anno.hover_more(true);
            changed = true;
        }
        if self.more_close_at.is_some_and(|at| now >= at) {
            self.more_close_at = None;
            anno.hover_more(false);
            changed = true;
        }
        changed
    }

    pub fn handle_event(
        &mut self,
        role: SurfaceRole,
        event: WindowEvent,
        anno: &mut PinAnnotate,
        text: &mut Text,
        font_px: u32,
    ) -> BarAction {
        match event {
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                BarAction::None
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed => BarAction::Key(event, self.mods),
            WindowEvent::Ime(ime) => BarAction::Ime(ime),
            _ => match role {
                SurfaceRole::Main => self.handle_bar(false, event, anno),
                SurfaceRole::Sub => self.handle_bar(true, event, anno),
                SurfaceRole::Popup => self.handle_popup(event, anno, text, font_px),
            },
        }
    }

    fn handle_bar(
        &mut self,
        from_sub: bool,
        event: WindowEvent,
        anno: &mut PinAnnotate,
    ) -> BarAction {
        match event {
            WindowEvent::Focused(false) => {
                self.mods = ModifiersState::empty();
                if from_sub {
                    if let Some(f) = anno.sub_form_mut() {
                        f.cancel_drag();
                        f.mouse_leave();
                    }
                } else {
                    anno.form.cancel_drag();
                    anno.form.mouse_leave();
                }
                self.update_tip(None);
                BarAction::None
            }
            WindowEvent::CursorLeft { .. } => {
                if from_sub {
                    if let Some(f) = anno.sub_form_mut() {
                        f.mouse_leave();
                    }
                } else {
                    anno.form.mouse_leave();
                    self.more_hover_at = None;
                    if anno.more_is_hover_open() {
                        self.more_close_at = Some(Instant::now() + Duration::from_millis(180));
                    }
                }
                self.update_tip(None);
                BarAction::None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as i32, position.y as i32);
                let screen_pt = if from_sub {
                    let Some(s) = &mut self.sub else {
                        return BarAction::None;
                    };
                    s.cursor = (position.x, position.y);
                    (s.pos.0 + x, s.pos.1 + y)
                } else {
                    let Some(m) = &mut self.main else {
                        return BarAction::None;
                    };
                    m.cursor = (position.x, position.y);
                    (m.pos.0 + x, m.pos.1 + y)
                };
                if self.advance_drag(screen_pt, anno) {
                    return BarAction::None;
                }
                let (ev, next_tip) = if from_sub {
                    let Some(f) = anno.sub_form_mut() else {
                        return BarAction::None;
                    };
                    let ev = map_sub_event(f.mouse_move(x, y));
                    (ev, f.hover_tip().map(|(r, s)| (TipAnchor::Sub(r), s)))
                } else {
                    let ev = anno.form.mouse_move(x, y);
                    let over_more = anno
                        .form
                        .cell_rect_by_id("more")
                        .is_some_and(|r| r.contains(x, y));
                    if over_more {
                        self.more_close_at = None;
                        if self.more_hover_at.is_none() && anno.popup_spec().is_none() {
                            self.more_hover_at = Some(Instant::now() + Duration::from_millis(180));
                        }
                    } else {
                        self.more_hover_at = None;
                        if anno.more_is_hover_open() {
                            self.more_close_at = Some(Instant::now() + Duration::from_millis(180));
                        }
                    }
                    (
                        ev,
                        anno.form.hover_tip().map(|(r, s)| (TipAnchor::Main(r), s)),
                    )
                };
                self.update_tip(next_tip);
                if ev != Event::None {
                    BarAction::FormEvent(ev)
                } else {
                    BarAction::None
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => match state {
                ElementState::Pressed => {
                    self.begin_drag(true, from_sub);
                    BarAction::None
                }
                ElementState::Released => {
                    if let Some(id) = self.end_drag(true, from_sub, anno) {
                        BarAction::SplitPopover(id)
                    } else {
                        BarAction::None
                    }
                }
            },
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.update_tip(None);
                let (x, y) = if from_sub {
                    self.sub
                        .as_ref()
                        .map_or((0, 0), |s| (s.cursor.0 as i32, s.cursor.1 as i32))
                } else {
                    self.main
                        .as_ref()
                        .map_or((0, 0), |m| (m.cursor.0 as i32, m.cursor.1 as i32))
                };
                if from_sub {
                    let corner_id = anno.sub_form().and_then(|f| {
                        ["shape_rect", "mag_rect"].into_iter().find(|&id| {
                            f.cell_rect_by_id(id).is_some_and(|r| {
                                r.contains(x, y) && x >= r.right() - 12 && y >= r.bottom() - 12
                            })
                        })
                    });
                    if let Some(id) = corner_id {
                        return BarAction::SplitPopover(id);
                    }
                }
                let allow_drag = if from_sub {
                    anno.sub_form().is_none_or(|f| {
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
                } else {
                    true
                };
                if allow_drag {
                    self.begin_drag(false, from_sub);
                }
                let ev = if from_sub {
                    let Some(f) = anno.sub_form_mut() else {
                        return BarAction::None;
                    };
                    map_sub_event(f.mouse_down_n(x, y, 1))
                } else {
                    anno.form.mouse_down_n(x, y, 1)
                };
                if ev != Event::None {
                    BarAction::FormEvent(ev)
                } else {
                    BarAction::None
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if self.drag.as_ref().is_some_and(|d| d.engaged) {
                    let _ = self.end_drag(false, from_sub, anno);
                    if from_sub {
                        if let Some(f) = anno.sub_form_mut() {
                            f.cancel_drag();
                            f.mouse_leave();
                        }
                    } else {
                        anno.form.cancel_drag();
                        anno.form.mouse_leave();
                    }
                    return BarAction::None;
                }
                let _ = self.end_drag(false, from_sub, anno);
                let (x, y) = if from_sub {
                    self.sub
                        .as_ref()
                        .map_or((0, 0), |s| (s.cursor.0 as i32, s.cursor.1 as i32))
                } else {
                    self.main
                        .as_ref()
                        .map_or((0, 0), |m| (m.cursor.0 as i32, m.cursor.1 as i32))
                };
                let ev = if from_sub {
                    match anno.sub_form_mut() {
                        Some(f) if f.captures_mouse() => map_sub_event(f.mouse_up(x, y)),
                        _ => Event::None,
                    }
                } else if anno.form.captures_mouse() {
                    anno.form.mouse_up(x, y)
                } else {
                    Event::None
                };
                if ev != Event::None {
                    BarAction::FormEvent(ev)
                } else {
                    BarAction::None
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                if steps == 0.0 {
                    return BarAction::None;
                }
                let (x, y) = if from_sub {
                    self.sub
                        .as_ref()
                        .map_or((0, 0), |s| (s.cursor.0 as i32, s.cursor.1 as i32))
                } else {
                    self.main
                        .as_ref()
                        .map_or((0, 0), |m| (m.cursor.0 as i32, m.cursor.1 as i32))
                };
                let ev = if from_sub {
                    match anno.sub_form_mut() {
                        Some(f) => map_sub_event(f.wheel(x, y, steps)),
                        None => Event::None,
                    }
                } else {
                    anno.form.wheel(x, y, steps)
                };
                if ev != Event::None {
                    BarAction::FormEvent(ev)
                } else {
                    BarAction::None
                }
            }
            _ => BarAction::None,
        }
    }

    fn handle_popup(
        &mut self,
        event: WindowEvent,
        anno: &mut PinAnnotate,
        text: &mut Text,
        font_px: u32,
    ) -> BarAction {
        let em = text_px(font_px, self.scale);
        match event {
            WindowEvent::CursorLeft { .. } => {
                self.popup_hover = None;
                if anno.more_is_hover_open() {
                    self.more_close_at = Some(Instant::now() + Duration::from_millis(180));
                }
                BarAction::MoreHover(false)
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as i32, position.y as i32);
                self.more_close_at = None;
                self.popup_hover = Some((x, y));
                let size = self
                    .popup
                    .as_mut()
                    .map(|p| {
                        p.cursor = (position.x, position.y);
                        (p.size.0 as i32, p.size.1 as i32)
                    })
                    .unwrap_or((1, 1));
                if self.popup_drag != PopupDrag::None {
                    if let Some(spec) = anno.popup_spec() {
                        if let Some(act) = spec.mouse_drag(self.popup_drag, (x, y), size, em, text)
                        {
                            anno.popup_action(act);
                            return BarAction::PopupAction;
                        }
                    }
                }
                BarAction::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y, size) = self
                    .popup
                    .as_ref()
                    .map(|p| {
                        (
                            p.cursor.0 as i32,
                            p.cursor.1 as i32,
                            (p.size.0 as i32, p.size.1 as i32),
                        )
                    })
                    .unwrap_or((0, 0, (1, 1)));
                if let Some(spec) = anno.popup_spec() {
                    let (act, drag) = spec.mouse_down(x, y, size.0, size.1, em, text);
                    self.popup_drag = drag;
                    if let Some(act) = act {
                        anno.popup_action(act);
                        return BarAction::PopupAction;
                    }
                }
                BarAction::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.popup_drag = PopupDrag::None;
                BarAction::None
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                let dir = if steps > 0.0 {
                    1
                } else if steps < 0.0 {
                    -1
                } else {
                    return BarAction::None;
                };
                let y = self.popup.as_ref().map_or(0, |p| p.cursor.1 as i32);
                if let Some(spec) = anno.popup_spec() {
                    if let Some(act) = spec.wheel(dir, y, em) {
                        anno.popup_action(act);
                        return BarAction::PopupAction;
                    }
                }
                BarAction::None
            }
            _ => BarAction::None,
        }
    }

    fn begin_drag(&mut self, is_right: bool, from_sub: bool) {
        let Some(main_pos) = self.main.as_ref().map(|m| m.pos) else {
            return;
        };
        let (lx, ly, ox, oy) = if from_sub {
            let Some(s) = &self.sub else { return };
            (s.cursor.0 as i32, s.cursor.1 as i32, s.pos.0, s.pos.1)
        } else {
            let Some(m) = &self.main else { return };
            (m.cursor.0 as i32, m.cursor.1 as i32, m.pos.0, m.pos.1)
        };
        self.drag = Some(StripDrag {
            is_right,
            from_sub,
            start_screen: (ox + lx, oy + ly),
            start_main: main_pos,
            press_local: (lx, ly),
            engaged: false,
        });
    }

    fn advance_drag(&mut self, screen_pt: (i32, i32), anno: &mut PinAnnotate) -> bool {
        let Some(mut d) = self.drag else {
            return false;
        };
        let dx = screen_pt.0 - d.start_screen.0;
        let dy = screen_pt.1 - d.start_screen.1;
        let mut newly = false;
        if !d.engaged && (dx.abs() >= 5 || dy.abs() >= 5) {
            d.engaged = true;
            newly = true;
        }
        self.drag = Some(d);
        if !d.engaged {
            return false;
        }
        if newly {
            anno.form.cancel_drag();
            anno.form.mouse_leave();
            if let Some(f) = anno.sub_form_mut() {
                f.cancel_drag();
                f.mouse_leave();
            }
            anno.dismiss_popup();
        }
        let next = (d.start_main.0 + dx, d.start_main.1 + dy);
        self.last_main_pos = Some(next);
        let mh = self.main.as_ref().map_or(34, |m| m.size.1);
        if let Some(m) = &mut self.main {
            m.set_geometry(next, m.size);
        }
        if let Some(s) = &mut self.sub {
            if s.visible {
                let sp = (next.0, next.1 + mh as i32 + 2);
                s.set_geometry(sp, s.size);
            }
        }
        true
    }

    fn end_drag(
        &mut self,
        is_right: bool,
        from_sub: bool,
        anno: &PinAnnotate,
    ) -> Option<&'static str> {
        let d = match self.drag {
            Some(d) if d.is_right == is_right && d.from_sub == from_sub => self.drag.take()?,
            _ => return None,
        };
        if d.engaged || !is_right {
            return None;
        }
        let (x, y) = d.press_local;
        let f = if from_sub {
            anno.sub_form()?
        } else {
            &anno.form
        };
        f.action_id_at(x, y)
    }

    fn update_tip(&mut self, next: Option<(TipAnchor, String)>) {
        if self.tip_target != next {
            let was = self.tip_shown;
            self.tip_target = next;
            match &self.tip_target {
                Some(_) if was => {
                    self.tip_shown = true;
                    self.tip_at = None;
                }
                Some(_) => {
                    self.tip_shown = false;
                    self.tip_at = Some(Instant::now() + TIP_DELAY);
                }
                None => {
                    self.tip_shown = false;
                    self.tip_at = None;
                    if let Some(t) = &mut self.tip {
                        t.hide();
                    }
                }
            }
        }
    }
}

/// Floating context menu window for Pin windows (sized generously so small pins never clip it).
pub struct PinContextMenu {
    win: Option<OwnedSurface>,
    menu: Option<Menu>,
    em: u32,
}

impl PinContextMenu {
    pub fn new() -> Self {
        Self {
            win: None,
            menu: None,
            em: 14,
        }
    }

    pub fn owns(&self, id: WindowId) -> bool {
        self.win
            .as_ref()
            .is_some_and(|w| w.visible && w.window.id() == id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        el: &ActiveEventLoop,
        owner: &Window,
        at_screen: (i32, i32),
        entries: &[MenuEntry],
        theme: &Theme,
        text: &mut Text,
        font_px: u32,
    ) {
        let em = text_px(font_px, owner.scale_factor());
        self.em = em;
        let max_w = (em as i32 * 18).max(200);
        let est_h = entries
            .iter()
            .map(|e| match e {
                MenuEntry::Separator => (em as f32 * 0.6).round() as i32,
                _ => (em as f32 * 1.9).round() as i32,
            })
            .sum::<i32>()
            + em as i32;
        let (mw, mh) = (max_w.max(200), est_h.max(80));
        let area = platform::work_area(owner.current_monitor());
        let (ax0, ay0, aw, ah) = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let x = at_screen.0.clamp(ax0 + 4, (ax0 + aw - mw - 4).max(ax0 + 4));
        let y = at_screen.1.clamp(ay0 + 4, (ay0 + ah - mh - 4).max(ay0 + 4));
        let menu = Menu::open(entries, (0, 0), (mw, mh), em);
        if self.win.is_none() {
            self.win = OwnedSurface::create(
                el,
                "pikna-pin-menu",
                owner,
                (mw as u32, mh as u32),
                (x, y),
                true,
                WinCorners::Round,
                "pikna-pin-menu",
            );
        }
        if let Some(w) = &mut self.win {
            w.set_geometry((x, y), (mw as u32, mh as u32));
        }
        self.menu = Some(menu);
        self.paint(theme, text);
        if let Some(w) = &mut self.win {
            w.show();
            w.window.focus_window();
        }
    }

    pub fn close(&mut self) {
        self.menu = None;
        if let Some(w) = &mut self.win {
            w.hide();
        }
    }

    pub fn handle_event(
        &mut self,
        event: WindowEvent,
        theme: &Theme,
        text: &mut Text,
    ) -> MenuOutcome {
        let Some(menu) = &mut self.menu else {
            return MenuOutcome::Close;
        };
        let outcome = match event {
            WindowEvent::RedrawRequested => {
                self.paint(theme, text);
                return MenuOutcome::Stay;
            }
            WindowEvent::Focused(false) => MenuOutcome::Close,
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as i32, position.y as i32);
                if let Some(w) = &mut self.win {
                    w.cursor = (position.x, position.y);
                }
                if menu.mouse_move(x, y) {
                    self.paint(theme, text);
                }
                return MenuOutcome::Stay;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self
                    .win
                    .as_ref()
                    .map_or((0, 0), |w| (w.cursor.0 as i32, w.cursor.1 as i32));
                match state {
                    ElementState::Pressed => menu.mouse_down(x, y),
                    ElementState::Released => menu.mouse_up(x, y),
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if event.state == ElementState::Pressed => {
                form_key(&event.logical_key).map_or(MenuOutcome::Stay, |k| menu.key(k))
            }
            _ => return MenuOutcome::Stay,
        };
        match outcome {
            MenuOutcome::Stay => self.paint(theme, text),
            MenuOutcome::Close | MenuOutcome::Chosen(_) => self.close(),
        }
        outcome
    }

    fn paint(&mut self, theme: &Theme, text: &mut Text) {
        let (Some(w), Some(menu)) = (&mut self.win, &self.menu) else {
            return;
        };
        let (pw, ph) = w.size;
        let (Some(nw), Some(nh)) = (NonZeroU32::new(pw), NonZeroU32::new(ph)) else {
            return;
        };
        if w.surface.resize(nw, nh).is_ok() {
            if let Ok(mut buf) = w.surface.buffer_mut() {
                buf.fill(theme.menu.panel_bg);
                let mut c = Canvas::with_theme(&mut buf, pw as usize, ph as usize, theme);
                menu.draw(&mut c, text, self.em);
                let _ = buf.present();
            }
        }
    }
}

fn text_px(font_px: u32, scale: f64) -> u32 {
    (f64::from(font_px) * scale).round().max(10.0) as u32
}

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

fn anchor_bar_pos(pin_win: &Window, bar_size: (u32, u32)) -> (i32, i32) {
    let Ok(pos) = pin_win.outer_position() else {
        return (40, 40);
    };
    let ps = pin_win.inner_size();
    let area = platform::work_area(pin_win.current_monitor());
    let (ax0, ay0, aw, ah) = (
        area.x.round() as i32,
        area.y.round() as i32,
        area.w.round() as i32,
        area.h.round() as i32,
    );
    let (bw, bh) = (bar_size.0 as i32, bar_size.1 as i32);
    let x = (pos.x + (ps.width as i32 - bw) / 2).clamp(ax0 + 4, (ax0 + aw - bw - 4).max(ax0 + 4));
    let below = pos.y + ps.height as i32 + 4;
    let above = pos.y - bh - 40;
    let y = if below + bh + 40 <= ay0 + ah - 4 {
        below
    } else if above >= ay0 + 4 {
        above
    } else {
        below.min(ay0 + ah - bh - 4).max(ay0 + 4)
    };
    (x, y)
}

fn sub_strip_pos(
    pin_win: &Window,
    main_pos: (i32, i32),
    main_h: u32,
    sub_size: (u32, u32),
) -> (i32, i32) {
    let (sw, sh) = (sub_size.0 as i32, sub_size.1 as i32);
    let area = platform::work_area(pin_win.current_monitor());
    let (ax0, ay0, aw, ah) = (
        area.x.round() as i32,
        area.y.round() as i32,
        area.w.round() as i32,
        area.h.round() as i32,
    );
    let x = main_pos.0.clamp(ax0 + 2, (ax0 + aw - sw - 2).max(ax0 + 2));
    let below = main_pos.1 + main_h as i32 + 2;
    let above = main_pos.1 - sh - 2;
    let y = if below + sh <= ay0 + ah - 2 {
        below
    } else if above >= ay0 + 2 {
        above
    } else {
        below.min(ay0 + ah - sh - 2).max(ay0 + 2)
    };
    (x, y)
}

fn paint_strip(
    dst: &mut OwnedSurface,
    form: &mut form::Form,
    text: &mut Text,
    theme: &Theme,
    em: u32,
) {
    let (pw, ph) = dst.size;
    let (Some(nw), Some(nh)) = (NonZeroU32::new(pw), NonZeroU32::new(ph)) else {
        return;
    };
    if dst.surface.resize(nw, nh).is_err() {
        return;
    }
    let Ok(mut buf) = dst.surface.buffer_mut() else {
        return;
    };
    let mut c = Canvas::with_theme(&mut buf, pw as usize, ph as usize, theme);
    form.layout(pw as i32, ph as i32, em);
    form.draw(&mut c, text, em);
    let edge = form::StripColors::from_theme(theme).accent;
    let (cw, ch) = (pw as usize, ph as usize);
    if cw > 0 && ch > 0 {
        c.fill_rect(0, 0, cw, 1, edge);
        c.fill_rect(0, ch as i32 - 1, cw, 1, edge);
        c.fill_rect(0, 0, 1, ch, edge);
        c.fill_rect(cw as i32 - 1, 0, 1, ch, edge);
    }
    let _ = buf.present();
}

fn paint_popup(
    dst: &mut OwnedSurface,
    spec: &PopupSpec,
    text: &mut Text,
    theme: &Theme,
    em: u32,
    hover: Option<(i32, i32)>,
) {
    let (pw, ph) = dst.size;
    let (Some(nw), Some(nh)) = (NonZeroU32::new(pw), NonZeroU32::new(ph)) else {
        return;
    };
    if dst.surface.resize(nw, nh).is_err() {
        return;
    }
    let Ok(mut buf) = dst.surface.buffer_mut() else {
        return;
    };
    let mut c = Canvas::with_theme(&mut buf, pw as usize, ph as usize, theme);
    spec.paint(&mut c, text, em, hover);
    let _ = buf.present();
}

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
