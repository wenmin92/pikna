//! Radiance HDR（RGBE）与 PFM：浮点图像，亮度可以远远超过 1。
//!
//! 两种格式都先当作线性光的浮点数读出，再扫一遍统计亮度分布，交给 [`tonemap`](super::tonemap)
//! 压进屏幕能显示的范围：数值没超出普通图像范围的原样按 sRGB 编码，超出的用 Reinhard 算子压缩。
//!
//! Radiance 的像素是 4 字节的 RGBE：三个 8 位尾数共用一个指数。整幅图就以这 4 字节的形式留在内存里，
//! 用到时才换成浮点；加上输出的每像素 4 字节，正是 [`check_size`] 假定的每像素 8 字节。
//! PFM 的像素本身就是浮点，直接在文件数据上读，不另存一份。

use std::fmt::Display;

use pikna_raster::Bitmap;

use super::tonemap;
use super::{check_size, Decoded, Error};
use crate::i18n::{tr, tr_fmt};

/// 头部（魔数、`KEY=VALUE`、注释、分辨率）总长的上限：真实文件只有几行。
const MAX_HEADER: usize = 64 << 10;
/// 单边长度的上限；再大的由 [`check_size`] 按总像素数挡。
const MAX_EDGE: usize = 1 << 20;

/// 是 Radiance 图片：第一行是 `#?RADIANCE`（老版本写 `#?RGBE`）。
pub fn is_radiance(data: &[u8]) -> bool {
    data.starts_with(b"#?RADIANCE") || data.starts_with(b"#?RGBE")
}

/// 是 PFM：`PF`（彩色）或 `Pf`（灰度），后面跟空白。
pub fn is_pfm(data: &[u8]) -> bool {
    matches!(data, [b'P', b'F' | b'f', sep, ..] if sep.is_ascii_whitespace())
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if is_radiance(data) {
        radiance(data)
    } else if is_pfm(data) {
        pfm(data)
    } else {
        Err(Error::Unrecognized)
    }
}

fn bad(format: &str, why: impl Display) -> Error {
    Error::Failed(format!("{format}: {why}"))
}

fn truncated(format: &str) -> Error {
    bad(format, tr("文件被截断"))
}

/// 两遍处理一幅浮点图（见 [`tonemap::render`]）：`pixel(x, y)` 给出输出图上 `(x, y)` 处的线性光 RGB。
fn render(
    w: usize,
    h: usize,
    format: &'static str,
    pixel: impl Fn(usize, usize) -> [f32; 3],
) -> Decoded {
    let (px, compressed) = tonemap::render(w, h, pixel);
    let mut decoded = Decoded::still(format, Bitmap::from_argb(w, h, px, true));
    if compressed {
        decoded.note = Some(tonemap::COMPRESSED_NOTE.tr().into());
    }
    decoded
}

// ---------- Radiance ----------

const RADIANCE: &str = "HDR";

/// 取出下一行（去掉行尾的换行与回车）。
fn line<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let window = &rest[..rest.len().min(MAX_HEADER)];
    let end = window.iter().position(|&b| b == b'\n')?;
    let text = &rest[..end];
    *rest = &rest[end + 1..];
    Some(text.strip_suffix(b"\r").unwrap_or(text))
}

/// 像素的摆法：分辨率那一行，例如 `-Y 512 +X 768`。第一个轴是“行”（一段段存放的扫描线）的方向，
/// 第二个轴是扫描线内部的方向；`-Y` 是从上往下，`+X` 是从左往右。
/// 常见的只有 `-Y h +X w`，别的 7 种（翻转、转置）也都能认。
struct Layout {
    w: usize,
    h: usize,
    /// 扫描线是图像的一行（`Y` 在前）；否则是一列。
    rows: bool,
    /// 第一个轴、第二个轴的符号是不是负号。
    negative: [bool; 2],
    /// 扫描线的条数，与每条的像素数。
    lines: usize,
    per_line: usize,
}

impl Layout {
    fn parse(text: &[u8]) -> Option<Layout> {
        let mut words = std::str::from_utf8(text).ok()?.split_ascii_whitespace();
        let (a, n, b, m) = (words.next()?, words.next()?, words.next()?, words.next()?);
        if words.next().is_some() {
            return None;
        }
        // "-Y" → (是不是负号, 轴)
        let axis = |word: &str| match word.as_bytes() {
            [sign @ (b'+' | b'-'), axis @ (b'X' | b'Y')] => Some((*sign == b'-', *axis)),
            _ => None,
        };
        let ((neg_a, axis_a), (neg_b, axis_b)) = (axis(a)?, axis(b)?);
        if axis_a == axis_b {
            return None;
        }
        let (lines, per_line): (usize, usize) = (n.parse().ok()?, m.parse().ok()?);
        let rows = axis_a == b'Y';
        let (w, h) = if rows {
            (per_line, lines)
        } else {
            (lines, per_line)
        };
        let ok = |n: usize| (1..=MAX_EDGE).contains(&n);
        (ok(w) && ok(h)).then_some(Layout {
            w,
            h,
            rows,
            negative: [neg_a, neg_b],
            lines,
            per_line,
        })
    }

    /// 输出图上 `(x, y)` 处的像素在第几条扫描线的第几个位置。
    fn locate(&self, x: usize, y: usize) -> (usize, usize) {
        let [neg_a, neg_b] = self.negative;
        let flip = |v: usize, len: usize, flipped: bool| if flipped { len - 1 - v } else { v };
        if self.rows {
            // `-Y`：第一条线在最上面；`+X`：位置从左往右
            (flip(y, self.h, !neg_a), flip(x, self.w, neg_b))
        } else {
            // `+X`：第一条线在最左边；`-Y`：位置从上往下
            (flip(x, self.w, neg_a), flip(y, self.h, !neg_b))
        }
    }
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], Error> {
    let (head, tail) = rest
        .split_at_checked(n)
        .ok_or_else(|| truncated(RADIANCE))?;
    *rest = tail;
    Ok(head)
}

fn take_byte(rest: &mut &[u8]) -> Result<u8, Error> {
    Ok(take(rest, 1)?[0])
}

/// 解开一条扫描线，输出成逐像素的 RGBE。
///
/// 新式行压缩（宽度 8 到 32767）：先是 `02 02 宽度(2 字节)`，再把 R、G、B、E 四个通道各自压缩一遍；
/// 压缩包的第一个字节大于 128 是游程（重复后面那 1 字节 `n - 128` 次），否则是 `n` 个原样的字节。
/// 其余的是平铺的 4 字节像素，其中 `1 1 1 n` 表示把前一个像素再重复 `n` 次（连续出现时 `n` 逐次放大 256 倍）。
fn scanline(rest: &mut &[u8], out: &mut [u8]) -> Result<(), Error> {
    let len = out.len() / 4;
    let overrun = || bad(RADIANCE, tr("扫描线的数据超出了宽度"));
    // 前两个字节是 02 02、第三个字节最高位为 0：这就是新式压缩（平铺的像素里不会有这样的开头，
    // 因为 RGB 三个分量里至少有一个不小于 128）；写明的宽度对不上就是损坏
    if (8..0x8000).contains(&len) && matches!(rest, [2, 2, hi, _, ..] if hi & 0x80 == 0) {
        let head = take(rest, 4)?;
        if usize::from(head[2]) << 8 | usize::from(head[3]) != len {
            return Err(bad(RADIANCE, tr("扫描线写明的宽度对不上")));
        }
        for channel in 0..4 {
            let mut x = 0;
            while x < len {
                let count = usize::from(take_byte(rest)?);
                if count > 128 {
                    let (n, v) = (count - 128, take_byte(rest)?);
                    if x + n > len {
                        return Err(overrun());
                    }
                    for i in x..x + n {
                        out[i * 4 + channel] = v;
                    }
                    x += n;
                } else {
                    if count == 0 {
                        return Err(bad(RADIANCE, tr("压缩包的长度为 0")));
                    }
                    if x + count > len {
                        return Err(overrun());
                    }
                    for (i, &v) in take(rest, count)?.iter().enumerate() {
                        out[(x + i) * 4 + channel] = v;
                    }
                    x += count;
                }
            }
        }
        return Ok(());
    }
    let (mut x, mut shift) = (0, 0u32);
    while x < len {
        let px: [u8; 4] = take(rest, 4)?.try_into().map_err(|_| truncated(RADIANCE))?;
        if px[..3] == [1, 1, 1] {
            if x == 0 {
                return Err(bad(RADIANCE, tr("重复标记前面没有像素")));
            }
            if shift > 16 {
                return Err(bad(RADIANCE, tr("重复标记连用得太多")));
            }
            let n = usize::from(px[3]) << shift;
            if x + n > len {
                return Err(overrun());
            }
            let previous = [
                out[x * 4 - 4],
                out[x * 4 - 3],
                out[x * 4 - 2],
                out[x * 4 - 1],
            ];
            for i in x..x + n {
                out[i * 4..i * 4 + 4].copy_from_slice(&previous);
            }
            x += n;
            shift += 8;
        } else {
            out[x * 4..x * 4 + 4].copy_from_slice(&px);
            x += 1;
            shift = 0;
        }
    }
    Ok(())
}

fn radiance(data: &[u8]) -> Result<Decoded, Error> {
    let mut rest = data;
    line(&mut rest).ok_or_else(|| truncated(RADIANCE))?; // 魔数
    loop {
        let text = line(&mut rest).ok_or_else(|| truncated(RADIANCE))?;
        if data.len() - rest.len() > MAX_HEADER {
            return Err(bad(RADIANCE, tr("文件头太长")));
        }
        if text.is_empty() {
            break;
        }
        match text.strip_prefix(b"FORMAT=") {
            None | Some(b"32-bit_rle_rgbe") => {}
            Some(b"32-bit_rle_xyze") => return Err(bad(RADIANCE, tr("不支持 XYZE 色彩空间"))),
            Some(other) => {
                let other = String::from_utf8_lossy(other);
                return Err(bad(
                    RADIANCE,
                    tr_fmt!("不认识的像素格式 {other}", other = format!("{:.40}", other)),
                ));
            }
        }
    }
    let resolution = line(&mut rest).ok_or_else(|| truncated(RADIANCE))?;
    let layout =
        Layout::parse(resolution).ok_or_else(|| bad(RADIANCE, tr("分辨率那一行看不懂")))?;
    check_size(layout.w, layout.h)?;

    let mut rgbe = vec![0; layout.lines * layout.per_line * 4];
    for out in rgbe.chunks_exact_mut(layout.per_line * 4) {
        scanline(&mut rest, out)?;
    }

    // 指数 e 对应的倍率 2^(e - 136)；e = 0 表示整个像素是 0
    let factor: [f32; 256] = std::array::from_fn(|e| {
        if e == 0 {
            0.0
        } else {
            (e as f32 - 136.0).exp2()
        }
    });
    Ok(render(layout.w, layout.h, RADIANCE, |x, y| {
        let (line, at) = layout.locate(x, y);
        let i = (line * layout.per_line + at) * 4;
        let f = factor[usize::from(rgbe[i + 3])];
        [
            f32::from(rgbe[i]) * f,
            f32::from(rgbe[i + 1]) * f,
            f32::from(rgbe[i + 2]) * f,
        ]
    }))
}

// ---------- PFM ----------

const PORTABLE: &str = "PFM";

/// 跳过空白，取出下一个以空白分隔的词。
fn word<'a>(data: &'a [u8], at: &mut usize) -> Option<&'a str> {
    while data.get(*at)?.is_ascii_whitespace() {
        *at += 1;
    }
    let start = *at;
    while data.get(*at).is_some_and(|b| !b.is_ascii_whitespace()) {
        *at += 1;
    }
    std::str::from_utf8(&data[start..*at]).ok()
}

fn pfm(data: &[u8]) -> Result<Decoded, Error> {
    let channels = if data.starts_with(b"PF") { 3 } else { 1 };
    // 头部是三个以空白分隔的词：宽、高、比例；最后一个词后面恰好跟一个空白，然后就是数据
    let mut at = 2;
    let header = (|| {
        let w: usize = word(data, &mut at)?.parse().ok()?;
        let h: usize = word(data, &mut at)?.parse().ok()?;
        let scale: f32 = word(data, &mut at)?.parse().ok()?;
        Some((w, h, scale))
    })();
    let (w, h, scale) = header.ok_or_else(|| bad(PORTABLE, tr("文件头看不懂")))?;
    // 比例的符号表示字节序：负是小端，正是大端；大小在这里没有用
    if !scale.is_finite() || scale == 0.0 {
        return Err(bad(PORTABLE, tr_fmt!("比例 {scale} 不对", scale = scale)));
    }
    if !(1..=MAX_EDGE).contains(&w) || !(1..=MAX_EDGE).contains(&h) {
        return Err(bad(
            PORTABLE,
            tr_fmt!("图像尺寸 {w}×{h} 不对", w = w, h = h),
        ));
    }
    check_size(w, h)?;
    let body = data
        .get(at + 1..)
        .filter(|body| body.len() / 4 >= w * h * channels)
        .ok_or_else(|| truncated(PORTABLE))?;

    let little = scale < 0.0;
    let float = |i: usize| {
        let b = [
            body[i * 4],
            body[i * 4 + 1],
            body[i * 4 + 2],
            body[i * 4 + 3],
        ];
        if little {
            f32::from_le_bytes(b)
        } else {
            f32::from_be_bytes(b)
        }
    };
    // 文件里的行从下往上排
    Ok(render(w, h, PORTABLE, |x, y| {
        let i = ((h - 1 - y) * w + x) * channels;
        if channels == 3 {
            [float(i), float(i + 1), float(i + 2)]
        } else {
            [float(i); 3]
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::super::tonemap::srgb8;
    use super::*;

    fn decoded(data: &[u8]) -> Decoded {
        decode(data).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn message(data: &[u8]) -> String {
        match decode(data) {
            Err(Error::Failed(msg)) => msg,
            Err(Error::Unrecognized) => "Unrecognized".into(),
            Ok(_) => panic!("本该失败"),
        }
    }

    fn pixels(d: &Decoded) -> Vec<u32> {
        d.frames[0].bmp.px.clone()
    }

    fn head(resolution: &str) -> Vec<u8> {
        format!("#?RADIANCE\n# 注释\nFORMAT=32-bit_rle_rgbe\nEXPOSURE=1.0\n\n{resolution}\n")
            .into_bytes()
    }

    /// 三个 8 位分量放进不透明的 ARGB。
    fn pack([r, g, b]: [u8; 3]) -> u32 {
        0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
    }

    /// 灰色的不透明像素。
    fn gray(v: u8) -> u32 {
        pack([v; 3])
    }

    /// 新式行压缩的编码：三个及以上相同的字节用游程，其余原样。
    fn rle_line(channels: [&[u8]; 4]) -> Vec<u8> {
        let len = channels[0].len();
        let mut out = vec![2, 2, (len >> 8) as u8, len as u8];
        for ch in channels {
            let mut i = 0;
            while i < ch.len() {
                let run = ch[i..].iter().take_while(|&&b| b == ch[i]).count().min(127);
                if run >= 3 {
                    out.extend([128 + run as u8, ch[i]]);
                    i += run;
                } else {
                    // 原样的一段：到下一个游程开始前为止，最多 128 字节
                    let mut end = i + 1;
                    while end < ch.len()
                        && end - i < 128
                        && !(end + 2 < ch.len() && ch[end] == ch[end + 1] && ch[end] == ch[end + 2])
                    {
                        end += 1;
                    }
                    out.push((end - i) as u8);
                    out.extend(&ch[i..end]);
                    i = end;
                }
            }
        }
        out
    }

    /// 128·2^-7 = 1：RGBE (128, 64, 0, 129) 是线性光的 (1.0, 0.5, 0)。
    const ORANGE: [u8; 4] = [128, 64, 0, 129];

    fn orange() -> u32 {
        pack([255, srgb8(0.5), 0])
    }

    #[test]
    fn flat_pixels_are_decoded_and_encoded_as_srgb() {
        let mut file = head("-Y 2 +X 3");
        for px in [[0, 0, 0, 0], ORANGE, [128, 128, 128, 129]] {
            file.extend(px);
        }
        for px in [[64, 64, 64, 129], [255, 255, 255, 128], [128, 0, 0, 0]] {
            file.extend(px);
        }
        let d = decoded(&file);
        assert_eq!(d.format, "HDR");
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (3, 2));
        assert!(d.note.is_none(), "没超出普通范围，不该压缩");
        assert_eq!(
            pixels(&d),
            [
                gray(0),
                orange(),
                gray(255),
                gray(srgb8(0.5)),
                gray(srgb8(255.0 / 256.0)),
                gray(0), // 指数 0：整个像素是 0
            ]
        );
    }

    #[test]
    fn run_length_encoded_scanlines() {
        // 宽 10：R 是一整段游程，G 前半原样后半游程，B 交错，E 全相同
        let r = [128; 10];
        let g = [1, 2, 3, 4, 5, 64, 64, 64, 64, 64];
        let b = [0, 1, 0, 1, 0, 1, 0, 1, 0, 1];
        let e = [129; 10];
        let mut file = head("-Y 2 +X 10");
        file.extend(rle_line([&r, &g, &b, &e]));
        file.extend(rle_line([&[0; 10], &[0; 10], &[0; 10], &[0; 10]]));
        let px = pixels(&decoded(&file));
        assert_eq!(px.len(), 20);
        // 第 0 个像素：R = 128·2^-7 = 1.0；G = 1·2^-7；B = 0
        assert_eq!(px[0], pack([255, srgb8(1.0 / 128.0), 0]));
        // 第 5 个像素：G = 64·2^-7 = 0.5，B = 1·2^-7
        assert_eq!(px[5], pack([255, srgb8(0.5), srgb8(1.0 / 128.0)]));
        // 第二行全黑
        assert!(px[10..].iter().all(|&p| p == gray(0)));
    }

    #[test]
    fn a_long_scanline_with_mixed_packets_matches_the_flat_encoding() {
        // 宽 300：游程与原样混合，原样的一段也超过 128 字节
        let r: Vec<u8> = (0..300).map(|i| (i / 7 % 5) as u8 * 10 + 40).collect();
        let g: Vec<u8> = (0..300).map(|i| (i * 37 % 251) as u8).collect();
        let b = vec![200u8; 300];
        let e = vec![130u8; 300];
        let mut file = head("-Y 1 +X 300");
        file.extend(rle_line([&r, &g, &b, &e]));
        // 同样的 RGBE 平铺存放：宽度 300 也可以不压缩，只要第一个像素不像压缩标记
        let mut flat = head("-Y 1 +X 300");
        for i in 0..300 {
            flat.extend([r[i], g[i], b[i], e[i]]);
        }
        assert_eq!(pixels(&decoded(&file)), pixels(&decoded(&flat)));
    }

    #[test]
    fn the_old_repeat_marker_expands_the_previous_pixel() {
        // 宽 6：一个像素，“重复 4 次”，再一个像素
        let mut file = head("-Y 1 +X 6");
        file.extend(ORANGE);
        file.extend([1, 1, 1, 4]);
        file.extend([0, 0, 0, 0]);
        let px = pixels(&decoded(&file));
        assert_eq!(
            px,
            [orange(), orange(), orange(), orange(), orange(), gray(0)]
        );

        // 连续两个标记：第二个的计数放大 256 倍。1 + 44 + 256 = 301
        let mut file = head("-Y 1 +X 301");
        file.extend(ORANGE);
        file.extend([1, 1, 1, 44]);
        file.extend([1, 1, 1, 1]);
        let px = pixels(&decoded(&file));
        assert_eq!(px.len(), 301);
        assert!(px.iter().all(|&p| p == orange()));
    }

    #[test]
    fn all_eight_orientations_put_pixels_in_the_right_place() {
        // 3×2 的图，六个互不相同的像素，编号 n = y·3 + x 放在红色通道，倍率 2^-8
        let value = |n: usize| [(n * 40 + 40) as u8, 0, 0, 128];
        let color = |n: usize| pack([srgb8((n * 40 + 40) as f32 / 256.0), 0, 0]);
        // (分辨率, 输出图上 (x, y) → (第几条线, 线上第几个))
        type Case = (&'static str, fn(usize, usize) -> (usize, usize));
        let cases: [Case; 8] = [
            ("-Y 2 +X 3", |x, y| (y, x)),
            ("-Y 2 -X 3", |x, y| (y, 2 - x)),
            ("+Y 2 +X 3", |x, y| (1 - y, x)),
            ("+Y 2 -X 3", |x, y| (1 - y, 2 - x)),
            ("+X 3 -Y 2", |x, y| (x, y)),
            ("+X 3 +Y 2", |x, y| (x, 1 - y)),
            ("-X 3 -Y 2", |x, y| (2 - x, y)),
            ("-X 3 +Y 2", |x, y| (2 - x, 1 - y)),
        ];
        for (resolution, locate) in cases {
            // 行：2 条线、每条 3 个；列：3 条线、每条 2 个
            let (lines, per_line) = if resolution.contains("Y 2 ") {
                (2, 3)
            } else {
                (3, 2)
            };
            let mut grid = vec![vec![[0u8; 4]; per_line]; lines];
            for y in 0..2 {
                for x in 0..3 {
                    let (line, at) = locate(x, y);
                    grid[line][at] = value(y * 3 + x);
                }
            }
            let mut file = head(resolution);
            file.extend(grid.concat().concat());
            let d = decoded(&file);
            assert_eq!(
                (d.frames[0].bmp.w, d.frames[0].bmp.h),
                (3, 2),
                "{resolution}"
            );
            let want: Vec<u32> = (0..6).map(color).collect();
            assert_eq!(pixels(&d), want, "{resolution}");
        }
    }

    #[test]
    fn a_high_dynamic_range_picture_is_compressed_and_says_so() {
        // 暗的一半 0.05，亮的一半 100
        let mut file = b"PF\n2 1\n-1.0\n".to_vec();
        for v in [0.05f32, 0.05, 0.05, 100.0, 100.0, 100.0] {
            file.extend(v.to_le_bytes());
        }
        let d = decoded(&file);
        assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
        let [dark, bright] = [d.frames[0].bmp.px[0], d.frames[0].bmp.px[1]];
        assert!(bright & 0xFF >= 250, "最亮处接近白色：{bright:x}");
        assert!(dark & 0xFF > 0 && dark & 0xFF < 0xFF, "{dark:x}");
    }

    #[test]
    fn pfm_byte_order_rows_and_gray() {
        // 彩色，小端：文件里的行从下往上，先出现的是图像的最后一行
        let mut file = b"PF\n2 2\n-1.0\n".to_vec();
        for rgb in [
            [1.0f32, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.5, 0.5, 0.5],
        ] {
            for v in rgb {
                file.extend(v.to_le_bytes());
            }
        }
        let d = decoded(&file);
        assert_eq!(d.format, "PFM");
        assert_eq!(
            pixels(&d),
            [
                pack([0, 0, 255]),
                gray(srgb8(0.5)),
                pack([255, 0, 0]),
                pack([0, 255, 0])
            ]
        );

        // 大端（比例为正），灰度，空白不一定是换行
        let mut file = b"Pf 2 1 1.0 ".to_vec();
        for v in [0.0f32, 1.0] {
            file.extend(v.to_be_bytes());
        }
        assert_eq!(pixels(&decoded(&file)), [gray(0), gray(255)]);
    }

    #[test]
    fn nan_infinity_and_negative_samples_do_not_break_the_picture() {
        let mut file = b"Pf\n4 1\n-1\n".to_vec();
        for v in [f32::NAN, f32::INFINITY, -2.0, 0.25] {
            file.extend(v.to_le_bytes());
        }
        let px = pixels(&decoded(&file));
        assert_eq!(px[0], gray(0));
        assert_eq!(px[1], gray(255));
        assert_eq!(px[2], gray(0));
        assert_ne!(px[3], gray(0), "正常的像素不受牵连");
    }

    #[test]
    fn broken_radiance_files_are_errors_not_panics() {
        // 头部不完整
        assert!(message(b"#?RADIANCE").contains("截断"));
        assert!(message(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n").contains("截断"));
        // 分辨率看不懂
        for res in [
            "-Y 2",
            "-Y 2 +Y 3",
            "-Y 2 +X x",
            "Y 2 +X 3",
            "-Y 0 +X 3",
            "-Y 2 +X 3 +Z 1",
            "-Y 9999999 +X 9",
        ] {
            assert!(message(&head(res)).contains("分辨率"), "{res}");
        }
        // 像素格式
        let xyze = b"#?RADIANCE\nFORMAT=32-bit_rle_xyze\n\n-Y 1 +X 1\n";
        assert!(message(xyze).contains("XYZE"));
        let other = b"#?RADIANCE\nFORMAT=whatever\n\n-Y 1 +X 1\n";
        assert!(message(other).contains("不认识"));
        // 数据不够
        let mut file = head("-Y 2 +X 2");
        file.extend(ORANGE);
        assert!(message(&file).contains("截断"));
        // 重复标记没有可重复的像素
        let mut file = head("-Y 1 +X 3");
        file.extend([1, 1, 1, 2]);
        assert!(message(&file).contains("前面没有"));
        // 压缩：游程超出宽度、长度为 0 的包、写明的宽度对不上
        let mut file = head("-Y 1 +X 10");
        file.extend([2, 2, 0, 10, 128 + 11, 5]);
        assert!(message(&file).contains("超出"));
        let mut file = head("-Y 1 +X 10");
        file.extend([2, 2, 0, 10, 0]);
        assert!(message(&file).contains("长度为 0"));
        let mut file = head("-Y 1 +X 10");
        file.extend([2, 2, 0, 11, 128 + 10, 5]);
        assert!(message(&file).contains("宽度对不上"));
        // 重复标记连用得太多：1 + 1 + 256 + 65536，第四个标记的计数要放大 2^24 倍
        let mut file = head("-Y 1 +X 70000");
        file.extend(ORANGE);
        for _ in 0..4 {
            file.extend([1, 1, 1, 1]);
        }
        assert!(message(&file).contains("连用"));
    }

    #[test]
    fn broken_pfm_files_are_errors_not_panics() {
        assert!(message(b"PF\n2 2\n").contains("看不懂"));
        assert!(message(b"PF\nx 2\n-1\n").contains("看不懂"));
        assert!(message(b"PF\n2 2\n0\n").contains("比例"));
        assert!(message(b"PF\n2 2\nNaN\n").contains("比例"));
        assert!(message(b"PF\n0 2\n-1\n").contains("尺寸"));
        assert!(message(b"PF\n2 2\n-1\n\0\0\0\0").contains("截断"));
        // 声称很大、数据却没有：在读数据之前就被拒绝，不会先申请内存
        assert!(matches!(
            decode(b"PF\n100000 100000\n-1\n"),
            Err(Error::Failed(_))
        ));
    }

    #[test]
    fn sniffing_is_strict() {
        assert!(is_radiance(b"#?RADIANCE\n"));
        assert!(is_radiance(b"#?RGBE\n"));
        assert!(!is_radiance(b"#?AUTOPIX\n"));
        assert!(is_pfm(b"PF\n"));
        assert!(is_pfm(b"Pf "));
        assert!(!is_pfm(b"PF"));
        assert!(!is_pfm(b"P6\n"));
        assert!(!is_pfm(b"PFX"));
        assert!(matches!(decode(b"hello"), Err(Error::Unrecognized)));
    }
}
