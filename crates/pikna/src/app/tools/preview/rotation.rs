//! 旋转的实时预览：与滤镜的预览（见上一级）同一个思路——只算窗口里露出的那一块，
//! 并且按屏幕上看到的分辨率算，拖滑块才跟得上手。
//!
//! 不把整张图转一遍：从金字塔里挑一级分辨率刚好够用的图，只把转过之后露在窗口里的那一块
//! 算出来（[`pikna_raster::Bitmap::rotated_region`]），再按原来的位置摆回画面。转过的图与原图共用
//! 一个中心，画面上看着就是绕着原图的中心在转。放大看（≥100%）时取的就是原图，块里的每个像素
//! 都与“旋转”之后一致；块太大跟不上手时才退到更小的一级，画面会略软一点。

use std::sync::Arc;

use pikna_raster::{Placement, Pyramid};

use super::super::rotate::Rotation;
use super::{Preview, MAX_PIXELS};
use crate::picture::Picture;
use crate::view::View;

/// 取哪一块来算。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Plan {
    /// 金字塔的级别：0 是原图，每高一级边长减半。
    level: usize,
    /// 取框在转过的这一级图上的左上角与尺寸。
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// 转过的整张图（在某一级上）摆在屏幕上的位置。透视校正的预览（见 [`super::perspective`]）也用它。
pub(super) struct Spot {
    /// 左上角的窗口坐标。
    pub(super) left: f64,
    pub(super) top: f64,
    /// 这一级的一个像素在屏幕上占几个像素。
    pub(super) size: f64,
    /// 转过的整张图在这一级上的画布大小。
    pub(super) canvas: (usize, usize),
}

fn spot(pyr: &Pyramid, view: View, turn: Rotation, level: usize) -> Spot {
    let base = pyr.base();
    let at = pyr.level(level);
    let canvas = turn.canvas((at.w, at.h));
    let size = view.zoom * (1u64 << level) as f64;
    // 转之前与转之后共用一个中心：原图的中心在窗口里的位置
    let cx = view.ox + base.w as f64 * view.zoom / 2.0;
    let cy = view.oy + base.h as f64 * view.zoom / 2.0;
    Spot {
        left: cx - canvas.0 as f64 * size / 2.0,
        top: cy - canvas.1 as f64 * size / 2.0,
        size,
        canvas,
    }
}

/// 窗口 `win`（像素）里露出转过的图的哪一块（向外取整）；整张图都在窗口之外就没有。
pub(super) fn visible(spot: &Spot, win: (usize, usize)) -> Option<(usize, usize, usize, usize)> {
    let axis = |origin: f64, win: usize, len: usize| {
        let lo = (-origin / spot.size).floor().max(0.0);
        let hi = ((win as f64 - origin) / spot.size).ceil().min(len as f64);
        (hi > lo).then_some((lo as usize, (hi - lo) as usize))
    };
    let (x, w) = axis(spot.left, win.0, spot.canvas.0)?;
    let (y, h) = axis(spot.top, win.1, spot.canvas.1)?;
    Some((x, y, w, h))
}

/// 窗口 `win` 里要显示转过的图时，该取哪一块来算。
fn plan(pyr: &Pyramid, view: View, win: (usize, usize), turn: Rotation) -> Option<Plan> {
    plan_within(pyr, view, win, turn, MAX_PIXELS)
}

fn plan_within(
    pyr: &Pyramid,
    view: View,
    win: (usize, usize),
    turn: Rotation,
    cap: usize,
) -> Option<Plan> {
    // 缩小显示时 `draw` 取的那一级：预览至少要有这一级的分辨率
    let drawn = if view.zoom < 1.0 {
        (-view.zoom.log2()).floor() as usize
    } else {
        0
    };
    let mut plan = None;
    for level in drawn.min(pyr.levels() - 1)..pyr.levels() {
        let (x, y, w, h) = visible(&spot(pyr, view, turn, level), win)?;
        plan = Some(Plan { level, x, y, w, h });
        if w * h <= cap {
            break;
        }
    }
    plan
}

/// 取框左上角在窗口里的位置，以及这一级一个像素的放大倍数。
fn placement(pyr: &Pyramid, view: View, turn: Rotation, plan: Plan) -> Placement {
    let spot = spot(pyr, view, turn, plan.level);
    Placement {
        ox: spot.left + spot.size * plan.x as f64,
        oy: spot.top + spot.size * plan.y as f64,
        zoom: spot.size,
    }
}

/// 算好的预览块：记着是为哪张图、哪一帧、哪个取框与哪组参数算的，条件没变就不重算。
pub(super) struct Turned {
    pic: Arc<Picture>,
    frame: usize,
    plan: Plan,
    turn: Rotation,
    proxy: Pyramid,
}

impl Preview {
    /// 按 `turn` 把图转过来，算出窗口 `win` 里露出的那一块。返回算好的块，以及把它画回画面所用的摆放。
    /// 条件与上一次相同就直接用上一次的结果（鼠标划过面板这类只需要重绘的时候）；
    /// 整张转过的图都在窗口之外时没有可画的。
    pub(in crate::app) fn render_rotation(
        &mut self,
        pic: &Arc<Picture>,
        frame: usize,
        view: View,
        win: (usize, usize),
        turn: Rotation,
    ) -> Option<(&Pyramid, Placement)> {
        let frame = frame.min(pic.frames.len().checked_sub(1)?);
        let pyr = &pic.frames[frame].pyr;
        let plan = plan(pyr, view, win, turn)?;
        let fresh = self.turned.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.pic, pic) && c.frame == frame && c.plan == plan && c.turn == turn
        });
        if !fresh {
            let block = pyr.level(plan.level).rotated_region(
                turn.degrees(),
                turn.extent,
                turn.fill,
                turn.filter,
                (plan.x, plan.y, plan.w, plan.h),
            );
            self.turned = Some(Turned {
                pic: pic.clone(),
                frame,
                plan,
                turn,
                proxy: Pyramid::flat(block),
            });
        }
        let cached = self.turned.as_ref()?;
        Some((&cached.proxy, placement(pyr, view, turn, plan)))
    }
}

#[cfg(test)]
mod tests;
