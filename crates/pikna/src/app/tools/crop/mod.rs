//! 裁剪工具：在图上拖出要保留的范围（或在面板里输入数字），按“裁剪”才真正动手。
//!
//! 选区始终用图像像素坐标保存，画在窗口里时再按视图换算，所以裁剪期间可以照常缩放、平移图像。

mod geom;

use winit::window::CursorIcon;

use self::geom::{Edges, Ratio, Sel};
use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form::{Button, Event, Field, Form, Role};
use crate::view::View;

// 表单里各字段的位置（第 0 行是说明文字，最后一行是按钮）。
const X: usize = 1;
const Y: usize = 2;
const W: usize = 3;
const H: usize = 4;
const RATIO: usize = 5;
const PORTRAIT: usize = 6;
const RESULT: usize = 7;

const RATIOS: [(Msg, Ratio); 6] = [
    (n_("自由"), Ratio::Free),
    (n_("原图"), Ratio::Original),
    (n_("1:1"), Ratio::Fixed(1, 1)),
    (n_("4:3"), Ratio::Fixed(4, 3)),
    (n_("3:2"), Ratio::Fixed(3, 2)),
    (n_("16:9"), Ratio::Fixed(16, 9)),
];

/// 按下鼠标后正在拖的东西。
#[derive(Clone, Copy, Debug)]
enum Drag {
    /// 拖出新选区：`anchor` 是固定点（图像坐标），`from` 是按下的窗口位置。
    /// 指针走出几个像素才算拖动（`live`）；没走动就松开等于“点了一下空白处”。
    New {
        anchor: (f64, f64),
        from: (f64, f64),
        live: bool,
    },
    /// 平移选区：`grab` 是按下时指针的图像坐标。
    Move { grab: (f64, f64), start: Sel },
    /// 拖边或角。
    Edges { edges: Edges, start: Sel },
}

/// 指针落在选区的哪里。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Handle(Edges),
    Inside,
    Outside,
}

/// 指针走出多少个像素才算开始拖动。
const CLICK_SLOP: f64 = 3.0;

pub(super) struct State {
    img: (usize, usize),
    sel: Sel,
    /// 当前比例（宽/高）；自由比例是 `None`。
    ratio: Option<f64>,
    drag: Option<Drag>,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let (state, form) = build((pic.w as usize, pic.h as usize));
    Tool::new(form, super::State::Crop(state))
}

/// 给一张 `img` 大小的图建工具状态与表单：选区一开始是整张图。
fn build(img: (usize, usize)) -> (State, Form) {
    let labels: Vec<&str> = RATIOS.iter().map(|(label, _)| label.tr()).collect();
    let mut form = Form::new(
        tr("裁剪"),
        vec![
            Field::text(&tr_fmt!(
                "原图  {} × {} 像素\n在图上拖出要保留的范围",
                img.0,
                img.1
            )),
            Field::number(tr("左边"), 0, img.0 as i64 - 1, 0, "px"),
            Field::number(tr("上边"), 0, img.1 as i64 - 1, 0, "px"),
            Field::number(tr("宽度"), 1, img.0 as i64, img.0 as i64, "px"),
            Field::number(tr("高度"), 1, img.1 as i64, img.1 as i64, "px"),
            Field::choice(tr("比例"), &labels, 0),
            Field::check(tr("竖向（交换宽高比）"), false),
            Field::text(""),
            Field::buttons(vec![
                Button::new("ok", tr("裁剪"), Role::Primary),
                Button::new("pin", tr("贴图"), Role::Normal),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    let state = State {
        img,
        sel: Sel::full(img),
        ratio: None,
        drag: None,
    };
    state.refresh(&mut form);
    (state, form)
}

/// 点中句柄的容差（像素）。
pub(super) fn grab_tolerance(em: u32) -> f64 {
    f64::from(em) * 0.6
}

/// 选区在窗口里的矩形 `(x0, y0, x1, y1)`。
fn screen_rect(sel: Sel, v: &View) -> (f64, f64, f64, f64) {
    (
        v.ox + sel.x as f64 * v.zoom,
        v.oy + sel.y as f64 * v.zoom,
        v.ox + sel.right() as f64 * v.zoom,
        v.oy + sel.bottom() as f64 * v.zoom,
    )
}

/// 指针 `p`（窗口坐标）相对选区矩形 `rect` 的位置。整条边都能拖，角优先。
fn hit_test(rect: (f64, f64, f64, f64), p: (f64, f64), tol: f64) -> Hit {
    let (x0, y0, x1, y1) = rect;
    // 选区在屏幕上很小的时候，容差缩小到边长的三分之一，免得盖住里面
    let tx = tol.min((x1 - x0) / 3.0).max(2.0);
    let ty = tol.min((y1 - y0) / 3.0).max(2.0);
    let in_x = p.0 >= x0 - tx && p.0 <= x1 + tx;
    let in_y = p.1 >= y0 - ty && p.1 <= y1 + ty;
    let left = in_y && (p.0 - x0).abs() <= tx;
    let right = in_y && !left && (p.0 - x1).abs() <= tx;
    let top = in_x && (p.1 - y0).abs() <= ty;
    let bottom = in_x && !top && (p.1 - y1).abs() <= ty;
    if left || right || top || bottom {
        Hit::Handle(Edges {
            left,
            right,
            top,
            bottom,
        })
    } else if p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1 {
        Hit::Inside
    } else {
        Hit::Outside
    }
}

fn handle_cursor(e: Edges) -> CursorIcon {
    match (e.left || e.right, e.top || e.bottom) {
        (true, true) if (e.left && e.top) || (e.right && e.bottom) => CursorIcon::NwseResize,
        (true, true) => CursorIcon::NeswResize,
        (true, false) => CursorIcon::EwResize,
        _ => CursorIcon::NsResize,
    }
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => return Outcome::Stay,
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                return match self.op() {
                    Some(op) => Outcome::Apply(op),
                    None => Outcome::Stay,
                };
            }
            // 不裁，只把框出的这一块（没框就是整张）钉在屏幕上，面板留着接着调
            Event::Button("pin") => return Outcome::Pin(self.rect()),
            Event::Button(_) => {}
            Event::Changed(i) => self.read_form(form, i),
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 选区：图像里的左边、上边、宽与高（像素）。
    pub(super) fn rect(&self) -> (usize, usize, usize, usize) {
        (self.sel.x, self.sel.y, self.sel.w, self.sel.h)
    }

    /// 表单里的值变了：据此改选区。
    fn read_form(&mut self, form: &Form, changed: usize) {
        let (ratio, portrait) = (RATIOS[form.selected(RATIO)].1, form.checked(PORTRAIT));
        self.ratio = ratio.value(self.img, portrait);
        let n = |i: usize| form.number(i).max(0) as usize;
        self.sel = match changed {
            X => geom::with_left(self.sel, n(X), self.img, self.ratio),
            Y => geom::with_top(self.sel, n(Y), self.img, self.ratio),
            W => geom::with_width(self.sel, n(W), self.img, self.ratio),
            H => geom::with_height(self.sel, n(H), self.img, self.ratio),
            RATIO | PORTRAIT => match self.ratio {
                Some(r) => geom::fit_ratio(self.sel, r, self.img),
                None => self.sel,
            },
            _ => self.sel,
        };
    }

    fn is_full(&self) -> bool {
        self.sel == Sel::full(self.img)
    }

    fn op(&self) -> Option<EditOp> {
        (!self.is_full()).then_some(EditOp::Crop {
            x: self.sel.x,
            y: self.sel.y,
            w: self.sel.w,
            h: self.sel.h,
        })
    }

    /// 把选区写回表单。只改真正不同的字段：正在输入的那一格不会被打断。
    fn sync(&self, form: &mut Form) {
        let s = self.sel;
        for (i, v) in [(X, s.x), (Y, s.y), (W, s.w), (H, s.h)] {
            if form.number(i) != v as i64 {
                form.set_number(i, v as i64);
            }
        }
    }

    /// 同步数字，刷新“结果”一行，并按能否执行启用或停用“裁剪”按钮。
    fn refresh(&self, form: &mut Form) {
        self.sync(form);
        let note = if self.is_full() {
            tr("选区与原图相同").to_string()
        } else {
            let area = self.sel.w as f64 * self.sel.h as f64;
            let pct = area * 100.0 / (self.img.0 as f64 * self.img.1 as f64);
            tr_fmt!(
                "保留  {} × {} 像素（{}%）",
                self.sel.w,
                self.sel.h,
                format!("{:.0}", pct)
            )
        };
        form.set_text(RESULT, &note);
        form.set_enabled("ok", !self.is_full());
    }

    // ───────────── 画面上的鼠标 ─────────────

    /// 在画面上按下鼠标左键：开始拖动。选区撑满全图时没有可“移动”的东西，直接拖出新选区。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, em: u32) {
        let at = view.to_image(p);
        let hit = hit_test(screen_rect(self.sel, view), p, grab_tolerance(em));
        self.drag = Some(match hit {
            Hit::Handle(edges) => Drag::Edges {
                edges,
                start: self.sel,
            },
            Hit::Inside if !self.is_full() => Drag::Move {
                grab: at,
                start: self.sel,
            },
            Hit::Inside | Hit::Outside => Drag::New {
                anchor: at,
                from: p,
                live: false,
            },
        });
    }

    /// 拖动中：更新选区与表单，返回是否正在拖。
    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        let at = view.to_image(p);
        match drag {
            Drag::New { anchor, from, live } => {
                let far = (p.0 - from.0).hypot(p.1 - from.1) > CLICK_SLOP;
                if live || far {
                    self.drag = Some(Drag::New {
                        anchor,
                        from,
                        live: true,
                    });
                    self.sel = geom::drag_new(anchor, at, self.img, self.ratio);
                }
            }
            Drag::Move { grab, start } => {
                self.sel = geom::moved(start, at.0 - grab.0, at.1 - grab.1, self.img);
            }
            Drag::Edges { edges, start } => {
                self.sel = geom::drag_edges(start, edges, at, self.img, self.ratio);
            }
        }
        self.refresh(form);
        true
    }

    /// 松开鼠标。没拖动就松开（点了一下空白处）等于清除选区。返回是否真有拖动在进行。
    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if matches!(drag, Drag::New { live: false, .. }) {
            self.sel = Sel::full(self.img);
            self.refresh(form);
        }
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// 指针此刻该显示的光标。
    pub(super) fn cursor(&self, p: (f64, f64), view: &View, em: u32) -> CursorIcon {
        match self.drag {
            Some(Drag::New { .. }) => CursorIcon::Crosshair,
            Some(Drag::Move { .. }) => CursorIcon::Move,
            Some(Drag::Edges { edges, .. }) => handle_cursor(edges),
            None => match hit_test(screen_rect(self.sel, view), p, grab_tolerance(em)) {
                Hit::Handle(e) => handle_cursor(e),
                Hit::Inside if !self.is_full() => CursorIcon::Move,
                Hit::Inside | Hit::Outside => CursorIcon::Crosshair,
            },
        }
    }

    // ───────────── 绘制 ─────────────

    /// 画选区：框外的图像压暗，框上有三等分线与八个句柄。
    pub(super) fn paint(&self, c: &mut Canvas, view: &View, em: u32) {
        const DIM: u32 = 0x99000000;
        const LINE: u32 = 0xFFFFFFFF;
        const SHADOW: u32 = 0x88000000;
        const GUIDE: u32 = 0x55FFFFFF;

        let px = |v: f64| v.round() as i32;
        let (x0, y0, x1, y1) = screen_rect(self.sel, view);
        let (sx0, sy0, sx1, sy1) = (px(x0), px(y0), px(x1), px(y1));
        // 只压暗图像本身的范围
        let ix0 = px(view.ox);
        let iy0 = px(view.oy);
        let ix1 = px(view.ox + self.img.0 as f64 * view.zoom);
        let iy1 = px(view.oy + self.img.1 as f64 * view.zoom);
        let mut fill = |l: i32, t: i32, r: i32, b: i32, color: u32| {
            if r > l && b > t {
                c.fill_rect(l, t, (r - l) as usize, (b - t) as usize, color);
            }
        };
        fill(ix0, iy0, ix1, sy0, DIM);
        fill(ix0, sy1, ix1, iy1, DIM);
        fill(ix0, sy0, sx0, sy1, DIM);
        fill(sx1, sy0, ix1, sy1, DIM);

        // 框：外面一圈暗边保证在亮图上也看得见，里面一圈白线
        let mut outline = |l: i32, t: i32, r: i32, b: i32, color: u32| {
            fill(l, t, r, t + 1, color);
            fill(l, b - 1, r, b, color);
            fill(l, t + 1, l + 1, b - 1, color);
            fill(r - 1, t + 1, r, b - 1, color);
        };
        outline(sx0 - 1, sy0 - 1, sx1 + 1, sy1 + 1, SHADOW);
        outline(sx0, sy0, sx1, sy1, LINE);

        // 三等分参考线（框够大才画）
        let side = i32::try_from(em).unwrap_or(14);
        if sx1 - sx0 >= 4 * side && sy1 - sy0 >= 4 * side {
            for k in 1..3 {
                let gx = sx0 + (sx1 - sx0) * k / 3;
                let gy = sy0 + (sy1 - sy0) * k / 3;
                fill(gx, sy0 + 1, gx + 1, sy1 - 1, GUIDE);
                fill(sx0 + 1, gy, sx1 - 1, gy + 1, GUIDE);
            }
        }

        // 句柄：四角常在；边中点只在边够长时画
        let hs = (side * 7 / 10).max(6);
        let (mx, my) = ((sx0 + sx1) / 2, (sy0 + sy1) / 2);
        let mut handle = |cx: i32, cy: i32| {
            let (l, t) = (cx - hs / 2, cy - hs / 2);
            fill(l - 1, t - 1, l + hs + 1, t + hs + 1, SHADOW);
            fill(l, t, l + hs, t + hs, LINE);
        };
        for (cx, cy) in [(sx0, sy0), (sx1, sy0), (sx0, sy1), (sx1, sy1)] {
            handle(cx, cy);
        }
        if sx1 - sx0 >= 3 * hs {
            handle(mx, sy0);
            handle(mx, sy1);
        }
        if sy1 - sy0 >= 3 * hs {
            handle(sx0, my);
            handle(sx1, my);
        }
    }
}

#[cfg(test)]
mod tests;
