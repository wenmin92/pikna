//! 缩放、平移与适应窗口。

use std::time::Instant;

use pikna_raster::Quality;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::Window;

use super::{App, ToastKind, DONE_FLASH, HQ_DELAY};
use crate::i18n::tr;
use crate::platform;
use crate::ui::overlay::Tone;
use crate::view::{self, OpenZoom, Side, View};

impl App {
    pub(super) fn schedule_hq(&mut self) {
        self.hq_at = Some(Instant::now() + HQ_DELAY);
    }

    pub(super) fn on_resized(&mut self) {
        // 正拖着窗口的角：图随窗口实时适应，不做别的
        if self.corner_resized() {
            return;
        }
        if self.fullscreen && self.view_pristine {
            // 刚进入全屏：窗口变成了整块显示器，按新尺寸重新适应
            self.refit_to_window();
        } else if let Some(img) = self.pic.as_ref().map(|p| p.size()) {
            let area = self.pic_area();
            self.view.clamp_in(img, area);
        }
        // 画廊开着：窗口大小变了，选中的那一格要还露在窗口里
        self.gallery_resized();
        self.request_redraw();
    }

    /// 窗口大小固定时（全屏）重置视图：缩放按 `view.open_zoom` 定（默认放得下 100%、放不下缩小到装得下），
    /// 图像在画面能用的那一块里居中（编辑视图里那一块要去掉工具栏、状态栏与右边的参数面板）。
    pub(super) fn refit_to_window(&mut self) {
        if self.window.is_none() {
            return;
        }
        let area = self.pic_area();
        let kept = self.kept_zoom();
        self.view = match &self.pic {
            Some(p) => View::at_open_in(
                self.open_zoom,
                p.size(),
                area,
                view::opening_zoom(self.open_zoom, p.size(), (area.w, area.h), kept),
            ),
            None => View {
                zoom: 1.0,
                ox: 0.0,
                oy: 0.0,
            },
        };
        self.view_pristine = kept.is_none();
        self.laid_frame = self.frame();
    }

    /// 缩放到 `target`，保持 `anchor`（窗口坐标）下的图像点不动；
    /// 自动适应模式下同时调整窗口大小与位置。
    pub(super) fn zoom_to(&mut self, target: f64, anchor: (f64, f64)) {
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let z = view::snap_to_actual(target.clamp(view::MIN_ZOOM, view::MAX_ZOOM));
        if (z - self.view.zoom).abs() < 1e-9 {
            // 没有要动的：顺手把差了一丁点的 100% 修成正好的（不影响画面），免得误差一直带着走
            self.view.zoom = view::snap_to_actual(self.view.zoom);
            return;
        }
        let area = self.pic_area();
        let anchor_img = self.view.to_image(anchor);
        let (insets, min) = (self.insets(), self.frame_min());
        let planned = if !self.fullscreen {
            win.outer_position().ok().map(|pos| {
                let wa = platform::work_area(win.current_monitor());
                let anchor_screen = (pos.x as f64 + anchor.0, pos.y as f64 + anchor.1);
                (
                    pos,
                    view::plan_window_in(img, z, anchor_img, anchor_screen, wa, min, insets),
                )
            })
        } else {
            None
        };
        match planned {
            Some((old_pos, plan)) => {
                let _ = win.request_inner_size(PhysicalSize::new(plan.size.0, plan.size.1));
                win.set_outer_position(PhysicalPosition::new(plan.pos.0, plan.pos.1));
                // 窗口移动后，光标的窗口内坐标随之改变；系统补发的移动消息可能晚于下一次滚轮，
                // 这里先按位移修正，连续滚轮缩放才不会逐格漂移。
                self.cursor.0 -= (plan.pos.0 - old_pos.x) as f64;
                self.cursor.1 -= (plan.pos.1 - old_pos.y) as f64;
                self.view = plan.view;
            }
            None => self.view.zoom_about_in(anchor, z, img, area),
        }
        self.quality = Quality::Fast;
        self.view_pristine = false;
        self.toast(ToastKind::Zoom);
        self.sync_tool_strip_anchor();
        // 窗口大小刚变，同步重绘以免闪烁
        self.redraw();
        self.schedule_hq();
    }

    pub(super) fn zoom_steps(&mut self, steps: f64, anchor: (f64, f64)) {
        let target = view::step_zoom_by(self.view.zoom, steps, self.zoom_factor);
        self.zoom_to(target, anchor);
    }

    /// 触控板的捏合（只有 macOS 会送来）：`delta` 是这一下放大（正）或缩小（负）的比例，
    /// 以指针所在处为不动点；菜单与对话框开着时让给它们，同滚轮缩放。
    pub(super) fn on_pinch(&mut self, delta: f64) {
        if self.dialog_open() || self.popup.is_some() {
            return;
        }
        self.alt_tap.interrupted();
        if let Some(target) = view::pinch_zoom(self.view.zoom, delta) {
            self.zoom_to(target, self.cursor);
        }
    }

    /// 触控板上两指双击（macOS 的“智能缩放”）：在适应窗口与实际大小之间切换，同按 `F`。
    pub(super) fn on_smart_zoom(&mut self) {
        if self.dialog_open() || self.popup.is_some() {
            return;
        }
        self.alt_tap.interrupted();
        self.toggle_fit(self.cursor);
    }

    /// “适应”要对着的那块面积：全屏时是整个窗口，窗口随图走时是所在屏幕的工作区；
    /// 编辑视图里都要去掉给工具栏、状态栏与右边的参数面板留的边。
    fn fit_area(&self, win: &Window) -> (f64, f64) {
        if self.fullscreen {
            let area = self.pic_area();
            (area.w, area.h)
        } else {
            let wa = platform::work_area(win.current_monitor());
            let ins = self.insets();
            (wa.w - ins.horizontal(), wa.h - ins.vertical())
        }
    }

    /// 100% 与适应屏幕之间切换。
    pub(super) fn toggle_fit(&mut self, anchor: (f64, f64)) {
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let target = if (self.view.zoom - 1.0).abs() > 1e-6 {
            1.0
        } else {
            view::fit_zoom(img, self.fit_area(&win))
        };
        self.zoom_to(target, anchor);
    }

    /// 按 `mode` 里的缩放方式（适应宽度、适应高度、填满窗口）缩放这一张图，面积的算法同 [`App::toggle_fit`]。
    /// 不动点怎么选见 [`view::fit_anchor`]：长图从眼下看着的地方接着看。
    pub(super) fn fit_to(&mut self, mode: OpenZoom) {
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let area = self.fit_area(&win);
        let target = view::opening_zoom(mode, img, area, None);
        let anchor = view::fit_anchor(mode, img, target, area, self.area_center());
        self.zoom_to(target, anchor);
    }

    pub(super) fn pan_by(&mut self, dx: f64, dy: f64) {
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let area = self.pic_area();
        self.view.pan_in(dx, dy, img, area);
        self.view_panned(&win);
    }

    /// 键盘平移：往 `side` 那边看一段（窗口宽或高的 `view.pan_step`，默认十分之一，长按时连着滚；
    /// `to_edge` 是一口气看到那一边的边缘）。图没超出窗口的方向、或已经在边上时视图不变，什么也不做。
    pub(super) fn pan_side(&mut self, side: Side, to_edge: bool) {
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let area = self.pic_area();
        let mut view = self.view;
        if to_edge {
            view.pan_to_edge_in(side, img, area);
        } else {
            view.pan_toward_in(side, self.pan_step, img, area);
        }
        if view == self.view {
            return;
        }
        self.view = view;
        self.view_panned(&win);
    }

    /// 视图被平移之后的收尾：不再是刚适应好的样子；先用快的画法，歇一会儿再补高质量的。
    fn view_panned(&mut self, win: &Window) {
        self.view_pristine = false;
        self.quality = Quality::Fast;
        win.request_redraw();
        self.schedule_hq();
    }

    /// 把窗口挪到所在屏幕工作区的正中，大小不变。全屏时窗口就是整块屏幕，没有位置可挪；
    /// 有的窗口系统（Wayland）不让程序自己挪窗口，这时说一声，而不是毫无反应。
    /// 窗口最小化：收进任务栏（或系统里相当的地方）；还原是系统那边的事。
    pub(super) fn minimize_window(&mut self) {
        if let Some(win) = &self.window {
            win.set_minimized(true);
        }
    }

    pub(super) fn center_window(&mut self) {
        let Some(win) = self.window.clone() else {
            return;
        };
        if self.fullscreen {
            return;
        }
        let Ok(old) = win.outer_position() else {
            self.flash(
                tr("这个窗口系统不让程序自己挪窗口").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        };
        let size = win.outer_size();
        let wa = platform::work_area(win.current_monitor());
        let (x, y) = view::centered_in(wa, (f64::from(size.width), f64::from(size.height)));
        win.set_outer_position(PhysicalPosition::new(x, y));
        // 窗口动了，光标的窗口内坐标随之改变；与 `zoom_to` 一样先按位移修正，
        // 不等系统补发的移动消息
        self.cursor.0 -= f64::from(x - old.x);
        self.cursor.1 -= f64::from(y - old.y);
        self.sync_tool_strip_anchor();
    }
}
