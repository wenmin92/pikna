use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use super::*;
use crate::codec::exif;

/// Exif 子表里的拍摄时间、数字化时间与各自的亚秒。
const TAKEN: u16 = 0x9003;
const DIGITIZED: u16 = 0x9004;
const TAKEN_SUB: u16 = 0x9291;
const DIGITIZED_SUB: u16 = 0x9292;

/// 临时目录，离开作用域即删除。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-taken-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn moment(text: &str) -> Taken {
    Taken::parse(text, None).unwrap_or_else(|| panic!("{text:?} 该读得懂"))
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

// ———— 造数据 ————

/// 一份 TIFF 版式的 EXIF：主表放在 `at` 处（至少 8），里面只有一个指向 Exif 子表的指针；
/// 子表紧跟在后面，里面是 `fields` 给的 ASCII 字段。
fn exif_at(fields: &[(u16, &str)], little: bool, at: usize) -> Vec<u8> {
    let put16 = |v: u16| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let put32 = |v: u32| {
        if little {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    };
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        cat(&[&put16(tag), &put16(kind), &put32(count), &value])
    };
    let mut out = if little {
        b"II".to_vec()
    } else {
        b"MM".to_vec()
    };
    out.extend(put16(42));
    out.extend(put32(at as u32));
    out.resize(at, 0);
    // 主表：一个条目，指向紧跟着的子表
    let sub_at = at + 2 + 12 + 4;
    out.extend(put16(1));
    out.extend(entry(0x8769, 4, 1, put32(sub_at as u32)));
    out.extend(put32(0));
    // 子表：不超过 4 个字节的值放在条目里，其余的接在表后面
    let values_at = sub_at + 2 + 12 * fields.len() + 4;
    let mut values: Vec<u8> = Vec::new();
    out.extend(put16(fields.len() as u16));
    for &(tag, text) in fields {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let count = bytes.len() as u32;
        let value = if bytes.len() <= 4 {
            let mut inline = [0u8; 4];
            inline[..bytes.len()].copy_from_slice(&bytes);
            inline
        } else {
            let pointer = put32((values_at + values.len()) as u32);
            values.extend(&bytes);
            pointer
        };
        out.extend(entry(tag, 2, count, value));
    }
    out.extend(put32(0));
    out.extend(values);
    out
}

fn exif_with(fields: &[(u16, &str)]) -> Vec<u8> {
    exif_at(fields, true, 8)
}

/// 只有一个拍摄时间的 EXIF。
fn exif_taken(text: &str) -> Vec<u8> {
    exif_with(&[(TAKEN, text)])
}

/// 一个 JPEG：依次是 `segments` 给的段（标记，内容），然后是图像数据。
fn jpeg_with(segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    for (marker, body) in segments {
        out.extend([0xFF, *marker]);
        out.extend((body.len() as u16 + 2).to_be_bytes());
        out.extend(body);
    }
    // SOS、几个字节的“图像数据”、EOI
    out.extend([0xFF, 0xDA, 0x00, 0x02, 0x12, 0x34, 0xFF, 0xD9]);
    out
}

fn exif_segment(exif: &[u8]) -> (u8, Vec<u8>) {
    (0xE1, cat(&[b"Exif\0\0", exif]))
}

/// 带着拍摄时间 `text` 的 JPEG：前面还有 JFIF 与 XMP 两个别的段。
fn jpeg_taken(text: &str) -> Vec<u8> {
    jpeg_with(&[
        (0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0".to_vec()),
        (
            0xE1,
            cat(&[b"http://ns.adobe.com/xap/1.0/\0", b"<x:xmpmeta/>"]),
        ),
        exif_segment(&exif_taken(text)),
    ])
}

fn png_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    // 末尾 4 个字节是校验和，读的人不看
    cat(&[&(body.len() as u32).to_be_bytes(), kind, body, &[0; 4]])
}

fn png_with(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend(png_chunk(b"IHDR", &[0; 13]));
    for chunk in chunks {
        out.extend(chunk);
    }
    out.extend(png_chunk(b"IEND", &[]));
    out
}

fn riff_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = cat(&[kind, &(body.len() as u32).to_le_bytes(), body]);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn webp_with(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body = chunks.concat();
    cat(&[
        b"RIFF",
        &(body.len() as u32 + 4).to_le_bytes(),
        b"WEBP",
        &body,
    ])
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    cat(&[&(body.len() as u32 + 8).to_be_bytes(), kind, body])
}

fn full_box(kind: &[u8; 4], version: u8, body: &[u8]) -> Vec<u8> {
    boxed(kind, &cat(&[&[version, 0, 0, 0], body]))
}

/// `iinf`、`iloc` 的两种写法：窄的是各自的版本 0（项编号 16 位）加 `infe` 版本 2，
/// 宽的是 `iinf` 版本 1、`iloc` 版本 2、`infe` 版本 3（项编号 32 位）。
#[derive(Clone, Copy)]
enum Layout {
    Narrow,
    Wide,
}

/// HEIC 的 `meta` 盒子：两个项，1 号是图像，`id` 号是 Exif；Exif 项的数据在文件的 `offset` 处、长 `len`。
fn meta_box(layout: Layout, id: u32, offset: u32, len: u32) -> Vec<u8> {
    let wide = matches!(layout, Layout::Wide);
    let number = |n: u32| {
        if wide {
            n.to_be_bytes().to_vec()
        } else {
            (n as u16).to_be_bytes().to_vec()
        }
    };
    let infe = |item: u32, kind: &[u8; 4]| {
        let body = cat(&[&number(item), &[0, 0], kind, &[0]]);
        full_box(b"infe", if wide { 3 } else { 2 }, &body)
    };
    let iinf = full_box(
        b"iinf",
        u8::from(wide),
        &cat(&[&number(2), &infe(1, b"hvc1"), &infe(id, b"Exif")]),
    );
    // 位置与长度各 4 个字节，没有基准偏移与区段编号
    let mut iloc = vec![0x44, 0x00];
    iloc.extend(number(2));
    for (item, at, size) in [(1, 1, 1), (id, offset, len)] {
        iloc.extend(number(item));
        if wide {
            // 构造方法
            iloc.extend([0, 0]);
        }
        // 数据引用编号，区段数
        iloc.extend([0, 0, 0, 1]);
        iloc.extend(at.to_be_bytes());
        iloc.extend(size.to_be_bytes());
    }
    let iloc = full_box(b"iloc", if wide { 2 } else { 0 }, &iloc);
    full_box(b"meta", 0, &cat(&[&iinf, &iloc]))
}

/// 一个最小的 HEIC：`item` 是 Exif 项的数据（开头 4 个字节是与 TIFF 头的间隔）；
/// `meta_first` 是 `meta` 排在 `mdat` 前面（多数文件如此），否则大块的 `mdat` 在前。
fn heic_with(item: &[u8], layout: Layout, id: u32, meta_first: bool) -> Vec<u8> {
    let ftyp = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
    let mdat = boxed(b"mdat", item);
    let len = item.len() as u32;
    let meta_len = meta_box(layout, id, 0, len).len();
    let at = ftyp.len() + 8 + if meta_first { meta_len } else { 0 };
    let meta = meta_box(layout, id, at as u32, len);
    if meta_first {
        cat(&[&ftyp, &meta, &mdat])
    } else {
        cat(&[&ftyp, &mdat, &meta])
    }
}

/// 没有间隔的 Exif 项：4 个 0，然后就是 TIFF 数据。
fn plain_item(exif: &[u8]) -> Vec<u8> {
    cat(&[&[0; 4], exif])
}

fn exif_of_bytes(data: &[u8]) -> Option<Vec<u8>> {
    exif_of(&mut Cursor::new(data))
}

fn date_in(data: &[u8]) -> Option<Taken> {
    from_exif(&exif_of_bytes(data)?)
}

// ———— 日期文字 ————

#[test]
fn the_usual_spellings_of_a_date_are_read_the_same() {
    let want = Taken {
        year: 2024,
        month: 5,
        day: 1,
        hour: 12,
        minute: 34,
        second: 56,
        micros: 0,
    };
    for text in [
        "2024:05:01 12:34:56",
        // 个别软件的写法
        "2024-05-01 12:34:56",
        "2024/05/01 12:34:56",
        "2024-05-01T12:34:56",
        // 字段是定长的，后面常垫着 NUL 或空格
        "2024:05:01 12:34:56\0",
        "  2024:05:01 12:34:56 \0\0",
        // 秒后面跟着小数或时区
        "2024:05:01 12:34:56.789",
        "2024:05:01 12:34:56+08:00",
        "2024:05:01 12:34:56Z",
    ] {
        assert_eq!(Taken::parse(text, None), Some(want), "{text:?}");
    }
    // 只有日期的当作那天零点；没写秒的当作零秒
    assert_eq!(moment("2024:05:01").hour, 0);
    assert_eq!(moment("2024:05:01 12:34").second, 0);
}

#[test]
fn dates_a_camera_never_wrote_are_not_dates() {
    for text in [
        "",
        "   ",
        "not a date",
        // 相机没设时间
        "0000:00:00 00:00:00",
        "    :  :     :  :  ",
        // 超出范围
        "2024:13:01 00:00:00",
        "2024:00:10 00:00:00",
        "2024:05:32 00:00:00",
        "2024:05:01 24:00:00",
        "2024:05:01 12:60:00",
        "2024:05:01 12:34:61",
        "1700:01:01 00:00:00",
        // 缺的缺、多的多、夹着别的字
        "2024:05",
        "2024:05:01:07 00:00:00",
        "2024:05:01 12",
        "2024:05:01 12:34:",
        "２０２４:05:01 12:34:56",
        "2024:0x:01 12:34:56",
    ] {
        assert_eq!(Taken::parse(text, None), None, "{text:?}");
    }
}

#[test]
fn sub_second_digits_become_microseconds() {
    assert_eq!(micros(None), 0);
    assert_eq!(micros(Some("")), 0);
    assert_eq!(micros(Some("x")), 0);
    assert_eq!(micros(Some("0")), 0);
    // “5” 是 0.5 秒
    assert_eq!(micros(Some("5")), 500_000);
    assert_eq!(micros(Some("05")), 50_000);
    assert_eq!(micros(Some(" 45 ")), 450_000);
    // 只取前 6 位
    assert_eq!(micros(Some("123456789")), 123_456);
    // 读到不是数字的就停
    assert_eq!(micros(Some("12x34")), 120_000);
}

#[test]
fn nothing_a_file_says_can_make_the_reader_panic() {
    // 一个字母表里随手抽字符拼成的文字（线性同余，每次都一样）
    const ALPHABET: &[char] = &[
        '0', '1', '2', '9', ':', '-', '/', ' ', 'T', '.', '+', '\0', 'Z', '年', '\u{FF10}',
    ];
    let mut state = 12345u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize
    };
    for _ in 0..3000 {
        let len = next() % 24;
        let text: String = (0..len)
            .map(|_| ALPHABET[next() % ALPHABET.len()])
            .collect();
        let sub: String = (0..next() % 8)
            .map(|_| ALPHABET[next() % ALPHABET.len()])
            .collect();
        let _ = Taken::parse(&text, Some(&sub));
    }
}

// ———— EXIF 里的几个字段 ————

#[test]
fn the_shutter_time_wins_and_the_digitized_time_is_the_fallback() {
    let both = exif_with(&[
        (DIGITIZED, "2021:01:01 00:00:00"),
        (TAKEN, "2020:06:15 08:30:00"),
    ]);
    assert_eq!(from_exif(&both), Some(moment("2020:06:15 08:30:00")));
    let only_digitized = exif_with(&[(DIGITIZED, "2021:01:01 00:00:00")]);
    assert_eq!(
        from_exif(&only_digitized),
        Some(moment("2021:01:01 00:00:00"))
    );
    // 拍摄时间写坏了（相机没设）：退到数字化时间
    let broken = exif_with(&[
        (TAKEN, "0000:00:00 00:00:00"),
        (DIGITIZED, "2021:01:01 00:00:00"),
    ]);
    assert_eq!(from_exif(&broken), Some(moment("2021:01:01 00:00:00")));
    // 都没有
    assert_eq!(from_exif(&exif_with(&[])), None);
    assert_eq!(from_exif(&exif_with(&[(0x010F, "pikna")])), None);
}

#[test]
fn the_sub_second_digits_go_with_the_time_they_belong_to() {
    let taken = exif_with(&[
        (TAKEN, "2024:05:01 12:34:56"),
        (TAKEN_SUB, "25"),
        (DIGITIZED, "2024:05:01 12:34:56"),
        (DIGITIZED_SUB, "75"),
    ]);
    let date = from_exif(&taken).unwrap();
    assert_eq!(
        date,
        Taken::parse("2024:05:01 12:34:56", Some("25")).unwrap()
    );
    let digitized = exif_with(&[
        (DIGITIZED, "2024:05:01 12:34:56"),
        (DIGITIZED_SUB, "75"),
        (TAKEN_SUB, "25"),
    ]);
    let date = from_exif(&digitized).unwrap();
    assert_eq!(
        date,
        Taken::parse("2024:05:01 12:34:56", Some("75")).unwrap()
    );
}

#[test]
fn big_endian_exif_reads_the_same_as_little_endian() {
    let fields = [(TAKEN, "2019:07:04 10:20:30"), (TAKEN_SUB, "45")];
    let little = from_exif(&exif_at(&fields, true, 8));
    let big = from_exif(&exif_at(&fields, false, 8));
    assert_eq!(
        little,
        Some(Taken::parse("2019:07:04 10:20:30", Some("45")).unwrap())
    );
    assert_eq!(big, little);
}

#[test]
fn a_prefix_in_front_of_the_tiff_data_is_fine() {
    let exif = exif_taken("2019:07:04 10:20:30");
    let prefixed = cat(&[b"Exif\0\0", &exif]);
    assert_eq!(from_exif(&prefixed), from_exif(&exif));
    assert!(from_exif(&prefixed).is_some());
}

// ———— 各种容器 ————

#[test]
fn a_jpeg_keeps_its_exif_in_an_app1_segment_behind_the_other_app_segments() {
    let data = jpeg_taken("2019:07:04 10:20:30");
    assert_eq!(date_in(&data), Some(moment("2019:07:04 10:20:30")));
    // 标记前面可以垫任意多个 0xFF
    let mut padded = vec![0xFF, 0xD8, 0xFF, 0xFF, 0xFF];
    padded.extend(&data[3..]);
    assert_eq!(date_in(&padded), Some(moment("2019:07:04 10:20:30")));
}

#[test]
fn a_jpeg_without_exif_in_its_header_has_none_and_the_image_data_is_never_searched() {
    // 没有 Exif 段
    let plain = jpeg_with(&[(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0".to_vec())]);
    assert_eq!(exif_of_bytes(&plain), None);
    // Exif 段排在图像数据之后：不找
    let late = {
        let mut data = jpeg_with(&[]);
        let tail = data.split_off(data.len() - 2);
        let segment = exif_segment(&exif_taken("2019:07:04 10:20:30"));
        data.extend([0xFF, segment.0]);
        data.extend((segment.1.len() as u16 + 2).to_be_bytes());
        data.extend(&segment.1);
        data.extend(tail);
        data
    };
    assert_eq!(date_in(&late), None);
    // APP1 但不是 Exif（XMP）
    let xmp = jpeg_with(&[(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x/>".to_vec())]);
    assert_eq!(exif_of_bytes(&xmp), None);
}

#[test]
fn a_jpeg_segment_that_lies_about_its_length_is_given_up_on() {
    let exif = exif_taken("2019:07:04 10:20:30");
    let mut data = jpeg_with(&[exif_segment(&exif)]);
    // 段长写成 65535，实际远没有这么长
    data[4] = 0xFF;
    data[5] = 0xFF;
    assert_eq!(exif_of_bytes(&data), None);
    // 段长比内容的头还短
    let mut data = jpeg_with(&[exif_segment(&exif)]);
    data[4] = 0;
    data[5] = 1;
    assert_eq!(exif_of_bytes(&data), None);
}

#[test]
fn a_png_keeps_its_exif_in_an_exif_chunk_before_the_image_data() {
    let exif = exif_taken("2018:03:02 01:02:03");
    let data = png_with(&[
        png_chunk(b"tEXt", b"k\0v"),
        png_chunk(b"eXIf", &exif),
        png_chunk(b"IDAT", &[1, 2, 3]),
    ]);
    assert_eq!(date_in(&data), Some(moment("2018:03:02 01:02:03")));
    // 排在图像数据后面的不去翻：要把整个文件的块头都过一遍
    let late = png_with(&[png_chunk(b"IDAT", &[1, 2, 3]), png_chunk(b"eXIf", &exif)]);
    assert_eq!(date_in(&late), None);
    assert_eq!(exif_of_bytes(&png_with(&[])), None);
}

#[test]
fn a_webp_keeps_its_exif_after_the_image_data() {
    let exif = exif_taken("2017:11:12 13:14:15");
    // 图像块的长度是奇数：后面补了一个字节，跳的时候要算上
    let data = webp_with(&[
        riff_chunk(b"VP8X", &[0; 10]),
        riff_chunk(b"VP8 ", &[7; 7]),
        riff_chunk(b"EXIF", &exif),
    ]);
    assert_eq!(date_in(&data), Some(moment("2017:11:12 13:14:15")));
    // 老版本的 libwebp 在 TIFF 数据前面带着 `Exif\0\0`
    let old = webp_with(&[
        riff_chunk(b"VP8 ", &[7; 8]),
        riff_chunk(b"EXIF", &cat(&[b"Exif\0\0", &exif])),
    ]);
    assert_eq!(date_in(&old), Some(moment("2017:11:12 13:14:15")));
    assert_eq!(
        exif_of_bytes(&webp_with(&[riff_chunk(b"VP8 ", &[7; 8])])),
        None
    );
}

#[test]
fn a_tiff_has_its_date_in_the_first_directory_whatever_the_byte_order() {
    for little in [true, false] {
        let data = exif_at(&[(TAKEN, "2016:01:02 03:04:05")], little, 8);
        assert_eq!(
            date_in(&data),
            Some(moment("2016:01:02 03:04:05")),
            "{little}"
        );
    }
}

#[test]
fn a_tiff_whose_directory_lies_beyond_the_first_window_is_still_found_within_the_limit() {
    let fields = [(TAKEN, "2016:01:02 03:04:05")];
    // 目录在 200 KB 处：第一段（64 KB）里找不到，往后读到 1 MB 为止就找到了
    let near = exif_at(&fields, true, 200_000);
    assert_eq!(date_in(&near), Some(moment("2016:01:02 03:04:05")));
    // 在 1 MB 之外：读不到，当作没有日期
    let far = exif_at(&fields, true, 1_200_000);
    assert_eq!(date_in(&far), None);
}

#[test]
fn a_big_tiff_is_not_read_beyond_what_it_needs() {
    // 日期就在开头：只读第一段就够了。文件后面是别的东西，读到也无妨，这里证明的是找到就停
    let mut data = exif_at(&[(TAKEN, "2016:01:02 03:04:05")], true, 8);
    data.resize(5_000_000, 7);
    let mut cursor = Cursor::new(data);
    let found = exif_of(&mut cursor).unwrap();
    assert_eq!(found.len() as u64, TIFF_FIRST);
    assert_eq!(from_exif(&found), Some(moment("2016:01:02 03:04:05")));
}

#[test]
fn a_heic_keeps_its_exif_in_the_item_the_item_list_points_to() {
    let exif = exif_taken("2022:08:09 10:11:12");
    for layout in [Layout::Narrow, Layout::Wide] {
        for meta_first in [true, false] {
            for id in [2, 7, 300] {
                let data = heic_with(&plain_item(&exif), layout, id, meta_first);
                assert_eq!(
                    date_in(&data),
                    Some(moment("2022:08:09 10:11:12")),
                    "meta 在前：{meta_first}，项号 {id}"
                );
            }
        }
    }
}

#[test]
fn a_heic_exif_item_may_have_a_gap_before_the_tiff_header() {
    let exif = exif_taken("2022:08:09 10:11:12");
    // 开头 4 个字节写着“再隔 6 个字节才是 TIFF 头”（`Exif\0\0`）
    let item = cat(&[&6u32.to_be_bytes(), b"Exif\0\0", &exif]);
    let data = heic_with(&item, Layout::Narrow, 2, true);
    assert_eq!(date_in(&data), Some(moment("2022:08:09 10:11:12")));
    // 间隔写得比项还长
    let item = cat(&[&9999u32.to_be_bytes(), &exif]);
    assert_eq!(date_in(&heic_with(&item, Layout::Narrow, 2, true)), None);
}

#[test]
fn a_heic_without_an_exif_item_has_no_date() {
    // 清单里没有类型是 Exif 的项
    let mut data = heic_with(&[0; 16], Layout::Narrow, 2, true);
    let at = data
        .windows(4)
        .position(|w| w == b"Exif")
        .expect("清单里有 Exif 项");
    data[at..at + 4].copy_from_slice(b"mime");
    assert_eq!(exif_of_bytes(&data), None);
    // 没有 meta 盒子
    assert_eq!(
        exif_of_bytes(&boxed(b"ftyp", b"heic\0\0\0\0mif1heic")),
        None
    );
}

#[test]
fn a_real_heic_gives_up_its_exif_without_decoding_a_pixel() {
    let data = include_bytes!("../../../tests/fixtures/meta.heic");
    let exif = exif_of_bytes(data).expect("这个 HEIC 带着 EXIF");
    assert!(
        exif.windows(5).any(|w| w == b"pikna"),
        "EXIF 里的 Make 标签"
    );
    assert_eq!(exif::orientation(&exif), Some(1));
    // 它只写了机型与方向，没有拍摄日期
    assert_eq!(from_exif(&exif), None);
}

#[test]
fn real_files_are_read_or_passed_over_without_trouble() {
    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../../tests/fixtures/", $name)) as &[u8]
        };
    }
    // 方向标签算 EXIF，日期没有
    let jpeg = include_bytes!("../../../tests/lossless/exif6-61x45.jpg") as &[u8];
    let exif = exif_of_bytes(jpeg).expect("带 EXIF");
    assert_eq!(exif::orientation(&exif), Some(6));
    assert_eq!(from_exif(&exif), None);
    // 没有 EXIF 的、或者不带 EXIF 的格式
    let plain: [&[u8]; 12] = [
        fixture!("gradient.jpg"),
        fixture!("p3.jpg"),
        fixture!("thumb.jpg"),
        fixture!("quad.heic"),
        fixture!("quad.avif"),
        fixture!("lossy.webp"),
        fixture!("anim.webp"),
        fixture!("quad.png"),
        fixture!("srgb-tagged.png"),
        fixture!("gray8.tif"),
        fixture!("lzw.tif"),
        fixture!("pages3.tif"),
    ];
    for data in plain {
        assert_eq!(date_in(data), None);
    }
}

#[test]
fn files_of_other_kinds_and_files_too_short_have_no_date() {
    let samples: [&[u8]; 6] = [
        b"",
        b"x",
        b"GIF89a\x01\0\x01\0\0\0\0;      ",
        b"BM\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        // BigTIFF
        b"II\x2B\0\x08\0\0\0\0\0\0\0\0\0\0\0",
        // JPEG XL 的容器：认得出是别的东西
        b"\0\0\0\x0CJXL \r\n\x87\n",
    ];
    for data in samples {
        assert_eq!(exif_of_bytes(data), None, "{data:?}");
    }
}

#[test]
fn damaged_files_never_panic_and_never_hang() {
    let exif = exif_taken("2022:08:09 10:11:12");
    let samples = [
        jpeg_taken("2022:08:09 10:11:12"),
        png_with(&[png_chunk(b"eXIf", &exif), png_chunk(b"IDAT", &[1, 2, 3])]),
        webp_with(&[riff_chunk(b"VP8 ", &[7; 7]), riff_chunk(b"EXIF", &exif)]),
        exif.clone(),
        heic_with(&plain_item(&exif), Layout::Narrow, 2, true),
        heic_with(&plain_item(&exif), Layout::Wide, 2, false),
    ];
    for sample in &samples {
        // 在每个位置截断
        for len in 0..sample.len() {
            let _ = date_in(&sample[..len]);
        }
        // 把每个字节依次改成别的值
        for at in 0..sample.len() {
            for byte in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
                let mut broken = sample.clone();
                broken[at] = byte;
                let _ = date_in(&broken);
            }
        }
    }
}

// ———— 读文件、缓存与后台读 ————

#[test]
fn reading_a_file_gives_its_date_or_nothing() {
    let dir = TempDir::new("read");
    let dated = dir.write("dated.jpg", &jpeg_taken("2019:07:04 10:20:30"));
    let plain = dir.write("plain.jpg", &jpeg_with(&[]));
    let text = dir.write("notes.jpg", b"this is not a picture at all");
    assert_eq!(read(&dated), Some(moment("2019:07:04 10:20:30")));
    assert_eq!(read(&plain), None);
    assert_eq!(read(&text), None);
    assert_eq!(read(&dir.0.join("missing.jpg")), None);
    // 文件夹也不会读出什么，更不会出错
    assert_eq!(read(&dir.0), None);
}

#[test]
fn filling_the_cache_reads_each_file_once_and_remembers_files_without_a_date_too() {
    let dir = TempDir::new("fill");
    let a = dir.write("a.jpg", &jpeg_taken("2020:01:01 00:00:00"));
    let b = dir.write("b.jpg", &jpeg_taken("2021:02:03 04:05:06"));
    let none = dir.write("none.jpg", &jpeg_with(&[]));
    let junk = dir.write("junk.jpg", b"not a picture");
    let missing = dir.0.join("missing.jpg");
    let paths = vec![
        a.clone(),
        b.clone(),
        none.clone(),
        junk.clone(),
        missing.clone(),
    ];
    for path in &paths[..4] {
        assert!(!is_known(path), "{path:?} 还没读过");
    }

    let reported = Mutex::new(Vec::new());
    fill(&paths, || true, |done| reported.lock().unwrap().push(done));
    assert_eq!(known_date(&a), Some(moment("2020:01:01 00:00:00")));
    assert_eq!(known_date(&b), Some(moment("2021:02:03 04:05:06")));
    // 读过而没有日期的，也记着：不会每次都再读
    for path in [&none, &junk] {
        assert!(is_known(path), "{path:?}");
        assert_eq!(known_date(path), None);
    }
    // 读不到的文件没什么好读，也没什么好等
    assert!(is_known(&missing));
    // 每个文件报一次进度，数是 1 到 5 各一个（几个线程同时读，先后不定）
    let mut reported = reported.into_inner().unwrap();
    reported.sort_unstable();
    assert_eq!(reported, [1, 2, 3, 4, 5]);
}

#[test]
fn a_cached_date_is_trusted_until_the_file_changes() {
    let dir = TempDir::new("trust");
    let one = "2020:01:01 00:00:00";
    let two = "2021:12:31 23:59:59";
    let path = dir.write("a.jpg", &jpeg_taken(one));
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    fill(std::slice::from_ref(&path), || true, |_| {});
    assert_eq!(known_date(&path), Some(moment(one)));

    // 内容换成另一个日期，而大小与修改时间都没变：缓存认不出来，仍是旧的（证明没有重读）
    fs::write(&path, jpeg_taken(two)).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(before)
        .unwrap();
    fill(std::slice::from_ref(&path), || true, |_| {});
    assert_eq!(known_date(&path), Some(moment(one)));

    // 大小变了：旧的作废，重读
    let mut longer = jpeg_taken(two);
    longer.push(0);
    fs::write(&path, &longer).unwrap();
    assert!(!is_known(&path), "改过的文件要重读");
    fill(std::slice::from_ref(&path), || true, |_| {});
    assert_eq!(known_date(&path), Some(moment(two)));

    // 只是修改时间变了：同样作废
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(before - Duration::from_secs(3600))
        .unwrap();
    assert!(!is_known(&path));
}

#[test]
fn nobody_wants_it_any_more_so_the_workers_stop_before_reading_anything() {
    let dir = TempDir::new("stop");
    let paths: Vec<PathBuf> = (0..8)
        .map(|n| dir.write(&format!("{n}.jpg"), &jpeg_taken("2020:01:01 00:00:00")))
        .collect();
    let reported = Mutex::new(0);
    fill(&paths, || false, |_| *reported.lock().unwrap() += 1);
    assert_eq!(reported.into_inner().unwrap(), 0);
    for path in &paths {
        assert!(!is_known(path));
    }
}

#[test]
fn nothing_to_read_is_fine() {
    fill(&[], || true, |_| panic!("没有文件，没有进度可报"));
}

#[test]
fn renamed_files_keep_their_cached_dates_even_when_two_swap_places() {
    let dir = TempDir::new("moved");
    let a = dir.write("a.jpg", &jpeg_taken("2020:01:01 00:00:00"));
    let b = dir.write("b.jpg", &jpeg_with(&[]));
    fill(&[a.clone(), b.clone()], || true, |_| {});
    let tmp = dir.0.join("tmp.jpg");
    fs::rename(&a, &tmp).unwrap();
    fs::rename(&b, &a).unwrap();
    fs::rename(&tmp, &b).unwrap();
    moved(&[(a.clone(), b.clone()), (b.clone(), a.clone())]);
    // 带着日期的内容现在在 b 那里
    assert_eq!(known_date(&b), Some(moment("2020:01:01 00:00:00")));
    assert!(is_known(&a));
    assert_eq!(known_date(&a), None);
}
