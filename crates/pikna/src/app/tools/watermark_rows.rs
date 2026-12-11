//! 批量转换面板的「加水印」一节：类型、内容、样式共十二行。
//!
//! 与单图水印面板同一套参数（见 [`super::watermark`]）；这里没有画布预览，内容（文字栅格化、
//! 图片解码）在拼 job 时才定死——位置与缩放仍由编辑操作到套用每张图时按那张图的尺寸现算。
//! 字段怎么摆、什么时候显隐、从表单里怎么读回来都集中在这里，同 [`super::jpeg_rows`] 一个章法。

use pikna_raster::WatermarkScale;

use super::watermark::{COLORS, POSITIONS};
use crate::config::WatermarkPrefs;
use crate::i18n::tr;
use crate::ui::form::{Button, Field, Form, Role};

/// 这一节占的行数（第 0 行是「加水印」开关本身）。
pub(super) const ROWS: usize = 12;

// 各行在组里的位置。
/// 「加水印」开关：不勾时其余行全部藏起，这一节只占一行。
pub(super) const ON: usize = 0;
const TYPE: usize = 1;
const TEXT: usize = 2;
const FONT_SIZE: usize = 3;
const COLOR: usize = 4;
const BROWSE: usize = 5;
const SCALE: usize = 6;
const PERCENT: usize = 7;
const OPACITY: usize = 8;
const POSITION: usize = 9;
const MARGIN: usize = 10;
/// 图片模式的状态行：挑好的图片（名字与尺寸）或为什么不行。
const NOTE: usize = 11;

/// 十二个字段，按表单里的先后顺序，初始值是 `prefs`（上次用的；头一回是默认）；
/// 下标越界（表的内容变了）夹回表尾。`scale_percent` 为 0 是原始尺寸，那时比例框摆个默认值充数。
pub(super) fn fields(prefs: &WatermarkPrefs) -> [Field; ROWS] {
    let types = [tr("文字"), tr("图片")];
    let scales = [tr("原始尺寸"), tr("按宽度百分比")];
    let color_labels: Vec<&str> = COLORS.iter().map(|(name, _)| name.tr()).collect();
    let position_labels: Vec<&str> = POSITIONS.iter().map(|(name, _)| name.tr()).collect();
    let scale_mode = usize::from(prefs.scale_percent != 0);
    let percent = if prefs.scale_percent == 0 {
        20
    } else {
        prefs.scale_percent
    };
    [
        Field::check(tr("加水印"), prefs.on),
        Field::choice(tr("类型"), &types, usize::from(prefs.image_mode)),
        Field::input(tr("文字"), &prefs.text, 200).with_hint(tr("要写到每张图上的文字")),
        Field::number(tr("字号"), 4, 256, i64::from(prefs.font_size), "px"),
        Field::choice(tr("颜色"), &color_labels, prefs.color.min(COLORS.len() - 1)),
        Field::buttons(vec![Button::new(
            "wm-browse",
            tr("选择图片…"),
            Role::Normal,
        )]),
        Field::choice(tr("缩放"), &scales, scale_mode),
        Field::number(tr("比例"), 1, 400, i64::from(percent), "%"),
        Field::number(tr("不透明度"), 1, 100, i64::from(prefs.opacity), "%"),
        Field::choice(
            tr("位置"),
            &position_labels,
            prefs.position.min(POSITIONS.len() - 1),
        ),
        Field::number(tr("边距"), 0, 4096, i64::from(prefs.margin), "px"),
        Field::text(""),
    ]
}

/// 这一节是不是勾上了。
pub(super) fn on(form: &Form, first: usize) -> bool {
    form.checked(first + ON)
}

/// 是不是图片模式（没勾水印时也算不上，调用处先问 [`on`]）。
pub(super) fn image_mode(form: &Form, first: usize) -> bool {
    form.selected(first + TYPE) == 1
}

pub(super) fn text(form: &Form, first: usize) -> &str {
    form.input(first + TEXT)
}

pub(super) fn font_size(form: &Form, first: usize) -> u32 {
    form.number(first + FONT_SIZE).clamp(4, 256) as u32
}

pub(super) fn color(form: &Form, first: usize) -> u32 {
    COLORS[form.selected(first + COLOR).min(COLORS.len() - 1)].1
}

/// 颜色的下标（记住参数用；语义值用 [`color`]）。
pub(super) fn color_index(form: &Form, first: usize) -> usize {
    form.selected(first + COLOR)
}

/// 九宫格位置的下标（记住参数用；语义值用 [`position`]）。
pub(super) fn position_index(form: &Form, first: usize) -> usize {
    form.selected(first + POSITION)
}

pub(super) fn opacity(form: &Form, first: usize) -> u8 {
    form.number(first + OPACITY).clamp(1, 100) as u8
}

pub(super) fn position(form: &Form, first: usize) -> pikna_raster::WatermarkPos {
    POSITIONS[form.selected(first + POSITION).min(POSITIONS.len() - 1)].1
}

pub(super) fn margin(form: &Form, first: usize) -> i32 {
    form.number(first + MARGIN).clamp(0, 4096) as i32
}

pub(super) fn scale(form: &Form, first: usize) -> WatermarkScale {
    if form.selected(first + SCALE) == 0 {
        WatermarkScale::Original
    } else {
        WatermarkScale::WidthPercent(form.number(first + PERCENT).clamp(1, 400) as u32)
    }
}

/// 按勾没勾、哪种模式刷新这一节的显隐；状态行的内容由调用处写（它知道图片解码到哪一步了）。
pub(super) fn arrange(form: &mut Form, first: usize) {
    let on = self::on(form, first);
    let image = image_mode(form, first);
    for row in 1..ROWS {
        form.set_field_hidden(first + row, !on);
    }
    if !on {
        return;
    }
    form.set_field_hidden(first + TEXT, image);
    form.set_field_hidden(first + FONT_SIZE, image);
    form.set_field_hidden(first + COLOR, image);
    form.set_field_hidden(first + BROWSE, !image);
    form.set_field_hidden(first + SCALE, !image);
    form.set_field_hidden(first + PERCENT, !image || form.selected(first + SCALE) == 0);
    form.set_field_hidden(first + NOTE, !image);
}

/// 状态行写什么（图片模式才看得见）。
pub(super) fn set_note(form: &mut Form, first: usize, note: &str) {
    form.set_text(first + NOTE, note);
}
