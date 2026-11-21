//! 另存为面板：选格式、调参数，保存之前就看到压缩之后的样子与真实的文件大小。
//!
//! 大小不是估的，是真编码一遍量出来的（和保存走同一条路，分毫不差）。量在后台做，
//! 同一时刻最多一次在跑：参数又变了，就等这一次回来再按最新的参数量一次——拖滑块时
//! 不会堆起一串作业，也用不着计时器。每次量带着编号，面板关了的旧结果直接丢掉。
//!
//! 面板自己不写盘：“保存…”交出选好的格式与参数，由 `app/save.rs` 弹出系统的保存对话框
//! 选位置、再开始写。面板在对话框弹出期间一直开着，对话框取消了还能接着调。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::convert::{format_hint, short_name};
use super::{Outcome, Tool};
use crate::config::ExportPrefs;
use crate::encode::{self, Format, Measured, Options};
use crate::picture::Picture;
use crate::source::human_size;
use crate::ui::form::{Button, Event, Field, Fmt, Form, Role};

// 表单里各字段的位置（第 0 行是图的尺寸说明）。
const FORMAT: usize = 1;
const QUALITY: usize = 2;
const META: usize = 3;
const PREVIEW: usize = 4;
const SIZE: usize = 5;
const NOTE: usize = 6;

/// 量的编号：全程序唯一，上一个面板留下的迟到结果不会被下一个面板当成自己的。
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

/// 要交给后台去量的一次。
pub(super) struct Estimate {
    pub(super) ticket: u64,
    pic: Arc<Picture>,
    frame: usize,
    format: Format,
    opts: Options,
    preview: bool,
}

impl Estimate {
    /// 量（在作业线程里调用；出了岔子由调用方兜）。
    pub(super) fn run(&self) -> Result<Measured, String> {
        encode::measure(&self.pic, self.frame, self.format, &self.opts, self.preview)
    }
}

/// 面板上选定的：存成什么格式、用什么参数。
pub(in crate::app) struct Choice {
    pub(in crate::app) format: Format,
    pub(in crate::app) opts: Options,
    /// 面板上各项的原样（记下来作下次打开的起点）。
    pub(in crate::app) prefs: ExportPrefs,
}

/// 面板上与“存出来的文件”有关的全部选项；两份相同，量出来的结果就通用。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Setup {
    format: Format,
    /// 只有 JPEG 用得上质量；别的格式恒为 `None`，拖滑块也不必重新量。
    quality: Option<u8>,
    /// 真会写进文件的：图里有 EXIF 或色彩配置、格式装得下、而且勾了。
    meta: bool,
    /// 连“压缩之后的样子”一起量。
    preview: bool,
}

impl Setup {
    /// 量出来的文件是同一个（要不要预览不影响文件本身）。
    fn same_file(&self, other: &Setup) -> bool {
        (self.format, self.quality, self.meta) == (other.format, other.quality, other.meta)
    }
}

/// 最近一次量完的结果：量的是哪套选项，量到了什么。
struct Done {
    setup: Setup,
    result: Result<Measured, String>,
}

pub(super) struct State {
    pic: Arc<Picture>,
    /// 动画存成静态格式时存的那一帧（面板开着期间动画停在这一帧）。
    frame: usize,
    /// 原文件的大小（知道的话拿来和新文件比一比）。
    original: Option<u64>,
    translucent: bool,
    has_meta: bool,
    /// 正在后台量的那一次：编号，以及量的是哪套选项。
    running: Option<(u64, Setup)>,
    done: Option<Done>,
}

/// 打开面板。`default` 是预选的格式，`original` 是原文件的大小。
pub(super) fn open(
    pic: Arc<Picture>,
    frame: usize,
    default: Format,
    original: Option<u64>,
    prefs: &ExportPrefs,
) -> Tool {
    let names: Vec<String> = Format::ALL.iter().map(|&f| short_name(f)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let selected = Format::ALL.iter().position(|&f| f == default).unwrap_or(0);
    let mut form = Form::new(
        "另存为",
        vec![
            Field::text(&about(&pic)),
            Field::choice("", &names, selected),
            Field::slider(
                "JPG 质量",
                1.0,
                100.0,
                1.0,
                f64::from(prefs.quality),
                Fmt::Int,
            ),
            Field::check("保留 EXIF 与色彩配置", prefs.keep_metadata),
            Field::check("预览压缩后的画面", prefs.preview),
            Field::lead(""),
            Field::text(""),
            Field::buttons(vec![
                Button::new("save", "保存…", Role::Primary),
                Button::new("cancel", "取消", Role::Cancel),
            ]),
        ],
    );
    let state = State {
        translucent: pic.translucent(),
        has_meta: pic.meta.exif.is_some() || pic.meta.icc.is_some(),
        pic,
        frame,
        original,
        running: None,
        done: None,
    };
    state.refresh(&mut form);
    Tool::new(form, super::State::Export(state))
}

/// 面板顶上那句：图的尺寸，动画再加帧数。
fn about(pic: &Picture) -> String {
    let (w, h) = (pic.w as usize, pic.h as usize);
    match pic.frames.len() {
        1 => format!("{w} × {h} 像素"),
        n => format!("{w} × {h} 像素 · {n} 帧动画"),
    }
}

/// 表单里选的格式。
fn chosen_format(form: &Form) -> Format {
    Format::ALL[form.selected(FORMAT).min(Format::ALL.len() - 1)]
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::None => return Outcome::Stay,
            Event::Cancel | Event::Button("cancel") => return Outcome::Abandon,
            Event::Button("save") => return Outcome::SaveTo(self.choice(form)),
            Event::Button(_) | Event::Changed(_) => {}
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 表单当前的选项。
    fn setup(&self, form: &Form) -> Setup {
        let format = chosen_format(form);
        Setup {
            format,
            quality: (format == Format::Jpeg).then(|| form.slider(QUALITY).round() as u8),
            meta: self.has_meta && format.keeps_metadata() && form.checked(META),
            preview: encode::changes_pixels(format, self.translucent) && form.checked(PREVIEW),
        }
    }

    /// 这套选项对应的编码参数。
    fn options(&self, setup: &Setup) -> Options {
        let default = Options::default();
        Options {
            jpeg_quality: setup.quality.unwrap_or(default.jpeg_quality),
            meta: setup.meta.then(|| self.pic.meta.clone()),
            ..default
        }
    }

    fn choice(&self, form: &Form) -> Choice {
        let setup = self.setup(form);
        Choice {
            format: setup.format,
            opts: self.options(&setup),
            prefs: ExportPrefs {
                // 记表单上的原样，而不是按格式归一之后的：现在选了 PNG，JPG 质量也该记着
                quality: form.slider(QUALITY).round() as u8,
                keep_metadata: form.checked(META),
                preview: form.checked(PREVIEW),
            },
        }
    }

    /// 已有的结果能不能直接拿来用（不必再量）。
    fn satisfied(&self, want: &Setup) -> bool {
        self.done
            .as_ref()
            .is_some_and(|d| d.setup.same_file(want) && (!want.preview || d.setup.preview))
    }

    /// 该量的话领一个要去后台做的活（并记下它在跑）；已经有一个在跑、或结果已经够用就没有。
    /// 在跑的那次回来之后会再问一遍，那时的选项若又变了，就按最新的量。
    pub(super) fn next_estimate(&mut self, form: &Form) -> Option<Estimate> {
        if self.running.is_some() {
            return None;
        }
        let setup = self.setup(form);
        if self.satisfied(&setup) {
            return None;
        }
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        self.running = Some((ticket, setup));
        Some(Estimate {
            ticket,
            pic: self.pic.clone(),
            frame: self.frame,
            format: setup.format,
            opts: self.options(&setup),
            preview: setup.preview,
        })
    }

    /// 后台量完了。不是在等的那一次（面板重开过）就不理，返回 `false`。
    pub(super) fn on_estimate(
        &mut self,
        form: &mut Form,
        ticket: u64,
        result: Result<Measured, String>,
    ) -> bool {
        let Some((running, setup)) = self.running else {
            return false;
        };
        if running != ticket {
            return false;
        }
        self.running = None;
        self.done = Some(Done { setup, result });
        self.refresh(form);
        true
    }

    /// 画面上该显示的“压缩之后的样子”。选项刚变、新的结果还没回来时先接着显示上一次的
    /// （免得画面在原图与预览之间来回跳），但换了格式的话旧的就不对了。
    pub(super) fn preview(&self, form: &Form) -> Option<&Picture> {
        let setup = self.setup(form);
        let done = self.done.as_ref()?;
        if !setup.preview || done.setup.format != setup.format {
            return None;
        }
        done.result.as_ref().ok()?.preview.as_ref()
    }

    /// 按当前选项刷新各控件的可用状态与两处说明。
    fn refresh(&self, form: &mut Form) {
        let setup = self.setup(form);
        let format = setup.format;
        form.set_field_enabled(QUALITY, format == Format::Jpeg);
        form.set_field_enabled(META, self.has_meta && format.keeps_metadata());
        form.set_field_enabled(PREVIEW, encode::changes_pixels(format, self.translucent));
        let (size, failed) = self.size_text(&setup);
        form.set_text(SIZE, &size);
        form.set_text(NOTE, &self.note(format));
        form.set_enabled("save", !failed);
    }

    /// 文件大小那两行；第二个值表示这种格式存不成。两行高度固定，免得面板跟着跳。
    fn size_text(&self, setup: &Setup) -> (String, bool) {
        match &self.done {
            Some(d) if d.setup.same_file(setup) => match &d.result {
                Ok(m) => (self.size_lines(m.bytes), false),
                Err(why) => (format!("存不成这种格式\n{why}"), true),
            },
            _ => ("正在计算保存后的大小…\n ".to_string(), false),
        }
    }

    /// “保存后  214 KB”，第二行拿原文件比一比。
    fn size_lines(&self, bytes: u64) -> String {
        let versus = match self.original.filter(|&o| o > 0) {
            Some(orig) => {
                let change = (bytes as f64 - orig as f64) / orig as f64 * 100.0;
                let o = human_size(orig);
                if change.abs() < 1.0 {
                    format!("与原文件（{o}）差不多大")
                } else if change < 0.0 {
                    format!("比原文件（{o}）小 {:.0}%", (-change).min(99.0))
                } else {
                    format!("比原文件（{o}）大 {change:.0}%")
                }
            }
            None => " ".to_string(),
        };
        format!("保存后  {}\n{versus}", human_size(bytes))
    }

    /// 底下那一句：动画存成静态格式只会存一帧——这最该让人知道；其余是这种格式的提醒
    /// （图本来就不透明，就不拿“JPG 不支持透明”来打扰）。
    fn note(&self, format: Format) -> String {
        if self.pic.animated() && !format.animated() {
            return format!("只保存当前这一帧（第 {} 帧）", self.frame + 1);
        }
        if format == Format::Jpeg && !self.translucent {
            return String::new();
        }
        format_hint(Some(format)).to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use imago_raster::Bitmap;

    use super::*;
    use crate::codec::{Decoded, Frame};
    use crate::meta::testkit::icc_profile;
    use crate::meta::Metadata;
    use crate::picture;
    use crate::ui::form::{Key, Mods};

    /// 图的尺寸说明那一行。
    const ABOUT: usize = 0;

    fn jpeg() -> usize {
        Format::ALL.iter().position(|&f| f == Format::Jpeg).unwrap()
    }

    fn png() -> usize {
        Format::ALL.iter().position(|&f| f == Format::Png).unwrap()
    }

    fn bmp() -> usize {
        Format::ALL.iter().position(|&f| f == Format::Bmp).unwrap()
    }

    /// 一张带 EXIF 与色彩配置的图。
    fn tagged(w: usize, h: usize) -> Arc<Picture> {
        let mut pic = picture::blank(w, h);
        pic.meta = Arc::new(Metadata {
            exif: Some(vec![1, 2, 3]),
            icc: Some(icc_profile(b"RGB ", 300, 5)),
        });
        Arc::new(pic)
    }

    fn open_with(pic: Arc<Picture>, default: Format, original: Option<u64>) -> Tool {
        open(pic, 0, default, original, &ExportPrefs::default())
    }

    fn state_of(tool: &Tool) -> &State {
        match &tool.state {
            super::super::State::Export(s) => s,
            _ => panic!("不是另存为面板"),
        }
    }

    /// 选一个格式并通知面板。
    fn choose(tool: &mut Tool, index: usize) -> Outcome {
        tool.form.set_selected(FORMAT, index);
        tool.on_event(Event::Changed(FORMAT))
    }

    fn set_quality(tool: &mut Tool, q: f64) {
        tool.form.set_slider(QUALITY, q);
        tool.on_event(Event::Changed(QUALITY));
    }

    fn text(tool: &Tool, field: usize) -> String {
        match tool.form.field(field) {
            Some(Field::Text(t) | Field::Lead(t)) => t.clone(),
            _ => panic!("第 {field} 项不是说明文字"),
        }
    }

    /// 向面板要活。
    fn ask(tool: &mut Tool) -> Option<Estimate> {
        match &mut tool.state {
            super::super::State::Export(s) => s.next_estimate(&tool.form),
            _ => None,
        }
    }

    /// 把后台的结果交给面板。
    fn answer(tool: &mut Tool, ticket: u64, result: Result<Measured, String>) -> bool {
        match &mut tool.state {
            super::super::State::Export(s) => s.on_estimate(&mut tool.form, ticket, result),
            _ => false,
        }
    }

    fn sized(bytes: u64) -> Result<Measured, String> {
        Ok(Measured {
            bytes,
            preview: None,
        })
    }

    #[test]
    fn opens_on_the_chosen_format_with_the_remembered_options() {
        let prefs = ExportPrefs {
            quality: 61,
            keep_metadata: false,
            preview: false,
        };
        let tool = open(tagged(40, 30), 0, Format::Jpeg, None, &prefs);
        assert_eq!(chosen_format(&tool.form), Format::Jpeg);
        assert_eq!(tool.form.slider(QUALITY), 61.0);
        assert!(!tool.form.checked(META));
        assert!(!tool.form.checked(PREVIEW));
        assert_eq!(text(&tool, ABOUT), "40 × 30 像素");
        assert_eq!(tool.form.title(), "另存为");
    }

    #[test]
    fn the_quality_slider_is_only_for_jpeg() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        assert!(tool.form.field_enabled(QUALITY));
        choose(&mut tool, png());
        assert!(!tool.form.field_enabled(QUALITY));
        choose(&mut tool, jpeg());
        assert!(tool.form.field_enabled(QUALITY));
    }

    #[test]
    fn metadata_can_be_kept_only_where_the_format_and_the_picture_allow() {
        let mut tool = open_with(tagged(40, 30), Format::Png, None);
        assert!(tool.form.field_enabled(META));
        choose(&mut tool, bmp());
        assert!(!tool.form.field_enabled(META), "BMP 装不下");
        // 图本身没有 EXIF 与配置文件：JPEG 也没什么可保留的
        let mut bare = open_with(Arc::new(picture::blank(40, 30)), Format::Png, None);
        assert!(!bare.form.field_enabled(META));
        choose(&mut bare, jpeg());
        assert!(!bare.form.field_enabled(META));
    }

    #[test]
    fn the_preview_option_only_matters_when_the_picture_would_change() {
        let mut tool = open_with(tagged(40, 30), Format::Png, None);
        assert!(!tool.form.field_enabled(PREVIEW), "PNG 一个像素都不变");
        choose(&mut tool, jpeg());
        assert!(tool.form.field_enabled(PREVIEW));
        // BMP 对不透明的图原样保存，对带透明的图要垫背景色
        choose(&mut tool, bmp());
        assert!(!tool.form.field_enabled(PREVIEW));
        let translucent = Arc::new(Picture::from_decoded(Decoded::of(
            vec![Frame {
                bmp: Bitmap::from_argb(4, 4, vec![0x8040_4040; 16], false),
                delay: Duration::ZERO,
            }],
            "TEST",
            None,
        )));
        let mut tool = open_with(translucent, Format::Bmp, None);
        assert!(tool.form.field_enabled(PREVIEW));
        choose(&mut tool, png());
        assert!(!tool.form.field_enabled(PREVIEW));
    }

    #[test]
    fn the_transparency_warning_only_shows_for_pictures_that_have_transparency() {
        let mut opaque = open_with(tagged(40, 30), Format::Jpeg, None);
        assert_eq!(text(&opaque, NOTE), "", "不透明的图不必提醒");
        choose(&mut opaque, bmp());
        assert!(text(&opaque, NOTE).contains("BMP"), "别的格式的提醒照旧");
        let translucent = Arc::new(Picture::from_decoded(Decoded::of(
            vec![Frame {
                bmp: Bitmap::from_argb(4, 4, vec![0x8040_4040; 16], false),
                delay: Duration::ZERO,
            }],
            "TEST",
            None,
        )));
        let tool = open_with(translucent, Format::Jpeg, None);
        assert!(text(&tool, NOTE).contains("透明"));
    }

    #[test]
    fn it_asks_for_a_measurement_right_away_and_only_one_at_a_time() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        assert!(text(&tool, SIZE).contains("正在计算"));
        let first = ask(&mut tool).expect("一打开就要量");
        assert!(ask(&mut tool).is_none(), "上一次还没回来，不再开新的");
        // 等待期间选项变了，也不另开作业
        set_quality(&mut tool, 30.0);
        assert!(ask(&mut tool).is_none());
        // 回来的结果对应的是旧选项，不能当成现在的
        assert!(answer(&mut tool, first.ticket, sized(5000)));
        assert!(
            text(&tool, SIZE).contains("正在计算"),
            "质量变了，旧结果不算数"
        );
        // 之后按最新的选项再量一次
        let second = ask(&mut tool).expect("选项变过，要再量");
        assert_ne!(second.ticket, first.ticket);
        assert_eq!(second.opts.jpeg_quality, 30);
        assert!(ask(&mut tool).is_none());
    }

    #[test]
    fn an_old_ticket_or_a_stray_result_is_ignored() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        // 还没开始量就来了结果
        assert!(!answer(&mut tool, 1, sized(1)));
        let est = ask(&mut tool).unwrap();
        assert!(!answer(&mut tool, est.ticket + 1000, sized(1)));
        assert!(state_of(&tool).running.is_some(), "等的那一次还在等");
        assert!(answer(&mut tool, est.ticket, sized(1234)));
        // 同一个结果不会生效两次
        assert!(!answer(&mut tool, est.ticket, sized(9)));
    }

    #[test]
    fn tickets_are_never_reused_across_panels() {
        let mut a = open_with(tagged(8, 8), Format::Png, None);
        let mut b = open_with(tagged(8, 8), Format::Png, None);
        let (ta, tb) = (ask(&mut a).unwrap().ticket, ask(&mut b).unwrap().ticket);
        assert_ne!(ta, tb);
        assert!(!answer(&mut a, tb, sized(1)), "别的面板的结果不是我的");
    }

    #[test]
    fn the_exact_size_is_shown_and_compared_with_the_original() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, Some(1_000_000));
        let est = ask(&mut tool).unwrap();
        answer(&mut tool, est.ticket, sized(250_000));
        let shown = text(&tool, SIZE);
        assert!(
            shown.starts_with(&format!("保存后  {}", human_size(250_000))),
            "{shown}"
        );
        assert!(shown.contains("小 75%"), "{shown}");
        assert!(shown.contains(&human_size(1_000_000)), "{shown}");
        assert_eq!(tool.form.button_enabled("save"), Some(true));
    }

    #[test]
    fn a_bigger_or_equal_file_is_said_so() {
        let case = |bytes: u64| {
            let mut tool = open_with(tagged(40, 30), Format::Png, Some(1000));
            let est = ask(&mut tool).unwrap();
            answer(&mut tool, est.ticket, sized(bytes));
            text(&tool, SIZE)
        };
        assert!(case(3400).contains("大 240%"), "{}", case(3400));
        assert!(case(1004).contains("差不多大"), "{}", case(1004));
        // 压到几乎没有也不说“小 100%”
        assert!(case(1).contains("小 99%"), "{}", case(1));
    }

    #[test]
    fn without_an_original_size_there_is_nothing_to_compare() {
        let mut tool = open_with(tagged(40, 30), Format::Png, None);
        let est = ask(&mut tool).unwrap();
        answer(&mut tool, est.ticket, sized(2048));
        let shown = text(&tool, SIZE);
        assert!(!shown.contains("原文件"), "{shown}");
        // 两行高度不变：面板不会因为有没有对比而跳动
        assert_eq!(shown.lines().count(), 2);
        assert_eq!(text(&tool, SIZE).lines().count(), 2);
    }

    #[test]
    fn a_format_that_cannot_hold_the_picture_blocks_saving_and_says_why() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        let est = ask(&mut tool).unwrap();
        answer(&mut tool, est.ticket, Err("JPEG 最大 65535×65535".into()));
        let shown = text(&tool, SIZE);
        assert!(
            shown.contains("存不成") && shown.contains("65535"),
            "{shown}"
        );
        assert_eq!(tool.form.button_enabled("save"), Some(false));
        // 换一种格式就好了（新的结果回来之前保存键先放开）
        choose(&mut tool, png());
        assert_eq!(tool.form.button_enabled("save"), Some(true));
    }

    #[test]
    fn changes_that_leave_the_file_alone_need_no_new_measurement() {
        let mut tool = open_with(tagged(40, 30), Format::Png, None);
        let est = ask(&mut tool).unwrap();
        answer(&mut tool, est.ticket, sized(100));
        // PNG 没有质量可调：拖滑块不改变文件
        set_quality(&mut tool, 20.0);
        assert!(ask(&mut tool).is_none());
        // 换回 PNG 不必重量；换到别的格式才要
        choose(&mut tool, jpeg());
        assert!(ask(&mut tool).is_some());
    }

    fn toggle_preview(tool: &mut Tool, on: bool) {
        tool.form.set_checked(PREVIEW, on);
        tool.on_event(Event::Changed(PREVIEW));
    }

    #[test]
    fn switching_the_preview_on_measures_again_only_if_there_is_none_yet() {
        let prefs = ExportPrefs {
            preview: false,
            ..ExportPrefs::default()
        };
        let mut tool = open(tagged(40, 30), 0, Format::Jpeg, None, &prefs);
        let est = ask(&mut tool).unwrap();
        assert!(!est.preview, "上次关着预览，这次就不解码");
        answer(&mut tool, est.ticket, sized(100));
        // 打开预览：手头没有预览，要量一遍把它补上
        toggle_preview(&mut tool, true);
        let again = ask(&mut tool).expect("要补预览");
        assert!(again.preview);
        let lossy = Ok(Measured {
            bytes: 100,
            preview: Some(picture::blank(40, 30)),
        });
        answer(&mut tool, again.ticket, lossy);
        // 有了预览之后，开开关关都不用再量
        toggle_preview(&mut tool, false);
        assert!(ask(&mut tool).is_none());
        toggle_preview(&mut tool, true);
        assert!(ask(&mut tool).is_none());
        assert!(state_of(&tool).preview(&tool.form).is_some());
    }

    #[test]
    fn the_preview_picture_follows_the_format_and_the_switch() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        let est = ask(&mut tool).unwrap();
        let lossy = Ok(Measured {
            bytes: 10,
            preview: Some(picture::blank(40, 30)),
        });
        assert!(answer(&mut tool, est.ticket, lossy));
        let has_preview = |tool: &Tool| state_of(tool).preview(&tool.form).is_some();
        assert!(has_preview(&tool));
        // 质量刚变、新结果没回来：接着显示上一次的
        set_quality(&mut tool, 40.0);
        assert!(has_preview(&tool));
        // 关掉预览 → 看原图
        tool.form.set_checked(PREVIEW, false);
        tool.on_event(Event::Changed(PREVIEW));
        assert!(!has_preview(&tool));
        tool.form.set_checked(PREVIEW, true);
        tool.on_event(Event::Changed(PREVIEW));
        assert!(has_preview(&tool));
        // 换了格式：旧格式的预览不能留在画面上
        choose(&mut tool, png());
        assert!(!has_preview(&tool));
    }

    #[test]
    fn saving_hands_over_the_format_the_options_and_the_prefs() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        set_quality(&mut tool, 72.0);
        let Outcome::SaveTo(choice) = tool.on_event(Event::Button("save")) else {
            panic!("应该交出选择");
        };
        assert_eq!(choice.format, Format::Jpeg);
        assert_eq!(choice.opts.jpeg_quality, 72);
        let meta = choice.opts.meta.expect("勾着保留，图里也有");
        assert_eq!(meta.exif, Some(vec![1, 2, 3]));
        assert_eq!(
            choice.prefs,
            ExportPrefs {
                quality: 72,
                keep_metadata: true,
                preview: true
            }
        );
    }

    #[test]
    fn metadata_is_not_handed_over_when_unchecked_or_unsupported() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        tool.form.set_checked(META, false);
        let Outcome::SaveTo(unchecked) = tool.on_event(Event::Button("save")) else {
            panic!("应该交出选择");
        };
        assert!(unchecked.opts.meta.is_none());
        assert!(!unchecked.prefs.keep_metadata, "记下“不保留”");
        // 勾着、但 BMP 装不下：不交；记下的还是勾着
        let mut tool = open_with(tagged(40, 30), Format::Bmp, None);
        let Outcome::SaveTo(bmp) = tool.on_event(Event::Button("save")) else {
            panic!("应该交出选择");
        };
        assert!(bmp.opts.meta.is_none());
        assert!(bmp.prefs.keep_metadata);
    }

    #[test]
    fn the_jpeg_quality_is_remembered_even_when_saving_as_something_else() {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
        set_quality(&mut tool, 33.0);
        choose(&mut tool, png());
        let Outcome::SaveTo(choice) = tool.on_event(Event::Button("save")) else {
            panic!("应该交出选择");
        };
        assert_eq!(choice.format, Format::Png);
        assert_eq!(choice.prefs.quality, 33);
    }

    #[test]
    fn cancel_and_escape_both_abandon_the_save() {
        let mut tool = open_with(tagged(40, 30), Format::Png, None);
        assert!(matches!(
            tool.on_event(Event::Button("cancel")),
            Outcome::Abandon
        ));
        let ev = tool.form.key(Key::Escape, Mods { shift: false });
        assert!(matches!(tool.on_event(ev), Outcome::Abandon));
    }

    #[test]
    fn enter_saves_without_touching_the_mouse() {
        let mut tool = open_with(tagged(40, 30), Format::Png, None);
        let ev = tool.form.key(Key::Enter, Mods { shift: false });
        assert!(matches!(tool.on_event(ev), Outcome::SaveTo(_)));
    }

    #[test]
    fn animations_say_which_frame_is_saved_unless_the_format_keeps_them_all() {
        let frame = |argb: u32| Frame {
            bmp: Bitmap::from_argb(6, 4, vec![argb; 24], true),
            delay: Duration::from_millis(50),
        };
        let anim = Arc::new(Picture::from_decoded(Decoded::of(
            vec![frame(0xFFFF0000), frame(0xFF00FF00), frame(0xFF0000FF)],
            "TEST",
            None,
        )));
        let mut tool = open(anim, 1, Format::Png, None, &ExportPrefs::default());
        assert_eq!(text(&tool, ABOUT), "6 × 4 像素 · 3 帧动画");
        assert_eq!(text(&tool, NOTE), "只保存当前这一帧（第 2 帧）");
        #[cfg(feature = "gif")]
        {
            let gif = Format::ALL.iter().position(|&f| f == Format::Gif).unwrap();
            choose(&mut tool, gif);
            assert!(!text(&tool, NOTE).contains("这一帧"));
            // 量的是整段动画
            let est = ask(&mut tool).unwrap();
            let measured = est.run().unwrap();
            assert_eq!(measured.preview.unwrap().frames.len(), 3);
        }
        #[cfg(not(feature = "gif"))]
        let _ = &mut tool;
    }

    #[test]
    fn a_real_measurement_matches_what_saving_writes() {
        let pic = tagged(64, 48);
        let mut tool = open_with(pic.clone(), Format::Jpeg, None);
        set_quality(&mut tool, 55.0);
        let est = ask(&mut tool).unwrap();
        let measured = est.run().unwrap();
        let Outcome::SaveTo(choice) = tool.on_event(Event::Button("save")) else {
            panic!("应该交出选择");
        };
        let written = encode::encode_picture(&pic, 0, choice.format, &choice.opts).unwrap();
        assert_eq!(measured.bytes, written.len() as u64);
        assert!(answer(&mut tool, est.ticket, Ok(measured)));
        assert!(text(&tool, SIZE).contains(&human_size(written.len() as u64)));
    }
}
