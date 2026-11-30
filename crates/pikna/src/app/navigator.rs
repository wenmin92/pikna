//! 导航小窗的状态与指针处理（几何与绘制见 `crate::ui::navigator`）。
//!
//! 图比窗口大时，指针移到窗口右上角，小窗就弹出来；指针离开后稍等片刻收起。
//! 在小窗里按住左键拖动：图像跟着滚动，窗口范围的框跟着指针走；
//! 按住右键上下拖动：缩放（窗口大小不变，以窗口中心为不动点）。

use std::time::{Duration, Instant};

use pikna_raster::{Placement, Pyramid, Quality};

use super::{App, Drag, ToastKind};
use crate::keymap::Button;
use crate::ui::navigator::{self, Layout, Viewport, THUMB_BG};
use crate::ui::toolbar;
use crate::view::{self, View};

/// 指针离开小窗后多久收起（设置里没改时）。
const HIDE_DELAY: Duration = Duration::from_millis(400);
/// 指针离开窗口后多久收起。
const LEAVE_DELAY: Duration = Duration::from_millis(150);
/// 右键在小窗里上下拖多少像素，相当于滚轮一格（10%）。
const ZOOM_PX_PER_STEP: f64 = 8.0;

/// 按着小窗的哪个键。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grab {
    /// 左键：滚动图像。
    Scroll,
    /// 右键：缩放。`y` 是上一次处理时指针的纵坐标。
    Zoom { y: f64 },
}

#[derive(Default)]
pub(super) struct Navigator {
    shown: bool,
    /// 设置里改过的收起等待（`ui.navigator_delay`）；没改就是 [`HIDE_DELAY`]。
    hide_delay: Option<Duration>,
    hide_at: Option<Instant>,
    grab: Option<Grab>,
}

impl Navigator {
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// 设置里改指针离开小窗之后的等待（`ui.navigator_delay`）。只影响下一次离开：
    /// 已经在倒计时的收起时刻不动。
    pub fn set_hide_delay(&mut self, delay: Duration) {
        self.hide_delay = Some(delay);
    }

    /// 指针离开小窗后多久收起。
    fn hide_delay(&self) -> Duration {
        self.hide_delay.unwrap_or(HIDE_DELAY)
    }

    /// 指针离开窗口后多久收起：照例比离开小窗时短，但等待设得更短时听设置的。
    fn leave_delay(&self) -> Duration {
        LEAVE_DELAY.min(self.hide_delay())
    }

    pub fn grab(&self) -> Option<Grab> {
        self.grab
    }

    /// 指针移到 `pos`（窗口坐标）。`lay` 是此刻小窗该在的位置（没有就是不需要导航）；
    /// `reveal` 为假时（例如正在拖动图像）不会因为碰到右上角而弹出。返回外观是否变了。
    pub fn on_move(
        &mut self,
        pos: (i32, i32),
        lay: Option<&Layout>,
        reveal: bool,
        now: Instant,
    ) -> bool {
        let before = self.shown;
        let Some(lay) = lay else {
            self.cancel();
            return before;
        };
        if self.shown {
            if self.grab.is_some() || lay.near(pos) || lay.in_corner(pos) {
                self.hide_at = None;
            } else if self.hide_at.is_none() {
                self.hide_at = Some(now + self.hide_delay());
            }
        } else if reveal && lay.in_corner(pos) {
            self.shown = true;
            self.hide_at = None;
        }
        self.shown != before
    }

    /// 指针离开了窗口。
    pub fn on_leave(&mut self, now: Instant) {
        if self.shown && self.grab.is_none() {
            let due = now + self.leave_delay();
            self.hide_at = Some(self.hide_at.map_or(due, |t| t.min(due)));
        }
    }

    /// 到点收起（按着键的时候不收）。返回是否真的收起了。
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.grab.is_some() || !self.hide_at.is_some_and(|t| now >= t) {
            return false;
        }
        self.cancel();
        true
    }

    /// 需要在这个时刻被唤醒检查一次。
    pub fn wake_at(&self) -> Option<Instant> {
        match self.grab {
            Some(Grab::Scroll | Grab::Zoom { .. }) => None,
            None => self.hide_at,
        }
    }

    /// 立刻收起，放开按着的键。
    pub fn cancel(&mut self) {
        self.shown = false;
        self.hide_at = None;
        self.grab = None;
    }

    /// 在小窗上按下 `button`（`y` 是指针的纵坐标）。小窗没弹出、或这个键小窗用不上时返回假。
    pub fn press(&mut self, button: Button, y: f64) -> bool {
        if !self.shown {
            return false;
        }
        self.grab = match button {
            Button::Left => Some(Grab::Scroll),
            Button::Right => Some(Grab::Zoom { y }),
            Button::Middle | Button::Back | Button::Forward => return false,
        };
        self.hide_at = None;
        true
    }

    /// 松开 `button`；它正是按着小窗的那个键时返回真。
    pub fn release(&mut self, button: Button) -> bool {
        match (self.grab, button) {
            (Some(Grab::Scroll), Button::Left) | (Some(Grab::Zoom { .. }), Button::Right) => {
                self.grab = None;
                true
            }
            (
                Some(Grab::Scroll | Grab::Zoom { .. }),
                Button::Left | Button::Right | Button::Middle | Button::Back | Button::Forward,
            )
            | (
                None,
                Button::Left | Button::Right | Button::Middle | Button::Back | Button::Forward,
            ) => false,
        }
    }

    /// 缩放拖动时记下指针现在的纵坐标，下一次从这里算起。
    fn track_zoom(&mut self, y: f64) {
        if let Some(Grab::Zoom { y: last }) = &mut self.grab {
            *last = y;
        }
    }
}

/// 小窗这一帧要画的东西。
pub(super) struct NavPaint {
    pub lay: Layout,
    pub vp: Viewport,
    pub thumb: Vec<u32>,
}

/// 把图像缩成 `lay` 大小的不透明缩略图（用金字塔里合适的一级，很快）。
fn thumbnail(pyr: &Pyramid, lay: &Layout) -> Vec<u32> {
    let mut px = vec![THUMB_BG; lay.w * lay.h];
    let place = Placement {
        ox: 0.0,
        oy: 0.0,
        zoom: lay.scale,
    };
    pikna_raster::draw(&mut px, lay.w, lay.h, pyr, place, Quality::Good);
    px
}

impl App {
    /// 小窗此刻该在的位置。设置里关了（`ui.navigator`）、对话框、菜单、提问、编辑面板开着，
    /// 或没有图像时都不弹。
    fn nav_layout(&self) -> Option<Layout> {
        if !self.navigator_on
            || self.tool.is_some()
            || self.modal.is_some()
            || self.popup.is_some()
            || self.dialog_open()
            || self.error.is_some()
        {
            return None;
        }
        let (win, pic) = (self.window.as_ref()?, self.pic.as_ref()?);
        let s = win.inner_size();
        let em = self.em();
        navigator::layout(
            (s.width as usize, s.height as usize),
            pic.size(),
            self.view.zoom,
            em,
            toolbar::bar_height(em),
        )
    }

    /// 指针在已经弹出的小窗上（小窗没弹出时，那块地方还是画面）。
    pub(super) fn pointer_on_nav(&self) -> bool {
        let pos = (self.cursor.0 as i32, self.cursor.1 as i32);
        self.nav.shown() && self.nav_layout().is_some_and(|lay| lay.contains(pos))
    }

    /// 缩放、换图、改窗口大小之后，图可能不再需要导航：别让过时的小窗留在那里。
    pub(super) fn nav_validate(&mut self) {
        if self.nav.shown() && self.nav_layout().is_none() {
            self.nav.cancel();
        }
    }

    /// 指针移动：更新小窗的显隐；小窗被按着时，让图像跟着滚动或缩放。
    /// 返回真表示这次移动归小窗，图像本身的拖动不再处理。
    pub(super) fn nav_moved(&mut self) -> bool {
        let lay = self.nav_layout();
        let pos = (self.cursor.0 as i32, self.cursor.1 as i32);
        let panning = matches!(self.drag, Drag::Panning { .. } | Drag::Zooming { .. });
        if self
            .nav
            .on_move(pos, lay.as_ref(), !panning, Instant::now())
        {
            self.request_redraw();
        }
        let (Some(grab), Some(lay)) = (self.nav.grab(), lay) else {
            return false;
        };
        match grab {
            Grab::Scroll => self.nav_scroll(&lay),
            Grab::Zoom { y } => self.nav_zoom(y),
        }
        true
    }

    /// 在小窗上按下鼠标键：开始拖动并返回真，这一下不再交给别的处理。
    pub(super) fn nav_pressed(&mut self, button: Button) -> bool {
        let Some(lay) = self.nav_layout() else {
            return false;
        };
        let pos = (self.cursor.0 as i32, self.cursor.1 as i32);
        if !lay.contains(pos) || !self.nav.press(button, self.cursor.1) {
            return false;
        }
        // 点在哪儿，就把哪儿移到窗口中央
        if self.nav.grab() == Some(Grab::Scroll) {
            self.nav_scroll(&lay);
        }
        true
    }

    /// 松开鼠标键：结束小窗上的拖动并返回真。
    pub(super) fn nav_released(&mut self, button: Button) -> bool {
        if !self.nav.release(button) {
            return false;
        }
        self.schedule_hq();
        true
    }

    fn nav_scroll(&mut self, lay: &Layout) {
        let (Some(win), Some(img)) = (self.window.as_ref(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let s = win.inner_size();
        let win_size = (s.width as f64, s.height as f64);
        let next = navigator::center_on(&self.view, self.cursor, win_size, img, lay);
        self.apply_nav_view(next);
    }

    /// 窗口大小不变，以窗口中心为不动点缩放：往上拖放大，往下拖缩小。
    fn nav_zoom(&mut self, last_y: f64) {
        let (Some(win), Some(img)) = (self.window.as_ref(), self.pic.as_ref().map(|p| p.size()))
        else {
            return;
        };
        let steps = (last_y - self.cursor.1) / ZOOM_PX_PER_STEP;
        if steps == 0.0 {
            return;
        }
        self.nav.track_zoom(self.cursor.1);
        let s = win.inner_size();
        let win_size = (s.width as f64, s.height as f64);
        let mut next = self.view;
        let target = view::step_zoom_by(next.zoom, steps, self.zoom_factor);
        next.zoom_about((win_size.0 / 2.0, win_size.1 / 2.0), target, img, win_size);
        self.apply_nav_view(next);
        self.toast(ToastKind::Zoom);
    }

    fn apply_nav_view(&mut self, next: View) {
        if next == self.view {
            return;
        }
        self.view = next;
        self.view_pristine = false;
        self.quality = Quality::Fast;
        self.request_redraw();
        self.schedule_hq();
    }

    /// 小窗这一帧要画的东西；没弹出就是 `None`。
    pub(super) fn nav_paint(&self) -> Option<NavPaint> {
        if !self.nav.shown() {
            return None;
        }
        let lay = self.nav_layout()?;
        let pic = self.pic.as_ref()?;
        let s = self.window.as_ref()?.inner_size();
        let frame = self.frame.min(pic.frames.len() - 1);
        let vp = navigator::viewport(
            &self.view,
            (s.width as f64, s.height as f64),
            pic.size(),
            &lay,
        );
        Some(NavPaint {
            lay,
            vp,
            thumb: thumbnail(&pic.frames[frame].pyr, &lay),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const EM: u32 = 14;

    fn lay() -> Layout {
        navigator::layout((800, 600), (4000.0, 3000.0), 1.0, EM, 36)
            .expect("图比窗口大，应该有小窗")
    }

    /// 窗口右上角的触发区里的一点。
    const CORNER: (i32, i32) = (795, 5);
    /// 窗口中部。
    const MIDDLE: (i32, i32) = (300, 300);

    fn shown(now: Instant) -> Navigator {
        let mut n = Navigator::default();
        n.on_move(CORNER, Some(&lay()), true, now);
        assert!(n.shown());
        n
    }

    #[test]
    fn reaching_the_corner_reveals_the_navigator() {
        let (mut n, now, l) = (Navigator::default(), Instant::now(), lay());
        assert!(!n.on_move(MIDDLE, Some(&l), true, now), "窗口中部不触发");
        assert!(!n.shown());
        assert!(n.on_move(CORNER, Some(&l), true, now), "弹出算外观变了");
        assert!(n.shown());
        assert!(
            !n.on_move((796, 6), Some(&l), true, now),
            "已经弹出，再动不算变化"
        );
    }

    #[test]
    fn dragging_the_picture_across_the_corner_does_not_reveal_it() {
        let (mut n, now, l) = (Navigator::default(), Instant::now(), lay());
        assert!(!n.on_move(CORNER, Some(&l), false, now));
        assert!(!n.shown());
    }

    #[test]
    fn nothing_to_show_when_the_picture_fits() {
        let (mut n, now) = (Navigator::default(), Instant::now());
        assert!(!n.on_move(CORNER, None, true, now));
        assert!(!n.shown());
    }

    #[test]
    fn it_goes_away_the_moment_the_picture_no_longer_needs_it() {
        let (mut n, now) = (shown(Instant::now()), Instant::now());
        assert!(n.on_move(CORNER, None, true, now), "收起算外观变了");
        assert!(!n.shown());
        // 按着键的时候图变得放得下：拖动也随之结束
        let mut n = shown(now);
        assert!(n.press(Button::Left, 5.0));
        n.on_move(CORNER, None, true, now);
        assert_eq!(n.grab(), None);
    }

    #[test]
    fn it_stays_near_the_navigator_and_hides_after_a_delay_away_from_it() {
        let (now, l) = (Instant::now(), lay());
        let mut n = shown(now);
        let inside = (l.x + 5, l.y + 5);
        n.on_move(inside, Some(&l), true, now);
        assert_eq!(n.wake_at(), None, "在小窗上不收");
        n.on_move(MIDDLE, Some(&l), true, now);
        assert_eq!(n.wake_at(), Some(now + HIDE_DELAY));
        assert!(!n.tick(now + HIDE_DELAY / 2));
        // 回到小窗上：取消收起
        n.on_move(inside, Some(&l), true, now + HIDE_DELAY / 2);
        assert_eq!(n.wake_at(), None);
        assert!(!n.tick(now + HIDE_DELAY * 2));
        // 再走开并等到点
        n.on_move(MIDDLE, Some(&l), true, now + HIDE_DELAY * 2);
        assert!(n.tick(now + HIDE_DELAY * 4));
        assert!(!n.shown());
        assert_eq!(n.wake_at(), None);
    }

    #[test]
    fn the_wait_before_hiding_follows_the_setting() {
        // 没改过：就是设置里的默认值（两边不会各说各的）
        assert_eq!(HIDE_DELAY, Config::default().navigator_hide_delay());
        let (now, l) = (Instant::now(), lay());
        let long = Duration::from_millis(2500);
        let mut n = shown(now);
        n.set_hide_delay(long);
        n.on_move(MIDDLE, Some(&l), true, now);
        assert_eq!(n.wake_at(), Some(now + long));
        assert!(!n.tick(now + long - Duration::from_millis(1)));
        assert!(n.tick(now + long));
        // 0：指针一离开，下一次检查就收
        let mut n = shown(now);
        n.set_hide_delay(Duration::ZERO);
        n.on_move(MIDDLE, Some(&l), true, now);
        assert_eq!(n.wake_at(), Some(now));
        assert!(n.tick(now));
        // 离开窗口：等待设得比默认的“离开窗口”还短时听设置的，更长时还是那一小会儿
        let (short, longer) = (Duration::from_millis(30), Duration::from_secs(3));
        assert!(short < LEAVE_DELAY);
        let mut n = shown(now);
        n.set_hide_delay(short);
        n.on_leave(now);
        assert_eq!(n.wake_at(), Some(now + short));
        let mut n = shown(now);
        n.set_hide_delay(longer);
        n.on_leave(now);
        assert_eq!(n.wake_at(), Some(now + LEAVE_DELAY));
    }

    #[test]
    fn staying_in_the_corner_keeps_it_up() {
        let (now, l) = (Instant::now(), lay());
        let mut n = shown(now);
        n.on_move((790, 20), Some(&l), true, now);
        assert_eq!(n.wake_at(), None);
    }

    #[test]
    fn leaving_the_window_hides_sooner_but_never_while_a_key_is_held() {
        let (now, l) = (Instant::now(), lay());
        let mut n = shown(now);
        n.on_leave(now);
        assert_eq!(n.wake_at(), Some(now + LEAVE_DELAY));
        // 已有更早的收起时刻就不推迟
        let mut n = shown(now);
        n.on_move(MIDDLE, Some(&l), true, now);
        n.on_leave(now + Duration::from_millis(350));
        assert_eq!(n.wake_at(), Some(now + HIDE_DELAY));
        // 按着键时指针拖出窗口：不收
        let mut n = shown(now);
        assert!(n.press(Button::Left, 0.0));
        n.on_leave(now);
        assert_eq!(n.wake_at(), None);
        assert!(!n.tick(now + HIDE_DELAY * 10));
        assert!(n.shown());
    }

    #[test]
    fn only_left_and_right_grab_it_and_only_while_shown() {
        let now = Instant::now();
        let mut n = Navigator::default();
        assert!(!n.press(Button::Left, 0.0), "没弹出就不接");
        let mut n = shown(now);
        for other in [Button::Middle, Button::Back, Button::Forward] {
            assert!(!n.press(other, 0.0));
            assert_eq!(n.grab(), None);
        }
        assert!(n.press(Button::Left, 0.0));
        assert_eq!(n.grab(), Some(Grab::Scroll));
        assert!(n.release(Button::Left));
        assert!(n.press(Button::Right, 42.0));
        assert_eq!(n.grab(), Some(Grab::Zoom { y: 42.0 }));
    }

    #[test]
    fn releasing_some_other_key_does_not_end_the_drag() {
        let now = Instant::now();
        let mut n = shown(now);
        assert!(n.press(Button::Left, 0.0));
        assert!(!n.release(Button::Right));
        assert!(!n.release(Button::Middle));
        assert_eq!(n.grab(), Some(Grab::Scroll));
        assert!(n.release(Button::Left));
        assert!(!n.release(Button::Left), "已经松开了");
        let mut n = shown(now);
        assert!(n.press(Button::Right, 1.0));
        assert!(!n.release(Button::Left));
        assert!(n.release(Button::Right));
    }

    #[test]
    fn zoom_drag_remembers_where_it_was_last_handled() {
        let mut n = shown(Instant::now());
        assert!(n.press(Button::Right, 100.0));
        n.track_zoom(90.0);
        assert_eq!(n.grab(), Some(Grab::Zoom { y: 90.0 }));
        // 滚动拖动里调用也没有副作用
        let mut n = shown(Instant::now());
        assert!(n.press(Button::Left, 100.0));
        n.track_zoom(90.0);
        assert_eq!(n.grab(), Some(Grab::Scroll));
    }

    #[test]
    fn pressing_cancels_a_pending_hide() {
        let (now, l) = (Instant::now(), lay());
        let mut n = shown(now);
        n.on_move(MIDDLE, Some(&l), true, now);
        assert!(n.wake_at().is_some());
        assert!(n.press(Button::Left, 0.0));
        assert_eq!(n.wake_at(), None);
    }

    #[test]
    fn thumbnail_has_the_layout_size_and_shows_the_picture() {
        // 40×30 的小图放大 10 倍显示在 200×150 的窗口里：比窗口大，有小窗
        let l = navigator::layout((200, 150), (40.0, 30.0), 10.0, EM, 36).expect("有小窗");
        let base = pikna_raster::Bitmap::from_rgb8(40, 30, &[200u8; 40 * 30 * 3]);
        let px = thumbnail(&Pyramid::new(base), &l);
        assert_eq!(px.len(), l.w * l.h);
        // 图像整幅铺满：中间是图像的灰（0xC8），不是兜底的底色
        let mid = px[(l.h / 2) * l.w + l.w / 2];
        assert_eq!(mid & 0xFF, 200, "{mid:#X}");
    }
}
