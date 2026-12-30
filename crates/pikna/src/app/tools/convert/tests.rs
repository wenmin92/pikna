use std::fs;
use std::sync::Mutex;
use std::time::Duration;

use pikna_raster::Bitmap;

use self::Row::{Gone, Grey, Live};
use super::super::watermark_rows as wr;
use super::*;
use crate::batch::Converted;
use crate::config::ColorPrefs;
use crate::convert::Done;
use crate::encode::{self, Frame, PngLevel, Sampling};
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::ui::form::{Key, Mods, Progress};

/// 假想的输入文件夹（不必真的存在）。
fn photos() -> PathBuf {
    std::env::temp_dir().join("pikna-convert-ui-photos")
}

fn sources(names: &[&str]) -> Vec<Source> {
    names
        .iter()
        .map(|n| Source::file(photos().join(n)))
        .collect()
}

fn panel(names: &[&str]) -> Tool {
    open(sources(names), false, false, &ConvertPrefs::default())
}

fn text_of(tool: &Tool, i: usize) -> String {
    match tool.form.field(i) {
        Some(Field::Text(t) | Field::Lead(t)) => t.clone(),
        other => panic!("第 {i} 个字段不是文字：{other:?}"),
    }
}

fn progress(tool: &Tool) -> Progress {
    match tool.form.field(RUN_BAR) {
        Some(Field::Progress(p)) => p.clone(),
        other => panic!("进度条丢了：{other:?}"),
    }
}

/// 按一个键，并把表单给出的事件交给面板。
fn press(tool: &mut Tool, key: Key) -> Outcome {
    let ev = tool.form.key(key, Mods::default());
    tool.on_event(ev)
}

fn click(tool: &mut Tool, id: &'static str) -> Outcome {
    tool.on_event(Event::Button(id))
}

fn stays(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Stay)
}

/// 把选项改成 `k`，并像表单那样报告“这个字段变了”。
fn choose(tool: &mut Tool, field: usize, k: usize) -> Outcome {
    tool.form.set_selected(field, k);
    tool.on_event(Event::Changed(field))
}

fn tick(tool: &mut Tool, field: usize, on: bool) {
    tool.form.set_checked(field, on);
    assert!(stays(&tool.on_event(Event::Changed(field))));
}

fn choose_format(tool: &mut Tool, ext: &str) {
    let k = Format::ALL
        .iter()
        .position(|f| f.exts()[0] == ext)
        .expect("这个构建里没有这种格式")
        + 1;
    assert!(stays(&choose(tool, FORMAT, k)));
}

/// 面板要求从哪里开始浏览文件夹。
fn picked_start(outcome: Outcome) -> Option<PathBuf> {
    match outcome {
        Outcome::PickFolder(start) => start,
        Outcome::PickImage(_)
        | Outcome::Stay
        | Outcome::Close
        | Outcome::Apply(_)
        | Outcome::StartConvert { .. }
        | Outcome::Reveal(_)
        | Outcome::SaveTo(_)
        | Outcome::Abandon
        | Outcome::Discard
        | Outcome::NudgeCursor(_, _)
        | Outcome::Rename { .. }
        | Outcome::BatchRename(_)
        | Outcome::BatchUndo
        | Outcome::Change(_)
        | Outcome::Defaults(_)
        | Outcome::CopyText { .. }
        | Outcome::SaveText(_)
        | Outcome::Pin(_)
        | Outcome::CopyBitmap(_)
        | Outcome::PinScene { .. }
        | Outcome::SaveAnnotated
        | Outcome::Goto(_)
        | Outcome::Run(_) => panic!("应当去选文件夹"),
    }
}

fn started(outcome: Outcome) -> (u64, batch::Job, Arc<AtomicBool>) {
    let (id, job, cancel, _prefs) = started_with_prefs(outcome);
    (id, job, cancel)
}

/// 同上，连同要记给下次用的选项。
fn started_with_prefs(outcome: Outcome) -> (u64, batch::Job, Arc<AtomicBool>, ConvertPrefs) {
    match outcome {
        Outcome::StartConvert {
            id,
            job,
            cancel,
            prefs,
        } => (id, *job, cancel, prefs),
        Outcome::Stay
        | Outcome::Close
        | Outcome::Apply(_)
        | Outcome::PickFolder(_)
        | Outcome::PickImage(_)
        | Outcome::Reveal(_)
        | Outcome::SaveTo(_)
        | Outcome::Abandon
        | Outcome::Discard
        | Outcome::NudgeCursor(_, _)
        | Outcome::Rename { .. }
        | Outcome::BatchRename(_)
        | Outcome::BatchUndo
        | Outcome::Change(_)
        | Outcome::Defaults(_)
        | Outcome::CopyText { .. }
        | Outcome::SaveText(_)
        | Outcome::Pin(_)
        | Outcome::CopyBitmap(_)
        | Outcome::PinScene { .. }
        | Outcome::SaveAnnotated
        | Outcome::Goto(_)
        | Outcome::Run(_) => panic!("应当开始转换"),
    }
}

fn revealed(outcome: Outcome) -> PathBuf {
    match outcome {
        Outcome::Reveal(path) => path,
        Outcome::Stay
        | Outcome::Close
        | Outcome::Apply(_)
        | Outcome::PickFolder(_)
        | Outcome::PickImage(_)
        | Outcome::StartConvert { .. }
        | Outcome::SaveTo(_)
        | Outcome::Abandon
        | Outcome::Discard
        | Outcome::NudgeCursor(_, _)
        | Outcome::Rename { .. }
        | Outcome::BatchRename(_)
        | Outcome::BatchUndo
        | Outcome::Change(_)
        | Outcome::Defaults(_)
        | Outcome::CopyText { .. }
        | Outcome::SaveText(_)
        | Outcome::Pin(_)
        | Outcome::CopyBitmap(_)
        | Outcome::PinScene { .. }
        | Outcome::SaveAnnotated
        | Outcome::Goto(_)
        | Outcome::Run(_) => panic!("应当去文件管理器里选中"),
    }
}

/// 选好 JPG 并开始转换。
fn start_jpg(names: &[&str]) -> (Tool, u64, Arc<AtomicBool>) {
    let mut tool = panel(names);
    choose_format(&mut tool, "jpg");
    let (id, _job, cancel) = started(press(&mut tool, Key::Enter));
    (tool, id, cancel)
}

fn item(index: usize, name: &str, result: Result<&str, &str>) -> batch::Item {
    batch::Item {
        index,
        source: Source::file(photos().join(name)),
        page: None,
        result: match result {
            Ok(output) => Ok(Converted {
                output: photos().join(output),
                done: Done {
                    from: (4, 4),
                    to: (4, 4),
                    bytes: 10,
                    over_limit: false,
                },
                input_bytes: 20,
            }),
            Err(why) => Err(why.to_string()),
        },
    }
}

fn planned(total: usize) -> batch::Event {
    batch::Event::Planned { total }
}

fn done(summary: Summary) -> batch::Event {
    batch::Event::Done(Ok(summary))
}

fn write_png(path: &Path, w: usize, h: usize, seed: u32) {
    let px = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            0xFF00_0000 | ((x * 7 + seed * 31) & 0xFF) << 16 | ((y * 5 + seed) & 0xFF) << 8
        })
        .collect();
    let bmp = Bitmap::from_argb(w, h, px, true);
    let frame = Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    };
    fs::write(
        path,
        encode::encode(&[frame], Format::Png, &Options::default()).unwrap(),
    )
    .unwrap();
}

#[test]
fn opens_asking_for_a_choice_before_anything_can_start() {
    let mut tool = panel(&["a.png", "b.png", "c.png"]);
    assert_eq!(tool.form.title(), "批量转换");
    let about = text_of(&tool, 0);
    assert!(
        about.contains("pikna-convert-ui-photos") && about.contains("3 张图像"),
        "{about}"
    );
    // 默认：原格式、不缩小、保留 EXIF、重名改名、输出在原位置
    assert_eq!(tool.form.selected(FORMAT), 0);
    assert_eq!(tool.form.slider(QUALITY), 90.0);
    assert!(!tool.form.checked(SHRINK));
    assert_eq!(tool.form.number(LIMIT), 2048);
    assert!(tool.form.checked(META));
    assert_eq!(tool.form.selected(CONFLICT), 0);
    assert_eq!(tool.form.selected(TARGET), 0);
    // 什么都没选：开始不了，回车不起作用，说明里告诉用户该做什么
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    assert!(stays(&press(&mut tool, Key::Enter)));
    assert!(text_of(&tool, NOTE).contains("选一种输出格式"));
    // “浏览…”只在要指定文件夹时有用
    assert_eq!(tool.form.button_enabled("browse"), Some(false));
}

#[test]
fn a_format_makes_it_ready_and_the_job_follows_the_form() {
    let mut tool = panel(&["a.png", "b.png"]);
    choose_format(&mut tool, "jpg");
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    assert!(text_of(&tool, NOTE).contains("透明"), "要提醒 JPG 没有透明");
    let (id, job, cancel) = started(press(&mut tool, Key::Enter));
    assert!(id > 0);
    assert_eq!(job.sources, sources(&["a.png", "b.png"]));
    assert_eq!(job.format, Some(Format::Jpeg));
    assert_eq!(job.conflict, Conflict::Rename);
    assert_eq!(job.target, Target::Beside);
    assert!(job.request.steps.is_empty());
    assert!(job.request.keep_meta);
    assert_eq!(job.request.options.jpeg_quality, 90);
    assert!(
        job.pool.gentle && job.pool.workers >= 1,
        "窗口里转换要让着界面"
    );
    assert!(!cancel.load(Ordering::Relaxed));
    assert!(tool.converting());
    assert_eq!(tool.form.title(), "正在转换");
}

#[test]
fn every_option_reaches_the_job() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    tick(&mut tool, SHRINK, true);
    tool.form.set_number(LIMIT, 1024);
    tick(&mut tool, META, false);
    choose(&mut tool, CONFLICT, 2);
    tool.form.set_slider(QUALITY, 55.0);
    let (_, job, _) = started(click(&mut tool, "start"));
    assert_eq!(job.format, Some(Format::Png));
    assert_eq!(
        job.request.steps,
        vec![Step::Fit {
            max: 1024,
            filter: Filter::Lanczos
        }]
    );
    assert!(!job.request.keep_meta);
    assert_eq!(job.conflict, Conflict::Skip);
    assert_eq!(job.request.options.jpeg_quality, 55);
    assert!(!job.request.options.strip_location, "没勾就不进参数");
}

#[test]
fn the_original_format_is_left_to_each_input() {
    let mut tool = panel(&["a.png"]);
    choose(&mut tool, CONFLICT, 1);
    tick(&mut tool, SHRINK, true);
    let (_, job, _) = started(click(&mut tool, "start"));
    assert_eq!(job.format, None);
    assert_eq!(job.conflict, Conflict::Overwrite);
}

#[cfg(feature = "webp")]
#[test]
fn webp_can_be_lossy_and_then_quality_applies() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "webp");
    assert!(!tool.form.is_hidden(WEBP) && tool.form.checked(WEBP));
    assert!(tool.form.is_hidden(QUALITY), "默认无损 WebP，没有质量");
    tick(&mut tool, WEBP, false);
    assert!(!tool.form.is_hidden(QUALITY));
    tool.form.set_slider(QUALITY, 61.0);
    let (_, job, _) = started(click(&mut tool, "start"));
    assert!(!job.request.options.webp_lossless);
    assert_eq!(job.request.options.webp_quality, 61);
    // 这张勾选也是“动过”：哪怕别的一样没改，转成有损 WebP 也不是白转
}

#[cfg(feature = "avif-out")]
#[test]
fn avif_shows_quality_and_passes_it_to_the_job() {
    let mut tool = panel(&["a.png"]);
    assert!(tool.form.is_hidden(QUALITY), "png 没有质量行");
    choose_format(&mut tool, "avif");
    assert!(!tool.form.is_hidden(QUALITY), "AVIF 应该有质量行");
    tool.form.set_slider(QUALITY, 72.0);
    let (_, job, _) = started(click(&mut tool, "start"));
    assert_eq!(job.request.options.avif_quality, 72);
    assert_eq!(job.format, Some(Format::Avif));
}

#[test]
fn quality_is_there_only_for_jpeg_and_the_limit_only_works_when_shrinking() {
    // 一批 PNG，原格式还是 PNG：没有“质量”
    let mut tool = panel(&["a.png"]);
    assert!(tool.form.is_hidden(QUALITY));
    // 里头有 JPEG：质量在；选了别的格式就藏起来，选回 JPG 又在
    let mut mixed = panel(&["a.png", "b.jpg"]);
    assert!(!mixed.form.is_hidden(QUALITY));
    choose_format(&mut mixed, "png");
    assert!(mixed.form.is_hidden(QUALITY));
    choose_format(&mut mixed, "jpg");
    assert!(!mixed.form.is_hidden(QUALITY));
    // 最长边要先勾“缩小大图”才起作用：它同格式无关，所以一直在，只是没勾时灰着
    assert!(!tool.form.is_hidden(LIMIT) && !tool.form.field_enabled(LIMIT));
    tick(&mut tool, SHRINK, true);
    assert!(tool.form.field_enabled(LIMIT));
    tick(&mut tool, SHRINK, false);
    assert!(!tool.form.field_enabled(LIMIT));
}

#[test]
fn the_original_format_shows_what_this_batch_will_be_written_as() {
    // 没有文件：什么格式都有可能，该有的都在
    let empty = panel(&[]);
    assert!(!empty.form.is_hidden(QUALITY) && !empty.form.is_hidden(COLORS));
    assert!(!empty.form.is_hidden(META));
    // 写不出的格式（RAW、HEIC）改存成 PNG：照 PNG 的来，没有 JPEG 的选项
    let raw = panel(&["a.cr2", "b.heic"]);
    assert!(raw.form.is_hidden(QUALITY) && !raw.form.is_hidden(COLORS));
    // 全是 BMP、GIF：它们装不下 EXIF，“保留 EXIF”就不必摆着
    let plain = panel(&["a.bmp"]);
    assert!(plain.form.is_hidden(META));
    // 混着有能装的（JPEG）：在
    let mixed = panel(&["a.bmp", "b.jpg"]);
    assert!(!mixed.form.is_hidden(META));
}

#[test]
fn what_is_out_of_sight_does_not_light_up_start() {
    // 上次为一批 JPEG 调过的质量与采样，留在记下的选项里；这回是一批 PNG，面板里看不到它们，
    // 也就不能让“开始转换”亮起来（否则点下去只是把每张 PNG 原样重存一遍，还看不出为什么）
    let prefs = ConvertPrefs {
        quality: 70,
        jpeg: JpegPrefs {
            progressive: true,
            ..JpegPrefs::default()
        },
        ..ConvertPrefs::default()
    };
    let pngs = open(sources(&["a.png"]), false, false, &prefs);
    assert!(pngs.form.is_hidden(QUALITY));
    assert_eq!(pngs.form.button_enabled("start"), Some(false));
    // 这回的一批里有 JPEG：它们在眼前，算动过的
    let jpegs = open(sources(&["a.jpg"]), false, false, &prefs);
    assert!(!jpegs.form.is_hidden(QUALITY));
    assert_eq!(jpegs.form.button_enabled("start"), Some(true));
    // 去掉 EXIF 同理：BMP 装不下，勾不勾都一样
    let keep_off = ConvertPrefs {
        keep_metadata: false,
        ..ConvertPrefs::default()
    };
    let bmps = open(sources(&["a.bmp"]), false, false, &keep_off);
    assert!(bmps.form.is_hidden(META));
    assert_eq!(bmps.form.button_enabled("start"), Some(false));
    let pngs = open(sources(&["a.png"]), false, false, &keep_off);
    assert_eq!(pngs.form.button_enabled("start"), Some(true));
}

#[test]
fn shrinking_or_dropping_exif_alone_is_enough_to_start() {
    let mut tool = panel(&["a.png"]);
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    // 单勾“去掉位置信息”也算有事可做（转出来少了位置）
    tick(&mut tool, STRIP, true);
    assert_eq!(
        tool.form.button_enabled("start"),
        Some(true),
        "原格式 + 去掉位置信息"
    );
    tick(&mut tool, STRIP, false);
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    tick(&mut tool, META, false);
    assert_eq!(
        tool.form.button_enabled("start"),
        Some(true),
        "原格式 + 去掉 EXIF"
    );
    tick(&mut tool, META, true);
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    tick(&mut tool, SHRINK, true);
    assert_eq!(
        tool.form.button_enabled("start"),
        Some(true),
        "原格式 + 缩小"
    );
}

#[test]
fn picking_a_folder_asks_once_and_a_cancelled_first_try_goes_back() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    // 改成“指定文件夹”：马上去选，从输入所在的文件夹开始
    let start = picked_start(choose(&mut tool, TARGET, 1));
    assert_eq!(start, Some(photos()));
    // 在对话框里取消：一次都没选成，退回“原位置”
    tool.folder_picked(None);
    assert_eq!(tool.form.selected(TARGET), 0);
    assert_eq!(tool.form.button_enabled("browse"), Some(false));
    // 再来一次，这回选定了
    picked_start(choose(&mut tool, TARGET, 1));
    let out = photos().join("out");
    tool.folder_picked(Some(out.clone()));
    assert_eq!(tool.form.selected(TARGET), 1);
    assert!(text_of(&tool, NOTE).contains("输出到"));
    assert_eq!(tool.form.button_enabled("browse"), Some(true));
    // 选过之后切来切去不再追问；“浏览…”从选过的那里开始，取消了也保留
    choose(&mut tool, TARGET, 0);
    assert!(stays(&choose(&mut tool, TARGET, 1)));
    assert_eq!(picked_start(click(&mut tool, "browse")), Some(out.clone()));
    tool.folder_picked(None);
    assert_eq!(tool.form.selected(TARGET), 1);
    let (_, job, _) = started(click(&mut tool, "start"));
    assert_eq!(job.target, Target::Dir(out));
}

#[test]
fn a_chosen_folder_is_required_before_starting() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    picked_start(choose(&mut tool, TARGET, 1));
    // 对话框还开着（或结果还没回来）时：开始不了，说明里也这样讲
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    assert!(stays(&click(&mut tool, "start")));
    assert!(text_of(&tool, NOTE).contains("还没选"));
    assert!(!tool.converting());
}

#[test]
fn progress_follows_the_events_and_strangers_are_ignored() {
    let (mut tool, id, _) = start_jpg(&["a.png", "b.png", "c.png"]);
    assert_eq!(text_of(&tool, RUN_TEXT), "已完成 0 / 3");
    assert_eq!(text_of(&tool, RUN_LAST), "正在准备…");
    assert!(!tool.on_convert(id + 1, planned(1)), "别的批的进展不理");
    assert_eq!(text_of(&tool, RUN_TEXT), "已完成 0 / 3");
    // 排计划时有一张因为输出已存在而跳过：总数以计划为准；计划排完后第一张做完之前显示“正在转换”
    assert!(tool.on_convert(id, planned(2)));
    assert_eq!(text_of(&tool, RUN_TEXT), "已完成 0 / 2");
    assert_eq!(text_of(&tool, RUN_LAST), "正在转换…");
    assert!(tool.on_convert(id, batch::Event::Item(item(1, "b.png", Ok("b.jpg")))));
    assert_eq!(text_of(&tool, RUN_TEXT), "已完成 1 / 2");
    let bar = progress(&tool);
    assert!((bar.frac - 0.5).abs() < 1e-6, "{}", bar.frac);
    assert_eq!(bar.label, "50%");
    assert!(text_of(&tool, RUN_LAST).contains("b.png"));
    assert!(tool.on_convert(id, batch::Event::Item(item(0, "a.png", Err("坏了")))));
    assert_eq!(text_of(&tool, RUN_TEXT), "已完成 2 / 2，失败 1");
    assert_eq!(progress(&tool).label, "100%");

    let summary = Summary {
        ok: 1,
        failed: 1,
        input_bytes: 2_000_000,
        output_bytes: 500_000,
        ..Summary::default()
    };
    assert!(tool.on_convert(id, done(summary)));
    assert!(!tool.converting());
    assert_eq!(tool.form.title(), "转换完成，有失败");
    let text = text_of(&tool, 0);
    assert!(text.contains("成功 1 张，失败 1 张"), "{text}");
    assert!(text.contains("大小 1.9 MB → 488 KB（25%）"), "{text}");
    assert!(text.contains("失败 a.png：坏了"), "{text}");
    assert_eq!(tool.form.button_enabled("reveal"), Some(true));
    // 完成之后再来的进展（本不该有）也不会出岔子
    assert!(!tool.on_convert(id, planned(9)));
    assert_eq!(revealed(click(&mut tool, "reveal")), photos().join("b.jpg"));
    assert!(matches!(click(&mut tool, "close"), Outcome::Close));
}

#[test]
fn the_summary_owns_up_to_files_that_stayed_over_the_size_limit() {
    let (mut tool, id, _) = start_jpg(&["a.png", "b.png"]);
    tool.on_convert(id, planned(2));
    tool.on_convert(id, batch::Event::Item(item(0, "a.png", Ok("a.jpg"))));
    tool.on_convert(id, batch::Event::Item(item(1, "b.png", Ok("b.jpg"))));
    tool.on_convert(
        id,
        done(Summary {
            ok: 2,
            over_limit: 1,
            input_bytes: 40,
            output_bytes: 20,
            ..Summary::default()
        }),
    );
    let text = text_of(&tool, 0);
    assert!(text.contains("有 1 张压到最低质量仍超出大小上限"), "{text}");
    // 没有这回事时，不多说一句
    let (mut quiet, id, _) = start_jpg(&["a.png"]);
    quiet.on_convert(id, planned(1));
    quiet.on_convert(id, batch::Event::Item(item(0, "a.png", Ok("a.jpg"))));
    quiet.on_convert(
        id,
        done(Summary {
            ok: 1,
            ..Summary::default()
        }),
    );
    assert!(!text_of(&quiet, 0).contains("上限"));
}

#[test]
fn reveal_selects_the_first_output_in_plan_order_not_arrival_order() {
    let (mut tool, id, _) = start_jpg(&["a.png", "b.png", "c.png"]);
    tool.on_convert(id, planned(3));
    for (index, name, out) in [
        (2, "c.png", "c.jpg"),
        (0, "a.png", "a.jpg"),
        (1, "b.png", "b.jpg"),
    ] {
        tool.on_convert(id, batch::Event::Item(item(index, name, Ok(out))));
    }
    tool.on_convert(
        id,
        done(Summary {
            ok: 3,
            ..Summary::default()
        }),
    );
    assert_eq!(revealed(click(&mut tool, "reveal")), photos().join("a.jpg"));
}

#[test]
fn cancel_asks_the_batch_to_stop_and_the_summary_says_how_far_it_got() {
    let (mut tool, id, cancel) = start_jpg(&["a.png"]);
    tool.on_convert(id, planned(10));
    tool.on_convert(id, batch::Event::Item(item(0, "a.png", Ok("a.jpg"))));
    assert!(!cancel.load(Ordering::Relaxed));
    assert!(stays(&click(&mut tool, "cancel")));
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(tool.form.button_enabled("cancel"), Some(false));
    assert!(text_of(&tool, RUN_TEXT).contains("正在取消"));
    assert!(tool.converting(), "要等已开始的几张做完");
    // 再按 Esc：没有可点的取消按钮了，表单报告 Cancel，面板不能因此消失
    assert!(stays(&press(&mut tool, Key::Escape)));
    assert!(tool.converting());
    // 已经开始的那一张做完了，然后收工
    tool.on_convert(id, batch::Event::Item(item(1, "b.png", Ok("b.jpg"))));
    tool.on_convert(
        id,
        done(Summary {
            ok: 2,
            cancelled: true,
            ..Summary::default()
        }),
    );
    assert_eq!(tool.form.title(), "转换已取消");
    assert!(
        text_of(&tool, 0).starts_with("已取消，还有 8 张没有转"),
        "{}",
        text_of(&tool, 0)
    );
}

#[test]
fn escape_during_the_run_cancels_it_the_first_time() {
    let (mut tool, _, cancel) = start_jpg(&["a.png"]);
    assert!(stays(&press(&mut tool, Key::Escape)));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(tool.converting());
}

#[test]
fn closing_the_panel_stops_a_running_batch_and_quitting_cancels_without_closing() {
    let (tool, _, cancel) = start_jpg(&["a.png"]);
    drop(tool);
    assert!(cancel.load(Ordering::Relaxed), "面板关了，后台不该白转");

    let (mut tool, _, cancel) = start_jpg(&["a.png"]);
    tool.cancel_convert();
    assert!(cancel.load(Ordering::Relaxed));
    assert!(tool.converting(), "退出前只是叫停，面板还在等收工");
    // 没有在转的面板：叫停什么也不会发生
    let mut idle = panel(&["a.png"]);
    idle.cancel_convert();
    assert!(!idle.converting());
}

#[test]
fn escape_and_enter_close_the_setup_and_the_summary() {
    let mut tool = panel(&["a.png"]);
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
    assert!(matches!(click(&mut tool, "cancel"), Outcome::Close));

    let (mut tool, id, _) = start_jpg(&["a.png"]);
    tool.on_convert(id, done(Summary::default()));
    assert!(matches!(press(&mut tool, Key::Escape), Outcome::Close));
    assert!(matches!(press(&mut tool, Key::Enter), Outcome::Close));

    // 有输出可看时 Enter 仍是“关闭”（焦点落在主按钮上）；要看输出位置得点按钮，或 Tab 过去再按
    let (mut tool, id, _) = start_jpg(&["a.png"]);
    tool.on_convert(id, planned(1));
    tool.on_convert(id, batch::Event::Item(item(0, "a.png", Ok("a.jpg"))));
    tool.on_convert(
        id,
        done(Summary {
            ok: 1,
            ..Summary::default()
        }),
    );
    assert_eq!(tool.form.button_enabled("reveal"), Some(true));
    assert!(matches!(press(&mut tool, Key::Enter), Outcome::Close));
    assert!(
        stays(&press(&mut tool, Key::Tab)),
        "焦点从“关闭”绕到“打开输出位置”"
    );
    assert_eq!(
        revealed(press(&mut tool, Key::Enter)),
        photos().join("a.jpg")
    );
}

#[test]
fn only_the_first_few_failures_are_listed() {
    let (mut tool, id, _) = start_jpg(&["a.png"]);
    tool.on_convert(id, planned(5));
    for i in 0..5 {
        let name = format!("f{i}.png");
        tool.on_convert(id, batch::Event::Item(item(i, &name, Err("坏了"))));
    }
    tool.on_convert(
        id,
        done(Summary {
            failed: 5,
            ..Summary::default()
        }),
    );
    let text = text_of(&tool, 0);
    assert_eq!(text.matches("失败 f").count(), 3, "{text}");
    assert!(text.contains("另有 2 张失败"), "{text}");
    assert_eq!(
        tool.form.button_enabled("reveal"),
        Some(false),
        "一个输出也没有"
    );
}

#[test]
fn a_plan_error_is_reported_with_its_reason() {
    let (mut tool, id, _) = start_jpg(&["a.png"]);
    assert!(tool.on_convert(id, batch::Event::Done(Err("输出文件已存在".into()))));
    assert_eq!(tool.form.title(), "无法转换");
    assert_eq!(text_of(&tool, 0), "输出文件已存在");
    assert_eq!(tool.form.button_enabled("reveal"), Some(false));
    assert!(stays(&click(&mut tool, "reveal")));
}

#[test]
fn skipping_everything_is_a_normal_finish_and_says_so() {
    let (mut tool, id, _) = start_jpg(&["a.png"]);
    tool.on_convert(id, planned(0));
    assert_eq!(text_of(&tool, RUN_TEXT), "已完成 0 / 0");
    assert_eq!(progress(&tool).frac, 0.0);
    tool.on_convert(
        id,
        done(Summary {
            skipped: 4,
            ..Summary::default()
        }),
    );
    assert_eq!(tool.form.title(), "转换完成");
    let text = text_of(&tool, 0);
    assert!(
        text.contains("成功 0 张") && text.contains("跳过 4 张（输出已存在）"),
        "{text}"
    );
    assert!(!text.contains("大小"), "{text}");
}

#[test]
fn the_note_keeps_its_height_whatever_is_chosen() {
    for unsaved in [false, true] {
        let mut tool = open(
            sources(&["a.png"]),
            unsaved,
            false,
            &ConvertPrefs::default(),
        );
        for format in 0..=Format::ALL.len() {
            for conflict in 0..CONFLICTS.len() {
                for target in 0..2 {
                    tool.form.set_selected(CONFLICT, conflict);
                    tool.form.set_selected(TARGET, target);
                    choose(&mut tool, FORMAT, format);
                    let note = text_of(&tool, NOTE);
                    assert_eq!(
                        note.lines().count(),
                        NOTE_LINES,
                        "格式 {format} 重名 {conflict} 输出 {target} 未保存 {unsaved}：{note:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_note_warns_about_overwriting_and_unsaved_edits() {
    let mut tool = open(sources(&["a.png"]), true, false, &ConvertPrefs::default());
    choose_format(&mut tool, "png");
    let note = text_of(&tool, NOTE);
    assert!(note.contains("未保存"), "{note}");
    assert!(!note.contains("覆盖"), "{note}");
    choose(&mut tool, CONFLICT, 1);
    let note = text_of(&tool, NOTE);
    assert!(note.contains("覆盖") && note.contains("未保存"), "{note}");
    // 没有未保存的修改就不提
    let mut clean = panel(&["a.png"]);
    choose_format(&mut clean, "png");
    assert!(!text_of(&clean, NOTE).contains("未保存"));
}

#[test]
fn archives_are_described_in_pages_and_write_beside_the_archive() {
    let pack = photos().join("pack.cbz");
    let entries: Vec<Source> = ["p1.png", "p2.png"]
        .iter()
        .map(|n| Source::Entry {
            archive: pack.clone(),
            name: (*n).to_string(),
        })
        .collect();
    let mut tool = open(entries, false, false, &ConvertPrefs::default());
    assert_eq!(text_of(&tool, 0), "转换“pack.cbz”里的 2 页");
    assert!(text_of(&tool, NOTE).contains("同名文件夹"));
    // 浏览输出文件夹从压缩包所在的文件夹开始
    assert_eq!(picked_start(choose(&mut tool, TARGET, 1)), Some(photos()));
}

#[test]
fn long_paths_keep_their_tail_and_short_ones_are_left_alone() {
    let width = |s: &str| -> f32 {
        s.chars()
            .map(|c| if c.is_ascii() { 0.55 } else { 1.0 })
            .sum()
    };
    assert_eq!(shorten(Path::new("D:\\out"), 17.0), "D:\\out");
    let long = Path::new("D:\\Users\\someone\\Pictures\\2024\\holiday\\final\\selected");
    let s = shorten(long, 17.0);
    assert!(s.starts_with(&format!("…{MAIN_SEPARATOR}")), "{s}");
    assert!(s.ends_with("selected"), "{s}");
    assert!(width(&s) <= 17.0, "{s}");
    assert!(s.contains("final"), "能放下的层级都留着：{s}");
    // 只有一级、又长得放不下：留它的结尾
    let huge = format!("D:\\{}", "很长的文件夹名".repeat(5));
    let s = shorten(Path::new(&huge), 10.0);
    assert!(s.starts_with('…') && s.ends_with("夹名"), "{s}");
    assert!(width(&s) <= 10.0, "{s}");
}

#[test]
fn a_whole_folder_goes_through_the_real_engine() {
    let dir = std::env::temp_dir().join(format!("pikna-convert-ui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let names = ["one.png", "two.png", "three.png"];
    for (i, name) in names.iter().enumerate() {
        write_png(&dir.join(name), 20 + i, 12, i as u32);
    }
    let mut tool = open(
        names.iter().map(|n| Source::file(dir.join(n))).collect(),
        false,
        false,
        &ConvertPrefs::default(),
    );
    choose_format(&mut tool, "jpg");
    let (id, job, cancel) = started(press(&mut tool, Key::Enter));
    // 就像后台线程那样跑，进展按到达的次序交给面板
    let events = Mutex::new(Vec::new());
    batch::execute(&job, &cancel, &|e| events.lock().unwrap().push(e));
    for event in events.into_inner().unwrap() {
        assert!(tool.on_convert(id, event));
    }
    assert_eq!(tool.form.title(), "转换完成");
    let text = text_of(&tool, 0);
    assert!(text.contains("成功 3 张"), "{text}");
    for stem in ["one", "two", "three"] {
        assert!(
            dir.join(format!("{stem}.jpg")).is_file(),
            "{stem}.jpg 没写出来"
        );
    }
    assert_eq!(revealed(click(&mut tool, "reveal")), dir.join("one.jpg"));
    let _ = fs::remove_dir_all(&dir);
}

// ---------- 记住上次的选项 ----------

fn panel_with(prefs: &ConvertPrefs) -> Tool {
    open(sources(&["a.png"]), false, false, prefs)
}

#[test]
fn the_panel_opens_with_the_options_used_last_time() {
    let prefs = ConvertPrefs {
        format: Some("png".to_string()),
        quality: 40,
        shrink: true,
        limit: 1280,
        keep_metadata: false,
        ..ConvertPrefs::default()
    };
    let tool = panel_with(&prefs);
    assert_eq!(chosen_format(&tool.form), Some(Format::Png));
    assert_eq!(tool.form.slider(QUALITY), 40.0);
    assert!(tool.form.checked(SHRINK));
    assert_eq!(tool.form.number(LIMIT), 1280);
    assert!(!tool.form.checked(META));
    // 重名时怎么办不记：不会因为上次选了“覆盖”，这次不小心就覆盖了
    assert_eq!(tool.form.selected(CONFLICT), 0);
    // 选项是上次的，该有的联动也在：缩小开着，最长边可改；转 PNG 时质量不起作用
    assert_eq!(tool.form.button_enabled("start"), Some(true));
}

#[test]
fn an_unknown_format_falls_back_to_the_original() {
    let prefs = ConvertPrefs {
        format: Some("no-such-format".to_string()),
        ..ConvertPrefs::default()
    };
    assert_eq!(chosen_format(&panel_with(&prefs).form), None);
}

#[test]
fn a_remembered_size_limit_is_kept_within_the_allowed_range() {
    let prefs = ConvertPrefs {
        limit: u32::MAX,
        ..ConvertPrefs::default()
    };
    assert_eq!(panel_with(&prefs).form.number(LIMIT), MAX_SIDE as i64);
}

#[test]
fn a_remembered_output_folder_is_used_only_while_it_still_exists() {
    let dir = std::env::temp_dir().join(format!("pikna-convert-prefs-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut prefs = ConvertPrefs {
        format: Some("png".to_string()),
        to_folder: true,
        folder: Some(dir.clone()),
        ..ConvertPrefs::default()
    };
    let mut tool = panel_with(&prefs);
    assert_eq!(tool.form.selected(TARGET), 1);
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    let (_, job, _) = started(press(&mut tool, Key::Enter));
    assert_eq!(job.target, Target::Dir(dir.clone()));

    // 文件夹被删了：回到“原位置”，不留一个指向空处的选择
    fs::remove_dir_all(&dir).unwrap();
    let mut tool = panel_with(&prefs);
    assert_eq!(tool.form.selected(TARGET), 0);
    assert_eq!(
        picked_start(choose(&mut tool, TARGET, 1)),
        Some(photos()),
        "浏览从输入所在的文件夹开始"
    );

    // 没选“指定文件夹”：记着的文件夹不会自作主张地生效
    prefs.to_folder = false;
    assert_eq!(panel_with(&prefs).form.selected(TARGET), 0);
}

#[test]
fn starting_hands_back_the_choices_to_remember() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    tick(&mut tool, SHRINK, true);
    tool.form.set_number(LIMIT, 800);
    tick(&mut tool, META, false);
    tick(&mut tool, STRIP, true);
    tool.form.set_slider(QUALITY, 55.0);
    let (_, _, _, prefs) = started_with_prefs(press(&mut tool, Key::Enter));
    assert_eq!(
        prefs,
        ConvertPrefs {
            format: Some("png".to_string()),
            quality: 55,
            webp_lossless: true,
            jpeg: JpegPrefs::default(),
            colors: ColorPrefs::default(),
            shrink: true,
            limit: 800,
            keep_metadata: false,
            strip_location: true,
            to_folder: false,
            folder: None,
            watermark: WatermarkPrefs::default(),
        }
    );
}

// ---------- JPEG 的大小上限、采样与渐进式 ----------

const JPEG_LIMIT: usize = JPEG;
const JPEG_SAMPLING: usize = JPEG + 1;
const JPEG_PROGRESSIVE: usize = JPEG + 2;

#[test]
fn the_jpeg_rows_follow_the_format_like_the_quality_does() {
    let rows = [QUALITY, JPEG_LIMIT, JPEG_SAMPLING, JPEG_PROGRESSIVE];
    let hidden = |tool: &Tool| rows.map(|row| tool.form.is_hidden(row));
    // 一批 PNG，原格式还是 PNG：都不在
    assert_eq!(hidden(&panel(&["a.png"])), [true; 4]);
    // 里头有 JPEG：都在，也都能用
    let mut tool = panel(&["a.png", "b.jpg"]);
    assert_eq!(hidden(&tool), [false; 4]);
    assert!(rows.iter().all(|&row| tool.form.field_enabled(row)));
    choose_format(&mut tool, "png");
    assert_eq!(hidden(&tool), [true; 4]);
    choose_format(&mut tool, "jpg");
    assert_eq!(hidden(&tool), [false; 4]);
    assert!(rows.iter().all(|&row| tool.form.field_enabled(row)));
    // 紧跟着质量，后面是颜色的三行，再后面才是“缩小大图”
    assert_eq!(JPEG_LIMIT, QUALITY + 1);
    assert_eq!(COLORS, JPEG_PROGRESSIVE + 2);
    assert_eq!(SHRINK, COLORS + 3);
}

#[test]
fn the_jpeg_options_reach_the_job_and_are_remembered() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "jpg");
    tool.form.set_number(JPEG_LIMIT, 200);
    tool.form.set_selected(JPEG_SAMPLING, 3);
    tool.form.set_checked(JPEG_PROGRESSIVE, true);
    let (_, job, _, prefs) = started_with_prefs(press(&mut tool, Key::Enter));
    let options = &job.request.options;
    assert_eq!(options.jpeg_max_bytes, Some(200 * 1024));
    assert_eq!(options.jpeg_sampling, Sampling::Quarter);
    assert!(options.jpeg_progressive);
    assert_eq!(options.jpeg_quality, 90, "质量照旧，是上限");
    assert_eq!(
        prefs.jpeg,
        JpegPrefs {
            sampling: Sampling::Quarter,
            progressive: true,
            max_kb: 200,
        }
    );
    // 摆回面板，就是同一个面板
    let again = panel_with(&prefs);
    assert_eq!(again.form.number(JPEG_LIMIT), 200);
    assert_eq!(again.form.selected(JPEG_SAMPLING), 3);
    assert!(again.form.checked(JPEG_PROGRESSIVE));
}

#[test]
fn untouched_jpeg_options_leave_the_encoder_plain() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "jpg");
    let (_, job, _) = started(press(&mut tool, Key::Enter));
    let options = &job.request.options;
    assert_eq!(options.jpeg_max_bytes, None);
    assert_eq!(options.jpeg_sampling, Sampling::Auto);
    assert!(!options.jpeg_progressive);
}

#[test]
fn touching_only_the_jpeg_options_is_enough_to_start_on_the_original_format() {
    // 把一个文件夹里的 JPEG 都压到 200 KB 以内，是再常见不过的用法：不必硬选一种输出格式
    type Change = fn(&mut Tool);
    let touch: [(&str, Change); 4] = [
        ("大小上限", |t| t.form.set_number(JPEG_LIMIT, 200)),
        ("采样", |t| t.form.set_selected(JPEG_SAMPLING, 2)),
        ("渐进式", |t| t.form.set_checked(JPEG_PROGRESSIVE, true)),
        ("质量", |t| t.form.set_slider(QUALITY, 70.0)),
    ];
    for (what, change) in touch {
        let mut tool = panel(&["a.jpg"]);
        assert_eq!(tool.form.button_enabled("start"), Some(false), "{what}");
        change(&mut tool);
        tool.on_event(Event::Changed(JPEG));
        assert_eq!(tool.form.button_enabled("start"), Some(true), "{what}");
        let (_, job, _) = started(press(&mut tool, Key::Enter));
        assert_eq!(job.format, None, "{what}：仍是原格式");
    }
    // 改回默认：又回到什么都没选
    let mut tool = panel(&["a.jpg"]);
    tool.form.set_number(JPEG_LIMIT, 200);
    tool.on_event(Event::Changed(JPEG_LIMIT));
    tool.form.set_number(JPEG_LIMIT, 0);
    tool.on_event(Event::Changed(JPEG_LIMIT));
    assert_eq!(tool.form.button_enabled("start"), Some(false));
}

#[test]
fn the_original_format_is_remembered_as_none_and_options_survive_a_round_trip() {
    let mut tool = panel(&["a.png"]);
    tick(&mut tool, SHRINK, true);
    let (_, _, _, prefs) = started_with_prefs(press(&mut tool, Key::Enter));
    assert_eq!(prefs.format, None);
    // 记下的选项再摆回面板，就是同一个面板
    let again = panel_with(&prefs);
    assert_eq!(chosen_format(&again.form), None);
    assert!(again.form.checked(SHRINK));
}

// ---------- PNG、GIF、BMP 的颜色数、抖动与 PNG 压缩力度 ----------

const COLOR_COUNT: usize = COLORS;
const COLOR_DITHER: usize = COLORS + 1;
const COLOR_LEVEL: usize = COLORS + 2;

/// 把颜色数滑块拨到第 `step` 档（1 档是 2 色，8 档是 256 色，9 档是全彩），并报告变了。
fn set_colors(tool: &mut Tool, step: f64) {
    tool.form.set_slider(COLOR_COUNT, step);
    tool.on_event(Event::Changed(COLOR_COUNT));
}

/// 一行现在的样子：不在（同格式无关，藏起来了）、灰着（要先改别的选项才起作用）、能用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Gone,
    Grey,
    Live,
}

/// 颜色那三行各自的样子。
fn look(tool: &Tool) -> [Row; 3] {
    [COLOR_COUNT, COLOR_DITHER, COLOR_LEVEL].map(|row| {
        if tool.form.is_hidden(row) {
            Gone
        } else if tool.form.field_enabled(row) {
            Live
        } else {
            Grey
        }
    })
}

#[test]
fn the_colour_rows_follow_the_format() {
    // 一批 PNG，原格式还是 PNG：颜色数与压缩力度在；还没减色，抖动灰着
    let mut tool = panel(&["a.png"]);
    assert_eq!(look(&tool), [Live, Grey, Live]);
    set_colors(&mut tool, 4.0);
    assert_eq!(look(&tool), [Live, Live, Live], "减了色，抖动就有用了");
    choose_format(&mut tool, "bmp");
    assert_eq!(look(&tool), [Live, Live, Gone], "BMP 没有压缩力度");
    choose_format(&mut tool, "jpg");
    assert_eq!(look(&tool), [Gone, Gone, Gone], "JPG 用不上");
    choose_format(&mut tool, "png");
    assert_eq!(look(&tool), [Live, Live, Live]);
    // 一批 JPEG，原格式还是 JPEG：这三行用不上
    assert_eq!(look(&panel(&["a.jpg"])), [Gone, Gone, Gone]);
    // 里头有 JPEG 也有 PNG：PNG 要的都在
    assert_eq!(look(&panel(&["a.jpg", "b.png"])), [Live, Grey, Live]);
    // 接在 JPEG 那几行后面，排在“缩小大图”之前
    assert_eq!(COLOR_COUNT, JPEG + jpeg_rows::ROWS + 1);
    assert_eq!(SHRINK, COLOR_LEVEL + 1);
}

#[cfg(feature = "gif")]
#[test]
fn gif_dithers_even_when_the_colour_count_is_left_alone() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "gif");
    assert_eq!(look(&tool), [Live, Live, Gone]);
}

#[test]
fn the_colour_options_reach_the_job_and_are_remembered() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    set_colors(&mut tool, 5.0);
    tick(&mut tool, COLOR_DITHER, true);
    let best = PngLevel::ALL.iter().position(|&l| l == PngLevel::Best);
    tool.form.set_selected(COLOR_LEVEL, best.unwrap());
    let (_, job, _, prefs) = started_with_prefs(press(&mut tool, Key::Enter));
    let options = &job.request.options;
    assert_eq!(options.colors, Some(32));
    assert!(options.dither);
    assert_eq!(options.png_level, PngLevel::Best);
    let expected = ColorPrefs {
        colors: 32,
        dither: true,
        png_level: PngLevel::Best,
    };
    assert_eq!(prefs.colors, expected);
    // 摆回面板，就是同一个面板
    let again = panel_with(&prefs);
    assert_eq!(color_rows::read(&again.form, COLORS), expected);
}

#[test]
fn untouched_colour_options_leave_the_encoder_plain() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    let (_, job, _) = started(press(&mut tool, Key::Enter));
    let options = &job.request.options;
    assert_eq!(options.colors, None, "全彩就是不限");
    assert!(!options.dither);
    assert_eq!(options.png_level, PngLevel::Normal);
}

#[test]
fn touching_only_the_colour_options_is_enough_to_start_on_the_original_format() {
    // 把一个文件夹里的 PNG 都减到 64 色，不必硬选一种输出格式
    type Change = fn(&mut Tool);
    let touch: [(&str, Change); 2] = [
        ("颜色数", |t| t.form.set_slider(COLOR_COUNT, 6.0)),
        ("压缩力度", |t| t.form.set_selected(COLOR_LEVEL, 2)),
    ];
    for (what, change) in touch {
        let mut tool = panel(&["a.png"]);
        assert_eq!(tool.form.button_enabled("start"), Some(false), "{what}");
        change(&mut tool);
        tool.on_event(Event::Changed(COLORS));
        assert_eq!(tool.form.button_enabled("start"), Some(true), "{what}");
        let (_, job, _) = started(press(&mut tool, Key::Enter));
        assert_eq!(job.format, None, "{what}：仍是原格式");
    }
    // 不减色时抖动不起作用，单独打开它不算改了什么
    let mut tool = panel(&["a.png"]);
    tool.form.set_checked(COLOR_DITHER, true);
    tool.on_event(Event::Changed(COLOR_DITHER));
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    // 改回默认：又回到什么都没选
    set_colors(&mut tool, 3.0);
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    set_colors(&mut tool, 9.0);
    assert_eq!(tool.form.button_enabled("start"), Some(false));
}

// ---------- 文档选页 ----------

/// 在页码框里写 `text`，并像表单那样报告“这个字段变了”。
fn type_pages(tool: &mut Tool, text: &str) {
    tool.form.set_text(PAGES, text);
    assert!(stays(&tool.on_event(Event::Changed(PAGES))));
}

#[test]
fn the_page_box_is_for_batches_with_a_document_in_them() {
    // 全是一张张的图：页码用不着，框藏起来
    let tool = panel(&["a.png", "b.jpg", "c.gif"]);
    assert!(tool.form.is_hidden(PAGES));
    assert_eq!(tool.form.input(PAGES), "");
    // PDF、AI、TIFF 有页（扩展名不分大小写）：有一个就够
    for name in ["x.pdf", "x.ai", "x.tif", "x.tiff", "X.PDF", "Scan.TIFF"] {
        let tool = panel(&["a.png", name]);
        assert!(!tool.form.is_hidden(PAGES), "{name}");
    }
    // 压缩包里的文档也一样
    let pack = photos().join("pack.zip");
    let entry = |name: &str| Source::Entry {
        archive: pack.clone(),
        name: name.to_string(),
    };
    let tool = open(
        vec![entry("a.png"), entry("docs/b.pdf")],
        false,
        false,
        &ConvertPrefs::default(),
    );
    assert!(!tool.form.is_hidden(PAGES));
    let tool = open(
        vec![entry("a.png"), entry("b.webp")],
        false,
        false,
        &ConvertPrefs::default(),
    );
    assert!(tool.form.is_hidden(PAGES));
}

#[test]
fn the_pages_written_in_the_box_reach_the_job() {
    let job_for = |text: &str| {
        let mut tool = panel(&["a.png", "book.pdf"]);
        choose_format(&mut tool, "png");
        type_pages(&mut tool, text);
        let (_, job, _) = started(press(&mut tool, Key::Enter));
        job
    };
    // 不写，或只写空格：默认只转第一页
    assert_eq!(job_for("").pages, Pages::default());
    assert_eq!(job_for("   ").pages, Pages::default());
    assert_eq!(job_for("1").pages, Pages::first());
    assert_eq!(job_for("2-4,8").pages, Pages::parse("2-4,8").unwrap());
    assert_eq!(job_for(" all ").pages, Pages::parse("all").unwrap());
    assert_eq!(job_for("3").pages.single(), Some(2));

    // 这批里没有文档（框停用着）：框里的字不起作用
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    type_pages(&mut tool, "all");
    let (_, job, _) = started(press(&mut tool, Key::Enter));
    assert_eq!(job.pages, Pages::default());
}

#[test]
fn a_page_choice_that_makes_no_sense_stops_the_start_and_says_why() {
    let mut tool = panel(&["a.png", "book.pdf"]);
    choose_format(&mut tool, "png");
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    for (bad, why) in [
        ("0", "从 1 数起"),
        ("x", "不是页码"),
        ("5-3", "起止颠倒"),
        ("1,,2", "空的一项"),
    ] {
        type_pages(&mut tool, bad);
        assert_eq!(tool.form.button_enabled("start"), Some(false), "{bad}");
        let note = text_of(&tool, NOTE);
        assert!(note.starts_with("页码："), "{bad}：{note}");
        assert!(note.contains(why), "{bad}：{note}");
        assert_eq!(note.lines().count(), NOTE_LINES, "{bad}：{note:?}");
        assert!(
            stays(&press(&mut tool, Key::Enter)),
            "{bad}：回车也不能开始"
        );
        assert!(!tool.converting(), "{bad}");
    }
    // 改对了就能开始，提示也回到平常
    type_pages(&mut tool, "2-3");
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    assert!(!text_of(&tool, NOTE).contains("页码："));
    // 清空：回到默认
    type_pages(&mut tool, "");
    assert_eq!(tool.form.button_enabled("start"), Some(true));
}

#[test]
fn choosing_pages_alone_is_enough_to_start_on_the_original_format() {
    // 把一个 PDF 的各页都导出来，不必硬选一种输出格式
    let mut tool = panel(&["book.pdf"]);
    assert_eq!(tool.form.button_enabled("start"), Some(false));
    type_pages(&mut tool, "all");
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    let (_, job, _) = started(press(&mut tool, Key::Enter));
    assert_eq!(job.format, None, "仍是原格式");
    assert_eq!(job.pages, Pages::parse("all").unwrap());
    // 写了又擦掉：又回到什么都没选
    let mut tool = panel(&["book.pdf"]);
    type_pages(&mut tool, "2");
    assert_eq!(tool.form.button_enabled("start"), Some(true));
    type_pages(&mut tool, "");
    assert_eq!(tool.form.button_enabled("start"), Some(false));
}

#[test]
fn the_note_explains_the_names_when_more_than_the_first_page_is_chosen() {
    let mut tool = panel(&["book.pdf"]);
    choose_format(&mut tool, "png");
    let default = text_of(&tool, NOTE);
    assert!(!default.contains("文档名-页码"), "{default}");
    for (text, named) in [
        ("1", false),
        ("", false),
        ("2", true),
        ("all", true),
        ("1-3", true),
    ] {
        type_pages(&mut tool, text);
        let note = text_of(&tool, NOTE);
        assert_eq!(note.contains("文档名-页码"), named, "{text}：{note}");
        assert_eq!(note.lines().count(), NOTE_LINES, "{text}：{note:?}");
    }
}

#[test]
fn the_page_choice_is_not_remembered_for_next_time() {
    let mut tool = panel(&["book.pdf"]);
    choose_format(&mut tool, "png");
    type_pages(&mut tool, "all");
    let (_, _, _, prefs) = started_with_prefs(press(&mut tool, Key::Enter));
    let again = open(sources(&["book.pdf"]), false, false, &prefs);
    assert_eq!(again.form.input(PAGES), "");
}

#[test]
fn a_failed_page_is_named_with_its_page_number_in_the_summary() {
    let mut tool = panel(&["book.pdf"]);
    choose_format(&mut tool, "png");
    type_pages(&mut tool, "2,9");
    let (id, job, _) = started(press(&mut tool, Key::Enter));
    assert_eq!(job.pages, Pages::parse("2,9").unwrap());
    tool.on_convert(id, planned(2));
    let mut failed = item(1, "book.pdf", Err("只有 3 页，没有第 9 页"));
    failed.page = Some(8);
    tool.on_convert(id, batch::Event::Item(failed));
    assert!(text_of(&tool, RUN_LAST).contains("book.pdf 第 9 页"));
    tool.on_convert(
        id,
        done(Summary {
            ok: 1,
            failed: 1,
            ..Summary::default()
        }),
    );
    let text = text_of(&tool, 0);
    assert!(
        text.contains("失败 book.pdf 第 9 页：只有 3 页，没有第 9 页"),
        "{text}"
    );
}

#[test]
fn the_summary_reads_in_english_without_chinese_left_over() {
    with_lang(Lang::En, || {
        let summary = Summary {
            ok: 1,
            failed: 2,
            skipped: 3,
            over_limit: 1,
            input_bytes: 2_000_000,
            output_bytes: 500_000,
            ..Summary::default()
        };
        let failures = vec![("a.png".to_string(), "broken".to_string())];
        let text = report(&summary, 10, &failures);
        for want in [
            "Succeeded: 1, failed: 2",
            "Skipped: 3 (output already exists)",
            "Size 1.9 MB → 488 KB (25%)",
            "Over the size limit even at the lowest quality: 1",
            "Failed a.png: broken",
            "… and 1 more failed",
        ] {
            assert!(text.contains(want), "{want}\n{text}");
        }
        assert!(!has_cjk(&text), "{text}");

        let cancelled = Summary {
            ok: 2,
            cancelled: true,
            ..Summary::default()
        };
        let text = report(&cancelled, 10, &[]);
        assert!(text.starts_with("Canceled; 8 not converted"), "{text}");
        assert!(text.contains("Succeeded: 2"), "{text}");
    });
}

#[test]
fn the_top_line_counts_pages_and_images_in_english() {
    with_lang(Lang::En, || {
        let tool = panel(&["a.png"]);
        let top = text_of(&tool, 0);
        assert!(top.contains("1 image in"), "{top}");
        let tool = panel(&["a.png", "b.png", "c.png"]);
        let top = text_of(&tool, 0);
        assert!(top.contains("3 images in"), "{top}");
    });
}

// ——— 说明区：指到哪一项，就讲哪一项 ———

/// 指针挪到第 `i` 个字段那一行的中间，并像窗口那样把事件交给面板。
fn point_at(tool: &mut Tool, i: usize) {
    let row = tool.form.field_rect(i);
    assert!(row.h > 0, "第 {i} 个字段没有露出来，指不到");
    let ev = tool.form.mouse_move(row.x + row.w / 2, row.y + row.h / 2);
    tool.on_event(ev);
}

fn help(tool: &Tool) -> String {
    text_of(tool, HELP)
}

#[test]
fn the_help_follows_the_keyboard_focus_and_the_pointer() {
    // 一批里有 PNG 也有 JPEG，原格式：质量、JPEG 与颜色的几行都摆着
    let mut tool = panel(&["a.png", "b.jpg"]);
    tool.form.layout(1024, 1400, 14);
    // 焦点一开始在格式那一排上，它没有说明：说明区空着
    assert_eq!(tool.form.focused(), Some(FORMAT));
    assert_eq!(help(&tool), "");
    // Tab 一路往下，焦点到哪一项，就讲哪一项
    press(&mut tool, Key::Tab);
    assert_eq!(tool.form.focused(), Some(QUALITY));
    assert_eq!(help(&tool), explain::describe(Topic::Quality, true));
    press(&mut tool, Key::Tab);
    assert_eq!(help(&tool), explain::describe(Topic::SizeCap, true));
    press(&mut tool, Key::Tab);
    assert_eq!(help(&tool), explain::describe(Topic::Sampling, true));
    press(&mut tool, Key::Tab);
    assert_eq!(help(&tool), explain::describe(Topic::Progressive, true));
    // 指针指着的优先：指到颜色数，就讲颜色数
    point_at(&mut tool, COLORS);
    assert_eq!(help(&tool), explain::describe(Topic::Colors, true));
    // 指到没有说明的一项上：讲焦点所在的那一项
    point_at(&mut tool, CONFLICT);
    assert_eq!(help(&tool), explain::describe(Topic::Progressive, true));
    // 指针离开面板，也回到焦点上
    point_at(&mut tool, META);
    assert_eq!(help(&tool), explain::describe(Topic::Metadata, true));
    tool.form.mouse_leave();
    tool.on_event(Event::None);
    assert_eq!(help(&tool), explain::describe(Topic::Progressive, true));
    // 焦点挪到没有说明的一项（“重名时”）上：说明区又空了
    tool.form.focus_on(CONFLICT);
    tool.on_event(Event::None);
    assert_eq!(help(&tool), "");
}

#[test]
fn a_greyed_option_says_why_when_the_pointer_rests_on_it() {
    let mut tool = panel(&["a.png", "b.jpg"]);
    tool.form.layout(1024, 1400, 14);
    // 没勾“缩小大图”，“最长边”是灰的：说明先去勾它
    assert!(!tool.form.field_enabled(LIMIT));
    point_at(&mut tool, LIMIT);
    assert_eq!(help(&tool), explain::describe(Topic::Shrink, false));
    // 勾上之后指针没动，同一处换成它自己的说明
    tick(&mut tool, SHRINK, true);
    assert_eq!(help(&tool), explain::describe(Topic::Shrink, true));
    // 没减色时抖动是灰的：说明先把颜色数调低
    let dither = COLORS + 1;
    assert!(!tool.form.field_enabled(dither));
    point_at(&mut tool, dither);
    assert_eq!(help(&tool), explain::describe(Topic::Dither, false));
    tool.form.set_slider(COLORS, 4.0);
    tool.on_event(Event::Changed(COLORS));
    assert_eq!(help(&tool), explain::describe(Topic::Dither, true));
}

#[test]
fn an_option_that_is_not_there_cannot_be_pointed_at() {
    // 一批全是 PNG：没有 JPEG 的几行，它们那里什么也指不到
    let mut tool = panel(&["a.png", "b.png"]);
    tool.form.layout(1024, 1400, 14);
    assert!(tool.form.is_hidden(QUALITY));
    assert_eq!(tool.form.field_rect(QUALITY).h, 0);
    point_at(&mut tool, COLORS);
    assert_eq!(help(&tool), explain::describe(Topic::Colors, true));
    // 选了 JPG：质量露出来，指得到了
    choose_format(&mut tool, "jpg");
    tool.form.layout(1024, 1400, 14);
    point_at(&mut tool, QUALITY);
    assert_eq!(help(&tool), explain::describe(Topic::Quality, true));
}

#[test]
fn what_the_help_says_never_changes_the_height_of_the_panel() {
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            let mut tool = panel(&["a.png", "b.jpg"]);
            tool.form.layout(1280, 1400, 14);
            let height = tool.form.rect().h;
            let mut too_long = Vec::new();
            for (topic, usable, text) in explain::all() {
                // 英文界面里不留汉字，中文界面里写的是中文
                assert_eq!(
                    has_cjk(text),
                    lang == Lang::Zh,
                    "{lang:?} {topic:?}：{text}"
                );
                tool.form.set_text(HELP, text);
                tool.form.layout(1280, 1400, 14);
                if tool.form.rect().h != height {
                    too_long.push(format!("{topic:?} {usable}：{text}"));
                }
            }
            assert!(
                too_long.is_empty(),
                "{lang:?}：这些说明写得超出了预留的行数：\n{}",
                too_long.join("\n")
            );
        });
    }
}

#[test]
fn the_help_has_its_lines_reserved_before_anything_is_said() {
    let tool = panel(&["a.png"]);
    let (help_h, note_h) = (tool.form.field_rect(HELP).h, tool.form.field_rect(NOTE).h);
    // 中文说明区两行，底下的说明固定三行
    assert_eq!(explain::lines(), 2);
    assert_eq!(help_h * NOTE_LINES as i32, note_h * explain::lines() as i32);
    with_lang(Lang::En, || assert_eq!(explain::lines(), 3));
}

// ---- 批量水印 ----------------------------------------------------------------

/// 勾上「加水印」。
fn tick_watermark(tool: &mut Tool) {
    tick(tool, WM, true);
}

/// 文字框里写进 `text`（触发一次 Changed，和真实输入一样）。
fn type_watermark(tool: &mut Tool, text: &str) {
    tool.form.set_text(WM + wr::TEXT, text);
    assert!(stays(&tool.on_event(Event::Changed(WM + wr::TEXT))));
}

#[test]
fn watermark_rows_stay_hidden_until_ticked() {
    let mut tool = panel(&["a.png"]);
    // 没勾时整节只有开关一行可见
    for row in 1..watermark_rows::ROWS {
        assert!(tool.form.is_hidden(WM + row), "第 {row} 行不该露出来");
    }
    tick_watermark(&mut tool);
    // 勾上后是文字模式：文字、字号、颜色、不透明度、位置、边距可见；图片的行藏着
    assert!(!tool.form.is_hidden(WM + wr::TEXT), "文字框");
    assert!(tool.form.is_hidden(WM + wr::BROWSE), "选择图片按钮");
    assert!(tool.form.is_hidden(WM + wr::SCALE), "缩放方式");
}

#[test]
fn switching_to_image_mode_swaps_the_rows() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    choose(&mut tool, WM + wr::TYPE, 1);
    assert!(tool.form.is_hidden(WM + wr::TEXT), "文字框藏起");
    assert!(!tool.form.is_hidden(WM + wr::BROWSE), "选择图片按钮露出");
    assert!(!tool.form.is_hidden(WM + wr::SCALE), "缩放方式露出");
    assert!(
        !tool.form.is_hidden(WM + wr::PERCENT),
        "比例露出（默认按宽度百分比）"
    );
    // 缩放改成原始尺寸：比例收起
    choose(&mut tool, WM + wr::SCALE, 0);
    assert!(tool.form.is_hidden(WM + wr::PERCENT), "比例收起");
}

#[test]
fn watermark_alone_is_something_to_change() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    type_watermark(&mut tool, "pikna");
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    // 不换格式、不缩小：只加水印也是「有东西要改」，开始按钮可用
    let outcome = click(&mut tool, "start");
    assert!(
        matches!(outcome, Outcome::StartConvert { .. }),
        "应当能开始"
    );
}

#[test]
fn empty_watermark_text_blocks_the_start() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    choose_format(&mut tool, "png");
    assert!(
        matches!(click(&mut tool, "start"), Outcome::Stay),
        "空文字不能开始"
    );
}

#[test]
fn watermark_step_follows_the_fit_step() {
    let mut tool = panel(&["a.png"]);
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    tick(&mut tool, SHRINK, true);
    tick_watermark(&mut tool);
    type_watermark(&mut tool, "pikna");
    tool.form.set_number(WM + wr::OPACITY, 55); // 不透明度
    let (_, job, _) = started(click(&mut tool, "start"));
    assert_eq!(job.request.steps.len(), 2, "先缩小后水印");
    assert!(matches!(job.request.steps[0], Step::Fit { .. }));
    match &job.request.steps[1] {
        Step::Edit(EditOp::Watermark(tw)) => {
            assert_eq!(tw.opacity, 55);
            assert!(tw.w > 0 && tw.h > 0, "蒙版要有尺寸");
        }
        other => panic!("应当是文字水印步骤：{other:?}"),
    }
}

/// 一张 4×4 不透明红图当图片水印（路径、给人看的名字、位图）。
fn red_mark() -> (PathBuf, String, Bitmap) {
    (
        photos().join("mark.png"),
        "mark.png".to_string(),
        Bitmap::from_argb(4, 4, vec![0xFFFF_0000; 16], true),
    )
}

#[test]
fn image_watermark_needs_a_loaded_image() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    choose(&mut tool, WM + wr::TYPE, 1);
    choose_format(&mut tool, "png");
    assert!(
        matches!(click(&mut tool, "start"), Outcome::Stay),
        "没挑图不能开始"
    );

    // 解码失败也不行，原因进状态行
    tool.image_loaded(Err("读不出来".to_string()));
    assert!(matches!(click(&mut tool, "start"), Outcome::Stay));
    assert_eq!(text_of(&tool, WM + wr::NOTE), "读不出来");

    // 解码好了就能开始，步骤是 ImageWatermark
    tool.image_loaded(Ok(red_mark()));
    assert!(text_of(&tool, WM + wr::NOTE).contains("mark.png"));
    let (_, job, _) = started(click(&mut tool, "start"));
    match job.request.steps.first() {
        Some(Step::Edit(EditOp::ImageWatermark(iw))) => {
            assert_eq!(iw.mark.w, 4);
            assert_eq!(iw.opacity, 40, "默认不透明度");
        }
        other => panic!("应当是图片水印步骤：{other:?}"),
    }
}

#[test]
fn browse_button_asks_for_an_image() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    choose(&mut tool, WM + wr::TYPE, 1);
    assert!(matches!(
        click(&mut tool, "wm-browse"),
        Outcome::PickImage(_)
    ));
}

// ---- 水印参数记忆 -------------------------------------------------------------

use crate::config::WatermarkPrefs;

/// 一套什么都动过的文字水印参数。
fn text_wm_prefs() -> WatermarkPrefs {
    WatermarkPrefs {
        on: true,
        image_mode: false,
        text: "样张 勿外传".to_string(),
        font_size: 48,
        color: 2,
        custom_color: 0xFF12_34AB,
        opacity: 55,
        position: 0,
        margin: 24,
        scale_percent: 0,
        image_path: None,
    }
}

fn panel_with_prefs(prefs: &ConvertPrefs) -> Tool {
    open(sources(&["a.png"]), false, false, prefs)
}

fn prefs_with_wm(wm: WatermarkPrefs) -> ConvertPrefs {
    ConvertPrefs {
        watermark: wm,
        ..ConvertPrefs::default()
    }
}

#[test]
fn watermark_prefs_restore_the_fields_when_reopened() {
    let tool = panel_with_prefs(&prefs_with_wm(text_wm_prefs()));
    assert!(tool.form.checked(WM), "「加水印」应当勾着");
    assert!(!tool.form.is_hidden(WM + wr::TEXT), "勾着时文字框该露出来");
    assert_eq!(tool.form.input(WM + wr::TEXT), "样张 勿外传");
    assert_eq!(tool.form.number(WM + wr::FONT_SIZE), 48, "字号");
    assert_eq!(tool.form.selected(WM + wr::COLOR), 2, "颜色");
    assert_eq!(tool.form.number(WM + wr::OPACITY), 55, "不透明度");
    assert_eq!(tool.form.selected(WM + wr::POSITION), 0, "位置");
    assert_eq!(tool.form.number(WM + wr::MARGIN), 24, "边距");
}

#[test]
fn restored_text_watermark_can_start_right_away() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    let mut tool = panel_with_prefs(&prefs_with_wm(text_wm_prefs()));
    // 不换格式不缩小：恢复出来的水印本身就够「有东西要改」
    let outcome = click(&mut tool, "start");
    let (_, job, _, prefs) = started_with_prefs(outcome);
    assert!(
        job.request
            .steps
            .iter()
            .any(|s| matches!(s, Step::Edit(EditOp::Watermark(_)))),
        "第一步就该是文字水印"
    );
    assert_eq!(prefs.watermark.text, "样张 勿外传", "快照记下原文");
    assert_eq!(prefs.watermark.opacity, 55);
}

#[test]
fn watermark_off_by_default_remembers_nothing() {
    let mut tool = panel(&["a.png"]);
    choose_format(&mut tool, "png");
    let (_, _, _, prefs) = started_with_prefs(click(&mut tool, "start"));
    assert!(!prefs.watermark.on, "没勾过就是关着");
    assert!(prefs.watermark.text.is_empty());
}

#[test]
fn image_mode_prefs_report_the_path_for_a_reload() {
    let path = photos().join("mark.png");
    let mut wm = text_wm_prefs();
    wm.image_mode = true;
    wm.scale_percent = 25;
    wm.image_path = Some(path.clone());
    let tool = panel_with_prefs(&prefs_with_wm(wm));
    // 图片模式：行显隐换过来，比例恢复成 25%
    assert!(tool.form.is_hidden(WM + wr::TEXT), "文字框藏起");
    assert!(!tool.form.is_hidden(WM + wr::BROWSE), "选择图片露出");
    assert_eq!(tool.form.selected(WM + wr::SCALE), 1, "按宽度百分比");
    assert_eq!(tool.form.number(WM + wr::PERCENT), 25, "比例");
    // 面板自报要重载这张图，状态行说正在载入而不是「去挑一张」
    assert_eq!(tool.watermark_reload().as_deref(), Some(path.as_path()));
    assert!(
        text_of(&tool, WM + wr::NOTE).contains("载入"),
        "状态行该说正在载入，实际：{}",
        text_of(&tool, WM + wr::NOTE)
    );
}

#[test]
fn no_reload_when_off_or_in_text_mode() {
    let mut wm = text_wm_prefs();
    wm.image_path = Some(photos().join("mark.png"));
    // 文字模式：就算记过路径也不载（路径只是上次图片模式留下的）
    let tool = panel_with_prefs(&prefs_with_wm(wm.clone()));
    assert_eq!(tool.watermark_reload(), None);
    // 没勾水印：不载
    wm.on = false;
    wm.image_mode = true;
    let tool = panel_with_prefs(&prefs_with_wm(wm));
    assert_eq!(tool.watermark_reload(), None);
}

#[test]
fn a_reloaded_image_lands_in_the_next_prefs_snapshot() {
    let path = photos().join("mark.png");
    let mut wm = text_wm_prefs();
    wm.image_mode = true;
    wm.image_path = Some(path.clone());
    let mut tool = panel_with_prefs(&prefs_with_wm(wm));
    choose_format(&mut tool, "png");
    // 后台解码回来了：路径、名字、位图
    let bmp = Bitmap::from_argb(4, 4, vec![0xFFFF_0000; 16], true);
    tool.image_loaded(Ok((path.clone(), "mark.png".to_string(), bmp)));
    assert!(text_of(&tool, WM + wr::NOTE).contains("mark.png"));
    let (_, _, _, prefs) = started_with_prefs(click(&mut tool, "start"));
    assert_eq!(prefs.watermark.image_path.as_deref(), Some(path.as_path()));
    assert!(prefs.watermark.image_mode);
}

#[test]
fn browse_button_starts_next_to_the_loaded_image() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    choose(&mut tool, WM + wr::TYPE, 1);
    // 没挑过时没有起始目录（回退到当前图的位置，由上一层定）
    assert!(matches!(
        click(&mut tool, "wm-browse"),
        Outcome::PickImage(None)
    ));
    // 挑过以后：从那张图所在的文件夹开始
    let path = photos().join("水印").join("mark.png");
    let bmp = Bitmap::from_argb(4, 4, vec![0xFFFF_0000; 16], true);
    tool.image_loaded(Ok((path.clone(), "mark.png".to_string(), bmp)));
    match click(&mut tool, "wm-browse") {
        Outcome::PickImage(start) => assert_eq!(
            start.as_deref(),
            Some(photos().join("水印").as_path()),
            "从上次那张图的文件夹开始"
        ),
        _ => panic!("应当去挑图片"),
    }
}

#[test]
fn a_selection_batch_says_selected_not_the_folder() {
    // 画廊里喂进来的选区：面板顶上照实说“选中的”，不说是哪个文件夹里的
    let tool = open(
        sources(&["a.png", "b.png"]),
        false,
        true,
        &ConvertPrefs::default(),
    );
    let text = text_of(&tool, 0);
    assert!(text.contains("选中"), "{text}");
    assert!(text.contains('2'), "{text}");
    assert!(!text.contains("pics"), "{text}");
    // 文件夹模式照旧说文件夹
    let tool = open(
        sources(&["a.png", "b.png"]),
        false,
        false,
        &ConvertPrefs::default(),
    );
    let text = text_of(&tool, 0);
    assert!(!text.contains("选中"), "{text}");
}

#[test]
fn custom_color_hex_input_follows_the_color_choice() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    assert!(tool.form.is_hidden(WM + wr::HEXC), "预设色时十六进制框藏着");
    choose(&mut tool, WM + wr::COLOR, watermark_rows::CUSTOM);
    assert!(!tool.form.is_hidden(WM + wr::HEXC), "选了自定义就露出来");
    // 切到图片模式：连颜色行一起藏
    choose(&mut tool, WM + wr::TYPE, 1);
    assert!(tool.form.is_hidden(WM + wr::HEXC), "图片模式藏起");
}

#[test]
fn invalid_custom_hex_blocks_the_start_and_says_why() {
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    type_watermark(&mut tool, "pikna");
    choose(&mut tool, WM + wr::COLOR, watermark_rows::CUSTOM);
    let ev = tool.form.set_input(WM + wr::HEXC, "zz");
    assert!(stays(&tool.on_event(ev)));
    // 颜色写不出来：开始按钮不亮，说明区交代原因
    let outcome = click(&mut tool, "start");
    assert!(
        !matches!(outcome, Outcome::StartConvert { .. }),
        "十六进制没写对不能开始"
    );
    let note = text_of(&tool, NOTE);
    assert!(
        note.contains("六位十六进制"),
        "说明区该提十六进制，实际：{note}"
    );
}

#[test]
fn valid_custom_hex_reaches_the_job_and_the_prefs() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    let mut tool = panel(&["a.png"]);
    tick_watermark(&mut tool);
    type_watermark(&mut tool, "pikna");
    choose(&mut tool, WM + wr::COLOR, watermark_rows::CUSTOM);
    let ev = tool.form.set_input(WM + wr::HEXC, "#33cc99");
    assert!(stays(&tool.on_event(ev)));
    let (_, job, _, prefs) = started_with_prefs(click(&mut tool, "start"));
    let step = job
        .request
        .steps
        .iter()
        .find_map(|s| match s {
            Step::Edit(EditOp::Watermark(tw)) => Some(tw),
            _ => None,
        })
        .expect("要有文字水印步骤");
    assert_eq!(step.color, 0xFF33_CC99, "自定义色解进作业");
    assert_eq!(
        prefs.watermark.custom_color, 0xFF33_CC99,
        "快照记下自定义色供下回预填"
    );
    assert_eq!(
        prefs.watermark.color,
        watermark_rows::CUSTOM,
        "下标指着自定义"
    );
}

#[test]
fn custom_color_prefs_prefill_the_input_when_reopened() {
    let mut wm = text_wm_prefs();
    wm.color = watermark_rows::CUSTOM;
    wm.custom_color = 0xFF12_34AB;
    let tool = panel_with_prefs(&prefs_with_wm(wm));
    assert_eq!(tool.form.selected(WM + wr::COLOR), watermark_rows::CUSTOM);
    assert_eq!(tool.form.input(WM + wr::HEXC), "1234ab", "按记住的颜色预填");
    assert!(
        !tool.form.is_hidden(WM + wr::HEXC),
        "自定义恢复出来，框露着"
    );
}
