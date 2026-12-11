//! 标注工具：在图上拖出画笔、文字、箭头、形状或马赛克，松手即成为一步可撤销的编辑。
//!
//! 第一批不做图层：每一笔都直接合成进图；面板保持打开，方便连续画几笔。

use pikna_raster::Annotation;
use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, Msg};
use crate::picture::Picture;
use crate::ui::canvas::{blend, Canvas};
use crate::ui::form::{Button, Event, Field, Form, Role};
use crate::ui::text::{Text, TextMask};
use crate::view::View;

// 表单里各字段的位置（第 0 行是说明文字，最后一行是按钮）。
const MODE: usize = 1;
const TEXT: usize = 2;
const COLOR: usize = 3;
const WIDTH: usize = 4;
const FONT_SIZE: usize = 5;
const BLOCK: usize = 6;

const MODES: [Msg; 7] = [
    n_("画笔"),
    n_("文字"),
    n_("直线"),
    n_("箭头"),
    n_("矩形"),
    n_("椭圆"),
    n_("马赛克"),
];
const COLORS: [(Msg, u32); 6] = [
    (n_("红"), 0xFFE5_3935),
    (n_("黄"), 0xFFFD_D835),
    (n_("蓝"), 0xFF1E_88E5),
    (n_("绿"), 0xFF43_A047),
    (n_("白"), 0xFFFF_FFFF),
    (n_("黑"), 0xFF00_0000),
];

/// 指针走出多少个屏幕像素才算开始拖动：轻轻点一下不该落下一笔。
const CLICK_SLOP: f64 = 3.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Pen,
    Text,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Mosaic,
}

/// 正在画面上拖的一笔。端点与笔画都用图像像素坐标保存，视图缩放、平移不影响结果。
#[derive(Clone, Debug)]
enum Drag {
    Pen {
        points: Vec<(f64, f64)>,
        from_screen: (f64, f64),
        live: bool,
    },
    Shape {
        mode: Mode,
        anchor: (f64, f64),
        now: (f64, f64),
        from_screen: (f64, f64),
        live: bool,
    },
    /// 正在摆放的一段文字；蒙版在按下时按最终图像像素栅格化，`now` 是行框左上角的图像坐标。
    Text { mask: TextMask, now: (f64, f64) },
}

pub(super) struct State {
    img: (usize, usize),
    drag: Option<Drag>,
    done: Option<Annotation>,
    /// 文字蒙版专用灰度栅格化器（只用 UI 线程，不进后台编辑线程）。
    text: Box<Text>,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let mode_labels: Vec<&str> = MODES.iter().map(|m| m.tr()).collect();
    let color_labels: Vec<&str> = COLORS.iter().map(|(name, _)| name.tr()).collect();
    let mut form = Form::new(
        tr("标注"),
        vec![
            Field::text(tr("在图上拖动；松手后应用，撤销可退回")),
            Field::choice(tr("工具"), &mode_labels, 3),
            Field::input(tr("文字"), "", 200).with_hint(tr("要写到图上的文字")),
            Field::choice(tr("颜色"), &color_labels, 0),
            Field::number(tr("粗细"), 1, 64, 4, "px"),
            Field::number(tr("字号"), 4, 256, 32, "px"),
            Field::number(tr("马赛克块"), 2, 128, 12, "px"),
            Field::buttons(vec![Button::new("close", tr("关闭"), Role::Cancel)]),
        ],
    );
    form.set_field_hidden(TEXT, true);
    form.set_field_hidden(FONT_SIZE, true);
    form.set_field_hidden(BLOCK, true);
    Tool::new(
        form,
        super::State::Annotate(State {
            img: (pic.w as usize, pic.h as usize),
            drag: None,
            done: None,
            text: Box::new(Text::new_gray()),
        }),
    )
}

fn mode(form: &Form) -> Mode {
    match form.selected(MODE) {
        0 => Mode::Pen,
        1 => Mode::Text,
        2 => Mode::Line,
        3 => Mode::Arrow,
        4 => Mode::Rectangle,
        5 => Mode::Ellipse,
        _ => Mode::Mosaic,
    }
}

fn color(form: &Form) -> u32 {
    COLORS[form.selected(COLOR).min(COLORS.len() - 1)].1
}

fn width(form: &Form) -> usize {
    form.number(WIDTH).clamp(1, 64) as usize
}

fn font_size(form: &Form) -> u32 {
    form.number(FONT_SIZE).clamp(4, 256) as u32
}

fn block(form: &Form) -> usize {
    form.number(BLOCK).clamp(2, 128) as usize
}

/// 两个端点换成 `(左, 上, 宽, 高)`；宽与高包含两个端点所在的像素。
fn rect_between(a: (f64, f64), b: (f64, f64)) -> (f64, f64, f64, f64) {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    (x0, y0, x1 - x0 + 1.0, y1 - y0 + 1.0)
}

/// 马赛克选区换成图像内的一块整数像素；与图像不相交时是 `None`。
fn mosaic_region(
    a: (f64, f64),
    b: (f64, f64),
    img: (usize, usize),
) -> Option<(usize, usize, usize, usize)> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    if x1 < 0.0 || y1 < 0.0 || x0 >= img.0 as f64 || y0 >= img.1 as f64 {
        return None;
    }
    let left = x0.floor().max(0.0) as usize;
    let top = y0.floor().max(0.0) as usize;
    let right = x1.ceil().min(img.0.saturating_sub(1) as f64) as usize;
    let bottom = y1.ceil().min(img.1.saturating_sub(1) as f64) as usize;
    (left <= right && top <= bottom).then_some((left, top, right - left + 1, bottom - top + 1))
}

fn shape_annotation(
    mode: Mode,
    anchor: (f64, f64),
    now: (f64, f64),
    form: &Form,
    img: (usize, usize),
) -> Option<Annotation> {
    match mode {
        Mode::Pen | Mode::Text => None,
        Mode::Line => Some(Annotation::Line {
            from: anchor,
            to: now,
            width: width(form),
            color: color(form),
        }),
        Mode::Arrow => Some(Annotation::Arrow {
            from: anchor,
            to: now,
            width: width(form),
            color: color(form),
        }),
        Mode::Rectangle | Mode::Ellipse => {
            let (x, y, w, h) = rect_between(anchor, now);
            if mode == Mode::Rectangle {
                Some(Annotation::Rectangle {
                    x,
                    y,
                    w,
                    h,
                    width: width(form),
                    color: color(form),
                })
            } else {
                Some(Annotation::Ellipse {
                    x,
                    y,
                    w,
                    h,
                    width: width(form),
                    color: color(form),
                })
            }
        }
        Mode::Mosaic => mosaic_region(anchor, now, img).map(|(x, y, w, h)| Annotation::Mosaic {
            x,
            y,
            w,
            h,
            block: block(form),
        }),
    }
}

/// 把行框左上角在 `at` 的文字蒙版换成图像里的标注；完全落在图外时是 `None`。
fn text_annotation(
    mask: TextMask,
    at: (f64, f64),
    color: u32,
    img: (usize, usize),
) -> Option<Annotation> {
    let x = at.0.round() as i32 + mask.x;
    let y = at.1.round() as i32 + mask.y;
    let (right, bottom) = (x as i64 + mask.w as i64, y as i64 + mask.h as i64);
    if right <= 0 || bottom <= 0 || x >= img.0 as i32 || y >= img.1 as i32 {
        return None;
    }
    Some(Annotation::Mask {
        x,
        y,
        w: mask.w,
        h: mask.h,
        coverage: mask.coverage,
        color,
    })
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        if let Event::Changed(MODE) = ev {
            let m = mode(form);
            form.set_field_hidden(TEXT, m != Mode::Text);
            form.set_field_hidden(FONT_SIZE, m != Mode::Text);
            form.set_field_hidden(WIDTH, matches!(m, Mode::Text | Mode::Mosaic));
            form.set_field_hidden(BLOCK, m != Mode::Mosaic);
            if m == Mode::Text {
                form.focus_on(TEXT);
            }
        }
        match ev {
            Event::Cancel | Event::Button("close") => Outcome::Close,
            _ => Outcome::Stay,
        }
    }

    /// 在画面上按下鼠标左键：按此刻选的工具开始一笔。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &Form) {
        let at = view.to_image(p);
        self.done = None;
        self.drag = match mode(form) {
            Mode::Pen => Some(Drag::Pen {
                points: vec![at],
                from_screen: p,
                live: false,
            }),
            Mode::Text => self
                .text
                .mask(form.input(TEXT), font_size(form))
                .map(|mask| Drag::Text { mask, now: at }),
            shape => Some(Drag::Shape {
                mode: shape,
                anchor: at,
                now: at,
                from_screen: p,
                live: false,
            }),
        };
    }

    /// 拖动中：更新预览。返回是否正在拖。
    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View) -> bool {
        let at = view.to_image(p);
        match &mut self.drag {
            Some(Drag::Pen {
                points,
                from_screen,
                live,
            }) => {
                if *live || (p.0 - from_screen.0).hypot(p.1 - from_screen.1) > CLICK_SLOP {
                    *live = true;
                    // 屏幕上不到半个像素的变化看不出来，不存进笔画：长笔画才不会白白变大
                    let step = 0.5 / view.zoom.max(0.01);
                    if points
                        .last()
                        .is_none_or(|q| (q.0 - at.0).hypot(q.1 - at.1) >= step)
                    {
                        points.push(at);
                    }
                }
                true
            }
            Some(Drag::Shape {
                now,
                from_screen,
                live,
                ..
            }) => {
                *now = at;
                if (p.0 - from_screen.0).hypot(p.1 - from_screen.1) > CLICK_SLOP {
                    *live = true;
                }
                true
            }
            Some(Drag::Text { now, .. }) => {
                *now = at;
                true
            }
            None => false,
        }
    }

    /// 松开鼠标：真正拖过就生成一笔；轻轻点一下什么也不做。返回是否结束了一次拖动。
    pub(super) fn release(&mut self, form: &Form) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let ann = match drag {
            Drag::Pen { points, live, .. } if live => Some(Annotation::Pen {
                points,
                width: width(form),
                color: color(form),
            }),
            Drag::Shape {
                mode,
                anchor,
                now,
                live,
                ..
            } if live => shape_annotation(mode, anchor, now, form, self.img),
            Drag::Text { mask, now } => text_annotation(mask, now, color(form), self.img),
            _ => None,
        };
        if let Some(ann) = ann {
            self.done = Some(ann);
        }
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// 取出松手生成的那笔（只取一次）。面板不因此关闭。
    pub(super) fn take_done(&mut self) -> Option<EditOp> {
        self.done.take().map(EditOp::Annotate)
    }

    /// 指针在画面上就是十字：哪里都能落笔。
    pub(super) fn cursor(&self) -> CursorIcon {
        CursorIcon::Crosshair
    }

    /// 画正在拖的这一笔。预览只求形状与位置清楚；最终的抗锯齿像素由 `pikna-raster` 画。
    pub(super) fn paint(&self, c: &mut Canvas, view: &View, form: &Form) {
        let Some(drag) = &self.drag else {
            return;
        };
        let color = color(form);
        let thick = ((width(form) as f64) * view.zoom).max(1.0).round() as usize;
        let xy = |p: (f64, f64)| {
            (
                (view.ox + p.0 * view.zoom).round() as i32,
                (view.oy + p.1 * view.zoom).round() as i32,
            )
        };
        match drag {
            Drag::Pen { points, live, .. } if *live => {
                for pair in points.windows(2) {
                    c.line(xy(pair[0]), xy(pair[1]), thick, color);
                }
            }
            Drag::Shape {
                mode,
                anchor,
                now,
                live,
                ..
            } if *live => match mode {
                Mode::Pen | Mode::Text => {}
                Mode::Line | Mode::Arrow => {
                    c.line(xy(*anchor), xy(*now), thick, color);
                    if *mode == Mode::Arrow {
                        paint_arrow_head(c, xy(*anchor), xy(*now), thick, color);
                    }
                }
                Mode::Rectangle | Mode::Ellipse | Mode::Mosaic => {
                    paint_region_preview(c, view, *mode, *anchor, *now, thick, color);
                }
            },
            Drag::Text { mask, now } => paint_text_preview(c, view, mask, *now, color),
            _ => {}
        }
    }
}

/// 文字预览：最终蒙版按视图缩放做最近邻放大/缩小。只画窗口里看得见的部分，
/// 不为巨大的缩放比例另建一份完整蒙版。
fn paint_text_preview(c: &mut Canvas, view: &View, mask: &TextMask, at: (f64, f64), color: u32) {
    let zoom = view.zoom.max(0.01);
    let x0 = (view.ox + (at.0 + mask.x as f64) * zoom).round() as i32;
    let y0 = (view.oy + (at.1 + mask.y as f64) * zoom).round() as i32;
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

/// 箭头的两翼（预览用；最终像素由 raster 的统一箭头画）。
fn paint_arrow_head(c: &mut Canvas, from: (i32, i32), to: (i32, i32), thick: usize, color: u32) {
    let (dx, dy) = (from.0 - to.0, from.1 - to.1);
    let len = ((dx * dx + dy * dy) as f64).sqrt();
    if len < 1.0 {
        return;
    }
    let head = (thick as f64 * 3.0 + 6.0).min(len * 0.6);
    let ux = dx as f64 / len;
    let uy = dy as f64 / len;
    let px = -uy * head * 0.5;
    let py = ux * head * 0.5;
    let base = (to.0 as f64 + ux * head, to.1 as f64 + uy * head);
    for sign in [-1.0, 1.0] {
        c.line(
            to,
            (
                (base.0 + px * sign).round() as i32,
                (base.1 + py * sign).round() as i32,
            ),
            thick,
            color,
        );
    }
}

/// 矩形、椭圆与马赛克选区的预览。矩形画边框，椭圆用折线近似，马赛克再铺一层半透明色。
fn paint_region_preview(
    c: &mut Canvas,
    view: &View,
    mode: Mode,
    anchor: (f64, f64),
    now: (f64, f64),
    thick: usize,
    color: u32,
) {
    let (x, y, w, h) = rect_between(anchor, now);
    let sx = |v: f64| (view.ox + v * view.zoom).round() as i32;
    let sy = |v: f64| (view.oy + v * view.zoom).round() as i32;
    let (x0, y0) = (sx(x), sy(y));
    // 右、下两端点也算入选区，预览框落到下一个像素边界
    let (x1, y1) = (sx(x + w), sy(y + h));
    let (rw, rh) = (
        (x1 - x0).abs().max(1) as usize,
        (y1 - y0).abs().max(1) as usize,
    );
    let (x, y) = (x0.min(x1), y0.min(y1));
    if mode == Mode::Mosaic {
        c.fill_rect(x, y, rw, rh, 0x40FF_FFFF);
    }
    let edge = thick.max(1);
    if mode != Mode::Ellipse {
        c.fill_rect(x, y, rw, edge, color);
        c.fill_rect(x, y + rh as i32 - edge as i32, rw, edge, color);
        c.fill_rect(x, y, edge, rh, color);
        c.fill_rect(x + rw as i32 - edge as i32, y, edge, rh, color);
    }
    if mode == Mode::Ellipse {
        let n = 48;
        let mut prev = None;
        for i in 0..=n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            let p = (
                x + rw as i32 / 2 + (a.cos() * rw as f64 / 2.0).round() as i32,
                y + rh as i32 / 2 + (a.sin() * rh as f64 / 2.0).round() as i32,
            );
            if let Some(q) = prev {
                c.line(q, p, thick, color);
            }
            prev = Some(p);
        }
    }
}

#[cfg(test)]
mod tests;
