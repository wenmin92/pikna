//! 导航小窗：图比窗口大时，指针移到窗口右上角就弹出一张缩略图，上面框着此刻窗口里看到的那一块。
//!
//! 这里只有几何与绘制（纯计算，便于测试）；什么时候显示、指针怎么用见 `app::navigator`。
//! 尺寸以 em（正文字号的像素数）为单位，随 DPI 一起缩放。

use super::canvas::Canvas;
use super::overlay::ACCENT_INFO;
use crate::view::{Rect, View};

/// 缩略图长边的上限（em）。
const MAX_EDGE_EM: f64 = 11.0;
/// 比这还小的缩略图没有用处，不弹。
const MIN_EDGE_EM: f64 = 4.0;
/// 缩略图长边不超过窗口短边的这个比例：窗口很小时别把画面全盖住。
const MAX_WINDOW_FRACTION: f64 = 0.4;

/// 缩略图下面的衬底，与窗口范围之外压暗用的颜色（`0xAARRGGBB`，alpha 是不透明度）。
const PLATE: u32 = 0xE0141414;
const SHADE: u32 = 0x90000000;
/// 缩略图里图像没盖到的像素（尺寸取整时留下的一条边）。
pub const THUMB_BG: u32 = 0xFF202020;

fn scaled(em: u32, factor: f32) -> i32 {
    (em as f32 * factor).round() as i32
}

/// 窗口里此刻看到的那一块：窗口坐标里的矩形 `(x, y, w, h)`。
pub type Viewport = (i32, i32, usize, usize);

/// 小窗在窗口里的位置（窗口坐标，物理像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// 缩略图的矩形。
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    /// 缩略图像素 / 图像像素。
    pub scale: f64,
    /// 缩略图外面那圈衬底的宽度。
    plate: i32,
    /// 指针离开衬底这么远，才算离开小窗。
    slack: i32,
    /// 右上角触发区：横坐标不小于 `corner.0`、纵坐标小于 `corner.1`。
    corner: (i32, i32),
}

/// 图像放大到比窗口大（任一边）才需要导航。
pub fn needed(img: (f64, f64), zoom: f64, win: (f64, f64)) -> bool {
    img.0 * zoom > win.0 + 0.5 || img.1 * zoom > win.1 + 0.5
}

/// 小窗的摆放：贴着窗口右上角，让出工具栏（`top` 是工具栏的下沿）。
/// 图不比窗口大、或窗口太小放不下时没有小窗。
pub fn layout(
    win: (usize, usize),
    img: (f64, f64),
    zoom: f64,
    em: u32,
    top: i32,
) -> Option<Layout> {
    let win_f = (win.0 as f64, win.1 as f64);
    if img.0 <= 0.0 || img.1 <= 0.0 || !needed(img, zoom, win_f) {
        return None;
    }
    let (plate, margin) = (scaled(em, 0.3).max(2), scaled(em, 0.5));
    let edge = (em as f64 * MAX_EDGE_EM).min(win_f.0.min(win_f.1) * MAX_WINDOW_FRACTION);
    if edge < em as f64 * MIN_EDGE_EM {
        return None;
    }
    let scale = edge / img.0.max(img.1);
    let w = (img.0 * scale).round().max(1.0) as usize;
    let h = (img.1 * scale).round().max(1.0) as usize;
    let x = win.0 as i32 - margin - plate - w as i32;
    let y = top + margin + plate;
    if x < plate || y + h as i32 + plate > win.1 as i32 {
        return None;
    }
    let corner_size = scaled(em, 4.0);
    Some(Layout {
        x,
        y,
        w,
        h,
        scale,
        plate,
        slack: scaled(em, 1.5),
        corner: (win.0 as i32 - corner_size, top + scaled(em, 1.0)),
    })
}

impl Layout {
    /// 连衬底在内的矩形：`(x0, y0, x1, y1)`。
    fn outer(&self) -> (i32, i32, i32, i32) {
        (
            self.x - self.plate,
            self.y - self.plate,
            self.x + self.w as i32 + self.plate,
            self.y + self.h as i32 + self.plate,
        )
    }

    /// 指针在缩略图上。
    pub fn contains(&self, p: (i32, i32)) -> bool {
        p.0 >= self.x
            && p.0 < self.x + self.w as i32
            && p.1 >= self.y
            && p.1 < self.y + self.h as i32
    }

    /// 指针还在小窗附近（衬底外再宽限一圈）：在这范围内小窗不会收起。
    pub fn near(&self, p: (i32, i32)) -> bool {
        let (x0, y0, x1, y1) = self.outer();
        p.0 >= x0 - self.slack
            && p.0 < x1 + self.slack
            && p.1 >= y0 - self.slack
            && p.1 < y1 + self.slack
    }

    /// 指针在窗口右上角的触发区里。
    pub fn in_corner(&self, p: (i32, i32)) -> bool {
        p.0 >= self.corner.0 && (0..self.corner.1).contains(&p.1)
    }

    /// 整个小窗平移 `(dx, dy)`：编辑视图里画面那一块（见 `view::Insets`）不是从窗口的 (0, 0) 起的，
    /// 小窗按那一块的大小排好之后再平移到位。
    pub fn shifted(self, dx: i32, dy: i32) -> Layout {
        Layout {
            x: self.x + dx,
            y: self.y + dy,
            corner: (self.corner.0 + dx, self.corner.1 + dy),
            ..self
        }
    }

    /// 缩略图上的窗口坐标 `p` 对应的图像坐标（可以落在图像外）。
    fn to_image(self, p: (f64, f64)) -> (f64, f64) {
        (
            (p.0 - self.x as f64) / self.scale,
            (p.1 - self.y as f64) / self.scale,
        )
    }
}

/// 此刻画面那一块（`area`，平时是整个窗口）里看到的图，在窗口坐标里的矩形：落在缩略图之内，至少 1×1，
/// 边界向外取整，这样放得很大时也有一个看得见的小框。
pub fn viewport(view: &View, area: Rect, img: (f64, f64), lay: &Layout) -> Viewport {
    let (ix0, iy0) = view.to_image((area.x, area.y));
    let (ix1, iy1) = view.to_image((area.x + area.w, area.y + area.h));
    let span = |a: f64, b: f64, size: f64, thumb: usize| {
        let lo = (a.clamp(0.0, size) * lay.scale)
            .floor()
            .clamp(0.0, thumb as f64 - 1.0);
        let hi = (b.clamp(0.0, size) * lay.scale)
            .ceil()
            .clamp(lo + 1.0, thumb as f64);
        (lo as i32, (hi - lo) as usize)
    };
    let (dx, w) = span(ix0, ix1, img.0, lay.w);
    let (dy, h) = span(iy0, iy1, img.1, lay.h);
    (lay.x + dx, lay.y + dy, w, h)
}

/// 让画面那一块（`area`，平时是整个窗口）的中心落到缩略图上 `p`（窗口坐标）所指的图像点；
/// 缩放不变，不会露出图外的空白。
pub fn center_on(view: &View, p: (f64, f64), area: Rect, img: (f64, f64), lay: &Layout) -> View {
    let (ix, iy) = lay.to_image(p);
    let (ix, iy) = (ix.clamp(0.0, img.0), iy.clamp(0.0, img.1));
    let center = area.center();
    let mut v = View {
        zoom: view.zoom,
        ox: center.0 - ix * view.zoom,
        oy: center.1 - iy * view.zoom,
    };
    v.clamp_in(img, area);
    v
}

/// 画小窗：衬底、缩略图（`thumb` 是 `lay.w × lay.h` 的不透明像素）、窗口范围之外压暗、范围加框。
pub fn draw(c: &mut Canvas, lay: &Layout, thumb: &[u32], vp: Viewport, em: u32) {
    let (x0, y0, x1, y1) = lay.outer();
    c.fill_round_rect(
        x0,
        y0,
        (x1 - x0) as usize,
        (y1 - y0) as usize,
        scaled(em, 0.3).max(2) as usize,
        PLATE,
    );
    c.blit(lay.x, lay.y, lay.w, lay.h, thumb);

    let (vx, vy, vw, vh) = vp;
    let (vx1, vy1) = (vx + vw as i32, vy + vh as i32);
    let (tx1, ty1) = (lay.x + lay.w as i32, lay.y + lay.h as i32);
    // 范围之外压暗：上、下两条通栏，左、右两块只到范围的高度
    for (x, y, w, h) in [
        (lay.x, lay.y, tx1 - lay.x, vy - lay.y),
        (lay.x, vy1, tx1 - lay.x, ty1 - vy1),
        (lay.x, vy, vx - lay.x, vy1 - vy),
        (vx1, vy, tx1 - vx1, vy1 - vy),
    ] {
        if w > 0 && h > 0 {
            c.fill_rect(x, y, w as usize, h as usize, SHADE);
        }
    }
    // 范围的框
    let t = ((em / 14).max(1) as usize).min(vw / 2).min(vh / 2).max(1);
    for (x, y, w, h) in [
        (vx, vy, vw, t),
        (vx, vy1 - t as i32, vw, t),
        (vx, vy, t, vh),
        (vx1 - t as i32, vy, t, vh),
    ] {
        c.fill_rect(x, y, w, h, ACCENT_INFO);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EM: u32 = 14;
    const TOP: i32 = 36;
    const WIN: (usize, usize) = (800, 600);
    const IMG: (f64, f64) = (4000.0, 3000.0);

    fn lay() -> Layout {
        layout(WIN, IMG, 1.0, EM, TOP).expect("放大后图比窗口大，应该有小窗")
    }

    fn win_f() -> (f64, f64) {
        (WIN.0 as f64, WIN.1 as f64)
    }

    /// 平时画面那一块就是整个窗口。
    fn area() -> Rect {
        Rect::of(win_f())
    }

    #[test]
    fn only_needed_when_the_picture_is_bigger_than_the_window() {
        assert!(needed(IMG, 1.0, win_f()));
        assert!(
            needed((1000.0, 100.0), 1.0, win_f()),
            "只有一个方向放不下也算"
        );
        assert!(!needed((800.0, 600.0), 1.0, win_f()), "刚好放下不用导航");
        assert!(!needed(IMG, 0.2, win_f()), "缩小到放得下就不用");
        assert!(!needed(IMG, 0.2001, win_f()), "差不到半个像素算放得下");
        assert!(needed(IMG, 0.2003, win_f()));
    }

    #[test]
    fn no_layout_when_not_needed_or_when_the_window_is_too_small() {
        assert!(layout(WIN, (400.0, 300.0), 1.0, EM, TOP).is_none());
        assert!(layout((120, 90), IMG, 1.0, EM, TOP).is_none(), "窗口太小");
        assert!(layout(WIN, (0.0, 0.0), 1.0, EM, TOP).is_none());
        // 窗口很矮：放不进工具栏下面
        assert!(layout((800, 50), IMG, 1.0, EM, TOP).is_none());
    }

    #[test]
    fn the_thumbnail_sits_in_the_top_right_corner_below_the_toolbar() {
        let l = lay();
        assert!(l.y >= TOP, "让出工具栏");
        assert!(l.x + l.w as i32 <= WIN.0 as i32, "不超出窗口右边");
        assert!(l.x + l.w as i32 > WIN.0 as i32 - 40, "贴着右边");
        assert!(l.y + l.h as i32 <= WIN.1 as i32);
        // 长边是 11 em，比例与图像一致
        assert_eq!(l.w, 154);
        assert!((l.h as f64 - 154.0 * 3.0 / 4.0).abs() <= 1.0, "h = {}", l.h);
        assert!((l.scale - 154.0 / 4000.0).abs() < 1e-12);
    }

    #[test]
    fn the_thumbnail_never_swallows_a_small_window() {
        // 短边 300：长边最多 0.4 × 300 = 120 < 154
        let l = layout((500, 300), IMG, 1.0, EM, TOP).expect("够放");
        assert!(l.w <= 120, "w = {}", l.w);
    }

    #[test]
    fn a_very_wide_picture_still_gets_a_visible_strip() {
        let l = layout(WIN, (20000.0, 500.0), 1.0, EM, TOP).expect("有小窗");
        assert_eq!(l.w, 154);
        assert!(l.h >= 1);
        let v = View::centered((20000.0, 500.0), win_f(), 1.0);
        let (_, _, w, h) = viewport(&v, area(), (20000.0, 500.0), &l);
        assert!(w >= 1 && h >= 1 && h <= l.h);
    }

    #[test]
    fn hit_tests_follow_the_rectangles() {
        let l = lay();
        let inside = (l.x + 3, l.y + 3);
        assert!(l.contains(inside) && l.near(inside));
        assert!(!l.contains((l.x - 1, l.y + 3)), "左边一像素在缩略图外");
        assert!(l.near((l.x - 1, l.y + 3)), "但还算在小窗附近");
        assert!(!l.near((l.x - 100, l.y + 3)), "离开够远才算离开");
        assert!(!l.contains((l.x + l.w as i32, l.y)), "右边界不含");
        // 触发区：右上角，包括工具栏那一带
        assert!(l.in_corner((WIN.0 as i32 - 2, 2)));
        assert!(l.in_corner((WIN.0 as i32 - 2, TOP)));
        assert!(!l.in_corner((WIN.0 as i32 - 2, 200)), "往下太远不触发");
        assert!(!l.in_corner((WIN.0 as i32 / 2, 2)), "窗口中间不触发");
    }

    #[test]
    fn the_viewport_box_matches_what_the_window_shows() {
        let l = lay();
        // 100% 显示左上角：看到的是图像 (0,0)–(800,600)
        let v = View {
            zoom: 1.0,
            ox: 0.0,
            oy: 0.0,
        };
        let (x, y, w, h) = viewport(&v, area(), IMG, &l);
        assert_eq!((x, y), (l.x, l.y));
        // 800 × 0.0385 = 30.8 → 31；600 × 0.0385 = 23.1 → 24（向外取整）
        assert_eq!((w, h), (31, 24));

        // 滚到右下角：框贴着缩略图的右下角
        let v = View {
            zoom: 1.0,
            ox: win_f().0 - IMG.0,
            oy: win_f().1 - IMG.1,
        };
        let (x, y, w, h) = viewport(&v, area(), IMG, &l);
        assert_eq!(x + w as i32, l.x + l.w as i32);
        assert_eq!(y + h as i32, l.y + l.h as i32);
    }

    #[test]
    fn the_viewport_box_stays_inside_the_thumbnail_and_is_never_empty() {
        let l = lay();
        // 放得极大：看到的只有一点点
        let v = View {
            zoom: 32.0,
            ox: -1000.0,
            oy: -800.0,
        };
        let (x, y, w, h) = viewport(&v, area(), (4000.0, 3000.0), &l);
        assert!(w >= 1 && h >= 1);
        assert!(x >= l.x && y >= l.y && x + w as i32 <= l.x + l.w as i32);
        assert!(y + h as i32 <= l.y + l.h as i32);
        // 视图错误地滚出图外也不越界
        let v = View {
            zoom: 1.0,
            ox: 500.0,
            oy: 500.0,
        };
        let (x, y, w, h) = viewport(&v, area(), IMG, &l);
        assert!(x >= l.x && y >= l.y && w >= 1 && h >= 1);
    }

    #[test]
    fn centering_on_the_middle_of_the_thumbnail_shows_the_middle_of_the_picture() {
        let l = lay();
        let v0 = View::centered(IMG, win_f(), 1.0);
        let mid = (l.x as f64 + l.w as f64 / 2.0, l.y as f64 + l.h as f64 / 2.0);
        let v = center_on(&v0, mid, area(), IMG, &l);
        let want = View {
            zoom: 1.0,
            ox: 400.0 - 2000.0,
            oy: 300.0 - 1500.0,
        };
        // 指针只能落在整像素上：差半个缩略图像素（约 13 个图像像素）以内都算居中
        let tol = 1.0 / l.scale;
        assert!(
            (v.ox - want.ox).abs() <= tol && (v.oy - want.oy).abs() <= tol,
            "{v:?}"
        );
        assert_eq!(v.zoom, 1.0);
    }

    #[test]
    fn centering_near_the_edges_stops_at_the_picture_edge() {
        let l = lay();
        let v0 = View::centered(IMG, win_f(), 1.0);
        // 缩略图的左上角（甚至更外面）：视图贴着图像左上角
        let v = center_on(&v0, (l.x as f64 - 50.0, l.y as f64 - 50.0), area(), IMG, &l);
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
        // 右下角：贴着图像右下角，不露出空白
        let v = center_on(&v0, (9999.0, 9999.0), area(), IMG, &l);
        assert_eq!((v.ox, v.oy), (win_f().0 - IMG.0, win_f().1 - IMG.1));
    }

    #[test]
    fn the_box_is_centered_on_the_pointer_after_centering() {
        let l = lay();
        let v0 = View::centered(IMG, win_f(), 1.0);
        let p = (l.x as f64 + 70.0, l.y as f64 + 40.0);
        let v = center_on(&v0, p, area(), IMG, &l);
        let (x, y, w, h) = viewport(&v, area(), IMG, &l);
        let (cx, cy) = (x as f64 + w as f64 / 2.0, y as f64 + h as f64 / 2.0);
        assert!(
            (cx - p.0).abs() <= 1.0 && (cy - p.1).abs() <= 1.0,
            "box center ({cx},{cy}) vs {p:?}"
        );
    }

    #[test]
    fn draw_blits_the_thumbnail_dims_the_outside_and_frames_the_box() {
        let l = lay();
        let (cw, ch) = WIN;
        let mut buf = vec![0xFF000000; cw * ch];
        let thumb = vec![0xFFFFFFFF; l.w * l.h];
        let vp = (l.x + 20, l.y + 10, 30, 20);
        let mut c = Canvas::new(&mut buf, cw, ch);
        draw(&mut c, &l, &thumb, vp, EM);
        let at = |x: i32, y: i32| buf[y as usize * cw + x as usize];
        // 范围里面保持缩略图原样，范围外面被压暗，边上是框的颜色
        assert_eq!(at(vp.0 + 10, vp.1 + 10), 0xFFFFFFFF);
        assert!(
            at(l.x + 2, l.y + 2) < 0xFFFFFFFF && (at(l.x + 2, l.y + 2) & 0xFF) > 0,
            "压暗但没涂黑"
        );
        assert_eq!(at(vp.0, vp.1 + 5), ACCENT_INFO, "左边框");
        assert_eq!(at(vp.0 + 29, vp.1 + 5), ACCENT_INFO, "右边框");
        assert_eq!(at(vp.0 + 5, vp.1), ACCENT_INFO, "上边框");
        assert_eq!(at(vp.0 + 5, vp.1 + 19), ACCENT_INFO, "下边框");
        // 衬底在缩略图外面一圈
        assert_ne!(at(l.x - 1, l.y + 5), 0xFF000000);
        // 窗口别处没被碰
        assert_eq!(at(10, 300), 0xFF000000);
    }

    /// 编辑视图里画面那一块：窗口去掉上面 40 的工具栏、下面 27 的状态栏。
    const BAR: (i32, i32) = (40, 27);

    fn picture_area() -> Rect {
        Rect {
            x: 0.0,
            y: BAR.0 as f64,
            w: WIN.0 as f64,
            h: WIN.1 as f64 - f64::from(BAR.0 + BAR.1),
        }
    }

    #[test]
    fn shifting_moves_the_thumbnail_and_its_hot_corner_together() {
        let l = lay();
        let s = l.shifted(0, 40);
        assert_eq!((s.x, s.y), (l.x, l.y + 40));
        assert_eq!((s.w, s.h, s.scale), (l.w, l.h, l.scale));
        // 触发区、命中与“还在附近”都跟着挪
        assert!(s.in_corner((WIN.0 as i32 - 2, 40 + TOP)));
        assert!(s.contains((s.x + 3, s.y + 3)));
        assert!(!s.contains((l.x + 3, l.y - 1)), "原来的位置往上，在小窗外");
        assert!(s.near((s.x - 1, s.y + 3)));
        assert_eq!(l.shifted(0, 0), l);
    }

    #[test]
    fn in_the_edit_view_the_box_follows_the_picture_area_and_not_the_whole_window() {
        let area = picture_area();
        // 画面那一块只有 533 高：它排的小窗比整个窗口的小一点，再平移到工具栏下面
        let l = layout((area.w as usize, area.h as usize), IMG, 1.0, EM, 0)
            .expect("有小窗")
            .shifted(0, area.y as i32);
        assert!(f64::from(l.y) >= area.y, "在工具栏下面");
        // 100% 显示左上角，图像 (0, 0) 在画面那一块的左上角：框里是图像 (0,0)–(800,533)
        let v = View {
            zoom: 1.0,
            ox: 0.0,
            oy: area.y,
        };
        let (x, y, w, h) = viewport(&v, area, IMG, &l);
        assert_eq!((x, y), (l.x, l.y));
        let want_h = (area.h * l.scale).ceil() as usize;
        assert_eq!(h, want_h, "高度按画面那一块算，不含工具栏与状态栏");
        assert_eq!(w, (area.w * l.scale).ceil() as usize);
    }

    #[test]
    fn centering_uses_the_middle_of_the_picture_area() {
        let area = picture_area();
        let l = layout((area.w as usize, area.h as usize), IMG, 1.0, EM, 0)
            .expect("有小窗")
            .shifted(0, area.y as i32);
        let v0 = View::centered_in(IMG, area, 1.0);
        let mid = (l.x as f64 + l.w as f64 / 2.0, l.y as f64 + l.h as f64 / 2.0);
        let v = center_on(&v0, mid, area, IMG, &l);
        // 图像中点落在画面那一块的中心（不是整个窗口的中心）
        let (cx, cy) = area.center();
        let (ix, iy) = v.to_image((cx, cy));
        let tol = 1.0 / l.scale;
        assert!((ix - IMG.0 / 2.0).abs() <= tol && (iy - IMG.1 / 2.0).abs() <= tol);
        // 贴到左上角：图像左上角在画面那一块的左上角
        let v = center_on(&v0, (-999.0, -999.0), area, IMG, &l);
        assert_eq!((v.ox, v.oy), (0.0, area.y));
        // 贴到右下角：图像右下角在画面那一块的右下角
        let v = center_on(&v0, (9999.0, 9999.0), area, IMG, &l);
        assert_eq!(
            (v.ox + IMG.0, v.oy + IMG.1),
            (area.x + area.w, area.y + area.h)
        );
    }
}
