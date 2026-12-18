//! 单实例：别的 pikna 进程把要打开的文件交过来时怎么办（见 [`crate::instance`]）；
//! 以及命令行上的起始参数（`--fullscreen` 之类，见 [`crate::startup`]）怎么照办。

use std::path::PathBuf;

use winit::event_loop::ActiveEventLoop;

use super::editing::Pending;
use super::App;
use crate::startup::Start;

impl App {
    /// 先把窗口带到前面（最小化的还原），再按拖放文件同样的办法打开：
    /// 有未保存的修改照样先问，批量转换进行中照样拦着。交来的起始参数在文件打开时照办；
    /// 没有文件就马上照办。
    pub(super) fn on_handover(
        &mut self,
        el: &ActiveEventLoop,
        file: Option<PathBuf>,
        start: Start,
    ) {
        if let Some(window) = &self.window {
            window.set_minimized(false);
            window.focus_window();
        }
        if file.is_some() {
            // 排着还没打开的那个就不要了，以最新的为准
            self.queued_open = file;
            self.queued_start = start;
            self.run_queued_open(el);
        } else {
            self.apply_start(start);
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
            let start = std::mem::take(&mut self.queued_start);
            self.apply_start(start);
        }
    }

    /// 启动时点名了路径、列目录又到后台去了的：起始参数（`--fullscreen`、`--slideshow`……）
    /// 等打开的落定再照办——落定之前列表是空的，放幻灯片这类要看列表的照办会落空（Issue #71）。
    /// 取过一次 `self.start` 就是默认（各项皆否），之后再办是空操作。
    pub(super) fn apply_startup_flags(&mut self) {
        let start = std::mem::take(&mut self.start);
        self.apply_start(start);
    }

    /// 命令行上的起始参数：一开始就全屏、放幻灯片、进编辑视图或开画廊。
    /// “开”的意思是已经那样了就不动——单实例交来的参数不能把本来就在全屏的窗口切回去。
    /// 幻灯片自己会进全屏；要放幻灯片就不进编辑视图了（一开始编辑，幻灯片就结束），画廊也不开了。
    /// 编辑视图与画廊各占一整屏，同时要的话编辑视图先到，画廊不开了（省得两样叠在一起）。
    pub(super) fn apply_start(&mut self, start: Start) {
        if start.slideshow {
            if self.slideshow.is_none() {
                self.start_slideshow();
            }
            return;
        }
        if start.fullscreen && !self.fullscreen {
            self.toggle_fullscreen();
        }
        if start.edit && !self.edit_view {
            self.toggle_edit_view();
        }
        if start.gallery && !start.edit {
            self.open_gallery_at_start();
        }
    }
}
