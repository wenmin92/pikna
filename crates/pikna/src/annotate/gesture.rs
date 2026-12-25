//! 输入状态机:按下/拖动/松手怎么路由成笔画、形状、调整与文字录入。
//!
//! 图像坐标,屏幕距离由宿主折算。文字蒙版的栅格化走 [`TextRaster`],
//! 需要它的方法一概把栅格化器当参数,宿主手上恒有一份,省掉脏标记与回调。

use pikna_raster::Bitmap;

use super::geometry;
pub use super::geometry::Hit;
use super::{Ink, Pending, Session, StrokeInput, TextRaster, TextSession, Tool, CLICK_SLOP};

/// 进行中的手势(内部状态)。
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Gesture {
    /// 没有在按着的交互。
    None,
    /// 初画形状(橡皮筋):pending 里的矢量随拖动长。
    Drawing,
    /// 画笔/记号笔/擦除的一串输入(增量作用于墨水层)。
    Stroking,
    /// 折线工具的按下:还没分清是点( accumulate 折线)还是拖(单直线)。
    MaybePoly,
    /// 拖动活动图案本体移位:`last` 是上一刻指针位置,移动按差量。
    Moving { last: (f64, f64) },
    /// 拖活动图案的手柄调形。
    Resizing { handle: usize },
    /// 初画马赛克(橡皮筋):与形状分开,因为松手就定稿、不进活动态。
    MosaicDrag,
}

impl Session {
    /// 按下左键。`at` 图像坐标,`tol` 命中容差(图像像素),`raster` 文字栅格化器。
    /// 返回 `true` 表示这一按被标注吃掉(几乎都是 true——标注开着画面就是画布的)。
    pub fn press(&mut self, at: (f64, f64), tol: f64, raster: &mut dyn TextRaster) -> bool {
        // 活动图案还在:先看这一按是不是冲它来的(手柄/本体),不是就收掉它再开新的
        if self.pending.is_some() {
            match self.hit_pending(at, tol) {
                Hit::Handle(i) => {
                    self.gesture = Gesture::Resizing { handle: i };
                    return true;
                }
                Hit::Body => {
                    // 点住本体是拖动移位;文字录入中也不中断录入
                    self.gesture = Gesture::Moving { last: at };
                    return true;
                }
                Hit::Miss => self.finalize(),
            }
        }
        // 文字录入中(活动文字)按在别处:finalize 已经把它收进操作表,下面开始新的一笔
        self.gesture = Gesture::None;
        match self.tool {
            Tool::Pen | Tool::Marker | Tool::Eraser => {
                let (color, width) = self.params();
                self.stroke = Some(StrokeInput {
                    points: vec![at],
                    erasing: self.tool == Tool::Eraser,
                    width,
                    color,
                    live: false,
                });
                self.gesture = Gesture::Stroking;
            }
            Tool::Line | Tool::Arrow | Tool::Rect | Tool::Ellipse => {
                let (color, width) = self.params();
                let ink = match self.tool {
                    Tool::Line => Ink::Line {
                        from: at,
                        to: at,
                        width,
                        color,
                    },
                    Tool::Arrow => Ink::Arrow {
                        from: at,
                        to: at,
                        width,
                        color,
                    },
                    Tool::Rect => Ink::Rect {
                        x: at.0,
                        y: at.1,
                        w: 0.0,
                        h: 0.0,
                        width,
                        color,
                    },
                    _ => Ink::Ellipse {
                        x: at.0,
                        y: at.1,
                        w: 0.0,
                        h: 0.0,
                        width,
                        color,
                    },
                };
                self.pending = Some(Pending::Shape {
                    ink,
                    anchor: at,
                    drawing: true,
                });
                self.gesture = Gesture::Drawing;
            }
            Tool::Polyline => {
                // 拖是单直线,点是折线顶点:先记下,拖动见分晓
                self.gesture = Gesture::MaybePoly;
                self.poly_press = Some(at);
            }
            Tool::Mosaic => {
                self.mosaic_wire = Some((at, at));
                self.gesture = Gesture::MosaicDrag;
            }
            Tool::Text => {
                // 点击落点开写:蒙版空着,第一个字进来才栅格化
                let session = TextSession::new(at);
                let ink = Ink::Text {
                    x: at.0.round() as i32,
                    y: at.1.round() as i32,
                    w: 0,
                    h: 0,
                    coverage: Vec::new(),
                    spread: Vec::new(),
                    radius: 1,
                    color: self.color(),
                    outline: true,
                    text: String::new(),
                    size: self.font_size(),
                    anchor: at,
                };
                let _ = raster;
                self.pending = Some(Pending::Text { ink, session });
                self.gesture = Gesture::None;
            }
        }
        true
    }

    /// 拖动到 `at`。`screen_moved` 是离按下点的屏幕像素距离(容差按屏幕算,缩放不敏感)。
    pub fn drag_to(&mut self, at: (f64, f64), screen_moved: f64) {
        match self.gesture {
            Gesture::None => {}
            Gesture::Drawing => {
                if let Some(Pending::Shape { ink, anchor, .. }) = &mut self.pending {
                    grow_shape(ink, at, *anchor);
                }
            }
            Gesture::Stroking => self.extend_stroke(at, screen_moved),
            Gesture::MaybePoly => {
                if screen_moved > CLICK_SLOP {
                    // 拖起来了:折线工具的这一下其实是画单直线(已 accumulate 的点串作废)
                    let from = self.poly_press.take().unwrap_or(at);
                    self.poly = None;
                    let (color, width) = self.params();
                    self.pending = Some(Pending::Shape {
                        ink: Ink::Line {
                            from,
                            to: at,
                            width,
                            color,
                        },
                        anchor: from,
                        drawing: true,
                    });
                    self.gesture = Gesture::Drawing;
                }
            }
            Gesture::Moving { last } => {
                let (dx, dy) = (at.0 - last.0, at.1 - last.1);
                if let Some(pending) = &mut self.pending {
                    let ink = match pending {
                        Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
                    };
                    ink.translate(dx, dy);
                }
                self.gesture = Gesture::Moving { last: at };
            }
            Gesture::Resizing { handle } => {
                if let Some(pending) = &mut self.pending {
                    let ink = match pending {
                        Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
                    };
                    geometry::resize(ink, handle, at);
                }
            }
            Gesture::MosaicDrag => {
                if let Some((anchor, _)) = self.mosaic_wire {
                    self.mosaic_wire = Some((anchor, at));
                }
            }
        }
    }

    /// 松开左键。`base` 是原图位图(马赛克补丁要拿它算);没有马赛克在进行时不用它,
    /// 宿主恒传当前帧即可。
    pub fn release(&mut self, base: &Bitmap) {
        match self.gesture {
            Gesture::None => {}
            Gesture::Drawing => {
                if let Some(Pending::Shape { drawing, .. }) = &mut self.pending {
                    *drawing = false;
                }
                // 画出来完全在图外的形状:留着也只是烦恼,直接丢(说明行由宿主交代)
                if self.pending_outside() {
                    self.pending = None;
                }
                self.gesture = Gesture::None;
            }
            Gesture::Stroking => self.end_stroke(),
            Gesture::MaybePoly => {
                // 没拖起来:这是一个折线顶点(第一个点起串,之后的点接上)
                if let Some(at) = self.poly_press.take() {
                    self.poly.get_or_insert_with(Vec::new).push(at);
                }
                self.gesture = Gesture::None;
            }
            Gesture::Moving { .. } | Gesture::Resizing { .. } => {
                self.gesture = Gesture::None;
            }
            Gesture::MosaicDrag => {
                self.gesture = Gesture::None;
                if let Some((anchor, now)) = self.mosaic_wire.take() {
                    self.apply_mosaic(anchor, now, base);
                }
            }
        }
    }

    /// 右键:结束当前图案/折线/录入(不定稿什么也没有)。等价于 Snipaste 的「手动结束当前图案」。
    pub fn right_click(&mut self) {
        self.cancel_stroke();
        self.end_poly();
        self.finalize();
    }

    /// 回车:折线收尾(文字录入中回车是换行,走 [`Session::text_key`] 不到这里)。
    pub fn enter(&mut self) {
        self.end_poly();
    }

    /// 折线收尾落成一笔(不足两个点什么也没有)。
    pub(crate) fn end_poly(&mut self) {
        let Some(points) = self.poly.take() else {
            return;
        };
        if points.len() >= 2 {
            let (color, width) = self.params();
            self.push_op(Op::Ink(Ink::Stroke {
                points,
                width,
                color,
            }));
        }
    }

    /// 文字录入会话(正在编辑的活动文字)。
    pub fn text_session(&self) -> Option<&TextSession> {
        match &self.pending {
            Some(Pending::Text { session, .. }) => Some(session),
            _ => None,
        }
    }

    /// 在文字录入中(键盘与输入法该进文字而不是快捷键)。
    pub fn text_editing(&self) -> bool {
        self.text_session().is_some()
    }

    /// 文字键:退格/删除/光标移动/回车换行。返回 `true` 表示吃掉了这个键。
    /// `key` 用字符串描述,宿主翻译好自己的键再进来,本模块不认键盘。
    pub fn text_key(&mut self, key: TextKey, raster: &mut dyn TextRaster) -> bool {
        let editing = self.text_editing();
        if !editing {
            return false;
        }
        let eaten = {
            let session = match &mut self.pending {
                Some(Pending::Text { session, .. }) => session,
                _ => return false,
            };
            match key {
                TextKey::Backspace => session.backspace(),
                TextKey::Delete => session.delete(),
                TextKey::Left => session.move_caret(-1),
                TextKey::Right => session.move_caret(1),
                TextKey::Up => session.move_line(-1),
                TextKey::Down => session.move_line(1),
                TextKey::Home => session.caret_to_end(false),
                TextKey::End => session.caret_to_end(true),
                TextKey::Enter => session.newline(),
            }
            true
        };
        if eaten {
            self.retext(raster);
        }
        eaten
    }

    /// 定稿文字进来(输入法 commit 或直接打字)。
    pub fn text_insert(&mut self, s: &str, raster: &mut dyn TextRaster) {
        let editing = self.text_editing();
        if !editing {
            return;
        }
        if let Some(Pending::Text { session, .. }) = &mut self.pending {
            session.insert(s);
        }
        self.retext(raster);
    }

    /// 输入法未定稿。调用方随后补 retext——未定稿也画在图上(在正确的光标位置)。
    pub fn text_preedit(&mut self, s: &str) {
        if let Some(Pending::Text { session, .. }) = &mut self.pending {
            session.set_preedit(s);
        }
    }

    /// Esc:文字录入中有内容的定稿留下(别丢用户敲的字)、空文字框撤掉;否则收掉
    /// 进行中的输入或活动图案;都没有就返回 `false`——宿主拿去关工具。
    pub fn escape(&mut self) -> bool {
        if self.text_editing() {
            // 有内容的文字定稿留下(别丢用户敲的字),空文字框撤掉
            let empty = self.text_session().is_some_and(|t| t.empty());
            if empty {
                self.pending = None;
            } else {
                self.finalize();
            }
            return true;
        }
        if self.stroke.is_some() || self.poly.is_some() {
            self.cancel_stroke();
            return true;
        }
        if self.pending.is_some() {
            self.pending = None;
            return true;
        }
        false
    }
}

/// 文字键的抽象:本模块不认键盘,宿主把自己的键翻译过来。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextKey {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
}

// ---- 内部机制:笔画、马赛克、参数传播、文字重栅格化、scratch 预览 ----

use super::{Op, SIZES, WIDTHS};

impl Session {
    /// 活动图案的命中(给 press 路由)。
    fn hit_pending(&self, at: (f64, f64), tol: f64) -> Hit {
        match &self.pending {
            Some(pending) => geometry::hit(pending, at, tol),
            None => Hit::Miss,
        }
    }

    /// 画笔/记号笔/擦除的延伸:跨过容差这笔才活;活的每一笔段增量作用进墨水层
    /// (落墨或打洞),松手时不用再画——操作进表只记账(见 end_stroke)。
    fn extend_stroke(&mut self, at: (f64, f64), screen_moved: f64) {
        if screen_moved > CLICK_SLOP {
            if let Some(stroke) = &mut self.stroke {
                stroke.live = true;
            }
        }
        let Some(stroke) = &mut self.stroke else {
            return;
        };
        if !stroke.live {
            return;
        }
        let Some(&last) = stroke.points.last() else {
            return;
        };
        if last == at {
            return;
        }
        stroke.points.push(at);
        let (erasing, width, _) = (stroke.erasing, stroke.width, stroke.color);
        if erasing {
            // 擦除的反馈要即刻(洞跟着刷子出现):增量打在墨水层上。
            // 画笔/记号笔不画进墨水层——它们的预览走 scratch(见 pending_scratch),
            // 松手才按覆盖率正确的画法一次落墨,接头不会越叠越深。
            pikna_raster::erase_line(&mut self.ink, last, at, width);
        }
    }

    /// 松手收尾一串输入:没活过来的(轻点)什么也没发生;活了的进操作表。
    /// 墨水层上已经增量画过,进表只记账——重放与撤销都按操作表,不依赖这份增量。
    pub(crate) fn end_stroke(&mut self) {
        let Some(stroke) = self.stroke.take() else {
            return;
        };
        if !stroke.live {
            return;
        }
        if stroke.erasing {
            // 洞已经增量打在墨水层上:进表只记账
            self.push_applied(Op::Erase {
                points: stroke.points,
                width: stroke.width,
            });
        } else {
            // 墨水笔画此刻才落墨:进表顺带画一次(覆盖率正确,接头不叠深)
            self.push_op(Op::Ink(Ink::Stroke {
                points: stroke.points,
                width: stroke.width,
                color: stroke.color,
            }));
        }
    }

    /// 已经增量画进墨水层的操作进表(与 push_op 只差一步增量画)。
    fn push_applied(&mut self, op: Op) {
        self.redo.clear();
        self.ops.push(op);
        if self.ops.len() > super::MAX_OPS {
            let front = self.ops.remove(0);
            if matches!(front, Op::Ink(_) | Op::Erase { .. }) {
                self.rebuild_ink();
            }
        }
    }

    /// 马赛克松手:区域换算成图像像素,补丁从原图算出来,进操作表。
    fn apply_mosaic(&mut self, anchor: (f64, f64), now: (f64, f64), base: &Bitmap) {
        let Some((x, y, w, h)) = pikna_raster::mosaic_region(anchor, now, self.dims) else {
            return;
        };
        let Some(part) = base.cropped(x, y, w, h) else {
            return;
        };
        let block = self.mosaic_block();
        let patch = part.filtered(
            pikna_raster::Fx::Pixelate {
                block: block.max(1) as u32,
            },
            1.0,
        );
        self.push_op(Op::Mosaic { x, y, patch });
    }

    /// 活动图案值不值得留:完全在图外、或细长得什么也画不出来(零长的线、零面积的形状),丢掉。
    fn pending_outside(&self) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        let ink = match pending {
            Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
        };
        let (x, y, w, h) = ink.bounds();
        let outside =
            x + w < 0.0 || y + h < 0.0 || x >= self.dims.0 as f64 || y >= self.dims.1 as f64;
        let degenerate = match ink {
            Ink::Line { from, to, .. } | Ink::Arrow { from, to, .. } => {
                (from.0 - to.0).hypot(from.1 - to.1) < 0.5
            }
            Ink::Rect { w, h, .. } | Ink::Ellipse { w, h, .. } => *w < 1.0 || *h < 1.0,
            _ => false,
        };
        outside || degenerate
    }

    /// 活动文字按录入内容重新栅格化(含输入法未定稿,它在正确的光标位置)。
    /// 字号、颜色、落点不动;蒙版为空(还没写字)时清零,预览什么都不画。
    pub(crate) fn retext(&mut self, raster: &mut dyn TextRaster) {
        let Some(Pending::Text { ink, session }) = &mut self.pending else {
            return;
        };
        let shown = session.shown();
        let (size, anchor) = match ink {
            Ink::Text { size, anchor, .. } => (*size, *anchor),
            _ => return,
        };
        let new = if shown.is_empty() {
            None
        } else {
            raster.rasterize(&shown, size)
        };
        if let Some(Pending::Text {
            ink:
                Ink::Text {
                    x,
                    y,
                    w,
                    h,
                    coverage,
                    spread,
                    radius,
                    ..
                },
            ..
        }) = &mut self.pending
        {
            match new {
                Some((cov, mw, mh, ox, oy)) => {
                    let r = pikna_raster::outline_radius(size);
                    *spread = pikna_raster::dilated(&cov, mw, mh, r);
                    *radius = r;
                    *coverage = cov;
                    *w = mw;
                    *h = mh;
                    *x = anchor.0.round() as i32 + ox;
                    *y = anchor.1.round() as i32 + oy;
                }
                None => {
                    *coverage = Vec::new();
                    *spread = Vec::new();
                    *w = 0;
                    *h = 0;
                }
            }
        }
    }

    /// 调色板/自定义色变了的传播:活动图案换色(保留笔画自身的 alpha——记号笔的半透明
    /// 是墨的性质,不该被纯色盖掉)。
    pub(crate) fn recolor_pending(&mut self) {
        let rgb = self.color() & 0x00FF_FFFF;
        if let Some(pending) = &mut self.pending {
            let ink = match pending {
                Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
            };
            ink_recolor(ink, rgb);
        }
    }

    /// 梯子档位变了的传播:活动形状换粗细;活动文字换字号只改参数,
    /// 重栅格化由调用方随后补 retext(见 param_step_text)。
    pub(crate) fn reparam_pending(&mut self) {
        let width = WIDTHS[self.width % WIDTHS.len()];
        let size = SIZES[self.size % SIZES.len()];
        if let Some(pending) = &mut self.pending {
            let ink = match pending {
                Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
            };
            match ink {
                Ink::Stroke { width: w, .. }
                | Ink::Line { width: w, .. }
                | Ink::Arrow { width: w, .. }
                | Ink::Rect { width: w, .. }
                | Ink::Ellipse { width: w, .. } => *w = width,
                Ink::Text { size: s, .. } => *s = size,
            }
        }
    }

    /// 梯子变化后的统一入口:改参数、传播、活动文字重栅格化。
    pub fn param_step_text(&mut self, step: i32, raster: &mut dyn TextRaster) {
        self.param_step(step);
        if self.text_editing() {
            self.retext(raster);
        }
    }

    /// 活动图案的手柄位置(图像坐标);没有活动图案是空表。
    pub fn pending_handles(&self) -> Vec<(f64, f64)> {
        match &self.pending {
            Some(pending) => {
                let ink = match pending {
                    Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
                };
                geometry::handles(ink)
            }
            None => Vec::new(),
        }
    }

    /// 活动图案的 scratch 渲染:`(x, y, 位图)` 在图像坐标贴上即为预览。
    /// 每次现算——活动图案本来就小,重绘又只发生在输入之后,不缓存。
    /// 折线 accumulating 的点串也走这里(同一支笔的参数)。
    pub fn pending_scratch(&self) -> Option<(i32, i32, Bitmap)> {
        if let Some(stroke) = &self.stroke {
            if !stroke.erasing && stroke.live && !stroke.points.is_empty() {
                let ink = Ink::Stroke {
                    points: stroke.points.clone(),
                    width: stroke.width,
                    color: stroke.color,
                };
                return render_scratch(&ink);
            }
        }
        if let Some(points) = &self.poly {
            if points.len() >= 2 {
                let (color, width) = self.params();
                let ink = Ink::Stroke {
                    points: points.clone(),
                    width,
                    color,
                };
                return render_scratch(&ink);
            }
        }
        let pending = self.pending.as_ref()?;
        let ink = match pending {
            Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
        };
        render_scratch(ink)
    }

    /// 活动图案本身(只有测试要拆开核对他的矢量与参数)。
    #[cfg(test)]
    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    /// 马赛克橡皮筋(锚点, 当前点);宿主画打码区域预览用。
    pub fn mosaic_rubber_band(&self) -> Option<((f64, f64), (f64, f64))> {
        self.mosaic_wire
    }

    /// 进行中的折线点串(宿主画橡皮筋预览用)。
    pub fn polyline_so_far(&self) -> Option<&Vec<(f64, f64)>> {
        self.poly.as_ref()
    }

    /// 正按着鼠标在画面上交互(画笔画到一半、拖着形状、挪动/调整图案、框马赛克):
    /// 宿主据此知道指针动作归标注,不归平移缩放。
    pub fn interacting(&self) -> bool {
        !matches!(self.gesture, Gesture::None)
    }
}

/// 给墨水换色:RGB 换成新值,alpha 保留(记号笔墨的半透明是性质不是颜色)。
fn ink_recolor(ink: &mut Ink, rgb: u32) {
    let color = match ink {
        Ink::Stroke { color, .. }
        | Ink::Line { color, .. }
        | Ink::Arrow { color, .. }
        | Ink::Rect { color, .. }
        | Ink::Ellipse { color, .. }
        | Ink::Text { color, .. } => color,
    };
    *color = (*color & 0xFF00_0000) | rgb;
}

/// 初画橡皮筋:形状的 `to`/宽高随拖动长。矩形/椭圆的锚点是按下的位置,宽高翻边归正。
pub(super) fn grow_shape(ink: &mut Ink, at: (f64, f64), anchor: (f64, f64)) {
    match ink {
        Ink::Line { to, .. } | Ink::Arrow { to, .. } => *to = at,
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            *x = anchor.0.min(at.0);
            *y = anchor.1.min(at.1);
            *w = (at.0 - anchor.0).abs();
            *h = (at.1 - anchor.1).abs();
        }
        Ink::Stroke { .. } | Ink::Text { .. } => {}
    }
}

/// 把矢量墨水渲染成一张贴着外接矩形的小位图(scratch),图像坐标原点是 `(x, y)`。
/// 坐标平移进 scratch 自己的空间,再按 raster 的画法落墨;返回 `None` 是无可画内容。
fn render_scratch(ink: &Ink) -> Option<(i32, i32, Bitmap)> {
    let (bx, by, bw, bh) = ink.bounds();
    if bw < 1.0 || bh < 1.0 {
        return None;
    }
    let (ox, oy) = (bx.floor() as i32, by.floor() as i32);
    let (w, h) = ((bw.ceil() as usize).max(1), (bh.ceil() as usize).max(1));
    if w.saturating_mul(h) > 64_000_000 {
        return None;
    }
    let mut bmp = Bitmap::transparent(w, h);
    let ann = shifted(&ink.as_annotation(), -(ox as f64), -(oy as f64));
    bmp.draw_annotation(&ann);
    if bmp.px.iter().all(|&p| p == 0) {
        return None;
    }
    Some((ox, oy, bmp))
}

/// 把一笔的坐标平移 `dx`、`dy`(scratch 空间换算用)。
fn shifted(ann: &pikna_raster::Annotation, dx: f64, dy: f64) -> pikna_raster::Annotation {
    use pikna_raster::Annotation as A;
    match ann {
        A::Line {
            from,
            to,
            width,
            color,
        } => A::Line {
            from: (from.0 + dx, from.1 + dy),
            to: (to.0 + dx, to.1 + dy),
            width: *width,
            color: *color,
        },
        A::Arrow {
            from,
            to,
            width,
            color,
        } => A::Arrow {
            from: (from.0 + dx, from.1 + dy),
            to: (to.0 + dx, to.1 + dy),
            width: *width,
            color: *color,
        },
        A::Rectangle {
            x,
            y,
            w,
            h,
            width,
            color,
        } => A::Rectangle {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
        },
        A::Ellipse {
            x,
            y,
            w,
            h,
            width,
            color,
        } => A::Ellipse {
            x: x + dx,
            y: y + dy,
            w: *w,
            h: *h,
            width: *width,
            color: *color,
        },
        A::Pen {
            points,
            width,
            color,
        } => A::Pen {
            points: points.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(),
            width: *width,
            color: *color,
        },
        A::Mosaic { .. } => ann.clone(),
        A::Mask {
            x,
            y,
            w,
            h,
            coverage,
            color,
            outline,
        } => A::Mask {
            x: x + dx.round() as i32,
            y: y + dy.round() as i32,
            w: *w,
            h: *h,
            coverage: coverage.clone(),
            color: *color,
            outline: *outline,
        },
    }
}
