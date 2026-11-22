use super::*;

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
