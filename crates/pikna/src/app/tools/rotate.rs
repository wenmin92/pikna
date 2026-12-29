//! 任意角度旋转工具：先按 90° 的倍数转到大致的方向，再用滑块在 ±45° 里微调（拉直歪了的照片），
//! 选画布怎么定、转出来的空白怎么填、取样用哪种算法。参数一动，画面上就实时显示转过的样子
//! （见 [`super::preview`]），按“旋转”才真正动手。
//!
//! 也可以在图上沿着本该水平或竖直的地方（地平线、楼的边）按住左键拖一条线，松手就按这条线算出
//! 要转的角度，填进“先转”与滑块（拉线校正）。

use pikna_raster::{rotated_size, Extent, Fill, Filter};

use super::expand::FILLS;
use super::{filter_label, Outcome, Tool};
use crate::edit::{canvas_too_big, EditOp};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form::{Button, Event, Field, Fmt, Form, Role};

// 表单里各字段的位置（第 0 行是“原图尺寸”说明，第 6 行是空隙）。
const TURN: usize = 1;
const ANGLE: usize = 2;
const CANVAS: usize = 3;
const FILL: usize = 4;
const FILTER: usize = 5;
const PREVIEW: usize = 7;
const RESULT: usize = 8;

/// 滑块的范围：±45°，再大的角度先用“先转”转到最近的 90° 倍数。
const FINE_LIMIT: f64 = 45.0;

/// 先转：（选项上的文字，顺时针转几度）。
const TURNS: [(Msg, i32); 4] = [
    (n_("不转"), 0),
    (n_("右 90°"), 90),
    (n_("180°"), 180),
    (n_("左 90°"), 270),
];

/// 画布：（选项上的文字，画布怎么定）。
const CANVASES: [(Msg, Extent); 3] = [
    (n_("扩大"), Extent::Expand),
    (n_("不变"), Extent::Keep),
    (n_("裁去空角"), Extent::Crop),
];

/// 一次旋转的全部参数：转多少、画布、空白处、取样。实时预览与最后的编辑都按它来。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) struct Rotation {
    /// 顺时针转多少，百分之一度；已归到 (-180°, 180°]。
    pub centi: i32,
    pub extent: Extent,
    pub fill: Fill,
    pub filter: Filter,
}

impl Rotation {
    pub fn degrees(self) -> f64 {
        f64::from(self.centi) / 100.0
    }

    /// 转过之后画布的大小。
    pub fn canvas(self, (w, h): (usize, usize)) -> (usize, usize) {
        rotated_size((w, h), self.degrees(), self.extent)
    }

    /// 对应的编辑。恰好向左或向右转 90°（画布随之放大）就是工具栏上的那两个旋转：
    /// 不取样，保持无损保存 JPEG 的可能。半圈没有单步的旋转，仍走任意角度，
    /// 它同样只挪像素，来源也接得上（见 `Orient::of_edit`）。
    pub fn op(self) -> EditOp {
        match (self.centi, self.extent) {
            (9000, Extent::Expand) => EditOp::RotateRight,
            (-9000, Extent::Expand) => EditOp::RotateLeft,
            _ => EditOp::Rotate {
                centi: self.centi,
                extent: self.extent,
                fill: self.fill,
                filter: self.filter,
            },
        }
    }
}

/// 线比这短（窗口像素）就量不准角度，当作只是点了一下。
const MIN_LINE: f64 = 12.0;

/// 没有角度可显示时结果行里的话（说明文字不换行，写到一行放得下）。
const HINT: Msg = n_("拖动角度，或在图上沿着水平、竖直处拖一条线");

/// 在图上拉的一条线：起点与现在的终点（窗口坐标）。
#[derive(Clone, Copy)]
struct Line {
    from: (f64, f64),
    to: (f64, f64),
}

pub(super) struct State {
    /// 原图尺寸。
    w0: usize,
    h0: usize,
    /// 正在图上拉的线；没在拉就是 `None`。
    line: Option<Line>,
}

/// 沿着本该水平或竖直的地方拉的线 `from`→`to`（窗口坐标，y 向下）：要再顺时针转多少度才端正。
/// 接近水平的线转到水平，接近竖直的转到竖直，所以总在 ±45° 之内（顺时针为正）。
/// 线太短、量不准时是 `None`。线没有箭头，从哪头拉起结果都一样。
fn straighten(from: (f64, f64), to: (f64, f64)) -> Option<f64> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.hypot(dy) < MIN_LINE {
        return None;
    }
    // 线的方向角：y 向下，所以正好是顺时针；折到 (-90°, 90°]
    let mut theta = dy.atan2(dx).to_degrees();
    if theta > 90.0 {
        theta -= 180.0;
    } else if theta <= -90.0 {
        theta += 180.0;
    }
    // 离水平近的转到水平，离竖直近的转到竖直：偏了多少，就反着转多少
    let off = if theta > 45.0 {
        theta - 90.0
    } else if theta < -45.0 {
        theta + 90.0
    } else {
        theta
    };
    Some(-off)
}

/// 把总共要转的角度（百分之一度）拆成“先转”里最近的一档（[`TURNS`] 里的序号）
/// 与在 ±45° 里的微调（度）。
fn split(total: i32) -> (usize, f64) {
    let t = total.rem_euclid(36_000);
    let turn = ((t + 4_500) / 9_000) as usize % TURNS.len();
    let mut fine = t - turn as i32 * 9_000;
    if fine >= 4_500 {
        fine -= 36_000;
    }
    (turn, f64::from(fine) / 100.0)
}

pub(super) fn open(pic: &Picture) -> Tool {
    let (w0, h0) = (pic.w as usize, pic.h as usize);
    let turns: Vec<&str> = TURNS.iter().map(|&(label, _)| label.tr()).collect();
    let canvases: Vec<&str> = CANVASES.iter().map(|&(label, _)| label.tr()).collect();
    let fills: Vec<&str> = FILLS.iter().map(|&(label, _)| label.tr()).collect();
    let filters: Vec<&str> = Filter::ALL.iter().map(|f| filter_label(*f)).collect();
    // 带透明的图默认补透明，否则补白
    let default_fill = if pic.translucent() { 0 } else { 1 };
    let default_filter = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Bicubic)
        .unwrap_or(0);
    let mut form = Form::new(
        tr("任意角度旋转"),
        vec![
            Field::text(&tr_fmt!("原图  {w0} × {h0} 像素", w0 = w0, h0 = h0)),
            Field::choice(tr("先转"), &turns, 0),
            Field::slider(tr("角度"), -FINE_LIMIT, FINE_LIMIT, 0.1, 0.0, Fmt::Angle),
            Field::choice(tr("画布"), &canvases, 0),
            Field::choice(tr("空白处"), &fills, default_fill),
            Field::choice(tr("算法"), &filters, default_filter),
            Field::Gap,
            Field::check(tr("预览"), true),
            Field::text(""),
            Field::Gap,
            Field::buttons(vec![
                Button::new("reset", tr("重置"), Role::Normal),
                Button::new("ok", tr("旋转"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    let state = State { w0, h0, line: None };
    state.refresh(&mut form);
    Tool::new(form, super::State::Rotate(state))
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => return Outcome::Stay,
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                return match self.op(form) {
                    Some(op) => Outcome::Apply(op),
                    None => Outcome::Stay,
                };
            }
            Event::Button("reset") => {
                form.set_selected(TURN, 0);
                form.set_slider(ANGLE, 0.0);
            }
            Event::Button(_) | Event::Changed(_) => {}
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 表单里现在调出来的旋转。
    fn rotation(form: &Form) -> Rotation {
        let quarter = TURNS[form.selected(TURN).min(TURNS.len() - 1)].1;
        let fine = (form.slider(ANGLE) * 100.0).round() as i32;
        // 加起来归到 (-180°, 180°]：先左转 90° 再右转 30°，就是向左转 60°
        let total = (quarter * 100 + fine).rem_euclid(36_000);
        Rotation {
            centi: if total > 18_000 {
                total - 36_000
            } else {
                total
            },
            extent: CANVASES[form.selected(CANVAS).min(CANVASES.len() - 1)].1,
            fill: FILLS[form.selected(FILL).min(FILLS.len() - 1)].1,
            filter: Filter::ALL[form.selected(FILTER).min(Filter::ALL.len() - 1)],
        }
    }

    /// 能执行的编辑：真的转了一个角度，而且结果的画布不超限度。
    fn op(&self, form: &Form) -> Option<EditOp> {
        let turn = Self::rotation(form);
        let fits = canvas_too_big(turn.canvas((self.w0, self.h0))).is_none();
        (turn.centi != 0 && fits).then(|| turn.op())
    }

    /// 画面上该按什么预览：开着“预览”、而且真的转了一个角度。
    pub(super) fn preview(&self, form: &Form) -> Option<Rotation> {
        let turn = Self::rotation(form);
        (form.checked(PREVIEW) && turn.centi != 0).then_some(turn)
    }

    /// 刷新“结果”一行，按能否执行启用或停用“旋转”，转的角度为零时停用“重置”；
    /// 裁去空角之后没有空白，“空白处”也就用不着了。
    fn refresh(&self, form: &mut Form) {
        let turn = Self::rotation(form);
        let (w, h) = turn.canvas((self.w0, self.h0));
        let (note, ok) = if turn.centi == 0 {
            (HINT.to_string(), false)
        } else if let Some(why) = canvas_too_big((w, h)) {
            (why, false)
        } else {
            (tr_fmt!("结果  {w} × {h} 像素", w = w, h = h), true)
        };
        form.set_text(RESULT, &note);
        form.set_enabled("ok", ok);
        form.set_enabled(
            "reset",
            form.selected(TURN) != 0 || form.slider(ANGLE).abs() > 1e-9,
        );
        form.set_field_enabled(FILL, turn.extent != Extent::Crop);
    }

    /// 在画面上按下左键：从这里开始拉一条线。
    pub(super) fn press(&mut self, p: (f64, f64)) {
        self.line = Some(Line { from: p, to: p });
    }

    /// 眼前的画面已经转了多少（百分之一度）：预览开着，画面上就是转过的样子；预览关着是原图。
    /// 拉的线是画在这个画面上的，量出来的角度要加在它上面。
    fn shown(form: &Form) -> i32 {
        if form.checked(PREVIEW) {
            Self::rotation(form).centi
        } else {
            0
        }
    }

    /// 按着左键移到 `p`：线的终点跟过来，结果行说松手会怎么转；返回是否正在拉线。
    pub(super) fn drag_to(&mut self, p: (f64, f64), form: &mut Form) -> bool {
        let Some(line) = &mut self.line else {
            return false;
        };
        line.to = p;
        let note = match straighten(line.from, line.to) {
            // 眼前已经转过了的，说“再转”；方向与有没有“再”各写成整句，英文的词序不一样
            Some(deg) if deg.abs() >= 0.05 => {
                let angle = format!("{:.1}", deg.abs());
                match (Self::shown(form) != 0, deg > 0.0) {
                    (false, true) => tr_fmt!("松手：向右转 {angle}°", angle = angle),
                    (false, false) => tr_fmt!("松手：向左转 {angle}°", angle = angle),
                    (true, true) => tr_fmt!("松手：再向右转 {angle}°", angle = angle),
                    (true, false) => tr_fmt!("松手：再向左转 {angle}°", angle = angle),
                }
            }
            Some(_) => tr("松手：这条线已经是端正的").to_string(),
            None => HINT.to_string(),
        };
        form.set_text(RESULT, &note);
        true
    }

    /// 松开左键：拉了够长的一条线就按它定角度；返回之前是不是在拉线。
    /// 线是画在眼前的画面上的，所以在眼前已经转的角度上再补转（预览关着时眼前是原图，就从头算）。
    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        let Some(line) = self.line.take() else {
            return false;
        };
        if let Some(deg) = straighten(line.from, line.to) {
            let extra = (deg * 10.0).round() as i32 * 10;
            let (turn, fine) = split(Self::shown(form) + extra);
            form.set_selected(TURN, turn);
            form.set_slider(ANGLE, fine);
        }
        self.refresh(form);
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.line.is_some()
    }

    /// 画出正在拉的线：外面一圈深色保证在什么颜色的图上都看得见，里面一条白线，两头各一个小方块。
    pub(super) fn paint(&self, c: &mut Canvas, em: u32) {
        const SHADOW: u32 = 0xFF000000;
        const LINE: u32 = 0xFFFFFFFF;
        let Some(line) = self.line else {
            return;
        };
        let px = |v: f64| v.round().clamp(-1e6, 1e6) as i32;
        let (a, b) = (
            (px(line.from.0), px(line.from.1)),
            (px(line.to.0), px(line.to.1)),
        );
        let t = (em / 14).max(1) as usize;
        c.line(a, b, 2 * t + 1, SHADOW);
        c.line(a, b, t, LINE);
        for (x, y) in [a, b] {
            for (side, color) in [(4 * t + 3, SHADOW), (2 * t + 1, LINE)] {
                let at = (side / 2) as i32;
                c.fill_rect(x - at, y - at, side, side, color);
            }
        }
    }
}

#[cfg(test)]
mod tests;
