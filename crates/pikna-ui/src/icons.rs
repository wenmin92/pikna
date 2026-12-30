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
    /// 椭圆（描边）。
    Ellipse,
    /// 马赛克：错位网格。
    Mosaic,
    /// 3x3 pixelation block pattern for Row 2 Mosaic mode button.
    MosaicMode,
    /// 文字：大写 T。
    TextT,
    /// 橡皮擦。
    Eraser,
    /// Gaussian blur concentric rings.
    Blur,
    /// Numbered counter badge (`❶`).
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
    /// Text background box toggle (`■A`).
    TextBox,
    /// Output drop shadow toggle.
    Shadow,
    /// Output frame border toggle.
    Border,
    /// Overlapping rectangle + ellipse tool group (Snipaste Tool 1).
    ShapeGroup,
    /// Zigzag polyline ending in arrowhead (Snipaste Tool 2).
    LineArrow,
    /// Hatched rectangle area mode (Marker / Mosaic / Eraser).
    HatchedRect,
    /// Hatched ellipse area mode (Marker / Mosaic / Eraser).
    HatchedEllipse,
    /// Sharp rectangle with bottom-right corner-radius indicator triangle `◢`.
    RectCorner,
    /// Rounded rectangle with bottom-right corner-radius indicator triangle `◢`.
    RoundedRectCorner,
    /// Stacked arrow over plain line (`开/关箭头`).
    ArrowToggle,
    /// Double-ring numbered counter style (`◎1`).
    CounterRing,
    /// Outline numbered counter style (`①`).
    CounterOutline,
    /// OCR text recognition entry (`[A]` scan corners).
    OcrScan,
    /// Magnifier smooth bilinear filter toggle (`•`).
    SmoothDot,
    /// Magnifier clear source content toggle (`pb_clearContent`).
    ClearContent,
    /// Magnifier nearest-neighbor crisp pixel grid toggle (`Toggle smoothness` OFF).
    PixelCrisp,
    /// Magnifier smooth bilinear circle toggle (`Toggle smoothness` ON).
    PixelSmooth,
    /// Eyedropper color sampler inside the ColorPicker popover.
    Eyedropper,
}

#[derive(Clone, Copy)]
enum Shape {
    /// 折线（相邻点连成线段）。
    Poly(&'static [(f32, f32)]),
    /// 圆环：圆心与半径。
    Circle(f32, f32, f32),
    /// Stroked axis-aligned ellipse: center and radii.
    Ellipse(f32, f32, f32, f32),
    /// 实心圆点：圆心与半径。
    Dot(f32, f32, f32),
    /// 实心矩形（轴对齐）。
    FillRect(f32, f32, f32, f32),
    /// 实心多边形（偶奇规则填充，自动闭合）。
    FillPoly(&'static [(f32, f32)]),
    /// Subtractive polyline cutout (for inverted `1` in `❶` and `A` in `[A]`).
    CutPoly(&'static [(f32, f32)]),
    /// Diagonal 45-degree hatch fill inside an axis-aligned rectangle `(x0, y0, x1, y1)`.
    HatchRect(f32, f32, f32, f32),
    /// Diagonal 45-degree hatch fill inside an ellipse `(cx, cy, rx, ry)`.
    HatchEllipse(f32, f32, f32, f32),
}

/// Design grid side length and crisp stroke weight (grid units).
const GRID: f32 = 16.0;
const STROKE: f32 = 1.32;

const fn p(x: f32, y: f32) -> (f32, f32) {
    (x, y)
}

use Shape::{Circle, CutPoly, Dot, Ellipse, FillPoly, FillRect, HatchEllipse, HatchRect, Poly};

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
    FillRect(7.9, 2.5, 9.5, 5.4),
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
const CHECK: &[Shape] = &[Poly(&[p(2.6, 8.4), p(6.3, 12.1), p(13.5, 4.2)])];
/// Bold filled curved back arrow matching Snipaste Undo.
const UNDO: &[Shape] = &[
    FillPoly(&[p(1.9, 6.2), p(6.8, 2.3), p(6.8, 10.1)]),
    FillPoly(&[
        p(6.4, 4.7),
        p(9.6, 4.8),
        p(12.2, 6.1),
        p(13.7, 8.5),
        p(14.1, 11.8),
        p(13.3, 13.2),
        p(12.3, 10.6),
        p(10.7, 8.7),
        p(8.6, 7.8),
        p(6.4, 7.7),
    ]),
];
/// Exact left-right mirror of Undo: Redo.
const REDO: &[Shape] = &[
    FillPoly(&[p(14.1, 6.2), p(9.2, 2.3), p(9.2, 10.1)]),
    FillPoly(&[
        p(9.6, 4.7),
        p(6.4, 4.8),
        p(3.8, 6.1),
        p(2.3, 8.5),
        p(1.9, 11.8),
        p(2.7, 13.2),
        p(3.7, 10.6),
        p(5.3, 8.7),
        p(7.4, 7.8),
        p(9.6, 7.7),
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
/// 记号笔：Snipaste 式粗杆荧光笔（宽斜笔身 + 斜切扁笔尖）
const MARKER: &[Shape] = &[
    Poly(&[
        p(5.2, 7.2),
        p(10.2, 2.2),
        p(13.8, 5.8),
        p(8.8, 10.8),
        p(5.2, 7.2),
    ]),
    Poly(&[p(5.2, 7.2), p(3.8, 9.8), p(6.2, 12.2), p(8.8, 10.8)]),
    FillPoly(&[p(2.0, 13.8), p(3.8, 10.1), p(5.9, 12.2), p(3.7, 13.8)]),
];
/// 椭圆：圆形轮廓
const ELLIPSE: &[Shape] = &[Circle(8.0, 8.0, 5.2)];
/// 马赛克：Snipaste Row 1 2x2 diagonal checkerboard without internal crosshairs.
const MOSAIC: &[Shape] = &[
    FillRect(8.0, 2.5, 13.5, 8.0),
    FillRect(2.5, 8.0, 8.0, 13.5),
    Poly(&[
        p(2.5, 2.5),
        p(13.5, 2.5),
        p(13.5, 13.5),
        p(2.5, 13.5),
        p(2.5, 2.5),
    ]),
];
/// 3x3 5-block pixelation checkerboard for Row 2 Mosaic mode button.
const MOSAIC_MODE: &[Shape] = &[
    FillRect(1.6, 1.6, 5.8, 5.8),
    FillRect(10.2, 1.6, 14.4, 5.8),
    FillRect(5.9, 5.9, 10.1, 10.1),
    FillRect(1.6, 10.2, 5.8, 14.4),
    FillRect(10.2, 10.2, 14.4, 14.4),
];
/// Clean geometric sans-serif capital `T`.
const TEXT_T: &[Shape] = &[
    FillRect(2.9, 2.6, 13.1, 4.3),
    FillRect(7.15, 2.6, 8.85, 13.6),
];
/// 橡皮擦：Snipaste 式斜置双半块（下半实心 + 上半空心）
const ERASER: &[Shape] = &[
    Poly(&[
        p(2.6, 10.0),
        p(9.0, 3.4),
        p(13.6, 8.0),
        p(7.2, 13.6),
        p(2.6, 10.0),
    ]),
    FillPoly(&[p(2.6, 10.0), p(5.6, 7.0), p(10.0, 11.2), p(7.2, 13.6)]),
    Poly(&[p(6.8, 13.6), p(13.4, 13.6)]),
];
/// Soft concentric blur rings matching Snipaste's Blur toggle icon.
const BLUR: &[Shape] = &[
    Circle(8.0, 8.0, 5.6),
    Circle(8.0, 8.0, 3.4),
    Dot(8.0, 8.0, 1.4),
];
/// Solid filled numbered counter badge (`❶`) matching Snipaste Tool 7.
const COUNTER: &[Shape] = &[
    Dot(8.0, 8.0, 5.7),
    CutPoly(&[p(6.9, 6.1), p(8.3, 4.8), p(8.3, 11.1)]),
    CutPoly(&[p(6.7, 11.1), p(9.7, 11.1)]),
];
/// Clean magnifying glass lens matching Snipaste Tool 8.
const MAGNIFIER: &[Shape] = &[Circle(6.8, 6.8, 4.5), Poly(&[p(10.1, 10.1), p(13.8, 13.8)])];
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
/// Bold `B` with crisp double-stem weight and balanced bowls.
const BOLD: &[Shape] = &[
    Poly(&[p(4.2, 2.8), p(4.2, 13.2)]),
    Poly(&[p(5.5, 2.8), p(5.5, 13.2)]),
    Poly(&[
        p(3.2, 2.8),
        p(9.2, 2.8),
        p(10.8, 4.2),
        p(10.8, 6.2),
        p(9.2, 7.6),
        p(4.2, 7.6),
    ]),
    Poly(&[
        p(4.2, 7.6),
        p(10.0, 7.6),
        p(11.8, 9.2),
        p(11.8, 11.6),
        p(10.0, 13.2),
        p(3.2, 13.2),
    ]),
];
/// Slanted `I` with balanced serifs.
const ITALIC: &[Shape] = &[
    Poly(&[p(7.2, 3.0), p(12.2, 3.0)]),
    Poly(&[p(9.7, 3.0), p(6.3, 13.0)]),
    Poly(&[p(3.8, 13.0), p(8.8, 13.0)]),
];
/// Double-stroked hollow `A` matching Snipaste's text outline icon.
const TEXT_OUTLINE: &[Shape] = &[
    Poly(&[p(3.2, 13.2), p(7.3, 2.8), p(8.7, 2.8), p(12.8, 13.2)]),
    Poly(&[p(5.1, 13.2), p(6.1, 10.4), p(9.9, 10.4), p(10.9, 13.2)]),
    Poly(&[p(6.7, 8.4), p(8.0, 5.0), p(9.3, 8.4), p(6.7, 8.4)]),
];
/// Solid badge with cutout `A` (`■A`) matching Snipaste's text background fill icon.
const TEXT_BOX: &[Shape] = &[
    FillRect(2.8, 2.8, 13.2, 13.2),
    CutPoly(&[p(5.1, 11.4), p(8.0, 4.6), p(10.9, 11.4)]),
    CutPoly(&[p(6.1, 9.2), p(9.9, 9.2)]),
];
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
/// Overlapping rectangle + horizontal oval matching Snipaste Tool 1 (`矩形/椭圆`).
const SHAPE_GROUP: &[Shape] = &[
    Poly(&[p(1.6, 2.6), p(11.2, 2.6), p(11.2, 6.9)]),
    Poly(&[p(1.6, 2.6), p(1.6, 10.6), p(6.3, 10.6)]),
    Ellipse(10.4, 10.2, 4.2, 3.1),
];
/// Zigzag polyline ending in arrowhead matching Snipaste Tool 2 (`折线/箭头`).
const LINE_ARROW: &[Shape] = &[
    Poly(&[p(2.4, 11.8), p(5.8, 7.6), p(8.8, 10.2), p(12.2, 4.6)]),
    FillPoly(&[p(13.6, 2.8), p(13.2, 6.8), p(10.0, 4.4)]),
];
/// Hatched rectangle area mode matching Snipaste Marker / Mosaic / Eraser.
const HATCHED_RECT: &[Shape] = &[
    HatchRect(1.5, 3.0, 14.5, 13.0),
    Poly(&[
        p(1.5, 3.0),
        p(14.5, 3.0),
        p(14.5, 13.0),
        p(1.5, 13.0),
        p(1.5, 3.0),
    ]),
];
/// Hatched ellipse area mode matching Snipaste Marker / Mosaic / Eraser.
const HATCHED_ELLIPSE: &[Shape] = &[
    HatchEllipse(8.0, 8.0, 6.6, 4.9),
    Ellipse(8.0, 8.0, 6.6, 4.9),
];
/// Centered sharp rectangle (the split-popover `▾` indicator is painted in the tile corner).
const RECT_CORNER: &[Shape] = &[Poly(&[
    p(2.0, 3.8),
    p(14.0, 3.8),
    p(14.0, 12.2),
    p(2.0, 12.2),
    p(2.0, 3.8),
])];
/// Centered rounded rectangle (the split-popover `▾` indicator is painted in the tile corner).
const ROUNDED_RECT_CORNER: &[Shape] = &[Poly(&[
    p(4.4, 3.8),
    p(11.6, 3.8),
    p(13.4, 4.8),
    p(14.0, 6.4),
    p(14.0, 9.6),
    p(13.4, 11.2),
    p(11.6, 12.2),
    p(4.4, 12.2),
    p(2.6, 11.2),
    p(2.0, 9.6),
    p(2.0, 6.4),
    p(2.6, 4.8),
    p(4.4, 3.8),
])];
/// Arrow stacked over plain line (`开/关箭头 (Tab)`) matching Snipaste Tool 2.
const ARROW_TOGGLE: &[Shape] = &[
    Poly(&[p(3.0, 5.8), p(10.4, 5.8)]),
    FillPoly(&[p(13.4, 5.8), p(9.8, 3.6), p(9.8, 8.0)]),
    Poly(&[p(3.0, 11.2), p(13.0, 11.2)]),
];
/// Concentric double-ring counter style (`◎1`) matching Snipaste Tool 7 middle style.
const COUNTER_RING: &[Shape] = &[
    Circle(8.0, 8.0, 6.2),
    Dot(8.0, 8.0, 4.3),
    CutPoly(&[p(7.1, 6.5), p(8.2, 5.4), p(8.2, 10.6)]),
    CutPoly(&[p(6.9, 10.6), p(9.4, 10.6)]),
];
/// Outline counter style (`①`) matching Snipaste Tool 7 right style.
const COUNTER_OUTLINE: &[Shape] = &[
    Circle(8.0, 8.0, 5.8),
    Poly(&[p(6.9, 6.2), p(8.3, 4.8), p(8.3, 11.2)]),
    Poly(&[p(6.6, 11.2), p(9.9, 11.2)]),
];
/// OCR text recognition scan brackets around `A` matching Snipaste Row 1 `[A]`.
const OCR_SCAN: &[Shape] = &[
    Poly(&[p(2.2, 5.2), p(2.2, 2.2), p(5.2, 2.2)]),
    Poly(&[p(10.8, 2.2), p(13.8, 2.2), p(13.8, 5.2)]),
    Poly(&[p(13.8, 10.8), p(13.8, 13.8), p(10.8, 13.8)]),
    Poly(&[p(5.2, 13.8), p(2.2, 13.8), p(2.2, 10.8)]),
    Poly(&[p(5.4, 11.4), p(8.0, 4.8), p(10.6, 11.4)]),
    Poly(&[p(6.3, 9.2), p(9.7, 9.2)]),
];
/// Smooth bilinear toggle dot (`•`) matching Snipaste Magnifier sub-bar.
const SMOOTH_DOT: &[Shape] = &[Dot(8.0, 8.0, 2.5)];
/// Square frame with bottom-right diagonal eraser (`清除区域内容` / `pb_clearContent`).
const CLEAR_CONTENT: &[Shape] = &[
    Poly(&[p(2.2, 13.0), p(2.2, 2.4), p(12.8, 2.4), p(12.8, 7.2)]),
    Poly(&[p(2.2, 13.0), p(7.0, 13.0)]),
    FillPoly(&[p(7.6, 12.4), p(11.6, 8.4), p(14.2, 11.0), p(10.2, 14.6)]),
    Poly(&[p(6.4, 11.2), p(8.8, 13.6)]),
];
/// Crisp pixelated 2×2 grid for nearest-neighbor magnification (`Toggle smoothness` OFF).
const PIXEL_CRISP: &[Shape] = &[
    FillRect(3.2, 3.2, 7.2, 7.2),
    FillRect(8.8, 3.2, 12.8, 7.2),
    FillRect(3.2, 8.8, 7.2, 12.8),
    FillRect(8.8, 8.8, 12.8, 12.8),
];
/// Smooth anti-aliased dot + ring for bilinear magnification (`Toggle smoothness` ON).
const PIXEL_SMOOTH: &[Shape] = &[Dot(8.0, 8.0, 2.6), Circle(8.0, 8.0, 5.2)];
/// Eyedropper pipette matching color picker sampler affordance.
const EYEDROPPER: &[Shape] = &[
    Poly(&[
        p(3.0, 13.0),
        p(4.6, 10.0),
        p(9.4, 5.2),
        p(10.8, 6.6),
        p(6.0, 11.4),
        p(3.0, 13.0),
    ]),
    Poly(&[p(8.8, 4.0), p(12.0, 7.2)]),
    FillPoly(&[p(9.8, 3.6), p(12.4, 6.2), p(13.2, 5.0), p(11.0, 2.8)]),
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
        Icon::Ellipse => ELLIPSE,
        Icon::Mosaic => MOSAIC,
        Icon::MosaicMode => MOSAIC_MODE,
        Icon::TextT => TEXT_T,
        Icon::Eraser => ERASER,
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
        Icon::Shadow => SHADOW,
        Icon::Border => BORDER,
        Icon::ShapeGroup => SHAPE_GROUP,
        Icon::LineArrow => LINE_ARROW,
        Icon::HatchedRect => HATCHED_RECT,
        Icon::HatchedEllipse => HATCHED_ELLIPSE,
        Icon::RectCorner => RECT_CORNER,
        Icon::RoundedRectCorner => ROUNDED_RECT_CORNER,
        Icon::ArrowToggle => ARROW_TOGGLE,
        Icon::CounterRing => COUNTER_RING,
        Icon::CounterOutline => COUNTER_OUTLINE,
        Icon::OcrScan => OCR_SCAN,
        Icon::SmoothDot => SMOOTH_DOT,
        Icon::ClearContent => CLEAR_CONTENT,
        Icon::PixelCrisp => PIXEL_CRISP,
        Icon::PixelSmooth => PIXEL_SMOOTH,
        Icon::Eyedropper => EYEDROPPER,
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
        Shape::Ellipse(cx, cy, rx, ry) => {
            let (nx, ny) = ((x - cx) / rx.max(0.5), (y - cy) / ry.max(0.5));
            let m = (nx * nx + ny * ny).sqrt();
            if m < 1e-4 {
                rx.min(ry)
            } else {
                let gx = nx / rx.max(0.5);
                let gy = ny / ry.max(0.5);
                ((m - 1.0) / (gx * gx + gy * gy).sqrt().max(1e-4)).abs()
            }
        }
        // 填充与挖空形状在 render() 里单独算覆盖率,不走描边距离
        Shape::Dot(..)
        | Shape::FillRect(..)
        | Shape::FillPoly(_)
        | Shape::CutPoly(_)
        | Shape::HatchRect(..)
        | Shape::HatchEllipse(..) => f32::MAX,
    }
}

/// 渲染成 `size`×`size` 的覆盖率蒙版。
pub fn render(icon: Icon, size: usize) -> Vec<u8> {
    let scale = size as f32 / GRID;
    // Cap physical half-width so vector strokes stay razor-sharp at 16px and HiDPI alike.
    let half = (STROKE * scale / 2.0).min(0.82);
    let cut_half = (STROKE * scale * 0.48).clamp(0.55, 0.95);
    let list = shapes(icon);
    let mut mask = vec![0u8; size * size];
    for py in 0..size {
        for px in 0..size {
            // 像素中心换算到设计网格
            let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let mut dmin = f32::MAX;
            let mut fill = 0.0f32;
            let mut cut_dmin = f32::MAX;
            for &s in list {
                match s {
                    Shape::Poly(_) | Shape::Circle(..) | Shape::Ellipse(..) => {
                        dmin = dmin.min(distance(s, x, y));
                    }
                    Shape::CutPoly(pts) => {
                        let d = pts
                            .windows(2)
                            .map(|w| dist_to_segment(x, y, w[0], w[1]))
                            .fold(f32::MAX, f32::min);
                        cut_dmin = cut_dmin.min(d);
                    }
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
                    Shape::HatchRect(x0, y0, x1, y1) => {
                        let dx = (x0 - x).max(x - x1).max(0.0);
                        let dy = (y0 - y).max(y - y1).max(0.0);
                        let out = (dx * dx + dy * dy).sqrt();
                        let ins = (x - x0).min(x1 - x).min(y - y0).min(y1 - y);
                        let d = if ins > 0.0 { -ins } else { out };
                        let clip = (0.5 - d * scale).clamp(0.0, 1.0);
                        if clip > 0.0 {
                            // Crisp 45-degree diagonal crosshatch pattern matching Snipaste.
                            let spacing = 2.8_f32;
                            let phase_a = ((x + y) / spacing).fract();
                            let phase_b = ((x - y + 32.0) / spacing).fract();
                            let da = (phase_a - 0.5).abs() * spacing * 0.707;
                            let db = (phase_b - 0.5).abs() * spacing * 0.707;
                            let line_c = (0.90 - da.min(db) * scale * 1.3).clamp(0.0, 1.0);
                            fill = fill.max(clip * line_c);
                        }
                    }
                    Shape::HatchEllipse(cx, cy, rx, ry) => {
                        let nx = (x - cx) / rx.max(0.5);
                        let ny = (y - cy) / ry.max(0.5);
                        let d = ((nx * nx + ny * ny).sqrt() - 1.0) * rx.min(ry);
                        let clip = (0.5 - d * scale).clamp(0.0, 1.0);
                        if clip > 0.0 {
                            let spacing = 2.8_f32;
                            let phase_a = ((x + y) / spacing).fract();
                            let phase_b = ((x - y + 32.0) / spacing).fract();
                            let da = (phase_a - 0.5).abs() * spacing * 0.707;
                            let db = (phase_b - 0.5).abs() * spacing * 0.707;
                            let line_c = (0.90 - da.min(db) * scale * 1.3).clamp(0.0, 1.0);
                            fill = fill.max(clip * line_c);
                        }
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
            let cut = (cut_half + 0.5 - cut_dmin * scale).clamp(0.0, 1.0);
            let cov = (stroke.max(fill) - cut).clamp(0.0, 1.0);
            mask[py * size + px] = (cov * 255.0).round() as u8;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 49] = [
        Icon::Pen,
        Icon::Marker,
        Icon::Ellipse,
        Icon::Mosaic,
        Icon::MosaicMode,
        Icon::TextT,
        Icon::Eraser,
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
        Icon::Shadow,
        Icon::Border,
        Icon::ShapeGroup,
        Icon::LineArrow,
        Icon::HatchedRect,
        Icon::HatchedEllipse,
        Icon::RectCorner,
        Icon::RoundedRectCorner,
        Icon::ArrowToggle,
        Icon::CounterRing,
        Icon::CounterOutline,
        Icon::OcrScan,
        Icon::SmoothDot,
        Icon::ClearContent,
        Icon::PixelCrisp,
        Icon::PixelSmooth,
        Icon::Eyedropper,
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
