use std::io::Write;
#[cfg(windows)]
use std::time::Duration;

use flate2::write::GzEncoder;
use flate2::Compression;

#[cfg(windows)]
use super::samples::assert_picture;
#[cfg(windows)]
use super::samples::Emf;
use super::samples::{
    image_object, plus_comment, plus_record, quad_emf, quad_wmf, reaching_out, record,
    window_extent, wmf, wmf_record, COMMENT, CREATE_BRUSH, RECTANGLE, SELECT_OBJECT, SET_ICM_MODE,
    SET_ICM_PROFILE,
};
use super::*;
#[cfg(windows)]
use crate::codec::fixture_tests::{still, OPAQUE};
#[cfg(windows)]
use crate::codec::isolated::Limits;
use crate::codec::{decode_hint, sniff, Kind};

// 夹具里的五个：System.Drawing 写的三种 EMF（GDI 记录、EMF+、两者都有），手拼的两种 WMF；
// 加上 gzip 压缩的两个。它们的画面都是 1600×800 的四象限图，左上红、右上蓝、左下绿、右下白。
const QUAD_EMF: &[u8] = include_bytes!("../../../tests/fixtures/quad.emf");
const QUAD_PLUS: &[u8] = include_bytes!("../../../tests/fixtures/quad-plus.emf");
const QUAD_DUAL: &[u8] = include_bytes!("../../../tests/fixtures/quad-dual.emf");
const QUAD_WMF: &[u8] = include_bytes!("../../../tests/fixtures/quad.wmf");
const QUAD_STD_WMF: &[u8] = include_bytes!("../../../tests/fixtures/quad-std.wmf");
const QUAD_EMZ: &[u8] = include_bytes!("../../../tests/fixtures/quad.emz");
const QUAD_WMZ: &[u8] = include_bytes!("../../../tests/fixtures/quad.wmz");

fn gzip_of(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|window| window == needle)
}

/// EMF 里各条记录的类型，按顺序（不含头记录，含结尾记录）。
fn kinds(emf: &[u8]) -> Vec<u32> {
    let mut kinds = Vec::new();
    let mut at = word(emf, 4) as usize;
    while at + 8 <= emf.len() {
        kinds.push(word(emf, at));
        at += word(emf, at + 4) as usize;
    }
    kinds
}

/// 第一条该类型的记录的第一个参数。
fn first_word_of(emf: &[u8], kind: u32) -> Option<u32> {
    let mut at = word(emf, 4) as usize;
    while at + 12 <= emf.len() {
        if word(emf, at) == kind {
            return Some(word(emf, at + 8));
        }
        at += word(emf, at + 4) as usize;
    }
    None
}

/// 所有注释记录里的 EMF+ 记录类型，按顺序。
fn plus_kinds(emf: &[u8]) -> Vec<u16> {
    let mut kinds = Vec::new();
    let mut at = word(emf, 4) as usize;
    while at + 8 <= emf.len() {
        let size = word(emf, at + 4) as usize;
        if word(emf, at) == COMMENT && emf[at + 12..at + 16] == *b"EMF+" {
            let mut plus = at + 16;
            while plus + 12 <= at + size {
                kinds.push(u16::from_le_bytes([emf[plus], emf[plus + 1]]));
                plus += word(emf, plus + 4) as usize;
            }
        }
        at += size;
    }
    kinds
}

const PLUS_OBJECT: u16 = 0x4008;
const PLUS_COMMENT: u16 = 0x4003;
/// EMF+ 对象标志里的“图像”类型与“续”位。
const IMAGE: u16 = 0x0500;
const CONTINUED: u16 = 0x8000;

fn why(result: Result<Decoded, Error>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "（不认得）".into(),
        Ok(_) => panic!("本该失败，却解出来了"),
    }
}

/// 总入口画出来的图。
#[cfg(windows)]
fn drawn(data: &[u8], ext: &str) -> Decoded {
    decode_hint(data, Some(ext)).unwrap_or_else(|e| panic!("{ext}：{e:?}"))
}

// ───────────────────────────── 识别 ─────────────────────────────

#[test]
fn metafiles_are_recognized_by_their_headers_not_by_their_names() {
    for data in [QUAD_EMF, QUAD_PLUS, QUAD_DUAL] {
        assert_eq!(format_of(data), Some(Format::Emf));
        assert_eq!(sniff(data, None), Some(Kind::Metafile));
        assert_eq!(sniff(data, Some("png")), Some(Kind::Metafile));
    }
    for data in [QUAD_WMF, QUAD_STD_WMF] {
        assert_eq!(format_of(data), Some(Format::Wmf));
        assert_eq!(sniff(data, None), Some(Kind::Metafile));
        assert_eq!(sniff(data, Some("bin")), Some(Kind::Metafile));
    }
    for data in [
        &b""[..],
        b"\x89PNG\r\n\x1a\n",
        b"%!PS-Adobe-3.0",
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
        // 文件头只有一半
        &QUAD_EMF[..40],
        &QUAD_STD_WMF[..10],
    ] {
        assert!(!is_metafile(data, Some("emf")), "{data:?}");
    }
}

#[test]
fn compressed_metafiles_are_trusted_only_when_the_name_says_so() {
    assert!(is_metafile(QUAD_EMZ, Some("emz")));
    assert!(is_metafile(QUAD_WMZ, Some("wmz")));
    assert!(!is_metafile(QUAD_EMZ, None));
    assert!(!is_metafile(QUAD_EMZ, Some("gz")));
    assert!(!is_metafile(QUAD_EMZ, Some("svgz")));
    assert_eq!(sniff(QUAD_EMZ, Some("emz")), Some(Kind::Metafile));
    assert_eq!(sniff(QUAD_WMZ, Some("wmz")), Some(Kind::Metafile));
}

#[test]
fn unpacking_gives_the_plain_bytes_and_the_format() {
    let (plain, format) = unpack(QUAD_EMZ).unwrap();
    assert_eq!((format, &*plain), (Format::Emf, QUAD_EMF));
    let (plain, format) = unpack(QUAD_WMZ).unwrap();
    assert_eq!((format, &*plain), (Format::Wmf, QUAD_WMF));
    // 没压缩的不拷贝
    let (plain, _) = unpack(QUAD_EMF).unwrap();
    assert!(matches!(plain, Cow::Borrowed(_)));
}

#[test]
fn gzip_around_something_else_is_refused() {
    let message = unpack(&gzip_of(b"just some text")).err().unwrap();
    assert!(message.contains("不是 EMF 或 WMF"), "{message}");
    let message = unpack(&QUAD_EMZ[..QUAD_EMZ.len() / 2]).err().unwrap();
    assert!(message.contains("gzip"), "{message}");
    assert!(unpack(b"").is_err());
}

// ───────────────────────────── EMF 的筛 ─────────────────────────────

#[test]
fn a_well_formed_file_passes_through_unchanged() {
    let data = quad_emf().build();
    let clean = emf::clean(&data).unwrap();
    assert_eq!(clean.bytes, data);
    assert_eq!((clean.refused, clean.cut_short), (0, false));
    assert_eq!(clean.frame, (40_000, 20_000));
}

#[test]
fn files_written_by_the_system_are_not_touched_in_substance() {
    for (data, records) in [(QUAD_EMF, 40), (QUAD_PLUS, 9), (QUAD_DUAL, 54)] {
        let clean = emf::clean(data).unwrap();
        assert_eq!((clean.refused, clean.cut_short), (0, false));
        assert_eq!(clean.frame, (42_390, 21_159));
        // 记录一条不少：头里的记录数和实际的对得上
        assert_eq!(kinds(&clean.bytes).len() + 1, records);
        assert_eq!(kinds(&clean.bytes), kinds(data));
        assert_eq!(word(&clean.bytes, 48) as usize, clean.bytes.len());
        assert_eq!(word(&clean.bytes, 52) as usize, records);
    }
}

#[test]
fn records_that_reach_outside_the_picture_are_dropped() {
    let (emf, hostile) = reaching_out();
    let data = emf.build();
    assert!(contains(&data, b"evil.example"), "样本里本来有");
    let clean = emf::clean(&data).unwrap();
    assert_eq!(clean.refused, hostile);
    assert!(!clean.cut_short);
    // 留下的只有选笔与两块矩形，加上结尾；打开色彩管理的那条留着，但被改成了关
    assert_eq!(
        kinds(&clean.bytes),
        [
            SELECT_OBJECT,
            CREATE_BRUSH,
            SELECT_OBJECT,
            RECTANGLE,
            SET_ICM_MODE,
            CREATE_BRUSH,
            SELECT_OBJECT,
            RECTANGLE,
            14
        ]
    );
    assert_eq!(first_word_of(&data, SET_ICM_MODE), Some(2));
    assert_eq!(first_word_of(&clean.bytes, SET_ICM_MODE), Some(1));
    assert!(!contains(&clean.bytes, b"evil.example"));
}

#[test]
fn color_management_is_always_switched_off() {
    for mode in [0u32, 1, 2, 3, 0xFFFF_FFFF] {
        let data = quad_emf()
            .with(record(SET_ICM_MODE, &mode.to_le_bytes()))
            .build();
        let clean = emf::clean(&data).unwrap();
        assert_eq!(clean.refused, 0, "{mode}");
        assert_eq!(first_word_of(&clean.bytes, SET_ICM_MODE), Some(1), "{mode}");
        // 只改了那一个参数
        assert_eq!(clean.bytes.len(), data.len());
    }
    // 短得放不下参数的，不要
    let data = quad_emf().with(record(SET_ICM_MODE, &[])).build();
    assert_eq!(emf::clean(&data).unwrap().refused, 1);
}

#[test]
fn a_metafile_nested_in_an_emf_plus_object_is_defused_in_place() {
    let nested = plus_record(
        PLUS_OBJECT,
        IMAGE | 1,
        &image_object(2, &[3, 0, 0, 0, 16, 0, 0, 0, 1, 2, 3, 4]),
    );
    // 画刷里的纹理图像也可以是图元文件：认的样子不在对象开头
    let brush = plus_record(
        PLUS_OBJECT,
        0x0100 | 3,
        &[&[0u8; 20][..], &image_object(2, &[0; 8])].concat(),
    );
    // 位图（类型 1）与别的东西不动
    let bitmap = plus_record(PLUS_OBJECT, IMAGE | 2, &image_object(1, &[7; 24]));
    let other = plus_record(0x401C, 0, &[2, 0x10, 0xC0, 0xDB, 2, 0, 0]);
    let data = quad_emf()
        .with(plus_comment(&[nested, brush, bitmap, other]))
        .build();
    let clean = emf::clean(&data).unwrap();
    assert_eq!(clean.refused, 2);
    assert_eq!(
        plus_kinds(&data),
        [PLUS_OBJECT, PLUS_OBJECT, PLUS_OBJECT, 0x401C]
    );
    assert_eq!(
        plus_kinds(&clean.bytes),
        [PLUS_COMMENT, PLUS_COMMENT, PLUS_OBJECT, 0x401C]
    );
    // 原地改，长度不变
    assert_eq!(clean.bytes.len(), data.len());
}

#[test]
fn a_nested_metafile_cut_in_two_by_the_chunking_is_still_found() {
    let shape = image_object(2, &[]);
    for cut in 1..shape.len() {
        let first = plus_record(
            PLUS_OBJECT,
            CONTINUED | IMAGE | 1,
            &[&[0u8; 12][..], &shape[..cut]].concat(),
        );
        let second = plus_record(
            PLUS_OBJECT,
            CONTINUED | IMAGE | 1,
            &[&shape[cut..], &[9u8; 16][..]].concat(),
        );
        // 两块在同一条注释里，或者分在前后两条注释里
        let together = quad_emf().with(plus_comment(&[first.clone(), second.clone()]));
        let apart = quad_emf()
            .with(plus_comment(std::slice::from_ref(&first)))
            .with(plus_comment(std::slice::from_ref(&second)));
        for data in [together.build(), apart.build()] {
            let clean = emf::clean(&data).unwrap();
            assert_eq!(clean.refused, 1, "{cut}");
            assert_eq!(
                plus_kinds(&clean.bytes),
                [PLUS_OBJECT, PLUS_COMMENT],
                "{cut}"
            );
        }
        // 接在别的对象后面的不算
        let stranger = plus_record(
            PLUS_OBJECT,
            CONTINUED | IMAGE | 2,
            &[&shape[cut..], &[9u8; 16][..]].concat(),
        );
        let data = quad_emf().with(plus_comment(&[first, stranger])).build();
        assert_eq!(emf::clean(&data).unwrap().refused, 0, "{cut}");
    }
}

#[test]
fn broken_emf_plus_records_do_not_trip_the_scan() {
    let shape = image_object(2, &[]);
    let good = plus_record(PLUS_OBJECT, IMAGE | 1, &shape);
    for bad_size in [0u32, 4, 11, 13, 0x7FFF_FFFC, 0xFFFF_FFFF] {
        let mut record = good.clone();
        record[4..8].copy_from_slice(&bad_size.to_le_bytes());
        let data = quad_emf().with(plus_comment(&[record])).build();
        // 长度对不上的一概不看（系统也读不出东西来）：不 panic，不误伤
        assert!(emf::clean(&data).is_ok(), "{bad_size:#X}");
    }
    // 数据长度夸大：只看记录里实有的
    let mut record = good.clone();
    record[8..12].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    let data = quad_emf().with(plus_comment(&[record])).build();
    assert_eq!(emf::clean(&data).unwrap().refused, 1);
}

#[test]
fn only_drawing_and_state_records_are_let_through() {
    // 会让系统去碰文件、打印机、OpenGL 的：色彩配置文件与色彩空间、打印机转义与文档、像素格式与 GL、字体映射
    // （98 号设色彩管理开关的另有处理，见 `color_management_is_always_switched_off`）
    for kind in [
        98,
        99,
        100,
        101,
        102,
        103,
        104,
        105,
        106,
        107,
        109,
        110,
        111,
        112,
        113,
        117,
        119,
        121,
        122,
        123,
        1000,
        0xFFFF_FFFF,
    ] {
        assert!(!emf::allowed(kind), "{kind} 不该放行");
    }
    // 画图与改状态的：路径、区域、位图、文字、变换、半透明、渐变……
    for kind in (2..=13)
        .chain(15..=68)
        .chain(70..=97)
        .chain([108, 114, 115, 116, 118, 120])
    {
        assert!(emf::allowed(kind), "{kind} 该放行");
    }
    // 头记录只认第一条、结尾记录自己补，中途再来的都不要
    assert!(!emf::allowed(1) && !emf::allowed(14) && !emf::allowed(0));
}

#[test]
fn a_file_cut_off_in_the_middle_keeps_what_could_be_read() {
    let data = quad_emf().build();
    // 360 字节：头 88，选笔 12，三块（各 60）加一块的画刷与选择（36）到 316，最后的矩形 24，结尾 20
    assert_eq!(data.len(), 360);
    let clean = emf::clean(&data[..330]).unwrap();
    assert!(clean.cut_short);
    assert_eq!(
        kinds(&clean.bytes),
        [
            SELECT_OBJECT,
            CREATE_BRUSH,
            SELECT_OBJECT,
            RECTANGLE,
            CREATE_BRUSH,
            SELECT_OBJECT,
            RECTANGLE,
            CREATE_BRUSH,
            SELECT_OBJECT,
            RECTANGLE,
            CREATE_BRUSH,
            SELECT_OBJECT,
            14
        ]
    );
    // 补上的结尾让文件完整，头里的字节数与记录数照实改
    assert_eq!(word(&clean.bytes, 48) as usize, clean.bytes.len());
    assert_eq!(word(&clean.bytes, 52), 14);
}

#[test]
fn a_file_without_an_end_record_is_completed() {
    let mut emf = quad_emf();
    emf.eof = false;
    let clean = emf::clean(&emf.build()).unwrap();
    assert!(clean.cut_short);
    assert_eq!(clean.bytes, quad_emf().build());
}

#[test]
fn a_record_whose_size_is_impossible_ends_the_scan() {
    for bad in [0u32, 4, 7, 10, 0x8000_0000, 0xFFFF_FFF0, 0xFFFF_FFFC] {
        let mut data = quad_emf().build();
        // 第一块矩形的画刷记录（头 88 + 选笔 12 = 100）的长度
        data[104..108].copy_from_slice(&bad.to_le_bytes());
        let clean = emf::clean(&data).unwrap();
        assert!(clean.cut_short, "{bad:#X}");
        assert_eq!(kinds(&clean.bytes), [SELECT_OBJECT, 14], "{bad:#X}");
    }
}

#[test]
fn nothing_after_the_end_record_is_looked_at() {
    let plain = quad_emf().build();
    let mut data = plain.clone();
    data.extend(record(SET_ICM_PROFILE, br"\\evil.example\x.icm"));
    data.extend([0xFF; 40]);
    let clean = emf::clean(&data).unwrap();
    assert_eq!((clean.refused, clean.cut_short), (0, false));
    assert_eq!(clean.bytes, plain);
}

#[test]
fn header_fields_that_point_elsewhere_are_zeroed() {
    let mut emf = quad_emf();
    emf.long_head = true;
    let data = emf.build();
    // 说明文字、调色板、像素格式、OpenGL
    let fields = [60, 64, 68, 88, 92, 96];
    for at in fields {
        assert_ne!(word(&data, at), 0, "{at}");
    }
    let clean = emf::clean(&data).unwrap();
    for at in fields {
        assert_eq!(word(&clean.bytes, at), 0, "{at}");
    }
    // 其余原样
    assert_eq!(clean.bytes[100..], data[100..]);
}

#[test]
fn a_missing_frame_is_worked_out_from_the_bounds() {
    let mut emf = quad_emf();
    emf.frame = [0; 4];
    let clean = emf::clean(&emf.build()).unwrap();
    // 1600×800 个像素，每毫米 4 个
    assert_eq!(clean.frame, (40_000, 20_000));
    let frame: Vec<u32> = (24..40)
        .step_by(4)
        .map(|at| word(&clean.bytes, at))
        .collect();
    assert_eq!(frame, [0, 0, 40_000, 20_000]);
}

#[test]
fn a_missing_reference_device_is_replaced() {
    let mut emf = quad_emf();
    emf.device = (0, 0);
    emf.millimeters = (-5, 0);
    let clean = emf::clean(&emf.build()).unwrap();
    let device: Vec<u32> = [72, 76, 80, 84].map(|at| word(&clean.bytes, at)).into();
    assert_eq!(device, [1920, 1080, 508, 286]);
}

#[test]
fn a_file_with_no_size_anywhere_is_refused() {
    let mut emf = quad_emf();
    emf.frame = [0; 4];
    // 画出来的内容占的矩形是空的（右下小于左上）
    emf.bounds = [0, 0, -1, -1];
    let message = emf::clean(&emf.build()).err().unwrap();
    assert!(message.contains("尺寸"), "{message}");
}

#[test]
fn headers_that_are_not_emf_are_refused() {
    assert!(emf::clean(b"").is_err());
    assert!(emf::clean(QUAD_STD_WMF).is_err());
    let mut data = quad_emf().build();
    // 头记录说自己比整个文件还长，或者长度不是 4 的倍数
    for size in [10_000u32, 90] {
        data[4..8].copy_from_slice(&size.to_le_bytes());
        assert!(emf::clean(&data).is_err(), "{size}");
    }
    data[40] ^= 1;
    assert!(!emf::is_emf(&data));
}

#[test]
fn damaged_emf_never_panics_in_the_sanitizer() {
    for original in [
        quad_emf().build(),
        reaching_out().0.build(),
        QUAD_PLUS.to_vec(),
    ] {
        for cut in 0..original.len() {
            let _ = emf::clean(&original[..cut]);
        }
        for at in 0..original.len().min(200) {
            for value in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
                let mut data = original.clone();
                data[at] = value;
                let _ = emf::clean(&data);
            }
        }
    }
}

// ───────────────────────────── WMF 的头 ─────────────────────────────

#[test]
fn a_placeable_wmf_says_how_big_the_picture_is() {
    let parsed = wmf::parse(QUAD_WMF).unwrap();
    assert_eq!(parsed.extent, Some((1600, 800)));
    // 去掉可放置的头，剩下的是标准头加记录
    assert_eq!(parsed.body.len(), QUAD_WMF.len() - 22);
    assert!(wmf::is_wmf(parsed.body));
    // 手拼的与夹具一致
    assert_eq!(quad_wmf(true), QUAD_WMF);
    assert_eq!(quad_wmf(false), QUAD_STD_WMF);
}

#[test]
fn a_standard_wmf_says_it_in_the_first_window_extent_record() {
    let parsed = wmf::parse(QUAD_STD_WMF).unwrap();
    assert_eq!(parsed.extent, Some((1600, 800)));
    assert_eq!(parsed.body, QUAD_STD_WMF);
    // 先高后宽；只看第一条
    let data = wmf(
        None,
        &[
            wmf_record(0x0103, &[8]),
            window_extent(400, 300),
            window_extent(10, 10),
            wmf_record(0, &[]),
        ],
    );
    assert_eq!(wmf::parse(&data).unwrap().extent, Some((400, 300)));
}

#[test]
fn a_wmf_that_never_says_how_big_it_is_has_no_extent() {
    let data = wmf(
        None,
        &[
            wmf_record(0x0103, &[8]),
            wmf_record(0x041B, &[10, 10, 0, 0]),
            wmf_record(0, &[]),
        ],
    );
    assert_eq!(wmf::parse(&data).unwrap().extent, None);
    // 记录是空的、或者在中间断了，也一样
    assert_eq!(wmf::parse(&data[..data.len() - 5]).unwrap().extent, None);
    assert_eq!(wmf::parse(&wmf(None, &[])).unwrap().extent, None);
}

#[test]
fn a_bogus_window_extent_is_not_trusted() {
    for (width, height) in [(0u16, 0u16), (0, 50), (50, 0)] {
        let data = wmf(None, &[window_extent(width, height), wmf_record(0, &[])]);
        assert_eq!(wmf::parse(&data).unwrap().extent, None, "{width}×{height}");
    }
    // 负的只是翻转，大小还是那个大小
    let flipped = wmf(
        None,
        &[
            wmf_record(0x020C, &[(-300i16) as u16, (-400i16) as u16]),
            wmf_record(0, &[]),
        ],
    );
    assert_eq!(wmf::parse(&flipped).unwrap().extent, Some((400, 300)));
}

#[test]
fn an_empty_box_in_the_placeable_header_falls_back_to_the_records() {
    let data = wmf(
        Some(([0, 0, 0, 0], 1440)),
        &[window_extent(300, 100), wmf_record(0, &[])],
    );
    assert_eq!(wmf::parse(&data).unwrap().extent, Some((300, 100)));
    // 可放置的头里的范围是反的（右小于左）：取绝对值
    let data = wmf(Some(([100, 80, 20, 10], 96)), &[wmf_record(0, &[])]);
    assert_eq!(wmf::parse(&data).unwrap().extent, Some((80, 70)));
}

#[test]
fn a_truncated_wmf_header_is_refused_and_nothing_panics() {
    for cut in 0..40 {
        assert!(wmf::parse(&QUAD_WMF[..cut]).is_err(), "{cut}");
    }
    for original in [QUAD_WMF, QUAD_STD_WMF] {
        for cut in 0..original.len() {
            let _ = wmf::parse(&original[..cut]);
        }
        for at in 0..original.len() {
            for value in [0x00, 0x7F, 0x80, 0xFF] {
                let mut data = original.to_vec();
                data[at] = value;
                let _ = wmf::parse(&data);
            }
        }
    }
}

#[test]
fn the_size_given_for_the_conversion_keeps_the_ratio_and_fixes_the_long_side() {
    let ratio = |(w, h): (i32, i32)| f64::from(h) / f64::from(w);
    for (given, long_side_is_width) in [((1600, 800), true), ((3, 1), true), ((800, 1600), false)] {
        let (w, h) = wmf::conversion_extent(given);
        assert_eq!(w.max(h), 54_187, "{given:?}");
        assert_eq!(w > h, long_side_is_width, "{given:?}");
        let want = f64::from(given.1) / f64::from(given.0);
        assert!(
            (ratio((w, h)) - want).abs() < 1e-3 * want.max(1.0),
            "{given:?} → {w}×{h}"
        );
    }
    // 极细的：短边至少 1
    assert_eq!(wmf::conversion_extent((1, 100_000)), (1, 54_187));
    // 没有意义的数不会除零
    assert_eq!(wmf::conversion_extent((0, 0)), (54_187, 54_187));
}

// ───────────────────────────── 尺寸 ─────────────────────────────

#[test]
fn the_render_size_follows_the_frame_in_96_dpi_pixels_clamped_to_the_edges() {
    // 10 英寸 × 5 英寸 = 960×480 像素：放大到长边 2048
    assert_eq!(target_size(25_400.0, 12_700.0), Some((2048, 1024)));
    assert_eq!(target_size(12_700.0, 25_400.0), Some((1024, 2048)));
    // 很小的图标也放大到 2048
    assert_eq!(target_size(100.0, 50.0), Some((2048, 1024)));
    // 落在区间里的，就是它本来的像素数：3000 像素 = 79 375（0.01 毫米）
    assert_eq!(target_size(79_375.0, 39_687.5), Some((3000, 1500)));
    // 100 英寸宽 = 9600 像素：缩到 4096
    assert_eq!(target_size(254_000.0, 127_000.0), Some((4096, 2048)));
    // 极扁的：短边至少 1
    assert_eq!(target_size(1_000_000.0, 1.0), Some((4096, 1)));
    // 没有意义的数
    for (w, h) in [
        (0.0, 5.0),
        (5.0, -1.0),
        (f64::NAN, 1.0),
        (f64::INFINITY, 1.0),
    ] {
        assert_eq!(target_size(w, h), None, "{w}×{h}");
    }
}

// ───────────────────────────── 画（Windows）─────────────────────────────

#[cfg(windows)]
#[test]
fn an_emf_with_gdi_records_is_drawn_on_opaque_white() {
    let d = drawn(QUAD_EMF, "emf");
    assert_eq!(d.format, "EMF");
    assert_eq!(d.frames.len(), 1);
    assert!(d.note.is_none(), "{:?}", d.note);
    let bmp = still(d);
    // 尺寸跟着头里的画面（42390×21159，比例略大于 2:1），不是跟着像素范围
    assert_eq!((bmp.w, bmp.h), (2048, 1022));
    assert_picture(&bmp, OPAQUE, 1);
    assert!(bmp.opaque && bmp.px.iter().all(|p| p >> 24 == 0xFF));
}

#[cfg(windows)]
#[test]
fn emf_plus_records_are_played_with_their_transparency() {
    // 左下的绿色是 alpha=128 的，叠在白底上
    let blended = [OPAQUE[0], OPAQUE[1], 0xFF80_FF80, OPAQUE[3]];
    assert_picture(&still(drawn(QUAD_PLUS, "emf")), blended, 2);
}

#[cfg(windows)]
#[test]
fn a_file_with_both_kinds_of_records_plays_the_plus_ones() {
    // 同一份文件里的 GDI 后备记录画半透明要靠抖动，中心点不是纯色；画对了说明用的是 EMF+
    let blended = [OPAQUE[0], OPAQUE[1], 0xFF80_FF80, OPAQUE[3]];
    assert_picture(&still(drawn(QUAD_DUAL, "emf")), blended, 2);
}

#[cfg(windows)]
#[test]
fn a_wmf_is_converted_and_drawn_with_the_right_proportions() {
    for (data, what) in [(QUAD_WMF, "可放置的"), (QUAD_STD_WMF, "标准的")] {
        let d = drawn(data, "wmf");
        assert_eq!(d.format, "WMF", "{what}");
        assert!(d.note.is_none(), "{what}：{:?}", d.note);
        let bmp = still(d);
        assert_eq!(bmp.w, 2048, "{what}");
        assert!(bmp.h.abs_diff(1024) <= 1, "{what}：{}×{}", bmp.w, bmp.h);
        assert_picture(&bmp, OPAQUE, 1);
    }
}

#[cfg(windows)]
#[test]
fn compressed_files_are_drawn_like_the_plain_ones() {
    for (packed, plain, format) in [(QUAD_EMZ, QUAD_EMF, "EMF"), (QUAD_WMZ, QUAD_WMF, "WMF")] {
        let ext = if format == "EMF" { "emz" } else { "wmz" };
        let a = drawn(packed, ext);
        assert_eq!(a.format, format);
        let b = drawn(plain, "emf");
        assert_eq!(still(a).px, still(b).px, "{format}");
    }
}

#[cfg(windows)]
#[test]
fn a_hand_made_emf_is_drawn_where_its_coordinates_say() {
    let bmp = still(drawn(&quad_emf().build(), "emf"));
    // 画面正好 2:1，所以正好 2048×1024；每个象限的边界在正中
    assert_eq!((bmp.w, bmp.h), (2048, 1024));
    assert_picture(&bmp, OPAQUE, 0);
    let at = |x: usize, y: usize| bmp.px[y * bmp.w + x];
    assert_eq!(at(1000, 100), OPAQUE[0]);
    assert_eq!(at(1100, 100), OPAQUE[1]);
    assert_eq!(at(1000, 900), OPAQUE[2]);
}

#[cfg(windows)]
#[test]
fn what_is_not_drawn_stays_white_and_nothing_is_transparent() {
    // 只画了左半边的红色
    let emf = Emf::new()
        .select(0x8000_0008)
        .fill(0xFF0000, [0, 0, 800, 800]);
    let bmp = still(drawn(&emf.build(), "emf"));
    assert_picture(&bmp, [OPAQUE[0], 0xFFFF_FFFF, OPAQUE[0], 0xFFFF_FFFF], 0);
    assert!(bmp.px.iter().all(|p| p >> 24 == 0xFF));
    // 什么都没画的，是一张白纸
    let blank = still(drawn(&Emf::new().build(), "emf"));
    assert!(blank.px.iter().all(|&p| p == 0xFFFF_FFFF));
}

#[cfg(windows)]
#[test]
fn the_render_size_is_clamped_to_the_edges() {
    let mut emf = quad_emf();
    // 2000×1000 毫米：约 7559 像素，缩到 4096（设备的毫米数跟着改，内容才占满画面）
    emf.frame = [0, 0, 200_000, 100_000];
    emf.millimeters = (2000, 1000);
    let bmp = still(drawn(&emf.build(), "emf"));
    assert_eq!((bmp.w, bmp.h), (4096, 2048));
    assert_picture(&bmp, OPAQUE, 0);
    // 4×2 毫米：放大到 2048
    emf.frame = [0, 0, 400, 200];
    emf.millimeters = (4, 2);
    let bmp = still(drawn(&emf.build(), "emf"));
    assert_eq!((bmp.w, bmp.h), (2048, 1024));
    assert_picture(&bmp, OPAQUE, 0);
}

#[cfg(windows)]
#[test]
fn a_file_cut_off_in_the_middle_is_drawn_as_far_as_it_goes_and_says_so() {
    let data = quad_emf().build();
    // 第三块矩形的画刷与选择在，矩形本身只有一半
    let d = drawn(&data[..270], "emf");
    let note = d.note.clone().unwrap();
    assert!(note.contains("不完整"), "{note}");
    assert_picture(
        &still(d),
        [OPAQUE[0], OPAQUE[1], 0xFFFF_FFFF, 0xFFFF_FFFF],
        0,
    );
}

#[cfg(windows)]
#[test]
fn records_that_were_not_run_are_reported() {
    let (emf, hostile) = reaching_out();
    let d = drawn(&emf.build(), "emf");
    let note = d.note.clone().unwrap();
    assert!(note.contains(&format!("跳过了 {hostile} 条记录")), "{note}");
    // 该画的照画：左半红、右半蓝
    assert_picture(&still(d), [OPAQUE[0], OPAQUE[1], OPAQUE[0], OPAQUE[1]], 0);
}

#[cfg(windows)]
#[test]
fn a_wmf_with_no_size_at_all_is_still_drawn() {
    let data = wmf(
        None,
        &[
            wmf_record(0x0103, &[8]),
            wmf_record(0x02FC, &[0, 0x00FF, 0, 0]),
            wmf_record(0x012D, &[0]),
            wmf_record(0x041B, &[100, 100, 0, 0]),
            wmf_record(0, &[]),
        ],
    );
    let bmp = still(drawn(&data, "wmf"));
    assert!(bmp.w.max(bmp.h) >= 2048);
    assert!(bmp.px.iter().all(|p| p >> 24 == 0xFF));
}

#[cfg(windows)]
#[test]
fn broken_files_are_errors_not_crashes() {
    for (data, what) in [
        (&b""[..], "空的"),
        (&b"EMF? no."[..], "不是图元文件"),
        (&QUAD_WMF[..30], "WMF 的头不完整"),
    ] {
        let message = why(decode_hint(data, Some("emf")));
        assert!(!message.is_empty(), "{what}");
    }
    // 头完整、记录里什么都没有的 WMF：系统不认
    let bare = wmf(None, &[]);
    assert!(decode_hint(&bare, Some("wmf")).is_err());
}

#[cfg(windows)]
#[test]
fn drawing_in_another_process_gives_the_same_picture() {
    let limits = Limits {
        memory: 2 << 30,
        timeout: Duration::from_secs(60),
    };
    for data in [QUAD_EMF, QUAD_DUAL, QUAD_WMF, &reaching_out().0.build()] {
        let apart = match isolated::run_with(JOB, 0, data, &limits) {
            Ok(rendered) => rendered,
            Err(Failure::Failed(why)) => panic!("{why}"),
            Err(Failure::NoHelper(why)) => panic!("没拉起来：{why}"),
        };
        let here = render(data).unwrap();
        assert_eq!((apart.width, apart.height), (here.width, here.height));
        assert_eq!(apart.note, here.note);
        assert!(apart.rgba == here.rgba, "两边画出来的不一样");
    }
}

// ───────────────────────────── 画（别的系统）─────────────────────────────

#[cfg(not(windows))]
#[test]
fn other_systems_recognize_the_file_and_say_they_cannot_draw_it() {
    for (data, ext) in [
        (QUAD_EMF, "emf"),
        (QUAD_PLUS, "emf"),
        (QUAD_WMF, "wmf"),
        (QUAD_STD_WMF, "wmf"),
        (QUAD_EMZ, "emz"),
        (QUAD_WMZ, "wmz"),
    ] {
        let message = why(decode_hint(data, Some(ext)));
        assert!(message.contains("Windows"), "{ext}：{message}");
        assert!(
            message.starts_with("EMF") || message.starts_with("WMF"),
            "{message}"
        );
    }
    // 坏的文件照样先被认出来是坏的：说的是它哪里坏了，不是“这个系统画不了”
    let broken = why(decode_hint(&QUAD_EMF[..60], Some("emf")));
    assert!(broken.starts_with("EMF"), "{broken}");
    assert!(!broken.contains("Windows"), "{broken}");
}
