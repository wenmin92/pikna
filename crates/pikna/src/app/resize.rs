//! 拖窗口的角来改大小，图跟着缩放。
//!
//! 窗口本来就是“图的大小 × 缩放”，所以拖角改的就是缩放：
//! - 拖的过程中，图随窗口的大小实时适应（窗口的宽高比不必和图一样，多出来的地方露出底色）；
//! - 松手后窗口吸附成图的宽高比，不动对角的那个角。
//!
//! 拖动交给系统去做（[`winit::window::Window::drag_resize_window`]）：平滑，X11 与 Wayland 上也一样。
//! 系统拖完时，Windows 会补发一次左键松开；别的系统没有，靠“一小会儿没有新的大小变化”判断拖完了。
//! macOS 上用不了这个办法（winit 在那里不支持），所以那里没有这项功能。

use std::time::{Duration, Instant};

use pikna_raster::Quality;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::{CursorIcon, ResizeDirection};

use super::{App, Drag, ToastKind, MIN_WIN};
use crate::platform;
use crate::view::{self, Plan, Rect, View};

/// 没有“松手”事件的系统：窗口大小变过之后，这么久没有新的变化，就当拖完了。
#[cfg(not(windows))]
const IDLE_BEFORE_DONE: Duration = Duration::from_millis(450);
/// Windows 会补发松手，这只是个兜底：系统的拖动循环里主线程停着，不会走到这里来。
#[cfg(windows)]
const IDLE_BEFORE_DONE: Duration = Duration::from_secs(8);
/// 按下角之后一直没动：可能是在等着拖，也可能只是点了一下；这么久还没动静，就不再等了。
const NO_MOVE_LIMIT: Duration = Duration::from_secs(30);

/// 窗口的四个角之一。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Corner {
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

impl Corner {
    fn direction(self) -> ResizeDirection {
        match self {
            Corner::NorthWest => ResizeDirection::NorthWest,
            Corner::NorthEast => ResizeDirection::NorthEast,
            Corner::SouthWest => ResizeDirection::SouthWest,
            Corner::SouthEast => ResizeDirection::SouthEast,
        }
    }

    /// 指针在这个角上时的光标：沿着对角线的双向箭头。
    pub(super) fn cursor(self) -> CursorIcon {
        match self {
            Corner::NorthWest | Corner::SouthEast => CursorIcon::NwseResize,
            Corner::NorthEast | Corner::SouthWest => CursorIcon::NeswResize,
        }
    }

    /// 拖的是左边的角：窗口的右边不动。
    fn on_west(self) -> bool {
        matches!(self, Corner::NorthWest | Corner::SouthWest)
    }

    /// 拖的是上边的角：窗口的下边不动。
    fn on_north(self) -> bool {
        matches!(self, Corner::NorthWest | Corner::NorthEast)
    }
}

/// 指针在窗口（`win` 宽高）的哪个角上：四个角各有一块 `reach` 见方的地方。
/// 窗口小到四块地方快要连成一片时（比最小窗口还小的情形），一个角也不认。
pub(super) fn corner_at(p: (f64, f64), win: (f64, f64), reach: f64) -> Option<Corner> {
    if win.0 < 4.0 * reach || win.1 < 4.0 * reach {
        return None;
    }
    let west = p.0 >= 0.0 && p.0 < reach;
    let east = p.0 >= win.0 - reach && p.0 < win.0;
    let north = p.1 >= 0.0 && p.1 < reach;
    let south = p.1 >= win.1 - reach && p.1 < win.1;
    match (west, east, north, south) {
        (true, _, true, _) => Some(Corner::NorthWest),
        (_, true, true, _) => Some(Corner::NorthEast),
        (true, _, _, true) => Some(Corner::SouthWest),
        (_, true, _, true) => Some(Corner::SouthEast),
        _ => None,
    }
}

/// 拖的过程中窗口是 `win` 这么大时的视图：图整张放进去，居中。
pub(super) fn live_view(img: (f64, f64), win: (f64, f64)) -> View {
    View::centered(img, win, view::fit_zoom(img, win))
}

/// 松手后窗口该有的样子：图按窗口的大小适应出缩放，窗口再收成图的宽高比，
/// 对角的那个角留在原处，整个窗口不超出工作区 `wa`。`win` 与 `at` 是拖完时窗口的大小与位置。
pub(super) fn snap(
    img: (f64, f64),
    win: (f64, f64),
    at: (f64, f64),
    corner: Corner,
    wa: Rect,
    min: (f64, f64),
) -> Plan {
    // 拖过了工作区的边：先收回来，再按收回来的大小定缩放
    let room = (win.0.min(wa.w), win.1.min(wa.h));
    let zoom = view::fit_zoom(img, room);
    let w = (img.0 * zoom).round().max(min.0).min(wa.w);
    let h = (img.1 * zoom).round().max(min.1).min(wa.h);
    let x = if corner.on_west() {
        at.0 + win.0 - w
    } else {
        at.0
    };
    let y = if corner.on_north() {
        at.1 + win.1 - h
    } else {
        at.1
    };
    let x = x.clamp(wa.x, (wa.x + wa.w - w).max(wa.x));
    let y = y.clamp(wa.y, (wa.y + wa.h - h).max(wa.y));
    Plan {
        size: (w as u32, h as u32),
        pos: (x.round() as i32, y.round() as i32),
        view: View::centered(img, (w, h), zoom),
    }
}

/// 正在拖角改大小。
#[derive(Clone, Copy, Debug)]
pub(super) struct CornerResize {
    corner: Corner,
    /// 最近一次收到大小变化（或开始拖）的时刻。
    last: Instant,
    /// 拖的过程中窗口大小变过没有；只点了一下角、什么也没拖，松手后就什么也不动。
    changed: bool,
}

impl App {
    /// 角上的拖动现在能用吗：设置里开着、系统能拖，而且窗口没被别的东西占着
    /// （按着 Ctrl 时角归拖框，见 [`super::region`]；编辑视图与缩略图条让窗口带着工具栏、状态栏或条，
    /// 这里的缩放与吸附只管图，不用——见 `docs/limitations.md`）。
    fn corner_zoom_ready(&self) -> bool {
        self.corner_zoom
            && cfg!(not(target_os = "macos"))
            && !self.region_key_held()
            && !self.fullscreen
            && !self.framed()
            && self.gallery.is_none()
            && self.tool.is_none()
            && self.modal.is_none()
            && self.popup.is_none()
            && !self.dialog_open()
            && self.window.as_deref().is_some_and(|w| !w.is_maximized())
    }

    /// 指针在窗口的哪个角上，且那里这会儿归拖角用。
    pub(super) fn corner_under_cursor(&self) -> Option<Corner> {
        if !self.corner_zoom_ready() {
            return None;
        }
        let size = self.window.as_ref()?.inner_size();
        // 窗口的角往里多大一块算“在角上”：设置里的像素数（`window.corner_reach`）按缩放比放大
        let reach = (self.corner_reach * self.scale).round();
        let corner = corner_at(
            self.cursor,
            (f64::from(size.width), f64::from(size.height)),
            reach,
        )?;
        // 角上正好是已经弹出的工具栏的按钮、或对比分屏的分界线：先归它们
        let at = (self.cursor.0 as i32, self.cursor.1 as i32);
        let over_button = self.chrome.hit(at, &self.toolbar_layout()).is_some();
        (!over_button && !self.over_divider()).then_some(corner)
    }

    /// 指针移到角上就换成斜向的拖动光标，移开再换回来。
    pub(super) fn corner_hover(&mut self) {
        // 开着面板时光标归面板管；拖着什么的时候也不换
        if self.tool.is_some() {
            self.corner_cursor = false;
            return;
        }
        if !matches!(self.drag, Drag::Idle) || self.resizing.is_some() {
            return;
        }
        match self.corner_under_cursor() {
            Some(corner) => {
                self.corner_cursor = true;
                self.set_cursor_icon(corner.cursor());
            }
            None if self.corner_cursor => {
                self.corner_cursor = false;
                self.set_cursor_icon(CursorIcon::Default);
            }
            None => {}
        }
    }

    /// 指针离开了窗口：角上的光标不必留着。
    pub(super) fn corner_left(&mut self) {
        if self.corner_cursor {
            self.corner_cursor = false;
            self.set_cursor_icon(CursorIcon::Default);
        }
    }

    /// 左键按在角上：交给系统去拖，拖的过程中图跟着缩放。按在了角上返回真。
    pub(super) fn corner_pressed(&mut self) -> bool {
        let Some(corner) = self.corner_under_cursor() else {
            return false;
        };
        let Some(win) = self.window.clone() else {
            return false;
        };
        if win.drag_resize_window(corner.direction()).is_err() {
            return false;
        }
        // 拖得再小，也留一个看得清的窗口
        win.set_min_inner_size(Some(PhysicalSize::new(MIN_WIN.0 as u32, MIN_WIN.1 as u32)));
        self.last_click = None;
        self.drag = Drag::Idle;
        self.resizing = Some(CornerResize {
            corner,
            last: Instant::now(),
            changed: false,
        });
        true
    }

    /// 窗口大小变了。正拖着角时图随窗口实时适应，返回真；别的情形不管。
    pub(super) fn corner_resized(&mut self) -> bool {
        let Some(resize) = self.resizing.as_mut() else {
            return false;
        };
        resize.last = Instant::now();
        resize.changed = true;
        let (Some(win), Some(img)) = (&self.window, self.pic.as_ref().map(|p| p.size())) else {
            return true;
        };
        let size = win.inner_size();
        // 最小化时会是 0×0：没有可适应的
        if size.width == 0 || size.height == 0 {
            return true;
        }
        let win = (f64::from(size.width), f64::from(size.height));
        self.view = live_view(img, win);
        self.view_pristine = false;
        self.quality = Quality::Fast;
        self.toast(ToastKind::Zoom);
        // 窗口大小刚变，同步重绘，免得拉伸着旧画面闪一下
        self.redraw();
        true
    }

    /// 拖完了：窗口收成图的宽高比，之后补一次高质量重采样。没在拖就什么也不做。
    pub(super) fn finish_corner_resize(&mut self) {
        let Some(resize) = self.resizing.take() else {
            return;
        };
        let Some(win) = self.window.clone() else {
            return;
        };
        win.set_min_inner_size(None::<PhysicalSize<u32>>);
        if !resize.changed {
            return;
        }
        if let (Some(img), Ok(at)) = (self.pic.as_ref().map(|p| p.size()), win.outer_position()) {
            let size = win.inner_size();
            let plan = snap(
                img,
                (f64::from(size.width), f64::from(size.height)),
                (f64::from(at.x), f64::from(at.y)),
                resize.corner,
                platform::work_area(win.current_monitor()),
                MIN_WIN,
            );
            let _ = win.request_inner_size(PhysicalSize::new(plan.size.0, plan.size.1));
            win.set_outer_position(PhysicalPosition::new(plan.pos.0, plan.pos.1));
            self.view = plan.view;
            self.toast(ToastKind::Zoom);
        }
        self.redraw();
        self.schedule_hq();
    }

    /// 没有“松手”事件的系统判断拖完了的时刻；没在拖就是 `None`。
    pub(super) fn corner_resize_due(&self) -> Option<Instant> {
        self.resizing.map(|r| {
            r.last
                + if r.changed {
                    IDLE_BEFORE_DONE
                } else {
                    NO_MOVE_LIMIT
                }
        })
    }
}

#[cfg(test)]
mod tests;
