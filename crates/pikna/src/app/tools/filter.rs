//! 滤镜工具：色彩校正、色阶、明暗域、色彩平衡、模糊、锐化、马赛克、色调分离，
//! 以及降噪、柔焦、扩散、油画、颜色滤镜、替换颜色。
//!
//! 面板是几根参数滑块加一个“预览”开关：拖动时画面上实时显示效果（见 [`super::preview`]），
//! 按“应用”才真正对整幅图动手。没有参数的效果（黑白、反色、均衡化、自动色阶……）不开面板，
//! 菜单里一点即用。
//!
//! 替换颜色还接管画面：在图上按下（可以按着拖）就取那个像素的色相当作“目标色相”。
//! 色阶多一个“通道”选项（全部、红、绿、蓝各调各的）和一个“自动”按钮：按这张图的直方图定下黑点与白点。

use std::sync::Arc;

use pikna_raster::{auto_range, hue_of, Adjust, Bitmap, Channel, Fx};
use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, Msg};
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
    /// 色阶：通道、黑点、白点、伽马；“自动”按直方图取黑点与白点。
    Levels,
    /// 明暗域：分别调暗部与亮部的明度。
    Tone,
    /// 色彩平衡：青—红、洋红—绿、黄—蓝。
    Balance,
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
    label: Msg,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
    fmt: Fmt,
}

const fn param(label: Msg, min: f64, max: f64, step: f64, default: f64, fmt: Fmt) -> Param {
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
    param(n_("亮度"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("对比度"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("伽马"), 0.1, 3.0, 0.01, 1.0, Fmt::Fixed(2)),
    param(n_("饱和度"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("色相"), -180.0, 180.0, 1.0, 0.0, Fmt::Degrees),
];
const LEVELS: [Param; 3] = [
    param(n_("黑点"), 0.0, 254.0, 1.0, 0.0, Fmt::Int),
    param(n_("白点"), 1.0, 255.0, 1.0, 255.0, Fmt::Int),
    param(n_("伽马"), 0.1, 3.0, 0.01, 1.0, Fmt::Fixed(2)),
];
const TONE: [Param; 2] = [
    param(n_("阴影"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("高光"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
];
const BALANCE: [Param; 3] = [
    param(n_("青—红"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("洋红—绿"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("黄—蓝"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
];
const BLUR: [Param; 1] = [param(n_("半径"), 0.0, 50.0, 0.1, 2.0, Fmt::Fixed(1))];
const SHARPEN: [Param; 3] = [
    param(n_("数量"), 0.0, 500.0, 5.0, 100.0, Fmt::Percent),
    param(n_("半径"), 0.1, 20.0, 0.1, 1.0, Fmt::Fixed(1)),
    param(n_("阈值"), 0.0, 255.0, 1.0, 0.0, Fmt::Int),
];
const MOSAIC: [Param; 1] = [param(n_("方块"), 2.0, 256.0, 1.0, 8.0, Fmt::Int)];
const POSTERIZE: [Param; 1] = [param(n_("色阶"), 2.0, 32.0, 1.0, 4.0, Fmt::Int)];
const DENOISE: [Param; 2] = [
    param(n_("半径"), 1.0, 5.0, 1.0, 1.0, Fmt::Int),
    param(n_("强度"), 0.0, 100.0, 1.0, 100.0, Fmt::Percent),
];
const SOFT_FOCUS: [Param; 2] = [
    param(n_("半径"), 0.1, 100.0, 0.1, 6.0, Fmt::Fixed(1)),
    param(n_("强度"), 0.0, 100.0, 1.0, 60.0, Fmt::Percent),
];
const DIFFUSE: [Param; 1] = [param(n_("距离"), 1.0, 50.0, 1.0, 4.0, Fmt::Int)];
const OIL_PAINT: [Param; 2] = [
    param(n_("笔触"), 1.0, 10.0, 1.0, 3.0, Fmt::Int),
    param(n_("层次"), 4.0, 64.0, 1.0, 24.0, Fmt::Int),
];
const COLOR_FILTER: [Param; 2] = [
    param(n_("色相"), 0.0, 359.0, 1.0, 30.0, Fmt::Hue),
    param(n_("浓度"), 0.0, 100.0, 1.0, 25.0, Fmt::Percent),
];
const REPLACE_COLOR: [Param; 5] = [
    param(n_("目标色相"), 0.0, 359.0, 1.0, 0.0, Fmt::Hue),
    param(n_("范围"), 1.0, 180.0, 1.0, 30.0, Fmt::Degrees),
    param(n_("色相偏移"), -180.0, 180.0, 1.0, 0.0, Fmt::Degrees),
    param(n_("饱和度"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
    param(n_("明度"), -100.0, 100.0, 1.0, 0.0, Fmt::Signed),
];
/// 替换颜色里“目标色相”那根滑块在 [`Kind::params`] 里的次序：在图上点选的结果写到这里。
const TARGET_HUE: usize = 0;

/// 色阶里“黑点”“白点”两根滑块在 [`Kind::params`] 里的次序。
const BLACK: usize = 0;
const WHITE: usize = 1;

/// 色阶面板里“通道”选项的各项。
const CHANNELS: [(Msg, Channel); 4] = [
    (n_("全部"), Channel::All),
    (n_("红"), Channel::Red),
    (n_("绿"), Channel::Green),
    (n_("蓝"), Channel::Blue),
];

/// 色阶面板滑块下面的提示（“自动”之后没有范围可拉时会换成别的话，重置时换回来）。
/// 说明文字不换行，都写到一行放得下。
const LEVELS_NOTE: Msg = n_("“自动”按直方图定黑白点，两头各舍 0.5%");
const LEVELS_NO_RANGE: Msg = n_("没有范围可拉：这个通道的值都一样");

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Adjust => tr("色彩校正"),
            Kind::Levels => tr("色阶"),
            Kind::Tone => tr("明暗域"),
            Kind::Balance => tr("色彩平衡"),
            Kind::Blur => tr("模糊"),
            Kind::Sharpen => tr("锐化"),
            Kind::Mosaic => tr("马赛克"),
            Kind::Posterize => tr("色调分离"),
            Kind::Denoise => tr("降噪"),
            Kind::SoftFocus => tr("柔焦"),
            Kind::Diffuse => tr("扩散"),
            Kind::OilPaint => tr("油画"),
            Kind::ColorFilter => tr("颜色滤镜"),
            Kind::ReplaceColor => tr("替换颜色"),
        }
    }

    fn params(self) -> &'static [Param] {
        match self {
            Kind::Adjust => &ADJUST,
            Kind::Levels => &LEVELS,
            Kind::Tone => &TONE,
            Kind::Balance => &BALANCE,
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

    /// 滑块前面还有几个别的字段（色阶的“通道”选项）。
    fn lead(self) -> usize {
        match self {
            Kind::Levels => 1,
            Kind::Adjust
            | Kind::Tone
            | Kind::Balance
            | Kind::Blur
            | Kind::Sharpen
            | Kind::Mosaic
            | Kind::Posterize
            | Kind::Denoise
            | Kind::SoftFocus
            | Kind::Diffuse
            | Kind::OilPaint
            | Kind::ColorFilter
            | Kind::ReplaceColor => 0,
        }
    }

    /// 滑块下面的一行提示（没有就不加这一行）。
    fn note(self) -> Option<&'static str> {
        match self {
            Kind::ReplaceColor => Some(tr("在图上点选要替换的颜色")),
            Kind::Levels => Some(LEVELS_NOTE.tr()),
            Kind::Tone => Some(tr("正数提亮，负数压暗")),
            Kind::Adjust
            | Kind::Balance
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

/// 面板要读像素的那张图与正显示的那一帧：替换颜色从中取色，色阶从中取“自动”的范围。
struct Source {
    pic: Arc<Picture>,
    frame: usize,
}

impl Source {
    fn bitmap(&self) -> &Bitmap {
        self.pic.frames[self.frame].pyr.base()
    }

    /// 窗口里 `p` 处对着的原图像素（预乘 ARGB）；指在图外就没有。
    fn pixel_at(&self, p: (f64, f64), view: &View) -> Option<u32> {
        let (x, y) = view.to_image(p);
        let bmp = self.bitmap();
        let inside = x >= 0.0 && y >= 0.0 && x < bmp.w as f64 && y < bmp.h as f64;
        inside.then(|| bmp.px[y as usize * bmp.w + x as usize])
    }
}

pub(super) struct State {
    kind: Kind,
    /// 只有替换颜色与色阶用得着；别的滤镜不占着这张图。
    source: Option<Source>,
    /// 替换颜色：左键正按在画面上（按着拖也在取色）。
    picking: bool,
}

/// 打开滤镜面板。`pic` 与 `frame` 是正在看的图与当前帧
/// （替换颜色要从中取色，色阶要从中取“自动”的范围）。
pub(super) fn open(kind: Kind, pic: &Arc<Picture>, frame: usize) -> Tool {
    let mut fields: Vec<Field> = Vec::new();
    if kind == Kind::Levels {
        let channels: Vec<&str> = CHANNELS.iter().map(|&(label, _)| label.tr()).collect();
        fields.push(Field::choice(tr("通道"), &channels, 0));
    }
    fields.extend(
        kind.params()
            .iter()
            .map(|p| Field::slider(p.label.tr(), p.min, p.max, p.step, p.default, p.fmt)),
    );
    fields.extend(kind.note().map(Field::text));
    let mut buttons = vec![
        Button::new("reset", tr("重置"), Role::Normal),
        Button::new("ok", tr("应用"), Role::Primary),
        Button::new("cancel", tr("取消"), Role::Cancel),
    ];
    if kind == Kind::Levels {
        buttons.insert(0, Button::new("auto", tr("自动"), Role::Normal));
    }
    fields.extend([
        Field::Gap,
        Field::check(tr("预览"), true),
        Field::Gap,
        Field::buttons(buttons),
    ]);
    let mut form = Form::new(kind.title(), fields);
    let source = matches!(kind, Kind::ReplaceColor | Kind::Levels).then(|| Source {
        pic: Arc::clone(pic),
        frame: frame.min(pic.frames.len().saturating_sub(1)),
    });
    let state = State {
        kind,
        source,
        picking: false,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Filter(state))
}

/// 像素数 → 十分之一像素。
fn tenths(pixels: f64) -> u32 {
    (pixels * 10.0).round() as u32
}

impl State {
    /// 第 `i` 根滑块（[`Kind::params`] 里的次序）在表单里的位置：色阶的滑块前面还有“通道”选项。
    fn slider_at(&self, i: usize) -> usize {
        self.kind.lead() + i
    }

    /// 滑块下面那行提示在表单里的位置（没有提示的滤镜用不着）。
    fn note_field(&self) -> usize {
        self.slider_at(self.kind.params().len())
    }

    /// “预览”开关在表单里的位置：紧接在滑块、提示和一行空隙之后。
    fn preview_field(&self) -> usize {
        self.note_field() + usize::from(self.kind.note().is_some()) + 1
    }

    /// 色阶面板上选的通道。
    fn channel(&self, form: &Form) -> Channel {
        CHANNELS[form.selected(0).min(CHANNELS.len() - 1)].1
    }

    /// 表单里现在调出来的滤镜。
    fn fx(&self, form: &Form) -> Fx {
        let v = |i: usize| form.slider(self.slider_at(i));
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
            Kind::Levels => Fx::Levels {
                channel: self.channel(form),
                black: uint(BLACK),
                white: uint(WHITE),
                gamma: (v(2) * 100.0).round() as u32,
            },
            Kind::Tone => Fx::Tone {
                shadows: int(0),
                highlights: int(1),
            },
            Kind::Balance => Fx::Balance {
                red: int(0),
                green: int(1),
                blue: int(2),
            },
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
            .any(|(i, p)| (form.slider(self.slider_at(i)) - p.default).abs() > 1e-9)
    }

    /// 滑块都放回初始位置。色阶选的通道不动：换通道是想改另一个通道，不是想重来。
    fn reset(&self, form: &mut Form) {
        for (i, p) in self.kind.params().iter().enumerate() {
            form.set_slider(self.slider_at(i), p.default);
        }
        if self.kind == Kind::Levels {
            form.set_text(self.note_field(), LEVELS_NOTE.tr());
        }
    }

    /// 按现在的参数启用或停用“应用”（什么也不改就没必要应用）与“重置”。
    fn refresh(&self, form: &mut Form) {
        form.set_enabled("ok", !self.fx(form).is_noop());
        form.set_enabled("reset", self.touched(form));
    }

    /// 色阶的“自动”：按这张图的直方图定当前通道的黑点与白点（两头各舍掉 0.5%）。
    /// 没有范围可拉（这个通道里的值都一样）就在提示行里说一声，滑块不动。
    fn auto(&self, form: &mut Form) {
        if self.kind != Kind::Levels {
            return;
        }
        let Some(source) = &self.source else {
            return;
        };
        let note = self.note_field();
        match auto_range(source.bitmap(), self.channel(form)) {
            Some((black, white)) => {
                form.set_slider(self.slider_at(BLACK), f64::from(black));
                form.set_slider(self.slider_at(WHITE), f64::from(white));
                form.set_text(note, LEVELS_NOTE.tr());
            }
            None => form.set_text(note, LEVELS_NO_RANGE.tr()),
        }
    }

    /// 色阶的黑点必须比白点小：拨到相撞时，把另一头推开一档。
    fn keep_apart(&self, form: &mut Form, moved: usize) {
        if self.kind != Kind::Levels {
            return;
        }
        let (black, white) = (self.slider_at(BLACK), self.slider_at(WHITE));
        let (b, w) = (form.slider(black).round(), form.slider(white).round());
        if b < w {
            return;
        }
        if moved == white {
            form.set_slider(black, w - 1.0);
        } else if moved == black {
            form.set_slider(white, b + 1.0);
        }
    }

    /// 取 `p` 处像素的色相当作目标色相。灰色的、透明的没有色相，不理。
    fn pick_at(&mut self, p: (f64, f64), view: &View, form: &mut Form) {
        let Some(px) = self.source.as_ref().and_then(|s| s.pixel_at(p, view)) else {
            return;
        };
        if let Some(hue) = hue_of(px) {
            form.set_slider(self.slider_at(TARGET_HUE), f64::from(hue));
            self.refresh(form);
        }
    }

    /// 在画面上 `p` 处按下左键：替换颜色在图内取色并接手，返回是否接手（别的滤镜、点在图外都不接手）。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &mut Form) -> bool {
        if self.kind != Kind::ReplaceColor {
            return false;
        }
        let Some(source) = &self.source else {
            return false;
        };
        if source.pixel_at(p, view).is_none() {
            return false;
        }
        self.picking = true;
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
        std::mem::take(&mut self.picking)
    }

    pub(super) fn dragging(&self) -> bool {
        self.picking
    }

    /// 指针在画面上 `p` 处的光标：替换颜色时，能取色的地方是十字。
    pub(super) fn cursor(&self, p: (f64, f64), view: &View) -> CursorIcon {
        match &self.source {
            Some(source)
                if self.kind == Kind::ReplaceColor && source.pixel_at(p, view).is_some() =>
            {
                CursorIcon::Crosshair
            }
            _ => CursorIcon::Default,
        }
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => return Outcome::Stay,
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
            Event::Button("auto") => self.auto(form),
            // 滑块与“预览”开关变了，只需要刷新按钮、重绘（色阶的黑点白点另要保持先后）
            Event::Changed(field) => self.keep_apart(form, field),
            // 别的按钮这里没有
            Event::Button(_) => {}
        }
        self.refresh(form);
        Outcome::Stay
    }
}
