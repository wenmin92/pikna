//! 标注工具：共享会话核心（[`crate::annotate::Session`]）在看图窗口与编辑视图的接线。
//!
//! 会话期间图本身不动：墨水盖在透明覆盖层上、马赛克是一块块补丁，画面上合成预览；
//! 关闭工具时整个会话铺平成一步编辑进历史（[`EditOp::AnnotateSheet`]），撤销一步退回标注前。
//! 面板是图标工具条：工具格与色板格是分段单选的图标/色板渲染，粗细、字号、块度是数字框，
//! 撤销/重做/关闭是按钮；画布上的快捷键（数字选工具、C 换色、`[` `]` 走梯子、Tab 直线箭头互切、
//! Ctrl+Z/Y 撤销重做）与贴图同一套语言。

use std::sync::Arc;

use winit::window::CursorIcon;

use super::{Outcome, Tool};
use crate::annotate::{Session, Tool as CoreTool, BLOCKS, COLORS, SIZES, WIDTHS};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, Msg};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form::{self, Event, Field, Form, Seg};
use crate::ui::hints::HintItem;
use crate::ui::icons::Icon;
use crate::ui::text::Text;
use crate::view::View;

// 表单里各字段的位置：两行紧凑横条加一行平常藏着的自定义色输入。
const ROW_MAIN: usize = 0;
const ROW_PARAM: usize = 1;
const HEXC: usize = 2;

/// 工具条上的十个工具，顺序与 [`CoreTool::index`] 一致。
const TOOL_NAMES: [Msg; 10] = [
    n_("画笔"),
    n_("记号笔"),
    n_("直线"),
    n_("箭头"),
    n_("折线"),
    n_("矩形"),
    n_("椭圆"),
    n_("马赛克"),
    n_("文字"),
    n_("橡皮擦"),
];

const TOOL_ICONS: [Icon; 10] = [
    Icon::Pen,
    Icon::Marker,
    Icon::Line,
    Icon::Arrow,
    Icon::Polyline,
    Icon::Rect,
    Icon::Ellipse,
    Icon::Mosaic,
    Icon::TextT,
    Icon::Eraser,
];

/// 色板的六格预设色（名字供无障碍与轮换提示）；数值与会话核心的调色板一致。
const COLOR_NAMES: [Msg; 6] = [n_("红"), n_("黄"), n_("蓝"), n_("绿"), n_("白"), n_("黑")];

/// 色板里自定义那一格的位置：紧跟六格预设。
const CUSTOM: usize = COLOR_NAMES.len();

/// 自定义色的初值（与水印面板同一个）。
const DEFAULT_CUSTOM: u32 = 0xFFFF_8800;

/// 手柄在屏幕上的命中边长（像素）：换算进图像坐标喂给会话。
const HANDLE_SCREEN: f64 = 10.0;

pub(super) struct State {
    session: Session,
    /// 文字蒙版的栅格化器（只用 UI 线程，不进后台编辑线程）。
    raster: Box<Text>,
    /// 会话要马赛克取样与铺平的那张图（开着面板期间编辑链动不了它）。
    pic: Arc<Picture>,
    /// 最近一次合法的自定义颜色：输到一半的十六进制不该冲掉它。
    custom: u32,
    /// 滚轮走梯子的累积：滚轮事件碎，攒够一格才动一档。
    wheel_acc: f64,
    /// 按下那一刻的屏幕位置：拖了多远（屏幕像素）喂给会话的点击容差。
    press_screen: Option<(f64, f64)>,
}

pub(super) fn open(pic: &Arc<Picture>) -> Tool {
    let form = Form::new(
        tr("标注"),
        vec![
            main_strip(CoreTool::Pen, false, false),
            param_strip(CoreTool::Pen, 0, 0, DEFAULT_CUSTOM),
            Field::input(tr("自定义颜色"), &super::hex_digits_of(DEFAULT_CUSTOM), 7)
                .with_hint(tr("六位十六进制，如 ff8800")),
        ],
    );
    let mut form = form;
    form.set_field_hidden(HEXC, true);
    let mut state = State {
        session: Session::new((pic.w as usize, pic.h as usize)),
        raster: Box::new(Text::new_gray()),
        pic: pic.clone(),
        custom: DEFAULT_CUSTOM,
        wheel_acc: 0.0,
        press_screen: None,
    };
    state.sync_form(&mut form);
    Tool::new(form, super::State::Annotate(Box::new(state)))
}

/// Digit shortcut shown next to each tool name in hover tooltips.
const TOOL_KEYS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];

/// 主排：十个工具图标、分隔、撤销重做、分隔、关闭。
fn main_strip(tool: CoreTool, can_undo: bool, can_redo: bool) -> Field {
    let tool_names: Vec<String> = TOOL_NAMES
        .iter()
        .zip(TOOL_KEYS)
        .map(|(m, k)| format!("{} ({k})", m.tr()))
        .collect();
    let mod_prefix = if cfg!(target_os = "macos") {
        "Cmd+"
    } else {
        "Ctrl+"
    };
    Field::segments(
        "",
        vec![
            Seg::Icons {
                icons: TOOL_ICONS.to_vec(),
                names: tool_names,
                selected: tool.index(),
            },
            Seg::Sep,
            Seg::Actions {
                icons: vec![Icon::Undo, Icon::Redo],
                ids: vec!["undo", "redo"],
                names: vec![
                    format!("{} ({mod_prefix}Z)", tr("撤销")),
                    format!("{} ({mod_prefix}Y)", tr("重做")),
                ],
                enabled: vec![can_undo, can_redo],
            },
            Seg::Sep,
            Seg::Actions {
                icons: vec![Icon::Close],
                ids: vec!["close"],
                names: vec![format!("{} (Esc)", tr("关闭"))],
                enabled: vec![true],
            },
        ],
    )
}

/// 参数排：当前工具的档位点梯（粗细/字号/块度共用一种视觉：圆点越大档越高）、
/// 分隔、六格预设色加一格自定义色。
fn param_strip(tool: CoreTool, rung: usize, color: usize, custom: u32) -> Field {
    let (count, name) = if tool == CoreTool::Text {
        (SIZES.len(), tr("字号").to_string())
    } else if tool == CoreTool::Mosaic {
        (BLOCKS.len(), tr("马赛克块").to_string())
    } else {
        (WIDTHS.len(), tr("粗细").to_string())
    };
    let mut color_names: Vec<String> = COLOR_NAMES.iter().map(|m| m.tr().to_string()).collect();
    color_names.push(tr("自定义").to_string());
    let mut swatches: Vec<u32> = COLORS.to_vec();
    swatches.push(custom);
    Field::segments(
        "",
        vec![
            Seg::Dots {
                count,
                selected: rung,
                name,
            },
            Seg::Sep,
            Seg::Chips {
                colors: swatches,
                names: color_names,
                selected: color,
            },
        ],
    )
}

/// 当前工具用的参数梯子的档数与所在档。
fn ladder(tool: CoreTool, session: &Session) -> usize {
    if tool == CoreTool::Text {
        session.size_rungs().0
    } else if tool == CoreTool::Mosaic {
        session.block_rungs().0
    } else {
        session.width_rungs().0
    }
}

impl State {
    // ───────────── 表单与会话的同步 ─────────────

    /// 会话的状态写回面板：工具高亮、色板高亮、三个数字框、撤销重做按钮的灰亮。
    /// 画布上的快捷键改了会话之后走这里，面板始终映着会话的真相。
    fn sync_form(&mut self, form: &mut Form) {
        let tool = self.session.tool();
        let rung = ladder(tool, &self.session);
        let color = self.session.palette_index().unwrap_or(CUSTOM);
        form.set_field(
            ROW_MAIN,
            main_strip(tool, self.session.can_undo(), self.session.can_redo()),
        );
        form.set_field(ROW_PARAM, param_strip(tool, rung, color, self.custom));
        form.set_field_hidden(HEXC, self.session.palette_index().is_some());
    }

    /// 面板事件翻译进会话。翻译完不反向同步：表单自己已经带着新值。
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
                    let (dots, chip) = (
                        s.segs.iter().find_map(|seg| match seg {
                            Seg::Dots { selected, .. } => Some(*selected),
                            _ => None,
                        }),
                        s.segs.iter().find_map(|seg| match seg {
                            Seg::Chips { selected, .. } => Some(*selected),
                            _ => None,
                        }),
                    );
                    let tool = self.session.tool();
                    let cur_rung = ladder(tool, &self.session);
                    let cur_color = self.session.palette_index().unwrap_or(CUSTOM);
                    // Only apply the segment that actually changed so stepping the
                    // dot ladder does not spuriously recolor a pending shape.
                    if let Some(rung) = dots {
                        if rung != cur_rung {
                            if tool == CoreTool::Text {
                                self.session.set_size_rung(rung);
                                self.reraster_text();
                            } else if tool == CoreTool::Mosaic {
                                self.session.set_block_rung(rung);
                            } else {
                                self.session.set_width_rung(rung);
                            }
                        }
                    }
                    if let Some(at) = chip {
                        if at != cur_color {
                            if at == CUSTOM {
                                self.session.set_custom_color(self.custom);
                            } else {
                                self.session.pick_color(at);
                            }
                        }
                    }
                }
                self.sync_form(form);
            }
            Event::Changed(HEXC) => {
                // 只收合法的六位十六进制；输到一半留着上一版（它染过的笔画也不动）
                if let Some(parsed) = super::parse_hex_color(form.input(HEXC)) {
                    self.custom = parsed;
                    self.session.set_custom_color(parsed);
                    // Refresh the custom swatch chip immediately without moving focus
                    // out of the hex input.
                    let tool = self.session.tool();
                    let rung = ladder(tool, &self.session);
                    let color = self.session.palette_index().unwrap_or(CUSTOM);
                    form.set_field(ROW_PARAM, param_strip(tool, rung, color, self.custom));
                }
            }
            Event::Button("undo") => {
                self.session.undo();
                self.reraster_text();
                self.sync_form(form);
            }
            Event::Button("redo") => {
                self.session.redo();
                self.sync_form(form);
            }
            Event::Cancel | Event::Button("close") => return Outcome::Close,
            _ => {}
        }
        Outcome::Stay
    }

    /// 字号变过（或撤销重做翻动了文字）后，活动文字按新参数重栅格化。
    fn reraster_text(&mut self) {
        self.session.retext(&mut *self.raster);
    }

    // ───────────── 画布上的鼠标 ─────────────

    /// 在画面上按下左键：开始一笔、挪活动图案、拉手柄，或（文字工具）落下文字框。
    pub(super) fn press(&mut self, p: (f64, f64), view: &View, form: &mut Form) {
        let at = view.to_image(p);
        let tol = HANDLE_SCREEN / view.zoom.max(0.01);
        self.press_screen = Some(p);
        self.session.press(at, tol, &mut *self.raster);
        self.sync_form(form);
    }

    /// 拖动中。返回是否正在拖（指针归标注，不归平移）。
    pub(super) fn drag_to(&mut self, p: (f64, f64), view: &View) -> bool {
        if !self.session.interacting() {
            return false;
        }
        let at = view.to_image(p);
        let moved = self
            .press_screen
            .map(|from| (p.0 - from.0).hypot(p.1 - from.1))
            .unwrap_or(f64::MAX);
        self.session.drag_to(at, moved);
        true
    }

    /// 松开：一笔落墨、形状进入活动态、马赛克落成补丁。返回是否结束了一次拖动。
    pub(super) fn release(&mut self, form: &mut Form) -> bool {
        self.press_screen = None;
        if !self.session.interacting() {
            return false;
        }
        self.session.release(self.pic.frames[0].pyr.base());
        self.sync_form(form);
        true
    }

    /// 右键：定稿活动图案、收尾折线（Snipaste 的手感）。
    pub(super) fn right_click(&mut self, form: &mut Form) {
        self.session.right_click();
        self.sync_form(form);
    }

    /// 滚轮在画面上：走当前工具的参数梯子。返回真表示事件归标注（不再缩放）。
    pub(super) fn wheel(&mut self, steps: f64, form: &mut Form) -> bool {
        self.wheel_acc += steps;
        let rung = self.wheel_acc.trunc() as i32;
        if rung == 0 {
            return true;
        }
        self.wheel_acc -= rung as f64;
        self.session.param_step_text(rung, &mut *self.raster);
        self.sync_form(form);
        true
    }

    pub(super) fn dragging(&self) -> bool {
        self.session.interacting()
    }

    /// 指针在画面上就是十字：哪里都能落笔。
    pub(super) fn cursor(&self) -> CursorIcon {
        CursorIcon::Crosshair
    }

    /// Context-sensitive shortcut badges for the bottom-left mode hint card (#84).
    pub(super) fn mode_hints(&self) -> Vec<HintItem> {
        let mod_prefix = if cfg!(target_os = "macos") {
            "Cmd+"
        } else {
            "Ctrl+"
        };
        if self.session.text_editing() {
            return vec![
                HintItem::new("Enter", tr("换行")),
                HintItem::new("Esc", tr("完成输入")),
                HintItem::new(tr("[ ] / 滚轮"), tr("字号")),
            ];
        }
        let param_label = match self.session.tool() {
            CoreTool::Text => tr("字号"),
            CoreTool::Mosaic => tr("马赛克块"),
            _ => tr("粗细"),
        };
        let mut items = vec![
            HintItem::new("1–0", tr("工具")),
            HintItem::new(tr("[ ] / 滚轮"), param_label),
            HintItem::new("C", tr("换色")),
        ];
        match self.session.tool() {
            CoreTool::Line | CoreTool::Arrow => {
                items.push(HintItem::new("Tab", tr("直线/箭头")));
            }
            CoreTool::Polyline => {
                items.push(HintItem::new(tr("右键 / Enter"), tr("结束折线")));
            }
            CoreTool::Rect | CoreTool::Ellipse => {
                items.push(HintItem::new(tr("右键"), tr("定稿")));
            }
            _ => {}
        }
        items.push(HintItem::new(format!("{mod_prefix}Z/Y"), tr("撤销/重做")));
        items.push(HintItem::new("Esc", tr("退出")));
        items
    }

    /// 笔刷圈此刻该不该画（画笔/记号笔/橡皮擦）：决定指针移动要不要触发重画。
    pub(super) fn ring_visible(&self) -> bool {
        matches!(
            self.session.tool(),
            CoreTool::Pen | CoreTool::Marker | CoreTool::Eraser
        )
    }

    // ───────────── 画布上的键盘与文字 ─────────────

    /// 标注的语境键：返回 `Some` 表示这键归标注（已处理或吞掉），`None` 让表单接着处理。
    /// 文字录入中键盘几乎是全捕的：打的字、光标键、退格都进文字框，快捷键让位。
    pub(super) fn canvas_key(&mut self, key: form::Key, mods: form::Mods, form: &mut Form) -> bool {
        use crate::annotate::TextKey;
        use form::Key as K;
        // 文字录入：键盘是文字的
        if self.session.text_editing() {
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
                return true;
            }
            if let K::Char(c) = key {
                if !mods.is_chord() && !c.is_control() {
                    self.session.text_insert(&c.to_string(), &mut *self.raster);
                    return true;
                }
            }
            if key == K::Escape {
                // 有内容定稿、空框撤销；都在会话里消化，不关工具
                self.session.escape();
                self.sync_form(form);
                return true;
            }
            // 其余键（数字、字母快捷键）在录入时统统让位给文字
            return !matches!(key, K::Tab);
        }
        // 普通状态：快捷键语言
        if mods.alt {
            return false;
        }
        if mods.ctrl {
            match key {
                K::Char('z') | K::Char('Z') => {
                    self.session.undo();
                    self.reraster_text();
                    self.sync_form(form);
                    return true;
                }
                K::Char('y') | K::Char('Y') => {
                    self.session.redo();
                    self.sync_form(form);
                    return true;
                }
                _ => return false,
            }
        }
        match key {
            K::Char(c) if c.is_ascii_digit() => {
                let digit = c.to_digit(10).unwrap_or(0);
                if let Some(tool) = CoreTool::from_digit(digit) {
                    self.session.set_tool(tool);
                    self.sync_form(form);
                }
                true
            }
            K::Char('c') | K::Char('C') => {
                self.session.cycle_color();
                self.sync_form(form);
                true
            }
            K::Char('[') => {
                self.session.param_step_text(-1, &mut *self.raster);
                self.sync_form(form);
                true
            }
            K::Char(']') => {
                self.session.param_step_text(1, &mut *self.raster);
                self.sync_form(form);
                true
            }
            K::Tab => {
                if self.session.toggle_line_arrow() {
                    self.sync_form(form);
                    true
                } else {
                    false
                }
            }
            K::Enter => {
                // 折线收尾；不在连折线时回车没用
                if self.session.polyline_so_far().is_some() {
                    self.session.enter();
                    self.sync_form(form);
                }
                true
            }
            K::Escape => {
                // 先消化会话里的（定稿文字、丢活动图案、收折线）；没什么可消化就放给面板关工具
                if self.session.escape() {
                    self.sync_form(form);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// 画布上的文字录入正开着：输入法该打开，打出的字进会话不进面板。
    pub(super) fn wants_ime(&self) -> bool {
        self.session.text_editing()
    }

    /// 输入法定稿的文字写进画布上的文字框。
    pub(super) fn ime_insert(&mut self, text: &str) {
        self.session.text_insert(text, &mut *self.raster);
    }

    /// 输入法未定稿的一段：合成进蒙版显示。
    pub(super) fn ime_preedit(&mut self, text: &str) {
        self.session.text_preedit(text);
        self.reraster_text();
    }

    /// 光标在窗口里的位置（屏幕坐标）：输入法的候选框贴着它放。
    pub(super) fn ime_caret(&self, view: &View) -> Option<form::Rect> {
        let (x, y) = self.session.text_caret_hint()?;
        let sx = (view.ox + x * view.zoom).round() as i32;
        let sy = (view.oy + y * view.zoom).round() as i32;
        let h = (f64::from(self.session.font_size()) * view.zoom)
            .round()
            .max(8.0) as i32;
        Some(form::Rect::new(sx, sy, 2, h))
    }

    // ───────────── 铺平与绘制 ─────────────

    /// 关闭时取走铺平的一步编辑；一笔也没画过是 `None`。
    pub(super) fn take_flattened(&mut self) -> Option<EditOp> {
        self.session.flatten().map(EditOp::AnnotateSheet)
    }

    /// 把会话的两层合成、活动图案、手柄、橡皮筋与文字光标画到画面上。
    pub(super) fn paint(&self, c: &mut Canvas, view: &View, _form: &Form, cursor: (i32, i32)) {
        let place = pikna_raster::Placement {
            ox: view.ox,
            oy: view.oy,
            zoom: view.zoom,
        };
        // 位图叠加层（补丁、墨水、进行中的一笔）走与主图同一个坐标换算的管线：
        // 笔画的落点在任何缩放比下都压着底下的图,半透明按 source-over 合成。
        // 交互期统一按 Good 取样;烤进编辑链之后以正式管线为准。
        let quality = pikna_raster::Quality::Good;
        // 马赛克补丁：打码那一刻取下的烤好像素，原位盖回去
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
        // 墨水覆盖层：透明叠加
        pikna_raster::draw_overlay(
            c.buf,
            c.w,
            c.h,
            self.session.ink_layer(),
            (0, 0),
            place,
            quality,
        );
        // 活动图案的预览（还没进墨水层的那块）
        if let Some((ox, oy, scratch)) = self.session.pending_scratch() {
            pikna_raster::draw_overlay(c.buf, c.w, c.h, &scratch, (ox, oy), place, quality);
        }
        // 进行中的折线：已定的点连成线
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
        }
        // 马赛克的橡皮筋：框出来的区域现场打码给人看
        if let Some((anchor, now)) = self.session.mosaic_rubber_band() {
            let (x0, y0) = (anchor.0.min(now.0), anchor.1.min(now.1));
            let (x1, y1) = (anchor.0.max(now.0), anchor.1.max(now.1));
            let sx = (view.ox + x0 * view.zoom).round() as i32;
            let sy = (view.oy + y0 * view.zoom).round() as i32;
            let sw = ((x1 - x0) * view.zoom).round().max(1.0) as i32;
            let sh = ((y1 - y0) * view.zoom).round().max(1.0) as i32;
            let block = (self.session.mosaic_block() as f64 * view.zoom)
                .max(2.0)
                .round() as usize;
            c.pixelate_rect(sx, sy, sw.max(1) as usize, sh.max(1) as usize, block);
            stroke_rect(c, sx, sy, sw, sh, 0xFF80_8080);
        }
        // 活动图案的手柄：白心黑边的小方块
        for handle in self.session.pending_handles() {
            let hx = (view.ox + handle.0 * view.zoom).round() as i32;
            let hy = (view.oy + handle.1 * view.zoom).round() as i32;
            let s: i32 = 7;
            c.fill_rect(hx - s / 2, hy - s / 2, s as usize, s as usize, 0xFFFF_FFFF);
            stroke_rect(c, hx - s / 2, hy - s / 2, s, s, 0xFF00_0000);
        }
        // Text caret: a 1px white line paired with a 1px black edge so it stays
        // visible on both bright and dark images.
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
        // 笔刷圈：画笔、记号笔与橡皮擦的指针带着一个粗细一样大的圈——
        // 画下去多大,没画就先看得见（Snipaste 的手感）。
        if self.ring_visible() {
            let radius = self.session.width() as f64 / 2.0 * view.zoom;
            // 圈的颜色跟着墨色走；橡皮擦没有墨,用中性的白
            let color = if self.session.tool() == CoreTool::Eraser {
                0xFFFF_FFFF
            } else {
                self.session.color()
            };
            crate::ui::canvas::ring(c, cursor.0, cursor.1, radius, color);
        }
    }
}

/// 细线矩形框（手柄与橡皮筋的边）。
fn stroke_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32) {
    c.fill_rect(x, y, w.max(1) as usize, 1, color);
    c.fill_rect(x, y + h - 1, w.max(1) as usize, 1, color);
    c.fill_rect(x, y, 1, h.max(1) as usize, color);
    c.fill_rect(x + w - 1, y, 1, h.max(1) as usize, color);
}

impl Tool {
    /// 标注的语境键（数字选工具、C 换色、`[` `]` 走梯子、Tab 互切、Ctrl+Z/Y、
    /// 文字录入中的打字与光标键）：返回这键归不归标注。面板里的文字框/数字框拿着
    /// 焦点时快捷键让位——在框里打字就是打字。
    pub(super) fn annotate_canvas_key(&mut self, key: form::Key, mods: form::Mods) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        // 表单的文字框（自定义颜色）拿着焦点：打进去的是字,不是快捷键
        if self.form.wants_text() && !state.session.text_editing() {
            return false;
        }
        state.canvas_key(key, mods, &mut self.form)
    }

    /// 滚轮落在画布上（不在面板上）：走参数梯子,事件归标注。
    pub(super) fn annotate_wheel(&mut self, steps: f64) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.wheel(steps, &mut self.form);
        true
    }

    /// 画布上的右键单击：定稿活动图案、收尾折线。是标注面板就是已处理。
    pub(super) fn annotate_right_click(&mut self) -> bool {
        let super::State::Annotate(state) = &mut self.state else {
            return false;
        };
        state.right_click(&mut self.form);
        true
    }

    /// 画布上的文字录入正开着：输入法该打开,候选框贴着光标。
    pub(super) fn annotate_wants_ime(&self) -> bool {
        matches!(&self.state, super::State::Annotate(s) if s.wants_ime())
    }

    /// 输入法定稿的文字：画布录入开着进画布,返回是否进了画布。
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

    /// 输入法未定稿的一段：同上。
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

    /// 画布文字光标在窗口里的位置（候选框贴它）；没在录入是 `None`。
    pub(super) fn annotate_ime_caret(&self, view: &View) -> Option<form::Rect> {
        match &self.state {
            super::State::Annotate(s) => s.ime_caret(view),
            _ => None,
        }
    }

    /// 关闭时取走铺平的一步编辑（标注会话进历史的唯一时机）；别的工具、或一笔没画是 `None`。
    pub(super) fn take_session_edit(&mut self) -> Option<EditOp> {
        match &mut self.state {
            super::State::Annotate(s) => s.take_flattened(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
