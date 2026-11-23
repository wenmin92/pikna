//! 导航小窗：图比窗口大时，指针移到窗口右上角就弹出一张缩略图，上面框着此刻窗口里看到的那一块。
//!
//! 这里只有几何与绘制（纯计算，便于测试）；什么时候显示、指针怎么用见 `app::navigator`。
//! 尺寸以 em（正文字号的像素数）为单位，随 DPI 一起缩放。

use super::canvas::Canvas;
use super::overlay::ACCENT_INFO;
use crate::view::View;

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

    /// 缩略图上的窗口坐标 `p` 对应的图像坐标（可以落在图像外）。
    fn to_image(self, p: (f64, f64)) -> (f64, f64) {
        (
            (p.0 - self.x as f64) / self.scale,
            (p.1 - self.y as f64) / self.scale,
        )
    }
}

/// 此刻窗口里看到的那一块，在窗口坐标里的矩形：落在缩略图之内，至少 1×1，边界向外取整，
/// 这样放得很大时也有一个看得见的小框。
pub fn viewport(view: &View, win: (f64, f64), img: (f64, f64), lay: &Layout) -> Viewport {
    let (ix0, iy0) = view.to_image((0.0, 0.0));
    let (ix1, iy1) = view.to_image(win);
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

/// 让窗口中心落到缩略图上 `p`（窗口坐标）所指的图像点；缩放不变，不会露出图外的空白。
pub fn center_on(
    view: &View,
    p: (f64, f64),
    win: (f64, f64),
    img: (f64, f64),
    lay: &Layout,
) -> View {
    let (ix, iy) = lay.to_image(p);
    let (ix, iy) = (ix.clamp(0.0, img.0), iy.clamp(0.0, img.1));
    let mut v = View {
        zoom: view.zoom,
        ox: win.0 / 2.0 - ix * view.zoom,
        oy: win.1 / 2.0 - iy * view.zoom,
    };
    v.clamp(img, win);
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
        let (_, _, w, h) = viewport(&v, win_f(), (20000.0, 500.0), &l);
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
        let (x, y, w, h) = viewport(&v, win_f(), IMG, &l);
        assert_eq!((x, y), (l.x, l.y));
        // 800 × 0.0385 = 30.8 → 31；600 × 0.0385 = 23.1 → 24（向外取整）
        assert_eq!((w, h), (31, 24));

        // 滚到右下角：框贴着缩略图的右下角
        let v = View {
            zoom: 1.0,
            ox: win_f().0 - IMG.0,
            oy: win_f().1 - IMG.1,
        };
        let (x, y, w, h) = viewport(&v, win_f(), IMG, &l);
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
        let (x, y, w, h) = viewport(&v, win_f(), (4000.0, 3000.0), &l);
        assert!(w >= 1 && h >= 1);
        assert!(x >= l.x && y >= l.y && x + w as i32 <= l.x + l.w as i32);
        assert!(y + h as i32 <= l.y + l.h as i32);
        // 视图错误地滚出图外也不越界
        let v = View {
            zoom: 1.0,
            ox: 500.0,
            oy: 500.0,
        };
        let (x, y, w, h) = viewport(&v, win_f(), IMG, &l);
        assert!(x >= l.x && y >= l.y && w >= 1 && h >= 1);
    }

    #[test]
    fn centering_on_the_middle_of_the_thumbnail_shows_the_middle_of_the_picture() {
        let l = lay();
        let v0 = View::centered(IMG, win_f(), 1.0);
        let mid = (l.x as f64 + l.w as f64 / 2.0, l.y as f64 + l.h as f64 / 2.0);
        let v = center_on(&v0, mid, win_f(), IMG, &l);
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
        let v = center_on(
            &v0,
            (l.x as f64 - 50.0, l.y as f64 - 50.0),
            win_f(),
            IMG,
            &l,
        );
        assert_eq!((v.ox, v.oy), (0.0, 0.0));
        // 右下角：贴着图像右下角，不露出空白
        let v = center_on(&v0, (9999.0, 9999.0), win_f(), IMG, &l);
        assert_eq!((v.ox, v.oy), (win_f().0 - IMG.0, win_f().1 - IMG.1));
    }

    #[test]
    fn the_box_is_centered_on_the_pointer_after_centering() {
        let l = lay();
        let v0 = View::centered(IMG, win_f(), 1.0);
        let p = (l.x as f64 + 70.0, l.y as f64 + 40.0);
        let v = center_on(&v0, p, win_f(), IMG, &l);
        let (x, y, w, h) = viewport(&v, win_f(), IMG, &l);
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
}
