//! 标注会话核心:看图窗口与贴图共用的一套标注编辑模型。
//!
//! 与旧的「松手即烧进像素」不同,会话期间笔画是两层合成的:
//!
//! - **底图层**不动(宿主的原图),马赛克以补丁位图的形式按区域叠上去;
//! - **墨水层**是一张同尺寸的透明位图,画笔、记号笔、形状、文字都落在这里,
//!   橡皮擦按像素在上面擦出洞——底下的图不在这一层,永远擦不到。
//!
//! 刚画完的形状是「活动图案」:还是矢量,可以拖动移位、拉手柄调大小、改色改粗;
//! 画下一笔、点右键或关闭会话时定稿,光栅化进墨水层。撤销/重做按操作表重放,
//! 操作表(笔画、擦除路径、马赛克补丁)是真相,墨水层随时可以按它重铺。
//!
//! 本模块不碰窗口与字体:文字蒙版的栅格化由宿主实现 [`TextRaster`] 传进来;
//! 显示合成(缩放、贴屏)也是宿主的事,这里只保证墨水层与补丁永远是操作表的忠实渲染。

use pikna_raster::{Annotation, Bitmap};

mod geometry;
mod gesture;
mod text;

pub use gesture::TextKey;
pub use text::TextSession;

#[cfg(test)]
mod tests;

/// 标注的工具。数字键 1–9、0 按这个顺序选。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pen,
    Marker,
    Line,
    Arrow,
    Polyline,
    Rect,
    Ellipse,
    Mosaic,
    Text,
    Eraser,
}

impl Tool {
    /// 在工具条里的顺序号(0 起);与 [`Tool::from_index`] 互逆。
    pub fn index(self) -> usize {
        match self {
            Tool::Pen => 0,
            Tool::Marker => 1,
            Tool::Line => 2,
            Tool::Arrow => 3,
            Tool::Polyline => 4,
            Tool::Rect => 5,
            Tool::Ellipse => 6,
            Tool::Mosaic => 7,
            Tool::Text => 8,
            Tool::Eraser => 9,
        }
    }

    /// 工具条顺序号对应的工具;越界是 `None`。
    pub fn from_index(index: usize) -> Option<Tool> {
        Some(match index {
            0 => Tool::Pen,
            1 => Tool::Marker,
            2 => Tool::Line,
            3 => Tool::Arrow,
            4 => Tool::Polyline,
            5 => Tool::Rect,
            6 => Tool::Ellipse,
            7 => Tool::Mosaic,
            8 => Tool::Text,
            9 => Tool::Eraser,
            _ => return None,
        })
    }

    /// 数字键对应的工具:1–9 是前九个,0 是第十个(橡皮擦)。
    pub fn from_digit(digit: u32) -> Option<Tool> {
        Some(match digit {
            1 => Tool::Pen,
            2 => Tool::Marker,
            3 => Tool::Line,
            4 => Tool::Arrow,
            5 => Tool::Polyline,
            6 => Tool::Rect,
            7 => Tool::Ellipse,
            8 => Tool::Mosaic,
            9 => Tool::Text,
            0 => Tool::Eraser,
            _ => return None,
        })
    }

    /// 粗细梯子对这个工具有没有意义(文字调字号、马赛克调块度,都不用粗细)。
    pub fn uses_width(self) -> bool {
        !matches!(self, Tool::Text | Tool::Mosaic)
    }
}

/// 调色板的预设色(非预乘 `0xAARRGGBB`);`C` 键按这个顺序轮换。
pub const COLORS: [u32; 6] = [
    0xFFE5_3935,
    0xFFFD_D835,
    0xFF1E_88E5,
    0xFF43_A047,
    0xFFFF_FFFF,
    0xFF00_0000,
];

/// 粗细的档位:`[` `]` 与滚轮在这架梯子上走,而不是逐像素加减(64 档逐步走太远)。
pub const WIDTHS: [usize; 12] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64];
/// 马赛克块大小的档位,范围与旧面板一致(2–128)。
pub const BLOCKS: [usize; 11] = [2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128];
/// 字号的档位。
pub const SIZES: [u32; 9] = [12, 16, 20, 24, 32, 40, 48, 64, 96];

/// 记号笔墨的 alpha:半透明,底下的字与图隐隐透出来才叫高亮。
pub const MARKER_ALPHA: u32 = 0x78;

/// 指针走出多少个屏幕像素才算开始画:轻轻点一下不该落下一笔。
/// 屏幕距离由宿主量好,这里只拿阈值做比较。
pub const CLICK_SLOP: f64 = 3.0;

/// 操作表的深度上限。每步只是些矢量参数(文字蒙版与马赛克补丁大一点),内存很小,
/// 但不能没顶——按住滚轮狂画一小时也不许把会话吃爆。
const MAX_OPS: usize = 256;

/// 一笔定稿的墨水(矢量参数;橡皮擦不是墨水,它在墨水层上打洞)。
#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    /// 画笔、记号笔与折线共用点串形式(记号笔的区别只在颜色带 alpha)。
    Stroke {
        points: Vec<(f64, f64)>,
        width: usize,
        color: u32,
    },
    Line {
        from: (f64, f64),
        to: (f64, f64),
        width: usize,
        color: u32,
    },
    Arrow {
        from: (f64, f64),
        to: (f64, f64),
        width: usize,
        color: u32,
    },
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
    },
    Ellipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
    },
    /// 文字:蒙版已经按最终图像像素栅格化好(宿主出),`text`/`size`/`anchor` 留下
    /// 矢量真相,移动重排与日后重编辑都靠它们;`spread`/`radius` 是描边用的膨胀蒙版。
    Text {
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        coverage: Vec<u8>,
        spread: Vec<u8>,
        radius: usize,
        color: u32,
        outline: bool,
        text: String,
        size: u32,
        anchor: (f64, f64),
    },
}

impl Ink {
    /// 换成 raster 的一笔(文字是蒙版,其余是形状);马赛克与擦除不走这里。
    pub fn as_annotation(&self) -> Annotation {
        match self {
            Ink::Stroke {
                points,
                width,
                color,
            } => Annotation::Pen {
                points: points.clone(),
                width: *width,
                color: *color,
            },
            Ink::Line {
                from,
                to,
                width,
                color,
            } => Annotation::Line {
                from: *from,
                to: *to,
                width: *width,
                color: *color,
            },
            Ink::Arrow {
                from,
                to,
                width,
                color,
            } => Annotation::Arrow {
                from: *from,
                to: *to,
                width: *width,
                color: *color,
            },
            Ink::Rect {
                x,
                y,
                w,
                h,
                width,
                color,
            } => Annotation::Rectangle {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                width: *width,
                color: *color,
            },
            Ink::Ellipse {
                x,
                y,
                w,
                h,
                width,
                color,
            } => Annotation::Ellipse {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
                width: *width,
                color: *color,
            },
            Ink::Text {
                x,
                y,
                w,
                h,
                coverage,
                spread,
                radius,
                color,
                outline,
                ..
            } => {
                let edge = outline.then(|| (pikna_raster::auto_outline(*color), (*radius).max(1)));
                // 描边蒙版与正文蒙版分两次画,和旧面板同一套路(先描边后正文):
                // raster 的 Mask 描边是自己按覆盖率膨胀算的,这里把膨胀好的那份换上
                let _ = spread;
                Annotation::Mask {
                    x: *x,
                    y: *y,
                    w: *w,
                    h: *h,
                    coverage: coverage.clone(),
                    color: *color,
                    outline: edge,
                }
            }
        }
    }

    /// 外接矩形(图像坐标,含线宽膨胀一点), scratch 渲染与命中测试用。
    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        match self {
            Ink::Stroke { points, width, .. } => {
                let mut x0 = f64::MAX;
                let mut y0 = f64::MAX;
                let mut x1 = f64::MIN;
                let mut y1 = f64::MIN;
                for p in points {
                    x0 = x0.min(p.0);
                    y0 = y0.min(p.1);
                    x1 = x1.max(p.0);
                    y1 = y1.max(p.1);
                }
                let pad = *width as f64 / 2.0 + 1.0;
                (x0 - pad, y0 - pad, x1 + pad - x0 + pad, y1 + pad - y0 + pad)
            }
            Ink::Line {
                from, to, width, ..
            }
            | Ink::Arrow {
                from, to, width, ..
            } => {
                let pad = *width as f64 / 2.0 + 2.0;
                let x0 = from.0.min(to.0) - pad;
                let y0 = from.1.min(to.1) - pad;
                (
                    x0,
                    y0,
                    (from.0 - to.0).abs() + pad * 2.0,
                    (from.1 - to.1).abs() + pad * 2.0,
                )
            }
            Ink::Rect {
                x, y, w, h, width, ..
            }
            | Ink::Ellipse {
                x, y, w, h, width, ..
            } => {
                let pad = *width as f64 / 2.0 + 1.0;
                (x - pad, y - pad, w + pad * 2.0, h + pad * 2.0)
            }
            Ink::Text {
                x, y, w, h, radius, ..
            } => {
                let pad = *radius as f64 + 1.0;
                (
                    *x as f64 - pad,
                    *y as f64 - pad,
                    *w as f64 + pad * 2.0,
                    *h as f64 + pad * 2.0,
                )
            }
        }
    }

    /// 平移 `dx`、`dy`(移动活动图案)。
    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Ink::Stroke { points, .. } => {
                for p in points.iter_mut() {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            Ink::Line { from, to, .. } | Ink::Arrow { from, to, .. } => {
                from.0 += dx;
                from.1 += dy;
                to.0 += dx;
                to.1 += dy;
            }
            Ink::Rect { x, y, .. } | Ink::Ellipse { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Ink::Text { x, y, anchor, .. } => {
                *x += dx.round() as i32;
                *y += dy.round() as i32;
                anchor.0 += dx;
                anchor.1 += dy;
            }
        }
    }
}

/// 一步定稿的操作,按时间顺序进操作表。
#[derive(Clone, Debug)]
pub enum Op {
    /// 一笔墨水落进覆盖层。
    Ink(Ink),
    /// 橡皮擦在墨水层上擦过的一条路径。
    Erase {
        points: Vec<(f64, f64)>,
        width: usize,
    },
    /// 一块马赛克:`patch` 是区域内容打码后的位图,从原图(不含更早的补丁)算出来。
    /// 显示时按 `(x, y)` 盖在底图上;补丁随身带着,撤销/重做都不必重算。
    Mosaic { x: usize, y: usize, patch: Bitmap },
}

/// 文字蒙版的栅格化由宿主实现(字体栈在界面层,本模块不碰)。
/// 返回 `(覆盖率, 宽, 高, 相对落点的 x/y 偏移)`;栅格化不出来(空串、缺字体)是 `None`。
pub trait TextRaster {
    fn rasterize(&mut self, text: &str, size: u32) -> Option<(Vec<u8>, usize, usize, i32, i32)>;
}

/// 活动图案:画完还没定稿的一笔,保持矢量,可以移位、调形、改参数。
/// 只有直线、箭头、矩形、椭圆与文字有活动态;画笔/记号笔/折线/马赛克/擦除松手即定稿。
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Shape {
        ink: Ink,
        /// 初画按下的锚点:矩形/椭圆的橡皮筋从这里长(会随拖动翻边,锚点不能丢)。
        anchor: (f64, f64),
        /// 还在按下拖着(初画);松手后为 `false`,进入可微调的活动态。
        drawing: bool,
    },
    Text {
        ink: Ink,
        session: TextSession,
    },
}

/// 标注会话:一张图的一次标注编辑过程。`dims` 是图像像素尺寸。
pub struct Session {
    dims: (usize, usize),
    /// 墨水覆盖层:始终等于操作表里墨水类操作(墨水+擦除)按序渲染的结果。
    ink: Bitmap,
    ops: Vec<Op>,
    redo: Vec<Op>,
    pending: Option<Pending>,
    /// 正在输入的一串(画笔/记号笔/擦除):live 在墨水层上边画边长,松手落成一步操作。
    stroke: Option<StrokeInput>,
    /// 折线点按 accumulating 的点串;右键/回车/双击收尾落成一笔。
    poly: Option<Vec<(f64, f64)>>,
    /// 折线工具按下的点(还没分清点还是拖)。
    poly_press: Option<(f64, f64)>,
    /// 马赛克橡皮筋(锚点, 当前点)。
    mosaic_wire: Option<((f64, f64), (f64, f64))>,
    /// 输入手势状态(见 gesture.rs)。
    gesture: gesture::Gesture,
    tool: Tool,
    color: usize,
    custom: u32,
    use_custom: bool,
    width: usize,
    size: usize,
    block: usize,
}

/// 正在输入的一笔(画笔/记号笔/擦除):点串与参数,松手才进操作表。
struct StrokeInput {
    points: Vec<(f64, f64)>,
    /// 擦除则为 true:路径在墨水层上打洞而不是落墨。
    erasing: bool,
    width: usize,
    color: u32,
    live: bool,
}

impl Session {
    pub fn new(dims: (usize, usize)) -> Self {
        Self {
            dims,
            ink: Bitmap::transparent(dims.0, dims.1),
            ops: Vec::new(),
            redo: Vec::new(),
            pending: None,
            stroke: None,
            poly: None,
            poly_press: None,
            mosaic_wire: None,
            gesture: gesture::Gesture::None,
            tool: Tool::Pen,
            color: 0,
            custom: 0xFFFF_8800,
            use_custom: false,
            width: 3,
            size: 3,
            block: 4,
        }
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// 选工具。进行中的输入(笔画、折线)收掉;活动图案留着——它还显示在图上。
    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.cancel_stroke();
    }

    /// 当前颜色:自定义开着用自定义,否则调色板那一格。
    pub fn color(&self) -> u32 {
        if self.use_custom {
            self.custom
        } else {
            COLORS[self.color % COLORS.len()]
        }
    }

    /// 调色板第几格(工具条高亮用);自定义开着是 `None`。
    pub fn palette_index(&self) -> Option<usize> {
        (!self.use_custom).then_some(self.color % COLORS.len())
    }

    /// 轮换到下一个预设色。
    pub fn cycle_color(&mut self) {
        self.use_custom = false;
        self.color = (self.color + 1) % COLORS.len();
        self.recolor_pending();
    }

    /// 选调色板的一格(工具条色板点击)。
    pub fn pick_color(&mut self, index: usize) {
        self.use_custom = false;
        self.color = index % COLORS.len();
        self.recolor_pending();
    }

    /// 图像尺寸(只有测试核对)。
    #[cfg(test)]
    pub fn dims(&self) -> (usize, usize) {
        self.dims
    }

    /// 当前的自定义色(只有测试核对)。
    #[cfg(test)]
    pub fn custom_color(&self) -> u32 {
        self.custom
    }

    /// 自定义色(工具条的十六进制输入框,只收合法值)。
    pub fn set_custom_color(&mut self, color: u32) {
        self.custom = color;
        self.use_custom = true;
        self.recolor_pending();
    }

    /// 当前工具的生效宽度(图像像素)。记号笔在梯子读数基础上放宽——高亮要的就是粗。
    pub fn width(&self) -> usize {
        let base = WIDTHS[self.width % WIDTHS.len()];
        if self.tool == Tool::Marker {
            (base * 3 / 2).max(base + 2)
        } else {
            base
        }
    }

    pub fn font_size(&self) -> u32 {
        SIZES[self.size % SIZES.len()]
    }

    pub fn mosaic_block(&self) -> usize {
        BLOCKS[self.block % BLOCKS.len()]
    }

    /// 梯子的档位(工具条画档位指示用):`(当前档, 总档数)`。
    pub fn width_rungs(&self) -> (usize, usize) {
        (self.width, WIDTHS.len())
    }

    pub fn size_rungs(&self) -> (usize, usize) {
        (self.size, SIZES.len())
    }

    pub fn block_rungs(&self) -> (usize, usize) {
        (self.block, BLOCKS.len())
    }

    /// `[` `]` 与滚轮走梯子:马赛克调块度、文字调字号、其余调粗细。活动图案跟着新参数走。
    pub fn param_step(&mut self, step: i32) {
        match self.tool {
            Tool::Mosaic => ladder(&mut self.block, BLOCKS.len(), step),
            Tool::Text => ladder(&mut self.size, SIZES.len(), step),
            _ => ladder(&mut self.width, WIDTHS.len(), step),
        }
        self.reparam_pending();
    }

    /// 直接定粗细档位(面板的数字框回写):越界压到两头,活动图案跟着走。
    pub fn set_width_rung(&mut self, rung: usize) {
        self.width = rung.min(WIDTHS.len() - 1);
        self.reparam_pending();
    }

    /// 直接定字号档位。
    pub fn set_size_rung(&mut self, rung: usize) {
        self.size = rung.min(SIZES.len() - 1);
        self.reparam_pending();
    }

    /// 直接定马赛克块度档位。
    pub fn set_block_rung(&mut self, rung: usize) {
        self.block = rung.min(BLOCKS.len() - 1);
        self.reparam_pending();
    }

    /// Tab 在直线与箭头之间互切(Snipaste 的习惯);当前不是这两个之一时不动。
    /// 返回有没有切换。
    pub fn toggle_line_arrow(&mut self) -> bool {
        let to = match self.tool {
            Tool::Line => Tool::Arrow,
            Tool::Arrow => Tool::Line,
            _ => return false,
        };
        self.set_tool(to);
        true
    }

    /// 像素宽度最接近的粗细档位(面板数字框输入换档用)。
    pub fn nearest_width_rung(px: usize) -> usize {
        nearest_rung(&WIDTHS, px)
    }

    /// 像素字号最接近的字号档位。
    pub fn nearest_size_rung(px: u32) -> usize {
        SIZES
            .iter()
            .enumerate()
            .min_by_key(|(_, &v)| (v as i64 - px as i64).abs())
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    /// 像素块度最接近的块度档位。
    pub fn nearest_block_rung(px: usize) -> usize {
        nearest_rung(&BLOCKS, px)
    }

    /// 铺平成可以进编辑链的东西:马赛克补丁(连同烤好的像素)与裁掉空白边的墨水层。
    /// 一笔也没画过是 `None`。这是消耗式的:铺平之后会话清空——它只在关闭面板进历史
    /// 那一刻发生,关闭路径走重了也不该把同一份内容进两次链(实测踩过:出编辑视图
    /// 撤销一步退不净)。
    pub fn flatten(&mut self) -> Option<Flattened> {
        // 定稿一切进行中的东西：活动图案、连了一半的折线、录到一半的文字。
        // 它们都画在画面上——看得见的东西关闭时丢掉是丢用户的工作。
        self.end_stroke();
        self.finalize();
        if self.is_empty() {
            return None;
        }
        let patches = self
            .ops
            .iter()
            .filter_map(|op| match op {
                Op::Mosaic { x, y, patch } => Some((*x, *y, patch.clone())),
                _ => None,
            })
            .collect();
        // 墨水层裁到非透明的外接框:进编辑链的位图不白占整图的内存
        let (w, h) = (self.ink.w, self.ink.h);
        let mut x0 = w;
        let mut y0 = h;
        let mut x1 = 0usize;
        let mut y1 = 0usize;
        for y in 0..h {
            for x in 0..w {
                if self.ink.px[y * w + x] >> 24 != 0 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        let ink = if x1 > x0 && y1 > y0 {
            let (cw, ch) = (x1 - x0, y1 - y0);
            let mut px = vec![0u32; cw * ch];
            for y in 0..ch {
                let src = (y0 + y) * w + x0;
                px[y * cw..y * cw + cw].copy_from_slice(&self.ink.px[src..src + cw]);
            }
            Some((
                x0 as i32,
                y0 as i32,
                Bitmap {
                    w: cw,
                    h: ch,
                    px,
                    opaque: false,
                },
            ))
        } else {
            None
        };
        // 消耗:操作表、墨水层与活动态全部归零,会话回到刚打开的样子
        self.ops.clear();
        self.redo.clear();
        self.pending = None;
        self.ink = Bitmap::transparent(self.ink.w, self.ink.h);
        Some(Flattened { patches, ink })
    }

    /// 正在录入的文字光标大致在哪(图像坐标):输入法候选框贴着它放。
    /// 没法量宽度,行内横向按字符数估,纵向按行数乘字号——够候选框不挡字。
    pub fn text_caret_hint(&self) -> Option<(f64, f64)> {
        let Pending::Text { session, .. } = self.pending.as_ref()? else {
            return None;
        };
        let (line, col) = session.caret_line_col();
        let size = f64::from(self.font_size());
        let x = session.anchor.0 + col as f64 * size * 0.6;
        let y = session.anchor.1 + line as f64 * size * 1.25;
        Some((x, y))
    }

    /// 当前工具的颜色与宽度;颜色含记号笔的 alpha 调整。
    fn params(&self) -> (u32, usize) {
        let mut color = self.color();
        if self.tool == Tool::Marker {
            color = (MARKER_ALPHA << 24) | (color & 0x00FF_FFFF);
        }
        (color, self.width())
    }

    /// 撤销/重做按钮该不该灰。
    pub fn can_undo(&self) -> bool {
        self.pending.is_some() || !self.ops.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 一笔也没画过(关闭时不产生任何编辑)。
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
            && self.pending.is_none()
            && self.stroke.is_none()
            && self.poly.is_none()
    }

    /// 墨水覆盖层(宿主显示合成用):始终等于操作表的渲染,直接读。
    pub fn ink_layer(&self) -> &Bitmap {
        &self.ink
    }

    /// 马赛克补丁,按操作顺序:`(x, y, 位图)`。宿主叠在底图上。
    pub fn patches(&self) -> impl Iterator<Item = (usize, usize, &Bitmap)> {
        self.ops.iter().filter_map(|op| match op {
            Op::Mosaic { x, y, patch } => Some((*x, *y, patch)),
            _ => None,
        })
    }

    /// 撤销一步:活动图案先撤(它还没进操作表),然后才退操作表。
    /// 退了墨水类操作要重铺覆盖层;马赛克补丁随操作进出,不用重铺。
    pub fn undo(&mut self) -> bool {
        self.cancel_stroke();
        if self.pending.take().is_some() {
            return true;
        }
        let Some(op) = self.ops.pop() else {
            return false;
        };
        let inky = matches!(op, Op::Ink(_) | Op::Erase { .. });
        self.redo.push(op);
        if inky {
            self.rebuild_ink();
        }
        true
    }

    /// 重做一步:撤销的反方向。墨水类增量画回去,不用重铺。
    pub fn redo(&mut self) -> bool {
        let Some(op) = self.redo.pop() else {
            return false;
        };
        if matches!(op, Op::Ink(_) | Op::Erase { .. }) {
            Self::apply_ink_op(&mut self.ink, &op);
        }
        self.ops.push(op);
        true
    }

    /// 定稿活动图案:进操作表(墨水类增量画进覆盖层)。画笔式工具开始新一笔之前、
    /// 右键、关闭会话都走这里。没有活动图案时什么也不做。
    pub fn finalize(&mut self) {
        self.end_poly();
        let Some(pending) = self.pending.take() else {
            return;
        };
        let ink = match pending {
            Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
        };
        self.push_op(Op::Ink(ink));
    }

    /// 操作进表(增量画进墨水层,重做栈作废);超出深度丢最老的——最老的是墨水类才需要重铺。
    fn push_op(&mut self, op: Op) {
        self.redo.clear();
        if matches!(op, Op::Ink(_) | Op::Erase { .. }) {
            Self::apply_ink_op(&mut self.ink, &op);
        }
        self.ops.push(op);
        if self.ops.len() > MAX_OPS {
            let front = self.ops.remove(0);
            if matches!(front, Op::Ink(_) | Op::Erase { .. }) {
                self.rebuild_ink();
            }
        }
    }

    /// 把一步墨水类操作增量画进覆盖层(推入与重做共用)。
    fn apply_ink_op(ink: &mut Bitmap, op: &Op) {
        match op {
            Op::Ink(obj) => ink.draw_annotation(&obj.as_annotation()),
            Op::Erase { points, width } => {
                for pair in points.windows(2) {
                    pikna_raster::erase_line(ink, pair[0], pair[1], *width);
                }
                if points.len() == 1 {
                    pikna_raster::erase_line(ink, points[0], points[0], *width);
                }
            }
            Op::Mosaic { .. } => {}
        }
    }

    /// 按操作表从头重铺墨水层(撤销掉墨水类操作、挤出最老操作、取消进行中的笔画之后)。
    fn rebuild_ink(&mut self) {
        self.ink = Bitmap::transparent(self.dims.0, self.dims.1);
        for op in &self.ops {
            Self::apply_ink_op(&mut self.ink, op);
        }
    }

    /// 收掉正在输入的一笔/一段折线:进行中的输入从来不是操作,操作表里没有它。
    /// 只有擦除会在输入途中弄脏墨水层(洞已经打上去了),取消时要按操作表重铺;
    /// 画笔/记号笔的预览在 scratch,墨水层从来没碰过,不用重铺。
    fn cancel_stroke(&mut self) {
        let dirty = self.stroke.as_ref().is_some_and(|s| s.erasing);
        self.stroke = None;
        self.poly = None;
        if dirty {
            self.rebuild_ink();
        }
    }
}

/// 梯子档位走 `step` 格,到头停住。
fn ladder(index: &mut usize, len: usize, step: i32) {
    *index = (*index as i32 + step).clamp(0, len as i32 - 1) as usize;
}

/// 梯子里最接近 `px` 的一档。
fn nearest_rung(ladder: &[usize], px: usize) -> usize {
    ladder
        .iter()
        .enumerate()
        .min_by_key(|(_, &v)| v.abs_diff(px))
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// 铺平出来的标注成果:马赛克补丁与墨水覆盖层(裁到非空白的外接框)。
#[derive(Clone, Debug, PartialEq)]
pub struct Flattened {
    /// 马赛克补丁:`(x, y, 补丁位图)`,按打的顺序。
    pub patches: Vec<(usize, usize, Bitmap)>,
    /// 墨水覆盖层:`(原点 x, y, 位图)`;一笔墨水也没有是 `None`(只打了码)。
    pub ink: Option<(i32, i32, Bitmap)>,
}
