//! 鼠标与键盘输入。

use std::time::{Duration, Instant};

use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use super::{dist, App, Drag, Pending, DRAG_THRESHOLD};
use crate::platform;
use crate::ui::toolbar::{self, Action, Layout};

impl App {
    fn cursor_px(&self) -> (i32, i32) {
        (self.cursor.0 as i32, self.cursor.1 as i32)
    }

    fn toolbar_layout(&self) -> Layout {
        let width = self.window.as_ref().map_or(0, |w| w.inner_size().width);
        toolbar::layout(width as i32, self.em())
    }

    pub(super) fn on_cursor_moved(&mut self, pos: (f64, f64)) {
        self.cursor = pos;
        // 对话框开着：窗口是“模态”的，指针不驱动任何东西（位置照记，关掉后接着用）
        if self.dialog_open() {
            return;
        }
        // 窗口内的菜单开着：指针归菜单
        if self.popup_moved() {
            return;
        }
        // 指针在工具面板上（或正拖着面板里的东西）：不再驱动工具栏与图像拖动
        if self.tool_pointer_moved() {
            return;
        }
        // 拖动图像时指针扫过顶边不该弹出工具栏
        let panning = matches!(self.drag, Drag::Panning { .. });
        let (lay, hot) = (self.toolbar_layout(), toolbar::hot_zone(self.em()));
        if self
            .chrome
            .on_move(self.cursor_px(), &lay, hot, !panning, Instant::now())
        {
            self.request_redraw();
        }
        match self.drag {
            Drag::Idle => {}
            Drag::LeftPending { start } => {
                if dist(start, pos) > DRAG_THRESHOLD {
                    if self.fullscreen {
                        // 全屏时窗口动不了，左键拖动就滚动图像
                        self.drag = Drag::Panning {
                            last: start,
                            button: MouseButton::Left,
                        };
                        self.on_cursor_moved(pos);
                    } else {
                        self.drag = Drag::Idle;
                        if let Some(w) = &self.window {
                            // 交给系统移动窗口：平滑，且在 X11/Wayland 上也可用
                            let _ = w.drag_window();
                        }
                    }
                }
            }
            Drag::RightPending { start } => {
                if dist(start, pos) > DRAG_THRESHOLD {
                    self.drag = Drag::Panning {
                        last: start,
                        button: MouseButton::Right,
                    };
                    self.on_cursor_moved(pos);
                }
            }
            Drag::Panning { button, last } => {
                self.drag = Drag::Panning { last: pos, button };
                self.pan_by(pos.0 - last.0, pos.1 - last.1);
            }
        }
    }

    pub(super) fn on_mouse(
        &mut self,
        el: &ActiveEventLoop,
        state: ElementState,
        button: MouseButton,
    ) {
        // 对话框开着：窗口是“模态”的，鼠标键不理
        if self.dialog_open() {
            return;
        }
        // 窗口内的菜单开着：鼠标键归菜单（按在菜单外面只是把它关掉）
        if self.popup_mouse(el, state, button) {
            return;
        }
        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                // 按在工具面板上：由面板处理，不参与拖动与双击判定
                if self.tool_form_pressed() {
                    return;
                }
                // 按在工具栏按钮上：同样不参与拖动与双击判定
                let lay = self.toolbar_layout();
                if let Some(action) = self.chrome.hit(self.cursor_px(), &lay) {
                    if self.toolbar_look().enabled(action) {
                        self.chrome.press(action);
                        self.request_redraw();
                    }
                    return;
                }
                // 画面上的编辑交互（裁剪框）
                if self.tool_canvas_pressed() {
                    return;
                }
                let now = Instant::now();
                let interval = Duration::from_millis(platform::double_click_ms());
                let is_double = self.last_click.take().is_some_and(|(t, p)| {
                    now.duration_since(t) <= interval && dist(p, self.cursor) <= 4.0
                });
                if is_double {
                    // 全屏里双击是退出全屏，窗口里双击才是退出程序
                    if self.fullscreen {
                        self.toggle_fullscreen();
                    } else {
                        self.attempt(el, Pending::Exit);
                    }
                    return;
                }
                self.last_click = Some((now, self.cursor));
                self.drag = Drag::LeftPending { start: self.cursor };
            }
            (MouseButton::Left, ElementState::Released) => {
                if self.tool_released() {
                    return;
                }
                if let Some(action) = self.chrome.release() {
                    self.request_redraw();
                    // 松手时指针还在原来的按钮上才算点击
                    let lay = self.toolbar_layout();
                    if self.chrome.hit(self.cursor_px(), &lay) == Some(action) {
                        self.run(el, action);
                    }
                    return;
                }
                if matches!(
                    self.drag,
                    Drag::LeftPending { .. }
                        | Drag::Panning {
                            button: MouseButton::Left,
                            ..
                        }
                ) {
                    self.drag = Drag::Idle;
                }
            }
            (MouseButton::Right, ElementState::Pressed) => {
                self.drag = Drag::RightPending { start: self.cursor };
            }
            (MouseButton::Right, ElementState::Released) => {
                let was_click = matches!(self.drag, Drag::RightPending { .. });
                if was_click
                    || matches!(
                        self.drag,
                        Drag::Panning {
                            button: MouseButton::Right,
                            ..
                        }
                    )
                {
                    self.drag = Drag::Idle;
                }
                if was_click {
                    self.show_menu(el);
                }
            }
            (MouseButton::Middle, ElementState::Pressed) => self.toggle_fit(self.cursor),
            _ => {}
        }
    }

    pub(super) fn on_wheel(&mut self, delta: MouseScrollDelta) {
        let steps = match delta {
            MouseScrollDelta::LineDelta(_, y) => y as f64,
            MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
        };
        if steps == 0.0 || self.dialog_open() || self.popup_wheel(steps) || self.tool_wheel(steps) {
            return;
        }
        self.zoom_steps(steps, self.cursor);
    }

    pub(super) fn on_key(&mut self, el: &ActiveEventLoop, key: &Key) {
        // 对话框开着：窗口是“模态”的，键盘不理（对话框拿着焦点，这里多半收不到）
        if self.dialog_open() {
            return;
        }
        // 窗口内的菜单开着时键盘归菜单
        if self.popup_key(el, key) {
            return;
        }
        // 提问开着时只认提问自己的按键
        if self.modal.is_some() {
            self.on_modal_key(el, key);
            return;
        }
        // 工具面板开着时键盘归它（Esc 取消、回车应用）
        if self.tool.is_some() {
            self.tool_key(key);
            return;
        }
        let ctrl = self.mods.control_key();
        match key {
            Key::Named(NamedKey::Escape) => {
                // 全屏里 Esc 先退出全屏，再按一次才退出程序
                if self.fullscreen {
                    self.toggle_fullscreen();
                } else {
                    self.attempt(el, Pending::Exit);
                }
            }
            Key::Named(NamedKey::Enter | NamedKey::F11) => self.run(el, Action::Fullscreen),
            Key::Named(NamedKey::ArrowRight | NamedKey::PageDown | NamedKey::Space) => {
                self.run(el, Action::Next)
            }
            Key::Named(NamedKey::ArrowLeft | NamedKey::PageUp | NamedKey::Backspace) => {
                self.run(el, Action::Prev)
            }
            Key::Named(NamedKey::Home) => self.attempt(el, Pending::First),
            Key::Named(NamedKey::End) => self.attempt(el, Pending::Last),
            Key::Named(NamedKey::ArrowUp) => self.run(el, Action::ZoomIn),
            Key::Named(NamedKey::ArrowDown) => self.run(el, Action::ZoomOut),
            Key::Character(c) => match c.as_str() {
                "s" | "S" if ctrl => self.run(el, Action::Save),
                "t" | "T" if !ctrl => self.run(el, Action::Convert),
                "z" | "Z" if ctrl && self.mods.shift_key() => self.run(el, Action::Redo),
                "z" | "Z" if ctrl => self.run(el, Action::Undo),
                "y" | "Y" if ctrl => self.run(el, Action::Redo),
                "l" | "L" if !ctrl => self.run(el, Action::RotateLeft),
                "c" | "C" if !ctrl => self.run(el, Action::Crop),
                "a" | "A" if !ctrl => self.run(el, Action::Adjust),
                "b" | "B" if !ctrl => self.run(el, Action::Blur),
                "s" | "S" if !ctrl => self.run(el, Action::Sharpen),
                "r" | "R" if ctrl => self.run(el, Action::Resize),
                "r" | "R" => self.run(el, Action::RotateRight),
                "h" | "H" if !ctrl => self.run(el, Action::FlipH),
                "v" | "V" if !ctrl => self.run(el, Action::FlipV),
                "+" | "=" => self.run(el, Action::ZoomIn),
                "-" | "_" => self.run(el, Action::ZoomOut),
                "1" => self.run(el, Action::Actual),
                "0" | "f" | "F" => self.run(el, Action::Fit),
                "i" | "I" => self.run(el, Action::Info),
                "o" | "O" => self.run(el, Action::Open),
                "q" | "Q" => self.run(el, Action::Close),
                _ => {}
            },
            _ => {}
        }
    }
}
