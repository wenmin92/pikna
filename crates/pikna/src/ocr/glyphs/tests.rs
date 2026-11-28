use super::*;
use crate::ocr::Word;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

/// 由几个词拼成的一行：文字按识别时的接法接起来，外框是 `frame`。
fn with_words(words: &[(&str, Rect)], frame: Rect) -> Line {
    let (text, _) = layout::join_words(words.iter().map(|(text, _)| *text));
    Line {
        text,
        rect: frame,
        words: words
            .iter()
            .map(|(text, rect)| Word {
                text: (*text).to_string(),
                rect: *rect,
            })
            .collect(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn a_line_without_word_boxes_is_spread_evenly_over_its_box_when_every_character_is_one_cell() {
    let glyphs = of(&Line::plain("你好世界", rect(100, 10, 80, 20)));
    assert_eq!(glyphs.len(), 4);
    for (i, g) in glyphs.iter().enumerate() {
        assert!(close(g.x0, 100.0 + 20.0 * i as f64), "{i}: {g:?}");
        assert!(close(g.x1, 120.0 + 20.0 * i as f64), "{i}: {g:?}");
        assert!(close(g.y0, 10.0) && close(g.y1, 30.0), "{i}: {g:?}");
    }
}

#[test]
fn latin_letters_get_narrow_or_wide_cells_by_their_shape() {
    // i 窄（0.28）、M 宽（0.86）：114 宽的框里，i 占 28，M 占 86
    let glyphs = of(&Line::plain("iM", rect(0, 0, 114, 10)));
    assert!(
        close(glyphs[0].x0, 0.0) && close(glyphs[0].x1, 28.0),
        "{glyphs:?}"
    );
    assert!(
        close(glyphs[1].x0, 28.0) && close(glyphs[1].x1, 114.0),
        "{glyphs:?}"
    );
}

#[test]
fn cells_tile_the_line_with_neither_gaps_nor_overlaps() {
    let text = "Hello, 世界! 123 wiki-MW";
    let glyphs = of(&Line::plain(text, rect(7, 3, 333, 18)));
    assert_eq!(glyphs.len(), text.chars().count());
    assert!(close(glyphs[0].x0, 7.0));
    assert!(close(glyphs[glyphs.len() - 1].x1, 340.0));
    for pair in glyphs.windows(2) {
        assert!(close(pair[0].x1, pair[1].x0), "{pair:?}");
    }
}

#[test]
fn there_is_one_cell_per_character_whatever_the_text() {
    assert!(of(&Line::plain("", rect(0, 0, 10, 10))).is_empty());
    for text in [
        "a",
        "a b",
        "  ",
        "한국어 テキスト",
        "emoji 😀 ok",
        "tab\there",
    ] {
        let glyphs = of(&Line::plain(text, rect(0, 0, 100, 10)));
        assert_eq!(glyphs.len(), text.chars().count(), "{text:?}");
    }
    // 外框没有宽度也不出错
    assert_eq!(of(&Line::plain("abc", rect(5, 5, 0, 0))).len(), 3);
}

#[test]
fn hangul_syllables_are_one_cell_like_han_characters() {
    let glyphs = of(&Line::plain("한글a", rect(0, 0, 100, 10)));
    // 两个韩文各占 1，a 占 0.54：2.54 份
    assert!(close(glyphs[0].x1 - glyphs[0].x0, 100.0 / 2.54));
    assert!(close(glyphs[1].x1 - glyphs[1].x0, 100.0 / 2.54));
    assert!(glyphs[2].x1 - glyphs[2].x0 < glyphs[0].x1 - glyphs[0].x0);
}

#[test]
fn word_boxes_pin_their_characters_inside_their_own_boxes() {
    // “Hello 世界”：Hello 在 x 10–60，世界在 x 100–140；两个词之间隔着一个空格
    let line = with_words(
        &[
            ("Hello", rect(10, 0, 50, 10)),
            ("世界", rect(100, 0, 40, 10)),
        ],
        rect(10, 0, 130, 10),
    );
    assert_eq!(line.text, "Hello 世界");
    let glyphs = of(&line);
    assert_eq!(glyphs.len(), 8);
    assert!(close(glyphs[0].x0, 10.0));
    assert!(close(glyphs[4].x1, 60.0));
    // 空格占两个词之间的空档
    assert!(
        close(glyphs[5].x0, 60.0) && close(glyphs[5].x1, 100.0),
        "{:?}",
        glyphs[5]
    );
    // 世界两个字把 100–140 平分
    assert!(close(glyphs[6].x0, 100.0) && close(glyphs[6].x1, 120.0));
    assert!(close(glyphs[7].x0, 120.0) && close(glyphs[7].x1, 140.0));
}

#[test]
fn chinese_words_of_one_character_keep_the_gaps_the_engine_measured() {
    // 引擎给的是一个字一个词，两个字之间留着 5 像素
    let line = with_words(
        &[("你", rect(10, 200, 30, 20)), ("好", rect(45, 200, 30, 20))],
        rect(10, 200, 65, 20),
    );
    assert_eq!(line.text, "你好");
    let glyphs = of(&line);
    assert_eq!(glyphs.len(), 2);
    assert!(close(glyphs[0].x0, 10.0) && close(glyphs[0].x1, 40.0));
    assert!(close(glyphs[1].x0, 45.0) && close(glyphs[1].x1, 75.0));
    assert!(close(glyphs[1].y0, 200.0) && close(glyphs[1].y1, 220.0));
}

#[test]
fn word_boxes_that_do_not_spell_the_line_are_ignored() {
    // 词接起来是“Hello there”，整行文字却是“Hello world”：信整行，按整行的外框匀着分
    let mut line = with_words(
        &[
            ("Hello", rect(0, 0, 50, 10)),
            ("there", rect(60, 0, 50, 10)),
        ],
        rect(0, 0, 110, 10),
    );
    line.text = "Hello world".to_string();
    let glyphs = of(&line);
    assert_eq!(glyphs.len(), 11);
    assert!(close(glyphs[0].x0, 0.0));
    assert!(close(glyphs[10].x1, 110.0));
    for pair in glyphs.windows(2) {
        assert!(close(pair[0].x1, pair[1].x0));
    }
}

#[test]
fn overlapping_word_boxes_never_produce_a_backwards_gap() {
    // 第二个词的框压在第一个词的框上（引擎偶尔这样）：空格的框也不会倒过来
    let line = with_words(
        &[("ab", rect(0, 0, 40, 10)), ("cd", rect(30, 0, 40, 10))],
        rect(0, 0, 70, 10),
    );
    let glyphs = of(&line);
    assert_eq!(glyphs.len(), 5);
    assert!(glyphs[2].x1 >= glyphs[2].x0, "{:?}", glyphs[2]);
}

#[test]
fn a_tall_narrow_line_of_several_characters_is_vertical_and_is_spread_downwards() {
    let line = Line::plain("竖排文字", rect(0, 0, 20, 80));
    assert!(is_vertical(&line));
    let glyphs = of(&line);
    for (i, g) in glyphs.iter().enumerate() {
        assert!(close(g.y0, 20.0 * i as f64), "{i}: {g:?}");
        assert!(close(g.y1, 20.0 * (i + 1) as f64), "{i}: {g:?}");
        assert!(close(g.x0, 0.0) && close(g.x1, 20.0));
    }
    // 一个字的行不算竖排（框再高也一样），横排的也不是
    assert!(!is_vertical(&Line::plain("字", rect(0, 0, 10, 40))));
    assert!(!is_vertical(&Line::plain("横排文字", rect(0, 0, 80, 20))));
    assert!(!is_vertical(&Line::plain("正方", rect(0, 0, 20, 20))));
}

#[test]
fn boxes_know_their_centre_and_how_to_merge() {
    let a = Glyph::of_rect(rect(0, 0, 10, 20));
    let b = Glyph::of_rect(rect(30, 5, 10, 30));
    assert_eq!(a.centre(), (5.0, 10.0));
    let u = a.union(&b);
    assert_eq!((u.x0, u.y0, u.x1, u.y1), (0.0, 0.0, 40.0, 35.0));
}
