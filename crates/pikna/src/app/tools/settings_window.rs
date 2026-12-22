//! 设置窗口：设置不是盖在图上的面板，而是一个自己的系统窗口。
//!
//! 它有标题栏，能拖到主窗口之外、能改大小，出现的时候正压在主窗口当中（Windows 上还以主窗口为属主：
//! 总在主窗口前面，任务栏上也没有它的按钮）。主窗口照常使用——设置里改什么，主窗口里马上看得到。
//!
//! 窗口里是设置的表单（[`super::settings`]）：整个窗口就是表单的“停靠布局”（[`Form::set_dock`]）。
//! 这里只管窗口本身：建窗口、画、把键盘、鼠标、滚轮、输入法的事件接到表单上，
//! 以及表单要改配置、要办默认程序的事时交给 `App`（[`Outcome`]）。

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Instant;

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState};
#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;
#[cfg(all(unix, not(target_os = "macos")))]
use winit::platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11};
use winit::window::{Window, WindowId};

use super::{
    form_key, form_mods, room, settings, Outcome, SettingsLanding, Tool, AUTOSCROLL_EVERY,
};
use crate::app::clicks::Clicks;
use crate::app::ime;
use crate::app::input::KeysDown;
#[cfg(target_os = "macos")]
use crate::app::system_theme_of;
use crate::app::{App, FAILED_FLASH};
use crate::i18n::{tr, tr_fmt};
use crate::keymap::{self, Trigger};
use crate::platform;
use crate::touch::{self, TouchMouse};
use crate::ui::canvas::Canvas;
use crate::ui::form::Event;
use crate::ui::overlay::Tone;
use crate::ui::theme::Polarity;

/// 设置窗口里字的大小是主窗口正文的这么多倍：条目多的窗口，字小一点行才挨得紧。
const TEXT_RATIO: f64 = 0.95;

/// 打开着的设置窗口。
pub(in crate::app) struct SettingsWindow {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// 窗口里的内容：设置的表单与状态。
    tool: Tool,
    /// 窗口所在显示器的缩放比（拖到另一块屏上会变）。
    scale: f64,
    cursor: (f64, f64),
    mods: ModifiersState,
    /// 连着按了几下（文字框里双击选词、三击选整行）。
    clicks: Clicks,
    /// 哪些键是在本窗口里按下的（见 [`KeysDown`]）。
    keys: KeysDown,
    /// 触屏上哪根手指在当鼠标（见 [`touch`]）。
    touch: TouchMouse,
    /// 窗口的输入法现在开着没有、候选框放在哪（见 [`ime::Plan`]）。
    ime: ime::Plan,
    /// 文字框里拖着选字、指针停在框外时，下一次把选区往外延伸的时刻。
    autoscroll_at: Option<Instant>,
    /// 最近一次告诉窗口系统的最小尺寸：排布变了（字号、缩放比变了）才去改。
    min: (u32, u32),
    /// Accessibility tree host for this window (Issue #35): its own adapter — the
    /// main window's host is bound to the main window and cannot speak for this one.
    /// A no-op where the platform adapters are not linked.
    a11y: crate::a11y::Host<crate::ui::form::a11y::FormSnapshot, crate::ui::form::a11y::FormAct>,
}

/// 固定主题时让设置窗口的系统标题栏跟着应用；跟随系统时交还给系统。
fn native_titlebar_theme(follows_system: bool, polarity: Polarity) -> Option<winit::window::Theme> {
    // Windows 不靠 winit 自动跟随（它会读过期的 uxtheme 缓存）：注册表 watcher 知道当前的系统明暗，
    // 所以系统模式也明确设成解析出来的那一种；之后系统切换时再由这里重设。
    if follows_system && !cfg!(windows) {
        return None;
    }
    Some(match polarity {
        Polarity::Dark => winit::window::Theme::Dark,
        Polarity::Light => winit::window::Theme::Light,
    })
}

/// 设置窗口里字的大小（像素）：`font_px` 是主窗口正文的字号设置，`scale` 是窗口所在显示器的缩放比。
fn text_px(font_px: u32, scale: f64) -> u32 {
    (f64::from(font_px) * scale * TEXT_RATIO).round().max(10.0) as u32
}

impl App {
    /// 打开设置窗口；已经开着就把它带到前面，并换到 `landing` 那一页。
    pub(in crate::app) fn open_settings(&mut self, el: &ActiveEventLoop, landing: SettingsLanding) {
        if let Some(win) = self.settings_win.as_mut() {
            win.tool.settings_land(landing);
            win.window.set_minimized(false);
            win.window.focus_window();
            win.window.request_redraw();
            return;
        }
        let Some(main) = self.window.clone() else {
            return;
        };
        // 新窗口出现在主窗口所在的那块屏上
        let em = text_px(self.font_px, main.scale_factor());
        let area = platform::work_area(main.current_monitor());
        let mut tool = settings::open(&self.settings.config, landing);
        // 先随便排一次，量出表单要求的最小尺寸
        tool.form.layout(1024, 768, em);
        let (min_w, min_h) = tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        let (w, h) = room::settings_size(em, min, area);

        let icons = platform::appicon::load();
        let title_theme = native_titlebar_theme(
            self.theme_state.follows_system(),
            self.theme_state.polarity(),
        );
        let attrs = Window::default_attributes()
            .with_theme(title_theme)
            .with_title(tr("设置 - pikna"))
            .with_window_icon(icons.window)
            .with_inner_size(PhysicalSize::new(w, h))
            .with_min_inner_size(PhysicalSize::new(min.0, min.1))
            .with_visible(false);
        // 以主窗口为属主：总在它前面，任务栏上不另占一个按钮
        #[cfg(windows)]
        let attrs = attrs
            .with_owner_window(platform::native_handle(&main) as isize)
            .with_taskbar_icon(icons.taskbar);
        #[cfg(all(unix, not(target_os = "macos")))]
        let attrs = WindowAttributesExtWayland::with_name(
            WindowAttributesExtX11::with_name(attrs, "pikna", "pikna"),
            "pikna",
            "pikna",
        );
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                self.flash(
                    tr_fmt!("无法打开设置窗口：{e}", e = e),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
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
                    tr_fmt!("无法打开设置窗口：{e}", e = e),
                    Tone::Error,
                    Some(FAILED_FLASH),
                );
                return;
            }
        };
        // AccessKit must be attached before the window is first shown — same
        // constraint as the main window, and the window is still invisible here.
        let a11y = crate::a11y::Host::new(
            el,
            &window,
            self.proxy.clone(),
            crate::ui::form::a11y::build_form,
        );
        // 居中在主窗口上；放好位置再显示，免得先在别处闪一下
        if let Ok(at) = main.outer_position() {
            let over = main.outer_size();
            let mine = window.outer_size();
            let (x, y) = room::centered_over(
                ((over.width, over.height), (at.x, at.y)),
                (mine.width, mine.height),
                area,
            );
            window.set_outer_position(PhysicalPosition::new(x, y));
        }
        window.set_visible(true);
        window.focus_window();
        self.settings_win = Some(SettingsWindow {
            window: window.clone(),
            surface,
            tool,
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

    /// 这个窗口是设置窗口吗。
    pub(in crate::app) fn is_settings_window(&self, id: WindowId) -> bool {
        self.settings_win
            .as_ref()
            .is_some_and(|win| win.window.id() == id)
    }

    /// The settings window's half of accessibility events (Issue #35). Every
    /// action the tree advertises lands on the form's own logic — the same
    /// methods the mouse and keyboard drive — so an assistive client changes
    /// settings exactly the way a user would, commit discipline included.
    /// Anything not advertised in the tree does not map to a form action and
    /// is dropped here.
    #[cfg(all(feature = "a11y", any(windows, target_os = "macos")))]
    pub(in crate::app) fn settings_a11y_event(&mut self, event: accesskit_winit::WindowEvent) {
        use crate::ui::form::a11y::FormAct;
        use accesskit::ActionData;
        use accesskit_winit::WindowEvent as A11yEvent;
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        match event {
            A11yEvent::InitialTreeRequested => win.a11y.initial_tree_requested(),
            A11yEvent::AccessibilityDeactivated => win.a11y.deactivated(),
            A11yEvent::ActionRequested(req) => {
                let Some(act) = win.a11y.action_for(req.target_node, req.action) else {
                    return;
                };
                let form = &mut win.tool.form;
                let ev = match act {
                    FormAct::Focus { field, sub } => form.focus_stop(field, sub),
                    FormAct::Activate { field, sub } => form.activate(field, sub),
                    FormAct::Step { field, up } => form.step_value(field, up),
                    FormAct::ScrollList { field, down } => {
                        form.scroll_rows(field, down);
                        // Scrolling never reports an event but always repaints.
                        crate::ui::form::Event::None
                    }
                    FormAct::SetNumeric { field } => match req.data {
                        // A string-valued SetValue on a numeric control parses
                        // like typed input would; anything else is not a value
                        // the control can hold, and the request is dropped.
                        Some(ActionData::NumericValue(v)) => form.set_numeric(field, v),
                        Some(ActionData::Value(v)) => v
                            .parse::<f64>()
                            .map_or(crate::ui::form::Event::None, |v| form.set_numeric(field, v)),
                        _ => crate::ui::form::Event::None,
                    },
                    FormAct::SetText { field } => match req.data {
                        Some(ActionData::Value(v)) => form.replace_text(field, &v),
                        _ => crate::ui::form::Event::None,
                    },
                };
                // Same path the keyboard's events take; focus travel and
                // scrolling are usually `Event::None`, a committing number
                // edit or a changed setting is not.
                self.settings_event(ev);
                if let Some(win) = self.settings_win.as_mut() {
                    win.window.request_redraw();
                }
            }
        }
    }

    /// 关掉设置窗口（窗口没开着就什么也不做）。
    fn close_settings(&mut self) {
        self.settings_win = None;
        // 窗口关了，主窗口回到前台：属主窗口会自动被激活，别处没有这个习惯，这里补一下
        if let Some(main) = &self.window {
            main.focus_window();
        }
    }

    /// 主题或“跟随系统/固定主题”的选择变了：标题栏交给相应的明暗，内容也重画。
    pub(in crate::app) fn sync_settings_window_theme(&self) {
        if let Some(win) = &self.settings_win {
            win.window.set_theme(native_titlebar_theme(
                self.theme_state.follows_system(),
                self.theme_state.polarity(),
            ));
            win.window.request_redraw();
        }
    }

    /// 配置变了：设置窗口开着就照新的内容刷新。`result` 是窗口自己要改的设置写完的结果
    /// （见 [`Outcome::Change`]），配置文件在外面被改过重读了就是 `None`。
    pub(in crate::app) fn sync_settings_window(&mut self, result: Option<Result<bool, String>>) {
        if let Some(win) = self.settings_win.as_mut() {
            win.tool.settings_synced(&self.settings.config, result);
            win.window.request_redraw();
        }
    }

    /// “默认程序”的事办完了：结果写在设置窗口的提示里。
    pub(in crate::app) fn settings_defaults_done(&mut self, text: String, restorable: usize) {
        if let Some(win) = self.settings_win.as_mut() {
            win.tool.defaults_done(text, restorable);
            win.window.request_redraw();
        }
    }

    // ───────────── 事件 ─────────────

    /// 设置窗口收到的窗口事件。
    pub(in crate::app) fn settings_window_event(&mut self, event: WindowEvent) {
        // The accessibility adapter tracks focus and visibility from the same
        // events (a no-op where the platform adapters are not linked).
        if let Some(win) = self.settings_win.as_mut() {
            let window = win.window.clone();
            win.a11y.process_event(&window, &event);
        }
        match event {
            WindowEvent::CloseRequested => self.close_settings(),
            WindowEvent::RedrawRequested => self.redraw_settings(),
            WindowEvent::Resized(_) => self.settings_redraw_later(),
            #[cfg(target_os = "macos")]
            WindowEvent::ThemeChanged(theme) => self.apply_system_theme(system_theme_of(theme)),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(win) = self.settings_win.as_mut() {
                    win.scale = scale_factor;
                }
                self.settings_redraw_later();
            }
            // 回来了：用户可能刚在编辑器里改完配置文件；此刻按着的键是在别处按下的，不算本窗口的操作
            WindowEvent::Focused(true) => {
                if let Some(win) = self.settings_win.as_mut() {
                    win.keys.reset();
                }
                self.reload_config_if_changed();
                self.query_system_theme_on_focus();
            }
            WindowEvent::Focused(false) => {
                if let Some(win) = self.settings_win.as_mut() {
                    win.keys.reset();
                    win.tool.form.mouse_leave();
                    win.window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.settings_pointer_moved(position),
            WindowEvent::CursorLeft { .. } => {
                if let Some(win) = self.settings_win.as_mut() {
                    win.tool.form.mouse_leave();
                    win.window.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => self.settings_pressed(),
                ElementState::Released => self.settings_released(),
            },
            WindowEvent::MouseWheel { delta, .. } => self.settings_wheel(delta),
            // 触屏：窗口库只给 Touch，不会再合成鼠标事件（Issue #36）。
            // 第一根手指当鼠标用：翻成鼠标事件，再走上面原来的路
            WindowEvent::Touch(contact) => {
                let Some(win) = self.settings_win.as_mut() else {
                    return;
                };
                for event in touch::as_mouse(&contact, &mut win.touch) {
                    self.settings_window_event(event);
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                if let Some(win) = self.settings_win.as_mut() {
                    win.mods = m.state();
                }
            }
            WindowEvent::Ime(event) => self.settings_ime(event),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => match event.state {
                ElementState::Pressed => {
                    // 补发的、没见过它按下的重复：不是对本窗口的操作（见 `KeysDown`）
                    let counts = self.settings_win.as_mut().is_some_and(|win| {
                        win.keys
                            .pressed(event.physical_key, event.repeat, is_synthetic)
                    });
                    if counts {
                        self.settings_key(&event.logical_key);
                    }
                }
                ElementState::Released => {
                    if let Some(win) = self.settings_win.as_mut() {
                        win.keys.released(event.physical_key);
                    }
                }
            },
            // 关闭按钮与拖动、改大小都是系统管的；其余事件（拖进来的文件……）设置窗口用不上
            _ => {}
        }
    }

    pub(in crate::app) fn settings_redraw_later(&self) {
        if let Some(win) = &self.settings_win {
            win.window.request_redraw();
        }
    }

    /// 指针挪到了 `position`：表单里的悬停、拖滑块、拖滚动条、拖选文字。
    fn settings_pointer_moved(&mut self, position: PhysicalPosition<f64>) {
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        win.cursor = (position.x, position.y);
        let ev = win
            .tool
            .form
            .mouse_move(position.x as i32, position.y as i32);
        self.settings_event(ev);
    }

    /// 左键按下：交给表单，数一数连着按了几下（文字框里双击选词、三击选整行）。
    fn settings_pressed(&mut self) {
        let interval = std::time::Duration::from_millis(platform::double_click_ms());
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        let clicks = win.clicks.press(Instant::now(), win.cursor, interval);
        let (x, y) = (win.cursor.0 as i32, win.cursor.1 as i32);
        let ev = win.tool.form.mouse_down_n(x, y, clicks);
        self.settings_event(ev);
    }

    fn settings_released(&mut self) {
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        if !win.tool.form.captures_mouse() {
            return;
        }
        let (x, y) = (win.cursor.0 as i32, win.cursor.1 as i32);
        let ev = win.tool.form.mouse_up(x, y);
        self.settings_event(ev);
    }

    fn settings_wheel(&mut self, delta: MouseScrollDelta) {
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
        };
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        if steps == 0.0 {
            return;
        }
        let (x, y) = (win.cursor.0 as i32, win.cursor.1 as i32);
        let ev = win.tool.form.wheel(x, y, steps);
        self.settings_event(ev);
    }

    /// 键盘：正等着录一个按键时，这一下不进表单而是录下来（连 Esc、Tab 也是，Esc 是放弃）；
    /// 否则交给表单（文字框里的 Ctrl+C / X / V 走系统剪贴板的文字）。
    fn settings_key(&mut self, key: &Key) {
        let mut clipboard = self.text_clipboard();
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        if win.tool.capturing() {
            let trigger = Trigger::from_key(key, keymap::Mods::from(win.mods));
            win.tool.capture_key(key, trigger);
            win.window.request_redraw();
            return;
        }
        let Some(k) = form_key(key) else {
            return;
        };
        let mods = form_mods(
            win.mods.shift_key(),
            win.mods.control_key(),
            win.mods.alt_key(),
            win.mods.super_key(),
            cfg!(target_os = "macos"),
        );
        match win.tool.form.key_with(k, mods, &mut clipboard) {
            Ok(ev) => self.settings_event(ev),
            Err(why) => self.flash(
                tr_fmt!("无法使用剪贴板：{why}", why = why),
                Tone::Error,
                Some(FAILED_FLASH),
            ),
        }
    }

    /// 输入法的事件：没定稿的文字显示在光标处，定稿的写进文字框。
    fn settings_ime(&mut self, event: Ime) {
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        let ev = match event {
            Ime::Enabled => return,
            Ime::Preedit(text, _) => win.tool.form.set_preedit(&text),
            Ime::Commit(text) => win.tool.form.insert_text(&text),
            // 输入法被关掉（切走窗口之类）：没定稿的就作废
            Ime::Disabled => win.tool.form.set_preedit(""),
        };
        self.settings_event(ev);
    }

    /// 表单报了一件事：设置要改配置的交给 `App` 写（写完把结果交回表单），要办默认程序的也是。
    fn settings_event(&mut self, ev: Event) {
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        let outcome = win.tool.on_event(ev);
        win.window.request_redraw();
        match outcome {
            Outcome::Stay => {}
            Outcome::Close => self.close_settings(),
            // 窗口自己会按写完的结果刷新；这里用不着这份结果
            Outcome::Change(ops) => {
                let _ = self.change_settings(&ops);
            }
            Outcome::Defaults(job) => self.defaults_job(job),
            // 设置的表单不会报别的结局：这些是各编辑工具、转换、改名、识别文字、命令面板的
            Outcome::Apply(_)
            | Outcome::PickFolder(_)
            | Outcome::PickImage(_)
            | Outcome::StartConvert { .. }
            | Outcome::Reveal(_)
            | Outcome::SaveTo(_)
            | Outcome::Abandon
            | Outcome::Rename { .. }
            | Outcome::BatchRename(_)
            | Outcome::BatchUndo
            | Outcome::CopyText { .. }
            | Outcome::SaveText(_)
            | Outcome::Pin(_)
            | Outcome::Goto(_)
            | Outcome::Run(_) => {}
        }
    }

    // ───────────── 文字框拖选的延伸 ─────────────

    /// 文字框里拖着选字、指针停在框外不动：隔一小会儿把选区往外延伸一步（见 `App::tick_autoscroll`）。
    pub(in crate::app) fn tick_settings_autoscroll(&mut self, now: Instant) {
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        if !win.tool.form.autoscrolling() {
            win.autoscroll_at = None;
            return;
        }
        let due = *win.autoscroll_at.get_or_insert(now + AUTOSCROLL_EVERY);
        if now < due {
            return;
        }
        win.autoscroll_at = Some(now + AUTOSCROLL_EVERY);
        if win.tool.form.autoscroll() {
            win.window.request_redraw();
        }
    }

    /// 设置窗口里选区延伸的下一次时刻。
    pub(in crate::app) fn settings_autoscroll_at(&self) -> Option<Instant> {
        self.settings_win.as_ref().and_then(|win| win.autoscroll_at)
    }

    // ───────────── 绘制 ─────────────

    fn redraw_settings(&mut self) {
        let theme = *self.theme();
        let Some(win) = self.settings_win.as_mut() else {
            return;
        };
        let em = text_px(self.font_px, win.scale);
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
        let mut canvas = Canvas::with_theme(&mut buf, w.get() as usize, h.get() as usize, &theme);
        win.tool.paint(&mut canvas, &mut self.text, em, &self.view);
        let _ = buf.present();
        // 字号、缩放比变了，表单要求的最小尺寸也变：告诉窗口系统
        let (min_w, min_h) = win.tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        if min != win.min {
            win.min = min;
            win.window
                .set_min_inner_size(Some(PhysicalSize::new(min.0, min.1)));
        }
        // 文字框刚画好：输入法的开关与候选框的位置跟着它走
        let wants = win.tool.form.wants_text();
        let at = if wants {
            win.tool.form.caret_rect()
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
        // The form was just laid out and painted: whatever the tree says about it
        // is as fresh as it gets. Change detection inside the host filters redraws
        // that changed nothing semantic.
        if crate::a11y::HOST_ACTIVE {
            let snap = win.tool.form.a11y_snapshot(tr("设置 - pikna"));
            win.a11y.sync(snap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_native_title_bar_follows_the_resolved_theme() {
        // Windows 的注册表 watcher 已经把“系统现在是什么”告诉了我们；winit 自己的跟随会读
        // 过期的 uxtheme 缓存，所以系统模式也明确设成解析出来的明暗。其他平台仍把系统模式交还给系统。
        let system_dark = if cfg!(windows) {
            Some(winit::window::Theme::Dark)
        } else {
            None
        };
        assert_eq!(
            native_titlebar_theme(true, crate::ui::theme::Polarity::Dark),
            system_dark
        );
        assert_eq!(
            native_titlebar_theme(false, crate::ui::theme::Polarity::Dark),
            Some(winit::window::Theme::Dark)
        );
        assert_eq!(
            native_titlebar_theme(false, crate::ui::theme::Polarity::Light),
            Some(winit::window::Theme::Light)
        );
    }

    #[test]
    fn the_window_text_is_a_little_smaller_than_the_main_windows_and_never_unreadable() {
        // 100% 缩放、默认的 14 像素正文：设置窗口里是 13（14 × 0.95 = 13.3）
        assert_eq!(text_px(14, 1.0), 13);
        // 跟着显示器的缩放比走
        assert_eq!(text_px(14, 1.5), 20);
        assert_eq!(text_px(14, 2.0), 27);
        // 正文字号设到最小、或者显示器缩放比很小，也不会小到看不清
        assert_eq!(text_px(10, 1.0), 10);
        assert_eq!(text_px(10, 0.5), 10);
        // 正文字号设大了，设置窗口里的字跟着大
        assert!(text_px(24, 1.0) > text_px(14, 1.0));
    }
}
