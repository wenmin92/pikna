//! 编辑：一步步可撤销的图像变换，以及按内存预算保留的撤销/重做历史。
//!
//! 图像（`Picture`）一旦建好就不再改动，编辑总是产生一张新图；历史栈里放的是编辑之前的
//! 那些图（`Arc` 共享，不复制像素）。是否“有未保存的修改”靠内容编号判断：每次编辑换一个
//! 新编号，撤销/重做回到旧编号，保存时记下当时的编号——两者不同就是还没存。

use std::sync::Arc;

use pikna_raster::{
    Annotation, Bitmap, Corners, Extent, Fill, Filter, Fx, ImageWatermark, TextWatermark,
};

use crate::config::{DEFAULT_UNDO_MB, DEFAULT_UNDO_STEPS};
use crate::i18n::{tr, tr_fmt};
use crate::lossless::Orient;
use crate::picture::{AnchoredAnnotation, Picture};

/// 缩放结果单边最长。
pub const MAX_SIDE: usize = 32768;
/// 缩放结果最多多少像素：缩放要同时放得下原图、结果和一份中间结果，再大内存吃不消。
pub const MAX_PIXELS: usize = 120_000_000;

/// 编辑的结果画布 `w`×`h` 超出限度（边长 [`MAX_SIDE`]、面积 [`MAX_PIXELS`]）时，说明哪里超了。
/// 扩展画布与任意角度旋转共用。
pub fn canvas_too_big((w, h): (usize, usize)) -> Option<String> {
    if w > MAX_SIDE || h > MAX_SIDE {
        Some(tr_fmt!(
            "太大了：边长不能超过 {MAX_SIDE} 像素",
            MAX_SIDE = MAX_SIDE
        ))
    } else if w.saturating_mul(h) > MAX_PIXELS {
        Some(tr_fmt!(
            "太大了：不能超过 {} 百万像素",
            MAX_PIXELS / 1_000_000
        ))
    } else {
        None
    }
}

/// 百分之一度的整数写成给人看的度数：`1250` → `12.5`、`300` → `3`、`5` → `0.05`。
pub fn degrees_text(centi: u32) -> String {
    let (whole, frac) = (centi / 100, centi % 100);
    match frac {
        0 => whole.to_string(),
        f if f % 10 == 0 => format!("{whole}.{}", f / 10),
        f => format!("{whole}.{f:02}"),
    }
}

/// 把 `w`×`h` 的画布补成宽高比 `ratio`（`宽:高`）要在四边各加多少像素，依次是 (左, 上, 右, 下)。
///
/// 只加不减，原图居中（凑不成偶数时多出的一个像素给右边、下边）。比例按图像的朝向取：
/// 长边对长边，所以竖图的 4:3 就是 3:4；正方形的图按横的算。本来就是这个比例时四边都是 0。
/// 比例的两项小于 1 的按 1 算。
pub fn ratio_margins(
    (w, h): (usize, usize),
    ratio: (usize, usize),
) -> (usize, usize, usize, usize) {
    let (long, short) = (ratio.0.max(ratio.1).max(1), ratio.0.min(ratio.1).max(1));
    let (a, b) = if h > w { (short, long) } else { (long, short) };
    let split = |extra: usize| (extra / 2, extra - extra / 2);
    // 图比目标更宽：加高；否则加宽。向上取整，所以结果与目标比例的差不到一个像素
    if w * b > h * a {
        let (top, bottom) = split((w * b).div_ceil(a).saturating_sub(h));
        (0, top, 0, bottom)
    } else {
        let (left, right) = split((h * a).div_ceil(b).saturating_sub(w));
        (left, 0, right, 0)
    }
}

/// 撤销历史最多保留多少步（设置里没改时；`edit.undo_steps`）。
const MAX_STEPS: usize = DEFAULT_UNDO_STEPS as usize;
/// 撤销历史占用的内存上限（字节；设置里没改时；`edit.undo_memory`）：大图编辑得多时先丢最老的。
const HISTORY_BUDGET: usize = (DEFAULT_UNDO_MB as usize) << 20;

/// 一步编辑。
#[derive(Clone, PartialEq, Debug)]
pub enum EditOp {
    RotateLeft,
    RotateRight,
    FlipH,
    FlipV,
    /// 缩放到 `w`×`h` 像素。
    Resize {
        w: usize,
        h: usize,
        filter: Filter,
    },
    /// 裁出 `(x, y)` 起的 `w`×`h` 一块（图像像素坐标）。
    Crop {
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    },
    /// 扩展画布：四边各加上若干像素，新增的部分按 `fill` 填。
    Expand {
        left: usize,
        top: usize,
        right: usize,
        bottom: usize,
        fill: Fill,
    },
    /// 绕中心旋转任意角度：顺时针为正，单位是百分之一度（用整数，编辑才能比较是否相同），
    /// 画布怎么定、转出来的空白怎么填、取样用哪种滤波器都在这里。
    Rotate {
        centi: i32,
        extent: Extent,
        fill: Fill,
        filter: Filter,
    },
    /// 透视校正：整张图的四个角（依次是左上、右上、右下、左下）挪到 `corners`，图随之拉成四边形，
    /// 画布大小不变，四边形之外按 `fill` 填，取样用 `filter`。角的位置是图宽、图高的
    /// [`CORNER_UNIT`] 分之几（用整数，编辑才能比较是否相同）；是几分之几而不是像素，
    /// 动画的各帧、大小不同的页做出来是同一个形状。
    Perspective {
        corners: [(i32, i32); 4],
        fill: Fill,
        filter: Filter,
    },
    /// 滤镜：色彩校正、模糊、锐化、换色、降噪与各种效果。
    Effect(Fx),
    /// 标注：画笔、文字、箭头、形状或区域马赛克，直接合成进这一帧。
    /// 看图窗口的标注已换成会话铺平的 [`EditOp::AnnotateSheet`]，这个变体暂无人构造；
    /// 贴图标注还按着逐笔的旧模型，迁到会话核心时一并决定它的去留。
    #[allow(dead_code)]
    Annotate(Annotation),
    /// 标注会话铺平的一步:马赛克补丁加墨水覆盖层(见 [`crate::annotate::Session::flatten`])。
    AnnotateSheet(crate::annotate::Flattened),
    /// 文字水印：位置到执行时按这一帧的尺寸计算，动画的各帧可以各自居中或对齐。
    Watermark(TextWatermark),
    /// 图片水印：缩放与位置都到执行时按这一帧的尺寸计算。
    ImageWatermark(ImageWatermark),
}

/// 透视校正里角的位置的单位：图宽（图高）的 1/65536。
pub const CORNER_UNIT: i32 = 1 << 16;

/// 透视校正的四个角都在原处。
pub const CORNERS_IN_PLACE: [(i32, i32); 4] = [
    (0, 0),
    (CORNER_UNIT, 0),
    (CORNER_UNIT, CORNER_UNIT),
    (0, CORNER_UNIT),
];

/// 整数的角位置换成光栅库用的“图宽、图高的几分之几”。
pub fn corner_fractions(corners: [(i32, i32); 4]) -> Corners {
    let unit = f64::from(CORNER_UNIT);
    corners.map(|(x, y)| (f64::from(x) / unit, f64::from(y) / unit))
}

/// 滤镜做完之后给用户看的一句话。
fn effect_done_text(fx: Fx) -> &'static str {
    match fx {
        Fx::Adjust(_) => tr("已校正色彩"),
        Fx::Levels { .. } => tr("已调整色阶"),
        Fx::AutoLevels => tr("已自动色阶"),
        Fx::Tone { .. } => tr("已调整明暗域"),
        Fx::Balance { .. } => tr("已调整色彩平衡"),
        Fx::Blur { .. } => tr("已模糊"),
        Fx::Sharpen { .. } => tr("已锐化"),
        Fx::Grayscale => tr("已转为黑白"),
        Fx::Sepia => tr("已转为棕褐色"),
        Fx::Invert => tr("已反色"),
        Fx::Emboss => tr("已应用浮雕"),
        Fx::Edges => tr("已提取边缘"),
        Fx::Pixelate { .. } => tr("已应用马赛克"),
        Fx::Posterize { .. } => tr("已应用色调分离"),
        Fx::Equalize => tr("已均衡化"),
        Fx::Denoise { .. } => tr("已降噪"),
        Fx::SoftFocus { .. } => tr("已应用柔焦"),
        Fx::Diffuse { .. } => tr("已应用扩散"),
        Fx::OilPaint { .. } => tr("已应用油画效果"),
        Fx::Tint { .. } => tr("已应用颜色滤镜"),
        Fx::Recolor { .. } => tr("已替换颜色"),
    }
}

impl EditOp {
    /// 对一帧位图做这步编辑。
    pub fn apply(&self, bmp: &Bitmap) -> Bitmap {
        match self {
            EditOp::RotateLeft => bmp.rotated_ccw(),
            EditOp::RotateRight => bmp.rotated_cw(),
            EditOp::FlipH => bmp.flipped_h(),
            EditOp::FlipV => bmp.flipped_v(),
            EditOp::Resize { w, h, filter } => bmp.resized(*w, *h, *filter),
            // 框落在图外时什么也不裁（界面保证不会发生）
            EditOp::Crop { x, y, w, h } => {
                bmp.cropped(*x, *y, *w, *h).unwrap_or_else(|| bmp.clone())
            }
            EditOp::Expand {
                left,
                top,
                right,
                bottom,
                fill,
            } => bmp.expanded(*left, *top, *right, *bottom, *fill),
            EditOp::Rotate {
                centi,
                extent,
                fill,
                filter,
            } => bmp.rotated_by(f64::from(*centi) / 100.0, *extent, *fill, *filter),
            EditOp::Perspective {
                corners,
                fill,
                filter,
            } => bmp.warped(&corner_fractions(*corners), *fill, *filter),
            EditOp::Effect(fx) => bmp.filtered(*fx, 1.0),
            EditOp::Annotate(annotation) => bmp.annotated(annotation),
            EditOp::AnnotateSheet(sheet) => pikna_raster::annotate_sheet_framed(
                bmp,
                &sheet.patches,
                sheet.ink.as_ref().map(|(x, y, b)| (*x, *y, b)),
                sheet.frame,
            ),
            EditOp::Watermark(mark) => bmp.text_watermarked(mark),
            EditOp::ImageWatermark(mark) => bmp.image_watermarked(mark),
        }
    }

    /// 做这一步大约要另外用多少内存（字节），用来在动手之前看内存够不够（见 [`crate::memory`]）。
    ///
    /// 新图每帧每像素约 6 字节（位图加缩放用的金字塔），做的过程中最大的那一帧还要两份中间缓冲
    /// （每像素共约 4 字节）。结果的尺寸能算准的算准；任意角度旋转按外接的最大范围（`w + h` 见方）算。
    pub fn memory_needed(&self, pic: &Picture) -> u64 {
        let (mut frames, mut largest) = (0u64, 0u64);
        for frame in &pic.frames {
            let base = frame.pyr.base();
            let out = self.result_area(base.w, base.h);
            frames = frames.saturating_add(out);
            largest = largest.max(out);
        }
        frames
            .saturating_mul(6)
            .saturating_add(largest.saturating_mul(4))
    }

    /// 一帧 `w`×`h` 的图做完这步编辑有多少像素；任意角度旋转按外接的最大范围（`w + h` 见方）算。
    pub fn result_area(&self, w: usize, h: usize) -> u64 {
        let area = |w: usize, h: usize| (w as u64).saturating_mul(h as u64);
        match self {
            EditOp::Resize { w, h, .. } => area(*w, *h),
            EditOp::Expand {
                left,
                top,
                right,
                bottom,
                ..
            } => area(
                w.saturating_add(*left).saturating_add(*right),
                h.saturating_add(*top).saturating_add(*bottom),
            ),
            EditOp::Rotate { .. } => {
                let side = w.saturating_add(h);
                area(side, side)
            }
            EditOp::AnnotateSheet(sheet) => {
                let bw = sheet.frame.border.map_or(0, |(px, _)| px);
                let sr = sheet.frame.shadow.map_or(0, |(px, _)| px);
                let extra = bw.saturating_add(sr.saturating_mul(2)).saturating_mul(2);
                area(w.saturating_add(extra), h.saturating_add(extra))
            }
            _ => area(w, h),
        }
    }

    /// 对整张图（每一帧）做这步编辑，得到新图。
    pub fn apply_to(&self, pic: &Picture) -> Picture {
        if pic.frames.len() == 1 {
            if let EditOp::AnnotateSheet(sheet) = self {
                let clean_pic = pic.annotation.as_ref().map_or_else(
                    || Arc::new(pic.without_annotation()),
                    |a| a.clean_pic.clone(),
                );
                let mut edited =
                    if sheet.clear_existing && sheet.ink.is_none() && sheet.frame.is_empty() {
                        clean_pic.without_annotation()
                    } else {
                        clean_pic.map_frames(|b| self.apply(b))
                    };
                edited.annotation = if sheet.clear_existing {
                    None
                } else {
                    sheet.scene.clone().filter(|s| !s.is_empty()).map(|scene| {
                        Arc::new(AnchoredAnnotation {
                            clean_pic: clean_pic.clone(),
                            scene: *scene,
                        })
                    })
                };
                edited.origin = None;
                return edited;
            }
            if let Some(anchored) = &pic.annotation {
                let dihedral = match self {
                    EditOp::RotateLeft => Some(crate::annotate::Dihedral::RotateCcw),
                    EditOp::RotateRight => Some(crate::annotate::Dihedral::RotateCw),
                    EditOp::FlipH => Some(crate::annotate::Dihedral::FlipH),
                    EditOp::FlipV => Some(crate::annotate::Dihedral::FlipV),
                    _ => None,
                };
                if let Some(kind) = dihedral {
                    let clean_pic = Arc::new(anchored.clean_pic.map_frames(|b| self.apply(b)));
                    let mut scene = anchored.scene.clone();
                    scene.transform_dihedral(kind);
                    let mut edited = pic.map_frames(|b| self.apply(b));
                    edited.origin = None;
                    edited.annotation = (!scene.is_empty())
                        .then(|| Arc::new(AnchoredAnnotation { clean_pic, scene }));
                    return edited;
                }
            }
        }
        let mut edited = pic.map_frames(|b| self.apply(b));
        // 旋转与翻转只挪像素（任意角度旋转正好落在 90° 的倍数上的几种也是），
        // JPEG 来源还认得出，把这一步合进去；别的编辑改了像素值，来源就此作废
        edited.origin = Orient::of_edit(self)
            .and_then(|step| pic.origin.as_ref().map(|origin| origin.then(step)));
        edited
    }

    /// 做完之后给用户看的一句话。
    pub fn done_text(&self) -> String {
        match self {
            EditOp::RotateLeft => tr("已向左旋转").into(),
            EditOp::RotateRight => tr("已向右旋转").into(),
            EditOp::FlipH => tr("已水平翻转").into(),
            EditOp::FlipV => tr("已垂直翻转").into(),
            EditOp::Resize { w, h, .. } => tr_fmt!("已缩放到 {w}×{h}", w = w, h = h),
            EditOp::Crop { w, h, .. } => tr_fmt!("已裁剪为 {w}×{h}", w = w, h = h),
            EditOp::Expand { .. } => tr("已扩展画布").into(),
            EditOp::Rotate { centi, .. } => {
                // 方向与角度各是一整句，不把“左”“右”当零件拼：别的语言里词序与介词不同
                let degrees = degrees_text(centi.unsigned_abs());
                if *centi < 0 {
                    tr_fmt!("已向左旋转 {degrees}°", degrees = degrees)
                } else {
                    tr_fmt!("已向右旋转 {degrees}°", degrees = degrees)
                }
            }
            EditOp::Perspective { .. } => tr("已校正透视").into(),
            EditOp::Effect(fx) => effect_done_text(*fx).into(),
            EditOp::Annotate(_) | EditOp::AnnotateSheet(_) => tr("已标注").into(),
            EditOp::Watermark(_) | EditOp::ImageWatermark(_) => tr("已加水印").into(),
        }
    }
}

struct Snapshot {
    pic: Arc<Picture>,
    /// 这张图对应的内容编号。
    id: u64,
}

/// 撤销/重做历史。栈里只存“当前图之外”的那些。
pub struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// 当前图的内容编号：刚载入的是 0，之后每次编辑换一个新的。
    current: u64,
    /// 最近一次保存下来的内容编号。
    saved: u64,
    next: u64,
    /// 最多保留多少步、最多占多少字节（设置里的 `edit.undo_steps`、`edit.undo_memory`）。
    max_steps: usize,
    budget: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            current: 0,
            saved: 0,
            next: 1,
            max_steps: MAX_STEPS,
            budget: HISTORY_BUDGET,
        }
    }
}

impl History {
    /// 换了一张图：历史与保存状态都从头开始（步数与内存的限额不变）。内容编号不回头，
    /// 所以上一张图的保存作业晚到时，编号在新历史里认不出来，不会误改保存状态。
    pub fn reset(&mut self) {
        let fresh = self.next;
        *self = Self {
            undo: Vec::new(),
            redo: Vec::new(),
            current: fresh,
            saved: fresh,
            next: fresh + 1,
            max_steps: self.max_steps,
            budget: self.budget,
        };
    }

    /// 设置里改了撤销的限额：马上按新的限额丢掉超出的老步骤（调小了就会丢，丢掉的撤销不回去了）。
    /// 步数至少留 1 步；内存再小也保留最近的一步（见 [`History::trim`]）。
    pub fn set_limits(&mut self, steps: usize, bytes: usize) {
        self.max_steps = steps.max(1);
        self.budget = bytes;
        self.trim();
    }

    /// 即将用新图取代 `prev` 时调用：把 `prev` 记入撤销栈，重做栈作废，当前内容换新编号。
    pub fn push(&mut self, prev: Arc<Picture>) {
        self.undo.push(Snapshot {
            pic: prev,
            id: self.current,
        });
        self.redo.clear();
        self.current = self.next;
        self.next += 1;
        self.trim();
    }

    /// 撤销：交出上一步之前的图，`current` 转入重做栈。没有可撤销的返回 `None`。
    pub fn undo(&mut self, current: Arc<Picture>) -> Option<Arc<Picture>> {
        let prev = self.undo.pop()?;
        self.redo.push(Snapshot {
            pic: current,
            id: self.current,
        });
        self.current = prev.id;
        Some(prev.pic)
    }

    /// 重做：撤销的反方向。
    pub fn redo(&mut self, current: Arc<Picture>) -> Option<Arc<Picture>> {
        let next = self.redo.pop()?;
        self.undo.push(Snapshot {
            pic: current,
            id: self.current,
        });
        self.current = next.id;
        Some(next.pic)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 能撤销几步（编辑视图的状态栏上写给人看）。
    pub fn undo_steps(&self) -> usize {
        self.undo.len()
    }

    /// 能重做几步。
    pub fn redo_steps(&self) -> usize {
        self.redo.len()
    }

    /// 当前图的内容编号（保存时记下来，保存完成后交给 [`History::mark_saved`]）。
    pub fn current_id(&self) -> u64 {
        self.current
    }

    /// 编号为 `id` 的内容已经存盘。不属于当前这张图的历史的编号（保存期间用户翻到了别的图）直接忽略。
    pub fn mark_saved(&mut self, id: u64) {
        let known = id == self.current || self.undo.iter().chain(&self.redo).any(|s| s.id == id);
        if known {
            self.saved = id;
        }
    }

    /// 有没有还没存盘的修改。
    pub fn dirty(&self) -> bool {
        self.current != self.saved
    }

    /// 能拿来对比的“原图”：撤销栈里最老的一版，通常就是刚打开时的样子
    /// （步数或内存超限而被丢掉的老版本不算，这时是留得住的最老的一版）。
    /// 撤销栈是空的——一步也没改过，或者全撤销回去了——当前这张就是最老的，没有可对比的。
    pub fn original(&self) -> Option<&Arc<Picture>> {
        self.undo.first().map(|s| &s.pic)
    }

    /// 撤销栈与重做栈里的图（当前图之外的）。
    pub fn pictures(&self) -> impl Iterator<Item = &Arc<Picture>> {
        self.undo.iter().chain(&self.redo).map(|s| &s.pic)
    }

    /// 历史占用的像素内存（字节）。
    fn bytes(&self) -> usize {
        self.undo
            .iter()
            .chain(&self.redo)
            .map(|s| s.pic.bytes)
            .sum()
    }

    /// 超过步数或内存预算就从最老的开始丢。丢掉的步数撤销不回去了，但绝不丢最近的一步。
    fn trim(&mut self) {
        while self.undo.len() > self.max_steps
            || (self.undo.len() > 1 && self.bytes() > self.budget)
        {
            self.undo.remove(0);
        }
    }
}

#[cfg(test)]
mod tests;
