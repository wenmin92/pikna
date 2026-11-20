//! 压缩包里的图像：列出条目、读取条目。
//!
//! 内置 ZIP / CBZ（自写的读取器）与 RAR / CBR（`vendor/rar-codec`）；7z、TAR 等之后接入同一组接口。

mod names;
#[cfg(feature = "rar")]
mod rar;
#[cfg(test)]
pub(crate) mod testkit;
mod zip;

use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
#[cfg(feature = "rar")]
use std::sync::Arc;
use std::time::SystemTime;

use crate::codec;
use crate::folder::natural_cmp;

#[cfg(feature = "rar")]
const EXTS: &[&str] = &["zip", "cbz", "rar", "cbr"];
#[cfg(not(feature = "rar"))]
const EXTS: &[&str] = &["zip", "cbz"];

/// 能当作压缩包打开的扩展名（小写）。
pub fn archive_exts() -> impl Iterator<Item = &'static str> {
    EXTS.iter().copied()
}

/// 按扩展名判断是不是压缩包。
pub fn is_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// 压缩包里所有图像条目的名字，按路径自然排序。没有图像时报错。
pub fn list_images(path: &Path) -> Result<Vec<String>, String> {
    let mut names = index_of(path)?.image_names();
    names.sort_by(|a, b| natural_cmp(a, b));
    names.dedup();
    if names.is_empty() {
        return Err("压缩包里没有可显示的图像".into());
    }
    Ok(names)
}

/// 读出一个条目的全部内容。
pub fn read(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    match index_of(path)? {
        Index::Zip(index) => {
            let entry = index
                .find(name)
                .ok_or_else(|| format!("压缩包里找不到 {name}"))?;
            let mut file = File::open(path).map_err(|e| format!("无法打开压缩包: {e}"))?;
            zip::read_entry(&mut file, entry)
        }
        #[cfg(feature = "rar")]
        Index::Rar(opened) => opened.read(name),
    }
}

/// 条目解压后的大小；压缩包打不开、没有这个条目或头里没写大小时为 `None`。
pub fn entry_size(path: &Path, name: &str) -> Option<u64> {
    match index_of(path).ok()? {
        Index::Zip(index) => index.find(name).map(zip::Entry::size),
        #[cfg(feature = "rar")]
        Index::Rar(opened) => opened.size_of(name),
    }
}

/// 后台线程闲下来了：放掉压缩包解码器占着的文件映射，免得文件在查看期间删不掉、写不了。
pub fn release_idle() {
    #[cfg(feature = "rar")]
    rar::release_idle();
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
}

/// 认格式：先看文件开头的签名（“.cbr 其实是 ZIP”“.cbz 其实是 RAR”都很常见），认不出再按扩展名，
/// 再认不出就当 ZIP，让它报“不是有效的 ZIP 文件”。
fn kind_of(path: &Path) -> Kind {
    let mut head = [0u8; 8];
    let got = File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    sniff(&head[..got]).unwrap_or_else(|| by_extension(path))
}

fn sniff(head: &[u8]) -> Option<Kind> {
    #[cfg(feature = "rar")]
    if head.starts_with(b"Rar!\x1a\x07") {
        return Some(Kind::Rar);
    }
    head.starts_with(b"PK").then_some(Kind::Zip)
}

fn by_extension(path: &Path) -> Kind {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        #[cfg(feature = "rar")]
        "rar" | "cbr" => Kind::Rar,
        _ => Kind::Zip,
    }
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
            let mut file = File::open(path).map_err(|e| format!("无法打开压缩包: {e}"))?;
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
    None
}

#[cfg(test)]
mod tests {
    use super::testkit::{build, Item, Options, TempFile};
    use super::*;

    #[test]
    fn archives_are_recognised_by_extension_case_insensitively() {
        assert!(is_archive(Path::new("a/B.ZIP")) && is_archive(Path::new("x.cbz")));
        assert!(!is_archive(Path::new("x.png")) && !is_archive(Path::new("zip")));
        #[cfg(feature = "rar")]
        assert!(is_archive(Path::new("c/D.RAR")) && is_archive(Path::new("x.cbr")));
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
