//! Clip Studio Paint 的 `.clip`：一个“块”的容器（魔数 `CSFCHUNK`），其中 `CHNKSQLi` 块里是一整个 SQLite 数据库，
//! 数据库的 `CanvasPreview` 表里存着画布的预览图（PNG）。别的块是图层的像素块，不碰。
//!
//! 容器：8 字节魔数，8 字节文件大小，8 字节第一个块的位置（都是大端）；每个块是 8 字节的名字、
//! 8 字节的内容长度（大端）与内容。社区的各种提取工具（ClipSync、clipfile、clip-thumbnailer）写的都是这样。

use super::sqlite::{Database, Value};
use crate::codec::preview::find;
use crate::codec::PNG_MAGIC;
use crate::i18n::{tr, tr_fmt};

pub(super) const MAGIC: &[u8; 8] = b"CSFCHUNK";
const DATABASE_CHUNK: &[u8; 8] = b"CHNKSQLi";
const DATABASE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const TABLE: &str = "CanvasPreview";

/// 名字是 `tag` 的块的内容；容器走不通就是 `None`。
fn chunk<'a>(data: &'a [u8], tag: &[u8; 8]) -> Option<&'a [u8]> {
    let first: [u8; 8] = data.get(16..24)?.try_into().ok()?;
    let mut at = usize::try_from(u64::from_be_bytes(first)).ok()?;
    loop {
        let head = data.get(at..at.checked_add(16)?)?;
        if !head.starts_with(b"CHNK") {
            return None;
        }
        let size = usize::try_from(u64::from_be_bytes(head[8..16].try_into().ok()?)).ok()?;
        let start = at + 16;
        let end = start.checked_add(size)?;
        if &head[..8] == tag {
            return data.get(start..end);
        }
        // 每个块至少 16 字节，位置只增不减，一定会走到头
        at = end;
    }
}

/// 内嵌的数据库：先按块的结构找；块的长度被改坏了就退一步，直接找数据库的魔数。
fn database(data: &[u8]) -> Option<&[u8]> {
    chunk(data, DATABASE_CHUNK).or_else(|| {
        let at = find(data, DATABASE_MAGIC)?;
        Some(&data[at..])
    })
}

/// 画布预览的 PNG 数据。
pub(super) fn preview(data: &[u8]) -> Result<Vec<u8>, String> {
    let bytes = database(data).ok_or(tr("文件里找不到内嵌的数据库（CHNKSQLi）"))?;
    let database = Database::open(bytes)?;
    let root = database
        .table_root(TABLE)?
        .ok_or_else(|| tr_fmt!("数据库里没有 {TABLE} 表", TABLE = TABLE))?;
    let mut png = None;
    database.each_row(root, |row| {
        // 表有一列专放预览的 PNG（ImageData）；不依赖它排第几列，找第一个 PNG 打头的 BLOB
        let found = row.iter().find_map(|value| match value {
            Value::Blob(bytes) if bytes.starts_with(PNG_MAGIC) => Some(bytes.to_vec()),
            _ => None,
        });
        png = found;
        png.is_some()
    })?;
    png.ok_or_else(|| tr_fmt!("{TABLE} 表里没有预览图", TABLE = TABLE))
}
