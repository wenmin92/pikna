//! 批量转换面板：把当前文件夹（或压缩包）里的全部图像转成另一种格式，可以顺带缩小、
//! 保留或去掉 EXIF、色彩配置与说明（PNG 的作者、标题等文字块）；在后台多线程做，面板里看进度，随时能取消。
//!
//! 面板有三个阶段，各用一套表单：设置 → 进行中 → 完成。真正的转换在 [`crate::batch`]，
//! 本模块只管面板：把表单里的选择拼成一份 [`batch::Job`]，再把陆续到达的进展显示出来。
//! 弹出系统的“选择文件夹”对话框、开线程这类要碰窗口与作业系统的事，交给上一层（见 [`Outcome`]）。

use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use pikna_raster::{Bitmap, Filter, ImageWatermark, TextWatermark, WatermarkScale};

use super::explain::{self, Topic};
use super::{color_rows, jpeg_rows, watermark_rows, webp_rows};
use super::{Outcome, Tool};
use crate::batch::{self, Conflict, Pages, Pool, Summary, Target};
use crate::codec;
use crate::config::{ConvertPrefs, JpegPrefs, WatermarkPrefs};
use crate::convert::{Request, Step};
use crate::edit::{EditOp, MAX_SIDE};
use crate::encode::{Format, Options};
use crate::i18n::{n_, tr, tr_fmt, trn, Msg};
use crate::source::{self, Source};
use crate::ui::form::{Button, Event, Field, Fmt, Form, Role};
use crate::ui::text::{Text, TextMask};

// 设置阶段的表单里各字段的位置（第 0 个是顶上的说明）。
const FORMAT: usize = 1;
const QUALITY: usize = 2;
/// 质量以下连着三行 JPEG 选项（见 [`jpeg_rows`]）：这里是第一行。
const JPEG: usize = 3;
/// 再往下是 WebP 的无损开关（见 [`webp_rows`]）。
const WEBP: usize = JPEG + jpeg_rows::ROWS;
/// 再往下连着三行 PNG、GIF、BMP 的颜色选项（见 [`color_rows`]）：这里是第一行。
const COLORS: usize = WEBP + webp_rows::ROWS;
const SHRINK: usize = COLORS + color_rows::ROWS;
const LIMIT: usize = SHRINK + 1;
/// 再往下连着十三行水印选项（见 [`watermark_rows`]）：这里是第一行（「加水印」开关）。
const WM: usize = LIMIT + 1;
const META: usize = WM + watermark_rows::ROWS;
/// 去掉位置信息：跟着“保留元数据”一行。
const STRIP: usize = META + 1;
/// 页码框：文档（PDF、AI、多页 TIFF）转哪几页。
const PAGES: usize = STRIP + 1;
const CONFLICT: usize = PAGES + 1;
const TARGET: usize = CONFLICT + 1;
const NOTE: usize = TARGET + 1;
/// 指到（或选中）哪一项，就在这里讲它是做什么的（见 [`explain`]）；上面隔着一条线（`NOTE + 1`）。
const HELP: usize = NOTE + 2;

// 进行中阶段的表单里各字段的位置。
const RUN_TEXT: usize = 0;
const RUN_BAR: usize = 1;
const RUN_LAST: usize = 2;

/// 说明区固定占这么多行，面板的高度才不会随选项跳来跳去。
const NOTE_LINES: usize = 3;
/// 完成页最多列出几条失败的原因。
const MAX_FAILURES_SHOWN: usize = 3;
/// 路径放进说明区时最多占这么多个汉字宽。
const PATH_BUDGET: f32 = 17.0;
/// 页码框最多放多少个字符：写得再细（1,3,5-8,……）也够了。
const PAGES_CHARS: usize = 60;

/// 重名时怎么办：（选项上的字，对应的做法）。
const CONFLICTS: [(Msg, Conflict); 3] = [
    (n_("改名"), Conflict::Rename),
    (n_("覆盖"), Conflict::Overwrite),
    (n_("跳过"), Conflict::Skip),
];

/// 每次开始转换取一个新编号：后台交回的进展靠它认出是不是当前这一批的。
static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

/// 叫停开关：丢掉它（面板关了、程序要退出）就等于叫停，后台不会白白转下去。
struct Cancel(Arc<AtomicBool>);

impl Cancel {
    fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 进行中的一批。
struct Run {
    id: u64,
    cancel: Cancel,
    /// 要转的张数；排好计划之后以计划为准（输出已存在而跳过的不算）。
    total: usize,
    done: usize,
    failed: usize,
    /// 已经叫停，在等已开始的几张做完。
    stopping: bool,
    /// 最近做完的一张。
    last: String,
    /// 前几条失败：（名字，原因）。
    failures: Vec<(String, String)>,
    /// 序号最靠前的一份成功输出：完成后“打开输出位置”选中它。
    first_output: Option<(usize, PathBuf)>,
}

impl Run {
    fn record(&mut self, item: batch::Item) {
        self.done += 1;
        self.last = item.label();
        match item.result {
            Ok(converted) => {
                if self
                    .first_output
                    .as_ref()
                    .is_none_or(|(i, _)| item.index < *i)
                {
                    self.first_output = Some((item.index, converted.output));
                }
            }
            Err(why) => {
                self.failed += 1;
                if self.failures.len() < MAX_FAILURES_SHOWN {
                    self.failures.push((self.last.clone(), why));
                }
            }
        }
    }
}

enum Phase {
    Setup,
    Running(Run),
    /// 做完了；`reveal` 是可以在文件管理器里选中的一份输出。
    Finished {
        reveal: Option<PathBuf>,
    },
}

pub(super) struct State {
    sources: Vec<Source>,
    /// 这批图像是画廊里选出来的（不是整个文件夹）：面板顶上照实说“选中的”，不说“文件夹里的”。
    selection: bool,
    /// 这批图像来自压缩包。
    from_archive: bool,
    /// 当前图像有没有未保存的修改（它们不会带进转换，面板里提一句）。
    unsaved: bool,
    /// 这批里有没有分页的文档（按扩展名看：PDF、AI、TIFF）：没有的话页码框用不着，藏起来。
    paged: bool,
    /// 选“原格式”时，这批文件各自会存成什么格式（各一次，见 [`batch::native_format`]）：
    /// 面板据此只摆出用得上的选项——一批全是 PNG，就没有“质量”。
    native: Vec<Format>,
    /// 用户选定的输出文件夹。
    folder: Option<PathBuf>,
    /// “浏览…”从哪里开始：输入所在的文件夹。
    start_dir: Option<PathBuf>,
    phase: Phase,
    /// 文字水印的栅格化器（只用界面线程）：勾上水印、输入变化时把文字栅格化成蒙版，
    /// 位图字节随编辑操作进 job，后台的工作线程只合成、不碰字体。
    wm_text: Box<Text>,
    /// 当前输入栅格化并裁掉全透明边后的蒙版；空文字或没有字体时是 `None`。
    wm_mask: Option<TextMask>,
    /// 挑好并解码出来的图片水印：路径（记住参数、下次浏览的起点都要它）、给人看的名字与预乘位图。
    wm_image: Option<(PathBuf, String, Bitmap)>,
    /// 图片解码失败的原因（挑了但没能用）；没挑过时是 `None`。
    wm_image_error: Option<String>,
    /// 打开面板时要载回的上次那张图片水印：宿主在面板装好后启动后台解码（见
    /// [`Tool::watermark_reload`]），解码期间状态行说正在载入；结果回来（成或败）即清空。
    wm_reload: Option<PathBuf>,
}

/// 打开面板，转换 `sources` 里的全部图像；各选项先摆成 `prefs`（上次用的）。
pub(super) fn open(
    sources: Vec<Source>,
    unsaved: bool,
    selection: bool,
    prefs: &ConvertPrefs,
) -> Tool {
    let from_archive = matches!(sources.first(), Some(Source::Entry { .. }));
    let start_dir = sources
        .first()
        .and_then(|s| s.container().and_then(Path::parent))
        .map(Path::to_path_buf);
    let paged = sources
        .iter()
        .any(|s| s.ext().as_deref().is_some_and(codec::is_paged_ext));
    let mut native: Vec<Format> = Vec::new();
    for source in &sources {
        let format = batch::native_format(source);
        if !native.contains(&format) {
            native.push(format);
        }
    }
    let mut state = State {
        sources,
        selection,
        from_archive,
        unsaved,
        paged,
        native,
        // 上次选的输出文件夹还在才接着用
        folder: prefs.folder.clone().filter(|dir| dir.is_dir()),
        start_dir,
        phase: Phase::Setup,
        wm_text: Box::new(Text::new_gray()),
        wm_mask: None,
        wm_image: None,
        wm_image_error: None,
        // 勾着图片水印、上次记过路径：装好后由宿主载回；文字模式或没勾都不载
        wm_reload: prefs
            .watermark
            .image_path
            .clone()
            .filter(|_| prefs.watermark.on && prefs.watermark.image_mode),
    };
    let mut form = Form::new(tr("批量转换"), state.setup_fields(prefs));
    form.reserve_lines(HELP, explain::lines());
    state.refresh(&mut form);
    Tool::new(form, super::State::Convert(Box::new(state)))
}

/// 输出格式选项上的字：扩展名大写（`JPG`、`TIF`）。
pub(super) fn short_name(format: Format) -> String {
    format.exts()[0].to_uppercase()
}

/// 表单里选的输出格式；`None` 是“原格式”。
fn chosen_format(form: &Form) -> Option<Format> {
    match form.selected(FORMAT) {
        0 => None,
        k => Format::ALL.get(k - 1).copied(),
    }
}

/// 选了这个格式时要提醒的一句；没什么好提醒的就是空串。
pub(super) fn format_hint(format: Option<Format>) -> &'static str {
    match format.map(|f| f.exts()[0]) {
        None => tr("HEIC、RAW 等写不出的格式会改存成 PNG"),
        Some("jpg") => tr("JPG 不支持透明，透明处会垫上白色"),
        Some("gif") => tr("GIF 最多 256 色"),
        Some("bmp") => tr("BMP 不压缩，文件会很大"),
        Some(_) => "",
    }
}

/// 设置阶段表单里的第 `i` 个字段说的是哪一项（说明区讲它，见 [`explain`]）；没有说明的是 `None`。
fn topic_of(i: usize) -> Option<Topic> {
    match i {
        QUALITY => Some(Topic::Quality),
        SHRINK | LIMIT => Some(Topic::Shrink),
        META => Some(Topic::Metadata),
        STRIP => Some(Topic::Strip),
        _ if (JPEG..JPEG + jpeg_rows::ROWS).contains(&i) => jpeg_rows::topic(i - JPEG),
        WEBP => webp_rows::topic(),
        _ if (COLORS..COLORS + color_rows::ROWS).contains(&i) => color_rows::topic(i - COLORS),
        _ => None,
    }
}

/// JPEG 的质量与另外几项都还是默认的，没动过（藏起来的算没动：用户看不见，也就谈不上改过）。
fn jpeg_untouched(form: &Form) -> bool {
    let quality = form.slider(QUALITY).round() as u8;
    form.is_hidden(QUALITY)
        || (quality == Options::default().jpeg_quality
            && jpeg_rows::read(form, JPEG) == JpegPrefs::default())
}

/// 什么都没选：原格式、不缩小、还保留 EXIF、JPEG 与颜色的选项也没动、也没点名转哪几页——
/// 转出来和原来一样，没有意义。藏起来的选项（同要输出的格式无关）一概不算。
/// “去掉位置信息”勾着而且元数据真的会带走时，转出来就比原来少了位置，算得上一件事。
fn nothing_to_change(form: &Form) -> bool {
    let strip_counts = !form.is_hidden(STRIP) && form.checked(STRIP) && form.checked(META);
    chosen_format(form).is_none()
        && !watermark_rows::on(form, WM)
        && !form.checked(SHRINK)
        && (form.is_hidden(META) || form.checked(META))
        && !strip_counts
        && jpeg_untouched(form)
        && webp_rows::untouched(form, WEBP)
        && color_rows::untouched(form, COLORS)
        && form.input(PAGES).trim().is_empty()
}

/// 路径缩到大约 `budget` 个汉字宽以内：太长就丢掉开头、只留末尾几级，前面补“…”。
fn shorten(path: &Path, budget: f32) -> String {
    let width = |s: &str| -> f32 {
        s.chars()
            .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
            .sum()
    };
    let full = path.display().to_string();
    if width(&full) <= budget {
        return full;
    }
    let sep = MAIN_SEPARATOR;
    let parts: Vec<&str> = full.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    let mut tail = String::new();
    for part in parts.iter().rev() {
        let candidate = if tail.is_empty() {
            (*part).to_string()
        } else {
            format!("{part}{sep}{tail}")
        };
        if width(&format!("…{sep}{candidate}")) > budget {
            break;
        }
        tail = candidate;
    }
    if tail.is_empty() {
        // 连最后一级自己都放不下：留它的结尾
        let last = parts.last().copied().unwrap_or("");
        let mut kept: Vec<char> = Vec::new();
        for c in last.chars().rev() {
            kept.push(c);
            if width(&kept.iter().collect::<String>()) + 1.0 > budget {
                kept.pop();
                break;
            }
        }
        return format!("…{}", kept.iter().rev().collect::<String>());
    }
    format!("…{sep}{tail}")
}

/// 做完之后的总结，一行一条。
fn report(summary: &Summary, total: usize, failures: &[(String, String)]) -> String {
    let mut lines = Vec::new();
    if summary.cancelled {
        let left = total.saturating_sub(summary.ok + summary.failed);
        lines.push(tr_fmt!("已取消，还有 {left} 张没有转", left = left));
    }
    lines.push(if summary.failed > 0 {
        tr_fmt!(
            "成功 {ok} 张，失败 {failed} 张",
            ok = summary.ok,
            failed = summary.failed
        )
    } else {
        tr_fmt!("成功 {} 张", summary.ok)
    });
    if summary.skipped > 0 {
        lines.push(tr_fmt!("跳过 {} 张（输出已存在）", summary.skipped));
    }
    if summary.ok > 0 {
        let out = source::human_size(summary.output_bytes);
        lines.push(if summary.input_bytes > 0 {
            let pct = (summary.output_bytes as f64 * 100.0 / summary.input_bytes as f64).round();
            tr_fmt!(
                "大小 {summary} → {out}（{pct}%）",
                summary = source::human_size(summary.input_bytes),
                out = out,
                pct = format!("{:.0}", pct)
            )
        } else {
            tr_fmt!("输出共 {out}", out = out)
        });
    }
    if summary.over_limit > 0 {
        lines.push(tr_fmt!(
            "有 {} 张压到最低质量仍超出大小上限",
            summary.over_limit
        ));
    }
    for (name, why) in failures {
        lines.push(tr_fmt!("失败 {name}：{why}", name = name, why = why));
    }
    let hidden = summary.failed.saturating_sub(failures.len());
    if hidden > 0 {
        lines.push(tr_fmt!("……另有 {hidden} 张失败", hidden = hidden));
    }
    lines.join("\n")
}

impl State {
    fn setup_fields(&self, prefs: &ConvertPrefs) -> Vec<Field> {
        let mut formats = vec![tr("原格式").to_string()];
        formats.extend(Format::ALL.iter().map(|&f| short_name(f)));
        let formats: Vec<&str> = formats.iter().map(String::as_str).collect();
        let conflicts = CONFLICTS.map(|(label, _)| label.tr());
        // 上次选的格式；认不出（比如以后删掉了某个格式）就回到“原格式”
        let format = prefs
            .format
            .as_deref()
            .and_then(|ext| Format::ALL.iter().position(|f| f.exts().contains(&ext)))
            .map_or(0, |i| i + 1);
        // 选了“指定文件夹”却没有可用的文件夹，不如回到“原位置”
        let to_folder = usize::from(prefs.to_folder && self.folder.is_some());
        let mut fields = vec![
            Field::text(&self.about()),
            Field::choice("", &formats, format),
            Field::slider(
                tr("质量"),
                1.0,
                100.0,
                1.0,
                f64::from(prefs.quality),
                Fmt::Int,
            ),
        ];
        fields.extend(jpeg_rows::fields(&prefs.jpeg));
        fields.push(webp_rows::field(prefs.webp_lossless));
        fields.extend(color_rows::fields(&prefs.colors));
        fields.extend(
            [
                Field::check(tr("缩小大图"), prefs.shrink),
                Field::number(
                    tr("最长边"),
                    1,
                    MAX_SIDE as i64,
                    i64::from(prefs.limit).clamp(1, MAX_SIDE as i64),
                    "px",
                ),
            ]
            .into_iter()
            .chain(watermark_rows::fields(&prefs.watermark))
            .chain([
                Field::check(tr("保留 EXIF、色彩配置与说明"), prefs.keep_metadata),
                Field::check(tr("去掉位置信息"), prefs.strip_location),
            ]),
        );
        fields.extend([
            Field::input(tr("页码"), "", PAGES_CHARS)
                .with_hint(tr("默认只转第一页；如 3、2-5、all")),
            Field::choice(tr("重名时"), &conflicts, 0),
            Field::choice(tr("输出到"), &[tr("原位置"), tr("指定文件夹")], to_folder),
            Field::text(""),
            Field::Rule,
            Field::lead(""),
            Field::Gap,
            Field::buttons(vec![
                Button::new("browse", tr("浏览…"), Role::Normal),
                Button::new("start", tr("开始转换"), Role::Primary),
                Button::new("cancel", tr("取消"), Role::Cancel),
            ]),
        ]);
        fields
    }

    /// 面板顶上那句：要转的是什么、有多少。
    fn about(&self) -> String {
        let n = self.sources.len();
        if self.selection {
            // 画廊里选出来的：不是“某某文件夹里的全部”，照实说选中的
            return trn!(n, "转换选中的 {n} 张图像", n = n).to_string();
        }
        match self.sources.first() {
            None => tr("没有可转换的图像").to_string(),
            Some(Source::Entry { archive, .. }) => {
                trn!(
                    n,
                    "转换“{archive}”里的 {n} 页",
                    archive = source::file_name(archive),
                    n = n
                )
            }
            // 面板只对磁盘上的文件开（见 `Look::enabled`），这里只求说得过去
            Some(Source::Pasted(_)) => tr("转换剪贴板里的图像").to_string(),
            Some(page @ Source::Page { .. }) => tr_fmt!("转换 {}", page.label()),
            Some(Source::File(path)) => {
                let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
                let name = dir
                    .map(source::file_name)
                    .filter(|name| !name.is_empty())
                    .or_else(|| dir.map(|d| d.display().to_string()))
                    .unwrap_or_else(|| ".".to_string());
                trn!(n, "转换“{name}”里的 {n} 张图像", name = name, n = n)
            }
        }
    }

    /// 输出写到哪里的说明。
    fn destination(&self, form: &Form) -> String {
        if form.selected(TARGET) == 1 {
            match &self.folder {
                Some(dir) => tr_fmt!("输出到 {}", shorten(dir, PATH_BUDGET)),
                None => tr("输出到：还没选文件夹").to_string(),
            }
        } else if self.from_archive {
            tr("输出写进压缩包旁边的同名文件夹").to_string()
        } else {
            tr("输出写在各图像旁边").to_string()
        }
    }

    /// 页码框里写的：空着、或这批里没有分页的文档（框停用着），就是默认的只转第一页；写错了是 `Err`，附原因。
    fn pages(&self, form: &Form) -> Result<Pages, String> {
        let text = form.input(PAGES).trim();
        if !self.paged || text.is_empty() {
            return Ok(Pages::default());
        }
        Pages::parse(text)
    }

    /// 说明区的内容：该先看的在上面，凑足 [`NOTE_LINES`] 行。
    fn note(&self, form: &Form, format: Option<Format>) -> String {
        let mut lines: Vec<String> = Vec::new();
        match self.pages(form) {
            Err(why) => lines.push(tr_fmt!("页码：{why}", why = why)),
            Ok(pages) if pages != Pages::default() => {
                lines.push(tr("转出多页时，输出名是“文档名-页码”").to_string());
            }
            Ok(_) => {}
        }
        if watermark_rows::on(form, WM) && !self.watermark_ready(form) {
            let why = if watermark_rows::image_mode(form, WM) {
                tr("图片水印还没挑好图")
            } else if !watermark_rows::hex_valid(form, WM) {
                tr("自定义颜色要写六位十六进制")
            } else if self.wm_mask.is_none()
                && watermark_rows::text(form, WM)
                    .chars()
                    .any(|c| !c.is_control() && !c.is_whitespace())
            {
                tr("没有可用的字体，水印文字画不出来")
            } else {
                tr("水印文字还没写")
            };
            lines.push(why.to_string());
        }
        if nothing_to_change(form) {
            lines.push(tr("选一种输出格式，或缩小大图，或改画质选项").to_string());
        }
        lines.push(self.destination(form));
        if CONFLICTS[form.selected(CONFLICT).min(CONFLICTS.len() - 1)].1 == Conflict::Overwrite {
            lines.push(tr("注意：同名文件会被覆盖").to_string());
        } else if !format_hint(format).is_empty() {
            lines.push(format_hint(format).to_string());
        }
        if self.unsaved {
            lines.push(tr("当前图像未保存的修改不会带进转换").to_string());
        }
        lines.truncate(NOTE_LINES);
        // 补的是空格不是空串：空串会让这一行在表单里不占高度
        lines.resize(NOTE_LINES, " ".to_string());
        lines.join("\n")
    }

    /// 能不能开始：有东西要改，页码写得对，而且选了“指定文件夹”就得已经选好文件夹。
    fn ready(&self, form: &Form) -> bool {
        let missing_folder = form.selected(TARGET) == 1 && self.folder.is_none();
        !nothing_to_change(form)
            && !missing_folder
            && self.pages(form).is_ok()
            && self.watermark_ready(form)
    }

    /// 选了 `format`（`None` 是“原格式”）会写出哪些格式：选定的就是它；
    /// “原格式”是这批文件各自的格式，一个文件也没有时什么都有可能。
    fn outputs(&self, format: Option<Format>) -> Vec<Format> {
        match format {
            Some(format) => vec![format],
            None if self.native.is_empty() => Format::ALL.to_vec(),
            None => self.native.clone(),
        }
    }

    /// 按表单现在的选择刷新：哪些控件在、哪些有用、按钮能不能点、说明区写什么。
    ///
    /// 选项同要写出的格式无关的，藏起来（一批 PNG 转 PNG，就没有“质量”）；
    /// 要看别的选项才起作用的（最长边要先勾“缩小大图”，抖动要先减色），留着、灰着。
    fn refresh(&mut self, form: &mut Form) {
        watermark_rows::arrange(form, WM);
        self.refresh_watermark(form);
        let format = chosen_format(form);
        let outputs = self.outputs(format);
        let jpeg = outputs.contains(&Format::Jpeg);
        let webp = outputs.iter().any(|f| f.is_webp());
        webp_rows::show(form, WEBP, webp);
        let lossy_webp = webp && !webp_rows::read(form, WEBP);
        let avif = outputs.iter().any(|f| f.is_avif());
        form.set_field_hidden(QUALITY, !jpeg && !lossy_webp && !avif);
        jpeg_rows::show(form, JPEG, jpeg);
        color_rows::arrange(form, COLORS, &outputs);
        form.set_field_hidden(META, !outputs.iter().any(|f| f.keeps_metadata()));
        form.set_field_hidden(STRIP, !outputs.iter().any(|f| f.keeps_metadata()));
        form.set_field_enabled(STRIP, form.checked(META));
        form.set_field_enabled(LIMIT, form.checked(SHRINK));
        form.set_field_hidden(PAGES, !self.paged);
        form.set_enabled("browse", form.selected(TARGET) == 1);
        let ready = self.ready(form);
        form.set_enabled("start", ready);
        let note = self.note(form, format);
        form.set_text(NOTE, &note);
        explain::show(form, HELP, topic_of);
    }

    /// 水印一节的内容侧：文字模式把输入栅格化成蒙版（没字体或空文字是没有），
    /// 图片模式把解码到哪一步写进状态行。样式参数（颜色、不透明度……）套用时才读，不在此缓存。
    fn refresh_watermark(&mut self, form: &mut Form) {
        if !watermark_rows::on(form, WM) {
            return;
        }
        if watermark_rows::image_mode(form, WM) {
            let note = match (&self.wm_image, &self.wm_image_error, &self.wm_reload) {
                (Some((_, name, bmp)), _, _) => {
                    tr_fmt!("{name}（{w}×{h}）", name = name, w = bmp.w, h = bmp.h)
                }
                (None, Some(why), _) => why.clone(),
                (None, None, Some(_)) => tr("正在载入…").to_string(),
                (None, None, None) => tr("用“选择图片…”挑一张图").to_string(),
            };
            watermark_rows::set_note(form, WM, &note);
            return;
        }
        self.wm_mask = self
            .wm_text
            .mask(
                &crate::ui::text::unescape_newlines(watermark_rows::text(form, WM)),
                watermark_rows::font_size(form, WM),
            )
            .and_then(TextMask::trimmed);
    }

    /// 水印这一节能不能用：没勾不算事；文字模式要有非空文字且栅格化得出，图片模式要图已就位。
    fn watermark_ready(&self, form: &Form) -> bool {
        if !watermark_rows::on(form, WM) {
            return true;
        }
        if watermark_rows::image_mode(form, WM) {
            return self.wm_image.is_some();
        }
        let has_text = watermark_rows::text(form, WM)
            .chars()
            .any(|c| !c.is_control() && !c.is_whitespace());
        has_text && self.wm_mask.is_some() && watermark_rows::hex_valid(form, WM)
    }

    /// 水印这节拼出的编辑步骤（没有是没用上或还缺内容——`ready` 已经挡过，这里是双保险）。
    fn watermark_step(&self, form: &Form) -> Option<Step> {
        if !watermark_rows::on(form, WM) {
            return None;
        }
        if watermark_rows::image_mode(form, WM) {
            let (_, _, bmp) = self.wm_image.clone()?;
            return Some(Step::Edit(EditOp::ImageWatermark(ImageWatermark {
                mark: bmp,
                scale: watermark_rows::scale(form, WM),
                opacity: watermark_rows::opacity(form, WM),
                pos: watermark_rows::position(form, WM),
                margin: watermark_rows::margin(form, WM),
            })));
        }
        let mask = self.wm_mask.clone()?;
        Some(Step::Edit(EditOp::Watermark(TextWatermark {
            w: mask.w,
            h: mask.h,
            coverage: mask.coverage,
            color: watermark_rows::color(form, WM),
            opacity: watermark_rows::opacity(form, WM),
            pos: watermark_rows::position(form, WM),
            margin: watermark_rows::margin(form, WM),
        })))
    }

    /// 系统的图片对话框交回解码结果（见 [`super::Tool::image_loaded`]）。
    pub(super) fn image_loaded(
        &mut self,
        form: &mut Form,
        result: Result<(PathBuf, String, Bitmap), String>,
    ) {
        if !matches!(self.phase, Phase::Setup) {
            return;
        }
        // 不管是手动挑的还是打开面板时载回的，到达即不再算「正在载入」
        self.wm_reload = None;
        match result {
            Ok((path, name, bmp)) => {
                self.wm_image = Some((path, name, bmp));
                self.wm_image_error = None;
            }
            Err(why) => {
                self.wm_image = None;
                self.wm_image_error = Some(why);
            }
        }
        self.refresh(form);
    }

    /// 打开面板时要不要载回上次那张图片水印：宿主在面板装好后据此启动后台解码。
    pub(super) fn watermark_reload(&self) -> Option<PathBuf> {
        self.wm_reload.clone()
    }

    /// 浏览输出文件夹时从哪里开始。
    fn browse_start(&self) -> Option<PathBuf> {
        self.folder.clone().or_else(|| self.start_dir.clone())
    }

    /// 表单里的选择，记下来作为下次打开面板时的起点。
    fn prefs(&self, form: &Form) -> ConvertPrefs {
        ConvertPrefs {
            format: chosen_format(form).map(|f| f.exts()[0].to_string()),
            quality: form.slider(QUALITY).round().clamp(1.0, 100.0) as u8,
            webp_lossless: webp_rows::read(form, WEBP),
            jpeg: jpeg_rows::read(form, JPEG),
            colors: color_rows::read(form, COLORS),
            shrink: form.checked(SHRINK),
            limit: u32::try_from(form.number(LIMIT).clamp(1, MAX_SIDE as i64)).unwrap_or(1),
            keep_metadata: form.checked(META),
            strip_location: form.checked(STRIP),
            to_folder: form.selected(TARGET) == 1,
            folder: self.folder.clone(),
            watermark: WatermarkPrefs {
                on: watermark_rows::on(form, WM),
                image_mode: watermark_rows::image_mode(form, WM),
                text: watermark_rows::text(form, WM).to_string(),
                font_size: watermark_rows::font_size(form, WM),
                color: watermark_rows::color_index(form, WM),
                custom_color: watermark_rows::custom_color(form, WM),
                opacity: watermark_rows::opacity(form, WM),
                position: watermark_rows::position_index(form, WM),
                margin: watermark_rows::margin(form, WM),
                scale_percent: match watermark_rows::scale(form, WM) {
                    WatermarkScale::Original => 0,
                    WatermarkScale::WidthPercent(p) => p,
                },
                // 解码失败或还没挑都没有路径可记；文字模式下之前那张也留着，切回去还在
                image_path: self.wm_image.as_ref().map(|(p, _, _)| p.clone()),
            },
        }
    }

    /// 表单里的选择拼成一批要做的事。
    fn job(&self, form: &Form) -> batch::Job {
        // 先缩小后水印：宽度百分比按输出图的实际尺寸算，水印跟着成品走
        let mut steps = Vec::new();
        if form.checked(SHRINK) {
            steps.push(Step::Fit {
                max: usize::try_from(form.number(LIMIT)).unwrap_or(1).max(1),
                filter: Filter::Lanczos,
            });
        }
        steps.extend(self.watermark_step(form));
        let target = match (form.selected(TARGET), &self.folder) {
            (1, Some(dir)) => Target::Dir(dir.clone()),
            _ => Target::Beside,
        };
        let quality = form.slider(QUALITY).round().clamp(1.0, 100.0) as u8;
        let mut options = Options {
            jpeg_quality: quality,
            webp_quality: quality,
            webp_lossless: webp_rows::read(form, WEBP),
            #[cfg(feature = "avif-out")]
            avif_quality: quality,
            strip_location: form.checked(STRIP),
            ..Options::default()
        };
        jpeg_rows::read(form, JPEG).apply(&mut options);
        color_rows::read(form, COLORS).apply(&mut options);
        batch::Job {
            sources: self.sources.clone(),
            pages: self.pages(form).unwrap_or_default(),
            target,
            format: chosen_format(form),
            conflict: CONFLICTS[form.selected(CONFLICT).min(CONFLICTS.len() - 1)].1,
            request: Request {
                steps,
                options,
                keep_meta: form.checked(META),
                // 选了“覆盖”也留条后路：被顶替的旧文件进回收站
                recycle_old: true,
            },
            pool: Pool::automatic(true),
        }
    }

    /// 转换是不是正在后台进行。
    pub(super) fn running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    /// 叫停后台正在做的一批（程序要退出时先叫停，别让退出白等整批做完）。
    pub(super) fn cancel(&mut self) {
        if let Phase::Running(run) = &mut self.phase {
            run.cancel.stop();
            run.stopping = true;
        }
    }

    pub(super) fn on_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match self.phase {
            Phase::Setup => self.setup_event(form, ev),
            Phase::Running(_) => self.running_event(form, ev),
            Phase::Finished { .. } => self.finished_event(ev),
        }
    }

    fn setup_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            // 指针挪到别的选项上、Tab 换了焦点：没有值变，只是说明区要跟着换
            Event::None => {
                explain::show(form, HELP, topic_of);
                return Outcome::Stay;
            }
            Event::Cancel | Event::Button("cancel") => return Outcome::Close,
            Event::Button("browse") => return Outcome::PickFolder(self.browse_start()),
            Event::Button("wm-browse") => {
                // 挑过就从那张图的文件夹开始；没挑过由上一层回退到当前图的位置
                let start = self
                    .wm_image
                    .as_ref()
                    .and_then(|(p, _, _)| p.parent().map(Path::to_path_buf));
                return Outcome::PickImage(start);
            }
            Event::Button("start") => return self.start(form),
            // 刚改成“指定文件夹”而还没选过：马上让用户去选（选完之前，开始按钮先灰着）
            Event::Changed(TARGET) if form.selected(TARGET) == 1 && self.folder.is_none() => {
                self.refresh(form);
                return Outcome::PickFolder(self.browse_start());
            }
            Event::Button(_)
            | Event::Changed(_)
            | Event::Wheel { .. }
            | Event::PaletteSwap { .. } => {}
        }
        self.refresh(form);
        Outcome::Stay
    }

    /// 系统的文件夹对话框交回了结果（`None` 是取消）。
    pub(super) fn folder_picked(&mut self, form: &mut Form, picked: Option<PathBuf>) {
        if !matches!(self.phase, Phase::Setup) {
            return;
        }
        match picked {
            Some(dir) => {
                self.folder = Some(dir);
                form.set_selected(TARGET, 1);
            }
            // 取消：之前选过的还算数；一次都没选成，就退回“原位置”
            None if self.folder.is_none() => form.set_selected(TARGET, 0),
            None => {}
        }
        self.refresh(form);
    }

    /// 按下“开始转换”：换成进度页，请上一层在后台动手。
    fn start(&mut self, form: &mut Form) -> Outcome {
        if !self.ready(form) {
            return Outcome::Stay;
        }
        let job = self.job(form);
        let prefs = self.prefs(form);
        let id = NEXT_RUN.fetch_add(1, Ordering::Relaxed);
        let flag = Arc::new(AtomicBool::new(false));
        self.phase = Phase::Running(Run {
            id,
            cancel: Cancel(flag.clone()),
            total: self.sources.len(),
            done: 0,
            failed: 0,
            stopping: false,
            last: tr("正在准备…").to_string(),
            failures: Vec::new(),
            first_output: None,
        });
        form.replace(
            tr("正在转换"),
            vec![
                Field::text(""),
                Field::progress("0%"),
                Field::text(""),
                Field::Gap,
                Field::buttons(vec![Button::new("cancel", tr("取消转换"), Role::Cancel)]),
            ],
        );
        self.show_progress(form);
        Outcome::StartConvert {
            id,
            job: Box::new(job),
            cancel: flag,
            prefs,
        }
    }

    fn running_event(&mut self, form: &mut Form, ev: Event) -> Outcome {
        match ev {
            Event::Cancel | Event::Button("cancel") => {
                self.cancel();
                form.set_enabled("cancel", false);
                self.show_progress(form);
            }
            Event::None
            | Event::Changed(_)
            | Event::Button(_)
            | Event::Wheel { .. }
            | Event::PaletteSwap { .. } => {}
        }
        Outcome::Stay
    }

    fn finished_event(&self, ev: Event) -> Outcome {
        match ev {
            Event::Cancel | Event::Button("close") | Event::Button("cancel") => Outcome::Close,
            Event::Button("reveal") => match &self.phase {
                Phase::Finished { reveal: Some(path) } => Outcome::Reveal(path.clone()),
                Phase::Setup | Phase::Running(_) | Phase::Finished { reveal: None } => {
                    Outcome::Stay
                }
            },
            Event::None
            | Event::Changed(_)
            | Event::Button(_)
            | Event::Wheel { .. }
            | Event::PaletteSwap { .. } => Outcome::Stay,
        }
    }

    /// 后台交回一条进展。编号对不上（别的批、面板已经换了阶段）就不理，返回 `false`。
    pub(super) fn on_batch(&mut self, form: &mut Form, id: u64, event: batch::Event) -> bool {
        let Phase::Running(run) = &mut self.phase else {
            return false;
        };
        if run.id != id {
            return false;
        }
        match event {
            batch::Event::Planned { total } => {
                run.total = total;
                // 计划排完了，接下来是真在转：第一张做完之前，别还说“正在准备”
                run.last = tr("正在转换…").to_string();
            }
            batch::Event::Item(item) => run.record(item),
            batch::Event::Done(result) => {
                self.finish(form, result);
                return true;
            }
        }
        self.show_progress(form);
        true
    }

    /// 进度页显示最新的数字。
    fn show_progress(&self, form: &mut Form) {
        let Phase::Running(run) = &self.phase else {
            return;
        };
        let text = if run.stopping {
            tr("正在取消，等已开始的几张做完…").to_string()
        } else {
            if run.failed > 0 {
                tr_fmt!(
                    "已完成 {done} / {total}，失败 {failed}",
                    done = run.done,
                    total = run.total,
                    failed = run.failed
                )
            } else {
                tr_fmt!("已完成 {} / {}", run.done, run.total)
            }
        };
        let frac = if run.total == 0 {
            0.0
        } else {
            (run.done as f32 / run.total as f32).min(1.0)
        };
        form.set_text(RUN_TEXT, &text);
        form.set_progress(RUN_BAR, frac);
        form.set_text(RUN_BAR, &format!("{}%", (frac * 100.0).round()));
        form.set_text(RUN_LAST, &run.last);
    }

    /// 整批结束：换成总结页。
    fn finish(&mut self, form: &mut Form, result: Result<Summary, String>) {
        let run = match std::mem::replace(&mut self.phase, Phase::Setup) {
            Phase::Running(run) => run,
            other => {
                self.phase = other;
                return;
            }
        };
        let (title, text, reveal) = match result {
            Ok(summary) => {
                let title = if summary.cancelled {
                    tr("转换已取消")
                } else if summary.failed > 0 {
                    tr("转换完成，有失败")
                } else {
                    tr("转换完成")
                };
                let text = report(&summary, run.total, &run.failures);
                (title, text, run.first_output.map(|(_, path)| path))
            }
            Err(why) => (tr("无法转换"), why, None),
        };
        form.replace(
            title,
            vec![
                Field::text(&text),
                Field::Gap,
                Field::buttons(vec![
                    Button::new("reveal", tr("打开输出位置"), Role::Normal),
                    Button::new("close", tr("关闭"), Role::Primary),
                ]),
            ],
        );
        form.set_enabled("reveal", reveal.is_some());
        self.phase = Phase::Finished { reveal };
    }
}

#[cfg(test)]
mod tests;
