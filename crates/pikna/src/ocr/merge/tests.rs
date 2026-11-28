use super::*;

fn line(text: &str, x: i32, y: i32, w: i32, h: i32) -> Line {
    Line {
        text: text.to_string(),
        rect: Rect { x, y, w, h },
    }
}

fn pass(tag: &str, lines: Vec<Line>) -> Pass {
    Pass {
        tag: tag.to_string(),
        lines,
    }
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

/// 实测的样子（Windows 的英文引擎与中文引擎各认一遍 zh.png）：英文的只认出 “Pikna”。
fn chinese_picture() -> Vec<Pass> {
    vec![
        pass("en-US", vec![line("Pikna", 30, 166, 100, 36)]),
        pass(
            "zh-Hans-CN",
            vec![
                line("你好，世界。", 30, 40, 220, 40),
                line("图片文字识别测试。", 30, 100, 340, 40),
                line("Pikna 看图软件", 30, 160, 280, 44),
            ],
        ),
    ]
}

#[test]
fn the_reading_that_knows_the_characters_wins_where_both_found_something() {
    let merged = combine(chinese_picture());
    assert_eq!(
        texts(&merged),
        ["你好，世界。", "图片文字识别测试。", "Pikna 看图软件"]
    );
    // 框也换成认全了的那一行的，不是英文引擎那截窄的
    assert_eq!(
        merged[2].rect,
        Rect {
            x: 30,
            y: 160,
            w: 280,
            h: 44
        }
    );
}

#[test]
fn plain_latin_text_is_read_by_the_latin_engine_even_when_the_chinese_one_is_listed_first() {
    // 实测：中文引擎读英文会多出空格（“jumps ove r”）
    let merged = combine(vec![
        pass(
            "zh-Hans-CN",
            vec![
                line("jumps ove r the lazy dog.", 30, 100, 400, 40),
                line("Pikna OCR 2026 · 1 1 · 27", 30, 160, 410, 40),
            ],
        ),
        pass(
            "en-US",
            vec![
                line("jumps over the lazy dog.", 30, 100, 420, 40),
                line("Pikna OCR 2026-11-27", 30, 160, 410, 40),
            ],
        ),
    ]);
    assert_eq!(
        texts(&merged),
        ["jumps over the lazy dog.", "Pikna OCR 2026-11-27"]
    );
}

#[test]
fn a_tie_goes_to_the_language_listed_first() {
    let merged = combine(vec![
        pass("en-US", vec![line("color", 0, 0, 50, 20)]),
        pass("en-GB", vec![line("colour", 0, 0, 50, 20)]),
    ]);
    assert_eq!(texts(&merged), ["color"]);
    // 反过来写就反过来
    let merged = combine(vec![
        pass("en-GB", vec![line("colour", 0, 0, 50, 20)]),
        pass("en-US", vec![line("color", 0, 0, 50, 20)]),
    ]);
    assert_eq!(texts(&merged), ["colour"]);
}

#[test]
fn accented_letters_and_cyrillic_count_as_knowing_the_script_too() {
    let merged = combine(vec![
        pass("en-US", vec![line("cafe au lait", 0, 0, 100, 20)]),
        pass("fr-FR", vec![line("café au lait", 0, 0, 100, 20)]),
    ]);
    assert_eq!(texts(&merged), ["café au lait"]);
    let merged = combine(vec![
        pass("en-US", vec![line("Mockba", 0, 0, 100, 20)]),
        pass("ru-RU", vec![line("Москва", 0, 0, 100, 20)]),
    ]);
    assert_eq!(texts(&merged), ["Москва"]);
}

#[test]
fn a_line_only_one_pass_found_is_kept_and_slotted_in_by_its_height() {
    let merged = combine(vec![
        pass(
            "en-US",
            vec![line("top", 10, 10, 50, 20), line("bottom", 10, 200, 60, 20)],
        ),
        pass("zh-Hans-CN", vec![line("中间", 10, 100, 40, 20)]),
    ]);
    assert_eq!(texts(&merged), ["top", "中间", "bottom"]);
    // 比谁都靠下的接在最后，比谁都靠上的排在最前
    let merged = combine(vec![
        pass("en-US", vec![line("middle", 10, 100, 50, 20)]),
        pass(
            "zh-Hans-CN",
            vec![line("下", 10, 300, 20, 20), line("上", 10, 0, 20, 20)],
        ),
    ]);
    assert_eq!(texts(&merged), ["上", "middle", "下"]);
}

#[test]
fn one_wide_line_replaces_the_fragments_it_covers() {
    // 英文引擎把 “Hello” 与一截乱码分成了两行，中文引擎读成了完整的一行
    let merged = combine(vec![
        pass(
            "en-US",
            vec![line("Hello", 10, 10, 60, 20), line("II 7", 80, 12, 40, 18)],
        ),
        pass("zh-Hans-CN", vec![line("Hello 你好", 10, 10, 120, 20)]),
    ]);
    assert_eq!(texts(&merged), ["Hello 你好"]);
}

#[test]
fn a_covering_line_without_more_special_letters_changes_nothing() {
    let merged = combine(vec![
        pass(
            "en-US",
            vec![line("Hello", 10, 10, 60, 20), line("world", 80, 10, 60, 20)],
        ),
        pass("de-DE", vec![line("Hello world", 10, 10, 130, 20)]),
    ]);
    assert_eq!(texts(&merged), ["Hello", "world"]);
}

#[test]
fn one_pass_comes_back_as_it_was_and_nothing_gives_nothing() {
    let only = vec![line("b", 0, 50, 10, 10), line("a", 0, 0, 10, 10)];
    let merged = combine(vec![pass("en-US", only.clone())]);
    // 一遍的结果不重排：引擎说的阅读顺序就是顺序
    assert_eq!(merged, only);
    assert!(combine(Vec::new()).is_empty());
    assert!(combine(vec![pass("en-US", Vec::new()), pass("zh", Vec::new())]).is_empty());
}

#[test]
fn lines_of_one_pass_that_overlap_each_other_stay_apart_until_another_pass_covers_them() {
    // 同一遍里重叠的行，是引擎自己分的；只在后一遍来的时候才拿来比较
    let merged = combine(vec![pass(
        "en-US",
        vec![line("a", 0, 0, 10, 10), line("b", 0, 0, 10, 10)],
    )]);
    assert_eq!(texts(&merged), ["a", "b"]);
}

#[test]
fn only_cjk_languages_are_sent_to_the_back() {
    assert!(reads_cjk("zh-Hans-CN") && reads_cjk("zh") && reads_cjk("ZH_tw"));
    assert!(reads_cjk("ja") && reads_cjk("ja-JP") && reads_cjk("ko-KR"));
    assert!(!reads_cjk("en-US") && !reads_cjk("ru-RU") && !reads_cjk("de"));
    assert!(!reads_cjk("") && !reads_cjk("zhx-Latn"));
}

#[test]
fn special_letters_are_letters_outside_ascii() {
    assert_eq!(special_letters("Hello 123, world!"), 0);
    assert_eq!(special_letters("你好，世界。"), 4, "标点不算");
    assert_eq!(special_letters("ひらがなカタカナ한글"), 10);
    assert_eq!(special_letters("café Москва"), 7);
    assert_eq!(special_letters(""), 0);
    // 数字、符号不是字母，哪怕不是 ASCII
    assert_eq!(special_letters("①②€½"), 0);
}

#[test]
fn boxes_count_as_one_place_when_the_smaller_is_mostly_inside_the_larger() {
    let r = |x, y, w, h| Rect { x, y, w, h };
    assert!(same_place(&r(0, 0, 100, 20), &r(0, 0, 100, 20)));
    // 窄的在宽的里面
    assert!(same_place(&r(0, 0, 300, 40), &r(10, 5, 100, 30)));
    assert!(same_place(&r(10, 5, 100, 30), &r(0, 0, 300, 40)));
    // 小的那个恰好一半在里面
    assert!(same_place(&r(0, 0, 100, 20), &r(50, 0, 100, 20)));
    // 不到一半
    assert!(!same_place(&r(0, 0, 100, 20), &r(51, 0, 100, 20)));
    // 上下相邻的两行、左右挨着的两个词不是同一处
    assert!(!same_place(&r(0, 0, 100, 20), &r(0, 20, 100, 20)));
    assert!(!same_place(&r(0, 0, 100, 20), &r(100, 0, 100, 20)));
    assert!(!same_place(&r(0, 0, 100, 20), &r(500, 500, 10, 10)));
}

#[test]
fn absurd_boxes_do_not_overflow() {
    let r = |x, y, w, h| Rect { x, y, w, h };
    let huge = r(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    assert!(same_place(&huge, &huge));
    assert!(!same_place(&huge, &r(i32::MAX - 1, i32::MAX - 1, 1, 1)));
    let _ = combine(vec![
        pass(
            "en-US",
            vec![Line {
                text: "x".into(),
                rect: huge,
            }],
        ),
        pass(
            "zh",
            vec![Line {
                text: "字".into(),
                rect: huge,
            }],
        ),
    ]);
}
