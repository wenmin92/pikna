//! 单实例：别的 imago 进程把要打开的文件交过来时怎么办（见 [`crate::instance`]）。

use std::path::PathBuf;

use winit::event_loop::ActiveEventLoop;

use super::editing::Pending;
use super::App;

impl App {
    /// 先把窗口带到前面（最小化的还原），再按拖放文件同样的办法打开：
    /// 有未保存的修改照样先问，批量转换进行中照样拦着。
    pub(super) fn on_handover(&mut self, el: &ActiveEventLoop, file: Option<PathBuf>) {
        if let Some(window) = &self.window {
            window.set_minimized(false);
            window.focus_window();
        }
        if file.is_some() {
            // 排着还没打开的那个就不要了，以最新的为准
            self.queued_open = file;
            self.run_queued_open(el);
        }
    }

    /// 排着的文件在没有对话框时打开。对话框开着时窗口是模态的，
    /// 不能在它底下换图，等它关了再来（`about_to_wait` 每轮都会过问）。
    pub(super) fn run_queued_open(&mut self, el: &ActiveEventLoop) {
        if self.queued_open.is_none() || self.dialog_open() {
            return;
        }
        if let Some(file) = self.queued_open.take() {
            self.close_popup();
            self.attempt(el, Pending::Open(file));
        }
    }
}
