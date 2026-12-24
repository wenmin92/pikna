use std::time::{Duration, SystemTime};

use pikna_raster::Bitmap;

use super::*;
use crate::codec::{Decoded, Frame};
use crate::edit::EditOp;
use crate::encode::{PngLevel, Sampling};
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::meta::testkit::icc_profile;
use crate::meta::Metadata;
use crate::origin::Origin;
use crate::picture;
use crate::source::Source;
use crate::ui::form::{Key, Mods};

/// 图的尺寸说明那一行。
const ABOUT: usize = 0;

// 没有“无损保存”那一行时各字段的位置
const QUALITY: usize = Rows::new(false).quality;
// 质量以下连着三行 JPEG 选项：大小上限、色度采样、渐进式
const LIMIT: usize = Rows::new(false).jpeg;
const SAMPLING: usize = LIMIT + 1;
const PROGRESSIVE: usize = LIMIT + 2;
// 再往下连着三行颜色选项：颜色数、抖动、PNG 压缩力度
const COLORS: usize = Rows::new(false).colors;
const DITHER: usize = COLORS + 1;
const LEVEL: usize = COLORS + 2;
const META: usize = Rows::new(false).meta;
const STRIP: usize = Rows::new(false).strip;
const PREVIEW: usize = Rows::new(false).preview;
const SIZE: usize = Rows::new(false).size;
const NOTE: usize = Rows::new(false).note;

fn jpeg() -> usize {
    Format::ALL.iter().position(|&f| f == Format::Jpeg).unwrap()
}

fn png() -> usize {
    Format::ALL.iter().position(|&f| f == Format::Png).unwrap()
}

fn bmp() -> usize {
    Format::ALL.iter().position(|&f| f == Format::Bmp).unwrap()
}

#[cfg(feature = "webp")]
fn webp() -> usize {
    Format::ALL.iter().position(|&f| f == Format::Webp).unwrap()
}

/// 一张带 EXIF 与色彩配置的图。
fn tagged(w: usize, h: usize) -> Arc<Picture> {
    let mut pic = picture::blank(w, h);
    pic.meta = Arc::new(Metadata {
        exif: Some(vec![1, 2, 3]),
        icc: Some(icc_profile(b"RGB ", 300, 5)),
        ..Metadata::default()
    });
    Arc::new(pic)
}

/// 一张只带着作者、标题这类 PNG 文字块（没有 EXIF 与色彩配置）的图。
fn captioned(w: usize, h: usize) -> Arc<Picture> {
    let mut pic = picture::blank(w, h);
    pic.meta = Arc::new(Metadata {
        texts: vec![("Title".to_string(), "Sunset".to_string())],
        ..Metadata::default()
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
        cut: None,
        quality: None,
    })
}

#[test]
fn opens_on_the_chosen_format_with_the_remembered_options() {
    let prefs = ExportPrefs {
        quality: 61,
        keep_metadata: false,
        preview: false,
        ..ExportPrefs::default()
    };
    let tool = open(tagged(40, 30), 0, Format::Jpeg, None, &prefs);
    assert_eq!(chosen_format(&tool.form), Format::Jpeg);
    assert_eq!(tool.form.slider(QUALITY), 61.0);
    assert!(!tool.form.checked(META));
    assert!(!tool.form.checked(PREVIEW));
    assert_eq!(text(&tool, ABOUT), "40 × 30 像素");
    assert_eq!(tool.form.title(), "另存为");
}

#[cfg(feature = "webp")]
#[test]
fn webp_offers_lossless_and_lossy_quality() {
    let row = Rows::new(false).webp;
    let mut tool = open_with(tagged(40, 30), Format::Webp, None);
    assert!(
        !tool.form.is_hidden(row) && tool.form.checked(row),
        "默认仍是无损 WebP"
    );
    assert!(tool.form.is_hidden(QUALITY), "无损 WebP 没有质量可调");
    tool.form.set_checked(row, false);
    tool.on_event(Event::Changed(row));
    assert!(!tool.form.is_hidden(QUALITY) && tool.form.field_enabled(QUALITY));
    set_quality(&mut tool, 68.0);
    let choice = state_of(&tool).choice(&tool.form);
    assert!(!choice.opts.webp_lossless);
    assert_eq!(choice.opts.webp_quality, 68);
    assert!(!choice.prefs.webp_lossless);
    // 选别的格式时，这一项不占地方
    choose(&mut tool, png());
    assert!(tool.form.is_hidden(row));
    choose(&mut tool, webp());
    assert!(!tool.form.is_hidden(row));
}

#[test]
fn the_quality_slider_is_only_for_jpeg() {
    let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
    assert!(!tool.form.is_hidden(QUALITY) && tool.form.field_enabled(QUALITY));
    choose(&mut tool, png());
    assert!(
        tool.form.is_hidden(QUALITY),
        "存成 PNG，质量同它无关，不占地方"
    );
    choose(&mut tool, jpeg());
    assert!(!tool.form.is_hidden(QUALITY) && tool.form.field_enabled(QUALITY));
}

#[cfg(feature = "avif-out")]
fn avif() -> usize {
    Format::ALL.iter().position(|&f| f == Format::Avif).unwrap()
}

#[cfg(feature = "avif-out")]
#[test]
fn avif_shows_the_quality_slider_but_not_the_jpeg_rows() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    assert!(tool.form.is_hidden(QUALITY), "PNG 没有质量滑块");
    choose(&mut tool, avif());
    assert!(!tool.form.is_hidden(QUALITY) && tool.form.field_enabled(QUALITY));
    assert!(tool.form.is_hidden(LIMIT), "大小上限是 JPEG 的");
    assert!(tool.form.is_hidden(SAMPLING), "色度采样是 JPEG 的");
    assert!(tool.form.is_hidden(PROGRESSIVE), "渐进式是 JPEG 的");
    set_quality(&mut tool, 72.0);
    let choice = state_of(&tool).choice(&tool.form);
    assert_eq!(choice.opts.avif_quality, 72);
    choose(&mut tool, png());
    assert!(tool.form.is_hidden(QUALITY), "换回 PNG 就收起来");
}

/// “保留 EXIF……”那一项在、而且能用。
fn meta_live(tool: &Tool) -> bool {
    !tool.form.is_hidden(META) && tool.form.field_enabled(META)
}

#[test]
fn metadata_can_be_kept_only_where_the_format_and_the_picture_allow() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    assert!(meta_live(&tool));
    choose(&mut tool, bmp());
    assert!(tool.form.is_hidden(META), "BMP 装不下，这一项就不摆着");
    // 图本身没有 EXIF 与配置文件：格式装得下，但没什么可保留的——摆着，灰着
    let mut bare = open_with(Arc::new(picture::blank(40, 30)), Format::Png, None);
    assert!(!bare.form.is_hidden(META) && !bare.form.field_enabled(META));
    choose(&mut bare, jpeg());
    assert!(!bare.form.is_hidden(META) && !bare.form.field_enabled(META));
}

#[test]
fn text_blocks_alone_are_worth_keeping_but_only_in_a_png() {
    let mut tool = open_with(captioned(40, 30), Format::Png, None);
    assert!(meta_live(&tool), "PNG 带得走作者、标题这些文字块");
    choose(&mut tool, jpeg());
    assert!(
        !tool.form.is_hidden(META) && !tool.form.field_enabled(META),
        "JPEG 里没有它们的位置，图里也没有别的可带"
    );
    choose(&mut tool, bmp());
    assert!(tool.form.is_hidden(META));
    choose(&mut tool, png());
    assert!(meta_live(&tool));
}

#[test]
fn text_blocks_go_to_the_encoder_only_when_the_row_is_ticked() {
    let pic = captioned(40, 30);
    let mut tool = open_with(pic.clone(), Format::Png, None);
    let Outcome::SaveTo(kept) = tool.on_event(Event::Button("save")) else {
        panic!("应该交出选择");
    };
    let carried = kept.opts.meta.expect("勾着保留，图里也有文字块");
    assert_eq!(carried.texts, pic.meta.texts);

    tool.form.set_checked(META, false);
    tool.on_event(Event::Changed(META));
    let Outcome::SaveTo(dropped) = tool.on_event(Event::Button("save")) else {
        panic!("应该交出选择");
    };
    assert!(dropped.opts.meta.is_none());
    assert!(!dropped.prefs.keep_metadata);

    // 存成 JPEG：没有可带的，什么也不交；勾着的偏好照旧记下
    let mut tool = open_with(pic, Format::Jpeg, None);
    let Outcome::SaveTo(jpeg) = tool.on_event(Event::Button("save")) else {
        panic!("应该交出选择");
    };
    assert!(jpeg.opts.meta.is_none());
    assert!(jpeg.prefs.keep_metadata);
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
        cut: None,
        quality: None,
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
        cut: None,
        quality: None,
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
    // 默认勾着（分享场景隐私优先）；取消它，参数与记下的选择都跟着变
    assert!(tool.form.checked(STRIP), "另存为默认勾上去掉位置");
    tool.form.set_checked(STRIP, false);
    tool.on_event(Event::Changed(STRIP));
    let Outcome::SaveTo(choice) = tool.on_event(Event::Button("save")) else {
        panic!("应该交出选择");
    };
    assert_eq!(choice.format, Format::Jpeg);
    assert_eq!(choice.opts.jpeg_quality, 72);
    assert!(!choice.opts.strip_location, "没勾就没有");
    let meta = choice.opts.meta.expect("勾着保留，图里也有");
    assert_eq!(meta.exif, Some(vec![1, 2, 3]));
    assert_eq!(
        choice.prefs,
        ExportPrefs {
            quality: 72,
            webp_lossless: true,
            jpeg: JpegPrefs::default(),
            colors: ColorPrefs::default(),
            keep_metadata: true,
            strip_location: false,
            preview: true,
            lossless: true,
        }
    );
    // 不动 JPEG 的几项，交出去的就是普通的编码参数
    assert_eq!(choice.opts.jpeg_sampling, Sampling::Auto);
    assert!(!choice.opts.jpeg_progressive);
    assert_eq!(choice.opts.jpeg_max_bytes, None);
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
    let ev = tool.form.key(Key::Escape, Mods::default());
    assert!(matches!(tool.on_event(ev), Outcome::Abandon));
}

#[test]
fn enter_saves_without_touching_the_mouse() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    let ev = tool.form.key(Key::Enter, Mods::default());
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
fn a_document_says_which_page_is_saved_and_never_keeps_them_all() {
    let page = |argb: u32| Frame {
        bmp: Bitmap::from_argb(6, 4, vec![argb; 24], true),
        delay: Duration::ZERO,
    };
    let mut d = Decoded::of(vec![page(0xFFFF0000), page(0xFF00FF00)], "TIFF", None);
    d.paged = true;
    let doc = Arc::new(Picture::from_decoded(d));
    let mut tool = open(doc, 1, Format::Png, None, &ExportPrefs::default());
    assert_eq!(text(&tool, ABOUT), "6 × 4 像素 · 2 页文档");
    assert_eq!(text(&tool, NOTE), "只保存当前这一页（第 2 页）");
    // 就算目标格式存得了动画，页也不是动画的帧
    #[cfg(feature = "gif")]
    {
        let gif = Format::ALL.iter().position(|&f| f == Format::Gif).unwrap();
        choose(&mut tool, gif);
        assert_eq!(text(&tool, NOTE), "只保存当前这一页（第 2 页）");
        let measured = ask(&mut tool).unwrap().run().unwrap();
        assert_eq!(measured.preview.unwrap().frames.len(), 1);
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
    let written = encode::encode_picture(&pic, 0, choice.format, &choice.opts)
        .unwrap()
        .bytes;
    assert_eq!(measured.bytes, written.len() as u64);
    assert!(answer(&mut tool, est.ticket, Ok(measured)));
    assert!(text(&tool, SIZE).contains(&human_size(written.len() as u64)));
}

// ——— JPEG 的大小上限、采样与渐进式 ———

fn set_limit(tool: &mut Tool, kb: i64) {
    tool.form.set_number(LIMIT, kb);
    tool.on_event(Event::Changed(LIMIT));
}

fn set_sampling(tool: &mut Tool, sampling: Sampling) {
    let k = Sampling::ALL.iter().position(|&s| s == sampling).unwrap();
    tool.form.set_selected(SAMPLING, k);
    tool.on_event(Event::Changed(SAMPLING));
}

fn set_progressive(tool: &mut Tool, on: bool) {
    tool.form.set_checked(PROGRESSIVE, on);
    tool.on_event(Event::Changed(PROGRESSIVE));
}

/// 一张满是杂点的图：JPEG 压出来的大小随质量差得很远，上限才有的找。
fn noisy(w: usize, h: usize) -> Arc<Picture> {
    let mut seed = 12_345_u32;
    let px = (0..w * h)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            0xFF00_0000 | (seed >> 8)
        })
        .collect();
    Arc::new(Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(w, h, px, true),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    )))
}

#[test]
fn the_jpeg_rows_are_only_for_recompressing_to_jpeg() {
    let rows = [QUALITY, LIMIT, SAMPLING, PROGRESSIVE];
    let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
    assert!(rows.iter().all(|&row| !tool.form.is_hidden(row)));
    assert!(rows.iter().all(|&row| tool.form.field_enabled(row)));
    choose(&mut tool, png());
    assert!(rows.iter().all(|&row| tool.form.is_hidden(row)));
    choose(&mut tool, jpeg());
    assert!(rows.iter().all(|&row| !tool.form.is_hidden(row)));
    assert!(rows.iter().all(|&row| tool.form.field_enabled(row)));
    // 它们和质量一样，夹在格式与颜色选项之间
    assert_eq!(LIMIT, QUALITY + 1);
    assert_eq!(COLORS, PROGRESSIVE + 2);
    // 颜色的三行之后才是“保留 EXIF”
    assert_eq!(META, LEVEL + 1);
}

#[test]
fn the_jpeg_options_are_handed_over_and_remembered() {
    let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
    set_limit(&mut tool, 150);
    set_sampling(&mut tool, Sampling::Quarter);
    set_progressive(&mut tool, true);
    let choice = save_choice(&mut tool);
    assert_eq!(choice.opts.jpeg_max_bytes, Some(150 * 1024));
    assert_eq!(choice.opts.jpeg_sampling, Sampling::Quarter);
    assert!(choice.opts.jpeg_progressive);
    let remembered = JpegPrefs {
        sampling: Sampling::Quarter,
        progressive: true,
        max_kb: 150,
    };
    assert_eq!(choice.prefs.jpeg, remembered);
    // 存成 PNG：这些不递给编码器，偏好照记（回头再存 JPEG 还在）
    choose(&mut tool, png());
    let other = save_choice(&mut tool);
    assert_eq!(other.opts.jpeg_max_bytes, None);
    assert_eq!(other.opts.jpeg_sampling, Sampling::Auto);
    assert!(!other.opts.jpeg_progressive);
    assert_eq!(other.prefs.jpeg, remembered);
}

#[test]
fn the_remembered_jpeg_options_decide_the_starting_state() {
    let prefs = ExportPrefs {
        jpeg: JpegPrefs {
            sampling: Sampling::Half,
            progressive: true,
            max_kb: 80,
        },
        ..ExportPrefs::default()
    };
    let tool = open(tagged(40, 30), 0, Format::Jpeg, None, &prefs);
    assert_eq!(tool.form.number(LIMIT), 80);
    assert_eq!(Sampling::ALL[tool.form.selected(SAMPLING)], Sampling::Half);
    assert!(tool.form.checked(PROGRESSIVE));
    // 什么都没记过：不限大小、自动采样、基线
    let fresh = open_with(tagged(40, 30), Format::Jpeg, None);
    assert_eq!(fresh.form.number(LIMIT), 0);
    assert_eq!(fresh.form.selected(SAMPLING), 0);
    assert!(!fresh.form.checked(PROGRESSIVE));
}

#[test]
fn every_jpeg_option_changes_the_file_so_it_is_measured_again() {
    let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
    let est = ask(&mut tool).unwrap();
    assert!(answer(&mut tool, est.ticket, sized(5000)));
    assert!(ask(&mut tool).is_none());
    set_progressive(&mut tool, true);
    let second = ask(&mut tool).expect("渐进式改了文件");
    assert!(second.opts.jpeg_progressive);
    answer(&mut tool, second.ticket, sized(4800));
    set_sampling(&mut tool, Sampling::Half);
    let third = ask(&mut tool).expect("采样改了文件");
    assert_eq!(third.opts.jpeg_sampling, Sampling::Half);
    answer(&mut tool, third.ticket, sized(4900));
    set_limit(&mut tool, 3);
    let fourth = ask(&mut tool).expect("大小上限改了文件");
    assert_eq!(fourth.opts.jpeg_max_bytes, Some(3 * 1024));
    answer(&mut tool, fourth.ticket, sized(3000));
    assert!(ask(&mut tool).is_none());
    // 存成 PNG 用不上这些：改了也不必再量
    choose(&mut tool, png());
    let png_est = ask(&mut tool).expect("换了格式要量");
    answer(&mut tool, png_est.ticket, sized(900));
    set_progressive(&mut tool, false);
    set_limit(&mut tool, 0);
    set_sampling(&mut tool, Sampling::Full);
    assert!(ask(&mut tool).is_none());
}

#[test]
fn the_quality_the_limit_settled_on_is_shown_with_the_size() {
    let shown = |quality: Option<u8>, bytes: u64, limit_kb: i64| {
        let mut tool = open_with(tagged(40, 30), Format::Jpeg, Some(1_000_000));
        if limit_kb > 0 {
            set_limit(&mut tool, limit_kb);
        }
        let est = ask(&mut tool).unwrap();
        let measured = Ok(Measured {
            bytes,
            preview: None,
            cut: None,
            quality,
        });
        answer(&mut tool, est.ticket, measured);
        text(&tool, SIZE)
    };
    let fitted = shown(Some(73), 190_000, 200);
    assert!(
        fitted.starts_with(&format!("保存后  {}（质量 73）", human_size(190_000))),
        "{fitted}"
    );
    // 压到最低还是超了，要明说，免得人以为上限守住了
    let hopeless = shown(Some(1), 300_000, 200);
    assert!(hopeless.contains("（质量 1，仍超出上限）"), "{hopeless}");
    // 没设上限：和从前一样，只有大小
    let plain = shown(None, 190_000, 0);
    assert!(!plain.contains("质量"), "{plain}");
    for t in [&fitted, &hopeless, &plain] {
        assert_eq!(t.lines().count(), 2, "两行高度不变：{t}");
        assert!(t.contains("原文件"), "{t}");
    }
}

#[test]
fn a_real_measurement_under_a_limit_matches_what_saving_writes() {
    let pic = noisy(160, 120);
    let mut tool = open_with(pic.clone(), Format::Jpeg, None);
    set_limit(&mut tool, 12);
    set_sampling(&mut tool, Sampling::Quarter);
    set_progressive(&mut tool, true);
    let est = ask(&mut tool).unwrap();
    let measured = est.run().unwrap();
    let quality = measured
        .quality
        .expect("设了上限，量出来的结果带着实际的质量");
    assert!(measured.bytes <= 12 * 1024, "{} 字节", measured.bytes);
    assert!(quality < 90, "杂点图在质量 90 下远超 12 KB：{quality}");
    let choice = save_choice(&mut tool);
    let written = encode::encode_picture(&pic, 0, choice.format, &choice.opts).unwrap();
    assert_eq!(measured.bytes, written.bytes.len() as u64);
    assert_eq!(written.quality, measured.quality);
    assert!(answer(&mut tool, est.ticket, Ok(measured)));
    assert!(text(&tool, SIZE).contains(&format!("（质量 {quality}）")));
    // 预览的画面就是按这个质量压出来的
    assert!(state_of(&tool).preview(&tool.form).is_some());
}

// ——— PNG、GIF、BMP 的颜色数、抖动与 PNG 压缩力度 ———

/// 把颜色数滑块拨到第 `step` 档（1 档是 2 色，8 档是 256 色，9 档是全彩）。
fn set_colors(tool: &mut Tool, step: f64) {
    tool.form.set_slider(COLORS, step);
    tool.on_event(Event::Changed(COLORS));
}

fn set_dither(tool: &mut Tool, on: bool) {
    tool.form.set_checked(DITHER, on);
    tool.on_event(Event::Changed(DITHER));
}

fn set_level(tool: &mut Tool, level: PngLevel) {
    let k = PngLevel::ALL.iter().position(|&l| l == level).unwrap();
    tool.form.set_selected(LEVEL, k);
    tool.on_event(Event::Changed(LEVEL));
}

/// 一行现在的样子：不在（同格式无关，藏起来了）、灰着（要先改别的选项才起作用）、能用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Gone,
    Grey,
    Live,
}

/// 颜色那三行各自的样子。
fn colour_rows(tool: &Tool) -> [Row; 3] {
    [COLORS, DITHER, LEVEL].map(|row| {
        if tool.form.is_hidden(row) {
            Row::Gone
        } else if tool.form.field_enabled(row) {
            Row::Live
        } else {
            Row::Grey
        }
    })
}

#[test]
fn the_colour_rows_follow_the_format() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    assert_eq!(
        colour_rows(&tool),
        [Row::Live, Row::Grey, Row::Live],
        "全彩时抖动没有用"
    );
    set_colors(&mut tool, 5.0);
    assert_eq!(colour_rows(&tool), [Row::Live, Row::Live, Row::Live]);
    choose(&mut tool, bmp());
    assert_eq!(
        colour_rows(&tool),
        [Row::Live, Row::Live, Row::Gone],
        "BMP 没有压缩力度"
    );
    choose(&mut tool, jpeg());
    assert_eq!(colour_rows(&tool), [Row::Gone, Row::Gone, Row::Gone]);
    choose(&mut tool, png());
    assert_eq!(
        colour_rows(&tool),
        [Row::Live, Row::Live, Row::Live],
        "换回来又有用了"
    );
}

#[cfg(feature = "gif")]
#[test]
fn gif_always_reduces_so_its_dithering_row_is_open_even_at_full_colour() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    let gif = Format::ALL.iter().position(|&f| f == Format::Gif).unwrap();
    choose(&mut tool, gif);
    assert_eq!(colour_rows(&tool), [Row::Live, Row::Live, Row::Gone]);
}

#[test]
fn the_remembered_colour_options_decide_the_starting_state() {
    let remembered = ColorPrefs {
        colors: 16,
        dither: true,
        png_level: PngLevel::Fast,
    };
    let prefs = ExportPrefs {
        colors: remembered,
        ..ExportPrefs::default()
    };
    let tool = open(tagged(40, 30), 0, Format::Png, None, &prefs);
    assert_eq!(color_rows::read(&tool.form, COLORS), remembered);
    // 什么都没记过：全彩、不抖动、标准压缩
    let fresh = open_with(tagged(40, 30), Format::Png, None);
    assert_eq!(color_rows::read(&fresh.form, COLORS), ColorPrefs::default());
}

#[test]
fn the_colour_options_are_handed_over_and_remembered() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    set_colors(&mut tool, 6.0);
    set_dither(&mut tool, true);
    set_level(&mut tool, PngLevel::Best);
    let choice = save_choice(&mut tool);
    assert_eq!(choice.opts.colors, Some(64));
    assert!(choice.opts.dither);
    assert_eq!(choice.opts.png_level, PngLevel::Best);
    let remembered = ColorPrefs {
        colors: 64,
        dither: true,
        png_level: PngLevel::Best,
    };
    assert_eq!(choice.prefs.colors, remembered);
    // 存成 JPEG：这些不递给编码器，偏好照记（回头再存 PNG 还在）
    choose(&mut tool, jpeg());
    let other = save_choice(&mut tool);
    assert_eq!(other.opts.colors, None);
    assert!(!other.opts.dither);
    assert_eq!(other.opts.png_level, PngLevel::Normal);
    assert_eq!(other.prefs.colors, remembered);
    // 存成 BMP：颜色数与抖动照给，PNG 的压缩力度用不上
    choose(&mut tool, bmp());
    let bmp = save_choice(&mut tool);
    assert_eq!(bmp.opts.colors, Some(64));
    assert!(bmp.opts.dither);
    assert_eq!(bmp.opts.png_level, PngLevel::Normal);
}

#[test]
fn the_colour_options_change_the_file_so_it_is_measured_again() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    let est = ask(&mut tool).unwrap();
    assert_eq!(est.opts.colors, None);
    assert!(answer(&mut tool, est.ticket, sized(5000)));
    assert!(ask(&mut tool).is_none());
    set_colors(&mut tool, 4.0);
    let second = ask(&mut tool).expect("颜色数改了文件");
    assert_eq!(second.opts.colors, Some(16));
    answer(&mut tool, second.ticket, sized(2000));
    set_dither(&mut tool, true);
    let third = ask(&mut tool).expect("减了色，抖动改了文件");
    assert!(third.opts.dither);
    answer(&mut tool, third.ticket, sized(2400));
    set_level(&mut tool, PngLevel::Best);
    let fourth = ask(&mut tool).expect("压缩力度改了文件的大小");
    assert_eq!(fourth.opts.png_level, PngLevel::Best);
    answer(&mut tool, fourth.ticket, sized(2300));
    assert!(ask(&mut tool).is_none());
}

#[test]
fn colour_options_that_do_not_apply_leave_the_file_alone() {
    // PNG 不减色时，抖动不起作用
    let mut png_tool = open_with(tagged(40, 30), Format::Png, None);
    let est = ask(&mut png_tool).unwrap();
    answer(&mut png_tool, est.ticket, sized(100));
    set_dither(&mut png_tool, true);
    assert!(ask(&mut png_tool).is_none());
    // BMP 不压缩，没有压缩力度可言
    let mut bmp_tool = open_with(tagged(40, 30), Format::Bmp, None);
    let est = ask(&mut bmp_tool).unwrap();
    answer(&mut bmp_tool, est.ticket, sized(100));
    set_level(&mut bmp_tool, PngLevel::Best);
    assert!(ask(&mut bmp_tool).is_none());
    // JPEG 没有颜色选项
    let mut jpeg_tool = open_with(tagged(40, 30), Format::Jpeg, None);
    let est = ask(&mut jpeg_tool).unwrap();
    answer(&mut jpeg_tool, est.ticket, sized(100));
    set_colors(&mut jpeg_tool, 3.0);
    set_dither(&mut jpeg_tool, true);
    set_level(&mut jpeg_tool, PngLevel::Fast);
    assert!(ask(&mut jpeg_tool).is_none());
}

#[test]
fn reducing_a_translucent_png_says_what_happens_to_the_soft_edges() {
    let translucent = Arc::new(Picture::from_decoded(Decoded::of(
        vec![Frame {
            bmp: Bitmap::from_argb(4, 4, vec![0x8040_4040; 16], false),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    )));
    let mut tool = open_with(translucent, Format::Png, None);
    assert_eq!(text(&tool, NOTE), "", "PNG 照原样存，没什么好提醒的");
    set_colors(&mut tool, 4.0);
    assert!(
        text(&tool, NOTE).contains("半透明"),
        "{}",
        text(&tool, NOTE)
    );
    set_colors(&mut tool, 9.0);
    assert_eq!(text(&tool, NOTE), "");
    // 不透明的图没有半透明处，不必提醒
    let mut opaque = open_with(tagged(40, 30), Format::Png, None);
    set_colors(&mut opaque, 4.0);
    assert_eq!(text(&opaque, NOTE), "");
}

#[test]
fn reducing_the_colours_makes_the_preview_worth_having() {
    let mut tool = open_with(tagged(40, 30), Format::Png, None);
    assert!(
        !tool.form.field_enabled(PREVIEW),
        "PNG 全彩：一个像素都不变"
    );
    let est = ask(&mut tool).unwrap();
    assert!(!est.preview);
    answer(&mut tool, est.ticket, sized(100));
    set_colors(&mut tool, 4.0);
    assert!(tool.form.field_enabled(PREVIEW), "减了色，画面就变了");
    let reduced = ask(&mut tool).unwrap();
    assert!(reduced.preview, "预览压缩之后的样子，包括减色");
    set_colors(&mut tool, 9.0);
    assert!(!tool.form.field_enabled(PREVIEW));
}

#[test]
fn a_real_measurement_of_a_reduced_picture_matches_what_saving_writes() {
    let pic = noisy(80, 60);
    let mut tool = open_with(pic.clone(), Format::Png, None);
    set_colors(&mut tool, 4.0);
    set_dither(&mut tool, true);
    let est = ask(&mut tool).unwrap();
    let measured = est.run().unwrap();
    let choice = save_choice(&mut tool);
    let written = encode::encode_picture(&pic, 0, choice.format, &choice.opts).unwrap();
    assert_eq!(measured.bytes, written.bytes.len() as u64);
    // 预览是减色之后的样子：杂点图一减到 16 色，不同颜色的数目不超过 16
    let preview = measured.preview.as_ref().expect("减了色，要给预览");
    let mut seen: Vec<u32> = preview.frames[0].pyr.base().px.clone();
    seen.sort_unstable();
    seen.dedup();
    assert!(seen.len() <= 16, "{} 种颜色", seen.len());
    assert!(answer(&mut tool, est.ticket, Ok(measured)));
}

// ——— 无损保存 ———

/// 有“无损保存”那一行时，各字段的位置。
const LOSSLESS: usize = 2;
const L_QUALITY: usize = Rows::new(true).quality;
const L_LIMIT: usize = Rows::new(true).jpeg;
const L_META: usize = Rows::new(true).meta;
const L_PREVIEW: usize = Rows::new(true).preview;
const L_SIZE: usize = Rows::new(true).size;
const L_NOTE: usize = Rows::new(true).note;

/// 一张像是从 JPEG 文件打开的图（来源只记着个名字，面板自己不去读它）。
fn from_jpeg(w: usize, h: usize) -> Arc<Picture> {
    let mut pic = picture::blank(w, h);
    pic.meta = Arc::new(Metadata {
        exif: Some(vec![1, 2, 3]),
        icc: None,
        ..Metadata::default()
    });
    pic.origin = Origin::new(
        &Source::file("photo.jpg"),
        Some((SystemTime::UNIX_EPOCH, 1)),
        1,
    );
    Arc::new(pic)
}

fn save_choice(tool: &mut Tool) -> Choice {
    let Outcome::SaveTo(choice) = tool.on_event(Event::Button("save")) else {
        panic!("应该交出选择");
    };
    choice
}

fn set_lossless(tool: &mut Tool, on: bool) {
    tool.form.set_checked(LOSSLESS, on);
    tool.on_event(Event::Changed(LOSSLESS));
}

#[test]
fn only_a_picture_that_came_from_a_jpeg_has_the_lossless_row() {
    let plain = open_with(tagged(40, 30), Format::Jpeg, None);
    assert_eq!(state_of(&plain).rows, Rows::new(false));
    let tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    assert_eq!(state_of(&tool).rows, Rows::new(true));
    assert!(tool.form.checked(LOSSLESS), "默认就是无损");
    assert!(tool.form.field_enabled(LOSSLESS));
}

#[test]
fn lossless_saving_switches_off_what_only_recompression_needs() {
    let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    assert!(
        !tool.form.field_enabled(L_QUALITY),
        "不重新压缩，没有质量可调"
    );
    assert!(!tool.form.field_enabled(L_META), "元数据一律原样带走");
    assert!(!tool.form.field_enabled(L_PREVIEW), "画面一个像素不变");
    let jpeg_rows = L_LIMIT..L_LIMIT + jpeg_rows::ROWS;
    assert!(jpeg_rows.clone().all(|row| !tool.form.field_enabled(row)));
    // 取消勾选：回到重新压缩
    set_lossless(&mut tool, false);
    assert!(jpeg_rows.clone().all(|row| tool.form.field_enabled(row)));
    assert!(tool.form.field_enabled(L_QUALITY));
    assert!(tool.form.field_enabled(L_META));
    assert!(tool.form.field_enabled(L_PREVIEW));
    // 换成别的格式：无损保存与质量同它无关，不摆着
    set_lossless(&mut tool, true);
    choose(&mut tool, png());
    assert!(tool.form.is_hidden(LOSSLESS));
    assert!(tool.form.is_hidden(L_QUALITY));
    assert!(
        !tool.form.is_hidden(L_META) && tool.form.field_enabled(L_META),
        "PNG 装得下，可以保留"
    );
    // 换回 JPEG：回来了，勾选照旧
    choose(&mut tool, jpeg());
    assert!(!tool.form.is_hidden(LOSSLESS) && tool.form.checked(LOSSLESS));
    assert!(!tool.form.is_hidden(L_QUALITY) && !tool.form.field_enabled(L_QUALITY));
}

#[test]
fn a_lossless_measurement_goes_back_to_the_original_file_and_ignores_quality() {
    let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    let est = ask(&mut tool).unwrap();
    assert!(est.opts.lossless);
    assert!(!est.preview, "画面本来就一个像素不变，没有预览可看");
    assert!(est.opts.meta.is_none(), "元数据由原文件带，不走编码器");
    answer(&mut tool, est.ticket, sized(5000));
    // 质量与它无关：值变了，文件也不会变，不必重新量
    tool.form.set_slider(L_QUALITY, 20.0);
    tool.on_event(Event::Changed(L_QUALITY));
    assert!(ask(&mut tool).is_none());
    assert!(text(&tool, L_SIZE).contains(&human_size(5000)));
}

#[test]
fn saving_hands_over_the_lossless_flag_and_remembers_the_preference() {
    let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    let choice = save_choice(&mut tool);
    assert_eq!(choice.format, Format::Jpeg);
    assert!(choice.opts.lossless && choice.prefs.lossless);
    // 取消勾选：交出的是重新压缩，偏好记下“不要无损”
    set_lossless(&mut tool, false);
    let lossy = save_choice(&mut tool);
    assert!(!lossy.opts.lossless && !lossy.prefs.lossless);
    // 存成别的格式：不无损；勾选原样记着
    set_lossless(&mut tool, true);
    choose(&mut tool, png());
    let other = save_choice(&mut tool);
    assert!(!other.opts.lossless);
    assert!(other.prefs.lossless);
}

#[test]
fn the_remembered_preference_decides_the_starting_state() {
    let prefs = ExportPrefs {
        lossless: false,
        ..ExportPrefs::default()
    };
    let tool = open(from_jpeg(40, 30), 0, Format::Jpeg, None, &prefs);
    assert!(!tool.form.checked(LOSSLESS));
    assert!(tool.form.field_enabled(L_QUALITY));
    // 没有这一行的图碰不到它：偏好原样带回去
    for remembered in [true, false] {
        let prefs = ExportPrefs {
            lossless: remembered,
            ..ExportPrefs::default()
        };
        let mut tool = open(tagged(40, 30), 0, Format::Jpeg, None, &prefs);
        let choice = save_choice(&mut tool);
        assert!(!choice.opts.lossless);
        assert_eq!(choice.prefs.lossless, remembered);
    }
}

#[test]
fn a_remembered_choice_is_what_the_untouched_panel_would_hand_over() {
    let prefs = ExportPrefs {
        quality: 77,
        keep_metadata: false,
        lossless: true,
        ..ExportPrefs::default()
    };
    let cases = [
        (from_jpeg(40, 30), Format::Jpeg),
        (tagged(40, 30), Format::Jpeg),
        (tagged(40, 30), Format::Png),
        (captioned(40, 30), Format::Png),
        (tagged(40, 30), Format::Bmp),
    ];
    for (pic, format) in cases {
        let mut tool = open(pic.clone(), 0, format, None, &prefs);
        let panel = save_choice(&mut tool);
        let direct = remembered_choice(pic, 0, format, &prefs);
        assert_eq!(direct.format, panel.format, "{format:?}");
        assert_eq!(direct.prefs, panel.prefs, "{format:?}");
        assert_eq!(
            direct.opts.jpeg_quality, panel.opts.jpeg_quality,
            "{format:?}"
        );
        assert_eq!(direct.opts.lossless, panel.opts.lossless, "{format:?}");
        assert_eq!(
            direct.opts.meta.is_some(),
            panel.opts.meta.is_some(),
            "{format:?}"
        );
        assert_eq!(direct.opts.comment, panel.opts.comment, "{format:?}");
    }
    // 记着的选项真的起作用：这张图来自 JPEG，默认无损；偏好改成重新压缩，就按质量 77 压
    let recompress = ExportPrefs {
        lossless: false,
        ..prefs.clone()
    };
    let direct = remembered_choice(from_jpeg(40, 30), 0, Format::Jpeg, &recompress);
    assert!(!direct.opts.lossless);
    assert_eq!(direct.opts.jpeg_quality, 77);
}

#[test]
fn when_lossless_fails_it_falls_back_to_recompression_and_says_why() {
    let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    let est = ask(&mut tool).unwrap();
    assert!(est.opts.lossless);
    assert!(answer(
        &mut tool,
        est.ticket,
        Err("原文件已被改动或移走".into())
    ));
    // 不堵死：保存键照样能按，只是改成了重新压缩
    assert_eq!(tool.form.button_enabled("save"), Some(true));
    assert!(!tool.form.checked(LOSSLESS));
    assert!(
        !tool.form.field_enabled(LOSSLESS),
        "这一回做不成，别再让人勾"
    );
    assert!(tool.form.field_enabled(L_QUALITY));
    let note = text(&tool, L_NOTE);
    assert!(note.contains("无法无损保存"), "{note}");
    assert!(note.contains("原文件已被改动或移走"), "{note}");
    assert_eq!(note.lines().count(), 2);
    // 接着按重新压缩去量
    let again = ask(&mut tool).expect("改成了重新压缩，要重新量");
    assert!(!again.opts.lossless);
    // 说明跟着格式走：换成 PNG 就不必再提这件事
    choose(&mut tool, png());
    assert!(!text(&tool, L_NOTE).contains("无法无损保存"));
    choose(&mut tool, jpeg());
    // 用户的偏好不因此丢掉：是文件的问题，不是用户不想要无损
    let choice = save_choice(&mut tool);
    assert!(!choice.opts.lossless);
    assert!(choice.prefs.lossless);
}

#[test]
fn the_cut_edges_are_reported_in_the_note() {
    let note_after = |cut: Option<(usize, usize)>| {
        let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
        let est = ask(&mut tool).unwrap();
        let measured = Ok(Measured {
            bytes: 100,
            preview: None,
            cut,
            quality: None,
        });
        answer(&mut tool, est.ticket, measured);
        text(&tool, L_NOTE)
    };
    assert!(note_after(Some((13, 0))).contains("宽会少 13 像素"));
    assert!(note_after(Some((0, 5))).contains("高会少 5 像素"));
    let both = note_after(Some((3, 4)));
    assert!(both.contains("宽少 3") && both.contains("高少 4"), "{both}");
    let none = note_after(None);
    assert!(!none.contains("为保持无损"), "{none}");
}

#[test]
fn the_note_keeps_its_height_whatever_the_state() {
    let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    assert_eq!(text(&tool, L_NOTE).lines().count(), 2);
    for index in 0..Format::ALL.len() {
        choose(&mut tool, index);
        assert_eq!(text(&tool, L_NOTE).lines().count(), 2, "格式 {index}");
    }
    // 没有无损那一行的面板：还是一行（只有提醒才有字）
    let plain = open_with(tagged(40, 30), Format::Jpeg, None);
    assert_eq!(text(&plain, NOTE).lines().count(), 0);
}

#[test]
fn a_real_lossless_measurement_matches_what_saving_writes_and_reports_the_cut() {
    let dir = std::env::temp_dir().join(format!("pikna-export-lossless-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("odd.jpg");
    let bytes = include_bytes!("../../../../tests/lossless/b420-61x45.jpg");
    std::fs::write(&path, bytes).unwrap();
    let pic = Picture::load(&Source::file(&path)).expect("能打开");
    // 61 不是 16 的倍数：左右翻转要把右边不满一块的 13 列切掉
    let flipped = Arc::new(EditOp::FlipH.apply_to(&pic));

    let mut tool = open_with(flipped.clone(), Format::Jpeg, Some(bytes.len() as u64));
    let est = ask(&mut tool).unwrap();
    let measured = est.run().unwrap();
    assert_eq!(measured.cut, Some((13, 0)));
    let choice = save_choice(&mut tool);
    assert!(choice.opts.lossless);
    let written = encode::encode_picture(&flipped, 0, choice.format, &choice.opts)
        .unwrap()
        .bytes;
    assert_eq!(measured.bytes, written.len() as u64);
    assert!(answer(&mut tool, est.ticket, Ok(measured)));
    assert!(text(&tool, L_NOTE).contains("宽会少 13 像素"));

    // 原文件被换掉之后再量：说明白原因，改成重新压缩，不卡死
    std::thread::sleep(Duration::from_millis(30));
    std::fs::write(&path, [0u8; 10]).unwrap();
    let mut tool = open_with(flipped, Format::Jpeg, None);
    let est = ask(&mut tool).unwrap();
    let Err(why) = est.run() else {
        panic!("原文件已经换了，不该量得出来");
    };
    assert!(why.contains("改动"), "{why}");
    assert!(answer(&mut tool, est.ticket, Err(why)));
    assert!(text(&tool, L_NOTE).contains("无法无损保存"));
    assert_eq!(tool.form.button_enabled("save"), Some(true));
    let _ = std::fs::remove_dir_all(&dir);
}

// ——— JPEG 注释 ———

const COMMENT: usize = Rows::new(false).comment;
const L_COMMENT: usize = Rows::new(true).comment;

/// `pic` 换成带着这段注释（以及 EXIF）的。
fn with_comment(pic: &Arc<Picture>, comment: Option<&str>) -> Arc<Picture> {
    let mut copy = picture::blank(pic.w as usize, pic.h as usize);
    copy.meta = Arc::new(Metadata {
        exif: Some(vec![1, 2, 3]),
        comment: comment.map(str::to_string),
        ..Metadata::default()
    });
    copy.origin = pic.origin.clone();
    Arc::new(copy)
}

/// 在注释框里改成 `text`（和用户打完字之后面板收到的一样）。
fn edit_comment(tool: &mut Tool, row: usize, text: &str) {
    tool.form.set_text(row, text);
    tool.on_event(Event::Changed(row));
}

#[test]
fn the_comment_box_starts_with_the_pictures_comment_and_only_some_formats_can_use_it() {
    let pic = with_comment(&tagged(40, 30), Some("拍于海边\n夕阳"));
    let mut tool = open_with(pic, Format::Jpeg, None);
    // 框里一行，换行折成了空格
    assert_eq!(tool.form.input(COMMENT), "拍于海边 夕阳");
    assert!(!tool.form.is_hidden(COMMENT) && tool.form.field_enabled(COMMENT));
    // 哪种格式装得下注释，框就在；装不下的藏起来，字还在，换回来接着用
    for (index, &format) in Format::ALL.iter().enumerate() {
        choose(&mut tool, index);
        assert_eq!(
            !tool.form.is_hidden(COMMENT),
            format.keeps_comment(),
            "{format:?}"
        );
        assert_eq!(tool.form.input(COMMENT), "拍于海边 夕阳", "{format:?}");
    }
    assert!(Format::Png.keeps_comment() && !Format::Bmp.keeps_comment());
    choose(&mut tool, bmp());
    assert!(tool.form.is_hidden(COMMENT));
    choose(&mut tool, jpeg());
    assert!(!tool.form.is_hidden(COMMENT) && tool.form.field_enabled(COMMENT));
    // 没有注释的图：框是空的，也能写
    let blank = open_with(with_comment(&tagged(40, 30), None), Format::Jpeg, None);
    assert_eq!(blank.form.input(COMMENT), "");
    assert!(blank.form.field_enabled(COMMENT));
}

#[test]
fn an_untouched_comment_is_written_back_exactly_and_a_touched_one_wins() {
    let original = "拍于海边\n夕阳";
    let pic = with_comment(&tagged(40, 30), Some(original));
    let mut tool = open_with(pic, Format::Jpeg, None);
    // 没动过：带的是原文（连换行都在），而不是框里折成一行的样子
    assert_eq!(
        save_choice(&mut tool).opts.comment.as_deref(),
        Some(original)
    );
    // 不保留 EXIF 也不影响它：框里明明写着，就该写进去
    tool.form.set_checked(META, false);
    tool.on_event(Event::Changed(META));
    assert_eq!(
        save_choice(&mut tool).opts.comment.as_deref(),
        Some(original)
    );
    // 改了：框里写什么就是什么
    edit_comment(&mut tool, COMMENT, "新的注释");
    assert_eq!(
        save_choice(&mut tool).opts.comment.as_deref(),
        Some("新的注释")
    );
    // 删空了：明说不要注释，而不是“不说”
    edit_comment(&mut tool, COMMENT, "");
    assert_eq!(save_choice(&mut tool).opts.comment.as_deref(), Some(""));
    // 又改回打开时的样子：算没动过
    edit_comment(&mut tool, COMMENT, "拍于海边 夕阳");
    assert_eq!(
        save_choice(&mut tool).opts.comment.as_deref(),
        Some(original)
    );
}

#[test]
fn a_picture_without_a_comment_says_nothing_until_one_is_typed() {
    let mut tool = open_with(with_comment(&tagged(40, 30), None), Format::Jpeg, None);
    assert_eq!(save_choice(&mut tool).opts.comment, None);
    edit_comment(&mut tool, COMMENT, "© 2026");
    assert_eq!(
        save_choice(&mut tool).opts.comment.as_deref(),
        Some("© 2026")
    );
    // 写了又删掉：回到没动过
    edit_comment(&mut tool, COMMENT, "");
    assert_eq!(save_choice(&mut tool).opts.comment, None);
}

#[test]
fn the_comment_only_goes_to_the_formats_that_can_hold_it() {
    let mut tool = open_with(
        with_comment(&tagged(40, 30), Some("原注释")),
        Format::Jpeg,
        None,
    );
    edit_comment(&mut tool, COMMENT, "改过了");
    for (index, &format) in Format::ALL.iter().enumerate() {
        choose(&mut tool, index);
        let said = save_choice(&mut tool).opts.comment;
        if format.keeps_comment() {
            assert_eq!(said.as_deref(), Some("改过了"), "{format:?}");
        } else {
            assert_eq!(said, None, "{format:?}");
        }
    }
    // 没动过的注释也一样：PNG 里原样带着，BMP 里没有
    let mut untouched = open_with(
        with_comment(&tagged(40, 30), Some("原注释")),
        Format::Png,
        None,
    );
    assert_eq!(
        save_choice(&mut untouched).opts.comment.as_deref(),
        Some("原注释")
    );
    choose(&mut untouched, bmp());
    assert_eq!(save_choice(&mut untouched).opts.comment, None);
}

#[test]
fn lossless_saving_keeps_the_original_comment_unless_it_was_touched() {
    let pic = with_comment(&from_jpeg(40, 30), Some("原注释"));
    let mut tool = open_with(pic, Format::Jpeg, None);
    assert_eq!(state_of(&tool).rows, Rows::new(true));
    assert!(tool.form.checked(LOSSLESS));
    // 没动过：什么也不说，原文件里的原样留着（连同它的位置与分段）
    let kept = save_choice(&mut tool);
    assert!(kept.opts.lossless);
    assert_eq!(kept.opts.comment, None);
    // 无损保存时注释照样能改：只动那一段
    assert!(tool.form.field_enabled(L_COMMENT));
    edit_comment(&mut tool, L_COMMENT, "新注释");
    let changed = save_choice(&mut tool);
    assert!(changed.opts.lossless);
    assert_eq!(changed.opts.comment.as_deref(), Some("新注释"));
    // 取消无损：没动过的注释要明说带上，否则会被丢
    edit_comment(&mut tool, L_COMMENT, "原注释");
    set_lossless(&mut tool, false);
    let recompressed = save_choice(&mut tool);
    assert!(!recompressed.opts.lossless);
    assert_eq!(recompressed.opts.comment.as_deref(), Some("原注释"));
}

#[test]
fn the_comment_does_not_remember_itself_in_the_preferences() {
    let mut tool = open_with(with_comment(&tagged(40, 30), None), Format::Jpeg, None);
    let before = save_choice(&mut tool).prefs;
    edit_comment(&mut tool, COMMENT, "只属于这一张");
    assert_eq!(
        save_choice(&mut tool).prefs,
        before,
        "注释是每张图自己的事，不进偏好"
    );
}

#[test]
fn editing_the_comment_measures_again_because_it_is_part_of_the_file() {
    let mut tool = open_with(
        with_comment(&tagged(40, 30), Some("原注释")),
        Format::Jpeg,
        None,
    );
    let first = ask(&mut tool).unwrap();
    assert_eq!(first.opts.comment.as_deref(), Some("原注释"));
    assert!(answer(&mut tool, first.ticket, sized(5000)));
    assert!(ask(&mut tool).is_none(), "什么也没改，已有的结果够用");
    // 打字：每改一次，文件就变了
    edit_comment(&mut tool, COMMENT, "原注释，加几个字");
    let again = ask(&mut tool).expect("注释算在大小里，要重新量");
    assert_eq!(again.opts.comment.as_deref(), Some("原注释，加几个字"));
    assert!(
        text(&tool, SIZE).contains("正在计算"),
        "新结果没回来之前不拿旧的充数"
    );
    assert!(answer(&mut tool, again.ticket, sized(5100)));
    // 改回去：和第一次量的是同一个文件，但结果只记着最近一次，所以再量一回
    edit_comment(&mut tool, COMMENT, "原注释");
    assert!(ask(&mut tool).is_some());
    // PNG 也把注释写进文件：改它也要重新量
    let mut png_tool = open_with(
        with_comment(&tagged(40, 30), Some("原注释")),
        Format::Png,
        None,
    );
    let est = ask(&mut png_tool).unwrap();
    assert_eq!(est.opts.comment.as_deref(), Some("原注释"));
    assert!(answer(&mut png_tool, est.ticket, sized(300)));
    edit_comment(&mut png_tool, COMMENT, "别的");
    let again = ask(&mut png_tool).expect("PNG 的注释也算在大小里");
    assert_eq!(again.opts.comment.as_deref(), Some("别的"));
    // 存成 BMP：注释根本不进文件，改它不必重新量
    let mut bmp_tool = open_with(
        with_comment(&tagged(40, 30), Some("原注释")),
        Format::Bmp,
        None,
    );
    let est = ask(&mut bmp_tool).unwrap();
    assert!(answer(&mut bmp_tool, est.ticket, sized(300)));
    edit_comment(&mut bmp_tool, COMMENT, "别的");
    assert!(ask(&mut bmp_tool).is_none());
}

#[test]
fn a_comment_too_long_for_the_box_is_still_kept_whole_if_left_alone() {
    let long: String = "海".repeat(COMMENT_CHARS + 500);
    let mut tool = open_with(
        with_comment(&tagged(40, 30), Some(&long)),
        Format::Jpeg,
        None,
    );
    assert_eq!(tool.form.input(COMMENT).chars().count(), COMMENT_CHARS);
    assert_eq!(
        save_choice(&mut tool).opts.comment.as_deref(),
        Some(long.as_str())
    );
    // 动过就以框里的为准（框里放得下的那些）
    edit_comment(&mut tool, COMMENT, "短的");
    assert_eq!(save_choice(&mut tool).opts.comment.as_deref(), Some("短的"));
}

#[test]
fn a_real_measurement_counts_the_comment_and_matches_what_saving_writes() {
    let dir = std::env::temp_dir().join(format!("pikna-export-comment-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("photo.jpg");
    let bytes = include_bytes!("../../../../tests/lossless/b420-61x45.jpg");
    std::fs::write(&path, bytes).unwrap();
    let pic = Arc::new(Picture::load(&Source::file(&path)).expect("能打开"));
    let comment = "拍于海边，夕阳正好。".repeat(30);

    // 无损保存：量出来的就是写出来的，而且比不加注释时大出整段注释
    let mut tool = open_with(pic.clone(), Format::Jpeg, Some(bytes.len() as u64));
    let first = ask(&mut tool).unwrap();
    let baseline = first.run().unwrap();
    let plain = baseline.bytes;
    assert!(answer(&mut tool, first.ticket, Ok(baseline)));
    edit_comment(&mut tool, L_COMMENT, &comment);
    let est = ask(&mut tool).expect("改了注释要重新量");
    let measured = est.run().unwrap();
    assert!(
        measured.bytes >= plain + comment.len() as u64 - 100,
        "{} → {}",
        plain,
        measured.bytes
    );
    let choice = save_choice(&mut tool);
    assert!(choice.opts.lossless);
    let written = encode::encode_picture(&pic, 0, choice.format, &choice.opts).unwrap();
    assert_eq!(measured.bytes, written.bytes.len() as u64);
    assert!(answer(&mut tool, est.ticket, Ok(measured)));
    // 写出来的文件读回去，注释就是打的那段，画面不变
    let reread = crate::codec::load_bytes(&written.bytes, "photo.jpg").expect("写出的 JPEG 能读");
    assert_eq!(reread.meta.comment.as_deref(), Some(comment.as_str()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// PNG 与 GIF 同样：注释算在量出来的大小里，保存时写的就是量的那个文件。
#[test]
fn a_real_measurement_of_a_png_or_gif_counts_the_comment_too() {
    let comment = "拍于海边，夕阳正好。".repeat(30);
    let formats = [
        Format::Png,
        #[cfg(feature = "gif")]
        Format::Gif,
    ];
    for format in formats {
        let pic = with_comment(&tagged(40, 30), None);
        let mut tool = open_with(pic.clone(), format, None);
        let first = ask(&mut tool).unwrap();
        let baseline = first.run().unwrap();
        let plain = baseline.bytes;
        assert!(answer(&mut tool, first.ticket, Ok(baseline)));
        edit_comment(&mut tool, COMMENT, &comment);
        let est = ask(&mut tool).expect("改了注释要重新量");
        let measured = est.run().unwrap();
        assert!(
            measured.bytes >= plain + comment.len() as u64 - 100,
            "{format:?}: {plain} → {}",
            measured.bytes
        );
        let choice = save_choice(&mut tool);
        assert_eq!(choice.format, format);
        let written = encode::encode_picture(&pic, 0, choice.format, &choice.opts).unwrap();
        assert_eq!(measured.bytes, written.bytes.len() as u64, "{format:?}");
        let reread = crate::codec::load_bytes(&written.bytes, "x").expect("写出的文件能读");
        assert_eq!(
            reread.meta.comment.as_deref(),
            Some(comment.as_str()),
            "{format:?}"
        );
    }
}

// ——— 说明区：指到哪一项，就讲哪一项 ———

/// 指针挪到第 `i` 个字段那一行的中间，并像窗口那样把事件交给面板。
fn point_at(tool: &mut Tool, i: usize) {
    let row = tool.form.field_rect(i);
    assert!(row.h > 0, "第 {i} 个字段没有露出来，指不到");
    let ev = tool.form.mouse_move(row.x + row.w / 2, row.y + row.h / 2);
    tool.on_event(ev);
}

/// 按一下 Tab，并像窗口那样把事件交给面板。
fn tab(tool: &mut Tool) {
    let ev = tool.form.key(Key::Tab, Mods::default());
    tool.on_event(ev);
}

fn help(tool: &Tool) -> String {
    text(tool, state_of(tool).rows.help)
}

#[test]
fn the_help_follows_the_keyboard_focus_and_the_pointer() {
    let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
    tool.form.layout(1024, 1400, 14);
    // 焦点一开始在格式那一排上，它没有说明：说明区空着
    assert_eq!(tool.form.focused(), Some(FORMAT));
    assert_eq!(help(&tool), "");
    tab(&mut tool);
    assert_eq!(tool.form.focused(), Some(QUALITY));
    assert_eq!(help(&tool), explain::describe(Topic::Quality, true));
    tab(&mut tool);
    assert_eq!(help(&tool), explain::describe(Topic::SizeCap, true));
    tab(&mut tool);
    assert_eq!(help(&tool), explain::describe(Topic::Sampling, true));
    // 指针指着的优先；指到没有说明的一项（预览）上，讲焦点所在的
    point_at(&mut tool, META);
    assert_eq!(help(&tool), explain::describe(Topic::Metadata, true));
    point_at(&mut tool, PREVIEW);
    assert_eq!(help(&tool), explain::describe(Topic::Sampling, true));
    // 换成 PNG：JPEG 的几行不在了，颜色的几行出来；指着颜色数就讲颜色数
    choose(&mut tool, png());
    tool.form.layout(1024, 1400, 14);
    point_at(&mut tool, COLORS);
    assert_eq!(help(&tool), explain::describe(Topic::Colors, true));
    point_at(&mut tool, LEVEL);
    assert_eq!(help(&tool), explain::describe(Topic::PngLevel, true));
}

#[test]
fn a_greyed_option_says_why_when_the_pointer_rests_on_it() {
    // 这张图没有 EXIF、色彩配置：“保留 EXIF”是灰的，说明讲它为什么灰
    let mut tool = open_with(Arc::new(picture::blank(40, 30)), Format::Jpeg, None);
    tool.form.layout(1024, 1400, 14);
    assert!(!tool.form.field_enabled(META));
    point_at(&mut tool, META);
    assert_eq!(help(&tool), explain::describe(Topic::Metadata, false));
    // 带着 EXIF 的图：同一处讲它是什么
    let mut tool = open_with(tagged(40, 30), Format::Jpeg, None);
    tool.form.layout(1024, 1400, 14);
    point_at(&mut tool, META);
    assert_eq!(help(&tool), explain::describe(Topic::Metadata, true));
    // 存成 PNG，没减色时抖动是灰的：说明先把颜色数调低；调低之后同一处换成它自己的说明
    choose(&mut tool, png());
    tool.form.layout(1024, 1400, 14);
    assert!(!tool.form.field_enabled(DITHER));
    point_at(&mut tool, DITHER);
    assert_eq!(help(&tool), explain::describe(Topic::Dither, false));
    tool.form.set_slider(COLORS, 3.0);
    tool.on_event(Event::Changed(COLORS));
    assert_eq!(help(&tool), explain::describe(Topic::Dither, true));
}

#[test]
fn lossless_saving_greys_the_recompression_options_and_explains_itself() {
    let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
    tool.form.layout(1024, 1400, 14);
    point_at(&mut tool, LOSSLESS);
    assert_eq!(help(&tool), explain::describe(Topic::Lossless, true));
    // 无损保存时质量与另外三项是灰的：说明讲为什么用不上
    for row in [L_QUALITY, L_LIMIT, L_LIMIT + 1, L_LIMIT + 2] {
        assert!(!tool.form.field_enabled(row), "第 {row} 行");
        point_at(&mut tool, row);
        let text = help(&tool);
        assert!(
            text.contains("无损保存"),
            "第 {row} 行该说明是无损保存的缘故：{text}"
        );
    }
    // 取消勾选：同一处换成它自己的说明
    set_lossless(&mut tool, false);
    assert_eq!(help(&tool), explain::describe(Topic::Progressive, true));
    point_at(&mut tool, L_QUALITY);
    assert_eq!(help(&tool), explain::describe(Topic::Quality, true));
}

#[test]
fn what_the_help_says_never_changes_the_height_of_the_panel() {
    for lang in [Lang::Zh, Lang::En] {
        with_lang(lang, || {
            // 摆得最满的一种：有“无损保存”那一行的 JPEG
            let mut tool = open_with(from_jpeg(40, 30), Format::Jpeg, None);
            tool.form.layout(1280, 1400, 14);
            let help_row = state_of(&tool).rows.help;
            let height = tool.form.rect().h;
            let mut too_long = Vec::new();
            for (topic, usable, text) in explain::all() {
                // 英文界面里不留汉字，中文界面里写的是中文
                assert_eq!(
                    has_cjk(text),
                    lang == Lang::Zh,
                    "{lang:?} {topic:?}：{text}"
                );
                tool.form.set_text(help_row, text);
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
