//! 对比：在同一个视图里看编辑前（原图）与编辑后的样子。
//!
//! 三种看法轮流切换：编辑后（平常的样子）、原图、左右分屏——分界线左边是原图，右边是编辑后，
//! 线可以用鼠标拖。分屏用的是同一个视图（同样的缩放与位置），缩放、拖动画面时两边一起动，
//! 同一处细节左右总是对得上，比两张图各占半个窗口更容易看出差别。
//!
//! 原图指撤销历史里最早留着的那一版（通常就是刚打开时的样子，见 [`crate::edit::History::original`]）。
//! 本模块只放不碰窗口的计算，画与拖的事在 `app` 里做。

use crate::view::View;

/// 眼前显示什么。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compare {
    /// 编辑后：平常的样子。
    #[default]
    After,
    /// 整个窗口都看原图。
    Original,
    /// 左边原图、右边编辑后，中间一条可拖动的分界线。
    Split,
}

impl Compare {
    /// 切到下一种看法：编辑后 → 原图 → 分屏 → 编辑后。
    pub fn next(self) -> Compare {
        match self {
            Compare::After => Compare::Original,
            Compare::Original => Compare::Split,
            Compare::Split => Compare::After,
        }
    }

    /// 正在对比（眼前不是平常的编辑后）。
    pub fn is_comparing(self) -> bool {
        self != Compare::After
    }

    /// 切过去之后告诉用户的一句话。
    pub fn flash(self) -> &'static str {
        match self {
            Compare::After => "对比：编辑后",
            Compare::Original => "对比：原图",
            Compare::Split => "对比：左边原图，右边编辑后（拖中间的线可以调位置）",
        }
    }
}

/// 眼前实际该看什么：想看的是 `wanted`，但得有原图可比；开着面板时画面是面板的预览，
/// 对比也让位。这两样不满足就只能看编辑后。
pub fn effective(wanted: Compare, has_original: bool, panel_open: bool) -> Compare {
    if has_original && !panel_open {
        wanted
    } else {
        Compare::After
    }
}

/// 分界线最靠左能到窗口宽度的几分之几；最靠右是 [`MAX_SPLIT`]。留一点边，免得线贴到窗口边上抓不到。
pub const MIN_SPLIT: f32 = 0.05;
pub const MAX_SPLIT: f32 = 0.95;
/// 刚切到分屏时分界线的位置：正中。
pub const DEFAULT_SPLIT: f32 = 0.5;

/// 分界线在宽 `width` 的窗口里的横坐标（像素）。
pub fn split_x(frac: f32, width: i32) -> i32 {
    (width as f32 * frac.clamp(MIN_SPLIT, MAX_SPLIT)).round() as i32
}

/// 指针在横坐标 `x` 时，分界线该放在窗口宽度的几分之几（夹在 [`MIN_SPLIT`] 与 [`MAX_SPLIT`] 之间）。
pub fn split_at(x: f64, width: i32) -> f32 {
    if width <= 0 {
        return DEFAULT_SPLIT;
    }
    ((x / f64::from(width)) as f32).clamp(MIN_SPLIT, MAX_SPLIT)
}

/// 指针离分界线多近就算抓住了它（像素）。
pub fn grab_reach(em: u32) -> i32 {
    (em as f32 * 0.5).round().max(4.0) as i32
}

/// 横坐标 `x` 是不是在分界线（在 `at` 处）的抓取范围里。
pub fn near_divider(x: f64, at: i32, reach: i32) -> bool {
    (x - f64::from(at)).abs() <= f64::from(reach)
}

/// 原图该怎么摆，才和编辑后的图占同一块屏幕：`shown` 是编辑后的图现在的视图，
/// `shown_size`、`original_size` 是两张图的像素尺寸。
///
/// 两张图尺寸一样（调色、滤镜、翻转这类）就用同一个视图，一个像素都不差；
/// 尺寸不同（缩放、裁剪、扩展画布、旋转 90°）就把原图缩放到刚好装进编辑后的图占的范围里、中心对齐——
/// 缩放前后看到的大小一样，裁剪前的整张图缩在裁剪结果的位置上，一眼看得出裁掉了什么。
pub fn original_view(shown: View, shown_size: (f64, f64), original_size: (f64, f64)) -> View {
    if shown_size == original_size {
        return shown;
    }
    if original_size.0 <= 0.0 || original_size.1 <= 0.0 {
        return shown;
    }
    let scale = (shown_size.0 / original_size.0).min(shown_size.1 / original_size.1);
    let zoom = shown.zoom * scale;
    if !zoom.is_finite() || zoom <= 0.0 {
        return shown;
    }
    let center = (
        shown.ox + shown_size.0 * shown.zoom / 2.0,
        shown.oy + shown_size.1 * shown.zoom / 2.0,
    );
    View {
        zoom,
        ox: center.0 - original_size.0 * zoom / 2.0,
        oy: center.1 - original_size.1 * zoom / 2.0,
    }
}

#[cfg(test)]
mod tests;
