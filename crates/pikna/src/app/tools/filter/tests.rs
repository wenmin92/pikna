use std::time::Duration;

use pikna_raster::Bitmap;
use winit::window::CursorIcon;

use super::*;
use crate::codec::{Decoded, Frame};
use crate::i18n::{with_lang, Lang};
use crate::picture;
use crate::ui::form::layout::fits_a_note_line;
use crate::ui::form::{Key, Mods};

const KINDS: [Kind; 14] = [
    Kind::Adjust,
    Kind::Levels,
    Kind::Tone,
    Kind::Balance,
    Kind::Blur,
    Kind::Sharpen,
    Kind::Mosaic,
    Kind::Posterize,
    Kind::Denoise,
    Kind::SoftFocus,
    Kind::Diffuse,
    Kind::OilPaint,
    Kind::ColorFilter,
    Kind::ReplaceColor,
];

/// 任意一张图上开面板（不取色的滤镜用不着图里有什么）。
fn open(kind: Kind) -> Tool {
    super::open(kind, &Arc::new(picture::blank(8, 8)), 0)
}

/// 一排颜色各异的像素：红、绿、灰、全透明。
fn swatches() -> Arc<Picture> {
    let px = vec![0xFFFF0000, 0xFF00FF00, 0xFF808080, 0x00000000];
    Arc::new(Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(4, 1, px, false),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    )))
}

fn view_at_100_percent() -> View {
    View {
        zoom: 1.0,
        ox: 0.0,
        oy: 0.0,
    }
}

/// 第 `i` 个像素中心在窗口里的位置（图以 100% 贴在窗口左上角）。
fn at(i: usize) -> (f64, f64) {
    (i as f64 + 0.5, 0.5)
}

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

/// 把第 `i` 根滑块（按 `Kind::params` 的次序数）拨到 `v`，并通知工具。
fn set(tool: &mut Tool, i: usize, v: f64) -> Outcome {
    let at = state(tool).slider_at(i);
    tool.form.set_slider(at, v);
    tool.on_event(Event::Changed(at))
}

/// 第 `i` 根滑块现在的值。
fn slider(tool: &Tool, i: usize) -> f64 {
    tool.form.slider(state(tool).slider_at(i))
}

fn click(tool: &mut Tool, id: &'static str) -> Outcome {
    tool.on_event(Event::Button(id))
}

fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods::default());
    tool.on_event(ev)
}

/// 面板最下面那一行按钮：在“预览”开关后面隔一行空隙。
fn buttons(tool: &Tool) -> &[Button] {
    let at = state(tool).preview_field() + 2;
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
        // 色阶的滑块前面有一个“通道”选项，别的面板直接从滑块起
        let lead = kind.lead();
        assert_eq!(lead, usize::from(kind == Kind::Levels), "{kind:?}");
        for i in 0..lead {
            assert!(
                matches!(tool.form.field(i), Some(Field::Choice(_))),
                "{kind:?} 第 {i} 项"
            );
        }
        let n = kind.params().len();
        for i in lead..lead + n {
            assert!(
                matches!(tool.form.field(i), Some(Field::Slider(_))),
                "{kind:?} 第 {i} 项"
            );
        }
        // 有提示的话紧跟在滑块后面，然后是空隙
        let gap = if kind.note().is_some() {
            assert!(
                matches!(tool.form.field(lead + n), Some(Field::Text(_))),
                "{kind:?}"
            );
            lead + n + 1
        } else {
            lead + n
        };
        assert!(matches!(tool.form.field(gap), Some(Field::Gap)), "{kind:?}");
        assert!(tool.form.checked(gap + 1), "{kind:?}：预览默认开着");
        assert_eq!(state(&tool).preview_field(), gap + 1);
        // 色阶多一个“自动”按钮
        let want: &[&str] = if kind == Kind::Levels {
            &["auto", "reset", "ok", "cancel"]
        } else {
            &["reset", "ok", "cancel"]
        };
        let ids: Vec<&str> = buttons(&tool).iter().map(|b| b.id).collect();
        assert_eq!(ids, want, "{kind:?}");
        // 每根滑块从初始值起步，且初始值落在范围里
        for (i, p) in kind.params().iter().enumerate() {
            assert_eq!(slider(&tool, i), p.default, "{kind:?} {}", p.label);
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
}

#[test]
fn every_single_slider_filter_is_valid_across_its_whole_range() {
    // 范围的两头都是有效的参数（降噪、柔焦要看另一根滑块，不在此列）
    for kind in [Kind::Mosaic, Kind::Posterize, Kind::Diffuse, Kind::OilPaint] {
        let mut tool = open(kind);
        let p = &kind.params()[0];
        for v in [p.min, p.max] {
            set(&mut tool, 0, v);
            assert!(!fx_of(&tool).is_noop(), "{kind:?} {v}");
        }
    }
}

#[test]
fn denoise_and_soft_focus_start_with_a_visible_effect_and_need_both_sliders() {
    let mut tool = open(Kind::Denoise);
    assert_eq!(
        fx_of(&tool),
        Fx::Denoise {
            radius: 1,
            amount: 100
        }
    );
    assert!(enabled(&tool, "ok") && preview_of(&tool).is_some());
    set(&mut tool, 0, 4.0);
    set(&mut tool, 1, 55.0);
    assert_eq!(
        fx_of(&tool),
        Fx::Denoise {
            radius: 4,
            amount: 55
        }
    );
    set(&mut tool, 1, 0.0);
    assert!(!enabled(&tool, "ok"), "强度 0 等于没降噪");

    let mut tool = open(Kind::SoftFocus);
    assert_eq!(
        fx_of(&tool),
        Fx::SoftFocus {
            radius: 60,
            amount: 60
        }
    );
    set(&mut tool, 0, 12.5);
    assert_eq!(
        fx_of(&tool),
        Fx::SoftFocus {
            radius: 125,
            amount: 60
        }
    );
    set(&mut tool, 1, 0.0);
    assert!(!enabled(&tool, "ok"), "强度 0 等于没有光晕");
    set(&mut tool, 1, 30.0);
    set(&mut tool, 0, 0.1);
    assert!(enabled(&tool, "ok"), "半径的下限是 0.1，不会取到 0");
}

#[test]
fn diffuse_oil_paint_and_color_filter_map_their_sliders() {
    let mut tool = open(Kind::Diffuse);
    assert_eq!(fx_of(&tool), Fx::Diffuse { distance: 4 });
    set(&mut tool, 0, 17.0);
    assert_eq!(fx_of(&tool), Fx::Diffuse { distance: 17 });

    let mut tool = open(Kind::OilPaint);
    assert_eq!(
        fx_of(&tool),
        Fx::OilPaint {
            radius: 3,
            levels: 24
        }
    );
    set(&mut tool, 0, 6.0);
    set(&mut tool, 1, 40.0);
    assert_eq!(
        fx_of(&tool),
        Fx::OilPaint {
            radius: 6,
            levels: 40
        }
    );

    let mut tool = open(Kind::ColorFilter);
    assert_eq!(
        fx_of(&tool),
        Fx::Tint {
            hue: 30,
            density: 25
        }
    );
    set(&mut tool, 0, 200.0);
    set(&mut tool, 1, 80.0);
    assert_eq!(
        fx_of(&tool),
        Fx::Tint {
            hue: 200,
            density: 80
        }
    );
    set(&mut tool, 1, 0.0);
    assert!(!enabled(&tool, "ok"), "浓度 0 等于没蒙色");
}

#[test]
fn replace_color_starts_neutral_and_maps_all_five_sliders() {
    let mut tool = open(Kind::ReplaceColor);
    assert!(fx_of(&tool).is_noop());
    assert!(!enabled(&tool, "ok"), "还没设要换成什么，没什么可应用的");
    assert_eq!(preview_of(&tool), None);
    // 只改“选哪段颜色”不算改动
    set(&mut tool, 0, 200.0);
    set(&mut tool, 1, 45.0);
    assert!(!enabled(&tool, "ok"));
    assert!(enabled(&tool, "reset"));
    // 转色相、调饱和度、调明度，任何一项都算
    for (i, v) in [(2, 60.0), (3, -30.0), (4, 20.0)] {
        let mut tool = open(Kind::ReplaceColor);
        set(&mut tool, i, v);
        assert!(enabled(&tool, "ok"), "第 {i} 项");
        assert!(preview_of(&tool).is_some());
    }
    set(&mut tool, 2, -90.0);
    set(&mut tool, 3, 15.0);
    set(&mut tool, 4, -25.0);
    assert_eq!(
        fx_of(&tool),
        Fx::Recolor {
            hue: 200,
            range: 45,
            shift: -90,
            saturation: 15,
            lightness: -25
        }
    );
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
            assert_eq!(slider(&tool, i), p.default, "{kind:?} {}", p.label);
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
    let mut tool = open(Kind::Denoise);
    assert!(matches!(
        click(&mut tool, "ok"),
        Outcome::Apply(EditOp::Effect(Fx::Denoise {
            radius: 1,
            amount: 100
        }))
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
fn the_preview_switch_sits_after_the_note_on_the_replace_color_panel() {
    let mut tool = open(Kind::ReplaceColor);
    let switch = state(&tool).preview_field();
    assert_eq!(switch, REPLACE_COLOR.len() + 2);
    assert!(matches!(tool.form.field(switch), Some(Field::Check(_))));
    set(&mut tool, 2, 40.0);
    assert!(preview_of(&tool).is_some());
    tool.form.set_checked(switch, false);
    assert_eq!(preview_of(&tool), None);
}

#[test]
fn dragging_a_slider_with_the_keyboard_moves_it_by_its_step() {
    let mut tool = open(Kind::Blur);
    // 焦点落在第一根滑块上：→ 加一个步长（0.1），Home 回到最小
    let ev = tool.form.key(Key::Right, Mods::default());
    assert_eq!(ev, Event::Changed(0));
    tool.on_event(ev);
    assert_eq!(fx_of(&tool), Fx::Blur { radius: 21 });
    let ev = tool.form.key(Key::Home, Mods::default());
    tool.on_event(ev);
    assert_eq!(fx_of(&tool), Fx::Blur { radius: 0 });
    assert!(!enabled(&tool, "ok"));
}

// ---------- 在图上取色 ----------

#[test]
fn pressing_on_the_picture_picks_that_pixels_hue_for_replace_color() {
    let mut tool = super::open(Kind::ReplaceColor, &swatches(), 0);
    let view = view_at_100_percent();
    assert!(
        tool.canvas_press(at(1), &view, 14, 1, false),
        "点在绿色上，取色"
    );
    assert_eq!(tool.form.slider(TARGET_HUE), 120.0);
    assert!(tool.canvas_dragging());
    assert!(tool.canvas_release(), "松开时结束取色");
    assert!(!tool.canvas_dragging());
    // 红色的色相是 0
    assert!(tool.canvas_press(at(0), &view, 14, 1, false));
    assert_eq!(tool.form.slider(TARGET_HUE), 0.0);
    // 取色只改目标色相，不改别的，也不会替自己“应用”
    assert!(fx_of(&tool).is_noop());
    assert!(!enabled(&tool, "ok"));
}

#[test]
fn picking_a_gray_or_clear_pixel_is_absorbed_but_changes_nothing() {
    let mut tool = super::open(Kind::ReplaceColor, &swatches(), 0);
    let view = view_at_100_percent();
    set(&mut tool, TARGET_HUE, 200.0);
    for i in [2, 3] {
        assert!(
            tool.canvas_press(at(i), &view, 14, 1, false),
            "第 {i} 个像素"
        );
        assert_eq!(tool.form.slider(TARGET_HUE), 200.0, "第 {i} 个像素没有色相");
        tool.canvas_release();
    }
}

#[test]
fn dragging_keeps_picking_and_leaving_the_picture_keeps_the_last_color() {
    let mut tool = super::open(Kind::ReplaceColor, &swatches(), 0);
    let view = view_at_100_percent();
    assert!(tool.canvas_press(at(0), &view, 14, 1, false));
    assert!(tool.canvas_drag(at(1), &view), "按着拖，接着取");
    assert_eq!(tool.form.slider(TARGET_HUE), 120.0);
    assert!(
        tool.canvas_drag((50.0, 0.5), &view),
        "拖出图外，仍在取色，颜色留着"
    );
    assert_eq!(tool.form.slider(TARGET_HUE), 120.0);
    assert!(tool.canvas_release());
    assert!(!tool.canvas_drag(at(0), &view), "松开之后移动不再取色");
    assert_eq!(tool.form.slider(TARGET_HUE), 120.0);
    assert!(!tool.canvas_release(), "没有在取色，松开没什么可结束的");
}

#[test]
fn clicks_outside_the_picture_and_other_filters_are_left_alone() {
    let view = view_at_100_percent();
    let mut tool = super::open(Kind::ReplaceColor, &swatches(), 0);
    assert!(
        !tool.canvas_press((50.0, 0.5), &view, 14, 1, false),
        "图外不接手"
    );
    assert!(!tool.canvas_press((0.5, 5.0), &view, 14, 1, false));
    assert!(!tool.canvas_dragging());
    for kind in KINDS.into_iter().filter(|k| *k != Kind::ReplaceColor) {
        let mut tool = super::open(kind, &swatches(), 0);
        assert!(!tool.canvas_press(at(0), &view, 14, 1, false), "{kind:?}");
        assert!(!tool.canvas_dragging(), "{kind:?}");
        assert_eq!(tool.cursor(at(0), &view, 14), CursorIcon::Default);
    }
}

#[test]
fn the_cursor_is_a_crosshair_only_over_the_picture_while_picking_a_color() {
    let tool = super::open(Kind::ReplaceColor, &swatches(), 0);
    let view = view_at_100_percent();
    assert_eq!(tool.cursor(at(0), &view, 14), CursorIcon::Crosshair);
    assert_eq!(tool.cursor((90.0, 0.5), &view, 14), CursorIcon::Default);
    // 图在窗口里偏了、缩放了：认的是图上的像素
    let moved = View {
        zoom: 20.0,
        ox: 100.0,
        oy: 40.0,
    };
    assert_eq!(
        tool.cursor((110.0, 50.0), &moved, 14),
        CursorIcon::Crosshair
    );
    assert_eq!(tool.cursor((10.0, 50.0), &moved, 14), CursorIcon::Default);
}

#[test]
fn the_picked_hue_makes_the_replacement_apply_to_that_color() {
    let mut tool = super::open(Kind::ReplaceColor, &swatches(), 0);
    let view = view_at_100_percent();
    tool.canvas_press(at(1), &view, 14, 1, false);
    tool.canvas_release();
    set(&mut tool, 2, 120.0);
    let Some(fx) = preview_of(&tool) else {
        panic!("该有预览")
    };
    // 绿 → 转 120° → 蓝；红不在范围里，不动
    let img = swatches().frames[0].pyr.base().clone();
    let out = fx.apply(&img, 1.0);
    assert_eq!(out.px[1], 0xFF0000FF);
    assert_eq!(out.px[0], img.px[0]);
}

#[test]
fn only_the_current_frame_of_an_animation_is_sampled() {
    let frames: Vec<Frame> = [0xFFFF0000u32, 0xFF0000FF]
        .into_iter()
        .map(|px| Frame {
            bmp: Bitmap::from_argb(1, 1, vec![px], true),
            delay: Duration::from_millis(40),
        })
        .collect();
    let pic = Arc::new(Picture::from_decoded(Decoded::of(frames, "TEST", None)));
    let view = view_at_100_percent();
    for (frame, hue) in [(0, 0.0), (1, 240.0)] {
        let mut tool = super::open(Kind::ReplaceColor, &pic, frame);
        assert!(tool.canvas_press(at(0), &view, 14, 1, false));
        assert_eq!(tool.form.slider(TARGET_HUE), hue, "第 {frame} 帧");
    }
    // 帧号越界也不出错：落在最后一帧
    let mut tool = super::open(Kind::ReplaceColor, &pic, 99);
    assert!(tool.canvas_press(at(0), &view, 14, 1, false));
    assert_eq!(tool.form.slider(TARGET_HUE), 240.0);
}

// ---------- 色阶、明暗域、色彩平衡 ----------

/// 一条 200 像素的渐变：红 20..=219，绿一律 100（没有范围），蓝反过来 255..=56。
fn ramp() -> Arc<Picture> {
    let px: Vec<u32> = (0..200u32)
        .map(|i| 0xFF00_0000 | ((20 + i) << 16) | (100 << 8) | (255 - i))
        .collect();
    Arc::new(Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(200, 1, px, false),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    )))
}

/// 在色阶面板里选通道，并通知工具。
fn choose(tool: &mut Tool, channel: Channel) {
    let k = CHANNELS
        .iter()
        .position(|&(_, c)| c == channel)
        .expect("通道在选项里");
    tool.form.set_selected(0, k);
    tool.on_event(Event::Changed(0));
}

/// 滑块下面那行提示现在写的是什么。
fn note_of(tool: &Tool) -> &str {
    match tool.form.field(state(tool).note_field()) {
        Some(Field::Text(t)) => t,
        _ => panic!("提示行不在预期的位置"),
    }
}

/// 色阶的黑点、白点现在的位置。
fn ends_of(tool: &Tool) -> (f64, f64) {
    (slider(tool, BLACK), slider(tool, WHITE))
}

#[test]
fn every_fixed_note_fits_on_one_line_of_the_panel() {
    // 同一块地方轮流显示几句话，每句都只占一行，面板的高度才不会跟着跳；英文比中文长，两种语言都得放得下
    let mut too_long = Vec::new();
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            for kind in KINDS {
                if let Some(note) = kind.note() {
                    if !fits_a_note_line(note) {
                        too_long.push(format!("{lang:?} {kind:?}：{note}"));
                    }
                }
            }
            for note in [LEVELS_NOTE.tr(), LEVELS_NO_RANGE.tr()] {
                if !fits_a_note_line(note) {
                    too_long.push(format!("{lang:?} {note}"));
                }
            }
        });
    }
    assert!(too_long.is_empty(), "一行放不下：{too_long:#?}");
}

#[test]
fn levels_start_neutral_on_every_channel_with_nothing_to_apply() {
    let mut tool = open(Kind::Levels);
    assert_eq!(
        fx_of(&tool),
        Fx::Levels {
            channel: Channel::All,
            black: 0,
            white: 255,
            gamma: 100
        }
    );
    assert!(!enabled(&tool, "ok") && !enabled(&tool, "reset"));
    assert!(enabled(&tool, "auto"), "“自动”随时能点");
    assert_eq!(preview_of(&tool), None);
    assert!(matches!(click(&mut tool, "ok"), Outcome::Stay));
    assert_eq!(note_of(&tool), LEVELS_NOTE.tr());
}

#[test]
fn each_levels_control_maps_to_its_own_field() {
    let mut tool = open(Kind::Levels);
    choose(&mut tool, Channel::Green);
    set(&mut tool, BLACK, 20.0);
    set(&mut tool, WHITE, 230.0);
    set(&mut tool, 2, 1.4);
    assert_eq!(
        fx_of(&tool),
        Fx::Levels {
            channel: Channel::Green,
            black: 20,
            white: 230,
            gamma: 140
        }
    );
    assert!(enabled(&tool, "ok") && enabled(&tool, "reset"));
    assert_eq!(preview_of(&tool), Some(fx_of(&tool)));
    // 黑点白点拉回去，只剩伽马没回 1.00，也算改动
    set(&mut tool, BLACK, 0.0);
    set(&mut tool, WHITE, 255.0);
    assert!(enabled(&tool, "ok"), "伽马还没回 1.00");
    set(&mut tool, 2, 1.0);
    assert!(!enabled(&tool, "ok"), "回到原样就没什么可应用的");
}

#[test]
fn choosing_a_channel_alone_changes_nothing() {
    let mut tool = open(Kind::Levels);
    choose(&mut tool, Channel::Blue);
    assert_eq!(
        fx_of(&tool),
        Fx::Levels {
            channel: Channel::Blue,
            black: 0,
            white: 255,
            gamma: 100
        }
    );
    assert!(!enabled(&tool, "ok"));
    assert!(
        !enabled(&tool, "reset"),
        "通道不是滑块，滑块没动就没什么可重置"
    );
    assert_eq!(preview_of(&tool), None);
}

#[test]
fn the_black_point_always_stays_below_the_white_point() {
    let mut tool = open(Kind::Levels);
    set(&mut tool, WHITE, 50.0);
    set(&mut tool, BLACK, 80.0);
    assert_eq!(ends_of(&tool), (80.0, 81.0), "黑点推着白点走");
    set(&mut tool, WHITE, 40.0);
    assert_eq!(ends_of(&tool), (39.0, 40.0), "白点推着黑点走");
    // 两头到顶也不越界
    set(&mut tool, BLACK, 254.0);
    assert_eq!(ends_of(&tool), (254.0, 255.0));
    set(&mut tool, WHITE, 1.0);
    assert_eq!(ends_of(&tool), (0.0, 1.0));
    // 手里总是一条有效的色阶
    assert!(!fx_of(&tool).is_noop());
    // 伽马滑块不牵动黑白点
    set(&mut tool, 2, 2.0);
    assert_eq!(ends_of(&tool), (0.0, 1.0));
}

#[test]
fn auto_takes_the_ends_of_the_histogram_of_the_chosen_channel() {
    let pic = ramp();
    let bmp = pic.frames[0].pyr.base().clone();
    let mut tool = super::open(Kind::Levels, &pic, 0);
    // 红是 20..=219 的渐变：两头各舍掉一点
    choose(&mut tool, Channel::Red);
    assert!(matches!(click(&mut tool, "auto"), Outcome::Stay));
    let (black, white) = auto_range(&bmp, Channel::Red).expect("红有范围");
    assert!((20..=40).contains(&black) && (200..=219).contains(&white));
    assert_eq!(ends_of(&tool), (f64::from(black), f64::from(white)));
    assert_eq!(
        fx_of(&tool),
        Fx::Levels {
            channel: Channel::Red,
            black,
            white,
            gamma: 100
        }
    );
    assert!(enabled(&tool, "ok") && enabled(&tool, "reset"));
    assert_eq!(note_of(&tool), LEVELS_NOTE.tr());
    // 蓝反着走：范围在另一头，同样取得到
    choose(&mut tool, Channel::Blue);
    click(&mut tool, "auto");
    let (black, white) = auto_range(&bmp, Channel::Blue).expect("蓝有范围");
    assert!((56..=76).contains(&black) && (235..=255).contains(&white));
    assert_eq!(ends_of(&tool), (f64::from(black), f64::from(white)));
    // 三个通道加在一起看，也取得到
    choose(&mut tool, Channel::All);
    click(&mut tool, "auto");
    let (black, white) = auto_range(&bmp, Channel::All).expect("整体有范围");
    assert_eq!(ends_of(&tool), (f64::from(black), f64::from(white)));
    assert!(black < white);
}

#[test]
fn auto_says_so_when_the_channel_has_no_range_and_leaves_the_sliders_alone() {
    let mut tool = super::open(Kind::Levels, &ramp(), 0);
    set(&mut tool, BLACK, 30.0);
    set(&mut tool, WHITE, 200.0);
    choose(&mut tool, Channel::Green);
    assert!(matches!(click(&mut tool, "auto"), Outcome::Stay));
    assert_eq!(ends_of(&tool), (30.0, 200.0), "绿一律 100，没有范围可拉");
    assert_eq!(note_of(&tool), LEVELS_NO_RANGE.tr());
    // 换个有范围的通道再点，提示换回来
    choose(&mut tool, Channel::Red);
    click(&mut tool, "auto");
    assert_eq!(note_of(&tool), LEVELS_NOTE.tr());
    assert_ne!(ends_of(&tool), (30.0, 200.0));
}

#[test]
fn auto_on_a_picture_with_nothing_visible_has_no_range_either() {
    // 全透明的像素不算数
    let pic = Arc::new(Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(4, 4, vec![0; 16], false),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    )));
    let mut tool = super::open(Kind::Levels, &pic, 0);
    click(&mut tool, "auto");
    assert_eq!(ends_of(&tool), (0.0, 255.0));
    assert_eq!(note_of(&tool), LEVELS_NO_RANGE.tr());
    assert!(!enabled(&tool, "ok"));
}

#[test]
fn levels_reset_brings_back_the_sliders_and_the_note_but_keeps_the_channel() {
    let mut tool = super::open(Kind::Levels, &ramp(), 0);
    choose(&mut tool, Channel::Green);
    click(&mut tool, "auto");
    assert_eq!(note_of(&tool), LEVELS_NO_RANGE.tr());
    choose(&mut tool, Channel::Red);
    click(&mut tool, "auto");
    set(&mut tool, 2, 1.8);
    assert!(enabled(&tool, "reset"));
    choose(&mut tool, Channel::Green);
    click(&mut tool, "auto");
    assert_eq!(note_of(&tool), LEVELS_NO_RANGE.tr());
    assert!(matches!(click(&mut tool, "reset"), Outcome::Stay));
    assert_eq!(ends_of(&tool), (0.0, 255.0));
    assert_eq!(slider(&tool, 2), 1.0);
    assert_eq!(note_of(&tool), LEVELS_NOTE.tr());
    assert_eq!(tool.form.selected(0), 2, "通道还停在绿上");
    assert!(!enabled(&tool, "reset"));
}

#[test]
fn only_the_levels_panel_has_an_auto_button() {
    for kind in KINDS {
        let mut tool = open(kind);
        let had = enabled(&tool, "auto");
        assert_eq!(had, kind == Kind::Levels, "{kind:?}");
        // 别的面板没有“自动”按钮：就算收到这个事件也什么都不动
        let before = fx_of(&tool);
        click(&mut tool, "auto");
        assert_eq!(fx_of(&tool), before, "{kind:?}");
    }
}

#[test]
fn tone_maps_its_two_sliders_and_starts_neutral() {
    let mut tool = open(Kind::Tone);
    assert_eq!(
        fx_of(&tool),
        Fx::Tone {
            shadows: 0,
            highlights: 0
        }
    );
    assert!(!enabled(&tool, "ok") && !enabled(&tool, "reset"));
    assert_eq!(preview_of(&tool), None);
    set(&mut tool, 0, 40.0);
    assert_eq!(
        fx_of(&tool),
        Fx::Tone {
            shadows: 40,
            highlights: 0
        }
    );
    assert!(enabled(&tool, "ok") && enabled(&tool, "reset"));
    set(&mut tool, 1, -30.0);
    assert_eq!(
        fx_of(&tool),
        Fx::Tone {
            shadows: 40,
            highlights: -30
        }
    );
    assert_eq!(preview_of(&tool), Some(fx_of(&tool)));
    set(&mut tool, 0, 0.0);
    assert!(enabled(&tool, "ok"), "只动高光也算改动");
    assert_eq!(note_of(&tool), "正数提亮，负数压暗");
}

#[test]
fn balance_maps_its_three_sliders_and_starts_neutral() {
    let mut tool = open(Kind::Balance);
    assert_eq!(
        fx_of(&tool),
        Fx::Balance {
            red: 0,
            green: 0,
            blue: 0
        }
    );
    assert!(!enabled(&tool, "ok") && !enabled(&tool, "reset"));
    for (i, v) in [(0, 25.0), (1, -40.0), (2, 70.0)] {
        let mut tool = open(Kind::Balance);
        set(&mut tool, i, v);
        assert!(enabled(&tool, "ok"), "第 {i} 项");
        assert!(preview_of(&tool).is_some());
    }
    set(&mut tool, 0, 25.0);
    set(&mut tool, 1, -40.0);
    set(&mut tool, 2, 70.0);
    assert_eq!(
        fx_of(&tool),
        Fx::Balance {
            red: 25,
            green: -40,
            blue: 70
        }
    );
    assert!(matches!(
        click(&mut tool, "ok"),
        Outcome::Apply(EditOp::Effect(Fx::Balance { red: 25, .. }))
    ));
}

#[test]
fn levels_tone_and_balance_are_valid_across_their_whole_range() {
    // 范围的两头都是有效的参数；只有恰好落在初始值上的才等于没动
    for kind in [Kind::Levels, Kind::Tone, Kind::Balance] {
        for (i, p) in kind.params().iter().enumerate() {
            for v in [p.min, p.max] {
                let mut tool = open(kind);
                set(&mut tool, i, v);
                assert_eq!(
                    fx_of(&tool).is_noop(),
                    v == p.default,
                    "{kind:?} {} = {v}",
                    p.label
                );
                assert_eq!(enabled(&tool, "ok"), v != p.default, "{kind:?} {}", p.label);
            }
        }
    }
}

#[test]
fn applying_levels_hands_over_exactly_the_panel_settings() {
    let mut tool = super::open(Kind::Levels, &ramp(), 0);
    choose(&mut tool, Channel::Red);
    click(&mut tool, "auto");
    let Fx::Levels { black, white, .. } = fx_of(&tool) else {
        panic!("该是色阶")
    };
    match click(&mut tool, "ok") {
        Outcome::Apply(EditOp::Effect(fx)) => assert_eq!(
            fx,
            Fx::Levels {
                channel: Channel::Red,
                black,
                white,
                gamma: 100
            }
        ),
        _ => panic!("应当执行色阶"),
    }
}
