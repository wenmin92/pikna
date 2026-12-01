use std::ffi::OsString;
use std::fs;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};
use crate::ocr::testing::{FakeTesseract, SAMPLE_TSV};

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// 一个干净的临时文件夹（每个测试各用各的名字）。
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-tess-test-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_language_list_is_whatever_follows_the_heading() {
    let five = "List of available languages in \"/usr/share/tessdata/\" (3):\n\
                eng\nchi_sim\nosd\n";
    assert_eq!(parse_languages(five), ["eng", "chi_sim", "osd"]);
    // 4.x 的写法：没有目录，写在错误输出里（所以调用方把两路输出连起来读）
    let four = "\nList of available languages (2):\r\neng\r\ndeu\r\n";
    assert_eq!(parse_languages(four), ["eng", "deu"]);
    // 说明之前的杂音不算语言；重复的只留一个
    let noisy = "Warning: something\nList of available languages (2):\neng\neng\n\n";
    assert_eq!(parse_languages(noisy), ["eng"]);
    assert!(parse_languages("").is_empty());
    assert!(parse_languages("eng\nfra\n").is_empty(), "没有说明就不敢认");
}

#[test]
fn osd_and_script_models_are_not_languages() {
    assert!(is_language("eng"));
    assert!(is_language("chi_sim"));
    assert!(!is_language("osd"));
    assert!(!is_language("script/Latin"));
    assert!(!is_language("script\\Han"));
}

#[test]
fn wanted_languages_are_used_when_installed_and_reported_when_not() {
    let installed = strings(&["eng", "chi_sim", "osd"]);
    let locale = strings(&["de", "en"]);
    // 写了的：先写的在前，没装的跳过
    assert_eq!(
        pick(&strings(&["zh-Hans", "ja", "en"]), &installed, &locale),
        Ok(strings(&["chi_sim", "eng"]))
    );
    // 直接写 tesseract 的名字也行
    assert_eq!(
        pick(&strings(&["eng"]), &installed, &locale),
        Ok(strings(&["eng"]))
    );
    // 一种也没装：交回想要的 tesseract 名字，用于说明
    assert_eq!(
        pick(&strings(&["ja", "ko"]), &installed, &locale),
        Err(strings(&["jpn", "kor"]))
    );
    // 表里没有的标签原样当作名字
    assert_eq!(
        pick(&strings(&["xx-YY"]), &installed, &locale),
        Err(strings(&["xx-YY"]))
    );
}

#[test]
fn without_a_wish_the_locale_decides_then_english_then_whatever_is_there() {
    let locale = strings(&["zh-Hans", "en"]);
    assert_eq!(
        pick(&[], &strings(&["eng", "chi_sim", "osd"]), &locale),
        Ok(strings(&["chi_sim", "eng"]))
    );
    // 系统语言没装就退到英文
    assert_eq!(
        pick(&[], &strings(&["eng", "osd"]), &strings(&["ja"])),
        Ok(strings(&["eng"]))
    );
    // 连英文也没有：装了的头一种（不是 osd）
    assert_eq!(
        pick(&[], &strings(&["osd", "deu", "fra"]), &strings(&["ja"])),
        Ok(strings(&["deu"]))
    );
    // 什么语言数据也没有
    assert_eq!(pick(&[], &strings(&["osd"]), &locale), Err(Vec::new()));
    assert_eq!(pick(&[], &[], &locale), Err(Vec::new()));
}

#[test]
fn a_missing_language_says_what_is_missing_what_is_there_and_what_to_do() {
    let text = no_data(&strings(&["jpn"]), &strings(&["eng", "osd", "script/Han"]));
    assert!(text.contains("“jpn”"), "{text}");
    assert!(text.contains("装了的有：eng"), "{text}");
    assert!(!text.contains("osd") && !text.contains("script"), "{text}");
    assert!(text.contains("ocr.languages"), "{text}");
    assert!(no_data(&[], &[]).contains("一种语言的数据也没有"));
    assert!(no_data(&[], &[]).contains("没有可用的语言数据"));
}

#[test]
fn words_on_one_line_are_joined_and_their_boxes_merged() {
    let lines = parse_tsv(SAMPLE_TSV);
    let got: Vec<(&str, Rect)> = lines.iter().map(|l| (l.text.as_str(), l.rect)).collect();
    let rect = |x, y, w, h| Rect { x, y, w, h };
    assert_eq!(
        got,
        [
            // 10..60 与 70..130 合起来是 10..130；上沿取更靠上的 20，下沿取更靠下的 36
            ("Hello world", rect(10, 20, 120, 16)),
            ("Second", rect(10, 50, 90, 12)),
            ("你 好", rect(10, 200, 65, 20)),
        ]
    );
}

#[test]
fn every_word_keeps_its_own_box_on_its_line() {
    let rect = |x, y, w, h| Rect { x, y, w, h };
    let words: Vec<Vec<(String, Rect)>> = parse_tsv(SAMPLE_TSV)
        .into_iter()
        .map(|line| line.words.into_iter().map(|w| (w.text, w.rect)).collect())
        .collect();
    let word = |text: &str, r: Rect| (text.to_string(), r);
    assert_eq!(
        words,
        [
            vec![
                word("Hello", rect(10, 20, 50, 12)),
                word("world", rect(70, 22, 60, 14))
            ],
            vec![word("Second", rect(10, 50, 90, 12))],
            vec![
                word("你", rect(10, 200, 30, 20)),
                word("好", rect(45, 200, 30, 20))
            ],
        ]
    );
}

#[test]
fn rows_that_are_not_words_or_have_no_text_are_ignored() {
    // 只有层级 1 到 4 的行、空词、缺列的行、不是数字的坐标
    let tsv = "level\tpage_num\n\
               4\t1\t1\t1\t1\t0\t10\t20\t200\t14\t-1\t\n\
               5\t1\t1\t1\t1\t1\t10\t20\t50\t12\t-1\t\n\
               5\t1\t1\t1\t1\t2\t10\t20\t50\t12\t90\t   \n\
               5\t1\t1\t1\t1\n\
               5\t1\t1\t1\tx\t1\t10\t20\t50\t12\t90\tbad line number\n\
               5\t1\t1\t1\t2\t1\tleft\t20\t50\t12\t90\tbad coordinate\n";
    assert!(parse_tsv(tsv).is_empty());
    assert!(parse_tsv("").is_empty());
}

#[test]
fn windows_line_ends_and_stray_negative_sizes_do_no_harm() {
    let tsv = "5\t1\t1\t1\t1\t1\t10\t20\t0\t-5\t90\tWord\r\n";
    let lines = parse_tsv(tsv);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "Word", "回车不能留在文字里");
    assert!(lines[0].rect.w >= 1 && lines[0].rect.h >= 1);
}

#[test]
fn a_page_or_block_change_starts_a_new_line_even_with_the_same_line_number() {
    let tsv = "5\t1\t1\t1\t1\t1\t0\t0\t10\t10\t90\tfirst\n\
               5\t1\t2\t1\t1\t1\t0\t30\t10\t10\t90\tsecond\n\
               5\t2\t2\t1\t1\t1\t0\t60\t10\t10\t90\tthird\n";
    let texts: Vec<String> = parse_tsv(tsv).into_iter().map(|l| l.text).collect();
    assert_eq!(texts, ["first", "second", "third"]);
}

#[test]
fn a_configured_location_is_taken_as_is_or_refused() {
    let dir = scratch("configured");
    let exe = dir.join("my-tesseract");
    fs::write(&exe, "x").unwrap();
    assert_eq!(find(Some(&exe), None, &[]).unwrap(), exe);
    // 写明了位置就只认它：别处有也不能悄悄换
    let elsewhere = dir.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let name = if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    };
    fs::write(elsewhere.join(name), "x").unwrap();
    let path_var = OsString::from(&elsewhere);
    let err = find(Some(&dir.join("missing")), Some(&path_var), &[]).unwrap_err();
    let Error::Unavailable(text) = err else {
        panic!("找不到应当是“不可用”");
    };
    assert!(
        text.contains("ocr.tesseract") && text.contains("missing"),
        "{text}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn without_a_configured_location_path_comes_first_then_the_usual_places() {
    let dir = scratch("search");
    let name = if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    };
    let (one, two, usual) = (dir.join("one"), dir.join("two"), dir.join("usual"));
    for d in [&one, &two, &usual] {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join(name), "x").unwrap();
    }
    let path_var = std::env::join_paths([&one, &two]).unwrap();
    let places = [usual.join(name)];
    assert_eq!(
        find(None, Some(&path_var), &places).unwrap(),
        one.join(name)
    );
    // PATH 里没有，才看常见的安装位置
    assert_eq!(find(None, None, &places).unwrap(), usual.join(name));
    // 都没有
    let err = find(None, None, &[dir.join("none")]).unwrap_err();
    let Error::Unavailable(text) = err else {
        panic!();
    };
    assert!(text.contains("没有找到 tesseract"), "{text}");
    assert!(text.contains("ocr.tesseract"), "{text}");
    let _ = fs::remove_dir_all(&dir);
}

// ---- 用假的 tesseract（见 testing.rs）把整条路走一遍 ----

#[test]
fn the_installed_languages_come_from_list_langs() {
    let fake = FakeTesseract::new("list", &["eng", "chi_sim", "osd"], "");
    let never = AtomicBool::new(false);
    assert_eq!(
        installed_languages(&fake.exe, &never).unwrap(),
        ["eng", "chi_sim", "osd"]
    );
}

#[test]
fn a_whole_run_reads_the_tsv_and_names_the_languages_it_used() {
    let fake = FakeTesseract::new("run", &["eng", "chi_sim", "osd"], SAMPLE_TSV);
    let never = AtomicBool::new(false);
    let image = fake.dir.join("a b.png");
    let wanted = strings(&["zh-Hans", "en"]);
    let out = recognize(&fake.exe, std::slice::from_ref(&image), &wanted, &never).unwrap();
    assert_eq!(out.language, "chi_sim+eng");
    assert_eq!(out.tiles.len(), 1);
    let texts: Vec<&str> = out.tiles[0].iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["Hello world", "Second", "你 好"]);
    assert_eq!(
        fake.calls(),
        [format!("{} stdout -l chi_sim+eng tsv", image.display())]
    );
}

#[test]
fn several_images_are_read_one_after_another() {
    let fake = FakeTesseract::new("many", &["eng"], SAMPLE_TSV);
    let never = AtomicBool::new(false);
    let images = [fake.dir.join("a.png"), fake.dir.join("b.png")];
    let out = recognize(&fake.exe, &images, &strings(&["en"]), &never).unwrap();
    assert_eq!(out.tiles.len(), 2);
    assert_eq!(fake.calls().len(), 2);
}

#[test]
fn a_language_that_is_not_installed_is_reported_before_anything_runs() {
    let fake = FakeTesseract::failing("missing", &["eng", "chi_sim", "osd"], "should not run");
    let never = AtomicBool::new(false);
    let err = recognize(
        &fake.exe,
        &[fake.dir.join("a.png")],
        &strings(&["ja"]),
        &never,
    )
    .unwrap_err();
    let Error::Unavailable(text) = err else {
        panic!("{err:?}");
    };
    assert!(
        text.contains("“jpn”") && text.contains("eng、chi_sim"),
        "{text}"
    );
    assert!(fake.calls().is_empty(), "语言不够就不该去认图");
}

#[test]
fn a_failing_run_is_a_failure_that_quotes_what_tesseract_said() {
    let fake = FakeTesseract::failing("fail", &["eng"], "Cannot open input file: x.png\n");
    let never = AtomicBool::new(false);
    let err = recognize(
        &fake.exe,
        &[fake.dir.join("x.png")],
        &strings(&["en"]),
        &never,
    )
    .unwrap_err();
    let Error::Failed(text) = err else {
        panic!("{err:?}");
    };
    assert!(text.contains("Cannot open input file"), "{text}");
}

#[test]
fn language_data_that_will_not_load_is_taken_for_a_missing_language() {
    let fake = FakeTesseract::failing(
        "broken",
        &["eng", "chi_sim"],
        "Error opening data file /x/chi_sim.traineddata\n",
    );
    let never = AtomicBool::new(false);
    let err = recognize(
        &fake.exe,
        &[fake.dir.join("x.png")],
        &strings(&["zh-Hans"]),
        &never,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Unavailable(_)), "{err:?}");
}

#[test]
fn what_is_missing_is_told_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let what_to_do = "Install the data for that language (on Debian and Ubuntu the package is called tesseract-ocr-<language>; Homebrew’s tesseract-lang has them all), or change the setting ocr.languages to a language that is installed";
        // 语言数据缺了：缺什么、有什么、怎么办
        assert_eq!(
            no_data(
                &strings(&["jpn", "kor"]),
                &strings(&["eng", "osd", "fra", "script/Han"])
            ),
            format!(
                "Language data for “jpn, kor” is not installed in tesseract (installed: eng, fra). {what_to_do}"
            )
        );
        assert_eq!(
            no_data(&[], &[]),
            format!(
                "No usable language data is installed in tesseract (no language data at all). {what_to_do}"
            )
        );

        // 设置里写的位置不是文件
        let dir = scratch("english");
        let missing = dir.join("missing");
        let Error::Unavailable(text) = find(Some(&missing), None, &[]).unwrap_err() else {
            panic!("找不到应当是“不可用”");
        };
        assert_eq!(
            text,
            format!(
                "The path in the setting ocr.tesseract, “{}”, is not a file",
                missing.display()
            )
        );
        // 哪儿都没找到：各系统的装法不一样
        let Error::Unavailable(text) = find(None, None, &[dir.join("none")]).unwrap_err() else {
            panic!("找不到应当是“不可用”");
        };
        let how = if cfg!(windows) {
            "Install it with winget install UB-Mannheim.TesseractOCR or scoop install tesseract"
        } else if cfg!(target_os = "macos") {
            "Install it with brew install tesseract (to recognize Chinese, also run brew install tesseract-lang)"
        } else {
            "Install it with your system’s package manager (on Debian and Ubuntu: sudo apt install tesseract-ocr, then the languages you need, such as tesseract-ocr-chi-sim)"
        };
        assert_eq!(
            text,
            format!(
                "Cannot find tesseract. {how}; if it is installed elsewhere, put its location in the setting ocr.tesseract"
            )
        );
        let _ = fs::remove_dir_all(&dir);

        // 问不出装了哪些语言
        let never = AtomicBool::new(false);
        let silent = FakeTesseract::new("english-silent", &[], "");
        assert_eq!(
            installed_languages(&silent.exe, &never).unwrap_err(),
            Error::Failed("Cannot tell which languages tesseract has installed".to_string())
        );

        // 认图失败：引用 tesseract 的原话
        let failing =
            FakeTesseract::failing("english-fail", &["eng"], "Cannot open input file: x.png\n");
        let image = [failing.dir.join("x.png")];
        assert_eq!(
            recognize(&failing.exe, &image, &strings(&["en"]), &never).unwrap_err(),
            Error::Failed(
                "Recognition with tesseract failed: Cannot open input file: x.png".to_string()
            )
        );
        // 要的语言没装：同样说英文
        let err = recognize(&failing.exe, &image, &strings(&["ja"]), &never).unwrap_err();
        let Error::Unavailable(text) = err else {
            panic!("{err:?}");
        };
        assert!(
            text.starts_with(
                "Language data for “jpn” is not installed in tesseract (installed: eng). "
            ),
            "{text}"
        );
        assert!(!has_cjk(&text), "{text}");
    });
}
