//! 标注工具：在图上拖出画笔、文字、箭头、形状或马赛克，松手即成为一步可撤销的编辑。
//!
//! 第一批不做图层：每一笔都直接合成进图；面板保持打开，方便连续画几笔。

use pikna_raster::Annotation;
use winit::window::CursorIcon;

use super::watermark::{COLORS, CUSTOM, DEFAULT_CUSTOM};
use super::{Outcome, Tool};
use pikna_raster::{mosaic_region, rect_between};

use crate::edit::EditOp;
use crate::i18n::{n_, tr, Msg};
use crate::picture::Picture;
use crate::ui::canvas::{blend, Canvas};
use crate::ui::form::{self, Button, Event, Field, Form, Role};
use crate::ui::text::{Text, TextMask};
use crate::view::View;

// 表单里各字段的位置（第 0 行是说明文字，最后一行是按钮）。
const MODE: usize = 1;
const TEXT: usize = 2;
const COLOR: usize = 3;
const HEXC: usize = 4;
const WIDTH: usize = 5;
const FONT_SIZE: usize = 6;
const OUTLINE: usize = 7;
const BLOCK: usize = 8;

const MODES: [Msg; 7] = [
    n_("画笔"),
    n_("文字"),
    n_("直线"),
    n_("箭头"),
    n_("矩形"),
    n_("椭圆"),
    n_("马赛克"),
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
    /// `spread` 是蒙版按描边半径膨胀出的覆盖率（描边预览与落笔共用一份，半径随字号）。
    Text {
        mask: TextMask,
        spread: Vec<u8>,
        /// 栅格化那一刻定的描边半径（随字号）：松手时面板里的字号可能又变过，
        /// 描边得跟真正画出来的这份蒙版走，不跟面板走。
        radius: usize,
        now: (f64, f64),
    },
}

pub(super) struct State {
    img: (usize, usize),
    drag: Option<Drag>,
    done: Option<Annotation>,
    /// Last valid custom color: half-typed hex input must not clobber it.
    custom: u32,
    /// 文字蒙版专用灰度栅格化器（只用 UI 线程，不进后台编辑线程）。
    text: Box<Text>,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let mode_labels: Vec<&str> = MODES.iter().map(|m| m.tr()).collect();
    let mut color_labels: Vec<&str> = COLORS.iter().map(|(name, _)| name.tr()).collect();
    color_labels.push(tr("自定义"));
    let mut form = Form::new(
        tr("标注"),
        vec![
            Field::text(tr("在图上拖动；松手后应用，撤销可退回")),
            Field::choice(tr("工具"), &mode_labels, 3),
            Field::input(tr("文字"), "", 200).with_hint(tr("要写到图上的文字，\\n 换行")),
            Field::choice(tr("颜色"), &color_labels, 0),
            Field::input(tr("自定义颜色"), &super::hex_digits_of(DEFAULT_CUSTOM), 7)
                .with_hint(tr("六位十六进制，如 ff8800")),
            Field::number(tr("粗细"), 1, 64, 4, "px"),
            Field::number(tr("字号"), 4, 256, 32, "px"),
            Field::choice(tr("描边"), &[tr("无"), tr("自动")], 1),
            Field::number(tr("马赛克块"), 2, 128, 12, "px"),
            Field::buttons(vec![Button::new("close", tr("关闭"), Role::Cancel)]),
        ],
    );
    form.set_field_hidden(TEXT, true);
    form.set_field_hidden(HEXC, true);
    form.set_field_hidden(FONT_SIZE, true);
    form.set_field_hidden(OUTLINE, true);
    form.set_field_hidden(BLOCK, true);
    Tool::new(
        form,
        super::State::Annotate(State {
            img: (pic.w as usize, pic.h as usize),
            drag: None,
            done: None,
            custom: DEFAULT_CUSTOM,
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

/// 说明行的日常内容；给出过反馈（画不了、没画上）之后，下一笔开始时恢复成它。
fn note_default() -> &'static str {
    tr("在图上拖动；松手后应用，撤销可退回")
}

/// 这一笔（形状类）是否完全落在图外：外接矩形与图毫不相交时，画出来也什么都看不见。
/// 直线与箭头的斜着擦边会漏报（外接矩形沾到图、线段却没进图），但绝不会错报。
fn fully_outside(anchor: (f64, f64), now: (f64, f64), img: (usize, usize)) -> bool {
    let (x0, x1) = (anchor.0.min(now.0), anchor.0.max(now.0));
    let (y0, y1) = (anchor.1.min(now.1), anchor.1.max(now.1));
    x1 < 0.0 || y1 < 0.0 || x0 >= img.0 as f64 || y0 >= img.1 as f64
}

fn color(form: &Form, custom: u32) -> u32 {
    if form.selected(COLOR) == CUSTOM {
        custom
    } else {
        COLORS[form.selected(COLOR).min(COLORS.len() - 1)].1
    }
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

/// 描边半径随字号走：32 像素的字配 2 像素的边，小字至少 1。
fn outline_radius(font_size: u32) -> usize {
    (font_size as usize / 16).max(1)
}

/// 「自动」描边色：字亮描黑、字暗描白——按感知亮度站对立面，什么底都立得住。
fn auto_outline(color: u32) -> u32 {
    let r = (color >> 16) & 255;
    let g = (color >> 8) & 255;
    let b = color & 255;
    if (r * 299 + g * 587 + b * 114) / 1000 > 128 {
        0xFF00_0000
    } else {
        0xFFFF_FFFF
    }
}

/// 面板里描边选的是「自动」时这笔该有的描边色；选「无」是 `None`。
fn outline_of(form: &Form, custom: u32) -> Option<u32> {
    (form.selected(OUTLINE) == 1).then(|| auto_outline(color(form, custom)))
}

/// 文字栅格化连同描边的膨胀蒙版一起出：预览与落笔用的是同一份。
fn rasterize(text: &mut Text, input: &str, font_size: u32) -> Option<(TextMask, Vec<u8>, usize)> {
    let mask = text.mask(&crate::ui::text::unescape_newlines(input), font_size)?;
    let radius = outline_radius(font_size);
    let spread = pikna_raster::dilated(&mask.coverage, mask.w, mask.h, radius);
    Some((mask, spread, radius))
}

fn shape_annotation(
    mode: Mode,
    anchor: (f64, f64),
    now: (f64, f64),
    form: &Form,
    custom: u32,
    img: (usize, usize),
) -> Option<Annotation> {
    match mode {
        Mode::Pen | Mode::Text => None,
        Mode::Line => Some(Annotation::Line {
            from: anchor,
            to: now,
            width: width(form),
            color: color(form, custom),
        }),
        Mode::Arrow => Some(Annotation::Arrow {
            from: anchor,
            to: now,
            width: width(form),
            color: color(form, custom),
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
                    color: color(form, custom),
                })
            } else {
                Some(Annotation::Ellipse {
                    x,
                    y,
                    w,
                    h,
                    width: width(form),
                    color: color(form, custom),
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
    outline: Option<(u32, usize)>,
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
        outline,
    })
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        if let Event::Changed(MODE) = ev {
            let m = mode(form);
            form.set_field_hidden(TEXT, m != Mode::Text);
            form.set_field_hidden(FONT_SIZE, m != Mode::Text);
            form.set_field_hidden(OUTLINE, m != Mode::Text);
            form.set_field_hidden(WIDTH, matches!(m, Mode::Text | Mode::Mosaic));
            form.set_field_hidden(BLOCK, m != Mode::Mosaic);
            form.set_text(0, note_default());
            if m == Mode::Text {
                form.focus_on(TEXT);
            }
        }
        if let Event::Changed(COLOR) = ev {
            form.set_field_hidden(HEXC, form.selected(COLOR) != CUSTOM);
        }
        if let Event::Changed(HEXC) = ev {
            // Lenient: only valid hex updates the custom color; half-typed input
            // leaves the last valid one in place (and the strokes it colors).
            if let Some(parsed) = super::parse_hex_color(form.input(HEXC)) {
                self.custom = parsed;
            }
        }
        // 文字拖到一半改内容或字号：蒙版按新输入重栅格化，预览与落笔都跟着新参数走
        //（其余工具的参数本来就在画预览时现读，只有文字的蒙版是按下那一刻烤出来的）。
        // 栅格化不出来（清空成了空串之类）留着上一份，这一笔不至于半路蒸发。
        if matches!(ev, Event::Changed(TEXT) | Event::Changed(FONT_SIZE)) {
            if let Some(Drag::Text {
                mask,
                spread,
                radius,
                ..
            }) = &mut self.drag
            {
                if let Some((m, s, r)) =
                    rasterize(&mut self.text, form.input(TEXT), font_size(form))
                {
                    *mask = m;
                    *spread = s;
                    *radius = r;
                }
            }
        }
        match ev {
            Event::Cancel | Event::Button("close") => Outcome::Close,
            _ => Outcome::Stay,
        }
    }

    /// 在画面上按下鼠标左键：按此刻选的工具开始一笔。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &mut Form) {
        let at = view.to_image(p);
        self.done = None;
        self.drag = match mode(form) {
            Mode::Pen => Some(Drag::Pen {
                points: vec![at],
                from_screen: p,
                live: false,
            }),
            Mode::Text => {
                let input = form.input(TEXT);
                match rasterize(&mut self.text, input, font_size(form)) {
                    Some((mask, spread, radius)) => Some(Drag::Text {
                        mask,
                        spread,
                        radius,
                        now: at,
                    }),
                    None => {
                        // 什么也不画又不说话，就成了“按了没反应”：按原因在说明行交代一句
                        let has_text = input.chars().any(|c| !c.is_control() && !c.is_whitespace());
                        let note = if has_text {
                            tr("没有可用的字体，文字画不出来")
                        } else {
                            tr("输入要写到图上的文字")
                        };
                        form.set_text(0, note);
                        None
                    }
                }
            }
            shape => Some(Drag::Shape {
                mode: shape,
                anchor: at,
                now: at,
                from_screen: p,
                live: false,
            }),
        };
        if self.drag.is_some() {
            form.set_text(0, note_default());
        }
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
    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let custom = self.custom;
        let mut lost_outside = false;
        let ann = match drag {
            Drag::Pen { points, live, .. } if live => Some(Annotation::Pen {
                points,
                width: width(form),
                color: color(form, custom),
            }),
            Drag::Shape {
                mode,
                anchor,
                now,
                live,
                ..
            } if live => {
                if fully_outside(anchor, now, self.img) {
                    lost_outside = true;
                    None
                } else {
                    shape_annotation(mode, anchor, now, form, custom, self.img)
                }
            }
            Drag::Text {
                mask, now, radius, ..
            } => {
                let edge = outline_of(form, custom).map(|c| (c, radius));
                let ann = text_annotation(mask, now, color(form, custom), edge, self.img);
                lost_outside = ann.is_none();
                ann
            }
            _ => None,
        };
        if let Some(ann) = ann {
            self.done = Some(ann);
        } else if lost_outside {
            form.set_text(0, tr("这一笔完全在图外，什么也没画上"));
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
        let color = color(form, self.custom);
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
                    // 马赛克预览铺的是画面内容被打码的样子，不是一块半透明白：
                    // “马赛克块”多大、遮没遮严实，拖着就能看见。块按屏幕像素折算
                    let block_screen = ((block(form) as f64) * view.zoom).max(1.0).round() as usize;
                    let style = RegionStyle {
                        thick,
                        color,
                        block_screen,
                    };
                    paint_region_preview(c, view, *mode, *anchor, *now, style);
                }
            },
            Drag::Text {
                mask, spread, now, ..
            } => paint_text_preview(
                c,
                view,
                mask,
                spread,
                *now,
                color,
                outline_of(form, self.custom),
            ),
            _ => {}
        }
    }
}

/// 文字预览：最终蒙版按视图缩放做最近邻放大/缩小。只画窗口里看得见的部分，
/// 不为巨大的缩放比例另建一份完整蒙版。
fn paint_text_preview(
    c: &mut Canvas,
    view: &View,
    mask: &TextMask,
    spread: &[u8],
    at: (f64, f64),
    color: u32,
    outline: Option<u32>,
) {
    let zoom = view.zoom.max(0.01);
    let x0 = (view.ox + (at.0 + mask.x as f64) * zoom).round() as i32;
    let y0 = (view.oy + (at.1 + mask.y as f64) * zoom).round() as i32;
    if let Some(edge) = outline {
        paint_mask_scaled(c, view, mask, spread, x0, y0, edge);
    }
    if (zoom - 1.0).abs() < f64::EPSILON {
        c.blit_mask(x0, y0, mask.w, mask.h, &mask.coverage, color);
        return;
    }
    paint_mask_scaled(c, view, mask, &mask.coverage, x0, y0, color);
}

/// 把与 `mask` 同框的一份覆盖率（正文或膨胀出的描边）按视图缩放最近邻画出来。
fn paint_mask_scaled(
    c: &mut Canvas,
    view: &View,
    mask: &TextMask,
    coverage: &[u8],
    x0: i32,
    y0: i32,
    color: u32,
) {
    if coverage.len() < mask.w * mask.h {
        return;
    }
    let zoom = view.zoom.max(0.01);
    if (zoom - 1.0).abs() < f64::EPSILON {
        c.blit_mask(x0, y0, mask.w, mask.h, coverage, color);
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
            let cov = coverage[my * mask.w + mx] as u32;
            if cov != 0 {
                let i = sy as usize * c.w + sx as usize;
                c.buf[i] = blend(c.buf[i], color, cov);
            }
        }
    }
}

/// 箭头的头（预览用；最终像素由 raster 的统一箭头画）。几何参数与
/// `pikna_raster` 的 `arrow` 完全一致——预览看到的有多大，落笔就有多大；
/// 形状上预览是三角线框、落笔是实心三角，这是预览与成品的既有简繁分工。
fn paint_arrow_head(c: &mut Canvas, from: (i32, i32), to: (i32, i32), thick: usize, color: u32) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = ((dx * dx + dy * dy) as f64).sqrt();
    if len < 2.0 {
        return;
    }
    let ux = dx as f64 / len;
    let uy = dy as f64 / len;
    let head = (thick.max(1) as f64 * 2.5 + 4.0).min(len.max(4.0));
    let half = head * 0.55;
    let bx = to.0 as f64 - ux * head;
    let by = to.1 as f64 - uy * head;
    let wing = [
        (
            (bx - uy * half).round() as i32,
            (by + ux * half).round() as i32,
        ),
        (
            (bx + uy * half).round() as i32,
            (by - ux * half).round() as i32,
        ),
    ];
    // 三角的三条边都画：尖到两翼、两翼之间
    c.line(to, wing[0], thick, color);
    c.line(to, wing[1], thick, color);
    c.line(wing[0], wing[1], thick, color);
}

/// 矩形、椭圆与马赛克选区的预览。矩形画边框，椭圆用折线近似，马赛克把画面内容就地打码。
/// 区域预览的样式：边框粗细与颜色，以及马赛克块的屏幕像素边长。
struct RegionStyle {
    thick: usize,
    color: u32,
    block_screen: usize,
}

fn paint_region_preview(
    c: &mut Canvas,
    view: &View,
    mode: Mode,
    anchor: (f64, f64),
    now: (f64, f64),
    style: RegionStyle,
) {
    let RegionStyle {
        thick,
        color,
        block_screen,
    } = style;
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
        c.pixelate_rect(x, y, rw, rh, block_screen);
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

impl Tool {
    /// 标注面板的快捷键，与贴图同一套语言：数字键选工具、C 轮换颜色、`[` `]` 调当前工具的数。
    /// 共用的六个工具编号与贴图一致（2 是直线、6 是马赛克……），文字是面板独有、排在 7；
    /// `[` `]` 调的数按工具选——笔画类是粗细、文字是字号、马赛克是块大小（它没有粗细一说），
    /// 与贴图的梯子同理，只是面板里是自由的整数、一步走一格。
    ///
    /// 这些键同时也是能打出来的字：焦点在文字框（写标注内容、输十六进制）时全部让位给打字；
    /// 焦点在数字框时数字让位给改数（字母与方括号数字框本来不认，照样是快捷键）。
    /// 返回按键引起的事件；不归这套快捷键管是 `None`。
    pub(super) fn annotate_keys(&mut self, key: form::Key, mods: form::Mods) -> Option<Event> {
        if !matches!(self.state, super::State::Annotate(_))
            || mods.ctrl
            || mods.alt
            || self.form.wants_text()
        {
            return None;
        }
        let form::Key::Char(ch) = key else {
            return None;
        };
        let on_number = matches!(self.form.focused(), Some(WIDTH | FONT_SIZE | BLOCK));
        if ch.is_ascii_digit() && on_number {
            return None;
        }
        // 数字键选工具；按的就是当前这个工具时不动（免得说明行被无谓地重置）
        let tool_row = match ch {
            '1' => Some(0), // 画笔
            '2' => Some(2), // 直线
            '3' => Some(3), // 箭头
            '4' => Some(4), // 矩形
            '5' => Some(5), // 椭圆
            '6' => Some(6), // 马赛克
            '7' => Some(1), // 文字（贴图没有文字，面板独有的排最后）
            _ => None,
        };
        if let Some(row) = tool_row {
            if self.form.selected(MODE) == row {
                return Some(Event::None);
            }
            self.form.set_selected(MODE, row);
            return Some(Event::Changed(MODE));
        }
        // C 轮换颜色（自定义色也参与轮换；落到它上面时十六进制行按既有逻辑出现）
        if ch.eq_ignore_ascii_case(&'c') {
            let count = COLORS.len() + 1;
            let next = (self.form.selected(COLOR) + 1) % count;
            self.form.set_selected(COLOR, next);
            return Some(Event::Changed(COLOR));
        }
        // [ ] 调当前工具的数：笔画类调粗细、文字调字号、马赛克调块大小
        if ch == '[' || ch == ']' {
            let step = if ch == '[' { -1 } else { 1 };
            let row = match mode(&self.form) {
                Mode::Text => FONT_SIZE,
                Mode::Mosaic => BLOCK,
                _ => WIDTH,
            };
            let before = self.form.number(row);
            self.form.set_number(row, before + step);
            return if self.form.number(row) != before {
                Some(Event::Changed(row))
            } else {
                Some(Event::None)
            };
        }
        None
    }
}

#[cfg(test)]
mod tests;
