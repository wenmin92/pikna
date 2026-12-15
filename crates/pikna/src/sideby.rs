//! 并排对比：2～4 张图各占一格同时看，缩放与平移联动。
//!
//! 与“对比”（[`crate::compare]`，同一张图和原图/参照轮流或分屏）不同，这里是几张不同的图
//! 同时摆在一起：挑连拍里最锐利的一张、看几张修法的差别，都是这个用法。
//! 本模块只放不碰窗口的计算：格子的划分、每一格的视图（[`View`]）怎么动、锁定与解锁的语义；
//! 解码、绘制与输入的事在 `app` 里做。
//!
//! 联动（锁定）时的口径：平移对所有格加同样的位移，缩放对所有格乘同样的因子——
//! 格子都一样大，同样的输入产出同样的变换，同一批连拍（尺寸相同）的对应位置始终对得上。
//! 重新锁定时以活跃格为准：缩放抄活跃格的，各格“图上同一处”（按图的比例折算）对准格子中心。

use crate::view::{fit_zoom, Rect, Side, View};

/// 最多同时比几张（2～4，见设计）；格子划分只认这几种数。
pub const MAX: usize = 4;

/// 一格的状态：图的尺寸（解码出来才知道，先当没有）与这一格的视图。
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    /// 图像的像素尺寸（宽，高）；还没解出来时是 `None`。
    pub img: Option<(f64, f64)>,
    pub view: View,
}

impl Cell {
    /// 还没解出图的一格：视图先放着居中的 100%，图到了由 [`Sideby::arrive`] 重摆。
    fn empty() -> Cell {
        Cell {
            img: None,
            view: View {
                zoom: 1.0,
                ox: 0.0,
                oy: 0.0,
            },
        }
    }
}

/// 并排对比的状态：哪几张、锁定与否、哪格活跃。
#[derive(Clone)]
pub struct Sideby {
    pub cells: Vec<Cell>,
    /// 锁定中：缩放平移所有格联动；解锁后各格独立，重新锁定时对齐到活跃格。
    pub locked: bool,
    /// 活跃格：键盘的输入对着它；解锁时只有它动。指针移到哪格哪格活跃。
    pub active: usize,
}

/// 把 `area` 划成 `n` 个一样大的格子（2 左右分、3 三列、4 两行两列），格子之间留 `gap` 宽的分界。
/// 分界线不占任何一格：它从缝里出——2、3 张时竖缝在列间，4 张时还有一条横缝在两行间。
/// 余数（除不尽的零头像素）归右边（下边）的格子，免得左对齐排出一头空隙。
pub fn panes(area: Rect, n: usize, gap: f64) -> Vec<Rect> {
    let split = |x: f64, y: f64, w: f64, h: f64, cols: usize, rows: usize| -> Vec<Rect> {
        let cw = (w - gap * (cols - 1) as f64) / cols as f64;
        let ch = (h - gap * (rows - 1) as f64) / rows as f64;
        let mut out = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                // 末列/末行吃掉余数：从右边（下边）界倒推宽度
                let px = x + c as f64 * (cw + gap);
                let py = y + r as f64 * (ch + gap);
                let right = if c + 1 == cols { x + w } else { px + cw };
                let bottom = if r + 1 == rows { y + h } else { py + ch };
                out.push(Rect {
                    x: px,
                    y: py,
                    w: (right - px).max(0.0),
                    h: (bottom - py).max(0.0),
                });
            }
        }
        out
    };
    match n {
        2 => split(area.x, area.y, area.w, area.h, 2, 1),
        3 => split(area.x, area.y, area.w, area.h, 3, 1),
        4 => split(area.x, area.y, area.w, area.h, 2, 2),
        _ => vec![area],
    }
}

impl Sideby {
    /// 2～4 格的对比：一进来锁定、活跃格是第一格。
    pub fn new(count: usize) -> Sideby {
        let count = count.clamp(2, MAX);
        Sideby {
            cells: (0..count).map(|_| Cell::empty()).collect(),
            locked: true,
            active: 0,
        }
    }

    /// 第 `i` 格的图解码出来了：记下尺寸，初始视图取适应格子居中。
    /// 已经有过尺寸的（重新布局）不动视图——用户挪到哪儿就还在哪儿。
    pub fn arrive(&mut self, i: usize, img: (f64, f64), pane: Rect) {
        let cell = &mut self.cells[i];
        if cell.img.is_some() {
            return;
        }
        cell.img = Some(img);
        cell.view = View::centered_in(img, pane, fit_zoom(img, (pane.w, pane.h)));
    }

    /// 窗口（重新）布局后，各格的图还在原视图里：格子变了位置尺寸，把视图按新格子重新钳制。
    /// 图比格子小的轴始终居中（`clamp_in` 的口径），所以挪窗口后画面不走样。
    pub fn reclamp(&mut self, panes: &[Rect]) {
        for (cell, pane) in self.cells.iter_mut().zip(panes) {
            if let Some(img) = cell.img {
                cell.view.clamp_in(img, *pane);
            }
        }
    }

    /// 指针挪到 `p` 所在格；返回活跃格有没有换。
    pub fn activate_at(&mut self, p: (f64, f64), panes: &[Rect]) -> bool {
        if let Some(i) = panes.iter().position(|pane| pane.contains(p)) {
            let changed = i != self.active;
            self.active = i;
            changed
        } else {
            false
        }
    }

    /// 键盘换活跃格：向右（`dir` 为正）或向左循环。
    pub fn cycle_active(&mut self, dir: isize) {
        let n = self.cells.len() as isize;
        self.active = ((self.active as isize + dir).rem_euclid(n)) as usize;
    }

    /// 平移：锁定时所有格加同样的位移；解锁只有活跃格。
    pub fn pan_by(&mut self, dx: f64, dy: f64, panes: &[Rect]) {
        self.each_target(panes, |cell, img, pane| {
            cell.view.pan_in(dx, dy, img, pane);
        });
    }

    /// 往 `side` 那边看一段（键盘平移）：锁定时每格都按自己的格子算位移——格子一样大，位移相同。
    pub fn pan_toward(&mut self, side: Side, fraction: f64, panes: &[Rect]) {
        self.each_target(panes, |cell, img, pane| {
            cell.view.pan_toward_in(side, fraction, img, pane);
        });
    }

    /// 一口气看到边（Mod+Alt+方向）：同上。
    pub fn pan_to_edge(&mut self, side: Side, panes: &[Rect]) {
        self.each_target(panes, |cell, img, pane| {
            cell.view.pan_to_edge_in(side, img, pane);
        });
    }

    /// 输入层的缩放（滚轮、按键）：活跃（发起）格的缩放经 [`crate::view::step_zoom_by`]
    /// 算出目标（穿过 100% 时吸附的口径与单图一致），得出因子，锁定时所有格乘同一个因子——
    /// 尺寸不同的一批图各自适应后倍率不同，乘因子保住相互的比例；尺寸相同的一批本来就同步，
    /// 对它们是不变的。锚在各自格内同一相对位置。
    pub fn zoom_steps(
        &mut self,
        steps: f64,
        factor: f64,
        origin: usize,
        rel: (f64, f64),
        panes: &[Rect],
    ) {
        let base = self.cells[origin].view.zoom;
        if base <= 0.0 {
            return;
        }
        let ratio = crate::view::step_zoom_by(base, steps, factor) / base;
        for i in self.targets(origin) {
            let (cell, pane) = (&mut self.cells[i], panes[i]);
            if let Some(img) = cell.img {
                let anchor = (pane.x + rel.0 * pane.w, pane.y + rel.1 * pane.h);
                let zoom = cell.view.zoom * ratio;
                cell.view.zoom_about_in(anchor, zoom, img, pane);
            }
        }
    }

    /// 缩到固定的倍率（实际大小这类）：锁定时所有格到同一个倍率；解锁只有活跃格。
    pub fn zoom_absolute(&mut self, zoom: f64, origin: usize, rel: (f64, f64), panes: &[Rect]) {
        for i in self.targets(origin) {
            let (cell, pane) = (&mut self.cells[i], panes[i]);
            if let Some(img) = cell.img {
                let anchor = (pane.x + rel.0 * pane.w, pane.y + rel.1 * pane.h);
                cell.view.zoom_about_in(anchor, zoom, img, pane);
            }
        }
    }

    /// 适应格子：图整体放回各自格里居中（刚进来的样子）。锁定时所有格，解锁只有活跃格。
    pub fn fit(&mut self, panes: &[Rect]) {
        for i in self.targets(self.active) {
            let (cell, pane) = (&mut self.cells[i], panes[i]);
            if let Some(img) = cell.img {
                cell.view = View::centered_in(img, pane, fit_zoom(img, (pane.w, pane.h)));
            }
        }
    }

    /// 联动时要动的是全部格，解锁只有 `origin` 那格。
    fn targets(&self, origin: usize) -> Vec<usize> {
        if self.locked {
            (0..self.cells.len()).collect()
        } else {
            vec![origin]
        }
    }

    fn each_target(&mut self, panes: &[Rect], f: impl Fn(&mut Cell, (f64, f64), Rect)) {
        for i in self.targets(self.active) {
            let cell = &mut self.cells[i];
            if let Some(img) = cell.img {
                f(cell, img, panes[i]);
            }
        }
    }

    /// 锁定/解锁切换。重新锁定时对齐其余格到活跃格：缩放抄活跃格的；
    /// 各格“图上同一处”对准格子中心——同一处按图的比例折算（活跃格里落在格子中心的图像点，
    /// 占图宽高的几分之几；别的格把自己图上同一比例的点儿对到自己的格子中心）。
    /// 尺寸相同的一批图（连拍）这就是“同一处细节”本身。
    pub fn toggle_lock(&mut self, panes: &[Rect]) {
        self.locked = !self.locked;
        if !self.locked {
            return;
        }
        let (cell, pane) = (self.cells[self.active], panes[self.active]);
        let Some(img) = cell.img else { return };
        let zoom = cell.view.zoom;
        // 活跃格格子中心对着的图像点，占图的比例
        let c = pane.center();
        let pt = cell.view.to_image(c);
        let frac = (pt.0 / img.0, pt.1 / img.1);
        for i in 0..self.cells.len() {
            if i == self.active {
                continue;
            }
            let (cell, pane) = (&mut self.cells[i], panes[i]);
            let Some(img) = cell.img else { continue };
            let c = pane.center();
            cell.view.zoom = zoom;
            cell.view.ox = c.0 - frac.0 * img.0 * zoom;
            cell.view.oy = c.1 - frac.1 * img.1 * zoom;
            cell.view.clamp_in(img, pane);
        }
    }
}

#[cfg(test)]
#[path = "sideby/tests.rs"]
mod tests;
