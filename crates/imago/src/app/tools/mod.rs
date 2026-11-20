//! 编辑工具：带参数的编辑（缩放、裁剪、色彩……）在窗口里弹出一个表单面板，
//! 调好参数按“应用”才生成一步编辑；面板开着期间图像本身不动（滤镜只在画面上预览）。
//!
//! 每个工具是一个小状态机：[`resize`] 这样的子模块负责建表单、响应表单事件，
//! 返回 [`Outcome`]；本模块负责把键盘、鼠标、绘制接到表单上，以及开关面板时的窗口处理。

mod crop;
mod filter;
mod preview;
mod resize;
mod room;

use std::time::Instant;

use imago_raster::Fx;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

pub(super) use self::filter::Kind as FilterKind;
pub(super) use self::preview::Preview;

use super::App;
use crate::edit::EditOp;
use crate::platform;
use crate::ui::canvas::Canvas;
use crate::ui::form::{self, Event, Form};
use crate::ui::text::Text;
use crate::view::View;

/// 能打开的工具。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ToolKind {
    Resize,
    Crop,
    /// 带参数的滤镜：色彩校正、模糊、锐化、马赛克、色调分离。
    Filter(FilterKind),
}

/// 打开着的工具：一个表单加工具自己的状态。
pub(super) struct Tool {
    pub(super) form: Form,
    state: State,
    /// 为放下面板腾过窗口：腾之前与腾之后的大小位置。关面板时若窗口没人动过就还原。
    grown: Option<room::Grown>,
}

enum State {
    Resize(resize::State),
    Crop(crop::State),
    Filter(filter::State),
}

/// 工具对一次表单事件的决定。
enum Outcome {
    /// 继续开着（面板内容可能变了，重绘即可）。
    Stay,
    Close,
    /// 关掉面板并执行这步编辑。
    Apply(EditOp),
}

impl Tool {
    fn new(form: Form, state: State) -> Self {
        Self {
            form,
            state,
            grown: None,
        }
    }

    /// 画出工具：先画画面上的叠加层（裁剪框），再按窗口大小排布面板并盖在上面。
    pub(super) fn paint(&mut self, c: &mut Canvas, text: &mut Text, em: u32, view: &View) {
        match &self.state {
            State::Resize(_) | State::Filter(_) => {}
            State::Crop(s) => s.paint(c, view, em),
        }
        self.form.layout(c.w as i32, c.h as i32, em);
        self.form.draw(c, text, em);
    }

    fn on_event(&mut self, ev: Event) -> Outcome {
        match &mut self.state {
            State::Resize(s) => s.on_event(&mut self.form, ev),
            State::Crop(s) => s.on_event(&mut self.form, ev),
            State::Filter(s) => s.on_event(&mut self.form, ev),
        }
    }

    /// 工具要对着图来调吗：要的话开面板时会把窗口撑得让图露在面板旁边。
    fn needs_picture(&self) -> bool {
        match &self.state {
            State::Resize(_) => false,
            State::Crop(_) | State::Filter(_) => true,
        }
    }

    /// 面板里正调着的滤镜：开着“预览”、而且真会改动图像时有值，画面上就按它显示效果。
    pub(super) fn preview_fx(&self) -> Option<Fx> {
        match &self.state {
            State::Filter(s) => s.preview(&self.form),
            State::Resize(_) | State::Crop(_) => None,
        }
    }

    /// 在面板之外的画面上按下左键：在画面上交互的工具（裁剪）接手，返回是否接手。
    fn canvas_press(&mut self, p: (f64, f64), view: &View, em: u32) -> bool {
        match &mut self.state {
            State::Resize(_) | State::Filter(_) => false,
            State::Crop(s) => {
                s.press(p, view, em);
                true
            }
        }
    }

    /// 指针移动到 `p`：正在画面上拖动的话更新之，返回是否正在拖动。
    fn canvas_drag(&mut self, p: (f64, f64), view: &View) -> bool {
        match &mut self.state {
            State::Resize(_) | State::Filter(_) => false,
            State::Crop(s) => s.drag_to(p, view, &mut self.form),
        }
    }

    /// 松开左键：结束画面上的拖动，返回之前是否真有拖动。
    fn canvas_release(&mut self) -> bool {
        match &mut self.state {
            State::Resize(_) | State::Filter(_) => false,
            State::Crop(s) => s.release(&mut self.form),
        }
    }

    fn canvas_dragging(&self) -> bool {
        match &self.state {
            State::Resize(_) | State::Filter(_) => false,
            State::Crop(s) => s.dragging(),
        }
    }

    /// 指针在画面上 `p` 处该显示的光标。
    fn cursor(&self, p: (f64, f64), view: &View, em: u32) -> CursorIcon {
        match &self.state {
            State::Resize(_) | State::Filter(_) => CursorIcon::Default,
            State::Crop(s) => s.cursor(p, view, em),
        }
    }
}

/// 窗口系统的按键换成表单认得的按键；表单用不到的键返回 `None`。
fn form_key(key: &Key) -> Option<form::Key> {
    Some(match key {
        Key::Named(named) => match named {
            NamedKey::Tab => form::Key::Tab,
            NamedKey::Enter => form::Key::Enter,
            NamedKey::Escape => form::Key::Escape,
            NamedKey::Space => form::Key::Space,
            NamedKey::Backspace => form::Key::Backspace,
            NamedKey::Delete => form::Key::Delete,
            NamedKey::ArrowLeft => form::Key::Left,
            NamedKey::ArrowRight => form::Key::Right,
            NamedKey::ArrowUp => form::Key::Up,
            NamedKey::ArrowDown => form::Key::Down,
            NamedKey::Home => form::Key::Home,
            NamedKey::End => form::Key::End,
            NamedKey::PageUp => form::Key::PageUp,
            NamedKey::PageDown => form::Key::PageDown,
            // winit 的 NamedKey 还有上百个成员（功能键、媒体键……），表单都用不到
            _ => return None,
        },
        Key::Character(c) => {
            let mut chars = c.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => form::Key::Char(ch),
                _ => return None,
            }
        }
        Key::Unidentified(_) | Key::Dead(_) => return None,
    })
}

impl App {
    /// 打开一个工具面板。上一步编辑还在后台做、或已经开着一个工具时不响应。
    pub(super) fn open_tool(&mut self, kind: ToolKind) {
        if self.tool.is_some() {
            return;
        }
        let Some(pic) = self.pic.clone() else { return };
        if self.editing() {
            self.flash_busy();
            return;
        }
        let tool = match kind {
            ToolKind::Resize => resize::open(&pic),
            ToolKind::Crop => crop::open(&pic),
            ToolKind::Filter(filter) => filter::open(filter),
        };
        self.tool = Some(tool);
        // 动画停在当前这一帧：滤镜与裁剪都是对着一帧在调，关了面板再接着播
        self.anim_at = None;
        self.make_room_for_tool();
        self.request_redraw();
    }

    /// 关掉工具面板：窗口的最小尺寸放开；窗口若是为面板撑大的、之后没人动过，就缩回原来的大小。
    pub(super) fn close_tool(&mut self) {
        let Some(tool) = self.tool.take() else {
            return;
        };
        self.preview.clear();
        if let Some(pic) = self.pic.as_ref().filter(|p| p.animated()) {
            let shown = self.frame.min(pic.frames.len() - 1);
            self.anim_at = Some(Instant::now() + pic.frames[shown].delay);
        }
        if let Some(win) = &self.window {
            win.set_min_inner_size(None::<PhysicalSize<u32>>);
            if let (Some(g), false) = (tool.grown, self.fullscreen) {
                // 只撤销自己做过的：窗口被用户改过大小就不管，被挪过位置就不挪回去
                let size = win.inner_size();
                let at = win.outer_position().ok();
                let size_untouched = (size.width, size.height) == g.to.0;
                if size_untouched {
                    let _ = win.request_inner_size(PhysicalSize::new(g.from.0 .0, g.from.0 .1));
                    if at.is_some_and(|p| (p.x, p.y) == g.to.1) && g.from.1 != g.to.1 {
                        win.set_outer_position(PhysicalPosition::new(g.from.1 .0, g.from.1 .1));
                    }
                }
            }
        }
        self.set_cursor_icon(CursorIcon::Default);
        self.request_redraw();
    }

    /// 换光标；没变就不去打扰窗口系统。
    fn set_cursor_icon(&mut self, icon: CursorIcon) {
        if self.cursor_icon == icon {
            return;
        }
        self.cursor_icon = icon;
        if let Some(win) = &self.window {
            win.set_cursor(icon);
        }
    }

    /// 窗口至少要放得下面板，否则面板会被截掉：设最小尺寸，必要时撑大窗口、挪回工作区内；
    /// 要对着图调的工具还要让图（居中）露在面板旁边，不被面板盖住。
    fn make_room_for_tool(&mut self) {
        let em = self.em();
        let picture_w = self.pic.as_ref().map_or(0.0, |p| p.w * self.view.zoom);
        let (Some(win), Some(tool)) = (self.window.clone(), self.tool.as_mut()) else {
            return;
        };
        let size = win.inner_size();
        tool.form.layout(size.width as i32, size.height as i32, em);
        if self.fullscreen {
            return;
        }
        let (min_w, min_h) = tool.form.min_window();
        let min = (min_w.max(1) as u32, min_h.max(1) as u32);
        win.set_min_inner_size(Some(PhysicalSize::new(min.0, min.1)));
        let want_w = if tool.needs_picture() {
            (picture_w.ceil() as i64 + 2 * i64::from(tool.form.beside_width())).max(0) as u32
        } else {
            0
        };
        let Ok(at) = win.outer_position() else { return };
        let now = ((size.width, size.height), (at.x, at.y));
        let to = room::room_for(now, min, want_w, platform::work_area(win.current_monitor()));
        if to == now {
            return;
        }
        let _ = win.request_inner_size(PhysicalSize::new(to.0 .0, to.0 .1));
        win.set_outer_position(PhysicalPosition::new(to.1 .0, to.1 .1));
        tool.grown = Some(room::Grown { from: now, to });
    }

    /// 键盘交给面板。
    pub(super) fn tool_key(&mut self, key: &Key) {
        let Some(k) = form_key(key) else { return };
        let mods = form::Mods {
            shift: self.mods.shift_key(),
        };
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        let ev = tool.form.key(k, mods);
        self.tool_event(ev);
    }

    /// 指针归面板吗：在面板上、或面板正按着东西（拖滑块、拖标题）。
    /// 正在画面上拖动（裁剪框）时指针划过面板也还是归画面。
    fn tool_wants_pointer(&self) -> bool {
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        self.tool.as_ref().is_some_and(|t| {
            !t.canvas_dragging() && (t.form.captures_mouse() || t.form.contains(x, y))
        })
    }

    /// 指针移动：在面板上就交给面板；否则更新画面上的拖动与光标。
    /// 返回真表示这次移动已处理完（不再去驱动工具栏与图像平移）。
    pub(super) fn tool_pointer_moved(&mut self) -> bool {
        if self.tool.is_none() {
            return false;
        }
        if self.tool_wants_pointer() {
            self.set_cursor_icon(CursorIcon::Default);
            let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
            let Some(tool) = self.tool.as_mut() else {
                return false;
            };
            let ev = tool.form.mouse_move(x, y);
            self.tool_event(ev);
            return true;
        }
        let (p, view, em) = (self.cursor, self.view, self.em());
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        tool.form.mouse_leave();
        let dragging = tool.canvas_drag(p, &view);
        let icon = tool.cursor(p, &view, em);
        self.set_cursor_icon(icon);
        self.request_redraw();
        dragging
    }

    /// 左键按在面板上：交给面板，返回真表示已处理。
    pub(super) fn tool_form_pressed(&mut self) -> bool {
        if !self.tool_wants_pointer() {
            return false;
        }
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let ev = tool.form.mouse_down(x, y);
        self.tool_event(ev);
        true
    }

    /// 左键按在面板之外的画面上：在画面上交互的工具（裁剪）接手，返回真表示已处理。
    pub(super) fn tool_canvas_pressed(&mut self) -> bool {
        let (p, view, em) = (self.cursor, self.view, self.em());
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let taken = tool.canvas_press(p, &view, em);
        if taken {
            self.request_redraw();
        }
        taken
    }

    /// 左键松开：面板正按着东西或画面上正在拖动时由工具处理，返回真表示已处理。
    pub(super) fn tool_released(&mut self) -> bool {
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        if tool.form.captures_mouse() {
            let ev = tool.form.mouse_up(x, y);
            self.tool_event(ev);
            return true;
        }
        let ended = tool.canvas_release();
        if ended {
            self.request_redraw();
        }
        ended
    }

    /// 滚轮：在面板上就调整面板里的控件，返回真表示已处理（不再缩放图像）。
    pub(super) fn tool_wheel(&mut self, steps: f64) -> bool {
        if !self.tool_wants_pointer() {
            return false;
        }
        let (x, y) = (self.cursor.0 as i32, self.cursor.1 as i32);
        let Some(tool) = self.tool.as_mut() else {
            return false;
        };
        let ev = tool.form.wheel(x, y, steps);
        self.tool_event(ev);
        true
    }

    fn tool_event(&mut self, ev: Event) {
        let Some(tool) = self.tool.as_mut() else {
            return;
        };
        match tool.on_event(ev) {
            Outcome::Stay => {}
            Outcome::Close => self.close_tool(),
            Outcome::Apply(op) => {
                self.close_tool();
                self.edit(op);
            }
        }
        self.request_redraw();
    }
}
