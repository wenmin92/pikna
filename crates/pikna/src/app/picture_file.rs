//! 把眼前的图当成文件交给系统（桌面壁纸、打印）时要备的文件：能用磁盘上的原文件就用原文件，
//! 否则把眼前这一帧编成 PNG。两件事共用这一步，所以放在这里。

use std::path::{Path, PathBuf};

use crate::encode::{self, Format, Options};
use crate::i18n::tr_fmt;
use crate::picture::Picture;
use crate::source::Source;

/// 眼前的 `pic`（来自 `source`）能不能把磁盘上的原文件原样交出去（`accepts` 说对方直接认
/// 哪些类型）：能就返回那个文件。`unedited` 是说没有动过它（撤销栈是空的）。
///
/// 必须是普通文件、对方直接认的类型，而且画面上的像素就是文件里的像素：
/// JPEG 看记下的来源有没有变（转过、翻过、方向标签、文件被别人改过都不算）；
/// 没有来源记录的 JPEG 无从核对方向，不冒险；PNG 若带 EXIF，像素可能已按方向转正过，同理。
pub(super) fn unchanged_file(
    source: &Source,
    pic: &Picture,
    unedited: bool,
    accepts: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let Source::File(path) = source else {
        return None;
    };
    if !unedited || !accepts(path) || pic.meta.converted_from.is_some() {
        return None;
    }
    let same = match &pic.origin {
        Some(origin) => origin.is_unchanged(),
        None => !is_jpeg(path) && pic.meta.exif.is_none(),
    };
    same.then(|| path.clone())
}

fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
}

/// 把 `pic` 的第 `frame` 帧编成 PNG 写到 `to`。
pub(super) fn export_png(pic: &Picture, frame: usize, to: &Path) -> Result<(), String> {
    let encoded = encode::encode_picture(pic, frame, Format::Png, &Options::default())?;
    encode::write_file_with(to, &encoded.bytes, |_| Ok(()))
        .map_err(|e| tr_fmt!("无法写入 {to}：{e}", to = to.display(), e = e))
}
