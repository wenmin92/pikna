use super::*;
use crate::ocr::{Rect, Word};

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

/// 一行汉字：每个字一个词、一个 `cell`×`cell` 的格，从 (x, y) 起向右排。
fn hans(text: &str, x: i32, y: i32, cell: i32) -> Line {
    let words: Vec<Word> = text
        .chars()
        .enumerate()
        .map(|(i, c)| Word {
            text: c.to_string(),
            rect: rect(x + i as i32 * cell, y, cell, cell),
        })
        .collect();
    Line {
        text: text.to_string(),
        rect: rect(x, y, words.len() as i32 * cell, cell),
        words,
    }
}

/// 三行：每行四个字，格子 20×20，行距 30（第一行在 y 0–20，第二行 30–50，第三行 60–80）。
fn page() -> Vec<Line> {
    vec![
        hans("一二三四", 0, 0, 20),
        hans("五六七八", 0, 30, 20),
        hans("九十甲乙", 0, 60, 20),
    ]
}

fn caret(line: usize, ch: usize) -> Caret {
    Caret { line, ch }
}

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

#[test]
fn everything_starts_picked_and_clearing_picks_nothing() {
    let mut picker = Picker::new(&page());
    assert!(picker.is_all());
    assert_eq!(picker.pieces(), ["一二三四", "五六七八", "九十甲乙"]);
    assert_eq!(picker.picked_chars(), 12);
    assert!(picker.only_whole_lines());
    assert_eq!(picker.first_picked(), Some(0));
    picker.clear();
    assert!(!picker.is_all());
    assert!(picker.pieces().is_empty());
    assert_eq!(picker.picked_chars(), 0);
    assert_eq!(picker.first_picked(), None);
    picker.select_all();
    assert!(picker.is_all());
    // 什么也没有的一页：算“全选”，也没有字
    let empty = Picker::new(&[]);
    assert!(empty.is_all());
    assert!(empty.pieces().is_empty());
}

#[test]
fn selecting_a_line_picks_only_that_whole_line() {
    let mut picker = Picker::new(&page());
    picker.select_line(1);
    assert_eq!(picker.pieces(), ["五六七八"]);
    assert!(picker.is_whole(1) && !picker.is_whole(0));
    assert_eq!(picker.range(1), Some((0, 4)));
    assert_eq!(picker.range(0), None);
    assert!(picker.only_whole_lines());
    // 没有这一行：什么也不选
    picker.select_line(9);
    assert!(picker.pieces().is_empty());
}

#[test]
fn between_two_carets_picks_the_tail_the_middle_lines_and_the_head_in_reading_order() {
    let mut picker = Picker::new(&page());
    assert!(picker.select_between(caret(0, 1), caret(2, 2)));
    assert_eq!(picker.pieces(), ["二三四", "五六七八", "九十"]);
    assert_eq!(picker.range(0), Some((1, 4)));
    assert_eq!(picker.range(2), Some((0, 2)));
    assert!(!picker.only_whole_lines());
    assert_eq!(picker.picked_chars(), 9);
    // 谁在前都一样；选区没变就说没变
    assert!(!picker.select_between(caret(2, 2), caret(0, 1)));
    // 同一行里
    assert!(picker.select_between(caret(1, 1), caret(1, 3)));
    assert_eq!(picker.pieces(), ["六七"]);
    // 两个插入点重合：什么也没选
    assert!(picker.select_between(caret(1, 2), caret(1, 2)));
    assert!(picker.pieces().is_empty());
    // 插入点超出行尾也不出错：当作行尾
    picker.select_between(caret(0, 99), caret(1, 99));
    assert_eq!(picker.pieces(), ["五六七八"]);
    // 超出行数：只有真有的行
    picker.select_between(caret(2, 1), caret(50, 0));
    assert_eq!(picker.pieces(), ["十甲乙"]);
}

#[test]
fn a_caret_is_the_number_of_characters_whose_centre_is_before_the_pointer() {
    let picker = Picker::new(&page());
    // 第一行四个字的中心在 x = 10、30、50、70
    assert_eq!(picker.caret_at((25.0, 10.0)), Some(caret(0, 1)));
    assert_eq!(picker.caret_at((31.0, 10.0)), Some(caret(0, 2)));
    assert_eq!(picker.caret_at((-5.0, 10.0)), Some(caret(0, 0)));
    assert_eq!(picker.caret_at((500.0, 10.0)), Some(caret(0, 4)));
    // 行与行之间：靠哪行近就是哪行
    assert_eq!(picker.caret_at((25.0, 22.0)), Some(caret(0, 1)));
    assert_eq!(picker.caret_at((25.0, 28.0)), Some(caret(1, 1)));
    // 图下面很远的地方：最后一行的行尾
    assert_eq!(picker.caret_at((500.0, 900.0)), Some(caret(2, 4)));
    assert_eq!(Picker::new(&[]).caret_at((0.0, 0.0)), None);
}

#[test]
fn the_character_under_the_pointer_is_clamped_to_the_nearest_line_s_ends() {
    let picker = Picker::new(&page());
    assert_eq!(picker.char_at((25.0, 10.0)), Some((0, 1)));
    assert_eq!(picker.char_at((79.0, 40.0)), Some((1, 3)));
    assert_eq!(picker.char_at((-30.0, 70.0)), Some((2, 0)));
    assert_eq!(picker.char_at((900.0, 70.0)), Some((2, 3)));
    assert_eq!(Picker::new(&[]).char_at((0.0, 0.0)), None);
}

#[test]
fn a_line_is_hit_inside_its_box_widened_by_the_slack_and_the_smallest_box_wins() {
    let lines = [
        Line::plain("大", rect(0, 0, 100, 100)),
        Line::plain("小", rect(10, 10, 20, 20)),
    ];
    let picker = Picker::new(&lines);
    assert_eq!(picker.line_at((15.0, 15.0), 0.0), Some(1), "叠着的取小的");
    assert_eq!(picker.line_at((60.0, 60.0), 0.0), Some(0));
    assert_eq!(picker.line_at((101.0, 50.0), 0.0), None);
    assert_eq!(picker.line_at((101.0, 50.0), 1.5), Some(0));
    assert_eq!(picker.line_at((50.0, -1.0), 1.5), Some(0));
    assert_eq!(Picker::new(&[]).line_at((0.0, 0.0), 5.0), None);
}

#[test]
fn a_frame_picks_the_characters_whose_centre_is_inside_whichever_way_it_was_dragged() {
    let mut picker = Picker::new(&page());
    // x 0–35、y 0–45 的框：第一、二行各框住前两个字（中心在 x = 10、30）
    assert!(picker.select_in((0.0, 0.0), (35.0, 45.0)));
    assert_eq!(picker.pieces(), ["一二", "五六"]);
    // 反着拖、选的一样
    assert!(!picker.select_in((35.0, 45.0), (0.0, 0.0)));
    // 框缩成一个点：落在字的中心上才算
    assert!(picker.select_in((10.0, 10.0), (10.0, 10.0)));
    assert_eq!(picker.pieces(), ["一"]);
    assert!(picker.select_in((11.0, 10.0), (11.0, 10.0)));
    assert!(picker.pieces().is_empty());
    // 框住中间一段：只取头一个到最后一个，连成一段
    picker.select_in((25.0, 55.0), (55.0, 90.0));
    assert_eq!(picker.pieces(), ["十甲"]);
    // 框里什么也没有
    picker.select_in((300.0, 300.0), (400.0, 400.0));
    assert!(picker.pieces().is_empty());
}

#[test]
fn double_click_picks_a_run_of_the_same_kind_of_characters() {
    // 汉字一段、字母数字一段、标点各一段、空白一段
    let text = chars("Hello, world 你好,世界 foo_bar 3.14");
    let run = |at: usize| {
        let (from, to) = word_range(&text, at);
        text[from..to].iter().collect::<String>()
    };
    assert_eq!(run(1), "Hello");
    assert_eq!(run(5), ",");
    assert_eq!(run(6), " ");
    assert_eq!(run(8), "world");
    assert_eq!(run(14), "你好");
    assert_eq!(run(16), "世界");
    assert_eq!(run(15), ",", "半角逗号不是汉字");
    assert_eq!(run(20), "foo_bar", "下划线算在词里");
    assert_eq!(run(27), "3");
    assert_eq!(run(28), ".");
    assert_eq!(run(29), "14");

    // 假名连成一段；韩文当字母数字，与空格分开
    let kana = chars("ひらがなカタカナ 안녕하세요");
    assert_eq!(word_range(&kana, 3), (0, 8));
    assert_eq!(word_range(&kana, 10), (9, 14));
    // 超出末尾取最后一个字所在的词；空文字没有词
    assert_eq!(word_range(&text, 999), (text.len() - 2, text.len()));
    assert_eq!(word_range(&[], 0), (0, 0));
}

#[test]
fn selecting_a_word_at_a_point_picks_that_word_only() {
    let mut picker = Picker::new(&[hans("一二三四", 0, 0, 20)]);
    picker.select_word_at((50.0, 10.0));
    assert_eq!(picker.range(0), Some((0, 4)), "汉字连成一段，整行都是");
    // 中间夹着字母：只选点中的那一段
    let mixed = Line {
        text: "你好abc世界".to_string(),
        rect: rect(0, 0, 80, 10),
        words: Vec::new(),
    };
    let mut picker = Picker::new(&[mixed]);
    picker.select_word_at((1.0, 5.0));
    assert_eq!(picker.pieces(), ["你好"]);
    picker.select_word_at((79.0, 5.0));
    assert_eq!(picker.pieces(), ["世界"]);
    // 空的一页：什么也不发生，也不出错
    let mut empty = Picker::new(&[]);
    empty.select_word_at((0.0, 0.0));
    assert!(empty.pieces().is_empty());
}

#[test]
fn the_highlight_is_the_union_of_the_picked_boxes() {
    let mut picker = Picker::new(&page());
    picker.select_between(caret(0, 1), caret(0, 3));
    let lit = picker.highlight(0).expect("选了两个字");
    assert_eq!((lit.x0, lit.y0, lit.x1, lit.y1), (20.0, 0.0, 60.0, 20.0));
    assert!(picker.highlight(1).is_none());
    assert!(picker.highlight(9).is_none());
    // 整行选中时盖满整行
    picker.select_line(1);
    let lit = picker.highlight(1).unwrap();
    assert_eq!((lit.x0, lit.x1), (0.0, 80.0));
}

#[test]
fn white_space_alone_is_not_text_to_copy() {
    let spaced = Line::plain("a b", rect(0, 0, 30, 10));
    let mut picker = Picker::new(&[spaced]);
    picker.select_between(caret(0, 1), caret(0, 2));
    assert_eq!(picker.range(0), Some((1, 2)));
    assert!(picker.pieces().is_empty(), "只有一个空格");
    assert_eq!(picker.picked_chars(), 0);
    // 两头的空白去掉
    picker.select_between(caret(0, 0), caret(0, 2));
    assert_eq!(picker.pieces(), ["a"]);
}

#[test]
fn vertical_lines_are_walked_downwards() {
    let picker = Picker::new(&[Line::plain("竖排文字", rect(0, 0, 20, 80))]);
    // 四个字的中心在 y = 10、30、50、70
    assert_eq!(picker.caret_at((10.0, 45.0)), Some(caret(0, 2)));
    assert_eq!(picker.char_at((10.0, 45.0)), Some((0, 2)));
    assert_eq!(picker.char_at((10.0, 500.0)), Some((0, 3)));
    let mut picker = picker;
    picker.select_between(caret(0, 1), caret(0, 3));
    assert_eq!(picker.pieces(), ["排文"]);
    let lit = picker.highlight(0).unwrap();
    assert_eq!((lit.y0, lit.y1), (20.0, 60.0));
}

#[test]
fn a_line_whose_words_do_not_cover_its_text_is_still_selectable_by_the_line_box() {
    // 词只覆盖了“你好”，整行文字却是“你好吗”：词对不上，按整行的外框匀着分，三个字都能选
    let line = Line {
        text: "你好吗".to_string(),
        rect: rect(0, 0, 60, 20),
        words: vec![Word {
            text: "你好".to_string(),
            rect: rect(0, 0, 40, 20),
        }],
    };
    let mut picker = Picker::new(&[line]);
    picker.select_in((0.0, 0.0), (60.0, 20.0));
    assert_eq!(picker.pieces(), ["你好吗"]);
    picker.select_between(caret(0, 2), caret(0, 3));
    assert_eq!(picker.pieces(), ["吗"]);
}
