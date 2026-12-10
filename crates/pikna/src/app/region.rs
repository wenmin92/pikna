//! 拖出一个框，放大到框里的区域（Ctrl + 左键拖动；也可以把 `mouse:left-drag` 配成 `zoom-region`）。
//!
//! 拖的过程中画面上有一个半透明的框，松开后放大到框里的这一块：窗口随图时，让这一块刚好占满工作区，
//! 窗口也变到那么大；全屏时占满整块屏幕。框的中心落在窗口正中。拖的过程中按 `Esc` 取消。

use pikna_raster::Quality;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::CursorIcon;

use super::{App, Drag, ToastKind, DRAG_THRESHOLD};
use crate::keymap::{Button, Mods};
use crate::platform;
use crate::ui::canvas::Canvas;
use crate::ui::overlay::ACCENT_INFO;
use crate::view::{self, View};

/// 框的任一边不到这么多个屏幕像素，就当没框（手抖了一下）。
const MIN_BAND_PX: f64 = DRAG_THRESHOLD * 2.0;

/// 把窗口坐标 `p` 拉回窗口 `win`（宽高）之内：拖到窗口外面，框就停在窗口边上。
pub(super) fn clamp_to(p: (f64, f64), win: (f64, f64)) -> (f64, f64) {
    (
        p.0.clamp(0.0, win.0.max(0.0)),
        p.1.clamp(0.0, win.1.max(0.0)),
    )
}

/// 框（对角两点，窗口坐标，先后随意）的矩形：`(x, y, 宽, 高)`，取整到像素。
pub(super) fn band_rect(a: (f64, f64), b: (f64, f64)) -> (i32, i32, usize, usize) {
    let (x0, x1) = (a.0.min(b.0).round(), a.0.max(b.0).round());
    let (y0, y1) = (a.1.min(b.1).round(), a.1.max(b.1).round());
    (x0 as i32, y0 as i32, (x1 - x0) as usize, (y1 - y0) as usize)
}

/// 框在图像里圈出的一块：`[x0, y0, x1, y1]`（图像坐标，已裁到图内）。
///
/// 框得太小（任一边不到 `min_px` 个屏幕像素），或者裁到图内之后不到那么大（框的大半在图外）时没有。
pub(super) fn region_in_image(
    view: View,
    img: (f64, f64),
    a: (f64, f64),
    b: (f64, f64),
    min_px: f64,
) -> Option<[f64; 4]> {
    if (a.0 - b.0).abs() < min_px || (a.1 - b.1).abs() < min_px {
        return None;
    }
    let (p, q) = (view.to_image(a), view.to_image(b));
    let x0 = p.0.min(q.0).max(0.0);
    let x1 = p.0.max(q.0).min(img.0);
    let y0 = p.1.min(q.1).max(0.0);
    let y1 = p.1.max(q.1).min(img.1);
    let big_enough = (x1 - x0) * view.zoom >= min_px && (y1 - y0) * view.zoom >= min_px;
    big_enough.then_some([x0, y0, x1, y1])
}

/// 放大到 `region`（图像坐标）要用的缩放，以及它的中心（图像坐标）：
/// 缩放让这一块刚好放进 `area`（工作区或全屏窗口的宽高）。
pub(super) fn zoom_for(region: [f64; 4], area: (f64, f64)) -> (f64, (f64, f64)) {
    let size = (region[2] - region[0], region[3] - region[1]);
    let center = ((region[0] + region[2]) / 2.0, (region[1] + region[3]) / 2.0);
    (view::snap_to_actual(view::fit_zoom(size, area)), center)
}

/// 画面上的框：矩形、填充色、线色与线宽。
pub(super) struct Band {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    fill: u32,
    line: u32,
    thickness: usize,
}

impl Band {
    pub(super) fn paint(&self, canvas: &mut Canvas<'_>) {
        canvas.fill_rect(self.x, self.y, self.w, self.h, self.fill);
        canvas.stroke_round_rect(self.x, self.y, self.w, self.h, 0, self.thickness, self.line);
    }
}

impl App {
    /// 现在能不能拖框：开着面板或提问、没有图的时候框不出东西。
    pub(super) fn can_zoom_region(&self) -> bool {
        self.tool.is_none() && self.modal.is_none() && self.pic.is_some() && self.error.is_none()
    }

    /// 主修饰键（Windows 与 Linux 上是 Ctrl，macOS 上是 Cmd）单独按着：这时拖左键是拖框。
    /// 窗口的角也让给拖框（从角上起手框图像的边角是常有的事），不再当作拖窗口的把手。
    pub(super) fn region_key_held(&self) -> bool {
        Mods::from(self.mods) == Mods::primary()
    }

    /// 开始拖框：`start` 是按下的位置，`pos` 是此刻指针的位置（窗口坐标）。
    pub(super) fn begin_band(&mut self, button: Button, start: (f64, f64), pos: (f64, f64)) {
        let Some(win) = self.window.as_ref().map(|w| w.inner_size()) else {
            return;
        };
        let win = (f64::from(win.width), f64::from(win.height));
        self.drag = Drag::Zooming {
            button,
            start: clamp_to(start, win),
            now: clamp_to(pos, win),
        };
        self.set_cursor_icon(CursorIcon::Crosshair);
        self.request_redraw();
    }

    /// 拖着框时指针移动：框的另一个角跟着走。
    pub(super) fn band_moved(&mut self, pos: (f64, f64)) {
        let Drag::Zooming { button, start, .. } = self.drag else {
            return;
        };
        let Some(win) = self.window.as_ref().map(|w| w.inner_size()) else {
            return;
        };
        let win = (f64::from(win.width), f64::from(win.height));
        self.drag = Drag::Zooming {
            button,
            start,
            now: clamp_to(pos, win),
        };
        self.request_redraw();
    }

    /// 拖框的过程中按了 `Esc`：框到此为止。真有框就收起并返回真。
    pub(super) fn cancel_band(&mut self) -> bool {
        if !matches!(self.drag, Drag::Zooming { .. }) {
            return false;
        }
        self.drag = Drag::Idle;
        self.set_cursor_icon(CursorIcon::Default);
        self.request_redraw();
        true
    }

    /// 此刻要画的框（没在拖框就没有）。画布要借走窗口的缓冲，所以样子先在这里备好。
    pub(super) fn band_look(&self) -> Option<Band> {
        let Drag::Zooming { start, now, .. } = self.drag else {
            return None;
        };
        let (x, y, w, h) = band_rect(start, now);
        (w > 0 && h > 0).then(|| Band {
            x,
            y,
            w,
            h,
            // 颜色用界面的强调色：半透明的填充加一圈实线
            fill: (ACCENT_INFO & 0x00FF_FFFF) | 0x3000_0000,
            line: ACCENT_INFO,
            thickness: (self.scale.round() as usize).max(1),
        })
    }

    /// 松开了：放大到框（对角两点，窗口坐标）里的这一块。框太小或在图外就什么也不做。
    pub(super) fn zoom_to_region(&mut self, a: (f64, f64), b: (f64, f64)) {
        self.set_cursor_icon(CursorIcon::Default);
        self.request_redraw();
        let (Some(win), Some(img)) = (self.window.clone(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let Some(region) = region_in_image(self.view, img, a, b, MIN_BAND_PX) else {
            return;
        };
        let (ins, pic_area) = (self.insets(), self.pic_area());
        let wa = platform::work_area(win.current_monitor());
        // 窗口随图、又知道窗口在屏幕上的位置：让这一块占满工作区，窗口也变成那么大；
        // 全屏，或系统不让程序知道窗口在哪儿（Wayland）：窗口大小不动，让这一块占满现在的窗口。
        // 编辑视图里两种都要去掉给工具栏、状态栏与参数面板留的边
        let old_pos = if self.fullscreen {
            None
        } else {
            win.outer_position().ok()
        };
        let room = if old_pos.is_some() {
            (wa.w - ins.horizontal(), wa.h - ins.vertical())
        } else {
            (pic_area.w, pic_area.h)
        };
        let (zoom, center) = zoom_for(region, room);
        match old_pos {
            Some(old_pos) => {
                // 框的中心放在可用那一块的正中（窗口占满工作区时，那一块要让开留的边）；
                // 窗口大小、位置与视图一起定
                let anchor_screen = (
                    wa.x + ins.left + room.0 / 2.0,
                    wa.y + ins.top + room.1 / 2.0,
                );
                let min = self.frame_min();
                let plan = view::plan_window_in(img, zoom, center, anchor_screen, wa, min, ins);
                let _ = win.request_inner_size(PhysicalSize::new(plan.size.0, plan.size.1));
                win.set_outer_position(PhysicalPosition::new(plan.pos.0, plan.pos.1));
                // 窗口挪了之后，指针的窗口内坐标随之改变；系统补发的移动消息可能晚到，先按位移修正
                self.cursor.0 -= f64::from(plan.pos.0 - old_pos.x);
                self.cursor.1 -= f64::from(plan.pos.1 - old_pos.y);
                self.view = plan.view;
            }
            None => {
                // 框的中心放在画面那一块的正中，再把空白收掉
                let mid = pic_area.center();
                self.view = View {
                    zoom,
                    ox: mid.0 - center.0 * zoom,
                    oy: mid.1 - center.1 * zoom,
                };
                self.view.clamp_in(img, pic_area);
            }
        }
        self.quality = Quality::Fast;
        self.view_pristine = false;
        self.toast(ToastKind::Zoom);
        // 窗口大小刚变，同步重绘以免闪烁
        self.redraw();
        self.schedule_hq();
    }
}

#[cfg(test)]
mod tests;
