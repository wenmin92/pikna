//! MSP：Windows 1.x 与 2.x 自带的“画图”（Microsoft Paint）存的黑白位图。
//!
//! 头 32 个字节：魔数（旧版 `DanM`，新版 `LinS`），宽与高（各 16 位小端），后面是纵横比、打印机尺寸、校验和等，这里用不到。
//! 旧版接着就是原样的位图；新版先是 `高` 个 16 位小端的“每行压缩后的长度”，再是各行的数据，行内用游程压缩：
//! 控制字节是 0 时后面是“个数、值”，表示把这个值重复那么多次，否则它就是个数，后面跟着原样的这么多个字节。
//! 压缩后长度为 0 的行是一行空白。
//! 每行 `(宽 + 7) / 8` 个字节，高位在前，1 是白（纸）、0 是黑（墨）。

use super::{bad, finish, truncated};
use crate::codec::{check_size, Decoded, Error};
use crate::i18n::tr;

const NAME: &str = "MSP";

/// 头的长度。
pub const HEADER: usize = 32;

/// 旧版（未压缩）与新版（游程压缩）的魔数。
const V1: &[u8; 4] = b"DanM";
const V2: &[u8; 4] = b"LinS";

pub fn is_msp(data: &[u8]) -> bool {
    data.len() >= HEADER && (data.starts_with(V1) || data.starts_with(V2))
}

fn le16(data: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([data[at], data[at + 1]]))
}

/// 解一行游程压缩的数据，要刚好解出 `out.len()` 个字节。
fn unpack_row(packed: &[u8], out: &mut [u8]) -> Result<(), Error> {
    let (mut at, mut n) = (0, 0);
    while n < out.len() {
        let control = *packed
            .get(at)
            .ok_or_else(|| bad(NAME, tr("一行的数据不够")))?;
        at += 1;
        let count = if control == 0 {
            let run = packed
                .get(at..at + 2)
                .ok_or_else(|| bad(NAME, tr("一行的数据不够")))?;
            at += 2;
            let count = usize::from(run[0]);
            let take = count.min(out.len() - n);
            out[n..n + take].fill(run[1]);
            count
        } else {
            let count = usize::from(control);
            let literal = packed
                .get(at..at + count)
                .ok_or_else(|| bad(NAME, tr("一行的数据不够")))?;
            let take = count.min(out.len() - n);
            out[n..n + take].copy_from_slice(&literal[..take]);
            at += count;
            count
        };
        n += count;
    }
    Ok(())
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let compressed = data.starts_with(V2);
    let (w, h) = (le16(data, 4), le16(data, 6));
    check_size(w, h)?;
    let row_bytes = w.div_ceil(8);
    // 新版先是每行压缩后的长度，再是各行的数据；旧版只有各行的数据，先核对够不够长，再开始解
    let (lengths, raw) = if compressed {
        let lengths = data
            .get(HEADER..HEADER + 2 * h)
            .ok_or_else(|| truncated(NAME))?;
        (lengths, &[][..])
    } else {
        let raw = data
            .get(HEADER..HEADER + row_bytes * h)
            .ok_or_else(|| truncated(NAME))?;
        (&[][..], raw)
    };
    let mut at = HEADER + lengths.len();
    // 一行一行往后解，别按头里的尺寸预先分配：头是假的话，解不出几行就报错了
    let mut rgba = Vec::new();
    let mut row = vec![0u8; row_bytes];
    for y in 0..h {
        if compressed {
            let len = le16(lengths, 2 * y);
            let packed = data.get(at..at + len).ok_or_else(|| truncated(NAME))?;
            if len == 0 {
                // 文档没说长度为 0 的行怎么办；见过的文件里它是一行空白（纸的颜色），Pillow 也这么处理
                row.fill(0xFF);
            } else {
                unpack_row(packed, &mut row)?;
            }
            at += len;
        } else {
            row.copy_from_slice(&raw[y * row_bytes..(y + 1) * row_bytes]);
        }
        for x in 0..w {
            let v = if row[x / 8] >> (7 - x % 8) & 1 == 1 {
                255
            } else {
                0
            };
            rgba.extend([v, v, v, 255]);
        }
    }
    Ok(finish(NAME, w, h, &rgba))
}
