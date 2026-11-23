//! 一张图像从哪里来：磁盘上的文件、压缩包里的一个条目，或剪贴板里粘贴来的一幅图。
//!
//! 加载、缓存与预读都以它为键，所以压缩包里的图像、粘贴来的图和普通文件走同一套流程。

use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::archive;
use crate::codec::{self, Decoded};

/// 粘贴来的图在界面上叫什么：窗口标题里、另存为预填的文件名里都用它。
const PASTED_NAME: &str = "剪贴板图像";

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
}

impl Source {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Source::File(path.into())
    }

    /// 磁盘上真正的那个文件：普通文件本身，或条目所在的压缩包；粘贴来的图没有文件。
    pub fn container(&self) -> Option<&Path> {
        match self {
            Source::File(p) => Some(p),
            Source::Entry { archive, .. } => Some(archive),
            Source::Pasted(_) => None,
        }
    }

    /// 给人看的名字：文件名；压缩包里的条目是“压缩包名 › 条目路径”。
    pub fn label(&self) -> String {
        match self {
            Source::File(p) => file_name(p),
            Source::Entry { archive, name } => format!("{} › {}", file_name(archive), name),
            Source::Pasted(_) => PASTED_NAME.to_string(),
        }
    }

    /// 文件名（压缩包条目取路径的最后一段）。
    fn base_name(&self) -> String {
        match self {
            Source::File(p) => file_name(p),
            Source::Entry { name, .. } => name.rsplit('/').next().unwrap_or(name).to_string(),
            Source::Pasted(_) => PASTED_NAME.to_string(),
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
        }
    }

    /// 是不是磁盘上的这个文件本身（压缩包里的条目不算）。
    pub fn is_file(&self, path: &Path) -> bool {
        matches!(self, Source::File(own) if same_file(own, path))
    }

    /// 读出原始字节，不解码。压缩包里的条目先整个解压到内存。
    pub fn read(&self) -> Result<Vec<u8>, String> {
        match self {
            Source::File(path) => std::fs::read(path).map_err(|e| format!("读取失败: {e}")),
            Source::Entry { archive, name } => archive::read(archive, name),
            Source::Pasted(pasted) => Ok(pasted.data.to_vec()),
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
