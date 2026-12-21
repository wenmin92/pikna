use pikna_raster::{Bitmap, TextWatermark, WatermarkPos, WatermarkScale};

use super::*;
use crate::edit::EditOp;
use crate::picture;
use crate::ui::form::Event;

fn setup() -> Tool {
    open(&picture::blank(100, 80))
}

fn type_text(tool: &mut Tool, text: &str) {
    tool.form.focus_on(TEXT);
    let ev = tool.form.insert_text(text);
    tool.on_event(ev);
}

fn fonts_available() -> bool {
    crate::ui::text::Text::new_gray().available()
}

fn apply(tool: &mut Tool) -> Outcome {
    tool.on_event(Event::Button("ok"))
}

#[test]
fn empty_or_whitespace_text_cannot_be_applied() {
    let mut tool = setup();
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert!(matches!(apply(&mut tool), Outcome::Stay));
    type_text(&mut tool, "  \t");
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert!(matches!(apply(&mut tool), Outcome::Stay));
}

#[test]
fn applying_turns_the_form_into_a_dynamic_text_watermark_edit() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    type_text(&mut tool, "Hi");
    tool.form.set_number(FONT_SIZE, 20);
    tool.form.set_selected(COLOR, 2);
    tool.form.set_number(OPACITY, 50);
    tool.form.set_selected(POSITION, 8);
    tool.form.set_number(MARGIN, 7);
    tool.on_event(Event::Changed(FONT_SIZE));
    match apply(&mut tool) {
        Outcome::Apply(EditOp::Watermark(TextWatermark {
            w,
            h,
            coverage,
            color,
            opacity,
            pos,
            margin,
        })) => {
            assert!(w > 0 && h > 0 && coverage.len() == w * h);
            assert!(coverage.iter().any(|&c| c > 100), "要有字的笔画");
            assert_eq!(color, 0xFF1E_88E5);
            assert_eq!(opacity, 50);
            assert_eq!(pos, WatermarkPos::BottomRight);
            assert_eq!(margin, 7);
        }
        _ => panic!("应当得到文字水印编辑"),
    }
}

#[test]
fn changing_the_text_re_rasterizes_the_mask() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    type_text(&mut tool, "i");
    let narrow = match apply(&mut tool) {
        Outcome::Apply(EditOp::Watermark(mark)) => mark.w,
        _ => panic!("没有应用"),
    };

    let mut tool = setup();
    type_text(&mut tool, "WWW");
    let wide = match apply(&mut tool) {
        Outcome::Apply(EditOp::Watermark(mark)) => mark.w,
        _ => panic!("没有应用"),
    };
    assert!(wide > narrow, "文字变长，蒙版也应变宽：{narrow} → {wide}");
}

#[test]
fn cancel_closes_without_applying() {
    let mut tool = setup();
    assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
}

#[test]
fn fully_transparent_padding_is_trimmed_for_visual_positioning() {
    let mask = crate::ui::text::TextMask {
        x: -1,
        y: -2,
        w: 4,
        h: 4,
        coverage: vec![0, 0, 0, 0, 0, 9, 8, 0, 0, 7, 6, 0, 0, 0, 0, 0],
    };
    let trimmed = mask.trimmed().expect("中间有墨迹");
    assert_eq!((trimmed.w, trimmed.h), (2, 2));
    assert_eq!(trimmed.coverage, vec![9, 8, 7, 6]);
}

fn image_tool() -> Tool {
    let mut tool = setup();
    tool.form.set_selected(TYPE, 1);
    tool.on_event(Event::Changed(TYPE));
    tool
}

fn sample_image() -> Bitmap {
    Bitmap::from_argb(4, 2, vec![0xFFFF_0000; 8], true)
}

#[test]
fn text_is_the_default_type_and_image_fields_are_hidden() {
    let tool = setup();
    assert_eq!(tool.form.selected(TYPE), 0, "默认是文字");
    assert!(!tool.form.is_hidden(TEXT), "文字输入亮着");
    assert!(tool.form.is_hidden(BROWSE), "图片的字段藏着");
    assert!(tool.form.is_hidden(SCALE));
    assert!(tool.form.is_hidden(PERCENT));
}

#[test]
fn switching_to_image_hides_the_text_fields_and_needs_a_picture() {
    let mut tool = image_tool();
    assert!(tool.form.is_hidden(TEXT));
    assert!(tool.form.is_hidden(FONT_SIZE));
    assert!(tool.form.is_hidden(COLOR));
    assert!(!tool.form.is_hidden(BROWSE));
    assert!(!tool.form.is_hidden(SCALE));
    assert_eq!(
        tool.form.button_enabled("ok"),
        Some(false),
        "还没选图，不能应用"
    );
    assert!(matches!(apply(&mut tool), Outcome::Stay));
}

#[test]
fn percent_field_follows_the_scale_mode() {
    let mut tool = image_tool();
    assert_eq!(tool.form.selected(SCALE), 1, "默认按比例");
    assert!(!tool.form.is_hidden(PERCENT));
    tool.form.set_selected(SCALE, 0);
    tool.on_event(Event::Changed(SCALE));
    assert!(tool.form.is_hidden(PERCENT), "原始尺寸时没有比例可调");
}

#[test]
fn the_browse_button_asks_the_app_to_pick_an_image() {
    let mut tool = image_tool();
    assert!(
        matches!(
            tool.on_event(Event::Button("browse")),
            Outcome::PickImage(_)
        ),
        "应当请上一层弹文件对话框"
    );
}

#[test]
fn a_loaded_image_enables_applying_an_image_watermark_edit() {
    let mut tool = image_tool();
    tool.image_loaded(Ok((
        std::path::PathBuf::from("logo.png"),
        "logo.png".to_string(),
        sample_image(),
    )));
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
    tool.form.set_number(PERCENT, 25);
    tool.form.set_number(OPACITY, 60);
    tool.form.set_selected(POSITION, 0);
    tool.form.set_number(MARGIN, 5);
    tool.on_event(Event::Changed(PERCENT));
    match apply(&mut tool) {
        Outcome::Apply(EditOp::ImageWatermark(mark)) => {
            assert_eq!((mark.mark.w, mark.mark.h), (4, 2));
            assert_eq!(mark.scale, WatermarkScale::WidthPercent(25));
            assert_eq!(mark.opacity, 60);
            assert_eq!(mark.pos, WatermarkPos::TopLeft);
            assert_eq!(mark.margin, 5);
        }
        _ => panic!("应当得到图片水印编辑"),
    }
}

#[test]
fn original_size_images_are_not_scaled() {
    let mut tool = image_tool();
    tool.image_loaded(Ok((
        std::path::PathBuf::from("logo.png"),
        "logo.png".to_string(),
        sample_image(),
    )));
    tool.form.set_selected(SCALE, 0);
    tool.on_event(Event::Changed(SCALE));
    match apply(&mut tool) {
        Outcome::Apply(EditOp::ImageWatermark(mark)) => {
            assert_eq!(mark.scale, WatermarkScale::Original)
        }
        _ => panic!("应当得到图片水印编辑"),
    }
}

#[test]
fn a_failed_decode_disables_apply_and_says_why() {
    let mut tool = image_tool();
    tool.image_loaded(Err("文件已损坏".to_string()));
    assert_eq!(tool.form.button_enabled("ok"), Some(false));
    assert!(matches!(apply(&mut tool), Outcome::Stay));
}

#[test]
fn picking_another_image_replaces_the_previous_one() {
    let mut tool = image_tool();
    tool.image_loaded(Ok((
        std::path::PathBuf::from("a.png"),
        "a.png".to_string(),
        sample_image(),
    )));
    let bigger = Bitmap::from_argb(8, 8, vec![0xFF00_FF00; 64], true);
    tool.image_loaded(Ok((
        std::path::PathBuf::from("b.png"),
        "b.png".to_string(),
        bigger,
    )));
    match apply(&mut tool) {
        Outcome::Apply(EditOp::ImageWatermark(mark)) => {
            assert_eq!((mark.mark.w, mark.mark.h), (8, 8))
        }
        _ => panic!("应当得到图片水印编辑"),
    }
}

#[test]
fn switching_back_to_text_keeps_the_text_and_vice_versa() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    type_text(&mut tool, "Hi");
    tool.form.set_selected(TYPE, 1);
    tool.on_event(Event::Changed(TYPE));
    tool.form.set_selected(TYPE, 0);
    tool.on_event(Event::Changed(TYPE));
    assert_eq!(tool.form.input(TEXT), "Hi", "切走再切回来，文字还在");
    assert_eq!(tool.form.button_enabled("ok"), Some(true));
}

#[test]
fn custom_color_flows_into_the_watermark_and_invalid_hex_keeps_the_last_valid_one() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    type_text(&mut tool, "Hi");
    tool.form.set_selected(COLOR, CUSTOM);
    tool.on_event(Event::Changed(COLOR));
    assert!(!tool.form.is_hidden(HEXC), "选了自定义，十六进制框露出来");

    let ev = tool.form.set_input(HEXC, "00ffcc");
    tool.on_event(ev);
    match apply(&mut tool) {
        Outcome::Apply(EditOp::Watermark(TextWatermark { color, .. })) => {
            assert_eq!(color, 0xFF00_FFCC, "合法的输入解成水印颜色");
        }
        _ => panic!("应当应用文字水印"),
    }

    // 打到一半的输入：应用出来仍是上一个有效色，不静默写错
    let mut tool = setup();
    type_text(&mut tool, "Hi");
    tool.form.set_selected(COLOR, CUSTOM);
    tool.on_event(Event::Changed(COLOR));
    let ev = tool.form.set_input(HEXC, "00ffcc");
    tool.on_event(ev);
    let ev = tool.form.set_input(HEXC, "0f");
    tool.on_event(ev);
    match apply(&mut tool) {
        Outcome::Apply(EditOp::Watermark(TextWatermark { color, .. })) => {
            assert_eq!(color, 0xFF00_FFCC, "无效输入留着上一个有效色");
        }
        _ => panic!("应当应用文字水印"),
    }
}

#[test]
fn the_hex_input_hides_with_the_color_row_in_image_mode() {
    let mut tool = setup();
    tool.form.set_selected(COLOR, CUSTOM);
    tool.on_event(Event::Changed(COLOR));
    assert!(!tool.form.is_hidden(HEXC));
    tool.form.set_selected(TYPE, 1);
    tool.on_event(Event::Changed(TYPE));
    assert!(tool.form.is_hidden(HEXC), "图片模式连颜色带十六进制一起藏");
}
