//! 贴图标注的纯逻辑：工具与参数、一笔的构造、本地撤销栈。窗口里的接线（鼠标、预览、按键）
//! 在 `host.rs`，这里的一切都不碰窗口，可以脱离图形界面测试。
//!
//! 坐标约定与 raster 一致：图像像素坐标，整数落在像素中心。屏幕坐标与图像坐标的换算
//! 在 host 做（贴图永远把图画在 `(0, 0)` 起、只有一倍率，换算就是乘除倍率）。

use std::collections::VecDeque;

use pikna_raster::{mosaic_region, rect_between, Annotation, Bitmap};

/// 标注的工具。数字键 1–6 按这个顺序选。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Mosaic,
    /// 文字：点击落点即开写，与拖画类工具完全不同（没有“一笔”的概念）。
    Text,
}

impl Tool {
    /// 数字键（1–6）对应的工具；其他数字没有。
    pub fn from_digit(digit: u32) -> Option<Tool> {
        match digit {
            1 => Some(Tool::Pen),
            2 => Some(Tool::Line),
            3 => Some(Tool::Arrow),
            4 => Some(Tool::Rectangle),
            5 => Some(Tool::Ellipse),
            6 => Some(Tool::Mosaic),
            // 文字排 7：与标注面板的数字语言一致（面板里 1–6 就是这六个，文字是面板独有排 7）
            7 => Some(Tool::Text),
            _ => None,
        }
    }
}

/// 与标注面板同套的六个颜色；`C` 键按这个顺序轮换。
pub const COLORS: [u32; 6] = [
    0xFFE5_3935,
    0xFFFD_D835,
    0xFF1E_88E5,
    0xFF43_A047,
    0xFFFF_FFFF,
    0xFF00_0000,
];

/// 粗细的档位：`[` `]` 在这架梯子上走，而不是逐像素加减（64 档逐步走太远）。
pub const WIDTHS: [usize; 12] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64];

/// 默认粗细在梯子上的序号（4 像素，与标注面板的默认一致）。
const DEFAULT_WIDTH: usize = 3;

/// 马赛克块大小的档位：工具是马赛克时 `[` `]` 在这架梯子上走（粗细对马赛克没有意义，
/// 与标注面板藏起「粗细」一行同一个道理）。范围与标注面板一致（2–128）。
pub const BLOCKS: [usize; 11] = [2, 4, 6, 8, 12, 16, 24, 32, 48, 64, 128];

/// 默认马赛克块在梯子上的序号（12 像素，与标注面板的默认一致）。
const DEFAULT_BLOCK: usize = 4;

/// 字号的档位：工具是文字时 `[` `]` 在这架梯子上走（粗细对文字没有意义，与马赛克同理）。
pub const SIZES: [u32; 9] = [12, 16, 20, 24, 32, 40, 48, 64, 96];

/// 默认字号在梯子上的序号（24 像素，截图贴出来加几个字最常见的尺度）。
const DEFAULT_SIZE: usize = 3;

/// 走出多少个屏幕像素才算开始画：轻轻点一下不该落下一笔——与主窗口标注面板的
/// `CLICK_SLOP` 同值（#67 D2，两处行为对齐）。屏幕像素由 host 量好传进来，
/// 这里不碰坐标换算。
const CLICK_SLOP: f64 = 3.0;

/// 正在画的一笔（图像坐标）。
#[derive(Clone, Debug, PartialEq)]
pub enum Stroke {
    /// 画笔：拖过的点串。
    Pen { points: Vec<(f64, f64)> },
    /// 其余工具：按下的锚点与现在拖到的点。
    Shape { anchor: (f64, f64), now: (f64, f64) },
}

/// 一张贴图的标注状态：在不在标注模式由 host 管，这里只管工具参数与正在画的一笔。
pub struct Marking {
    pub tool: Tool,
    color: usize,
    width: usize,
    block: usize,
    size: usize,
    stroke: Option<Stroke>,
    /// 这一笔已走出容差、算是真正在画：跨过之前延伸不记点、松手不落笔（点一下什么也不画）。
    live: bool,
}

impl Marking {
    pub fn new() -> Self {
        Self {
            tool: Tool::Pen,
            color: 0,
            width: DEFAULT_WIDTH,
            block: DEFAULT_BLOCK,
            size: DEFAULT_SIZE,
            stroke: None,
            live: false,
        }
    }

    pub fn color(&self) -> u32 {
        COLORS[self.color]
    }

    /// 轮换到下一个颜色（到底回到开头）。
    pub fn cycle_color(&mut self) {
        self.color = (self.color + 1) % COLORS.len();
    }

    pub fn width(&self) -> usize {
        WIDTHS[self.width]
    }

    /// 粗细在梯子上走 `step` 格（正加负减），到头停住。
    pub fn width_step(&mut self, step: i32) {
        let len = WIDTHS.len() as i32;
        self.width = (self.width as i32 + step).clamp(0, len - 1) as usize;
    }

    pub fn block(&self) -> usize {
        BLOCKS[self.block]
    }

    /// 马赛克块在梯子上走 `step` 格。
    pub fn block_step(&mut self, step: i32) {
        let len = BLOCKS.len() as i32;
        self.block = (self.block as i32 + step).clamp(0, len - 1) as usize;
    }

    /// 字号。
    pub fn size(&self) -> u32 {
        SIZES[self.size]
    }

    /// 字号在梯子上走 `step` 格。
    pub fn size_step(&mut self, step: i32) {
        let len = SIZES.len() as i32;
        self.size = (self.size as i32 + step).clamp(0, len - 1) as usize;
    }

    /// `[` `]` 走的梯子按工具选：马赛克没有粗细一说（主窗口面板在马赛克时也藏着「粗细」），
    /// 这对键给它调块大小；文字调字号；其余工具调粗细。
    pub fn param_step(&mut self, step: i32) {
        match self.tool {
            Tool::Mosaic => self.block_step(step),
            Tool::Text => self.size_step(step),
            _ => self.width_step(step),
        }
    }

    /// 正在画的一笔（预览用）；没在下笔是 `None`。
    pub fn stroke(&self) -> Option<&Stroke> {
        self.stroke.as_ref()
    }

    /// 在图像坐标 `at` 落笔。工具换了、颜色粗细改了都不影响已经落下的这一笔的参数——
    /// 参数在松手落成标注时才读，所以一笔画到一半换工具，画出来的按新工具算；
    /// 这与主窗口标注面板的行为一致（参数同样取自松手那一刻）。
    pub fn begin(&mut self, at: (f64, f64)) {
        self.live = false;
        self.stroke = Some(match self.tool {
            Tool::Pen => Stroke::Pen { points: vec![at] },
            _ => Stroke::Shape {
                anchor: at,
                now: at,
            },
        });
    }

    /// 拖到 `at`（图像坐标）；`screen_moved` 是屏幕上离按下那一点的距离。
    /// 没走出容差的微动不记进笔画，与主窗口一致：跨过容差那一刻这笔才活过来。
    pub fn extend(&mut self, at: (f64, f64), screen_moved: f64) {
        if screen_moved > CLICK_SLOP {
            self.live = true;
        }
        if !self.live {
            return;
        }
        match &mut self.stroke {
            Some(Stroke::Pen { points }) => {
                // 与上一个点重合（或几乎重合）不记：quirk 都没有的点串画出来是一团
                if points.last().is_some_and(|last| *last != at) {
                    points.push(at);
                }
            }
            Some(Stroke::Shape { now, .. }) => *now = at,
            None => {}
        }
    }

    /// 这一笔活过来了（走出容差）：host 决定画不画预览用。
    pub fn live(&self) -> bool {
        self.live
    }

    /// 松手：按当前工具与参数把这笔换成标注；轻轻点了一下（没走出容差）、或没什么可画的
    /// （选区完全在图外等）是 `None`。不管有没有产出，这笔都结束。
    pub fn finish(&mut self, img: (usize, usize)) -> Option<Annotation> {
        let stroke = self.stroke.take()?;
        let live = self.live;
        self.live = false;
        if !live {
            return None;
        }
        let width = self.width();
        let color = self.color();
        match (self.tool, stroke) {
            (Tool::Pen, Stroke::Pen { points }) => Some(Annotation::Pen {
                points,
                width,
                color,
            }),
            (Tool::Line, Stroke::Shape { anchor, now }) => Some(Annotation::Line {
                from: anchor,
                to: now,
                width,
                color,
            }),
            (Tool::Arrow, Stroke::Shape { anchor, now }) => Some(Annotation::Arrow {
                from: anchor,
                to: now,
                width,
                color,
            }),
            (Tool::Rectangle, Stroke::Shape { anchor, now }) => {
                let (x, y, w, h) = rect_between(anchor, now);
                Some(Annotation::Rectangle {
                    x,
                    y,
                    w,
                    h,
                    width,
                    color,
                })
            }
            (Tool::Ellipse, Stroke::Shape { anchor, now }) => {
                let (x, y, w, h) = rect_between(anchor, now);
                Some(Annotation::Ellipse {
                    x,
                    y,
                    w,
                    h,
                    width,
                    color,
                })
            }
            (Tool::Mosaic, Stroke::Shape { anchor, now }) => {
                mosaic_region(anchor, now, img).map(|(x, y, w, h)| Annotation::Mosaic {
                    x,
                    y,
                    w,
                    h,
                    block: self.block(),
                })
            }
            // 画到一半换了工具（笔画类型与工具对不上）：什么也画不出，丢掉
            _ => None,
        }
    }

    /// 丢掉正在画的一笔（退出标注模式时）。
    pub fn discard(&mut self) {
        self.stroke = None;
        self.live = false;
    }
}

/// 撤销栈的深度上限（步数）。
const UNDO_DEPTH: usize = 8;
/// 撤销栈占用的内存上限（字节）：贴图可以是 4K 截屏级别的大图，快照是整图克隆，不能没顶。
const UNDO_BYTES: usize = 128 * 1024 * 1024;

/// 一张贴图的本地撤销：每一次位图变更（标注、旋转、翻转）之前把当时的图整个压进来。
/// `Ctrl+Z` 退回上一张，`Ctrl+Y` 再走回来；新的变更清空重做的一边。
pub struct Undo {
    past: VecDeque<Bitmap>,
    future: Vec<Bitmap>,
    /// `past` 里全部快照的字节数（`future` 不动它：它的量天然被 `past` 的深度约束）。
    bytes: usize,
}

fn bytes_of(bitmap: &Bitmap) -> usize {
    bitmap.w * bitmap.h * 4
}

impl Undo {
    pub fn new() -> Self {
        Self {
            past: VecDeque::new(),
            future: Vec::new(),
            bytes: 0,
        }
    }

    /// 还能不能撤销/重做（host 决定要不要理会按键用）。
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// 变更之前压入当时的图 `before`。超过深度或字节上限时丢掉最旧的；
    /// 单张快照自己就超上限时也留住它（刚压的这张不能丢，否则这步变更撤销不了）。
    pub fn push(&mut self, before: Bitmap) {
        self.future.clear();
        self.bytes += bytes_of(&before);
        self.past.push_back(before);
        while self.past.len() > 1 && (self.past.len() > UNDO_DEPTH || self.bytes > UNDO_BYTES) {
            if let Some(old) = self.past.pop_front() {
                self.bytes -= bytes_of(&old);
            }
        }
    }

    /// 撤销一步：`now` 是现在的图（换进重做的一边），返回要换回去的图；没有可撤销的是 `None`。
    pub fn undo(&mut self, now: Bitmap) -> Option<Bitmap> {
        let before = self.past.pop_back()?;
        self.bytes -= bytes_of(&before);
        self.future.push(now);
        Some(before)
    }

    /// 重做一步：与撤销对称。
    pub fn redo(&mut self, now: Bitmap) -> Option<Bitmap> {
        let after = self.future.pop()?;
        self.bytes += bytes_of(&now);
        self.past.push_back(now);
        Some(after)
    }
}

/// 一次文字录入的编辑态：写在哪（图像坐标）、写了什么、光标在哪、输入法没定稿的那一段。
/// 纯逻辑，不碰窗口与字体：录入会话由 host 在文字工具下点击时开，回车落成 `Annotation::Mask`。
///
/// POC 的简化（评估报告里如实写）：没有选区（只有光标），光标移动只有左右与 Home/End，
/// 没有多行（回车就是落成，换行的问题在报告里单说）。
#[derive(Clone, Debug, PartialEq)]
pub struct TextSession {
    /// 落点（图像坐标）：蒙版的左上角。
    pub anchor: (f64, f64),
    /// 已定稿的文字（按字符，不是字节——中文一格一个）。
    text: Vec<char>,
    /// 光标在第几个字符前面。
    caret: usize,
    /// 输入法正在编辑、还没定稿的一段：显示在光标处，不属正文。
    preedit: String,
}

impl TextSession {
    pub fn new(anchor: (f64, f64)) -> Self {
        Self {
            anchor,
            text: Vec::new(),
            caret: 0,
            preedit: String::new(),
        }
    }

    /// 定稿的正文。
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// 显示出来的全部：光标前正文 + 输入法的未定稿 + 光标后正文。
    pub fn shown(&self) -> String {
        let before: String = self.text[..self.caret].iter().collect();
        let after: String = self.text[self.caret..].iter().collect();
        format!("{before}{}{after}", self.preedit)
    }

    /// 光标前有多少个字符（画光标线量位置用，含未定稿的——光标显示在未定稿之后）。
    pub fn caret_before(&self) -> String {
        let before: String = self.text[..self.caret].iter().collect();
        format!("{before}{}", self.preedit)
    }

    /// 塞进定稿的文字（输入法 commit，或直接打出来的字符）。
    pub fn insert(&mut self, s: &str) {
        let add: Vec<char> = s.chars().collect();
        let n = add.len();
        self.text.splice(self.caret..self.caret, add);
        self.caret += n;
    }

    /// 退格：光标前有字就删一个；输入法拿着键盘时这个键根本到不了这里（被它吃了删未定稿）。
    pub fn backspace(&mut self) {
        if self.caret > 0 {
            self.caret -= 1;
            self.text.remove(self.caret);
        }
    }

    /// 前向删除：光标后有字就删一个，光标不动。
    pub fn delete(&mut self) {
        if self.caret < self.text.len() {
            self.text.remove(self.caret);
        }
    }

    /// 光标左右走一格。
    pub fn move_caret(&mut self, step: i32) {
        self.caret = (self.caret as i32 + step).clamp(0, self.text.len() as i32) as usize;
    }

    /// 光标到开头/结尾。
    pub fn caret_to_end(&mut self, end: bool) {
        self.caret = if end { self.text.len() } else { 0 };
    }

    /// 输入法的未定稿变了（空串是组合取消/结束）。
    pub fn set_preedit(&mut self, s: &str) {
        self.preedit = s.to_string();
    }

    /// 是不是一个字也没写（空串落成什么也不是，与“点一下不落笔”同理）。
    pub fn empty(&self) -> bool {
        self.text.is_empty()
    }
}

#[cfg(test)]
mod tests;
