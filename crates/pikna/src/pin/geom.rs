//! 贴图窗口的大小与位置怎么算。纯算术，不碰窗口系统，好单独测试。
//!
//! 贴图窗口的客户区就是那张图本身：窗口大小是“原图大小 × 倍率”（四舍五入到整像素），没有边框与留白。

use crate::view::{Rect, MAX_ZOOM, MIN_ZOOM};

/// 窗口短边至少这么多像素（原图自己更小就不再缩）：再小就是一个抓不住的点。
const MIN_SIDE: f64 = 24.0;
/// 窗口一边最长这么多像素。
const MAX_SIDE: f64 = 16_384.0;
/// 窗口面积上限（像素）：比几块 4K 屏拼起来还大，再大只会白占内存。
const MAX_AREA: f64 = 48_000_000.0;
/// 自己挑倍率时，图在宽与高上各占工作区的最多这么大一份。
const SCREEN_SHARE: f64 = 0.9;
/// 同时贴好几张、没指定位置时，每一张比前一张错开多少像素。
const CASCADE: i32 = 32;
/// 错开几张之后回到起点。
const CASCADE_TURNS: usize = 8;

/// 缩略图的长边（像素）：能认出是哪一张，又不占地方。
pub const THUMBNAIL_SIDE: f64 = 160.0;

/// 不透明度的下限：再淡就找不到了。
pub const MIN_OPACITY: u8 = 10;
/// 调不透明度的一格（百分点）。
pub const OPACITY_STEP: u8 = 5;

/// 一张图能用的倍率范围 `(最小, 最大)`：窗口的短边不低于 [`MIN_SIDE`]（图本身更小就不缩得比它还小），
/// 长边与面积都不超上限。
pub fn zoom_limits(natural: (usize, usize)) -> (f64, f64) {
    let (w, h) = (natural.0.max(1) as f64, natural.1.max(1) as f64);
    let short = w.min(h);
    let hi = (MAX_SIDE / w.max(h))
        .min((MAX_AREA / (w * h)).sqrt())
        .min(MAX_ZOOM);
    let lo = (MIN_SIDE.min(short) / short).max(MIN_ZOOM);
    (lo.min(hi), hi)
}

/// 把 `zoom` 压进 [`zoom_limits`]；不是数的倍率当作 100%。
pub fn clamp_zoom(natural: (usize, usize), zoom: f64) -> f64 {
    let (lo, hi) = zoom_limits(natural);
    if zoom.is_nan() {
        1.0f64.clamp(lo, hi)
    } else {
        zoom.clamp(lo, hi)
    }
}

/// 倍率为 `zoom` 时的窗口大小（像素）。
pub fn window_size(natural: (usize, usize), zoom: f64) -> (u32, u32) {
    let side = |n: usize| (n as f64 * zoom).round().clamp(1.0, MAX_SIDE) as u32;
    (side(natural.0), side(natural.1))
}

/// 缩成缩略图的倍率：长边缩到 [`THUMBNAIL_SIDE`]。现在的倍率已经更小就不变（缩略图只会更小，不把小图放大）；
/// 细长的图受窗口短边下限的限制，缩不到那么小，也照 [`clamp_zoom`] 的范围来。
pub fn thumbnail_zoom(natural: (usize, usize), zoom: f64) -> f64 {
    let long = natural.0.max(natural.1).max(1) as f64;
    clamp_zoom(natural, zoom.min(THUMBNAIL_SIDE / long))
}

/// 刚好放进 `area` 的最大倍率（宽与高各占 [`SCREEN_SHARE`]）。
pub fn fit_zoom(natural: (usize, usize), area: Rect) -> f64 {
    let (w, h) = (natural.0.max(1) as f64, natural.1.max(1) as f64);
    (area.w * SCREEN_SHARE / w).min(area.h * SCREEN_SHARE / h)
}

/// 一张图刚贴出来的倍率：指定了就照指定的（只受范围限制）；没指定就原大小，工作区放不下就缩到放得下。
pub fn first_zoom(natural: (usize, usize), wanted: Option<f64>, area: Rect) -> f64 {
    let zoom = match wanted {
        Some(z) if z.is_finite() && z > 0.0 => z,
        _ => 1.0f64.min(fit_zoom(natural, area)),
    };
    clamp_zoom(natural, zoom)
}

/// 窗口从 `old` 大小变到 `new` 大小之后，让 `anchor`（窗口内的点，物理像素）下的那个画面点不动，
/// 窗口左上角该移到哪里。
pub fn anchored(
    pos: (i32, i32),
    old: (u32, u32),
    new: (u32, u32),
    anchor: (f64, f64),
) -> (i32, i32) {
    let axis = |p: i32, old: u32, new: u32, a: f64| {
        let share = if old == 0 { 0.5 } else { a / f64::from(old) };
        (f64::from(p) + a - share * f64::from(new)).round() as i32
    };
    (
        axis(pos.0, old.0, new.0, anchor.0),
        axis(pos.1, old.1, new.1, anchor.1),
    )
}

/// 大小为 `size` 的窗口放在 `area` 正中间时的左上角（放不下就贴着左上角）。
pub fn centered(area: Rect, size: (u32, u32)) -> (i32, i32) {
    let axis = |lo: f64, span: f64, len: u32| {
        (lo + ((span - f64::from(len)) / 2.0).max(0.0)).round() as i32
    };
    (axis(area.x, area.w, size.0), axis(area.y, area.h, size.1))
}

/// 第 `index` 张（从 0 数起）没指定位置的贴图：在第一张的位置上依次错开，免得叠成一摞看不出有几张。
pub fn cascaded(first: (i32, i32), index: usize) -> (i32, i32) {
    let turn = (index % CASCADE_TURNS) as i32 * CASCADE;
    (first.0.saturating_add(turn), first.1.saturating_add(turn))
}

/// 窗口整个落在 `area` 里的最近位置；窗口比 `area` 还大就贴着它的左上角。
pub fn keep_inside(pos: (i32, i32), size: (u32, u32), area: Rect) -> (i32, i32) {
    let axis = |p: i32, lo: f64, span: f64, len: u32| {
        let hi = lo + span - f64::from(len);
        if hi <= lo {
            lo.round() as i32
        } else {
            f64::from(p).clamp(lo, hi).round() as i32
        }
    };
    (
        axis(pos.0, area.x, area.w, size.0),
        axis(pos.1, area.y, area.h, size.1),
    )
}

/// 不透明度加减 `steps` 格，压在 [`MIN_OPACITY`]～100。
pub fn step_opacity(opacity: u8, steps: i32) -> u8 {
    let moved = i32::from(opacity).saturating_add(steps.saturating_mul(i32::from(OPACITY_STEP)));
    moved.clamp(i32::from(MIN_OPACITY), 100) as u8
}

/// 看图窗口里的图贴出来之后该摆的样子。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub zoom: f64,
    pub at: (i32, i32),
}

/// 把图贴在“它在看图窗口里显示的地方”：同样的位置、同样的大小；
/// 显示得比工作区还大（放大着看的时候）就缩到放得下，仍以原来的中心为准，再挪回工作区里。
///
/// `shown_zoom` 是显示的倍率，`shown_at` 是图的左上角现在在屏幕上的位置（物理像素）。
pub fn place_over(
    natural: (usize, usize),
    shown_zoom: f64,
    shown_at: (f64, f64),
    area: Rect,
) -> Placed {
    let zoom = clamp_zoom(natural, shown_zoom.min(fit_zoom(natural, area)));
    let size = window_size(natural, zoom);
    let shown = (natural.0 as f64 * shown_zoom, natural.1 as f64 * shown_zoom);
    let at = (
        (shown_at.0 + (shown.0 - f64::from(size.0)) / 2.0).round() as i32,
        (shown_at.1 + (shown.1 - f64::from(size.1)) / 2.0).round() as i32,
    );
    Placed {
        zoom,
        at: keep_inside(at, size, area),
    }
}

#[cfg(test)]
mod tests;
