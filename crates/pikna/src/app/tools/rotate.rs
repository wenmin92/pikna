//! 任意角度旋转工具：先按 90° 的倍数转到大致的方向，再用滑块在 ±45° 里微调（拉直歪了的照片），
//! 选画布怎么定、转出来的空白怎么填、取样用哪种算法。参数一动，画面上就实时显示转过的样子
//! （见 [`super::preview`]），按“旋转”才真正动手。

use pikna_raster::{rotated_size, Extent, Fill, Filter};

use super::expand::FILLS;
use super::{Outcome, Tool};
use crate::edit::{canvas_too_big, EditOp};
use crate::picture::Picture;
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
const TURNS: [(&str, i32); 4] = [("不转", 0), ("右 90°", 90), ("180°", 180), ("左 90°", 270)];

/// 画布：（选项上的文字，画布怎么定）。
const CANVASES: [(&str, Extent); 3] = [
    ("扩大", Extent::Expand),
    ("不变", Extent::Keep),
    ("裁去空角", Extent::Crop),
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

pub(super) struct State {
    /// 原图尺寸。
    w0: usize,
    h0: usize,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let (w0, h0) = (pic.w as usize, pic.h as usize);
    let turns: Vec<&str> = TURNS.iter().map(|&(label, _)| label).collect();
    let canvases: Vec<&str> = CANVASES.iter().map(|&(label, _)| label).collect();
    let fills: Vec<&str> = FILLS.iter().map(|&(label, _)| label).collect();
    let filters: Vec<&str> = Filter::ALL.iter().map(|f| f.label()).collect();
    // 带透明的图默认补透明，否则补白
    let default_fill = if pic.translucent() { 0 } else { 1 };
    let default_filter = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Bicubic)
        .unwrap_or(0);
    let mut form = Form::new(
        "任意角度旋转",
        vec![
            Field::text(&format!("原图  {w0} × {h0} 像素")),
            Field::choice("先转", &turns, 0),
            Field::slider("角度", -FINE_LIMIT, FINE_LIMIT, 0.1, 0.0, Fmt::Angle),
            Field::choice("画布", &canvases, 0),
            Field::choice("空白处", &fills, default_fill),
            Field::choice("算法", &filters, default_filter),
            Field::Gap,
            Field::check("预览", true),
            Field::text(""),
            Field::Gap,
            Field::buttons(vec![
                Button::new("reset", "重置", Role::Normal),
                Button::new("ok", "旋转", Role::Primary),
                Button::new("cancel", "取消", Role::Cancel),
            ]),
        ],
    );
    let state = State { w0, h0 };
    state.refresh(&mut form);
    Tool::new(form, super::State::Rotate(state))
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None => return Outcome::Stay,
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
            ("拖动角度，或选一个方向".to_string(), false)
        } else if let Some(why) = canvas_too_big((w, h)) {
            (why, false)
        } else {
            (format!("结果  {w} × {h} 像素"), true)
        };
        form.set_text(RESULT, &note);
        form.set_enabled("ok", ok);
        form.set_enabled(
            "reset",
            form.selected(TURN) != 0 || form.slider(ANGLE).abs() > 1e-9,
        );
        form.set_field_enabled(FILL, turn.extent != Extent::Crop);
    }
}

#[cfg(test)]
mod tests;
