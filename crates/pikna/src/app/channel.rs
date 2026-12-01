//! 颜色通道查看（`channel-next` 与 `channel-prev`，默认键 `X` 与 `Shift+X`，也在右键菜单里）：
//! 只看红、绿、蓝中的一个（图有透明度的话再加透明度），画成灰度；设置里开了 `view.channel_color`
//! 就让红、绿、蓝各用自己的颜色画。画面一角有一枚小标签说清看的是哪个通道。切一圈回到彩色，
//! 按 Esc 也回到彩色。
//!
//! 只是换个看法：图本身与撤销历史都不动，复制、保存、贴图、打印用的仍是原图的彩色像素，
//! 取色取到的也是原图的颜色。画面只算露出的那一块（见 [`super::tools::Preview`]），
//! 放大看大图也不会为它多占一整份内存；矢量图放大后补渲的清晰瓦片不参与，看通道时是位图放大的样子。
//!
//! 翻到另一张图时通道照旧（可以一路翻着看同一个通道），只有新图没有透明度、而正看着透明度时
//! 才退回彩色；对比原图、打开改图的面板与识别文字都会退回彩色（见 [`App::channel_off`]）。

use pikna_raster::Plane;

use super::{App, DONE_FLASH};
use crate::i18n::{tr, tr_fmt};
use crate::ui::overlay::Tone;

/// 这张图能看的通道，按切换的先后：红、绿、蓝；图有透明度的再加透明度。
fn planes(translucent: bool) -> &'static [Plane] {
    if translucent {
        &Plane::ALL
    } else {
        &Plane::ALL[..3]
    }
}

/// 从 `current`（`None` 是彩色）往后（`step` 为正）或往前切 `step` 步：彩色排在红的前面、
/// 最后一个通道的后面，转一圈回来。`current` 在这张图上没有（比如透明度，而图没有透明度）
/// 就当作正看着彩色。
pub(super) fn stepped(current: Option<Plane>, step: i32, translucent: bool) -> Option<Plane> {
    let planes = planes(translucent);
    // 0 是彩色，1.. 是各个通道
    let at = current
        .and_then(|plane| planes.iter().position(|p| *p == plane))
        .map_or(0, |i| i + 1);
    let ring = planes.len() as i32 + 1;
    let to = (at as i32 + step).rem_euclid(ring) as usize;
    to.checked_sub(1).map(|i| planes[i])
}

/// 通道的叫法，信息条上说的、画面角上的小标签都用它。
pub(super) fn name(plane: Plane) -> &'static str {
    match plane {
        Plane::Red => tr("红色"),
        Plane::Green => tr("绿色"),
        Plane::Blue => tr("蓝色"),
        Plane::Alpha => tr("透明度"),
    }
}

/// 画面角上的小标签。
pub(super) fn chip(plane: Plane) -> String {
    tr_fmt!("{}通道", name(plane))
}

impl App {
    /// 切到下一个（`step` 为 1）或上一个（−1）通道；转一圈回到彩色。
    pub(super) fn step_channel(&mut self, step: i32) {
        let Some(translucent) = self.pic.as_ref().map(|pic| pic.translucent()) else {
            return;
        };
        self.channel = stepped(self.channel, step, translucent);
        let text = match self.channel {
            Some(plane) => tr_fmt!("只看{}通道（再按切到下一个，Esc 回到彩色）", name(plane)),
            None => tr("颜色通道：回到彩色").to_string(),
        };
        self.flash(text, Tone::Normal, Some(DONE_FLASH));
        self.request_redraw();
    }

    /// 回到彩色；本来就是彩色返回 `false`（Esc 一层层退时用）。
    pub(super) fn channel_off(&mut self) -> bool {
        if self.channel.take().is_none() {
            return false;
        }
        self.request_redraw();
        true
    }

    /// 换了一张图：正看着的通道这张图没有（透明度）就退回彩色。
    pub(super) fn channel_fit(&mut self) {
        let translucent = self.pic.as_ref().is_some_and(|pic| pic.translucent());
        if self.channel == Some(Plane::Alpha) && !translucent {
            self.channel = None;
        }
    }
}

#[cfg(test)]
mod tests;
