//! 透视校正工具（Vieas 里叫“歪み修正”）：图上有四个角的方块，拖动它们，图就随着拉成一个四边形，
//! 把拍歪了的建筑、文档、屏幕拉正。参数一动，画面上就实时显示拉过的样子（见 [`super::preview`]），
//! 按“校正”才真正动手。画布大小不变，拉出来的四边形之外是空白，按“空白处”填。
//!
//! 四个角一开始在图的四个角上。拖其中一个：想把歪了的矩形拉正，就把它在图里的四个角依次
//! 拖到该有的位置——拖的是“图的角”，不是“图里的某个点”，所以先把图缩到整张可见再拖。
//! 拉出来的四边形必须是凸的、不能太尖或太窄（[`pikna_raster::is_valid_quad`]）：拖到会拉坏的地方时，
//! 角停在直线上最远能到的位置，再顺着边界往指针那边滑，不会突然跳开。
//!
//! 角的位置用图宽、图高的几分之几存（见 [`crate::edit::EditOp::Perspective`]），
//! 画到窗口里时再按视图换算，所以校正期间照常可以缩放、平移图像。

use pikna_raster::{is_valid_quad, Fill, Filter};
use winit::window::CursorIcon;

use super::crop::grab_tolerance;
use super::expand::FILLS;
use super::{filter_label, Outcome, Tool};
use crate::edit::{corner_fractions, EditOp, CORNERS_IN_PLACE, CORNER_UNIT};
use crate::i18n::{list_sep, n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form::{Button, Event, Field, Form, Role};
use crate::view::View;

// 表单里各字段的位置（第 0 行是说明，第 3、7 行是空隙）。
const FILL: usize = 1;
const FILTER: usize = 2;
const GRID: usize = 4;
const PREVIEW: usize = 5;
const RESULT: usize = 6;

/// 面板上的说明与结果行都不换行，写到一行放得下。
const HINT: Msg = n_("拖动图上四个角的方块，把拍歪的拉正");
const IN_PLACE: Msg = n_("四个角都还在原处");

/// 四个角的名字，顺序同 [`CORNERS_IN_PLACE`]。
const NAMES: [Msg; 4] = [n_("左上"), n_("右上"), n_("右下"), n_("左下")];

/// 网格大约把图较长的一边分成几格。
const GRID_CELLS: f64 = 8.0;

/// 一次校正的全部参数：四个角、空白处、取样。实时预览与最后的编辑都按它来。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) struct Warp {
    /// 四个角的位置，图宽、图高的 [`CORNER_UNIT`] 分之几。
    pub corners: [(i32, i32); 4],
    pub fill: Fill,
    pub filter: Filter,
}

impl Warp {
    pub fn op(self) -> EditOp {
        EditOp::Perspective {
            corners: self.corners,
            fill: self.fill,
            filter: self.filter,
        }
    }
}

/// 按住的那个角。
#[derive(Clone, Copy, Debug)]
struct Grab {
    corner: usize,
    /// 按下时角的位置比指针偏多少（图像像素）；拖动时保持这个偏差，免得一按角就跳到指针底下。
    dx: f64,
    dy: f64,
}

pub(super) struct State {
    /// 原图尺寸。
    img: (usize, usize),
    corners: [(i32, i32); 4],
    grab: Option<Grab>,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let img = (pic.w as usize, pic.h as usize);
    let fills: Vec<&str> = FILLS.iter().map(|&(label, _)| label.tr()).collect();
    let filters: Vec<&str> = Filter::ALL.iter().map(|f| filter_label(*f)).collect();
    // 带透明的图默认补透明，否则补白
    let default_fill = if pic.translucent() { 0 } else { 1 };
    let default_filter = Filter::ALL
        .iter()
        .position(|&f| f == Filter::Bicubic)
        .unwrap_or(0);
    let mut form = Form::new(
        tr("透视校正"),
        vec![
            Field::text(HINT.tr()),
            Field::choice(tr("空白处"), &fills, default_fill),
            Field::choice(tr("算法"), &filters, default_filter),
            Field::Gap,
            Field::check(tr("网格"), true),
            Field::check(tr("预览"), true),
            Field::text(""),
            Field::Gap,
            Field::buttons(vec![
                Button::new("reset", tr("重置"), Role::Normal),
                Button::new("ok", tr("校正"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    let state = State {
        img,
        corners: CORNERS_IN_PLACE,
        grab: None,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Perspective(state))
}

/// 两点连线上，从 `a` 到 `b` 走了 `t`（0..=1）的地方。
fn along(a: (i32, i32), b: (i32, i32), t: f64) -> (i32, i32) {
    let at = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * t).round() as i32;
    (at(a.0, b.0), at(a.1, b.1))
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
            Event::Button("reset") => self.corners = CORNERS_IN_PLACE,
            Event::Button(_) | Event::Changed(_) => {}
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 表单里现在调出来的校正。
    fn warp(&self, form: &Form) -> Warp {
        Warp {
            corners: self.corners,
            fill: FILLS[form.selected(FILL).min(FILLS.len() - 1)].1,
            filter: Filter::ALL[form.selected(FILTER).min(Filter::ALL.len() - 1)],
        }
    }

    /// 有角被挪过。
    fn moved(&self) -> bool {
        self.corners != CORNERS_IN_PLACE
    }

    /// 能执行的编辑：真的挪过角。
    fn op(&self, form: &Form) -> Option<EditOp> {
        self.moved().then(|| self.warp(form).op())
    }

    /// 画面上该按什么预览：开着“预览”、而且真的挪过角。
    pub(super) fn preview(&self, form: &Form) -> Option<Warp> {
        (form.checked(PREVIEW) && self.moved()).then(|| self.warp(form))
    }

    /// 刷新结果行（哪几个角挪过了），按有没有挪过启用或停用“校正”与“重置”。
    fn refresh(&self, form: &mut Form) {
        let moved: Vec<&str> = (0..4)
            .filter(|&i| self.corners[i] != CORNERS_IN_PLACE[i])
            .map(|i| NAMES[i].tr())
            .collect();
        let note = if moved.is_empty() {
            IN_PLACE.tr().to_string()
        } else {
            tr_fmt!("挪过的角：{}", moved.join(list_sep()))
        };
        form.set_text(RESULT, &note);
        form.set_enabled("ok", !moved.is_empty());
        form.set_enabled("reset", !moved.is_empty());
    }

    /// 第 `i` 个角在图像里的位置（像素）。
    fn corner_px(&self, i: usize) -> (f64, f64) {
        let (x, y) = self.corners[i];
        let unit = f64::from(CORNER_UNIT);
        (
            f64::from(x) / unit * self.img.0 as f64,
            f64::from(y) / unit * self.img.1 as f64,
        )
    }

    /// 第 `i` 个角在窗口里的位置。
    fn corner_at(&self, i: usize, view: &View) -> (f64, f64) {
        let (x, y) = self.corner_px(i);
        (view.ox + x * view.zoom, view.oy + y * view.zoom)
    }

    /// 指针 `p`（窗口坐标）够得着哪个角的方块；够得着几个就取最近的。
    fn handle_at(&self, p: (f64, f64), view: &View, em: u32) -> Option<usize> {
        let reach = grab_tolerance(em);
        (0..4)
            .map(|i| {
                let c = self.corner_at(i, view);
                (i, (c.0 - p.0).hypot(c.1 - p.1))
            })
            .filter(|&(_, away)| away <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// 在画面上按下左键：按在某个角的方块上就抓住它，返回 `true`；
    /// 按在别处不接手（左键拖动照常平移图像）。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, em: u32) -> bool {
        let Some(corner) = self.handle_at(p, view, em) else {
            return false;
        };
        let at = view.to_image(p);
        let (cx, cy) = self.corner_px(corner);
        self.grab = Some(Grab {
            corner,
            dx: cx - at.0,
            dy: cy - at.1,
        });
        true
    }

    /// 角 `i` 挪到 `to`，四边形还能用。
    fn fits(&self, i: usize, to: (i32, i32)) -> bool {
        let mut next = self.corners;
        next[i] = to;
        is_valid_quad(&corner_fractions(next), self.img)
    }

    /// 角 `i` 从能用的位置 `from` 往 `to` 走，直线上最远能走到哪（二分找）：
    /// `to` 能用就是 `to`，一步也走不了就是 `from`。
    fn furthest(&self, i: usize, from: (i32, i32), to: (i32, i32)) -> (i32, i32) {
        if self.fits(i, to) {
            return to;
        }
        let (mut ok, mut bad) = (0.0f64, 1.0f64);
        for _ in 0..12 {
            let mid = (ok + bad) / 2.0;
            if self.fits(i, along(from, to, mid)) {
                ok = mid;
            } else {
                bad = mid;
            }
        }
        along(from, to, ok)
    }

    /// 把角 `i` 往 `target` 拖：能直接到就到；会拉坏就先沿直线走到最远能到的地方，
    /// 再试着沿横轴、纵轴（两种先后）往目标靠，取离目标最近的——角顺着边界滑，不会突然跳开。
    fn drag_corner(&mut self, i: usize, target: (i32, i32)) {
        if self.fits(i, target) {
            self.corners[i] = target;
            return;
        }
        let stop = self.furthest(i, self.corners[i], target);
        let across = self.furthest(i, stop, (target.0, stop.1));
        let across_then_down = self.furthest(i, across, (across.0, target.1));
        let down = self.furthest(i, stop, (stop.0, target.1));
        let down_then_across = self.furthest(i, down, (target.0, down.1));
        let away = |p: (i32, i32)| {
            let (dx, dy) = (i64::from(p.0 - target.0), i64::from(p.1 - target.1));
            dx * dx + dy * dy
        };
        self.corners[i] = [stop, across_then_down, down_then_across]
            .into_iter()
            .min_by_key(|&p| away(p))
            .unwrap_or(stop);
    }

    /// 按着左键移到 `p`：被抓住的角跟着指针走（不出图、不拉坏）；返回是否正抓着一个角。
    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        let Some(grab) = self.grab else {
            return false;
        };
        let at = view.to_image(p);
        let (w, h) = (self.img.0 as f64, self.img.1 as f64);
        let unit = f64::from(CORNER_UNIT);
        let want = (
            (at.0 + grab.dx).clamp(0.0, w) / w * unit,
            (at.1 + grab.dy).clamp(0.0, h) / h * unit,
        );
        self.drag_corner(grab.corner, (want.0.round() as i32, want.1.round() as i32));
        self.refresh(form);
        true
    }

    /// 松开左键：放下抓着的角；返回之前是不是抓着一个。
    pub(super) fn release(&mut self) -> bool {
        self.grab.take().is_some()
    }

    pub(super) fn dragging(&self) -> bool {
        self.grab.is_some()
    }

    /// 指针在 `p` 处该显示的光标：够得着方块是手，抓着时是抓紧的手。
    pub(super) fn cursor(&self, p: (f64, f64), view: &View, em: u32) -> CursorIcon {
        if self.grab.is_some() {
            CursorIcon::Grabbing
        } else if self.handle_at(p, view, em).is_some() {
            CursorIcon::Grab
        } else {
            CursorIcon::Default
        }
    }

    /// 画出叠加层：网格（评估横平竖直用）、四边形的轮廓、四个角的方块。
    /// 轮廓与方块外面压一圈深色，什么颜色的图上都看得见。
    pub(super) fn paint(&self, c: &mut Canvas, view: &View, em: u32, form: &Form) {
        // 线用的颜色必须不透明（见 `Canvas::line`），方块也一样
        const SHADOW: u32 = 0xFF000000;
        const LINE: u32 = 0xFFFFFFFF;
        const HELD: u32 = 0xFF5AA0FF;
        const GRID_LIGHT: u32 = 0x77FFFFFF;
        const GRID_DARK: u32 = 0x44000000;

        let px = |v: f64| v.round().clamp(-1e6, 1e6) as i32;
        if form.checked(GRID) {
            let (left, top) = (view.ox, view.oy);
            let (width, height) = (self.img.0 as f64 * view.zoom, self.img.1 as f64 * view.zoom);
            let step = (width.max(height) / GRID_CELLS).max(2.0 * f64::from(em));
            let (x0, y0) = (px(left), px(top));
            let (cols, rows) = (
                (px(left + width) - x0).max(0) as usize,
                (px(top + height) - y0).max(0) as usize,
            );
            let mut k = 1.0;
            while left + k * step < left + width - 1.0 {
                let x = px(left + k * step);
                c.fill_rect(x + 1, y0, 1, rows, GRID_DARK);
                c.fill_rect(x, y0, 1, rows, GRID_LIGHT);
                k += 1.0;
            }
            let mut k = 1.0;
            while top + k * step < top + height - 1.0 {
                let y = px(top + k * step);
                c.fill_rect(x0, y + 1, cols, 1, GRID_DARK);
                c.fill_rect(x0, y, cols, 1, GRID_LIGHT);
                k += 1.0;
            }
        }

        let at: [(i32, i32); 4] = std::array::from_fn(|i| {
            let (x, y) = self.corner_at(i, view);
            (px(x), px(y))
        });
        let t = (em / 14).max(1) as usize;
        for i in 0..4 {
            c.line(at[i], at[(i + 1) % 4], 2 * t + 1, SHADOW);
        }
        for i in 0..4 {
            c.line(at[i], at[(i + 1) % 4], t, LINE);
        }

        let side = (em as usize * 9 / 10).max(8);
        for (i, &(x, y)) in at.iter().enumerate() {
            let held = self.grab.is_some_and(|g| g.corner == i);
            let (l, top) = (x - (side / 2) as i32, y - (side / 2) as i32);
            c.fill_rect(l - 1, top - 1, side + 2, side + 2, SHADOW);
            c.fill_rect(l, top, side, side, if held { HELD } else { LINE });
        }
    }
}

#[cfg(test)]
mod tests;
