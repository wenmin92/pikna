//! 滤镜工具：色彩校正、模糊、锐化、马赛克、色调分离。
//!
//! 面板是几根参数滑块加一个“预览”开关：拖动时画面上实时显示效果（见 [`super::preview`]），
//! 按“应用”才真正对整幅图动手。没有参数的效果（黑白、反色……）不开面板，菜单里一点即用。

use imago_raster::{Adjust, Fx};

use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::ui::form::{Button, Event, Field, Fmt, Form, Role};

/// 带参数的滤镜。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum Kind {
    /// 亮度、对比度、伽马、饱和度、色相。
    Adjust,
    Blur,
    Sharpen,
    Mosaic,
    Posterize,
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

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Kind::Adjust => "色彩校正",
            Kind::Blur => "模糊",
            Kind::Sharpen => "锐化",
            Kind::Mosaic => "马赛克",
            Kind::Posterize => "色调分离",
        }
    }

    fn params(self) -> &'static [Param] {
        match self {
            Kind::Adjust => &ADJUST,
            Kind::Blur => &BLUR,
            Kind::Sharpen => &SHARPEN,
            Kind::Mosaic => &MOSAIC,
            Kind::Posterize => &POSTERIZE,
        }
    }
}

pub(super) struct State {
    kind: Kind,
}

pub(super) fn open(kind: Kind) -> Tool {
    let mut fields: Vec<Field> = kind
        .params()
        .iter()
        .map(|p| Field::slider(p.label, p.min, p.max, p.step, p.default, p.fmt))
        .collect();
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
    let state = State { kind };
    state.refresh(&mut form);
    Tool::new(form, super::State::Filter(state))
}

/// 像素数 → 十分之一像素。
fn tenths(pixels: f64) -> u32 {
    (pixels * 10.0).round() as u32
}

impl State {
    /// “预览”开关在表单里的位置：紧接在滑块和一行空隙之后。
    fn preview_field(&self) -> usize {
        self.kind.params().len() + 1
    }

    /// 表单里现在调出来的滤镜。
    fn fx(&self, form: &Form) -> Fx {
        let v = |i: usize| form.slider(i);
        let int = |i: usize| v(i).round() as i32;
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
                amount: v(0).round() as u32,
                radius: tenths(v(1)),
                threshold: v(2).round() as u32,
            },
            Kind::Mosaic => Fx::Pixelate {
                block: v(0).round() as u32,
            },
            Kind::Posterize => Fx::Posterize {
                levels: v(0).round() as u32,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::form::{Key, Mods};

    const KINDS: [Kind; 5] = [
        Kind::Adjust,
        Kind::Blur,
        Kind::Sharpen,
        Kind::Mosaic,
        Kind::Posterize,
    ];

    fn state(tool: &Tool) -> &State {
        match &tool.state {
            super::super::State::Filter(s) => s,
            _ => panic!("不是滤镜工具"),
        }
    }

    fn fx_of(tool: &Tool) -> Fx {
        state(tool).fx(&tool.form)
    }

    fn preview_of(tool: &Tool) -> Option<Fx> {
        tool.preview_fx()
    }

    /// 把第 `i` 根滑块拨到 `v`，并通知工具。
    fn set(tool: &mut Tool, i: usize, v: f64) -> Outcome {
        tool.form.set_slider(i, v);
        tool.on_event(Event::Changed(i))
    }

    fn click(tool: &mut Tool, id: &'static str) -> Outcome {
        tool.on_event(Event::Button(id))
    }

    fn press(tool: &mut Tool, key: Key) -> Outcome {
        let ev = tool.form.key(key, Mods { shift: false });
        tool.on_event(ev)
    }

    /// 面板最下面那一行按钮。
    fn buttons(tool: &Tool) -> &[Button] {
        let at = state(tool).kind.params().len() + 3;
        match tool.form.field(at) {
            Some(Field::Buttons(bs)) => bs,
            _ => panic!("按钮行不在预期的位置"),
        }
    }

    fn enabled(tool: &Tool, id: &str) -> bool {
        buttons(tool)
            .iter()
            .find(|b| b.id == id)
            .is_some_and(|b| b.enabled)
    }

    #[test]
    fn every_panel_has_its_sliders_then_the_preview_switch_then_the_buttons() {
        for kind in KINDS {
            let tool = open(kind);
            let n = kind.params().len();
            for i in 0..n {
                assert!(
                    matches!(tool.form.field(i), Some(Field::Slider(_))),
                    "{kind:?} 第 {i} 项"
                );
            }
            assert!(matches!(tool.form.field(n), Some(Field::Gap)), "{kind:?}");
            assert!(tool.form.checked(n + 1), "{kind:?}：预览默认开着");
            assert_eq!(state(&tool).preview_field(), n + 1);
            assert_eq!(buttons(&tool).len(), 3, "{kind:?}");
            // 每根滑块从初始值起步，且初始值落在范围里
            for (i, p) in kind.params().iter().enumerate() {
                assert_eq!(tool.form.slider(i), p.default, "{kind:?} {}", p.label);
                assert!(
                    p.min <= p.default && p.default <= p.max,
                    "{kind:?} {}",
                    p.label
                );
            }
            assert!(tool.needs_picture(), "{kind:?}：要看着图调");
        }
    }

    #[test]
    fn color_adjustment_starts_neutral_so_there_is_nothing_to_apply_yet() {
        let mut tool = open(Kind::Adjust);
        assert_eq!(fx_of(&tool), Fx::Adjust(Adjust::NEUTRAL));
        assert!(!enabled(&tool, "ok"));
        assert!(!enabled(&tool, "reset"));
        assert_eq!(preview_of(&tool), None, "没改动就不必预览");
        assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
        assert!(matches!(press(&mut tool, Key::Enter), Outcome::Stay));
    }

    #[test]
    fn each_adjustment_slider_maps_to_its_own_field() {
        let mut tool = open(Kind::Adjust);
        set(&mut tool, 0, 20.0);
        set(&mut tool, 1, -35.0);
        set(&mut tool, 2, 1.25);
        set(&mut tool, 3, 60.0);
        set(&mut tool, 4, -120.0);
        assert_eq!(
            fx_of(&tool),
            Fx::Adjust(Adjust {
                brightness: 20,
                contrast: -35,
                gamma: 125,
                saturation: 60,
                hue: -120,
            })
        );
        assert!(enabled(&tool, "ok") && enabled(&tool, "reset"));
        assert_eq!(preview_of(&tool), Some(fx_of(&tool)));
    }

    #[test]
    fn the_gamma_slider_survives_float_tails_and_its_limits() {
        let mut tool = open(Kind::Adjust);
        for (v, want) in [
            (0.1, 10),
            (0.29, 29),
            (0.07 + 0.03, 10),
            (3.0, 300),
            (1.0, 100),
        ] {
            set(&mut tool, 2, v);
            let Fx::Adjust(a) = fx_of(&tool) else {
                panic!()
            };
            assert_eq!(a.gamma, want, "伽马 {v}");
        }
        // 超出范围的值被滑块压回范围
        set(&mut tool, 2, 9.0);
        let Fx::Adjust(a) = fx_of(&tool) else {
            panic!()
        };
        assert_eq!(a.gamma, 300);
    }

    #[test]
    fn blur_radius_is_in_tenths_of_a_pixel() {
        let mut tool = open(Kind::Blur);
        // 默认 2.0 像素就有效果，直接可以应用
        assert_eq!(fx_of(&tool), Fx::Blur { radius: 20 });
        assert!(enabled(&tool, "ok"));
        assert!(!enabled(&tool, "reset"));
        set(&mut tool, 0, 3.7);
        assert_eq!(fx_of(&tool), Fx::Blur { radius: 37 });
        assert!(enabled(&tool, "reset"));
        set(&mut tool, 0, 0.0);
        assert_eq!(fx_of(&tool), Fx::Blur { radius: 0 });
        assert!(!enabled(&tool, "ok"), "半径 0 等于没模糊");
        assert_eq!(preview_of(&tool), None);
    }

    #[test]
    fn sharpen_needs_both_an_amount_and_a_radius() {
        let mut tool = open(Kind::Sharpen);
        assert_eq!(
            fx_of(&tool),
            Fx::Sharpen {
                amount: 100,
                radius: 10,
                threshold: 0
            }
        );
        assert!(enabled(&tool, "ok"));
        set(&mut tool, 2, 12.0);
        set(&mut tool, 1, 2.5);
        assert_eq!(
            fx_of(&tool),
            Fx::Sharpen {
                amount: 100,
                radius: 25,
                threshold: 12
            }
        );
        set(&mut tool, 0, 0.0);
        assert!(!enabled(&tool, "ok"), "数量 0 等于没锐化");
    }

    #[test]
    fn mosaic_and_posterize_start_with_a_visible_effect() {
        let tool = open(Kind::Mosaic);
        assert_eq!(fx_of(&tool), Fx::Pixelate { block: 8 });
        assert!(enabled(&tool, "ok"));
        let mut tool = open(Kind::Posterize);
        assert_eq!(fx_of(&tool), Fx::Posterize { levels: 4 });
        set(&mut tool, 0, 2.0);
        assert_eq!(fx_of(&tool), Fx::Posterize { levels: 2 });
        // 范围的两头都是有效的参数
        for kind in [Kind::Mosaic, Kind::Posterize] {
            let mut tool = open(kind);
            let p = &kind.params()[0];
            for v in [p.min, p.max] {
                set(&mut tool, 0, v);
                assert!(!fx_of(&tool).is_noop(), "{kind:?} {v}");
            }
        }
    }

    #[test]
    fn reset_puts_every_slider_back_and_is_only_offered_when_something_moved() {
        for kind in KINDS {
            let mut tool = open(kind);
            for (i, p) in kind.params().iter().enumerate() {
                set(&mut tool, i, p.max);
            }
            assert!(enabled(&tool, "reset"), "{kind:?}");
            assert!(matches!(click(&mut tool, "reset"), Outcome::Stay));
            for (i, p) in kind.params().iter().enumerate() {
                assert_eq!(tool.form.slider(i), p.default, "{kind:?} {}", p.label);
            }
            assert!(!enabled(&tool, "reset"), "{kind:?}");
        }
    }

    #[test]
    fn reset_leaves_the_preview_switch_alone() {
        let mut tool = open(Kind::Blur);
        let switch = state(&tool).preview_field();
        tool.form.set_checked(switch, false);
        set(&mut tool, 0, 9.0);
        click(&mut tool, "reset");
        assert!(!tool.form.checked(switch));
    }

    #[test]
    fn apply_hands_over_the_filter_as_one_edit() {
        let mut tool = open(Kind::Blur);
        set(&mut tool, 0, 4.0);
        match click(&mut tool, "ok") {
            Outcome::Apply(EditOp::Effect(Fx::Blur { radius })) => assert_eq!(radius, 40),
            _ => panic!("应当执行模糊"),
        }
        let mut tool = open(Kind::Sharpen);
        assert!(matches!(
            press(&mut tool, Key::Enter),
            Outcome::Apply(EditOp::Effect(Fx::Sharpen { amount: 100, .. }))
        ));
    }

    #[test]
    fn cancel_and_escape_close_the_panel() {
        for kind in KINDS {
            let mut tool = open(kind);
            assert!(matches!(click(&mut tool, "cancel"), Outcome::Close));
            assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
            assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
        }
    }

    #[test]
    fn the_preview_switch_turns_the_live_preview_off_and_on() {
        let mut tool = open(Kind::Blur);
        let switch = state(&tool).preview_field();
        assert_eq!(preview_of(&tool), Some(Fx::Blur { radius: 20 }));
        tool.form.set_checked(switch, false);
        tool.on_event(Event::Changed(switch));
        assert_eq!(preview_of(&tool), None);
        // 关着预览照样能应用
        assert!(matches!(click(&mut tool, "ok"), Outcome::Apply(_)));
        tool.form.set_checked(switch, true);
        assert_eq!(preview_of(&tool), Some(Fx::Blur { radius: 20 }));
    }

    #[test]
    fn dragging_a_slider_with_the_keyboard_moves_it_by_its_step() {
        let mut tool = open(Kind::Blur);
        // 焦点落在第一根滑块上：→ 加一个步长（0.1），Home 回到最小
        let ev = tool.form.key(Key::Right, Mods { shift: false });
        assert_eq!(ev, Event::Changed(0));
        tool.on_event(ev);
        assert_eq!(fx_of(&tool), Fx::Blur { radius: 21 });
        let ev = tool.form.key(Key::Home, Mods { shift: false });
        tool.on_event(ev);
        assert_eq!(fx_of(&tool), Fx::Blur { radius: 0 });
        assert!(!enabled(&tool, "ok"));
    }
}
