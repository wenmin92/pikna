//! 一张图像从哪里来：磁盘上的文件、压缩包里的一个条目、剪贴板里粘贴来的一幅图，或文档的某一页。
//!
//! 加载、缓存与预读都以它为键，所以压缩包里的图像、粘贴来的图、文档的各页和普通文件走同一套流程。

use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::archive;
use crate::codec::{self, Decoded};
use crate::i18n::{n_, tr, tr_fmt, Msg};

/// 粘贴来的图在界面上叫什么：窗口标题里、另存为预填的文件名里都用它。
const PASTED_NAME: Msg = n_("剪贴板图像");

/// 剪贴板里粘贴来的一幅图：没有文件，编码后的字节就存在这里，解码时才展开
/// （缓存把它挤出去之后再要，照样解得出来）。
///
/// 每次粘贴都是一个新的来源（认编号，不比字节）：连粘两次同一张图，就是两张。
#[derive(Clone)]
pub struct Pasted {
    serial: u64,
    data: Arc<Vec<u8>>,
    /// 解码器凭它认格式（`png`、`bmp`……）；不是给用户看的扩展名。
    format: &'static str,
}

impl Pasted {
    /// `data` 是编码后的图像字节，`format` 是解码器认格式用的扩展名。
    pub fn new(data: Vec<u8>, format: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            data: Arc::new(data),
            format,
        }
    }
}

impl PartialEq for Pasted {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial
    }
}

impl Eq for Pasted {}

impl Hash for Pasted {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.serial.hash(state);
    }
}

/// 字节动辄几十 MB，调试输出里不列它们。
impl fmt::Debug for Pasted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pasted")
            .field("serial", &self.serial)
            .field("bytes", &self.data.len())
            .field("format", &self.format)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    File(PathBuf),
    /// `name` 是条目在压缩包里的路径（以 `/` 分隔，已转成显示用的 UTF-8）。
    Entry {
        archive: PathBuf,
        name: String,
    },
    /// 从剪贴板粘贴来的图：没有文件，也没有同一个文件夹里的邻居。
    Pasted(Pasted),
    /// 文档（PDF、AI、多页 TIFF）的第 `page` 页（从 0 数起），翻页时按页要、按页缓存。`of` 是文档本身，不会又是一个 `Page`。
    /// 看图时只有第一页以外的页才用它：第一页就是文档自己（见 [`Source::page`]）；
    /// 批量转换连第一页也走它（见 [`Source::only_page`]）。
    Page {
        of: Box<Source>,
        page: usize,
    },
}

impl Source {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Source::File(path.into())
    }

    /// 文档的第 `page` 页（从 0 数起）：第一页就是文档自己，缓存与预读都认同一个键；别的页另有一个键。
    /// 传进来的若已经是某一页，按它所属的文档算。
    pub fn page(&self, page: usize) -> Source {
        if page == 0 {
            self.document().clone()
        } else {
            self.only_page(page)
        }
    }

    /// 同 [`Source::page`]，但第一页也单独算一个来源：解码时只取这一页，不把整个文档载入
    /// （多页 TIFF 平时一次载入各页，并把画布统一成最大的那页；这里是这一页自己的大小）。批量转换按页转时用。
    pub fn only_page(&self, page: usize) -> Source {
        Source::Page {
            of: Box::new(self.document().clone()),
            page,
        }
    }

    /// 这个来源所属的文档：页回到它的文档，别的就是自己。
    pub fn document(&self) -> &Source {
        match self {
            Source::Page { of, .. } => of,
            other => other,
        }
    }

    /// 这是文档的第几页（从 0 数起）；不是页就是第一页。
    pub fn page_index(&self) -> usize {
        match self {
            Source::Page { page, .. } => *page,
            _ => 0,
        }
    }

    /// 磁盘上真正的那个文件：普通文件本身，或条目所在的压缩包；粘贴来的图没有文件；页算文档的。
    pub fn container(&self) -> Option<&Path> {
        match self {
            Source::File(p) => Some(p),
            Source::Entry { archive, .. } => Some(archive),
            Source::Pasted(_) => None,
            Source::Page { of, .. } => of.container(),
        }
    }

    /// 给人看的名字：文件名；压缩包里的条目是“压缩包名 › 条目路径”。
    pub fn label(&self) -> String {
        match self {
            Source::File(p) => file_name(p),
            Source::Entry { archive, name } => format!("{} › {}", file_name(archive), name),
            Source::Pasted(_) => PASTED_NAME.to_string(),
            Source::Page { of, page } => tr_fmt!("{} 第 {} 页", of.label(), page + 1),
        }
    }

    /// 文件名（压缩包条目取路径的最后一段）；页在文档名的主名后面加页码（`文档-3.pdf`），
    /// 另存为时起名、认扩展名都用它，画廊里缩略图下面的名字也是它（格子窄，写不下“压缩包名 › 条目路径”）。
    pub fn base_name(&self) -> String {
        match self {
            Source::File(p) => file_name(p),
            Source::Entry { name, .. } => name.rsplit('/').next().unwrap_or(name).to_string(),
            Source::Pasted(_) => PASTED_NAME.to_string(),
            Source::Page { of, page } => {
                let name = of.base_name();
                let path = Path::new(&name);
                match (path.file_stem(), path.extension()) {
                    (Some(stem), Some(ext)) => format!(
                        "{}-{}.{}",
                        stem.to_string_lossy(),
                        page + 1,
                        ext.to_string_lossy()
                    ),
                    _ => format!("{name}-{}", page + 1),
                }
            }
        }
    }

    /// 不含目录与扩展名的名字，另存为时拿来起名。
    pub fn stem(&self) -> String {
        let name = self.base_name();
        Path::new(&name)
            .file_stem()
            .map_or_else(|| name.clone(), |s| s.to_string_lossy().into_owned())
    }

    /// 小写的扩展名（不含点）；没有扩展名为 `None`。
    pub fn ext(&self) -> Option<String> {
        Path::new(&self.base_name())
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
    }

    /// 解码前占用的字节数：文件的大小，或条目解压后的大小；取不到为 `None`。
    /// 粘贴来的图没有“文件大小”（剪贴板里的字节只是它的临时样子），也是 `None`。
    pub fn byte_len(&self) -> Option<u64> {
        match self {
            Source::File(p) => std::fs::metadata(p).ok().map(|m| m.len()),
            Source::Entry { archive, name } => archive::entry_size(archive, name),
            Source::Pasted(_) => None,
            Source::Page { of, .. } => of.byte_len(),
        }
    }

    /// 是不是磁盘上的这个文件本身（压缩包里的条目不算）。
    pub fn is_file(&self, path: &Path) -> bool {
        matches!(self, Source::File(own) if same_file(own, path))
    }

    /// 读出原始字节，不解码。压缩包里的条目先整个解压到内存。
    pub fn read(&self) -> Result<Vec<u8>, String> {
        match self {
            Source::File(path) => std::fs::read(path).map_err(|e| tr_fmt!("读取失败: {e}", e = e)),
            Source::Entry { archive, name } => archive::read(archive, name),
            Source::Pasted(pasted) => Ok(pasted.data.to_vec()),
            Source::Page { of, .. } => of.read(),
        }
    }

    /// 文档一共几页：PDF、AI、多页 TIFF 与 DCX 有页，别的图像算 1 页（不读文件）。
    /// 页与文档数的是同一个数；数不出来（文件坏了、设了打开密码的 PDF……）是 `Err`，附原因。
    pub fn page_count(&self) -> Result<usize, String> {
        let doc = self.document();
        match doc {
            Source::File(path) => codec::page_count(path),
            Source::Entry { archive, name } => {
                // 先看扩展名：不是分页的格式，就不必把条目解压出来
                if !doc.ext().as_deref().is_some_and(codec::is_paged_ext) {
                    return Ok(1);
                }
                codec::page_count_bytes(&archive::read(archive, name)?, name)
            }
            Source::Pasted(_) | Source::Page { .. } => Ok(1),
        }
    }

    /// 读出并解码。压缩包里的条目先整个解压到内存。
    pub fn decode(&self) -> Result<Decoded, String> {
        match self {
            Source::File(path) => codec::load(path),
            Source::Entry { archive, name } => {
                let data = archive::read(archive, name)?;
                codec::load_bytes(&data, name)
            }
            Source::Pasted(pasted) => {
                let mut decoded =
                    codec::load_bytes(&pasted.data, &format!("clipboard.{}", pasted.format))?;
                // 剪贴板里的字节只是搬运用的样子（Windows 上的位图常是 BMP），并不是这张图的格式：
                // 标成“BMP”会让人以为它本来是个 BMP 文件，所以不标，只写尺寸
                decoded.format = "";
                Ok(decoded)
            }
            Source::Page { of, page } => match &**of {
                Source::File(path) => codec::load_page(path, *page),
                Source::Entry { archive, name } => {
                    let data = archive::read(archive, name)?;
                    codec::load_bytes_page(&data, name, *page)
                }
                Source::Pasted(_) | Source::Page { .. } => Err(tr("这不是分页的文档").into()),
            },
        }
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 两个路径指向的是不是同一个文件：都解得开就比解开后的样子，解不开（文件不在了）就比写法。
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// 字节数的易读写法：`812 B`、`9.4 KB`、`842 KB`、`3.2 MB`（按 1024 进位，和资源管理器一致）。
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    // 一直除到小于 1000：这样 1023.9 KB 会进成 “1.0 MB”，不会写成 “1024 KB”
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::testkit::{build, Item, Options};
    use crate::i18n::{with_lang, Lang};

    fn entry(archive: &str, name: &str) -> Source {
        Source::Entry {
            archive: archive.into(),
            name: name.into(),
        }
    }

    #[test]
    fn files_and_entries_with_the_same_name_are_different_keys() {
        let f = Source::file("a.zip");
        let e = entry("a.zip", "a.zip");
        assert_ne!(f, e);
        assert_eq!(entry("a.zip", "x.png"), entry("a.zip", "x.png"));
        assert_ne!(entry("a.zip", "x.png"), entry("b.zip", "x.png"));
        assert_ne!(entry("a.zip", "x.png"), entry("a.zip", "y/x.png"));
    }

    #[test]
    fn label_names_the_archive_for_entries() {
        assert_eq!(Source::file("dir/sub/pic.JPG").label(), "pic.JPG");
        assert_eq!(
            entry("x/c.zip", "ch1/p01.png").label(),
            "c.zip › ch1/p01.png"
        );
        assert_eq!(entry("c.zip", "p01.png").label(), "c.zip › p01.png");
    }

    #[test]
    fn human_sizes_use_binary_units_with_sensible_precision() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(812), "812 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(9626), "9.4 KB");
        assert_eq!(human_size(842 * 1024), "842 KB");
        assert_eq!(human_size(3_355_443), "3.2 MB");
        assert_eq!(human_size(180 << 20), "180 MB");
        assert_eq!(human_size(5 << 30), "5.0 GB");
        // 太大也不会越过最大单位
        assert_eq!(human_size(u64::MAX).split(' ').next_back(), Some("GB"));
    }

    #[test]
    fn stem_and_ext_look_at_the_last_path_component() {
        let f = Source::file("dir/sub/Holiday.2024.JPG");
        assert_eq!(f.stem(), "Holiday.2024");
        assert_eq!(f.ext().as_deref(), Some("jpg"));
        let e = entry("x/c.zip", "ch1/p01.png");
        assert_eq!(e.stem(), "p01", "条目取路径最后一段，不带压缩包名");
        assert_eq!(e.ext().as_deref(), Some("png"));
        let bare = Source::file("dir/README");
        assert_eq!(bare.stem(), "README");
        assert_eq!(bare.ext(), None);
        let dot = Source::file("dir/.hidden");
        assert_eq!(dot.stem(), ".hidden");
        assert_eq!(dot.ext(), None);
    }

    #[test]
    fn a_source_knows_whether_it_is_a_given_file() {
        let dir = std::env::temp_dir().join(format!("pikna-source-isfile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        let src = Source::file(&file);
        assert!(src.is_file(&file));
        // 同一个文件的另一种写法也算
        assert!(src.is_file(&dir.join(".").join("a.jpg")));
        assert!(!src.is_file(&dir.join("b.jpg")));
        // 压缩包里的条目不是磁盘上的那个文件，哪怕压缩包路径一样
        assert!(!entry(file.to_str().unwrap(), "a.jpg").is_file(&file));
        // 文件已经不在：解不开路径，只能比写法
        std::fs::remove_file(&file).unwrap();
        assert!(src.is_file(&file));
        assert!(!src.is_file(&dir.join("b.jpg")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_is_a_source_of_its_own_except_the_first_which_is_the_document() {
        let doc = Source::file("dir/book.pdf");
        assert_eq!(doc.page(0), doc, "第一页就是文档自己：缓存与预读认同一个键");
        let third = doc.page(2);
        assert_ne!(third, doc);
        assert_eq!(third, doc.page(2));
        assert_ne!(third, doc.page(3));
        assert_eq!((third.page_index(), doc.page_index()), (2, 0));
        assert_eq!(third.document(), &doc);
        assert_eq!(doc.document(), &doc);
        // 从某一页再要页，算的还是同一份文档的页，不会套上一层又一层
        assert_eq!(third.page(4), doc.page(4));
        assert_eq!(third.page(0), doc);
        // 缓存与加载队列拿它当键
        let keys: std::collections::HashSet<Source> =
            [doc.clone(), doc.page(1), doc.page(1), doc.page(2)].into();
        assert_eq!(keys.len(), 3);
    }

    #[test]
    fn a_page_asked_for_alone_is_a_source_even_for_the_first_page() {
        let doc = Source::file("dir/book.pdf");
        let first = doc.only_page(0);
        assert_ne!(first, doc, "解码时只取这一页：和整个文档不是同一个键");
        assert_eq!(first.page_index(), 0);
        assert_eq!(first.document(), &doc);
        assert_eq!(first.label(), "book.pdf 第 1 页");
        assert_eq!(first.stem(), "book-1");
        // 从某一页再要，算的还是同一份文档的页
        assert_eq!(doc.page(3).only_page(0), first);
        assert_eq!(doc.only_page(3), doc.page(3));
        // 看图时的写法：第一页回到文档自己
        assert_eq!(first.page(0), doc);
    }

    #[test]
    fn the_page_count_comes_from_documents_and_every_other_picture_is_one_page() {
        let dir = std::env::temp_dir().join(format!("pikna-source-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tif = include_bytes!("../tests/fixtures/pages3.tif");
        std::fs::write(dir.join("scan.tif"), tif).unwrap();
        std::fs::write(
            dir.join("single.tif"),
            include_bytes!("../tests/fixtures/lzw.tif"),
        )
        .unwrap();
        std::fs::write(dir.join("broken.tif"), b"II*\0not really").unwrap();
        let zip = dir.join("pack.zip");
        std::fs::write(
            &zip,
            build(
                &[
                    Item::deflated("docs/scan.tif", tif),
                    Item::deflated("a.png", &[1u8; 10]),
                ],
                &Options::default(),
            ),
        )
        .unwrap();
        let in_zip = |name: &str| entry(zip.to_str().unwrap(), name);

        // 不分页的格式连文件都不读：不在也算 1 页
        assert_eq!(Source::file(dir.join("missing.png")).page_count(), Ok(1));
        assert_eq!(Source::file(dir.join("missing.JPG")).page_count(), Ok(1));
        assert_eq!(in_zip("ghost.png").page_count(), Ok(1));
        assert_eq!(in_zip("a.png").page_count(), Ok(1));
        // 分页的格式要读，读不到、读不懂都说原因
        assert!(Source::file(dir.join("missing.tif")).page_count().is_err());
        assert!(Source::file(dir.join("broken.tif")).page_count().is_err());
        assert!(in_zip("ghost.tif").page_count().is_err());

        assert_eq!(Source::file(dir.join("scan.tif")).page_count(), Ok(3));
        assert_eq!(Source::file(dir.join("single.tif")).page_count(), Ok(1));
        assert_eq!(in_zip("docs/scan.tif").page_count(), Ok(3));
        // 页数的是它所属的文档
        let third = Source::file(dir.join("scan.tif")).page(2);
        assert_eq!(third.page_count(), Ok(3));
        assert_eq!(pasted(b"x").page_count(), Ok(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_borrows_the_name_and_the_file_of_its_document() {
        let packed = entry("x/c.zip", "docs/book.pdf").page(2);
        assert_eq!(packed.label(), "c.zip › docs/book.pdf 第 3 页");
        assert_eq!(
            packed.stem(),
            "book-3",
            "另存为按页起名，一页页存时互不覆盖"
        );
        assert_eq!(packed.ext().as_deref(), Some("pdf"));
        assert_eq!(packed.container(), Some(Path::new("x/c.zip")));
        let file = Source::file("dir/book.pdf").page(11);
        assert_eq!(file.label(), "book.pdf 第 12 页");
        assert_eq!(file.stem(), "book-12");
        assert_eq!(file.container(), Some(Path::new("dir/book.pdf")));
        // 没有扩展名的文档也一样
        assert_eq!(Source::file("dir/README").page(1).stem(), "README-2");
        // 页不是文件本身
        assert!(!file.is_file(Path::new("dir/book.pdf")));
        // 粘贴来的图不是文档，要它的某一页只会得到一句说明，不会出岔子
        let why = pasted(b"x").page(3).decode().err().unwrap();
        assert_eq!(why, "这不是分页的文档");
    }

    #[test]
    fn container_is_the_file_on_disk() {
        assert_eq!(
            Source::file("x/pic.png").container(),
            Some(Path::new("x/pic.png"))
        );
        assert_eq!(
            entry("x/c.zip", "p.png").container(),
            Some(Path::new("x/c.zip"))
        );
        assert_eq!(pasted(b"x").container(), None, "粘贴来的图没有文件");
    }

    fn pasted(data: &[u8]) -> Source {
        Source::Pasted(Pasted::new(data.to_vec(), "png"))
    }

    #[test]
    fn every_paste_is_its_own_source_even_with_the_same_bytes() {
        let (a, b) = (pasted(b"same"), pasted(b"same"));
        assert_ne!(a, b, "连粘两次同一张图是两张：缓存与历史不能把它们混成一张");
        assert_eq!(a, a.clone(), "同一次粘贴的各份拷贝是同一个来源");
        let keys: std::collections::HashSet<Source> = [a.clone(), b, a.clone()].into();
        assert_eq!(keys.len(), 2);
        assert_ne!(a, Source::file("剪贴板图像"), "也不会与同名的文件混淆");
    }

    #[test]
    fn a_pasted_picture_has_a_name_but_no_extension_or_file_size() {
        let p = pasted(b"x");
        assert_eq!(p.label(), "剪贴板图像");
        assert_eq!(p.stem(), "剪贴板图像", "另存为拿它起名");
        assert_eq!(
            p.ext(),
            None,
            "没有扩展名：另存为默认存 PNG，而不是剪贴板里碰巧的 BMP"
        );
        assert_eq!(p.byte_len(), None);
        assert!(!p.is_file(Path::new("剪贴板图像")));
    }

    #[test]
    fn the_names_the_user_sees_read_in_english_too() {
        with_lang(Lang::En, || {
            let p = pasted(b"x");
            assert_eq!(p.label(), "Clipboard image");
            assert_eq!(p.stem(), "Clipboard image", "另存为拿它起名");
            let page = Source::file("docs/book.pdf").page(2);
            assert_eq!(page.label(), "book.pdf page 3");
            assert_eq!(page.base_name(), "book-3.pdf", "文件名不随语言变");
            let missing = Source::file("no-such-dir/missing.png").read().unwrap_err();
            assert!(missing.starts_with("Read failed: "), "{missing}");
            assert_eq!(
                p.page(1).decode().err().unwrap(),
                "This is not a multi-page document"
            );
        });
    }

    #[test]
    fn a_pasted_picture_reads_back_its_bytes_and_decodes_them() {
        let jpeg = include_bytes!("../tests/fixtures/gradient.jpg").to_vec();
        let p = Source::Pasted(Pasted::new(jpeg.clone(), "jpg"));
        assert_eq!(p.read().unwrap(), jpeg);
        let decoded = p.decode().expect("解得开");
        let bmp = &decoded.frames[0].bmp;
        assert_eq!((bmp.w, bmp.h), (16, 8));
        // 搬运用的格式不当成这张图的格式：只写尺寸
        assert_eq!(decoded.format, "");
        assert_eq!(crate::picture::Picture::from_decoded(decoded).info, "16×8");
        // 数据不是图像：报错，不 panic
        let junk = Source::Pasted(Pasted::new(b"not an image".to_vec(), "png"));
        assert!(junk.decode().is_err());
    }

    #[test]
    fn byte_len_is_the_file_size_or_the_unpacked_entry_size() {
        let dir = std::env::temp_dir().join(format!("pikna-source-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("plain.bin");
        std::fs::write(&plain, b"12345").unwrap();
        let zip = dir.join("bytes.zip");
        std::fs::write(
            &zip,
            build(&[Item::deflated("a.png", &[1u8; 777])], &Options::default()),
        )
        .unwrap();

        assert_eq!(Source::file(&plain).byte_len(), Some(5));
        assert_eq!(Source::file(dir.join("missing")).byte_len(), None);
        let in_zip = Source::Entry {
            archive: zip.clone(),
            name: "a.png".into(),
        };
        assert_eq!(in_zip.byte_len(), Some(777), "条目的大小，不是压缩包的大小");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_gives_the_raw_bytes_of_files_and_entries() {
        let dir = std::env::temp_dir().join(format!("pikna-source-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = dir.join("plain.bin");
        std::fs::write(&plain, b"abc").unwrap();
        let zip = dir.join("bytes.zip");
        std::fs::write(
            &zip,
            build(&[Item::deflated("a.png", &[7u8; 50])], &Options::default()),
        )
        .unwrap();

        assert_eq!(Source::file(&plain).read().unwrap(), b"abc");
        let in_zip = Source::Entry {
            archive: zip,
            name: "a.png".into(),
        };
        assert_eq!(in_zip.read().unwrap(), vec![7u8; 50]);
        let missing = Source::file(dir.join("missing")).read().unwrap_err();
        assert!(missing.starts_with("读取失败"), "{missing}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
