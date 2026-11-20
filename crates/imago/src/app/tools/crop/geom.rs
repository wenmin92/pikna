//! 裁剪选区的几何：在图像像素坐标里拖出、移动、缩放矩形，可保持宽高比，永远不出图。
//!
//! 全是不依赖窗口的纯函数；指针位置用图像坐标（可以落在图外，会被夹回来）。

/// 选区：图像像素坐标里的矩形（半开区间），宽高至少为 1。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Sel {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Sel {
    pub fn full(img: (usize, usize)) -> Sel {
        Sel {
            x: 0,
            y: 0,
            w: img.0,
            h: img.1,
        }
    }

    pub fn right(self) -> usize {
        self.x + self.w
    }

    pub fn bottom(self) -> usize {
        self.y + self.h
    }

    fn center(self) -> (f64, f64) {
        (
            self.x as f64 + self.w as f64 / 2.0,
            self.y as f64 + self.h as f64 / 2.0,
        )
    }
}

/// 被拖动的边：单边是边中点的句柄，两边是角上的句柄。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// 宽高比的选项。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Ratio {
    Free,
    /// 与原图相同。
    Original,
    Fixed(u32, u32),
}

impl Ratio {
    /// 宽 / 高；自由比例是 `None`。`portrait` 把比例倒过来（4:3 → 3:4）。
    pub fn value(self, img: (usize, usize), portrait: bool) -> Option<f64> {
        let r = match self {
            Ratio::Free => return None,
            Ratio::Original => img.0 as f64 / img.1 as f64,
            Ratio::Fixed(w, h) => f64::from(w) / f64::from(h),
        };
        Some(if portrait { 1.0 / r } else { r })
    }
}

/// 一维：把 `a`、`b`（先后不限）取整后夹进 `[0, max]`，得到 `[lo, hi)`，长度至少 1。
fn span(a: f64, b: f64, max: usize) -> (usize, usize) {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let lo = lo.round().clamp(0.0, (max.max(1) - 1) as f64) as usize;
    let hi = hi.round().clamp((lo + 1) as f64, max.max(lo + 1) as f64) as usize;
    (lo, hi)
}

/// 自由比例：从 `anchor` 拖到 `to` 围出的矩形。
fn drag_free(anchor: (f64, f64), to: (f64, f64), img: (usize, usize)) -> Sel {
    let (x0, x1) = span(anchor.0, to.0, img.0);
    let (y0, y1) = span(anchor.1, to.1, img.1);
    Sel {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// 固定比例：从 `anchor` 朝 `to` 的方向长出一个刚好盖住指针的框，受图像边界限制。
fn drag_ratio(anchor: (f64, f64), to: (f64, f64), img: (usize, usize), r: f64) -> Sel {
    let ax = anchor.0.round().clamp(0.0, img.0 as f64) as usize;
    let ay = anchor.1.round().clamp(0.0, img.1 as f64) as usize;
    // 朝哪边长；那边没有地方就掉头
    let mut grow_right = to.0 >= ax as f64;
    if (grow_right && ax == img.0) || (!grow_right && ax == 0) {
        grow_right = !grow_right;
    }
    let mut grow_down = to.1 >= ay as f64;
    if (grow_down && ay == img.1) || (!grow_down && ay == 0) {
        grow_down = !grow_down;
    }
    let room_w = if grow_right { img.0 - ax } else { ax };
    let room_h = if grow_down { img.1 - ay } else { ay };
    let (dx, dy) = ((to.0 - ax as f64).abs(), (to.1 - ay as f64).abs());
    // 盖住指针的最小框，再按剩余空间缩小
    let want = dx.max(dy * r);
    let (w, h) = fit_in(want, r, room_w, room_h);
    Sel {
        x: if grow_right { ax } else { ax - w },
        y: if grow_down { ay } else { ay - h },
        w,
        h,
    }
}

/// 比例为 `r` 的框，宽想要 `want`，限定在 `room_w`×`room_h` 之内：（宽，高），都至少 1。
fn fit_in(want: f64, r: f64, room_w: usize, room_h: usize) -> (usize, usize) {
    let room_w = room_w.max(1);
    let room_h = room_h.max(1);
    let mut w = (want.round() as usize).clamp(1, room_w);
    let mut h = ((w as f64 / r).round() as usize).max(1);
    if h > room_h {
        h = room_h;
        w = (((h as f64) * r).round() as usize).clamp(1, room_w);
    }
    (w, h)
}

/// 在图里重新拉出一个选区：固定住的点 `anchor` 与 `to` 之间。
pub(super) fn drag_new(
    anchor: (f64, f64),
    to: (f64, f64),
    img: (usize, usize),
    ratio: Option<f64>,
) -> Sel {
    match ratio {
        None => drag_free(anchor, to, img),
        Some(r) => drag_ratio(anchor, to, img, r),
    }
}

/// 拖动选区的某几条边（句柄）。`start` 是按下时的选区。
pub(super) fn drag_edges(
    start: Sel,
    e: Edges,
    to: (f64, f64),
    img: (usize, usize),
    ratio: Option<f64>,
) -> Sel {
    let horizontal = e.left || e.right;
    let vertical = e.top || e.bottom;
    if horizontal && vertical {
        // 角：对角点固定不动
        let anchor = (
            if e.left { start.right() } else { start.x } as f64,
            if e.top { start.bottom() } else { start.y } as f64,
        );
        return drag_new(anchor, to, img, ratio);
    }
    let Some(r) = ratio else {
        return drag_edge_free(start, e, to, img);
    };
    // 固定比例的单边：被拖的那一维决定大小，另一维按比例跟着变并以原中心居中
    let mut s = start;
    if horizontal {
        let (x0, x1) = edge_span(start.x, start.right(), e.left, to.0, img.0);
        let (w, h) = fit_in((x1 - x0) as f64, r, x1 - x0, img.1);
        s.w = w;
        s.h = h;
        s.x = if e.left { x1 - w } else { x0 };
        s.y = centered(start.center().1, h, img.1);
    } else {
        let (y0, y1) = edge_span(start.y, start.bottom(), e.top, to.1, img.1);
        // 比例是宽/高：由高度求宽度
        let (h, w) = fit_in((y1 - y0) as f64, 1.0 / r, y1 - y0, img.0);
        s.w = w;
        s.h = h;
        s.y = if e.top { y1 - h } else { y0 };
        s.x = centered(start.center().0, w, img.0);
    }
    s
}

/// 一条边被拖到 `to` 之后，这一维的新区间：另一条边不动，至少留 1 像素。
fn edge_span(lo: usize, hi: usize, moving_lo: bool, to: f64, max: usize) -> (usize, usize) {
    if moving_lo {
        let new_lo = to.round().clamp(0.0, (hi - 1) as f64) as usize;
        (new_lo, hi)
    } else {
        let new_hi = to.round().clamp((lo + 1) as f64, max as f64) as usize;
        (lo, new_hi)
    }
}

fn drag_edge_free(start: Sel, e: Edges, to: (f64, f64), img: (usize, usize)) -> Sel {
    let (mut x0, mut x1) = (start.x, start.right());
    let (mut y0, mut y1) = (start.y, start.bottom());
    if e.left || e.right {
        (x0, x1) = edge_span(start.x, start.right(), e.left, to.0, img.0);
    }
    if e.top || e.bottom {
        (y0, y1) = edge_span(start.y, start.bottom(), e.top, to.1, img.1);
    }
    Sel {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

/// 长 `len` 的一段以 `center` 为中心放进 `[0, max]`：返回起点，必要时贴边。
fn centered(center: f64, len: usize, max: usize) -> usize {
    let start = (center - len as f64 / 2.0).round();
    start.clamp(0.0, max.saturating_sub(len) as f64) as usize
}

/// 整体平移 `(dx, dy)` 个像素，不出图。
pub(super) fn moved(start: Sel, dx: f64, dy: f64, img: (usize, usize)) -> Sel {
    let shift = |pos: usize, d: f64, len: usize, max: usize| {
        (pos as f64 + d)
            .round()
            .clamp(0.0, max.saturating_sub(len) as f64) as usize
    };
    Sel {
        x: shift(start.x, dx, start.w, img.0),
        y: shift(start.y, dy, start.h, img.1),
        ..start
    }
}

/// 在 `sel` 里取比例为 `ratio` 的最大一块，中心不动。
pub(super) fn fit_ratio(sel: Sel, ratio: f64, img: (usize, usize)) -> Sel {
    let (w, h) = if sel.w as f64 / sel.h as f64 > ratio {
        // 选区偏宽：高度不变，宽度收窄
        fit_in(sel.h as f64 * ratio, ratio, sel.w, sel.h)
    } else {
        fit_in(sel.w as f64, ratio, sel.w, sel.h)
    };
    let (cx, cy) = sel.center();
    Sel {
        x: centered(cx, w, img.0),
        y: centered(cy, h, img.1),
        w,
        h,
    }
}

/// 左边挪到 `x`（右边不动，宽度随之变）；有比例时高度跟着变。
pub(super) fn with_left(sel: Sel, x: usize, img: (usize, usize), ratio: Option<f64>) -> Sel {
    let edges = Edges {
        left: true,
        ..Edges::default()
    };
    drag_edges(sel, edges, (x as f64, 0.0), img, ratio)
}

/// 上边挪到 `y`（下边不动，高度随之变）；有比例时宽度跟着变。
pub(super) fn with_top(sel: Sel, y: usize, img: (usize, usize), ratio: Option<f64>) -> Sel {
    let edges = Edges {
        top: true,
        ..Edges::default()
    };
    drag_edges(sel, edges, (0.0, y as f64), img, ratio)
}

/// 宽改成 `w`：左上角不动，右边出图就收窄；有比例时高度跟着变。
pub(super) fn with_width(sel: Sel, w: usize, img: (usize, usize), ratio: Option<f64>) -> Sel {
    let room_w = img.0 - sel.x;
    let w = w.clamp(1, room_w);
    match ratio {
        None => Sel { w, ..sel },
        Some(r) => {
            let (w, h) = fit_in(w as f64, r, room_w, img.1 - sel.y);
            Sel { w, h, ..sel }
        }
    }
}

/// 高改成 `h`：左上角不动，下边出图就收窄；有比例时宽度跟着变。
pub(super) fn with_height(sel: Sel, h: usize, img: (usize, usize), ratio: Option<f64>) -> Sel {
    let room_h = img.1 - sel.y;
    let h = h.clamp(1, room_h);
    match ratio {
        None => Sel { h, ..sel },
        Some(r) => {
            // 由高度定宽度：对“高×(1/r)”的竖版问题求解
            let (h, w) = fit_in(h as f64, 1.0 / r, room_h, img.0 - sel.x);
            Sel { w, h, ..sel }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMG: (usize, usize) = (200, 100);

    fn inside(s: Sel) -> bool {
        s.w >= 1 && s.h >= 1 && s.right() <= IMG.0 && s.bottom() <= IMG.1
    }

    fn ratio_of(s: Sel) -> f64 {
        s.w as f64 / s.h as f64
    }

    /// 取整带来的比例误差不超过半个像素折算的量。
    fn near_ratio(s: Sel, r: f64) -> bool {
        let tol = 0.5 / s.h.min(s.w) as f64 * r.max(1.0 / r) + 1e-9;
        (ratio_of(s) - r).abs() <= tol * 2.0
    }

    #[test]
    fn dragging_a_free_box_orders_and_rounds_the_corners() {
        let s = drag_new((10.4, 20.4), (50.6, 60.6), IMG, None);
        assert_eq!(
            s,
            Sel {
                x: 10,
                y: 20,
                w: 41,
                h: 41
            }
        );
        // 反方向拖，结果一样
        assert_eq!(drag_new((50.6, 60.6), (10.4, 20.4), IMG, None), s);
    }

    #[test]
    fn dragging_outside_the_image_clamps_to_it() {
        let s = drag_new((-30.0, -30.0), (500.0, 500.0), IMG, None);
        assert_eq!(s, Sel::full(IMG));
        let s = drag_new((150.0, 50.0), (900.0, 50.0), IMG, None);
        assert_eq!((s.x, s.right()), (150, 200));
        assert!(inside(s));
    }

    #[test]
    fn a_click_without_movement_still_leaves_a_one_pixel_box() {
        let s = drag_new((30.0, 30.0), (30.0, 30.0), IMG, None);
        assert_eq!((s.w, s.h), (1, 1));
        // 贴着右下角也不会出图
        let s = drag_new((200.0, 100.0), (200.0, 100.0), IMG, None);
        assert!(inside(s), "{s:?}");
        assert_eq!((s.w, s.h), (1, 1));
    }

    #[test]
    fn fixed_ratio_box_covers_the_pointer_and_keeps_the_ratio() {
        let s = drag_new((20.0, 20.0), (80.0, 30.0), IMG, Some(1.0));
        // 宽 60 比高 10 大：按宽取，正方形
        assert_eq!((s.x, s.y, s.w, s.h), (20, 20, 60, 60));
        let s = drag_new((20.0, 20.0), (30.0, 70.0), IMG, Some(1.0));
        assert_eq!((s.w, s.h), (50, 50));
        let s = drag_new((20.0, 20.0), (100.0, 80.0), IMG, Some(16.0 / 9.0));
        assert!(near_ratio(s, 16.0 / 9.0), "{s:?}");
    }

    #[test]
    fn fixed_ratio_box_stops_at_the_image_edge_and_stays_in_ratio() {
        // 向右下拖出图外：宽高一起收到放得下为止
        let s = drag_new((150.0, 50.0), (400.0, 400.0), IMG, Some(1.0));
        assert!(inside(s), "{s:?}");
        assert_eq!((s.w, s.h), (50, 50));
        // 向左上拖
        let s = drag_new((30.0, 30.0), (-50.0, -50.0), IMG, Some(1.0));
        assert_eq!((s.x, s.y, s.w, s.h), (0, 0, 30, 30));
    }

    #[test]
    fn a_fixed_ratio_anchor_in_the_corner_grows_the_other_way() {
        let s = drag_new((200.0, 100.0), (260.0, 140.0), IMG, Some(2.0));
        assert!(inside(s), "{s:?}");
        assert!(s.w > 1 && s.h > 1);
    }

    #[test]
    fn fixed_ratio_boxes_are_always_inside_for_many_pointer_positions() {
        for r in [0.25, 0.5, 1.0, 4.0 / 3.0, 16.0 / 9.0, 3.0] {
            for ax in [0.0, 1.0, 77.0, 199.0, 200.0, -5.0, 240.0] {
                for ay in [0.0, 1.0, 50.0, 99.0, 100.0, -5.0, 140.0] {
                    for tx in [-20.0, 0.0, 33.3, 100.0, 199.0, 200.0, 260.0] {
                        for ty in [-20.0, 0.0, 12.2, 60.0, 99.0, 100.0, 160.0] {
                            let s = drag_new((ax, ay), (tx, ty), IMG, Some(r));
                            assert!(inside(s), "r={r} {:?}->{:?}: {s:?}", (ax, ay), (tx, ty));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn moving_keeps_the_size_and_stops_at_the_edges() {
        let start = Sel {
            x: 50,
            y: 20,
            w: 40,
            h: 30,
        };
        let s = moved(start, 10.4, -5.6, IMG);
        assert_eq!((s.x, s.y, s.w, s.h), (60, 14, 40, 30));
        let s = moved(start, 500.0, 500.0, IMG);
        assert_eq!((s.x, s.y), (160, 70));
        let s = moved(start, -500.0, -500.0, IMG);
        assert_eq!((s.x, s.y), (0, 0));
        // 选区与图一样大：哪也去不了
        assert_eq!(moved(Sel::full(IMG), 9.0, 9.0, IMG), Sel::full(IMG));
    }

    fn start() -> Sel {
        Sel {
            x: 50,
            y: 20,
            w: 100,
            h: 50,
        }
    }

    fn edges(l: bool, r: bool, t: bool, b: bool) -> Edges {
        Edges {
            left: l,
            right: r,
            top: t,
            bottom: b,
        }
    }

    #[test]
    fn free_edges_move_one_side_and_keep_at_least_one_pixel() {
        let s = drag_edges(
            start(),
            edges(true, false, false, false),
            (70.0, 99.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.y, s.w, s.h), (70, 20, 80, 50), "左边：竖向不受影响");
        let s = drag_edges(
            start(),
            edges(false, true, false, false),
            (180.4, 0.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.w, s.h), (50, 130, 50));
        let s = drag_edges(
            start(),
            edges(false, false, true, false),
            (0.0, 30.0),
            IMG,
            None,
        );
        assert_eq!((s.y, s.h, s.w), (30, 40, 100));
        let s = drag_edges(
            start(),
            edges(false, false, false, true),
            (0.0, 400.0),
            IMG,
            None,
        );
        assert_eq!((s.y, s.h), (20, 80), "夹到图的下沿");
        // 拖过对边：留 1 像素，不翻转
        let s = drag_edges(
            start(),
            edges(true, false, false, false),
            (400.0, 0.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.w), (149, 1));
        let s = drag_edges(
            start(),
            edges(false, true, false, false),
            (-9.0, 0.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.w), (50, 1));
    }

    #[test]
    fn free_corners_keep_the_opposite_corner_fixed() {
        let s = drag_edges(
            start(),
            edges(true, false, true, false),
            (40.0, 10.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.y, s.right(), s.bottom()), (40, 10, 150, 70));
        let s = drag_edges(
            start(),
            edges(false, true, false, true),
            (190.0, 90.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.y, s.right(), s.bottom()), (50, 20, 190, 90));
        // 拖过对角点会翻到另一侧
        let s = drag_edges(
            start(),
            edges(false, true, false, true),
            (20.0, 5.0),
            IMG,
            None,
        );
        assert_eq!((s.x, s.y, s.right(), s.bottom()), (20, 5, 50, 20));
    }

    #[test]
    fn ratio_corners_keep_the_ratio_and_the_opposite_corner() {
        let r = 2.0;
        let s = drag_edges(
            start(),
            edges(false, true, false, true),
            (190.0, 60.0),
            IMG,
            Some(r),
        );
        assert_eq!((s.x, s.y), (50, 20));
        assert!(near_ratio(s, r) && inside(s), "{s:?}");
    }

    #[test]
    fn ratio_edges_resize_the_other_axis_around_the_center() {
        let r = 2.0; // 100×50 本来就是 2:1
                     // 右边拖到 170：宽 120，高 60，竖向以原中心(45)居中 → y=15
        let s = drag_edges(
            start(),
            edges(false, true, false, false),
            (170.0, 0.0),
            IMG,
            Some(r),
        );
        assert_eq!((s.x, s.w, s.h, s.y), (50, 120, 60, 15));
        // 左边向右拖到 100：宽 50，高 25，居中于 45 → y≈32/33
        let s = drag_edges(
            start(),
            edges(true, false, false, false),
            (100.0, 0.0),
            IMG,
            Some(r),
        );
        assert_eq!((s.x, s.w, s.h), (100, 50, 25));
        assert!(s.y == 32 || s.y == 33, "{s:?}");
        // 下边拖到 90：高 70，宽 140，横向居中于 100 → x=30
        let s = drag_edges(
            start(),
            edges(false, false, false, true),
            (0.0, 90.0),
            IMG,
            Some(r),
        );
        assert_eq!((s.y, s.h, s.w, s.x), (20, 70, 140, 30));
        // 上边：下沿 70 固定，拖到 30 → 高 40 宽 80，居中于 100 → x=60
        let s = drag_edges(
            start(),
            edges(false, false, true, false),
            (0.0, 30.0),
            IMG,
            Some(r),
        );
        assert_eq!((s.y, s.bottom(), s.h, s.w, s.x), (30, 70, 40, 80, 60));
    }

    #[test]
    fn ratio_edge_drags_never_leave_the_image() {
        for r in [0.5, 1.0, 2.0, 16.0 / 9.0] {
            for to in [-50.0, 0.0, 10.0, 70.0, 150.0, 199.0, 250.0] {
                for e in [
                    edges(true, false, false, false),
                    edges(false, true, false, false),
                    edges(false, false, true, false),
                    edges(false, false, false, true),
                ] {
                    let s = drag_edges(start(), e, (to, to / 2.0), IMG, Some(r));
                    assert!(inside(s), "r={r} to={to} {e:?}: {s:?}");
                }
            }
        }
    }

    #[test]
    fn fitting_a_ratio_shrinks_the_selection_around_its_center() {
        let sel = Sel {
            x: 20,
            y: 10,
            w: 100,
            h: 60,
        };
        // 选区偏宽（1.67）：取 1:1 → 60×60，居中 → x = 20 + 20
        let s = fit_ratio(sel, 1.0, IMG);
        assert_eq!((s.x, s.y, s.w, s.h), (40, 10, 60, 60));
        // 选区偏高：取 2:1 → 宽 100 高 50，居中 → y = 10 + 5
        let s = fit_ratio(sel, 2.0, IMG);
        assert_eq!((s.x, s.y, s.w, s.h), (20, 15, 100, 50));
        assert!(inside(s));
        // 比例相同：不变
        let s = fit_ratio(Sel::full(IMG), 2.0, IMG);
        assert_eq!(s, Sel::full(IMG));
    }

    #[test]
    fn numeric_edits_clamp_into_the_image_and_follow_the_ratio() {
        let sel = Sel {
            x: 150,
            y: 60,
            w: 30,
            h: 30,
        };
        // 左边改到 160：右边(180)不动，宽缩成 20
        let s = with_left(sel, 160, IMG, None);
        assert_eq!((s.x, s.right(), s.h), (160, 180, 30));
        // 左边改到比右边还靠右：至少留 1 像素
        let s = with_left(sel, 190, IMG, None);
        assert_eq!((s.x, s.w), (179, 1));
        // 上边同理；固定 1:1 时宽度跟着变并居中
        let s = with_top(sel, 70, IMG, None);
        assert_eq!((s.y, s.bottom(), s.w), (70, 90, 30));
        let s = with_top(sel, 70, IMG, Some(1.0));
        assert_eq!((s.y, s.bottom(), s.h, s.w), (70, 90, 20, 20));
        assert!(inside(s));
        // 宽改得太大：收到右边界
        let s = with_width(sel, 500, IMG, None);
        assert_eq!((s.w, s.h), (50, 30));
        // 宽改成 40，1:1：高跟着 40，但下面只剩 40 像素，刚好
        let s = with_width(sel, 40, IMG, Some(1.0));
        assert_eq!((s.w, s.h), (40, 40));
        // 宽改成 50，1:1：高 50 超出下沿(40) → 一起收到 40
        let s = with_width(sel, 50, IMG, Some(1.0));
        assert_eq!((s.w, s.h), (40, 40));
        // 高改成 20，2:1 → 宽 40
        let s = with_height(sel, 20, IMG, Some(2.0));
        assert_eq!((s.w, s.h), (40, 20));
        // 高改成 1000，自由：收到下沿
        let s = with_height(sel, 1000, IMG, None);
        assert_eq!((s.h, s.w), (40, 30));
        assert!(inside(s));
    }

    #[test]
    fn ratio_values_follow_the_choice_and_orientation() {
        assert_eq!(Ratio::Free.value(IMG, false), None);
        assert_eq!(Ratio::Original.value(IMG, false), Some(2.0));
        assert_eq!(Ratio::Original.value(IMG, true), Some(0.5));
        assert_eq!(Ratio::Fixed(4, 3).value(IMG, false), Some(4.0 / 3.0));
        assert_eq!(Ratio::Fixed(4, 3).value(IMG, true), Some(0.75));
        assert_eq!(Ratio::Fixed(1, 1).value(IMG, true), Some(1.0));
    }

    #[test]
    fn extreme_ratios_and_tiny_images_do_not_panic_or_escape() {
        for img in [(1usize, 1usize), (1, 50), (50, 1), (3, 2)] {
            for r in [0.01, 1.0, 100.0] {
                for p in [-9.0, 0.0, 0.4, 1.0, 2.5, 60.0] {
                    for q in [-9.0, 0.0, 0.6, 1.0, 2.5, 60.0] {
                        let s = drag_new((p, q), (q, p), img, Some(r));
                        assert!(
                            s.w >= 1 && s.h >= 1 && s.right() <= img.0 && s.bottom() <= img.1,
                            "{img:?} r={r} {p},{q}: {s:?}"
                        );
                        let f = drag_new((p, q), (q, p), img, None);
                        assert!(f.right() <= img.0 && f.bottom() <= img.1 && f.w >= 1 && f.h >= 1);
                        let fit = fit_ratio(Sel::full(img), r, img);
                        assert!(
                            fit.w >= 1
                                && fit.h >= 1
                                && fit.right() <= img.0
                                && fit.bottom() <= img.1
                        );
                    }
                }
            }
        }
    }
}
