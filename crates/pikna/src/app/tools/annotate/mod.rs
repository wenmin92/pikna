//! Snipaste-aligned annotation tool: two-tier compact toolbar, per-tool sub-bars,
//! wheel-tunable controls, inline HSV+Hex color picker, `⋮` output options (shadow/border),
//! instant Pin/Save/Copy actions, and full single-key (`1`–`9`) contextual shortcuts.

use std::sync::Arc;

use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::annotate::{
    AreaWireKind, BrushArea, CapStyle, CounterStyle, CursorHint, LineStyle, MagConnector, Session,
    ShapeKind, Tool as CoreTool, COLORS, MAX_WIDTH,
};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form::{self, Event, Field, Fmt, Form, Seg};
use crate::ui::hints::HintItem;
use crate::ui::icons::Icon;
use crate::ui::text::Text;
use crate::view::View;

// Form row indices: Row 1 main bar (0), divider rule (1), Row 2 dynamic tool sub-bar (2),
// optional `⋮` output options bar (3), and optional visual HSV+Hex color picker (4..7).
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

/// Names for the 20-color Snipaste 2×10 palette (tooltips & a11y).
const COLOR_NAMES: [Msg; 20] = [
    n_("黑"),
    n_("深灰"),
    n_("红"),
    n_("橙"),
    n_("黄"),
    n_("绿"),
    n_("青"),
    n_("蓝"),
    n_("紫"),
    n_("玫红"),
    n_("白"),
    n_("浅灰"),
    n_("浅红"),
    n_("浅橙"),
    n_("浅黄"),
    n_("浅绿"),
    n_("天蓝"),
    n_("浅蓝"),
    n_("淡紫"),
    n_("粉红"),
];

const DEFAULT_CUSTOM: u32 = 0xFFFF_8800;

/// Screen-space hit tolerance (pixels) for pending resize handles & source anchor.
const HANDLE_SCREEN: f64 = 10.0;

pub(super) struct State {
    session: Session,
    /// Grayscale glyph mask rasterizer (UI thread only).
    raster: Box<Text>,
    /// Snapshot of the base image while the annotation session is open.
    pic: Arc<Picture>,
    /// Most recent valid custom color.
    custom: u32,
    /// Expandable `⋮` output options row (shadow & border).
    more_open: bool,
    /// Expandable inline HSV + Hex visual color picker.
    picker_open: bool,
    /// Fractional wheel accumulator on the canvas.
    wheel_acc: f64,
    /// Screen position at primary button press (for click vs drag slop).
    press_screen: Option<(f64, f64)>,
}

pub(super) fn open(pic: &Arc<Picture>) -> Tool {
    let session = Session::new((pic.w as usize, pic.h as usize));
    let (h, s, v) = rgb_to_hsv(session.color());
    let mut form = Form::new(
        tr("标注"),
        vec![
            main_strip(&session, false),
            Field::Rule,
            param_strip(&session, false),
            more_strip(&session),
            Field::slider(tr("色相"), 0.0, 360.0, 1.0, h, Fmt::Hue),
            Field::slider(tr("饱和度"), 0.0, 100.0, 1.0, s, Fmt::Percent),
            Field::slider(tr("亮度"), 0.0, 100.0, 1.0, v, Fmt::Percent),
            Field::input(tr("颜色代码"), &super::hex_digits_of(session.color()), 7)
                .with_hint(tr("六位十六进制，如 ff8800")),
        ],
    );
    for row in [ROW_MORE, ROW_HUE, ROW_SAT, ROW_VAL, ROW_HEX] {
        form.set_field_hidden(row, true);
    }
    let mut state = State {
        session,
        raster: Box::new(Text::new_gray()),
        pic: pic.clone(),
        custom: DEFAULT_CUSTOM,
        more_open: false,
        picker_open: false,
        wheel_acc: 0.0,
        press_screen: None,
    };
    state.sync_form(&mut form);
    Tool::new(form, super::State::Annotate(Box::new(state)))
}

fn mod_prefix() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd+"
    } else {
        "Ctrl+"
    }
}

/// Row 1: 9 Snipaste tool groups | Undo / Redo | Pin / Save / Copy / More(`⋮`) / Close.
fn main_strip(session: &Session, more_open: bool) -> Field {
    let shape_icon = match session.shape_kind() {
        ShapeKind::Ellipse => Icon::Ellipse,
        ShapeKind::Rect if session.shape_corner_radius() > 0 => Icon::RoundedRect,
        ShapeKind::Rect => Icon::Rect,
    };
    let line_icon = if session.arrow_on() {
        Icon::Arrow
    } else {
        Icon::Polyline
    };
    let mosaic_icon = if session.mosaic_blur() {
        Icon::Blur
    } else {
        Icon::Mosaic
    };
    let tool_icons = vec![
        shape_icon,
        line_icon,
        Icon::Pen,
        Icon::Marker,
        mosaic_icon,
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
    let more_active = more_open || !session.output_frame().is_empty();
    Field::segments(
        "",
        vec![
            Seg::Icons {
                icons: tool_icons,
                names: tool_names,
                selected: session.tool().index(),
            },
            Seg::Sep,
            Seg::Actions {
                icons: vec![Icon::Undo, Icon::Redo],
                ids: vec!["undo", "redo"],
                names: vec![
                    format!("{} ({mp}Z)", tr("撤销")),
                    format!("{} ({mp}Y)", tr("重做")),
                ],
                enabled: vec![session.can_undo(), session.can_redo()],
            },
            Seg::Sep,
            Seg::Actions {
                icons: vec![Icon::Pin, Icon::Save, Icon::Copy],
                ids: vec!["pin", "save", "copy"],
                names: vec![
                    tr("贴到屏幕").to_string(),
                    format!("{} ({mp}S)", tr("保存")),
                    format!("{} ({mp}C)", tr("复制图像")),
                ],
                enabled: vec![true, true, true],
            },
            Seg::Toggles {
                icons: vec![Icon::More],
                ids: vec!["more"],
                names: vec![tr("更多选项：边框与投影").to_string()],
                active: vec![more_active],
                enabled: vec![true],
            },
            Seg::Actions {
                icons: vec![Icon::Close],
                ids: vec!["close"],
                names: vec![format!("{} (Esc)", tr("关闭"))],
                enabled: vec![true],
            },
        ],
    )
}

fn line_style_short(style: LineStyle) -> &'static str {
    match style {
        LineStyle::Solid => tr("实线"),
        LineStyle::Dashed => tr("虚线"),
        LineStyle::Dotted => tr("点线"),
        LineStyle::DashDot => tr("点划"),
        LineStyle::DashDotDot => tr("双点"),
    }
}

fn cap_symbol(cap: CapStyle, is_start: bool) -> &'static str {
    match (cap, is_start) {
        (CapStyle::None, _) => "—",
        (CapStyle::TBar, true) => "├",
        (CapStyle::TBar, false) => "┤",
        (CapStyle::Dot, _) => "●",
        (CapStyle::Diamond, _) => "◆",
        (CapStyle::OpenArrow, true) => "‹",
        (CapStyle::OpenArrow, false) => "›",
        (CapStyle::SharpArrow, true) => "◀",
        (CapStyle::SharpArrow, false) => "▶",
        (CapStyle::StealthArrow, true) => "◄",
        (CapStyle::StealthArrow, false) => "►",
        (CapStyle::HollowArrow, true) => "◁",
        (CapStyle::HollowArrow, false) => "▷",
    }
}

fn cap_name(cap: CapStyle) -> &'static str {
    match cap {
        CapStyle::None => tr("无端点"),
        CapStyle::TBar => tr("平端"),
        CapStyle::Dot => tr("圆点"),
        CapStyle::Diamond => tr("菱形"),
        CapStyle::OpenArrow => tr("线形箭头"),
        CapStyle::SharpArrow => tr("实心箭头"),
        CapStyle::StealthArrow => tr("燕尾箭头"),
        CapStyle::HollowArrow => tr("空心箭头"),
    }
}

fn connector_label(conn: MagConnector) -> &'static str {
    match conn {
        MagConnector::None => tr("无连线"),
        MagConnector::LineDot => tr("线+点"),
        MagConnector::LineBox => tr("线+框"),
    }
}

fn size_dots_seg(session: &Session) -> Seg {
    let values = session.width_slots().to_vec();
    let names = values
        .iter()
        .map(|&px| tr_fmt!("粗细 {px} px（滚轮调整）", px = px))
        .collect();
    Seg::SizeDots {
        values,
        max_val: MAX_WIDTH,
        selected: session.width_slot(),
        names,
    }
}

fn palette_seg(session: &Session, picker_open: bool) -> Seg {
    let cur = session.color();
    let hex = super::hex_digits_of(cur).to_ascii_uppercase();
    let current_name = tr_fmt!("当前颜色 #{hex}（点击调色 / C 换色）", hex = hex);
    let names: Vec<String> = COLOR_NAMES
        .iter()
        .zip(COLORS)
        .map(|(m, c)| {
            format!(
                "{} #{}",
                m.tr(),
                super::hex_digits_of(c).to_ascii_uppercase()
            )
        })
        .collect();
    Seg::Palette {
        current: cur,
        current_name,
        picker_open,
        colors: COLORS.to_vec(),
        names,
        selected: session.palette_index(),
    }
}

/// Row 2: Dynamic per-tool configuration sub-bar aligned with Snipaste 2.11.
fn param_strip(session: &Session, picker_open: bool) -> Field {
    let mp = mod_prefix();
    let mut segs: Vec<Seg> = Vec::new();
    match session.tool() {
        CoreTool::Shape => {
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let rect_on = session.shape_kind() == ShapeKind::Rect;
            let rad = session.shape_corner_radius();
            segs.push(Seg::Toggles {
                icons: vec![
                    if rad > 0 {
                        Icon::RoundedRect
                    } else {
                        Icon::Rect
                    },
                    Icon::Ellipse,
                    Icon::Fill,
                ],
                ids: vec!["shape_rect", "shape_ellipse", "shape_fill"],
                names: vec![
                    tr_fmt!("矩形 (Tab) · 圆角 {rad} px（滚轮调整）", rad = rad),
                    format!("{} (Tab)", tr("椭圆")),
                    format!("{} (F)", tr("实心填充")),
                ],
                active: vec![rect_on, !rect_on, session.shape_filled()],
                enabled: vec![true, true, true],
            });
            let mut pill_labels = Vec::new();
            let mut pill_ids = Vec::new();
            let mut pill_names = Vec::new();
            let mut pill_active = Vec::new();
            if rect_on {
                pill_labels.push(format!("R:{rad}"));
                pill_ids.push("corner_radius");
                pill_names.push(tr_fmt!("圆角半径 {rad} px (R / 滚轮)", rad = rad));
                pill_active.push(rad > 0);
            }
            let ls = session.shape_line_style();
            let ls_str = line_style_short(ls);
            pill_labels.push(ls_str.to_string());
            pill_ids.push("line_style");
            pill_names.push(tr_fmt!("线型：{name} (L / 滚轮)", name = ls_str));
            pill_active.push(ls != LineStyle::Solid);
            segs.push(Seg::Pills {
                labels: pill_labels,
                ids: pill_ids,
                names: pill_names,
                active: pill_active,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Line => {
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let arrow_on = session.arrow_on();
            segs.push(Seg::Toggles {
                icons: vec![Icon::Line, Icon::Arrow],
                ids: vec!["line_plain", "arrow_on"],
                names: vec![
                    format!("{} (Tab)", tr("无箭头折线")),
                    format!("{} (Tab)", tr("带箭头折线")),
                ],
                active: vec![!arrow_on, arrow_on],
                enabled: vec![true, true],
            });
            let sc = session.start_cap();
            let ec = session.end_cap();
            let ls = session.line_style();
            let ls_str = line_style_short(ls);
            segs.push(Seg::Pills {
                labels: vec![
                    cap_symbol(sc, true).to_string(),
                    cap_symbol(ec, false).to_string(),
                    ls_str.to_string(),
                ],
                ids: vec!["start_cap", "end_cap", "line_style"],
                names: vec![
                    tr_fmt!("起点样式：{name} (, / 滚轮)", name = cap_name(sc)),
                    tr_fmt!("终点样式：{name} (. / 滚轮)", name = cap_name(ec)),
                    tr_fmt!("线型：{name} (L / 滚轮)", name = ls_str),
                ],
                active: vec![
                    arrow_on && sc != CapStyle::None,
                    arrow_on && ec != CapStyle::None,
                    ls != LineStyle::Solid,
                ],
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Pen => {
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let ls = session.pen_line_style();
            let ls_str = line_style_short(ls);
            segs.push(Seg::Pills {
                labels: vec![ls_str.to_string()],
                ids: vec!["line_style"],
                names: vec![tr_fmt!("线型：{name} (L / 滚轮)", name = ls_str)],
                active: vec![ls != LineStyle::Solid],
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Marker => {
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let sq = session.marker_square_tip();
            segs.push(Seg::Toggles {
                icons: vec![Icon::RoundTip, Icon::SquareTip],
                ids: vec!["tip_round", "tip_square"],
                names: vec![
                    format!("{} (Tab)", tr("圆形笔尖")),
                    format!("{} (Tab)", tr("方形笔尖")),
                ],
                active: vec![!sq, sq],
                enabled: vec![true, true],
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Mosaic => {
            // Palette intentionally hidden on Mosaic/Blur (matching Snipaste).
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let area = session.mosaic_area();
            segs.push(Seg::Toggles {
                icons: vec![Icon::BrushFree, Icon::Rect, Icon::Ellipse],
                ids: vec!["mosaic_free", "mosaic_rect", "mosaic_ellipse"],
                names: vec![
                    format!("{} (Tab)", tr("涂抹画笔")),
                    format!("{} (Tab)", tr("矩形区域")),
                    format!("{} (Tab)", tr("椭圆区域")),
                ],
                active: vec![
                    area == BrushArea::Freehand,
                    area == BrushArea::Rect,
                    area == BrushArea::Ellipse,
                ],
                enabled: vec![true, true, true],
            });
            segs.push(Seg::Sep);
            let blur = session.mosaic_blur();
            let lvl = session.mosaic_strength();
            segs.push(Seg::Toggles {
                icons: vec![Icon::Mosaic, Icon::Blur],
                ids: vec!["mode_mosaic", "mode_blur"],
                names: vec![
                    tr_fmt!("马赛克 (M) · 强度 {lvl}/20（滚轮调整）", lvl = lvl),
                    tr_fmt!("高斯模糊 (M) · 强度 {lvl}/20（滚轮调整）", lvl = lvl),
                ],
                active: vec![!blur, blur],
                enabled: vec![true, true],
            });
            segs.push(Seg::Pills {
                labels: vec![tr_fmt!("强度 {lvl}", lvl = lvl)],
                ids: vec!["mosaic_strength"],
                names: vec![tr_fmt!("强度 {lvl}/20（滚轮调整）", lvl = lvl)],
                active: vec![false],
            });
        }
        CoreTool::Text => {
            let sz = session.font_size();
            segs.push(Seg::Pills {
                labels: vec![format!("{sz}pt")],
                ids: vec!["font_size"],
                names: vec![tr_fmt!("字号 {sz} px ([ ] / 滚轮)", sz = sz)],
                active: vec![false],
            });
            segs.push(Seg::Sep);
            segs.push(Seg::Toggles {
                icons: vec![Icon::Bold, Icon::Italic, Icon::TextOutline, Icon::TextBox],
                ids: vec!["text_bold", "text_italic", "text_outline", "text_bg"],
                names: vec![
                    format!("{} ({mp}B)", tr("粗体")),
                    format!("{} ({mp}I)", tr("斜体")),
                    format!("{} ({mp}O)", tr("文字描边")),
                    format!("{} ({mp}H)", tr("背景色块")),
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
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Counter => {
            let num = session.counter_next();
            let dia = (session.counter_radius() * 2.0).round() as u32;
            segs.push(Seg::Pills {
                labels: vec![format!("#{num}"), format!("{dia}px")],
                ids: vec!["counter_num", "counter_size"],
                names: vec![
                    tr_fmt!("下一个序号 #{num} ([ ] / 滚轮)", num = num),
                    tr_fmt!("标记大小 {dia} px (Shift+[ ] / 滚轮)", dia = dia),
                ],
                active: vec![false, false],
            });
            segs.push(Seg::Sep);
            let st = session.counter_style();
            segs.push(Seg::Toggles {
                icons: vec![Icon::Fill, Icon::Counter, Icon::Ellipse],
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
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Magnifier => {
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let ell = session.mag_ellipse();
            let rad = session.mag_corner_radius();
            segs.push(Seg::Toggles {
                icons: vec![
                    if rad > 0 {
                        Icon::RoundedRect
                    } else {
                        Icon::Rect
                    },
                    Icon::Ellipse,
                    Icon::Border,
                ],
                ids: vec!["mag_rect", "mag_ellipse", "mag_border"],
                names: vec![
                    tr_fmt!("矩形放大镜 (Tab) · 圆角 {rad} px（滚轮调整）", rad = rad),
                    format!("{} (Tab)", tr("圆形放大镜")),
                    format!("{} (F)", tr("放大镜边框")),
                ],
                active: vec![!ell, ell, session.mag_border()],
                enabled: vec![true, true, true],
            });
            let zoom = session.mag_zoom();
            let conn = session.mag_connector();
            let conn_str = connector_label(conn);
            let mut pill_labels = Vec::new();
            let mut pill_ids = Vec::new();
            let mut pill_names = Vec::new();
            let mut pill_active = Vec::new();
            if !ell {
                pill_labels.push(format!("R:{rad}"));
                pill_ids.push("corner_radius");
                pill_names.push(tr_fmt!("圆角半径 {rad} px (R / 滚轮)", rad = rad));
                pill_active.push(rad > 0);
            }
            let zoom_txt = if ((zoom * 2.0).round() - zoom * 2.0).abs() < 1e-6 {
                format!("{zoom:.1}")
            } else {
                format!("{zoom:.2}")
            };
            pill_labels.push(format!("{zoom_txt}×"));
            pill_ids.push("mag_zoom");
            pill_names.push(tr_fmt!("放大倍率 {zoom}× ([ ] / 滚轮)", zoom = zoom_txt));
            pill_active.push(false);
            pill_labels.push(conn_str.to_string());
            pill_ids.push("mag_conn");
            pill_names.push(tr_fmt!("指示连线：{name} (L / 滚轮)", name = conn_str));
            pill_active.push(conn != MagConnector::None);
            segs.push(Seg::Pills {
                labels: pill_labels,
                ids: pill_ids,
                names: pill_names,
                active: pill_active,
            });
            segs.push(Seg::Sep);
            segs.push(palette_seg(session, picker_open));
        }
        CoreTool::Eraser => {
            // Palette intentionally hidden on Eraser (matching Snipaste).
            segs.push(size_dots_seg(session));
            segs.push(Seg::Sep);
            let area = session.eraser_area();
            segs.push(Seg::Toggles {
                icons: vec![Icon::BrushFree, Icon::Rect, Icon::Ellipse],
                ids: vec!["erase_free", "erase_rect", "erase_ellipse"],
                names: vec![
                    format!("{} (Tab)", tr("画笔擦除")),
                    format!("{} (Tab)", tr("矩形擦除")),
                    format!("{} (Tab)", tr("椭圆擦除")),
                ],
                active: vec![
                    area == BrushArea::Freehand,
                    area == BrushArea::Rect,
                    area == BrushArea::Ellipse,
                ],
                enabled: vec![true, true, true],
            });
        }
    }
    Field::segments("", segs)
}

/// Optional Row 3 (`⋮`): Output shadow and outer border configuration.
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
        // Auto-close color picker when switching to Mosaic/Blur or Eraser.
        if !self.session.tool().uses_color() {
            self.picker_open = false;
        }
        form.set_field(ROW_MAIN, main_strip(&self.session, self.more_open));
        form.set_field(ROW_PARAM, param_strip(&self.session, self.picker_open));
        form.set_field(ROW_MORE, more_strip(&self.session));
        form.set_field_hidden(ROW_MORE, !self.more_open);
        for row in [ROW_HUE, ROW_SAT, ROW_VAL, ROW_HEX] {
            form.set_field_hidden(row, !self.picker_open);
        }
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
        self.pic.frames[0].pyr.base()
    }

    fn refresh_mag(&mut self) {
        let base = self.pic.frames[0].pyr.base();
        self.session.refresh_magnifier(base);
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::Changed(ROW_MAIN) => {
                if let Some(sel) = form.segments(ROW_MAIN).and_then(|s| match s.segs.first() {
                    Some(Seg::Icons { selected, .. }) => Some(*selected),
                    _ => None,
                }) {
                    if let Some(tool) = CoreTool::from_index(sel) {
                        self.session.set_tool(tool);
                    }
                }
                self.sync_form(form);
            }
            Event::Changed(ROW_PARAM) => {
                if let Some(s) = form.segments(ROW_PARAM) {
                    let dot_sel = s.segs.iter().find_map(|seg| match seg {
                        Seg::SizeDots { selected, .. } => Some(*selected),
                        _ => None,
                    });
                    let pal_sel = s.segs.iter().find_map(|seg| match seg {
                        Seg::Palette { selected, .. } => *selected,
                        _ => None,
                    });
                    if let Some(slot) = dot_sel {
                        if slot != self.session.width_slot() {
                            self.session.select_width_slot(slot);
                        }
                    }
                    if let Some(idx) = pal_sel {
                        if self.session.palette_index() != Some(idx) {
                            self.session.pick_color(idx);
                            self.sync_picker_controls(form, true);
                        }
                    }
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
                form.set_field(ROW_PARAM, param_strip(&self.session, self.picker_open));
            }
            Event::Changed(ROW_HEX) => {
                if let Some(parsed) = super::parse_hex_color(form.input(ROW_HEX)) {
                    self.custom = parsed;
                    self.session.set_custom_color(parsed);
                    self.sync_picker_controls(form, false);
                    form.set_field(ROW_PARAM, param_strip(&self.session, self.picker_open));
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
            Event::Cancel => return Outcome::Close,
            _ => {}
        }
        Outcome::Stay
    }

    fn handle_button(&mut self, form: &mut Form, id: &'static str) -> Option<Outcome> {
        match id {
            "undo" => {
                self.session.undo();
                self.reraster_text();
            }
            "redo" => {
                self.session.redo();
            }
            "pin" => {
                let bmp = self.session.render_composite(self.base_bitmap());
                return Some(Outcome::PinBitmap(Box::new(bmp)));
            }
            "save" => return Some(Outcome::SaveAnnotated),
            "copy" => {
                let bmp = self.session.render_composite(self.base_bitmap());
                return Some(Outcome::CopyBitmap(Box::new(bmp)));
            }
            "more" => {
                self.more_open = !self.more_open;
            }
            "close" => return Some(Outcome::Close),
            "color_picker" => {
                self.picker_open = !self.picker_open;
                if self.picker_open {
                    self.sync_picker_controls(form, true);
                }
            }
            // Shape controls
            "shape_rect" => self.session.set_shape_kind(ShapeKind::Rect),
            "shape_ellipse" => self.session.set_shape_kind(ShapeKind::Ellipse),
            "shape_fill" => {
                self.session.toggle_fill_or_border();
            }
            "corner_radius" => {
                self.session.cycle_corner_radius(false);
                self.refresh_mag();
            }
            "line_style" => {
                self.session.step_line_or_connector(1);
            }
            // Line / Arrow controls
            "line_plain" => self.session.set_arrow_on(false),
            "arrow_on" => self.session.set_arrow_on(true),
            "start_cap" => self.session.step_start_cap(1),
            "end_cap" => self.session.step_end_cap(1),
            // Marker controls
            "tip_round" => self.session.set_marker_square_tip(false),
            "tip_square" => self.session.set_marker_square_tip(true),
            // Mosaic / Blur controls
            "mosaic_free" => self.session.set_mosaic_area(BrushArea::Freehand),
            "mosaic_rect" => self.session.set_mosaic_area(BrushArea::Rect),
            "mosaic_ellipse" => self.session.set_mosaic_area(BrushArea::Ellipse),
            "mode_mosaic" => self.session.set_mosaic_blur(false),
            "mode_blur" => self.session.set_mosaic_blur(true),
            "mosaic_strength" => {
                let next = if self.session.mosaic_strength() >= 20 {
                    -19
                } else {
                    1
                };
                self.session.step_mosaic_strength(next);
            }
            // Text controls
            "font_size" => self.session.step_font_size(1, &mut *self.raster),
            "text_bold" => self.session.toggle_text_bold(),
            "text_italic" => self.session.toggle_text_italic(),
            "text_outline" => self.session.toggle_text_outline(),
            "text_bg" => self.session.toggle_text_bg_box(),
            // Counter controls
            "counter_num" => self.session.step_counter_next(1, &mut *self.raster),
            "counter_size" => self.session.step_counter_radius(1, &mut *self.raster),
            "counter_filled" => self.session.set_counter_style(CounterStyle::Filled),
            "counter_ring" => self.session.set_counter_style(CounterStyle::DoubleRing),
            "counter_outline" => self.session.set_counter_style(CounterStyle::Outline),
            // Magnifier controls
            "mag_rect" => {
                self.session.set_mag_ellipse(false);
                self.refresh_mag();
            }
            "mag_ellipse" => {
                self.session.set_mag_ellipse(true);
                self.refresh_mag();
            }
            "mag_border" => {
                self.session.set_mag_border(!self.session.mag_border());
            }
            "mag_zoom" => {
                let delta = if self.session.mag_zoom() >= 5.0 {
                    -14
                } else {
                    1
                };
                self.session.step_mag_zoom(delta);
                self.refresh_mag();
            }
            "mag_conn" => self.session.step_mag_connector(1),
            // Eraser controls
            "erase_free" => self.session.set_eraser_area(BrushArea::Freehand),
            "erase_rect" => self.session.set_eraser_area(BrushArea::Rect),
            "erase_ellipse" => self.session.set_eraser_area(BrushArea::Ellipse),
            // Output options (`⋮`)
            "out_shadow" => self.session.toggle_output_shadow(),
            "out_shadow_px" => self.session.step_output_shadow_px(1),
            "out_border" => self.session.toggle_output_border(),
            "out_border_px" => self.session.step_output_border_px(1),
            _ => {}
        }
        None
    }

    fn handle_wheel(&mut self, form: &mut Form, field: usize, sub: usize, delta: i32) {
        let Some(s) = form.segments(field) else {
            return;
        };
        // Check direct action/toggle/pill id first.
        if let Some(id) = s.action_id(sub) {
            match id {
                "shape_rect" | "mag_rect" | "corner_radius" => {
                    self.session.step_corner_radius(delta);
                    self.refresh_mag();
                }
                "line_style" => {
                    self.session.step_line_or_connector(delta);
                }
                "start_cap" => self.session.step_start_cap(delta),
                "end_cap" => self.session.step_end_cap(delta),
                "mode_mosaic" | "mode_blur" | "mosaic_strength" => {
                    self.session.step_mosaic_strength(delta);
                }
                "font_size" => self.session.step_font_size(delta, &mut *self.raster),
                "counter_num" => self.session.step_counter_next(delta, &mut *self.raster),
                "counter_size" => self.session.step_counter_radius(delta, &mut *self.raster),
                "mag_zoom" => {
                    self.session.step_mag_zoom(delta);
                    self.refresh_mag();
                }
                "mag_conn" => self.session.step_mag_connector(delta),
                "out_shadow" | "out_shadow_px" => self.session.step_output_shadow_px(delta),
                "out_border" | "out_border_px" => self.session.step_output_border_px(delta),
                "color_picker" => {
                    self.step_palette_color(delta);
                    self.sync_picker_controls(form, true);
                }
                _ => {}
            }
            return;
        }
        // Otherwise check SizeDots (wheel tunes that specific slot's px width!) or Palette.
        if let Some((si, ci)) = s.locate(sub) {
            match s.segs.get(si) {
                Some(Seg::SizeDots { .. }) => {
                    self.session.tune_width_slot(ci, delta);
                }
                Some(Seg::Palette { .. }) => {
                    self.step_palette_color(delta);
                    self.sync_picker_controls(form, true);
                }
                _ => {}
            }
        }
    }

    fn step_palette_color(&mut self, delta: i32) {
        let len = COLORS.len() as i32;
        let cur = self.session.palette_index().unwrap_or(0) as i32;
        let next = (cur - delta).rem_euclid(len) as usize;
        self.session.pick_color(next);
    }

    fn reraster_text(&mut self) {
        self.session.retext(&mut *self.raster);
    }

    // ───────────── Canvas Pointer ─────────────

    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &mut Form) {
        let at = view.to_image(p);
        let tol = HANDLE_SCREEN / view.zoom.max(0.01);
        self.press_screen = Some(p);
        self.session.press(at, tol, &mut *self.raster);
        self.sync_form(form);
    }

    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View, constrained: bool) -> bool {
        if !self.session.interacting() {
            return false;
        }
        let at = view.to_image(p);
        let moved = self
            .press_screen
            .map(|from| (p.0 - from.0).hypot(p.1 - from.1))
            .unwrap_or(f64::MAX);
        self.session.drag_to_with(at, moved, constrained);
        true
    }

    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        self.press_screen = None;
        if !self.session.interacting() {
            return false;
        }
        self.session.release(self.pic.frames[0].pyr.base());
        self.sync_form(form);
        true
    }

    pub(super) fn right_click(&mut self, form: &mut Form) {
        let base = self.pic.frames[0].pyr.base();
        self.session.refresh_magnifier(base);
        self.session.right_click();
        self.sync_form(form);
    }

    pub(super) fn wheel(&mut self, steps: f64, form: &mut Form) -> bool {
        self.wheel_acc += steps;
        let rung = self.wheel_acc.trunc() as i32;
        if rung == 0 {
            return true;
        }
        self.wheel_acc -= rung as f64;
        self.session.param_step_text(rung, &mut *self.raster);
        self.refresh_mag();
        self.sync_form(form);
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.session.interacting()
    }

    pub(super) fn cursor(&self, p: (f64, f64), view: &View) -> CursorIcon {
        let at = view.to_image(p);
        let tol = HANDLE_SCREEN / view.zoom.max(0.01);
        match self.session.cursor_hit(at, tol) {
            CursorHint::Crosshair => CursorIcon::Crosshair,
            CursorHint::Text => CursorIcon::Text,
            CursorHint::Move => CursorIcon::Move,
            CursorHint::ResizeNwSe => CursorIcon::NwseResize,
            CursorHint::ResizeNeSw => CursorIcon::NeswResize,
            CursorHint::ResizeNs => CursorIcon::NsResize,
            CursorHint::ResizeEw => CursorIcon::EwResize,
        }
    }

    /// Context-sensitive shortcut badges for the bottom-left mode hint card (#84 / #82).
    pub(super) fn mode_hints(&self) -> Vec<HintItem> {
        let mp = mod_prefix();
        if self.session.text_editing() {
            return vec![
                HintItem::new("Enter", tr("换行")),
                HintItem::new("Esc", tr("完成输入")),
                HintItem::new(format!("{mp}B/I/O/H"), tr("样式")),
                HintItem::new(tr("[ ] / 滚轮"), tr("字号")),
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
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("粗细")));
            }
            CoreTool::Marker => {
                items.push(HintItem::new("Tab", tr("圆头/方头")));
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
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("序号")));
            }
            CoreTool::Magnifier => {
                items.push(HintItem::new("Tab / F / L", tr("形状/边框/连线")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("倍率")));
            }
            CoreTool::Eraser => {
                items.push(HintItem::new("Tab", tr("画笔/矩形/椭圆")));
                items.push(HintItem::new(tr("[ ] / 滚轮"), tr("粗细")));
            }
        }
        if self.session.tool().uses_color() {
            items.push(HintItem::new("C", tr("换色")));
        }
        items.push(HintItem::new(format!("{mp}Z/Y"), tr("撤销/重做")));
        items.push(HintItem::new("Esc", tr("退出")));
        items
    }

    pub(super) fn ring_visible(&self) -> bool {
        self.session.shows_brush_ring() || self.session.polyline_so_far().is_some()
    }

    // ───────────── Canvas Keyboard & IME ─────────────

    /// Handle annotation shortcuts (Scheme 2). Returns `Some(Event::None)` when handled
    /// inline, `Some(Event::Button("copy" | "save"))` to dispatch toolbar actions, or
    /// `None` to let the form handle the key.
    pub(super) fn canvas_event(
        &mut self,
        key: form::Key,
        mods: form::Mods,
        form: &mut Form,
    ) -> Option<Event> {
        use crate::annotate::TextKey;
        use form::Key as K;
        // Text input active: typing & formatting chords belong to the canvas text box.
        if self.session.text_editing() {
            if mods.ctrl && !mods.alt {
                match key {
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
                        self.session.undo();
                        self.reraster_text();
                        self.sync_form(form);
                        return Some(Event::None);
                    }
                    K::Char('y') | K::Char('Y') => {
                        self.session.redo();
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
                self.session.text_key(tk, &mut *self.raster);
                return Some(Event::None);
            }
            if let K::Char(c) = key {
                if !mods.is_chord() && !c.is_control() {
                    self.session.text_insert(&c.to_string(), &mut *self.raster);
                    return Some(Event::None);
                }
            }
            if key == K::Escape {
                self.session.escape();
                self.sync_form(form);
                return Some(Event::None);
            }
            return (!matches!(key, K::Tab)).then_some(Event::None);
        }

        if mods.alt {
            return None;
        }
        if mods.ctrl {
            match key {
                K::Char('z') | K::Char('Z') if mods.shift => {
                    self.session.redo();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('z') | K::Char('Z') => {
                    self.session.undo();
                    self.reraster_text();
                    self.sync_form(form);
                    return Some(Event::None);
                }
                K::Char('y') | K::Char('Y') => {
                    self.session.redo();
                    self.sync_form(form);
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
        match key {
            K::Char(c) if ('1'..='9').contains(&c) => {
                let digit = c.to_digit(10).unwrap_or(1);
                if let Some(tool) = CoreTool::from_digit(digit) {
                    self.session.set_tool(tool);
                    self.sync_form(form);
                }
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
            K::Tab => {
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

    pub(super) fn take_flattened(&mut self) -> Option<EditOp> {
        let base = self.pic.frames[0].pyr.base();
        self.session.refresh_magnifier(base);
        self.session.flatten().map(EditOp::AnnotateSheet)
    }

    pub(super) fn paint(&self, c: &mut Canvas, view: &View, _form: &Form, cursor: (i32, i32)) {
        let place = pikna_raster::Placement {
            ox: view.ox,
            oy: view.oy,
            zoom: view.zoom,
        };
        let quality = pikna_raster::Quality::Good;
        let base = self.pic.frames[0].pyr.base();
        // Committed mosaic/blur/magnifier patches.
        for (x, y, patch) in self.session.patches() {
            pikna_raster::draw_overlay(
                c.buf,
                c.w,
                c.h,
                patch,
                (x as i32, y as i32),
                place,
                quality,
            );
        }
        // Live pending magnifier zoomed lens patch.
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
        // Committed ink layer.
        pikna_raster::draw_overlay(
            c.buf,
            c.w,
            c.h,
            self.session.ink_layer(),
            (0, 0),
            place,
            quality,
        );
        // Pending shape / text / counter / magnifier decorations scratch preview.
        if let Some((ox, oy, scratch)) = self.session.pending_scratch() {
            pikna_raster::draw_overlay(c.buf, c.w, c.h, &scratch, (ox, oy), place, quality);
        }
        // Open polyline committed segments + live rubber-band to current pointer.
        if let Some(points) = self.session.polyline_so_far() {
            let xy = |p: (f64, f64)| {
                (
                    (view.ox + p.0 * view.zoom).round() as i32,
                    (view.oy + p.1 * view.zoom).round() as i32,
                )
            };
            let thick = (self.session.width() as f64 * view.zoom).max(1.0).round() as usize;
            for pair in points.windows(2) {
                c.line(xy(pair[0]), xy(pair[1]), thick, self.session.color());
            }
            if let Some(&last) = points.last() {
                c.line(xy(last), cursor, thick.min(3), self.session.color());
            }
        }
        // Area rubber-band preview (mosaic, blur, or area eraser).
        if let Some((kind, anchor, now)) = self.session.area_rubber_band() {
            let (x0, y0) = (anchor.0.min(now.0), anchor.1.min(now.1));
            let (x1, y1) = (anchor.0.max(now.0), anchor.1.max(now.1));
            let sx = (view.ox + x0 * view.zoom).round() as i32;
            let sy = (view.oy + y0 * view.zoom).round() as i32;
            let sw = ((x1 - x0) * view.zoom).round().max(1.0) as i32;
            let sh = ((y1 - y0) * view.zoom).round().max(1.0) as i32;
            if matches!(kind, AreaWireKind::MosaicRect | AreaWireKind::MosaicEllipse) {
                let block = (self.session.mosaic_block() as f64 * view.zoom)
                    .max(2.0)
                    .round() as usize;
                c.pixelate_rect(sx, sy, sw.max(1) as usize, sh.max(1) as usize, block);
            }
            let edge = match kind {
                AreaWireKind::EraseRect | AreaWireKind::EraseEllipse => 0xFFE5_3935,
                AreaWireKind::BlurRect | AreaWireKind::BlurEllipse => 0xFF60_A5FA,
                _ => 0xFF90_9090,
            };
            stroke_rect(c, sx, sy, sw, sh, edge);
        }
        // Pending handles (white squares with black edge; magnifier source handle in vivid accent).
        let mag_src = self.session.magnifier_source_handle();
        let handles = self.session.pending_handles();
        for (idx, handle) in handles.iter().enumerate() {
            let hx = (view.ox + handle.0 * view.zoom).round() as i32;
            let hy = (view.oy + handle.1 * view.zoom).round() as i32;
            let is_source = mag_src.is_some() && idx == 8;
            let s: i32 = if is_source { 9 } else { 7 };
            let fill_col = if is_source { 0xFFFF_6D00 } else { 0xFFFF_FFFF };
            c.fill_rect(hx - s / 2, hy - s / 2, s as usize, s as usize, fill_col);
            stroke_rect(c, hx - s / 2, hy - s / 2, s, s, 0xFF00_0000);
        }
        // Text caret: 1px white + 1px black shadow for contrast over any photo.
        if let Some((x, y)) = self.session.text_caret_hint() {
            if self.session.text_editing() {
                let sx = (view.ox + x * view.zoom).round() as i32;
                let sy = (view.oy + y * view.zoom).round() as i32;
                let h = (f64::from(self.session.font_size()) * view.zoom * 1.25)
                    .round()
                    .max(6.0) as usize;
                c.fill_rect(sx, sy, 1, h, 0xFFFF_FFFF);
                c.fill_rect(sx + 1, sy, 1, h, 0xFF00_0000);
            }
        }
        // Live brush ring for freehand tools.
        if self.session.shows_brush_ring() {
            let radius = self.session.width() as f64 / 2.0 * view.zoom;
            let color = if !self.session.tool().uses_color() {
                0xFFFF_FFFF
            } else {
                self.session.color()
            };
            crate::ui::canvas::ring(c, cursor.0, cursor.1, radius, color);
        }
    }
}

fn stroke_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32) {
    c.fill_rect(x, y, w.max(1) as usize, 1, color);
    c.fill_rect(x, y + h - 1, w.max(1) as usize, 1, color);
    c.fill_rect(x, y, 1, h.max(1) as usize, color);
    c.fill_rect(x + w - 1, y, 1, h.max(1) as usize, color);
}

fn rgb_to_hsv(argb: u32) -> (f64, f64, f64) {
    let r = f64::from((argb >> 16) & 255) / 255.0;
    let g = f64::from((argb >> 8) & 255) / 255.0;
    let b = f64::from(argb & 255) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { (d / max) * 100.0 };
    (h.round(), s.round(), (max * 100.0).round())
}

fn hsv_to_rgb(h: f64, s_pct: f64, v_pct: f64) -> u32 {
    let s = (s_pct / 100.0).clamp(0.0, 1.0);
    let v = (v_pct / 100.0).clamp(0.0, 1.0);
    let c = v * s;
    let hh = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hh % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hh.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

impl Tool {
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

    pub(super) fn annotate_wheel(&mut self, steps: f64) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.wheel(steps, &mut self.form);
        true
    }

    pub(super) fn annotate_right_click(&mut self) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.right_click(&mut self.form);
        true
    }

    pub(super) fn annotate_wants_ime(&self) -> bool {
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
        match &mut self.state {
            super::State::Annotate(s) => s.take_flattened(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
