use super::*;

#[test]
fn han_kana_and_cjk_punctuation_count_as_cjk_but_hangul_and_latin_do_not() {
    for c in [
        '你', '好', '㐀', 'あ', 'ア', 'ー', '，', '。', '「', '１', 'ｱ', '々',
    ] {
        assert!(is_cjk(c), "{c}");
    }
    for c in ['a', 'Z', '7', ' ', ',', '한', '글', 'é', 'я'] {
        assert!(!is_cjk(c), "{c}");
    }
}

#[test]
fn the_spaces_an_engine_puts_between_han_characters_are_taken_out() {
    assert_eq!(tidy("你 好 世 界"), "你好世界");
    assert_eq!(tidy("你  好   世界"), "你好世界", "几个空格也一样");
    assert_eq!(tidy("  你 好  "), "你好", "两头的空白去掉");
    assert_eq!(tidy("こ ん に ち は"), "こんにちは");
    assert_eq!(tidy("你 好 ， 世 界 。"), "你好，世界。", "标点两边也是");
}

#[test]
fn spaces_next_to_latin_letters_and_digits_stay_but_are_folded_to_one() {
    assert_eq!(tidy("Hello  world"), "Hello world");
    assert_eq!(tidy("hello"), "hello");
    assert_eq!(
        tidy("第 1 章"),
        "第 1 章",
        "汉字与数字之间的空格原文里可能有"
    );
    assert_eq!(tidy("测试 test 测试"), "测试 test 测试");
    assert_eq!(tidy("a\tb"), "a b", "制表符也是空白");
}

#[test]
fn hangul_keeps_its_word_spaces() {
    assert_eq!(tidy("안녕 하세요"), "안녕 하세요");
    // 中文里夹的韩文词不连带吃掉两边的空格
    assert_eq!(tidy("你 好 한글 你 好"), "你好 한글 你好");
}

#[test]
fn nothing_but_blanks_becomes_nothing() {
    assert_eq!(tidy(""), "");
    assert_eq!(tidy(" \t "), "");
}

#[test]
fn lines_are_joined_by_line_breaks_or_into_one_paragraph() {
    assert_eq!(join(&["first", "second"], false), "first\nsecond");
    assert_eq!(join(&[], false), "");
    assert_eq!(join(&["Hello", "world"], true), "Hello world");
    assert_eq!(join(&["你好", "世界"], true), "你好世界");
    assert_eq!(join(&["see", "世界"], true), "see世界");
    assert_eq!(join(&["世界", "see"], true), "世界see");
    assert_eq!(join(&["end", "", "  ", "of line"], true), "end of line");
    assert_eq!(join(&[], true), "");
}

#[test]
fn words_are_joined_like_tidy_and_report_their_character_ranges() {
    let (text, spans) = join_words(["Hello", "世", "界", "ok", ""]);
    assert_eq!(text, "Hello 世界 ok");
    // 数的是字符：空词不占位，词与词之间的空格不属于任何词
    assert_eq!(spans, [(0, 5), (6, 7), (7, 8), (9, 11)]);
    // 与 tidy 对同一句话的整理一致
    assert_eq!(tidy("Hello 世 界 ok"), text);
    // 什么词也没有
    assert_eq!(join_words([]), (String::new(), Vec::new()));
    assert_eq!(join_words(["", ""]), (String::new(), Vec::new()));
}

#[test]
fn word_ranges_count_characters_not_bytes() {
    let (text, spans) = join_words(["héllo", "wörld"]);
    assert_eq!(text, "héllo wörld");
    assert_eq!(spans, [(0, 5), (6, 11)]);
    let chars: Vec<char> = text.chars().collect();
    assert_eq!(
        chars[spans[1].0..spans[1].1].iter().collect::<String>(),
        "wörld"
    );
}
