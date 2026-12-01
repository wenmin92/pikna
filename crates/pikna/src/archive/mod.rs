//! 压缩包里的图像：列出条目、读取条目。
//!
//! 内置 ZIP / CBZ（自写的读取器）、RAR / CBR（`vendor/rar-codec`）、7z / CB7 与 TAR / CBT（含 gzip、xz、zstd 压缩的；
//! 都是自写的读取器，LZMA 交给 `lzma-rust2`，zstd 交给 `ruzstd`）。
//!
//! 三种解码方式：ZIP 的条目各自独立，直接跳过去读；RAR 带固实状态，解码器全进程共用一个，放在 [`rar`]；
//! 7z 与压缩过的 TAR 是“流里的一段”，用 [`seq`] 里的游标顺着解。

#[cfg(test)]
mod fuzz_tests;
mod names;
#[cfg(feature = "rar")]
mod rar;
mod seq;
#[cfg(feature = "sevenz")]
mod sevenz;
mod slot;
mod tar;
#[cfg(test)]
pub(crate) mod testkit;
#[cfg(feature = "sevenz")]
mod xz;
/// 设计软件的工程文件大多是 ZIP，解码器从里面取预览图（见 `codec::project`）。
pub(crate) mod zip;

use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use crate::codec;
use crate::folder::natural_cmp;
use crate::i18n::{tr, tr_fmt};

/// 能当作压缩包打开的扩展名（小写）；带点的（`tar.gz`）看文件名的结尾。
const EXTS: &[&str] = &[
    "zip",
    "cbz",
    #[cfg(feature = "rar")]
    "rar",
    #[cfg(feature = "rar")]
    "cbr",
    #[cfg(feature = "sevenz")]
    "7z",
    #[cfg(feature = "sevenz")]
    "cb7",
    "tar",
    "cbt",
    "tgz",
    "tar.gz",
    #[cfg(feature = "sevenz")]
    "txz",
    #[cfg(feature = "sevenz")]
    "tar.xz",
    #[cfg(feature = "zstd")]
    "tzst",
    #[cfg(feature = "zstd")]
    "tar.zst",
];

/// TAR 的各种写法（含暂不支持的压缩方式：先认出来，打开时才能说清楚为什么不行）。
const TAR_NAMES: &[&str] = &[
    "tar", "cbt", "tgz", "txz", "tbz", "tbz2", "tzst", "tar.gz", "tar.xz", "tar.bz2", "tar.zst",
];

/// 能当作压缩包打开的扩展名（小写）。
pub fn archive_exts() -> impl Iterator<Item = &'static str> {
    EXTS.iter().copied()
}

/// 按文件名判断是不是压缩包。
pub fn is_archive(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    EXTS.iter()
        .chain(TAR_NAMES)
        .any(|ext| has_suffix(name, ext))
}

/// 文件名以 `.{ext}` 结尾（不分大小写），而且点之前还有内容（`.zip` 这种隐藏文件不算）。
fn has_suffix(name: &str, ext: &str) -> bool {
    let Some(stem_len) = name.len().checked_sub(ext.len() + 1) else {
        return false;
    };
    stem_len > 0
        && name.is_char_boundary(stem_len)
        && name[stem_len..].starts_with('.')
        && name[stem_len + 1..].eq_ignore_ascii_case(ext)
}

/// 压缩包里所有图像条目的名字，按路径自然排序。没有图像时报错。
pub fn list_images(path: &Path) -> Result<Vec<String>, String> {
    let mut names = index_of(path)?.image_names();
    names.sort_by(|a, b| natural_cmp(a, b));
    names.dedup();
    if names.is_empty() {
        return Err(tr("压缩包里没有可显示的图像").into());
    }
    Ok(names)
}

/// 读出一个条目的全部内容。
pub fn read(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    match index_of(path)? {
        Index::Zip(index) => {
            let entry = index
                .find(name)
                .ok_or_else(|| tr_fmt!("压缩包里找不到 {name}", name = name))?;
            let mut file = File::open(path).map_err(|e| tr_fmt!("无法打开压缩包: {e}", e = e))?;
            zip::read_entry(&mut file, entry)
        }
        #[cfg(feature = "rar")]
        Index::Rar(opened) => opened.read(name),
        Index::Seq(opened) => opened.read(name),
    }
}

/// 条目解压后的大小；压缩包打不开、没有这个条目或头里没写大小时为 `None`。
pub fn entry_size(path: &Path, name: &str) -> Option<u64> {
    match index_of(path).ok()? {
        Index::Zip(index) => index.find(name).map(zip::Entry::size),
        #[cfg(feature = "rar")]
        Index::Rar(opened) => opened.size_of(name),
        Index::Seq(opened) => opened.size_of(name),
    }
}

/// 后台线程闲下来了：放掉压缩包占着的文件，免得文件在查看期间删不掉、写不了。
pub fn release_idle() {
    #[cfg(feature = "rar")]
    rar::release_idle();
    seq::release_idle();
}

/// 是不是该列出的图像条目：扩展名是支持的图像，且不是 macOS 压缩时附带的资源分支。
fn is_image_entry(name: &str) -> bool {
    if name.starts_with("__MACOSX/") || name.contains("/__MACOSX/") {
        return false;
    }
    let file = name.rsplit('/').next().unwrap_or(name);
    if file.starts_with("._") {
        return false;
    }
    file.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && codec::is_image_ext(ext))
}

/// 压缩包的格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Zip,
    #[cfg(feature = "rar")]
    Rar,
    #[cfg(feature = "sevenz")]
    SevenZ,
    Tar,
}

/// 认格式：先看文件开头的签名（“.cbr 其实是 ZIP”“.cbz 其实是 RAR”都很常见），认不出再按扩展名，
/// 再认不出就当 ZIP，让它报“不是有效的 ZIP 文件”。
fn kind_of(path: &Path) -> Kind {
    // TAR 没有签名，要看第一个头块（512 字节）才认得出
    let mut head = Vec::with_capacity(512);
    let _ = File::open(path).and_then(|f| f.take(512).read_to_end(&mut head));
    sniff(&head).unwrap_or_else(|| by_extension(path))
}

fn sniff(head: &[u8]) -> Option<Kind> {
    #[cfg(feature = "rar")]
    if head.starts_with(b"Rar!\x1a\x07") {
        return Some(Kind::Rar);
    }
    #[cfg(feature = "sevenz")]
    if head.starts_with(&sevenz::SIGNATURE) {
        return Some(Kind::SevenZ);
    }
    if head.starts_with(b"PK") {
        return Some(Kind::Zip);
    }
    tar::packing_of(head).map(|_| Kind::Tar)
}

fn by_extension(path: &Path) -> Kind {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ends = |exts: &[&str]| exts.iter().any(|ext| has_suffix(name, ext));
    #[cfg(feature = "rar")]
    if ends(&["rar", "cbr"]) {
        return Kind::Rar;
    }
    #[cfg(feature = "sevenz")]
    if ends(&["7z", "cb7"]) {
        return Kind::SevenZ;
    }
    if ends(TAR_NAMES) {
        return Kind::Tar;
    }
    Kind::Zip
}

/// 压缩包的“指纹”：修改时间与长度。
type Stamp = (SystemTime, u64);

fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// 一个已解析的压缩包目录。
enum Index {
    Zip(Rc<zip::Index>),
    #[cfg(feature = "rar")]
    Rar(Arc<rar::Opened>),
    /// 7z 与 TAR：条目是“流里的一段”，由 [`seq`] 顺着解。
    Seq(Arc<seq::Opened>),
}

impl Index {
    fn image_names(&self) -> Vec<String> {
        match self {
            Index::Zip(index) => index
                .entries
                .iter()
                .filter(|e| !e.is_dir() && is_image_entry(&e.name))
                .map(|e| e.name.clone())
                .collect(),
            #[cfg(feature = "rar")]
            Index::Rar(opened) => opened.names().map(str::to_owned).collect(),
            Index::Seq(opened) => opened.names().map(str::to_owned).collect(),
        }
    }
}

struct Open {
    path: PathBuf,
    stamp: Stamp,
    index: Rc<zip::Index>,
}

thread_local! {
    /// 每个线程记住最近用过的那个 ZIP 的目录：连续翻页时不用重复解析。
    /// （RAR 的解码器带状态，缓存在 `rar` 模块里，全进程共用一份。）
    static LAST: RefCell<Option<Open>> = const { RefCell::new(None) };
}

fn index_of(path: &Path) -> Result<Index, String> {
    let stamp = stamp_of(path);
    if let Some(hit) = cached(path, stamp) {
        return Ok(hit);
    }
    match kind_of(path) {
        Kind::Zip => {
            let mut file = File::open(path).map_err(|e| tr_fmt!("无法打开压缩包: {e}", e = e))?;
            let index = Rc::new(zip::parse(&mut file)?);
            if let Some(stamp) = stamp {
                LAST.with(|slot| {
                    *slot.borrow_mut() = Some(Open {
                        path: path.to_path_buf(),
                        stamp,
                        index: index.clone(),
                    });
                });
            }
            Ok(Index::Zip(index))
        }
        #[cfg(feature = "rar")]
        Kind::Rar => Ok(Index::Rar(rar::open_cached(path, stamp)?)),
        #[cfg(feature = "sevenz")]
        Kind::SevenZ => {
            let opened = sevenz::open(path, is_image_entry)?;
            Ok(Index::Seq(seq::remember(path, stamp, opened)))
        }
        Kind::Tar => {
            let opened = tar::open(path, is_image_entry)?;
            Ok(Index::Seq(seq::remember(path, stamp, opened)))
        }
    }
}

/// 缓存里已有的目录（路径和指纹都对得上才算）。
fn cached(path: &Path, stamp: Option<Stamp>) -> Option<Index> {
    let now = stamp?;
    let zip = LAST.with(|slot| {
        let slot = slot.borrow();
        let open = slot.as_ref()?;
        (open.path == path && open.stamp == now).then(|| open.index.clone())
    });
    if let Some(index) = zip {
        return Some(Index::Zip(index));
    }
    #[cfg(feature = "rar")]
    if let Some(opened) = rar::cached(path, stamp) {
        return Some(Index::Rar(opened));
    }
    seq::cached(path, stamp).map(Index::Seq)
}

#[cfg(test)]
mod tests {
    use super::testkit::{build, Item, Options, TempFile};
    use super::*;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn archives_are_recognised_by_extension_case_insensitively() {
        assert!(is_archive(Path::new("a/B.ZIP")) && is_archive(Path::new("x.cbz")));
        assert!(!is_archive(Path::new("x.png")) && !is_archive(Path::new("zip")));
        #[cfg(feature = "rar")]
        assert!(is_archive(Path::new("c/D.RAR")) && is_archive(Path::new("x.cbr")));
    }

    #[test]
    fn tar_names_are_recognised_including_the_double_extensions() {
        for yes in [
            "a.tar",
            "A.TAR",
            "x.cbt",
            "y.tgz",
            "backup.tar.gz",
            "BACKUP.TAR.GZ",
            "a.b.tar.gz",
            "x.txz",
            "x.tar.xz",
            "x.tzst",
            "x.tar.zst",
            // 暂不支持的压缩方式也要认出来，打开时才能说清楚为什么不行
            "x.tar.bz2",
            "x.tbz2",
        ] {
            assert!(is_archive(Path::new(yes)), "{yes}");
            assert_eq!(by_extension(Path::new(yes)), Kind::Tar, "{yes}");
        }
        for no in [
            ".tar",
            "tar",
            "x.gz",
            "x.xz",
            "x.tar.png",
            "tar.gz",
            ".tar.gz",
            "x.tarx",
        ] {
            assert!(!is_archive(Path::new(no)), "{no}");
        }
        // 点之前不是字符边界的名字不能让它 panic
        assert!(!is_archive(Path::new("图.z")));
        assert!(!is_archive(Path::new("图图")));
    }

    #[cfg(feature = "sevenz")]
    #[test]
    fn seven_zip_names_are_recognised() {
        for yes in ["a.7z", "A.7Z", "x.cb7"] {
            assert!(is_archive(Path::new(yes)), "{yes}");
            assert_eq!(by_extension(Path::new(yes)), Kind::SevenZ, "{yes}");
        }
        assert!(!is_archive(Path::new("7z")) && !is_archive(Path::new(".7z")));
        assert!(archive_exts().any(|e| e == "7z") && archive_exts().any(|e| e == "tar.gz"));
    }

    #[test]
    fn tar_and_compressed_tar_are_recognised_by_content() {
        let block = testkit::tar_block("a.png", 0, b'0');
        assert_eq!(sniff(&block), Some(Kind::Tar));
        assert_eq!(sniff(&[0x1F, 0x8B, 8, 0]), Some(Kind::Tar));
        assert_eq!(
            sniff(&[0xFD, b'7', b'z', b'X', b'Z', 0, 0, 4]),
            Some(Kind::Tar)
        );
        assert_eq!(sniff(b"BZh91AY&SY"), Some(Kind::Tar));
        assert_eq!(sniff(&[0x28, 0xB5, 0x2F, 0xFD, 0]), Some(Kind::Tar));
        // 头的校验和不对就不是 TAR；不满一块的也认不出来（交给扩展名）
        let mut bad = block.clone();
        bad[0] ^= 1;
        assert_eq!(sniff(&bad), None);
        assert_eq!(sniff(&block[..300]), None);
        #[cfg(feature = "sevenz")]
        assert_eq!(
            sniff(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C, 0, 4]),
            Some(Kind::SevenZ)
        );
    }

    #[cfg(feature = "sevenz")]
    #[test]
    fn seven_zip_and_tar_open_by_content_whatever_the_extension() {
        const SEVEN_ZIP: &[u8] = include_bytes!("testdata/7z-lzma2.7z");
        const TAR: &[u8] = include_bytes!("testdata/tar-gnu.tar");
        const TAR_GZ: &[u8] = include_bytes!("testdata/tar-gnu.tar.gz");
        let mut want: Vec<String> = testkit::fixture_images(true)
            .into_iter()
            .map(|(name, ..)| name)
            .collect();
        want.sort_by(|a, b| natural_cmp(a, b));
        for (name, bytes) in [
            ("really-7z.zip", SEVEN_ZIP),
            ("really-7z.cbr", SEVEN_ZIP),
            ("really-7z.tar", SEVEN_ZIP),
            ("really-tar.7z", TAR),
            ("really-tar.cbz", TAR),
            ("really-tar.tar.gz", TAR),
            ("really-tgz.7z", TAR_GZ),
            ("really-tgz.zip", TAR_GZ),
            ("no-extension", TAR_GZ),
        ] {
            let file = TempFile::new(name, bytes);
            let listed = list_images(file.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(listed, want, "{name}");
            // 读、量大小，走的是同一套接口
            let first = &listed[0];
            let data = read(file.path(), first).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                entry_size(file.path(), first),
                Some(data.len() as u64),
                "{name}"
            );
            assert_eq!(&data[..2], b"BM", "{name}");
        }
    }

    #[cfg(feature = "zstd")]
    #[test]
    fn a_zstd_tar_opens_by_content_whatever_the_extension() {
        const TAR_ZST: &[u8] = include_bytes!("testdata/tar-gnu.tar.zst");
        let mut want: Vec<String> = testkit::fixture_images(true)
            .into_iter()
            .map(|(name, ..)| name)
            .collect();
        want.sort_by(|a, b| natural_cmp(a, b));
        for name in [
            "really-tzst.zip",
            "really-tzst.cbr",
            "really-tzst.tar",
            "really-tzst.tar.gz",
            "really-tzst.tzst",
            "no-extension",
        ] {
            let file = TempFile::new(name, TAR_ZST);
            let listed = list_images(file.path()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(listed, want, "{name}");
            let data = read(file.path(), &listed[0]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(&data[..2], b"BM", "{name}");
        }
    }

    #[cfg(feature = "sevenz")]
    #[test]
    fn a_rewritten_seven_zip_or_tar_is_not_served_from_the_stale_listing() {
        const SIX_IMAGES: &[u8] = include_bytes!("testdata/7z-lzma2.7z");
        const TWO_IMAGES: &[u8] = include_bytes!("testdata/7z-empty.7z");
        let file = TempFile::new("stale.7z", SIX_IMAGES);
        assert_eq!(list_images(file.path()).unwrap().len(), 6);
        assert!(read(file.path(), "p1.bmp").is_ok());
        file.rewrite(TWO_IMAGES);
        assert_eq!(
            list_images(file.path()).unwrap(),
            ["real.bmp", "sub/second.bmp"]
        );
        assert!(read(file.path(), "p1.bmp").unwrap_err().contains("找不到"));
        assert!(read(file.path(), "real.bmp").is_ok());

        // TAR：换成别的内容
        let one = testkit::tar(&[("old.png", b'0', b"1")]);
        let two = testkit::tar(&[("new.png", b'0', b"22"), ("new2.png", b'0', b"3")]);
        let tar = TempFile::new("stale.tar", &one);
        assert_eq!(list_images(tar.path()).unwrap(), ["old.png"]);
        tar.rewrite(&two);
        assert_eq!(list_images(tar.path()).unwrap(), ["new.png", "new2.png"]);
        assert_eq!(read(tar.path(), "new.png").unwrap(), b"22");
    }

    #[test]
    fn a_tar_without_images_and_unsupported_compressions_report_readable_errors() {
        let only_text = TempFile::new("text.tar", &testkit::tar(&[("a.txt", b'0', b"x")]));
        assert!(list_images(only_text.path())
            .unwrap_err()
            .contains("没有可显示的图像"));
        let bz = TempFile::new("a.tar.bz2", b"BZh91AY&SY....");
        assert!(list_images(bz.path()).unwrap_err().contains("bzip2"));
        let fake = TempFile::new("fake.tar", b"definitely not a tar archive, just text");
        assert!(list_images(fake.path())
            .unwrap_err()
            .contains("不是有效的 TAR"));
    }

    #[test]
    fn release_idle_lets_go_of_the_archive_file_but_reading_carries_on() {
        let bytes = testkit::tar(&[("a.png", b'0', &[1u8; 4000]), ("b.png", b'0', &[2u8; 4000])]);
        let file = TempFile::new("idle.tar.gz", &testkit::gzip(&bytes));
        assert_eq!(read(file.path(), "a.png").unwrap(), [1u8; 4000]);
        release_idle();
        assert_eq!(read(file.path(), "b.png").unwrap(), [2u8; 4000]);
        release_idle();
        release_idle();
        assert_eq!(read(file.path(), "a.png").unwrap(), [1u8; 4000]);
    }

    #[test]
    fn image_entries_skip_directories_resource_forks_and_non_images() {
        for ok in ["a.png", "dir/b.JPG", "c d/e.jpeg", ".hidden/x.png"] {
            assert!(is_image_entry(ok), "{ok}");
        }
        for bad in [
            "readme.txt",
            "noext",
            "dir/",
            "__MACOSX/a.png",
            "x/__MACOSX/a.png",
            "dir/._a.png",
            "._a.png",
            ".png",
        ] {
            assert!(!is_image_entry(bad), "{bad}");
        }
    }

    #[test]
    fn list_images_sorts_naturally_and_reports_empty_archives() {
        let zip = build(
            &[
                Item::stored("ch2/p10.png", b"x"),
                Item::stored("ch2/p2.png", b"x"),
                Item::stored("ch10/p1.png", b"x"),
                Item::stored("ch2/notes.txt", b"x"),
                Item::stored("__MACOSX/ch2/._p2.png", b"x"),
                Item::stored("ch1/p1.png", b"x"),
            ],
            &Options::default(),
        );
        let z = TempFile::new("sort.zip", &zip);
        assert_eq!(
            list_images(z.path()).unwrap(),
            ["ch1/p1.png", "ch2/p2.png", "ch2/p10.png", "ch10/p1.png"]
        );

        let empty = TempFile::new(
            "empty.zip",
            &build(&[Item::stored("a.txt", b"x")], &Options::default()),
        );
        assert!(list_images(empty.path())
            .unwrap_err()
            .contains("没有可显示的图像"));
    }

    #[test]
    fn read_returns_entry_bytes_and_reports_missing_names() {
        let zip = build(
            &[
                Item::deflated("a.png", b"AAAAAAAAAAAAAAAAAAAA"),
                Item::stored("b.png", b"B"),
            ],
            &Options::default(),
        );
        let z = TempFile::new("read.zip", &zip);
        assert_eq!(read(z.path(), "a.png").unwrap(), b"AAAAAAAAAAAAAAAAAAAA");
        assert_eq!(read(z.path(), "b.png").unwrap(), b"B");
        assert!(read(z.path(), "c.png").unwrap_err().contains("找不到"));
        assert!(read(&z.path().with_extension("missing"), "a.png").is_err());
    }

    #[test]
    fn the_listing_and_the_reads_speak_english_when_asked_to() {
        with_lang(Lang::En, || {
            let nothing = TempFile::new(
                "english-no-images.zip",
                &build(&[Item::stored("a.txt", b"x")], &Options::default()),
            );
            assert_eq!(
                list_images(nothing.path()).unwrap_err(),
                "There are no images to show in the archive"
            );
            let one = TempFile::new(
                "english-one-image.zip",
                &build(&[Item::stored("b.png", b"B")], &Options::default()),
            );
            assert_eq!(
                read(one.path(), "c.png").unwrap_err(),
                "Cannot find c.png in the archive"
            );
        });
    }

    #[test]
    fn a_rewritten_archive_is_not_served_from_the_stale_directory() {
        let first = build(&[Item::stored("old.png", b"1")], &Options::default());
        let z = TempFile::new("stale.zip", &first);
        assert_eq!(list_images(z.path()).unwrap(), ["old.png"]);
        // 内容长度变了，指纹随之变化（修改时间精度各系统不同，长度更可靠）
        let second = build(
            &[
                Item::stored("new.png", b"22"),
                Item::stored("new2.png", b"3"),
            ],
            &Options::default(),
        );
        z.rewrite(&second);
        assert_eq!(list_images(z.path()).unwrap(), ["new.png", "new2.png"]);
    }

    #[test]
    fn entry_size_is_the_uncompressed_size() {
        let zip = build(
            &[
                Item::deflated("a.png", &[9u8; 3000]),
                Item::stored("b.png", b"BB"),
            ],
            &Options::default(),
        );
        let z = TempFile::new("size.zip", &zip);
        assert_eq!(entry_size(z.path(), "a.png"), Some(3000));
        assert_eq!(entry_size(z.path(), "b.png"), Some(2));
        assert_eq!(entry_size(z.path(), "c.png"), None);
        assert_eq!(
            entry_size(&z.path().with_extension("missing"), "a.png"),
            None
        );
    }

    #[test]
    fn non_zip_files_report_a_readable_error() {
        let z = TempFile::new("fake.zip", b"definitely not a zip archive, just text");
        assert!(list_images(z.path())
            .unwrap_err()
            .starts_with("不是有效的 ZIP 文件"));
    }

    #[test]
    fn the_format_comes_from_the_signature_before_the_extension() {
        assert_eq!(sniff(b"PK\x03\x04rest"), Some(Kind::Zip));
        assert_eq!(sniff(b"PK\x05\x06"), Some(Kind::Zip));
        assert_eq!(sniff(b"plain text"), None);
        assert_eq!(sniff(b""), None);
        assert_eq!(by_extension(Path::new("a.zip")), Kind::Zip);
        assert_eq!(by_extension(Path::new("noext")), Kind::Zip);
    }

    #[cfg(feature = "rar")]
    mod rar_archives {
        use super::super::testkit::rar5;
        use super::*;

        #[test]
        fn rar_signatures_and_extensions_are_recognised() {
            assert_eq!(sniff(b"Rar!\x1a\x07\x00"), Some(Kind::Rar));
            assert_eq!(sniff(b"Rar!\x1a\x07\x01\x00"), Some(Kind::Rar));
            assert_eq!(by_extension(Path::new("a.RAR")), Kind::Rar);
            assert_eq!(by_extension(Path::new("a.cbr")), Kind::Rar);
        }

        #[test]
        fn rar_archives_list_sort_read_and_size_like_zip_ones() {
            let bytes = rar5(&[
                ("ch2/p10.png", b"ten"),
                ("ch2/p2.png", b"two!"),
                ("ch10/p1.png", b"x"),
                ("ch2/notes.txt", b"x"),
                ("ch1/p1.png", b"one"),
            ]);
            let file = TempFile::new("sort.cbr", &bytes);
            assert_eq!(
                list_images(file.path()).unwrap(),
                ["ch1/p1.png", "ch2/p2.png", "ch2/p10.png", "ch10/p1.png"]
            );
            assert_eq!(read(file.path(), "ch2/p2.png").unwrap(), b"two!");
            assert_eq!(entry_size(file.path(), "ch2/p10.png"), Some(3));
            assert_eq!(entry_size(file.path(), "nope.png"), None);
            assert!(read(file.path(), "nope.png")
                .unwrap_err()
                .contains("找不到"));
        }

        #[test]
        fn a_rar_without_images_and_a_fake_rar_report_readable_errors() {
            let only_text = TempFile::new("text.rar", &rar5(&[("a.txt", b"x")]));
            assert!(list_images(only_text.path())
                .unwrap_err()
                .contains("没有可显示的图像"));
            let fake = TempFile::new("fake.rar", b"definitely not a rar archive, just text");
            assert!(list_images(fake.path())
                .unwrap_err()
                .contains("不是有效的 RAR"));
        }

        #[test]
        fn the_content_decides_not_the_extension() {
            // .cbr 里其实是 ZIP；.cbz 里其实是 RAR
            let zip = build(&[Item::stored("a.png", b"zip")], &Options::default());
            let zipped = TempFile::new("really-zip.cbr", &zip);
            assert_eq!(list_images(zipped.path()).unwrap(), ["a.png"]);
            assert_eq!(read(zipped.path(), "a.png").unwrap(), b"zip");

            let rarred = TempFile::new("really-rar.cbz", &rar5(&[("b.png", b"rar")]));
            assert_eq!(list_images(rarred.path()).unwrap(), ["b.png"]);
            assert_eq!(read(rarred.path(), "b.png").unwrap(), b"rar");
        }

        #[test]
        fn a_rewritten_rar_is_not_served_from_the_stale_directory() {
            let file = TempFile::new("stale.rar", &rar5(&[("old.png", b"1")]));
            assert_eq!(list_images(file.path()).unwrap(), ["old.png"]);
            file.rewrite(&rar5(&[("new.png", b"22"), ("new2.png", b"3")]));
            assert_eq!(list_images(file.path()).unwrap(), ["new.png", "new2.png"]);
            assert_eq!(read(file.path(), "new.png").unwrap(), b"22");
        }
    }
}
