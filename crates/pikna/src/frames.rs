//! 把动画的每一帧各存成一个文件：看图窗口里的“导出全部帧”与命令行的 `pikna frames` 共用这里。
//!
//! 帧都是现成的位图（窗口里看到的就是它们：GIF 的每一帧已经按处置方式叠成了完整的画面），
//! 所以不重新解码，只逐帧编码、写文件。文件放进新建的 `名字-frames` 文件夹，叫 `名字-帧号.扩展名`，
//! 帧号从 1 数起、补零到最后一帧的位数（`cat-08.png`、`cat-12.png`），按名字排序就是帧的顺序。
//! 从不顶替已有的东西：文件夹重名时改叫 `名字-frames (2)`。
//!
//! 每个文件只有一帧：选了 GIF 也是一帧一个文件，不是把整段动画重新存一遍。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::encode::{self, Format, Options};
use crate::i18n::{tr_fmt, trn};
use crate::picture::Picture;

/// 重名的文件夹最多试到第几个：再多就是文件系统有问题，不必无休止地试下去。
const MAX_FOLDERS: usize = 10_000;

/// 一次导出的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exported {
    /// 帧都放在这个文件夹里。
    pub dir: PathBuf,
    /// 写了几个文件（等于帧数）。
    pub count: usize,
    /// 写出的字节数总和。
    pub bytes: u64,
    /// 解码器对这段动画的附注：载入时帧被截短了（太大、文件不完整）就写在这里，
    /// 导出的只是载入了的那些帧，得让人知道。
    pub note: Option<String>,
}

impl Exported {
    /// 给人看的一句话：几帧、放在哪个文件夹里、存成什么格式；动画载入时被截短过，末尾再说一声。
    pub fn summary(&self, format: Format) -> String {
        let folder = self.dir.file_name().map_or_else(
            || self.dir.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let mut line = trn!(
            self.count,
            "已把 {count} 帧导出到“{folder}”（{ext}）",
            count = self.count,
            folder = folder,
            ext = format.exts()[0].to_uppercase()
        );
        if let Some(note) = &self.note {
            line.push_str(&format!(" · {note}"));
        }
        line
    }
}

/// 帧号占几位：最后一帧的号码有几位数。
fn digits(count: usize) -> usize {
    count.max(1).ilog10() as usize + 1
}

/// 第 `index` 帧（从 0 数起）的文件名，`count` 是一共几帧：`名字-帧号.扩展名`。
pub fn file_name(stem: &str, index: usize, count: usize, ext: &str) -> String {
    format!("{stem}-{:0width$}.{ext}", index + 1, width = digits(count))
}

/// 装这些帧的文件夹叫什么：`名字-frames`。
pub fn folder_name(stem: &str) -> String {
    format!("{stem}-frames")
}

/// 在 `parent` 里新建装帧的文件夹（`parent` 不在就一并建出来）：叫 `名字-frames`，
/// 已经有了（不论是文件夹还是文件）就依次试 `名字-frames (2)`、`名字-frames (3)`……
/// 用“建”来占名字而不是先看有没有再建，两次导出同时进行也不会写进同一个文件夹。
fn make_folder(parent: &Path, stem: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(parent)?;
    let name = folder_name(stem);
    for n in 1..=MAX_FOLDERS {
        let path = if n == 1 {
            parent.join(&name)
        } else {
            parent.join(format!("{name} ({n})"))
        };
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        tr_fmt!(
            "“{name}”开头的文件夹已经有 {MAX_FOLDERS} 个了",
            name = name,
            MAX_FOLDERS = MAX_FOLDERS
        ),
    ))
}

/// 把 `pic` 的每一帧存成 `format` 格式的文件，放进 `parent` 里新建的 `stem-frames` 文件夹。
/// 编码参数用 `opts`（不带 EXIF 与色彩配置：动画的帧是显示用的像素，没有可带的原件）。
///
/// 中途出错就停下，已经写好的留着；错误里说明停在哪一帧、已经写了几个、放在哪里。
pub fn export(
    pic: &Picture,
    parent: &Path,
    stem: &str,
    format: Format,
    opts: &Options,
) -> Result<Exported, String> {
    let count = pic.frames.len();
    let dir = make_folder(parent, stem).map_err(|e| {
        tr_fmt!(
            "无法在 {parent} 里建文件夹：{e}",
            parent = parent.display(),
            e = e
        )
    })?;
    let ext = format.exts()[0];
    let mut bytes = 0u64;
    for (index, frame) in pic.frames.iter().enumerate() {
        let stopped = |why: String| {
            trn!(
                index,
                "第 {frame} 帧没存成：{why}（前 {done} 帧已写在 {dir}）",
                frame = index + 1,
                why = why,
                done = index,
                dir = dir.display()
            )
        };
        let one = encode::Frame {
            bmp: frame.pyr.base(),
            delay: frame.delay,
        };
        let data = encode::encode(std::slice::from_ref(&one), format, opts).map_err(stopped)?;
        let path = dir.join(file_name(stem, index, count, ext));
        encode::write_file_with(&path, &data, |_| Ok(()))
            .map_err(|e| stopped(tr_fmt!("无法写 {path}：{e}", path = path.display(), e = e)))?;
        bytes += data.len() as u64;
    }
    Ok(Exported {
        dir,
        count,
        bytes,
        note: pic.note().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests;
