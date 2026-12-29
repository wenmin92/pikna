//! 打开面板时窗口的腾挪：窗口得放得下面板，需要边看图边调的工具还要让图露在面板旁边，
//! 而且整个窗口不能伸出工作区之外；关面板时按记下的前后状态原样缩回去。
//! 画廊（整个窗口排成一面缩略图墙）也借这套办法把小窗口撑大、关掉时缩回。

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::Window;

use crate::view::Rect;

/// 窗口的大小与左上角位置（像素）。
pub(in crate::app) type Placement = ((u32, u32), (i32, i32));

/// 为放下面板腾过地方：腾之前与腾之后的窗口状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Grown {
    pub from: Placement,
    pub to: Placement,
}

/// 撤销一次腾挪要做的事：缩回的大小，以及要挪回的位置（不用挪是 `None`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct Undo {
    pub size: (u32, u32),
    pub at: Option<(i32, i32)>,
}

/// 撤销一次腾挪：`size`、`at` 是窗口此刻的大小与左上角位置（位置问不到是 `None`）。
/// 只撤销自己做过的：窗口大小还是腾完之后的样子才缩回原来的大小（用户改过大小就不管）；
/// 位置也还在腾完之后的地方、而且当初确实挪过，才挪回原位（用户挪过窗口就不管）。
/// 什么都不用做是 `None`。
pub(in crate::app) fn undo(g: Grown, size: (u32, u32), at: Option<(i32, i32)>) -> Option<Undo> {
    if size != g.to.0 {
        return None;
    }
    Some(Undo {
        size: g.from.0,
        at: (at == Some(g.to.1) && g.from.1 != g.to.1).then_some(g.from.1),
    })
}

/// 按 [`undo`] 的规矩把窗口缩回 `g.from`。
pub(in crate::app) fn shrink_back(win: &Window, g: Grown) {
    let size = win.inner_size();
    let at = win.outer_position().ok().map(|p| (p.x, p.y));
    if let Some(back) = undo(g, (size.width, size.height), at) {
        let _ = win.request_inner_size(PhysicalSize::new(back.size.0, back.size.1));
        if let Some((x, y)) = back.at {
            win.set_outer_position(PhysicalPosition::new(x, y));
        }
    }
}

/// 窗口现在是 `now`：算出放得下面板（至少 `min`）、宽度尽量达到 `want_w`、
/// 且不伸出工作区 `wa` 的大小与位置。只会撑大，不会缩小；工作区放不下时以工作区为限。
/// 窗口绕自己的中心长大，窗口里居中的图在屏幕上就不动；碰到工作区边缘再往回挪。
pub(in crate::app) fn room_for(
    now: Placement,
    min: (u32, u32),
    want_w: u32,
    wa: Rect,
) -> Placement {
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

/// 设置窗口一开始的宽与高（单位是字号）。
const SETTINGS_W_EM: f64 = 68.0;
const SETTINGS_H_EM: f64 = 46.0;

/// 设置窗口一开始多大（像素）：宽高各是 [`SETTINGS_W_EM`]、[`SETTINGS_H_EM`] 个字号，
/// 不超过工作区的九成，也不小于表单放得下的最小尺寸 `min`（工作区太小时，放得下表单优先）。
pub(super) fn settings_size(em: u32, min: (u32, u32), wa: Rect) -> (u32, u32) {
    let side = |units: f64, floor: u32, room: f64| -> u32 {
        let wanted = (units * f64::from(em)).round() as u32;
        wanted.min((room * 0.9).max(0.0) as u32).max(floor)
    };
    (
        side(SETTINGS_W_EM, min.0, wa.w),
        side(SETTINGS_H_EM, min.1, wa.h),
    )
}

/// Initial position of an independent tool window. `over` is the main window's outer
/// frame, `size` the tool window's outer frame, and `gap` the desired space between the
/// two windows. The right side is preferred; the left side is used when the right side
/// does not fit. If neither side fits, the roomier side wins and the panel overlaps the
/// main window only by the unavoidable amount. Vertically the window is centered on the
/// main window, then pulled back inside the work area.
pub(super) fn tool_window_pos(over: Placement, size: (u32, u32), gap: u32, wa: Rect) -> (i32, i32) {
    let ((ow, oh), (ox, oy)) = over;
    let (ox, oy) = (i64::from(ox), i64::from(oy));
    let (ow, oh) = (i64::from(ow), i64::from(oh));
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    let gap = i64::from(gap);
    let wa_left = wa.x.round() as i64;
    let wa_right = wa_left + wa.w.round() as i64;

    let right_x = ox + ow + gap;
    let left_x = ox - gap - w;
    let right_fits = right_x + w <= wa_right;
    let left_fits = left_x >= wa_left;
    let preferred_x = if right_fits {
        right_x
    } else if left_fits {
        left_x
    } else {
        let right_space = wa_right - (ox + ow + gap);
        let left_space = ox - gap - wa_left;
        if left_space > right_space {
            left_x
        } else {
            right_x
        }
    };
    let x = inside(preferred_x, size.0, wa.x, wa.w);
    let y = inside(oy + (oh - h) / 2, size.1, wa.y, wa.h);
    (x, y)
}

/// Initial position for a horizontal frameless tool strip (Snipaste-style): centered
/// horizontally on the main image window, placed just below it when there is room,
/// otherwise just above, otherwise tucked inside its bottom edge — always clamped
/// strictly inside the work area `wa`.
pub(super) fn tool_strip_pos(over: Placement, size: (u32, u32), gap: u32, wa: Rect) -> (i32, i32) {
    let ((ow, oh), (ox, oy)) = over;
    let (ox, oy) = (i64::from(ox), i64::from(oy));
    let (ow, oh) = (i64::from(ow), i64::from(oh));
    let (w, h) = (i64::from(size.0), i64::from(size.1));
    let gap = i64::from(gap);
    let wa_top = wa.y.round() as i64;
    let wa_bottom = wa_top + wa.h.round() as i64;

    let below_y = oy + oh + gap;
    let above_y = oy - gap - h;
    let inside_bottom_y = oy + oh - h - gap;
    let preferred_y = if below_y + h <= wa_bottom {
        below_y
    } else if above_y >= wa_top {
        above_y
    } else {
        inside_bottom_y
    };
    let x = inside(ox + (ow - w) / 2, size.0, wa.x, wa.w);
    let y = inside(preferred_y, size.1, wa.y, wa.h);
    (x, y)
}

/// Clamp a window's outer top-left position back inside the work area `wa` after a
/// dynamic resize (e.g. switching to a wider annotation sub-bar near a monitor edge).
pub(super) fn clamp_inside(at: (i32, i32), size: (u32, u32), wa: Rect) -> (i32, i32) {
    (
        inside(i64::from(at.0), size.0, wa.x, wa.w),
        inside(i64::from(at.1), size.1, wa.y, wa.h),
    )
}

/// 把 `size`（外框）大小的窗口居中放在 `over`（另一个窗口的外框：大小与左上角）上，
/// 再挪回工作区 `wa` 之内；放不下时贴着工作区的左上角。设置窗口就这样出现：
/// 正压在主窗口当中，但不会有半截在屏幕外面。
pub(super) fn centered_over(over: Placement, size: (u32, u32), wa: Rect) -> (i32, i32) {
    let ((ow, oh), (ox, oy)) = over;
    let x = i64::from(ox) + (i64::from(ow) - i64::from(size.0)) / 2;
    let y = i64::from(oy) + (i64::from(oh) - i64::from(size.1)) / 2;
    (inside(x, size.0, wa.x, wa.w), inside(y, size.1, wa.y, wa.h))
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
    fn the_settings_window_opens_dead_center_on_the_main_window() {
        // 主窗口 800×600，左上角 (100, 50)：外框 640×480 的窗口正压在它当中
        let at = centered_over(((800, 600), (100, 50)), (640, 480), WA);
        assert_eq!(at, (100 + (800 - 640) / 2, 50 + (600 - 480) / 2));
        // 比主窗口还大也居中（伸出主窗口，只要还在工作区里）
        let at = centered_over(((400, 300), (800, 400)), (640, 480), WA);
        assert_eq!(at, (800 - 120, 400 - 90));
    }

    #[test]
    fn the_settings_window_is_pulled_back_into_the_work_area() {
        // 主窗口贴着右下角：居中之后会伸出屏幕，挪回来
        let at = centered_over(((300, 200), (1700, 900)), (640, 480), WA);
        assert_eq!(at, (1920 - 640, 1040 - 480));
        // 主窗口有一部分在屏幕外面
        let at = centered_over(((300, 200), (-250, -150)), (640, 480), WA);
        assert_eq!(at, (0, 0));
        // 另一块显示器（工作区不从 0 开始）
        let right = Rect {
            x: 1920.0,
            y: 0.0,
            w: 1280.0,
            h: 1024.0,
        };
        let at = centered_over(((300, 200), (3000, 700)), (640, 480), right);
        assert_eq!(at, (3200 - 640, 1024 - 480));
        // 工作区比窗口还小：贴着左上角，不乱跑
        let tiny = Rect {
            x: 10.0,
            y: 20.0,
            w: 300.0,
            h: 200.0,
        };
        assert_eq!(
            centered_over(((800, 600), (0, 0)), (640, 480), tiny),
            (10, 20)
        );
        // 极端的坐标不会溢出
        let _ = centered_over(((u32::MAX, u32::MAX), (i32::MAX, i32::MIN)), (640, 480), WA);
    }

    #[test]
    fn the_settings_window_is_big_enough_but_fits_the_screen() {
        let min = (500, 300);
        // 字号 13：68×13 = 884，46×13 = 598
        assert_eq!(settings_size(13, min, WA), (884, 598));
        // 字号大了窗口跟着大，但不超过工作区的九成（1920×0.9、1040×0.9）
        assert_eq!(settings_size(20, min, WA), (1360, 920));
        assert_eq!(settings_size(26, min, WA), (1728, 936));
        // 工作区小：不超过九成
        let small = Rect {
            x: 0.0,
            y: 0.0,
            w: 800.0,
            h: 600.0,
        };
        assert_eq!(settings_size(13, min, small), (720, 540));
        // 九成还不够放下表单：表单优先
        assert_eq!(settings_size(13, (780, 580), small), (780, 580));
    }

    #[test]
    fn the_tool_window_prefers_the_right_side_of_the_main_window() {
        let at = tool_window_pos(((800, 600), (100, 50)), (360, 400), 8, WA);
        assert_eq!(at, (100 + 800 + 8, 50 + (600 - 400) / 2));
    }

    #[test]
    fn the_tool_window_uses_the_left_side_when_the_right_side_does_not_fit() {
        let at = tool_window_pos(((500, 600), (1500, 50)), (360, 400), 8, WA);
        assert_eq!(at, (1500 - 8 - 360, 50 + (600 - 400) / 2));
    }

    #[test]
    fn the_tool_window_overlaps_on_the_roomier_side_only_as_a_last_resort() {
        // Neither side has 500 px free; the left has 492 px against the right side's 412 px.
        let at = tool_window_pos(((1000, 600), (500, 50)), (500, 400), 8, WA);
        assert_eq!(at, (0, 50 + (600 - 400) / 2));
    }

    #[test]
    fn the_tool_window_still_prefers_the_right_side_when_both_sides_overlap_equally() {
        let wa = Rect {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 800.0,
        };
        // Both sides have only 190 px for a 200 px panel. Right remains the default;
        // clamping to the work area makes it overlap the main window by 10 px.
        let at = tool_window_pos(((600, 500), (200, 100)), (200, 300), 10, wa);
        assert_eq!(at, (1000 - 200, 100 + (500 - 300) / 2));
    }

    #[test]
    fn the_tool_window_is_pulled_back_inside_the_work_area_vertically() {
        let at = tool_window_pos(((800, 600), (100, 900)), (360, 400), 8, WA);
        assert_eq!(at, (100 + 800 + 8, 1040 - 400));
    }

    #[test]
    fn the_tool_window_placement_works_on_a_monitor_with_a_nonzero_origin() {
        let right = Rect {
            x: 1920.0,
            y: 100.0,
            w: 1280.0,
            h: 1024.0,
        };
        let at = tool_window_pos(((800, 600), (2000, 200)), (360, 400), 8, right);
        assert_eq!(at, (2000 + 800 + 8, 200 + (600 - 400) / 2));
    }

    #[test]
    fn a_tool_window_wider_than_the_work_area_sticks_to_the_work_area_edge() {
        let tiny = Rect {
            x: 30.0,
            y: 20.0,
            w: 300.0,
            h: 200.0,
        };
        let at = tool_window_pos(((800, 600), (100, 50)), (500, 400), 8, tiny);
        assert_eq!(at, (30, 20));
    }

    #[test]
    fn undoing_a_grow_puts_back_the_size_and_the_place() {
        let g = Grown {
            from: ((800, 600), (100, 50)),
            to: ((1200, 900), (0, 0)),
        };
        // 腾完之后没人动过：大小与位置都还原
        assert_eq!(
            undo(g, (1200, 900), Some((0, 0))),
            Some(Undo {
                size: (800, 600),
                at: Some((100, 50))
            })
        );
    }

    #[test]
    fn undoing_leaves_alone_what_the_user_changed_since() {
        let g = Grown {
            from: ((800, 600), (100, 50)),
            to: ((1200, 900), (0, 0)),
        };
        // 用户改过大小：什么都不动（包括位置）
        assert_eq!(undo(g, (1000, 900), Some((0, 0))), None);
        // 用户挪过窗口：缩回大小，位置不动
        let size_only = Some(Undo {
            size: (800, 600),
            at: None,
        });
        assert_eq!(undo(g, (1200, 900), Some((30, 20))), size_only);
        // 位置问不到：同样只缩大小
        assert_eq!(undo(g, (1200, 900), None), size_only);
    }

    #[test]
    fn undoing_does_not_move_a_window_that_never_moved() {
        // 窗口当初没有挪过（只是长高、长宽但左上角没变）：不必挪回
        let g = Grown {
            from: ((800, 600), (0, 0)),
            to: ((1200, 900), (0, 0)),
        };
        assert_eq!(
            undo(g, (1200, 900), Some((0, 0))),
            Some(Undo {
                size: (800, 600),
                at: None
            })
        );
    }

    #[test]
    fn a_window_bigger_than_the_work_area_sticks_to_its_corner_without_overflow() {
        let (size, pos) = room_for(((5000, 4000), (700, 700)), PANEL, 0, WA);
        assert_eq!(size, (5000, 4000));
        assert_eq!(pos, (0, 0));
        let (_, pos) = room_for(((100, 100), (i32::MAX, i32::MIN)), PANEL, 0, WA);
        assert_eq!(pos, (1920 - 364, 0));
    }

    #[test]
    fn horizontal_tool_strip_centers_below_main_window_and_clamps_on_resize() {
        // Plenty of room below: centered horizontally, gap below bottom edge.
        let at = tool_strip_pos(((960, 600), (480, 150)), (512, 72), 8, WA);
        assert_eq!(at, (480 + (960 - 512) / 2, 150 + 600 + 8));
        // Maximized main window touching bottom and top: tucks inside bottom edge.
        let at_max = tool_strip_pos(((1920, 1040), (0, 0)), (512, 72), 8, WA);
        assert_eq!(at_max, ((1920 - 512) / 2, 1040 - 72 - 8));
        // Widening a strip parked at the right monitor edge shifts it left so nothing clips off-screen.
        assert_eq!(clamp_inside((1408, 480), (573, 72), WA), (1920 - 573, 480));
        assert_eq!(clamp_inside((200, 480), (573, 72), WA), (200, 480));
    }
}
