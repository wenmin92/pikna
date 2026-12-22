//! 窗口内的右键菜单（默认三个系统都用它；Windows 上设了 `PIKNA_MENU=native` 才改用系统原生的菜单）。
//!
//! 菜单开着的时候鼠标与键盘都归它：点到菜单外面只是把它关掉，不会同时点到下面的东西。

use winit::event::{ElementState, MouseButton};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::Key;

use super::tools::form_key;
use super::App;
use crate::platform::MenuEntry;
use crate::ui::menu::{Menu, Outcome};
use crate::ui::toolbar::Action;

/// 弹出着的菜单，以及菜单项编号（从 1 起）依次对应的动作。
pub(super) struct Popup {
    pub(super) menu: Menu,
    pub(super) actions: Vec<Action>,
}

impl App {
    fn cursor_point(&self) -> (i32, i32) {
        (self.cursor.0 as i32, self.cursor.1 as i32)
    }

    /// 在 `at`（窗口内的位置）弹出窗口内的菜单。
    pub(super) fn open_popup(
        &mut self,
        entries: &[MenuEntry],
        actions: Vec<Action>,
        at: (i32, i32),
    ) {
        // 没有字体就画不出菜单文字：与其弹出一个空白的、抢走输入的菜单，不如不弹
        if !self.text.available() {
            return;
        }
        let Some(win) = &self.window else { return };
        let size = win.inner_size();
        let win_size = (size.width as i32, size.height as i32);
        let menu = Menu::open(entries, at, win_size, self.em());
        self.popup = Some(Popup { menu, actions });
        self.request_redraw();
    }

    /// 关掉菜单（没开就什么也不做）。
    pub(super) fn close_popup(&mut self) {
        if self.popup.take().is_some() {
            self.request_redraw();
        }
    }

    /// 菜单开着时指针移动归它。返回真表示已处理（不再去驱动工具栏与图像拖动）。
    pub(super) fn popup_moved(&mut self) -> bool {
        let (x, y) = self.cursor_point();
        let Some(popup) = self.popup.as_mut() else {
            return false;
        };
        if popup.menu.mouse_move(x, y) {
            self.request_redraw();
        }
        true
    }

    /// 菜单开着时鼠标键归它：按在外面关掉，松开在菜单项上选中。返回真表示已处理。
    pub(super) fn popup_mouse(
        &mut self,
        el: &ActiveEventLoop,
        state: ElementState,
        _button: MouseButton,
    ) -> bool {
        let (x, y) = self.cursor_point();
        let Some(popup) = self.popup.as_mut() else {
            return false;
        };
        let outcome = match state {
            ElementState::Pressed => popup.menu.mouse_down(x, y),
            ElementState::Released => popup.menu.mouse_up(x, y),
        };
        self.on_popup_outcome(el, outcome);
        true
    }

    /// 菜单开着时滚轮归它（菜单太高放不下时用来滚动）。返回真表示已处理。
    pub(super) fn popup_wheel(&mut self, steps: f64) -> bool {
        let (x, y) = self.cursor_point();
        let Some(popup) = self.popup.as_mut() else {
            return false;
        };
        popup.menu.wheel(x, y, steps as f32);
        self.request_redraw();
        true
    }

    /// 菜单开着时键盘归它。返回真表示已处理（连不认得的键也吞掉，免得误触快捷键）。
    pub(super) fn popup_key(&mut self, el: &ActiveEventLoop, key: &Key) -> bool {
        let Some(popup) = self.popup.as_mut() else {
            return false;
        };
        let outcome = form_key(key).map_or(Outcome::Stay, |k| popup.menu.key(k));
        self.on_popup_outcome(el, outcome);
        true
    }

    fn on_popup_outcome(&mut self, el: &ActiveEventLoop, outcome: Outcome) {
        match outcome {
            Outcome::Stay => self.request_redraw(),
            Outcome::Close => self.close_popup(),
            Outcome::Chosen(id) => {
                let action = self
                    .popup
                    .take()
                    .and_then(|p| p.actions.get((id as usize).wrapping_sub(1)).copied());
                self.request_redraw();
                if let Some(action) = action {
                    self.run(el, action);
                }
            }
        }
    }
}
