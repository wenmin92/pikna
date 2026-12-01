//! Amiga 的 IFF 图像（`.iff`、`.lbm`、`.ilbm`）：位面交错的 ILBM、Deluxe Paint 在 PC 上存的逐字节的 PBM，
//! 以及 ANIM 动画的第一帧。
//!
//! 文件是一串“块”：4 字节标识、4 字节大端长度、数据，长度是奇数的后面补一个字节。用到的有 BMHD（宽、高、
//! 位面数、遮罩与压缩方式）、CMAP（调色板）、CAMG（Amiga 的显示模式，这里只看 HAM 与 EHB 两个标志）、BODY（图像）。
//!
//! 读得出的几种图：
//! - 1 到 8 个位面的调色板图（位面 0 是颜色序号的最低位）；
//! - EHB（Extra Half-Brite）：6 个位面，后 32 种颜色是前 32 种的一半亮度，不看文件里存的；
//! - HAM（Hold-And-Modify）：6 个位面（HAM6）或 8 个位面（HAM8）。像素的高两位说明这一格是取调色板里的颜色，
//!   还是只改前一格红、绿、蓝里的一个分量；每行从调色板的第 0 种颜色开始；
//! - 24 位与 32 位的真彩色（32 位的后 8 个位面是透明度）；
//! - 遮罩：遮罩位面（1 是不透明）与“透明色”两种。
//!
//! 压缩只有 ByteRun1 一种。早年的程序把 4 位的颜色存成“高 4 位有值、低 4 位是 0”的字节（0xF0 代表最亮），
//! 调色板整个都是这样的就把高 4 位复制到低 4 位（Amiga 自己的 ilbm.datatype 与 netpbm 也认出这种情况），
//! 不然白色只有 94% 的亮度。不认的：每行换调色板的 PCHG、SHAM、CTBL（只提醒一句），直接色 DCOL，ACBM。

use super::{bad, finish, truncated};
use crate::codec::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt};

const NAME: &str = "IFF";
const NAME_ILBM: &str = "IFF ILBM";
const NAME_PBM: &str = "IFF PBM";

/// CAMG 里的 HAM 与 EHB 标志。
const CAMG_HAM: u32 = 0x800;
const CAMG_EHB: u32 = 0x80;

/// 像素的宽高比偏离正方形到这个倍数以上，信息条里才提醒。
const ASPECT_NOTE_RATIO: f32 = 1.3;

/// 是不是 IFF 里这几种图：`FORM`、长度、类型。ACBM 也认下来，只为了能说清楚它为什么打不开。
pub fn is_iff(data: &[u8]) -> bool {
    data.len() >= 12
        && data.starts_with(b"FORM")
        && matches!(&data[8..12], b"ILBM" | b"PBM " | b"ANIM" | b"ACBM")
}

/// 一个块：标识与数据。
type Chunk<'a> = ([u8; 4], &'a [u8]);

/// 顺着块一个个往下读。最后一个块比文件还长（被截断）就给文件里有的那部分，由用它的人判断够不够。
fn chunks(mut rest: &[u8]) -> impl Iterator<Item = Chunk<'_>> {
    std::iter::from_fn(move || {
        let head = rest.get(..8)?;
        let id = [head[0], head[1], head[2], head[3]];
        let len = usize::try_from(u32::from_be_bytes([head[4], head[5], head[6], head[7]])).ok()?;
        let after = &rest[8..];
        let body = &after[..len.min(after.len())];
        // 奇数长度后面补了一个字节
        rest = after.get(len.checked_add(len & 1)?..).unwrap_or(&[]);
        Some((id, body))
    })
}

/// 文件里挑出来要用的块。
#[derive(Default)]
struct Parts<'a> {
    bmhd: Option<&'a [u8]>,
    cmap: Option<&'a [u8]>,
    camg: Option<u32>,
    body: Option<&'a [u8]>,
    /// 有 PCHG、SHAM 或 CTBL（每行换调色板）。
    per_line_palette: bool,
    /// 有 DCOL（非官方的直接色）。
    direct_color: bool,
}

fn scan(data: &[u8]) -> Parts<'_> {
    let mut parts = Parts::default();
    for (id, body) in chunks(data) {
        match &id {
            b"BMHD" => parts.bmhd = parts.bmhd.or(Some(body)),
            b"CMAP" => parts.cmap = parts.cmap.or(Some(body)),
            b"CAMG" => {
                parts.camg = parts.camg.or(body
                    .get(..4)
                    .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])));
            }
            b"BODY" => parts.body = parts.body.or(Some(body)),
            b"PCHG" | b"SHAM" | b"CTBL" => parts.per_line_palette = true,
            b"DCOL" => parts.direct_color = true,
            _ => {}
        }
    }
    parts
}

/// BMHD 里用得到的几项。
struct Header {
    w: usize,
    h: usize,
    planes: usize,
    masking: u8,
    compressed: bool,
    transparent: usize,
    aspect: (u8, u8),
}

fn header(bmhd: &[u8]) -> Result<Header, Error> {
    if bmhd.len() < 20 {
        return Err(bad(NAME, tr("图像头（BMHD）不完整")));
    }
    let be16 = |at: usize| usize::from(u16::from_be_bytes([bmhd[at], bmhd[at + 1]]));
    let compression = bmhd[10];
    if compression > 1 {
        return Err(bad(
            NAME,
            tr_fmt!(
                "压缩方式 {compression} 不认识（只认不压缩与 ByteRun1）",
                compression = compression
            ),
        ));
    }
    let masking = bmhd[9];
    if masking > 3 {
        return Err(bad(
            NAME,
            tr_fmt!("遮罩方式 {masking} 不认识", masking = masking),
        ));
    }
    Ok(Header {
        w: be16(0),
        h: be16(2),
        planes: usize::from(bmhd[8]),
        masking,
        compressed: compression == 1,
        transparent: be16(12),
        aspect: (bmhd[14], bmhd[15]),
    })
}

/// 颜色怎么从序号变成 RGB。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// 序号查调色板（ILBM 的 1 到 8 个位面，或 PBM）。
    Indexed,
    /// 6 个位面：序号的最高位是 1 的，取低 5 位那种颜色的一半亮度。
    Ehb,
    /// 序号的低 `value_bits` 位是颜色序号或分量的值，再高的两位是动作。
    Ham { value_bits: usize },
    /// 红、绿、蓝各 8 个位面依次排开，有的再跟 8 个位面的透明度。
    Deep { alpha: bool },
}

fn mode(pbm: bool, planes: usize, camg: Option<u32>, cmap_colors: usize) -> Result<Mode, Error> {
    if pbm {
        return if planes == 8 {
            Ok(Mode::Indexed)
        } else {
            Err(bad(
                NAME,
                tr_fmt!(
                    "PBM 型的 IFF 每像素必须是 8 位，这个是 {planes} 位",
                    planes = planes
                ),
            ))
        };
    }
    match planes {
        24 => Ok(Mode::Deep { alpha: false }),
        32 => Ok(Mode::Deep { alpha: true }),
        1..=8 => {
            let flags = camg.unwrap_or(0);
            // 没有 CAMG 的老文件：6 个位面、调色板只有 32 种颜色，只可能是 EHB
            let looks_ehb = camg.is_none() && planes == 6 && (1..=32).contains(&cmap_colors);
            Ok(if flags & CAMG_HAM != 0 && planes >= 3 {
                Mode::Ham {
                    value_bits: planes - 2,
                }
            } else if (flags & CAMG_EHB != 0 && planes >= 2) || looks_ehb {
                Mode::Ehb
            } else {
                Mode::Indexed
            })
        }
        0 => Err(bad(NAME, tr("文件里只有调色板，没有图像"))),
        _ => Err(bad(
            NAME,
            tr_fmt!(
                "不支持 {planes} 个位面的图（只认 1 到 8 个，以及 24、32 个）",
                planes = planes
            ),
        )),
    }
}

/// 调色板：CMAP 里的三字节一组；整个都是“高 4 位有值”的就把高 4 位复制到低 4 位。
/// `used` 是用得到的颜色数，只看这些，后面多出来的（HAM6 的文件常带着 32 种）不算。
fn read_palette(cmap: Option<&[u8]>, used: usize) -> Vec<[u8; 3]> {
    let mut colors: Vec<[u8; 3]> = cmap
        .unwrap_or_default()
        .chunks_exact(3)
        .take(used)
        .map(|c| [c[0], c[1], c[2]])
        .collect();
    if cmap.is_none() {
        // 没有调色板：按序号给一把灰度
        colors = (0..used)
            .map(|i| {
                let v = (i * 255 / used.saturating_sub(1).max(1)) as u8;
                [v, v, v]
            })
            .collect();
    } else if colors.iter().flatten().all(|c| c & 0x0F == 0) {
        for c in colors.iter_mut().flatten() {
            *c |= *c >> 4;
        }
    }
    colors.resize(used, [0, 0, 0]);
    colors
}

/// ByteRun1 的解码器，按需要的字节数一段段地取。规范说一个游程不跨位面行，
/// 个别程序写出来的文件会跨，所以没用完的游程留到下一段接着用。
struct Unpacker<'a> {
    data: &'a [u8],
    at: usize,
    compressed: bool,
    /// 还要重复的字节与次数。
    run: (u8, usize),
    /// 还要原样照抄的字节数。
    literal: usize,
}

impl Unpacker<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        let end = self.at.checked_add(n).ok_or_else(|| truncated(NAME))?;
        let bytes = self.data.get(self.at..end).ok_or_else(|| truncated(NAME))?;
        self.at = end;
        Ok(bytes)
    }

    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        if !self.compressed {
            out.copy_from_slice(self.take(out.len())?);
            return Ok(());
        }
        let mut n = 0;
        while n < out.len() {
            let want = out.len() - n;
            if self.run.1 > 0 {
                let count = self.run.1.min(want);
                out[n..n + count].fill(self.run.0);
                self.run.1 -= count;
                n += count;
            } else if self.literal > 0 {
                let count = self.literal.min(want);
                out[n..n + count].copy_from_slice(self.take(count)?);
                self.literal -= count;
                n += count;
            } else {
                // 控制字节 n（有符号）：0 到 127 是后面 n+1 个字节照抄，-127 到 -1 是后面一个字节重复 1-n 次，
                // -128 什么也不做
                let control = self.take(1)?[0] as i8;
                match control {
                    0..=127 => self.literal = usize::from(control.unsigned_abs()) + 1,
                    -127..=-1 => {
                        let value = self.take(1)?[0];
                        self.run = (value, usize::from(control.unsigned_abs()) + 1);
                    }
                    i8::MIN => {}
                }
            }
        }
        Ok(())
    }
}

/// 一行里第 `x` 个像素在 `count` 个位面上的位拼成的数，从位面 `first` 数起，位面 `first` 是最低位。
fn bits_at(row: &[u8], plane_bytes: usize, first: usize, count: usize, x: usize) -> usize {
    let mask = 0x80u8 >> (x & 7);
    let at = x >> 3;
    (0..count).fold(0, |acc, p| {
        acc | (usize::from(row[(first + p) * plane_bytes + at] & mask != 0) << p)
    })
}

/// HAM 里一个 `bits` 位的分量值放大到 0 到 255。
fn expand(value: usize, bits: usize) -> u8 {
    let max = (1usize << bits) - 1;
    ((value * 255 + max / 2) / max) as u8
}

/// 一段图的说明：什么都认得，就看有哪些地方与原来的图不一样。
fn describe(head: &Header, parts: &Parts, anim: Option<&str>) -> Option<String> {
    let mut notes: Vec<String> = Vec::new();
    notes.extend(anim.map(str::to_owned));
    if parts.per_line_palette {
        notes.push(
            tr("文件里有每行换调色板的数据（PCHG、SHAM 或 CTBL），这里没有用上，颜色可能与原图有出入")
                .into(),
        );
    }
    let (x, y) = head.aspect;
    if x > 0 && y > 0 {
        let ratio = f32::from(x) / f32::from(y);
        if ratio.max(1.0 / ratio) >= ASPECT_NOTE_RATIO {
            notes.push(tr_fmt!("像素的宽高比是 {x}:{y}（Amiga 的显示像素不是正方形），这里按正方形像素显示，画面比例与原来在 Amiga 上看到的不同", x = x, y = y));
        }
    }
    (!notes.is_empty()).then(|| notes.join(clause_sep()))
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let kind = data.get(8..12).ok_or_else(|| truncated(NAME))?;
    match kind {
        b"ILBM" => decode_form(&data[12..], false, None),
        b"PBM " => decode_form(&data[12..], true, None),
        b"ANIM" => {
            // 第一帧是完整的 ILBM，后面的帧只存与前一帧的差，不去还原
            let (_, first) = chunks(&data[12..])
                .find(|(id, body)| id == b"FORM" && body.starts_with(b"ILBM"))
                .ok_or_else(|| bad(NAME, tr("动画里找不到第一帧的图像")))?;
            decode_form(&first[4..], false, Some(tr("动画，只显示第一帧")))
        }
        _ => Err(bad(NAME, tr("ACBM（各位面分开存放的 IFF 图）不支持"))),
    }
}

/// 解一份 FORM 里的块（已经去掉了 `FORM`、长度与类型）。
fn decode_form(data: &[u8], pbm: bool, anim: Option<&str>) -> Result<Decoded, Error> {
    let parts = scan(data);
    let head = header(
        parts
            .bmhd
            .ok_or_else(|| bad(NAME, tr("缺少图像头（BMHD）")))?,
    )?;
    if parts.direct_color {
        return Err(bad(NAME, tr("直接色（DCOL）的 IFF 不支持")));
    }
    let cmap_colors = parts.cmap.map_or(0, |c| c.len() / 3);
    let mode = mode(pbm, head.planes, parts.camg, cmap_colors)?;
    let body = parts
        .body
        .ok_or_else(|| bad(NAME, tr("缺少图像数据（BODY）")))?;
    check_size(head.w, head.h)?;

    // 每行：一个位面占的字节数（补到偶数），位面数（PBM 当作一个“位面”，每像素一个字节），遮罩位面
    let plane_bytes = if pbm {
        head.w.div_ceil(2) * 2
    } else {
        head.w.div_ceil(16) * 2
    };
    let mask_plane = !pbm && head.masking == 1;
    let units = if pbm {
        1
    } else {
        head.planes + usize::from(mask_plane)
    };
    let row_bytes = units * plane_bytes;
    // 先看数据够不够，免得几个字节的文件白白占下几百 MiB：ByteRun1 最多把 2 个字节变成 128 个
    let needed = row_bytes.saturating_mul(head.h);
    let available = if head.compressed {
        body.len().saturating_mul(64)
    } else {
        body.len()
    };
    if available < needed {
        return Err(truncated(NAME));
    }

    // 调色板：索引型与 EHB 要 2^位面数种，HAM 要 2^分量位数种
    let palette_size = match mode {
        Mode::Indexed | Mode::Ehb => 1usize << head.planes,
        Mode::Ham { value_bits } => 1usize << value_bits,
        Mode::Deep { .. } => 0,
    };
    let stored = match mode {
        // EHB 后一半是算出来的，只看前一半
        Mode::Ehb => palette_size / 2,
        _ => palette_size,
    };
    let mut palette = read_palette(parts.cmap, stored);
    if mode == Mode::Ehb {
        palette.extend(palette.clone().iter().map(|c| c.map(|v| v >> 1)));
    }

    let mut unpacker = Unpacker {
        data: body,
        at: 0,
        compressed: head.compressed,
        run: (0, 0),
        literal: 0,
    };
    let mut row = vec![0u8; row_bytes];
    let mut rgba = Vec::with_capacity(head.w * head.h * 4);
    for _ in 0..head.h {
        for unit in row.chunks_exact_mut(plane_bytes) {
            unpacker.fill(unit)?;
        }
        // 遮罩位面里的 0 是不要的像素
        let masked_out = |x: usize| {
            mask_plane && row[head.planes * plane_bytes + (x >> 3)] & (0x80 >> (x & 7)) == 0
        };
        match mode {
            Mode::Indexed | Mode::Ehb => {
                for x in 0..head.w {
                    let index = if pbm {
                        usize::from(row[x])
                    } else {
                        bits_at(&row, plane_bytes, 0, head.planes, x)
                    };
                    let [r, g, b] = palette[index];
                    // “透明色”也是不要的像素
                    let hidden = masked_out(x) || (head.masking == 2 && index == head.transparent);
                    rgba.extend([r, g, b, if hidden { 0 } else { 255 }]);
                }
            }
            Mode::Ham { value_bits } => {
                let mut rgb = palette[0];
                for x in 0..head.w {
                    let index = bits_at(&row, plane_bytes, 0, head.planes, x);
                    let value = index & ((1 << value_bits) - 1);
                    match index >> value_bits {
                        0 => rgb = palette[value],
                        1 => rgb[2] = expand(value, value_bits),
                        2 => rgb[0] = expand(value, value_bits),
                        _ => rgb[1] = expand(value, value_bits),
                    }
                    rgba.extend([rgb[0], rgb[1], rgb[2], if masked_out(x) { 0 } else { 255 }]);
                }
            }
            Mode::Deep { alpha } => {
                for x in 0..head.w {
                    let channel = |first: usize| bits_at(&row, plane_bytes, first, 8, x) as u8;
                    let a = if alpha { channel(24) } else { 255 };
                    rgba.extend([
                        channel(0),
                        channel(8),
                        channel(16),
                        if masked_out(x) { 0 } else { a },
                    ]);
                }
            }
        }
    }

    let mut decoded = finish(
        if pbm { NAME_PBM } else { NAME_ILBM },
        head.w,
        head.h,
        &rgba,
    );
    decoded.note = describe(&head, &parts, anim);
    Ok(decoded)
}
