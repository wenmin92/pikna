//! 操作一览（`F1`）：开关、滚动，以及第一次启动时自己弹出一次。
//!
//! 它与详细信息面板（[`super::sheet`]）是同一种东西：画面左上角一块浮动的清单，不抢键盘，
//! 翻页、缩放照常；`Esc` 先关它。指针在面板上时，滚轮滚面板、左键按下被面板吃掉
//! （不会拖动图像）；在面板外一切照旧。两块面板位置相同，不同时开：开一块就收起另一块。
//!
//! 清单的内容来自 [`crate::guide`]，按现在的键位生成；键位变了（设置窗口里改了、
//! 配置文件被改），开着的面板跟着重排。

#[cfg(test)]
mod tests;

use std::time::Duration;

use super::sheet::Scroll;
use super::App;
use crate::guide;
use crate::i18n::{tr, tr_fmt};
use crate::keymap::Keymap;
use crate::sheet::Sheet;
use crate::ui::canvas::Canvas;
use crate::ui::overlay::Tone;
use crate::ui::text::Text;
use crate::ui::toolbar::Action;

/// 第一次启动时，信息条上那句提示停多久。
const WELCOME_FLASH: Duration = Duration::from_secs(12);

/// 开着的操作一览。
pub(super) struct HelpView {
    sheet: Sheet,
    scroll: Scroll,
    /// 第一次启动自动弹出时，信息条上跟着说的那句话：面板关掉时一并收走（别的消息不动）。
    welcome: Option<String>,
}

impl HelpView {
    fn new(keymap: &Keymap) -> Self {
        Self {
            sheet: guide::sheet(keymap),
            scroll: Scroll::default(),
            welcome: None,
        }
    }

    /// 画面板。`shown` 为假（正在改图）时不画，也不接管指针。
    pub fn paint(&mut self, c: &mut Canvas, text: &mut Text, em: u32, shown: bool) {
        self.scroll.paint(c, text, em, &self.sheet, shown);
    }
}

/// 第一次启动时要不要自动弹出操作一览：没弹过，并且窗口里有东西可看。
///
/// 窗口里没有要看的东西（没有要打开的图，也没有打不开的错误）时，正中间是欢迎卡片，
/// 卡片上已经写着“按 F1 看全部操作”；再弹一块清单会把它盖住，默认的小窗口里尤其如此。
/// 所以空窗口这一次不弹，也不记“弹过了”，等哪次带着图启动再弹。
fn should_show_welcome(welcomed: bool, has_content: bool) -> bool {
    !welcomed && has_content
}

impl App {
    /// 打开或关上操作一览。
    pub(super) fn toggle_help(&mut self) {
        if self.close_help() {
            return;
        }
        // 两块面板位置相同，不同时开
        self.sheet = None;
        self.help = Some(HelpView::new(&self.keymap));
        self.request_redraw();
    }

    /// 关上面板；原来是开着的返回真。
    pub(super) fn close_help(&mut self) -> bool {
        let Some(view) = self.help.take() else {
            return false;
        };
        if let Some(text) = view.welcome {
            if self.flash.as_ref().is_some_and(|f| f.text == text) {
                self.flash = None;
            }
        }
        self.request_redraw();
        true
    }

    pub(super) fn help_is_open(&self) -> bool {
        self.help.is_some()
    }

    /// 键位变了：开着的面板按新的键位重排清单，滚到哪里还留在哪里。
    pub(super) fn help_rebuild(&mut self) {
        if let Some(view) = &mut self.help {
            view.sheet = guide::sheet(&self.keymap);
        }
    }

    /// 滚轮：指针在面板上就滚面板并返回真（画面不再跟着缩放），不在就不管。
    pub(super) fn help_wheel(&mut self, steps: f64) -> bool {
        let at = self.overlay_cursor();
        let Some(view) = self.help.as_mut().filter(|view| view.scroll.contains(at)) else {
            return false;
        };
        if view.scroll.scroll(steps) {
            self.request_redraw();
        }
        true
    }

    /// 左键按在面板上：吃掉这一下（不开始拖动图像，也不算双击的一半）。
    pub(super) fn help_pressed(&self) -> bool {
        self.help
            .as_ref()
            .is_some_and(|view| view.scroll.contains(self.overlay_cursor()))
    }

    /// 第一次启动：自动打开操作一览，并在信息条上说一声怎么关、怎么再看。
    /// 只弹这一次：记进状态文件，以后要看自己按键。空窗口不弹，见 [`should_show_welcome`]。
    pub(super) fn welcome(&mut self) {
        // 启动的打开还在路上也算有内容：图已经在来的路上，用不着拿操作一览迎接
        let has_content = self.pic.is_some()
            || self.wanted.is_some()
            || self.error.is_some()
            || self.opening_flash.is_some();
        if !should_show_welcome(self.settings.state.welcomed, has_content) {
            return;
        }
        self.settings.state.welcomed = true;
        self.settings.save_state();
        // 记不住“弹过了”（没有地方写、写不进去）：宁可不弹，也不要每次启动都弹一遍
        if !self.settings.state_is_saved() {
            return;
        }
        self.toggle_help();
        // 有没有按键各写一整句：别的语言的词序不同，零件拼不出来
        let text = match self.keymap.hint(Action::Help) {
            Some(key) => tr_fmt!("左边是操作一览：Esc 关闭，按 {key} 再看", key = key),
            None => tr_fmt!(
                "左边是操作一览：Esc 关闭，到右键菜单的“{menu}”里再看",
                menu = tr("更多")
            ),
        };
        if let Some(view) = &mut self.help {
            view.welcome = Some(text.clone());
        }
        self.flash(text, Tone::Normal, Some(WELCOME_FLASH));
    }
}
