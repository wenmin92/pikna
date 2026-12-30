//! 贴图：把一张图“钉”在屏幕最上层，像便签那样摆在别的窗口上面，边做事边对照。
//!
//! 一张贴图就是一个没有边框、总在最前、不占任务栏的小窗口，里面只有那张图。窗口大小就是图的大小
//! （乘上倍率），所以缩放是同时改窗口的大小与位置，让指针下的那一点不动。
//!
//! 贴图住在单独的进程里（`pikna __pin`），不在看图的窗口里：看图的窗口关了贴图还在，
//! 一次贴好几张也只是一个进程里的几个窗口。要贴的图（像素本身，不是文件名）由 [`wire`] 编成一串字节，
//! 从标准输入交给它——这样贴的可以是剪贴板里的截图、还没保存的编辑结果，也可以是某个裁出来的范围。
//! 贴图进程把图读完、窗口建好之后在标准输出上说一声 `ready`，[`start`] 等到它才返回，
//! 所以命令行与看图窗口都能知道贴图到底成了没有。

mod a11y;
mod geom;
mod history;
mod host;
mod ipc;
mod keys;
mod launch;
mod source;
mod toolbar;
mod undo;
mod wire;

use pikna_raster::Bitmap;

use crate::annotate::AnnotationScene;
use crate::i18n::{lang, tr, tr_fmt, Lang};
pub use geom::{cascaded, place_over, Placed};
pub use host::serve;
pub use launch::start;
pub use source::{from_clipboard, from_files, Loaded};
pub use wire::{MAX_PINS, MAX_PIXELS};

/// Toggle hide/show of all live pins; if no pin host is running, falls back to restoring
/// the most recently closed pin from history.
pub fn toggle_hide() -> Result<(), String> {
    if ipc::try_toggle_hide() {
        return Ok(());
    }
    let _ = restore_closed()?;
    Ok(())
}

/// Restore the most recently closed pin with all its live non-destructive annotations intact.
pub fn restore_closed() -> Result<bool, String> {
    if ipc::try_restore_closed() {
        return Ok(true);
    }
    let Some(pin) = history::pop_latest() else {
        return Ok(false);
    };
    let _ = launch::start_fresh(&[pin], Options::default())?;
    Ok(true)
}

/// 一张要贴的图，和它该摆在哪里。
#[derive(Clone, Debug)]
pub struct Pin {
    pub bitmap: Bitmap,
    /// 窗口标题（文件名之类）：窗口没有标题栏，只有切换窗口的列表里看得到。
    pub title: String,
    /// 窗口左上角在屏幕上的位置（物理像素；多块屏幕时是整个桌面的坐标）。`None` 是放在屏幕中间。
    pub at: Option<(i32, i32)>,
    /// 倍率（1.0 是 100%）。`None` 是原大小，工作区放不下时缩到放得下。
    pub zoom: Option<f64>,
    /// 不透明度（百分数）。`None` 用 [`Options::opacity`]。
    pub opacity: Option<u8>,
    /// Optional non-destructive annotation scene carried alongside the clean `bitmap`.
    pub scene: Option<AnnotationScene>,
}

impl Pin {
    /// 原大小、放在屏幕中间的一张贴图。
    pub fn new(bitmap: Bitmap, title: impl Into<String>) -> Self {
        Self {
            bitmap,
            title: title.into(),
            at: None,
            zoom: None,
            opacity: None,
            scene: None,
        }
    }

    /// 贴得了吗？贴不了就说明原因（给用户看的话）。
    pub fn check(&self) -> Result<(), String> {
        let (w, h) = (self.bitmap.w, self.bitmap.h);
        if w == 0 || h == 0 {
            return Err(tr("图里没有画面").to_string());
        }
        if w.saturating_mul(h) > MAX_PIXELS {
            // 同一个上限，说法却不同：中文数“万”，英文数百万像素（megapixels），
            // 数连同单位只好一起按语言取，不能交给译文去换算。
            let limit = match lang() {
                Lang::Zh => format!("{} 万像素", MAX_PIXELS / 10_000), // i18n: keep
                Lang::En => format!("{} megapixels", MAX_PIXELS / 1_000_000),
            };
            return Err(tr_fmt!(
                "图太大（{w}×{h} 像素），贴图最多 {limit}",
                limit = limit,
                w = w,
                h = h
            ));
        }
        Ok(())
    }
}

/// 整批贴图共用的设置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// 没有自己的不透明度的贴图用这个（百分数，10～100）。
    pub opacity: u8,
    /// 在图的最外一圈画一道细边框：不然一张和背景颜色差不多的图贴上去就找不到边。
    pub border: bool,
    /// 总在最前。
    pub on_top: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            opacity: 100,
            border: true,
            on_top: true,
        }
    }
}

#[cfg(test)]
mod tests;
