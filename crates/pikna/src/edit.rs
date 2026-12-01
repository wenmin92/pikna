//! 编辑：一步步可撤销的图像变换，以及按内存预算保留的撤销/重做历史。
//!
//! 图像（`Picture`）一旦建好就不再改动，编辑总是产生一张新图；历史栈里放的是编辑之前的
//! 那些图（`Arc` 共享，不复制像素）。是否“有未保存的修改”靠内容编号判断：每次编辑换一个
//! 新编号，撤销/重做回到旧编号，保存时记下当时的编号——两者不同就是还没存。

use std::sync::Arc;

use pikna_raster::{Bitmap, Corners, Extent, Fill, Filter, Fx};

use crate::config::{DEFAULT_UNDO_MB, DEFAULT_UNDO_STEPS};
use crate::i18n::{tr, tr_fmt};
use crate::lossless::Orient;
use crate::picture::Picture;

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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    pub fn apply(self, bmp: &Bitmap) -> Bitmap {
        match self {
            EditOp::RotateLeft => bmp.rotated_ccw(),
            EditOp::RotateRight => bmp.rotated_cw(),
            EditOp::FlipH => bmp.flipped_h(),
            EditOp::FlipV => bmp.flipped_v(),
            EditOp::Resize { w, h, filter } => bmp.resized(w, h, filter),
            // 框落在图外时什么也不裁（界面保证不会发生）
            EditOp::Crop { x, y, w, h } => bmp.cropped(x, y, w, h).unwrap_or_else(|| bmp.clone()),
            EditOp::Expand {
                left,
                top,
                right,
                bottom,
                fill,
            } => bmp.expanded(left, top, right, bottom, fill),
            EditOp::Rotate {
                centi,
                extent,
                fill,
                filter,
            } => bmp.rotated_by(f64::from(centi) / 100.0, extent, fill, filter),
            EditOp::Perspective {
                corners,
                fill,
                filter,
            } => bmp.warped(&corner_fractions(corners), fill, filter),
            EditOp::Effect(fx) => bmp.filtered(fx, 1.0),
        }
    }

    /// 做这一步大约要另外用多少内存（字节），用来在动手之前看内存够不够（见 [`crate::memory`]）。
    ///
    /// 新图每帧每像素约 6 字节（位图加缩放用的金字塔），做的过程中最大的那一帧还要两份中间缓冲
    /// （每像素共约 4 字节）。结果的尺寸能算准的算准；任意角度旋转按外接的最大范围（`w + h` 见方）算。
    pub fn memory_needed(self, pic: &Picture) -> u64 {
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
    pub fn result_area(self, w: usize, h: usize) -> u64 {
        let area = |w: usize, h: usize| (w as u64).saturating_mul(h as u64);
        match self {
            EditOp::Resize { w, h, .. } => area(w, h),
            EditOp::Expand {
                left,
                top,
                right,
                bottom,
                ..
            } => area(
                w.saturating_add(left).saturating_add(right),
                h.saturating_add(top).saturating_add(bottom),
            ),
            EditOp::Rotate { .. } => {
                let side = w.saturating_add(h);
                area(side, side)
            }
            _ => area(w, h),
        }
    }

    /// 对整张图（每一帧）做这步编辑，得到新图。
    pub fn apply_to(self, pic: &Picture) -> Picture {
        let mut edited = pic.map_frames(|b| self.apply(b));
        // 旋转与翻转只挪像素（任意角度旋转正好落在 90° 的倍数上的几种也是），
        // JPEG 来源还认得出，把这一步合进去；别的编辑改了像素值，来源就此作废
        edited.origin = Orient::of_edit(self)
            .and_then(|step| pic.origin.as_ref().map(|origin| origin.then(step)));
        edited
    }

    /// 做完之后给用户看的一句话。
    pub fn done_text(self) -> String {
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
                if centi < 0 {
                    tr_fmt!("已向左旋转 {degrees}°", degrees = degrees)
                } else {
                    tr_fmt!("已向右旋转 {degrees}°", degrees = degrees)
                }
            }
            EditOp::Perspective { .. } => tr("已校正透视").into(),
            EditOp::Effect(fx) => effect_done_text(fx).into(),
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
mod tests {
    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};
    use crate::picture;
    use pikna_raster::{Adjust, Channel, UPRIGHT};

    fn pic(tag: u32) -> Arc<Picture> {
        // 用宽度区分不同的图
        Arc::new(picture::blank(tag as usize, 2))
    }

    fn width(p: &Arc<Picture>) -> u32 {
        p.w as u32
    }

    #[test]
    fn ops_move_pixels_as_named() {
        // 2×1：[A B]
        let ab = Bitmap::from_argb(2, 1, vec![0xFF00_00AA, 0xFF00_00BB], true);
        let right = EditOp::RotateRight.apply(&ab);
        assert_eq!((right.w, right.h, right.px[0]), (1, 2, 0xFF00_00AA));
        let left = EditOp::RotateLeft.apply(&ab);
        assert_eq!((left.w, left.h, left.px[0]), (1, 2, 0xFF00_00BB));
        assert_eq!(EditOp::FlipH.apply(&ab).px, vec![0xFF00_00BB, 0xFF00_00AA]);
        assert_eq!(EditOp::FlipV.apply(&ab).px, ab.px);
    }

    #[test]
    fn the_memory_an_edit_needs_follows_the_size_of_the_result() {
        let p = picture::blank(1000, 500); // 一帧 50 万像素
                                           // 结果与原图一样大：每像素 6 + 4 字节
        for op in [
            EditOp::RotateLeft,
            EditOp::FlipH,
            EditOp::Crop {
                x: 0,
                y: 0,
                w: 10,
                h: 10,
            },
            EditOp::Effect(Fx::Invert),
        ] {
            assert_eq!(op.memory_needed(&p), 500_000 * 10, "{op:?}");
        }
        // 缩放、扩展画布：按结果的尺寸算
        let up = EditOp::Resize {
            w: 2000,
            h: 1000,
            filter: Filter::Lanczos,
        };
        assert_eq!(up.memory_needed(&p), 2_000_000 * 10);
        let wider = EditOp::Expand {
            left: 100,
            top: 0,
            right: 100,
            bottom: 50,
            fill: Fill::TRANSPARENT,
        };
        assert_eq!(wider.memory_needed(&p), 1200 * 550 * 10);
        // 任意角度旋转：按外接的最大范围（宽加高见方）
        let spin = EditOp::Rotate {
            centi: 1250,
            extent: Extent::Expand,
            fill: Fill::TRANSPARENT,
            filter: Filter::Bilinear,
        };
        assert_eq!(spin.memory_needed(&p), 1500 * 1500 * 10);
        // 离谱的数值只会算出一个很大的数，不会溢出
        let absurd = EditOp::Resize {
            w: usize::MAX,
            h: usize::MAX,
            filter: Filter::Lanczos,
        };
        assert_eq!(absurd.memory_needed(&p), u64::MAX);
    }

    #[test]
    fn resize_and_crop_change_the_size_of_every_frame() {
        let p = picture::blank(40, 20);
        let small = EditOp::Resize {
            w: 10,
            h: 5,
            filter: Filter::Lanczos,
        }
        .apply_to(&p);
        assert_eq!((small.w, small.h), (10.0, 5.0));
        assert!(
            small.info.contains("10×5") && small.info.ends_with("已编辑"),
            "{}",
            small.info
        );
        let cut = EditOp::Crop {
            x: 30,
            y: 5,
            w: 100,
            h: 100,
        }
        .apply_to(&p);
        assert_eq!((cut.w, cut.h), (10.0, 15.0), "超出边界的部分被截掉");
        // 框落在图外：保持原样而不是 panic
        let same = EditOp::Crop {
            x: 99,
            y: 0,
            w: 3,
            h: 3,
        }
        .apply_to(&p);
        assert_eq!((same.w, same.h), (40.0, 20.0));
    }

    #[test]
    fn expanding_grows_the_picture_and_fills_only_the_new_area() {
        let p = picture::blank(4, 2);
        let out = EditOp::Expand {
            left: 1,
            top: 2,
            right: 3,
            bottom: 0,
            fill: Fill::WHITE,
        }
        .apply_to(&p);
        assert_eq!((out.w, out.h), (8.0, 4.0));
        assert!(
            out.info.contains("8×4") && out.info.ends_with("已编辑"),
            "{}",
            out.info
        );
        let bmp = out.frames[0].pyr.base();
        assert_eq!((bmp.w, bmp.h), (8, 4));
        assert_eq!(bmp.px[0], 0xFFFF_FFFF, "左上角是新增的");
        assert_eq!(bmp.px[2 * 8 + 1], 0xFF80_8080, "原图落在 (左, 上) 处");
        assert_eq!(bmp.px[3 * 8 + 4], 0xFF80_8080);
        assert_eq!(bmp.px[2 * 8 + 5], 0xFFFF_FFFF, "右边新增的 3 列");
        assert!(bmp.opaque);
        assert_eq!((p.w, p.h), (4.0, 2.0), "原图不受影响");
        // 用透明填：结果带透明
        let clear = EditOp::Expand {
            left: 0,
            top: 0,
            right: 1,
            bottom: 0,
            fill: Fill::TRANSPARENT,
        }
        .apply_to(&p);
        assert!(clear.translucent());
    }

    #[test]
    fn margins_for_a_ratio_pad_the_short_side_and_keep_the_picture_centred() {
        // 横图补成正方形：加高
        assert_eq!(ratio_margins((600, 400), (1, 1)), (0, 100, 0, 100));
        // 横图补成 16:9：加宽，向上取整（400×16/9 = 711.1 → 712）
        assert_eq!(ratio_margins((600, 400), (16, 9)), (56, 0, 56, 0));
        // 竖图按竖的算：4:3 就是 3:4
        assert_eq!(ratio_margins((400, 600), (4, 3)), (25, 0, 25, 0));
        assert_eq!(ratio_margins((400, 600), (3, 4)), (25, 0, 25, 0));
        // 正方形按横的算
        assert_eq!(ratio_margins((500, 500), (4, 3)), (83, 0, 84, 0));
        assert_eq!(ratio_margins((500, 500), (3, 4)), (83, 0, 84, 0));
        // 已经是这个比例：什么也不加
        assert_eq!(ratio_margins((800, 600), (4, 3)), (0, 0, 0, 0));
        assert_eq!(ratio_margins((600, 800), (4, 3)), (0, 0, 0, 0));
        assert_eq!(ratio_margins((7, 7), (1, 1)), (0, 0, 0, 0));
        // 奇数个像素：多的一个给右边、下边
        assert_eq!(ratio_margins((6, 3), (1, 1)), (0, 1, 0, 2));
        assert_eq!(ratio_margins((3, 6), (1, 1)), (1, 0, 2, 0));
        // 比例里的 0 当 1 用，不会除零
        assert_eq!(ratio_margins((6, 3), (0, 0)), (0, 1, 0, 2));
    }

    #[test]
    fn padding_to_a_ratio_never_cuts_the_picture_and_lands_within_a_pixel_of_it() {
        for (w, h) in [
            (1, 1),
            (1, 9),
            (9, 1),
            (5, 3),
            (101, 37),
            (640, 480),
            (37, 101),
        ] {
            for ratio in [(1, 1), (4, 3), (3, 2), (16, 9), (2, 1), (5, 4), (21, 9)] {
                let (l, t, r, b) = ratio_margins((w, h), ratio);
                let (nw, nh) = (w + l + r, h + t + b);
                // 只加一个方向
                assert!((l + r == 0) || (t + b == 0), "{w}×{h} → {ratio:?}");
                // 居中：两边相差至多 1，多的在右、下
                assert!(r >= l && r - l <= 1 && b >= t && b - t <= 1);
                // 结果的比例与目标只差不到一个像素
                let (long, short) = (ratio.0.max(ratio.1), ratio.0.min(ratio.1));
                let (a, bb) = if h > w { (short, long) } else { (long, short) };
                let ideal_h = nw as f64 * bb as f64 / a as f64;
                let ideal_w = nh as f64 * a as f64 / bb as f64;
                assert!(
                    (ideal_h - nh as f64).abs() < 1.0 || (ideal_w - nw as f64).abs() < 1.0,
                    "{w}×{h} → {ratio:?} 得到 {nw}×{nh}"
                );
            }
        }
    }

    #[test]
    fn applying_to_a_picture_edits_every_frame_and_marks_it_edited() {
        let p = picture::blank(6, 2);
        let out = EditOp::RotateLeft.apply_to(&p);
        assert_eq!((out.w, out.h), (2.0, 6.0));
        assert!(out.info.ends_with("已编辑"), "{}", out.info);
        assert!(!p.info.contains("已编辑"), "原图不受影响");
    }

    #[test]
    fn every_op_has_a_distinct_confirmation_text() {
        let all = [
            EditOp::RotateLeft,
            EditOp::RotateRight,
            EditOp::FlipH,
            EditOp::FlipV,
            EditOp::Resize {
                w: 3,
                h: 4,
                filter: Filter::Nearest,
            },
            EditOp::Crop {
                x: 0,
                y: 0,
                w: 3,
                h: 4,
            },
            EditOp::Effect(Fx::Adjust(Adjust::NEUTRAL)),
            EditOp::Effect(Fx::Levels {
                channel: Channel::All,
                black: 10,
                white: 240,
                gamma: 100,
            }),
            EditOp::Effect(Fx::AutoLevels),
            EditOp::Effect(Fx::Tone {
                shadows: 20,
                highlights: -20,
            }),
            EditOp::Effect(Fx::Balance {
                red: 5,
                green: 0,
                blue: -5,
            }),
            EditOp::Effect(Fx::Blur { radius: 10 }),
            EditOp::Effect(Fx::Sharpen {
                amount: 100,
                radius: 10,
                threshold: 0,
            }),
            EditOp::Effect(Fx::Grayscale),
            EditOp::Effect(Fx::Sepia),
            EditOp::Effect(Fx::Invert),
            EditOp::Effect(Fx::Emboss),
            EditOp::Effect(Fx::Edges),
            EditOp::Effect(Fx::Pixelate { block: 8 }),
            EditOp::Effect(Fx::Posterize { levels: 4 }),
            EditOp::Effect(Fx::Equalize),
            EditOp::Effect(Fx::Denoise {
                radius: 2,
                amount: 100,
            }),
            EditOp::Effect(Fx::SoftFocus {
                radius: 60,
                amount: 60,
            }),
            EditOp::Effect(Fx::Diffuse { distance: 4 }),
            EditOp::Effect(Fx::OilPaint {
                radius: 3,
                levels: 24,
            }),
            EditOp::Effect(Fx::Tint {
                hue: 30,
                density: 25,
            }),
            EditOp::Effect(Fx::Recolor {
                hue: 0,
                range: 30,
                shift: 60,
                saturation: 0,
                lightness: 0,
            }),
            EditOp::Expand {
                left: 1,
                top: 2,
                right: 3,
                bottom: 4,
                fill: Fill::WHITE,
            },
            EditOp::Rotate {
                centi: 1250,
                extent: Extent::Expand,
                fill: Fill::WHITE,
                filter: Filter::Bicubic,
            },
            EditOp::Rotate {
                centi: -300,
                extent: Extent::Crop,
                fill: Fill::WHITE,
                filter: Filter::Bicubic,
            },
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(a.done_text().starts_with('已'));
            for b in &all[i + 1..] {
                assert_ne!(a.done_text(), b.done_text());
            }
        }
        // 英文界面：每一句都没有汉字，也互不相同
        with_lang(Lang::En, || {
            for (i, a) in all.iter().enumerate() {
                assert!(!has_cjk(&a.done_text()), "{}", a.done_text());
                for b in &all[i + 1..] {
                    assert_ne!(a.done_text(), b.done_text());
                }
            }
        });
    }

    #[test]
    fn the_confirmations_read_in_english() {
        with_lang(Lang::En, || {
            assert_eq!(EditOp::RotateLeft.done_text(), "Rotated left");
            assert_eq!(EditOp::FlipV.done_text(), "Flipped vertically");
            assert_eq!(
                EditOp::Resize {
                    w: 3,
                    h: 4,
                    filter: Filter::Nearest
                }
                .done_text(),
                "Resized to 3×4"
            );
            assert_eq!(
                EditOp::Crop {
                    x: 0,
                    y: 0,
                    w: 5,
                    h: 6
                }
                .done_text(),
                "Cropped to 5×6"
            );
            assert_eq!(
                EditOp::Effect(Fx::Pixelate { block: 8 }).done_text(),
                "Mosaic applied"
            );
            assert_eq!(
                EditOp::Effect(Fx::Grayscale).done_text(),
                "Converted to black and white"
            );
            let turned = |centi| {
                EditOp::Rotate {
                    centi,
                    extent: Extent::Keep,
                    fill: Fill::WHITE,
                    filter: Filter::Nearest,
                }
                .done_text()
            };
            assert_eq!(turned(1250), "Rotated right 12.5°");
            assert_eq!(turned(-300), "Rotated left 3°");
            // 画布限度的两句也是英文
            let side = canvas_too_big((MAX_SIDE + 1, 1)).unwrap();
            assert_eq!(side, "Too large: each side can be at most 32768 pixels");
            let area = canvas_too_big((MAX_SIDE, MAX_SIDE)).unwrap();
            assert_eq!(area, "Too large: at most 120 megapixels");
        });
    }

    #[test]
    fn degrees_read_naturally_with_only_the_digits_that_matter() {
        for (centi, text) in [
            (0, "0"),
            (5, "0.05"),
            (10, "0.1"),
            (50, "0.5"),
            (99, "0.99"),
            (100, "1"),
            (101, "1.01"),
            (1250, "12.5"),
            (4500, "45"),
            (36_000, "360"),
        ] {
            assert_eq!(degrees_text(centi), text, "{centi}");
        }
        let turned = |centi| {
            EditOp::Rotate {
                centi,
                extent: Extent::Keep,
                fill: Fill::WHITE,
                filter: Filter::Nearest,
            }
            .done_text()
        };
        assert_eq!(turned(1250), "已向右旋转 12.5°");
        assert_eq!(turned(-300), "已向左旋转 3°");
        assert_eq!(turned(-5), "已向左旋转 0.05°");
    }

    #[test]
    fn rotating_by_a_slanted_angle_resamples_every_frame_and_drops_the_lossless_origin() {
        let p = picture::blank(40, 20);
        let spin = |extent| EditOp::Rotate {
            centi: 4500,
            extent,
            fill: Fill::WHITE,
            filter: Filter::Bilinear,
        };
        let big = spin(Extent::Expand).apply_to(&p);
        assert_eq!((big.w, big.h), (43.0, 43.0), "(40+20)/√2 ≈ 42.4，向上取整");
        assert!(big.info.ends_with("已编辑"), "{}", big.info);
        let same = spin(Extent::Keep).apply_to(&p);
        assert_eq!((same.w, same.h), (40.0, 20.0));
        let inner = spin(Extent::Crop).apply_to(&p);
        assert_eq!((inner.w, inner.h), (18.0, 9.0), "里面最大的同比例矩形");
        assert_eq!((p.w, p.h), (40.0, 20.0), "原图不受影响");
        assert!(Orient::of_edit(spin(Extent::Expand)).is_none());
        // 画布限度：与扩展画布共用
        assert!(canvas_too_big((100, 100)).is_none());
        assert!(canvas_too_big((MAX_SIDE + 1, 1)).unwrap().contains("边长"));
        assert!(canvas_too_big((MAX_SIDE, MAX_SIDE))
            .unwrap()
            .contains("百万像素"));
    }

    /// 右上角往左拉了一截的四个角：梯形。
    fn trapezoid() -> [(i32, i32); 4] {
        [
            (0, 0),
            (CORNER_UNIT * 3 / 4, CORNER_UNIT / 8),
            (CORNER_UNIT, CORNER_UNIT),
            (0, CORNER_UNIT),
        ]
    }

    fn warp_of(corners: [(i32, i32); 4]) -> EditOp {
        EditOp::Perspective {
            corners,
            fill: Fill::WHITE,
            filter: Filter::Bilinear,
        }
    }

    #[test]
    fn corners_are_stored_as_fractions_of_the_picture_and_convert_exactly() {
        assert_eq!(corner_fractions(CORNERS_IN_PLACE), UPRIGHT);
        let half = corner_fractions([(CORNER_UNIT / 2, CORNER_UNIT / 4); 4]);
        assert_eq!(half, [(0.5, 0.25); 4]);
        // 单位是 2 的幂：整数与小数来回换不丢精度
        assert_eq!(CORNER_UNIT, 65_536);
    }

    #[test]
    fn a_perspective_edit_warps_with_the_raster_warp_and_keeps_the_canvas() {
        let p = picture::blank(40, 20);
        let corners = trapezoid();
        let out = warp_of(corners).apply_to(&p);
        assert_eq!((out.w, out.h), (40.0, 20.0), "画布不变");
        assert!(out.info.ends_with("已编辑"), "{}", out.info);
        assert_eq!((p.w, p.h), (40.0, 20.0), "原图不受影响");
        // 与光栅库直接做的一样
        let bmp = Bitmap::from_argb(
            4,
            3,
            (0..12).map(|i| 0xFF00_0000 | (i * 0x0001_0101)).collect(),
            true,
        );
        let direct = bmp.warped(&corner_fractions(corners), Fill::WHITE, Filter::Bilinear);
        let done = warp_of(corners).apply(&bmp);
        assert_eq!((done.w, done.h, &done.px), (direct.w, direct.h, &direct.px));
        // 四个角都在原处：原样
        assert_eq!(warp_of(CORNERS_IN_PLACE).apply(&bmp).px, bmp.px);
        // 梯形之外补白：右上角（原图右上角那一点）已经被拉进去了
        let top_right = warp_of(corners).apply(&picture_bitmap(40, 20));
        assert_eq!(top_right.px[39], 0xFFFF_FFFF);
    }

    /// 全是同一个灰色的不透明图。
    fn picture_bitmap(w: usize, h: usize) -> Bitmap {
        Bitmap::from_argb(w, h, vec![0xFF80_8080; w * h], true)
    }

    #[test]
    fn a_perspective_edit_resamples_so_it_is_no_lossless_orientation() {
        assert!(Orient::of_edit(warp_of(trapezoid())).is_none());
        assert!(Orient::of_edit(warp_of(CORNERS_IN_PLACE)).is_none());
        assert_eq!(warp_of(trapezoid()).done_text(), "已校正透视");
    }

    #[test]
    fn the_memory_a_perspective_edit_needs_is_that_of_the_same_size_picture() {
        let p = picture::blank(1000, 500);
        assert_eq!(warp_of(trapezoid()).memory_needed(&p), 500_000 * 10);
    }

    #[test]
    fn effects_filter_every_frame_without_changing_the_size() {
        let p = picture::blank(12, 8);
        let out = EditOp::Effect(Fx::Invert).apply_to(&p);
        assert_eq!((out.w, out.h), (12.0, 8.0));
        assert!(out.info.ends_with("已编辑"), "{}", out.info);
        let dark = Bitmap::from_argb(1, 1, vec![0xFF10_2030], true);
        assert_eq!(
            EditOp::Effect(Fx::Invert).apply(&dark).px,
            vec![0xFFEF_DFCF]
        );
    }

    #[test]
    fn undo_and_redo_walk_the_stack_in_order() {
        let mut h = History::default();
        let (p0, p1, p2) = (pic(10), pic(11), pic(12));
        assert!(!h.can_undo() && !h.can_redo() && !h.dirty());
        // p0 --编辑--> p1 --编辑--> p2
        h.push(p0.clone());
        h.push(p1.clone());
        assert!(h.can_undo() && !h.can_redo() && h.dirty());
        let back = h.undo(p2.clone()).unwrap();
        assert_eq!(width(&back), 11);
        let back = h.undo(back).unwrap();
        assert_eq!(width(&back), 10);
        assert!(!h.can_undo() && h.can_redo());
        assert!(h.undo(back.clone()).is_none(), "到头了");
        let fwd = h.redo(back).unwrap();
        assert_eq!(width(&fwd), 11);
        let fwd = h.redo(fwd).unwrap();
        assert_eq!(width(&fwd), 12);
        assert!(h.redo(fwd).is_none());
    }

    #[test]
    fn a_new_edit_discards_the_redo_stack() {
        let mut h = History::default();
        h.push(pic(10));
        let back = h.undo(pic(11)).unwrap();
        assert!(h.can_redo());
        h.push(back);
        assert!(!h.can_redo());
    }

    #[test]
    fn the_stacks_say_how_many_steps_can_be_undone_and_redone() {
        let mut h = History::default();
        assert_eq!((h.undo_steps(), h.redo_steps()), (0, 0));
        h.push(pic(10));
        h.push(pic(11));
        assert_eq!((h.undo_steps(), h.redo_steps()), (2, 0));
        let back = h.undo(pic(12)).unwrap();
        assert_eq!((h.undo_steps(), h.redo_steps()), (1, 1));
        // 新的编辑让重做作废，撤销的步数照常往上加
        h.push(back);
        assert_eq!((h.undo_steps(), h.redo_steps()), (2, 0));
        h.reset();
        assert_eq!((h.undo_steps(), h.redo_steps()), (0, 0));
    }

    #[test]
    fn the_pictures_of_both_stacks_can_be_listed() {
        let mut h = History::default();
        assert_eq!(h.pictures().count(), 0);
        h.push(pic(10));
        h.push(pic(11));
        let back = h.undo(pic(12)).unwrap();
        assert_eq!(width(&back), 11);
        // 撤销栈里还剩 10，重做栈里是 12（11 已经交回当前）
        let mut widths: Vec<u32> = h.pictures().map(width).collect();
        widths.sort_unstable();
        assert_eq!(widths, [10, 12]);
    }

    #[test]
    fn the_original_is_the_oldest_picture_still_on_the_undo_stack() {
        let mut h = History::default();
        assert!(h.original().is_none(), "一步也没改过：没有可对比的");
        // 10 --编辑--> 11 --编辑--> 12（当前）
        h.push(pic(10));
        h.push(pic(11));
        assert_eq!(width(h.original().unwrap()), 10);
        // 撤销一步：当前是 11，原图仍是 10
        let back = h.undo(pic(12)).unwrap();
        assert_eq!(width(h.original().unwrap()), 10);
        // 全撤销回去：当前就是原图，没有可对比的（重做栈里的是改过的版本，不是原图）
        let first = h.undo(back).unwrap();
        assert_eq!(width(&first), 10);
        assert!(h.original().is_none());
        assert!(h.can_redo());
        // 重做回来又有了
        let again = h.redo(first).unwrap();
        assert_eq!(width(&again), 11);
        assert_eq!(width(h.original().unwrap()), 10);
        // 换了一张图：从头来
        h.reset();
        assert!(h.original().is_none());
    }

    #[test]
    fn the_original_is_the_oldest_one_that_survived_trimming() {
        let mut h = History::default();
        for i in 0..(MAX_STEPS as u32 + 5) {
            h.push(pic(10 + i));
        }
        // 最老的几步被丢了：留得住的最老的一版当原图
        assert_eq!(width(h.original().unwrap()), 10 + 5);
    }

    #[test]
    fn dirty_follows_the_saved_content_through_undo_and_redo() {
        let mut h = History::default();
        assert!(!h.dirty(), "刚载入的图没有修改");
        h.push(pic(10));
        assert!(h.dirty());
        // 存盘：记下存盘时的内容编号，之后又改了一次
        let saved_id = h.current_id();
        h.push(pic(11));
        h.mark_saved(saved_id);
        assert!(h.dirty(), "存盘之后又编辑了");
        // 撤销回到存盘时的内容：干净
        let cur = pic(12);
        let back = h.undo(cur).unwrap();
        assert!(!h.dirty());
        // 再撤销到原图：又和磁盘上存的那份不同了
        let orig = h.undo(back.clone()).unwrap();
        assert!(h.dirty());
        // 重做回去又干净
        h.redo(orig).unwrap();
        assert!(!h.dirty());
        h.reset();
        assert!(!h.dirty() && !h.can_undo() && !h.can_redo());
    }

    #[test]
    fn a_late_save_of_the_previous_picture_does_not_touch_the_new_one() {
        let mut h = History::default();
        h.push(pic(10));
        let old_id = h.current_id();
        // 保存还在后台时，用户翻到了下一张图
        h.reset();
        assert!(!h.dirty());
        h.mark_saved(old_id);
        assert!(!h.dirty(), "旧图的保存结果不能让新图变成“有修改”");
        // 新图自己的编辑与保存照常
        h.push(pic(11));
        assert!(h.dirty());
        let id = h.current_id();
        h.mark_saved(id);
        assert!(!h.dirty());
        // 连续两次翻图也不会撞上编号
        let again = h.current_id();
        h.reset();
        h.reset();
        h.mark_saved(again);
        assert!(!h.dirty());
    }

    #[test]
    fn history_keeps_at_most_max_steps_and_always_the_latest() {
        let mut h = History::default();
        for i in 0..(MAX_STEPS as u32 + 10) {
            h.push(pic(10 + i));
        }
        assert_eq!(h.undo.len(), MAX_STEPS);
        // 留下的是最近的那些
        let last = h.undo.last().unwrap();
        assert_eq!(width(&last.pic), 10 + MAX_STEPS as u32 + 9);
        assert_eq!(width(&h.undo[0].pic), 10 + 10);
    }

    #[test]
    fn history_drops_the_oldest_when_over_the_memory_budget_but_keeps_one() {
        let mut h = History::default();
        // 假装每张图都占 HISTORY_BUDGET 的 40%：三张就超了预算
        let fat = |w: u32| {
            let mut p = picture::blank(w as usize, 2);
            p.bytes = HISTORY_BUDGET * 2 / 5;
            Arc::new(p)
        };
        h.push(fat(10));
        h.push(fat(11));
        assert_eq!(h.undo.len(), 2);
        h.push(fat(12));
        assert_eq!(h.undo.len(), 2, "最老的被丢掉");
        assert_eq!(width(&h.undo[0].pic), 11);
        // 单张就超预算也至少留下最近一步，不会连一步撤销都没有
        let mut h = History::default();
        let mut huge = picture::blank(3, 2);
        huge.bytes = HISTORY_BUDGET * 2;
        h.push(Arc::new(huge));
        assert_eq!(h.undo.len(), 1);
    }

    #[test]
    fn the_defaults_are_what_the_settings_say_they_are() {
        let (steps, bytes) = crate::config::Config::default().undo_limits();
        assert_eq!((steps, bytes), (MAX_STEPS, HISTORY_BUDGET));
        let h = History::default();
        assert_eq!((h.max_steps, h.budget), (MAX_STEPS, HISTORY_BUDGET));
    }

    #[test]
    fn the_step_limit_from_settings_applies_at_once_and_survives_a_new_picture() {
        let mut h = History::default();
        h.set_limits(3, usize::MAX);
        for i in 0..10u32 {
            h.push(pic(10 + i));
        }
        assert_eq!(h.undo.len(), 3, "只留最近三步");
        assert_eq!(width(&h.undo[0].pic), 10 + 7);
        assert_eq!(width(&h.undo[2].pic), 10 + 9);
        // 换了一张图：限额还在，历史是新的
        h.reset();
        assert_eq!(h.undo.len(), 0);
        for i in 0..10u32 {
            h.push(pic(i + 1));
        }
        assert_eq!(h.undo.len(), 3);
        // 调小：马上丢掉多出的老步骤；调大：丢掉的找不回来，只是以后能留得多些
        h.set_limits(2, usize::MAX);
        assert_eq!(h.undo.len(), 2);
        assert_eq!(width(&h.undo[1].pic), 10);
        h.set_limits(50, usize::MAX);
        assert_eq!(h.undo.len(), 2);
        h.push(pic(99));
        assert_eq!(h.undo.len(), 3);
        // 步数至少留一步
        h.set_limits(0, usize::MAX);
        assert_eq!(h.undo.len(), 1);
        assert_eq!(width(&h.undo[0].pic), 99);
    }

    #[test]
    fn the_memory_limit_from_settings_applies_at_once_and_still_keeps_the_latest_step() {
        let mut h = History::default();
        let fat = |w: u32| {
            let mut p = picture::blank(w as usize, 2);
            p.bytes = 100;
            Arc::new(p)
        };
        for w in 10..15 {
            h.push(fat(w));
        }
        assert_eq!(h.undo.len(), 5, "默认的限额远没到");
        // 限额收到只放得下两张
        h.set_limits(32, 250);
        assert_eq!(h.undo.len(), 2);
        assert_eq!(width(&h.undo[0].pic), 13);
        // 收到比一张还小：最近的一步总是留着
        h.set_limits(32, 1);
        assert_eq!(h.undo.len(), 1);
        assert_eq!(width(&h.undo[0].pic), 14);
        // 限额跟着换了图也还在
        h.reset();
        h.push(fat(20));
        h.push(fat(21));
        assert_eq!(h.undo.len(), 1);
        assert_eq!(width(&h.undo[0].pic), 21);
    }
}
