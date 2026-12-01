//! 压缩包相关测试的共用小工具。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "zstd")]
use ruzstd::encoding::{compress_to_vec, CompressionLevel};

pub use super::zip::testkit::{build, Item, Options};
use crate::i18n::tr;

/// 临时目录里的真实文件，用完连同文件夹一起删。每个文件独占一个文件夹（测试并行跑，
/// 共用文件夹的话收尾时删文件夹会和别的测试撞车），所以文件名随便取。
pub struct TempFile {
    dir: PathBuf,
    path: PathBuf,
}

impl TempFile {
    pub fn new(name: &str, bytes: &[u8]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pikna-archive-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        Self { dir, path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 换掉文件内容（用来模拟压缩包被改写）。
    pub fn rewrite(&self, bytes: &[u8]) {
        fs::write(&self.path, bytes).unwrap();
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// RAR 5 存储压缩包（用 rar-codec 自带的写入器，条目一律只存不压）。
#[cfg(feature = "rar")]
pub fn rar5(items: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = rar_codec::ArchiveBuilder::new();
    for (name, data) in items {
        writer.add_stored(name, data).unwrap();
    }
    writer.finish()
}

/// RAR 4 文件头标志位里测试要用到的几个。
#[cfg(feature = "rar")]
pub mod rar4_flags {
    /// 密码保护。
    pub const PASSWORD: u16 = 0x0004;
    /// 目录：三位字典大小全为 1。
    pub const DIRECTORY: u16 = 0x00E0;
    /// 文件名带 Unicode 编码。
    pub const UNICODE: u16 = 0x0200;
}

/// 手工拼一个 RAR 4.x 压缩包（只存不压）：真实工具现在做不出 RAR 4，
/// 而测试要的恰好是各种奇怪的块。
#[cfg(feature = "rar")]
pub struct Rar4(Vec<u8>);

#[cfg(feature = "rar")]
impl Rar4 {
    const MAIN: u8 = 0x73;
    const FILE: u8 = 0x74;
    const LONG_BLOCK: u16 = 0x8000;

    /// 签名加一个普通的主头。
    pub fn new() -> Self {
        Self::with_main_flags(0)
    }

    pub fn with_main_flags(flags: u16) -> Self {
        let mut bytes = b"Rar!\x1a\x07\x00".to_vec();
        // 主头的正文：两个保留字段，共 6 字节
        bytes.extend(Self::block(Self::MAIN, flags, &[0; 6]));
        Self(bytes)
    }

    /// 加一个文件（或目录）头及其数据。`name` 是原始字节。
    pub fn file(mut self, name: &[u8], flags: u16, data: &[u8]) -> Self {
        let size = u32::try_from(data.len()).unwrap();
        let mut body = Vec::new();
        body.extend(size.to_le_bytes()); // 压缩后大小
        body.extend(size.to_le_bytes()); // 原大小
        body.push(2); // 来源系统：Windows
        body.extend(rar_codec::crc32(data).to_le_bytes());
        body.extend(0u32.to_le_bytes()); // 时间
        body.push(29); // 解压所需版本
        body.push(0x30); // 方法：只存
        body.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        body.extend(0u32.to_le_bytes()); // 属性
        body.extend(name);
        self.0
            .extend(Self::block(Self::FILE, flags | Self::LONG_BLOCK, &body));
        self.0.extend(data);
        self
    }

    /// 加任意类型的块；`data` 紧跟在头后面，长度要和 `body` 开头的 4 字节一致才算合法。
    pub fn block_with_data(mut self, kind: u8, flags: u16, body: &[u8], data: &[u8]) -> Self {
        self.0.extend(Self::block(kind, flags, body));
        self.0.extend(data);
        self
    }

    pub fn finish(self) -> Vec<u8> {
        self.0
    }

    /// 块头：16 位校验（不被读取方检查）、类型、标志、头长度，然后是正文。
    fn block(kind: u8, flags: u16, body: &[u8]) -> Vec<u8> {
        let size = u16::try_from(7 + body.len()).unwrap();
        let mut rest = vec![kind];
        rest.extend(flags.to_le_bytes());
        rest.extend(size.to_le_bytes());
        rest.extend(body);
        let crc = (rar_codec::crc32(&rest) & 0xFFFF) as u16;
        let mut out = crc.to_le_bytes().to_vec();
        out.extend(rest);
        out
    }
}

/// 一个 ustar 头（512 字节）：名字、长度、类型，校验和算好。名字最长 100 字节。
pub fn tar_block(name: &str, size: usize, kind: u8) -> Vec<u8> {
    let name = name.as_bytes();
    assert!(name.len() <= 100, "名字太长，请用 GNU 长名字或 pax");
    let mut block = vec![0u8; 512];
    block[..name.len()].copy_from_slice(name);
    block[100..108].copy_from_slice(b"0000644\0");
    block[108..116].copy_from_slice(b"0000000\0");
    block[116..124].copy_from_slice(b"0000000\0");
    block[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    block[136..148].copy_from_slice(b"00000000000\0");
    block[156] = kind;
    block[257..263].copy_from_slice(b"ustar\0");
    block[263..265].copy_from_slice(b"00");
    refresh_checksum(&mut block);
    block
}

/// 头改过之后重算校验和。
pub fn refresh_checksum(block: &mut [u8]) {
    block[148..156].fill(b' ');
    let sum: u32 = block.iter().map(|&b| u32::from(b)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
}

/// 数据补零到 512 的整数倍。
pub fn padded(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(data.len().div_ceil(512) * 512, 0);
    out
}

/// 按（名字，类型，数据）拼一个 ustar 压缩包，末尾是两块零。类型 `b'0'` 是普通文件，`b'5'` 目录，`b'2'` 符号链接。
pub fn tar(items: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, kind, data) in items {
        out.extend(tar_block(name, data.len(), *kind));
        out.extend(padded(data));
    }
    out.extend([0u8; 1024]);
    out
}

/// gzip 压缩。
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// zstd 压缩成一帧（ruzstd 自带的编码器）。
#[cfg(feature = "zstd")]
pub fn zstd_frame(data: &[u8]) -> Vec<u8> {
    compress_to_vec(data, CompressionLevel::Fastest)
}

/// 那条特意做得很长的路径（超过 100 字节，TAR 的老格式装不下）。
pub fn long_name() -> String {
    format!("deep/{}/{}/long.bmp", "d".repeat(60), "e".repeat(60))
}

/// 样本压缩包（`testdata/` 里的 `tar-*`、`7z-*`，都是真实工具做的）里的图像，按名字排好：
/// 名字、颜色（不透明 ARGB）、宽度（高都是 6）。`with_long` 为假时没有那条长路径（V7 格式放不下）。
pub fn fixture_images(with_long: bool) -> Vec<(String, u32, usize)> {
    let mut images: Vec<(String, [u8; 3])> = vec![
        ("p1.bmp".to_owned(), [255, 0, 0]),
        ("p2.bmp".to_owned(), [0, 255, 0]),
        ("p10.bmp".to_owned(), [0, 0, 255]),
        ("ch2/p1.bmp".to_owned(), [255, 255, 0]),
        (tr("图集/风景.bmp").to_owned(), [0, 255, 255]),
    ];
    if with_long {
        images.push((long_name(), [128, 0, 128]));
    }
    let mut images: Vec<_> = images
        .into_iter()
        .map(|(name, [r, g, b])| {
            let width = 8 + name.chars().count() % 5;
            let color = 0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            (name, color, width)
        })
        .collect();
    images.sort();
    images
}

/// 解码一张样本图，核对尺寸与颜色（样本是 BMP，要开 `legacy` 才解得了；测试本来就按默认特性跑）。
#[track_caller]
pub fn assert_fixture_image(label: &str, name: &str, data: &[u8], color: u32, width: usize) {
    let decoded =
        crate::codec::load_bytes(data, name).unwrap_or_else(|e| panic!("{label} {name}: {e}"));
    let bmp = &decoded.frames[0].bmp;
    assert_eq!((bmp.w, bmp.h), (width, 6), "{label} {name}");
    assert!(
        bmp.px.iter().all(|&p| p == color),
        "{label} {name}: 颜色不对"
    );
}

/// 核对样本压缩包的清单与每张图的内容；读的顺序故意是倒着的，免得凑巧顺着解。
#[track_caller]
pub fn check_opened(label: &str, opened: &super::seq::Opened, with_long: bool) {
    let images = fixture_images(with_long);
    let mut names: Vec<&str> = opened.names().collect();
    names.sort_unstable();
    let want: Vec<&str> = images.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(names, want, "{label}");
    for (name, color, width) in images.iter().rev() {
        let data = opened
            .read(name)
            .unwrap_or_else(|e| panic!("{label} {name}: {e}"));
        assert_eq!(
            Some(data.len() as u64),
            opened.size_of(name),
            "{label} {name}"
        );
        assert_fixture_image(label, name, &data, *color, *width);
    }
}
