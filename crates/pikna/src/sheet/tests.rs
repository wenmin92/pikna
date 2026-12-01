use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn file(bytes: Option<u64>) -> File<'static> {
    File {
        name: "IMG_0001.JPG",
        summary: "JPEG 6000×4000",
        bytes,
    }
}

fn rows<'a>(sheet: &'a Sheet, title: &str) -> Vec<(&'a str, &'a str)> {
    sheet
        .groups
        .iter()
        .find(|g| g.title == title)
        .map(|g| {
            g.rows
                .iter()
                .map(|r| (r.label.as_str(), r.value.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

fn titles(sheet: &Sheet) -> Vec<&str> {
    sheet.groups.iter().map(|g| g.title).collect()
}

/// 只有一条 Make 的最小 EXIF（小端）。
fn tiny_exif(make: &str) -> Vec<u8> {
    let mut text = make.as_bytes().to_vec();
    text.push(0);
    let mut out = b"II".to_vec();
    out.extend(42u16.to_le_bytes());
    out.extend(8u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(0x010Fu16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    // 条目后面是下一张表的偏移（4 字节），之后才是放不进条目的值
    let value_at = 8 + 2 + 12 + 4;
    out.extend((value_at as u32).to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(text);
    out
}

#[test]
fn the_file_group_comes_first_and_says_what_it_knows() {
    let sheet = build(&file(Some(5_300_000)), &Metadata::default());
    assert_eq!(titles(&sheet)[0], "文件");
    assert_eq!(
        rows(&sheet, "文件"),
        [
            ("名称", "IMG_0001.JPG"),
            ("格式", "JPEG 6000×4000"),
            ("大小", human_size(5_300_000).as_str()),
        ]
    );
    // 大小不知道（比如刚编辑过还没存）就不写这一行
    let sheet = build(&file(None), &Metadata::default());
    assert_eq!(rows(&sheet, "文件").len(), 2);
}

#[test]
fn a_picture_without_any_details_says_so() {
    let sheet = build(&file(Some(1)), &Metadata::default());
    assert_eq!(titles(&sheet), ["文件", "拍摄信息"]);
    assert_eq!(rows(&sheet, "拍摄信息"), [("EXIF", "没有")]);
    // EXIF 有但没有一样值得列的，也是没有
    let meta = Metadata {
        exif: Some(b"not tiff".to_vec()),
        ..Metadata::default()
    };
    assert_eq!(titles(&build(&file(Some(1)), &meta)), ["文件", "拍摄信息"]);
}

#[test]
fn exif_groups_follow_the_file_group() {
    let meta = Metadata {
        exif: Some(tiny_exif("Canon")),
        ..Metadata::default()
    };
    let sheet = build(&file(Some(1)), &meta);
    assert_eq!(titles(&sheet), ["文件", "相机"]);
    assert_eq!(rows(&sheet, "相机"), [("机型", "Canon")]);
}

#[test]
fn embedded_text_gets_its_own_group_even_without_exif() {
    let meta = Metadata {
        notes: vec![
            ("Software".into(), "Stable Diffusion".into()),
            ("注释".into(), "第二行".into()),
        ],
        ..Metadata::default()
    };
    let sheet = build(&file(Some(1)), &meta);
    // 有文字说明就不再说“EXIF 没有”：该有的信息已经有了
    assert_eq!(titles(&sheet), ["文件", "文字"]);
    assert_eq!(
        rows(&sheet, "文字"),
        [("Software", "Stable Diffusion"), ("注释", "第二行")]
    );
}

#[test]
fn control_characters_never_reach_the_rows() {
    let meta = Metadata {
        notes: vec![
            // NUL 与响铃去掉，制表符变空格，回车随换行去掉，换行留着，首尾的空白不要
            ("Ti\0tle".into(), "a\0b\x07c\td\r\ne\nf  ".into()),
            // 去掉之后名称或内容什么也不剩的，整行不要
            ("\0\0".into(), "名称是空的".into()),
            ("空的".into(), "\0 \0".into()),
            // 名称只占一行
            ("a\nb".into(), "x".into()),
        ],
        ..Metadata::default()
    };
    let sheet = build(&file(Some(1)), &meta);
    assert_eq!(
        rows(&sheet, "文字"),
        [("Title", "abc d\ne\nf"), ("a b", "x")]
    );
}

#[test]
fn the_colour_profile_line_tells_what_happened_to_it() {
    let line = |meta: Metadata| {
        rows(&build(&file(Some(1)), &meta), "文件")
            .into_iter()
            .find(|r| r.0 == "色彩配置")
            .map(|r| r.1.to_string())
    };

    assert_eq!(line(Metadata::default()), None);
    // 载入时已经换算成 sRGB：写原来的名字
    assert_eq!(
        line(Metadata {
            converted_from: Some("Display P3".into()),
            ..Metadata::default()
        })
        .as_deref(),
        Some("Display P3（已转换为 sRGB）")
    );
    // 没有名字的也要说一声
    assert_eq!(
        line(Metadata {
            converted_from: Some(String::new()),
            ..Metadata::default()
        })
        .as_deref(),
        Some("已转换为 sRGB")
    );
    // 没换算的（sRGB 或认不出的）：写文件里带的那份的名字；读不出名字也算有
    let profile = crate::meta::testkit::icc_profile(b"RGB ", 200, 0);
    assert_eq!(
        line(Metadata {
            icc: Some(profile),
            ..Metadata::default()
        })
        .as_deref(),
        Some("有（没有名称）")
    );
}

fn stats_of_frames(colors: u32, pixels: u64, frames: u32) -> Stats {
    let mut bins = [[0u64; 256]; 3];
    bins[0][7] = 5;
    Stats {
        bins,
        colors,
        pixels,
        frames,
    }
}

fn stats(colors: u32, pixels: u64) -> Stats {
    stats_of_frames(colors, pixels, 1)
}

#[test]
fn an_animation_says_its_colours_are_counted_over_all_the_frames() {
    let count = |frames| {
        let sheet = build(&file(Some(1)), &Metadata::default())
            .with_colors(&Tally::Ready(Box::new(stats_of_frames(256, 4_000, frames))));
        rows(&sheet, "颜色")[0].1.to_string()
    };
    assert_eq!(count(1), "256", "静止的图什么也不用多说");
    assert_eq!(count(12), "256（12 帧合计）");
    // 每一帧都全透明的动画：只说没有颜色，不再啰嗦帧数
    let clear = build(&file(Some(1)), &Metadata::default())
        .with_colors(&Tally::Ready(Box::new(stats_of_frames(0, 0, 3))));
    assert_eq!(rows(&clear, "颜色"), [("颜色数", "没有（全透明）")]);
}

#[test]
fn a_document_says_its_colours_are_counted_over_pages_not_frames() {
    let sheet = build(&file(Some(1)), &Metadata::default()).with_colors_per(
        &Tally::Ready(Box::new(stats_of_frames(256, 4_000, 3))),
        true,
    );
    assert_eq!(rows(&sheet, "颜色")[0].1, "256（3 页合计）");
}

#[test]
fn the_colour_group_sits_right_after_the_file_group() {
    let plain = build(&file(Some(1)), &Metadata::default());
    assert_eq!(titles(&plain), ["文件", "拍摄信息"]);

    let counting = plain.clone().with_colors(&Tally::Pending);
    assert_eq!(titles(&counting), ["文件", "颜色", "拍摄信息"]);
    assert_eq!(rows(&counting, "颜色"), [("颜色数", "正在数…")]);
    assert_eq!(
        counting.groups[1].plot,
        Some(Plot::Waiting),
        "先把位置留出来"
    );

    let done = plain
        .clone()
        .with_colors(&Tally::Ready(Box::new(stats(1_234_567, 9_000_000))));
    assert_eq!(titles(&done), ["文件", "颜色", "拍摄信息"]);
    assert_eq!(rows(&done, "颜色"), [("颜色数", "1,234,567")]);
    let Some(Plot::Bins(bins)) = &done.groups[1].plot else {
        panic!("{:?}", done.groups[1].plot)
    };
    assert_eq!(bins[0][7], 5);

    // 没数成就当没有这一组：其余照旧
    assert_eq!(plain.clone().with_colors(&Tally::Failed), plain);
}

#[test]
fn a_picture_with_nothing_visible_has_no_colours_to_count() {
    let sheet = build(&file(Some(1)), &Metadata::default())
        .with_colors(&Tally::Ready(Box::new(stats(0, 0))));
    assert_eq!(rows(&sheet, "颜色"), [("颜色数", "没有（全透明）")]);
}

#[test]
fn the_colour_group_goes_in_even_when_the_sheet_is_otherwise_empty() {
    // 一个空的清单（理论上不会有）：不越界，直接成为第一组
    let sheet = Sheet::default().with_colors(&Tally::Pending);
    assert_eq!(titles(&sheet), ["颜色"]);
}

#[test]
fn big_numbers_get_a_comma_every_three_digits() {
    for (n, want) in [
        (0, "0"),
        (7, "7"),
        (999, "999"),
        (1_000, "1,000"),
        (12_345, "12,345"),
        (123_456, "123,456"),
        (1_234_567, "1,234,567"),
        (16_777_216, "16,777,216"),
        (u64::MAX, "18,446,744,073,709,551,615"),
    ] {
        assert_eq!(thousands(n), want);
    }
}

#[test]
fn the_file_and_colour_groups_read_in_english() {
    with_lang(Lang::En, || {
        let plain = build(&file(Some(5_300_000)), &Metadata::default());
        assert_eq!(titles(&plain), ["File", "Capture info"]);
        assert_eq!(
            rows(&plain, "File"),
            [
                ("Name", "IMG_0001.JPG"),
                ("Format", "JPEG 6000×4000"),
                ("Size", human_size(5_300_000).as_str()),
            ]
        );
        assert_eq!(rows(&plain, "Capture info"), [("EXIF", "None")]);

        let counting = plain.clone().with_colors(&Tally::Pending);
        assert_eq!(titles(&counting), ["File", "Colors", "Capture info"]);
        assert_eq!(rows(&counting, "Colors"), [("Colors", "Counting…")]);

        // 数量和名词是一整句，单页与多页、动画与文档各是各的
        let count = |frames, paged| {
            let tally = Tally::Ready(Box::new(stats_of_frames(256, 4_000, frames)));
            let sheet = plain.clone().with_colors_per(&tally, paged);
            rows(&sheet, "Colors")[0].1.to_string()
        };
        assert_eq!(count(1, false), "256");
        assert_eq!(count(12, false), "256 (12 frames in total)");
        assert_eq!(count(3, true), "256 (3 pages in total)");
        let clear = plain
            .clone()
            .with_colors(&Tally::Ready(Box::new(stats(0, 0))));
        assert_eq!(
            rows(&clear, "Colors"),
            [("Colors", "None (fully transparent)")]
        );
    });
}

#[test]
fn the_colour_profile_and_the_embedded_text_read_in_english() {
    with_lang(Lang::En, || {
        let sheet_of = |meta: Metadata| build(&file(Some(1)), &meta);
        let line = |meta: Metadata| {
            rows(&sheet_of(meta), "File")
                .into_iter()
                .find(|r| r.0 == "Color profile")
                .map(|r| r.1.to_string())
        };
        assert_eq!(
            line(Metadata {
                converted_from: Some("Display P3".into()),
                ..Metadata::default()
            })
            .as_deref(),
            Some("Display P3 (converted to sRGB)")
        );
        assert_eq!(
            line(Metadata {
                converted_from: Some(String::new()),
                ..Metadata::default()
            })
            .as_deref(),
            Some("Converted to sRGB")
        );
        let profile = crate::meta::testkit::icc_profile(b"RGB ", 200, 0);
        assert_eq!(
            line(Metadata {
                icc: Some(profile),
                ..Metadata::default()
            })
            .as_deref(),
            Some("Present (unnamed)")
        );

        let with_text = sheet_of(Metadata {
            notes: vec![("Software".into(), "Stable Diffusion".into())],
            ..Metadata::default()
        });
        assert_eq!(titles(&with_text), ["File", "Text"]);
        assert_eq!(rows(&with_text, "Text"), [("Software", "Stable Diffusion")]);
    });
}

#[test]
fn a_full_english_sheet_has_no_chinese_left_in_it() {
    let meta = Metadata {
        exif: Some(exif::tests::phone_photo()),
        notes: vec![("Software".into(), "Stable Diffusion".into())],
        converted_from: Some("Display P3".into()),
        ..Metadata::default()
    };
    with_lang(Lang::En, || {
        let sheet = build(&file(Some(1_000_000)), &meta)
            .with_colors(&Tally::Ready(Box::new(stats_of_frames(256, 4_000, 3))));
        assert!(sheet.groups.len() >= 5, "{:?}", titles(&sheet));
        for group in &sheet.groups {
            assert!(!has_cjk(group.title), "{:?}", group.title);
            for row in &group.rows {
                assert!(!has_cjk(&row.label), "{:?}", row.label);
                assert!(!has_cjk(&row.value), "{:?}", row.value);
            }
        }
    });
}
