//! 矢量图（SVG、PDF）放大之后保持清晰。
//!
//! 矢量内容打开时按一个固定的尺寸渲成位图（长边 2048 到 4096 像素），平时看着没问题，
//! 放大超过这个分辨率就糊了——可矢量的好处恰恰是放多大都清楚。所以停手之后，按眼前的倍率
//! 再渲一次：只渲窗口里露出来的那一块（外加一圈边），渲出来盖在放大的位图上，换成清楚的像素。
//! 窗口多大，这一块就多大，放大多少倍花的像素都一样。
//!
//! 渲染在另一个进程里做（见 [`crate::codec`] 的 `tile`），这里管的是什么时候渲、渲哪一块、
//! 结果还能不能用：
//!
//! - 只在放大着（倍数超过 1）时渲：缩小着看，打开时那张位图的像素绰绰有余，没有可补的；
//! - 视图在动的时候不渲，停下来（与停手后补高质量重采样同一个节拍）才发活；视图又动了，在路上的活就作废、
//!   后台把它叫停；
//! - 渲好的那一块带着它是按哪个视图渲的：倍数一样、位置只差整数个像素（拖动图像就是这样）就还能用，
//!   摆到新的位置；露出来的范围超出了它，才重新渲；
//! - 编辑过的图、打开了编辑面板的画面不碰：那时像素已经不是矢量渲出来的了。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pikna_raster::Bitmap;

use super::{App, HQ_DELAY};
use crate::cancel;
use crate::codec::Tile;
use crate::jobs::Finished;
use crate::view::View;

/// 视图停下多久才去渲：与停手后补高质量重采样同一个节拍，两件事差不多同时开始。
const SETTLE: Duration = HQ_DELAY;
/// 窗口四周多渲出来的一圈（占窗口边长的比例）：平移一小段不必重新渲。
const MARGIN: f64 = 0.25;
/// 渲的时候与现在的视图，位置差多少以内算“差了整数个像素”。
const ALIGN: f64 = 1e-4;
/// 倍数的相对差在这以内算同一个倍数。
const SAME_ZOOM: f64 = 1e-9;

/// 窗口坐标下的一个矩形（小数）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    l: f64,
    t: f64,
    r: f64,
    b: f64,
}

impl Rect {
    /// 两个矩形重叠的部分；没有重叠（或只是边挨着）是 `None`。
    fn meet(self, other: Rect) -> Option<Rect> {
        let meet = Rect {
            l: self.l.max(other.l),
            t: self.t.max(other.t),
            r: self.r.min(other.r),
            b: self.b.min(other.b),
        };
        (meet.r > meet.l && meet.b > meet.t).then_some(meet)
    }

    /// 向外取整成整数像素的矩形：原来的每一点都在里面。
    fn outward(self) -> Region {
        let (x0, y0) = (self.l.floor(), self.t.floor());
        let (x1, y1) = (self.r.ceil(), self.b.ceil());
        Region {
            x: x0 as i64,
            y: y0 as i64,
            w: (x1 - x0) as i64,
            h: (y1 - y0) as i64,
        }
    }
}

/// 窗口坐标下的一个整数像素矩形：要渲（或渲好了）的一块。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Region {
    /// 这么大的一块渲不渲得了。
    fn fits(self) -> bool {
        u64::try_from(self.w)
            .ok()
            .zip(u64::try_from(self.h).ok())
            .is_some_and(|(w, h)| Tile::fits(w, h))
    }

    /// `other` 整个落在本块之内。
    fn contains(self, other: Region) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.w <= self.x + self.w
            && other.y + other.h <= self.y + self.h
    }

    /// 交给渲染的说明：图像的左上角在这一块里的什么位置，渲多大。
    fn tile(self, view: View) -> Tile {
        Tile {
            zoom: view.zoom,
            ox: view.ox - self.x as f64,
            oy: view.oy - self.y as f64,
            w: self.w as u32,
            h: self.h as u32,
        }
    }
}

/// 放大了才有可补的：倍数不超过 1 时，打开时那张位图的像素不比屏幕上要的少，缩小着看用不着再渲
/// （渲了也只是把同样清楚的画面换成抗锯齿略有不同的一张，看着像闪了一下）。
fn enlarged(view: View) -> bool {
    view.zoom > 1.0 + SAME_ZOOM
}

/// 图像（`image` 是它的像素尺寸）按 `view` 摆在窗口里占的范围，不管有没有露出窗口。
fn page_rect(view: View, image: (f64, f64)) -> Rect {
    Rect {
        l: view.ox,
        t: view.oy,
        r: view.ox + image.0 * view.zoom,
        b: view.oy + image.1 * view.zoom,
    }
}

/// 图像在窗口里露出来的那一块；整张都在窗口外是 `None`。
fn seen(view: View, image: (f64, f64), window: (usize, usize)) -> Option<Rect> {
    page_rect(view, image).meet(Rect {
        l: 0.0,
        t: 0.0,
        r: window.0 as f64,
        b: window.1 as f64,
    })
}

/// 要渲哪一块：露出来的那块，四周多留一圈边，但不出图像；太大渲不了就收窄边，再不行就不渲。
fn plan(view: View, image: (f64, f64), window: (usize, usize)) -> Option<Region> {
    let seen = seen(view, image, window)?;
    let page = page_rect(view, image);
    [MARGIN, MARGIN / 4.0, 0.0].into_iter().find_map(|margin| {
        let (mx, my) = (window.0 as f64 * margin, window.1 as f64 * margin);
        let want = Rect {
            l: seen.l - mx,
            t: seen.t - my,
            r: seen.r + mx,
            b: seen.b + my,
        };
        Some(want.meet(page)?.outward()).filter(|region| region.fits())
    })
}

fn same_zoom(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_ZOOM * a.abs().max(b.abs())
}

/// 渲好的一块，以及它是按哪个视图渲的。
struct Shown {
    /// 渲的是哪张图（见 [`crate::picture::Picture::serial`]）。
    serial: u64,
    /// 渲的时候它在窗口里的位置与大小。
    region: Region,
    /// 渲的时候的视图。
    view: View,
    bmp: Bitmap,
}

impl Shown {
    /// 在现在的视图下它该摆在窗口的哪里（左上角）。倍数不同、或位置错开的不是整数个像素
    /// （那样就对不上放大的位图里的像素了）就摆不了，是 `None`。
    fn place(&self, view: View) -> Option<(i64, i64)> {
        if !same_zoom(self.view.zoom, view.zoom) {
            return None;
        }
        let (dx, dy) = (view.ox - self.view.ox, view.oy - self.view.oy);
        let (rx, ry) = (dx.round(), dy.round());
        ((dx - rx).abs() <= ALIGN && (dy - ry).abs() <= ALIGN)
            .then(|| (self.region.x + rx as i64, self.region.y + ry as i64))
    }

    /// 现在窗口里露出来的整块图像都在它之内（没有露出来的，也算盖住了：用不着渲）。
    fn covers(&self, view: View, image: (f64, f64), window: (usize, usize)) -> bool {
        let Some((x, y)) = self.place(view) else {
            return false;
        };
        let Some(seen) = seen(view, image, window) else {
            return true;
        };
        Region {
            x,
            y,
            ..self.region
        }
        .contains(seen.outward())
    }
}

/// 眼前的矢量图与视图：画完一帧之后看一眼，变了才有事要做。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shot {
    /// 图的编号。
    pub serial: u64,
    /// 图的像素尺寸。
    pub image: (f64, f64),
    pub view: View,
    /// 窗口的像素尺寸。
    pub window: (usize, usize),
}

/// 在路上的一次请求。
struct Pending {
    ticket: u64,
    serial: u64,
    region: Region,
    view: View,
}

/// 补渲清晰瓦片的状态。
#[derive(Default)]
pub(super) struct Tiles {
    shown: Option<Shown>,
    pending: Option<Pending>,
    /// 最近一次发出（或作废）的请求的编号。
    ticket: u64,
    /// 同上，给后台的活儿看：与自己的编号对不上，就是没人要了，该收手。
    latest: Arc<AtomicU64>,
    /// 上次画完时看到的样子；没变就什么也不做。
    seen: Option<Shot>,
    /// 到这个时刻视图还没再变，就去渲。
    due: Option<Instant>,
}

impl Tiles {
    /// 废掉在路上的请求：后台的活儿一看编号对不上就收手，迟到的结果也会被丢掉。
    fn cancel(&mut self) {
        self.ticket += 1;
        self.latest.store(self.ticket, Ordering::Release);
        self.pending = None;
    }

    /// 眼前没有矢量图了：什么都不留。
    fn clear(&mut self) {
        self.cancel();
        self.shown = None;
        self.seen = None;
        self.due = None;
    }

    /// 一帧画完了，眼前是 `shot`（`None` 是眼前没有矢量图）。
    /// 视图或图变了，就叫停在路上的活、重新计时；一直没变就不动它（别的原因引起的重绘不该推迟计时）。
    fn observe(&mut self, now: Instant, shot: Option<Shot>) {
        let Some(shot) = shot else {
            if self.seen.is_some() || self.shown.is_some() || self.pending.is_some() {
                self.clear();
            }
            return;
        };
        if self.seen == Some(shot) {
            return;
        }
        let new_picture = self.seen.map(|s| s.serial) != Some(shot.serial);
        self.seen = Some(shot);
        self.cancel();
        if self.shown.as_ref().is_some_and(|s| s.serial != shot.serial) {
            self.shown = None;
        }
        let covered = self
            .shown
            .as_ref()
            .is_some_and(|s| s.covers(shot.view, shot.image, shot.window));
        // 刚换上的图马上就渲（先让打开时那张位图显示出来）；视图在动就等它停下来
        self.due = (!covered).then(|| now + if new_picture { Duration::ZERO } else { SETTLE });
    }

    /// 到点了：该渲就记下这次请求，返回它的编号与要渲的一块。已经盖住了、没有要渲的，是 `None`。
    fn request(&mut self, shot: Shot) -> Option<(u64, Region)> {
        self.due = None;
        let region = plan(shot.view, shot.image, shot.window)?;
        if self.shown.as_ref().is_some_and(|s| {
            s.serial == shot.serial && s.covers(shot.view, shot.image, shot.window)
        }) {
            return None;
        }
        self.ticket += 1;
        self.latest.store(self.ticket, Ordering::Release);
        self.pending = Some(Pending {
            ticket: self.ticket,
            serial: shot.serial,
            region,
            view: shot.view,
        });
        Some((self.ticket, region))
    }

    /// 后台交回了 `ticket` 那次请求的结果；`serial` 是眼前这张图的编号。采用了就返回 `true`（要重画）。
    fn accept(&mut self, ticket: u64, serial: Option<u64>, result: Result<Bitmap, String>) -> bool {
        let Some(pending) = self.pending.take_if(|p| p.ticket == ticket) else {
            return false;
        };
        // 渲不出来就算了，留着打开时那张位图；尺寸对不上不是我们要的那一块
        let Ok(bmp) = result else {
            return false;
        };
        let right_size = usize::try_from(pending.region.w).is_ok_and(|w| w == bmp.w)
            && usize::try_from(pending.region.h).is_ok_and(|h| h == bmp.h);
        if serial != Some(pending.serial) || !right_size {
            return false;
        }
        self.shown = Some(Shown {
            serial: pending.serial,
            region: pending.region,
            view: pending.view,
            bmp,
        });
        true
    }

    /// 把渲好的一块盖到刚画好的位图上；`serial` 是眼前这张图的编号。
    pub(super) fn paint(&self, buf: &mut [u32], w: usize, h: usize, view: View, serial: u64) {
        let Some(shown) = self.shown.as_ref().filter(|s| s.serial == serial) else {
            return;
        };
        if let Some((x, y)) = shown.place(view) {
            pikna_raster::blit(buf, w, h, &shown.bmp, x, y);
        }
    }
}

impl App {
    /// 眼前有放大着的矢量图、也没有编辑面板在占用画面时，现在的样子。
    fn tile_shot(&self, window: (usize, usize)) -> Option<Shot> {
        let pic = self.pic.as_ref().filter(|p| p.vector.is_some())?;
        (self.tool.is_none() && self.error.is_none() && enlarged(self.view)).then(|| Shot {
            serial: pic.serial,
            image: pic.size(),
            view: self.view,
            window,
        })
    }

    /// 窗口的像素尺寸。
    fn window_pixels(&self) -> Option<(usize, usize)> {
        let size = self.window.as_ref()?.inner_size();
        Some((size.width as usize, size.height as usize))
    }

    /// 一帧画完之后：矢量图的视图变了就重新计时，停下来再去渲清晰的一块。
    pub(super) fn tile_observe(&mut self) {
        // 编辑面板开着时画面是它的预览：不动手，也不丢渲好的（面板关了还能用）
        if self.tool.is_some() {
            return;
        }
        let shot = self.window_pixels().and_then(|w| self.tile_shot(w));
        self.tiles.observe(Instant::now(), shot);
    }

    /// 该去渲的时刻。
    pub(super) fn tile_due(&self) -> Option<Instant> {
        self.tiles.due
    }

    /// 到点了：视图停了，去渲眼前这一块。
    pub(super) fn on_tile_due(&mut self) {
        let shot = self.window_pixels().and_then(|w| self.tile_shot(w));
        let (Some(shot), Some(vector)) = (shot, self.pic.as_ref().and_then(|p| p.vector.clone()))
        else {
            // 眼下不渲（比如编辑面板开着）：忘掉“看过了”，等回到能渲的时候下一次重画再来计时
            self.tiles.due = None;
            self.tiles.seen = None;
            return;
        };
        let Some((ticket, region)) = self.tiles.request(shot) else {
            return;
        };
        let tile = region.tile(shot.view);
        let latest = self.tiles.latest.clone();
        let spawned = self.jobs.spawn_detached("pikna-tile", move || {
            // 视图又动了（编号变了），渲到一半的进程就地叫停
            let (result, _) = cancel::watching(
                move || latest.load(Ordering::Acquire) != ticket,
                || vector.render(&tile),
            );
            Finished::Tile { ticket, result }
        });
        if spawned.is_err() {
            self.tiles.pending = None;
        }
    }

    /// 后台交回了一块瓦片。
    pub(super) fn on_tile(&mut self, ticket: u64, result: Result<Bitmap, String>) {
        let serial = self.pic.as_ref().map(|p| p.serial);
        if self.tiles.accept(ticket, serial, result) {
            self.request_redraw();
        }
    }
}

#[cfg(test)]
mod tests;
