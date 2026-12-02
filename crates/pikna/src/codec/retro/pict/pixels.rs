//! 位图里像素数据的排列：PixMap 与颜色表怎么读、一行怎么存（打包方式）、
//! 解出来的一行怎么变成像素。

use super::*;

// ---------- 像素数据的排列 ----------

/// 一行像素在文件里怎么存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pack {
    /// 原样存着，每行 `stored` 个字节。
    Raw,
    /// 每行一段 PackBits，按字节重复与照抄。
    Bytes,
    /// 每行一段 PackBits，按 16 位的字重复与照抄（16 位像素）。
    Words,
    /// 每行一段 PackBits，按字节；解出来是一个个颜色分量的色面，红的在最前面（32 位像素）。
    Planes,
}

/// 解出来的一行字节怎么变成像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    /// 调色板的索引，每个像素这么多位，高位在前。
    Indexed(usize),
    /// 1-5-5-5，大端。
    Rgb555,
    /// 每个像素四个字节：空位（或 Alpha）、红、绿、蓝。
    Raw32 { alpha: bool },
    /// 每个像素三个字节：红、绿、蓝（打包方式 2：32 位像素去掉了空位）。
    Raw24,
    /// 每个颜色分量一整行，顺序是（Alpha、）红、绿、蓝。
    Planar { alpha: bool },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RowLayout {
    pub(super) width: usize,
    pub(super) rows: usize,
    pub(super) format: Format,
    pub(super) pack: Pack,
    /// 一行解出来后要用的字节数。
    pub(super) need: usize,
    /// 原样存放时一行占的字节数；打包的行用不着。
    pub(super) stored: usize,
    /// 打包的每一行前面，那个说明本行有多少字节的数是 2 个字节（否则 1 个）。
    pub(super) wide_count: bool,
}

/// PixMap 里用得到的字段。
pub(super) struct PixMap {
    pub(super) row_bytes: usize,
    pub(super) bounds: Rect,
    pub(super) pack_type: u16,
    pub(super) pixel_size: u16,
    pub(super) cmp_count: usize,
}

/// 读 PixMap：`head` 是前面已经读掉的 `rowBytes`（高位的标志不算）。
pub(super) fn read_pixmap(r: &mut Reader<'_>, head: u16) -> Result<PixMap, Error> {
    let bounds = r.rect()?;
    r.skip(2)?; // pmVersion
    let pack_type = r.u16()?;
    r.skip(4 + 8 + 2)?; // packSize、hRes 与 vRes、pixelType
    let pixel_size = r.u16()?;
    let cmp_count = usize::from(r.u16()?);
    r.skip(2 + 12)?; // cmpSize，planeBytes、pmTable 与 pmReserved
    Ok(PixMap {
        row_bytes: usize::from(head & 0x3FFF),
        bounds,
        pack_type,
        pixel_size,
        cmp_count,
    })
}

/// 读颜色表，排成按像素值索引的调色板。颜色表里的数是 16 位的，取高 8 位。
/// 表头的标志位 0x8000 说明这是设备的颜色表：各项的“值”不算数，按先后顺序就是索引；
/// 否则每一项自带索引。
pub(super) fn read_table(r: &mut Reader<'_>, pixel_size: u16) -> Result<Vec<u32>, Error> {
    r.skip(4)?; // ctSeed
    let flags = r.u16()?;
    let count = usize::from(r.u16()?) + 1;
    let mut table = vec![BLACK; 1 << pixel_size.min(8)];
    for i in 0..count {
        let value = usize::from(r.u16()?);
        let color = [r.u16()?, r.u16()?, r.u16()?].map(|c| u32::from(c >> 8));
        let at = if flags & 0x8000 != 0 { i } else { value };
        if let Some(slot) = table.get_mut(at) {
            *slot = 0xFF00_0000 | color[0] << 16 | color[1] << 8 | color[2];
        }
    }
    Ok(table)
}

/// 由 PixMap 定下像素数据怎么排。`packed` 是指令本身有没有打包的意思（BitsRect 没有，别的有）；
/// 即便有，一行不到 8 个字节的也原样存放。
pub(super) fn layout_of(map: &PixMap, packed: bool) -> Result<RowLayout, Error> {
    let (width, rows) = (map.bounds.width(), map.bounds.height());
    if width == 0 || rows == 0 {
        return Err(bad(NAME, tr("位图是空的")));
    }
    let packed = packed && map.row_bytes >= 8;
    let unpacked = |format, need, stored| (format, Pack::Raw, need, stored);
    let (format, pack, need, stored) = match map.pixel_size {
        bits @ (1 | 2 | 4 | 8) => {
            let bits = usize::from(bits);
            let need = (width * bits).div_ceil(8);
            if packed {
                (Format::Indexed(bits), Pack::Bytes, need, 0)
            } else {
                unpacked(Format::Indexed(bits), need, map.row_bytes)
            }
        }
        16 => match (packed, map.pack_type) {
            (false, _) | (true, 1) => unpacked(Format::Rgb555, width * 2, map.row_bytes),
            (true, 0 | 3) => (Format::Rgb555, Pack::Words, width * 2, 0),
            (true, other) => {
                return Err(bad(
                    NAME,
                    tr_fmt!("不认得 16 位像素的打包方式 {other}", other = other),
                ))
            }
        },
        32 => {
            let alpha = map.cmp_count == 4;
            let comps = if alpha { 4 } else { 3 };
            match (packed, map.pack_type) {
                (false, _) | (true, 1) => {
                    unpacked(Format::Raw32 { alpha }, width * 4, map.row_bytes)
                }
                (true, 2) => unpacked(Format::Raw24, width * 3, width * 3),
                (true, 0 | 4) => (Format::Planar { alpha }, Pack::Planes, width * comps, 0),
                (true, other) => {
                    return Err(bad(
                        NAME,
                        tr_fmt!("不认得 32 位像素的打包方式 {other}", other = other),
                    ))
                }
            }
        }
        other => {
            return Err(bad(
                NAME,
                tr_fmt!("不支持每个像素 {other} 位", other = other),
            ))
        }
    };
    if pack == Pack::Raw && stored < need {
        return Err(bad(NAME, tr("rowBytes 比一行像素还小")));
    }
    Ok(RowLayout {
        width,
        rows,
        format,
        pack,
        need,
        stored,
        wide_count: false,
    })
}

/// 定下每行前面的数占几个字节：`rowBytes` 大于 250 是 2 个字节，不大于 250 是 1 个字节——这是苹果文档的说法，
/// 但有的软件在 200 到 250 之间、或者图很窄时也用 2 个字节。1 个字节的数不会是 0（一行至少要有两个字节），
/// 2 个字节的数高字节在不到 256 时恰好是 0，所以看第一行开头那个字节就能分辨。
pub(super) fn with_count_width(
    mut layout: RowLayout,
    row_bytes: usize,
    first: Option<&u8>,
) -> RowLayout {
    layout.wide_count = row_bytes > 250 || first == Some(&0);
    layout
}

/// 读一行开头的字节数，返回（这个数占几个字节，数的值）。
pub(super) fn count_at(data: &[u8], at: usize, wide: bool) -> Result<(usize, usize), Error> {
    let bytes = data
        .get(at..at.saturating_add(if wide { 2 } else { 1 }))
        .ok_or_else(|| truncated(NAME))?;
    if wide {
        Ok((2, usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))))
    } else {
        Ok((1, usize::from(bytes[0])))
    }
}

/// 像素数据一共多长：逐行走过去，不解码。
pub(super) fn measure(data: &[u8], at: usize, layout: &RowLayout) -> Result<usize, Error> {
    let mut end = at;
    for _ in 0..layout.rows {
        let used = if layout.pack == Pack::Raw {
            layout.stored
        } else {
            let (prefix, n) = count_at(data, end, layout.wide_count)?;
            prefix + n
        };
        end = end
            .checked_add(used)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| truncated(NAME))?;
    }
    Ok(end - at)
}

/// 解一行 PackBits：控制字节 n（有符号）≥ 0 是把后面 n+1 个单位照抄，-127 到 -1 是把后面一个单位重复 1-n 次，
/// -128 什么也不做。`unit` 是单位的字节数（字节或 16 位的字）。解到 `need` 字节为止，数据不够补 0，多出的丢掉。
pub(super) fn unpack_bits(src: &[u8], unit: usize, need: usize, out: &mut Vec<u8>) {
    out.clear();
    let mut at = 0;
    while out.len() < need {
        let Some(&control) = src.get(at) else { break };
        at += 1;
        let control = i8::from_be_bytes([control]);
        let count = usize::from(control.unsigned_abs()) + 1;
        if control >= 0 {
            let take = (count * unit).min(src.len() - at);
            out.extend_from_slice(&src[at..at + take]);
            at += take;
        } else if control != i8::MIN {
            let Some(value) = src.get(at..at + unit) else {
                break;
            };
            at += unit;
            for _ in 0..count {
                out.extend_from_slice(value);
            }
        }
    }
    out.resize(need, 0);
}

/// 预乘 alpha 的 `0xAARRGGBB`。
pub(super) fn premul(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let (r, g, b, a) = (u32::from(r), u32::from(g), u32::from(b), u32::from(a));
    if a == 0xFF {
        return 0xFF00_0000 | r << 16 | g << 8 | b;
    }
    let scale = |c: u32| (c * a + 127) / 255;
    a << 24 | scale(r) << 16 | scale(g) << 8 | scale(b)
}

/// 5 位的颜色分量扩成 8 位（高位补到低位，满值 31 变成 255）。
pub(super) fn expand5(c: u16) -> u8 {
    let c = (c & 31) as u8;
    c << 3 | c >> 2
}

/// 一行解出来的字节（`layout.need` 个）变成像素。
pub(super) fn convert_row(layout: &RowLayout, palette: &[u32], bytes: &[u8], out: &mut Vec<u32>) {
    let w = layout.width;
    out.clear();
    match layout.format {
        Format::Indexed(bits) => {
            let per_byte = 8 / bits;
            let mask = (1u16 << bits) - 1;
            out.extend((0..w).map(|x| {
                let shift = 8 - bits * (x % per_byte + 1);
                let index = usize::from(u16::from(bytes[x / per_byte]) >> shift & mask);
                palette.get(index).copied().unwrap_or(BLACK)
            }));
        }
        Format::Rgb555 => out.extend(bytes.chunks_exact(2).take(w).map(|c| {
            let v = u16::from_be_bytes([c[0], c[1]]);
            premul(expand5(v >> 10), expand5(v >> 5), expand5(v), 0xFF)
        })),
        Format::Raw32 { alpha } => out.extend(
            bytes
                .chunks_exact(4)
                .take(w)
                .map(|c| premul(c[1], c[2], c[3], if alpha { c[0] } else { 0xFF })),
        ),
        Format::Raw24 => out.extend(
            bytes
                .chunks_exact(3)
                .take(w)
                .map(|c| premul(c[0], c[1], c[2], 0xFF)),
        ),
        Format::Planar { alpha } => {
            let plane = |i: usize| &bytes[i * w..(i + 1) * w];
            let first = usize::from(alpha);
            let (red, green, blue) = (plane(first), plane(first + 1), plane(first + 2));
            let opacity = alpha.then(|| plane(0));
            out.extend(
                (0..w).map(|x| premul(red[x], green[x], blue[x], opacity.map_or(0xFF, |a| a[x]))),
            );
        }
    }
}
