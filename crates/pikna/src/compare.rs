//! 对比：在同一个视图里，把眼前这张图和另一幅画面放在一起看。
//!
//! 四种看法轮流切换：这张图（平常的样子）、另一幅、左右分屏、差异。分屏的分界线左边是另一幅，
//! 右边是这张，线可以用鼠标拖；差异是两幅画面逐点相减，一样的地方是黑的，差得越多越亮。
//! 用的都是同一个视图（同样的缩放与位置），缩放、拖动画面时两边一起动，
//! 同一处细节左右总是对得上，比两张图各占半个窗口更容易看出差别。
//!
//! “另一幅”有两种（见 [`Base`]）：一是这张图改动之前的样子，即撤销历史里最早留着的那一版
//! （通常就是刚打开时的样子，见 [`crate::edit::History::original`]）；
//! 二是用户另外定下的一张图（对比参照），翻到别的图上也一直留着，拿它去比各张图。
//! 本模块只放不碰窗口的计算，画与拖的事在 `app` 里做。

use crate::i18n::{tr, tr_fmt};
use crate::view::View;

/// 眼前显示什么。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compare {
    /// 这张图：平常的样子。
    #[default]
    After,
    /// 整个窗口都看另一幅（原图或参照图）。
    Original,
    /// 左边另一幅、右边这张，中间一条可拖动的分界线。
    Split,
    /// 两幅逐点相减：一样的地方是黑的，差得越多越亮。
    Difference,
}

/// 拿什么和这张图比。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Base {
    /// 这张图改动之前的样子（撤销历史里最早留着的那一版）。
    #[default]
    Original,
    /// 用户另外定下的一张图。
    Reference,
}

impl Base {
    /// 另一幅叫什么。
    pub fn other_name(self) -> &'static str {
        match self {
            Base::Original => tr("原图"),
            Base::Reference => tr("参照图"),
        }
    }

    /// 这张图叫什么：改过的图叫编辑后；和参照图比的就是眼前这张。
    pub fn this_name(self) -> &'static str {
        match self {
            Base::Original => tr("编辑后"),
            Base::Reference => tr("这张图"),
        }
    }
}

impl Compare {
    /// 切到下一种看法：这张图 → 另一幅 → 分屏 → 差异 → 这张图。
    pub fn next(self) -> Compare {
        match self {
            Compare::After => Compare::Original,
            Compare::Original => Compare::Split,
            Compare::Split => Compare::Difference,
            Compare::Difference => Compare::After,
        }
    }

    /// 正在对比（眼前不是平常的这张图）。
    pub fn is_comparing(self) -> bool {
        self != Compare::After
    }

    /// 切过去之后告诉用户的一句话；`gain` 是差异的放大倍数。
    pub fn flash(self, base: Base, gain: u32) -> String {
        match self {
            Compare::After => tr_fmt!("对比：{}", base.this_name()),
            Compare::Original => tr_fmt!("对比：{}", base.other_name()),
            Compare::Split => tr_fmt!(
                "对比：左边{}，右边{}（拖中间的线可以调位置）",
                base.other_name(),
                base.this_name()
            ),
            Compare::Difference => {
                tr_fmt!("对比：差异（放大 {gain} 倍，越亮差得越多）", gain = gain)
            }
        }
    }
}

/// 眼前实际该看什么：想看的是 `wanted`，但得有另一幅可比（原图或参照）；开着面板时画面是面板的预览，
/// 对比也让位。这两样不满足就只能看这张图。
pub fn effective(wanted: Compare, can_compare: bool, panel_open: bool) -> Compare {
    if can_compare && !panel_open {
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
