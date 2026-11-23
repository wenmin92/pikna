//! 输入法：面板里的文字框拿着键盘时才打开，候选框贴着光标放；没变就不去打扰窗口系统。
//!
//! 窗口系统那头只管“要不要输入法”与“候选框放哪”，这里先算出该做什么（[`Plan`]），
//! 能单独测试；真正去调窗口的是 [`App::sync_ime`]，每次重画之后跑一遍。
//! 输入法交来的事件见 [`App::on_ime`]：没定稿的文字显示在光标处，定稿的写进文字框。

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::Ime;

use super::App;
use crate::ui::form::Rect;

/// 要告诉窗口系统的一件事。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    Allow(bool),
    /// 光标所在的那一小块；输入法的候选框贴着它。
    Area(Rect),
}

/// 窗口系统那边现在的样子：输入法开着没有，候选框放在哪。
#[derive(Default, Debug)]
pub(super) struct Plan {
    allowed: bool,
    area: Option<Rect>,
}

impl Plan {
    /// 这一刻需要输入法吗（`wants`）、光标在哪（`at`）？返回要做的事；没变就什么也不用做。
    /// 输入法关着的时候候选框没有意义，位置也不记：下次再打开会重新告诉一遍。
    pub(super) fn update(&mut self, wants: bool, at: Option<Rect>) -> Vec<Step> {
        let mut steps = Vec::new();
        if wants != self.allowed {
            self.allowed = wants;
            steps.push(Step::Allow(wants));
        }
        if !wants {
            self.area = None;
        } else if let Some(r) = at.filter(|&r| self.area != Some(r)) {
            self.area = Some(r);
            steps.push(Step::Area(r));
        }
        steps
    }
}

impl App {
    /// 键盘能不能交给面板里的文字框：对话框、菜单、提问开着时都不行。
    fn text_input_usable(&self) -> bool {
        !self.dialog_open() && self.popup.is_none() && self.modal.is_none()
    }

    /// 让窗口的输入法跟上面板的状态：焦点在文字框上就打开、候选框贴着光标，否则关掉。
    pub(super) fn sync_ime(&mut self) {
        let wants = self.text_input_usable() && self.tool_wants_text();
        let at = if wants { self.tool_text_cursor() } else { None };
        let Some(win) = self.window.clone() else {
            return;
        };
        for step in self.ime.update(wants, at) {
            match step {
                Step::Allow(on) => win.set_ime_allowed(on),
                Step::Area(r) => win.set_ime_cursor_area(
                    PhysicalPosition::new(r.x, r.y),
                    PhysicalSize::new(r.w.max(1) as u32, r.h.max(1) as u32),
                ),
            }
        }
    }

    /// 输入法的事件：打字时一路是“正在编辑”，选定候选词才“定稿”，两者都落在面板的文字框里。
    pub(super) fn on_ime(&mut self, event: Ime) {
        if !self.text_input_usable() {
            return;
        }
        match event {
            Ime::Enabled => {}
            Ime::Preedit(text, _) => self.tool_preedit(&text),
            Ime::Commit(text) => self.tool_text(&text),
            // 输入法被关掉（切走窗口之类）：没定稿的就作废
            Ime::Disabled => self.tool_preedit(""),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32) -> Option<Rect> {
        Some(Rect::new(x, 40, 1, 16))
    }

    #[test]
    fn nothing_happens_while_no_text_box_has_the_keyboard() {
        let mut plan = Plan::default();
        assert!(plan.update(false, None).is_empty());
        // 没有文字框拿着键盘时，哪怕有个位置也不理
        assert!(plan.update(false, at(10)).is_empty());
    }

    #[test]
    fn the_method_opens_with_the_text_box_and_follows_the_caret() {
        let mut plan = Plan::default();
        // 焦点刚落到文字框上，还没画过，不知道光标在哪
        assert_eq!(plan.update(true, None), [Step::Allow(true)]);
        // 画出来了：告诉候选框放哪
        assert_eq!(plan.update(true, at(10)), [Step::Area(at(10).unwrap())]);
        // 没动就不再说
        assert!(plan.update(true, at(10)).is_empty());
        assert!(plan.update(true, None).is_empty());
        // 光标挪了
        assert_eq!(plan.update(true, at(25)), [Step::Area(at(25).unwrap())]);
    }

    #[test]
    fn it_can_open_and_place_in_one_go() {
        let mut plan = Plan::default();
        assert_eq!(
            plan.update(true, at(7)),
            [Step::Allow(true), Step::Area(at(7).unwrap())]
        );
    }

    #[test]
    fn closing_forgets_the_place_so_reopening_tells_it_again() {
        let mut plan = Plan::default();
        plan.update(true, at(10));
        assert_eq!(plan.update(false, at(10)), [Step::Allow(false)]);
        assert!(plan.update(false, None).is_empty());
        // 同一个位置再打开：窗口那边已经忘了，要重新说
        assert_eq!(
            plan.update(true, at(10)),
            [Step::Allow(true), Step::Area(at(10).unwrap())]
        );
    }
}
