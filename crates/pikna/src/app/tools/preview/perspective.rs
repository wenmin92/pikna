//! 透视校正的实时预览：与旋转的预览（见 [`super::rotation`]）同一个思路——只算窗口里露出的那一块，
//! 并且按屏幕上看到的分辨率算，拖四个角才跟得上手。
//!
//! 从金字塔里挑一级分辨率刚好够用的图，只把校正之后露在窗口里的那一块算出来
//! （[`pikna_raster::Bitmap::warped_region`]），再按原来的位置摆回画面。校正不改画布大小，
//! 所以块摆在原图所在的地方；四个角是图宽、图高的几分之几，哪一级上都是同一个形状。
//! 放大看（≥100%）时取的就是原图，块里的每个像素都与“校正”之后一致；
//! 块太大跟不上手时才退到更小的一级，画面会略软一点。

use std::sync::Arc;

use pikna_raster::{Placement, Pyramid};

use super::super::perspective::Warp;
use super::rotation::{visible, Spot};
use super::{Preview, MAX_PIXELS};
use crate::edit::corner_fractions;
use crate::picture::Picture;
use crate::view::View;

/// 取哪一块来算。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Plan {
    /// 金字塔的级别：0 是原图，每高一级边长减半。
    level: usize,
    /// 取框在这一级图上的左上角与尺寸。
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// 整张图（在某一级上）摆在屏幕上的位置。
fn spot(pyr: &Pyramid, view: View, level: usize) -> Spot {
    let at = pyr.level(level);
    Spot {
        left: view.ox,
        top: view.oy,
        size: view.zoom * (1u64 << level) as f64,
        canvas: (at.w, at.h),
    }
}

/// 窗口 `win` 里要显示校正过的图时，该取哪一块来算；图整个在窗口之外就没有。
fn plan(pyr: &Pyramid, view: View, win: (usize, usize)) -> Option<Plan> {
    plan_within(pyr, view, win, MAX_PIXELS)
}

fn plan_within(pyr: &Pyramid, view: View, win: (usize, usize), cap: usize) -> Option<Plan> {
    // 缩小显示时 `draw` 取的那一级：预览至少要有这一级的分辨率
    let drawn = if view.zoom < 1.0 {
        (-view.zoom.log2()).floor() as usize
    } else {
        0
    };
    let mut plan = None;
    for level in drawn.min(pyr.levels() - 1)..pyr.levels() {
        let (x, y, w, h) = visible(&spot(pyr, view, level), win)?;
        plan = Some(Plan { level, x, y, w, h });
        if w * h <= cap {
            break;
        }
    }
    plan
}

/// 取框左上角在窗口里的位置，以及这一级一个像素的放大倍数。
fn placement(pyr: &Pyramid, view: View, plan: Plan) -> Placement {
    let spot = spot(pyr, view, plan.level);
    Placement {
        ox: spot.left + spot.size * plan.x as f64,
        oy: spot.top + spot.size * plan.y as f64,
        zoom: spot.size,
    }
}

/// 算好的预览块：记着是为哪张图、哪一帧、哪个取框与哪组参数算的，条件没变就不重算。
pub(super) struct Warped {
    pic: Arc<Picture>,
    frame: usize,
    plan: Plan,
    warp: Warp,
    proxy: Pyramid,
}

impl Preview {
    /// 按 `warp` 把图校正过来，算出窗口 `win` 里露出的那一块。返回算好的块，以及把它画回画面所用的摆放。
    /// 条件与上一次相同就直接用上一次的结果（鼠标划过面板这类只需要重绘的时候）；
    /// 图整个在窗口之外时没有可画的。
    pub(in crate::app) fn render_warp(
        &mut self,
        pic: &Arc<Picture>,
        frame: usize,
        view: View,
        win: (usize, usize),
        warp: Warp,
    ) -> Option<(&Pyramid, Placement)> {
        let frame = frame.min(pic.frames.len().checked_sub(1)?);
        let pyr = &pic.frames[frame].pyr;
        let plan = plan(pyr, view, win)?;
        let fresh = self.warped.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.pic, pic) && c.frame == frame && c.plan == plan && c.warp == warp
        });
        if !fresh {
            let block = pyr.level(plan.level).warped_region(
                &corner_fractions(warp.corners),
                warp.fill,
                warp.filter,
                (plan.x, plan.y, plan.w, plan.h),
            );
            self.warped = Some(Warped {
                pic: pic.clone(),
                frame,
                plan,
                warp,
                proxy: Pyramid::flat(block),
            });
        }
        let cached = self.warped.as_ref()?;
        Some((&cached.proxy, placement(pyr, view, plan)))
    }
}

#[cfg(test)]
mod tests;
