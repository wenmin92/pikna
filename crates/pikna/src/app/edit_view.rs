//! 编辑视图：一个专门用来改图的窗口布局，随时能对比原图。
//!
//! 进出用 `edit-view`（默认 `Tab`）。在编辑视图里：
//!
//! - 窗口顶上常驻着编辑工具栏（撤销与重做、对比、旋转、裁剪、缩放、画布、调色、滤镜、另存为），
//!   窗口底下是状态栏（改没改、能撤销几步、在对比什么）。它们都不盖在图上：窗口是图加上这些栏，
//!   进出时图在屏幕上不动（见 [`super::frame`]）；
//! - 对着这张图改的面板（缩放、裁剪、滤镜、另存为、识别文字……）钉在窗口右边的一列里，
//!   不再盖在图上，窗口随之长出一列；开着它，点别的编辑按钮就直接换过去，不必先点“取消”；
//! - `compare`（默认 `D`）轮流看编辑后、原图、左右分屏。分屏是同一个视图：缩放、拖动画面时两边一起动，
//!   同一处细节左右总是对得上；中间的分界线可以拖。
//!
//! 原图是撤销历史里最早留着的那一版（见 [`crate::edit::History::original`]），所以只有改过的图才有得对比。
//! 本模块管状态的进出、分界线的拖动与对比的绘制；按钮的排布与可用性在 [`crate::ui::toolbar`]，
//! 计算（原图该摆在哪、分界线的位置）在 [`crate::compare`]。

use std::time::{Duration, Instant};

use pikna_raster::{Placement, Pyramid, Quality};
use winit::window::CursorIcon;

use super::tools::Tool;
use super::{App, Drag, DONE_FLASH};
use crate::compare::{self, Base, Compare};
use crate::i18n::{tr, tr_fmt, trn};
use crate::picture::Picture;
use crate::ui::canvas::Canvas;
use crate::ui::form;
use crate::ui::overlay::{self, Tone};
use crate::ui::text::Text;
use crate::ui::toolbar::{bar_height, Action, Bar};
use crate::view::{Insets, View};

/// 退出编辑视图时，看图的那一套按钮换回来，亮一小会儿让人看见。
const REVEAL_LEAVE: Duration = Duration::from_millis(1200);
/// 进入编辑视图的提示停留多久。
const ENTER_FLASH: Duration = Duration::from_millis(4500);

impl App {
    /// 工具栏现在用的那一套按钮。
    pub(super) fn toolbar_bar(&self) -> Bar {
        if self.edit_view {
            Bar::Edit
        } else {
            Bar::View
        }
    }

    /// 有原图可对比：这张图改过，撤销历史里留着改之前的样子。
    pub(super) fn has_original(&self) -> bool {
        self.pic.is_some() && self.history.original().is_some()
    }

    /// 眼前实际在看什么（见 [`compare::effective`]）。
    pub(super) fn compare_mode(&self) -> Compare {
        compare::effective(self.compare, self.can_compare(), self.tool.is_some())
    }

    /// 不能再对比了（图撤销回了原样又没有参照、开了面板）就退回“这张图”，也不再拖着分界线。
    /// 每次重绘前收拾一遍，免得过期的对比状态在下一次编辑之后又冒出来。
    pub(super) fn edit_view_sync(&mut self) {
        if self.compare != Compare::After && self.compare_mode() == Compare::After {
            self.compare = Compare::After;
        }
        if self.divider_drag && self.compare != Compare::Split {
            self.divider_drag = false;
        }
    }

    /// 对比从头来：回到这张图，分界线回到正中。
    pub(super) fn reset_compare(&mut self) {
        self.compare = Compare::After;
        self.split = compare::DEFAULT_SPLIT;
        self.divider_drag = false;
    }

    /// 换了一张图：对比从头来；定着对比参照时不用——参照就是为了翻到别的图上去比的，
    /// 对比的看法（连同分界线的位置）接着用，翻页时不必每张都再切一遍。
    pub(super) fn compare_for_new_picture(&mut self) {
        if self.reference.is_some() {
            self.divider_drag = false;
        } else {
            self.reset_compare();
        }
    }

    /// 进出编辑视图。
    pub(super) fn toggle_edit_view(&mut self) {
        if self.edit_view {
            self.leave_edit_view();
        } else {
            self.enter_edit_view();
        }
    }

    /// 进入编辑视图：工具栏钉在窗口顶上，窗口给它、状态栏与（开着面板时）右边那一列长出地方，
    /// 图在屏幕上不动。
    fn enter_edit_view(&mut self) {
        self.edit_view = true;
        self.chrome.set_pinned(true);
        self.sync_frame();
        // 有没有按键各写一整句：别的语言的词序不同，零件拼不出来
        let said = match self.keymap.hint(Action::EditView) {
            Some(key) => tr_fmt!("编辑视图：{key} 或 Esc 退出", key = key),
            None => tr("编辑视图：Esc 退出").to_string(),
        };
        self.flash(said, Tone::Normal, Some(ENTER_FLASH));
        // 开着的面板（进来之前就开着的缩放、另存为……）这时才有了右边那一列，钉过去
        if self.tool.is_some() {
            self.make_room_for_tool();
        }
        self.request_redraw();
    }

    /// 退出编辑视图；本来就没在里面返回 `false`。对着这张图改的面板还开着就收起它（等于点了“取消”），
    /// 对比也一并收起；窗口收回成只有图，看图的工具栏回到“碰顶边才弹”。
    pub(super) fn leave_edit_view(&mut self) -> bool {
        if !self.edit_view {
            return false;
        }
        self.edit_view = false;
        if self.tool.as_ref().is_some_and(Tool::edits_picture) {
            self.close_tool();
        }
        self.reset_compare();
        self.chrome.set_pinned(false);
        self.chrome.reveal_for(Instant::now(), REVEAL_LEAVE);
        // 没有面板可收时窗口还留着那几条栏，这里收回来（有面板时 `close_tool` 已经收过，这一句什么也不做）
        self.sync_frame();
        // 还开着的别的面板（对着画面的另存为、识别文字，原来钉在右边的那一列）这下浮回画面里，要有地方放
        if self.tool.is_some() {
            self.make_room_for_tool();
        }
        self.flash(tr("已回到看图").into(), Tone::Normal, Some(DONE_FLASH));
        self.request_redraw();
        true
    }

    /// 对比：这张图 → 原图（或参照图）→ 分屏 → 差异 → 这张图。
    pub(super) fn cycle_compare(&mut self) {
        if !self.can_compare() {
            return;
        }
        let next = self.compare_mode().next();
        self.compare = next;
        self.divider_drag = false;
        let said = next.flash(self.compare_base(), self.diff_gain);
        self.flash(said, Tone::Normal, Some(DONE_FLASH));
        self.request_redraw();
    }

    /// 收起对比，回到“编辑后”；本来就没在对比返回 `false`。
    pub(super) fn close_compare(&mut self) -> bool {
        if !self.compare_mode().is_comparing() {
            return false;
        }
        self.compare = Compare::After;
        self.divider_drag = false;
        self.request_redraw();
        true
    }

    // ---------- 窗口的几条栏 ----------

    /// 编辑视图里画窗口的几条栏要用的东西；不在编辑视图是 `None`（那时画面占满整个窗口）。
    /// 重绘前（还没借画布时）调用。
    pub(super) fn bars(&self) -> Option<Bars> {
        if !self.edit_view {
            return None;
        }
        Some(Bars {
            insets: self.insets(),
            column: self.dock_column(self.inner_size_f64()),
            status: self.edit_status,
            left: self.status_left(),
            right: self.edit_state().text(),
        })
    }

    /// 状态栏右边写的编辑状态。
    fn edit_state(&self) -> EditState {
        EditState {
            busy: self.editing(),
            dirty: self.history.dirty(),
            undo: self.history.undo_steps(),
            redo: self.history.redo_steps(),
            compare: self.compare_mode(),
            base: self.compare_base(),
        }
    }

    /// 分界线在窗口里的横坐标；眼前不是分屏就是 `None`。分界线是在画面那一块里按比例摆的
    /// （编辑视图里画面那一块比窗口窄，右边还有参数面板，见 [`App::pic_area`]）。
    fn divider_x(&self) -> Option<i32> {
        if self.compare_mode() != Compare::Split {
            return None;
        }
        self.window.as_ref()?;
        let area = self.pic_area();
        Some(area.x.round() as i32 + compare::split_x(self.split, area.w.round() as i32))
    }

    /// 指针在分界线上（离它不到抓取范围）。编辑视图里线只画在画面那一块里，
    /// 压在工具栏或状态栏上的不算。
    pub(super) fn over_divider(&self) -> bool {
        let reach = compare::grab_reach(self.em());
        let area = self.pic_area();
        let inside = (area.y..area.y + area.h).contains(&self.cursor.1);
        inside
            && self
                .divider_x()
                .is_some_and(|x| compare::near_divider(self.cursor.0, x, reach))
    }

    /// 左键按在分界线上：开始拖它，返回真表示已处理（不再当作拖动图像或双击）。
    pub(super) fn divider_pressed(&mut self) -> bool {
        if !self.over_divider() {
            return false;
        }
        self.divider_drag = true;
        self.last_click = None;
        self.drag = Drag::Idle;
        self.set_cursor_icon(CursorIcon::ColResize);
        self.request_redraw();
        true
    }

    /// 指针移动：拖着分界线就让它跟着走（返回真，这次移动到此为止）；
    /// 没拖时，指针在线上换成左右拖的光标，离开了换回来。
    pub(super) fn divider_moved(&mut self) -> bool {
        if self.window.is_none() {
            return false;
        }
        if self.divider_drag {
            let area = self.pic_area();
            self.split = compare::split_at(self.cursor.0 - area.x, area.w.round() as i32);
            self.request_redraw();
            return true;
        }
        if self.over_divider() {
            self.set_cursor_icon(CursorIcon::ColResize);
        } else if self.cursor_icon == CursorIcon::ColResize {
            self.set_cursor_icon(CursorIcon::Default);
        }
        false
    }

    /// 左键松开：拖着分界线就放手，返回真表示已处理。
    pub(super) fn divider_released(&mut self) -> bool {
        if !self.divider_drag {
            return false;
        }
        self.divider_drag = false;
        self.request_redraw();
        true
    }
}

// ---------- 状态栏 ----------

/// 编辑视图里画窗口的几条栏要用的东西。
pub(super) struct Bars {
    /// 窗口里留的边。
    pub insets: Insets,
    /// 钉在右边那一列的参数面板占的位置；没有钉着的面板是 `None`。
    pub column: Option<form::Rect>,
    /// 要不要状态栏（`edit.status_bar`）；没有的话消息仍用平时的信息条。
    pub status: bool,
    /// 状态栏左边：消息或这张图的信息，与语气。
    pub left: Option<(String, Tone)>,
    /// 状态栏右边：编辑状态。
    pub right: String,
}

/// 状态栏右边写的编辑状态：改没改、能撤销几步、在对比什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EditState {
    /// 改图的作业还在后台做。
    pub busy: bool,
    /// 有没存盘的修改。
    pub dirty: bool,
    /// 能撤销、能重做几步。
    pub undo: usize,
    pub redo: usize,
    /// 眼前在看什么。
    pub compare: Compare,
    /// 拿什么在比（原图还是参照图）。
    pub base: Base,
}

impl EditState {
    /// 写成一句话，各段用“ · ”隔开；总有第一段（改没改），后面几段有才写。
    pub(super) fn text(self) -> String {
        let first = if self.busy {
            tr("正在处理…")
        } else if self.dirty {
            tr("有未保存的修改")
        } else if self.undo > 0 {
            tr("改动已保存")
        } else {
            tr("未改动")
        };
        let mut parts = vec![first.to_string()];
        if self.undo > 0 {
            parts.push(trn!(self.undo, "可撤销 {count} 步", count = self.undo));
        }
        if self.redo > 0 {
            parts.push(trn!(self.redo, "可重做 {count} 步", count = self.redo));
        }
        match self.compare {
            Compare::After => {}
            Compare::Original => parts.push(tr_fmt!("对比：{}", self.base.other_name())),
            Compare::Split => parts.push(tr("对比：分屏").to_string()),
            Compare::Difference => parts.push(tr("对比：差异").to_string()),
        }
        parts.join(" · ")
    }
}

// ---------- 绘制 ----------

/// 分界线的颜色：亮线加一圈淡淡的暗边，亮图暗图上都看得见。
const LINE: u32 = 0xF2FFFFFF;
const LINE_EDGE: u32 = 0x70000000;
/// 线中间的握柄，以及柄上左右箭头的颜色。
const KNOB: u32 = 0xF2FFFFFF;
const KNOB_ARROW: u32 = 0xFF2B2B2B;

/// 对比的两边：眼前这张图（改过的就是编辑后的）与另一幅（原图或参照图），各带一个帧号
/// （两张图的帧数不一定一样，超出的按最后一帧算）。
pub(super) struct Sides<'a> {
    pub after: (&'a Picture, usize),
    pub before: (&'a Picture, usize),
    /// 窗口的底色：看差异时两幅画面都要先画在它上面（透明的地方垫的是它），再相减。
    pub bg: u32,
    /// 差异的放大倍数。
    pub gain: u32,
}

/// 图的第 `frame` 帧的金字塔；帧号超出的按最后一帧算。
fn frame_pyramid(pic: &Picture, frame: usize) -> &Pyramid {
    &pic.frames[frame.min(pic.frames.len() - 1)].pyr
}

/// 把两边按 `mode` 画进 `w`×`h` 的缓冲 `buf`（调用前已经铺好底色 `sides.bg`）：眼前这张图按 `view` 摆；
/// 另一幅摆在同一块屏幕范围里（见 [`compare::original_view`]），所以尺寸不同的图也能对得上。
/// `split_x` 是分屏的分界线横坐标：线左边是另一幅，右边是这张。
/// 差异：两幅各自画好之后逐点相减（见 [`pikna_raster::difference`]）。
pub(super) fn paint_compare(
    buf: &mut [u32],
    (w, h): (usize, usize),
    sides: &Sides,
    mode: Compare,
    split_x: i32,
    view: View,
    quality: Quality,
) {
    let (after, after_frame) = sides.after;
    let (before, before_frame) = sides.before;
    let place = |v: View| Placement {
        ox: v.ox,
        oy: v.oy,
        zoom: v.zoom,
    };
    let after_pyr = frame_pyramid(after, after_frame);
    let before_pyr = frame_pyramid(before, before_frame);
    let before_view = compare::original_view(view, after.size(), before.size());
    match mode {
        Compare::After => pikna_raster::draw(buf, w, h, after_pyr, place(view), quality),
        Compare::Original => pikna_raster::draw(buf, w, h, before_pyr, place(before_view), quality),
        Compare::Split => {
            let at = split_x.clamp(0, w as i32) as usize;
            pikna_raster::draw_clipped(
                buf,
                w,
                h,
                0..at,
                0..h,
                before_pyr,
                place(before_view),
                quality,
            );
            pikna_raster::draw_clipped(buf, w, h, at..w, 0..h, after_pyr, place(view), quality);
        }
        Compare::Difference => {
            pikna_raster::draw(buf, w, h, after_pyr, place(view), quality);
            // 另一幅画在同样底色的另一块缓冲上：两边透明的地方、图之外的地方垫的底一样，相减才是黑的
            let mut other = vec![sides.bg; w * h];
            pikna_raster::draw(&mut other, w, h, before_pyr, place(before_view), quality);
            pikna_raster::difference(buf, w, &other, sides.gain);
        }
    }
}

/// 标记画在哪里：画布从哪里起，到哪里止。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Field {
    /// 标签离画布顶要避开的一条：平时的看图，工具栏弹出来会盖住窗口顶上那一条，标签摆在它下面，
    /// 工具栏收起时标签也不跳。编辑视图里画布本来就在工具栏下面，是 0。
    pub clear_top: i32,
    /// 画面那一块有多宽：右边的标签靠着它的右边，不是画布的右边（编辑视图里右边还有参数面板）。
    pub width: i32,
}

impl Field {
    /// 平时的看图：画布是整个窗口，顶上要给弹出的工具栏让开一条。
    pub(super) fn window(width: i32, em: u32) -> Field {
        Field {
            clear_top: bar_height(em),
            width,
        }
    }

    /// 编辑视图：画布是工具栏下面、状态栏上面的那一块，宽是画面那一块的宽。
    pub(super) fn picture(width: i32) -> Field {
        Field {
            clear_top: 0,
            width,
        }
    }
}

/// 对比时画面上要画的标记，以及画它们要用的东西。
pub(super) struct Marks<'a> {
    /// 眼前看的是哪一种。
    pub mode: Compare,
    /// 分界线在画布里的横坐标。
    pub split_x: i32,
    /// 画在哪里。
    pub field: Field,
    /// 另一幅叫什么（原图，或参照图的名字）；整个画面是它、或分界线左边是它时标在角上。
    pub other: &'a str,
    /// 这张图叫什么（编辑后，或这张图的名字）；分界线右边标它。
    pub this: &'a str,
    /// 差异的放大倍数（标签上写出来）。
    pub gain: u32,
}

/// 对比时画面上的标记：看另一幅时角上一枚它的名字；分屏时中间的分界线（带握柄），
/// 线两边各一枚标签（名字太长就从中间省略，窄得放不下就不画）；差异时角上一枚“差异 ×N”。
pub(super) fn paint_marks(c: &mut Canvas, text: &mut Text, em: u32, marks: &Marks) {
    let margin = (em as f32 * 0.6).round() as i32;
    let top = marks.field.clear_top + margin;
    match marks.mode {
        Compare::After => {}
        Compare::Original => {
            let room = marks.field.width - 2 * margin;
            if let Some(label) = fit_label(text, em, marks.other, room) {
                overlay::chip(c, text, em, margin, top, &label);
            }
        }
        Compare::Split => {
            draw_divider(c, em, marks.split_x);
            // 线左边的标签靠着画面左边，右边的靠着画面那一块的右边；名字再长也不越过分界线
            let left_room = marks.split_x - 2 * margin;
            if let Some(label) = fit_label(text, em, marks.other, left_room) {
                overlay::chip(c, text, em, margin, top, &label);
            }
            let right_room = marks.field.width - marks.split_x - 2 * margin;
            if let Some(label) = fit_label(text, em, marks.this, right_room) {
                let (w, _) = overlay::chip_size(text, em, &label);
                overlay::chip(c, text, em, marks.field.width - margin - w, top, &label);
            }
        }
        Compare::Difference => {
            let room = marks.field.width - 2 * margin;
            let label = tr_fmt!("差异 ×{}", marks.gain);
            if let Some(label) = fit_label(text, em, &label, room) {
                overlay::chip(c, text, em, margin, top, &label);
            }
        }
    }
}

/// 标签上的字放进 `room` 这么宽的地方（标签的内边距也算在里面）：放得下原样用，
/// 放不下就从中间省略；窄得连几个字都留不下就不画（`None`）。
fn fit_label(text: &mut Text, em: u32, label: &str, room: i32) -> Option<String> {
    let inner = room - overlay::chip_size(text, em, "").0;
    if inner <= 0 {
        return None;
    }
    if text.width(label, em) <= inner {
        return Some(label.to_string());
    }
    if inner < 3 * em as i32 {
        return None;
    }
    let fitted = text.ellipsize(label, em, inner);
    (!fitted.is_empty()).then_some(fitted)
}

/// 画面左上角的一枚小标签（看通道时的“红色通道”之类），位置与对比时的“原图”一样。
pub(super) fn paint_chip(c: &mut Canvas, text: &mut Text, em: u32, field: Field, label: &str) {
    let margin = (em as f32 * 0.6).round() as i32;
    overlay::chip(c, text, em, margin, field.clear_top + margin, label);
}

/// 竖着贯穿画面的分界线，正中一个带左右小箭头的握柄（提示它能拖）。
fn draw_divider(c: &mut Canvas, em: u32, x: i32) {
    let height = c.h;
    c.fill_rect(x - 1, 0, 4, height, LINE_EDGE);
    c.fill_rect(x, 0, 2, height, LINE);
    let half = ((em as f32 * 0.25).round() as i32).max(2);
    let knob_w = ((em as f32 * 1.5).round() as i32).max(2 * half + 9);
    let knob_h = (em as f32 * 2.6).round() as i32;
    let top = (height as i32 - knob_h) / 2;
    let left = x + 1 - knob_w / 2;
    c.fill_round_rect(
        left,
        top,
        knob_w as usize,
        knob_h as usize,
        (knob_w / 2) as usize,
        KNOB,
    );
    let mid = top + knob_h / 2;
    // 向左的小箭头：尖在左，底在线的左边；向右的反过来
    for col in 0..=half {
        let tall = (2 * col + 1) as usize;
        c.fill_rect(x - 2 - half + col, mid - col, 1, tall, KNOB_ARROW);
        c.fill_rect(x + 3 + half - col, mid - col, 1, tall, KNOB_ARROW);
    }
}

#[cfg(test)]
mod tests;
