//! 打开面板时窗口的腾挪：窗口得放得下面板，需要边看图边调的工具还要让图露在面板旁边，
//! 而且整个窗口不能伸出工作区之外；关面板时按记下的前后状态原样缩回去。

use crate::view::Rect;

/// 窗口的大小与左上角位置（像素）。
pub(super) type Placement = ((u32, u32), (i32, i32));

/// 为放下面板腾过地方：腾之前与腾之后的窗口状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Grown {
    pub from: Placement,
    pub to: Placement,
}

/// 窗口现在是 `now`：算出放得下面板（至少 `min`）、宽度尽量达到 `want_w`、
/// 且不伸出工作区 `wa` 的大小与位置。只会撑大，不会缩小；工作区放不下时以工作区为限。
/// 窗口绕自己的中心长大，窗口里居中的图在屏幕上就不动；碰到工作区边缘再往回挪。
pub(super) fn room_for(now: Placement, min: (u32, u32), want_w: u32, wa: Rect) -> Placement {
    let ((w, h), (x, y)) = now;
    // 想要的宽度受工作区限制，但面板自己的最小宽度优先（放不下面板就没法用）
    let new_w = w.max(want_w.min(wa.w.max(0.0) as u32)).max(min.0);
    let new_h = h.max(min.1);
    let x = i64::from(x) - (i64::from(new_w) - i64::from(w)) / 2;
    let y = i64::from(y) - (i64::from(new_h) - i64::from(h)) / 2;
    (
        (new_w, new_h),
        (inside(x, new_w, wa.x, wa.w), inside(y, new_h, wa.y, wa.h)),
    )
}

/// 把 `[pos, pos + len)` 挪进 `[lo, lo + room)`；放不下时贴着起点。
fn inside(pos: i64, len: u32, lo: f64, room: f64) -> i32 {
    let lo = lo.round() as i64;
    let hi = lo + room.round() as i64 - i64::from(len);
    let moved = if hi < lo { lo } else { pos.clamp(lo, hi) };
    moved.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    const WA: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1040.0,
    };
    const PANEL: (u32, u32) = (364, 351);

    #[test]
    fn a_window_that_already_fits_is_left_alone() {
        let now = ((800, 600), (100, 50));
        assert_eq!(room_for(now, PANEL, 0, WA), now);
        assert_eq!(room_for(now, PANEL, 500, WA), now);
    }

    #[test]
    fn small_windows_grow_to_the_panel_and_never_shrink() {
        let ((w, h), _) = room_for(((160, 120), (880, 460)), PANEL, 0, WA);
        assert_eq!((w, h), PANEL);
        let ((w, h), _) = room_for(((2000, 120), (0, 460)), PANEL, 0, WA);
        assert_eq!((w, h), (2000, 351));
    }

    #[test]
    fn the_picture_gets_room_beside_the_panel_up_to_the_work_area() {
        let ((w, _), _) = room_for(((160, 120), (100, 100)), PANEL, 900, WA);
        assert_eq!(w, 900);
        let ((w, _), _) = room_for(((160, 120), (100, 100)), PANEL, 5000, WA);
        assert_eq!(w, 1920);
    }

    #[test]
    fn the_panel_comes_first_when_the_work_area_is_tiny() {
        let tiny = Rect {
            x: 0.0,
            y: 0.0,
            w: 300.0,
            h: 200.0,
        };
        let ((w, h), pos) = room_for(((160, 120), (50, 50)), PANEL, 900, tiny);
        assert_eq!((w, h), PANEL);
        assert_eq!(pos, (0, 0));
    }

    #[test]
    fn the_window_grows_around_its_center_so_the_picture_stays_put() {
        let ((w, h), (x, y)) = room_for(((160, 120), (880, 460)), PANEL, 732, WA);
        assert_eq!((w, h), (732, 351));
        // 长大前后窗口中心一致（至多差 1 像素的取整）
        let before = (880 + 160 / 2, 460 + 120 / 2);
        let after = (x + w as i32 / 2, y + h as i32 / 2);
        assert!((before.0 - after.0).abs() <= 1 && (before.1 - after.1).abs() <= 1);
    }

    #[test]
    fn the_window_is_pulled_back_inside_the_work_area() {
        // 窗口贴着右下角：撑大后得往左上挪
        let (size, pos) = room_for(((160, 120), (1800, 950)), PANEL, 0, WA);
        assert_eq!(size, PANEL);
        assert_eq!(pos, (1920 - 364, 1040 - 351));
        // 在别的显示器上（工作区不从 0 开始）也一样
        let right = Rect {
            x: 1920.0,
            y: 0.0,
            w: 1280.0,
            h: 1024.0,
        };
        let (size, pos) = room_for(((160, 120), (3100, 10)), PANEL, 0, right);
        assert_eq!(size, PANEL);
        assert_eq!(pos, (3200 - 364, 0));
        // 本来就伸出去的窗口（比如挪到了屏幕外）也被拉回来
        let (_, pos) = room_for(((800, 600), (-300, -40)), PANEL, 0, WA);
        assert_eq!(pos, (0, 0));
    }

    #[test]
    fn a_window_bigger_than_the_work_area_sticks_to_its_corner_without_overflow() {
        let (size, pos) = room_for(((5000, 4000), (700, 700)), PANEL, 0, WA);
        assert_eq!(size, (5000, 4000));
        assert_eq!(pos, (0, 0));
        let (_, pos) = room_for(((100, 100), (i32::MAX, i32::MIN)), PANEL, 0, WA);
        assert_eq!(pos, (1920 - 364, 0));
    }
}
