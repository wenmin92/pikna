//! 窗口的框架：窗口里给编辑视图常驻的工具栏、状态栏、右边的参数面板与底部的缩略图条留的边，
//! 画面能用的那一块，以及这些边变了（进出编辑视图、参数面板开合、缩略图条开关）之后
//! 窗口与画面怎么跟着重排。
//!
//! 窗口随图缩放：窗口 = 图 + 这些边。画面（[`crate::view::View`]）仍用整个窗口的坐标、照旧铺满整个窗口，
//! 工具栏、状态栏、缩略图条与右边的一列不透明地盖在上面；只有摆放、居中、缩放、平移与“适应”的计算
//! 对着去掉这些边之后剩下的那一块（见 [`App::pic_area`]）。平时没有留边，那一块就是整个窗口。

use pikna_raster::Quality;
use winit::dpi::{PhysicalPosition, PhysicalSize};

use super::tools::Tool;
use super::{App, MIN_WIN};
use crate::platform;
use crate::ui::canvas::Canvas;
use crate::ui::form;
use crate::ui::status;
use crate::ui::toolbar::{self, Bar};
use crate::view::{self, Insets, Rect};

/// 画窗口留的边的底：上面工具栏那一条、右边参数面板那一列、左边（要是留了），不透明地盖住画面。
/// 工具栏与面板自己画在这层底上；状态栏在 [`status::draw`] 里自己铺底。
pub(super) fn paint_bands(c: &mut Canvas, ins: Insets) {
    let (w, h) = (c.w as i32, c.h as i32);
    let top = (ins.top.round() as i32).clamp(0, h);
    let bottom = (ins.bottom.round() as i32).clamp(0, h - top);
    let (left, right) = (ins.left.round() as i32, ins.right.round() as i32);
    let bg = c.theme.chrome_bg;
    c.fill_rect(0, 0, w.max(0) as usize, top as usize, bg);
    let between = (h - top - bottom).max(0) as usize;
    if left > 0 {
        c.fill_rect(0, top, left as usize, between, bg);
    }
    if right > 0 {
        c.fill_rect(w - right, top, right as usize, between, bg);
    }
}

/// 窗口的框架：留的边，和窗口最小的大小。这两样任何一样变了，窗口都得重排。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    insets: Insets,
    min: (f64, f64),
}

impl Default for Frame {
    /// 平时的框架：没有留边，窗口最小是 [`MIN_WIN`]。
    fn default() -> Self {
        Frame {
            insets: Insets::NONE,
            min: MIN_WIN,
        }
    }
}

impl App {
    /// 窗口客户区现在的大小（没有窗口是 0）。
    pub(super) fn inner_size_f64(&self) -> (f64, f64) {
        self.window.as_ref().map_or((0.0, 0.0), |win| {
            let size = win.inner_size();
            (f64::from(size.width), f64::from(size.height))
        })
    }

    /// 参数面板钉在窗口右边那一列上：在编辑视图里，面板是对着这张图调的（改图的、另存为、识别文字）。
    /// 转换、改名、文件列表、命令面板、设置这些与画面无关的，仍浮在窗口正中；
    /// 设置里关了 `edit.dock_panels` 的话，对着图调的面板也浮在画面上。
    pub(super) fn docked_tool(&self) -> bool {
        self.edit_view && self.edit_dock && self.tool.as_ref().is_some_and(Tool::docks)
    }

    /// 窗口里留的边（物理像素）：编辑视图里上面一条工具栏、下面一条状态栏（设置里可以关），
    /// 有参数面板钉着时右边再留一列；开着缩略图条时最底下再加上它那一条（编辑视图里在状态栏上面）；
    /// 别处都没有，画面占满整个窗口。
    pub(super) fn insets(&self) -> Insets {
        let strip = f64::from(self.strip_height());
        if !self.edit_view {
            return Insets {
                bottom: strip,
                ..Insets::NONE
            };
        }
        let em = self.em();
        let dock = match &self.tool {
            Some(tool) if self.docked_tool() => tool.form.column_width(em),
            _ => 0,
        };
        let status = if self.edit_status {
            status::height(em)
        } else {
            0
        };
        Insets {
            left: 0.0,
            top: f64::from(toolbar::bar_height(em)),
            right: f64::from(dock),
            bottom: f64::from(status) + strip,
        }
    }

    /// 窗口大小为 `win` 时，画面能用的那一块（窗口坐标）。
    pub(super) fn pic_area_of(&self, win: (f64, f64)) -> Rect {
        self.insets().area(win)
    }

    /// 窗口现在的大小下，画面能用的那一块（窗口坐标）：摆放、居中、缩放、平移与“适应”都对着它。
    pub(super) fn pic_area(&self) -> Rect {
        self.pic_area_of(self.inner_size_f64())
    }

    /// 指针在“跟着画面那一块走”的叠加层（详细信息面板、操作一览，画在去掉工具栏与状态栏的那一块上）
    /// 自己的坐标里的位置。平时那一块就是整个窗口，两套坐标一样。
    pub(super) fn overlay_cursor(&self) -> (f64, f64) {
        let area = self.pic_area();
        (self.cursor.0 - area.x, self.cursor.1 - area.y)
    }

    /// 窗口里画面那一块的中心：键盘缩放、适应窗口这些“围着窗口中心”的动作以它为不动点。
    pub(super) fn area_center(&self) -> (f64, f64) {
        self.pic_area().center()
    }

    /// 钉在右边那一列的参数面板占的位置（窗口坐标）：从工具栏下面到状态栏上面，宽度是面板加边距。
    /// 没有钉着的面板是 `None`。
    pub(super) fn dock_column(&self, win: (f64, f64)) -> Option<form::Rect> {
        if !self.docked_tool() {
            return None;
        }
        let ins = self.insets();
        let (w, h) = (win.0.round() as i32, win.1.round() as i32);
        let (right, top, bottom) = (ins.right as i32, ins.top as i32, ins.bottom as i32);
        Some(form::Rect::new(w - right, top, right, h - top - bottom))
    }

    /// 窗口随图缩放时最小能多小：平时是 [`MIN_WIN`]。留着边的时候，画面那一块至少有 [`MIN_WIN`] 大；
    /// 编辑视图里，工具栏的按钮一个不丢要多宽、右边那列参数面板放得下要多高，窗口至少就得有多大。
    pub(super) fn frame_min(&self) -> (f64, f64) {
        if !self.framed() {
            return MIN_WIN;
        }
        let (em, ins) = (self.em(), self.insets());
        let bar = if self.edit_view {
            f64::from(toolbar::bar_width(Bar::Edit, em))
        } else {
            0.0
        };
        let mut min = (
            bar.max(ins.horizontal() + MIN_WIN.0),
            ins.vertical() + MIN_WIN.1,
        );
        if self.docked_tool() {
            if let Some(tool) = &self.tool {
                // 面板连上下边距的高度；它在两条栏之间的那一列里，所以窗口要再加上两条栏
                min.1 = min
                    .1
                    .max(ins.vertical() + f64::from(tool.form.min_window().1));
            }
        }
        min
    }

    /// 现在的框架。
    pub(super) fn frame(&self) -> Frame {
        Frame {
            insets: self.insets(),
            min: self.frame_min(),
        }
    }

    /// 留着边的时候窗口至少要有的大小：这样工具栏的按钮不会被丢掉、参数面板不会被截断、
    /// 缩略图条底下总还剩一块画面。平时没有这个限制（面板自己撑大窗口的另有一套，
    /// 见 [`App::make_room_for_tool`]）。
    pub(super) fn apply_min_size(&self) {
        let Some(win) = &self.window else {
            return;
        };
        let min = (self.framed() && !self.fullscreen).then(|| self.frame_min());
        win.set_min_inner_size(
            min.map(|(w, h)| PhysicalSize::new(w.ceil() as u32, h.ceil() as u32)),
        );
    }

    /// 工具的表单按现在的窗口、字号排一遍布：钉在右边那一列上的，列的位置也在这里告诉它。
    pub(super) fn arrange_tool(&mut self) {
        let win = self.inner_size_f64();
        let (column, em) = (self.dock_column(win), self.em());
        if let Some(tool) = self.tool.as_mut() {
            tool.form.set_column(column);
            tool.form.layout(win.0 as i32, win.1 as i32, em);
        }
    }

    /// 框架变了（进出编辑视图、参数面板开合、字号变了）就把窗口重排一遍；没变什么也不做。
    pub(super) fn sync_frame(&mut self) {
        if self.frame() != self.laid_frame {
            self.replan_window();
        }
    }

    /// 窗口按“图 + 现在的边”重排，图在屏幕上尽量不动：窗口围着原来画面那一块的中心长大或缩回，
    /// 碰到工作区的边就往回挪。还没手动缩放过的图（缩放是刚适应出来的），对着新的可用面积重新适应；
    /// 手动缩放过的缩放不变。全屏时窗口大小固定，只重新摆图。
    pub(super) fn replan_window(&mut self) {
        let now = self.frame();
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            // 没有窗口或没有图：没什么要排的，只记下框架
            self.laid_frame = now;
            self.apply_min_size();
            return;
        };
        let was = self.laid_frame;
        self.laid_frame = now;
        if self.fullscreen {
            if self.view_pristine {
                self.refit_to_window();
            } else {
                let area = self.pic_area();
                self.view.clamp_in(img, area);
            }
            self.apply_min_size();
            self.request_redraw();
            return;
        }
        let win_size = self.inner_size_f64();
        let Ok(old_pos) = win.outer_position() else {
            // 系统不让程序知道窗口在哪儿（Wayland）：窗口大小只好原样，让图在新的那一块里重新摆好
            let area = self.pic_area();
            self.view.clamp_in(img, area);
            self.apply_min_size();
            self.request_redraw();
            return;
        };
        let wa = platform::work_area(win.current_monitor());
        // 原来画面那一块的中心：围着它长大或缩回，图在屏幕上就不动
        let center = was.insets.area(win_size).center();
        let anchor_img = self.view.to_image(center);
        let anchor_screen = (
            f64::from(old_pos.x) + center.0,
            f64::from(old_pos.y) + center.1,
        );
        let ins = now.insets;
        let zoom = if self.view_pristine {
            let room = (wa.w - ins.horizontal(), wa.h - ins.vertical());
            view::opening_zoom(self.open_zoom, img, room, None)
        } else {
            self.view.zoom
        };
        let plan = view::plan_window_in(img, zoom, anchor_img, anchor_screen, wa, now.min, ins);
        // 最小尺寸先改：退出编辑视图时窗口要缩回去，旧的下限会拦着
        self.apply_min_size();
        let _ = win.request_inner_size(PhysicalSize::new(plan.size.0, plan.size.1));
        win.set_outer_position(PhysicalPosition::new(plan.pos.0, plan.pos.1));
        // 窗口挪了之后，指针的窗口内坐标随之改变；与 `zoom_to` 一样先按位移修正，不等系统补发的移动消息
        self.cursor.0 -= f64::from(plan.pos.0 - old_pos.x);
        self.cursor.1 -= f64::from(plan.pos.1 - old_pos.y);
        if (plan.view.zoom - self.view.zoom).abs() > 1e-9 {
            self.quality = Quality::Fast;
            self.schedule_hq();
        }
        self.view = plan.view;
        self.request_redraw();
    }

    /// 窗口里这一点在“画面能用的那一块”之外：压在工具栏、状态栏、缩略图条或右边那一列上。
    pub(super) fn over_frame(&self, p: (f64, f64)) -> bool {
        self.framed() && !self.pic_area().contains(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    const PICTURE: u32 = 0xFF112233;
    const INS: Insets = Insets {
        left: 0.0,
        top: 10.0,
        right: 30.0,
        bottom: 8.0,
    };

    fn painted(ins: Insets) -> (Vec<u32>, usize) {
        let (w, h) = (100usize, 80usize);
        let mut buf = vec![PICTURE; w * h];
        paint_bands(&mut Canvas::new(&mut buf, w, h), ins);
        (buf, w)
    }

    #[test]
    fn the_bands_cover_the_top_and_the_right_column_and_leave_the_picture_and_status_row_alone() {
        let (buf, w) = painted(INS);
        let at = |x: usize, y: usize| buf[y * w + x];
        // 上面一整条（含右边那一列上方的一段）
        for x in [0, 50, 99] {
            assert_eq!(at(x, 0), DARK.chrome_bg);
            assert_eq!(at(x, 9), DARK.chrome_bg);
        }
        // 画面那一块原样
        assert_eq!(at(0, 10), PICTURE);
        assert_eq!(at(69, 40), PICTURE);
        // 右边那一列：从工具栏下面到状态栏上面
        assert_eq!(at(70, 10), DARK.chrome_bg);
        assert_eq!(at(99, 71), DARK.chrome_bg);
        // 状态栏那几行归状态栏自己铺底，这里不碰
        assert_eq!(at(80, 72), PICTURE);
        assert_eq!(at(10, 79), PICTURE);
    }

    #[test]
    fn without_a_right_column_only_the_top_strip_is_painted() {
        let (buf, w) = painted(Insets { right: 0.0, ..INS });
        assert!(buf[..10 * w].iter().all(|&p| p == DARK.chrome_bg));
        assert!(buf[10 * w..].iter().all(|&p| p == PICTURE));
    }

    #[test]
    fn bands_larger_than_the_canvas_never_paint_outside_it() {
        let ins = Insets {
            left: 0.0,
            top: 500.0,
            right: 500.0,
            bottom: 500.0,
        };
        let (buf, _) = painted(ins);
        assert!(
            buf.iter().all(|&p| p == DARK.chrome_bg),
            "整个画布都被盖住也不越界"
        );
    }

    #[test]
    fn the_default_frame_has_no_edges_and_the_usual_smallest_window() {
        let frame = Frame::default();
        assert_eq!(frame.insets, Insets::NONE);
        assert_eq!(frame.min, MIN_WIN);
    }
}
