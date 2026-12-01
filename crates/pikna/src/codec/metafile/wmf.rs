//! WMF（16 位时代的 Windows 图元文件）的结构：认文件头，取出画面的比例。
//!
//! WMF 有两种存法：标准的（18 字节的头，后面是记录），和“可放置的”（Aldus Placeable Metafile）——
//! 前面多一个 22 字节的头，记着画面的范围与每英寸多少单位，几乎所有磁盘上的 `.wmf` 文件都是后者，
//! 因为标准的存法没有画面大小。没有这个头的，只能从记录里找：第一条设窗口范围的记录说了画的是多大一块。
//!
//! 系统把 WMF 转成 EMF（见 [`super::native`]）时要先给定画面的大小，不给就按参考设备的一半算，
//! 比例就变成屏幕的比例了。这里只负责从文件里找出比例；转换时的大小另定。

use crate::i18n::tr;

/// 可放置的 WMF 头的魔数。
const PLACEABLE: u32 = 0x9AC6_CDD7;
/// 可放置的头的长度。
const PLACEABLE_HEADER: usize = 22;
/// 标准头的长度。
const HEADER: usize = 18;
/// 转换成 EMF 时画面的长边：约 2048 像素（96 dpi），以 0.01 毫米计。WMF 的坐标都是整数，
/// 转成 EMF 时按这个大小换算，坐标有足够的精度，小图标也不会被取整糟蹋。
const LONG_SIDE: f64 = 54_187.0;
/// 记录：设窗口范围。参数是高在前、宽在后。
const SET_WINDOW_EXT: u16 = 0x020C;

fn half(data: &[u8], at: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn signed(data: &[u8], at: usize) -> Option<i16> {
    half(data, at).map(|n| n as i16)
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// 标准头：类型（1 内存、2 磁盘）、头长（9 个字）、版本（0x0100 或 0x0300）。
fn has_standard_header(data: &[u8]) -> bool {
    data.len() >= HEADER
        && matches!(half(data, 0), Some(1 | 2))
        && half(data, 2) == Some(9)
        && matches!(half(data, 4), Some(0x0100 | 0x0300))
}

/// 数据像不像 WMF：可放置的魔数，或者标准头。
pub(super) fn is_wmf(data: &[u8]) -> bool {
    word(data, 0) == Some(PLACEABLE) || has_standard_header(data)
}

/// 认出来的 WMF。
pub(super) struct Wmf<'a> {
    /// 去掉可放置的头之后的内容（系统转换 WMF 时要的就是这个）。
    pub body: &'a [u8],
    /// 画面的宽与高，单位不定（逻辑单位），只有比例有用。
    pub extent: Option<(i32, i32)>,
}

pub(super) fn parse(data: &[u8]) -> Result<Wmf<'_>, String> {
    let placeable = word(data, 0) == Some(PLACEABLE);
    let body = if placeable {
        data.get(PLACEABLE_HEADER..).ok_or(tr("可放置的头不完整"))?
    } else {
        data
    };
    if !has_standard_header(body) {
        return Err(tr("文件头不是 WMF 的").into());
    }
    // 可放置的头里：魔数 4 字节、句柄 2 字节，然后是左、上、右、下
    let from_header = || {
        let side = |near: usize, far: usize| {
            let (near, far) = (signed(data, near)?, signed(data, far)?);
            Some(i32::from(far).abs_diff(i32::from(near)) as i32)
        };
        Some((side(6, 10)?, side(8, 12)?))
    };
    let extent = placeable
        .then(from_header)
        .flatten()
        .filter(|&(w, h)| w > 0 && h > 0)
        .or_else(|| window_extent(body));
    Ok(Wmf { body, extent })
}

/// 记录里第一条设窗口范围的：它说了画的是多大一块（标准的 WMF 只有这一处能看出比例）。
fn window_extent(body: &[u8]) -> Option<(i32, i32)> {
    let mut at = HEADER;
    // 记录的头是 4 字节的长度（以 16 位字计，含头）与 2 字节的函数号；结尾记录的函数号是 0
    while let (Some(size), Some(function)) = (word(body, at), half(body, at + 4)) {
        let bytes = usize::try_from(size).ok()?.checked_mul(2)?;
        if bytes < 6 || bytes > body.len() - at || function == 0 {
            return None;
        }
        if function == SET_WINDOW_EXT && bytes >= 10 {
            let (height, width) = (signed(body, at + 6)?, signed(body, at + 8)?);
            let (width, height) = (i32::from(width).abs(), i32::from(height).abs());
            return (width > 0 && height > 0).then_some((width, height));
        }
        at += bytes;
    }
    None
}

/// 转换成 EMF 时给系统的画面大小（0.01 毫米）：比例取自文件，长边定在 [`LONG_SIDE`]。
pub(super) fn conversion_extent((width, height): (i32, i32)) -> (i32, i32) {
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = LONG_SIDE / w.max(h);
    (
        ((w * scale).round() as i32).max(1),
        ((h * scale).round() as i32).max(1),
    )
}
