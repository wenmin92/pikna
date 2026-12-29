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
    /// 画笔：标注工具条。
    Pen,
    /// 记号笔（半透明宽笔）。
    Marker,
    /// 直线。
    Line,
    /// 箭头。
    Arrow,
    /// 折线。
    Polyline,
    /// 矩形（描边）。
    Rect,
    /// 椭圆（描边）。
    Ellipse,
    /// 马赛克：错位网格。
    Mosaic,
    /// 文字：大写 T。
    TextT,
    /// 橡皮擦。
    Eraser,
    /// Rounded rectangle (Shape sub-mode / corner radius).
    RoundedRect,
    /// Solid fill toggle.
    Fill,
    /// Gaussian blur droplet / soft dots.
    Blur,
    /// Numbered counter badge (`①`).
    Counter,
    /// Magnifier lens tool.
    Magnifier,
    /// Pin to screen (thumbtack).
    Pin,
    /// Copy image to clipboard.
    Copy,
    /// More / output options (`⋮`).
    More,
    /// Bold text toggle (`B`).
    Bold,
    /// Italic text toggle (`I`).
    Italic,
    /// Text outline toggle (`A` with border).
    TextOutline,
    /// Text background box toggle (`[A]`).
    TextBox,
    /// Square chisel marker tip.
    SquareTip,
    /// Round marker tip.
    RoundTip,
    /// Freehand brush area mode (mosaic/blur/eraser).
    BrushFree,
    /// Output drop shadow toggle.
    Shadow,
    /// Output frame border toggle.
    Border,
}

#[derive(Clone, Copy)]
enum Shape {
    /// 折线（相邻点连成线段）。
    Poly(&'static [(f32, f32)]),
    /// 圆环：圆心与半径。
    Circle(f32, f32, f32),
    /// 实心圆点：圆心与半径。
    Dot(f32, f32, f32),
    /// 实心矩形（轴对齐）。
    FillRect(f32, f32, f32, f32),
    /// 实心多边形（偶奇规则填充，自动闭合）。
    FillPoly(&'static [(f32, f32)]),
}

/// 设计网格边长与描边宽度（网格单位）。
const GRID: f32 = 16.0;
const STROKE: f32 = 1.5;

const fn p(x: f32, y: f32) -> (f32, f32) {
    (x, y)
}

use Shape::{Circle, Dot, FillPoly, FillRect, Poly};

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

/// 画笔：细杆铅笔轮廓——长杆身、尖锥与笔尖分割线
const PEN: &[Shape] = &[
    Poly(&[
        p(2.6, 13.4),
        p(4.0, 9.6),
        p(10.6, 3.0),
        p(13.0, 5.4),
        p(6.4, 12.0),
        p(2.6, 13.4),
    ]),
    Poly(&[p(9.2, 4.4), p(11.6, 6.8)]),
];
/// 记号笔：粗杆高亮笔——宽杆身、平凿口,底下拖一条粗墨道
const MARKER: &[Shape] = &[
    Poly(&[p(3.2, 10.2), p(9.0, 3.0), p(12.8, 5.6), p(6.8, 12.6)]),
    Poly(&[p(3.2, 10.2), p(6.8, 12.6)]),
    Poly(&[p(2.2, 14.2), p(8.0, 14.2)]),
];
/// 直线：斜线加两端空心小手柄
const LINE: &[Shape] = &[
    Poly(&[p(4.6, 11.4), p(11.4, 4.6)]),
    Poly(&[
        p(2.6, 11.4),
        p(4.4, 11.4),
        p(4.4, 13.2),
        p(2.6, 13.2),
        p(2.6, 11.4),
    ]),
    Poly(&[
        p(11.6, 2.8),
        p(13.4, 2.8),
        p(13.4, 4.6),
        p(11.6, 4.6),
        p(11.6, 2.8),
    ]),
];
/// 箭头：斜线加实心三角头
const ARROW: &[Shape] = &[
    Poly(&[p(3.4, 12.6), p(10.6, 5.4)]),
    FillPoly(&[p(13.2, 2.8), p(12.7, 7.4), p(8.6, 3.3)]),
];
/// 折线：锯齿加顶点小圆点
const POLYLINE: &[Shape] = &[
    Poly(&[p(3.2, 12.0), p(6.0, 5.0), p(9.8, 9.8), p(12.8, 3.2)]),
    Dot(3.2, 12.0, 1.2),
    Dot(6.0, 5.0, 1.2),
    Dot(9.8, 9.8, 1.2),
    Dot(12.8, 3.2, 1.2),
];
/// 矩形：空心描边
const RECT: &[Shape] = &[Poly(&[
    p(3.0, 4.5),
    p(13.0, 4.5),
    p(13.0, 11.5),
    p(3.0, 11.5),
    p(3.0, 4.5),
])];
/// 椭圆：圆形轮廓
const ELLIPSE: &[Shape] = &[Circle(8.0, 8.0, 5.2)];
/// 马赛克：棋盘格——对角两格实心,外框十字分格
const MOSAIC: &[Shape] = &[
    FillRect(3.4, 3.4, 7.7, 7.7),
    FillRect(8.3, 8.3, 12.6, 12.6),
    Poly(&[
        p(3.0, 3.0),
        p(13.0, 3.0),
        p(13.0, 13.0),
        p(3.0, 13.0),
        p(3.0, 3.0),
    ]),
    Poly(&[p(3.0, 8.0), p(13.0, 8.0)]),
    Poly(&[p(8.0, 3.0), p(8.0, 13.0)]),
];
/// 文字：大写 T 带衬线底座
const TEXT_T: &[Shape] = &[
    Poly(&[p(3.5, 4.2), p(12.5, 4.2)]),
    Poly(&[p(8.0, 4.2), p(8.0, 12.6)]),
    Poly(&[p(5.8, 12.6), p(10.2, 12.6)]),
];
/// 橡皮擦：斜块轮廓、分界与底下一道擦痕
const ERASER: &[Shape] = &[
    Poly(&[
        p(2.6, 10.2),
        p(8.6, 4.2),
        p(13.4, 9.0),
        p(7.4, 13.4),
        p(2.6, 10.2),
    ]),
    Poly(&[p(5.8, 12.2), p(10.9, 7.1)]),
    Poly(&[p(2.4, 14.6), p(6.4, 14.6)]),
];
/// Rounded rectangle outline.
const ROUNDED_RECT: &[Shape] = &[Poly(&[
    p(5.2, 4.2),
    p(10.8, 4.2),
    p(12.6, 5.4),
    p(13.2, 7.0),
    p(13.2, 9.0),
    p(12.6, 10.6),
    p(10.8, 11.8),
    p(5.2, 11.8),
    p(3.4, 10.6),
    p(2.8, 9.0),
    p(2.8, 7.0),
    p(3.4, 5.4),
    p(5.2, 4.2),
])];
/// Solid fill badge (outlined square with solid inner block).
const FILL: &[Shape] = &[
    Poly(&[
        p(2.8, 2.8),
        p(13.2, 2.8),
        p(13.2, 13.2),
        p(2.8, 13.2),
        p(2.8, 2.8),
    ]),
    FillRect(5.0, 5.0, 11.0, 11.0),
];
/// Blur droplet / soft diffusion icon.
const BLUR: &[Shape] = &[
    Poly(&[
        p(8.0, 2.5),
        p(11.8, 8.2),
        p(12.2, 10.4),
        p(10.8, 12.6),
        p(8.0, 13.5),
        p(5.2, 12.6),
        p(3.8, 10.4),
        p(4.2, 8.2),
        p(8.0, 2.5),
    ]),
    Dot(8.0, 9.8, 1.8),
];
/// Numbered counter badge (`①`).
const COUNTER: &[Shape] = &[
    Circle(8.0, 8.0, 5.8),
    Poly(&[p(6.8, 6.2), p(8.2, 4.8), p(8.2, 11.2)]),
    Poly(&[p(6.4, 11.2), p(10.0, 11.2)]),
];
/// Magnifier lens (glass + handle + inner target dot).
const MAGNIFIER: &[Shape] = &[
    Circle(6.8, 6.8, 4.4),
    Poly(&[p(10.1, 10.1), p(13.8, 13.8)]),
    Dot(6.8, 6.8, 1.3),
];
/// Thumbtack pin icon (Pin to Screen).
const PIN: &[Shape] = &[
    Poly(&[
        p(6.0, 2.6),
        p(11.8, 2.6),
        p(10.4, 7.0),
        p(12.8, 9.2),
        p(5.0, 9.2),
        p(7.4, 7.0),
        p(6.0, 2.6),
    ]),
    Poly(&[p(8.9, 9.2), p(8.9, 13.8)]),
];
/// Double-sheet copy icon.
const COPY: &[Shape] = &[
    Poly(&[
        p(5.6, 5.4),
        p(12.8, 5.4),
        p(12.8, 13.4),
        p(5.6, 13.4),
        p(5.6, 5.4),
    ]),
    Poly(&[p(3.2, 10.6), p(3.2, 2.8), p(10.4, 2.8)]),
];
/// Vertical ellipsis (`⋮`) for Output Options.
const MORE: &[Shape] = &[
    Dot(8.0, 3.6, 1.35),
    Dot(8.0, 8.0, 1.35),
    Dot(8.0, 12.4, 1.35),
];
/// Bold `B`.
const BOLD: &[Shape] = &[
    Poly(&[p(4.4, 3.0), p(4.4, 13.0)]),
    Poly(&[p(5.6, 3.0), p(5.6, 13.0)]),
    Poly(&[
        p(4.4, 3.0),
        p(9.6, 3.0),
        p(11.2, 4.4),
        p(11.2, 6.4),
        p(9.6, 7.8),
        p(4.4, 7.8),
    ]),
    Poly(&[
        p(4.4, 7.8),
        p(10.4, 7.8),
        p(12.0, 9.4),
        p(12.0, 11.4),
        p(10.4, 13.0),
        p(4.4, 13.0),
    ]),
];
/// Slanted `I`.
const ITALIC: &[Shape] = &[
    Poly(&[p(6.8, 3.0), p(12.2, 3.0)]),
    Poly(&[p(9.6, 3.0), p(6.4, 13.0)]),
    Poly(&[p(3.8, 13.0), p(9.2, 13.0)]),
];
/// Outlined `A` (text stroke outline).
const TEXT_OUTLINE: &[Shape] = &[
    Poly(&[p(3.6, 13.0), p(8.0, 3.0), p(12.4, 13.0)]),
    Poly(&[p(5.4, 9.6), p(10.6, 9.6)]),
    Poly(&[p(2.2, 14.2), p(13.8, 14.2)]),
];
/// Filled badge with inner text bar (`[A]`).
const TEXT_BOX: &[Shape] = &[
    Poly(&[
        p(2.4, 3.4),
        p(13.6, 3.4),
        p(13.6, 12.6),
        p(2.4, 12.6),
        p(2.4, 3.4),
    ]),
    Poly(&[p(5.0, 6.2), p(11.0, 6.2)]),
    Poly(&[p(8.0, 6.2), p(8.0, 10.6)]),
];
/// Square chisel tip for highlighter marker.
const SQUARE_TIP: &[Shape] = &[FillRect(4.5, 4.5, 11.5, 11.5)];
/// Round tip for highlighter marker.
const ROUND_TIP: &[Shape] = &[Dot(8.0, 8.0, 3.8)];
/// Freehand wavy stroke (brush mode for mosaic/eraser).
const BRUSH_FREE: &[Shape] = &[Poly(&[
    p(2.6, 10.8),
    p(5.2, 5.2),
    p(8.2, 10.8),
    p(10.8, 5.2),
    p(13.4, 10.4),
])];
/// Drop shadow output option icon.
const SHADOW: &[Shape] = &[
    Poly(&[
        p(2.6, 2.6),
        p(11.0, 2.6),
        p(11.0, 11.0),
        p(2.6, 11.0),
        p(2.6, 2.6),
    ]),
    FillRect(5.2, 11.6, 13.4, 13.6),
    FillRect(11.6, 5.2, 13.6, 13.4),
];
/// Outer frame border output option icon.
const BORDER: &[Shape] = &[
    Poly(&[
        p(2.4, 2.4),
        p(13.6, 2.4),
        p(13.6, 13.6),
        p(2.4, 13.6),
        p(2.4, 2.4),
    ]),
    Poly(&[
        p(5.4, 5.4),
        p(10.6, 5.4),
        p(10.6, 10.6),
        p(5.4, 10.6),
        p(5.4, 5.4),
    ]),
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
        Icon::RoundedRect => ROUNDED_RECT,
        Icon::Fill => FILL,
        Icon::Blur => BLUR,
        Icon::Counter => COUNTER,
        Icon::Magnifier => MAGNIFIER,
        Icon::Pin => PIN,
        Icon::Copy => COPY,
        Icon::More => MORE,
        Icon::Bold => BOLD,
        Icon::Italic => ITALIC,
        Icon::TextOutline => TEXT_OUTLINE,
        Icon::TextBox => TEXT_BOX,
        Icon::SquareTip => SQUARE_TIP,
        Icon::RoundTip => ROUND_TIP,
        Icon::BrushFree => BRUSH_FREE,
        Icon::Shadow => SHADOW,
        Icon::Border => BORDER,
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
        // 填充形状在 render() 里单独算覆盖率,不走描边距离
        Shape::Dot(..) | Shape::FillRect(..) | Shape::FillPoly(_) => f32::MAX,
    }
}

/// 渲染成 `size`×`size` 的覆盖率蒙版。
pub fn render(icon: Icon, size: usize) -> Vec<u8> {
    let scale = size as f32 / GRID;
    // 描边的物理宽度封顶 1.8 设备像素：格网按比例放大后细线图标（铅笔杆这类）会糊成一团,
    // 精致感来自任何尺寸下都保持细线；低 DPI 的 16px 还是按网格比例（1.5px）。
    let half = (STROKE * scale / 2.0).min(0.9);
    let list = shapes(icon);
    let mut mask = vec![0u8; size * size];
    for py in 0..size {
        for px in 0..size {
            // 像素中心换算到设计网格
            let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let mut dmin = f32::MAX;
            let mut fill = 0.0f32;
            for &s in list {
                match s {
                    Shape::Poly(_) | Shape::Circle(..) => dmin = dmin.min(distance(s, x, y)),
                    Shape::Dot(cx, cy, r) => {
                        let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r;
                        fill = fill.max((0.5 - d * scale).clamp(0.0, 1.0));
                    }
                    Shape::FillRect(x0, y0, x1, y1) => {
                        let dx = (x0 - x).max(x - x1).max(0.0);
                        let dy = (y0 - y).max(y - y1).max(0.0);
                        let out = (dx * dx + dy * dy).sqrt();
                        let ins = (x - x0).min(x1 - x).min(y - y0).min(y1 - y);
                        let d = if ins > 0.0 { -ins } else { out };
                        fill = fill.max((0.5 - d * scale).clamp(0.0, 1.0));
                    }
                    Shape::FillPoly(pts) => {
                        let mut edge = f32::MAX;
                        let mut inside = false;
                        let n = pts.len();
                        for i in 0..n {
                            let a = pts[i];
                            let b = pts[(i + 1) % n];
                            edge = edge.min(dist_to_segment(x, y, a, b));
                            if a.1 != b.1 {
                                let (ymin, ymax) = (a.1.min(b.1), a.1.max(b.1));
                                if y >= ymin && y < ymax {
                                    let xint = a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1);
                                    if x < xint {
                                        inside = !inside;
                                    }
                                }
                            }
                        }
                        let d = if inside { -edge } else { edge };
                        fill = fill.max((0.5 - d * scale).clamp(0.0, 1.0));
                    }
                }
            }
            let stroke = (half + 0.5 - dmin * scale).clamp(0.0, 1.0);
            let cov = stroke.max(fill);
            mask[py * size + px] = (cov * 255.0).round() as u8;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 42] = [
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
        Icon::RoundedRect,
        Icon::Fill,
        Icon::Blur,
        Icon::Counter,
        Icon::Magnifier,
        Icon::Pin,
        Icon::Copy,
        Icon::More,
        Icon::Bold,
        Icon::Italic,
        Icon::TextOutline,
        Icon::TextBox,
        Icon::SquareTip,
        Icon::RoundTip,
        Icon::BrushFree,
        Icon::Shadow,
        Icon::Border,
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
        // 臂上的点只要求明显有笔画：细描边下臂缘是渐变的过渡带,
        // 卡 200 以上量的是旧粗描边的厚度,不是" X 画没画出来"。
        assert!(at(&m, s, 10, 10) > 100 && at(&m, s, 22, 10) > 100);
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
