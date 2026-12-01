//! 取色（`pick-color`，默认键 `K`，也在右键菜单里）：开着时，指针下那一点的颜色显示在信息条里
//! （位置、十六进制、RGB、HSL、HSV、CMYK），指针旁跟着一块色卡，光标换成十字；点一下把颜色值按
//! `view.pick_format` 的写法复制到剪贴板。再按一次 `K` 或按 Esc 退出。
//!
//! 取的是正显示的这一帧的原图像素（编辑过的图就是编辑后的颜色），不是屏幕上缩放、抗锯齿之后的颜色，
//! 放得再大也是图里真有的那一点。面板开着（画面是它的预览）、对比原图时不取，也就不能开；
//! 打开面板、开始对比会把它关掉。

use std::time::Duration;

use winit::window::CursorIcon;

use super::{App, DONE_FLASH};
use crate::i18n::{tr, tr_fmt};
use crate::pick::{self, Pixel};
use crate::ui::form::layout::text_width;
use crate::ui::overlay::{self, Tone};

/// 刚打开取色时信息条里说明用法的时间（比一般的提示长：要读完一句话）。
const HINT_FLASH: Duration = Duration::from_millis(3500);

/// 指针下的一点。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sample {
    /// 在原图里的位置（从 0 数起）。
    pub at: (u32, u32),
    pub pixel: Pixel,
}

/// 跟在指针旁的色卡：左上角、边长与它代表的颜色。
#[derive(Clone, Copy, Debug)]
pub(super) struct Swatch {
    pub x: i32,
    pub y: i32,
    pub side: usize,
    pub pixel: Pixel,
}

impl App {
    /// 取色开关。
    pub(super) fn toggle_pick(&mut self) {
        if self.picker {
            self.pick_off();
        } else {
            self.picker = true;
            self.flash(
                tr_fmt!(
                    "取色：点一下复制颜色值（{}），再按一次或按 Esc 退出",
                    self.pick_format.key()
                ),
                Tone::Normal,
                Some(HINT_FLASH),
            );
            self.pick_hover();
        }
    }

    /// 退出取色；本来就没开返回 `false`（Esc 一层层退时用）。
    pub(super) fn pick_off(&mut self) -> bool {
        if !self.picker {
            return false;
        }
        self.picker = false;
        // 十字光标是取色换上的，别留着
        if self.cursor_icon == CursorIcon::Crosshair {
            self.set_cursor_icon(CursorIcon::Default);
        }
        self.request_redraw();
        true
    }

    /// 指针此刻归画面吗：在窗口里，且没落在对话框、菜单、提问、面板上，
    /// 也没落在工具栏、编辑视图的状态栏、导航小窗、详细信息与操作一览、对比的分界线、拖角的地方。
    fn pointer_on_picture(&self) -> bool {
        if !self.inside
            || self.dialog_open()
            || self.popup.is_some()
            || self.modal.is_some()
            || self.tool.is_some()
            || self.error.is_some()
            || self.compare_mode().is_comparing()
        {
            return false;
        }
        let at = (self.cursor.0 as i32, self.cursor.1 as i32);
        !(self.chrome.covers(at, &self.toolbar_layout())
            || self.over_frame(self.cursor)
            || self.pointer_on_nav()
            || self.sheet_pressed()
            || self.help_pressed()
            || self.over_divider()
            || self.corner_under_cursor().is_some())
    }

    /// 取色开着时指针下的那一点；没开、指针不在图上都是 `None`。
    pub(super) fn pick_sample(&self) -> Option<Sample> {
        if !self.picker || !self.pointer_on_picture() {
            return None;
        }
        let pic = self.pic.as_ref()?;
        let frame = self.frame.min(pic.frames.len().checked_sub(1)?);
        let (at, pixel) = pick::sample(pic.frames[frame].pyr.base(), self.view, self.cursor)?;
        Some(Sample { at, pixel })
    }

    /// 取色开着时信息条里的字：指针下那一点的位置与颜色；指针不在图上就说怎么用。
    /// 颜色按点一下复制的写法排在最前，窗口宽的话后面再接几种，窄了就少写几种。
    pub(super) fn pick_bar(&self) -> Option<String> {
        if !self.picker {
            return None;
        }
        Some(match self.pick_sample() {
            Some(s) => {
                let em = self.em();
                // 没有窗口（测试里）就当放得下
                let room = self.window.as_ref().map_or(i32::MAX, |win| {
                    overlay::bar_text_room(win.inner_size().width as i32, em)
                });
                s.pixel.readout(s.at.0, s.at.1, self.pick_format, |line| {
                    text_width(line, em as i32) <= room
                })
            }
            None => tr_fmt!(
                "取色：把指针移到图上，点一下复制颜色值（{}），Esc 退出",
                self.pick_format.key()
            ),
        })
    }

    /// 要画在指针旁的色卡；全透明的点没有颜色，不画。
    pub(super) fn pick_swatch(&self) -> Option<Swatch> {
        let sample = self.pick_sample().filter(|s| !s.pixel.is_clear())?;
        let win = self.window.as_ref()?.inner_size();
        let em = f64::from(self.em());
        let side = (em * pick::SWATCH_EM).round() as i32;
        let gap = (em * pick::SWATCH_GAP_EM).round() as i32;
        let (x, y) = pick::swatch_origin(
            self.cursor,
            side,
            gap,
            (win.width as i32, win.height as i32),
        );
        Some(Swatch {
            x,
            y,
            side: side.max(0) as usize,
            pixel: sample.pixel,
        })
    }

    /// 指针动了：取色开着就在图上换十字光标（离开了换回来），并重绘信息条与色卡。
    /// 角上的缩放光标归拖角管，不去抢。
    pub(super) fn pick_hover(&mut self) {
        if !self.picker {
            return;
        }
        if self.pick_sample().is_some() {
            if !self.corner_cursor {
                self.set_cursor_icon(CursorIcon::Crosshair);
            }
        } else if self.cursor_icon == CursorIcon::Crosshair {
            self.set_cursor_icon(CursorIcon::Default);
        }
        self.request_redraw();
    }

    /// 左键在画面上点了一下（没拖动）。取色开着就复制指针下这一点的颜色值并返回真：
    /// 此时左键点击只管取色，不再触发配置里绑的点击命令。
    pub(super) fn pick_click(&mut self) -> bool {
        if !self.picker {
            return false;
        }
        match self.pick_sample() {
            Some(s) if s.pixel.is_clear() => self.flash(
                tr("这一点是透明的，没有颜色可复制").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            ),
            Some(s) => {
                let text = s.pixel.text(self.pick_format);
                self.copy_text(&text, &tr_fmt!("颜色 {text}", text = text));
            }
            None => {}
        }
        true
    }
}
