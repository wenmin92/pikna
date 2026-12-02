//! 缩放/平移/窗口布局的纯计算（不依赖窗口系统，便于单元测试）。
//!
//! 坐标全部是物理像素。`View` 描述图像在窗口客户区内的位置与缩放。

use crate::i18n::tr;

pub const MIN_ZOOM: f64 = 0.02;
pub const MAX_ZOOM: f64 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    /// 从窗口左上角起、`size` 那么大的一块：整个窗口。
    pub fn of(size: (f64, f64)) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: size.0,
            h: size.1,
        }
    }

    /// 这一块的中心。
    pub fn center(self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// 点 `p` 在这一块里（左、上边算，右、下边不算）。
    pub fn contains(self, p: (f64, f64)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
}

/// 窗口里留给常驻的工具栏、状态栏与参数面板的边（物理像素）：画面只在窗口去掉这些边之后剩下的
/// 那一块里摆放、缩放与平移。只有编辑视图有；平时四边都是 0，画面占满整个窗口。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Insets {
    /// 没有留边：画面占满整个窗口。
    pub const NONE: Insets = Insets {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    /// 左右两边加起来占的宽。
    pub fn horizontal(self) -> f64 {
        self.left + self.right
    }

    /// 上下两边加起来占的高。
    pub fn vertical(self) -> f64 {
        self.top + self.bottom
    }

    /// 大小为 `win` 的窗口里画面能用的那一块（窗口坐标）；窗口小得盖不住这些边时宽或高是 0。
    pub fn area(self, win: (f64, f64)) -> Rect {
        Rect {
            x: self.left,
            y: self.top,
            w: (win.0 - self.horizontal()).max(0.0),
            h: (win.1 - self.vertical()).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f64,
    /// 图像左上角在窗口客户区内的位置。
    pub ox: f64,
    pub oy: f64,
}

/// 把图像整体放进 `area` 所需的缩放（可放大也可缩小）。
pub fn fit_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    (area.0 / img.0)
        .min(area.1 / img.1)
        .clamp(MIN_ZOOM, MAX_ZOOM)
}

/// 图像的宽刚好占满 `area` 的宽所需的缩放；高放不下就留着让人拖着看（长图、网页截图）。
pub fn fit_width_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    (area.0 / img.0).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// 图像的高刚好占满 `area` 的高所需的缩放；宽放不下就留着让人拖着看。
pub fn fit_height_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    (area.1 / img.1).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// 把 `area` 完全盖住所需的最小缩放：不留空白，图的一条轴会超出去（与 [`fit_zoom`] 相反）。
pub fn fill_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    (area.0 / img.0)
        .max(area.1 / img.1)
        .clamp(MIN_ZOOM, MAX_ZOOM)
}

/// 一次性的“适应宽度 / 适应高度 / 填满窗口”（缩到 `zoom`）以窗口里的哪一点为不动点（窗口坐标）。
///
/// 读长图用的两种（[`OpenZoom::reads_from_start`]）：缩完之后图放不下 `area` 的那条轴，取窗口的上（左）边，
/// 接着眼下看着的地方看；放得下的那条轴没有内容要保，取窗口中心 `center`，窗口随图缩放时
/// 就围着自己的中心变大变小，不会缩到屏幕的一角去。填满与其他方式：两条轴都取 `center`。
pub fn fit_anchor(
    mode: OpenZoom,
    img: (f64, f64),
    zoom: f64,
    area: (f64, f64),
    center: (f64, f64),
) -> (f64, f64) {
    if !mode.reads_from_start() {
        return center;
    }
    // 差半个像素以内算刚好放下（窗口的大小是取整的）
    let overflows = |size: f64, room: f64| size > room + 0.5;
    (
        if overflows(img.0 * zoom, area.0) {
            0.0
        } else {
            center.0
        },
        if overflows(img.1 * zoom, area.1) {
            0.0
        } else {
            center.1
        },
    )
}

/// 缩放菜单里的几档固定倍率（`Action::ZoomTo(n)` 的 `n` 是这里的序号）。
pub const ZOOM_PRESETS: [f64; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

/// 打开图像时的初始缩放：放得下就 100%，放不下就缩小到刚好放下。
pub fn initial_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    if img.0 <= area.0 && img.1 <= area.1 {
        1.0
    } else {
        fit_zoom(img, area)
    }
}

/// 打开一张新图时怎么定缩放（`view.open_zoom`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenZoom {
    /// 放得下就 100%，放不下缩小到刚好放下（默认）。
    #[default]
    Auto,
    /// 总是 100%：大图只露出中间的一块，小图也不放大。
    Actual,
    /// 总是适应窗口（窗口随图时就是屏幕的工作区）：小图也放大到占满。
    Fit,
    /// 宽度总是刚好占满窗口：长图（网页截图、条漫）从上边看起，往下拖着看。
    FitWidth,
    /// 高度总是刚好占满窗口：宽图（全景、横向的长卷）从左边看起，往右拖着看。
    FitHeight,
    /// 总是把窗口盖满、不留空白：图的一条轴会超出去，露出正中间的一块。
    Fill,
    /// 沿用上一张的缩放。只认手动调过的：从没缩放过就和 `Auto` 一样。
    Keep,
}

impl OpenZoom {
    pub const ALL: [OpenZoom; 7] = [
        OpenZoom::Auto,
        OpenZoom::Actual,
        OpenZoom::Fit,
        OpenZoom::FitWidth,
        OpenZoom::FitHeight,
        OpenZoom::Fill,
        OpenZoom::Keep,
    ];

    /// 在配置里的写法。
    pub fn key(self) -> &'static str {
        match self {
            OpenZoom::Auto => "auto",
            OpenZoom::Actual => "actual",
            OpenZoom::Fit => "fit",
            OpenZoom::FitWidth => "fit-width",
            OpenZoom::FitHeight => "fit-height",
            OpenZoom::Fill => "fill",
            OpenZoom::Keep => "keep",
        }
    }

    /// 设置窗口里的名字。
    pub fn label(self) -> &'static str {
        match self {
            OpenZoom::Auto => tr("自动"),
            OpenZoom::Actual => tr("实际大小"),
            OpenZoom::Fit => tr("适应窗口"),
            OpenZoom::FitWidth => tr("适应宽度"),
            OpenZoom::FitHeight => tr("适应高度"),
            OpenZoom::Fill => tr("填满"),
            OpenZoom::Keep => tr("沿用上一张"),
        }
    }

    /// 设置窗口里的一句话说明（两行说明的第二行，放得下一行）。
    pub fn about(self) -> &'static str {
        match self {
            OpenZoom::Auto => tr("放得下就 100%，放不下缩小到刚好放下"),
            OpenZoom::Actual => tr("总是 100%：大图只露出中间一块，小图不放大"),
            OpenZoom::Fit => tr("总是适应窗口：小图也放大到占满"),
            OpenZoom::FitWidth => tr("宽度刚好占满：长图从上边看起，往下拖着看"),
            OpenZoom::FitHeight => tr("高度刚好占满：宽图从左边看起，往右拖着看"),
            OpenZoom::Fill => tr("盖满窗口不留空白：图的一条边会超出去，露出正中间"),
            OpenZoom::Keep => tr("沿用上一张手动调的缩放；没调过的同“自动”"),
        }
    }

    /// 图放不下的那条轴，是从开头（上边、左边）看起，而不是露出正中间：适应宽度、适应高度是读长图用的，
    /// 总得从头读起。
    pub fn reads_from_start(self) -> bool {
        match self {
            OpenZoom::FitWidth | OpenZoom::FitHeight => true,
            OpenZoom::Auto | OpenZoom::Actual | OpenZoom::Fit | OpenZoom::Fill | OpenZoom::Keep => {
                false
            }
        }
    }

    /// 读配置里的写法（不分大小写，两边的空白不要紧）。
    pub fn from_key(text: &str) -> Option<OpenZoom> {
        let text = text.trim();
        Self::ALL
            .into_iter()
            .find(|mode| mode.key().eq_ignore_ascii_case(text))
    }
}

/// 打开一张 `img` 大小的图，在 `area` 大小的地方（窗口随图时是工作区）里用多大的缩放。
/// `kept` 是上一张手动调出来的缩放，只有 [`OpenZoom::Keep`] 用它。
pub fn opening_zoom(mode: OpenZoom, img: (f64, f64), area: (f64, f64), kept: Option<f64>) -> f64 {
    match mode {
        OpenZoom::Auto => initial_zoom(img, area),
        OpenZoom::Actual => 1.0,
        OpenZoom::Fit => fit_zoom(img, area),
        OpenZoom::FitWidth => fit_width_zoom(img, area),
        OpenZoom::FitHeight => fit_height_zoom(img, area),
        OpenZoom::Fill => fill_zoom(img, area),
        OpenZoom::Keep => match kept {
            Some(zoom) => zoom.clamp(MIN_ZOOM, MAX_ZOOM),
            None => initial_zoom(img, area),
        },
    }
}

/// 与 100% 相差不到这么多的缩放就当作正好 100%：连续乘上、除以 1.1 之后回到 100% 附近，
/// 浮点误差会让结果落在 1.0000000000000002 或 0.9999999999999998 这样的值上。
const ACTUAL_SIZE_EPS: f64 = 1e-9;

/// 把几乎等于 100% 的缩放换成正好的 100%。
pub fn snap_to_actual(zoom: f64) -> f64 {
    if (zoom - 1.0).abs() < ACTUAL_SIZE_EPS {
        1.0
    } else {
        zoom
    }
}

/// 默认的一格：放大或缩小 10%（乘性）。
pub const ZOOM_FACTOR: f64 = 1.1;

/// 触控板捏合一下之后的缩放：`delta` 是这一下放大（正）或缩小（负）的比例（0.05 是放大 5%）。
/// 不是有限的数、或没有变化的算没动（`None`）；单次最多放大一倍、缩到一半，
/// 免得一个异常的值把图甩出去。
pub fn pinch_zoom(zoom: f64, delta: f64) -> Option<f64> {
    if !delta.is_finite() || delta == 0.0 {
        return None;
    }
    Some((zoom * (1.0 + delta).clamp(0.5, 2.0)).clamp(MIN_ZOOM, MAX_ZOOM))
}

/// 滚轮缩放，每格按默认的 [`ZOOM_FACTOR`]（±10%）。
#[cfg(test)]
pub fn step_zoom(zoom: f64, steps: f64) -> f64 {
    step_zoom_by(zoom, steps, ZOOM_FACTOR)
}

/// 滚轮缩放：每格乘上（或除以）`factor`。穿过 100% 时吸附到 100%。
///
/// 起点与终点都先过一遍 [`snap_to_actual`]：否则放大几格再缩回来，缩放会停在比 100% 大一点点的值上，
/// 下一格“穿过 100%”吸附出来的 1.0 与它相差不到 `zoom_to` 的判断阈值，被当成没有变化，
/// 之后每一格都是这样，缩小不动了（放大同理，卡在比 100% 小一点点的值上）。
pub fn step_zoom_by(zoom: f64, steps: f64, factor: f64) -> f64 {
    let zoom = snap_to_actual(zoom);
    let z = snap_to_actual((zoom * factor.powf(steps)).clamp(MIN_ZOOM, MAX_ZOOM));
    if (zoom - 1.0) * (z - 1.0) < 0.0 {
        1.0
    } else {
        z
    }
}

impl View {
    /// 图像在窗口内居中。
    pub fn centered(img: (f64, f64), win: (f64, f64), zoom: f64) -> View {
        View::centered_in(img, Rect::of(win), zoom)
    }

    /// 图像在 `area`（窗口里画面能用的那一块）里居中；放不下的轴贴着那一块的左（上）边。
    pub fn centered_in(img: (f64, f64), area: Rect, zoom: f64) -> View {
        let mut v = View {
            zoom,
            ox: area.x,
            oy: area.y,
        };
        v.clamp_in(img, area);
        v
    }

    /// 图像的中心对着 `area` 的中心：比它大的那条轴也居中（露出中间的一块），
    /// [`View::centered_in`] 则是贴着左上角。
    pub fn middle_in(img: (f64, f64), area: Rect, zoom: f64) -> View {
        let mut v = View {
            zoom,
            ox: area.x + (area.w - img.0 * zoom) / 2.0,
            oy: area.y + (area.h - img.1 * zoom) / 2.0,
        };
        v.clamp_in(img, area);
        v
    }

    /// 刚打开一张图时的视图：放得下的轴居中；放不下的轴，适应宽度、适应高度从开头看起
    /// （[`OpenZoom::reads_from_start`]），别的方式露出正中间的一块。
    pub fn at_open_in(mode: OpenZoom, img: (f64, f64), area: Rect, zoom: f64) -> View {
        if mode.reads_from_start() {
            View::centered_in(img, area, zoom)
        } else {
            View::middle_in(img, area, zoom)
        }
    }

    /// 窗口坐标 → 图像坐标。
    pub fn to_image(self, p: (f64, f64)) -> (f64, f64) {
        ((p.0 - self.ox) / self.zoom, (p.1 - self.oy) / self.zoom)
    }

    /// 小于 `area` 的轴居中；大于它的轴不允许露出空白。
    pub fn clamp_in(&mut self, img: (f64, f64), area: Rect) {
        let axis = |o: f64, size: f64, lo: f64, len: f64| {
            if size <= len {
                lo + (len - size) / 2.0
            } else {
                o.clamp(lo + len - size, lo)
            }
        };
        self.ox = axis(self.ox, img.0 * self.zoom, area.x, area.w);
        self.oy = axis(self.oy, img.1 * self.zoom, area.y, area.h);
    }

    /// 缩放到 `zoom`，保持 `anchor`（窗口坐标）下的图像点不动。
    pub fn zoom_about_in(&mut self, anchor: (f64, f64), zoom: f64, img: (f64, f64), area: Rect) {
        let (ix, iy) = self.to_image(anchor);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.ox = anchor.0 - ix * self.zoom;
        self.oy = anchor.1 - iy * self.zoom;
        self.clamp_in(img, area);
    }

    pub fn pan_in(&mut self, dx: f64, dy: f64, img: (f64, f64), area: Rect) {
        self.ox += dx;
        self.oy += dy;
        self.clamp_in(img, area);
    }

    /// 往 `side` 那边看一段：看着的地方挪过去，一段是 `area` 宽（上下是高）的 `fraction`。
    /// 没超出 `area` 的那条轴本来就居中，不动；挪到图的边上就停住。
    pub fn pan_toward_in(&mut self, side: Side, fraction: f64, img: (f64, f64), area: Rect) {
        // 看着的地方往左，画面就往右走：位移与方向相反
        let (dx, dy) = match side {
            Side::Left => (area.w * fraction, 0.0),
            Side::Right => (-area.w * fraction, 0.0),
            Side::Top => (0.0, area.h * fraction),
            Side::Bottom => (0.0, -area.h * fraction),
        };
        self.pan_in(dx, dy, img, area);
    }

    /// 一口气看到 `side` 那一边的边缘：图的那条边贴着 `area` 的同一条边。没超出 `area` 的轴不动。
    pub fn pan_to_edge_in(&mut self, side: Side, img: (f64, f64), area: Rect) {
        match side {
            Side::Left => self.ox = area.x,
            Side::Right => self.ox = area.x + area.w - img.0 * self.zoom,
            Side::Top => self.oy = area.y,
            Side::Bottom => self.oy = area.y + area.h - img.1 * self.zoom,
        }
        self.clamp_in(img, area);
    }

    // 下面是没有留边（画面占满整个窗口 `win`）时的写法，等于 `Rect::of(win)` 上的 `_in` 版本。

    /// 小于窗口的轴居中；大于窗口的轴不允许露出空白。
    #[cfg(test)]
    pub fn clamp(&mut self, img: (f64, f64), win: (f64, f64)) {
        self.clamp_in(img, Rect::of(win));
    }

    /// 缩放到 `zoom`，保持 `anchor`（窗口坐标）下的图像点不动。
    #[cfg(test)]
    pub fn zoom_about(&mut self, anchor: (f64, f64), zoom: f64, img: (f64, f64), win: (f64, f64)) {
        self.zoom_about_in(anchor, zoom, img, Rect::of(win));
    }

    #[cfg(test)]
    pub fn pan_toward(&mut self, side: Side, fraction: f64, img: (f64, f64), win: (f64, f64)) {
        self.pan_toward_in(side, fraction, img, Rect::of(win));
    }

    #[cfg(test)]
    pub fn pan_to_edge(&mut self, side: Side, img: (f64, f64), win: (f64, f64)) {
        self.pan_to_edge_in(side, img, Rect::of(win));
    }

    #[cfg(test)]
    pub fn middle(img: (f64, f64), win: (f64, f64), zoom: f64) -> View {
        View::middle_in(img, Rect::of(win), zoom)
    }

    #[cfg(test)]
    pub fn at_open(mode: OpenZoom, img: (f64, f64), win: (f64, f64), zoom: f64) -> View {
        View::at_open_in(mode, img, Rect::of(win), zoom)
    }
}

/// 平移时看向图的哪一边（键盘平移的四个方向）：`Left` 是看图的左边，画面随之往右走。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// “窗口随图像缩放”模式下，一次缩放后窗口的目标大小、位置与视图。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub size: (u32, u32),
    pub pos: (i32, i32),
    pub view: View,
}

/// 窗口里没有留边（画面占满整个窗口）时的 [`plan_window_in`]。
#[cfg(test)]
pub fn plan_window(
    img: (f64, f64),
    zoom: f64,
    anchor_img: (f64, f64),
    anchor_screen: (f64, f64),
    wa: Rect,
    min: (f64, f64),
) -> Plan {
    plan_window_in(img, zoom, anchor_img, anchor_screen, wa, min, Insets::NONE)
}

/// 窗口随图缩放：窗口是“缩放后的图加上 `insets` 留的边”，不小于 `min`，也不超出工作区 `wa`。
///
/// - `anchor_img`：缩放锚点对应的图像坐标；
/// - `anchor_screen`：锚点当前的屏幕坐标（缩放后它仍应停在原处）；
/// - `wa`：可用工作区（屏幕去掉任务栏）；
/// - `min`：窗口最小尺寸；
/// - `insets`：窗口里给工具栏、状态栏、参数面板留的边（编辑视图才有），图只在剩下的那一块里摆。
pub fn plan_window_in(
    img: (f64, f64),
    zoom: f64,
    anchor_img: (f64, f64),
    anchor_screen: (f64, f64),
    wa: Rect,
    min: (f64, f64),
    insets: Insets,
) -> Plan {
    let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let (sw, sh) = (img.0 * zoom, img.1 * zoom);
    let w = (sw + insets.horizontal()).round().max(min.0).min(wa.w);
    let h = (sh + insets.vertical()).round().max(min.1).min(wa.h);
    let area = insets.area((w, h));

    // 假定图像在画面可用的那一块里居中（放得下的轴）或贴着它的起点（放不下的轴），反推窗口左上角
    let place = |s: f64,
                 win: f64,
                 (lo_in, len): (f64, f64),
                 anchor_i: f64,
                 anchor_s: f64,
                 (lo, span): (f64, f64)| {
        let o = lo_in + if s <= len { (len - s) / 2.0 } else { 0.0 };
        let p = anchor_s - o - anchor_i * zoom;
        p.clamp(lo, (lo + span - win).max(lo))
    };
    let px = place(
        sw,
        w,
        (area.x, area.w),
        anchor_img.0,
        anchor_screen.0,
        (wa.x, wa.w),
    );
    let py = place(
        sh,
        h,
        (area.y, area.h),
        anchor_img.1,
        anchor_screen.1,
        (wa.y, wa.h),
    );

    let mut view = View {
        zoom,
        ox: anchor_screen.0 - px - anchor_img.0 * zoom,
        oy: anchor_screen.1 - py - anchor_img.1 * zoom,
    };
    view.clamp_in(img, area);
    Plan {
        size: (w as u32, h as u32),
        pos: (px.round() as i32, py.round() as i32),
        view,
    }
}

/// 大小为 `size` 的窗口放在工作区 `wa` 正中时的左上角；比工作区还大的窗口贴着工作区的左上角，
/// 不会把标题栏（左上角）挪到屏幕外面去。
pub fn centered_in(wa: Rect, size: (f64, f64)) -> (i32, i32) {
    let x = wa.x + ((wa.w - size.0) / 2.0).max(0.0);
    let y = wa.y + ((wa.h - size.1) / 2.0).max(0.0);
    (x.round() as i32, y.round() as i32)
}

#[cfg(test)]
mod tests;
