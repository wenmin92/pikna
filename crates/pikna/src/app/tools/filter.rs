//! 滤镜工具：色彩校正、模糊、锐化、马赛克、色调分离，以及降噪、柔焦、扩散、油画、颜色滤镜、替换颜色。
//!
//! 面板是几根参数滑块加一个“预览”开关：拖动时画面上实时显示效果（见 [`super::preview`]），
//! 按“应用”才真正对整幅图动手。没有参数的效果（黑白、反色、均衡化……）不开面板，菜单里一点即用。
//!
//! 替换颜色还接管画面：在图上按下（可以按着拖）就取那个像素的色相当作“目标色相”。

use std::sync::Arc;

use pikna_raster::{hue_of, Adjust, Fx};
use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::picture::Picture;
use crate::ui::form::{Button, Event, Field, Fmt, Form, Role};
use crate::view::View;

#[cfg(test)]
mod tests;

/// 带参数的滤镜。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Kind {
    /// 亮度、对比度、伽马、饱和度、色相。
    Adjust,
    Blur,
    Sharpen,
    Mosaic,
    Posterize,
    /// 降噪：中值滤波。
    Denoise,
    SoftFocus,
    Diffuse,
    OilPaint,
    /// 颜色滤镜：蒙上一层色调，明暗不变。
    ColorFilter,
    /// 替换颜色：把某一段色相里的颜色换掉，目标色相可以在图上点选。
    ReplaceColor,
}

/// 面板里的一根滑块。
struct Param {
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
    fmt: Fmt,
}

const fn param(
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
    fmt: Fmt,
) -> Param {
    Param {
        label,
        min,
        max,
        step,
        default,
        fmt,
    }
}

// 各项参数在表单里的位置就是它在这里的次序。
const ADJUST: [Param; 5] = [
    param("亮度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param("对比度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param("伽马", 0.1, 3.0, 0.01, 1.0, Fmt::Fixed(2)),
    param("饱和度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param("色相", -180.0, 180.0, 1.0, 0.0, Fmt::Degrees),
];
const BLUR: [Param; 1] = [param("半径", 0.0, 50.0, 0.1, 2.0, Fmt::Fixed(1))];
const SHARPEN: [Param; 3] = [
    param("数量", 0.0, 500.0, 5.0, 100.0, Fmt::Percent),
    param("半径", 0.1, 20.0, 0.1, 1.0, Fmt::Fixed(1)),
    param("阈值", 0.0, 255.0, 1.0, 0.0, Fmt::Int),
];
const MOSAIC: [Param; 1] = [param("方块", 2.0, 256.0, 1.0, 8.0, Fmt::Int)];
const POSTERIZE: [Param; 1] = [param("色阶", 2.0, 32.0, 1.0, 4.0, Fmt::Int)];
const DENOISE: [Param; 2] = [
    param("半径", 1.0, 5.0, 1.0, 1.0, Fmt::Int),
    param("强度", 0.0, 100.0, 1.0, 100.0, Fmt::Percent),
];
const SOFT_FOCUS: [Param; 2] = [
    param("半径", 0.1, 100.0, 0.1, 6.0, Fmt::Fixed(1)),
    param("强度", 0.0, 100.0, 1.0, 60.0, Fmt::Percent),
];
const DIFFUSE: [Param; 1] = [param("距离", 1.0, 50.0, 1.0, 4.0, Fmt::Int)];
const OIL_PAINT: [Param; 2] = [
    param("笔触", 1.0, 10.0, 1.0, 3.0, Fmt::Int),
    param("层次", 4.0, 64.0, 1.0, 24.0, Fmt::Int),
];
const COLOR_FILTER: [Param; 2] = [
    param("色相", 0.0, 359.0, 1.0, 30.0, Fmt::Hue),
    param("浓度", 0.0, 100.0, 1.0, 25.0, Fmt::Percent),
];
const REPLACE_COLOR: [Param; 5] = [
    param("目标色相", 0.0, 359.0, 1.0, 0.0, Fmt::Hue),
    param("范围", 1.0, 180.0, 1.0, 30.0, Fmt::Degrees),
    param("色相偏移", -180.0, 180.0, 1.0, 0.0, Fmt::Degrees),
    param("饱和度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param("明度", -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
];
/// 替换颜色里“目标色相”那根滑块的位置：在图上点选的结果写到这里。
const TARGET_HUE: usize = 0;

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Adjust => "色彩校正",
            Kind::Blur => "模糊",
            Kind::Sharpen => "锐化",
            Kind::Mosaic => "马赛克",
            Kind::Posterize => "色调分离",
            Kind::Denoise => "降噪",
            Kind::SoftFocus => "柔焦",
            Kind::Diffuse => "扩散",
            Kind::OilPaint => "油画",
            Kind::ColorFilter => "颜色滤镜",
            Kind::ReplaceColor => "替换颜色",
        }
    }

    fn params(self) -> &'static [Param] {
        match self {
            Kind::Adjust => &ADJUST,
            Kind::Blur => &BLUR,
            Kind::Sharpen => &SHARPEN,
            Kind::Mosaic => &MOSAIC,
            Kind::Posterize => &POSTERIZE,
            Kind::Denoise => &DENOISE,
            Kind::SoftFocus => &SOFT_FOCUS,
            Kind::Diffuse => &DIFFUSE,
            Kind::OilPaint => &OIL_PAINT,
            Kind::ColorFilter => &COLOR_FILTER,
            Kind::ReplaceColor => &REPLACE_COLOR,
        }
    }

    /// 滑块下面的一行提示（没有就不加这一行）。
    fn note(self) -> Option<&'static str> {
        match self {
            Kind::ReplaceColor => Some("在图上点选要替换的颜色"),
            Kind::Adjust
            | Kind::Blur
            | Kind::Sharpen
            | Kind::Mosaic
            | Kind::Posterize
            | Kind::Denoise
            | Kind::SoftFocus
            | Kind::Diffuse
            | Kind::OilPaint
            | Kind::ColorFilter => None,
        }
    }
}

/// 替换颜色点选颜色用的：那张图与正显示的那一帧。
struct Pick {
    pic: Arc<Picture>,
    frame: usize,
    /// 左键正按在画面上（按着拖也在取色）。
    held: bool,
}

impl Pick {
    /// 窗口里 `p` 处对着的原图像素（预乘 ARGB）；指在图外就没有。
    fn pixel_at(&self, p: (f64, f64), view: &View) -> Option<u32> {
        let (x, y) = view.to_image(p);
        let bmp = self.pic.frames[self.frame].pyr.base();
        let inside = x >= 0.0 && y >= 0.0 && x < bmp.w as f64 && y < bmp.h as f64;
        inside.then(|| bmp.px[y as usize * bmp.w + x as usize])
    }
}

pub(super) struct State {
    kind: Kind,
    /// 只有替换颜色用得着；别的滤镜不占着这张图。
    pick: Option<Pick>,
}

/// 打开滤镜面板。`pic` 与 `frame` 是正在看的图与当前帧（替换颜色要从中取色）。
pub(super) fn open(kind: Kind, pic: &Arc<Picture>, frame: usize) -> Tool {
    let mut fields: Vec<Field> = kind
        .params()
        .iter()
        .map(|p| Field::slider(p.label, p.min, p.max, p.step, p.default, p.fmt))
        .collect();
    fields.extend(kind.note().map(Field::text));
    fields.extend([
        Field::Gap,
        Field::check("预览", true),
        Field::Gap,
        Field::buttons(vec![
            Button::new("reset", "重置", Role::Normal),
            Button::new("ok", "应用", Role::Primary),
            Button::new("cancel", "取消", Role::Cancel),
        ]),
    ]);
    let mut form = Form::new(kind.title(), fields);
    let pick = (kind == Kind::ReplaceColor).then(|| Pick {
        pic: Arc::clone(pic),
        frame: frame.min(pic.frames.len().saturating_sub(1)),
        held: false,
    });
    let state = State { kind, pick };
    state.refresh(&mut form);
    Tool::new(form, super::State::Filter(state))
}

/// 像素数 → 十分之一像素。
fn tenths(pixels: f64) -> u32 {
    (pixels * 10.0).round() as u32
}

impl State {
    /// “预览”开关在表单里的位置：紧接在滑块、提示和一行空隙之后。
    fn preview_field(&self) -> usize {
        self.kind.params().len() + usize::from(self.kind.note().is_some()) + 1
    }

    /// 表单里现在调出来的滤镜。
    fn fx(&self, form: &Form) -> Fx {
        let v = |i: usize| form.slider(i);
        let int = |i: usize| v(i).round() as i32;
        let uint = |i: usize| v(i).round() as u32;
        match self.kind {
            Kind::Adjust => Fx::Adjust(Adjust {
                brightness: int(0),
                contrast: int(1),
                gamma: (v(2) * 100.0).round() as u32,
                saturation: int(3),
                hue: int(4),
            }),
            Kind::Blur => Fx::Blur {
                radius: tenths(v(0)),
            },
            Kind::Sharpen => Fx::Sharpen {
                amount: uint(0),
                radius: tenths(v(1)),
                threshold: uint(2),
            },
            Kind::Mosaic => Fx::Pixelate { block: uint(0) },
            Kind::Posterize => Fx::Posterize { levels: uint(0) },
            Kind::Denoise => Fx::Denoise {
                radius: uint(0),
                amount: uint(1),
            },
            Kind::SoftFocus => Fx::SoftFocus {
                radius: tenths(v(0)),
                amount: uint(1),
            },
            Kind::Diffuse => Fx::Diffuse { distance: uint(0) },
            Kind::OilPaint => Fx::OilPaint {
                radius: uint(0),
                levels: uint(1),
            },
            Kind::ColorFilter => Fx::Tint {
                hue: uint(0),
                density: uint(1),
            },
            Kind::ReplaceColor => Fx::Recolor {
                hue: uint(0),
                range: uint(1),
                shift: int(2),
                saturation: int(3),
                lightness: int(4),
            },
        }
    }

    /// 画面上该按什么滤镜预览：开着“预览”、而且这组参数真会改动图像。
    pub(super) fn preview(&self, form: &Form) -> Option<Fx> {
        let fx = self.fx(form);
        (form.checked(self.preview_field()) && !fx.is_noop()).then_some(fx)
    }

    /// 有哪根滑块不在初始位置。
    fn touched(&self, form: &Form) -> bool {
        self.kind
            .params()
            .iter()
            .enumerate()
            .any(|(i, p)| (form.slider(i) - p.default).abs() > 1e-9)
    }

    fn reset(&self, form: &mut Form) {
        for (i, p) in self.kind.params().iter().enumerate() {
            form.set_slider(i, p.default);
        }
    }

    /// 按现在的参数启用或停用“应用”（什么也不改就没必要应用）与“重置”。
    fn refresh(&self, form: &mut Form) {
        form.set_enabled("ok", !self.fx(form).is_noop());
        form.set_enabled("reset", self.touched(form));
    }

    /// 取 `p` 处像素的色相当作目标色相。灰色的、透明的没有色相，不理。
    fn pick_at(&mut self, p: (f64, f64), view: &View, form: &mut Form) {
        let Some(px) = self.pick.as_ref().and_then(|pick| pick.pixel_at(p, view)) else {
            return;
        };
        if let Some(hue) = hue_of(px) {
            form.set_slider(TARGET_HUE, f64::from(hue));
            self.refresh(form);
        }
    }

    /// 在画面上 `p` 处按下左键：替换颜色在图内取色并接手，返回是否接手（别的滤镜、点在图外都不接手）。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        let Some(pick) = &mut self.pick else {
            return false;
        };
        if pick.pixel_at(p, view).is_none() {
            return false;
        }
        pick.held = true;
        self.pick_at(p, view, form);
        true
    }

    /// 按着左键移动到 `p`：接着取色；返回是否正在取色。
    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        if !self.dragging() {
            return false;
        }
        self.pick_at(p, view, form);
        true
    }

    /// 松开左键：返回之前是不是在取色。
    pub(super) fn release(&mut self) -> bool {
        self.pick
            .as_mut()
            .is_some_and(|pick| std::mem::take(&mut pick.held))
    }

    pub(super) fn dragging(&self) -> bool {
        self.pick.as_ref().is_some_and(|pick| pick.held)
    }

    /// 指针在画面上 `p` 处的光标：能取色的地方是十字。
    pub(super) fn cursor(&self, p: (f64, f64), view: &View) -> CursorIcon {
        match &self.pick {
            Some(pick) if pick.pixel_at(p, view).is_some() => CursorIcon::Crosshair,
            _ => CursorIcon::Default,
        }
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None => return Outcome::Stay,
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                let fx = self.fx(form);
                return if fx.is_noop() {
                    Outcome::Stay
                } else {
                    Outcome::Apply(EditOp::Effect(fx))
                };
            }
            Event::Button("reset") => self.reset(form),
            // 别的按钮这里没有；滑块与“预览”开关变了，只需要刷新按钮、重绘
            Event::Button(_) | Event::Changed(_) => {}
        }
        self.refresh(form);
        Outcome::Stay
    }
}
