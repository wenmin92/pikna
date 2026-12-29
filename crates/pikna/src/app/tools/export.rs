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
use super::explain::{self, Topic};
use super::{color_rows, jpeg_rows, webp_rows};
use super::{Outcome, Tool};
use crate::config::{ColorPrefs, ExportPrefs, JpegPrefs};
use crate::encode::{self, Format, Measured, Options};
use crate::i18n::{tr, tr_fmt};
use crate::picture::Picture;
use crate::source::human_size;
use crate::ui::form::{Button, Event, Field, Fmt, Form, Role};

/// 格式选择在表单里的位置（第 0 行是图的尺寸说明）。
const FORMAT: usize = 1;

/// 格式以下各字段的位置。图若是只经过旋转、翻转的 JPEG（有 [`Picture::origin`]），
/// 格式下面多一行“无损保存”，后面的各项都往后挪一位。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Rows {
    lossless: Option<usize>,
    quality: usize,
    /// 质量以下连着的三行 JPEG 选项（见 [`jpeg_rows`]）：这里是第一行。
    jpeg: usize,
    /// 再往下是 WebP 的无损开关（见 [`webp_rows`]）。
    webp: usize,
    /// 再往下连着的三行 PNG、GIF、BMP 的颜色选项（见 [`color_rows`]）：这里是第一行。
    colors: usize,
    meta: usize,
    /// 去掉位置信息：跟着“保留元数据”，无损保存时也用得上（元数据原样带走）。
    strip: usize,
    /// 注释（文字框）：JPEG、PNG、GIF 装得下。
    comment: usize,
    preview: usize,
    size: usize,
    note: usize,
    /// 指到（或选中）哪一项，就在这里讲它是做什么的（见 [`explain`]）；上面隔着一条线（`note + 1`）。
    help: usize,
}

impl Rows {
    const fn new(lossless: bool) -> Rows {
        let first = if lossless { 3 } else { 2 };
        let webp = first + 1 + jpeg_rows::ROWS;
        let colors = webp + webp_rows::ROWS;
        let after = colors + color_rows::ROWS;
        Rows {
            lossless: if lossless { Some(2) } else { None },
            quality: first,
            jpeg: first + 1,
            webp,
            colors,
            meta: after,
            strip: after + 1,
            comment: after + 2,
            preview: after + 3,
            size: after + 4,
            note: after + 5,
            help: after + 7,
        }
    }

    /// 表单里的第 `i` 个字段说的是哪一项（说明区讲它，见 [`explain`]）；没有说明的是 `None`。
    fn topic_of(&self, i: usize) -> Option<Topic> {
        if Some(i) == self.lossless {
            Some(Topic::Lossless)
        } else if i == self.quality {
            Some(Topic::Quality)
        } else if (self.jpeg..self.jpeg + jpeg_rows::ROWS).contains(&i) {
            jpeg_rows::topic(i - self.jpeg)
        } else if i == self.webp {
            webp_rows::topic()
        } else if (self.colors..self.colors + color_rows::ROWS).contains(&i) {
            color_rows::topic(i - self.colors)
        } else if i == self.meta {
            Some(Topic::Metadata)
        } else if i == self.strip {
            Some(Topic::Strip)
        } else {
            None
        }
    }
}

/// 注释框最多放多少个字符。JPEG 的一个注释段至多 65533 字节，每个字符按最长的 4 字节算也装得下。
const COMMENT_CHARS: usize = 16_000;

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

/// 重新压缩成 JPEG 时用的参数：质量，加上质量以外的几项。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Squeeze {
    quality: u8,
    rest: JpegPrefs,
}

/// 存成 WebP 时用的参数：无损与否，有损时的质量。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct WebpSetup {
    lossless: bool,
    quality: u8,
}

/// 面板上与“存出来的文件”有关的全部选项；两份相同，量出来的结果就通用。
#[derive(Clone, PartialEq, Eq, Debug)]
struct Setup {
    format: Format,
    /// 只有重新压缩成 JPEG 才用得上；别的格式、无损保存时恒为 `None`，拖滑块也不必重新量。
    jpeg: Option<Squeeze>,
    /// 只有存成 WebP 才用得上。
    webp: Option<WebpSetup>,
    /// 只有存成 AVIF 才用得上：质量（速度面板上没有，用默认）。
    avif: Option<u8>,
    /// 只有存成 PNG、GIF、BMP 才用得上，而且只记用得上的几项（见 [`color_rows::used`]）。
    colors: Option<ColorPrefs>,
    /// 真会写进文件的：图里有 EXIF、色彩配置或（存成 PNG 时）别的文字块，格式装得下、而且勾了
    /// （无损保存另当别论，一律原样带走）。
    meta: bool,
    /// 写进文件的注释（格式装得下才有），规矩同 [`Options::comment`]：`Some` 是指定的（空串是不要），
    /// `None` 是不指定——无损保存时原文件里的原样留着，别的时候跟着元数据走。
    comment: Option<String>,
    /// 连“压缩之后的样子”一起量。
    preview: bool,
    /// 不重新压缩：回头读原 JPEG，在系数上重做旋转与翻转。
    lossless: bool,
}

impl Setup {
    /// 量出来的文件是同一个（要不要预览不影响文件本身）。
    fn same_file(&self, other: &Setup) -> bool {
        self.format == other.format
            && self.jpeg == other.jpeg
            && self.webp == other.webp
            && self.colors == other.colors
            && self.meta == other.meta
            && self.comment == other.comment
            && self.lossless == other.lossless
    }

    /// 存出来的画面会不会和现在看到的不同（才谈得上预览压缩之后的样子）。
    fn changes_pixels(&self, translucent: bool) -> bool {
        let mut opts = Options::default();
        if let Some(webp) = self.webp {
            opts.webp_lossless = webp.lossless;
        }
        if let Some(colors) = self.colors {
            colors.apply(&mut opts);
        }
        encode::changes_pixels(self.format, translucent, &opts)
    }

    /// 大小上限（字节）；没设、或者不是在重新压缩 JPEG 就是 `None`。
    fn limit(&self) -> Option<u64> {
        let mut opts = Options::default();
        self.jpeg?.rest.apply(&mut opts);
        opts.jpeg_max_bytes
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
    rows: Rows,
    /// 注释框打开时填的字（原图的注释，换行折成了空格、太长的截去了）。框里的字与它一样，
    /// 就是没动过——这时写进文件的是原图的注释原文，而不是这份删改过的。
    comment_shown: String,
    /// 打开时“无损保存”的偏好。下面那一项让勾选被自动取消时，用户的偏好不能跟着丢，所以单独记着。
    lossless_pref: bool,
    /// 无损保存没做成的原因（原文件被改动或移走、这种 JPEG 不支持无损处理……）。
    /// 有了它就不再堵死：取消勾选、停用这一项、改按重新压缩来存，并把原因告诉用户。
    lossless_broken: Option<String>,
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
    let (mut form, state) = build(pic, frame, default, original, prefs);
    state.refresh(&mut form);
    Tool::new(form, super::State::Export(Box::new(state)))
}

/// 不开面板、直接按记下的选项存时用的选择（覆盖保存）：和“打开面板、什么也不动、按‘保存…’”
/// 交出来的是同一份，格式取 `format`，别的照 `prefs`。
pub(in crate::app) fn remembered_choice(
    pic: Arc<Picture>,
    frame: usize,
    format: Format,
    prefs: &ExportPrefs,
) -> Choice {
    let (form, state) = build(pic, frame, format, None, prefs);
    state.choice(&form)
}

/// 面板的表单与它的状态；还没按选项刷新各控件的可用状态。
fn build(
    pic: Arc<Picture>,
    frame: usize,
    default: Format,
    original: Option<u64>,
    prefs: &ExportPrefs,
) -> (Form, State) {
    let names: Vec<String> = Format::ALL.iter().map(|&f| short_name(f)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let selected = Format::ALL.iter().position(|&f| f == default).unwrap_or(0);
    let rows = Rows::new(pic.origin.is_some());
    let mut fields = vec![
        Field::text(&about(&pic)),
        Field::choice("", &names, selected),
    ];
    if rows.lossless.is_some() {
        fields.push(Field::check(tr("无损保存（不重新压缩）"), prefs.lossless));
    }
    fields.push(Field::slider(
        tr("质量"),
        1.0,
        100.0,
        1.0,
        f64::from(prefs.quality),
        Fmt::Int,
    ));
    fields.extend(jpeg_rows::fields(&prefs.jpeg));
    fields.push(webp_rows::field(prefs.webp_lossless));
    fields.extend(color_rows::fields(&prefs.colors));
    fields.extend([
        Field::check(tr("保留 EXIF、色彩配置与说明"), prefs.keep_metadata),
        Field::check(tr("去掉位置信息"), prefs.strip_location),
        Field::input(
            tr("注释"),
            pic.meta.comment.as_deref().unwrap_or(""),
            COMMENT_CHARS,
        )
        .with_hint(tr("没有注释")),
        Field::check(tr("预览压缩后的画面"), prefs.preview),
        Field::lead(""),
        Field::text(""),
        Field::Rule,
        Field::lead(""),
        Field::Gap,
        Field::buttons(vec![
            Button::new("save", tr("保存…"), Role::Primary),
            Button::new("cancel", tr("取消"), Role::Cancel),
        ]),
    ]);
    let mut form = Form::new(tr("另存为"), fields);
    form.reserve_lines(rows.help, explain::lines());
    let state = State {
        translucent: pic.translucent(),
        rows,
        comment_shown: form.input(rows.comment).to_string(),
        lossless_pref: prefs.lossless,
        lossless_broken: None,
        pic,
        frame,
        original,
        running: None,
        done: None,
    };
    (form, state)
}

/// 面板顶上那句：图的尺寸，动画再加帧数，文档再加页数。
fn about(pic: &Picture) -> String {
    let (w, h) = (pic.w as usize, pic.h as usize);
    // 逐页渲染的文档只有眼前这一页，说明是第几页、共几页
    if let Some(doc) = pic.doc {
        return tr_fmt!(
            "{w} × {h} 像素 · 文档第 {doc} / {count} 页",
            doc = doc.index + 1,
            count = doc.count,
            w = w,
            h = h
        );
    }
    match (pic.frames.len(), pic.paged) {
        (1, _) => tr_fmt!("{w} × {h} 像素", w = w, h = h),
        (n, false) => tr_fmt!("{w} × {h} 像素 · {n} 帧动画", w = w, h = h, n = n),
        (n, true) => tr_fmt!("{w} × {h} 像素 · {n} 页文档", w = w, h = h, n = n),
    }
}

/// 表单里选的格式。
fn chosen_format(form: &Form) -> Format {
    Format::ALL[form.selected(FORMAT).min(Format::ALL.len() - 1)]
}

impl State {
    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            // 指针挪到别的选项上、Tab 换了焦点：没有值变，只是说明区要跟着换
            Event::None => {
                explain::show(form, self.rows.help, |i| self.rows.topic_of(i));
                return Outcome::Stay;
            }
            Event::Cancel | Event::Button("cancel") => return Outcome::Abandon,
            Event::Button("save") => return Outcome::SaveTo(self.choice(form)),
            Event::Button(_)
            | Event::Changed(_)
            | Event::Wheel { .. }
            | Event::PaletteSwap { .. } => {}
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 存成 `format`，这张图有没有元数据可带：EXIF 与色彩配置要这种格式装得下
    /// （[`Format::keeps_metadata`]）；PNG 还有作者、标题、描述这些别的文字块（[`Format::keeps_texts`]）。
    fn carries_meta(&self, format: Format) -> bool {
        let meta = &self.pic.meta;
        format.keeps_metadata()
            && (meta.exif.is_some()
                || meta.icc.is_some()
                || (format.keeps_texts() && !meta.texts.is_empty()))
    }

    /// 这次保存会不会走无损：有这一项、勾着、存成 JPEG、而且没出过岔子。
    fn lossless_on(&self, form: &Form, format: Format) -> bool {
        format == Format::Jpeg
            && self.lossless_broken.is_none()
            && self.rows.lossless.is_some_and(|row| form.checked(row))
    }

    /// 写进文件的注释（只有存成装得下注释的格式才有，见 [`Format::keeps_comment`]）。框里的字没动过，就带着原图的注释原文——
    /// 无损保存本来就原样留着，什么也不用说；重新压缩要明说，免得被“不保留 EXIF”一起丢了，
    /// 毕竟框里明明写着它。动过（包括删空）就以框里的为准，删空是不要注释。
    fn comment(&self, form: &Form, format: Format, lossless: bool) -> Option<String> {
        if !format.keeps_comment() {
            return None;
        }
        let text = form.input(self.rows.comment);
        if text != self.comment_shown {
            return Some(text.to_string());
        }
        if lossless {
            None
        } else {
            self.pic.meta.comment.clone()
        }
    }

    /// 表单当前的选项。
    fn setup(&self, form: &Form) -> Setup {
        let format = chosen_format(form);
        let rows = &self.rows;
        // 无损保存是原样改写原文件：质量、保不保留元数据、压缩之后的样子，都谈不上
        let lossless = self.lossless_on(form, format);
        let mut setup = Setup {
            format,
            jpeg: (format == Format::Jpeg && !lossless).then(|| Squeeze {
                quality: form.slider(rows.quality).round() as u8,
                rest: jpeg_rows::read(form, rows.jpeg),
            }),
            webp: (format.is_webp()).then(|| WebpSetup {
                lossless: webp_rows::read(form, rows.webp),
                quality: form.slider(rows.quality).round() as u8,
            }),
            avif: (format.is_avif() && !lossless).then(|| form.slider(rows.quality).round() as u8),
            colors: color_rows::used(color_rows::read(form, rows.colors), format),
            meta: !lossless && self.carries_meta(format) && form.checked(rows.meta),
            comment: self.comment(form, format, lossless),
            preview: false,
            lossless,
        };
        setup.preview =
            !lossless && setup.changes_pixels(self.translucent) && form.checked(rows.preview);
        setup
    }

    /// 这套选项对应的编码参数。
    fn options(&self, setup: &Setup) -> Options {
        let mut opts = Options {
            meta: setup.meta.then(|| self.pic.meta.clone()),
            lossless: setup.lossless,
            comment: setup.comment.clone(),
            ..Options::default()
        };
        if let Some(squeeze) = setup.jpeg {
            opts.jpeg_quality = squeeze.quality;
            squeeze.rest.apply(&mut opts);
        }
        if let Some(webp) = setup.webp {
            opts.webp_lossless = webp.lossless;
            opts.webp_quality = webp.quality;
        }
        #[cfg(feature = "avif-out")]
        if let Some(quality) = setup.avif {
            opts.avif_quality = quality;
        }
        if let Some(colors) = setup.colors {
            colors.apply(&mut opts);
        }
        opts
    }

    fn choice(&self, form: &Form) -> Choice {
        let setup = self.setup(form);
        let rows = &self.rows;
        // 勾选是被自动取消的（见 `lossless_broken`）就不算用户的选择，偏好原样留着
        let lossless = match rows.lossless {
            Some(row) if self.lossless_broken.is_none() => form.checked(row),
            _ => self.lossless_pref,
        };
        Choice {
            format: setup.format,
            opts: Options {
                strip_location: form.checked(rows.strip),
                ..self.options(&setup)
            },
            prefs: ExportPrefs {
                // 记表单上的原样，而不是按格式归一之后的：现在选了 PNG，JPG 的各项也该记着
                quality: form.slider(rows.quality).round() as u8,
                webp_lossless: webp_rows::read(form, rows.webp),
                jpeg: jpeg_rows::read(form, rows.jpeg),
                colors: color_rows::read(form, rows.colors),
                keep_metadata: form.checked(rows.meta),
                strip_location: form.checked(rows.strip),
                preview: form.checked(rows.preview),
                lossless,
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
        let estimate = Estimate {
            ticket,
            pic: self.pic.clone(),
            frame: self.frame,
            format: setup.format,
            opts: self.options(&setup),
            preview: setup.preview,
        };
        self.running = Some((ticket, setup));
        Some(estimate)
    }

    /// 后台量完了。不是在等的那一次（面板重开过）就不理，返回 `false`。
    pub(super) fn on_estimate(
        &mut self,
        form: &mut Form,
        ticket: u64,
        result: Result<Measured, String>,
    ) -> bool {
        if self.running.as_ref().map(|(running, _)| *running) != Some(ticket) {
            return false;
        }
        let Some((_, setup)) = self.running.take() else {
            return false;
        };
        match result {
            // 无损保存没做成：不堵死，取消勾选、改按重新压缩来存，并把原因告诉用户
            Err(why) if setup.lossless => {
                self.lossless_broken = Some(why);
                if let Some(row) = self.rows.lossless {
                    form.set_checked(row, false);
                }
            }
            result => self.done = Some(Done { setup, result }),
        }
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
        let rows = &self.rows;
        // 同选的格式无关的选项藏起来（存成 PNG 就没有“质量”）；
        // 要看别的选项才起作用的留着、灰着（无损保存时质量用不上，减色之前抖动用不上）
        let jpeg = format == Format::Jpeg;
        if let Some(row) = rows.lossless {
            form.set_field_hidden(row, !jpeg);
            form.set_field_enabled(row, self.lossless_broken.is_none());
        }
        // 无损保存时这几项都用不上（见 `setup`）：灰着，让人看得出
        let squeezing = jpeg && !setup.lossless;
        let webp = format.is_webp();
        let lossy_webp = setup.webp.is_some_and(|w| !w.lossless);
        webp_rows::show(form, rows.webp, webp);
        let avif = format.is_avif() && !setup.lossless;
        form.set_field_hidden(rows.quality, !jpeg && !lossy_webp && !avif);
        form.set_field_enabled(rows.quality, squeezing || lossy_webp || avif);
        jpeg_rows::show(form, rows.jpeg, jpeg);
        jpeg_rows::enable(form, rows.jpeg, squeezing);
        color_rows::arrange(form, rows.colors, &[format]);
        form.set_field_hidden(rows.meta, !format.keeps_metadata());
        form.set_field_enabled(rows.meta, self.carries_meta(format) && !setup.lossless);
        // 无损保存时元数据原样带走，“去掉位置信息”反而是唯一的把关，不能灰；
        // 不保留元数据时它无事可做，灰着让人看出这一层依赖
        form.set_field_hidden(rows.strip, !format.keeps_metadata());
        form.set_field_enabled(rows.strip, form.checked(rows.meta) || setup.lossless);
        // JPEG、PNG、GIF 有注释；JPEG 无损保存时也能改，只动那一段，画面不重新压缩
        form.set_field_hidden(rows.comment, !format.keeps_comment());
        form.set_field_enabled(
            rows.preview,
            setup.changes_pixels(self.translucent) && !setup.lossless,
        );
        let (size, failed) = self.size_text(&setup);
        form.set_text(rows.size, &size);
        form.set_text(rows.note, &self.note(&setup));
        explain::show(form, rows.help, |i| rows.topic_of(i));
        form.set_enabled("save", !failed);
    }

    /// 文件大小那两行；第二个值表示这种格式存不成。两行高度固定，免得面板跟着跳。
    fn size_text(&self, setup: &Setup) -> (String, bool) {
        match &self.done {
            Some(d) if d.setup.same_file(setup) => match &d.result {
                Ok(m) => (self.size_lines(m, setup.limit()), false),
                Err(why) => (tr_fmt!("存不成这种格式\n{why}", why = why), true),
            },
            _ => (tr("正在计算保存后的大小…\n ").to_string(), false),
        }
    }

    /// “保存后  214 KB”（设了大小上限时，后面跟着实际用的质量），第二行拿原文件比一比。
    fn size_lines(&self, measured: &Measured, limit: Option<u64>) -> String {
        let bytes = measured.bytes;
        let versus = match self.original.filter(|&o| o > 0) {
            Some(orig) => {
                let change = (bytes as f64 - orig as f64) / orig as f64 * 100.0;
                let o = human_size(orig);
                if change.abs() < 1.0 {
                    tr_fmt!("与原文件（{o}）差不多大", o = o)
                } else if change < 0.0 {
                    tr_fmt!(
                        "比原文件（{o}）小 {change}%",
                        change = format!("{:.0}", (-change).min(99.0)),
                        o = o
                    )
                } else {
                    tr_fmt!(
                        "比原文件（{o}）大 {change}%",
                        o = o,
                        change = format!("{:.0}", change)
                    )
                }
            }
            None => " ".to_string(),
        };
        // 设了上限，就让人知道为了不超它把质量压到了多少；压到最低还是超了也要说
        // 质量写在大小后面：三种情形各写成整句，不把括号当碎片接上去
        let bytes_text = human_size(bytes);
        match (measured.quality, limit) {
            (Some(q), Some(max)) if bytes > max => tr_fmt!(
                "保存后  {bytes}（质量 {q}，仍超出上限）\n{versus}",
                bytes = bytes_text,
                q = q,
                versus = versus
            ),
            (Some(q), _) => tr_fmt!(
                "保存后  {bytes}（质量 {q}）\n{versus}",
                bytes = bytes_text,
                q = q,
                versus = versus
            ),
            (None, _) => tr_fmt!(
                "保存后  {bytes}\n{versus}",
                bytes = bytes_text,
                versus = versus
            ),
        }
    }

    /// 底下的说明。有“无损保存”那一项的面板固定占两行（无损与否之间切换，面板不会跟着跳高低），
    /// 其余的只有一行。
    fn note(&self, setup: &Setup) -> String {
        if self.rows.lossless.is_none() {
            return self.format_note(setup);
        }
        let (first, second) = if setup.lossless {
            (
                tr("不重新压缩，EXIF 等原样保留").to_string(),
                self.cut_note(setup),
            )
        } else if let Some(why) = self
            .lossless_broken
            .as_ref()
            .filter(|_| setup.format == Format::Jpeg)
        {
            (tr("无法无损保存，已改为重新压缩").to_string(), why.clone())
        } else {
            (self.format_note(setup), String::new())
        };
        // 空行也要占着一行的高度
        let second = if second.is_empty() {
            " ".to_string()
        } else {
            second
        };
        let first = if first.is_empty() {
            " ".to_string()
        } else {
            first
        };
        format!("{first}\n{second}")
    }

    /// 无损保存为了不留破绽切掉了边：照实说，免得用户保存之后才发现图小了一圈。
    fn cut_note(&self, setup: &Setup) -> String {
        let cut = self
            .done
            .as_ref()
            .filter(|d| d.setup.same_file(setup))
            .and_then(|d| d.result.as_ref().ok())
            .and_then(|m| m.cut);
        match cut {
            Some((w, 0)) => tr_fmt!("为保持无损，宽会少 {w} 像素", w = w),
            Some((0, h)) => tr_fmt!("为保持无损，高会少 {h} 像素", h = h),
            Some((w, h)) => tr_fmt!("为保持无损，宽少 {w}、高少 {h} 像素", w = w, h = h),
            None => String::new(),
        }
    }

    /// 动画存成静态格式只会存一帧——这最该让人知道；其余是这种格式的提醒
    /// （图本来就不透明，就不拿“JPG 不支持透明”来打扰）。
    fn format_note(&self, setup: &Setup) -> String {
        let format = setup.format;
        if self.pic.paged {
            return tr_fmt!(
                "只保存当前这一页（第 {} 页）",
                self.pic.page_number(self.frame)
            );
        }
        if self.pic.animated() && !format.animated() {
            return tr_fmt!("只保存当前这一帧（第 {} 帧）", self.frame + 1);
        }
        if format == Format::Jpeg && !self.translucent {
            return String::new();
        }
        // PNG 减色之后只分得出“有颜色”与“全透明”：半透明的边缘要垫上底色
        if format == Format::Png && self.translucent && setup.colors.is_some_and(|c| c.colors != 0)
        {
            return tr("减色后，半透明处会垫上白色").to_string();
        }
        format_hint(Some(format)).to_string()
    }
}

#[cfg(test)]
mod tests;
