use pikna_raster::Annotation;

use super::*;
use crate::edit::EditOp;
use crate::picture;
use crate::ui::form::Event;

/// 图像放大 2 倍，左上角在窗口 (10, 20)。
const VIEW: View = View {
    zoom: 2.0,
    ox: 10.0,
    oy: 20.0,
};

fn setup() -> Tool {
    open(&picture::blank(100, 80))
}

/// 图像坐标 → 窗口坐标。
fn at(x: f64, y: f64) -> (f64, f64) {
    (10.0 + x * 2.0, 20.0 + y * 2.0)
}

fn drag(tool: &mut Tool, from: (f64, f64), to: (f64, f64)) {
    assert!(tool.canvas_press(from, &VIEW, 14, 1, false));
    assert!(tool.canvas_drag(to, &VIEW));
    assert!(tool.canvas_release());
}

#[test]
fn dragging_an_arrow_makes_one_undoable_annotation_and_the_panel_stays_open() {
    let mut tool = setup();
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Arrow {
            from,
            to,
            width,
            color,
        })) => {
            assert_eq!(from, (5.0, 5.0));
            assert_eq!(to, (25.0, 15.0));
            assert_eq!(width, 4);
            assert_eq!(color, 0xFFE5_3935);
        }
        other => panic!("应当得到一笔箭头标注，得到 {other:?}"),
    }
    assert!(tool.take_edit().is_none(), "同一笔只应用一次");
}

#[test]
fn pen_strokes_keep_their_intermediate_points_in_image_coordinates() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 0);
    assert!(tool.canvas_press(at(2.0, 2.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag(at(8.0, 2.0), &VIEW));
    assert!(tool.canvas_drag(at(8.0, 9.0), &VIEW));
    assert!(tool.canvas_release());
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Pen { points, .. })) => {
            assert_eq!(points, vec![(2.0, 2.0), (8.0, 2.0), (8.0, 9.0)]);
        }
        other => panic!("应当得到一笔自由笔画，得到 {other:?}"),
    }
}

#[test]
fn rectangles_dragged_backwards_are_normalized_before_being_applied() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 4);
    tool.form.set_selected(COLOR, 2);
    tool.form.set_number(WIDTH, 7);
    drag(&mut tool, at(40.0, 30.0), at(10.0, 20.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Rectangle {
            x,
            y,
            w,
            h,
            width,
            color,
        })) => {
            assert_eq!((x, y, w, h), (10.0, 20.0, 31.0, 11.0));
            assert_eq!(width, 7);
            assert_eq!(color, 0xFF1E_88E5);
        }
        other => panic!("应当得到矩形标注，得到 {other:?}"),
    }
}

#[test]
fn mosaic_regions_are_integer_pixel_regions_clipped_to_the_image() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 6);
    tool.form.set_number(BLOCK, 20);
    drag(&mut tool, at(5.0, 5.0), at(120.0, 30.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mosaic { x, y, w, h, block })) => {
            assert_eq!((x, y, w, h, block), (5, 5, 95, 26, 20));
        }
        other => panic!("应当得到区域马赛克，得到 {other:?}"),
    }
}

#[test]
fn clicking_without_dragging_does_not_create_an_edit() {
    let mut tool = setup();
    assert!(tool.canvas_press(at(20.0, 20.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag((at(20.0, 20.0).0 + 1.0, at(20.0, 20.0).1), &VIEW));
    assert!(tool.canvas_release());
    assert!(tool.take_edit().is_none());
}

#[test]
fn only_the_size_field_relevant_to_the_current_tool_is_shown() {
    let mut tool = setup();
    assert!(!tool.form.is_hidden(WIDTH));
    assert!(tool.form.is_hidden(BLOCK));
    tool.on_event(Event::Changed(MODE));
    assert!(!tool.form.is_hidden(WIDTH));
    tool.form.set_selected(MODE, 6);
    tool.on_event(Event::Changed(MODE));
    assert!(tool.form.is_hidden(WIDTH));
    assert!(!tool.form.is_hidden(BLOCK));
}

#[test]
fn cancel_closes_without_applying_anything() {
    let mut tool = setup();
    assert!(matches!(tool.on_event(Event::Cancel), Outcome::Close));
    assert!(tool.take_edit().is_none());
}

fn type_text(tool: &mut Tool, text: &str) {
    tool.form.focus_on(TEXT);
    let ev = tool.form.insert_text(text);
    tool.on_event(ev);
}

fn fonts_available() -> bool {
    crate::ui::text::Text::new_gray().available()
}

#[test]
fn text_mode_shows_the_text_and_font_size_fields() {
    let mut tool = setup();
    assert!(tool.form.is_hidden(TEXT));
    assert!(tool.form.is_hidden(FONT_SIZE));
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    assert!(!tool.form.is_hidden(TEXT));
    assert!(!tool.form.is_hidden(FONT_SIZE));
    assert_eq!(tool.form.focused(), Some(TEXT), "切到文字后应能直接输入");
    assert!(tool.form.is_hidden(WIDTH));
    assert!(tool.form.is_hidden(BLOCK));
    assert!(!tool.form.is_hidden(OUTLINE), "文字工具看得见描边一行");
    tool.form.set_selected(MODE, 0);
    tool.on_event(Event::Changed(MODE));
    assert!(tool.form.is_hidden(OUTLINE), "别的工具没有描边一说");
}

#[test]
fn clicking_with_text_places_one_mask_annotation() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    type_text(&mut tool, "Hi");
    tool.form.set_number(FONT_SIZE, 20);
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_release());
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask {
            x,
            y,
            w,
            h,
            coverage,
            color,
            outline,
        })) => {
            assert_eq!(color, 0xFFE5_3935);
            assert_eq!(
                outline,
                Some((0xFFFF_FFFF, 1)),
                "默认自动描边：暗色字描白边"
            );
            assert!(w > 0 && h > 0 && coverage.len() == w * h);
            assert!(coverage.iter().any(|&c| c > 100), "要有字的笔画");
            assert!(x <= 20 && x + w as i32 >= 20, "横向要盖住落点：x={x} w={w}");
            assert!(y <= 30 && y + h as i32 >= 30, "纵向要盖住落点：y={y} h={h}");
        }
        other => panic!("应当得到文字蒙版标注，得到 {other:?}"),
    }
}

#[test]
fn empty_text_or_text_entirely_outside_the_image_does_not_create_an_edit() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    tool.canvas_release();
    assert!(tool.take_edit().is_none(), "空文字不落笔");
    if fonts_available() {
        type_text(&mut tool, "Hi");
        assert!(tool.canvas_press(at(120.0, 30.0), &VIEW, 14, 1, false));
        assert!(tool.canvas_release());
        assert!(tool.take_edit().is_none(), "完全落在图外不落笔");
    }
}

#[test]
fn dragging_text_moves_it_to_the_release_point() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    type_text(&mut tool, "Hi");
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_release());
    let first = match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { x, y, .. })) => (x, y),
        other => panic!("第一笔文字没有落下：{other:?}"),
    };
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_drag(at(40.0, 35.0), &VIEW));
    assert!(tool.canvas_release());
    let second = match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { x, y, .. })) => (x, y),
        other => panic!("第二笔文字没有落下：{other:?}"),
    };
    assert_eq!(
        (second.0 - first.0, second.1 - first.1),
        (20, 5),
        "拖到哪里就放在哪里"
    );
}

#[test]
fn strokes_entirely_outside_the_image_are_dropped_with_an_explanation() {
    let mut tool = setup();
    // 矩形整个拖在图外（负坐标）：不落笔，说明行交代原因
    tool.form.set_selected(MODE, 4);
    tool.on_event(Event::Changed(MODE));
    drag(&mut tool, at(-60.0, -50.0), at(-20.0, -10.0));
    assert!(tool.take_edit().is_none(), "完全在图外的矩形不落笔");
    assert_eq!(
        tool.form.note(0),
        Some("这一笔完全在图外，什么也没画上"),
        "要在说明行交代，得到 {:?}",
        tool.form.note(0)
    );

    // 直线也一样（外接矩形毫不相交）
    tool.form.set_selected(MODE, 2);
    tool.on_event(Event::Changed(MODE));
    drag(&mut tool, at(-60.0, -50.0), at(-20.0, -10.0));
    assert!(tool.take_edit().is_none(), "完全在图外的直线不落笔");

    // 图内的正常一笔落笔，说明行恢复日常内容
    tool.form.set_selected(MODE, 4);
    tool.on_event(Event::Changed(MODE));
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    assert!(tool.take_edit().is_some(), "图内的一笔照常落下");
    assert_eq!(
        tool.form.note(0),
        Some("在图上拖动；松手后应用，撤销可退回"),
        "画上一笔后说明行复原"
    );
}

#[test]
fn strokes_partially_outside_the_image_are_kept() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 4);
    tool.on_event(Event::Changed(MODE));
    // 一半在图内一半在图外：照常落笔（合成时裁掉图外部分）
    drag(&mut tool, at(-5.0, 5.0), at(25.0, 15.0));
    assert!(tool.take_edit().is_some(), "部分在图内的要留住");
}

#[test]
fn pressing_text_with_empty_input_explains_on_the_note_row() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    // 一个字都没输就按：笔起不来，说明行提示先输文字
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert_eq!(
        tool.form.note(0),
        Some("输入要写到图上的文字"),
        "得到 {:?}",
        tool.form.note(0)
    );
    assert!(!tool.canvas_release(), "笔根本没起来，松手不算结束拖动");
    assert!(tool.take_edit().is_none());
}

#[test]
fn switching_tools_restores_the_note_row() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    tool.canvas_release();
    assert_ne!(
        tool.form.note(0),
        Some("在图上拖动；松手后应用，撤销可退回"),
        "先确证说明行被改过"
    );
    tool.form.set_selected(MODE, 0);
    tool.on_event(Event::Changed(MODE));
    assert_eq!(
        tool.form.note(0),
        Some("在图上拖动；松手后应用，撤销可退回"),
        "换工具后说明行复原"
    );
}

#[test]
fn custom_color_input_is_hidden_until_custom_is_picked() {
    let mut tool = setup();
    assert!(tool.form.is_hidden(HEXC), "预设色时十六进制框藏着");
    tool.form.set_selected(COLOR, CUSTOM);
    tool.on_event(Event::Changed(COLOR));
    assert!(!tool.form.is_hidden(HEXC), "选了自定义就露出来");
    tool.form.set_selected(COLOR, 0);
    tool.on_event(Event::Changed(COLOR));
    assert!(tool.form.is_hidden(HEXC), "换回预设色又藏起");
}

#[test]
fn strokes_use_the_parsed_custom_color_and_half_typed_input_keeps_the_last_valid_one() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 2);
    tool.form.set_selected(COLOR, CUSTOM);
    tool.on_event(Event::Changed(COLOR));

    // 出厂的自定义色（输入框原样没动过）：ff8800
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Line { color, .. })) => {
            assert_eq!(color, 0xFFFF_8800, "没动过的输入框就是出厂色");
        }
        other => panic!("应当得到直线标注，得到 {other:?}"),
    }

    // 输入合法的十六进制（带井号、大写也认）：笔画跟着变
    let ev = tool.form.set_input(HEXC, "#12aB00");
    tool.on_event(ev);
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Line { color, .. })) => {
            assert_eq!(color, 0xFF12_AB00, "合法的输入解成笔画颜色");
        }
        other => panic!("应当得到直线标注，得到 {other:?}"),
    }

    // 打到一半的输入不改上一个有效色：宽容，不静默写错颜色
    let ev = tool.form.set_input(HEXC, "zz");
    tool.on_event(ev);
    drag(&mut tool, at(5.0, 5.0), at(25.0, 15.0));
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Line { color, .. })) => {
            assert_eq!(color, 0xFF12_AB00, "无效输入留着上一个有效色");
        }
        other => panic!("应当得到直线标注，得到 {other:?}"),
    }
}

#[test]
fn outline_off_leaves_the_mask_bare_and_bright_text_gets_a_dark_edge() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    // 描边选「无」
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    tool.form.set_selected(OUTLINE, 0);
    type_text(&mut tool, "Hi");
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_release());
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { outline, .. })) => {
            assert_eq!(outline, None, "选了无就不描");
        }
        other => panic!("应当得到文字蒙版标注，得到 {other:?}"),
    }

    // 亮黄色字自动配黑边
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    tool.form.set_selected(COLOR, 1); // 黄
    type_text(&mut tool, "Hi");
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_release());
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { color, outline, .. })) => {
            let lum = {
                let r = (color >> 16) & 255;
                let g = (color >> 8) & 255;
                let b = color & 255;
                (r * 299 + g * 587 + b * 114) / 1000
            };
            assert!(lum > 128, "黄色确实亮：{color:08X}");
            assert_eq!(outline.map(|(c, _)| c), Some(0xFF00_0000), "亮字描黑边");
        }
        other => panic!("应当得到文字蒙版标注，得到 {other:?}"),
    }
}

#[test]
fn changing_font_size_mid_drag_re_rasterizes_the_mask() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    type_text(&mut tool, "Hi");
    tool.form.set_number(FONT_SIZE, 20);
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    // 拖到一半把字号调大：松手落下来的按新字号
    tool.form.set_number(FONT_SIZE, 60);
    tool.on_event(Event::Changed(FONT_SIZE));
    assert!(tool.canvas_release());
    let (w20ish, radius) = match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { w, outline, .. })) => (w, outline.map(|(_, r)| r)),
        other => panic!("应当得到文字蒙版标注，得到 {other:?}"),
    };
    assert_eq!(radius, Some(3), "60/16=3，半径跟着新字号");
    // 同一个字 60 号比 20 号宽得多：蒙版重栅格化过的直接证据
    let mut tool2 = setup();
    tool2.form.set_selected(MODE, 1);
    tool2.on_event(Event::Changed(MODE));
    type_text(&mut tool2, "Hi");
    tool2.form.set_number(FONT_SIZE, 20);
    assert!(tool2.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool2.canvas_release());
    let w20 = match tool2.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { w, .. })) => w,
        other => panic!("应当得到文字蒙版标注，得到 {other:?}"),
    };
    assert!(
        w20ish > w20 + w20 / 2,
        "拖到一半改字号要重栅格化：60号的宽 {w20ish} 应远大于 20号的 {w20}"
    );
}

// ───────────── 键盘快捷键（D5c） ─────────────

fn no_mods() -> form::Mods {
    form::Mods {
        shift: false,
        ctrl: false,
        alt: false,
    }
}

#[test]
fn digit_keys_select_tools_numbered_like_the_pin() {
    let mut tool = setup();
    // 与贴图同号：1 画笔、2 直线、3 箭头、4 矩形、5 椭圆、6 马赛克；文字是面板独有的 7
    for (digit, row) in [
        ('1', 0),
        ('2', 2),
        ('3', 3),
        ('4', 4),
        ('5', 5),
        ('6', 6),
        ('7', 1),
    ] {
        assert_eq!(
            tool.annotate_keys(form::Key::Char(digit), no_mods()),
            Some(Event::Changed(MODE)),
            "数字 {digit} 应选中工具行 {row}"
        );
        assert_eq!(tool.form.selected(MODE), row, "数字 {digit} 选中的行");
    }
    // 0、8、9 没有对应工具
    for digit in ['0', '8', '9'] {
        assert_eq!(tool.annotate_keys(form::Key::Char(digit), no_mods()), None);
    }
}

#[test]
fn digit_for_the_current_tool_is_a_noop_that_still_swallows_the_key() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 0);
    assert_eq!(
        tool.annotate_keys(form::Key::Char('1'), no_mods()),
        Some(Event::None)
    );
    assert_eq!(tool.form.selected(MODE), 0);
}

#[test]
fn c_cycles_through_all_colors_including_custom() {
    let mut tool = setup();
    assert_eq!(tool.form.selected(COLOR), 0);
    let count = COLORS.len() + 1;
    for expect in 1..count {
        assert_eq!(
            tool.annotate_keys(form::Key::Char('c'), no_mods()),
            Some(Event::Changed(COLOR))
        );
        assert_eq!(tool.form.selected(COLOR), expect);
    }
    // 到底绕回开头；大写 C 也算（与贴图一致）
    assert_eq!(
        tool.annotate_keys(form::Key::Char('C'), no_mods()),
        Some(Event::Changed(COLOR))
    );
    assert_eq!(tool.form.selected(COLOR), 0);
}

#[test]
fn brackets_step_the_number_that_matters_for_the_current_tool() {
    let mut tool = setup();
    // 笔画类工具调粗细（默认 4）
    tool.form.set_selected(MODE, 0);
    assert_eq!(
        tool.annotate_keys(form::Key::Char(']'), no_mods()),
        Some(Event::Changed(WIDTH))
    );
    assert_eq!(tool.form.number(WIDTH), 5);
    assert_eq!(
        tool.annotate_keys(form::Key::Char('['), no_mods()),
        Some(Event::Changed(WIDTH))
    );
    assert_eq!(tool.form.number(WIDTH), 4);
    // 马赛克调块大小，不动粗细
    tool.form.set_selected(MODE, 6);
    let width_before = tool.form.number(WIDTH);
    assert_eq!(
        tool.annotate_keys(form::Key::Char(']'), no_mods()),
        Some(Event::Changed(BLOCK))
    );
    assert_eq!(tool.form.number(BLOCK), 13);
    assert_eq!(tool.form.number(WIDTH), width_before);
    // 文字调字号
    tool.form.set_selected(MODE, 1);
    assert_eq!(
        tool.annotate_keys(form::Key::Char(']'), no_mods()),
        Some(Event::Changed(FONT_SIZE))
    );
    assert_eq!(tool.form.number(FONT_SIZE), 33);
}

#[test]
fn brackets_stop_at_the_ends_of_the_range() {
    let mut tool = setup();
    tool.form.set_selected(MODE, 0);
    tool.form.set_number(WIDTH, 1);
    assert_eq!(
        tool.annotate_keys(form::Key::Char('['), no_mods()),
        Some(Event::None)
    );
    assert_eq!(tool.form.number(WIDTH), 1);
    tool.form.set_number(WIDTH, 64);
    assert_eq!(
        tool.annotate_keys(form::Key::Char(']'), no_mods()),
        Some(Event::None)
    );
    assert_eq!(tool.form.number(WIDTH), 64);
}

#[test]
fn shortcut_keys_yield_to_typing_in_text_inputs() {
    let mut tool = setup();
    tool.form.set_field_hidden(TEXT, false);
    tool.form.focus_on(TEXT);
    assert!(tool.form.wants_text());
    // 文字框里打字时，数字、c、方括号都是文字内容
    for ch in ['3', 'c', '[', ']'] {
        assert_eq!(
            tool.annotate_keys(form::Key::Char(ch), no_mods()),
            None,
            "文字框里 {ch} 应让位给打字"
        );
    }
}

#[test]
fn digits_yield_to_number_fields_but_other_shortcuts_still_work_there() {
    let mut tool = setup();
    tool.form.focus_on(WIDTH);
    // 数字框里打字是改数：数字让位
    assert_eq!(tool.annotate_keys(form::Key::Char('3'), no_mods()), None);
    // 字母与方括号数字框本来不认：照样是快捷键
    assert_eq!(
        tool.annotate_keys(form::Key::Char('c'), no_mods()),
        Some(Event::Changed(COLOR))
    );
    assert_eq!(
        tool.annotate_keys(form::Key::Char(']'), no_mods()),
        Some(Event::Changed(WIDTH))
    );
}

#[test]
fn ctrl_combinations_are_not_shortcuts() {
    let mut tool = setup();
    let ctrl = form::Mods {
        shift: false,
        ctrl: true,
        alt: false,
    };
    assert_eq!(tool.annotate_keys(form::Key::Char('c'), ctrl), None);
    assert_eq!(tool.annotate_keys(form::Key::Char('3'), ctrl), None);
}

#[test]
fn backslash_n_in_the_input_breaks_lines_end_to_end() {
    if !fonts_available() {
        eprintln!("没有找到系统字体，跳过");
        return;
    }
    // 单行参考
    let mut single = setup();
    single.form.set_selected(MODE, 1);
    single.on_event(Event::Changed(MODE));
    type_text(&mut single, "ab");
    single.form.set_number(FONT_SIZE, 20);
    assert!(single.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(single.canvas_release());
    let (sw, sh) = match single.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { w, h, .. })) => (w, h),
        other => panic!("应当得到文字标注，得到 {other:?}"),
    };
    // 输入框里打 `\n` 两个字符：落成真的换行，同样的内容叠两行
    let mut tool = setup();
    tool.form.set_selected(MODE, 1);
    tool.on_event(Event::Changed(MODE));
    type_text(&mut tool, "ab\\nab");
    tool.form.set_number(FONT_SIZE, 20);
    assert!(tool.canvas_press(at(20.0, 30.0), &VIEW, 14, 1, false));
    assert!(tool.canvas_release());
    match tool.take_edit() {
        Some(EditOp::Annotate(Annotation::Mask { w, h, .. })) => {
            assert_eq!(w, sw, "同样的内容宽度不变");
            assert!(h > sh, "两行比一行高：{h} 对 {sh}");
            assert!(h <= sh * 2 + 4, "高出的也就是一个行高上下：{h} 对 {sh}");
        }
        other => panic!("应当得到文字标注，得到 {other:?}"),
    }
}
