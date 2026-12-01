//! Mac PICT（`.pict`、`.pct`）：经典 Mac 的图片格式，文件是一串 QuickDraw 绘图指令。
//!
//! 照片、截图、扫描件这类 PICT 里装的是位图，这里把位图取出来摆到画布上：
//!
//! - 位图指令 BitsRect、BitsRgn、PackBitsRect、PackBitsRgn、DirectBitsRect、DirectBitsRgn：
//!   像素有 1/2/4/8 位的调色板（含 1 位的黑白位图）、16 位（1-5-5-5）与 32 位（含带 Alpha 的），
//!   打包方式认 PackBits 的三种用法（按字节、按 16 位的字、按颜色分量）与不打包的；
//! - 嵌在里面的 QuickTime 压缩图（指令 0x8200），编码是 JPEG 或 PNG。
//!
//! 线、形状、文字这些矢量绘图指令只认长度、跳过不画：文件里除了它们什么也没有就报错，
//! 有位图就显示位图，再加一句说明。传输模式、剪裁区域与图案都不管，位图一律整块盖上去。
//!
//! 文件前常有 512 字节的头（留给应用程序用的），没有也认；第一版（只有黑白位图）与第二版都认。
//! 画布取图片边框与各幅位图目的矩形的并集，没画到的地方是白的（带 Alpha 的图则是透明的）。
//! 位图的像素比它在边框里占的地方多（高分辨率的扫描件常这样），画布就放大到位图的像素数，不把位图缩小。

use pikna_raster::Bitmap;

use super::{bad, truncated};
use crate::codec::{check_size, jpeg, png, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt};

#[cfg(test)]
mod tests;

const NAME: &str = "PICT";

/// 文件开头留给应用程序的 512 字节（经典 Mac 的习惯，里面是什么都不管）。
const PREFACE: usize = 512;
/// 图片自己的头：2 字节大小（只存低 16 位，靠不住）加 8 字节边框。
const HEAD: usize = 10;
/// 一个文件里至多认这么多幅图，再多的是坏文件。
const MAX_ITEMS: usize = 1 << 16;
/// 画的像素总数超过这个数就不再往下画：防着一个很小的文件让几十万条位图指令各铺满整张画布。
const PAINT_BUDGET: u64 = 1 << 30;

const WHITE: u32 = 0xFFFF_FFFF;
const BLACK: u32 = 0xFF00_0000;

/// QuickDraw 的矩形：上、左、下、右，坐标是 16 位有符号数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
}

impl Rect {
    /// 从 8 个字节读：上、左、下、右。
    fn of(bytes: &[u8]) -> Self {
        let at = |i: usize| i32::from(i16::from_be_bytes([bytes[i], bytes[i + 1]]));
        Self {
            top: at(0),
            left: at(2),
            bottom: at(4),
            right: at(6),
        }
    }

    fn width(self) -> usize {
        usize::try_from(i64::from(self.right) - i64::from(self.left)).unwrap_or(0)
    }

    fn height(self) -> usize {
        usize::try_from(i64::from(self.bottom) - i64::from(self.top)).unwrap_or(0)
    }

    fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    fn area(self) -> u64 {
        self.width() as u64 * self.height() as u64
    }

    fn union(self, other: Self) -> Self {
        Self {
            top: self.top.min(other.top),
            left: self.left.min(other.left),
            bottom: self.bottom.max(other.bottom),
            right: self.right.max(other.right),
        }
    }
}

/// 顺着字节流往下读；读到头就是文件被截断。
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    /// 图片的起点：第二版的指令都落在偶数偏移上，从这里算起。
    origin: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| truncated(NAME))?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    fn skip(&mut self, n: usize) -> Result<(), Error> {
        self.bytes(n).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, Error> {
        self.u32().map(|v| i32::from_be_bytes(v.to_be_bytes()))
    }

    /// 后面跟着的长度（4 字节）转成 `usize`。
    fn len32(&mut self) -> Result<usize, Error> {
        usize::try_from(self.u32()?).map_err(|_| truncated(NAME))
    }

    fn rect(&mut self) -> Result<Rect, Error> {
        Ok(Rect::of(self.bytes(8)?))
    }

    /// 第二版里每条指令都从偶数偏移开始，前一条的数据是奇数个字节就补了一个空字节。
    fn align(&mut self) {
        if (self.at - self.origin) % 2 == 1 {
            self.at += 1;
        }
    }
}

// ---------- 认文件 ----------

/// 图片从哪里开始（`size` 字段的位置）、是不是第二版：先试有 512 字节头的，再试没有头的。
/// 第二版的版本指令 `00 11 02 FF` 够独特，认内容就行；第一版只有 `11 01` 两个字节，
/// 要扩展名帮忙（`hint`），或者前面是典型的全零 512 字节头，边框还得是正的。
fn locate(data: &[u8], hint: bool) -> Option<(usize, bool)> {
    [PREFACE, 0].into_iter().find_map(|origin| {
        let head = data.get(origin..origin.checked_add(HEAD + 4)?)?;
        let frame = Rect::of(&head[2..HEAD]);
        match &head[HEAD..] {
            [0x00, 0x11, 0x02, 0xFF] if frame.right >= frame.left && frame.bottom >= frame.top => {
                Some((origin, true))
            }
            [0x11, 0x01, ..]
                if !frame.is_empty()
                    && (hint || (origin == PREFACE && data[..PREFACE].iter().all(|&b| b == 0))) =>
            {
                Some((origin, false))
            }
            _ => None,
        }
    })
}

/// 够不够得上是一份 PICT。扩展名为 `pict`、`pct`、`pic` 时第一版也认。
pub fn is_pict(data: &[u8], ext: Option<&str>) -> bool {
    locate(data, matches!(ext, Some("pict" | "pct" | "pic"))).is_some()
}

// ---------- 像素数据的排列 ----------

/// 一行像素在文件里怎么存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pack {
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
enum Format {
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
struct RowLayout {
    width: usize,
    rows: usize,
    format: Format,
    pack: Pack,
    /// 一行解出来后要用的字节数。
    need: usize,
    /// 原样存放时一行占的字节数；打包的行用不着。
    stored: usize,
    /// 打包的每一行前面，那个说明本行有多少字节的数是 2 个字节（否则 1 个）。
    wide_count: bool,
}

/// PixMap 里用得到的字段。
struct PixMap {
    row_bytes: usize,
    bounds: Rect,
    pack_type: u16,
    pixel_size: u16,
    cmp_count: usize,
}

/// 读 PixMap：`head` 是前面已经读掉的 `rowBytes`（高位的标志不算）。
fn read_pixmap(r: &mut Reader<'_>, head: u16) -> Result<PixMap, Error> {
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
fn read_table(r: &mut Reader<'_>, pixel_size: u16) -> Result<Vec<u32>, Error> {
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
fn layout_of(map: &PixMap, packed: bool) -> Result<RowLayout, Error> {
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
fn with_count_width(mut layout: RowLayout, row_bytes: usize, first: Option<&u8>) -> RowLayout {
    layout.wide_count = row_bytes > 250 || first == Some(&0);
    layout
}

/// 读一行开头的字节数，返回（这个数占几个字节，数的值）。
fn count_at(data: &[u8], at: usize, wide: bool) -> Result<(usize, usize), Error> {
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
fn measure(data: &[u8], at: usize, layout: &RowLayout) -> Result<usize, Error> {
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
fn unpack_bits(src: &[u8], unit: usize, need: usize, out: &mut Vec<u8>) {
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
fn premul(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let (r, g, b, a) = (u32::from(r), u32::from(g), u32::from(b), u32::from(a));
    if a == 0xFF {
        return 0xFF00_0000 | r << 16 | g << 8 | b;
    }
    let scale = |c: u32| (c * a + 127) / 255;
    a << 24 | scale(r) << 16 | scale(g) << 8 | scale(b)
}

/// 5 位的颜色分量扩成 8 位（高位补到低位，满值 31 变成 255）。
fn expand5(c: u16) -> u8 {
    let c = (c & 31) as u8;
    c << 3 | c >> 2
}

/// 一行解出来的字节（`layout.need` 个）变成像素。
fn convert_row(layout: &RowLayout, palette: &[u32], bytes: &[u8], out: &mut Vec<u32>) {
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

// ---------- 第一遍：读指令，记下有哪些图 ----------

/// 一块 PixMap 或位图：像素数据还在文件里没解。
struct Run<'a> {
    /// 画到边框里的哪块地方。
    dst: Rect,
    /// 取源位图的哪一块（以位图左上角为原点）。
    crop: Rect,
    layout: RowLayout,
    palette: Vec<u32>,
    data: &'a [u8],
}

/// 嵌在 PICT 里的 QuickTime 压缩图。
struct Quick<'a> {
    dst: Rect,
    /// 压缩器的四字符代码（`jpeg`、`png ` 之类）。
    codec: [u8; 4],
    /// ImageDescription 里写的尺寸（真正的尺寸以解出来的为准）。
    width: usize,
    height: usize,
    data: &'a [u8],
}

enum Item<'a> {
    Pixels(Run<'a>),
    Quick(Quick<'a>),
}

impl Item<'_> {
    fn dst(&self) -> Rect {
        match self {
            Item::Pixels(run) => run.dst,
            Item::Quick(quick) => quick.dst,
        }
    }

    /// 源位图被摆到 `dst()` 上之前有多大。
    fn source_size(&self) -> (usize, usize) {
        match self {
            Item::Pixels(run) => (run.crop.width(), run.crop.height()),
            Item::Quick(quick) => (quick.width, quick.height),
        }
    }
}

struct Layout<'a> {
    frame: Rect,
    items: Vec<Item<'a>>,
    /// 出现过线、形状、文字这些画图的指令（没有画）。
    vector: bool,
    /// 读指令读到一半遇到的问题（文件被截断之类）：停在那里，前面读到的照样画。
    problem: Option<Error>,
}

/// 这条指令是不是在画图（线、形状、文字）；擦除不算，画了也只是涂背景。
fn draws(op: u16) -> bool {
    matches!(op, 0x20..=0x2B) || ((0x30..=0x8F).contains(&op) && matches!(op & 7, 0 | 1 | 3 | 4))
}

/// 数据长度固定的指令，数据有几个字节；变长的与要特别处理的不走这里。
fn fixed_len(op: u16) -> usize {
    match op {
        0x0004 | 0x0011 => 1,
        0x0003 | 0x0005 | 0x0008 | 0x000D | 0x0015 | 0x0016 | 0x0023 | 0x00A0 => 2,
        0x0006 | 0x0007 | 0x000B | 0x000C | 0x000E | 0x000F | 0x0021 | 0x0068..=0x006F => 4,
        0x001A | 0x001B | 0x001D | 0x001F | 0x0022 => 6,
        0x0002 | 0x0009 | 0x000A | 0x0010 | 0x0020 => 8,
        // 矩形、圆角矩形、椭圆（各含一个保留的）
        0x0030..=0x0037 | 0x0040..=0x0047 | 0x0050..=0x0057 => 8,
        // 弧：矩形再加起止两个角度
        0x0060..=0x0067 => 12,
        _ => 0,
    }
}

/// 跳过一个区域或多边形：开头的 2 个字节是它的长度（含这 2 个字节）。
fn skip_region(r: &mut Reader<'_>) -> Result<(), Error> {
    let size = usize::from(r.u16()?);
    r.skip(size.saturating_sub(2))
}

/// 跳过“1 个字节的个数，后面是这么多字节”的数据（文字）。
fn skip_counted(r: &mut Reader<'_>) -> Result<(), Error> {
    let n = r.u8()?;
    r.skip(usize::from(n))
}

/// 跳过“2 个字节的长度，后面是这么多字节”的数据。
fn skip_sized(r: &mut Reader<'_>) -> Result<(), Error> {
    let n = r.u16()?;
    r.skip(usize::from(n))
}

/// 彩色图案（BkPixPat、PnPixPat、FillPixPat）：只要走过去，里面的像素数据也要量出长度。
fn pix_pat(r: &mut Reader<'_>) -> Result<(), Error> {
    let kind = r.u16()?;
    r.skip(8)?; // 黑白的图案
    match kind {
        1 => {
            let head = r.u16()?;
            let map = read_pixmap(r, head)?;
            if map.pixel_size <= 8 {
                read_table(r, map.pixel_size)?;
            }
            let layout = layout_of(&map, true)?;
            let layout = with_count_width(layout, map.row_bytes, r.data.get(r.at));
            let len = measure(r.data, r.at, &layout)?;
            r.skip(len)
        }
        // 抖动的图案：就一个 RGB 颜色
        2 => r.skip(6),
        other => Err(bad(
            NAME,
            tr_fmt!("不认得图案的类型 {other}", other = other),
        )),
    }
}

/// 位图指令 BitsRect（0x90）、BitsRgn（0x91）、PackBitsRect（0x98）、PackBitsRgn（0x99）、
/// DirectBitsRect（0x9A）、DirectBitsRgn（0x9B）。`placeholder` 说明这条紧跟在 QuickTime 压缩图后面：
/// 写 PICT 的软件在压缩图后面补一块空白位图（像素全是 0），让不认得 QuickTime 的程序至少有东西可画；
/// 认得的程序画了压缩图，就把这块跳过。这种位图读过去，但不画。
fn bitmap<'a>(
    r: &mut Reader<'a>,
    op: u16,
    layout: &mut Layout<'a>,
    placeholder: bool,
) -> Result<(), Error> {
    let direct = matches!(op, 0x9A | 0x9B);
    let packed = !matches!(op, 0x90 | 0x91);
    let masked = matches!(op, 0x91 | 0x99 | 0x9B);
    if direct {
        r.skip(4)?; // baseAddr：恒为 0x000000FF，没有意义
    }
    let head = r.u16()?;
    let (map, palette) = if direct || head & 0x8000 != 0 {
        let map = read_pixmap(r, head)?;
        // 直接像素没有颜色表
        let palette = if map.pixel_size <= 8 {
            read_table(r, map.pixel_size)?
        } else {
            Vec::new()
        };
        (map, palette)
    } else {
        // 不是 PixMap 的是黑白位图：rowBytes 后面只有边框，1 是黑
        let map = PixMap {
            row_bytes: usize::from(head & 0x3FFF),
            bounds: r.rect()?,
            pack_type: 0,
            pixel_size: 1,
            cmp_count: 1,
        };
        (map, vec![WHITE, BLACK])
    };
    let src = r.rect()?;
    let dst = r.rect()?;
    r.skip(2)?; // 传输模式
    if masked {
        skip_region(r)?;
    }
    let row_layout = layout_of(&map, packed)?;
    let row_layout = with_count_width(row_layout, map.row_bytes, r.data.get(r.at));
    let len = measure(r.data, r.at, &row_layout)?;
    let data = r.bytes(len)?;
    if placeholder {
        return Ok(());
    }
    if layout.items.len() >= MAX_ITEMS {
        return Err(bad(NAME, tr("位图指令太多")));
    }
    layout.items.push(Item::Pixels(Run {
        dst,
        crop: crop_of(src, map.bounds),
        layout: row_layout,
        palette,
        data,
    }));
    Ok(())
}

/// 源矩形（在位图的坐标系里）换成以位图左上角为原点的一块；不像样的就取整张。
fn crop_of(src: Rect, bounds: Rect) -> Rect {
    let full = Rect {
        top: 0,
        left: 0,
        bottom: i32::try_from(bounds.height()).unwrap_or(i32::MAX),
        right: i32::try_from(bounds.width()).unwrap_or(i32::MAX),
    };
    let crop = Rect {
        top: (src.top - bounds.top).max(0),
        left: (src.left - bounds.left).max(0),
        bottom: (src.bottom - bounds.top).min(full.bottom),
        right: (src.right - bounds.left).min(full.right),
    };
    if crop.is_empty() {
        full
    } else {
        crop
    }
}

/// QuickTime 压缩图：0x8200，后面是 4 个字节的长度，再是图的数据。
/// 里面依次是版本、变换矩阵、蒙版的信息、ImageDescription 与压缩的数据。
fn quick_time<'a>(r: &mut Reader<'a>, layout: &mut Layout<'a>) -> Result<(), Error> {
    let len = r.len32()?;
    let body = r.bytes(len)?;
    // 里面结构坏了就当没有这幅图，不算整个文件的错
    if let Ok(quick) = quick_image(body) {
        if layout.items.len() >= MAX_ITEMS {
            return Err(bad(NAME, tr("位图指令太多")));
        }
        layout.items.push(Item::Quick(quick));
    }
    Ok(())
}

fn quick_image(body: &[u8]) -> Result<Quick<'_>, Error> {
    let mut q = Reader {
        data: body,
        at: 0,
        origin: 0,
    };
    q.skip(2)?; // 版本
    let mut matrix = [0i32; 9];
    for cell in &mut matrix {
        *cell = q.i32()?;
    }
    let matte = q.len32()?;
    q.skip(8 + 2)?; // 蒙版的矩形、传输模式
    q.skip(8 + 4)?; // 源矩形、精度
    let mask = q.len32()?;
    q.skip(matte)?;
    q.skip(mask)?;

    // ImageDescription
    let desc = q.at;
    let id_size = q.len32()?;
    let codec: [u8; 4] = q.bytes(4)?.try_into().map_err(|_| truncated(NAME))?;
    q.at = desc + 32;
    let width = usize::from(q.u16()?);
    let height = usize::from(q.u16()?);
    q.at = desc + 44;
    let data_size = q.len32()?;
    if id_size < 86 {
        return Err(bad(NAME, tr("ImageDescription 太短")));
    }
    let start = desc.checked_add(id_size).ok_or_else(|| truncated(NAME))?;
    let rest = body.get(start..).ok_or_else(|| truncated(NAME))?;
    let data = if data_size == 0 || data_size > rest.len() {
        rest
    } else {
        &rest[..data_size]
    };

    // 矩阵是 16.16 的定点数，变换 x' = a·x + tx，y' = d·y + ty；旋转与倾斜不管
    let fixed = |i: usize| f64::from(matrix[i]) / 65536.0;
    let (a, d, tx, ty) = (fixed(0), fixed(4), fixed(6), fixed(7));
    let corner = |v: f64| v.round().clamp(-32768.0, 32767.0) as i32;
    let (x0, x1) = (tx, tx + a * width as f64);
    let (y0, y1) = (ty, ty + d * height as f64);
    let dst = Rect {
        top: corner(y0.min(y1)),
        left: corner(x0.min(x1)),
        bottom: corner(y0.max(y1)),
        right: corner(x0.max(x1)),
    };
    Ok(Quick {
        dst,
        codec,
        width,
        height,
        data,
    })
}

/// 读指令，直到图片结束（或出错）。
fn ops<'a>(r: &mut Reader<'a>, v2: bool, layout: &mut Layout<'a>) -> Result<(), Error> {
    // 上一条是不是 QuickTime 压缩图（那么这一条若是位图，就只是补在后面的空白）
    let mut after_quick = false;
    loop {
        let op = if v2 {
            r.align();
            r.u16()?
        } else {
            u16::from(r.u8()?)
        };
        if draws(op) {
            layout.vector = true;
        }
        let placeholder = std::mem::take(&mut after_quick);
        match op {
            0x00FF | 0xFFFF => return Ok(()),
            0x0090 | 0x0091 | 0x0098..=0x009B => bitmap(r, op, layout, placeholder)?,
            0x0012..=0x0014 => pix_pat(r)?,
            0x8200 => {
                quick_time(r, layout)?;
                after_quick = true;
            }
            // 区域、多边形：2 个字节的长度（含自己），后面是数据
            0x0001 | 0x0070..=0x0077 | 0x0080..=0x0087 => skip_region(r)?,
            0x0028 => {
                r.skip(4)?; // 文字的位置
                skip_counted(r)?;
            }
            0x0029 | 0x002A => {
                r.skip(1)?; // 横向或纵向的位移
                skip_counted(r)?;
            }
            0x002B => {
                r.skip(2)?;
                skip_counted(r)?;
            }
            0x00A1 => {
                r.skip(2)?; // 注释的种类
                skip_sized(r)?;
            }
            // 保留的指令：2 个字节的长度，后面是数据
            0x0024..=0x0027 | 0x002C..=0x002F | 0x0092..=0x0097 | 0x009C..=0x009F => {
                skip_sized(r)?;
            }
            0x00A2..=0x00AF => skip_sized(r)?,
            // 保留的指令：4 个字节的长度，后面是数据（含没人认得的 QuickTime 指令）
            0x00D0..=0x00FE | 0x8100..=0x81FF | 0x8201..=0xFFFE => {
                let n = r.len32()?;
                r.skip(n)?;
            }
            // 保留的指令：数据长度是高字节的两倍（0x0C00 的头就是这样的 24 个字节）
            0x0100..=0x7FFF => r.skip(usize::from(op >> 8) * 2)?,
            _ => r.skip(fixed_len(op))?,
        }
        if r.at >= r.data.len() {
            return Err(truncated(NAME));
        }
    }
}

fn scan(data: &[u8], origin: usize, v2: bool) -> Layout<'_> {
    let mut layout = Layout {
        frame: Rect::of(&data[origin + 2..origin + HEAD]),
        items: Vec::new(),
        vector: false,
        problem: None,
    };
    let mut r = Reader {
        data,
        at: origin + HEAD,
        origin,
    };
    if let Err(e) = ops(&mut r, v2, &mut layout) {
        layout.problem = Some(e);
    }
    layout
}

// ---------- 第二遍：解像素，摆到画布上 ----------

/// 一幅图的像素，一行一行地给；要的行号只增不减。
trait RowSource {
    fn row(&mut self, y: usize) -> Result<&[u32], Error>;
}

/// 逐行解 [`Run`] 里的像素数据。
struct PixelRows<'a> {
    run: &'a Run<'a>,
    at: usize,
    /// 下一个要解的行号。
    next: usize,
    /// 打包的行解开后的字节。
    bytes: Vec<u8>,
    /// 最近解出的一行像素。
    pixels: Vec<u32>,
}

impl<'a> PixelRows<'a> {
    fn new(run: &'a Run<'a>) -> Self {
        Self {
            run,
            at: 0,
            next: 0,
            bytes: Vec::new(),
            pixels: Vec::with_capacity(run.layout.width),
        }
    }

    fn decode_next(&mut self) -> Result<(), Error> {
        let run = self.run;
        let (layout, data) = (&run.layout, run.data);
        let bytes: &[u8] = if layout.pack == Pack::Raw {
            let row = data
                .get(self.at..self.at + layout.stored)
                .ok_or_else(|| truncated(NAME))?;
            self.at += layout.stored;
            &row[..layout.need]
        } else {
            let (prefix, n) = count_at(data, self.at, layout.wide_count)?;
            let packed = data
                .get(self.at + prefix..self.at + prefix + n)
                .ok_or_else(|| truncated(NAME))?;
            self.at += prefix + n;
            let unit = if layout.pack == Pack::Words { 2 } else { 1 };
            unpack_bits(packed, unit, layout.need, &mut self.bytes);
            &self.bytes
        };
        convert_row(layout, &run.palette, bytes, &mut self.pixels);
        self.next += 1;
        Ok(())
    }
}

impl RowSource for PixelRows<'_> {
    fn row(&mut self, y: usize) -> Result<&[u32], Error> {
        if y >= self.run.layout.rows {
            return Err(bad(NAME, tr("要的行超出了位图")));
        }
        while self.next <= y {
            self.decode_next()?;
        }
        Ok(&self.pixels)
    }
}

/// 已经解好的整幅图（QuickTime 的 JPEG、PNG）。
struct BitmapRows(Bitmap);

impl RowSource for BitmapRows {
    fn row(&mut self, y: usize) -> Result<&[u32], Error> {
        let w = self.0.w;
        self.0
            .px
            .get(y * w..(y + 1) * w)
            .ok_or_else(|| bad(NAME, tr("要的行超出了位图")))
    }
}

/// 解 QuickTime 压缩图。
fn decode_quick(quick: &Quick<'_>) -> Result<Bitmap, Error> {
    match &quick.codec {
        b"jpeg" => Ok(jpeg::decode_unrotated(quick.data)?.bmp),
        b"png " => png::decode(quick.data)?
            .frames
            .into_iter()
            .next()
            .map(|frame| frame.bmp)
            .ok_or_else(|| bad(NAME, tr("QuickTime 里的 PNG 没有图像"))),
        other => Err(bad(
            NAME,
            tr_fmt!(
                "里面的 QuickTime 图像用「{}」压缩，只认 JPEG 与 PNG",
                String::from_utf8_lossy(other).trim()
            ),
        )),
    }
}

/// 把预乘的 `src` 盖到 `dst` 上；返回这个像素是不是半透明（或全透明）。
fn over(dst: &mut u32, src: u32) -> bool {
    let alpha = src >> 24;
    if alpha == 0xFF {
        *dst = src;
        return false;
    }
    if alpha != 0 {
        let keep = 255 - alpha;
        let old = *dst;
        let mix = |shift: u32| {
            let s = src >> shift & 0xFF;
            let d = old >> shift & 0xFF;
            (s + (d * keep + 127) / 255).min(255) << shift
        };
        *dst = mix(24) | mix(16) | mix(8) | mix(0);
    }
    true
}

struct Canvas {
    /// 边框里的画布范围（图片坐标）。
    frame: Rect,
    w: usize,
    h: usize,
    /// 预乘的 ARGB；0 是还没画过的地方。
    px: Vec<u32>,
    /// 画过半透明的像素。
    translucent: bool,
    /// 还能画多少个像素。
    budget: u64,
}

impl Canvas {
    fn new(frame: Rect, w: usize, h: usize) -> Self {
        Self {
            frame,
            w,
            h,
            px: vec![0; w * h],
            translucent: false,
            budget: PAINT_BUDGET,
        }
    }

    /// 图片坐标换成画布上的列（`horizontal`）或行；坐标相对边框，按画布比边框大的倍数放大，向下取整。
    fn map(&self, v: i32, horizontal: bool) -> i64 {
        let (origin, span, extent) = if horizontal {
            (self.frame.left, self.frame.width(), self.w)
        } else {
            (self.frame.top, self.frame.height(), self.h)
        };
        (i64::from(v) - i64::from(origin)) * extent as i64 / span as i64
    }

    /// 把 `source` 里 `crop` 那一块（最近邻缩放）铺到 `dst` 上。超出预算返回 `Ok(false)`，什么也没画。
    fn paint(&mut self, dst: Rect, crop: Rect, source: &mut impl RowSource) -> Result<bool, Error> {
        let (x0, x1) = (self.map(dst.left, true), self.map(dst.right, true));
        let (y0, y1) = (self.map(dst.top, false), self.map(dst.bottom, false));
        if x1 <= x0 || y1 <= y0 {
            return Ok(true);
        }
        let (from_x, to_x) = (x0.max(0), x1.min(self.w as i64));
        let (from_y, to_y) = (y0.max(0), y1.min(self.h as i64));
        if to_x <= from_x || to_y <= from_y {
            return Ok(true);
        }
        let area = (to_x - from_x) as u64 * (to_y - from_y) as u64;
        if area > self.budget {
            return Ok(false);
        }
        self.budget -= area;
        let (src_w, src_h) = (crop.width() as i64, crop.height() as i64);
        let columns: Vec<usize> = (from_x..to_x)
            .map(|x| (i64::from(crop.left) + (x - x0) * src_w / (x1 - x0)) as usize)
            .collect();
        for y in from_y..to_y {
            let sy = i64::from(crop.top) + (y - y0) * src_h / (y1 - y0);
            let row = source.row(sy as usize)?;
            let line = &mut self.px[y as usize * self.w..][..self.w];
            for (d, &sx) in line[from_x as usize..to_x as usize]
                .iter_mut()
                .zip(&columns)
            {
                self.translucent |= over(d, row[sx]);
            }
        }
        Ok(true)
    }
}

/// 一比几：画布比边框大多少倍。
#[derive(Clone, Copy)]
struct Ratio {
    num: u64,
    den: u64,
}

impl Ratio {
    const ONE: Self = Self { num: 1, den: 1 };

    /// 两个比里大的那个。
    fn max(self, num: usize, den: usize) -> Self {
        let (num, den) = (num as u64, den.max(1) as u64);
        if num * self.den > self.num * den {
            Self { num, den }
        } else {
            self
        }
    }

    /// `n` 乘上这个比，向上取整。
    fn scale(self, n: usize) -> usize {
        (n as u64 * self.num).div_ceil(self.den) as usize
    }
}

/// 没有位图可画时的错误。
fn nothing_to_show(vector: bool, problem: Option<Error>) -> Error {
    if let Some(e) = problem {
        return e;
    }
    if vector {
        bad(
            NAME,
            tr("里面只有线、形状、文字这些矢量绘图指令，没有位图，Pikna 画不出来"),
        )
    } else {
        bad(NAME, tr("里面没有位图"))
    }
}

fn render(layout: Layout<'_>) -> Result<Decoded, Error> {
    let Layout {
        frame,
        items,
        vector,
        problem,
    } = layout;
    let placed = || items.iter().filter(|item| !item.dst().is_empty());
    let Some(union) = placed().map(Item::dst).reduce(Rect::union) else {
        return Err(nothing_to_show(vector, problem));
    };
    // 边框与位图合起来是画布；边框比位图占的地方大 64 倍以上多半是写错了，不要
    let area = if frame.is_empty() || frame.area() > 64 * union.area() {
        union
    } else {
        frame.union(union)
    };
    // 位图的像素比目的矩形多多少，画布就放大多少，免得把位图缩小
    let (mut across, mut down) = (Ratio::ONE, Ratio::ONE);
    for item in placed() {
        let (w, h) = item.source_size();
        across = across.max(w, item.dst().width());
        down = down.max(h, item.dst().height());
    }
    let (w, h) = (across.scale(area.width()), down.scale(area.height()));
    check_size(w, h)?;
    let mut canvas = Canvas::new(area, w, h);

    let mut notes = Vec::new();
    let mut painted = 0;
    let mut first_failure = None;
    for item in placed() {
        let done = match item {
            Item::Pixels(run) => canvas.paint(run.dst, run.crop, &mut PixelRows::new(run)),
            Item::Quick(quick) => match decode_quick(quick) {
                Ok(bmp) => {
                    let crop = Rect {
                        top: 0,
                        left: 0,
                        bottom: i32::try_from(bmp.h).unwrap_or(i32::MAX),
                        right: i32::try_from(bmp.w).unwrap_or(i32::MAX),
                    };
                    canvas.paint(quick.dst, crop, &mut BitmapRows(bmp))
                }
                Err(e) => {
                    first_failure.get_or_insert(e);
                    continue;
                }
            },
        };
        if done? {
            painted += 1;
        } else {
            notes.push(tr("位图太多，画不过来，后面的没有画").to_owned());
            break;
        }
    }
    if painted == 0 {
        return Err(first_failure.unwrap_or_else(|| nothing_to_show(vector, problem)));
    }
    if vector {
        notes.insert(
            0,
            tr("里面还有线、形状、文字这些矢量绘图指令，Pikna 不画，只显示了其中的位图").to_owned(),
        );
    }
    if let Some(e) = first_failure {
        notes.push(tr_fmt!("有的位图没画出来（{}）", e.reason()));
    }
    if let Some(e) = problem {
        notes.push(tr_fmt!(
            "文件读到一半出了问题（{}），只显示了读得出来的部分",
            e.reason()
        ));
    }

    // 没画到的地方：带 Alpha 的图留着透明，别的是白纸
    let Canvas {
        mut px,
        w,
        h,
        translucent,
        ..
    } = canvas;
    if !translucent {
        for p in px.iter_mut().filter(|p| **p == 0) {
            *p = WHITE;
        }
    }
    let opaque = px.iter().all(|p| p >> 24 == 0xFF);
    let mut decoded = Decoded::still(NAME, Bitmap::from_argb(w, h, px, opaque));
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    Ok(decoded)
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    // 能走到这里，说明认文件时通过了；第一版靠扩展名才认得出，这里就当有扩展名
    let (origin, v2) = locate(data, true).ok_or_else(|| bad(NAME, tr("不是 PICT 文件")))?;
    render(scan(data, origin, v2))
}
