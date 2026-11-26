//! 测试用的 .blend 样本：自己造，三种块头、几种压缩，缩略图小小的（几十个字节到几百字节）。
//! 模糊测试（`codec/fuzz_tests.rs`）也拿它们当种子。

use std::io::Write;

use flate2::write::GzEncoder;
use flate2::Compression;
use ruzstd::encoding::{compress_to_vec, CompressionLevel};

use super::Layout;

/// 文件头：不同的块头样子对应不同的文件头。`version` 是三位的写法（280），新文件头里补成四位（0500 写成 500）。
pub(super) fn header(layout: Layout, version: u32) -> Vec<u8> {
    match layout {
        Layout::Pointer4 => format!("BLENDER_v{version:03}").into_bytes(),
        Layout::Pointer8 => format!("BLENDER-v{version:03}").into_bytes(),
        Layout::Large => format!("BLENDER17-01v{version:04}").into_bytes(),
    }
}

/// 一个数据块：块头加内容。块头里除了类型与长度，别的字段都填得像模像样。
pub(super) fn block(layout: Layout, code: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = code.to_vec();
    match layout {
        Layout::Pointer4 => {
            out.extend((data.len() as i32).to_le_bytes());
            out.extend(0x1000_0000u32.to_le_bytes());
            out.extend(0i32.to_le_bytes());
            out.extend(1i32.to_le_bytes());
        }
        Layout::Pointer8 => {
            out.extend((data.len() as i32).to_le_bytes());
            out.extend(0x7FFF_1234_5678u64.to_le_bytes());
            out.extend(0i32.to_le_bytes());
            out.extend(1i32.to_le_bytes());
        }
        Layout::Large => {
            out.extend(0i32.to_le_bytes());
            out.extend(0x7FFF_1234_5678u64.to_le_bytes());
            out.extend((data.len() as i64).to_le_bytes());
            out.extend(1i64.to_le_bytes());
        }
    }
    assert_eq!(out.len(), layout.size());
    out.extend(data);
    out
}

/// 缩略图块的内容：宽、高与像素。`pixel(x, y)` 按“从上往下”给颜色（x 从左数，y 从上数），
/// 这里照文件里的规矩从最下面一行写起。
pub(super) fn thumbnail_data(
    w: usize,
    h: usize,
    pixel: impl Fn(usize, usize) -> [u8; 4],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((w as i32).to_le_bytes());
    out.extend((h as i32).to_le_bytes());
    for y in (0..h).rev() {
        for x in 0..w {
            out.extend(pixel(x, y));
        }
    }
    out
}

/// 一个像样的缩略图：红随 x，绿随 y，蓝固定，不透明。
pub(super) fn gradient(x: usize, y: usize) -> [u8; 4] {
    [(x * 40 + 5) as u8, (y * 50 + 9) as u8, 77, 255]
}

/// 渲染信息块的内容（场景名与起止帧）。
pub(super) fn render_info() -> Vec<u8> {
    let mut out = vec![0u8; 72];
    out[..4].copy_from_slice(&1i32.to_le_bytes());
    out[4..8].copy_from_slice(&250i32.to_le_bytes());
    out[8..13].copy_from_slice(b"Scene");
    out
}

/// 一个完整的文件：文件头，然后依次是各块。
pub(super) fn file(layout: Layout, version: u32, blocks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = header(layout, version);
    for (code, data) in blocks {
        out.extend(block(layout, code, data));
    }
    out
}

/// 带缩略图的标准样子：`REND`、`TEST`，再跟几块别的（场景数据）。
pub(super) fn with_thumbnail(layout: Layout, version: u32, w: usize, h: usize) -> Vec<u8> {
    file(
        layout,
        version,
        &[
            (b"REND", render_info()),
            (b"TEST", thumbnail_data(w, h, gradient)),
            (b"GLOB", vec![0x55; 300]),
            (b"DNA1", vec![0xAA; 1000]),
            (b"ENDB", Vec::new()),
        ],
    )
}

pub(super) fn gzipped(data: &[u8]) -> Vec<u8> {
    let mut packer = GzEncoder::new(Vec::new(), Compression::default());
    packer.write_all(data).unwrap();
    packer.finish().unwrap()
}

/// 一段字节压成一帧 zstd。
pub(super) fn zstd_frame(data: &[u8]) -> Vec<u8> {
    compress_to_vec(data, CompressionLevel::Fastest)
}

/// 照 Blender 的样子压：按 `sizes` 切成好几段，每段一帧，末尾再跟一个存索引的“跳过帧”。
pub(super) fn zstd_frames(data: &[u8], sizes: &[usize]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = data;
    for &size in sizes {
        let (part, tail) = rest.split_at(size.min(rest.len()));
        out.extend(zstd_frame(part));
        rest = tail;
    }
    out.extend(zstd_frame(rest));
    out.extend([0x5E, 0x2A, 0x4D, 0x18, 12, 0, 0, 0]);
    out.extend([0u8; 12]);
    out
}

/// 一串看不出规律的字节（压不动）：拿来垫在缩略图后面，充当“很大的场景”。
pub(super) fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// 模糊测试的种子：各种块头、各种压缩，都能读出缩略图。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let plain = with_thumbnail(Layout::Pointer8, 293, 7, 4);
    let new_style = with_thumbnail(Layout::Large, 500, 5, 5);
    vec![
        (
            "thumb-legacy32.blend",
            with_thumbnail(Layout::Pointer4, 249, 6, 5),
        ),
        (
            "thumb-legacy64.blend",
            with_thumbnail(Layout::Pointer8, 293, 6, 5),
        ),
        ("thumb-new.blend", with_thumbnail(Layout::Large, 500, 6, 5)),
        ("thumb-gzip.blend", gzipped(&plain)),
        ("thumb-zstd.blend", zstd_frames(&new_style, &[10, 40, 60])),
        ("thumb-zstd-single.blend", zstd_frame(&new_style)),
    ]
}

/// 另一批种子：本来就该被好好拒绝的（没有缩略图的、大端的）。突变之后说不定就读得出来了。
pub(in crate::codec) fn rejected() -> Vec<(&'static str, Vec<u8>)> {
    let mut big_endian = with_thumbnail(Layout::Pointer8, 293, 3, 3);
    big_endian[8] = b'V';
    vec![
        (
            "no-thumbnail.blend",
            file(
                Layout::Pointer8,
                293,
                &[(b"GLOB", vec![1; 40]), (b"ENDB", Vec::new())],
            ),
        ),
        ("big-endian.blend", big_endian),
    ]
}
