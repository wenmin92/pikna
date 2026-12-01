//! gzip 解压：SVGZ、压缩的图元文件（EMZ、WMZ）与 XCFGZ 共用。解压后的大小有上限，防压缩炸弹。
//! Blender 的 gzip 另有流式的读法（只解开头一小段），这里只给它认魔数。

#[cfg(any(feature = "svg", feature = "metafile", feature = "xcf"))]
use std::io::Read;

#[cfg(any(feature = "svg", feature = "metafile", feature = "xcf"))]
use crate::i18n::tr_fmt;
#[cfg(any(feature = "svg", feature = "metafile", feature = "xcf"))]
use flate2::read::GzDecoder;

/// gzip 流的头两个字节。
pub(super) const MAGIC: &[u8] = &[0x1F, 0x8B];

/// 解开 gzip；解压后超过 `limit` 字节就拒绝，不会为一份几十 KB 的压缩炸弹去申请几十 GB 内存。
#[cfg(any(feature = "svg", feature = "metafile", feature = "xcf"))]
pub(super) fn gunzip(data: &[u8], limit: u64) -> Result<Vec<u8>, String> {
    let mut plain = Vec::new();
    GzDecoder::new(data)
        .take(limit + 1)
        .read_to_end(&mut plain)
        .map_err(|e| tr_fmt!("gzip 解压失败：{e}", e = e))?;
    if plain.len() as u64 > limit {
        return Err(tr_fmt!("解压后超过 {} MiB", limit >> 20));
    }
    Ok(plain)
}
