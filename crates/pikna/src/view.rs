//! 缩放/平移/窗口布局的纯计算（不依赖窗口系统，便于单元测试）。
//!
//! 坐标全部是物理像素。`View` 描述图像在窗口客户区内的位置与缩放。

pub const MIN_ZOOM: f64 = 0.02;
pub const MAX_ZOOM: f64 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f64,
    /// 图像左上角在窗口客户区内的位置。
    pub ox: f64,
    pub oy: f64,
}

/// 把图像整体放进 `area` 所需的缩放（可放大也可缩小）。
pub fn fit_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    (area.0 / img.0)
        .min(area.1 / img.1)
        .clamp(MIN_ZOOM, MAX_ZOOM)
}

/// 打开图像时的初始缩放：放得下就 100%，放不下就缩小到刚好放下。
pub fn initial_zoom(img: (f64, f64), area: (f64, f64)) -> f64 {
    if img.0 <= area.0 && img.1 <= area.1 {
        1.0
    } else {
        fit_zoom(img, area)
    }
}

/// 滚轮缩放：每格 ±10%（乘性）。穿过 100% 时吸附到 100%。
pub fn step_zoom(zoom: f64, steps: f64) -> f64 {
    let z = (zoom * 1.1_f64.powf(steps)).clamp(MIN_ZOOM, MAX_ZOOM);
    if (zoom - 1.0) * (z - 1.0) < 0.0 {
        1.0
    } else {
        z
    }
}

impl View {
    /// 图像在窗口内居中。
    pub fn centered(img: (f64, f64), win: (f64, f64), zoom: f64) -> View {
        let mut v = View {
            zoom,
            ox: 0.0,
            oy: 0.0,
        };
        v.clamp(img, win);
        v
    }

    /// 窗口坐标 → 图像坐标。
    pub fn to_image(self, p: (f64, f64)) -> (f64, f64) {
        ((p.0 - self.ox) / self.zoom, (p.1 - self.oy) / self.zoom)
    }

    /// 小于窗口的轴居中；大于窗口的轴不允许露出空白。
    pub fn clamp(&mut self, img: (f64, f64), win: (f64, f64)) {
        let axis = |o: f64, size: f64, win: f64| {
            if size <= win {
                (win - size) / 2.0
            } else {
                o.clamp(win - size, 0.0)
            }
        };
        self.ox = axis(self.ox, img.0 * self.zoom, win.0);
        self.oy = axis(self.oy, img.1 * self.zoom, win.1);
    }

    /// 缩放到 `zoom`，保持 `anchor`（窗口坐标）下的图像点不动。
    pub fn zoom_about(&mut self, anchor: (f64, f64), zoom: f64, img: (f64, f64), win: (f64, f64)) {
        let (ix, iy) = self.to_image(anchor);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.ox = anchor.0 - ix * self.zoom;
        self.oy = anchor.1 - iy * self.zoom;
        self.clamp(img, win);
    }

    pub fn pan(&mut self, dx: f64, dy: f64, img: (f64, f64), win: (f64, f64)) {
        self.ox += dx;
        self.oy += dy;
        self.clamp(img, win);
    }
}

/// “窗口随图像缩放”模式下，一次缩放后窗口的目标大小、位置与视图。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub size: (u32, u32),
    pub pos: (i32, i32),
    pub view: View,
}

/// - `anchor_img`：缩放锚点对应的图像坐标；
/// - `anchor_screen`：锚点当前的屏幕坐标（缩放后它仍应停在原处）；
/// - `wa`：可用工作区（屏幕去掉任务栏）；
/// - `min`：窗口最小尺寸。
pub fn plan_window(
    img: (f64, f64),
    zoom: f64,
    anchor_img: (f64, f64),
    anchor_screen: (f64, f64),
    wa: Rect,
    min: (f64, f64),
) -> Plan {
    let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let (sw, sh) = (img.0 * zoom, img.1 * zoom);
    let w = sw.round().max(min.0).min(wa.w);
    let h = sh.round().max(min.1).min(wa.h);

    // 假定图像在窗口内居中（放得下的轴）或贴边（放不下的轴），反推窗口左上角
    let place = |s: f64, win: f64, anchor_i: f64, anchor_s: f64, lo: f64, span: f64| {
        let o = if s <= win { (win - s) / 2.0 } else { 0.0 };
        let p = anchor_s - o - anchor_i * zoom;
        p.clamp(lo, (lo + span - win).max(lo))
    };
    let px = place(sw, w, anchor_img.0, anchor_screen.0, wa.x, wa.w);
    let py = place(sh, h, anchor_img.1, anchor_screen.1, wa.y, wa.h);

    let mut view = View {
        zoom,
        ox: anchor_screen.0 - px - anchor_img.0 * zoom,
        oy: anchor_screen.1 - py - anchor_img.1 * zoom,
    };
    view.clamp(img, (w, h));
    Plan {
        size: (w as u32, h as u32),
        pos: (px.round() as i32, py.round() as i32),
        view,
    }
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

    #[test]
    fn initial_zoom_is_100_when_fits() {
        assert_eq!(initial_zoom((800.0, 600.0), (1920.0, 1040.0)), 1.0);
    }

    #[test]
    fn initial_zoom_shrinks_when_too_big() {
        let z = initial_zoom((6000.0, 4000.0), (1920.0, 1040.0));
        assert!((z - 0.26).abs() < 1e-9, "z = {z}");
    }

    #[test]
    fn step_zoom_snaps_through_100() {
        assert_eq!(step_zoom(0.95, 1.0), 1.0);
        assert_eq!(step_zoom(1.05, -1.0), 1.0);
        assert!((step_zoom(1.0, 1.0) - 1.1).abs() < 1e-12);
        assert!((step_zoom(1.0, -1.0) - 1.0 / 1.1).abs() < 1e-12);
    }

    #[test]
    fn step_zoom_is_clamped() {
        assert_eq!(step_zoom(MAX_ZOOM, 5.0), MAX_ZOOM);
        assert_eq!(step_zoom(MIN_ZOOM, -5.0), MIN_ZOOM);
    }

    #[test]
    fn clamp_centers_small_image_and_blocks_gaps() {
        let mut v = View {
            zoom: 1.0,
            ox: 50.0,
            oy: -40.0,
        };
        v.clamp((100.0, 100.0), (300.0, 200.0));
        assert_eq!((v.ox, v.oy), (100.0, 50.0));
        let mut v = View {
            zoom: 1.0,
            ox: 50.0,
            oy: -5000.0,
        };
        v.clamp((1000.0, 1000.0), (300.0, 200.0));
        assert_eq!((v.ox, v.oy), (0.0, -800.0));
    }

    #[test]
    fn zoom_about_keeps_anchor_point() {
        let img = (4000.0, 3000.0);
        let win = (800.0, 600.0);
        let mut v = View::centered(img, win, 0.2);
        let anchor = (300.0, 200.0);
        let before = v.to_image(anchor);
        v.zoom_about(anchor, 1.0, img, win);
        let after = v.to_image(anchor);
        assert!((before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6);
    }

    #[test]
    fn plan_grows_window_around_anchor() {
        // 800x600 图像当前 50% 显示在 (400,300) 的窗口，窗口左上角在屏幕 (500,300)
        let img = (800.0, 600.0);
        let anchor_win = (200.0, 150.0); // 窗口中心
        let anchor_img = (400.0, 300.0);
        let anchor_screen = (500.0 + anchor_win.0, 300.0 + anchor_win.1);
        let p = plan_window(img, 1.0, anchor_img, anchor_screen, WA, (160.0, 120.0));
        assert_eq!(p.size, (800, 600));
        // 窗口应以锚点为中心扩大：新左上角 = 锚点屏幕坐标 - 锚点图像坐标*zoom
        assert_eq!(p.pos, (700 - 400, 450 - 300));
        assert_eq!((p.view.ox, p.view.oy), (0.0, 0.0));
    }

    #[test]
    fn plan_limited_by_work_area_keeps_anchor() {
        let img = (6000.0, 4000.0);
        let anchor_img = (3000.0, 2000.0);
        let anchor_screen = (960.0, 520.0);
        let p = plan_window(img, 1.0, anchor_img, anchor_screen, WA, (160.0, 120.0));
        assert_eq!(p.size, (1920, 1040));
        assert_eq!(p.pos, (0, 0));
        // 锚点仍落在原屏幕位置
        let a_win = (
            anchor_screen.0 - p.pos.0 as f64,
            anchor_screen.1 - p.pos.1 as f64,
        );
        let got = p.view.to_image(a_win);
        assert!(
            (got.0 - anchor_img.0).abs() < 1.0 && (got.1 - anchor_img.1).abs() < 1.0,
            "{got:?}"
        );
    }

    #[test]
    fn plan_small_image_is_centered_in_min_window() {
        let p = plan_window(
            (32.0, 32.0),
            1.0,
            (16.0, 16.0),
            (500.0, 500.0),
            WA,
            (160.0, 120.0),
        );
        assert_eq!(p.size, (160, 120));
        assert_eq!((p.view.ox, p.view.oy), (64.0, 44.0));
    }

    #[test]
    fn plan_window_stays_inside_work_area() {
        let p = plan_window(
            (800.0, 600.0),
            1.0,
            (0.0, 0.0),
            (1900.0, 1000.0),
            WA,
            (160.0, 120.0),
        );
        assert!(p.pos.0 as f64 + p.size.0 as f64 <= WA.w + 0.5);
        assert!(p.pos.1 as f64 + p.size.1 as f64 <= WA.h + 0.5);
    }
}
