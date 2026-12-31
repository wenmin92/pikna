//! Snipaste-aligned annotation tool: flush two-tier zero-padding toolbar,
//! per-tool sub-bars with graphical vector dropdowns, interactive inline sliders,
//! floating visual menus (line style, 8 arrow caps, font family, font size, counter
//! scale/grid, magnifier connectors, corner-radius spin slider, text outline/bg popovers,
//! 2D SV+Hue+Alpha+Eyedropper+Slots color picker, hover-open `⋮` output options),
//! instant OCR/Discard/Pin/Save/Copy/Finish actions, `Alt` 11×11 pixel-grid loupe,
//! and full single-key (`1`–`9`, `B`/`T`/`E`/`N`/`S`) contextual shortcuts.

use std::sync::Arc;

use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::annotate::{
    AnnotationScene, AreaWireKind, BrushArea, CapStyle, CounterBtn, CounterStyle, CursorHint,
    Dihedral, GestureMods, HandleKind, LineStyle, MagConnector, Session, ShapeKind,
    Tool as CoreTool, MAX_CORNER_RADIUS, MAX_COUNTER_SCALE, MAX_WIDTH,
};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::platform::clipboard;
use crate::ui::canvas::Canvas;
use crate::ui::color::{hsv_to_rgb, rgb_to_hsv};
use crate::ui::form::{self, DropVisual, Event, Field, Fmt, Form, Seg};
use crate::ui::hints::HintItem;
use crate::ui::icons::Icon;
use crate::ui::popover::{drop_initial_scroll, PopupAction, PopupSpec};
use crate::ui::text::{FontFamily, Text};
use crate::ui::toolbar::Action;
use crate::view::View;

// Form row indices: Row 1 main bar (0), crisp seam rule (1), Row 2 dynamic tool sub-bar (2),
// plus embedded-dock fallbacks for `⋮` output options (3) and inline HSV+Hex color picker (4..7).
const ROW_MAIN: usize = 0;
const ROW_PARAM: usize = 2;
const ROW_MORE: usize = 3;
const ROW_HUE: usize = 4;
const ROW_SAT: usize = 5;
const ROW_VAL: usize = 6;
const ROW_HEX: usize = 7;

/// Nine Snipaste-aligned tool groups (`1`–`9`).
const TOOL_NAMES: [Msg; 9] = [
    n_("矩形 / 椭圆"),
    n_("折线 / 箭头"),
    n_("画笔"),
    n_("记号笔"),
    n_("马赛克 / 模糊"),
    n_("文字"),
    n_("序号标注"),
    n_("放大镜"),
    n_("橡皮擦"),
];

const TOOL_KEYS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// Names for Snipaste 2.11's default 2×10 palette (tooltips & a11y).
const COLOR_NAMES: [Msg; 20] = [
    n_("黑"),
    n_("深灰"),
    n_("深红"),
    n_("红"),
    n_("橙"),
    n_("黄"),
    n_("绿"),
    n_("青"),
    n_("靛蓝"),
    n_("紫"),
    n_("白"),
    n_("浅灰"),
    n_("棕"),
    n_("粉红"),
    n_("金黄"),
    n_("米黄"),
    n_("黄绿"),
    n_("天蓝"),
    n_("灰蓝"),
    n_("淡紫"),
];

const DEFAULT_CUSTOM: u32 = 0xFFFF_8800; // theme: semantic

/// Screen-space hit tolerance (pixels) for pending resize/rotate/source handles.
const HANDLE_SCREEN: f64 = 10.0;

/// Screen-space length (pixels) of the rotation handle stem above a selected object.
const ROTATE_STEM_SCREEN: f64 = 22.0;

/// Which floating visual popup is currently open beneath the frameless toolbar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OpenPopup {
    LineStyle,
    StartCap,
    EndCap,
    FontFamily,
    FontSize,
    CounterScale,
    CounterNum,
    MagConnector,
    CornerRadius(&'static str),
    TextOutline,
    TextBg,
    ColorPicker,
    OutputMenu,
}

pub(super) struct State {
    session: Session,
    /// Grayscale glyph mask rasterizer (UI thread only, switches `FontFamily` live).
    raster: Box<Text>,
    /// Clean base bitmap while the annotation session is open (never includes baked annotations).
    base: Arc<pikna_raster::Bitmap>,
    /// Clean viewer `Picture` shown underneath the live annotation overlay when re-editing.
    preview_clean: Option<Arc<Picture>>,
    /// True when this session opened an already-annotated picture (allows clearing back to clean).
    had_prior_scene: bool,
    /// True when hosted inside a Pin window (omits OCR and Pin buttons from Row 1).
    for_pin: bool,
    /// Most recent valid custom color.
    custom: u32,
    /// Active floating popup (rendered in owned popup window by `ToolWindow`).
    open_popup: Option<OpenPopup>,
    /// Current scroll offset inside a scrollable floating `DropList`.
    popup_scroll: usize,
    /// Footer readout mode inside `ColorPicker` (`0` = HEX, `1` = RGB, `2` = HSV).
    color_readout_mode: u8,
    /// Which output color swatch (`0` = none, `1` = shadow, `2` = border) is expanded in OutputMenu.
    output_color_target: u8,
    /// True when OutputMenu was opened automatically by hovering `⋮` (auto-closes on leave).
    more_hovered_open: bool,
    /// True while armed to sample a pixel color directly from the canvas.
    eyedropper: bool,
    /// True when `Ctrl`/`Cmd` was held for forced drop-shadow export.
    export_shadow: bool,
    /// Live modifier state mirrored from host for `Alt` pixel-grid loupe & `Shift` HEX/RGB toggle.
    alt_held: bool,
    shift_held: bool,
    /// Toggle between `#RRGGBB` (`false`) and `R, G, B` (`true`) inside the loupe readout.
    loupe_rgb: bool,
    /// Last cursor position mapped to image pixel coords `(ix, iy)`.
    last_cursor_img: (i32, i32),
    /// Detached Row 2 strip form used when floating as two separate windows (`ToolSubWindow`).
    sub_form: Form,
    /// True when hosted by the floating frameless two-window strip shell.
    split_strip: bool,
    /// Embedded-dock fallback flags (only shown when form is embedded in edit-view sidebar).
    more_open: bool,
    picker_open: bool,
    /// Fractional wheel accumulator on the canvas.
    wheel_acc: f64,
    /// Screen position at primary button press (for click vs drag slop).
    press_screen: Option<(f64, f64)>,
}

pub(super) fn open(pic: &Arc<Picture>) -> Tool {
    let (base_pic, prior_scene) = match &pic.annotation {
        Some(anchored) if pic.frames.len() == 1 => {
            (anchored.clean_pic.clone(), Some(&anchored.scene))
        }
        _ => (pic.clone(), None),
    };
    let base = Arc::new(base_pic.frames[0].pyr.base().clone());
    let mut raster = Box::new(Text::new_gray());
    let session = match prior_scene {
        Some(scene) => Session::from_scene(scene, &base, &mut *raster),
        None => Session::new((base.w, base.h)),
    };
    let had_prior_scene = prior_scene.is_some();
    let preview_clean = prior_scene.map(|_| base_pic.clone());
    let (form, sub_form) = build_forms(&session, false);
    let mut state = State {
        session,
        raster,
        base,
        preview_clean,
        had_prior_scene,
        for_pin: false,
        custom: DEFAULT_CUSTOM,
        open_popup: None,
        popup_scroll: 0,
        color_readout_mode: 0,
        output_color_target: 0,
        more_hovered_open: false,
        eyedropper: false,
        export_shadow: false,
        alt_held: false,
        shift_held: false,
        loupe_rgb: false,
        last_cursor_img: (0, 0),
        sub_form,
        split_strip: false,
        more_open: false,
        picker_open: false,
        wheel_acc: 0.0,
        press_screen: None,
    };
    let mut form = form;
    state.sync_form(&mut form);
    Tool::new(form, super::State::Annotate(Box::new(state)))
}

fn build_forms(session: &Session, for_pin: bool) -> (Form, Form) {
    let (h, s, v) = rgb_to_hsv(session.color());
    let mut form = Form::new(
        tr("标注"),
        vec![
            main_strip(session, for_pin),
            Field::Rule,
            param_strip(session, None),
            more_strip(session),
            Field::slider(tr("色相"), 0.0, 360.0, 1.0, h, Fmt::Hue),
            Field::slider(tr("饱和度"), 0.0, 100.0, 1.0, s, Fmt::Percent),
            Field::slider(tr("亮度"), 0.0, 100.0, 1.0, v, Fmt::Percent),
            Field::input(tr("颜色代码"), &super::hex_digits_of(session.color()), 7)
                .with_hint(tr("六位十六进制，如 ff8800")),
        ],
    );
    form.set_strip(true);
    for row in [ROW_MORE, ROW_HUE, ROW_SAT, ROW_VAL, ROW_HEX] {
        form.set_field_hidden(row, true);
    }
    let mut sub_form = Form::new(tr("标注"), vec![param_strip(session, None)]);
    sub_form.set_strip(true);
    sub_form.set_dock(0.0);
    (form, sub_form)
}

fn mod_prefix() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+"
    } else {
        "Ctrl+"
    }
}

/// Row 1 (Snipaste 2.11 exact order):
/// Viewer: `[1..9 Tools] | [A (OCR)] | [Undo] [Redo] | [✕ Discard] [Pin] [Save] [Copy] [✓ Finish] [⋮ Output Options]`.
/// Pin:    `[1..9 Tools] | [Undo] [Redo] | [✕ Discard] [Save] [Copy] [✓ Finish] [⋮ Output Options]`.
fn main_strip(session: &Session, for_pin: bool) -> Field {
    let tool_icons = vec![
        Icon::ShapeGroup,
        Icon::LineArrow,
        Icon::Pen,
        Icon::Marker,
        Icon::Mosaic,
        Icon::TextT,
        Icon::Counter,
        Icon::Magnifier,
        Icon::Eraser,
    ];
    let tool_names: Vec<String> = TOOL_NAMES
        .iter()
        .zip(TOOL_KEYS)
        .map(|(m, k)| format!("{} ({k})", m.tr()))
        .collect();
    let mp = mod_prefix();
    let mut segs = vec![
        Seg::Icons {
            icons: tool_icons,
            names: tool_names,
            selected: session.active_tool().map(CoreTool::index),
        },
        Seg::Sep,
    ];
    if !for_pin {
        segs.push(Seg::Actions {
            icons: vec![Icon::OcrScan],
            ids: vec!["ocr"],
            names: vec![tr("识别文字").to_string()],
            enabled: vec![true],
        });
        segs.push(Seg::Sep);
    }
    segs.push(Seg::Actions {
        icons: vec![Icon::Undo, Icon::Redo],
        ids: vec!["undo", "redo"],
        names: vec![
            format!("{} ({mp}Z)", tr("撤销")),
            format!("{} ({mp}Y)", tr("重做")),
        ],
        enabled: vec![session.can_undo(), session.can_redo()],
    });
    segs.push(Seg::Sep);
    if for_pin {
        segs.push(Seg::Actions {
            icons: vec![Icon::Close, Icon::Save, Icon::Copy, Icon::Check],
            ids: vec!["discard", "save", "copy", "finish"],
            names: vec![
                format!("{} (Esc)", tr("放弃标注")),
                tr_fmt!("保存 ({mp}S，{mp}点击含投影)", mp = mp),
                tr_fmt!("复制图像 ({mp}C，{mp}点击含投影)", mp = mp),
                tr("完成标注").to_string(),
            ],
            enabled: vec![true, true, true, true],
        });
    } else {
        segs.push(Seg::Actions {
            icons: vec![Icon::Close, Icon::Pin, Icon::Save, Icon::Copy, Icon::Check],
            ids: vec!["discard", "pin", "save", "copy", "finish"],
            names: vec![
                format!("{} (Esc)", tr("放弃标注")),
                tr_fmt!("贴到屏幕（{mp}点击含投影）", mp = mp),
                tr_fmt!("保存 ({mp}S，{mp}点击含投影)", mp = mp),
                tr_fmt!("复制图像 ({mp}C，{mp}点击含投影)", mp = mp),
                tr("完成标注").to_string(),
            ],
            enabled: vec![true, true, true, true, true],
        });
    }
    segs.push(Seg::Actions {
        icons: vec![Icon::More],
        ids: vec!["more"],
        names: vec![tr("输出选项：阴影与边框").to_string()],
        enabled: vec![true],
    });
    Field::segments("", segs)
}

fn line_style_name(style: LineStyle) -> &'static str {
    match style {
        LineStyle::Solid => tr("实线"),
        LineStyle::Dashed => tr("虚线"),
        LineStyle::Dotted => tr("点线"),
        LineStyle::DashDot => tr("点划"),
        LineStyle::DashDotDot => tr("双点"),
    }
}

fn cap_name(cap: CapStyle) -> &'static str {
    match cap {
        CapStyle::None => tr("无端点"),
        CapStyle::TBar => tr("平端"),
        CapStyle::Dot => tr("圆点"),
        CapStyle::Diamond => tr("菱形"),
        CapStyle::TaperedArrow => tr("渐粗箭头"),
        CapStyle::OpenArrow => tr("线形箭头"),
        CapStyle::StealthArrow => tr("燕尾箭头"),
        CapStyle::HollowArrow => tr("空心箭头"),
        CapStyle::HollowDot => tr("空心圆点"),
        CapStyle::HollowDiamond => tr("空心菱形"),
    }
}

fn connector_name(conn: MagConnector) -> &'static str {
    match conn {
        MagConnector::LineOnly => tr("单线"),
        MagConnector::LineDot => tr("线+点"),
        MagConnector::LineBox => tr("线+框"),
        MagConnector::TwoLineBox => tr("双线+框"),
    }
}

/// Snipaste `Font scale` (`cbb_fontScale`) presets (`scale * 5 = px`, default `4` -> `20px`).
const FONT_SCALES: [u32; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 16, 18, 20, 24];
/// Snipaste `Counter` scale presets (default `5`).
const COUNTER_SCALES: [usize; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 20];

fn size_dots_seg(session: &Session, active: bool) -> Seg {
    let values = session.width_slots().to_vec();
    let names = values
        .iter()
        .map(|&px| tr_fmt!("粗细 {px} px（滚轮调整）", px = px))
        .collect();
    Seg::SizeDots {
        values,
        max_val: MAX_WIDTH,
        selected: active.then_some(session.width_slot()),
        names,
    }
}

fn palette_seg(session: &Session, picker_open: bool) -> Seg {
    let cur = session.color();
    let hex = super::hex_digits_of(cur).to_ascii_uppercase();
    let pct = (f64::from(session.alpha()) * 100.0 / 255.0).round() as u32;
    let current_name = tr_fmt!(
        "当前颜色 #{hex} {pct}%（点击调色 / 滚轮不透明度 / C 换色）",
        hex = hex,
        pct = pct
    );
    let pal = session.palette().to_vec();
    let names: Vec<String> = pal
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let label = COLOR_NAMES.get(i).map_or("", |m| m.tr());
            format!("{label} #{}", super::hex_digits_of(c).to_ascii_uppercase())
        })
        .collect();
    Seg::Palette {
        current: cur,
        current_name,
        picker_open,
        colors: pal,
        names,
        selected: session.palette_index(),
    }
}

/// Row 2: Dynamic per-tool configuration sub-bar aligned 1:1 with Snipaste 2.11.
fn param_strip(session: &Session, open_popup: Option<OpenPopup>) -> Field {
    let mp = mod_prefix();
    let picker_open = open_popup == Some(OpenPopup::ColorPicker);
    let mut segs: Vec<Seg> = Vec::new();
    match session.tool() {
        CoreTool::Shape => {
            segs.push(size_dots_seg(session, !session.shape_filled()));
            let rect_on = session.shape_kind() == ShapeKind::Rect;
            segs.push(Seg::Toggles {
                icons: vec![if rect_on {
                    Icon::HatchedRect
                } else {
                    Icon::HatchedEllipse
                }],
                ids: vec!["shape_fill"],
                names: vec![format!(
                    "{} (F)",
                    if rect_on {
                        tr("矩形填充")
                    } else {
                        tr("椭圆填充")
                    }
                )],
                active: vec![session.shape_filled()],
                enabled: vec![true],
            });
            segs.push(Seg::Sep);
            let rad = session.shape_corner_radius();
            segs.push(Seg::Toggles {
                icons: vec![
                    if rad > 0 {
                        Icon::RoundedRectCorner
                    } else {
                        Icon::RectCorner
                    },
                    Icon::Ellipse,
                ],
                ids: vec!["shape_rect", "shape_ellipse"],
                names: vec![
                    tr_fmt!("矩形 (Tab) · 圆角 {rad} px（再点/滚轮调整）", rad = rad),
                    format!("{} (Tab)", tr("椭圆")),
                ],
                active: vec![rect_on, !rect_on],
                enabled: vec![true, true],
            });
            segs.push(Seg::Sep);
            let ls = session.shape_line_style();
            segs.push(Seg::Dropdown {
                visual: DropVisual::LineStyle(ls),
                id: "line_style",
                name: tr_fmt!("线型：{name} (L / 滚轮)", name = line_style_name(ls)),
                open: open_popup == Some(OpenPopup::LineStyle),
                width_em: 5.0,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Line => {
            segs.push(size_dots_seg(session, true));
            segs.push(Seg::Sep);
            let (sc, ec) = session.effective_caps();
            let ls = session.line_style();
            segs.push(Seg::Dropdown {
                visual: DropVisual::StartCap(sc),
                id: "start_cap",
                name: tr_fmt!("起点样式：{name} (, / 滚轮)", name = cap_name(sc)),
                open: open_popup == Some(OpenPopup::StartCap),
                width_em: 2.8,
            });
            segs.push(Seg::Dropdown {
                visual: DropVisual::LineStyle(ls),
                id: "line_style",
                name: tr_fmt!("线型：{name} (L / 滚轮)", name = line_style_name(ls)),
                open: open_popup == Some(OpenPopup::LineStyle),
                width_em: 3.7,
            });
            segs.push(Seg::Dropdown {
                visual: DropVisual::EndCap(ec),
                id: "end_cap",
                name: tr_fmt!("终点样式：{name} (. / 滚轮)", name = cap_name(ec)),
                open: open_popup == Some(OpenPopup::EndCap),
                width_em: 2.8,
            });
            segs.push(Seg::Actions {
                icons: vec![Icon::ArrowToggle],
                ids: vec!["arrow_toggle"],
                names: vec![format!("{} (Tab)", tr("开/关箭头"))],
                enabled: vec![true],
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Pen => {
            segs.push(size_dots_seg(session, true));
            segs.push(Seg::Sep);
            let ls = session.pen_line_style();
            segs.push(Seg::Dropdown {
                visual: DropVisual::LineStyle(ls),
                id: "line_style",
                name: tr_fmt!("线型：{name} (L / 滚轮)", name = line_style_name(ls)),
                open: open_popup == Some(OpenPopup::LineStyle),
                width_em: 5.0,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Marker => {
            let area = session.marker_area();
            segs.push(size_dots_seg(session, area == BrushArea::Freehand));
            segs.push(Seg::Toggles {
                icons: vec![Icon::HatchedRect, Icon::HatchedEllipse],
                ids: vec!["marker_rect", "marker_ellipse"],
                names: vec![
                    format!("{} (Tab)", tr("矩形高亮")),
                    format!("{} (Tab)", tr("椭圆高亮")),
                ],
                active: vec![area == BrushArea::Rect, area == BrushArea::Ellipse],
                enabled: vec![true, true],
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Mosaic => {
            let area = session.mosaic_area();
            segs.push(size_dots_seg(session, area == BrushArea::Freehand));
            segs.push(Seg::Toggles {
                icons: vec![Icon::HatchedRect, Icon::HatchedEllipse],
                ids: vec!["mosaic_rect", "mosaic_ellipse"],
                names: vec![
                    format!("{} (Tab)", tr("矩形区域")),
                    format!("{} (Tab)", tr("椭圆区域")),
                ],
                active: vec![area == BrushArea::Rect, area == BrushArea::Ellipse],
                enabled: vec![true, true],
            });
            segs.push(Seg::Sep);
            let blur = session.mosaic_blur();
            let lvl = session.mosaic_strength();
            segs.push(Seg::Actions {
                icons: vec![if blur { Icon::Blur } else { Icon::MosaicMode }],
                ids: vec!["mosaic_mode"],
                names: vec![tr_fmt!(
                    "切换马赛克 / 模糊 (M) · 强度 {lvl}/20（滚轮调整）",
                    lvl = lvl
                )],
                enabled: vec![true],
            });
            segs.push(Seg::InlineSlider {
                id: "mosaic_strength",
                name: tr_fmt!("强度 {lvl}/20（拖动或滚轮调整）", lvl = lvl),
                min: 1.0,
                max: 20.0,
                step: 1.0,
                value: lvl as f64,
                shown: format!("{lvl}"),
                square_thumb: !blur,
            });
        }
        CoreTool::Text => {
            segs.push(Seg::Toggles {
                icons: vec![Icon::Bold, Icon::Italic, Icon::TextOutline, Icon::TextBox],
                ids: vec!["text_bold", "text_italic", "text_outline", "text_bg"],
                names: vec![
                    format!("{} ({mp}B)", tr("粗体")),
                    format!("{} ({mp}I)", tr("斜体")),
                    format!("{} ({mp}O · {})", tr("文字描边"), tr("右键设样式")),
                    format!("{} ({mp}H · {})", tr("背景色块"), tr("右键设样式")),
                ],
                active: vec![
                    session.text_bold(),
                    session.text_italic(),
                    session.text_outline(),
                    session.text_bg_box(),
                ],
                enabled: vec![true, true, true, true],
            });
            segs.push(Seg::Sep);
            let fam = session.font_family();
            segs.push(Seg::Dropdown {
                visual: DropVisual::Text(fam.display_name().to_string()),
                id: "font_family",
                name: tr_fmt!("字体：{name}（滚轮切换）", name = fam.display_name()),
                open: open_popup == Some(OpenPopup::FontFamily),
                width_em: 11.2,
            });
            let sc = session.font_scale().round().max(1.0) as u32;
            segs.push(Seg::Dropdown {
                visual: DropVisual::Text(format!("{sc}")),
                id: "font_size",
                name: tr_fmt!("字体缩放 {sc} ([ ] / 滚轮)", sc = sc),
                open: open_popup == Some(OpenPopup::FontSize),
                width_em: 3.4,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Counter => {
            let st = session.counter_style();
            segs.push(Seg::Toggles {
                icons: vec![Icon::Counter, Icon::CounterRing, Icon::CounterOutline],
                ids: vec!["counter_filled", "counter_ring", "counter_outline"],
                names: vec![
                    format!("{} (Tab)", tr("实心圆标")),
                    format!("{} (Tab)", tr("双环圆标")),
                    format!("{} (Tab)", tr("描边圆标")),
                ],
                active: vec![
                    st == CounterStyle::Filled,
                    st == CounterStyle::DoubleRing,
                    st == CounterStyle::Outline,
                ],
                enabled: vec![true, true, true],
            });
            segs.push(Seg::Sep);
            let sc = session.counter_scale();
            segs.push(Seg::Dropdown {
                visual: DropVisual::Text(format!("{sc}")),
                id: "counter_scale",
                name: tr_fmt!("圆标大小 {sc}/20（+ - / 滚轮）", sc = sc),
                open: open_popup == Some(OpenPopup::CounterScale),
                width_em: 3.2,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Magnifier => {
            segs.push(size_dots_seg(session, true));
            segs.push(Seg::Sep);
            let ell = session.mag_ellipse();
            let rad = session.mag_corner_radius();
            segs.push(Seg::Toggles {
                icons: vec![
                    if rad > 0 {
                        Icon::RoundedRectCorner
                    } else {
                        Icon::RectCorner
                    },
                    Icon::Ellipse,
                ],
                ids: vec!["mag_rect", "mag_ellipse"],
                names: vec![
                    tr_fmt!(
                        "矩形放大镜 (Tab) · 圆角 {rad} px（再点/滚轮调整）",
                        rad = rad
                    ),
                    format!("{} (Tab)", tr("圆形放大镜")),
                ],
                active: vec![!ell, ell],
                enabled: vec![true, true],
            });
            segs.push(Seg::Sep);
            segs.push(Seg::Toggles {
                icons: vec![Icon::ClearContent],
                ids: vec!["mag_clear"],
                names: vec![tr("清除区域内容").to_string()],
                active: vec![session.mag_clear_content()],
                enabled: vec![true],
            });
            segs.push(Seg::Actions {
                icons: vec![if session.mag_smooth() {
                    Icon::PixelSmooth
                } else {
                    Icon::PixelCrisp
                }],
                ids: vec!["mag_smooth"],
                names: vec![format!("{} (S)", tr("切换像素平滑"))],
                enabled: vec![true],
            });
            let zoom = session.mag_zoom();
            let zoom_txt = format!("{zoom:.2}");
            segs.push(Seg::InlineSlider {
                id: "mag_zoom",
                name: tr_fmt!("放大倍率 {zoom}× ([ ] / 拖动 / 滚轮)", zoom = zoom_txt),
                min: 1.0,
                max: 6.0,
                step: 0.01,
                value: zoom,
                shown: zoom_txt,
                square_thumb: false,
            });
            let conn = session.mag_connector();
            segs.push(Seg::Dropdown {
                visual: DropVisual::MagConnector(conn.index() as u8),
                id: "mag_conn",
                name: tr_fmt!("指示连线：{name} (L / 滚轮)", name = connector_name(conn)),
                open: open_popup == Some(OpenPopup::MagConnector),
                width_em: 3.3,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Eraser => {
            let area = session.eraser_area();
            segs.push(size_dots_seg(session, area == BrushArea::Freehand));
            segs.push(Seg::Toggles {
                icons: vec![Icon::HatchedRect, Icon::HatchedEllipse],
                ids: vec!["erase_rect", "erase_ellipse"],
                names: vec![
                    format!("{} (Tab)", tr("矩形擦除")),
                    format!("{} (Tab)", tr("椭圆擦除")),
                ],
                active: vec![area == BrushArea::Rect, area == BrushArea::Ellipse],
                enabled: vec![true, true],
            });
        }
    }
    Field::segments("", segs)
}

/// Embedded-dock fallback Row 3 (`⋮`): Output shadow and outer border configuration.
fn more_strip(session: &Session) -> Field {
    let sh_on = session.output_shadow_on();
    let sh_px = session.output_shadow_px();
    let bd_on = session.output_border_on();
    let bd_px = session.output_border_px();
    Field::segments(
        "",
        vec![
            Seg::Toggles {
                icons: vec![Icon::Shadow],
                ids: vec!["out_shadow"],
                names: vec![tr_fmt!(
                    "输出投影 {px} px（点击开关 / 滚轮调半径）",
                    px = sh_px
                )],
                active: vec![sh_on],
                enabled: vec![true],
            },
            Seg::Pills {
                labels: vec![tr_fmt!("投影 {px}px", px = sh_px)],
                ids: vec!["out_shadow_px"],
                names: vec![tr_fmt!("投影半径 {px} px（滚轮调整）", px = sh_px)],
                active: vec![sh_on],
            },
            Seg::Sep,
            Seg::Toggles {
                icons: vec![Icon::Border],
                ids: vec!["out_border"],
                names: vec![tr_fmt!(
                    "输出边框 {px} px（点击开关 / 滚轮调宽度）",
                    px = bd_px
                )],
                active: vec![bd_on],
                enabled: vec![true],
            },
            Seg::Pills {
                labels: vec![tr_fmt!("边框 {px}px", px = bd_px)],
                ids: vec!["out_border_px"],
                names: vec![tr_fmt!("边框宽度 {px} px（滚轮调整）", px = bd_px)],
                active: vec![bd_on],
            },
        ],
    )
}

impl State {
    fn sync_form(&mut self, form: &mut Form) {
        if self.session.active_tool().is_none() || !self.session.tool().uses_color() {
            self.picker_open = false;
            if self.open_popup == Some(OpenPopup::ColorPicker) {
                self.open_popup = None;
            }
        }
        if self.session.active_tool().is_none()
            && !matches!(self.open_popup, Some(OpenPopup::OutputMenu))
        {
            self.open_popup = None;
        }
        form.set_field(ROW_MAIN, main_strip(&self.session, self.for_pin));
        let p = param_strip(&self.session, self.open_popup);
        form.set_field(ROW_PARAM, p.clone());
        self.sub_form.set_field(0, p);
        let hide_sub_inline = self.split_strip || self.session.active_tool().is_none();
        form.set_field_hidden(1, hide_sub_inline);
        form.set_field_hidden(ROW_PARAM, hide_sub_inline);
        form.set_field(ROW_MORE, more_strip(&self.session));
        form.set_field_hidden(ROW_MORE, !self.more_open);
        for row in [ROW_HUE, ROW_SAT, ROW_VAL, ROW_HEX] {
            form.set_field_hidden(row, !self.picker_open);
        }
    }

    pub(super) fn set_split_strip(&mut self, on: bool, form: &mut Form) {
        if self.split_strip != on {
            self.split_strip = on;
            self.sync_form(form);
        }
    }

    pub(super) fn sub_form_visible(&self) -> Option<&Form> {
        (self.split_strip && self.session.active_tool().is_some()).then_some(&self.sub_form)
    }

    pub(super) fn sub_form_visible_mut(&mut self) -> Option<&mut Form> {
        (self.split_strip && self.session.active_tool().is_some()).then_some(&mut self.sub_form)
    }

    pub(super) fn right_click_bar_id(&mut self, id: &'static str, form: &mut Form) -> bool {
        let handled = match id {
            "shape_rect" => {
                self.session.set_shape_kind(ShapeKind::Rect);
                self.toggle_popup(OpenPopup::CornerRadius("shape_rect"));
                true
            }
            "mag_rect" => {
                self.session.set_mag_ellipse(false);
                self.refresh_mag();
                self.toggle_popup(OpenPopup::CornerRadius("mag_rect"));
                true
            }
            "text_outline" => {
                if !self.session.text_outline() {
                    self.session.toggle_text_outline();
                }
                self.toggle_popup(OpenPopup::TextOutline);
                true
            }
            "text_bg" => {
                if !self.session.text_bg_box() {
                    self.session.toggle_text_bg_box();
                }
                self.toggle_popup(OpenPopup::TextBg);
                true
            }
            "more" => {
                self.toggle_popup(OpenPopup::OutputMenu);
                true
            }
            "color_picker" => {
                self.toggle_popup(OpenPopup::ColorPicker);
                true
            }
            _ => false,
        };
        if handled {
            self.sync_form(form);
        }
        handled
    }

    pub(super) fn open_split_popover(&mut self, id: &'static str, form: &mut Form) -> bool {
        let opened = match id {
            "shape_rect" => {
                self.session.set_shape_kind(ShapeKind::Rect);
                self.toggle_popup(OpenPopup::CornerRadius("shape_rect"));
                true
            }
            "mag_rect" => {
                self.session.set_mag_ellipse(false);
                self.refresh_mag();
                self.toggle_popup(OpenPopup::CornerRadius("mag_rect"));
                true
            }
            "text_outline" => {
                if !self.session.text_outline() {
                    self.session.toggle_text_outline();
                }
                self.toggle_popup(OpenPopup::TextOutline);
                true
            }
            "text_bg" => {
                if !self.session.text_bg_box() {
                    self.session.toggle_text_bg_box();
                }
                self.toggle_popup(OpenPopup::TextBg);
                true
            }
            _ => false,
        };
        if opened {
            self.sync_form(form);
        }
        opened
    }

    fn sync_picker_controls(&self, form: &mut Form, sync_hex: bool) {
        let col = self.session.color();
        let (h, s, v) = rgb_to_hsv(col);
        form.set_slider(ROW_HUE, h);
        form.set_slider(ROW_SAT, s);
        form.set_slider(ROW_VAL, v);
        if sync_hex {
            form.set_input(ROW_HEX, &super::hex_digits_of(col));
        }
    }

    fn base_bitmap(&self) -> &pikna_raster::Bitmap {
        &self.base
    }

    pub(super) fn preview_picture(&self) -> Option<&Picture> {
        self.preview_clean.as_deref()
    }

    fn refresh_mag(&mut self) {
        self.session.refresh_magnifier(&self.base);
    }

    fn toggle_popup(&mut self, which: OpenPopup) {
        self.more_hovered_open = false;
        if which != OpenPopup::OutputMenu {
            self.output_color_target = 0;
        }
        if self.open_popup == Some(which) {
            self.open_popup = None;
        } else {
            self.popup_scroll = match which {
                OpenPopup::StartCap => drop_initial_scroll(
                    CapStyle::ALL.len(),
                    self.session.effective_caps().0.index(),
                ),
                OpenPopup::EndCap => drop_initial_scroll(
                    CapStyle::ALL.len(),
                    self.session.effective_caps().1.index(),
                ),
                OpenPopup::FontFamily => {
                    drop_initial_scroll(FontFamily::ALL.len(), self.session.font_family().index())
                }
                OpenPopup::FontSize => {
                    let sc = self.session.font_scale().round().max(1.0) as u32;
                    let sel = FONT_SCALES
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, &v)| (v as i32 - sc as i32).abs())
                        .map_or(3, |(i, _)| i);
                    drop_initial_scroll(FONT_SCALES.len(), sel)
                }
                OpenPopup::CounterScale => {
                    let sc = self.session.counter_scale();
                    let sel = COUNTER_SCALES
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, &v)| (v as i32 - sc as i32).abs())
                        .map_or(4, |(i, _)| i);
                    drop_initial_scroll(COUNTER_SCALES.len(), sel)
                }
                _ => 0,
            };
            self.open_popup = Some(which);
        }
    }

    pub(super) fn set_more_hovered(&mut self, open: bool, form: &mut Form) {
        if open {
            if self.open_popup.is_none() {
                self.open_popup = Some(OpenPopup::OutputMenu);
                self.more_hovered_open = true;
                self.sync_form(form);
            }
        } else if self.more_hovered_open && self.open_popup == Some(OpenPopup::OutputMenu) {
            self.open_popup = None;
            self.more_hovered_open = false;
            self.output_color_target = 0;
            self.sync_form(form);
        }
    }

    pub(super) fn more_is_hover_open(&self) -> bool {
        self.more_hovered_open && self.open_popup == Some(OpenPopup::OutputMenu)
    }

    pub(super) fn output_menu_open(&self) -> bool {
        self.open_popup == Some(OpenPopup::OutputMenu)
    }

    pub(super) fn set_export_shadow(&mut self, on: bool) {
        self.export_shadow = on;
    }

    pub(super) fn set_live_mods(&mut self, alt: bool, shift: bool, _space: bool) {
        if alt && shift && !self.shift_held {
            self.loupe_rgb = !self.loupe_rgb;
        }
        self.alt_held = alt;
        self.shift_held = shift;
    }

    #[cfg(test)]
    pub(super) fn eyedropper_active(&self) -> bool {
        self.eyedropper
    }

    /// Build the current floating visual popup spec for `ToolWindow` (if any is open).
    pub(super) fn popup_spec(&self) -> Option<PopupSpec> {
        match self.open_popup? {
            OpenPopup::LineStyle => Some(PopupSpec::DropList {
                anchor_id: "line_style",
                items: LineStyle::ALL
                    .into_iter()
                    .map(DropVisual::LineStyle)
                    .collect(),
                selected: self.session.active_line_style().index(),
                scroll: self.popup_scroll,
            }),
            OpenPopup::StartCap => Some(PopupSpec::DropList {
                anchor_id: "start_cap",
                items: CapStyle::ALL
                    .into_iter()
                    .map(DropVisual::StartCap)
                    .collect(),
                selected: self.session.effective_caps().0.index(),
                scroll: self.popup_scroll,
            }),
            OpenPopup::EndCap => Some(PopupSpec::DropList {
                anchor_id: "end_cap",
                items: CapStyle::ALL.into_iter().map(DropVisual::EndCap).collect(),
                selected: self.session.effective_caps().1.index(),
                scroll: self.popup_scroll,
            }),
            OpenPopup::FontFamily => Some(PopupSpec::DropList {
                anchor_id: "font_family",
                items: FontFamily::ALL
                    .iter()
                    .map(|f| DropVisual::Text(f.display_name().to_string()))
                    .collect(),
                selected: self.session.font_family().index(),
                scroll: self.popup_scroll,
            }),
            OpenPopup::FontSize => {
                let sc = self.session.font_scale().round().max(1.0) as u32;
                let selected = FONT_SCALES
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, &p)| (p as i32 - sc as i32).abs())
                    .map_or(3, |(i, _)| i);
                Some(PopupSpec::DropList {
                    anchor_id: "font_size",
                    items: FONT_SCALES
                        .iter()
                        .map(|p| DropVisual::Text(p.to_string()))
                        .collect(),
                    selected,
                    scroll: self.popup_scroll,
                })
            }
            OpenPopup::CounterScale => {
                let sc = self.session.counter_scale();
                let selected = COUNTER_SCALES
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, &v)| (v as i32 - sc as i32).abs())
                    .map_or(4, |(i, _)| i);
                Some(PopupSpec::DropList {
                    anchor_id: "counter_scale",
                    items: COUNTER_SCALES
                        .iter()
                        .map(|v| DropVisual::Text(v.to_string()))
                        .collect(),
                    selected,
                    scroll: self.popup_scroll,
                })
            }
            OpenPopup::CounterNum => Some(PopupSpec::CounterGrid {
                anchor_id: "counter_num",
                selected: self.session.counter_next(),
            }),
            OpenPopup::MagConnector => Some(PopupSpec::DropList {
                anchor_id: "mag_conn",
                items: (0..4u8).map(DropVisual::MagConnector).collect(),
                selected: self.session.mag_connector().index(),
                scroll: self.popup_scroll,
            }),
            OpenPopup::CornerRadius(anchor_id) => Some(PopupSpec::CornerRadius {
                anchor_id,
                label: tr("圆角半径").to_string(),
                value: self.session.active_corner_radius(),
                max: MAX_CORNER_RADIUS,
            }),
            OpenPopup::TextOutline => Some(PopupSpec::TextOutline {
                anchor_id: "text_outline",
                label: tr("文字描边").to_string(),
                auto_label: tr("自动").to_string(),
                enabled: self.session.text_outline(),
                width: self.session.text_outline_width(),
                color: self
                    .session
                    .text_outline_color()
                    .unwrap_or_else(|| pikna_raster::auto_outline(self.session.color())),
                auto: self.session.text_outline_color().is_none(),
            }),
            OpenPopup::TextBg => Some(PopupSpec::TextBg {
                anchor_id: "text_bg",
                label: tr("背景色块").to_string(),
                auto_label: tr("自动").to_string(),
                enabled: self.session.text_bg_box(),
                color: self.session.text_bg_color().unwrap_or(self.session.color()),
                alpha: self.session.text_bg_alpha(),
                auto: self.session.text_bg_color().is_none(),
            }),
            OpenPopup::ColorPicker => {
                let rgb = self.session.color();
                let (h, s, v) = rgb_to_hsv(rgb);
                Some(PopupSpec::ColorPicker {
                    anchor_id: "color_picker",
                    h,
                    s,
                    v,
                    alpha: self.session.alpha(),
                    rgb,
                    custom_slots: self.session.custom_slots().to_vec(),
                    readout_mode: self.color_readout_mode,
                })
            }
            OpenPopup::OutputMenu => Some(PopupSpec::OutputMenu {
                anchor_id: "more",
                title: format!("{}:", tr("输出选项：").trim_end_matches(['：', ':'])),
                shadow_label: format!("{}:", tr("投影")),
                border_label: format!("{}:", tr("边框")),
                shadow_on: self.session.output_shadow_on(),
                shadow_px: self.session.output_shadow_px(),
                shadow_color: self.session.output_shadow_color(),
                border_on: self.session.output_border_on(),
                border_px: self.session.output_border_px(),
                border_color: self.session.output_border_color(),
                picking_color: self.output_color_target,
            }),
        }
    }

    /// Apply one user action from the floating visual popup window.
    pub(super) fn on_popup_action(&mut self, form: &mut Form, action: PopupAction) {
        self.more_hovered_open = false;
        match action {
            PopupAction::PickDrop(id, idx) => {
                match id {
                    "line_style" => self
                        .session
                        .set_active_line_style(LineStyle::from_index(idx)),
                    "start_cap" => self.session.set_start_cap(CapStyle::from_index(idx)),
                    "end_cap" => self.session.set_end_cap(CapStyle::from_index(idx)),
                    "font_family" => {
                        self.session
                            .set_font_family(FontFamily::from_index(idx), &mut *self.raster);
                    }
                    "font_size" => {
                        if let Some(&sc) = FONT_SCALES.get(idx) {
                            self.session.set_font_scale(sc, &mut *self.raster);
                        }
                    }
                    "counter_scale" => {
                        if let Some(&sc) = COUNTER_SCALES.get(idx) {
                            self.session
                                .set_counter_scale(sc.min(MAX_COUNTER_SCALE), &mut *self.raster);
                        }
                    }
                    "mag_conn" => {
                        if let Some(&conn) = MagConnector::ALL.get(idx) {
                            self.session.set_mag_connector(conn);
                        }
                    }
                    _ => {}
                }
                self.open_popup = None;
            }
            PopupAction::ScrollDrop(top) => {
                self.popup_scroll = top;
            }
            PopupAction::CycleColorReadout => {
                self.color_readout_mode = (self.color_readout_mode + 1) % 3;
            }
            PopupAction::PickCounter(n) => {
                self.session.set_counter_next(n, &mut *self.raster);
                self.open_popup = None;
            }
            PopupAction::SetCornerRadius(rad) => {
                self.session.set_corner_radius(rad);
                self.refresh_mag();
            }
            PopupAction::SetHsv(h, s, v) => {
                let rgb = hsv_to_rgb(h, s, v);
                self.custom = rgb;
                self.session.set_custom_color(rgb);
                self.sync_picker_controls(form, true);
            }
            PopupAction::SetAlpha(a) => {
                self.session.set_alpha(a);
            }
            PopupAction::PickCustomSlot(col) => {
                self.custom = col;
                self.session.set_custom_color(col);
                self.sync_picker_controls(form, true);
            }
            PopupAction::SaveCustomSlot => {
                self.session.save_custom_slot(self.session.color());
            }
            PopupAction::StartEyedropper => {
                self.open_popup = None;
                self.eyedropper = true;
            }
            PopupAction::ToggleTextOutline => self.session.toggle_text_outline(),
            PopupAction::SetTextOutlineWidth(w) => self.session.set_text_outline_width(w),
            PopupAction::SetTextOutlineColor(col) => self.session.set_text_outline_color(col),
            PopupAction::ToggleTextBg => self.session.toggle_text_bg_box(),
            PopupAction::SetTextBgAlpha(a) => self.session.set_text_bg_alpha(a),
            PopupAction::SetTextBgColor(col) => self.session.set_text_bg_color(col),
            PopupAction::ToggleShadow => self.session.toggle_output_shadow(),
            PopupAction::SetShadowPx(px) => self.session.set_output_shadow_px(px),
            PopupAction::SetShadowColor(col) => {
                self.session.set_output_shadow_color(col);
                self.output_color_target = 0;
            }
            PopupAction::ToggleBorder => self.session.toggle_output_border(),
            PopupAction::SetBorderPx(px) => self.session.set_output_border_px(px),
            PopupAction::SetBorderColor(col) => {
                self.session.set_output_border_color(col);
                self.output_color_target = 0;
            }
            PopupAction::ToggleOutputColorPicker(which) => {
                self.output_color_target = which;
            }
        }
        self.sync_form(form);
    }

    pub(super) fn dismiss_popup(&mut self, form: &mut Form) -> bool {
        self.more_hovered_open = false;
        self.output_color_target = 0;
        if self.open_popup.take().is_some() {
            self.sync_form(form);
            true
        } else {
            false
        }
    }

    fn param_segments<'a>(&'a self, form: &'a Form) -> Option<&'a form::Segments> {
        if self.split_strip {
            self.sub_form.segments(0)
        } else {
            form.segments(ROW_PARAM)
        }
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::Changed(ROW_MAIN) => {
                self.open_popup = None;
                self.more_hovered_open = false;
                if let Some(sel) = form.segments(ROW_MAIN).and_then(|s| match s.segs.first() {
                    Some(Seg::Icons { selected, .. }) => Some(*selected),
                    _ => None,
                }) {
                    match sel.and_then(CoreTool::from_index) {
                        Some(tool) => self.session.set_tool_with_base(tool, &self.base),
                        None => self.session.deselect_tool_with_base(&self.base),
                    }
                }
                self.sync_form(form);
            }
            Event::Changed(ROW_PARAM) => {
                self.open_popup = None;
                let (dot_sel, pal_sel, slide_update) = self
                    .param_segments(form)
                    .map(|s| {
                        let d = s.segs.iter().find_map(|seg| match seg {
                            Seg::SizeDots { selected, .. } => *selected,
                            _ => None,
                        });
                        let p = s.segs.iter().find_map(|seg| match seg {
                            Seg::Palette { selected, .. } => *selected,
                            _ => None,
                        });
                        let sl = s.segs.iter().find_map(|seg| match seg {
                            Seg::InlineSlider { id, value, .. } => Some((*id, *value)),
                            _ => None,
                        });
                        (d, p, sl)
                    })
                    .unwrap_or((None, None, None));
                if let Some(slot) = dot_sel {
                    if slot != self.session.width_slot()
                        || (self.session.tool() == CoreTool::Shape && self.session.shape_filled())
                        || (self.session.tool() == CoreTool::Marker
                            && self.session.marker_area() != BrushArea::Freehand)
                        || (self.session.tool() == CoreTool::Mosaic
                            && self.session.mosaic_area() != BrushArea::Freehand)
                        || (self.session.tool() == CoreTool::Eraser
                            && self.session.eraser_area() != BrushArea::Freehand)
                    {
                        self.session.select_width_slot(slot);
                        self.refresh_mag();
                    }
                }
                if let Some(idx) = pal_sel {
                    if self.session.palette_index() != Some(idx) {
                        self.session.pick_color(idx);
                        self.sync_picker_controls(form, true);
                    }
                }
                if let Some((id, value)) = slide_update {
                    match id {
                        "mosaic_strength" => {
                            self.session.set_mosaic_strength(value.round() as usize);
                            self.refresh_mag();
                        }
                        "mag_zoom" => {
                            self.session.set_mag_zoom(value);
                            self.refresh_mag();
                        }
                        _ => {}
                    }
                }
                self.sync_form(form);
            }
            Event::PaletteSwap {
                field: ROW_PARAM,
                a,
                b,
            } => {
                self.session.swap_palette_colors(a, b);
                if self.session.palette_index() == Some(a) {
                    self.session.pick_color(b);
                }
                self.sync_form(form);
            }
            Event::Changed(ROW_HUE | ROW_SAT | ROW_VAL) => {
                let h = form.slider(ROW_HUE);
                let s = form.slider(ROW_SAT);
                let v = form.slider(ROW_VAL);
                let rgb = hsv_to_rgb(h, s, v);
                self.custom = rgb;
                self.session.set_custom_color(rgb);
                form.set_input(ROW_HEX, &super::hex_digits_of(rgb));
                self.sync_form(form);
            }
            Event::Changed(ROW_HEX) => {
                if let Some(parsed) = super::parse_hex_color(form.input(ROW_HEX)) {
                    self.custom = parsed;
                    self.session.set_custom_color(parsed);
                    self.sync_picker_controls(form, false);
                    self.sync_form(form);
                }
            }
            Event::Wheel { field, sub, delta } => {
                self.handle_wheel(form, field, sub, delta);
                self.sync_form(form);
            }
            Event::Button(id) => {
                if let Some(outcome) = self.handle_button(form, id) {
                    return outcome;
                }
                self.sync_form(form);
            }
            Event::Cancel => {
                if self.eyedropper {
                    self.eyedropper = false;
                } else if self.open_popup.take().is_some() {
                    self.more_hovered_open = false;
                    self.output_color_target = 0;
                    self.sync_form(form);
                } else {
                    return Outcome::Close;
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    fn handle_button(&mut self, form: &mut Form, id: &'static str) -> Option<Outcome> {
        let frameless_mode = form.is_strip() && form.is_docked();
        match id {
            "ocr" => {
                self.open_popup = None;
                return Some(Outcome::Run(Action::Ocr));
            }
            "undo" => {
                self.open_popup = None;
                self.session
                    .undo_with_base_and_raster(Some(&self.base), &mut *self.raster);
                self.reraster_text();
            }
            "redo" => {
                self.open_popup = None;
                self.session
                    .redo_with_base_and_raster(Some(&self.base), &mut *self.raster);
            }
            "discard" => {
                self.open_popup = None;
                return Some(Outcome::Discard);
            }
            "pin" => {
                self.open_popup = None;
                let scene = self
                    .session
                    .snapshot_scene_with_shadow(Some(&self.base), self.export_shadow);
                return Some(Outcome::PinScene {
                    clean: Box::new((*self.base).clone()),
                    scene: Box::new(scene),
                });
            }
            "save" => {
                self.open_popup = None;
                return Some(Outcome::SaveAnnotated);
            }
            "copy" => {
                self.open_popup = None;
                let bmp = self
                    .session
                    .render_composite_with_shadow(self.base_bitmap(), self.export_shadow);
                return Some(Outcome::CopyBitmap(Box::new(bmp)));
            }
            "finish" => {
                self.open_popup = None;
                return Some(Outcome::Close);
            }
            "more" => {
                if frameless_mode {
                    self.more_open = false;
                    if self.open_popup == Some(OpenPopup::OutputMenu) && self.more_hovered_open {
                        // Clicking a hover-opened menu pins it open!
                        self.more_hovered_open = false;
                    } else {
                        self.toggle_popup(OpenPopup::OutputMenu);
                    }
                } else {
                    self.more_open = !self.more_open;
                }
            }
            "nudge_up" => return Some(Outcome::NudgeCursor(0, -1)),
            "nudge_down" => return Some(Outcome::NudgeCursor(0, 1)),
            "nudge_left" => return Some(Outcome::NudgeCursor(-1, 0)),
            "nudge_right" => return Some(Outcome::NudgeCursor(1, 0)),
            "color_picker" => {
                if frameless_mode {
                    self.picker_open = false;
                    self.toggle_popup(OpenPopup::ColorPicker);
                } else {
                    self.picker_open = !self.picker_open;
                    if self.picker_open {
                        self.sync_picker_controls(form, true);
                    }
                }
            }
            // Shape controls
            "shape_rect" => {
                if self.session.shape_kind() == ShapeKind::Rect {
                    self.toggle_popup(OpenPopup::CornerRadius("shape_rect"));
                } else {
                    self.open_popup = None;
                    self.session.set_shape_kind(ShapeKind::Rect);
                }
            }
            "shape_ellipse" => {
                self.open_popup = None;
                self.session.set_shape_kind(ShapeKind::Ellipse);
            }
            "shape_fill" => {
                self.open_popup = None;
                self.session.toggle_fill_or_border();
            }
            // Dropdown toggles
            "line_style" => self.toggle_popup(OpenPopup::LineStyle),
            "start_cap" => self.toggle_popup(OpenPopup::StartCap),
            "end_cap" => self.toggle_popup(OpenPopup::EndCap),
            "font_family" => self.toggle_popup(OpenPopup::FontFamily),
            "font_size" => self.toggle_popup(OpenPopup::FontSize),
            "counter_scale" => self.toggle_popup(OpenPopup::CounterScale),
            "counter_num" => self.toggle_popup(OpenPopup::CounterNum),
            "mag_conn" => self.toggle_popup(OpenPopup::MagConnector),
            // Line / Arrow toggle
            "arrow_toggle" => {
                self.open_popup = None;
                self.session.set_arrow_on(!self.session.arrow_on());
            }
            // Marker area controls (clicking active area toggles back to Freehand)
            "marker_rect" => {
                self.open_popup = None;
                let next = if self.session.marker_area() == BrushArea::Rect {
                    BrushArea::Freehand
                } else {
                    BrushArea::Rect
                };
                self.session.set_marker_area(next);
            }
            "marker_ellipse" => {
                self.open_popup = None;
                let next = if self.session.marker_area() == BrushArea::Ellipse {
                    BrushArea::Freehand
                } else {
                    BrushArea::Ellipse
                };
                self.session.set_marker_area(next);
            }
            // Mosaic / Blur controls (clicking active area toggles back to Freehand)
            "mosaic_rect" => {
                self.open_popup = None;
                let next = if self.session.mosaic_area() == BrushArea::Rect {
                    BrushArea::Freehand
                } else {
                    BrushArea::Rect
                };
                self.session.set_mosaic_area(next);
                self.refresh_mag();
            }
            "mosaic_ellipse" => {
                self.open_popup = None;
                let next = if self.session.mosaic_area() == BrushArea::Ellipse {
                    BrushArea::Freehand
                } else {
                    BrushArea::Ellipse
                };
                self.session.set_mosaic_area(next);
                self.refresh_mag();
            }
            "mosaic_mode" => {
                self.open_popup = None;
                self.session.toggle_mosaic_blur();
                self.refresh_mag();
            }
            // Text controls
            "text_bold" => {
                self.open_popup = None;
                self.session.toggle_text_bold();
            }
            "text_italic" => {
                self.open_popup = None;
                self.session.toggle_text_italic();
            }
            "text_outline" => {
                self.open_popup = None;
                self.session.toggle_text_outline();
            }
            "text_bg" => {
                self.open_popup = None;
                self.session.toggle_text_bg_box();
            }
            // Counter controls
            "counter_filled" => {
                self.open_popup = None;
                self.session.set_counter_style(CounterStyle::Filled);
            }
            "counter_ring" => {
                self.open_popup = None;
                self.session.set_counter_style(CounterStyle::DoubleRing);
            }
            "counter_outline" => {
                self.open_popup = None;
                self.session.set_counter_style(CounterStyle::Outline);
            }
            // Magnifier controls
            "mag_rect" => {
                if !self.session.mag_ellipse() {
                    self.toggle_popup(OpenPopup::CornerRadius("mag_rect"));
                } else {
                    self.open_popup = None;
                    self.session.set_mag_ellipse(false);
                    self.refresh_mag();
                }
            }
            "mag_ellipse" => {
                self.open_popup = None;
                self.session.set_mag_ellipse(true);
                self.refresh_mag();
            }
            "mag_border" => {
                self.open_popup = None;
                self.session.set_mag_border(!self.session.mag_border());
            }
            "mag_clear" => {
                self.open_popup = None;
                self.session.toggle_mag_clear_content();
                self.refresh_mag();
            }
            "mag_smooth" => {
                self.open_popup = None;
                self.session.toggle_mag_smooth();
                self.refresh_mag();
            }
            // Eraser controls (clicking active area toggles back to Freehand)
            "erase_rect" => {
                self.open_popup = None;
                let next = if self.session.eraser_area() == BrushArea::Rect {
                    BrushArea::Freehand
                } else {
                    BrushArea::Rect
                };
                self.session.set_eraser_area(next);
            }
            "erase_ellipse" => {
                self.open_popup = None;
                let next = if self.session.eraser_area() == BrushArea::Ellipse {
                    BrushArea::Freehand
                } else {
                    BrushArea::Ellipse
                };
                self.session.set_eraser_area(next);
            }
            // Embedded fallback output options (`⋮`)
            "out_shadow" => self.session.toggle_output_shadow(),
            "out_shadow_px" => self.session.step_output_shadow_px(1),
            "out_border" => self.session.toggle_output_border(),
            "out_border_px" => self.session.step_output_border_px(1),
            _ => {}
        }
        None
    }

    fn handle_wheel(&mut self, form: &mut Form, field: usize, sub: usize, delta: i32) {
        let (action_id, dot_slot, is_palette) = {
            let Some(s) = (if field == ROW_PARAM {
                self.param_segments(form)
            } else {
                form.segments(field)
            }) else {
                return;
            };
            let id = s.action_id(sub);
            let mut dot = None;
            let mut pal = false;
            if id.is_none() {
                if let Some((si, ci)) = s.locate(sub) {
                    match s.segs.get(si) {
                        Some(Seg::SizeDots { .. }) => dot = Some(ci),
                        Some(Seg::Palette { .. }) => pal = true,
                        _ => {}
                    }
                }
            }
            (id, dot, pal)
        };
        if let Some(id) = action_id {
            match id {
                "shape_rect" => {
                    self.session.set_shape_kind(ShapeKind::Rect);
                    self.session.step_corner_radius(delta);
                    self.open_popup = Some(OpenPopup::CornerRadius("shape_rect"));
                }
                "mag_rect" => {
                    self.session.set_mag_ellipse(false);
                    self.session.step_corner_radius(delta);
                    self.refresh_mag();
                    self.open_popup = Some(OpenPopup::CornerRadius("mag_rect"));
                }
                "line_style" => {
                    self.session.step_line_or_connector(delta);
                }
                "start_cap" => self.session.step_start_cap(delta),
                "end_cap" => self.session.step_end_cap(delta),
                "mosaic_mode" | "mosaic_strength" => {
                    self.session.step_mosaic_strength(delta);
                    self.refresh_mag();
                }
                "font_family" => self.session.step_font_family(delta, &mut *self.raster),
                "font_size" => self.session.step_font_size(delta, &mut *self.raster),
                "counter_scale" => self.session.step_counter_scale(delta, &mut *self.raster),
                "counter_num" => self.session.step_counter_next(delta, &mut *self.raster),
                "mag_zoom" => {
                    self.session.step_mag_zoom(delta);
                    self.refresh_mag();
                }
                "mag_conn" => self.session.step_mag_connector(delta),
                "out_shadow" | "out_shadow_px" => self.session.step_output_shadow_px(delta),
                "out_border" | "out_border_px" => self.session.step_output_border_px(delta),
                "color_picker" => {
                    self.session.step_alpha(delta);
                }
                _ => {}
            }
            return;
        }
        if let Some(ci) = dot_slot {
            self.session.select_width_slot(ci);
            self.session.tune_width_slot(ci, delta);
            self.refresh_mag();
        } else if is_palette {
            self.step_palette_color(delta);
            self.sync_picker_controls(form, true);
        }
    }

    fn step_palette_color(&mut self, delta: i32) {
        let len = self.session.palette().len() as i32;
        let cur = self.session.palette_index().unwrap_or(0) as i32;
        let next = (cur - delta).rem_euclid(len) as usize;
        self.session.pick_color(next);
    }

    fn reraster_text(&mut self) {
        self.session.retext(&mut *self.raster);
    }

    // ───────────── Fast O(1) Pixel Sampler (Loupe & Eyedropper) ─────────────

    fn sample_composite_px(&self, ix: i32, iy: i32) -> u32 {
        let base = self.base_bitmap();
        if ix < 0 || iy < 0 || ix >= base.w as i32 || iy >= base.h as i32 {
            return 0xFF00_0000; // theme: semantic
        }
        let mut dst = base.px[iy as usize * base.w + ix as usize];
        let ink = self.session.ink_layer();
        dst = over_px(dst, ink.px[iy as usize * ink.w + ix as usize]);
        if let Some((px, py, bmp)) = self.session.pending_source_clear_patch(base) {
            let sx = ix - px as i32;
            let sy = iy - py as i32;
            if sx >= 0 && sy >= 0 && sx < bmp.w as i32 && sy < bmp.h as i32 {
                let c = bmp.px[sy as usize * bmp.w + sx as usize];
                if (c >> 24) != 0 {
                    dst = over_px(dst, c);
                }
            }
        }
        if let Some((px, py, bmp)) = self.session.pending_magnifier_patch(base) {
            let sx = ix - px as i32;
            let sy = iy - py as i32;
            if sx >= 0 && sy >= 0 && sx < bmp.w as i32 && sy < bmp.h as i32 {
                dst = over_px(dst, bmp.px[sy as usize * bmp.w + sx as usize]);
            }
        }
        if let Some((ox, oy, scratch)) = self.session.pending_marker_scratch(base) {
            let sx = ix - ox;
            let sy = iy - oy;
            if sx >= 0 && sy >= 0 && sx < scratch.w as i32 && sy < scratch.h as i32 {
                dst = over_px(dst, scratch.px[sy as usize * scratch.w + sx as usize]);
            }
        }
        if let Some((ox, oy, scratch)) = self.session.pending_scratch() {
            let sx = ix - ox;
            let sy = iy - oy;
            if sx >= 0 && sy >= 0 && sx < scratch.w as i32 && sy < scratch.h as i32 {
                dst = over_px(dst, scratch.px[sy as usize * scratch.w + sx as usize]);
            }
        }
        dst | 0xFF00_0000
    }

    // ───────────── Canvas Pointer ─────────────

    pub(super) fn press(
        &mut self,
        p: (f64, f64),
        view: &View,
        mods: GestureMods,
        clicks: u32,
        form: &mut Form,
    ) -> bool {
        self.open_popup = None;
        self.more_hovered_open = false;
        let at = view.to_image(p);
        self.last_cursor_img = (at.0.floor() as i32, at.1.floor() as i32);
        if self.eyedropper {
            let sampled = self.sample_composite_px(self.last_cursor_img.0, self.last_cursor_img.1);
            self.custom = sampled;
            self.session.set_custom_color(sampled);
            self.eyedropper = false;
            self.open_popup = Some(OpenPopup::ColorPicker);
            self.sync_picker_controls(form, true);
            self.sync_form(form);
            return true;
        }
        // Hit-test floating on-canvas Counter `[+][−][×][↻]` corner badges first.
        if let Some(btns) =
            self.session
                .selected_counter_buttons(view.ox, view.oy, view.zoom, f64::MAX)
        {
            let (px, py) = (p.0.round() as i32, p.1.round() as i32);
            for (kind, (bx, by, bw, bh)) in btns {
                if px >= bx && px < bx + bw && py >= by && py < by + bh {
                    match kind {
                        CounterBtn::Inc => {
                            self.session.adjust_selected_counter(1, &mut *self.raster);
                        }
                        CounterBtn::Dec => {
                            self.session.adjust_selected_counter(-1, &mut *self.raster);
                        }
                        CounterBtn::Delete => {
                            self.session.delete_selected_counter_and_renumber(
                                Some(&self.base),
                                &mut *self.raster,
                            );
                        }
                        CounterBtn::Restart => {
                            self.session
                                .restart_selected_counter_group(&mut *self.raster);
                        }
                    }
                    self.sync_form(form);
                    return true;
                }
            }
        }
        let tol = HANDLE_SCREEN / view.zoom.max(0.01);
        self.press_screen = Some(p);
        let taken = self.session.press_with_mods_and_base(
            at,
            tol,
            mods,
            clicks,
            &mut *self.raster,
            Some(&self.base),
        );
        self.sync_form(form);
        taken
    }

    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View, mods: GestureMods) -> bool {
        let at = view.to_image(p);
        self.last_cursor_img = (at.0.floor() as i32, at.1.floor() as i32);
        if !self.session.interacting() {
            return false;
        }
        let moved = self
            .press_screen
            .map(|from| (p.0 - from.0).hypot(p.1 - from.1))
            .unwrap_or(f64::MAX);
        self.session
            .drag_to_with_mods(at, moved, mods, &mut *self.raster);
        true
    }

    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        self.press_screen = None;
        if !self.session.interacting() {
            return false;
        }
        self.session.release(&self.base);
        self.sync_form(form);
        true
    }

    pub(super) fn right_click(&mut self, form: &mut Form) -> bool {
        if self.eyedropper {
            self.eyedropper = false;
            self.sync_form(form);
            return true;
        }
        let had_popup = self.open_popup.take().is_some();
        self.more_hovered_open = false;
        self.session.refresh_magnifier(&self.base);
        let consumed = self.session.right_click_with_base(&self.base) || had_popup;
        self.sync_form(form);
        consumed
    }

    pub(super) fn wheel_with(&mut self, steps: f64, shift: bool, form: &mut Form) -> bool {
        // Yield canvas wheel back to viewer zoom when deselected with no object selected.
        if !self.session.has_selected() && self.session.active_tool().is_none() {
            return false;
        }
        self.wheel_acc += steps;
        let rung = self.wheel_acc.trunc() as i32;
        if rung == 0 {
            return true;
        }
        self.wheel_acc -= rung as f64;
        if shift && self.session.has_selected() {
            self.session
                .scale_selected(rung, &mut *self.raster, &self.base);
        } else {
            self.session.param_step_text(rung, &mut *self.raster);
        }
        self.refresh_mag();
        self.sync_form(form);
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.session.interacting()
    }

    pub(super) fn cursor(&self, p: (f64, f64), view: &View) -> CursorIcon {
        if self.eyedropper || self.alt_held {
            return CursorIcon::Crosshair;
        }
        if let Some(btns) =
            self.session
                .selected_counter_buttons(view.ox, view.oy, view.zoom, f64::MAX)
        {
            let (px, py) = (p.0.round() as i32, p.1.round() as i32);
            if btns
                .iter()
                .any(|&(_, (bx, by, bw, bh))| px >= bx && px < bx + bw && py >= by && py < by + bh)
            {
                return CursorIcon::Pointer;
            }
        }
        let at = view.to_image(p);
        let tol = HANDLE_SCREEN / view.zoom.max(0.01);
        match self.session.cursor_hit(at, tol) {
            CursorHint::Default => CursorIcon::Default,
            CursorHint::Crosshair => CursorIcon::Crosshair,
            CursorHint::Pointer => CursorIcon::Pointer,
            CursorHint::Text => CursorIcon::Text,
            CursorHint::Move => CursorIcon::Move,
            CursorHint::ResizeNwSe => CursorIcon::NwseResize,
            CursorHint::ResizeNeSw => CursorIcon::NeswResize,
            CursorHint::ResizeNs => CursorIcon::NsResize,
            CursorHint::ResizeEw => CursorIcon::EwResize,
            CursorHint::Rotate => CursorIcon::Grab,
        }
    }

    /// Context-sensitive shortcut badges for the bottom-left mode hint card (#84 / #82).
    pub(super) fn mode_hints(&self) -> Vec<HintItem> {
        let mp = mod_prefix();
        if self.eyedropper || self.alt_held {
            return vec![
                HintItem::new("Shift", tr("HEX / RGB")),
                HintItem::new("C", tr("复制色值")),
                HintItem::new("W/A/S/D", tr("微移光标")),
                HintItem::new("Esc", tr("退出取色")),
            ];
        }
        if self.session.text_editing() {
            return vec![
                HintItem::new("Enter", tr("换行")),
                HintItem::new("Esc", tr("完成输入")),
                HintItem::new(format!("{mp}A/C/X/V"), tr("选择/剪贴")),
                HintItem::new(format!("{mp}B/I/O/H"), tr("样式")),
                HintItem::new(tr("[ ] / 滚轮"), tr("字号")),
                HintItem::new(tr_fmt!("{mp}滚轮", mp = mp), tr("缩放视图")),
            ];
        }
        if self.session.active_tool().is_none() {
            return vec![
                HintItem::new("1–9", tr("工具")),
                HintItem::new(tr("点击标注"), tr("二次编辑")),
                HintItem::new(tr("滚轮"), tr("缩放视图")),
                HintItem::new("Alt", tr("像素放大镜")),
                HintItem::new("Esc", tr("退出")),
            ];
        }
        let mut items = vec![HintItem::new("1–9", tr("工具"))];
        match self.session.tool() {
            CoreTool::Shape => {
                items.push(HintItem::new("Tab", tr("矩形/椭圆")));
                items.push(HintItem::new("F / R / L", tr("填充/圆角/线型")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("粗细")));
            }
            CoreTool::Line => {
                items.push(HintItem::new("Tab", tr("开关箭头")));
                items.push(HintItem::new(", / . / L", tr("端点/线型")));
                items.push(HintItem::new(tr("点按 / 拖动"), tr("折线/单线")));
            }
            CoreTool::Pen => {
                items.push(HintItem::new("L", tr("线型")));
                items.push(HintItem::new(tr("Shift"), tr("画直线")));
            }
            CoreTool::Marker => {
                items.push(HintItem::new("Tab", tr("画笔/矩形/椭圆")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("粗细")));
            }
            CoreTool::Mosaic => {
                items.push(HintItem::new("M", tr("马赛克/模糊")));
                items.push(HintItem::new("Tab", tr("涂抹/矩形/椭圆")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("强度/粗细")));
            }
            CoreTool::Text => {
                items.push(HintItem::new(format!("{mp}B/I/O/H"), tr("样式")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("字号")));
            }
            CoreTool::Counter => {
                items.push(HintItem::new("Tab", tr("圆标样式")));
                items.push(HintItem::new(tr("+ - / 滚轮"), tr("大小/序号")));
            }
            CoreTool::Magnifier => {
                items.push(HintItem::new("Tab/F/S/L", tr("形状/边框/平滑/连线")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("倍率")));
            }
            CoreTool::Eraser => {
                items.push(HintItem::new("Tab", tr("画笔/矩形/椭圆")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("粗细")));
            }
        }
        items.push(HintItem::new(tr_fmt!("{mp}滚轮", mp = mp), tr("缩放视图")));
        items.push(HintItem::new("Alt", tr("像素放大镜")));
        items.push(HintItem::new(format!("{mp}Z/Y"), tr("撤销/重做")));
        items.push(HintItem::new("Esc", tr("退出")));
        items
    }

    pub(super) fn ring_visible(&self) -> bool {
        self.alt_held
            || self.eyedropper
            || self.session.shows_brush_ring()
            || self.session.polyline_so_far().is_some()
    }

    // ───────────── Canvas Keyboard & IME ─────────────

    pub(super) fn canvas_event(
        &mut self,
        key: form::Key,
        mods: form::Mods,
        form: &mut Form,
    ) -> Option<Event> {
        use crate::annotate::TextKey;
        use form::Key as K;

        // Alt / Eyedropper color copy shortcut (`C`).
        if (mods.alt || self.eyedropper) && matches!(key, K::Char('c') | K::Char('C')) {
            let px = self.sample_composite_px(self.last_cursor_img.0, self.last_cursor_img.1);
            let code = if self.loupe_rgb {
                format!("{}, {}, {}", (px >> 16) & 255, (px >> 8) & 255, px & 255)
            } else {
                format!("#{}", super::hex_digits_of(px).to_ascii_uppercase())
            };
            let _ = clipboard::put_text(0, &code);
            return Some(Event::None);
        }

        if self.session.text_editing() {
            if mods.ctrl && !mods.alt {
                match key {
                    K::Char('+' | '=' | '-' | '_' | '0' | '1') => return None,
                    K::Char('a') | K::Char('A') => {
                        self.session.text_select_all();
                        return Some(Event::None);
                    }
                    K::Char('c') | K::Char('C') => {
                        if let Some(txt) = self.session.text_copy() {
                            let _ = clipboard::put_text(0, &txt);
                        }
                        return Some(Event::None);
                    }
                    K::Char('x') | K::Char('X') => {
                        if let Some(txt) = self.session.text_cut(&mut *self.raster) {
                            let _ = clipboard::put_text(0, &txt);
                        }
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('v') | K::Char('V') => {
                        if let Ok(Some(txt)) = clipboard::get_text(0) {
                            self.session.text_paste(&txt, &mut *self.raster);
                            self.sync_form(form);
                        }
                        return Some(Event::None);
                    }
                    K::Char('b') | K::Char('B') => {
                        self.session.toggle_text_bold();
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('i') | K::Char('I') => {
                        self.session.toggle_text_italic();
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('o') | K::Char('O') => {
                        self.session.toggle_text_outline();
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('h') | K::Char('H') => {
                        self.session.toggle_text_bg_box();
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('z') | K::Char('Z') => {
                        self.session
                            .undo_with_base_and_raster(Some(&self.base), &mut *self.raster);
                        self.reraster_text();
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('y') | K::Char('Y') => {
                        self.session
                            .redo_with_base_and_raster(Some(&self.base), &mut *self.raster);
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    _ => {}
                }
            }
            let tk = match key {
                K::Left => Some(TextKey::Left),
                K::Right => Some(TextKey::Right),
                K::Up => Some(TextKey::Up),
                K::Down => Some(TextKey::Down),
                K::Home => Some(TextKey::Home),
                K::End => Some(TextKey::End),
                K::Backspace => Some(TextKey::Backspace),
                K::Delete => Some(TextKey::Delete),
                K::Enter if !mods.is_chord() => Some(TextKey::Enter),
                _ => None,
            };
            if let Some(tk) = tk {
                self.session.text_key_ext(tk, mods.shift, &mut *self.raster);
                return Some(Event::None);
            }
            if let K::Char(c) = key {
                if !mods.is_chord() && !c.is_control() {
                    self.session.text_insert(&c.to_string(), &mut *self.raster);
                    return Some(Event::None);
                }
            }
            if key == K::Escape {
                if self.open_popup.take().is_some() {
                    self.more_hovered_open = false;
                    self.output_color_target = 0;
                    self.sync_form(form);
                    return Some(Event::None);
                }
                self.session.escape();
                self.sync_form(form);
                return Some(Event::None);
            }
            return (!matches!(key, K::Tab)).then_some(Event::None);
        }

        if mods.alt {
            // Allow W/A/S/D 1px cursor nudge while holding Alt for the loupe.
            return match key {
                K::Char('w') | K::Char('W') => Some(Event::Button("nudge_up")),
                K::Char('a') | K::Char('A') => Some(Event::Button("nudge_left")),
                K::Char('s') | K::Char('S') => Some(Event::Button("nudge_down")),
                K::Char('d') | K::Char('D') => Some(Event::Button("nudge_right")),
                _ => None,
            };
        }
        if mods.ctrl {
            match key {
                K::Char('z') | K::Char('Z') if mods.shift => {
                    self.session.clear_all();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('z') | K::Char('Z') => {
                    self.session
                        .undo_with_base_and_raster(Some(&self.base), &mut *self.raster);
                    self.reraster_text();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('y') | K::Char('Y') => {
                    self.session
                        .redo_with_base_and_raster(Some(&self.base), &mut *self.raster);
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('c') | K::Char('C') if mods.shift => {
                    self.session.yank_selected(&self.base);
                    return Some(Event::None);
                }
                K::Char('v') | K::Char('V') if mods.shift => {
                    self.session.paste_selected(&self.base);
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('c') | K::Char('C') if self.open_popup == Some(OpenPopup::ColorPicker) => {
                    let hex = format!(
                        "#{}",
                        super::hex_digits_of(self.session.color()).to_ascii_uppercase()
                    );
                    let _ = clipboard::put_text(0, &hex);
                    return Some(Event::None);
                }
                K::Char('v') | K::Char('V') if self.open_popup == Some(OpenPopup::ColorPicker) => {
                    if let Ok(Some(txt)) = clipboard::get_text(0) {
                        if let Some(parsed) = super::parse_hex_color(&txt) {
                            self.custom = parsed;
                            self.session.set_custom_color(parsed);
                            self.sync_picker_controls(form, true);
                            self.sync_form(form);
                        }
                    }
                    return Some(Event::None);
                }
                K::Char('d') | K::Char('D') if self.session.has_selected() => {
                    if self.session.yank_selected(&self.base) {
                        self.session.paste_selected(&self.base);
                        self.sync_form(form);
                    }
                    return Some(Event::None);
                }
                K::Char('c') | K::Char('C') => return Some(Event::Button("copy")),
                K::Char('s') | K::Char('S') => return Some(Event::Button("save")),
                K::Char('b') | K::Char('B') if self.session.tool() == CoreTool::Text => {
                    self.session.toggle_text_bold();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('i') | K::Char('I') if self.session.tool() == CoreTool::Text => {
                    self.session.toggle_text_italic();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('o') | K::Char('O') if self.session.tool() == CoreTool::Text => {
                    self.session.toggle_text_outline();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('h') | K::Char('H') if self.session.tool() == CoreTool::Text => {
                    self.session.toggle_text_bg_box();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                _ => return None,
            }
        }

        // Fine 1px cursor nudge during eyedropper or active drag.
        if self.eyedropper || self.session.interacting() {
            match key {
                K::Char('w') | K::Char('W') => return Some(Event::Button("nudge_up")),
                K::Char('a') | K::Char('A') => return Some(Event::Button("nudge_left")),
                K::Char('s') | K::Char('S') => return Some(Event::Button("nudge_down")),
                K::Char('d') | K::Char('D') => return Some(Event::Button("nudge_right")),
                _ => {}
            }
        }

        match key {
            K::Char('0') => {
                self.open_popup = None;
                if self.session.active_tool().is_some() {
                    self.session.deselect_tool_with_base(&self.base);
                } else {
                    self.session
                        .set_tool_with_base(self.session.tool(), &self.base);
                }
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char(c) if ('1'..='9').contains(&c) => {
                self.open_popup = None;
                let digit = c.to_digit(10).unwrap_or(1);
                if let Some(tool) = CoreTool::from_digit(digit) {
                    self.session.set_tool_with_base(tool, &self.base);
                    self.sync_form(form);
                }
                Some(Event::None)
            }
            K::Char('b') | K::Char('B') => {
                self.open_popup = None;
                self.session.set_tool_with_base(CoreTool::Pen, &self.base);
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('t') | K::Char('T') => {
                self.open_popup = None;
                self.session.set_tool_with_base(CoreTool::Text, &self.base);
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('e') | K::Char('E') => {
                self.open_popup = None;
                self.session
                    .set_tool_with_base(CoreTool::Eraser, &self.base);
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('n') | K::Char('N') => {
                self.open_popup = None;
                self.session
                    .set_tool_with_base(CoreTool::Counter, &self.base);
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('s') | K::Char('S') if self.session.tool() == CoreTool::Magnifier => {
                self.session.toggle_mag_smooth();
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('c') | K::Char('C') => {
                if self.session.tool().uses_color() {
                    self.session.cycle_color();
                    self.sync_picker_controls(form, true);
                    self.sync_form(form);
                }
                Some(Event::None)
            }
            K::Char('[') => {
                self.session.param_step_text(-1, &mut *self.raster);
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char(']') => {
                self.session.param_step_text(1, &mut *self.raster);
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('{') => {
                self.session.secondary_step(-1, &mut *self.raster);
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('}') => {
                self.session.secondary_step(1, &mut *self.raster);
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('+') | K::Char('=') => {
                if !self.session.has_selected() && self.session.active_tool().is_none() {
                    return None;
                }
                if self.session.tool() == CoreTool::Counter && self.session.has_selected() {
                    self.session.adjust_selected_counter(1, &mut *self.raster);
                } else if self.session.has_selected() {
                    self.session
                        .scale_selected(1, &mut *self.raster, &self.base);
                } else {
                    self.session.param_step_text(1, &mut *self.raster);
                }
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('-') | K::Char('_') => {
                if !self.session.has_selected() && self.session.active_tool().is_none() {
                    return None;
                }
                if self.session.tool() == CoreTool::Counter && self.session.has_selected() {
                    self.session.adjust_selected_counter(-1, &mut *self.raster);
                } else if self.session.has_selected() {
                    self.session
                        .scale_selected(-1, &mut *self.raster, &self.base);
                } else {
                    self.session.param_step_text(-1, &mut *self.raster);
                }
                self.refresh_mag();
                self.sync_form(form);
                Some(Event::None)
            }
            K::Delete | K::Backspace => {
                if self
                    .session
                    .delete_selected_with_base_and_raster(&self.base, &mut *self.raster)
                {
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            K::Left | K::Right | K::Up | K::Down if self.session.has_selected() => {
                let step = if mods.shift { 10.0 } else { 1.0 };
                let (dx, dy) = match key {
                    K::Left => (-step, 0.0),
                    K::Right => (step, 0.0),
                    K::Up => (0.0, -step),
                    _ => (0.0, step),
                };
                self.session.nudge_selected(dx, dy, &self.base);
                self.sync_form(form);
                Some(Event::None)
            }
            K::Tab => {
                self.open_popup = None;
                if self.session.cycle_sub_mode() {
                    self.refresh_mag();
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            K::Char('f') | K::Char('F') => {
                if self.session.toggle_fill_or_border() {
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            K::Char('l') | K::Char('L') => {
                let dir = if mods.shift { -1 } else { 1 };
                if self.session.step_line_or_connector(dir) {
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            K::Char('r') | K::Char('R') => {
                if self.session.cycle_corner_radius(mods.shift) {
                    self.refresh_mag();
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            K::Char('m') | K::Char('M') => {
                if self.session.toggle_mosaic_blur() {
                    self.refresh_mag();
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            K::Char(',') | K::Char('<') if self.session.tool() == CoreTool::Line => {
                self.session.step_start_cap(if mods.shift { -1 } else { 1 });
                self.sync_form(form);
                Some(Event::None)
            }
            K::Char('.') | K::Char('>') if self.session.tool() == CoreTool::Line => {
                self.session.step_end_cap(if mods.shift { -1 } else { 1 });
                self.sync_form(form);
                Some(Event::None)
            }
            K::Enter => {
                if self.session.polyline_so_far().is_some() {
                    self.session.enter();
                    self.sync_form(form);
                }
                Some(Event::None)
            }
            K::Escape => {
                if self.eyedropper {
                    self.eyedropper = false;
                    self.sync_form(form);
                    return Some(Event::None);
                }
                if self.open_popup.take().is_some() {
                    self.more_hovered_open = false;
                    self.output_color_target = 0;
                    self.sync_form(form);
                    return Some(Event::None);
                }
                if self.session.escape() {
                    self.sync_form(form);
                    Some(Event::None)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn wants_ime(&self) -> bool {
        self.session.text_editing()
    }

    pub(super) fn ime_insert(&mut self, text: &str) {
        self.session.text_insert(text, &mut *self.raster);
    }

    pub(super) fn ime_preedit(&mut self, text: &str) {
        self.session.text_preedit(text);
        self.reraster_text();
    }

    pub(super) fn ime_caret(&self, view: &View) -> Option<form::Rect> {
        let (x, y) = self.session.text_caret_hint()?;
        let sx = (view.ox + x * view.zoom).round() as i32;
        let sy = (view.oy + y * view.zoom).round() as i32;
        let h = (f64::from(self.session.font_size()) * view.zoom)
            .round()
            .max(8.0) as i32;
        Some(form::Rect::new(sx, sy, 2, h))
    }

    // ───────────── Flatten & Canvas Overlay Paint ─────────────

    pub(super) fn take_flattened_with_shadow(&mut self, force_shadow: bool) -> Option<EditOp> {
        self.session.refresh_magnifier(&self.base);
        self.session.finalize_with_base(&self.base);
        let scene = self
            .session
            .snapshot_scene_with_shadow(Some(&self.base), force_shadow);
        if self.session.is_empty() && !force_shadow {
            if self.had_prior_scene {
                return Some(EditOp::AnnotateSheet(crate::annotate::Flattened {
                    patches: Vec::new(),
                    ink: None,
                    frame: pikna_raster::OutputFrame::default(),
                    scene: None,
                    clear_existing: true,
                }));
            }
            return None;
        }
        let mut flat = self.session.flatten_with_shadow(force_shadow)?;
        flat.scene = (!scene.is_empty()).then(|| Box::new(scene));
        flat.clear_existing = false;
        Some(EditOp::AnnotateSheet(flat))
    }

    pub(super) fn paint(&mut self, c: &mut Canvas, view: &View, _form: &Form, cursor: (i32, i32)) {
        let place = pikna_raster::Placement {
            ox: view.ox,
            oy: view.oy,
            zoom: view.zoom,
        };
        let quality = pikna_raster::Quality::Good;
        let base = self.base.as_ref();
        // `session.ink_layer()` holds all committed patches, magnifiers, shapes, text, and
        // erasers in exact chronological z-order. Composite only the active pending preview on top.
        pikna_raster::draw_overlay(
            c.buf,
            c.w,
            c.h,
            self.session.ink_layer(),
            (0, 0),
            place,
            quality,
        );
        // Live clean-base patch clearing prior ink inside the Magnifier source box (`clear_content`).
        if let Some((cx, cy, cpatch)) = self.session.pending_source_clear_patch(base) {
            pikna_raster::draw_overlay(
                c.buf,
                c.w,
                c.h,
                &cpatch,
                (cx as i32, cy as i32),
                place,
                quality,
            );
        }
        if let Some((mx, my, mpatch)) = self.session.pending_magnifier_patch(base) {
            pikna_raster::draw_overlay(
                c.buf,
                c.w,
                c.h,
                &mpatch,
                (mx as i32, my as i32),
                place,
                quality,
            );
        }
        // Live `Multiply`-blended highlighter preview for active Marker annotations.
        if let Some((ox, oy, mscratch)) = self.session.pending_marker_scratch(base) {
            pikna_raster::draw_overlay(c.buf, c.w, c.h, &mscratch, (ox, oy), place, quality);
        }
        if let Some((ox, oy, scratch)) = self.session.pending_scratch() {
            pikna_raster::draw_overlay(c.buf, c.w, c.h, &scratch, (ox, oy), place, quality);
        }
        let xy = |p: (f64, f64)| {
            (
                (view.ox + p.0 * view.zoom).round() as i32,
                (view.oy + p.1 * view.zoom).round() as i32,
            )
        };
        if let Some((ox, oy, scratch)) = self
            .session
            .live_polyline_scratch(view.to_image((f64::from(cursor.0), f64::from(cursor.1))))
        {
            pikna_raster::draw_overlay(c.buf, c.w, c.h, &scratch, (ox, oy), place, quality);
        }
        if let Some((kind, anchor, now)) = self.session.area_rubber_band() {
            let (x0, y0) = (anchor.0.min(now.0), anchor.1.min(now.1));
            let (x1, y1) = (anchor.0.max(now.0), anchor.1.max(now.1));
            let sx = (view.ox + x0 * view.zoom).round() as i32;
            let sy = (view.oy + y0 * view.zoom).round() as i32;
            let sw = ((x1 - x0) * view.zoom).round().max(1.0) as i32;
            let sh = ((y1 - y0) * view.zoom).round().max(1.0) as i32;
            let edge = match kind {
                AreaWireKind::EraseRect | AreaWireKind::EraseEllipse => 0xFFE5_3935, // theme: semantic
                AreaWireKind::BlurRect | AreaWireKind::BlurEllipse => 0xFF60_A5FA, // theme: semantic
                _ => 0xFF90_9090, // theme: semantic
            };
            if kind.is_ellipse() {
                let (cx, cy) = (sx as f64 + sw as f64 * 0.5, sy as f64 + sh as f64 * 0.5);
                let (rx, ry) = ((sw as f64 * 0.5).max(1.0), (sh as f64 * 0.5).max(1.0));
                let n = ((sw + sh) as usize).clamp(32, 160);
                for i in 0..n {
                    if i % 2 == 0 {
                        let a0 = i as f64 / n as f64 * std::f64::consts::TAU;
                        let a1 = (i + 1) as f64 / n as f64 * std::f64::consts::TAU;
                        c.line(
                            (
                                (cx + a0.cos() * rx).round() as i32,
                                (cy + a0.sin() * ry).round() as i32,
                            ),
                            (
                                (cx + a1.cos() * rx).round() as i32,
                                (cy + a1.sin() * ry).round() as i32,
                            ),
                            1,
                            edge,
                        );
                    }
                }
            } else {
                stroke_rect(c, sx, sy, sw, sh, edge);
            }
        }

        // Dashed rotated selection frame for active Text & Area annotations.
        if let Some(corners) = self.session.pending_dashed_corners() {
            for i in 0..4 {
                draw_dashed_line(c, xy(corners[i]), xy(corners[(i + 1) % 4]));
            }
        }

        // Selected text highlight inside active text editing session (supports rotation).
        if let Some(ts) = self.session.text_session() {
            if let Some((sel_a, sel_b)) = ts.selected_range() {
                if sel_a < sel_b {
                    let size = self.session.font_size();
                    let ln_h = ts.line_height(size);
                    let xform = self.session.text_box_transform();
                    for (line_idx, (l0, l1)) in ts.line_ranges().into_iter().enumerate() {
                        let lo = sel_a.max(l0);
                        let hi = sel_b.min(l1);
                        if lo < hi {
                            let x_start = ts.col_x(line_idx, lo - l0, size);
                            let x_end = ts.col_x(line_idx, hi - l0, size);
                            let y_top = ts.anchor.1 + line_idx as f64 * ln_h;
                            let y_bot = y_top + ln_h;
                            if let Some(((tcx, tcy), ang)) = xform {
                                if ang.abs() >= 1e-4 {
                                    let (s, co) = ang.sin_cos();
                                    let rot = |px: f64, py: f64| {
                                        let (dx, dy) = (px - tcx, py - tcy);
                                        xy((tcx + dx * co - dy * s, tcy + dx * s + dy * co))
                                    };
                                    let p0 = rot(ts.anchor.0 + x_start, y_top);
                                    let p1 = rot(ts.anchor.0 + x_end, y_top);
                                    let p2 = rot(ts.anchor.0 + x_end, y_bot);
                                    let p3 = rot(ts.anchor.0 + x_start, y_bot);
                                    let steps = ((ln_h * view.zoom).ceil() as usize).clamp(2, 64);
                                    for st in 0..=steps {
                                        let t = st as f64 / steps as f64;
                                        let a = (
                                            (p0.0 as f64 + (p3.0 - p0.0) as f64 * t).round() as i32,
                                            (p0.1 as f64 + (p3.1 - p0.1) as f64 * t).round() as i32,
                                        );
                                        let b = (
                                            (p1.0 as f64 + (p2.0 - p1.0) as f64 * t).round() as i32,
                                            (p1.1 as f64 + (p2.1 - p1.1) as f64 * t).round() as i32,
                                        );
                                        c.line(a, b, 1, 0x5520_80F0); // theme: semantic
                                    }
                                    continue;
                                }
                            }
                            let sx0 = view.ox + (ts.anchor.0 + x_start) * view.zoom;
                            let sy0 = view.oy + y_top * view.zoom;
                            let sw = ((x_end - x_start) * view.zoom).round().max(2.0) as usize;
                            let sh = (ln_h * view.zoom).round().max(6.0) as usize;
                            let sw_c = sw.min(c.w.max(1));
                            let sh_c = sh.min(c.h.max(1));
                            let mask = vec![0x55u8; sw_c * sh_c];
                            c.blit_mask(
                                sx0.round() as i32,
                                sy0.round() as i32,
                                sw_c,
                                sh_c,
                                &mask,
                                0xFF20_80F0, // theme: semantic
                            );
                        }
                    }
                }
            }
        }

        // Dashed 1px black/white selection box on Magnifier source area (concentric / LineOnly / LineDot).
        if let Some((msx, msy, msw, msh, mell)) = self.session.pending_magnifier_source_outline() {
            if mell {
                let (ecx, ecy) = (
                    view.ox + (msx + msw * 0.5) * view.zoom,
                    view.oy + (msy + msh * 0.5) * view.zoom,
                );
                let (erx, ery) = (
                    (msw * 0.5 * view.zoom).max(1.0),
                    (msh * 0.5 * view.zoom).max(1.0),
                );
                let n = ((msw + msh) * view.zoom) as usize;
                let n = n.clamp(32, 180);
                for i in 0..n {
                    let a0 = i as f64 / n as f64 * std::f64::consts::TAU;
                    let a1 = (i + 1) as f64 / n as f64 * std::f64::consts::TAU;
                    let col = if (i / 2) % 2 == 0 {
                        0xFFFF_FFFF // theme: semantic
                    } else {
                        0xFF00_0000 // theme: semantic
                    };
                    c.line(
                        (
                            (ecx + a0.cos() * erx).round() as i32,
                            (ecy + a0.sin() * ery).round() as i32,
                        ),
                        (
                            (ecx + a1.cos() * erx).round() as i32,
                            (ecy + a1.sin() * ery).round() as i32,
                        ),
                        1,
                        col,
                    );
                }
            } else {
                let p0 = xy((msx, msy));
                let p1 = xy((msx + msw, msy));
                let p2 = xy((msx + msw, msy + msh));
                let p3 = xy((msx, msy + msh));
                draw_dashed_line(c, p0, p1);
                draw_dashed_line(c, p1, p2);
                draw_dashed_line(c, p2, p3);
                draw_dashed_line(c, p3, p0);
            }
        }

        // Snipaste-authentic hollow 7×7 resize handles, blue 13×13 Text/Counter badges,
        // and stemless floating circular rotation badge.
        let accent = form::StripColors::from_theme(c.theme).accent;
        let is_text = self.session.is_text_pending();
        let stem_img = ROTATE_STEM_SCREEN / view.zoom.max(0.01);
        let handles = self.session.pending_handles_meta(stem_img);
        for (kind, handle) in &handles {
            let (hx, hy) = xy(*handle);
            match kind {
                HandleKind::Rotate => {
                    fill_disc(c, hx, hy, 8.0, accent);
                    fill_disc(c, hx, hy, 7.0, 0xFFFF_FFFF); // theme: semantic
                    draw_rotate_arrow(c, hx, hy, 3.8, accent);
                }
                HandleKind::Delete => {
                    let hov = (cursor.0 - hx).abs() <= 7 && (cursor.1 - hy).abs() <= 7;
                    draw_blue_badge(c, hx, hy, accent, hov, BadgeGlyph::Close);
                }
                HandleKind::CounterScale => {
                    let hov = (cursor.0 - hx).abs() <= 7 && (cursor.1 - hy).abs() <= 7;
                    draw_blue_badge(c, hx, hy, accent, hov, BadgeGlyph::DiagNwSe);
                }
                HandleKind::Resize(idx) if is_text => {
                    let hov = (cursor.0 - hx).abs() <= 7 && (cursor.1 - hy).abs() <= 7;
                    let glyph = if *idx == 3 {
                        BadgeGlyph::DiagNeSw
                    } else {
                        BadgeGlyph::DiagNwSe
                    };
                    draw_blue_badge(c, hx, hy, accent, hov, glyph);
                }
                HandleKind::MagSource => {
                    let s = 7i32;
                    c.fill_rect(hx - s / 2, hy - s / 2, s as usize, s as usize, 0xFFFF_6D00); // theme: semantic
                    stroke_rect(c, hx - s / 2, hy - s / 2, s, s, 0xFF00_0000); // theme: semantic
                }
                _ => {
                    // Hollow 7×7 square: outer white 1px frame + inner dark/accent 1px frame.
                    stroke_rect(c, hx - 3, hy - 3, 7, 7, 0xFFFF_FFFF); // theme: semantic
                    stroke_rect(c, hx - 2, hy - 2, 5, 5, accent);
                }
            }
        }
        // Compact 13×13 blue corner badges surrounding a selected Counter circle.
        if let Some(btns) = self
            .session
            .selected_counter_buttons(view.ox, view.oy, view.zoom, c.h as f64)
        {
            for (kind, (bx, by, bw, bh)) in btns {
                let hov =
                    cursor.0 >= bx && cursor.0 < bx + bw && cursor.1 >= by && cursor.1 < by + bh;
                let (cx, cy) = (bx + bw / 2, by + bh / 2);
                let glyph = match kind {
                    CounterBtn::Inc => BadgeGlyph::Plus,
                    CounterBtn::Dec => BadgeGlyph::Minus,
                    CounterBtn::Delete => BadgeGlyph::Close,
                    CounterBtn::Restart => BadgeGlyph::Restart,
                };
                draw_blue_badge(c, cx, cy, accent, hov, glyph);
            }
        }
        if let Some((x, y)) = self.session.text_caret_hint() {
            if self.session.text_editing() {
                let sx = (view.ox + x * view.zoom).round() as i32;
                let sy = (view.oy + y * view.zoom).round() as i32;
                let lh = self
                    .session
                    .text_session()
                    .map_or(f64::from(self.session.font_size()) * 1.25, |ts| {
                        ts.line_height(self.session.font_size())
                    });
                let h = (lh * view.zoom).round().max(6.0) as usize;
                c.fill_rect(sx, sy, 1, h, 0xFFFF_FFFF); // theme: semantic
                c.fill_rect(sx + 1, sy, 1, h, 0xFF00_0000); // theme: semantic
            }
        }
        if self.alt_held || self.eyedropper {
            let at = view.to_image((f64::from(cursor.0), f64::from(cursor.1)));
            let (ix, iy) = (at.0.floor() as i32, at.1.floor() as i32);
            if ix >= 0 && iy >= 0 && ix < base.w as i32 && iy < base.h as i32 {
                self.paint_pixel_loupe(c, cursor, ix, iy);
            }
        } else if self.session.shows_brush_ring() {
            let radius = self.session.width() as f64 / 2.0 * view.zoom;
            let color = if !self.session.tool().uses_color() {
                0xFFFF_FFFF // theme: semantic
            } else {
                self.session.color()
            };
            crate::ui::canvas::ring(c, cursor.0, cursor.1, radius + 1.0, 0x9900_0000); // theme: semantic
            crate::ui::canvas::ring(c, cursor.0, cursor.1, radius, color);
        }
    }

    /// Snipaste-style `11×11` pixel-grid loupe with coordinates and HEX/RGB readout.
    fn paint_pixel_loupe(&mut self, c: &mut Canvas, cursor: (i32, i32), ix: i32, iy: i32) {
        let cell = 10i32;
        let grid_px = 11 * cell;
        let foot_h = 40i32;
        let card_w = grid_px + 2;
        let card_h = grid_px + 2 + foot_h;
        let mut x0 = cursor.0 + 18;
        let mut y0 = cursor.1 + 18;
        if x0 + card_w > c.w as i32 - 4 {
            x0 = cursor.0 - card_w - 18;
        }
        if y0 + card_h > c.h as i32 - 4 {
            y0 = cursor.1 - card_h - 18;
        }
        x0 = x0.max(4);
        y0 = y0.max(4);

        c.fill_rect(
            x0,
            y0,
            card_w as usize,
            card_h as usize,
            c.theme.compact.card_bg,
        );
        for gy in 0..11i32 {
            for gx in 0..11i32 {
                let col = self.sample_composite_px(ix + gx - 5, iy + gy - 5);
                c.fill_rect(
                    x0 + 1 + gx * cell,
                    y0 + 1 + gy * cell,
                    cell as usize,
                    cell as usize,
                    col,
                );
            }
        }
        // Subtle 1px pixel grid lines.
        for g in 1..11i32 {
            c.fill_rect(
                x0 + 1 + g * cell,
                y0 + 1,
                1,
                grid_px as usize,
                c.theme.compact.sep,
            );
            c.fill_rect(
                x0 + 1,
                y0 + 1 + g * cell,
                grid_px as usize,
                1,
                c.theme.compact.sep,
            );
        }
        // Highlight center pixel `(5, 5)`.
        let cx = x0 + 1 + 5 * cell;
        let cy = y0 + 1 + 5 * cell;
        stroke_rect(c, cx - 1, cy - 1, cell + 2, cell + 2, 0xFFFF_FFFF); // theme: semantic
        stroke_rect(c, cx, cy, cell, cell, c.theme.primary_bg);
        stroke_rect(c, x0, y0, card_w, card_h, c.theme.primary_bg);

        let center_px = self.sample_composite_px(ix, iy);
        let pos_txt = format!("({ix}, {iy})");
        let col_txt = if self.loupe_rgb {
            format!(
                "{}, {}, {}",
                (center_px >> 16) & 255,
                (center_px >> 8) & 255,
                center_px & 255
            )
        } else {
            format!("#{}", super::hex_digits_of(center_px).to_ascii_uppercase())
        };
        let sw_x = x0 + 7;
        let sw_y = y0 + grid_px + 9;
        c.fill_rect(sw_x, sw_y, 12, 12, center_px);
        stroke_rect(c, sw_x, sw_y, 12, 12, c.theme.compact.swatch_edge);
        self.raster
            .draw(c, x0 + 25, y0 + grid_px + 5, &pos_txt, 11, c.theme.muted);
        self.raster
            .draw(c, x0 + 25, y0 + grid_px + 20, &col_txt, 11, c.theme.text);
    }
}

fn over_px(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 0 {
        return dst;
    }
    if sa == 255 {
        return src;
    }
    let inv = 255 - sa;
    let mix = |shift: u32| {
        let s = (src >> shift) & 255;
        let d = (dst >> shift) & 255;
        (s + (d * inv + 127) / 255).min(255)
    };
    (mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

fn stroke_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32) {
    c.fill_rect(x, y, w.max(1) as usize, 1, color);
    c.fill_rect(x, y + h - 1, w.max(1) as usize, 1, color);
    c.fill_rect(x, y, 1, h.max(1) as usize, color);
    c.fill_rect(x + w - 1, y, 1, h.max(1) as usize, color);
}

fn draw_dashed_line(c: &mut Canvas, a: (i32, i32), b: (i32, i32)) {
    let dx = (b.0 - a.0) as f64;
    let dy = (b.1 - a.1) as f64;
    let len = dx.hypot(dy);
    if len < 1.0 {
        return;
    }
    let step = 5.0;
    let mut t = 0.0;
    let mut white = true;
    while t < len {
        let t1 = (t + step).min(len);
        let p0 = (
            (a.0 as f64 + dx * t / len).round() as i32,
            (a.1 as f64 + dy * t / len).round() as i32,
        );
        let p1 = (
            (a.0 as f64 + dx * t1 / len).round() as i32,
            (a.1 as f64 + dy * t1 / len).round() as i32,
        );
        c.line(p0, p1, 1, if white { 0xFFFF_FFFF } else { 0xFF1A_1A1A }); // theme: semantic
        t += step;
        white = !white;
    }
}

#[derive(Clone, Copy)]
enum BadgeGlyph {
    Plus,
    Minus,
    Close,
    Restart,
    DiagNwSe,
    DiagNeSw,
}

/// Snipaste-style compact `13×13` accent rounded-square canvas handle badge.
fn draw_blue_badge(
    c: &mut Canvas,
    cx: i32,
    cy: i32,
    accent: u32,
    hovered: bool,
    glyph: BadgeGlyph,
) {
    let bx = cx - 6;
    let by = cy - 6;
    let fill = if hovered {
        let lift = |s: u32| (((accent >> s) & 255) + 26).min(255);
        0xFF00_0000 | (lift(16) << 16) | (lift(8) << 8) | lift(0) // theme: semantic
    } else {
        accent
    };
    c.fill_round_rect(bx - 1, by - 1, 15, 15, 3, 0xFFFF_FFFF); // theme: semantic
    c.fill_round_rect(bx, by, 13, 13, 2, fill);
    let fg = 0xFFFF_FFFF; // theme: semantic
    match glyph {
        BadgeGlyph::Plus => {
            c.fill_rect(cx - 3, cy, 7, 1, fg);
            c.fill_rect(cx, cy - 3, 1, 7, fg);
        }
        BadgeGlyph::Minus => {
            c.fill_rect(cx - 3, cy, 7, 1, fg);
        }
        BadgeGlyph::Close => {
            c.line((cx - 3, cy - 3), (cx + 3, cy + 3), 1, fg);
            c.line((cx + 3, cy - 3), (cx - 3, cy + 3), 1, fg);
        }
        BadgeGlyph::Restart => {
            draw_rotate_arrow(c, cx, cy, 3.2, fg);
        }
        BadgeGlyph::DiagNwSe => {
            c.line((cx - 3, cy - 3), (cx + 3, cy + 3), 1, fg);
            c.fill_rect(cx - 3, cy - 3, 3, 1, fg);
            c.fill_rect(cx - 3, cy - 3, 1, 3, fg);
            c.fill_rect(cx + 1, cy + 3, 3, 1, fg);
            c.fill_rect(cx + 3, cy + 1, 1, 3, fg);
        }
        BadgeGlyph::DiagNeSw => {
            c.line((cx + 3, cy - 3), (cx - 3, cy + 3), 1, fg);
            c.fill_rect(cx + 1, cy - 3, 3, 1, fg);
            c.fill_rect(cx + 3, cy - 3, 1, 3, fg);
            c.fill_rect(cx - 3, cy + 3, 3, 1, fg);
            c.fill_rect(cx - 3, cy + 1, 1, 3, fg);
        }
    }
}

fn fill_disc(c: &mut Canvas, cx: i32, cy: i32, r: f32, color: u32) {
    let x0 = (cx as f32 - r - 1.0).floor() as i32;
    let y0 = (cy as f32 - r - 1.0).floor() as i32;
    let side = ((r + 1.0) * 2.0).ceil() as usize;
    let mut mask = vec![0u8; side * side];
    for yy in 0..side {
        for xx in 0..side {
            let px = (x0 + xx as i32) as f32;
            let py = (y0 + yy as i32) as f32;
            let d = (px - cx as f32).hypot(py - cy as f32);
            mask[yy * side + xx] = ((r + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    c.blit_mask(x0, y0, side, side, &mask, color);
}

/// Crisp anti-aliased clockwise circular arrow (`↻`) with a tangent arrowhead at the arc end.
fn draw_rotate_arrow(c: &mut Canvas, cx: i32, cy: i32, r: f32, color: u32) {
    let a_start = -std::f32::consts::PI * 0.20; // tail at ~2:00
    let a_span = std::f32::consts::PI * 1.50; // 270° clockwise sweep to ~11:00
    let a_end = a_start + a_span;
    let segs = 16usize;
    let side = ((r + 3.5) * 2.0).ceil() as usize;
    let x0 = cx - side as i32 / 2;
    let y0 = cy - side as i32 / 2;
    let mut mask = vec![0u8; side * side];
    let half_w = 0.65_f32;
    for i in 0..segs {
        let t0 = a_start + a_span * (i as f32 / segs as f32);
        let t1 = a_start + a_span * ((i + 1) as f32 / segs as f32);
        let (ax, ay) = (cx as f32 + t0.cos() * r, cy as f32 + t0.sin() * r);
        let (bx, by) = (cx as f32 + t1.cos() * r, cy as f32 + t1.sin() * r);
        let (vx, vy) = (bx - ax, by - ay);
        let vlen2 = (vx * vx + vy * vy).max(1e-4);
        for yy in 0..side {
            for xx in 0..side {
                let px = (x0 + xx as i32) as f32;
                let py = (y0 + yy as i32) as f32;
                let u = (((px - ax) * vx + (py - ay) * vy) / vlen2).clamp(0.0, 1.0);
                let d = (px - (ax + u * vx)).hypot(py - (ay + u * vy));
                let cov = ((half_w + 0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
                let slot = &mut mask[yy * side + xx];
                if cov > *slot {
                    *slot = cov;
                }
            }
        }
    }
    // Filled tangent arrowhead at `a_end` pointing clockwise (`+dt`) into the gap.
    let (tx, ty) = (cx as f32 + a_end.cos() * r, cy as f32 + a_end.sin() * r);
    let (dx, dy) = (-a_end.sin(), a_end.cos());
    let (nx, ny) = (a_end.cos(), a_end.sin());
    let p_tip = (tx + dx * 2.6, ty + dy * 2.6);
    let p_w1 = (tx - dx * 0.9 + nx * 2.3, ty - dy * 0.9 + ny * 2.3);
    let p_w2 = (tx - dx * 0.9 - nx * 2.3, ty - dy * 0.9 - ny * 2.3);
    let edge = |px: f32, py: f32, a: (f32, f32), b: (f32, f32)| -> f32 {
        (px - a.0) * (b.1 - a.1) - (py - a.1) * (b.0 - a.0)
    };
    let sign = edge(p_w2.0, p_w2.1, p_tip, p_w1).signum();
    let seg_dist = |px: f32, py: f32, a: (f32, f32), b: (f32, f32)| -> f32 {
        let (vx, vy) = (b.0 - a.0, b.1 - a.1);
        let u =
            (((px - a.0) * vx + (py - a.1) * vy) / (vx * vx + vy * vy).max(1e-4)).clamp(0.0, 1.0);
        (px - (a.0 + u * vx)).hypot(py - (a.1 + u * vy))
    };
    for yy in 0..side {
        for xx in 0..side {
            let px = (x0 + xx as i32) as f32;
            let py = (y0 + yy as i32) as f32;
            let e0 = edge(px, py, p_tip, p_w1) * sign;
            let e1 = edge(px, py, p_w1, p_w2) * sign;
            let e2 = edge(px, py, p_w2, p_tip) * sign;
            let d = seg_dist(px, py, p_tip, p_w1)
                .min(seg_dist(px, py, p_w1, p_w2))
                .min(seg_dist(px, py, p_w2, p_tip));
            let sd = if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                -d
            } else {
                d
            };
            let cov = ((0.5 - sd).clamp(0.0, 1.0) * 255.0).round() as u8;
            let slot = &mut mask[yy * side + xx];
            if cov > *slot {
                *slot = cov;
            }
        }
    }
    c.blit_mask(x0, y0, side, side, &mask, color);
}

impl Tool {
    /// Floating visual popup spec requested by the annotation toolbar, if open.
    pub(in crate::app) fn annotate_popup_spec(&self) -> Option<PopupSpec> {
        match &self.state {
            super::State::Annotate(s) => s.popup_spec(),
            _ => None,
        }
    }

    /// Apply an interaction event from the floating visual popup window.
    pub(in crate::app) fn annotate_popup_action(&mut self, action: PopupAction) {
        if let super::State::Annotate(s) = &mut self.state {
            s.on_popup_action(&mut self.form, action);
        }
    }

    /// Dismiss any open annotation popup (returns true if one was open).
    pub(in crate::app) fn annotate_dismiss_popup(&mut self) -> bool {
        match &mut self.state {
            super::State::Annotate(s) => s.dismiss_popup(&mut self.form),
            _ => false,
        }
    }

    /// Contextual annotation shortcuts; returns `Some(ev)` if consumed.
    pub(super) fn annotate_canvas_event(
        &mut self,
        key: form::Key,
        mods: form::Mods,
    ) -> Option<Event> {
        let super::State::Annotate(state) = &mut self.state else {
            return None;
        };
        if self.form.wants_text() && !state.session.text_editing() {
            return None;
        }
        state.canvas_event(key, mods, &mut self.form)
    }

    #[cfg(test)]
    pub(super) fn annotate_canvas_key(&mut self, key: form::Key, mods: form::Mods) -> bool {
        self.annotate_canvas_event(key, mods).is_some()
    }

    #[cfg(test)]
    pub(super) fn annotate_wheel(&mut self, steps: f64) -> bool {
        self.annotate_wheel_with(steps, false)
    }

    pub(super) fn annotate_right_click(&mut self) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.right_click(&mut self.form);
        true
    }

    pub(in crate::app) fn annotate_right_click_bar_id(&mut self, id: &'static str) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.right_click_bar_id(id, &mut self.form)
    }

    pub(in crate::app) fn annotate_paste_clipboard_text(&mut self, clip: &str) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        if state.session.text_editing() {
            state.session.text_paste(clip, &mut *state.raster);
            state.sync_form(&mut self.form);
            true
        } else {
            false
        }
    }

    pub(in crate::app) fn annotate_wants_ime(&self) -> bool {
        matches!(&self.state, super::State::Annotate(s) if s.wants_ime())
    }

    pub(super) fn annotate_ime_insert(&mut self, text: &str) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        if !state.wants_ime() {
            return false;
        }
        state.ime_insert(text);
        true
    }

    pub(super) fn annotate_ime_preedit(&mut self, text: &str) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        if !state.wants_ime() {
            return false;
        }
        state.ime_preedit(text);
        true
    }

    pub(super) fn annotate_ime_caret(&self, view: &View) -> Option<form::Rect> {
        match &self.state {
            super::State::Annotate(s) => s.ime_caret(view),
            _ => None,
        }
    }

    pub(super) fn take_session_edit(&mut self) -> Option<EditOp> {
        self.take_session_edit_with_shadow(false)
    }
}

/// Shared event outcome reported by [`PinAnnotate`] to the Pin window host.
pub(crate) enum PinOutcome {
    Stay,
    Finish,
    Discard,
    Copy(Box<pikna_raster::Bitmap>),
    Save(Box<pikna_raster::Bitmap>),
    NudgeCursor(i32, i32),
}

/// Reusable Snipaste-aligned annotation controller shared by Pin windows (`贴图`).
/// Keeps `base`, `Session`, `Form`, `sub_form`, and popups permanently alive across
/// hide/show, rotate/flip, copy, save, and close/restore cycles.
pub(crate) struct PinAnnotate {
    pub(crate) form: Form,
    state: State,
}

impl PinAnnotate {
    pub(crate) fn new(base: Arc<pikna_raster::Bitmap>, scene: Option<&AnnotationScene>) -> Self {
        let mut raster = Box::new(Text::new_gray());
        let session = match scene {
            Some(sc) => Session::from_scene(sc, &base, &mut *raster),
            None => Session::new((base.w, base.h)),
        };
        let (mut form, sub_form) = build_forms(&session, true);
        form.set_dock(0.0);
        let mut state = State {
            session,
            raster,
            base,
            preview_clean: None,
            had_prior_scene: scene.is_some(),
            for_pin: true,
            custom: DEFAULT_CUSTOM,
            open_popup: None,
            popup_scroll: 0,
            color_readout_mode: 0,
            output_color_target: 0,
            more_hovered_open: false,
            eyedropper: false,
            export_shadow: false,
            alt_held: false,
            shift_held: false,
            loupe_rgb: false,
            last_cursor_img: (0, 0),
            sub_form,
            split_strip: true,
            more_open: false,
            picker_open: false,
            wheel_acc: 0.0,
            press_screen: None,
        };
        state.sync_form(&mut form);
        Self { form, state }
    }

    pub(crate) fn sub_form(&self) -> Option<&Form> {
        self.state.sub_form_visible()
    }

    pub(crate) fn sub_form_mut(&mut self) -> Option<&mut Form> {
        self.state.sub_form_visible_mut()
    }

    pub(crate) fn popup_spec(&self) -> Option<PopupSpec> {
        self.state.popup_spec()
    }

    pub(crate) fn popup_action(&mut self, action: PopupAction) {
        self.state.on_popup_action(&mut self.form, action);
    }

    pub(crate) fn dismiss_popup(&mut self) -> bool {
        self.state.dismiss_popup(&mut self.form)
    }

    pub(crate) fn right_click_bar_id(&mut self, id: &'static str) -> bool {
        self.state.right_click_bar_id(id, &mut self.form)
    }

    pub(crate) fn hover_more(&mut self, open: bool) {
        self.state.set_more_hovered(open, &mut self.form);
    }

    pub(crate) fn more_is_hover_open(&self) -> bool {
        self.state.more_is_hover_open()
    }

    pub(crate) fn set_live_mods(&mut self, alt: bool, shift: bool, space: bool) {
        self.state.set_live_mods(alt, shift, space);
    }

    pub(crate) fn on_event(&mut self, ev: Event, ctrl_held: bool) -> PinOutcome {
        self.state.set_export_shadow(ctrl_held);
        match self.state.on_event(&mut self.form, ev) {
            Outcome::Stay => PinOutcome::Stay,
            Outcome::Close => PinOutcome::Finish,
            Outcome::Discard => PinOutcome::Discard,
            Outcome::CopyBitmap(bmp) => PinOutcome::Copy(bmp),
            Outcome::SaveAnnotated => {
                let bmp = self.render_composite(ctrl_held);
                PinOutcome::Save(Box::new(bmp))
            }
            Outcome::NudgeCursor(dx, dy) => PinOutcome::NudgeCursor(dx, dy),
            _ => PinOutcome::Stay,
        }
    }

    pub(crate) fn press(
        &mut self,
        p: (f64, f64),
        view: &View,
        mods: GestureMods,
        clicks: u32,
    ) -> bool {
        self.state.press(p, view, mods, clicks, &mut self.form)
    }

    pub(crate) fn drag_to(&mut self, p: (f64, f64), view: &View, mods: GestureMods) -> bool {
        self.state.drag_to(p, view, mods)
    }

    pub(crate) fn release(&mut self) -> bool {
        self.state.release(&mut self.form)
    }

    pub(crate) fn right_click(&mut self) -> bool {
        self.state.right_click(&mut self.form)
    }

    pub(crate) fn paste_clipboard_text(&mut self, clip: &str) -> bool {
        if self.state.session.text_editing() {
            self.state.session.text_paste(clip, &mut *self.state.raster);
            self.state.sync_form(&mut self.form);
            true
        } else {
            false
        }
    }

    pub(crate) fn annotation_text(&self) -> Option<String> {
        self.state.session.annotation_text()
    }

    pub(crate) fn wheel(&mut self, steps: f64, shift: bool) -> bool {
        self.state.wheel_with(steps, shift, &mut self.form)
    }

    pub(crate) fn canvas_event(&mut self, key: form::Key, mods: form::Mods) -> Option<Event> {
        self.state.canvas_event(key, mods, &mut self.form)
    }

    pub(crate) fn cursor(&self, p: (f64, f64), view: &View) -> CursorIcon {
        self.state.cursor(p, view)
    }

    pub(crate) fn dragging(&self) -> bool {
        self.state.dragging()
    }

    pub(crate) fn ring_visible(&self) -> bool {
        self.state.ring_visible()
    }

    pub(crate) fn wants_ime(&self) -> bool {
        self.state.wants_ime()
    }

    pub(crate) fn ime_insert(&mut self, text: &str) {
        self.state.ime_insert(text);
    }

    pub(crate) fn ime_preedit(&mut self, text: &str) {
        self.state.ime_preedit(text);
    }

    pub(crate) fn ime_caret(&self, view: &View) -> Option<form::Rect> {
        self.state.ime_caret(view)
    }

    pub(crate) fn paint(&mut self, c: &mut Canvas, view: &View, cursor: (i32, i32)) {
        self.state.paint(c, view, &self.form, cursor);
    }

    pub(crate) fn commit_pending(&mut self) {
        self.state.session.refresh_magnifier(&self.state.base);
        self.state.session.finalize_with_base(&self.state.base);
        self.state.sync_form(&mut self.form);
    }

    pub(crate) fn render_composite(&self, force_shadow: bool) -> pikna_raster::Bitmap {
        self.state
            .session
            .render_composite_with_shadow(&self.state.base, force_shadow)
    }

    pub(crate) fn snapshot_scene(&self) -> AnnotationScene {
        self.state
            .session
            .snapshot_scene_with_shadow(Some(&self.state.base), false)
    }

    pub(crate) fn restore_scene(
        &mut self,
        base: Arc<pikna_raster::Bitmap>,
        scene: &AnnotationScene,
    ) {
        self.state.base = base;
        self.state
            .session
            .restore_scene(scene, &self.state.base, &mut *self.state.raster);
        self.state.sync_form(&mut self.form);
    }

    pub(crate) fn transform_dihedral(
        &mut self,
        kind: Dihedral,
        new_base: Arc<pikna_raster::Bitmap>,
    ) {
        self.commit_pending();
        self.state.base = new_base;
        self.state
            .session
            .transform_dihedral(kind, &self.state.base);
        self.state.sync_form(&mut self.form);
    }

    pub(crate) fn can_redo(&self) -> bool {
        self.state.session.can_redo()
    }

    pub(crate) fn undo(&mut self) -> bool {
        if !self.state.session.can_undo() && !self.state.session.has_selected() {
            return false;
        }
        self.state
            .session
            .undo_with_base_and_raster(Some(&self.state.base), &mut *self.state.raster);
        self.state.sync_form(&mut self.form);
        true
    }

    pub(crate) fn redo(&mut self) -> bool {
        if !self.state.session.can_redo() {
            return false;
        }
        self.state
            .session
            .redo_with_base_and_raster(Some(&self.state.base), &mut *self.state.raster);
        self.state.sync_form(&mut self.form);
        true
    }

    pub(crate) fn has_annotations(&self) -> bool {
        !self.state.session.is_empty()
    }
}

#[cfg(test)]
mod tests;
