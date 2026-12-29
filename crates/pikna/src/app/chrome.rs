//! 工具栏的显示状态机：指针碰到顶边就露出，离开后稍等片刻收起；同时跟踪悬停与按下的按钮。
//!
//! 只依赖坐标与时间，不碰窗口，方便单独测试。

use std::time::{Duration, Instant};

use crate::keymap::Keymap;
use crate::ui::canvas::Canvas;
use crate::ui::overlay;
use crate::ui::text::Text;
use crate::ui::toolbar::{self, Action, Layout, Look, Toolbar};

/// 指针离开工具栏后多久收起（设置里没改时）。
const HIDE_DELAY: Duration = Duration::from_millis(500);
/// 指针离开窗口后多久收起（比离开工具栏时短）。
const LEAVE_DELAY: Duration = Duration::from_millis(150);
/// Hover dwell before showing a toolbar button tooltip (#84).
const TIP_DELAY: Duration = Duration::from_millis(320);

#[derive(Default)]
pub(super) struct Chrome {
    toolbar: Toolbar,
    /// 设置里关了工具栏（`ui.toolbar`）：碰顶边不弹，进出编辑视图也不亮。
    off: bool,
    /// 钉住：常驻在窗口顶上，不收起（编辑视图里的编辑工具栏，窗口里给它留着位置）。
    /// 它是编辑视图的一部分，不受 `ui.toolbar` 管，那个设置只管看图时碰顶边弹出的那一条。
    pinned: bool,
    /// 设置里改过的收起等待（`ui.toolbar_delay`）；没改就是 [`HIDE_DELAY`]。
    hide_delay: Option<Duration>,
    visible: bool,
    hide_at: Option<Instant>,
    hover: Option<Action>,
    /// When the tooltip for the currently hovered button should appear.
    tip_at: Option<Instant>,
    /// Whether the tooltip is currently shown (sliding across toolbar buttons
    /// keeps it visible immediately without re-waiting).
    tip_shown: bool,
    pressed: Option<Action>,
}

impl Chrome {
    /// 设置里有没有开着工具栏（`ui.toolbar`）。
    pub fn enabled(&self) -> bool {
        !self.off
    }

    /// Whether the bar is currently on screen (hovered open or pinned by the edit view).
    pub fn showing(&self) -> bool {
        self.visible
    }

    /// 设置里改指针离开工具栏之后的等待（`ui.toolbar_delay`）。只影响下一次离开：
    /// 已经在倒计时的收起时刻不动。
    pub fn set_hide_delay(&mut self, delay: Duration) {
        self.hide_delay = Some(delay);
    }

    /// 指针离开工具栏后多久收起。
    fn hide_delay(&self) -> Duration {
        self.hide_delay.unwrap_or(HIDE_DELAY)
    }

    /// 指针离开窗口后多久收起：照例比离开工具栏时短，但等待设得更短时听设置的。
    fn leave_delay(&self) -> Duration {
        LEAVE_DELAY.min(self.hide_delay())
    }

    /// 设置里开关工具栏：关了就马上收起来，也不会再弹（钉住的那一条不收：它是编辑视图的一部分）。
    pub fn set_enabled(&mut self, on: bool) {
        self.off = !on;
        if self.off {
            self.visible = self.pinned;
            self.hide_at = None;
            self.hover = None;
            self.tip_at = None;
            self.tip_shown = false;
            self.pressed = None;
        }
    }

    /// 钉住（`true`，进编辑视图）或放开（`false`，退出）工具栏：钉住的亮着不收，按钮换了一套，
    /// 原来悬停与按下的那个按钮已经不在了；放开时先收起来，要不要再亮一小会儿由调用方用 [`Chrome::reveal_for`] 定。
    pub fn set_pinned(&mut self, on: bool) {
        self.pinned = on;
        self.visible = on;
        self.hide_at = None;
        self.hover = None;
        self.tip_at = None;
        self.tip_shown = false;
        self.pressed = None;
    }

    /// 钉住着（编辑视图里）。
    #[cfg(test)]
    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// 指针移到 `pos`（窗口坐标）。`reveal` 为假时（例如正在拖动）不会因为碰到顶边而弹出。
    /// 返回外观是否变了（需要重绘）。
    pub fn on_move(
        &mut self,
        pos: (i32, i32),
        lay: &Layout,
        hot: i32,
        reveal: bool,
        now: Instant,
    ) -> bool {
        let before = (self.visible, self.hover);
        let over_bar = lay.contains(pos.1);
        if self.visible {
            if over_bar {
                self.hide_at = None;
            } else if self.hide_at.is_none() && !self.pinned {
                self.hide_at = Some(now + self.hide_delay());
            }
        } else if reveal && !self.off && (0..hot).contains(&pos.1) {
            self.visible = true;
            self.hide_at = None;
        }
        let prev_hover = self.hover;
        let prev_tip = self.tip_shown;
        self.hover = if self.visible && over_bar {
            lay.hit(pos.0, pos.1)
        } else {
            None
        };
        if self.hover != prev_hover {
            match self.hover {
                Some(_) if prev_tip => {
                    // Sliding between buttons keeps the tooltip live immediately.
                    self.tip_shown = true;
                    self.tip_at = None;
                }
                Some(_) => {
                    self.tip_shown = false;
                    self.tip_at = Some(now + TIP_DELAY);
                }
                None => {
                    self.tip_shown = false;
                    self.tip_at = None;
                }
            }
        }
        (self.visible, self.hover, self.tip_shown) != (before.0, before.1, prev_tip)
    }

    /// 指针离开了窗口。
    pub fn on_leave(&mut self, now: Instant) -> bool {
        let changed = self.hover.take().is_some() || self.tip_shown;
        self.tip_at = None;
        self.tip_shown = false;
        if self.visible && !self.pinned {
            let due = now + self.leave_delay();
            self.hide_at = Some(self.hide_at.map_or(due, |t| t.min(due)));
        }
        changed
    }

    /// 到点收起工具栏或弹出悬停提示。返回是否需要重绘。
    pub fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if self.tip_at.is_some_and(|t| now >= t) {
            self.tip_at = None;
            if self.visible && self.hover.is_some() && self.pressed.is_none() {
                self.tip_shown = true;
                changed = true;
            }
        }
        // 按住按钮期间不收，免得松手前条先没了
        if !self.pinned && self.pressed.is_none() && self.hide_at.is_some_and(|t| now >= t) {
            self.visible = false;
            self.hide_at = None;
            self.hover = None;
            self.tip_at = None;
            self.tip_shown = false;
            changed = true;
        }
        changed
    }

    /// 需要在这个时刻被唤醒检查一次（收起工具栏或弹出悬停提示）。
    pub fn wake_at(&self) -> Option<Instant> {
        match (self.hide_at, self.tip_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// `pos` 处的按钮（工具栏可见时才有）。
    pub fn hit(&self, pos: (i32, i32), lay: &Layout) -> Option<Action> {
        if self.visible {
            lay.hit(pos.0, pos.1)
        } else {
            None
        }
    }

    /// 指针在已经弹出的工具栏的条上（有按钮的地方与空白处都算：条盖住了下面的画面）。
    pub fn covers(&self, pos: (i32, i32), lay: &Layout) -> bool {
        self.visible && lay.contains(pos.1)
    }

    pub fn press(&mut self, action: Action) {
        self.pressed = Some(action);
        self.tip_at = None;
        self.tip_shown = false;
    }

    /// 松开按钮，返回刚才按下的那个。
    pub fn release(&mut self) -> Option<Action> {
        self.pressed.take()
    }

    /// 不等指针碰顶边，先把工具栏亮出来，`stay` 之后收起（指针移到条上就一直留着）。
    /// 换了一套按钮（进出编辑视图）时用：让人看见它变成了什么。
    pub fn reveal_for(&mut self, now: Instant, stay: Duration) {
        if self.off {
            return;
        }
        self.reveal_keyed(now, stay);
    }

    /// Reveal on an explicit key press (#78): deliberate intent, so the edge-pop setting
    /// (`ui.toolbar`) does not apply — keyboard-centric users who turn the edge trigger
    /// off are exactly the ones this key serves. Still a no-op while the edit view pins
    /// its own bar, which is already on screen.
    pub fn reveal_keyed(&mut self, now: Instant, stay: Duration) {
        if self.pinned {
            return;
        }
        self.visible = true;
        self.hide_at = Some(now + stay);
        // 按钮换了一套，原来悬停与按下的那个按钮已经不在了
        self.hover = None;
        self.tip_at = None;
        self.tip_shown = false;
        self.pressed = None;
    }

    pub fn draw(
        &mut self,
        c: &mut Canvas,
        text: &mut Text,
        em: u32,
        base: Look,
        keymap: &Keymap,
        allow_tip: bool,
    ) {
        if !self.visible {
            return;
        }
        let lay = toolbar::layout_for(base.bar(), c.w as i32, em);
        let look = Look {
            hover: self.hover,
            pressed: self.pressed,
            ..base
        };
        self.toolbar.draw(c, text, em, &lay, &look);
        if allow_tip && self.tip_shown && self.pressed.is_none() {
            if let Some(action) = self.hover {
                if let Some(cell) = lay.cells.iter().find(|cell| cell.action == action) {
                    let (row, tail) = base.bar().buttons();
                    if let Some((_, face)) =
                        row.iter().chain(tail.iter()).find(|(a, _)| *a == action)
                    {
                        if let Some(name) = toolbar::button_name(action, *face) {
                            let label = match keymap.hint(action) {
                                Some(key) => format!("{name} ({key})"),
                                None => name,
                            };
                            overlay::tooltip(c, text, em, (cell.x, 0, cell.w, lay.bar_h), &label);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const EM: u32 = 14;
    const HOT: i32 = 10;

    fn lay() -> Layout {
        toolbar::layout(800, EM)
    }

    #[test]
    fn reaching_the_top_edge_reveals_the_bar() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        assert!(
            !c.on_move((300, 200), &lay(), HOT, true, now),
            "窗口中部不触发"
        );
        assert!(!c.visible);
        assert!(c.on_move((300, 3), &lay(), HOT, true, now));
        assert!(c.visible);
    }

    #[test]
    fn a_bar_turned_off_in_settings_never_comes_up_and_goes_away_at_once() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        // 碰顶边弹出来，按着一个按钮
        c.on_move((5, 1), &lay(), HOT, true, now);
        c.press(Action::Prev);
        assert!(c.visible);
        c.set_enabled(false);
        assert!(!c.enabled());
        assert!(!c.visible && c.hover.is_none() && c.release().is_none());
        assert_eq!(c.wake_at(), None);
        // 关着：碰顶边、进出编辑视图都不亮
        assert!(!c.on_move((300, 0), &lay(), HOT, true, now));
        c.reveal_for(now, Duration::from_secs(1));
        assert!(!c.visible && c.hit((5, 1), &lay()).is_none());
        // 再开回来：照旧
        c.set_enabled(true);
        assert!(c.enabled());
        assert!(c.on_move((300, 0), &lay(), HOT, true, now));
        assert!(c.visible);
    }

    #[test]
    fn dragging_does_not_reveal_the_bar() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        assert!(!c.on_move((300, 0), &lay(), HOT, false, now));
        assert!(!c.visible);
    }

    #[test]
    fn hover_follows_the_pointer_over_buttons() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.on_move((5, 1), &l, HOT, true, now);
        assert_eq!(c.hover, Some(Action::Prev));
        assert!(c.on_move((l.cells[1].x + 3, 5), &l, HOT, true, now));
        assert_eq!(c.hover, Some(Action::Next));
        // 同一个按钮内移动不算外观变化
        assert!(!c.on_move((l.cells[1].x + 6, 8), &l, HOT, true, now));
    }

    #[test]
    fn leaving_the_bar_hides_it_after_a_delay_and_returning_cancels_that() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.on_move((5, 1), &l, HOT, true, now);
        c.on_move((5, l.bar_h + 40), &l, HOT, true, now);
        assert!(c.visible && c.hover.is_none());
        assert_eq!(c.wake_at(), Some(now + HIDE_DELAY));
        assert!(!c.tick(now + HIDE_DELAY / 2));
        // 回到条上：取消收起（但按钮悬停会挂上 tooltip 定时）
        c.on_move((5, 5), &l, HOT, true, now + HIDE_DELAY / 2);
        assert_eq!(c.hide_at, None);
        assert_eq!(c.wake_at(), Some(now + HIDE_DELAY / 2 + TIP_DELAY));
        // 到点触发的是悬停提示，工具栏仍保持可见
        assert!(c.tick(now + HIDE_DELAY * 2));
        assert!(c.visible && c.tip_shown);
        // 再离开并等到点
        c.on_move((5, l.bar_h + 40), &l, HOT, true, now + HIDE_DELAY * 2);
        assert!(c.tick(now + HIDE_DELAY * 4));
        assert!(!c.visible);
        assert_eq!(c.wake_at(), None);
    }

    #[test]
    fn leaving_the_window_hides_sooner() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.on_move((5, 1), &l, HOT, true, now);
        assert!(c.on_leave(now), "悬停状态被清掉要重绘");
        assert_eq!(c.wake_at(), Some(now + LEAVE_DELAY));
        assert!(c.tick(now + LEAVE_DELAY));
        // 已有更早的收起时刻就不推迟
        c.on_move((5, 1), &l, HOT, true, now);
        c.on_move((5, 200), &l, HOT, true, now);
        c.on_leave(now + Duration::from_millis(480));
        assert_eq!(c.wake_at(), Some(now + HIDE_DELAY));
    }

    #[test]
    fn the_wait_before_hiding_follows_the_setting() {
        // 没改过：就是设置里的默认值（两边不会各说各的）
        assert_eq!(HIDE_DELAY, Config::default().toolbar_hide_delay());
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        let long = Duration::from_millis(2000);
        c.set_hide_delay(long);
        c.on_move((5, 1), &l, HOT, true, now);
        c.on_move((5, l.bar_h + 40), &l, HOT, true, now);
        assert_eq!(c.wake_at(), Some(now + long));
        assert!(!c.tick(now + long - Duration::from_millis(1)));
        assert!(c.tick(now + long));
        assert!(!c.visible);
        // 0：指针一离开条，下一次检查就收
        c.set_hide_delay(Duration::ZERO);
        c.on_move((5, 1), &l, HOT, true, now);
        c.on_move((5, l.bar_h + 40), &l, HOT, true, now);
        assert_eq!(c.wake_at(), Some(now));
        assert!(c.tick(now));
    }

    #[test]
    fn leaving_the_window_never_waits_longer_than_the_setting() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        // 等待设得比“离开窗口”的默认等待还短：听设置的
        let short = Duration::from_millis(40);
        assert!(short < LEAVE_DELAY);
        c.set_hide_delay(short);
        c.on_move((5, 1), &l, HOT, true, now);
        c.on_leave(now);
        assert_eq!(c.wake_at(), Some(now + short));
        // 设得更长：离开窗口还是只等默认的那一小会儿
        c.tick(now + short);
        c.set_hide_delay(Duration::from_secs(3));
        c.on_move((5, 1), &l, HOT, true, now);
        c.on_leave(now);
        assert_eq!(c.wake_at(), Some(now + LEAVE_DELAY));
    }

    #[test]
    fn the_bar_stays_while_a_button_is_held() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.on_move((5, 1), &l, HOT, true, now);
        c.press(Action::Prev);
        c.on_move((5, 300), &l, HOT, true, now);
        assert!(!c.tick(now + HIDE_DELAY * 3));
        assert_eq!(c.release(), Some(Action::Prev));
        assert_eq!(c.release(), None);
        assert!(c.tick(now + HIDE_DELAY * 3));
    }

    #[test]
    fn revealing_shows_the_bar_for_a_while_then_it_hides_again() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let stay = Duration::from_secs(3);
        c.reveal_for(now, stay);
        assert!(c.visible);
        assert_eq!(c.wake_at(), Some(now + stay));
        assert!(!c.tick(now + stay / 2), "时间没到不收");
        assert!(c.tick(now + stay));
        assert!(!c.visible);
    }

    #[test]
    fn revealing_respects_the_edge_pop_setting_but_a_key_press_does_not() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        c.set_enabled(false);
        c.reveal_for(now, Duration::from_secs(3));
        assert!(
            !c.visible,
            "with the edge pop-up off, the transitional reveal stays quiet too"
        );
        c.reveal_keyed(now, Duration::from_secs(3));
        assert!(
            c.visible,
            "an explicit key press is deliberate, the setting does not apply"
        );
        assert!(c.tick(now + Duration::from_secs(3)));
    }

    #[test]
    fn revealing_forgets_the_old_hover_and_pressed_buttons_of_the_other_bar() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.on_move((5, 1), &l, HOT, true, now);
        c.press(Action::Prev);
        assert_eq!(c.hover, Some(Action::Prev));
        c.reveal_for(now, HIDE_DELAY);
        assert_eq!(c.hover, None);
        assert_eq!(c.release(), None);
    }

    #[test]
    fn a_pointer_resting_on_the_revealed_bar_keeps_it_open() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.reveal_for(now, Duration::from_secs(2));
        // 指针移到条上：取消定时收起（按钮悬停挂上 tooltip 定时）
        c.on_move((5, 5), &l, HOT, true, now + Duration::from_secs(1));
        assert_eq!(c.hide_at, None);
        assert!(c.tick(now + Duration::from_secs(60)));
        assert!(c.visible && c.tip_shown);
        // 离开条之后照常稍等片刻收起
        c.on_move(
            (5, l.bar_h + 40),
            &l,
            HOT,
            true,
            now + Duration::from_secs(61),
        );
        assert!(c.tick(now + Duration::from_secs(62)));
    }

    #[test]
    fn hovering_a_button_shows_tooltip_after_dwell_and_slides_immediately() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.on_move((5, 5), &l, HOT, true, now);
        assert!(!c.tip_shown);
        assert!(!c.tick(now + TIP_DELAY / 2));
        assert!(c.tick(now + TIP_DELAY));
        assert!(c.tip_shown);
        // Sliding onto the neighboring button keeps the tooltip live immediately.
        c.on_move((l.cells[1].x + 5, 5), &l, HOT, true, now + TIP_DELAY);
        assert_eq!(c.hover, Some(Action::Next));
        assert!(c.tip_shown);
        assert_eq!(c.tip_at, None);
        // Leaving the window hides the tooltip immediately.
        c.on_leave(now + TIP_DELAY);
        assert!(!c.tip_shown);
    }

    #[test]
    fn hit_is_only_available_while_visible() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        assert_eq!(c.hit((5, 5), &l), None);
        c.on_move((5, 1), &l, HOT, true, now);
        assert_eq!(c.hit((5, 5), &l), Some(Action::Prev));
        assert_eq!(c.hit((5, l.bar_h + 5), &l), None);
    }

    #[test]
    fn a_visible_bar_covers_its_whole_strip_buttons_or_not() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        let empty = l.cells.last().map_or(0, |cell| cell.x + cell.w) + 20;
        assert!(!c.covers((5, 5), &l), "没弹出来时它盖不住任何地方");
        c.on_move((5, 1), &l, HOT, true, now);
        assert!(c.covers((5, 5), &l));
        assert_eq!(c.hit((empty, 5), &l), None, "测试点要落在没有按钮的空白处");
        assert!(c.covers((empty, 5), &l), "空白处也盖着画面");
        assert!(!c.covers((5, l.bar_h), &l), "条下沿以下是画面");
    }

    #[test]
    fn a_pinned_bar_is_always_up_and_never_hides_by_itself() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.set_pinned(true);
        assert!(c.pinned() && c.visible);
        assert_eq!(c.wake_at(), None, "没有要收起的时刻，事件循环不必为它醒来");
        // 指针在窗口中部、离开窗口、过了很久：都不收
        c.on_move((300, 300), &l, HOT, true, now);
        assert_eq!(c.wake_at(), None);
        assert!(!c.on_leave(now));
        assert_eq!(c.wake_at(), None);
        assert!(!c.tick(now + Duration::from_secs(600)));
        assert!(c.visible);
        // 悬停与按下照常
        assert!(c.on_move((5, 5), &l, HOT, true, now));
        assert_eq!(c.hover, Some(Action::Prev));
        assert_eq!(c.hit((5, 5), &l), Some(Action::Prev));
        assert!(c.covers((300, 5), &l));
        c.press(Action::Prev);
        assert_eq!(c.release(), Some(Action::Prev));
    }

    #[test]
    fn a_pinned_bar_ignores_the_toolbar_setting_and_the_reveal_timer() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        // 设置里关了工具栏：看图时不弹，但钉住的编辑工具栏照样在
        c.set_enabled(false);
        c.set_pinned(true);
        assert!(c.visible && !c.enabled());
        c.set_enabled(false);
        assert!(c.visible, "钉住的不归这个设置管");
        // 进出编辑视图的“亮一下”对钉住的不起作用（它本来就亮着，也不能被定时收掉）
        c.reveal_for(now, Duration::from_secs(1));
        assert_eq!(c.wake_at(), None);
        assert!(!c.tick(now + Duration::from_secs(5)));
        assert!(c.visible);
    }

    #[test]
    fn unpinning_folds_the_bar_away_and_forgets_the_buttons_of_the_edit_set() {
        let (mut c, now) = (Chrome::default(), Instant::now());
        let l = lay();
        c.set_pinned(true);
        c.on_move((5, 5), &l, HOT, true, now);
        c.press(Action::Prev);
        assert_eq!(c.hover, Some(Action::Prev));
        c.set_pinned(false);
        assert!(!c.pinned() && !c.visible);
        assert_eq!((c.hover, c.release()), (None, None));
        // 放开之后又是平常的样子：碰顶边弹出，离开稍等收起
        assert!(c.on_move((300, 3), &l, HOT, true, now));
        assert!(c.visible);
        c.on_move((300, l.bar_h + 50), &l, HOT, true, now);
        assert_eq!(c.wake_at(), Some(now + HIDE_DELAY));
        assert!(c.tick(now + HIDE_DELAY));
    }
}
