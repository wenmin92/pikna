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
mod tests {
    use super::*;

    const WA: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1040.0,
    };

    #[test]
    fn initial_zoom_is_100_when_fits() {
        assert_eq!(initial_zoom((800.0, 600.0), (1920.0, 1040.0)), 1.0);
    }

    #[test]
    fn initial_zoom_shrinks_when_too_big() {
        let z = initial_zoom((6000.0, 4000.0), (1920.0, 1040.0));
        assert!((z - 0.26).abs() < 1e-9, "z = {z}");
    }

    #[test]
    fn step_zoom_snaps_through_100() {
        assert_eq!(step_zoom(0.95, 1.0), 1.0);
        assert_eq!(step_zoom(1.05, -1.0), 1.0);
        assert!((step_zoom(1.0, 1.0) - 1.1).abs() < 1e-12);
        assert!((step_zoom(1.0, -1.0) - 1.0 / 1.1).abs() < 1e-12);
    }

    #[test]
    fn a_different_step_size_scales_each_notch_and_still_snaps_through_100() {
        for percent in [2.0, 10.0, 25.0, 50.0] {
            let factor = 1.0 + percent / 100.0;
            assert!((step_zoom_by(1.0, 1.0, factor) - factor).abs() < 1e-12);
            assert!((step_zoom_by(1.0, -1.0, factor) - 1.0 / factor).abs() < 1e-12);
            // 两格就是平方，缩回来是逆运算
            let up = step_zoom_by(1.0, 2.0, factor);
            assert!((up - factor * factor).abs() < 1e-12);
            assert!((step_zoom_by(up, -2.0, factor) - 1.0).abs() < 1e-12);
        }
        // 步子小：离 100% 一格之内就吸附过去
        assert_eq!(step_zoom_by(0.99, 1.0, 1.05), 1.0);
        assert_eq!(step_zoom_by(1.04, -1.0, 1.05), 1.0);
        // 不改步长时与默认的一样
        assert_eq!(step_zoom_by(0.5, 3.0, ZOOM_FACTOR), step_zoom(0.5, 3.0));
        // 步子再大也不越界
        assert_eq!(step_zoom_by(MAX_ZOOM, 1.0, 1.5), MAX_ZOOM);
        assert_eq!(step_zoom_by(MIN_ZOOM, -1.0, 1.5), MIN_ZOOM);
    }

    #[test]
    fn step_zoom_is_clamped() {
        assert_eq!(step_zoom(MAX_ZOOM, 5.0), MAX_ZOOM);
        assert_eq!(step_zoom(MIN_ZOOM, -5.0), MIN_ZOOM);
    }

    /// 与 `App::zoom_to` 一样：目标与当前相差不到 1e-9 就算没有变化。
    fn moves(from: f64, to: f64) -> bool {
        (to - from).abs() >= 1e-9
    }

    #[test]
    fn step_zoom_leaves_a_zoom_a_hair_off_100_percent() {
        // 放大几格再缩回来，浮点误差留下的就是这样的值（见下面的往返测试）
        for off in [2.2e-16, 6.7e-16, 1.6e-15, 1e-12] {
            let above = 1.0 + off;
            assert!(moves(above, step_zoom(above, -1.0)), "{above:?} 缩不动了");
            assert!((step_zoom(above, -1.0) - 1.0 / 1.1).abs() < 1e-12);
            assert!(moves(above, step_zoom(above, 1.0)));
            let below = 1.0 - off;
            assert!(moves(below, step_zoom(below, 1.0)), "{below:?} 放不动了");
            assert!((step_zoom(below, 1.0) - 1.1).abs() < 1e-12);
            assert!(moves(below, step_zoom(below, -1.0)));
        }
    }

    #[test]
    fn zooming_in_and_back_out_never_gets_stuck_at_100_percent() {
        // 先放大 n 格再缩小 n 格，回到 100% 附近之后每一格都得真的动
        // （1.1 的 35 次方约 28，还没碰到 32 倍的上限；碰到上限后放不动是应该的）
        for n in 1..=35 {
            let mut zoom = 1.0;
            for _ in 0..n {
                let next = step_zoom(zoom, 1.0);
                assert!(moves(zoom, next), "放大 {n} 格：{zoom:?} 放不动了");
                zoom = next;
            }
            for _ in 0..n {
                let next = step_zoom(zoom, -1.0);
                assert!(moves(zoom, next), "缩小 {n} 格：{zoom:?} 缩不动了");
                zoom = next;
            }
            // 回到了 100%（正好，或差一丁点）；再缩小一格、再放大一格都要动
            assert!((zoom - 1.0).abs() < 1e-9, "n = {n}: {zoom:?}");
            let smaller = step_zoom(zoom, -1.0);
            assert!(moves(zoom, smaller), "n = {n}: 在 {zoom:?} 缩小不动");
            assert!(smaller < 1.0);
            let bigger = step_zoom(zoom, 1.0);
            assert!(moves(zoom, bigger), "n = {n}: 在 {zoom:?} 放大不动");
            assert!(bigger > 1.0);
        }
    }

    #[test]
    fn zooming_out_from_a_fitted_view_through_100_percent_and_back_keeps_moving() {
        // 从“适应窗口”的各种缩放起步，放大穿过 100%，再一路缩回去
        for start in [0.02, 0.1, 0.2, 0.26, 0.5, 0.9] {
            let mut zoom = start;
            for _ in 0..40 {
                let next = step_zoom(zoom, 1.0);
                assert!(next >= zoom);
                zoom = next;
            }
            let mut steps = 0;
            while zoom > start * 1.0001 && steps < 200 {
                let next = step_zoom(zoom, -1.0);
                assert!(moves(zoom, next), "起点 {start}：在 {zoom:?} 缩不动了");
                zoom = next;
                steps += 1;
            }
            assert!(steps < 200, "起点 {start}：一直缩不回去");
        }
    }

    #[test]
    fn small_wheel_steps_cross_100_percent_without_sticking() {
        // 触摸板的小幅滚动：每次零点几格
        let mut zoom = 0.7;
        for _ in 0..200 {
            let next = step_zoom(zoom, 0.13);
            assert!(next >= zoom);
            zoom = next;
        }
        let mut guard = 0;
        while zoom > 0.7001 && guard < 500 {
            let next = step_zoom(zoom, -0.13);
            assert!(moves(zoom, next), "在 {zoom:?} 缩不动了");
            zoom = next;
            guard += 1;
        }
        assert!(guard < 500);
    }

    #[test]
    fn snap_to_actual_only_touches_values_within_the_epsilon() {
        assert_eq!(snap_to_actual(1.0000000000000007), 1.0);
        assert_eq!(snap_to_actual(0.9999999999999996), 1.0);
        assert_eq!(snap_to_actual(1.0000001), 1.0000001);
        assert_eq!(snap_to_actual(0.5), 0.5);
    }

    #[test]
    fn clamp_centers_small_image_and_blocks_gaps() {
        let mut v = View {
            zoom: 1.0,
            ox: 50.0,
            oy: -40.0,
        };
        v.clamp((100.0, 100.0), (300.0, 200.0));
        assert_eq!((v.ox, v.oy), (100.0, 50.0));
        let mut v = View {
            zoom: 1.0,
            ox: 50.0,
            oy: -5000.0,
        };
        v.clamp((1000.0, 1000.0), (300.0, 200.0));
        assert_eq!((v.ox, v.oy), (0.0, -800.0));
    }

    #[test]
    fn zoom_about_keeps_anchor_point() {
        let img = (4000.0, 3000.0);
        let win = (800.0, 600.0);
        let mut v = View::centered(img, win, 0.2);
        let anchor = (300.0, 200.0);
        let before = v.to_image(anchor);
        v.zoom_about(anchor, 1.0, img, win);
        let after = v.to_image(anchor);
        assert!((before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6);
    }

    #[test]
    fn plan_grows_window_around_anchor() {
        // 800x600 图像当前 50% 显示在 (400,300) 的窗口，窗口左上角在屏幕 (500,300)
        let img = (800.0, 600.0);
        let anchor_win = (200.0, 150.0); // 窗口中心
        let anchor_img = (400.0, 300.0);
        let anchor_screen = (500.0 + anchor_win.0, 300.0 + anchor_win.1);
        let p = plan_window(img, 1.0, anchor_img, anchor_screen, WA, (160.0, 120.0));
        assert_eq!(p.size, (800, 600));
        // 窗口应以锚点为中心扩大：新左上角 = 锚点屏幕坐标 - 锚点图像坐标*zoom
        assert_eq!(p.pos, (700 - 400, 450 - 300));
        assert_eq!((p.view.ox, p.view.oy), (0.0, 0.0));
    }

    #[test]
    fn plan_limited_by_work_area_keeps_anchor() {
        let img = (6000.0, 4000.0);
        let anchor_img = (3000.0, 2000.0);
        let anchor_screen = (960.0, 520.0);
        let p = plan_window(img, 1.0, anchor_img, anchor_screen, WA, (160.0, 120.0));
        assert_eq!(p.size, (1920, 1040));
        assert_eq!(p.pos, (0, 0));
        // 锚点仍落在原屏幕位置
        let a_win = (
            anchor_screen.0 - p.pos.0 as f64,
            anchor_screen.1 - p.pos.1 as f64,
        );
        let got = p.view.to_image(a_win);
        assert!(
            (got.0 - anchor_img.0).abs() < 1.0 && (got.1 - anchor_img.1).abs() < 1.0,
            "{got:?}"
        );
    }

    #[test]
    fn plan_small_image_is_centered_in_min_window() {
        let p = plan_window(
            (32.0, 32.0),
            1.0,
            (16.0, 16.0),
            (500.0, 500.0),
            WA,
            (160.0, 120.0),
        );
        assert_eq!(p.size, (160, 120));
        assert_eq!((p.view.ox, p.view.oy), (64.0, 44.0));
    }

    #[test]
    fn plan_window_stays_inside_work_area() {
        let p = plan_window(
            (800.0, 600.0),
            1.0,
            (0.0, 0.0),
            (1900.0, 1000.0),
            WA,
            (160.0, 120.0),
        );
        assert!(p.pos.0 as f64 + p.size.0 as f64 <= WA.w + 0.5);
        assert!(p.pos.1 as f64 + p.size.1 as f64 <= WA.h + 0.5);
    }

    #[test]
    fn a_window_is_centred_in_the_work_area() {
        // 1920×1040 的工作区里放 800×600：左右各留 560，上下各留 220
        assert_eq!(centered_in(WA, (800.0, 600.0)), (560, 220));
        // 奇数的余量四舍五入，不会差出一个像素以上
        assert_eq!(centered_in(WA, (801.0, 601.0)), (560, 220));
        // 工作区不从原点开始（任务栏在上边或左边、或副屏在主屏右边）：位置要带上它的偏移
        let second = Rect {
            x: 1920.0,
            y: 40.0,
            w: 1280.0,
            h: 680.0,
        };
        assert_eq!(centered_in(second, (800.0, 600.0)), (2160, 80));
    }

    #[test]
    fn the_open_zoom_mode_decides_the_first_zoom_of_a_new_picture() {
        let area = (1920.0, 1040.0);
        let small = (800.0, 600.0);
        let big = (6000.0, 4000.0);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // auto：放得下 100%，放不下缩到刚好
        assert_eq!(opening_zoom(OpenZoom::Auto, small, area, None), 1.0);
        assert!(near(opening_zoom(OpenZoom::Auto, big, area, None), 0.26));
        // actual：总是 100%，大图也不缩
        assert_eq!(opening_zoom(OpenZoom::Actual, small, area, None), 1.0);
        assert_eq!(opening_zoom(OpenZoom::Actual, big, area, None), 1.0);
        // fit：小图放大、大图缩小，都刚好占满
        assert!(near(
            opening_zoom(OpenZoom::Fit, small, area, None),
            1040.0 / 600.0
        ));
        assert!(near(opening_zoom(OpenZoom::Fit, big, area, None), 0.26));
        // fit-width / fit-height：只看一条轴，另一条轴放不下也不管
        let tall = (1000.0, 8000.0);
        assert!(near(
            opening_zoom(OpenZoom::FitWidth, tall, area, None),
            1.92
        ));
        assert!(near(
            opening_zoom(OpenZoom::FitHeight, tall, area, None),
            1040.0 / 8000.0
        ));
        assert!(near(
            opening_zoom(OpenZoom::FitWidth, small, area, None),
            2.4
        ));
        // fill：盖满，两条轴里要放得更大的那条说了算
        assert!(near(opening_zoom(OpenZoom::Fill, small, area, None), 2.4));
        assert!(near(opening_zoom(OpenZoom::Fill, tall, area, None), 1.92));
        assert!(near(opening_zoom(OpenZoom::Fill, big, area, None), 0.32));
        // keep：有上一张手动调出来的就沿用（压在合法范围里），没有就像 auto
        assert_eq!(opening_zoom(OpenZoom::Keep, big, area, Some(2.5)), 2.5);
        assert_eq!(
            opening_zoom(OpenZoom::Keep, big, area, Some(500.0)),
            MAX_ZOOM
        );
        assert_eq!(opening_zoom(OpenZoom::Keep, small, area, None), 1.0);
        assert!(near(opening_zoom(OpenZoom::Keep, big, area, None), 0.26));
        // 其余的方式不看上一张
        for mode in OpenZoom::ALL {
            if mode == OpenZoom::Keep {
                continue;
            }
            assert_eq!(
                opening_zoom(mode, small, area, Some(7.0)),
                opening_zoom(mode, small, area, None),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn the_window_fitting_zooms_are_clamped_and_fill_never_leaves_a_gap() {
        let area = (1920.0, 1040.0);
        // 极端的长图、细条：缩放压在合法范围里
        assert_eq!(fit_width_zoom((10.0, 100_000.0), area), MAX_ZOOM);
        assert_eq!(fit_height_zoom((100_000.0, 10.0), area), MAX_ZOOM);
        assert_eq!(fit_width_zoom((400_000.0, 10.0), area), MIN_ZOOM);
        assert_eq!(fit_height_zoom((10.0, 400_000.0), area), MIN_ZOOM);
        // 填满：不比适应小，而且宽高至少有一条刚好占满、另一条不短于窗口
        for img in [
            (800.0, 600.0),
            (6000.0, 4000.0),
            (1000.0, 8000.0),
            (8000.0, 1000.0),
            (1920.0, 1040.0),
        ] {
            let z = fill_zoom(img, area);
            assert!(z >= fit_zoom(img, area) - 1e-12, "{img:?}");
            assert!(
                img.0 * z >= area.0 - 1e-6 && img.1 * z >= area.1 - 1e-6,
                "{img:?}"
            );
            assert!(
                (img.0 * z - area.0).abs() < 1e-6 || (img.1 * z - area.1).abs() < 1e-6,
                "{img:?}：该有一条轴刚好占满"
            );
        }
        // 图的比例和窗口一样：三种适应、填满是同一个缩放
        let same = (960.0, 520.0);
        let z = fit_zoom(same, area);
        for other in [
            fit_width_zoom(same, area),
            fit_height_zoom(same, area),
            fill_zoom(same, area),
        ] {
            assert!((other - z).abs() < 1e-12);
        }
    }

    #[test]
    fn the_fit_anchor_keeps_the_start_of_an_overflowing_axis_and_the_centre_of_the_rest() {
        let area = (1920.0, 1040.0);
        let center = (960.0, 520.0);
        // 长图适应宽度：横向刚好占满（取中心），纵向放不下（取上边）
        let tall = (1000.0, 8000.0);
        let z = fit_width_zoom(tall, area);
        assert_eq!(
            fit_anchor(OpenZoom::FitWidth, tall, z, area, center),
            (960.0, 0.0)
        );
        // 宽图适应高度：横向放不下（取左边），纵向刚好占满（取中心）
        let wide = (8000.0, 1000.0);
        let z = fit_height_zoom(wide, area);
        assert_eq!(
            fit_anchor(OpenZoom::FitHeight, wide, z, area, center),
            (0.0, 520.0)
        );
        // 缩完两条轴都放得下（小图、或者适应的是放大了也放得下的那条轴）：都取中心
        let small = (800.0, 300.0);
        let z = fit_width_zoom(small, area);
        assert_eq!(
            fit_anchor(OpenZoom::FitWidth, small, z, area, center),
            center
        );
        let z = fit_height_zoom(tall, area);
        assert_eq!(
            fit_anchor(OpenZoom::FitHeight, tall, z, area, center),
            center
        );
        // 填满等不是读长图用的方式：一律取中心
        for mode in [
            OpenZoom::Fill,
            OpenZoom::Fit,
            OpenZoom::Actual,
            OpenZoom::Auto,
            OpenZoom::Keep,
        ] {
            assert_eq!(
                fit_anchor(mode, tall, 1.0, area, center),
                center,
                "{mode:?}"
            );
        }
        // 差不到半个像素算刚好放下，超过了才算放不下
        let just = (1000.0, 1040.3);
        assert_eq!(
            fit_anchor(OpenZoom::FitWidth, just, 1.0, area, center),
            center
        );
        let over = (1000.0, 1041.0);
        assert_eq!(
            fit_anchor(OpenZoom::FitWidth, over, 1.0, area, center),
            (960.0, 0.0)
        );
    }

    #[test]
    fn at_open_reads_a_long_picture_from_its_start_and_centres_the_rest() {
        let win = (400.0, 300.0);
        // 800×1200 的长图适应宽度：宽 400 刚好，高 600 放不下，从上边看起（oy = 0）
        let z = fit_width_zoom((800.0, 1200.0), win);
        let v = View::at_open(OpenZoom::FitWidth, (800.0, 1200.0), win, z);
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
        // 宽图适应高度：从左边看起
        let z = fit_height_zoom((1600.0, 600.0), win);
        let v = View::at_open(OpenZoom::FitHeight, (1600.0, 600.0), win, z);
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
        // 填满与 100%：露出正中间的一块
        let z = fill_zoom((800.0, 1200.0), win);
        let v = View::at_open(OpenZoom::Fill, (800.0, 1200.0), win, z);
        assert_eq!(v.ox, 0.0);
        assert_eq!(v.oy, (300.0 - 1200.0 * z) / 2.0);
        let v = View::at_open(OpenZoom::Actual, (800.0, 600.0), win, 1.0);
        assert_eq!((v.ox, v.oy), (-200.0, -150.0));
        // 小得放得下的轴，哪种方式都居中
        let v = View::at_open(OpenZoom::FitWidth, (200.0, 50.0), win, 1.0);
        assert_eq!((v.ox, v.oy), (100.0, 125.0));
        // 只有适应宽度、适应高度从头看起
        for mode in OpenZoom::ALL {
            let expected = matches!(mode, OpenZoom::FitWidth | OpenZoom::FitHeight);
            assert_eq!(mode.reads_from_start(), expected, "{mode:?}");
        }
    }

    #[test]
    fn the_zoom_presets_are_ascending_include_100_and_stay_in_range() {
        assert!(ZOOM_PRESETS.windows(2).all(|w| w[0] < w[1]));
        assert!(ZOOM_PRESETS.contains(&1.0));
        assert!(ZOOM_PRESETS
            .iter()
            .all(|z| (MIN_ZOOM..=MAX_ZOOM).contains(z)));
    }

    #[test]
    fn the_open_zoom_mode_is_a_lowercase_word_and_is_read_back_loosely() {
        for mode in OpenZoom::ALL {
            assert_eq!(OpenZoom::from_key(mode.key()), Some(mode));
        }
        assert_eq!(OpenZoom::from_key("  Keep "), Some(OpenZoom::Keep));
        assert_eq!(OpenZoom::from_key("FIT"), Some(OpenZoom::Fit));
        assert_eq!(OpenZoom::from_key("100%"), None);
        assert_eq!(OpenZoom::from_key(""), None);
        assert_eq!(OpenZoom::default(), OpenZoom::Auto);
    }

    #[test]
    fn middle_centres_an_oversize_axis_where_centered_sticks_to_the_corner() {
        let win = (400.0, 300.0);
        // 800×600 放 100%，两条轴都比窗口大：centered 贴左上角，middle 露出正中间那块
        let v = View::centered((800.0, 600.0), win, 1.0);
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
        let v = View::middle((800.0, 600.0), win, 1.0);
        assert_eq!((v.ox, v.oy), (-200.0, -150.0));
        // 小于窗口的轴两种做法一样：居中
        assert_eq!(
            View::centered((100.0, 50.0), win, 1.0),
            View::middle((100.0, 50.0), win, 1.0)
        );
        // 一条轴大、一条轴小
        let v = View::middle((800.0, 100.0), win, 1.0);
        assert_eq!((v.ox, v.oy), (-200.0, 100.0));
    }

    #[test]
    fn a_window_as_big_as_the_work_area_sits_on_its_corner() {
        assert_eq!(centered_in(WA, (1920.0, 1040.0)), (0, 0));
        // 比工作区还大：贴着左上角，标题栏不会被挪到屏幕外
        assert_eq!(centered_in(WA, (2400.0, 1300.0)), (0, 0));
        let second = Rect {
            x: -1280.0,
            y: 0.0,
            w: 1280.0,
            h: 720.0,
        };
        assert_eq!(centered_in(second, (1600.0, 900.0)), (-1280, 0));
    }

    #[test]
    fn a_pinch_scales_by_the_fraction_and_ignores_nonsense() {
        assert_eq!(pinch_zoom(1.0, 0.25), Some(1.25));
        assert_eq!(pinch_zoom(2.0, -0.5), Some(1.0));
        // 没有变化、不是数：算没动
        assert_eq!(pinch_zoom(1.0, 0.0), None);
        assert_eq!(pinch_zoom(1.0, f64::NAN), None);
        assert_eq!(pinch_zoom(1.0, f64::INFINITY), None);
        // 一下最多放大一倍、缩到一半（缩得干净了的 -1 也只缩到一半）
        assert_eq!(pinch_zoom(1.0, 10.0), Some(2.0));
        assert_eq!(pinch_zoom(1.0, -1.0), Some(0.5));
        assert_eq!(pinch_zoom(1.0, -10.0), Some(0.5));
        // 不越出缩放范围
        assert_eq!(pinch_zoom(MAX_ZOOM, 0.5), Some(MAX_ZOOM));
        assert_eq!(pinch_zoom(MIN_ZOOM, -0.5), Some(MIN_ZOOM));
    }

    #[test]
    fn panning_toward_a_side_looks_that_way_and_stops_at_the_edge() {
        let win = (400.0, 300.0);
        let img = (1000.0, 900.0);
        // 先看正中间那块
        let mid = View::middle(img, win, 1.0);
        assert_eq!((mid.ox, mid.oy), (-300.0, -300.0));
        // 看左边：画面往右走，露出图左边的部分
        let mut v = mid;
        v.pan_toward(Side::Left, 0.125, img, win);
        assert_eq!((v.ox, v.oy), (-250.0, -300.0));
        // 看右边、上边、下边同理
        let mut v = mid;
        v.pan_toward(Side::Right, 0.125, img, win);
        assert_eq!((v.ox, v.oy), (-350.0, -300.0));
        let mut v = mid;
        v.pan_toward(Side::Top, 0.125, img, win);
        assert_eq!((v.ox, v.oy), (-300.0, -262.5));
        let mut v = mid;
        v.pan_toward(Side::Bottom, 0.125, img, win);
        assert_eq!((v.ox, v.oy), (-300.0, -337.5));
        // 一路看下去，停在图的边上，不会露出空白
        let mut v = mid;
        for _ in 0..100 {
            v.pan_toward(Side::Bottom, 0.125, img, win);
            v.pan_toward(Side::Right, 0.125, img, win);
        }
        assert_eq!((v.ox, v.oy), (win.0 - img.0, win.1 - img.1));
        for _ in 0..100 {
            v.pan_toward(Side::Top, 0.125, img, win);
            v.pan_toward(Side::Left, 0.125, img, win);
        }
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
    }

    #[test]
    fn panning_leaves_an_axis_that_fits_the_window_where_it_is() {
        let win = (400.0, 300.0);
        // 宽放得下（居中），高放不下
        let img = (200.0, 900.0);
        let mid = View::middle(img, win, 1.0);
        assert_eq!(mid.ox, 100.0);
        for side in [Side::Left, Side::Right] {
            let mut v = mid;
            v.pan_toward(side, 0.5, img, win);
            assert_eq!(v, mid, "{side:?}：放得下的轴不动");
            v.pan_to_edge(side, img, win);
            assert_eq!(v, mid, "{side:?}：放得下的轴不动");
        }
        // 另一条轴照常动
        let mut v = mid;
        v.pan_toward(Side::Bottom, 0.5, img, win);
        assert_eq!((v.ox, v.oy), (100.0, mid.oy - 150.0));
        // 整张图都放得下：什么方向都不动
        let small = (100.0, 50.0);
        let still = View::middle(small, win, 1.0);
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let mut v = still;
            v.pan_toward(side, 0.3, small, win);
            assert_eq!(v, still, "{side:?}");
            v.pan_to_edge(side, small, win);
            assert_eq!(v, still, "{side:?}");
        }
    }

    #[test]
    fn panning_to_an_edge_puts_that_edge_of_the_picture_on_the_window_edge() {
        let win = (400.0, 300.0);
        let img = (1000.0, 900.0);
        let zoom = 2.0;
        // 放大到 200%：图在窗口里是 2000×1800
        let mid = View::middle(img, win, zoom);
        let mut v = mid;
        v.pan_to_edge(Side::Left, img, win);
        assert_eq!((v.ox, v.oy), (0.0, mid.oy));
        v.pan_to_edge(Side::Top, img, win);
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
        v.pan_to_edge(Side::Right, img, win);
        assert_eq!((v.ox, v.oy), (win.0 - 2000.0, 0.0));
        v.pan_to_edge(Side::Bottom, img, win);
        assert_eq!((v.ox, v.oy), (win.0 - 2000.0, win.1 - 1800.0));
        // 缩放没被动过
        assert_eq!(v.zoom, zoom);
        // 已经在那一边了，再来一次没有变化
        let before = v;
        v.pan_to_edge(Side::Bottom, img, win);
        assert_eq!(v, before);
    }

    /// 编辑视图的留边：上面一条工具栏、下面一条状态栏、右边一列参数面板。
    const EDIT_INSETS: Insets = Insets {
        left: 0.0,
        top: 36.0,
        right: 364.0,
        bottom: 27.0,
    };

    #[test]
    fn insets_leave_the_rest_of_the_window_to_the_picture() {
        let area = EDIT_INSETS.area((1000.0, 700.0));
        assert_eq!(
            area,
            Rect {
                x: 0.0,
                y: 36.0,
                w: 636.0,
                h: 637.0
            }
        );
        assert_eq!(area.center(), (318.0, 354.5));
        assert!(area.contains((0.0, 36.0)) && area.contains((635.0, 672.0)));
        assert!(!area.contains((636.0, 100.0)) && !area.contains((10.0, 35.0)));
        assert!(!area.contains((10.0, 673.0)));
        // 没留边：整个窗口
        assert_eq!(Insets::NONE.area((300.0, 200.0)), Rect::of((300.0, 200.0)));
        // 窗口小得盖不住这些边：画面那一块没有了，但不会是负数
        let squeezed = EDIT_INSETS.area((100.0, 40.0));
        assert_eq!((squeezed.w, squeezed.h), (0.0, 0.0));
    }

    #[test]
    fn a_picture_is_centered_and_clamped_inside_the_area_not_the_window() {
        let area = EDIT_INSETS.area((1000.0, 700.0));
        // 小图：在那一块里居中（不是在整个窗口里）
        let small = View::centered_in((100.0, 100.0), area, 1.0);
        assert_eq!((small.ox, small.oy), (268.0, 36.0 + (637.0 - 100.0) / 2.0));
        // 大图：贴着那一块的左上角，往哪边拖都不能让那一块露出空白
        let img = (2000.0, 1500.0);
        let mut v = View::centered_in(img, area, 1.0);
        assert_eq!((v.ox, v.oy), (0.0, 36.0));
        v.pan_in(500.0, 500.0, img, area);
        assert_eq!((v.ox, v.oy), (0.0, 36.0));
        v.pan_in(-5000.0, -5000.0, img, area);
        assert_eq!((v.ox, v.oy), (636.0 - 2000.0, 36.0 + 637.0 - 1500.0));
        // 缩放以光标处为不动点：缩小一半之后还是比那一块大，光标下的还是原来那一点
        let mut v = View::middle_in(img, area, 1.0);
        let anchor = (300.0, 300.0);
        let before = v.to_image(anchor);
        v.zoom_about_in(anchor, 0.5, img, area);
        let after = v.to_image(anchor);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
        // 缩得比那一块还小：居中，不再认光标
        v.zoom_about_in(anchor, 0.25, img, area);
        assert_eq!(v.ox, (636.0 - 500.0) / 2.0);
        assert_eq!(v.oy, 36.0 + (637.0 - 375.0) / 2.0);
    }

    #[test]
    fn the_open_view_uses_the_area_too() {
        let area = EDIT_INSETS.area((1000.0, 700.0));
        let img = (3000.0, 400.0);
        // 适应宽度：从开头（那一块的上边）看起
        let zoom = fit_width_zoom(img, (area.w, area.h));
        let v = View::at_open_in(OpenZoom::FitWidth, img, area, zoom);
        assert!(v.ox.abs() < 1e-9, "ox = {}", v.ox);
        assert!((v.oy - (36.0 + (637.0 - 400.0 * zoom) / 2.0)).abs() < 1e-9);
        // 别的方式：中间的一块对着那一块的中心
        let v = View::at_open_in(OpenZoom::Actual, img, area, 1.0);
        assert_eq!(v.ox, (636.0 - 3000.0) / 2.0);
        assert_eq!(v.oy, 36.0 + (637.0 - 400.0) / 2.0);
    }

    #[test]
    fn keyboard_panning_moves_by_the_area_not_the_window() {
        let area = EDIT_INSETS.area((1000.0, 700.0));
        let img = (3000.0, 3000.0);
        let mut v = View::middle_in(img, area, 1.0);
        let at = v;
        v.pan_toward_in(Side::Right, 0.25, img, area);
        assert_eq!((v.ox - at.ox, v.oy - at.oy), (-636.0 * 0.25, 0.0));
        v.pan_toward_in(Side::Top, 0.5, img, area);
        assert_eq!(v.oy - at.oy, 637.0 * 0.5);
        // 一口气到边：图的边贴着那一块的边（不是窗口的边）
        v.pan_to_edge_in(Side::Left, img, area);
        v.pan_to_edge_in(Side::Top, img, area);
        assert_eq!((v.ox, v.oy), (0.0, 36.0));
        v.pan_to_edge_in(Side::Right, img, area);
        v.pan_to_edge_in(Side::Bottom, img, area);
        assert_eq!((v.ox, v.oy), (636.0 - 3000.0, 36.0 + 637.0 - 3000.0));
    }

    #[test]
    fn the_window_grows_by_the_insets_and_the_picture_stays_where_it_was() {
        // 800×600 的图 100% 显示在窗口里，窗口左上角在屏幕 (500, 300)，锚点是图的中心
        let img = (800.0, 600.0);
        let anchor_img = (400.0, 300.0);
        let anchor_screen = (500.0 + 400.0, 300.0 + 300.0);
        let min = (160.0, 120.0);
        let p = plan_window_in(img, 1.0, anchor_img, anchor_screen, WA, min, EDIT_INSETS);
        // 窗口 = 图 + 留的边
        assert_eq!(p.size, (800 + 364, 600 + 36 + 27));
        // 图在屏幕上没动：左边还在 500；上边还在 300（窗口往上长出了工具栏那么高）
        assert_eq!(p.pos, (500, 300 - 36));
        assert_eq!((p.view.ox, p.view.oy), (0.0, 36.0));
        let on_screen = (p.pos.0 as f64 + p.view.ox, p.pos.1 as f64 + p.view.oy);
        assert_eq!(on_screen, (500.0, 300.0));
        // 留边收掉：窗口缩回，图还是在原处
        let back = plan_window_in(img, 1.0, anchor_img, anchor_screen, WA, min, Insets::NONE);
        assert_eq!((back.size, back.pos), ((800, 600), (500, 300)));
    }

    #[test]
    fn a_window_that_would_leave_the_work_area_is_kept_inside_it() {
        let img = (800.0, 600.0);
        let min = (160.0, 120.0);
        // 贴着右下角的小窗：加了留边之后整个窗口往左上挪回工作区里
        let anchor_screen = (1900.0, 1000.0);
        let p = plan_window_in(
            img,
            1.0,
            (400.0, 300.0),
            anchor_screen,
            WA,
            min,
            EDIT_INSETS,
        );
        assert_eq!(p.size, (1164, 663));
        assert_eq!(p.pos, (1920 - 1164, 1040 - 663));
        // 图比工作区还大：窗口就是工作区，图只露出留边之外的一块
        let big = plan_window_in(
            (6000.0, 4000.0),
            1.0,
            (3000.0, 2000.0),
            (960.0, 520.0),
            WA,
            min,
            EDIT_INSETS,
        );
        assert_eq!(big.size, (1920, 1040));
        let area = EDIT_INSETS.area((1920.0, 1040.0));
        let (ox, oy) = (big.view.ox, big.view.oy);
        assert!(ox <= area.x && ox + 6000.0 >= area.x + area.w, "ox = {ox}");
        assert!(oy <= area.y && oy + 4000.0 >= area.y + area.h, "oy = {oy}");
    }

    #[test]
    fn a_small_picture_is_centered_in_the_area_of_a_window_held_up_by_the_minimum() {
        // 最小尺寸大于“图 + 留边”：窗口按最小的来，图在可用的那一块里居中
        let img = (100.0, 80.0);
        let min = (560.0, 300.0);
        let p = plan_window_in(img, 1.0, (50.0, 40.0), (700.0, 500.0), WA, min, EDIT_INSETS);
        assert_eq!(p.size, (560, 300));
        let area = EDIT_INSETS.area((560.0, 300.0));
        assert_eq!(p.view.ox, area.x + (area.w - 100.0) / 2.0);
        assert_eq!(p.view.oy, area.y + (area.h - 80.0) / 2.0);
    }
}
