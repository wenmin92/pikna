//! 工具栏图标：在 16×16 的设计网格里用折线、圆与圆弧描边，按到线条的距离做抗锯齿。
//! 矢量描述，任意 DPI 下都清晰，不占位图资源。

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Prev,
    Next,
    ZoomOut,
    ZoomIn,
    Fit,
    Fullscreen,
    Open,
    Save,
    Info,
    Close,
    /// 最小化：横在下方的一杠（窗口收进任务栏）。
    Minimize,
    /// 对勾：表单里的复选框。
    Check,
    /// 撤销、重做：箭头拐个弯指回去（重做是它的镜像）。
    Undo,
    Redo,
    /// 铅笔：进入编辑视图。
    Edit,
    // 画笔到橡皮擦这一组是给标注工具条的：面板接线的提交一到就用上，届时把这几个豁免删掉。
    /// 画笔：标注工具条。
    #[allow(dead_code)]
    Pen,
    /// 记号笔（半透明宽笔）。
    #[allow(dead_code)]
    Marker,
    /// 直线。
    #[allow(dead_code)]
    Line,
    /// 箭头。
    #[allow(dead_code)]
    Arrow,
    /// 折线。
    #[allow(dead_code)]
    Polyline,
    /// 矩形（描边）。
    #[allow(dead_code)]
    Rect,
    /// 椭圆（描边）。
    #[allow(dead_code)]
    Ellipse,
    /// 马赛克：错位网格。
    #[allow(dead_code)]
    Mosaic,
    /// 文字：大写 T。
    #[allow(dead_code)]
    TextT,
    /// 橡皮擦。
    #[allow(dead_code)]
    Eraser,
}

#[derive(Clone, Copy)]
enum Shape {
    /// 折线（相邻点连成线段）。
    Poly(&'static [(f32, f32)]),
    /// 圆环：圆心与半径。
    Circle(f32, f32, f32),
}

/// 设计网格边长与描边宽度（网格单位）。
const GRID: f32 = 16.0;
const STROKE: f32 = 1.5;

const fn p(x: f32, y: f32) -> (f32, f32) {
    (x, y)
}

use Shape::{Circle, Poly};

const PREV: &[Shape] = &[Poly(&[p(10.0, 3.0), p(5.0, 8.0), p(10.0, 13.0)])];
const NEXT: &[Shape] = &[Poly(&[p(6.0, 3.0), p(11.0, 8.0), p(6.0, 13.0)])];
const ZOOM_OUT: &[Shape] = &[
    Circle(7.0, 7.0, 4.6),
    Poly(&[p(10.4, 10.4), p(14.0, 14.0)]),
    Poly(&[p(4.8, 7.0), p(9.2, 7.0)]),
];
const ZOOM_IN: &[Shape] = &[
    Circle(7.0, 7.0, 4.6),
    Poly(&[p(10.4, 10.4), p(14.0, 14.0)]),
    Poly(&[p(4.8, 7.0), p(9.2, 7.0)]),
    Poly(&[p(7.0, 4.8), p(7.0, 9.2)]),
];
/// 四角括号：适应窗口
const FIT: &[Shape] = &[
    Poly(&[p(2.0, 6.0), p(2.0, 2.0), p(6.0, 2.0)]),
    Poly(&[p(10.0, 2.0), p(14.0, 2.0), p(14.0, 6.0)]),
    Poly(&[p(14.0, 10.0), p(14.0, 14.0), p(10.0, 14.0)]),
    Poly(&[p(6.0, 14.0), p(2.0, 14.0), p(2.0, 10.0)]),
];
/// 对角双箭头：全屏
const FULLSCREEN: &[Shape] = &[
    Poly(&[p(3.0, 13.0), p(13.0, 3.0)]),
    Poly(&[p(8.0, 3.0), p(13.0, 3.0), p(13.0, 8.0)]),
    Poly(&[p(3.0, 8.0), p(3.0, 13.0), p(8.0, 13.0)]),
];
/// 文件夹轮廓：打开
const OPEN: &[Shape] = &[Poly(&[
    p(2.0, 4.5),
    p(6.0, 4.5),
    p(7.6, 6.2),
    p(14.0, 6.2),
    p(14.0, 13.0),
    p(2.0, 13.0),
    p(2.0, 4.5),
])];
/// 软盘：另存为
const SAVE: &[Shape] = &[
    Poly(&[
        p(2.5, 2.5),
        p(11.5, 2.5),
        p(13.5, 4.5),
        p(13.5, 13.5),
        p(2.5, 13.5),
        p(2.5, 2.5),
    ]),
    Poly(&[p(5.0, 2.5), p(5.0, 6.0), p(10.0, 6.0), p(10.0, 2.5)]),
    Poly(&[p(4.5, 13.5), p(4.5, 9.0), p(11.5, 9.0), p(11.5, 13.5)]),
];
/// 圆里一个 i
const INFO: &[Shape] = &[
    Circle(8.0, 8.0, 6.0),
    Poly(&[p(8.0, 7.2), p(8.0, 11.4)]),
    Poly(&[p(8.0, 4.7), p(8.0, 4.8)]),
];
const CLOSE: &[Shape] = &[
    Poly(&[p(4.0, 4.0), p(12.0, 12.0)]),
    Poly(&[p(12.0, 4.0), p(4.0, 12.0)]),
];
/// 下方一横：最小化（位置偏低，像沉进任务栏）
const MINIMIZE: &[Shape] = &[Poly(&[p(3.5, 10.5), p(12.5, 10.5)])];
const CHECK: &[Shape] = &[Poly(&[p(3.0, 8.5), p(6.5, 12.0), p(13.0, 4.5)])];
/// 箭头拐个弯指回左边：撤销
const UNDO: &[Shape] = &[
    Poly(&[p(5.5, 2.5), p(2.5, 5.5), p(5.5, 8.5)]),
    Poly(&[
        p(2.5, 5.5),
        p(9.0, 5.5),
        p(12.0, 6.6),
        p(13.5, 9.0),
        p(12.8, 11.8),
        p(10.5, 13.5),
        p(7.0, 13.5),
    ]),
];
/// 撤销的左右镜像：重做
const REDO: &[Shape] = &[
    Poly(&[p(10.5, 2.5), p(13.5, 5.5), p(10.5, 8.5)]),
    Poly(&[
        p(13.5, 5.5),
        p(7.0, 5.5),
        p(4.0, 6.6),
        p(2.5, 9.0),
        p(3.2, 11.8),
        p(5.5, 13.5),
        p(9.0, 13.5),
    ]),
];
/// 铅笔：编辑
const EDIT: &[Shape] = &[
    Poly(&[
        p(2.5, 13.5),
        p(3.2, 10.2),
        p(11.0, 2.4),
        p(13.6, 5.0),
        p(5.8, 12.8),
        p(2.5, 13.5),
    ]),
    Poly(&[p(9.4, 4.0), p(12.0, 6.6)]),
];

/// 画笔：斜杆加笔尖（比 EDIT 单纯，不封口成铅笔形）
const PEN: &[Shape] = &[
    Poly(&[p(3.0, 13.0), p(10.5, 5.5)]),
    Poly(&[p(10.5, 5.5), p(13.0, 3.0), p(11.5, 4.5), p(9.0, 7.0)]),
];
/// 记号笔：粗短的平头杆，笔尖是宽平的凿口
const MARKER: &[Shape] = &[
    Poly(&[p(3.5, 12.5), p(9.5, 6.5)]),
    Poly(&[p(9.5, 6.5), p(13.0, 3.0), p(11.0, 5.0), p(8.0, 8.0)]),
    Poly(&[p(3.0, 11.0), p(5.0, 13.0)]),
];
/// 直线：一根斜线
const LINE: &[Shape] = &[Poly(&[p(3.0, 13.0), p(13.0, 3.0)])];
/// 箭头：斜线加直角倒刺
const ARROW: &[Shape] = &[
    Poly(&[p(3.0, 13.0), p(12.0, 4.0)]),
    Poly(&[p(12.0, 8.5), p(12.0, 4.0), p(7.5, 4.0)]),
];
/// 折线：三段锯齿
const POLYLINE: &[Shape] = &[Poly(&[
    p(2.5, 12.0),
    p(6.0, 5.0),
    p(10.0, 10.0),
    p(13.5, 4.0),
])];
/// 矩形：空心
const RECT: &[Shape] = &[Poly(&[
    p(3.0, 5.0),
    p(13.0, 5.0),
    p(13.0, 11.0),
    p(3.0, 11.0),
    p(3.0, 5.0),
])];
/// 椭圆：24 边形逼近（预计算的坐标，视觉上已是圆的）
const ELLIPSE: &[Shape] = &[Poly(&[
    p(13.50, 8.00),
    p(13.31, 9.04),
    p(12.76, 10.00),
    p(11.89, 10.83),
    p(10.75, 11.46),
    p(9.42, 11.86),
    p(8.00, 12.00),
    p(6.58, 11.86),
    p(5.25, 11.46),
    p(4.11, 10.83),
    p(3.24, 10.00),
    p(2.69, 9.04),
    p(2.50, 8.00),
    p(2.69, 6.96),
    p(3.24, 6.00),
    p(4.11, 5.17),
    p(5.25, 4.54),
    p(6.58, 4.14),
    p(8.00, 4.00),
    p(9.42, 4.14),
    p(10.75, 4.54),
    p(11.89, 5.17),
    p(12.76, 6.00),
    p(13.31, 6.96),
    p(13.50, 8.00),
])];
/// 马赛克：错位网格，像被打花的像素块
const MOSAIC: &[Shape] = &[
    Poly(&[
        p(3.0, 3.0),
        p(13.0, 3.0),
        p(13.0, 13.0),
        p(3.0, 13.0),
        p(3.0, 3.0),
    ]),
    Poly(&[p(8.0, 3.0), p(8.0, 8.0)]),
    Poly(&[p(8.0, 8.0), p(8.0, 13.0)]),
    Poly(&[p(3.0, 8.0), p(13.0, 8.0)]),
    Poly(&[p(10.5, 8.0), p(10.5, 13.0)]),
    Poly(&[p(5.5, 3.0), p(5.5, 8.0)]),
];
/// 文字：大写 T
const TEXT_T: &[Shape] = &[
    Poly(&[p(3.5, 4.0), p(12.5, 4.0)]),
    Poly(&[p(8.0, 4.0), p(8.0, 13.0)]),
];
/// 橡皮擦：斜放的平行四边形加一道分界
const ERASER: &[Shape] = &[
    Poly(&[
        p(2.5, 10.0),
        p(8.5, 4.0),
        p(13.5, 9.0),
        p(7.5, 13.5),
        p(2.5, 10.0),
    ]),
    Poly(&[p(5.5, 12.0), p(11.0, 6.5)]),
];

fn shapes(icon: Icon) -> &'static [Shape] {
    match icon {
        Icon::Prev => PREV,
        Icon::Next => NEXT,
        Icon::ZoomOut => ZOOM_OUT,
        Icon::ZoomIn => ZOOM_IN,
        Icon::Fit => FIT,
        Icon::Fullscreen => FULLSCREEN,
        Icon::Open => OPEN,
        Icon::Save => SAVE,
        Icon::Info => INFO,
        Icon::Close => CLOSE,
        Icon::Minimize => MINIMIZE,
        Icon::Check => CHECK,
        Icon::Undo => UNDO,
        Icon::Redo => REDO,
        Icon::Edit => EDIT,
        Icon::Pen => PEN,
        Icon::Marker => MARKER,
        Icon::Line => LINE,
        Icon::Arrow => ARROW,
        Icon::Polyline => POLYLINE,
        Icon::Rect => RECT,
        Icon::Ellipse => ELLIPSE,
        Icon::Mosaic => MOSAIC,
        Icon::TextT => TEXT_T,
        Icon::Eraser => ERASER,
    }
}

fn dist_to_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

fn distance(shape: Shape, x: f32, y: f32) -> f32 {
    match shape {
        Shape::Poly(pts) => pts
            .windows(2)
            .map(|w| dist_to_segment(x, y, w[0], w[1]))
            .fold(f32::MAX, f32::min),
        Shape::Circle(cx, cy, r) => (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r).abs(),
    }
}

/// 渲染成 `size`×`size` 的覆盖率蒙版。
pub fn render(icon: Icon, size: usize) -> Vec<u8> {
    let scale = size as f32 / GRID;
    let half = STROKE * scale / 2.0;
    let list = shapes(icon);
    let mut mask = vec![0u8; size * size];
    for py in 0..size {
        for px in 0..size {
            // 像素中心换算到设计网格
            let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let d = list
                .iter()
                .map(|&s| distance(s, x, y))
                .fold(f32::MAX, f32::min);
            let cov = (half + 0.5 - d * scale).clamp(0.0, 1.0);
            mask[py * size + px] = (cov * 255.0).round() as u8;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 25] = [
        Icon::Pen,
        Icon::Marker,
        Icon::Line,
        Icon::Arrow,
        Icon::Polyline,
        Icon::Rect,
        Icon::Ellipse,
        Icon::Mosaic,
        Icon::TextT,
        Icon::Eraser,
        Icon::Prev,
        Icon::Next,
        Icon::ZoomOut,
        Icon::ZoomIn,
        Icon::Fit,
        Icon::Fullscreen,
        Icon::Open,
        Icon::Save,
        Icon::Info,
        Icon::Close,
        Icon::Minimize,
        Icon::Check,
        Icon::Undo,
        Icon::Redo,
        Icon::Edit,
    ];

    fn at(mask: &[u8], size: usize, x: usize, y: usize) -> u8 {
        mask[y * size + x]
    }

    #[test]
    fn every_icon_draws_something_but_not_everything() {
        for icon in ALL {
            for size in [16, 20, 24, 32, 48] {
                let m = render(icon, size);
                let lit = m.iter().filter(|&&c| c > 128).count();
                assert!(lit > size / 2, "{icon:?} @{size} 几乎没画出东西: {lit}");
                assert!(lit < size * size / 2, "{icon:?} @{size} 画满了: {lit}");
            }
        }
    }

    #[test]
    fn close_is_an_x_and_symmetric() {
        let s = 32;
        let m = render(Icon::Close, s);
        // 对角线上有笔画，中心有笔画（两线相交），四边中点没有
        assert!(at(&m, s, 16, 16) > 200);
        assert!(at(&m, s, 10, 10) > 200 && at(&m, s, 22, 10) > 200);
        assert_eq!(at(&m, s, 16, 4), 0);
        assert_eq!(at(&m, s, 4, 16), 0);
        // 左右、上下镜像对称（允许 1 级舍入误差）
        for y in 0..s {
            for x in 0..s {
                let a = at(&m, s, x, y) as i32;
                assert!((a - at(&m, s, s - 1 - x, y) as i32).abs() <= 1, "({x},{y})");
                assert!((a - at(&m, s, x, s - 1 - y) as i32).abs() <= 1, "({x},{y})");
            }
        }
    }

    #[test]
    fn redo_is_the_left_right_mirror_of_undo() {
        let s = 32;
        let (undo, redo) = (render(Icon::Undo, s), render(Icon::Redo, s));
        for y in 0..s {
            for x in 0..s {
                let (a, b) = (at(&undo, s, x, y) as i32, at(&redo, s, s - 1 - x, y) as i32);
                assert!((a - b).abs() <= 1, "({x},{y}): {a} 对 {b}");
            }
        }
    }

    #[test]
    fn next_is_the_mirror_of_prev_up_to_grid_offset() {
        // 上一张的尖角朝左，下一张朝右：看各自笔画重心的横向位置
        let s = 32;
        let centroid = |icon| {
            let m = render(icon, s);
            let (mut sum, mut w) = (0.0f32, 0.0f32);
            for y in 0..s {
                for x in 0..s {
                    let c = at(&m, s, x, y) as f32;
                    sum += c * x as f32;
                    w += c;
                }
            }
            sum / w
        };
        assert!(centroid(Icon::Prev) < centroid(Icon::Next));
    }

    #[test]
    fn ring_and_polyline_distances_are_sane() {
        let ring = Shape::Circle(8.0, 8.0, 4.0);
        assert!(distance(ring, 12.0, 8.0) < 1e-4);
        assert!((distance(ring, 8.0, 8.0) - 4.0).abs() < 1e-4);
        const SEGMENT: &[(f32, f32)] = &[p(0.0, 0.0), p(10.0, 0.0)];
        let line = Shape::Poly(SEGMENT);
        assert!(
            (distance(line, 5.0, 3.0) - 3.0).abs() < 1e-4,
            "到线段中段的垂直距离"
        );
        assert!(
            (distance(line, 13.0, 4.0) - 5.0).abs() < 1e-4,
            "超出端点按到端点的距离算"
        );
    }
}
