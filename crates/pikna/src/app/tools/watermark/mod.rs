//! 水印面板：文字或一张图片，按九宫格位置叠到整张图上，应用后是一步普通可撤销的编辑。
//!
//! 面板开着时只在画面上预览；位置与缩放都不写死成像素，真正应用时每一帧按自己的尺寸计算。
//! 选图片要弹系统对话框、解码要开线程，这些碰窗口与作业系统的事都交给上一层（见 [`Outcome`]）。

use pikna_raster::{
    watermark_offset, Bitmap, ImageWatermark, TextWatermark, WatermarkPos, WatermarkScale,
};

use super::{Outcome, Tool};
use crate::edit::EditOp;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::picture::Picture;
use crate::ui::canvas::{blend, Canvas};
use crate::ui::form::{Button, Event, Field, Form, Role};
use crate::ui::text::{Text, TextMask};
use crate::view::View;

// 表单里各字段的位置（第 0 行是说明文字，倒数第二行是状态，最后一行是按钮）。
const TYPE: usize = 1;
const TEXT: usize = 2;
const FONT_SIZE: usize = 3;
const COLOR: usize = 4;
const HEXC: usize = 5;
const BROWSE: usize = 6;
const SCALE: usize = 7;
const PERCENT: usize = 8;
const OPACITY: usize = 9;
const POSITION: usize = 10;
const MARGIN: usize = 11;
const NOTE: usize = 12;

pub(super) const COLORS: [(Msg, u32); 6] = [
    (n_("红"), 0xFFE5_3935), // theme: semantic
    (n_("黄"), 0xFFFD_D835), // theme: semantic
    (n_("蓝"), 0xFF1E_88E5), // theme: semantic
    (n_("绿"), 0xFF43_A047), // theme: semantic
    (n_("白"), 0xFFFF_FFFF), // theme: semantic
    (n_("黑"), 0xFF00_0000), // theme: semantic
];
/// Choice index of the custom color entry: right after the fixed presets.
/// Shared by the annotation panel and the batch-convert watermark section (#67 D4).
pub(super) const CUSTOM: usize = COLORS.len();

/// The custom color panels start with; also what an untouched hex input parses to.
pub(super) const DEFAULT_CUSTOM: u32 = 0xFFFF_8800; // theme: semantic

pub(super) const POSITIONS: [(Msg, WatermarkPos); 9] = [
    (n_("左上"), WatermarkPos::TopLeft),
    (n_("上"), WatermarkPos::Top),
    (n_("右上"), WatermarkPos::TopRight),
    (n_("左"), WatermarkPos::Left),
    (n_("居中"), WatermarkPos::Center),
    (n_("右"), WatermarkPos::Right),
    (n_("左下"), WatermarkPos::BottomLeft),
    (n_("下"), WatermarkPos::Bottom),
    (n_("右下"), WatermarkPos::BottomRight),
];

pub(super) struct State {
    /// 预览时按首帧尺寸定位；真正应用时仍由编辑操作逐帧计算。
    img: (usize, usize),
    /// 文字蒙版专用灰度栅格化器（只用 UI 线程，不进后台编辑线程）。
    text: Box<Text>,
    /// 当前输入栅格化并裁掉全透明边后的蒙版；空文字或没有字体时是 `None`。
    mask: Option<TextMask>,
    /// 挑好并解码出来的图片水印：给人看的名字与预乘位图。
    image: Option<(String, Bitmap)>,
    /// 图片模式的预览缓存：按首帧尺寸缩好的位图，连同缩它时的缩放方式。
    /// 不透明度不在里面：画画的时候才乘，改不透明度不用重缩放。
    scaled: Option<(WatermarkScale, Bitmap)>,
    /// Last valid custom color: half-typed hex input must not clobber it.
    custom: u32,
}

pub(super) fn open(pic: &Picture) -> Tool {
    let mut color_labels: Vec<&str> = COLORS.iter().map(|(name, _)| name.tr()).collect();
    color_labels.push(tr("自定义"));
    let position_labels: Vec<&str> = POSITIONS.iter().map(|(name, _)| name.tr()).collect();
    let types = [tr("文字"), tr("图片")];
    let scales = [tr("原始尺寸"), tr("按宽度百分比")];
    let mut form = Form::new(
        tr("水印"),
        vec![
            Field::text(tr(
                "文字或一张图片（\\n 换行）；应用后成为一步编辑，撤销可退回",
            )),
            Field::choice(tr("类型"), &types, 0),
            Field::input(tr("文字"), "", 200).with_hint(tr("要写到图上的文字，\\n 换行")),
            Field::number(tr("字号"), 4, 256, 32, "px"),
            Field::choice(tr("颜色"), &color_labels, 4),
            Field::input(tr("自定义颜色"), &super::hex_digits_of(DEFAULT_CUSTOM), 7)
                .with_hint(tr("六位十六进制，如 ff8800")),
            Field::buttons(vec![Button::new("browse", tr("选择图片…"), Role::Normal)]),
            Field::choice(tr("缩放"), &scales, 1),
            Field::number(tr("比例"), 1, 400, 20, "%"),
            Field::number(tr("不透明度"), 1, 100, 40, "%"),
            Field::choice(tr("位置"), &position_labels, 8),
            Field::number(tr("边距"), 0, 4096, 16, "px"),
            Field::text(""),
            Field::buttons(vec![
                Button::new("ok", tr("应用"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ],
    );
    form.focus_on(TEXT);
    let mut state = State {
        img: (pic.w as usize, pic.h as usize),
        text: Box::new(Text::new_gray()),
        mask: None,
        image: None,
        scaled: None,
        custom: DEFAULT_CUSTOM,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Watermark(state))
}

fn font_size(form: &Form) -> u32 {
    form.number(FONT_SIZE).clamp(4, 256) as u32
}

fn color(form: &Form, custom: u32) -> u32 {
    if form.selected(COLOR) == CUSTOM {
        custom
    } else {
        COLORS[form.selected(COLOR).min(COLORS.len() - 1)].1
    }
}

fn opacity(form: &Form) -> u8 {
    form.number(OPACITY).clamp(1, 100) as u8
}

fn position(form: &Form) -> WatermarkPos {
    POSITIONS[form.selected(POSITION).min(POSITIONS.len() - 1)].1
}

fn margin(form: &Form) -> i32 {
    form.number(MARGIN).clamp(0, 4096) as i32
}

fn scale(form: &Form) -> WatermarkScale {
    if form.selected(SCALE) == 0 {
        WatermarkScale::Original
    } else {
        WatermarkScale::WidthPercent(form.number(PERCENT).clamp(1, 400) as u32)
    }
}

impl State {
    fn in_image_mode(form: &Form) -> bool {
        form.selected(TYPE) == 1
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("ok") => {
                return match self.op(form) {
                    Some(op) => Outcome::Apply(op),
                    None => Outcome::Stay,
                }
            }
            // 面板自己不动：图片解码好了（或失败了）会另外送回来，见 [`State::image_loaded`]
            Event::Button("browse") => return Outcome::PickImage(None),
            Event::None | Event::Wheel { .. } | Event::PaletteSwap { .. } => {}
            Event::Button(_) => {}
            Event::Changed(_) => {}
        }
        if let Event::Changed(HEXC) = ev {
            // Lenient: only valid hex updates the custom color; half-typed input
            // leaves the last valid one in place.
            if let Some(parsed) = super::parse_hex_color(form.input(HEXC)) {
                self.custom = parsed;
            }
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 图片解码好了（或失败了）：名字是给人看的，位图是预乘 alpha 的第一帧。
    /// 路径这里用不上（编辑面板不记参数，见批量转换一侧的记忆），收下即丢。
    pub(super) fn image_loaded(
        &mut self,
        form: &mut Form,
        result: Result<(std::path::PathBuf, String, Bitmap), String>,
    ) {
        match result {
            Ok((_, name, bmp)) => {
                self.image = Some((name, bmp));
                self.scaled = None;
                self.refresh(form);
            }
            Err(why) => {
                self.image = None;
                self.scaled = None;
                form.set_text(NOTE, &why);
                form.set_enabled("ok", false);
            }
        }
    }

    /// 当前表单对应的编辑；空文字、没挑图或画不出字时没有。
    fn op(&mut self, form: &Form) -> Option<EditOp> {
        if Self::in_image_mode(form) {
            let (_, bmp) = self.image.clone()?;
            return Some(EditOp::ImageWatermark(ImageWatermark {
                mark: bmp,
                scale: scale(form),
                opacity: opacity(form),
                pos: position(form),
                margin: margin(form),
            }));
        }
        let mask = self.mask.clone()?;
        Some(EditOp::Watermark(TextWatermark {
            w: mask.w,
            h: mask.h,
            coverage: mask.coverage,
            color: color(form, self.custom),
            opacity: opacity(form),
            pos: position(form),
            margin: margin(form),
        }))
    }

    /// 按类型切换字段的显隐，重新栅格化文字，并按能不能应用更新状态行与按钮。
    fn refresh(&mut self, form: &mut Form) {
        let image_mode = Self::in_image_mode(form);
        form.set_field_hidden(TEXT, image_mode);
        form.set_field_hidden(FONT_SIZE, image_mode);
        form.set_field_hidden(COLOR, image_mode);
        form.set_field_hidden(HEXC, image_mode || form.selected(COLOR) != CUSTOM);
        form.set_field_hidden(BROWSE, !image_mode);
        form.set_field_hidden(SCALE, !image_mode);
        form.set_field_hidden(PERCENT, !image_mode || form.selected(SCALE) == 0);
        if image_mode {
            self.refresh_image_note(form);
            return;
        }
        self.mask = self
            .text
            .mask(
                &crate::ui::text::unescape_newlines(form.input(TEXT)),
                font_size(form),
            )
            .and_then(TextMask::trimmed);
        let has_text = form
            .input(TEXT)
            .chars()
            .any(|c| !c.is_control() && !c.is_whitespace());
        let note = if !has_text {
            tr("输入要写到图上的文字")
        } else if self.mask.is_none() {
            tr("没有可用的字体，文字画不出来")
        } else {
            tr("画面上是当前效果的预览")
        };
        form.set_text(NOTE, note);
        form.set_enabled("ok", self.mask.is_some());
    }

    /// 图片模式的状态行与“应用”：有没有能用的图。
    fn refresh_image_note(&mut self, form: &mut Form) {
        match &self.image {
            Some((name, bmp)) => {
                let note = tr_fmt!("{name}（{w}×{h}）", name = name, w = bmp.w, h = bmp.h);
                form.set_text(NOTE, &note);
                form.set_enabled("ok", true);
            }
            None => {
                form.set_text(NOTE, tr("用“选择图片…”挑一张图"));
                form.set_enabled("ok", false);
            }
        }
    }

    /// 图片模式预览用的缩放缓存：按首帧尺寸缩好；缩放方式或比例变了才重算。
    fn scaled_mark(&mut self, form: &Form) -> Option<&Bitmap> {
        let (_, bmp) = self.image.as_ref()?;
        let scale = scale(form);
        if !matches!(&self.scaled, Some((s, _)) if *s == scale) {
            let (w, h) = scaled_size_for(bmp, scale, self.img);
            let scaled = if (w, h) == (bmp.w, bmp.h) {
                bmp.clone()
            } else {
                bmp.resized(w, h, pikna_raster::Filter::Lanczos)
            };
            self.scaled = Some((scale, scaled));
        }
        Some(&self.scaled.as_ref()?.1)
    }

    /// 画面上的预览：按首帧尺寸定位，缩放用最近邻近似；最终像素由后台编辑逐帧合成。
    pub(super) fn paint(&mut self, c: &mut Canvas, view: &View, form: &Form) {
        if Self::in_image_mode(form) {
            self.paint_image(c, view, form);
            return;
        }
        let Some(mask) = &self.mask else { return };
        let (x, y) = watermark_offset(self.img, (mask.w, mask.h), position(form), margin(form));
        let zoom = view.zoom.max(0.01);
        let x0 = (view.ox + x as f64 * zoom).round() as i32;
        let y0 = (view.oy + y as f64 * zoom).round() as i32;
        let opaque = color(form, self.custom);
        let alpha = ((opaque >> 24) * u32::from(opacity(form)) + 50) / 100;
        let color = (opaque & 0x00FF_FFFF) | (alpha.min(255) << 24);
        if (zoom - 1.0).abs() < f64::EPSILON {
            c.blit_mask(x0, y0, mask.w, mask.h, &mask.coverage, color);
            return;
        }
        let sw = (mask.w as f64 * zoom).round().max(1.0) as i32;
        let sh = (mask.h as f64 * zoom).round().max(1.0) as i32;
        let (cx0, cy0) = (x0.max(0), y0.max(0));
        let (cx1, cy1) = ((x0 + sw).min(c.w as i32), (y0 + sh).min(c.h as i32));
        if cx0 >= cx1 || cy0 >= cy1 {
            return;
        }
        for sy in cy0..cy1 {
            let my = (((sy - y0) as f64 / zoom).floor() as usize).min(mask.h - 1);
            for sx in cx0..cx1 {
                let mx = (((sx - x0) as f64 / zoom).floor() as usize).min(mask.w - 1);
                let cov = mask.coverage[my * mask.w + mx] as u32;
                if cov != 0 {
                    let i = sy as usize * c.w + sx as usize;
                    c.buf[i] = blend(c.buf[i], color, cov);
                }
            }
        }
    }

    /// 图片水印的预览：缓存里按首帧尺寸缩好的预乘位图，乘上不透明度逐像素 source-over。
    fn paint_image(&mut self, c: &mut Canvas, view: &View, form: &Form) {
        let opacity = (u32::from(opacity(form)) * 255 + 50) / 100;
        let img = self.img;
        let pos = position(form);
        let margin = margin(form);
        let Some(mark) = self.scaled_mark(form) else {
            return;
        };
        let (mw, mh) = (mark.w, mark.h);
        let (x, y) = watermark_offset(img, (mw, mh), pos, margin);
        let zoom = view.zoom.max(0.01);
        let x0 = (view.ox + x as f64 * zoom).round() as i32;
        let y0 = (view.oy + y as f64 * zoom).round() as i32;
        let sw = (mw as f64 * zoom).round().max(1.0) as i32;
        let sh = (mh as f64 * zoom).round().max(1.0) as i32;
        let (cx0, cy0) = (x0.max(0), y0.max(0));
        let (cx1, cy1) = ((x0 + sw).min(c.w as i32), (y0 + sh).min(c.h as i32));
        if cx0 >= cx1 || cy0 >= cy1 {
            return;
        }
        for sy in cy0..cy1 {
            let my = (((sy - y0) as f64 / zoom).floor() as usize).min(mh - 1);
            for sx in cx0..cx1 {
                let mx = (((sx - x0) as f64 / zoom).floor() as usize).min(mw - 1);
                let s = mark.px[my * mw + mx];
                if s >> 24 == 0 {
                    continue;
                }
                let scaled = scale_premul(s, opacity);
                let i = sy as usize * c.w + sx as usize;
                c.buf[i] = over_premul(scaled, c.buf[i]);
            }
        }
    }
}

/// 图片水印在底图 `base` 上缩放后的尺寸（与 [`ImageWatermark::scaled_size`] 同一口径）。
fn scaled_size_for(bmp: &Bitmap, scale: WatermarkScale, base: (usize, usize)) -> (usize, usize) {
    match scale {
        WatermarkScale::Original => (bmp.w, bmp.h),
        WatermarkScale::WidthPercent(percent) => {
            let w = ((base.0 * percent.max(1) as usize + 50) / 100).max(1);
            let h = ((bmp.h * w + bmp.w / 2) / bmp.w.max(1)).max(1);
            (w, h)
        }
    }
}

/// 预乘像素再乘一层 0..=255 的透明度（与栅格里的 `scale_opacity` 同一算法）。
fn scale_premul(p: u32, opacity: u32) -> u32 {
    if opacity >= 255 {
        return p;
    }
    let ch = |sh: u32| (((p >> sh) & 0xFF) * opacity + 127) / 255;
    ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// 预乘的 `s` source-over 到画布像素 `d`（画布底是不透明的）上。
fn over_premul(s: u32, d: u32) -> u32 {
    let sa = s >> 24;
    if sa == 0 {
        return d;
    }
    if sa == 255 {
        return s;
    }
    let inv = 255 - sa;
    let ch = |sh: u32| (((s >> sh) & 0xFF) + (((d >> sh) & 0xFF) * inv + 127) / 255).min(255);
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

#[cfg(test)]
mod tests;
