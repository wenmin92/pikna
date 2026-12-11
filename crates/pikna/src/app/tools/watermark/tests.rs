use pikna_raster::{TextWatermark, WatermarkPos};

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
    let trimmed = trim_mask(mask).expect("中间有墨迹");
    assert_eq!((trimmed.w, trimmed.h), (2, 2));
    assert_eq!(trimmed.coverage, vec![9, 8, 7, 6]);
}
