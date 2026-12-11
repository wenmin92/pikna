//! 文字水印：单行文字按九宫格位置叠到整张图上，应用后是一步普通可撤销的编辑。
//!
//! 面板开着时只在画面上预览；位置不写死成坐标，真正应用时每一帧按自己的尺寸计算。

use pikna_raster::{watermark_offset, TextWatermark, WatermarkPos};

use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, Msg};
use crate::picture::Picture;
use crate::ui::canvas::{blend, Canvas};
use crate::ui::form::{Button, Event, Field, Form, Role};
use crate::ui::text::{Text, TextMask};
use crate::view::View;

// 表单里各字段的位置（第 0 行是说明文字，倒数第二行是状态，最后一行是按钮）。
const TEXT: usize = 1;
const FONT_SIZE: usize = 2;
const COLOR: usize = 3;
const OPACITY: usize = 4;
const POSITION: usize = 5;
const MARGIN: usize = 6;
const NOTE: usize = 7;

const COLORS: [(Msg, u32); 6] = [
    (n_("红"), 0xFFE5_3935),
    (n_("黄"), 0xFFFD_D835),
    (n_("蓝"), 0xFF1E_88E5),
    (n_("绿"), 0xFF43_A047),
    (n_("白"), 0xFFFF_FFFF),
    (n_("黑"), 0xFF00_0000),
];
const POSITIONS: [(Msg, WatermarkPos); 9] = [
    (n_("左上"), WatermarkPos::TopLeft),
    (n_("上"), WatermarkPos::Top),
    (n_("右上"), WatermarkPos::TopRight),
    (n_("左"), WatermarkPos::Left),
    (n_("居中"), WatermarkPos::Center),
    (n_("右"), WatermarkPos::Right),
    (n_("左下"), WatermarkPos::BottomLeft),
    (n_("下"), WatermarkPos::Bottom),
    (n_("右下"), WatermarkPos::BottomRight),
];

pub(super) struct State {
    /// 预览时按首帧尺寸定位；真正应用时仍由 `EditOp::Watermark` 逐帧计算。
    img: (usize, usize),
    /// 文字蒙版专用灰度栅格化器（只用 UI 线程，不进后台编辑线程）。
    text: Box<Text>,
    /// 当前输入栅格化并裁掉全透明边后的蒙版；空文字或没有字体时是 `None`。
    mask: Option<TextMask>,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let color_labels: Vec<&str> = COLORS.iter().map(|(name, _)| name.tr()).collect();
    let position_labels: Vec<&str> = POSITIONS.iter().map(|(name, _)| name.tr()).collect();
    let mut form = Form::new(
        tr("文字水印"),
        vec![
            Field::text(tr("单行文字；应用后成为一步编辑，撤销可退回")),
            Field::input(tr("文字"), "", 200).with_hint(tr("要写到图上的文字")),
            Field::number(tr("字号"), 4, 256, 32, "px"),
            Field::choice(tr("颜色"), &color_labels, 4),
            Field::number(tr("不透明度"), 1, 100, 40, "%"),
            Field::choice(tr("位置"), &position_labels, 8),
            Field::number(tr("边距"), 0, 4096, 16, "px"),
            Field::text(""),
            Field::buttons(vec![
                Button::new("ok", tr("应用"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    form.focus_on(TEXT);
    let mut state = State {
        img: (pic.w as usize, pic.h as usize),
        text: Box::new(Text::new_gray()),
        mask: None,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Watermark(state))
}

fn font_size(form: &Form) -> u32 {
    form.number(FONT_SIZE).clamp(4, 256) as u32
}

fn color(form: &Form) -> u32 {
    COLORS[form.selected(COLOR).min(COLORS.len() - 1)].1
}

fn opacity(form: &Form) -> u8 {
    form.number(OPACITY).clamp(1, 100) as u8
}

fn position(form: &Form) -> WatermarkPos {
    POSITIONS[form.selected(POSITION).min(POSITIONS.len() - 1)].1
}

fn margin(form: &Form) -> i32 {
    form.number(MARGIN).clamp(0, 4096) as i32
}

/// 裁掉蒙版四边全透明的行与列：九宫格的位置按看得见的墨迹算，行框里的空白不占边距。
fn trim_mask(mask: TextMask) -> Option<TextMask> {
    if mask.coverage.len() < mask.w.saturating_mul(mask.h) || mask.w == 0 || mask.h == 0 {
        return None;
    }
    let row_used = |y: usize| (0..mask.w).any(|x| mask.coverage[y * mask.w + x] != 0);
    let col_used = |x: usize| (0..mask.h).any(|y| mask.coverage[y * mask.w + x] != 0);
    let top = (0..mask.h).find(|&y| row_used(y))?;
    let bottom = (top..mask.h).rev().find(|&y| row_used(y))?;
    let left = (0..mask.w).find(|&x| col_used(x))?;
    let right = (left..mask.w).rev().find(|&x| col_used(x))?;
    let (w, h) = (right - left + 1, bottom - top + 1);
    let mut coverage = Vec::with_capacity(w * h);
    for y in top..=bottom {
        let row = y * mask.w + left;
        coverage.extend_from_slice(&mask.coverage[row..row + w]);
    }
    Some(TextMask {
        x: 0,
        y: 0,
        w,
        h,
        coverage,
    })
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                return match self.op(form) {
                    Some(op) => Outcome::Apply(op),
                    None => Outcome::Stay,
                }
            }
            Event::None => {}
            Event::Button(_) => {}
            Event::Changed(_) => {}
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 当前表单对应的编辑；空文字与画不出字时没有。
    fn op(&mut self, form: &Form) -> Option<EditOp> {
        let mask = self.mask.clone()?;
        Some(EditOp::Watermark(TextWatermark {
            w: mask.w,
            h: mask.h,
            coverage: mask.coverage,
            color: color(form),
            opacity: opacity(form),
            pos: position(form),
            margin: margin(form),
        }))
    }

    /// 重新栅格化文字，并按能不能应用更新状态行与按钮。
    fn refresh(&mut self, form: &mut Form) {
        self.mask = self
            .text
            .mask(form.input(TEXT), font_size(form))
            .and_then(trim_mask);
        let has_text = form
            .input(TEXT)
            .chars()
            .any(|c| !c.is_control() && !c.is_whitespace());
        let note = if !has_text {
            tr("输入要写到图上的文字")
        } else if self.mask.is_none() {
            tr("没有可用的字体，文字画不出来")
        } else {
            tr("画面上是当前效果的预览")
        };
        form.set_text(NOTE, note);
        form.set_enabled("ok", self.mask.is_some());
    }

    /// 画面上的预览：按首帧尺寸定位，缩放用最近邻近似；最终像素由后台编辑逐帧合成。
    pub(super) fn paint(&self, c: &mut Canvas, view: &View, form: &Form) {
        let Some(mask) = &self.mask else { return };
        let (x, y) = watermark_offset(self.img, (mask.w, mask.h), position(form), margin(form));
        let zoom = view.zoom.max(0.01);
        let x0 = (view.ox + x as f64 * zoom).round() as i32;
        let y0 = (view.oy + y as f64 * zoom).round() as i32;
        let alpha = ((color(form) >> 24) * u32::from(opacity(form)) + 50) / 100;
        let color = (color(form) & 0x00FF_FFFF) | (alpha.min(255) << 24);
        if (zoom - 1.0).abs() < f64::EPSILON {
            c.blit_mask(x0, y0, mask.w, mask.h, &mask.coverage, color);
            return;
        }
        let sw = (mask.w as f64 * zoom).round().max(1.0) as i32;
        let sh = (mask.h as f64 * zoom).round().max(1.0) as i32;
        let (cx0, cy0) = (x0.max(0), y0.max(0));
        let (cx1, cy1) = ((x0 + sw).min(c.w as i32), (y0 + sh).min(c.h as i32));
        if cx0 >= cx1 || cy0 >= cy1 {
            return;
        }
        for sy in cy0..cy1 {
            let my = (((sy - y0) as f64 / zoom).floor() as usize).min(mask.h - 1);
            for sx in cx0..cx1 {
                let mx = (((sx - x0) as f64 / zoom).floor() as usize).min(mask.w - 1);
                let cov = mask.coverage[my * mask.w + mx] as u32;
                if cov != 0 {
                    let i = sy as usize * c.w + sx as usize;
                    c.buf[i] = blend(c.buf[i], color, cov);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
