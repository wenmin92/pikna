//! 动画的暂停与逐帧：把动画停住，或者一帧一帧地看；多页文档（多页 TIFF、PDF）也用同一套翻页键，只是它不自己播放。
//!
//! 按延时往下播在 `content::advance_frame`；这里只管“停”与“手动换帧”，
//! 以及各处要“接着播”时统一用的 [`App::restart_animation`]。
//! 暂停只对眼前这一张有效：换一张图就重新播放；编辑、撤销不改变暂停与否。

use std::time::Instant;

use winit::event_loop::ActiveEventLoop;

use super::{App, DONE_FLASH};
use crate::i18n::{tr, tr_fmt};
use crate::ui::overlay::Tone;

/// 从第 `frame` 帧走 `delta` 步（可以是负的），在 `count` 帧里首尾相接。
pub(super) fn stepped(frame: usize, delta: isize, count: usize) -> usize {
    match isize::try_from(count) {
        Ok(n) if n > 0 => (frame as isize + delta).rem_euclid(n) as usize,
        _ => 0,
    }
}

/// 提示条里的位置：“第 2 / 5 帧”；文档说“页”。`frame` 从 0 数起。
fn position(frame: usize, count: usize, paged: bool) -> String {
    let frame = frame + 1;
    // 帧与页各写一句整话：不把“帧”“页”当零件拼进去，别的语言的词序才摆得顺
    if paged {
        tr_fmt!("第 {frame} / {count} 页", frame = frame, count = count)
    } else {
        tr_fmt!("第 {frame} / {count} 帧", frame = frame, count = count)
    }
}

impl App {
    /// 眼前不止一帧时：有几帧，以及它们是不是文档的页。
    fn frame_count(&self) -> Option<(usize, bool)> {
        self.pic
            .as_ref()
            .filter(|p| p.multi())
            .map(|p| (p.frames.len(), p.paged))
    }

    /// 按眼前的图与帧号重新排下一次切帧的时刻：不是动画，或者用户把它停住了，就不排。
    pub(super) fn restart_animation(&mut self) {
        self.anim_at = self
            .pic
            .as_ref()
            .filter(|p| p.animated() && !self.anim_paused)
            .map(|p| {
                let shown = self.frame.min(p.frames.len() - 1);
                Instant::now() + p.frames[shown].delay
            });
    }

    /// 暂停与继续播放。
    pub(super) fn toggle_pause(&mut self) {
        // 文档的页不会自己翻，没有什么可停的
        let Some((count, false)) = self.frame_count() else {
            return;
        };
        self.anim_paused = !self.anim_paused;
        let text = if self.anim_paused {
            self.anim_at = None;
            tr_fmt!(
                "已暂停 · 第 {frame} / {count} 帧",
                frame = self.frame + 1,
                count = count
            )
        } else {
            self.restart_animation();
            tr("继续播放").to_owned()
        };
        self.flash(text, Tone::Normal, Some(DONE_FLASH));
    }

    /// 退或进若干帧（页）。一帧一帧地看就是停下来看，所以动画同时暂停；走到头就绕回另一头。
    /// 逐页渲染的文档（PDF、AI）没有“帧”，翻的是它的页，见 [`App::step_page`]。
    pub(super) fn step_frame(&mut self, el: &ActiveEventLoop, delta: isize) {
        if self.pic.as_ref().is_some_and(|p| p.doc.is_some()) {
            self.step_page(el, delta);
            return;
        }
        let Some((count, paged)) = self.frame_count() else {
            return;
        };
        self.frame = stepped(self.frame, delta, count);
        if !paged {
            self.anim_paused = true;
            self.anim_at = None;
        }
        let text = position(self.frame, count, paged);
        self.flash(text, Tone::Normal, Some(DONE_FLASH));
    }
}

#[cfg(test)]
mod tests;
