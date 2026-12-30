//! 面板随内容撑开：说明文字太长就折行，标签列与选项行放不下就撑宽。
//! 中文原来放得下的，排版一点不变；英文的标签与选项长得多，靠这些才不被省略或压在别的东西上。

use super::layout::{button_rects, choice_cells, number_box, text_lines, text_width, PANEL_MAX_EM};
use super::*;

const EM: u32 = 14;

fn laid_out(fields: Vec<Field>) -> Form {
    let mut f = Form::new("Panel", fields);
    f.layout(1600, 1000, EM);
    f
}

/// 默认的面板宽度（像素）。
fn default_width() -> i32 {
    Metrics::new(EM).panel_w
}

#[test]
fn a_note_that_fits_keeps_its_one_line_and_a_long_one_wraps() {
    let short = laid_out(vec![Field::text("Short note")]);
    assert_eq!(short.rows[0].h, short.m.line);

    let text = "Drag on the image to select text, double-click a word or triple-click a line";
    let long = laid_out(vec![Field::text(text), Field::text("Short note")]);
    let m = long.m;
    // 排布时算的行数，就是画的时候折出来的行数
    let lines = text_lines(text, long.rows[0].w, m.em);
    assert!(lines.len() >= 2, "{lines:?}");
    assert_eq!(long.rows[0].h, m.line * lines.len() as i32);
    // 下面一行跟着往下挪，面板也跟着长高
    assert_eq!(long.rows[1].y, long.rows[0].bottom());
    assert!(long.rect().h > short.rect().h);
    // 空的说明也占一行
    assert_eq!(laid_out(vec![Field::text("")]).rows[0].h, m.line);
}

#[test]
fn chinese_notes_that_used_to_fit_still_take_one_line() {
    // 正文区 22 个字宽：22 个字还是一行，多一个才折
    let fits = laid_out(vec![Field::text(&"字".repeat(22))]);
    assert_eq!(fits.rows[0].h, fits.m.line);
    let wraps = laid_out(vec![Field::text(&"字".repeat(23))]);
    assert_eq!(wraps.rows[0].h, 2 * wraps.m.line);
    // 本来就分了行的照旧
    let two = laid_out(vec![Field::text("第一行\n第二行")]);
    assert_eq!(two.rows[0].h, 2 * two.m.line);
}

#[test]
fn a_lead_wraps_like_a_note() {
    let text = "Saved a very long result line that cannot possibly fit on one line\nsecond";
    let f = laid_out(vec![Field::lead(text)]);
    let lines = text_lines(text, f.rows[0].w, f.m.em);
    assert!(lines.len() >= 3, "{lines:?}");
    assert_eq!(f.rows[0].h, f.m.line * lines.len() as i32);
}

#[test]
fn notes_wrap_to_the_width_of_their_own_column_in_the_docked_layout() {
    let text = "word ".repeat(30);
    let mut f = Form::new("Docked", vec![Field::text(&text), Field::text(&text)]);
    f.set_dock(10.0);
    f.set_slot(0, Slot::Side);
    f.set_slot(1, Slot::Body);
    f.layout(1200, 800, EM);
    let m = f.m;
    let narrow = text_lines(&text, f.rows[0].w, m.em).len() as i32;
    let wide = text_lines(&text, f.rows[1].w, m.em).len() as i32;
    assert!(narrow > wide, "侧栏窄，折得多：{narrow} 与 {wide}");
    assert_eq!(f.rows[0].h, m.line * narrow);
    assert_eq!(f.rows[1].h, m.line * wide);
}

#[test]
fn the_label_column_widens_for_a_long_label_but_not_for_the_usual_ones() {
    let base = Metrics::new(EM).label_w;
    let usual = laid_out(vec![Field::number("宽度", 1, 99, 5, "px")]);
    assert_eq!(usual.m.label_w, base, "放得下的，列宽不变");

    let long = laid_out(vec![
        Field::number("Longest side", 1, 99, 5, "px"),
        Field::slider("Brightness", 0.0, 1.0, 0.1, 0.5, Fmt::Int),
    ]);
    assert!(long.m.label_w > base);
    assert!(text_width("Longest side", long.m.em) <= long.m.label_room());
    // 标签后面的控件跟着挪
    let b = number_box(long.rows[0], &long.m);
    assert_eq!(b.x, long.rows[0].x + long.m.label_w);

    // 再长也有上限（超出的画的时候省略）
    let huge = laid_out(vec![Field::number(
        "A label far too long to ever fit in the column",
        1,
        99,
        5,
        "px",
    )]);
    assert_eq!(huge.m.label_w, (EM as f32 * 9.5).round() as i32);
}

#[test]
fn a_panel_widens_for_a_row_of_options_that_would_not_fit_and_stays_put_otherwise() {
    let few = laid_out(vec![Field::choice("Fill", &["White", "Black"], 0)]);
    assert_eq!(few.rect().w, default_width());

    let options = ["Transparent", "White", "Black", "Gray", "Edge", "Mirror"];
    let many = laid_out(vec![Field::choice("Empty areas", &options, 0)]);
    assert!(many.rect().w > default_width());
    // 加宽之后每一格都放得下自己的字
    let cells = choice_cells(many.rows[0], true, &options, &many.m);
    for (cell, name) in cells.iter().zip(options) {
        assert!(
            text_width(name, many.m.em) <= cell.w - many.m.em / 2 + 2,
            "{name}：格子只有 {} 像素",
            cell.w
        );
    }

    // 宽得离谱的有上限，放不下的字只好省略
    let silly: Vec<String> = (0..30).map(|i| format!("option number {i}")).collect();
    let refs: Vec<&str> = silly.iter().map(String::as_str).collect();
    let capped = laid_out(vec![Field::choice("Pick", &refs, 0)]);
    assert_eq!(capped.rect().w, (PANEL_MAX_EM * EM as f32).round() as i32);
}

#[test]
fn a_row_of_wide_buttons_widens_the_panel_too() {
    let one = laid_out(vec![Field::buttons(vec![Button::new(
        "ok",
        "OK",
        Role::Primary,
    )])]);
    assert_eq!(one.rect().w, default_width());

    let labels = ["Restore all defaults", "Discard changes", "Apply to all"];
    let wide = laid_out(vec![Field::buttons(
        labels
            .iter()
            .map(|label| Button::new("b", label, Role::Normal))
            .collect(),
    )]);
    assert!(wide.rect().w > default_width());
    let rects = button_rects(wide.rows[0], &labels, &wide.m);
    assert!(rects[0].x >= wide.rows[0].x, "最左的按钮没有伸到面板外面");
}

#[test]
fn a_wider_width_asked_for_is_a_minimum_not_a_maximum() {
    let mut f = laid_out(vec![Field::choice("Pick", &["a", "b"], 0)]);
    f.set_width(30.0);
    assert_eq!(f.rect().w, 30 * EM as i32);
    // 内容要的比它多，就按内容的
    let mut g = laid_out(vec![Field::choice(
        "Pick",
        &[
            "A fairly long option",
            "Another long option",
            "And one more",
        ],
        0,
    )]);
    g.set_width(24.0);
    assert!(g.rect().w > 24 * EM as i32);
}

#[test]
fn the_column_for_a_pinned_panel_matches_a_panel_that_widened() {
    let options = ["Transparent", "White", "Black", "Gray", "Extend edges"];
    for compact in [false, true] {
        for em in [14, 20, 28] {
            let mut f = Form::new("Panel", vec![Field::choice("Empty areas", &options, 0)]);
            f.set_compact(compact);
            f.layout(2000, 1500, em);
            let m = if compact {
                Metrics::compact(em)
            } else {
                Metrics::new(em)
            };
            assert!(f.rect().w > m.panel_w, "紧凑 {compact}、字号 {em}：撑宽了");
            assert_eq!(
                f.column_width(em),
                f.rect().w + 2 * m.margin,
                "紧凑 {compact}、字号 {em}"
            );
        }
    }
}
