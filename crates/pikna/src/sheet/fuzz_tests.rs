//! 元数据解析器的模糊测试：EXIF（含各家的 MakerNote）、TIFF 文件里的目录、XMP、IPTC、
//! Photoshop 资源、ICC 配置文件……全是从陌生文件里原样取出来的字节，坏了只能说“没有”，
//! 不能 panic、不能卡住。“详细信息”面板（[`build`]）在界面线程上排版这些东西，
//! 出了岔子整个程序都跟着倒，所以检查一路走到 `build`，并要求排出来的清单规规矩矩。
//!
//! 样本的名字是“种类:名字”，种类决定数据交给谁（见 [`check`]）。
//! 环境变量 `PIKNA_FUZZ_CORPUS` 指着一个放真实照片的目录时，里面 JPEG 的 EXIF、XMP、Photoshop 段
//! 也会当样本（见 `fuzz.rs` 的说明）。解码器那边的模糊测试走的是容器：见 `codec/fuzz_tests.rs`。

use std::path::Path;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::exif::tests::phone_photo;
use super::{build, File, Group, Row, Sheet};
use crate::codec::exif::maker::tests::{
    ascii, canon, canon_footer, canon_mark, fujifilm, long, nikon, olympus, olympus_e1,
    olympus_old, prefixed, rationals, shorts, undefined, Entry, Order,
};
#[cfg(feature = "tiff")]
use crate::codec::exif::tiff_file::{self, tests::photo};
use crate::codec::exif::{self, tags};
use crate::codec::icc;
use crate::fuzz::{self, Plan, Sample};
use crate::lossless;
use crate::meta::testkit::{icc_profile, iptc_streams, photoshop_resources, xmp_packets};
use crate::meta::{iptc, xmp, Descriptive, Metadata};

const LE: Order = Order::LE;
const BE: Order = Order::BE;

// ───────────────────────────── 样本 ─────────────────────────────

/// Canon 的“机身设置”：第 0 项是字节数，其余按位置填。
fn canon_settings() -> Entry {
    let mut v = [0u16; 46];
    v[0] = 92;
    for (at, value) in [(3, 3), (7, 0), (23, 85), (24, 17), (25, 1)] {
        v[at] = value;
    }
    shorts(LE, 0x0001, &v)
}

fn canon_entries() -> Vec<Entry> {
    vec![
        canon_settings(),
        ascii(0x0007, "Firmware Version 1.0.7"),
        ascii(0x0009, "Taro"),
        long(LE, 0x000C, 330_113_864),
        ascii(0x0095, "EF24-105mm f/4L IS USM"),
    ]
}

fn nikon_entries(note: Order) -> Vec<Entry> {
    let mut control = b"0100".to_vec();
    control.extend(b"STANDARD");
    control.resize(24, 0);
    control.extend(b"STANDARD");
    control.resize(58, 0);
    vec![
        shorts(note, 0x0003, &[1]),
        ascii(0x0004, "FINE"),
        ascii(0x0007, "AF-S"),
        ascii(0x001D, "No= 00002539"),
        undefined(0x0023, &control),
        rationals(note, 0x0084, &[(18, 1), (70, 1), (7, 2), (9, 2)]),
        long(note, 0x00A7, 5062),
    ]
}

fn olympus_equipment() -> Vec<Entry> {
    vec![
        ascii(0x0101, "BHP200301"),
        long(LE, 0x0104, 0x1004),
        ascii(0x0203, "OLYMPUS M.75mm F1.8"),
    ]
}

/// 一批 EXIF：手机照片，加上各家相机的 MakerNote（认得的写法都有，包括重存过的 Canon 与 Olympus E-1）。
fn exifs() -> Vec<(&'static str, Vec<u8>)> {
    let canon_moved = {
        let entries = [canon_settings(), ascii(0x0007, "Firmware Version 1.0.8")];
        canon_footer(LE, LE, &entries, 4086, 4086, canon_mark(LE))
    };
    vec![
        ("phone", phone_photo()),
        ("canon", canon(LE, LE, &canon_entries())),
        ("canon-mixed", canon(BE, LE, &canon_entries())),
        ("canon-moved", canon_moved),
        ("nikon", nikon(LE, LE, &nikon_entries(LE))),
        ("nikon-be", nikon(BE, BE, &nikon_entries(BE))),
        (
            "fujifilm",
            fujifilm(
                LE,
                &[
                    ascii(0x1000, "FINE"),
                    shorts(LE, 0x1021, &[1]),
                    shorts(LE, 0x1401, &[0x600]),
                ],
            ),
        ),
        (
            "panasonic",
            prefixed(
                LE,
                "Panasonic",
                b"Panasonic\0\0\0",
                &[
                    shorts(LE, 0x0001, &[2]),
                    undefined(0x0002, &[0, 0, 2, 0]),
                    shorts(LE, 0x0007, &[7]),
                    ascii(0x0051, "LUMIX G VARIO 12-32/F3.5-5.6"),
                ],
            ),
        ),
        (
            "sony",
            prefixed(
                LE,
                "SONY",
                b"SONY DSC \0\0\0",
                &[long(LE, 0x0102, 6), ascii(0xB020, "Nightview")],
            ),
        ),
        (
            "olympus",
            olympus(
                LE,
                &[ascii(0x0209, "OLYMPUS DIGITAL CAMERA")],
                &olympus_equipment(),
            ),
        ),
        (
            "olympus-old",
            olympus_old(LE, &[ascii(0x101A, "1013117"), ascii(0x0209, "ID")]),
        ),
        ("olympus-e1", olympus_e1(LE, &olympus_equipment())),
    ]
}

/// 样本目录里真实的配置文件。
fn profiles() -> Vec<Sample> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/icc");
    fuzz::files_in(&dir, |name| name.ends_with(".icc"))
        .into_iter()
        .map(|file| Sample::new(&format!("icc:{}", file.name), file.data))
        .collect()
}

/// 自带的样本：各家相机的 EXIF 与 MakerNote、XMP、IPTC、Photoshop 资源、TIFF、ICC。
fn seeds() -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    let mut add = |kind: &str, name: &str, data: Vec<u8>| {
        out.push(Sample::new(&format!("{kind}:{name}"), data));
    };
    for (name, data) in exifs() {
        add("exif", name, data);
    }
    for (name, data) in xmp_packets() {
        add("xmp", name, data);
    }
    for (name, data) in iptc_streams() {
        add("psir", name, photoshop_resources(&data));
        add("iptc", name, data);
    }
    #[cfg(feature = "tiff")]
    {
        add("tiff", "little", photo(true, 6));
        add("tiff", "big", photo(false, 1));
    }
    add("icc", "headers-only", icc_profile(b"RGB ", 600, 0x5A));
    out.extend(profiles());
    out
}

/// 真实照片（`PIKNA_FUZZ_CORPUS`）里的 EXIF、XMP 与 Photoshop 资源。
fn real_photos() -> Vec<Sample> {
    const EXIF: &[u8] = b"Exif\0\0";
    const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    const PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";
    let mut out = Vec::new();
    let jpegs =
        fuzz::corpus(|name| matches!(fuzz::extension(name).as_deref(), Some("jpg" | "jpeg")));
    for file in jpegs {
        for segment in lossless::segments(&file.data, 0xE1) {
            let sample = if let Some(exif) = segment.strip_prefix(EXIF) {
                Sample::new(&format!("exif:{}", file.name), exif.to_vec())
            } else if let Some(packet) = segment.strip_prefix(XMP) {
                Sample::new(&format!("xmp:{}", file.name), packet.to_vec())
            } else {
                continue;
            };
            out.push(sample);
        }
        for segment in lossless::segments(&file.data, 0xED) {
            if let Some(resources) = segment.strip_prefix(PHOTOSHOP) {
                out.push(Sample::new(
                    &format!("psir:{}", file.name),
                    resources.to_vec(),
                ));
            }
        }
    }
    out
}

/// 故意刁难的输入：随机改字节变不出来的那种——嵌套深得吓人的 XMP、几万条属性与条目、超长的文字、
/// 一长串没合上的标记，几万条 IPTC 数据集，声称有四十亿字节的块，指回自己的 IFD。
/// 个头都在各自的上限之内（XMP 1 MiB、IPTC 256 KiB）：慢与大都该有限，栈也不能被撑爆。
fn hostile() -> Vec<Sample> {
    const HEAD: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:xmp="http://ns.adobe.com/xap/1.0/">"#;
    const TAIL: &str = "</rdf:Description></rdf:RDF></x:xmpmeta>";
    let xmp = |name: &str, body: String| {
        Sample::new(
            &format!("xmp:{name}"),
            format!("{HEAD}{body}{TAIL}").into_bytes(),
        )
    };
    let deep_open = "<a>".repeat(250_000);
    let deep_closed = format!(
        "{}<dc:title>x</dc:title>{}",
        "<a>".repeat(100_000),
        "</a>".repeat(100_000)
    );
    let attributes: String = (0..40_000).map(|i| format!(" a{i}=\"x\"")).collect();
    let items: String = (0..40_000)
        .map(|i| format!("<rdf:li>k{i}</rdf:li>"))
        .collect();
    let mut out = vec![
        xmp("deep-open", deep_open),
        xmp("deep-closed", deep_closed),
        xmp(
            "attributes",
            format!("<rdf:Description{attributes}>x</rdf:Description>"),
        ),
        xmp(
            "items",
            format!("<dc:subject><rdf:Bag>{items}</rdf:Bag></dc:subject>"),
        ),
        xmp(
            "long-text",
            format!("<dc:title>{}</dc:title>", "字".repeat(300_000)),
        ),
        xmp(
            "entities",
            format!("<dc:title>{}</dc:title>", "&amp;&#x10FFFF;".repeat(70_000)),
        ),
        xmp(
            "cdata",
            format!("<dc:title><![CDATA[{}]]></dc:title>", "x".repeat(900_000)),
        ),
        xmp("comments", "<!--".repeat(200_000)),
        xmp("tags-never-end", "<a ".repeat(300_000)),
        xmp("less-than", "<".repeat(900_000)),
        xmp("quotes", format!("<a b=\"{}", "\"'".repeat(400_000))),
    ];
    let dataset = |number: u8, value: &[u8]| {
        let mut v = vec![0x1C, 2, number];
        v.extend((value.len() as u16).to_be_bytes());
        v.extend(value);
        v
    };
    let mut flood = Vec::new();
    for i in 0..30_000 {
        flood.extend(dataset(25, format!("k{}", i % 100).as_bytes()));
    }
    // 长度用扩展写法，声称有 4 GiB
    let mut giant = vec![0x1C, 2, 120, 0x80, 0x04, 0xFF, 0xFF, 0xFF, 0xFF];
    giant.extend(b"hello");
    out.push(Sample::new("iptc:flood", flood));
    out.push(Sample::new("iptc:giant-length", giant));
    out.push(Sample::new(
        "iptc:long-value",
        dataset(120, &vec![b'x'; 65_535]),
    ));
    // Photoshop 资源：两万个空块，最后才是装着 IPTC 的；一个声称有 4 GiB 的块
    let mut many = b"8BIM\x03\xED\0\0\0\0\0\0".repeat(20_000);
    many.extend(photoshop_resources(&dataset(5, b"title")));
    let mut huge = b"8BIM\x04\x04\0\0".to_vec();
    huge.extend([0xFF; 4]);
    huge.extend(b"abc");
    out.push(Sample::new("psir:many-blocks", many));
    out.push(Sample::new("psir:giant-block", huge));
    // EXIF：六万多个条目，个个声称有 4 GiB 的值；IFD 的“下一个”指回自己，子 IFD 指回上一层
    let mut flood = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
    flood.extend(0xFFFFu16.to_le_bytes());
    for i in 0..0xFFFFu32 {
        let tag = match i {
            0 => 0x8769,
            1 => 0x8825,
            2 => 0xA005,
            _ => 0x0100 + (i % 0x200) as u16,
        };
        flood.extend(tag.to_le_bytes());
        flood.extend(2u16.to_le_bytes());
        flood.extend(u32::MAX.to_le_bytes());
        flood.extend(8u32.to_le_bytes());
    }
    flood.extend(8u32.to_le_bytes());
    out.push(Sample::new("exif:entry-flood", flood));
    out
}

// ───────────────────────────── 检查 ─────────────────────────────

/// 一行最长多少个字符。夹带的文字最长 4096 个字符（见 `meta::MAX_NOTE_CHARS`），再多就不对了。
const MAX_ROW_CHARS: usize = 8192;
/// 清单最多多少行。
const MAX_ROWS: usize = 400;

/// 有控制字符（`newlines` 为真时换行不算）。
fn has_controls(text: &str, newlines: bool) -> bool {
    text.chars()
        .any(|c| c.is_control() && !(newlines && c == '\n'))
}

/// 排出来的清单要规规矩矩：行数有限，每行不长，名称与内容都不空，没有控制字符（内容里的换行除外）。
fn tidy(sheet: &Sheet) -> Result<(), String> {
    let rows: usize = sheet.groups.iter().map(|g| g.rows.len()).sum();
    if rows > MAX_ROWS {
        return Err(format!("清单有 {rows} 行，太多了"));
    }
    for group in &sheet.groups {
        for row in &group.rows {
            if row.label.trim().is_empty() || row.value.trim().is_empty() {
                return Err(format!("{}：有一行名称或内容是空的", group.title));
            }
            if row.value.chars().count() > MAX_ROW_CHARS {
                return Err(format!(
                    "{}：“{}”一行有 {} 个字符",
                    group.title,
                    row.label,
                    row.value.chars().count()
                ));
            }
            if has_controls(&row.label, false) || has_controls(&row.value, true) {
                return Err(format!("{}：“{}”里有控制字符", group.title, row.label));
            }
        }
    }
    Ok(())
}

/// 把元数据排成面板的清单，并检查清单。解码器的模糊测试也用它：从各种容器里取出的元数据都过这一关。
pub(crate) fn panel(meta: &Metadata) -> Result<(), String> {
    let file = File {
        name: "x.jpg",
        summary: "JPEG 1×1",
        bytes: Some(1),
    };
    tidy(&build(&file, meta))
}

fn with_exif(data: &[u8]) -> Metadata {
    Metadata {
        exif: Some(data.to_vec()),
        ..Metadata::default()
    }
}

fn gradient() -> Bitmap {
    let px = (0..64u32)
        .map(|i| 0xFF00_0000 | (i * 4) << 16 | (255 - i * 4) << 8 | i)
        .collect();
    Bitmap::from_argb(8, 8, px, true)
}

/// 一份配置文件：认得出就拿来换算一块小位图，换算不能改尺寸与透明度。
fn convert(profile: &[u8]) -> Result<(), String> {
    let _ = icc::description(profile);
    if let Some(conv) = icc::to_srgb(profile) {
        let mut bmp = gradient();
        conv.apply(&mut bmp);
        if (bmp.w, bmp.h, bmp.px.len()) != (8, 8, 64) {
            return Err(format!("换算之后尺寸变成了 {}×{}", bmp.w, bmp.h));
        }
        if bmp.px.iter().any(|p| p >> 24 != 0xFF) {
            return Err("换算改了不透明的像素的透明度".into());
        }
    }
    panel(&Metadata {
        icc: Some(profile.to_vec()),
        ..Metadata::default()
    })
}

/// EXIF 的各种用法：面板、MakerNote、带走（方向摆正）、改尺寸。
fn exercise_exif(data: &[u8]) -> Result<(), String> {
    let _ = tags::parse(data);
    let _ = tags::stamps(data);
    let _ = exif::orientation(data);
    if let Some(portable) = exif::portable(data) {
        if portable.len() > data.len() {
            return Err("带走的 EXIF 比原来的还长".into());
        }
        let turned = exif::orientation(&portable);
        if !matches!(turned, None | Some(1)) {
            return Err(format!("带走的 EXIF 里方向是 {turned:?}"));
        }
        let mut resized = portable;
        exif::set_pixel_dimensions(&mut resized, 7, 9);
    }
    panel(&with_exif(data))
}

#[cfg(feature = "tiff")]
fn exercise_tiff(data: &[u8]) -> Result<(), String> {
    let found = tiff_file::read(data);
    panel(&Metadata {
        exif: found.exif,
        xmp: found.xmp,
        iptc: found.iptc,
        ..Metadata::default()
    })
}

/// 数据按名字里“种类”交给对应的解析器；各家解析器的结果再一起排进面板。
fn check(sample: &Sample, data: &[u8]) -> Result<(), String> {
    let kind = sample.name.split_once(':').map_or("", |(kind, _)| kind);
    match kind {
        "exif" => exercise_exif(data),
        "xmp" => {
            let _: Descriptive = xmp::parse(data);
            panel(&Metadata {
                xmp: Some(data.to_vec()),
                ..Metadata::default()
            })
        }
        "iptc" => {
            let _: Descriptive = iptc::parse(data);
            panel(&Metadata {
                iptc: Some(data.to_vec()),
                ..Metadata::default()
            })
        }
        "psir" => match iptc::in_photoshop(data) {
            Some(stream) => panel(&Metadata {
                iptc: Some(stream.to_vec()),
                ..Metadata::default()
            }),
            None => Ok(()),
        },
        #[cfg(feature = "tiff")]
        "tiff" => exercise_tiff(data),
        "icc" => convert(data),
        other => Err(format!("不认识的样本种类 {other:?}")),
    }
}

// ───────────────────────────── 测试 ─────────────────────────────

#[test]
fn metadata_parsers_survive_mutation() {
    let mut samples = seeds();
    samples.extend(real_photos());
    fuzz::campaign(&samples, &check);
}

/// XMP 是 XML：词典里放着标签、实体、命名空间、字符数据段与注释的记号，还有几个坏的字符引用。
const XML_WORDS: &[&[u8]] = &[
    b"<",
    b">",
    b"</",
    b"/>",
    b"<?",
    b"?>",
    b"<!--",
    b"-->",
    b"<![CDATA[",
    b"]]>",
    b"<!DOCTYPE",
    b"<!ENTITY",
    b"&amp;",
    b"&lt;",
    b"&#x",
    b"&#",
    b"&#0;",
    b"&#x110000;",
    b"&#xD800;",
    b"&bogus;",
    b"&",
    b";",
    b"xmlns:",
    b"xmlns=\"",
    b"rdf:",
    b"rdf:li",
    b"rdf:Alt",
    b"rdf:Bag",
    b"rdf:Seq",
    b"rdf:about=\"",
    b"rdf:resource=\"",
    b"xml:lang=\"x-default\"",
    b"dc:title",
    b"dc:description",
    b"dc:creator",
    b"dc:subject",
    b"photoshop:",
    b"xmp:",
    b"tiff:",
    b"exif:",
    b"\"",
    b"'",
    b"=",
    b" ",
    b"\n",
    b"\0",
    "é".as_bytes(),
    "中".as_bytes(),
    "😀".as_bytes(),
    b"\xEF\xBB\xBF",
    b"\xC3",
    b"\xFF\xFE",
];

#[test]
fn xmp_survives_dictionary_mutation() {
    let samples: Vec<Sample> = seeds()
        .into_iter()
        .filter(|sample| sample.name.starts_with("xmp:"))
        .collect();
    assert!(samples.len() >= 3, "XMP 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, XML_WORDS, &check);
}
#[test]
fn hostile_metadata_survives_mutation() {
    // 刁难的样本动辄几百 KB，一份份检查很慢，变异默认只取 1/8；想挖深用 PIKNA_FUZZ_THIN=1
    fuzz::campaign_thinned(&hostile(), 8, &check);
}

#[test]
fn hostile_inputs_finish_quickly_and_stay_small() {
    // 变异的那一场用的是宽松的上限；这些刁难的输入原样就得又快又省
    let plan = Plan {
        slow: Duration::from_secs(5),
        peak: 256 << 20,
        ..Plan::from_env()
    };
    let samples = hostile();
    assert!(samples.len() >= 15, "样本少得不对劲：{}", samples.len());
    for sample in samples {
        let (outcome, peak) = fuzz::probe(&sample, &sample.data, &plan, &check);
        assert!(outcome.is_ok(), "{}：{outcome:?}", sample.name);
        assert!(peak < 256 << 20, "{}：峰值 {} MiB", sample.name, peak >> 20);
    }
}

#[test]
fn the_seeds_say_something_before_they_are_broken() {
    for sample in seeds() {
        check(&sample, &sample.data).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        let name = &sample.name;
        let kind = name.split_once(':').map_or("", |(kind, _)| kind);
        let data = sample.data.as_slice();
        let titles = |meta: &Metadata| -> Vec<&'static str> {
            let file = File {
                name: "x",
                summary: "y",
                bytes: None,
            };
            build(&file, meta).groups.iter().map(|g| g.title).collect()
        };
        match kind {
            "exif" => {
                let t = tags::parse(data).unwrap_or_else(|| panic!("{name}：读不懂"));
                let brand = !matches!(name.as_str(), "exif:phone");
                assert_eq!(t.maker.is_some(), brand, "{name}：MakerNote");
                assert!(titles(&with_exif(data)).contains(&"相机"), "{name}");
            }
            // 漏写了命名空间声明的残缺片段，认不出字段名，就该什么也说不出来
            "xmp" => assert_eq!(
                xmp::parse(data) == Descriptive::default(),
                name == "xmp:fragment",
                "{name}"
            ),
            "iptc" => assert_ne!(iptc::parse(data), Descriptive::default(), "{name}"),
            "psir" => {
                let stream =
                    iptc::in_photoshop(data).unwrap_or_else(|| panic!("{name}：没有 IPTC"));
                assert_ne!(iptc::parse(stream), Descriptive::default(), "{name}");
            }
            #[cfg(feature = "tiff")]
            "tiff" => {
                let found = tiff_file::read(data);
                assert!(
                    found.exif.is_some() && found.xmp.is_some() && found.iptc.is_some(),
                    "{name}"
                );
            }
            "icc" => {
                if name != "icc:headers-only" {
                    assert!(icc::description(data).is_some(), "{name}：没有名字");
                }
            }
            other => panic!("{name}：不认识的种类 {other}"),
        }
    }
}

fn sheet_of(rows: &[(&str, &str)]) -> Sheet {
    Sheet {
        groups: vec![Group {
            title: "测试",
            plot: None,
            rows: rows
                .iter()
                .map(|&(label, value)| Row {
                    label: label.into(),
                    value: value.into(),
                })
                .collect(),
        }],
    }
}

#[test]
fn a_tidy_sheet_is_told_from_a_messy_one() {
    assert_eq!(
        tidy(&sheet_of(&[("名称", "内容"), ("说明", "两行\n文字")])),
        Ok(())
    );
    let rejected = |rows: &[(&str, &str)], why: &str| {
        let outcome = tidy(&sheet_of(rows));
        assert!(
            outcome.as_ref().is_err_and(|e| e.contains(why)),
            "{rows:?}：{outcome:?}"
        );
    };
    rejected(&[("名称", "a\0b")], "控制字符");
    rejected(&[("名称", "a\x07b")], "控制字符");
    rejected(&[("na\nme", "x")], "控制字符");
    rejected(&[("名称", "")], "空");
    rejected(&[("名称", "  ")], "空");
    rejected(&[("", "x")], "空");
    rejected(&[("名称", &"字".repeat(MAX_ROW_CHARS + 1))], "个字符");
    let many = Sheet {
        groups: vec![Group {
            title: "测试",
            plot: None,
            rows: (0..=MAX_ROWS)
                .map(|i| Row {
                    label: format!("n{i}"),
                    value: "x".into(),
                })
                .collect(),
        }],
    };
    assert!(tidy(&many).is_err_and(|why| why.contains("太多")));
}

#[test]
fn building_the_sheet_cleans_what_the_files_say() {
    // 文件里的字符串带着 NUL 与控制字符：排进面板之前就清掉了，过得了 `tidy`
    let messy = Metadata {
        notes: vec![("名称".into(), "a\0b\x07c".into())],
        ..Metadata::default()
    };
    assert_eq!(panel(&messy), Ok(()));
    // 夹带的文字最长 4096 个字符（见 `meta::note`），所以真实的清单不会有超长的行
    let cut = Metadata {
        notes: vec![crate::meta::note("名称", &"字".repeat(100_000)).unwrap()],
        ..Metadata::default()
    };
    assert_eq!(panel(&cut), Ok(()));
}

#[test]
#[ignore = "重现一份存下来的数据：用法见 fuzz.rs"]
fn replay() {
    fuzz::replay(&check);
}
