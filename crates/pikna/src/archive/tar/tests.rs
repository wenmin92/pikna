#[cfg(feature = "zstd")]
use super::super::testkit::zstd_frame;
use super::super::testkit::{
    check_opened, gzip, padded, refresh_checksum, tar, tar_block, TempFile,
};
use super::*;
use crate::i18n::{with_lang, Lang};

// 真实工具现做的，内容是几张很小的 BMP（含中文名、深层目录、超过 100 字节的路径）：
// GNU tar 1.35（`--format=gnu`、`--format=posix`、`--format=ustar`、`--format=v7`）、
// bsdtar（Windows 自带的 tar.exe）、Python 的 tarfile；gzip 与 xz（`xz -9`，
// 以及 `--block-size=1024 --check=crc32` 的多块）压缩过的几份；
// zstd（libzstd 1.5.7）的三份：`-19` 的单帧（帧头里有内容长度）、pzstd 那样每 10 KiB 一帧并带校验和、
// 以及 Python 的 tarfile 边压边写（帧头里没有内容长度）。
const GNU_TAR: &[u8] = include_bytes!("../testdata/tar-gnu.tar");
const PAX_TAR: &[u8] = include_bytes!("../testdata/tar-pax.tar");
const USTAR_TAR: &[u8] = include_bytes!("../testdata/tar-ustar.tar");
const V7_TAR: &[u8] = include_bytes!("../testdata/tar-v7.tar");
const BSD_TAR: &[u8] = include_bytes!("../testdata/tar-bsd.tar");
const PYTHON_TAR: &[u8] = include_bytes!("../testdata/tar-python.tar");
const GNU_TGZ: &[u8] = include_bytes!("../testdata/tar-gnu.tar.gz");
const PAX_TGZ: &[u8] = include_bytes!("../testdata/tar-pax.tar.gz");
const GNU_TXZ: &[u8] = include_bytes!("../testdata/tar-gnu.tar.xz");
#[cfg(feature = "sevenz")]
const PAX_TXZ_BLOCKS: &[u8] = include_bytes!("../testdata/tar-pax-blocks.tar.xz");
const GNU_TZST: &[u8] = include_bytes!("../testdata/tar-gnu.tar.zst");
#[cfg(feature = "zstd")]
const PAX_TZST_FRAMES: &[u8] = include_bytes!("../testdata/tar-pax-frames.tar.zst");
#[cfg(feature = "zstd")]
const PYTHON_TZST: &[u8] = include_bytes!("../testdata/tar-python.tar.zst");

fn any(_: &str) -> bool {
    true
}

fn open_all(file: &TempFile) -> Result<Opened, String> {
    open(file.path(), any)
}

fn names_of(opened: &Opened) -> Vec<String> {
    let mut names: Vec<String> = opened.names().map(str::to_owned).collect();
    names.sort();
    names
}

#[test]
fn numbers_are_octal_text_or_gnu_binary() {
    assert_eq!(number(b"0000644\0"), Some(0o644));
    assert_eq!(number(b"00000000017\0"), Some(15));
    assert_eq!(number(b"   17 \0\0\0"), Some(15));
    assert_eq!(number(b"\0\0\0\0\0\0\0\0"), Some(0));
    assert_eq!(number(b"        "), Some(0));
    assert_eq!(number(b"12 x"), None);
    assert_eq!(number(b"0000089\0"), None);
    // GNU 二进制：0x80 开头，后面是大端整数（这里是 12 字节的长度字段）
    let mut big = [0u8; 12];
    big[0] = 0x80;
    big[4..12].copy_from_slice(&0x0000_0002_0000_0000u64.to_be_bytes());
    assert_eq!(number(&big), Some(0x2_0000_0000));
    // 负数与放不进 u64 的都拒绝
    big[0] = 0xFF;
    assert_eq!(number(&big), None);
    let mut huge = [0xFFu8; 12];
    huge[0] = 0x80;
    assert_eq!(number(&huge), None);
    assert_eq!(number(b""), None);
}

#[test]
fn headers_need_a_matching_checksum() {
    let good = tar_block("a.png", 5, b'0');
    assert_eq!(parse_header(&good).unwrap().size, 5);
    let mut bad = good.clone();
    bad[0] ^= 1;
    assert!(parse_header(&bad).is_none());
    // 全零不是头（它是结束标记，由调用方先判断）
    assert!(parse_header(&[0u8; BLOCK]).is_none());
    assert!(parse_header(&good[..100]).is_none());
}

#[test]
fn old_tools_that_summed_signed_bytes_are_accepted() {
    // 名字里有高位字节时，有符号求和与无符号求和不同
    let mut block = tar_block("x.png", 0, b'0');
    block[0] = 0xE9;
    let signed: i64 = block
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                i64::from(b as i8)
            }
        })
        .sum();
    block[148..155].copy_from_slice(format!("{signed:06o}\0").as_bytes());
    block[155] = b' ';
    assert!(parse_header(&block).is_some());
}

#[test]
fn the_compression_comes_from_the_first_bytes() {
    assert_eq!(packing_of(&[0x1F, 0x8B, 8, 0]), Some(Packing::Gzip));
    assert_eq!(
        packing_of(&[0xFD, b'7', b'z', b'X', b'Z', 0, 0, 4]),
        Some(Packing::Xz)
    );
    assert_eq!(packing_of(b"BZh91AY&SY"), Some(Packing::Bzip2));
    assert_eq!(
        packing_of(&[0x28, 0xB5, 0x2F, 0xFD, 0]),
        Some(Packing::Zstd)
    );
    let header = tar_block("a.png", 0, b'0');
    assert_eq!(packing_of(&header), Some(Packing::Plain));
    assert_eq!(packing_of(&header[..511]), None);
    assert_eq!(packing_of(b"BZx"), None);
    assert_eq!(packing_of(b""), None);
    assert_eq!(packing_of(&[b'a'; 600]), None);
}

#[test]
fn plain_archives_list_and_read_regular_files_only() {
    let bytes = tar(&[
        ("ch2/p10.png", b'0', b"ten"),
        ("ch2/", b'5', b""),
        ("ch2/p2.png", b'0', b"two!"),
        ("link.png", b'2', b""),
        ("notes.txt", b'0', b"text"),
        ("p1.jpg", b'0', &[7u8; 700]),
    ]);
    let file = TempFile::new("plain.tar", &bytes);
    let opened = open(file.path(), super::super::is_image_entry).unwrap();
    assert_eq!(names_of(&opened), ["ch2/p10.png", "ch2/p2.png", "p1.jpg"]);
    assert_eq!(opened.read("ch2/p2.png").unwrap(), b"two!");
    assert_eq!(opened.read("p1.jpg").unwrap(), [7u8; 700]);
    assert_eq!(opened.read("ch2/p10.png").unwrap(), b"ten");
    assert_eq!(opened.size_of("p1.jpg"), Some(700));
    assert!(opened.read("link.png").unwrap_err().contains("找不到"));

    // 各种文件类型都认：链接、目录、设备不列出来
    let all = open_all(&file).unwrap();
    assert_eq!(
        names_of(&all),
        ["ch2/p10.png", "ch2/p2.png", "notes.txt", "p1.jpg"]
    );
}

#[test]
fn leading_dot_slash_and_slash_are_dropped_from_names() {
    let bytes = tar(&[
        ("./a.png", b'0', b"1"),
        ("././dir/b.png", b'0', b"2"),
        ("/abs/c.png", b'0', b"3"),
        ("..hidden/d.png", b'0', b"4"),
    ]);
    let file = TempFile::new("dots.tar", &bytes);
    assert_eq!(
        names_of(&open_all(&file).unwrap()),
        ["..hidden/d.png", "a.png", "abs/c.png", "dir/b.png"]
    );
}

#[test]
fn ustar_prefix_is_joined_but_gnu_padding_is_not() {
    let mut block = tar_block("file.png", 3, b'0');
    block[345..345 + 7].copy_from_slice(b"deep/in");
    refresh_checksum(&mut block);
    let mut bytes = block;
    bytes.extend(padded(b"abc"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("prefix.tar", &bytes);
    assert_eq!(names_of(&open_all(&file).unwrap()), ["deep/in/file.png"]);

    // GNU 格式：魔数是 "ustar  "，同一块地方放的是时间戳之类，不是前缀
    let mut block = tar_block("file.png", 3, b'0');
    block[257..265].copy_from_slice(b"ustar  \0");
    block[345..345 + 7].copy_from_slice(b"garbage");
    refresh_checksum(&mut block);
    let mut bytes = block;
    bytes.extend(padded(b"abc"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("gnu-prefix.tar", &bytes);
    assert_eq!(names_of(&open_all(&file).unwrap()), ["file.png"]);
}

#[test]
fn gnu_long_names_apply_to_the_next_entry_only() {
    let long = format!("{}/p1.png", "d".repeat(150));
    let mut bytes = Vec::new();
    let mut name_data = long.clone().into_bytes();
    name_data.push(0);
    bytes.extend(tar_block("././@LongLink", name_data.len(), b'L'));
    bytes.extend(padded(&name_data));
    bytes.extend(tar_block("truncated-name", 3, b'0'));
    bytes.extend(padded(b"one"));
    bytes.extend(tar_block("short.png", 3, b'0'));
    bytes.extend(padded(b"two"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("longname.tar", &bytes);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), [long.as_str(), "short.png"]);
    assert_eq!(opened.read(&long).unwrap(), b"one");
    assert_eq!(opened.read("short.png").unwrap(), b"two");
}

#[test]
fn pax_headers_override_the_path_and_size() {
    fn record(key: &str, value: &str) -> Vec<u8> {
        // 长度包含它自己的位数：先猜位数再校正
        let body = format!(" {key}={value}\n");
        let mut digits = 1;
        loop {
            let total = body.len() + digits;
            if total.to_string().len() == digits {
                return format!("{total}{body}").into_bytes();
            }
            digits += 1;
        }
    }
    let mut pax = record("path", "图集/第 1 页.png");
    pax.extend(record("size", "5"));
    pax.extend(record("mtime", "1700000000.5"));
    let mut bytes = Vec::new();
    bytes.extend(tar_block("PaxHeader/x", pax.len(), b'x'));
    bytes.extend(padded(&pax));
    // 头里写的长度是 0：以扩展头里的 5 为准
    bytes.extend(tar_block("fallback.png", 0, b'0'));
    bytes.extend(padded(b"12345"));
    bytes.extend(tar_block("next.png", 2, b'0'));
    bytes.extend(padded(b"ok"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("pax.tar", &bytes);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["next.png", "图集/第 1 页.png"]);
    assert_eq!(opened.read("图集/第 1 页.png").unwrap(), b"12345");
    // 扩展头只管紧跟着的那个条目
    assert_eq!(opened.read("next.png").unwrap(), b"ok");
}

#[test]
fn pax_records_stop_at_the_first_malformed_one() {
    let pax = parse_pax(b"16 path=a/b.png\n5 x\nxx");
    assert_eq!(pax.path.as_deref(), Some("a/b.png"));
    let pax = parse_pax(b"999 path=never\n");
    assert!(pax.path.is_none());
    let pax = parse_pax(b"12 size=abc\n");
    assert!(pax.size.is_none());
    let pax = parse_pax(b"");
    assert!(pax.path.is_none() && pax.size.is_none());
    assert!(parse_pax(b"0 path=x\n").path.is_none());
}

#[test]
fn global_pax_headers_and_gnu_long_links_are_skipped() {
    let mut bytes = Vec::new();
    bytes.extend(tar_block("pax_global_header", 17, b'g'));
    bytes.extend(padded(b"17 comment=hello\n"));
    bytes.extend(tar_block("././@LongLink", 6, b'K'));
    bytes.extend(padded(b"target"));
    bytes.extend(tar_block("a.png", 1, b'0'));
    bytes.extend(padded(b"A"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("meta.tar", &bytes);
    assert_eq!(names_of(&open_all(&file).unwrap()), ["a.png"]);
}

#[test]
fn links_carry_no_data_even_when_an_old_tool_wrote_a_length() {
    // 硬链接的头里写着目标文件的大小，但后面没有数据
    let mut bytes = Vec::new();
    bytes.extend(tar_block("orig.png", 3, b'0'));
    bytes.extend(padded(b"abc"));
    bytes.extend(tar_block("hard.png", 3, b'1'));
    bytes.extend(tar_block("after.png", 2, b'0'));
    bytes.extend(padded(b"ok"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("hardlink.tar", &bytes);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["after.png", "orig.png"]);
    assert_eq!(opened.read("after.png").unwrap(), b"ok");
}

#[test]
fn unknown_entry_types_are_skipped_with_their_data() {
    let mut bytes = Vec::new();
    bytes.extend(tar_block("sparse.png", 1000, b'S'));
    bytes.extend(padded(&[9u8; 1000]));
    bytes.extend(tar_block("odd.png", 4, b'Z'));
    bytes.extend(padded(b"data"));
    bytes.extend(tar_block("real.png", 2, b'0'));
    bytes.extend(padded(b"ok"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("unknown.tar", &bytes);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["real.png"]);
    assert_eq!(opened.read("real.png").unwrap(), b"ok");
}

#[test]
fn contiguous_files_count_as_regular_ones() {
    let bytes = tar(&[("c.png", b'7', b"contiguous"), ("n.png", 0, b"nul-typed")]);
    let file = TempFile::new("contig.tar", &bytes);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["c.png", "n.png"]);
    assert_eq!(opened.read("n.png").unwrap(), b"nul-typed");
}

#[test]
fn a_gnu_binary_length_is_understood() {
    let mut block = tar_block("big.png", 0, b'0');
    block[124..136].fill(0);
    block[124] = 0x80;
    block[128..136].copy_from_slice(&3u64.to_be_bytes());
    refresh_checksum(&mut block);
    let mut bytes = block;
    bytes.extend(padded(b"xyz"));
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("binary-size.tar", &bytes);
    let opened = open_all(&file).unwrap();
    assert_eq!(opened.read("big.png").unwrap(), b"xyz");
}

#[test]
fn a_missing_end_marker_and_missing_final_padding_are_tolerated() {
    // 没有结束标记
    let mut bytes = tar(&[("a.png", b'0', b"AAAA")]);
    bytes.truncate(bytes.len() - 1024);
    let file = TempFile::new("no-end.tar", &bytes);
    assert_eq!(open_all(&file).unwrap().read("a.png").unwrap(), b"AAAA");
    // 最后一个条目的补零也没有：数据是完整的
    bytes.truncate(512 + 4);
    let file = TempFile::new("no-pad.tar", &bytes);
    assert_eq!(open_all(&file).unwrap().read("a.png").unwrap(), b"AAAA");
}

#[test]
fn an_archive_cut_through_an_entry_lists_the_complete_ones() {
    let bytes = tar(&[
        ("a.png", b'0', &[1u8; 600]),
        ("b.png", b'0', &[2u8; 600]),
        ("c.png", b'0', &[3u8; 600]),
    ]);
    // 头(512) + 600 字节补到 1024 = 1536 一个条目；砍在第三个条目的数据中间
    let cut = &bytes[..1536 * 2 + 512 + 300];
    let file = TempFile::new("cut.tar", cut);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["a.png", "b.png"]);
    assert_eq!(opened.read("b.png").unwrap(), [2u8; 600]);

    // 砍在头的中间
    let cut = &bytes[..1536 + 200];
    let file = TempFile::new("cut-header.tar", cut);
    assert_eq!(names_of(&open_all(&file).unwrap()), ["a.png"]);

    // 第一个条目就不全：没有什么可列的，报不完整
    let file = TempFile::new("cut-first.tar", &bytes[..512 + 100]);
    assert!(open_all(&file).unwrap_err().contains("不完整"));
}

#[test]
fn garbage_after_valid_entries_ends_the_listing_quietly() {
    let mut bytes = tar(&[("a.png", b'0', b"AAAA")]);
    bytes.truncate(1024);
    bytes.extend([0x55u8; 512]);
    let file = TempFile::new("trailing-garbage.tar", &bytes);
    assert_eq!(names_of(&open_all(&file).unwrap()), ["a.png"]);
}

#[test]
fn files_that_are_not_tar_say_so() {
    let text = TempFile::new("not-a.tar", &[b'x'; 2000]);
    assert!(open_all(&text).unwrap_err().contains("不是有效的 TAR"));
    let empty = TempFile::new("empty.tar", b"");
    assert!(open_all(&empty).unwrap_err().contains("不是有效的 TAR"));
    let tiny = TempFile::new("tiny.tar", b"x");
    assert!(open_all(&tiny).unwrap_err().contains("不是有效的 TAR"));
    let missing = std::env::temp_dir().join("pikna-no-such-archive.tar");
    assert!(open(&missing, any).unwrap_err().contains("无法打开"));
}

#[test]
fn absurd_lengths_are_never_allocated_or_listed() {
    // 声称有 1 GiB 的 GNU 长名字：当作垃圾，不会去读
    let mut bytes = tar_block("././@LongLink", 1 << 30, b'L');
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("huge-meta.tar", &bytes);
    assert!(names_of(&open_all(&file).unwrap()).is_empty());

    // 长度大到补整块时溢出
    let mut block = tar_block("x.png", 0, b'0');
    block[124..136].fill(0);
    block[124] = 0x80;
    block[128..136].copy_from_slice(&u64::MAX.to_be_bytes());
    refresh_checksum(&mut block);
    let file = TempFile::new("huge-size.tar", &block);
    assert!(names_of(&open_all(&file).unwrap()).is_empty());

    // 声称 2 GiB 而数据只有一点点：数据不全，不列，也就没有可看的了
    let mut block = tar_block("big.png", 0, b'0');
    block[124..136].fill(0);
    block[124] = 0x80;
    block[128..136].copy_from_slice(&(2u64 << 30).to_be_bytes());
    refresh_checksum(&mut block);
    let mut bytes = block;
    bytes.extend([0u8; 1024]);
    let file = TempFile::new("big-entry.tar", &bytes);
    assert!(open_all(&file).unwrap_err().contains("不完整"));
}

#[test]
fn many_tiny_entries_keep_their_order_and_offsets() {
    let items: Vec<(String, Vec<u8>)> = (0..300)
        .map(|i| (format!("img/{i:04}.png"), vec![(i % 251) as u8; i % 40 + 1]))
        .collect();
    let refs: Vec<(&str, u8, &[u8])> = items
        .iter()
        .map(|(n, d)| (n.as_str(), b'0', d.as_slice()))
        .collect();
    let file = TempFile::new("many.tar", &tar(&refs));
    let opened = open_all(&file).unwrap();
    for (name, data) in items.iter().rev().step_by(7) {
        assert_eq!(&opened.read(name).unwrap(), data, "{name}");
    }
    for (name, data) in items.iter().step_by(11) {
        assert_eq!(&opened.read(name).unwrap(), data, "{name}");
    }
}

#[test]
fn bzip2_compressed_streams_say_they_are_unsupported() {
    let file = TempFile::new("a.tar.bz2", b"BZh91AY&SY");
    let error = open_all(&file).unwrap_err();
    assert!(
        error.contains("bzip2") && error.contains("暂不支持"),
        "{error}"
    );
    let error = with_lang(Lang::En, || open_all(&file).unwrap_err());
    assert_eq!(
            error,
            "Bzip2-compressed TAR files aren’t supported yet; decompress to a .tar file first and open that"
        );
}

#[test]
fn gzip_archives_list_read_in_any_order_and_survive_release() {
    let bytes = tar(&[
        ("a.png", b'0', &[1u8; 5000]),
        ("b.png", b'0', &[2u8; 5000]),
        ("dir/c.png", b'0', b"cc"),
    ]);
    let file = TempFile::new("a.tar.gz", &gzip(&bytes));
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["a.png", "b.png", "dir/c.png"]);
    for name in ["a.png", "dir/c.png", "b.png", "a.png", "b.png"] {
        let want: &[u8] = match name {
            "a.png" => &[1u8; 5000],
            "b.png" => &[2u8; 5000],
            _ => b"cc",
        };
        assert_eq!(opened.read(name).unwrap(), want, "{name}");
        opened.release();
    }
}

#[test]
fn concatenated_gzip_members_read_as_one_stream() {
    let bytes = tar(&[("a.png", b'0', b"AAAA"), ("b.png", b'0', b"BBBB")]);
    let (first, second) = bytes.split_at(1024);
    let mut joined = gzip(first);
    joined.extend(gzip(second));
    let file = TempFile::new("multi.tar.gz", &joined);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["a.png", "b.png"]);
    assert_eq!(opened.read("b.png").unwrap(), b"BBBB");
}

#[test]
fn a_truncated_gzip_lists_what_arrived_and_a_hopeless_one_errors() {
    let mut entries = Vec::new();
    for i in 0..40 {
        // 不可压缩的内容，截断时压缩流里才有足够多的完整条目
        let data: Vec<u8> = (0..2000u32)
            .map(|k| (k.wrapping_mul(2_654_435_761).wrapping_add(i * 7919) >> 13) as u8)
            .collect();
        entries.push((format!("p{i:02}.png"), data));
    }
    let refs: Vec<(&str, u8, &[u8])> = entries
        .iter()
        .map(|(n, d)| (n.as_str(), b'0', d.as_slice()))
        .collect();
    let packed = gzip(&tar(&refs));
    let file = TempFile::new("cut.tar.gz", &packed[..packed.len() / 2]);
    let opened = open_all(&file).unwrap();
    let listed = names_of(&opened);
    assert!(!listed.is_empty() && listed.len() < 40, "{}", listed.len());
    assert_eq!(opened.read(&listed[0]).unwrap(), entries[0].1);

    // 开头就坏了
    let file = TempFile::new("hopeless.tar.gz", &packed[..12]);
    assert!(open_all(&file).is_err());
    let mut broken = packed.clone();
    for b in &mut broken[20..60] {
        *b ^= 0xFF;
    }
    let file = TempFile::new("broken.tar.gz", &broken);
    assert!(open_all(&file).is_err());
}

#[test]
fn gzip_that_is_not_a_tar_says_so() {
    let file = TempFile::new("text.tar.gz", &gzip(&[b'x'; 5000]));
    assert!(open_all(&file).unwrap_err().contains("不是有效的 TAR"));
}

/// 打开样本，核对清单与每张图的内容。
fn check_fixture(label: &str, bytes: &[u8], with_long: bool) {
    let file = TempFile::new(label, bytes);
    let opened =
        open(file.path(), super::super::is_image_entry).unwrap_or_else(|e| panic!("{label}: {e}"));
    check_opened(label, &opened, with_long);
}

#[test]
fn real_tools_produce_archives_that_decode_to_real_images() {
    for (label, bytes, with_long) in [
        ("gnu.tar", GNU_TAR, true),
        ("pax.tar", PAX_TAR, true),
        ("ustar.tar", USTAR_TAR, true),
        ("v7.tar", V7_TAR, false),
        ("bsdtar.tar", BSD_TAR, true),
        ("python.tar", PYTHON_TAR, true),
        ("gnu.tar.gz", GNU_TGZ, true),
        ("pax.tar.gz", PAX_TGZ, true),
    ] {
        check_fixture(label, bytes, with_long);
    }
}

#[cfg(feature = "sevenz")]
#[test]
fn real_xz_compressed_archives_decode_too() {
    // 默认设置的单块，和 1 KiB 一块、每块 CRC32 的多块
    check_fixture("gnu.tar.xz", GNU_TXZ, true);
    check_fixture("pax-blocks.tar.xz", PAX_TXZ_BLOCKS, true);
}

#[cfg(not(feature = "sevenz"))]
#[test]
fn xz_compressed_archives_need_the_sevenz_feature() {
    let file = TempFile::new("gnu.tar.xz", GNU_TXZ);
    assert!(open_all(&file).unwrap_err().contains("不支持 xz"));
}

#[cfg(feature = "zstd")]
#[test]
fn real_zstd_compressed_archives_decode_too() {
    check_fixture("gnu.tar.zst", GNU_TZST, true);
    check_fixture("pax-frames.tar.zst", PAX_TZST_FRAMES, true);
    check_fixture("python.tar.zst", PYTHON_TZST, true);
}

#[cfg(not(feature = "zstd"))]
#[test]
fn zstd_compressed_archives_need_the_zstd_feature() {
    let file = TempFile::new("gnu.tar.zst", GNU_TZST);
    assert!(open_all(&file).unwrap_err().contains("不支持 zstd"));
}

#[cfg(feature = "zstd")]
#[test]
fn zstd_archives_list_read_in_any_order_and_survive_release() {
    let bytes = tar(&[
        ("a.png", b'0', &[1u8; 5000]),
        ("b.png", b'0', &[2u8; 5000]),
        ("dir/c.png", b'0', b"cc"),
    ]);
    let file = TempFile::new("a.tar.zst", &zstd_frame(&bytes));
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["a.png", "b.png", "dir/c.png"]);
    for name in ["a.png", "dir/c.png", "b.png", "a.png", "b.png"] {
        let want: &[u8] = match name {
            "a.png" => &[1u8; 5000],
            "b.png" => &[2u8; 5000],
            _ => b"cc",
        };
        assert_eq!(opened.read(name).unwrap(), want, "{name}");
        opened.release();
    }
}

#[cfg(feature = "zstd")]
#[test]
fn zstd_frames_one_after_another_read_as_one_stream() {
    let bytes = tar(&[("a.png", b'0', b"AAAA"), ("b.png", b'0', b"BBBB")]);
    let (first, second) = bytes.split_at(1024);
    let mut joined = zstd_frame(first);
    joined.extend(zstd_frame(second));
    // 末尾带一个跳过帧（存各帧位置的索引之类）也不碍事
    joined.extend([0x50, 0x2A, 0x4D, 0x18, 3, 0, 0, 0, 1, 2, 3]);
    let file = TempFile::new("multi.tar.zst", &joined);
    let opened = open_all(&file).unwrap();
    assert_eq!(names_of(&opened), ["a.png", "b.png"]);
    assert_eq!(opened.read("b.png").unwrap(), b"BBBB");
}

#[cfg(feature = "zstd")]
#[test]
fn a_truncated_zstd_lists_what_arrived_and_a_hopeless_one_errors() {
    let mut entries = Vec::new();
    for i in 0..40 {
        // 不可压缩的内容，而且总量要有好几个块（zstd 一块最多 128 KiB，整块到齐才解得出来）
        let data: Vec<u8> = (0..20_000u32)
            .map(|k| (k.wrapping_mul(2_654_435_761).wrapping_add(i * 7919) >> 13) as u8)
            .collect();
        entries.push((format!("p{i:02}.png"), data));
    }
    let refs: Vec<(&str, u8, &[u8])> = entries
        .iter()
        .map(|(n, d)| (n.as_str(), b'0', d.as_slice()))
        .collect();
    let packed = zstd_frame(&tar(&refs));
    let file = TempFile::new("cut.tar.zst", &packed[..packed.len() / 2]);
    let opened = open_all(&file).unwrap();
    let listed = names_of(&opened);
    assert!(!listed.is_empty() && listed.len() < 40, "{}", listed.len());
    assert_eq!(opened.read(&listed[0]).unwrap(), entries[0].1);

    // 开头就断了：是下载不完整，不是数据坏了
    let file = TempFile::new("hopeless.tar.zst", &packed[..12]);
    let error = open_all(&file).unwrap_err();
    assert!(error.contains("不完整"), "{error}");
    // 数据坏了：压缩流中间改了一段，不报错也行（改到了没压缩的字节上，那是 TAR 头坏了），但不能 panic
    let mut broken = packed.clone();
    for b in &mut broken[20..60] {
        *b ^= 0xFF;
    }
    let file = TempFile::new("broken.tar.zst", &broken);
    assert!(open_all(&file).is_err());
    // 帧头就不对：说是数据损坏
    let mut header = vec![0x28, 0xB5, 0x2F, 0xFD];
    header.extend([0xFF; 24]);
    let file = TempFile::new("bad-header.tar.zst", &header);
    let error = open_all(&file).unwrap_err();
    assert!(error.contains("已损坏"), "{error}");
}

#[cfg(feature = "zstd")]
#[test]
fn zstd_that_is_not_a_tar_says_so() {
    let file = TempFile::new("text.tar.zst", &zstd_frame(&[b'x'; 5000]));
    assert!(open_all(&file).unwrap_err().contains("不是有效的 TAR"));
}

#[cfg(feature = "zstd")]
#[test]
fn a_zstd_window_beyond_the_limit_is_refused_with_a_reason() {
    // 帧头：魔数；描述符 0x00（窗口描述符在，没有字典、没有内容长度）；窗口描述符 0xF8（约 2 GiB）
    let file = TempFile::new(
        "greedy.tar.zst",
        &[0x28, 0xB5, 0x2F, 0xFD, 0x00, 0xF8, 0x01, 0x00, 0x00],
    );
    let error = open_all(&file).unwrap_err();
    assert!(
        error.contains("窗口") && error.contains("不支持"),
        "{error}"
    );
}
