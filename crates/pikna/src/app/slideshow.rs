//! 幻灯片：隔几秒自动翻到下一张，开始时进入全屏（设置 `slideshow.fullscreen` 可以关掉）。
//!
//! 计时从“这一张显示出来”才开始：解码慢的图不会还没看见就被翻走；手动翻页也让计时重来。
//! 菜单、对话框开着时不翻；一开始改这张图（打开面板、有了未保存的修改），幻灯片就结束——
//! 编辑到一半的图不能被自动翻走，也不该在翻页时弹出“有未保存的修改”的提问。

use std::time::{Duration, Instant};

use super::{App, DONE_FLASH};
use crate::config::{DEFAULT_SLIDESHOW_INTERVAL, DEFAULT_SLIDESHOW_LOOP};
use crate::i18n::{tr, tr_fmt};
use crate::ui::overlay::Tone;

/// 正在播放的幻灯片。
pub(super) struct Slideshow {
    interval: Duration,
    looped: bool,
    /// 下一次翻页的时刻；这一张还没显示出来（还在载入）时没有。
    next_at: Option<Instant>,
    /// 全屏是幻灯片替用户进的：停下时一并退出。
    entered_fullscreen: bool,
}

/// 到了翻页的时刻，周围是什么情形。
#[derive(Clone, Copy, Debug)]
pub(super) struct Scene {
    /// 列表里有几个文件。
    pub files: usize,
    /// 现在在最后一张。
    pub at_last: bool,
    /// 开着菜单、对话框、提问：不能在它们底下换图。
    pub interrupted: bool,
    /// 面板开着，或有未保存的修改。
    pub editing: bool,
}

/// 到点之后该做什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// 还没到，或这回先不翻。
    Wait,
    /// 翻到下一张。
    Next,
    /// 幻灯片到此为止。
    Stop,
}

impl Slideshow {
    pub fn new(interval: Duration, looped: bool, entered_fullscreen: bool) -> Self {
        Self {
            interval,
            looped,
            next_at: None,
            entered_fullscreen,
        }
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    pub fn entered_fullscreen(&self) -> bool {
        self.entered_fullscreen
    }

    /// 一张图显示出来了：从现在起计时。
    pub fn shown(&mut self, now: Instant) {
        self.next_at = Some(now + self.interval);
    }

    /// 在等一张图载入：它显示出来之前不翻（手动翻到一张还没解码好的图时，旧的计时作废）。
    pub fn waiting(&mut self) {
        self.next_at = None;
    }

    /// 下一次翻页的时刻。
    pub fn due(&self) -> Option<Instant> {
        self.next_at
    }

    /// 时间走到 `now`，该做什么。该翻时清掉计时：新的一张显示出来才重新开始。
    pub fn tick(&mut self, now: Instant, scene: Scene) -> Verdict {
        if self.next_at.is_none_or(|t| now < t) {
            return Verdict::Wait;
        }
        if scene.files < 2 || scene.editing {
            return Verdict::Stop;
        }
        if scene.interrupted {
            self.next_at = Some(now + self.interval);
            return Verdict::Wait;
        }
        if !self.looped && scene.at_last {
            return Verdict::Stop;
        }
        self.next_at = None;
        Verdict::Next
    }
}

/// “3 秒”“0.5 秒”：整数不带小数点。
fn seconds_text(d: Duration) -> String {
    format!("{}", d.as_secs_f64())
}

impl App {
    /// 开始或结束幻灯片。
    pub(super) fn toggle_slideshow(&mut self) {
        if self.slideshow.is_some() {
            self.stop_slideshow();
        } else {
            self.start_slideshow();
        }
    }

    pub(super) fn start_slideshow(&mut self) {
        if self.list.len() < 2 {
            return;
        }
        if self.has_unsaved() || self.tool.is_some() {
            self.flash(
                tr("有未保存的修改：先保存或撤销，再放幻灯片").into(),
                Tone::Normal,
                Some(DONE_FLASH),
            );
            return;
        }
        let config = &self.settings.config;
        let interval = config
            .slideshow_interval
            .unwrap_or(DEFAULT_SLIDESHOW_INTERVAL);
        let looped = config.slideshow_loop.unwrap_or(DEFAULT_SLIDESHOW_LOOP);
        // 窗口跟着图的大小走，不适合放幻灯片：先进全屏，停下时再退出去
        // （设置里关了就留在当前窗口里放；本来就在全屏时当然留着，也不是幻灯片进的，停下时不退）
        let entered_fullscreen = config.slideshow_goes_fullscreen() && !self.fullscreen;
        if entered_fullscreen {
            self.toggle_fullscreen();
        }
        let mut show = Slideshow::new(interval, looped, entered_fullscreen);
        // 当前这张已经在屏幕上就立刻开始计时；还在载入的，等它显示出来
        if self.wanted.is_none() {
            show.shown(Instant::now());
        }
        let text = tr_fmt!("幻灯片：每 {} 秒换一张", seconds_text(show.interval()));
        self.slideshow = Some(show);
        self.flash(text, Tone::Normal, Some(DONE_FLASH));
    }

    /// 结束幻灯片；是它进的全屏就退出去。
    pub(super) fn stop_slideshow(&mut self) {
        let Some(show) = self.slideshow.take() else {
            return;
        };
        if show.entered_fullscreen() && self.fullscreen {
            self.toggle_fullscreen();
        }
        self.flash(tr("幻灯片已停止").into(), Tone::Normal, Some(DONE_FLASH));
    }

    /// 下一次翻页的时刻（没在放，或这一张还没显示出来，就没有）。
    pub(super) fn slideshow_due(&self) -> Option<Instant> {
        self.slideshow.as_ref().and_then(Slideshow::due)
    }

    /// 新的一张显示出来了（翻页、打开、出错都算）：重新计时。
    pub(super) fn slideshow_shown(&mut self) {
        if let Some(show) = &mut self.slideshow {
            show.shown(Instant::now());
        }
    }

    /// 要显示的图还在后台解码：等它出来再计时。
    pub(super) fn slideshow_waiting(&mut self) {
        if let Some(show) = &mut self.slideshow {
            show.waiting();
        }
    }

    /// 到了翻页的时刻。
    pub(super) fn on_slideshow_due(&mut self, now: Instant) {
        let scene = Scene {
            files: self.list.len(),
            at_last: self.list.position() + 1 >= self.list.len(),
            interrupted: self.popup.is_some() || self.dialog.is_some() || self.modal.is_some(),
            editing: self.has_unsaved() || self.tool.is_some(),
        };
        let verdict = self.slideshow.as_mut().map(|show| show.tick(now, scene));
        match verdict {
            // 循环播放要能绕回第一张，不受“翻到头后接着翻”的限制
            Some(Verdict::Next) => self.step_through(1),
            Some(Verdict::Stop) => self.stop_slideshow(),
            Some(Verdict::Wait) | None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECS: Duration = Duration::from_secs(3);

    fn calm() -> Scene {
        Scene {
            files: 5,
            at_last: false,
            interrupted: false,
            editing: false,
        }
    }

    fn running(looped: bool) -> (Slideshow, Instant) {
        let mut show = Slideshow::new(SECS, looped, false);
        let start = Instant::now();
        show.shown(start);
        (show, start)
    }

    #[test]
    fn the_clock_starts_when_a_picture_is_shown_not_before() {
        let mut show = Slideshow::new(SECS, true, false);
        assert_eq!(show.due(), None, "还没有显示出来的图，不计时");
        let now = Instant::now();
        assert_eq!(
            show.tick(now + Duration::from_secs(100), calm()),
            Verdict::Wait,
            "没在计时，到多久都不翻"
        );
        show.shown(now);
        assert_eq!(show.due(), Some(now + SECS));
    }

    #[test]
    fn it_turns_the_page_once_the_time_is_up_and_then_waits_for_the_next_picture() {
        let (mut show, start) = running(true);
        assert_eq!(
            show.tick(start + SECS - Duration::from_millis(1), calm()),
            Verdict::Wait
        );
        assert_eq!(show.due(), Some(start + SECS), "没到就不动计时");
        assert_eq!(show.tick(start + SECS, calm()), Verdict::Next);
        assert_eq!(show.due(), None, "新的一张显示出来之前不再计时");
        assert_eq!(
            show.tick(start + SECS * 2, calm()),
            Verdict::Wait,
            "下一张还在载入时不会连翻"
        );
        let later = start + SECS * 2;
        show.shown(later);
        assert_eq!(show.due(), Some(later + SECS));
    }

    #[test]
    fn showing_a_picture_again_restarts_the_clock() {
        let (mut show, start) = running(true);
        // 手动翻了一页：计时重来
        let turned = start + Duration::from_secs(2);
        show.shown(turned);
        assert_eq!(show.tick(start + SECS, calm()), Verdict::Wait);
        assert_eq!(show.tick(turned + SECS, calm()), Verdict::Next);
    }

    #[test]
    fn a_picture_still_loading_cancels_the_pending_turn() {
        let (mut show, start) = running(true);
        // 用户手动翻到一张还没解码好的图：旧的计时不能把它翻走
        show.waiting();
        assert_eq!(show.due(), None);
        assert_eq!(show.tick(start + SECS * 5, calm()), Verdict::Wait);
        // 载入好、显示出来之后，从那一刻起重新计时
        let loaded = start + SECS * 5;
        show.shown(loaded);
        assert_eq!(show.tick(loaded + SECS, calm()), Verdict::Next);
    }

    #[test]
    fn menus_and_dialogs_hold_it_back_for_another_round() {
        let (mut show, start) = running(true);
        let busy = Scene {
            interrupted: true,
            ..calm()
        };
        assert_eq!(show.tick(start + SECS, busy), Verdict::Wait);
        assert_eq!(show.due(), Some(start + SECS * 2), "过一整个间隔再看");
        assert_eq!(show.tick(start + SECS * 2, calm()), Verdict::Next);
    }

    #[test]
    fn editing_the_picture_ends_the_show_instead_of_turning_away_from_it() {
        let (mut show, start) = running(true);
        let editing = Scene {
            editing: true,
            ..calm()
        };
        assert_eq!(show.tick(start + SECS, editing), Verdict::Stop);
        // 编辑与菜单同时有，也是结束：编辑更要紧
        let both = Scene {
            interrupted: true,
            ..editing
        };
        assert_eq!(show.tick(start + SECS, both), Verdict::Stop);
    }

    #[test]
    fn nothing_to_turn_to_ends_it() {
        let (mut show, start) = running(true);
        let alone = Scene {
            files: 1,
            at_last: true,
            ..calm()
        };
        assert_eq!(show.tick(start + SECS, alone), Verdict::Stop);
    }

    #[test]
    fn the_last_picture_ends_it_only_when_looping_is_off() {
        let last = Scene {
            at_last: true,
            ..calm()
        };
        let (mut looping, start) = running(true);
        assert_eq!(looping.tick(start + SECS, last), Verdict::Next);
        let (mut once, start) = running(false);
        assert_eq!(once.tick(start + SECS, calm()), Verdict::Next);
        let (mut once, start) = running(false);
        assert_eq!(once.tick(start + SECS, last), Verdict::Stop);
    }

    #[test]
    fn it_remembers_whether_it_took_the_window_into_fullscreen() {
        assert!(Slideshow::new(SECS, true, true).entered_fullscreen());
        assert!(!Slideshow::new(SECS, true, false).entered_fullscreen());
        assert_eq!(Slideshow::new(SECS, true, false).interval(), SECS);
    }

    #[test]
    fn the_interval_reads_naturally_in_the_message() {
        assert_eq!(seconds_text(Duration::from_secs(3)), "3");
        assert_eq!(seconds_text(Duration::from_millis(500)), "0.5");
        assert_eq!(seconds_text(Duration::from_secs_f64(2.5)), "2.5");
        assert_eq!(seconds_text(DEFAULT_SLIDESHOW_INTERVAL), "3");
    }
}
