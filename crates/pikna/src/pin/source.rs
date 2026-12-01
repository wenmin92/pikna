//! 要贴的图从哪里来：图像文件（PDF 等文档取其中一页），或者剪贴板。
//!
//! 命令行的 `pikna pin` 与看图窗口里的“贴剪贴板”共用这里：读不出来的不拦着别的，
//! 每一张的原因都留下来，由调用方告诉用户。

use std::path::{Path, PathBuf};

use super::{Pin, MAX_PINS};
use crate::codec;
use crate::guard;
use crate::i18n::{tr, tr_fmt};
use crate::platform::clipboard::{self, Content};

/// 读出来的一批图，和没能读出来的那些的原因。
#[derive(Default)]
pub struct Loaded {
    pub pins: Vec<Pin>,
    /// 每条是一句给用户看的话，已经写明是哪个来源。
    pub problems: Vec<String>,
}

impl Loaded {
    /// 把另一批并进来。
    pub fn append(&mut self, mut more: Loaded) {
        self.pins.append(&mut more.pins);
        self.problems.append(&mut more.problems);
    }
}

/// 读这些图像文件；`page` 是文档的哪一页（从 0 数起，没有页的格式只认第一页）。
pub fn from_files(paths: &[PathBuf], page: Option<usize>) -> Loaded {
    let mut loaded = Loaded::default();
    for path in paths {
        match guard::run_fallible(tr("读取图像"), || codec::load_first_frame(path, page)) {
            Ok(bitmap) => loaded.pins.push(Pin::new(bitmap, title_of(path))),
            Err(why) => {
                loaded
                    .problems
                    .push(tr_fmt!("{path}：{why}", path = path.display(), why = why))
            }
        }
    }
    loaded
}

/// 读剪贴板：里面是图像文件（文件管理器里复制的）就读文件，是图像本身（截图、网页上“复制图片”）就解码它。
/// 什么也没有、或者没有一个贴得了的，是 `Err`。
pub fn from_clipboard(page: Option<usize>) -> Result<Loaded, String> {
    match clipboard::read(0)? {
        None => Err(tr("剪贴板里没有图像，也没有图像文件").to_string()),
        Some(Content::Files(paths)) => {
            let images = images_among(paths);
            if images.is_empty() {
                return Err(tr("剪贴板里复制的文件不是图像").to_string());
            }
            Ok(from_files(&images, page))
        }
        Some(Content::Image { data, format }) => {
            let name = format!("clipboard.{format}");
            let bitmap = guard::run_fallible(tr("解码剪贴板里的图像"), || {
                codec::load_bytes(&data, &name).and_then(codec::first_frame)
            })?;
            Ok(Loaded {
                pins: vec![Pin::new(bitmap, tr("剪贴板"))],
                problems: Vec::new(),
            })
        }
    }
}

/// 复制来的文件里能当图像贴的：看扩展名，最多取 [`MAX_PINS`] 个（一次复制了整个相册也不会贴满屏幕）。
fn images_among(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(codec::is_image_ext)
        })
        .take(MAX_PINS)
        .collect()
}

/// 窗口标题：文件名；取不出来就用整条路径。
fn title_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests;
