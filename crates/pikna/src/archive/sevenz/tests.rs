use super::super::seq::crc32;
use super::super::testkit::{check_opened, fixture_images, TempFile};
use super::bytes::{le64, Bytes};
use super::*;
use crate::i18n::{with_lang, Lang};

// 真实工具做的样本，内容是几张很小的 BMP（含中文名、深层目录、超过 100 字节的路径、空目录）。
// 官方 7-Zip 26.05：LZMA2（默认，固实）、LZMA、存储、非固实、每 2 个文件一个固实块、不压缩文件头；
// libarchive（bsdtar）的 7zip 写入器：另一份独立实现，存储与 Deflate。
const LZMA2: &[u8] = include_bytes!("../testdata/7z-lzma2.7z");
const LZMA: &[u8] = include_bytes!("../testdata/7z-lzma.7z");
const STORE: &[u8] = include_bytes!("../testdata/7z-store.7z");
const NONSOLID: &[u8] = include_bytes!("../testdata/7z-nonsolid.7z");
const SOLID_2F: &[u8] = include_bytes!("../testdata/7z-solid-2f.7z");
const PLAIN_HEADER: &[u8] = include_bytes!("../testdata/7z-plain-header.7z");
const BSD_COPY: &[u8] = include_bytes!("../testdata/7z-bsd-copy.7z");
const BSD_DEFLATE: &[u8] = include_bytes!("../testdata/7z-bsd-deflate.7z");
// 三张 0.9 MB 的 BMP，固实在一个 LZMA2 块里（字典 1 MiB，比解出来的总量小）。
const BIG: &[u8] = include_bytes!("../testdata/7z-big.7z");
// 带空文件与空目录。
const WITH_EMPTIES: &[u8] = include_bytes!("../testdata/7z-empty.7z");
// 不认的：过滤器、别的压缩方法、多路输入的 BCJ2、加密（文件头明文 / 文件头也加密）。
const BCJ: &[u8] = include_bytes!("../testdata/7z-bcj.7z");
const DELTA: &[u8] = include_bytes!("../testdata/7z-delta.7z");
const PPMD: &[u8] = include_bytes!("../testdata/7z-ppmd.7z");
const BZIP2: &[u8] = include_bytes!("../testdata/7z-bzip2.7z");
const BCJ2: &[u8] = include_bytes!("../testdata/7z-bcj2.7z");
const AES: &[u8] = include_bytes!("../testdata/7z-aes.7z");
const AES_HEADERS: &[u8] = include_bytes!("../testdata/7z-aes-headers.7z");

fn is_image(name: &str) -> bool {
    super::super::is_image_entry(name)
}

/// 写成真实文件再打开（文件要活得比 `Opened` 久：读的时候还要用）。
fn sample(bytes: &[u8]) -> (TempFile, Result<Opened, String>) {
    let file = TempFile::new("sample.7z", bytes);
    let opened = open(file.path(), is_image);
    (file, opened)
}

/// 不经过文件：成千上万次的扫荡式测试用它（写那么多文件太慢）。
fn open_bytes(bytes: &[u8]) -> Result<Opened, String> {
    open_archive(Archive::in_memory(bytes), is_image)
}

fn names_of(opened: &Opened) -> Vec<String> {
    let mut names: Vec<String> = opened.names().map(str::to_owned).collect();
    names.sort();
    names
}

fn fixture_names(with_long: bool) -> Vec<String> {
    fixture_images(with_long)
        .into_iter()
        .map(|(name, ..)| name)
        .collect()
}

// ---- 手工拼 7z：真实工具做不出来的各种怪结构 ----

/// 7z 的变长整数（`Bytes::number` 的反面）。
fn put_number(out: &mut Vec<u8>, value: u64) {
    let mut first = 0u8;
    let mut mask = 0x80u8;
    for extra in 0..8usize {
        if value < 1u64 << (7 * (extra + 1)) {
            out.push(first | (value >> (8 * extra)) as u8);
            out.extend_from_slice(&value.to_le_bytes()[..extra]);
            return;
        }
        first |= mask;
        mask >>= 1;
    }
    out.push(0xFF);
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_len(out: &mut Vec<u8>, len: usize) {
    put_number(out, len as u64);
}

fn property(out: &mut Vec<u8>, kind: u8, data: &[u8]) {
    out.push(kind);
    put_len(out, data.len());
    out.extend_from_slice(data);
}

fn bits(flags: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; flags.len().div_ceil(8)];
    for (i, _) in flags.iter().enumerate().filter(|(_, &set)| set) {
        out[i / 8] |= 0x80 >> (i % 8);
    }
    out
}

enum Entry<'a> {
    File(&'a str, &'a [u8]),
    /// 带数据，但属性（Windows 属性，高 16 位放 Unix 的 `st_mode`）是指定的。
    Attr(&'a str, &'a [u8], u32),
    Empty(&'a str),
    Dir(&'a str),
}

impl Entry<'_> {
    fn name(&self) -> &str {
        match self {
            Entry::File(name, _) | Entry::Attr(name, _, _) => name,
            Entry::Empty(name) | Entry::Dir(name) => name,
        }
    }

    fn data(&self) -> Option<&[u8]> {
        match self {
            Entry::File(_, data) | Entry::Attr(_, data, _) => Some(data),
            Entry::Empty(_) | Entry::Dir(_) => None,
        }
    }
}

const ARCHIVE: u32 = 0x20;
const SYMLINK: u32 = 0o120_777 << 16 | 0x8000 | ARCHIVE;
const UNIX_FILE: u32 = 0o100_644 << 16 | 0x8000 | ARCHIVE;

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    /// 每个文件一个固实块，不写“每块里有几个文件”。
    PerFile,
    /// 所有文件在一个块里，写明每个文件的长度与校验和。
    Solid,
}

/// 签名头 + 压缩数据 + 文件头（文件头不压缩）。
fn raw_archive(header: &[u8], packed: &[u8]) -> Vec<u8> {
    let mut rest = Vec::new();
    rest.extend((packed.len() as u64).to_le_bytes());
    rest.extend((header.len() as u64).to_le_bytes());
    rest.extend(crc32(header).to_le_bytes());
    let mut out = Vec::new();
    out.extend(SIGNATURE);
    out.extend([0, 4]);
    out.extend(crc32(&rest).to_le_bytes());
    out.extend(rest);
    out.extend(packed);
    out.extend(header);
    out
}

fn build(entries: &[Entry], layout: Layout) -> Vec<u8> {
    build_with(entries, layout, &[0x00], &[])
}

/// 用指定的解码器编号与属性造压缩包；数据照原样放进去，所以只有 Copy 能读出东西，
/// 别的用来造“不认的方法”“坏属性”。
fn build_with(entries: &[Entry], layout: Layout, coder: &[u8], props: &[u8]) -> Vec<u8> {
    let files: Vec<&[u8]> = entries.iter().filter_map(Entry::data).collect();
    let packed: Vec<u8> = files.concat();
    let groups: Vec<&[&[u8]]> = match layout {
        Layout::PerFile => files.chunks(1).collect(),
        Layout::Solid if files.is_empty() => Vec::new(),
        Layout::Solid => vec![&files[..]],
    };
    let total = |group: &[&[u8]]| group.iter().map(|d| d.len() as u64).sum::<u64>();

    let mut h = vec![id::HEADER];
    if !files.is_empty() {
        h.push(id::MAIN_STREAMS);
        h.push(id::PACK_INFO);
        put_number(&mut h, 0);
        put_len(&mut h, groups.len());
        h.push(id::SIZE);
        for group in &groups {
            put_number(&mut h, total(group));
        }
        h.push(id::END);

        h.push(id::UNPACK_INFO);
        h.push(id::FOLDER);
        put_len(&mut h, groups.len());
        h.push(0);
        for _ in &groups {
            put_number(&mut h, 1);
            h.push(coder.len() as u8 | if props.is_empty() { 0 } else { 0x20 });
            h.extend_from_slice(coder);
            if !props.is_empty() {
                put_len(&mut h, props.len());
                h.extend_from_slice(props);
            }
        }
        h.push(id::CODERS_UNPACK_SIZE);
        for group in &groups {
            put_number(&mut h, total(group));
        }
        if layout == Layout::PerFile {
            h.extend([id::CRC, 1]);
            for group in &groups {
                h.extend(crc32(group[0]).to_le_bytes());
            }
        }
        h.push(id::END);

        if layout == Layout::Solid {
            h.push(id::SUBSTREAMS);
            h.push(id::NUM_UNPACK_STREAM);
            put_len(&mut h, files.len());
            if files.len() > 1 {
                h.push(id::SIZE);
                for data in &files[..files.len() - 1] {
                    put_len(&mut h, data.len());
                }
            }
            h.extend([id::CRC, 1]);
            for data in &files {
                h.extend(crc32(data).to_le_bytes());
            }
            h.push(id::END);
        }
        h.push(id::END);
    }

    h.push(id::FILES_INFO);
    put_len(&mut h, entries.len());
    let empty: Vec<bool> = entries.iter().map(|e| e.data().is_none()).collect();
    if empty.contains(&true) {
        property(&mut h, id::EMPTY_STREAM, &bits(&empty));
        let is_file: Vec<bool> = entries
            .iter()
            .filter(|e| e.data().is_none())
            .map(|e| matches!(e, Entry::Empty(_)))
            .collect();
        property(&mut h, 0x0F, &bits(&is_file));
    }
    let mut names = vec![0u8];
    for entry in entries {
        for unit in entry.name().encode_utf16() {
            names.extend(unit.to_le_bytes());
        }
        names.extend([0, 0]);
    }
    property(&mut h, id::NAMES, &names);
    let attrs: Vec<Option<u32>> = entries
        .iter()
        .map(|e| match e {
            Entry::Attr(_, _, attrs) => Some(*attrs),
            Entry::Dir(_) => Some(0x10),
            Entry::File(..) | Entry::Empty(_) => None,
        })
        .collect();
    if attrs.iter().any(Option::is_some) {
        let defined: Vec<bool> = attrs.iter().map(Option::is_some).collect();
        let mut data = vec![0u8];
        data.extend(bits(&defined));
        data.push(0);
        for attrs in attrs.iter().flatten() {
            data.extend(attrs.to_le_bytes());
        }
        property(&mut h, id::WIN_ATTRIBUTES, &data);
    }
    h.extend([id::END, id::END]);
    raw_archive(&h, &packed)
}

/// 改过文件头的字节之后，把两处校验和重新算对（不然一个字节都进不了解析）。
fn refresh_crcs(bytes: &mut [u8]) {
    let at = START_HEADER as usize + le64(&bytes[12..]) as usize;
    let size = le64(&bytes[20..]) as usize;
    if let Some(header) = bytes.get(at..at + size) {
        let crc = crc32(header);
        bytes[28..32].copy_from_slice(&crc.to_le_bytes());
    }
    let crc = crc32(&bytes[12..32]);
    bytes[8..12].copy_from_slice(&crc.to_le_bytes());
}

/// 文件头从哪里开始（压缩数据在它前面）。
fn header_start(bytes: &[u8]) -> usize {
    START_HEADER as usize + le64(&bytes[12..]) as usize
}

/// 把能读的都读一遍：可以失败，不可以 panic。
fn exercise(opened: &Opened) {
    let names: Vec<String> = opened.names().map(str::to_owned).collect();
    for name in &names {
        let _ = opened.size_of(name);
        let _ = opened.read(name);
    }
    opened.release();
}

/// 解析 `header` 这段文件头，必须报错（不是 panic、不是卡死）。
fn refuses(label: &str, header: &[u8], packed: &[u8]) -> String {
    open_bytes(&raw_archive(header, packed)).expect_err(label)
}

// ---- 基本编码 ----

#[test]
fn numbers_use_the_seven_zip_variable_length_encoding() {
    let cases: [(&[u8], u64); 8] = [
        (&[0x00], 0),
        (&[0x7F], 127),
        (&[0x80, 0x80], 128),
        (&[0xBF, 0xFF], 0x3FFF),
        (&[0xC0, 0x00, 0x40], 0x4000),
        (&[0xE1, 0x01, 0x02, 0x03], 0x0103_0201),
        (&[0xFF, 1, 2, 3, 4, 5, 6, 7, 8], 0x0807_0605_0403_0201),
        (&[0xFE, 1, 2, 3, 4, 5, 6, 7], 0x0007_0605_0403_0201),
    ];
    for (bytes, value) in cases {
        let mut r = Bytes::new(bytes);
        assert_eq!(r.number().unwrap(), value, "{bytes:?}");
        assert!(r.rest().is_empty(), "{bytes:?}");
    }
    // 缺字节
    assert!(Bytes::new(&[0x80]).number().is_err());
    assert!(Bytes::new(&[0xFF, 1, 2]).number().is_err());
    assert!(Bytes::new(&[]).number().is_err());
    // 编码器与解码器互为反面，每个字节数的边界都走一遍
    for shift in 0..64 {
        for value in [1u64 << shift, (1u64 << shift) - 1, (1u64 << shift) + 1] {
            let mut out = Vec::new();
            put_number(&mut out, value);
            assert_eq!(Bytes::new(&out).number().unwrap(), value, "{value}");
        }
    }
    let mut out = Vec::new();
    put_number(&mut out, u64::MAX);
    assert_eq!(Bytes::new(&out).number().unwrap(), u64::MAX);
}

#[test]
fn counts_indexes_and_properties_are_bounded_by_the_data() {
    // 说有 100 个，后面只剩 3 个字节
    assert!(Bytes::new(&[100, 1, 2, 3]).count().is_err());
    assert_eq!(Bytes::new(&[2, 1, 2, 3]).count().unwrap(), 2);
    assert!(Bytes::new(&[3]).index(3).is_err());
    assert_eq!(Bytes::new(&[2]).index(3).unwrap(), 2);
    // 带长度的属性：整个跳过；长度超出就是坏的
    let mut r = Bytes::new(&[2, 9, 9, 7]);
    r.skip_property().unwrap();
    assert_eq!(r.u8().unwrap(), 7);
    assert!(Bytes::new(&[5, 1]).skip_property().is_err());
}

#[test]
fn bit_vectors_defined_flags_and_digests_read_in_order() {
    // 高位在前：1010 0000 1100 0000 -> 位 0、2、8、9
    let mut r = Bytes::new(&[0b1010_0000, 0b1100_0000]);
    let flags = r.bits(10).unwrap();
    let set: Vec<usize> = (0..10).filter(|&i| flags[i]).collect();
    assert_eq!(set, [0, 2, 8, 9]);
    assert!(Bytes::new(&[0xFF]).bits(9).is_err());

    // “全都有”标志：1 就是全有，不跟位向量
    assert_eq!(Bytes::new(&[1]).defined(3).unwrap(), [true; 3]);
    assert_eq!(
        Bytes::new(&[0, 0b0100_0000]).defined(3).unwrap(),
        [false, true, false]
    );

    // 校验和：位向量之后，只有“有”的才有 4 个字节
    let mut data = vec![0, 0b1010_0000];
    data.extend(0xAABB_CCDDu32.to_le_bytes());
    data.extend(0x1122_3344u32.to_le_bytes());
    assert_eq!(
        Bytes::new(&data).digests(3).unwrap(),
        [Some(0xAABB_CCDD), None, Some(0x1122_3344)]
    );
    assert!(Bytes::new(&data[..8]).digests(3).is_err());
}

#[test]
fn refusals_name_the_method_and_encryption_is_called_what_it_is() {
    assert!(refuse(method::AES).contains("密码"));
    for (id, name) in [
        (0x03, "Delta"),
        (0x03_03_01_03, "BCJ"),
        (0x04, "BCJ"),
        (0x0A, "BCJ"),
        (0x03_03_01_1B, "BCJ2"),
        (0x03_04_01, "PPMd"),
        (0x04_01_08, "Deflate"),
        (0x04_01_09, "Deflate64"),
        (0x04_02_02, "BZip2"),
    ] {
        let message = refuse(id);
        assert!(
            message.contains(name) && message.contains("暂不支持"),
            "{message}"
        );
    }
    // 没见过的方法：给出编号，方便用户去查
    assert!(refuse(0x04_F7_11_01).contains("4F71101"));
}

#[test]
fn refusals_are_worded_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        assert_eq!(
            refuse(method::AES),
            "The archive is password-protected, which isn’t supported yet"
        );
        assert_eq!(
            refuse(0x03),
            "The archive uses a compression method that isn’t supported yet (Delta)"
        );
        assert_eq!(
            refuse(0x04_F7_11_01),
            "The archive uses a compression method that isn’t supported yet (4F71101)"
        );
        assert_eq!(not_7z(), "Not a valid 7z file");
        assert_eq!(corrupt(), "The archive is damaged");
        assert_eq!(
            unsupported_layout(),
            "This 7z archive uses a structure that isn’t supported yet"
        );
    });
}

// ---- 真实工具做的样本 ----

#[test]
fn real_archives_list_and_decode_to_real_images() {
    for (label, bytes) in [
        ("lzma2", LZMA2),
        ("lzma", LZMA),
        ("store", STORE),
        ("nonsolid", NONSOLID),
        ("solid-2f", SOLID_2F),
        ("plain-header", PLAIN_HEADER),
        ("bsdtar-copy", BSD_COPY),
    ] {
        let (_file, opened) = sample(bytes);
        let opened = opened.unwrap_or_else(|e| panic!("{label}: {e}"));
        check_opened(label, &opened, true);
    }
}

#[test]
fn a_big_solid_block_reads_in_any_order_and_keeps_going_after_release() {
    let (_file, opened) = sample(BIG);
    let opened = opened.unwrap();
    assert_eq!(names_of(&opened), ["big1.bmp", "big2.bmp", "big3.bmp"]);
    let mut first = None;
    // 往前、往后、重复、跨过去又回来：游标该续的续，该重来的重来
    for (turn, name) in [
        "big3.bmp", "big1.bmp", "big2.bmp", "big2.bmp", "big1.bmp", "big3.bmp",
    ]
    .into_iter()
    .enumerate()
    {
        let data = opened.read(name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(data.len(), 921_654, "{name}");
        assert_eq!(opened.size_of(name), Some(921_654));
        assert_eq!(&data[..2], b"BM");
        if name == "big1.bmp" {
            match &first {
                None => first = Some(data),
                Some(before) => assert_eq!(&data, before, "同一张图两次读出来不一样"),
            }
        }
        if turn % 2 == 1 {
            // 句柄放掉了也无所谓：下一次读自己重新打开
            opened.release();
        }
    }
    let decoded = crate::codec::load_bytes(&first.unwrap(), "big1.bmp").unwrap();
    assert_eq!(
        (decoded.frames[0].bmp.w, decoded.frames[0].bmp.h),
        (640, 480)
    );
}

#[test]
fn empty_files_and_directories_are_not_listed() {
    let (_file, opened) = sample(WITH_EMPTIES);
    let opened = opened.unwrap();
    assert_eq!(names_of(&opened), ["real.bmp", "sub/second.bmp"]);
    assert!(opened.read("real.bmp").is_ok() && opened.read("sub/second.bmp").is_ok());
    // 不筛选的话也只有带数据的两张：空文件没有数据，不进清单
    let file = TempFile::new("all.7z", WITH_EMPTIES);
    let all = open(file.path(), |_| true).unwrap();
    assert_eq!(names_of(&all), ["real.bmp", "sub/second.bmp"]);
}

#[test]
fn methods_we_do_not_have_are_listed_but_say_why_when_read() {
    for (label, bytes, method) in [
        ("bcj", BCJ, "BCJ"),
        ("delta", DELTA, "Delta"),
        ("ppmd", PPMD, "PPMd"),
        ("bzip2", BZIP2, "BZip2"),
        ("bcj2", BCJ2, "BCJ2"),
        ("bsd-deflate", BSD_DEFLATE, "Deflate"),
    ] {
        let (_file, opened) = sample(bytes);
        let opened = opened.unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(names_of(&opened), fixture_names(true), "{label}");
        for name in names_of(&opened) {
            let error = opened.read(&name).unwrap_err();
            assert!(
                error.contains("暂不支持") && error.contains(method),
                "{label} {name}: {error}"
            );
        }
    }
}

#[test]
fn encrypted_data_is_listed_and_encrypted_headers_refuse_the_archive() {
    let (_file, opened) = sample(AES);
    let opened = opened.unwrap();
    assert_eq!(names_of(&opened), fixture_names(true));
    assert!(opened.read("p1.bmp").unwrap_err().contains("密码"));

    let (_file, opened) = sample(AES_HEADERS);
    assert!(opened.unwrap_err().contains("密码"));
}

// ---- 不是 7z、被截断、被改坏 ----

#[test]
fn files_that_are_not_7z_say_so_and_unfinished_ones_say_incomplete() {
    for bytes in [&b"plain text, not an archive at all......."[..], b"7z", b""] {
        let (_file, opened) = sample(bytes);
        assert!(opened.unwrap_err().contains("不是有效的 7z"), "{bytes:?}");
    }
    // 签名对，但签名头还是全零：7-Zip 写到一半断了
    let mut unfinished = LZMA2.to_vec();
    unfinished[8..32].fill(0);
    let (_file, opened) = sample(&unfinished);
    assert!(opened.unwrap_err().contains("不完整"));
    // 起始头的校验和不对
    let mut bad = LZMA2.to_vec();
    bad[9] ^= 0xFF;
    let (_file, opened) = sample(&bad);
    assert!(opened.unwrap_err().contains("损坏"));
    // 主版本号不是 0
    let mut future = LZMA2.to_vec();
    future[6] = 1;
    let (_file, opened) = sample(&future);
    assert!(opened.unwrap_err().contains("版本"));
    // 文件头的校验和不对
    let mut bad_header = LZMA2.to_vec();
    let last = bad_header.len() - 1;
    bad_header[last] ^= 1;
    let (_file, opened) = sample(&bad_header);
    assert!(opened.unwrap_err().contains("损坏"));
}

#[test]
fn an_archive_missing_its_tail_is_incomplete_whatever_the_cut() {
    // 文件头在最后：缺一个字节也就没有文件头了
    for len in 0..LZMA2.len() {
        let error = open_bytes(&LZMA2[..len]).expect_err(&format!("{len}"));
        assert!(
            error.contains("不完整") || error.contains("不是有效"),
            "{len}: {error}"
        );
    }
}

#[test]
fn damaged_bytes_never_panic_or_hang() {
    for bytes in [LZMA2, NONSOLID, PLAIN_HEADER, BSD_COPY, AES] {
        for pos in 0..bytes.len() {
            for flip in [0xFFu8, 0x01, 0x80] {
                let mut damaged = bytes.to_vec();
                damaged[pos] ^= flip;
                // 报错也行，只要读得出来的东西不 panic
                if let Ok(opened) = open_bytes(&damaged) {
                    exercise(&opened);
                }
            }
        }
    }
}

#[test]
fn nonsense_behind_valid_checksums_is_refused_or_harmless() {
    // 真正的坏数据不会替自己把校验和算对：这里算对，才能让解析器的每一条检查都有机会碰上
    let entries = [
        Entry::File("a.png", b"AAAA"),
        Entry::Dir("d"),
        Entry::File("d/b.png", b"BBBBBB"),
        Entry::Empty("e.png"),
        Entry::Attr("link.png", b"a.png", SYMLINK),
        Entry::File("图/c.png", b"CC"),
    ];
    let bases = [
        build(&entries, Layout::PerFile),
        build(&entries, Layout::Solid),
        PLAIN_HEADER.to_vec(),
        BSD_COPY.to_vec(),
        SOLID_2F.to_vec(),
    ];
    for base in bases {
        for pos in header_start(&base)..base.len() {
            for value in [
                0x00u8,
                0x01,
                0x02,
                0x7F,
                0x80,
                0xFF,
                base[pos].wrapping_add(1),
            ] {
                let mut bytes = base.clone();
                bytes[pos] = value;
                refresh_crcs(&mut bytes);
                if let Ok(opened) = open_bytes(&bytes) {
                    exercise(&opened);
                }
            }
        }
    }
}

// ---- 手工拼的怪结构 ----

#[test]
fn per_file_and_solid_folders_list_and_read_the_same() {
    let entries = [
        Entry::File("a.png", b"AAAA"),
        Entry::Dir("d"),
        Entry::File("d/b.png", b"BBBBBB"),
        Entry::Empty("d/empty.png"),
        Entry::File("notes.txt", b"text"),
        Entry::File("图/ç.png", b"CC"),
    ];
    for layout in [Layout::PerFile, Layout::Solid] {
        let (_file, opened) = sample(&build(&entries, layout));
        let opened = opened.unwrap();
        assert_eq!(names_of(&opened), ["a.png", "d/b.png", "图/ç.png"]);
        let order: [(&str, &[u8]); 4] = [
            ("图/ç.png", b"CC"),
            ("a.png", b"AAAA"),
            ("d/b.png", b"BBBBBB"),
            ("a.png", b"AAAA"),
        ];
        for (name, want) in order {
            assert_eq!(opened.read(name).unwrap(), want, "{name}");
        }
        assert_eq!(opened.size_of("d/b.png"), Some(6));
        assert!(opened.read("notes.txt").unwrap_err().contains("找不到"));
    }
}

#[test]
fn links_and_directory_marks_are_not_images_but_unix_regular_files_are() {
    let entries = [
        Entry::File("real.png", b"R"),
        Entry::Attr("link.png", b"real.png", SYMLINK),
        Entry::Attr("dir.png", b"x", 0x10),
        Entry::Attr("reparse.png", b"x", 0x400 | ARCHIVE),
        Entry::Attr("unix.png", b"U", UNIX_FILE),
        Entry::Attr("windows.png", b"W", ARCHIVE),
    ];
    for layout in [Layout::PerFile, Layout::Solid] {
        let (_file, opened) = sample(&build(&entries, layout));
        let opened = opened.unwrap();
        assert_eq!(names_of(&opened), ["real.png", "unix.png", "windows.png"]);
        assert_eq!(opened.read("unix.png").unwrap(), b"U");
        assert_eq!(opened.read("windows.png").unwrap(), b"W");
    }
}

#[test]
fn names_are_tidied_and_duplicates_resolve_to_the_later_entry() {
    let entries = [
        Entry::File("./x/a.png", b"1"),
        Entry::File("/abs/b.png", b"2"),
        Entry::File("dup.png", b"old"),
        Entry::File("dup.png", b"new"),
    ];
    let (_file, opened) = sample(&build(&entries, Layout::Solid));
    let opened = opened.unwrap();
    assert_eq!(
        names_of(&opened),
        ["abs/b.png", "dup.png", "dup.png", "x/a.png"]
    );
    assert_eq!(opened.read("dup.png").unwrap(), b"new");
    assert_eq!(opened.read("x/a.png").unwrap(), b"1");
}

#[test]
fn an_archive_with_nothing_in_it_is_empty_not_broken() {
    let (_file, opened) = sample(&build(&[], Layout::Solid));
    assert!(opened.unwrap().names().next().is_none());
    // 签名头里文件头长度为 0（7-Zip 对空压缩包就是这么写的）
    let mut rest = Vec::new();
    rest.extend(0u64.to_le_bytes());
    rest.extend(0u64.to_le_bytes());
    rest.extend(0u32.to_le_bytes());
    let mut bytes = Vec::from(SIGNATURE);
    bytes.extend([0, 4]);
    bytes.extend(crc32(&rest).to_le_bytes());
    bytes.extend(rest);
    let (_file, opened) = sample(&bytes);
    assert!(opened.unwrap().names().next().is_none());
}

#[test]
fn a_flipped_data_byte_fails_the_file_checksum_and_only_that_file() {
    let entries = [
        Entry::File("a.png", b"AAAAAAAA"),
        Entry::File("b.png", b"BBBBBBBB"),
    ];
    for layout in [Layout::PerFile, Layout::Solid] {
        let mut bytes = build(&entries, layout);
        // 压缩数据区从第 32 字节起：第一个文件的第三个字节
        bytes[START_HEADER as usize + 2] ^= 0x40;
        let (_file, opened) = sample(&bytes);
        let opened = opened.unwrap();
        assert!(opened.read("a.png").unwrap_err().contains("校验"));
        assert_eq!(opened.read("b.png").unwrap(), b"BBBBBBBB");
        // 出过错之后还能再读
        assert!(opened.read("a.png").is_err());
    }
}

#[test]
fn bad_decoder_properties_and_huge_dictionaries_are_refused_on_read() {
    let entries = [Entry::File("a.png", b"AAAA")];
    // LZMA2：属性是 1 字节的字典大小，40 是 4 GiB 减 1，超过上限；41 以上不合法；缺属性
    for (coder, props, expect) in [
        (&[0x21][..], &[40u8][..], "字典"),
        (&[0x21], &[41], "损坏"),
        (&[0x21], &[], "损坏"),
        // LZMA：属性 5 字节（lc/lp/pb + 字典大小）：字典 2 GiB；太短；lc/lp/pb 编码不合法
        (&[0x03, 0x01, 0x01], &[0x5D, 0, 0, 0, 0x80], "字典"),
        (&[0x03, 0x01, 0x01], &[0x5D, 0, 0], "损坏"),
        (&[0x03, 0x01, 0x01], &[0xFF, 0, 0, 1, 0], "损坏"),
    ] {
        let bytes = build_with(&entries, Layout::PerFile, coder, props);
        let (_file, opened) = sample(&bytes);
        let opened = opened.unwrap();
        let error = opened.read("a.png").unwrap_err();
        assert!(error.contains(expect), "{coder:?} {props:?}: {error}");
    }
}

#[test]
fn a_header_that_lies_about_counts_sizes_or_structure_is_refused() {
    let main = |body: &[u8]| {
        let mut header = vec![id::HEADER, id::MAIN_STREAMS];
        header.extend_from_slice(body);
        header
    };
    let corrupt_ok = |label: &str, header: &[u8], packed: &[u8]| {
        let error = refuses(label, header, packed);
        assert!(
            error.contains("损坏") || error.contains("暂不支持"),
            "{label}: {error}"
        );
    };

    // 声称有 2^40 个固实块
    let mut body = vec![id::UNPACK_INFO, id::FOLDER];
    put_number(&mut body, 1 << 40);
    corrupt_ok("folder count", &main(&body), b"");

    // 一个固实块里声称有 1000 个解码器（上限 64），数据也够
    let mut body = vec![id::UNPACK_INFO, id::FOLDER, 1, 0];
    put_number(&mut body, 1000);
    body.extend([0u8; 3000]);
    corrupt_ok("coder count", &main(&body), b"");

    // 压缩数据的路数比文件头剩下的字节还多
    let mut body = vec![id::PACK_INFO, 0];
    put_number(&mut body, 5000);
    body.extend([id::SIZE, 1]);
    corrupt_ok("pack count", &main(&body), b"");

    // 外部数据标记：固实块的描述放在别的流里
    let body = vec![id::UNPACK_INFO, id::FOLDER, 1, 1];
    corrupt_ok("external folders", &main(&body), b"");

    // 一个块里的文件长度加起来溢出 u64
    let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
    body.extend([
        id::UNPACK_INFO,
        id::FOLDER,
        1,
        0,
        1,
        1,
        0,
        id::CODERS_UNPACK_SIZE,
        4,
        id::END,
    ]);
    body.extend([id::SUBSTREAMS, id::NUM_UNPACK_STREAM, 3, id::SIZE]);
    put_number(&mut body, u64::MAX);
    put_number(&mut body, 2);
    body.extend([id::END, id::END]);
    corrupt_ok("size overflow", &main(&body), b"abcd");

    // 各文件长度的和超过块的总长
    let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
    body.extend([
        id::UNPACK_INFO,
        id::FOLDER,
        1,
        0,
        1,
        1,
        0,
        id::CODERS_UNPACK_SIZE,
        4,
        id::END,
    ]);
    body.extend([
        id::SUBSTREAMS,
        id::NUM_UNPACK_STREAM,
        2,
        id::SIZE,
        9,
        id::END,
        id::END,
    ]);
    corrupt_ok("sizes beyond the folder", &main(&body), b"abcd");

    // 声称有几十亿个文件，后面什么也没有
    let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
    body.extend([
        id::UNPACK_INFO,
        id::FOLDER,
        1,
        0,
        1,
        1,
        0,
        id::CODERS_UNPACK_SIZE,
        4,
        id::END,
    ]);
    body.extend([id::SUBSTREAMS, id::NUM_UNPACK_STREAM]);
    put_number(&mut body, 3_000_000_000);
    body.extend([id::END, id::END]);
    corrupt_ok("file count in substreams", &main(&body), b"abcd");

    // 文件清单里声称有 2^21 个文件，却只给了一个名字
    let mut header = vec![id::HEADER, id::FILES_INFO];
    put_number(&mut header, 1 << 21);
    header.extend([id::NAMES, 5, 0, b'a', 0, 0, 0, id::END, id::END]);
    corrupt_ok("file count", &header, b"");

    // 文件比数据段多（名字都有，数据段没有）
    let mut header = vec![id::HEADER, id::FILES_INFO, 2];
    let mut names = vec![0u8];
    for name in ["a.png", "b.png"] {
        for unit in name.encode_utf16() {
            names.extend(unit.to_le_bytes());
        }
        names.extend([0, 0]);
    }
    property(&mut header, id::NAMES, &names);
    header.extend([id::END, id::END]);
    corrupt_ok("files without data", &header, b"");

    // 名字放在外部数据里
    let header = vec![
        id::HEADER,
        id::FILES_INFO,
        1,
        id::NAMES,
        3,
        1,
        0,
        0,
        id::END,
        id::END,
    ];
    corrupt_ok("external names", &header, b"");

    // 文件头不是文件头；文件头开了个头就没了
    corrupt_ok("unknown top-level property", &[0x42], b"");
    corrupt_ok("header without an end", &[id::HEADER], b"");
    corrupt_ok("encoded header nowhere", &[id::ENCODED_HEADER], b"");
}

#[test]
fn decoder_chains_that_make_no_sense_are_refused_when_read_not_trusted() {
    // 三个解码器、两条接线：第三个自己接自己，从成品追不到它——链上少了一级
    let mut body = vec![id::PACK_INFO, 0, 1, id::SIZE, 4, id::END];
    body.extend([id::UNPACK_INFO, id::FOLDER, 1, 0]);
    body.push(3);
    for _ in 0..3 {
        body.extend([0x01, 0x00]);
    }
    // 接线：输入 0 接输出 1；输入 2 接输出 2
    body.extend([0, 1, 2, 2]);
    body.push(id::CODERS_UNPACK_SIZE);
    body.extend([4, 4, 4]);
    body.extend([id::END, id::END]);
    let mut header = vec![id::HEADER, id::MAIN_STREAMS];
    header.extend(body);
    header.extend([id::FILES_INFO, 1]);
    let mut names = vec![0u8];
    for unit in "a.png".encode_utf16() {
        names.extend(unit.to_le_bytes());
    }
    names.extend([0, 0]);
    property(&mut header, id::NAMES, &names);
    header.extend([id::END, id::END]);
    let (_file, opened) = sample(&raw_archive(&header, b"abcd"));
    let opened = opened.unwrap();
    assert!(opened.read("a.png").unwrap_err().contains("损坏"));
}
