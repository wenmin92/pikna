//! gzip 解压：SVGZ 与压缩的图元文件（EMZ、WMZ）共用。解压后的大小有上限，防压缩炸弹。

use std::io::Read;

use flate2::read::GzDecoder;

/// gzip 流的头两个字节。
pub(super) const MAGIC: &[u8] = &[0x1F, 0x8B];

/// 解开 gzip；解压后超过 `limit` 字节就拒绝，不会为一份几十 KB 的压缩炸弹去申请几十 GB 内存。
pub(super) fn gunzip(data: &[u8], limit: u64) -> Result<Vec<u8>, String> {
    let mut plain = Vec::new();
    GzDecoder::new(data)
        .take(limit + 1)
        .read_to_end(&mut plain)
        .map_err(|e| format!("gzip 解压失败：{e}"))?;
    if plain.len() as u64 > limit {
        return Err(format!("解压后超过 {} MiB", limit >> 20));
    }
    Ok(plain)
}
