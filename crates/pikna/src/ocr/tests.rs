use std::fs;

use super::testing::{block_text, FakeTesseract, SAMPLE_TSV};
use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

fn line(text: &str, r: Rect) -> Line {
    Line::plain(text, r)
}

fn output(tiles: Vec<Vec<Line>>) -> Output {
    Output {
        language: "测试".to_string(),
        tiles,
    }
}

fn flat(width: usize, height: usize, argb: u32) -> Bitmap {
    Bitmap::from_argb(
        width,
        height,
        vec![argb; width * height],
        argb >> 24 == 0xFF,
    )
}

// ---- 基本类型 ----

#[test]
fn engines_are_written_by_key_or_by_their_chinese_name() {
    for engine in Engine::ALL {
        assert_eq!(Engine::from_key(engine.key()), Some(engine));
        assert_eq!(Engine::from_key(engine.label()), Some(engine));
    }
    assert_eq!(Engine::from_key("  TESSERACT "), Some(Engine::Tesseract));
    assert_eq!(Engine::from_key("系统自带"), Some(Engine::System));
    assert_eq!(Engine::from_key("windows"), None);
    assert_eq!(Engine::from_key(""), None);
    assert_eq!(Engine::default(), Engine::Auto);
}

#[test]
fn errors_say_what_happened() {
    assert_eq!(Error::Failed("坏了".to_string()).to_string(), "坏了");
    assert_eq!(Error::Unavailable("没装".to_string()).to_string(), "没装");
    assert_eq!(Error::Cancelled.to_string(), "已取消");
}

#[test]
fn the_reasons_are_given_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        assert_eq!(Error::Cancelled.to_string(), "Cancelled");
        let never = AtomicBool::new(false);

        // 空图
        let empty = Bitmap::from_argb(0, 0, Vec::new(), true);
        assert_eq!(
            recognize(&empty, &Prefs::default(), &never).unwrap_err(),
            Error::Failed("The image is empty".to_string())
        );

        // 自带的与 tesseract 都没成：两边的原因都说
        let got = choose(
            Engine::Auto,
            true,
            || Err(Error::Unavailable("Not installed".to_string())),
            || true,
            || Err(Error::Failed("It crashed".to_string())),
        );
        assert_eq!(
            got.unwrap_err(),
            Error::Unavailable(
                "Not installed\nSwitching to tesseract did not work either: It crashed".to_string()
            )
        );
        let got = choose(
            Engine::Auto,
            true,
            || Err(Error::Failed("Script disabled".to_string())),
            || true,
            || Err(Error::Failed("It crashed".to_string())),
        );
        assert_eq!(
            got.unwrap_err(),
            Error::Failed(
                "Script disabled\nSwitching to tesseract did not work either: It crashed"
                    .to_string()
            )
        );

        // 临时文件夹建不成：说在哪儿（原因是系统给的，随系统的语言）
        let parent = base("english");
        let Err(Error::Failed(text)) = make_dir(&parent.join("absent")) else {
            panic!("上一级不存在，建不成才对");
        };
        assert!(
            text.starts_with("Cannot create temporary folder "),
            "{text}"
        );
        assert!(text.contains(DIR_PREFIX), "{text}");
        let _ = fs::remove_dir_all(&parent);
    });
}

/// 自带引擎的名字随界面语言变。
#[test]
fn the_system_engine_has_a_name_in_every_language() {
    let (zh, en) = if cfg!(windows) {
        ("Windows 自带的识别", "Windows built-in recognition")
    } else if cfg!(target_os = "macos") {
        ("macOS 自带的识别", "macOS built-in recognition")
    } else {
        ("系统自带的识别", "System built-in recognition")
    };
    assert_eq!(SYSTEM.tr(), zh);
    with_lang(Lang::En, || {
        assert_eq!(SYSTEM.tr(), en);
        assert!(!has_cjk(SYSTEM.tr()));
    });
}

/// 没有自带引擎的系统（Linux 等）：说清没有，并指给 tesseract。
#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn a_system_without_its_own_engine_says_so_in_each_language() {
    assert_eq!(
        no_system(),
        Error::Unavailable("这个系统没有自带的文字识别，请安装 tesseract".to_string())
    );
    with_lang(Lang::En, || {
        assert_eq!(
            no_system(),
            Error::Unavailable(
                "This system has no built-in text recognition; please install tesseract"
                    .to_string()
            )
        );
    });
}

#[test]
fn the_centre_of_a_box_is_its_middle_and_never_overflows() {
    assert_eq!(rect(10, 20, 30, 40).centre(), (25, 40));
    assert_eq!(
        rect(i32::MAX, i32::MAX, 10, 10).centre(),
        (i32::MAX, i32::MAX)
    );
}

// ---- 拼回整张图 ----

#[test]
fn lines_from_the_tiles_go_back_into_the_whole_picture_once_each() {
    // 一张又窄又长的图：分成上下重叠的几块
    let plan = tiles::plan(200, 13_000);
    assert!(plan.len() >= 3, "{plan:?}");
    // 一行字落在头两块的重叠区里：两块都读到了，整图里只能有一份
    let overlap_y = (plan[1].y + plan[0].y + plan[0].h) / 2 - 10;
    let in_tile = |tile: &Tile| {
        line(
            "跨块的一行",
            rect(5, overlap_y as i32 - tile.y as i32, 100, 20),
        )
    };
    let mut found: Vec<Vec<Line>> = plan.iter().map(|_| Vec::new()).collect();
    found[0].push(in_tile(&plan[0]));
    found[1].push(in_tile(&plan[1]));
    // 每块里各有一行只属于自己的
    found[0].push(line("第一块", rect(5, 100, 50, 20)));
    found[1].push(line("第二块", rect(5, 3000, 50, 20)));
    let lines = assemble(&plan, found);
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts.iter().filter(|t| **t == "跨块的一行").count(),
        1,
        "{texts:?}"
    );
    assert!(texts.contains(&"第一块") && texts.contains(&"第二块"));
    // 第二块里的坐标要加上这一块在整图里的位置
    let second = lines.iter().find(|l| l.text == "第二块").unwrap();
    assert_eq!(second.rect, rect(5, plan[1].y as i32 + 3000, 50, 20));
}

#[test]
fn spaces_between_chinese_characters_are_tidied_and_blank_lines_dropped() {
    let plan = tiles::plan(100, 100);
    let found = vec![vec![
        line("你 好 世 界", rect(0, 0, 80, 20)),
        line("   ", rect(0, 30, 80, 20)),
        line("Hello  world", rect(0, 60, 80, 20)),
    ]];
    let texts: Vec<String> = assemble(&plan, found).into_iter().map(|l| l.text).collect();
    assert_eq!(texts, ["你好世界", "Hello world"]);
}

fn word(text: &str, x: i32) -> Word {
    Word {
        text: text.to_string(),
        rect: rect(x, 0, 10, 10),
    }
}

#[test]
fn tidying_keeps_the_words_in_step_with_the_text() {
    // 引擎一个字一个词，输出时字与字之间带空格：整理后文字去掉空格，词原样留着
    let spaced = Line {
        text: "你 好 world".to_string(),
        rect: rect(0, 0, 100, 10),
        words: vec![word("你", 0), word("好", 10), word("world", 30)],
    };
    let tidy = spaced.tidied().expect("有字");
    assert_eq!(tidy.text, "你好 world");
    assert_eq!(tidy.words.len(), 3);
    // 词里的空白不留，空词不要
    let loose = Line {
        text: "ab cd".to_string(),
        rect: rect(0, 0, 50, 10),
        words: vec![word(" ab ", 0), word("  ", 20), word("cd", 30)],
    };
    let tidy = loose.tidied().unwrap();
    let texts: Vec<&str> = tidy.words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(texts, ["ab", "cd"]);
    assert_eq!(tidy.text, "ab cd");
}

#[test]
fn words_that_do_not_spell_the_line_are_dropped_and_the_engines_text_wins() {
    let odd = Line {
        text: "Hello world".to_string(),
        rect: rect(0, 0, 100, 10),
        words: vec![word("Hello", 0), word("there", 50)],
    };
    let tidy = odd.tidied().unwrap();
    assert_eq!(tidy.text, "Hello world");
    assert!(tidy.words.is_empty());
}

#[test]
fn a_line_with_nothing_left_after_tidying_is_dropped() {
    assert_eq!(Line::plain("   ", rect(0, 0, 10, 10)).tidied(), None);
    let blank_words = Line {
        text: " ".to_string(),
        rect: rect(0, 0, 10, 10),
        words: vec![word(" ", 0)],
    };
    assert_eq!(blank_words.tidied(), None);
}

#[test]
fn assembling_moves_the_words_into_whole_picture_coordinates_too() {
    let plan = tiles::plan(100, 100);
    let found = vec![vec![Line {
        text: "你 好".to_string(),
        rect: rect(10, 20, 80, 20),
        words: vec![word("你", 10), word("好", 50)],
    }]];
    let lines = assemble(&plan, found);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "你好");
    assert_eq!(lines[0].words.len(), 2);
    assert_eq!(lines[0].words[1].rect, rect(50, 0, 10, 10));
}

// ---- 引擎的挑选与退路 ----

fn tried(counter: &std::cell::Cell<u32>) {
    counter.set(counter.get() + 1);
}

#[test]
fn a_chosen_engine_is_the_only_one_tried() {
    let (sys, tess) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let got = choose(
        Engine::System,
        true,
        || {
            tried(&sys);
            Err(Error::Unavailable("没装语言".to_string()))
        },
        || true,
        || {
            tried(&tess);
            Ok(output(vec![]))
        },
    );
    assert_eq!(got.unwrap_err(), Error::Unavailable("没装语言".to_string()));
    assert_eq!(
        (sys.get(), tess.get()),
        (1, 0),
        "指明了系统自带，就不换 tesseract"
    );

    let got = choose(
        Engine::Tesseract,
        true,
        || panic!("不该试系统自带的"),
        || true,
        || Ok(output(vec![])),
    );
    assert_eq!(got.unwrap().1, TESSERACT);
}

#[test]
fn auto_uses_the_system_engine_and_stays_with_it_when_it_works() {
    let got = choose(
        Engine::Auto,
        true,
        || Ok(output(vec![])),
        || panic!("用不着问 tesseract 在不在"),
        || panic!("用不着 tesseract"),
    );
    assert_eq!(got.unwrap().1, SYSTEM.tr());
}

#[test]
fn auto_falls_back_to_tesseract_when_the_system_engine_cannot_and_it_is_there() {
    for why in [
        Error::Unavailable("没装语言".to_string()),
        Error::Failed("脚本被禁用".to_string()),
    ] {
        let got = choose(
            Engine::Auto,
            true,
            || Err(why),
            || true,
            || Ok(output(vec![])),
        );
        assert_eq!(got.unwrap().1, TESSERACT);
    }
}

#[test]
fn auto_reports_the_system_engines_problem_when_there_is_no_tesseract_to_fall_back_on() {
    let got = choose(
        Engine::Auto,
        true,
        || Err(Error::Unavailable("没装语言".to_string())),
        || false,
        || panic!("没有 tesseract 就不该去跑它"),
    );
    assert_eq!(got.unwrap_err(), Error::Unavailable("没装语言".to_string()));
}

#[test]
fn when_both_fail_both_reasons_are_given_and_the_kind_follows_the_first() {
    let got = choose(
        Engine::Auto,
        true,
        || Err(Error::Unavailable("没装语言".to_string())),
        || true,
        || Err(Error::Failed("tesseract 崩了".to_string())),
    );
    let Error::Unavailable(text) = got.unwrap_err() else {
        panic!("系统自带的是“不可用”，整体也该是");
    };
    assert!(
        text.contains("没装语言") && text.contains("tesseract 崩了"),
        "{text}"
    );

    let got = choose(
        Engine::Auto,
        true,
        || Err(Error::Failed("脚本被禁用".to_string())),
        || true,
        || Err(Error::Unavailable("没装".to_string())),
    );
    assert!(matches!(got.unwrap_err(), Error::Failed(_)));
}

#[test]
fn being_told_to_stop_is_never_turned_into_a_fallback() {
    let got = choose(
        Engine::Auto,
        true,
        || Err(Error::Cancelled),
        || panic!("叫停了就别再问"),
        || panic!("叫停了就别再试"),
    );
    assert_eq!(got.unwrap_err(), Error::Cancelled);
    let got = choose(
        Engine::Auto,
        true,
        || Err(Error::Unavailable("x".to_string())),
        || true,
        || Err(Error::Cancelled),
    );
    assert_eq!(got.unwrap_err(), Error::Cancelled);
}

#[test]
fn without_a_system_engine_auto_means_tesseract() {
    let got = choose(
        Engine::Auto,
        false,
        || panic!("这个系统没有自带的"),
        || panic!("不用先问"),
        || Ok(output(vec![])),
    );
    assert_eq!(got.unwrap().1, TESSERACT);
}

// ---- 临时文件 ----

/// 一个只给这个测试用的、干净的“临时目录”。
fn base(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-ocr-mod-test-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// PNG 文件头里写的宽与高。
fn png_size(path: &Path) -> (u32, u32) {
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let at = |i: usize| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
    (at(16), at(20))
}

#[test]
fn staging_writes_one_png_per_tile_and_leaves_nothing_behind() {
    let picture = flat(60, 40, 0xFF11_2233);
    let never = AtomicBool::new(false);
    let staged = Staged::new(&picture, &never).unwrap();
    let dir = staged.dir.clone();
    assert_eq!(staged.files.len(), 1);
    assert_eq!(staged.sizes, [(60, 40)]);
    assert_eq!(png_size(&staged.files[0]), (60, 40));
    assert!(dir.is_dir());
    drop(staged);
    assert!(!dir.exists(), "识别完临时文件要删干净");
}

#[test]
fn a_very_wide_picture_is_staged_in_pieces_that_cover_it() {
    let picture = flat(tiles::MAX_SIDE + 100, 8, 0xFFFF_FFFF);
    let never = AtomicBool::new(false);
    let staged = Staged::new(&picture, &never).unwrap();
    assert_eq!(staged.files.len(), 2);
    for (file, &(w, h)) in staged.files.iter().zip(&staged.sizes) {
        assert_eq!(png_size(file), (w as u32, h as u32));
        assert!(w <= tiles::MAX_SIDE);
    }
    // 两块盖住整张图、中间重叠
    let (first, second) = (&staged.tiles[0], &staged.tiles[1]);
    assert_eq!(first.x, 0);
    assert_eq!(second.x + second.w, picture.w);
    assert!(second.x < first.x + first.w);
}

#[test]
fn transparent_parts_are_laid_on_white_so_the_engine_sees_dark_text_on_light() {
    // 半透明的黑：垫在白底上是灰
    let picture = flat(4, 4, 0x8000_0000);
    assert!(!picture.opaque);
    let never = AtomicBool::new(false);
    let staged = Staged::new(&picture, &never).unwrap();
    let decoded = crate::codec::load(&staged.files[0]).unwrap();
    let px = decoded.frames[0].bmp.px[0];
    assert_eq!(px >> 24, 0xFF, "要完全不透明");
    let grey = (px & 0xFF) as u8;
    assert!((120..=136).contains(&grey), "{px:#x}");
}

#[test]
fn a_cancelled_staging_stops_with_nothing_left() {
    let picture = flat(30, 30, 0xFFFF_FFFF);
    let stop = AtomicBool::new(true);
    assert_eq!(Staged::new(&picture, &stop).err(), Some(Error::Cancelled));
}

#[test]
fn an_empty_picture_is_refused() {
    let never = AtomicBool::new(false);
    let empty = Bitmap::from_argb(0, 0, Vec::new(), true);
    let err = recognize(&empty, &Prefs::default(), &never).unwrap_err();
    assert!(matches!(err, Error::Failed(_)));
}

#[test]
fn every_staging_folder_is_new() {
    let base = base("unique");
    let a = make_dir(&base).unwrap();
    let b = make_dir(&base).unwrap();
    assert_ne!(a, b);
    assert!(a.is_dir() && b.is_dir());
    assert!(a
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(DIR_PREFIX));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn only_old_staging_folders_of_ours_are_swept() {
    let base = base("sweep");
    let ours = base.join(format!("{DIR_PREFIX}1-0"));
    let theirs = base.join("somebody-elses");
    let file = base.join(format!("{DIR_PREFIX}note.txt"));
    fs::create_dir_all(&ours).unwrap();
    fs::create_dir_all(&theirs).unwrap();
    fs::write(&file, "x").unwrap();
    // 刚建的不动
    sweep(&base, SystemTime::now());
    assert!(ours.exists());
    // 过了一天多：我们的文件夹清掉，别人的与普通文件不碰
    sweep(
        &base,
        SystemTime::now() + STALE_AFTER + Duration::from_secs(3600),
    );
    assert!(!ours.exists());
    assert!(theirs.exists() && file.exists());
    // 目录不存在也不出事
    sweep(&base.join("nothing-here"), SystemTime::now());
    let _ = fs::remove_dir_all(&base);
}

// ---- 整条路（假的 tesseract） ----

#[test]
fn a_whole_recognition_goes_through_tesseract_and_cleans_up() {
    let fake = FakeTesseract::new("whole", &["eng", "osd"], SAMPLE_TSV);
    let prefs = Prefs {
        engine: Engine::Tesseract,
        languages: vec!["en".to_string()],
        tesseract: Some(fake.exe.clone()),
    };
    let never = AtomicBool::new(false);
    let done = recognize(&flat(640, 480, 0xFFFF_FFFF), &prefs, &never).unwrap();
    assert_eq!(done.engine, TESSERACT);
    assert_eq!(done.language, "eng");
    let texts: Vec<&str> = done.lines.iter().map(|l| l.text.as_str()).collect();
    // 中文的字间空格已经去掉
    assert_eq!(texts, ["Hello world", "Second", "你好"]);
    assert_eq!(done.lines[0].rect, rect(10, 20, 120, 16));
    // 每个词的外框也跟着回来了，文字与词一字不差地对上（逐字划选靠它）
    let words: Vec<&str> = done.lines[0]
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(words, ["Hello", "world"]);
    assert_eq!(done.lines[2].words.len(), 2);
    assert_eq!(done.lines[2].words[1].rect, rect(45, 200, 30, 20));
    // 假的 tesseract 收到的是一个确实存在过的 PNG 路径，识别完已经删了
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    let image = calls[0].split(" stdout ").next().unwrap();
    assert!(image.ends_with("tile-0.png"), "{image}");
    assert!(!Path::new(image).exists());
}

#[test]
fn listing_languages_names_the_engine_and_hides_what_is_not_a_language() {
    let fake = FakeTesseract::new("list", &["eng", "chi_sim", "osd", "script/Han"], "");
    let prefs = Prefs {
        engine: Engine::Tesseract,
        languages: Vec::new(),
        tesseract: Some(fake.exe.clone()),
    };
    let never = AtomicBool::new(false);
    let lists = list_languages(&prefs, &never);
    assert_eq!(lists.len(), 1);
    assert_eq!(lists[0].0, TESSERACT);
    let found = lists[0].1.as_ref().unwrap();
    assert_eq!(
        found,
        &[
            ("en".to_string(), "eng".to_string()),
            ("zh-Hans".to_string(), "chi_sim".to_string())
        ]
    );
}

#[test]
fn a_tesseract_that_cannot_be_found_is_said_so_when_it_was_asked_for() {
    let prefs = Prefs {
        engine: Engine::Tesseract,
        languages: Vec::new(),
        tesseract: Some(std::env::temp_dir().join("pikna-no-such-tesseract")),
    };
    let never = AtomicBool::new(false);
    let lists = list_languages(&prefs, &never);
    assert_eq!(lists.len(), 1);
    assert!(matches!(lists[0].1, Err(Error::Unavailable(_))));
    let err = recognize(&flat(20, 20, 0xFFFF_FFFF), &prefs, &never).unwrap_err();
    assert!(matches!(err, Error::Unavailable(_)), "{err:?}");
}

// ---- 真的引擎与样张 ----

/// 烟雾测试用的样张：`block_text("HELLO", 8)` 画出来的图。要重画就带上环境变量 `PIKNA_UPDATE_FIXTURES=1` 跑这个测试。
fn sample_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr-hello.png")
}

#[test]
fn the_committed_sample_is_what_the_code_draws() {
    let drawn = block_text("HELLO", 8);
    if std::env::var_os("PIKNA_UPDATE_FIXTURES").is_some() {
        let frame = Frame {
            bmp: &drawn,
            delay: Duration::ZERO,
        };
        let png = encode::encode(&[frame], Format::Png, &Options::default()).unwrap();
        fs::write(sample_path(), png).unwrap();
    }
    let loaded =
        crate::codec::load(&sample_path()).expect("样张不见了：带上 PIKNA_UPDATE_FIXTURES=1 重画");
    let bmp = &loaded.frames[0].bmp;
    assert_eq!((bmp.w, bmp.h), (drawn.w, drawn.h));
    assert!(
        bmp.px == drawn.px,
        "样张与代码画出来的不一样：带上 PIKNA_UPDATE_FIXTURES=1 重画"
    );
}

/// 在有自带引擎的系统上，把一个词的大号块字交给它认：能认出来才算数。
/// Windows 上没装识别语言的机器认不了，那是“不可用”，不算失败；macOS 的 Vision 一定在，必须认出来。
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn the_system_engine_reads_big_block_letters() {
    let prefs = Prefs {
        engine: Engine::System,
        languages: vec!["en".to_string()],
        tesseract: None,
    };
    let never = AtomicBool::new(false);
    let picture = block_text("HELLO", 8);
    match recognize(&picture, &prefs, &never) {
        Ok(done) => {
            assert_eq!(done.engine, SYSTEM.tr());
            assert_eq!(done.lines.len(), 1, "{:?}", done.lines);
            let found = &done.lines[0];
            assert_eq!(found.text.to_uppercase(), "HELLO");
            // 外框大致框住那个词：词在左右各留 48 像素白边的 (5 * 6 - 1) * 8 = 232 像素宽、56 像素高的范围里
            let (right, bottom) = (found.rect.x + found.rect.w, found.rect.y + found.rect.h);
            assert!((30..=70).contains(&found.rect.x), "{found:?}");
            assert!((30..=70).contains(&found.rect.y), "{found:?}");
            assert!((200..=290).contains(&(right - found.rect.x)), "{found:?}");
            assert!(bottom <= picture.h as i32, "{found:?}");
        }
        Err(Error::Unavailable(why)) if cfg!(windows) => println!("这台机器认不了英文：{why}"),
        Err(other) => panic!("{other}"),
    }
}
