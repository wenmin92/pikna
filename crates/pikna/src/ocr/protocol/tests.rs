use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

fn tag(tag: &str, name: &str) -> (String, String) {
    (tag.to_string(), name.to_string())
}

#[test]
fn the_language_and_the_lines_come_back_with_their_boxes() {
    let out = "lang\ten-US\tEnglish (United States)\n\
               line\t0\t10.4\t20.6\t300\t30.2\tHello world\n\
               line\t0\t10\t60\t120.5\t30\tSecond line\n\
               line\t1\t5\t6\t7\t8\t第二张图\n";
    let report = parse(out);
    assert_eq!(report.used, [tag("en-US", "English (United States)")]);
    assert_eq!(report.error, None);
    let lines: Vec<(usize, usize, &str, Rect)> = report
        .lines
        .iter()
        .map(|f| (f.image, f.pass, f.line.text.as_str(), f.line.rect))
        .collect();
    assert_eq!(
        lines,
        [
            (0, 0, "Hello world", rect(10, 21, 300, 30)),
            (0, 0, "Second line", rect(10, 60, 121, 30)),
            (1, 0, "第二张图", rect(5, 6, 7, 8)),
        ]
    );
}

#[test]
fn a_byte_order_mark_and_windows_line_ends_do_no_harm() {
    let out = "\u{feff}lang\tzh-Hans-CN\t中文(简体，中国)\r\nline\t0\t1\t2\t3\t4\t你好\r\n";
    let report = parse(out);
    assert_eq!(report.used[0].1, "中文(简体，中国)");
    assert_eq!(report.lines.len(), 1);
    assert_eq!(
        report.lines[0].line.text, "你好",
        "行尾的回车不能留在文字里"
    );
}

#[test]
fn a_language_without_a_display_name_is_shown_by_its_tag() {
    assert_eq!(parse("lang\tja\n").used, [tag("ja", "ja")]);
    assert!(parse("lang\t\tx\n").used.is_empty());
    assert!(parse("lang\n").used.is_empty());
}

#[test]
fn every_language_that_was_used_is_kept_in_the_order_it_was_named() {
    let report = parse("lang\ten-US\tEnglish\nlang\tzh-Hans-CN\t中文\n");
    assert_eq!(
        report.used,
        [tag("en-US", "English"), tag("zh-Hans-CN", "中文")]
    );
}

#[test]
fn the_available_languages_are_listed_in_order() {
    let report = parse("langs\ten-US\tEnglish\nlangs\tzh-Hans-CN\t中文\nlangs\tde\n");
    assert_eq!(
        report.languages,
        [
            tag("en-US", "English"),
            tag("zh-Hans-CN", "中文"),
            tag("de", "de"),
        ]
    );
}

#[test]
fn an_error_says_what_kind_it_is() {
    assert_eq!(
        parse("error\tnolang\ten-US,de-DE\n").error,
        Some(Problem::NoLanguage("en-US,de-DE".to_string()))
    );
    assert_eq!(
        parse("error\tnolang\t\n").error,
        Some(Problem::NoLanguage(String::new()))
    );
    assert_eq!(
        parse("error\tother\t找不到文件\n").error,
        Some(Problem::Other("找不到文件".to_string()))
    );
    // 不认识的类别当别的错；说明里的制表符接回去
    assert_eq!(
        parse("error\tweird\ta\tb\n").error,
        Some(Problem::Other("a\tb".to_string()))
    );
    // 说明里的制表符再多，也一个不丢
    assert_eq!(
        parse("error\tother\t1\t2\t3\t4\t5\t6\t7\t8\n").error,
        Some(Problem::Other("1\t2\t3\t4\t5\t6\t7\t8".to_string()))
    );
}

#[test]
fn a_box_is_at_least_one_pixel_and_junk_lines_are_skipped() {
    let out = "line\t0\t5\t5\t0\t0.2\tTiny\n\
               line\t0\tx\t5\t5\t5\tbad number\n\
               line\t0\t5\t5\t5\n\
               line\tzero\t5\t5\t5\t5\tbad index\n\
               line\t0\tNaN\t5\t5\t5\tnot finite\n\
               hello\tworld\n\
               \n\
               line\t2\t1\t2\t3\t4\t带\t制表符的文字\n";
    let report = parse(out);
    assert_eq!(report.lines.len(), 2, "{:?}", report.lines);
    assert_eq!(report.lines[0].line.rect, rect(5, 5, 1, 1));
    assert_eq!(report.lines[1].image, 2);
    assert_eq!(report.lines[1].line.text, "带\t制表符的文字");
}

#[test]
fn a_line_can_say_which_pass_it_came_from() {
    let out = "lang\ten-US\tEnglish\nlang\tzh-Hans-CN\t中文\n\
               line\t0\t1\t2\t30\t4\t0\tfirst pass\n\
               line\t0\t1\t2\t30\t4\t1\t第二遍\n\
               line\t3\t1\t2\t30\t4\t1\t2026\n";
    let report = parse(out);
    let found: Vec<(usize, usize, &str)> = report
        .lines
        .iter()
        .map(|f| (f.image, f.pass, f.line.text.as_str()))
        .collect();
    assert_eq!(
        found,
        [(0, 0, "first pass"), (0, 1, "第二遍"), (3, 1, "2026")]
    );
}

#[test]
fn a_number_in_the_sixth_field_is_the_text_when_nothing_follows_it() {
    // 没有“第几遍”的写法里，文字恰好是个数：它就是文字
    let report = parse("line\t0\t1\t2\t3\t4\t2026\n");
    assert_eq!(report.lines.len(), 1);
    assert_eq!(
        (report.lines[0].pass, report.lines[0].line.text.as_str()),
        (0, "2026")
    );
    // 不是整数的不会被当成“第几遍”
    let report = parse("line\t0\t1\t2\t3\t4\t-1\ttext\n");
    assert_eq!(report.lines[0].pass, 0);
    assert_eq!(report.lines[0].line.text, "-1\ttext");
    // 后面什么也没有的“第几遍”不成一行
    assert!(parse("line\t0\t1\t2\t3\t4\n").lines.is_empty());
}

#[test]
fn nothing_at_all_is_an_empty_report() {
    assert_eq!(parse(""), Report::default());
    assert_eq!(parse("\n\n"), Report::default());
}

/// 整理结果：语言缺失时的说明里带上脚本说的“已有语言”。
fn finish(text: &str, success: bool, stderr: &[u8], images: usize) -> Result<Output, Error> {
    parse(text).into_output(
        "某某识别",
        "某某程序",
        success,
        stderr,
        images,
        |installed| format!("缺语言（有：{installed}）"),
    )
}

#[test]
fn what_the_script_reports_becomes_one_list_of_lines_per_image() {
    let out = "lang\ten-US\tEnglish (United States)\n\
               line\t0\t1\t2\t30\t4\tfirst\n\
               line\t1\t5\t6\t70\t8\tthird\n\
               line\t0\t1\t20\t30\t4\tsecond\n\
               line\t9\t0\t0\t1\t1\tno such image\n";
    let done = finish(out, true, b"", 2).unwrap();
    assert_eq!(done.language, "English (United States)");
    assert_eq!(done.tiles.len(), 2);
    let texts = |tile: &[Line]| -> Vec<String> { tile.iter().map(|l| l.text.clone()).collect() };
    assert_eq!(texts(&done.tiles[0]), ["first", "second"]);
    assert_eq!(texts(&done.tiles[1]), ["third"]);
}

#[test]
fn several_languages_are_named_together_and_their_readings_are_merged_per_image() {
    // 第 0 张：英文引擎只认出 “Pikna”，中文引擎认全了；第 1 张：两边都是英文，取英文引擎的
    let out = "lang\ten-US\tEnglish (United States)\n\
               lang\tzh-Hans-CN\t中文(简体，中国)\n\
               line\t0\t30\t166\t100\t36\t0\tPikna\n\
               line\t0\t30\t160\t280\t44\t1\tPikna 看图软件\n\
               line\t0\t30\t40\t220\t40\t1\t你好，世界。\n\
               line\t1\t10\t10\t200\t30\t0\tjumps over\n\
               line\t1\t10\t10\t200\t30\t1\tjumps ove r\n";
    let done = finish(out, true, b"", 2).unwrap();
    assert_eq!(done.language, "English (United States)、中文(简体，中国)");
    let texts = |tile: &[Line]| -> Vec<String> { tile.iter().map(|l| l.text.clone()).collect() };
    assert_eq!(texts(&done.tiles[0]), ["你好，世界。", "Pikna 看图软件"]);
    assert_eq!(texts(&done.tiles[1]), ["jumps over"]);
}

#[test]
fn a_line_from_a_pass_that_was_never_announced_is_dropped() {
    let out =
        "lang\ten-US\tEnglish\nline\t0\t1\t2\t30\t4\t5\tghost\nline\t0\t1\t2\t30\t4\t0\treal\n";
    let done = finish(out, true, b"", 1).unwrap();
    assert_eq!(done.tiles[0].len(), 1);
    assert_eq!(done.tiles[0][0].text, "real");
}

#[test]
fn an_image_without_any_text_is_a_success_with_no_lines() {
    let done = finish("lang\ten-US\tEnglish\n", true, b"", 1).unwrap();
    assert_eq!(done.tiles, vec![Vec::new()]);
}

#[test]
fn a_missing_language_makes_the_engine_unavailable() {
    let err = finish("error\tnolang\ten-US,zh-Hans-CN\n", false, b"", 1).unwrap_err();
    assert_eq!(
        err,
        Error::Unavailable("缺语言（有：en-US,zh-Hans-CN）".to_string())
    );
}

#[test]
fn another_error_from_the_script_is_a_failure_with_its_reason() {
    let err = finish("error\tother\t找不到文件\n", false, b"", 1).unwrap_err();
    assert_eq!(err, Error::Failed("某某识别出了错：找不到文件".to_string()));
}

#[test]
fn a_script_that_said_nothing_is_a_failure_that_quotes_the_error_output() {
    let err = finish("", false, b"\nThe term 'x' is not recognized\n", 1).unwrap_err();
    let Error::Failed(text) = err else { panic!() };
    assert!(text.starts_with("某某程序 没有交回识别结果"), "{text}");
    assert!(text.ends_with("：The term 'x' is not recognized"), "{text}");
    // 没有错误输出就没有“：……”
    let Error::Failed(text) = finish("", true, b"", 1).unwrap_err() else {
        panic!()
    };
    assert_eq!(text, "某某程序 没有交回识别结果");
}

#[test]
fn half_a_result_from_a_script_that_died_is_not_taken_for_a_success() {
    let out = "lang\ten-US\tEnglish\nline\t0\t1\t2\t3\t4\thalf\n";
    let Error::Failed(text) = finish(out, false, b"boom", 2).unwrap_err() else {
        panic!()
    };
    assert!(text.contains("一半") && text.ends_with("：boom"), "{text}");
}

#[test]
fn what_went_wrong_is_told_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let finish = |text: &str, success: bool, stderr: &[u8]| {
            parse(text).into_output(
                "The engine",
                "scripthost",
                success,
                stderr,
                1,
                |installed| format!("missing ({installed})"),
            )
        };
        let why = |result: Result<Output, Error>| result.expect_err("本该失败").to_string();
        let half = "lang\ten-US\tEnglish\nline\t0\t1\t2\t3\t4\thalf\n";
        let told = [
            (
                why(finish("error\tother\tfile not found\n", false, b"")),
                "The engine reported an error: file not found",
            ),
            (
                why(finish("", false, b"")),
                "No recognition result came back from scripthost",
            ),
            (
                why(finish("", false, b"\nThe term 'x' is not recognized\n")),
                "No recognition result came back from scripthost: The term 'x' is not recognized",
            ),
            (
                why(finish(half, false, b"boom")),
                "Recognition stopped halfway because scripthost exited: boom",
            ),
            (
                why(finish(half, false, b"")),
                "Recognition stopped halfway because scripthost exited",
            ),
        ];
        for (got, want) in told {
            assert_eq!(got, want);
            assert!(!has_cjk(&got), "{got}");
        }
        // 缺语言的说明是调用方写的，原样带回来
        assert_eq!(
            finish("error\tnolang\ten-US,de\n", false, b"").unwrap_err(),
            Error::Unavailable("missing (en-US,de)".to_string())
        );
        // 几种语言一起认：显示名之间用英文的逗号
        let out = "lang\ten-US\tEnglish (United States)\nlang\tde\tDeutsch\n";
        assert_eq!(
            finish(out, true, b"").unwrap().language,
            "English (United States), Deutsch"
        );
    });
}

#[test]
fn word_records_attach_to_the_line_before_them() {
    let out = "lang\ten-US\tEnglish\n\
               line\t0\t10\t20\t120\t16\tHello world\n\
               word\t10\t20\t50\t12\tHello\n\
               word\t70.4\t22\t60\t14\tworld\n\
               line\t0\t10\t50\t90\t12\tSecond\n\
               line\t0\t10\t80\t90\t12\tNo words here\n";
    let report = parse(out);
    assert_eq!(report.lines.len(), 3);
    let first = &report.lines[0].line;
    assert_eq!(first.text, "Hello world");
    assert_eq!(
        first.words,
        [
            Word {
                text: "Hello".to_string(),
                rect: rect(10, 20, 50, 12)
            },
            Word {
                text: "world".to_string(),
                rect: rect(70, 22, 60, 14)
            },
        ]
    );
    // 没有 word 记录的行：词是空的，逐字位置只能按整行估
    assert!(report.lines[1].line.words.is_empty());
    assert!(report.lines[2].line.words.is_empty());
}

#[test]
fn a_word_record_that_cannot_be_read_or_has_no_line_is_skipped() {
    // 开头就来了个词：前面没有行，无处可挂
    let out = "word\t1\t2\t3\t4\tOrphan\n\
               line\t0\t0\t0\t100\t10\tAB CD\n\
               word\t0\t0\t40\t10\tAB\n\
               word\tx\t0\t40\t10\tbad number\n\
               word\t50\t0\t40\n\
               word\t50\t0\t40\t10\t \n\
               word\t50\t0\t40\t10\tCD\n";
    let report = parse(out);
    assert_eq!(report.lines.len(), 1);
    let texts: Vec<&str> = report.lines[0]
        .line
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(texts, ["AB", "CD"]);
    // 一条没读懂的 line 后面跟着的词，不会挂到更早的那一行上
    let out = "line\t0\t0\t0\t100\t10\tGood\n\
               line\t0\toops\t0\t100\t10\tBroken\n\
               word\t0\t0\t10\t10\tstray\n";
    let report = parse(out);
    assert_eq!(report.lines.len(), 1);
    assert!(report.lines[0].line.words.is_empty());
}

#[test]
fn a_word_box_is_at_least_one_pixel_wide_and_tall() {
    let out = "line\t0\t0\t0\t100\t10\tx\nword\t5\t5\t0\t0\tx\n";
    let report = parse(out);
    assert_eq!(report.lines[0].line.words[0].rect, rect(5, 5, 1, 1));
}
