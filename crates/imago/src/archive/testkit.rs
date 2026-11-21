//! 压缩包相关测试的共用小工具。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub use super::zip::testkit::{build, Item, Options};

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
            "imago-archive-test-{}-{}",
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
