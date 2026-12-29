//! 扩展画布工具：四边各填加几个像素、新增的部分怎么填；也可以一键补成常见的宽高比。

use pikna_raster::Fill;

use super::{Outcome, Tool};
use crate::edit::{canvas_too_big, ratio_margins, EditOp, MAX_SIDE};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::ui::form::{Button, Event, Field, Form, Role};

// 表单里各字段的位置（第 0 行是“原图尺寸”说明，第 6 行是补成比例的按钮）。
const TOP: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;
const RIGHT: usize = 4;
const EVEN: usize = 5;
const FILL: usize = 7;
const RESULT: usize = 8;

/// 四条边的字段，依次是上、下、左、右。
const SIDES: [usize; 4] = [TOP, BOTTOM, LEFT, RIGHT];

/// 补成比例的按钮：（按钮编号，文字，宽，高）。
const RATIOS: [(&str, &str, usize, usize); 4] = [
    ("r11", "1:1", 1, 1),
    ("r43", "4:3", 4, 3),
    ("r32", "3:2", 3, 2),
    ("r169", "16:9", 16, 9),
];

/// 新增部分的填法：（选项上的文字，填充）。任意角度旋转转出来的空白也用这几种。
pub(super) const FILLS: [(Msg, Fill); 5] = [
    (n_("透明"), Fill::TRANSPARENT),
    (n_("白色"), Fill::WHITE),
    (n_("黑色"), Fill::BLACK),
    (n_("灰色"), Fill::GRAY),
    (n_("边缘延伸"), Fill::Edge),
];

pub(super) struct State {
    /// 原图尺寸。
    w0: usize,
    h0: usize,
    /// 刚点的比例按钮：按它算出来四边都不用加（图本来就是这个比例）时，结果行这样告诉用户。
    already: Option<&'static str>,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let (w0, h0) = (pic.w as usize, pic.h as usize);
    let ratios = RATIOS
        .iter()
        .map(|&(id, label, _, _)| Button::new(id, label, Role::Normal))
        .collect();
    let fills: Vec<&str> = FILLS.iter().map(|&(label, _)| label.tr()).collect();
    // 带透明的图默认补透明，否则补白
    let default_fill = if pic.translucent() { 0 } else { 1 };
    let side = |label| Field::number(label, 0, MAX_SIDE as i64, 0, "px");
    let mut form = Form::new(
        tr("扩展画布"),
        vec![
            Field::text(&tr_fmt!("原图  {w0} × {h0} 像素", w0 = w0, h0 = h0)),
            side(tr("上")),
            side(tr("下")),
            side(tr("左")),
            side(tr("右")),
            Field::check(tr("四边相同"), false),
            Field::buttons(ratios),
            Field::choice(tr("新增部分"), &fills, default_fill),
            Field::text(""),
            Field::buttons(vec![
                Button::new("ok", tr("扩展"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    let state = State {
        w0,
        h0,
        already: None,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Expand(state))
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        self.already = None;
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => return Outcome::Stay,
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                return match self.op(form) {
                    Some(op) => Outcome::Apply(op),
                    None => Outcome::Stay,
                };
            }
            Event::Button(id) => {
                if let Some(&(_, label, a, b)) = RATIOS.iter().find(|&&(r, ..)| r == id) {
                    let (left, top, right, bottom) = ratio_margins((self.w0, self.h0), (a, b));
                    for (field, v) in [(LEFT, left), (TOP, top), (RIGHT, right), (BOTTOM, bottom)] {
                        form.set_number(field, v as i64);
                    }
                    // 四边不再一样了，“四边相同”随之取消
                    form.set_checked(EVEN, false);
                    self.already = (left + top + right + bottom == 0).then_some(label);
                }
            }
            Event::Changed(i) => Self::follow(form, i),
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 勾着“四边相同”时，一条边变了另外三条跟着变；刚勾上时取目前最大的那条。
    fn follow(form: &mut Form, changed: usize) {
        if !form.checked(EVEN) {
            return;
        }
        let value = match changed {
            EVEN => SIDES.iter().map(|&s| form.number(s)).max().unwrap_or(0),
            side if SIDES.contains(&side) => form.number(side),
            _ => return,
        };
        for side in SIDES {
            form.set_number(side, value);
        }
    }

    /// 表单里的四条边：（左，上，右，下）。
    fn margins(form: &Form) -> (usize, usize, usize, usize) {
        let get = |field| form.number(field).max(0) as usize;
        (get(LEFT), get(TOP), get(RIGHT), get(BOTTOM))
    }

    /// 加完之后的尺寸。
    fn target(&self, form: &Form) -> (usize, usize) {
        let (left, top, right, bottom) = Self::margins(form);
        (left + self.w0 + right, top + self.h0 + bottom)
    }

    /// 尺寸在限度之内吗；不在的话说明哪里超了。
    fn too_big(size: (usize, usize)) -> Option<String> {
        canvas_too_big(size)
    }

    /// 能执行的编辑：加得了、而且真的加了边。
    fn op(&self, form: &Form) -> Option<EditOp> {
        let (left, top, right, bottom) = Self::margins(form);
        let nothing = left + top + right + bottom == 0;
        (!nothing && Self::too_big(self.target(form)).is_none()).then(|| EditOp::Expand {
            left,
            top,
            right,
            bottom,
            fill: FILLS[form.selected(FILL).min(FILLS.len() - 1)].1,
        })
    }

    /// 刷新“结果”一行，并按能否执行启用或停用“扩展”按钮。
    fn refresh(&self, form: &mut Form) {
        let (left, top, right, bottom) = Self::margins(form);
        let (w, h) = self.target(form);
        let (note, ok) = if let Some(why) = Self::too_big((w, h)) {
            (why, false)
        } else if left + top + right + bottom == 0 {
            let note = match self.already {
                Some(label) => tr_fmt!("已经是 {label}，不用再加", label = label),
                None => tr("在上面填要加的边，或点一个比例").to_string(),
            };
            (note, false)
        } else {
            (tr_fmt!("结果  {w} × {h} 像素", w = w, h = h), true)
        };
        form.set_text(RESULT, &note);
        form.set_enabled("ok", ok);
    }
}

#[cfg(test)]
mod tests;
