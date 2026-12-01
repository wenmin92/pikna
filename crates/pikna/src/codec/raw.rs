//! 相机原片（RAW）的内嵌 JPEG 预览。
//!
//! 几乎所有相机原片里都嵌着一张 JPEG 预览，有的还是全尺寸。直接取出来解码：
//! 不依赖系统编解码器、跨平台、几十毫秒完成，也不用把几十 MB 的文件读进内存。
//!
//! - 基于 TIFF 的原片（ARW / CR2 / NEF / DNG / ORF / RW2 / PEF / SRW …）：遍历 IFD 链与子 IFD，
//!   收集所有 JPEG 候选；
//! - 其他容器（CR3 / RAF …）或 TIFF 里没找到合适候选：扫描文件开头的 JPEG 流。
//!
//! 候选里只认 zune-jpeg 能解的基线 / 渐进式 JPEG：无损 JPEG（SOF3）是原始数据本体，不是预览。
//! 取像素最多的一张。预览往往比原图小，所以会在标题里注明原图尺寸。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::{exif, jpeg, Decoded, Error, USABLE_PREVIEW_EDGE};
use crate::i18n::{tr, tr_fmt};

/// 预览 JPEG 的字节数上限，防止损坏文件里的长度字段骗出超大分配。
const MAX_PREVIEW: u64 = 64 << 20;
/// 扫描模式只看文件开头这么多字节：预览总在前面，后面是原始数据。
const SCAN_WINDOW: u64 = 16 << 20;
/// TIFF 遍历的上限：IFD 总数、单个 IFD 的条目数、子 IFD 嵌套深度。
const MAX_IFDS: usize = 64;
const MAX_ENTRIES: usize = 1024;
const MAX_DEPTH: u32 = 3;

/// 随机读取的数据源：文件，或测试里的内存块。
trait Source {
    fn len(&self) -> u64;
    /// 读满 `buf`；越界或 I/O 出错返回 `None`。
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Option<()>;
}

struct Mem<'a>(&'a [u8]);

impl Source for Mem<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Option<()> {
        let start = usize::try_from(off).ok()?;
        buf.copy_from_slice(self.0.get(start..start.checked_add(buf.len())?)?);
        Some(())
    }
}

struct Disk {
    file: File,
    len: u64,
}

impl Source for Disk {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Option<()> {
        if off.checked_add(buf.len() as u64)? > self.len {
            return None;
        }
        self.file.seek(SeekFrom::Start(off)).ok()?;
        self.file.read_exact(buf).ok()
    }
}

/// 找到的预览：JPEG 原始字节，加上容器里记的方向与原图尺寸。
struct Preview {
    jpeg: Vec<u8>,
    /// 预览的像素尺寸（宽、高），用于在几种来源之间择优。
    size: (u32, u32),
    /// 容器（TIFF 的 IFD0）里记的方向；预览自身带方向时以预览为准。
    orientation: Option<u8>,
    /// 原图（RAW 本体）的像素尺寸，取不到为 `None`。
    full: Option<(u32, u32)>,
}

impl Preview {
    fn area(&self) -> u64 {
        u64::from(self.size.0) * u64::from(self.size.1)
    }

    /// 长边够不够看。
    fn usable(&self) -> bool {
        self.size.0.max(self.size.1) as usize >= USABLE_PREVIEW_EDGE
    }
}

/// 内存里的原片（例如压缩包里的条目）。
pub fn decode_bytes(data: &[u8]) -> Result<Decoded, Error> {
    decode_source(&mut Mem(data))
}

pub fn decode(path: &Path) -> Result<Decoded, Error> {
    let file = File::open(path).map_err(|e| Error::Failed(tr_fmt!("读取失败: {e}", e = e)))?;
    let len = file
        .metadata()
        .map_err(|e| Error::Failed(tr_fmt!("读取失败: {e}", e = e)))?
        .len();
    decode_source(&mut Disk { file, len })
}

fn decode_source(src: &mut impl Source) -> Result<Decoded, Error> {
    let p = preview(src).ok_or(Error::Unrecognized)?;
    let jpeg::Unrotated {
        bmp,
        orientation: own,
        meta,
    } = jpeg::decode_unrotated(&p.jpeg)?;
    let orientation = own.or(p.orientation).unwrap_or(1);
    let note = p.full.map(|(w, h)| {
        let (w, h) = if orientation >= 5 { (h, w) } else { (w, h) };
        tr_fmt!("原图 {w}×{h}", w = w, h = h)
    });
    let mut d = Decoded::still(tr("RAW 预览"), bmp.oriented(orientation));
    d.note = note;
    d.meta = meta;
    Ok(d)
}

/// 先走 TIFF 结构（精确）；结果不够看再扫描文件开头，两边取更大的。
fn preview(src: &mut impl Source) -> Option<Preview> {
    let from_tiff = tiff_preview(src);
    if from_tiff.as_ref().is_some_and(Preview::usable) {
        return from_tiff;
    }
    match (from_tiff, scan_preview(src)) {
        (Some(a), Some(b)) if b.area() > a.area() => Some(Preview {
            // 方向与原图尺寸以 TIFF 结构里读到的为准
            orientation: a.orientation.or(b.orientation),
            full: a.full,
            ..b
        }),
        (Some(a), _) => Some(a),
        (None, b) => b,
    }
}

// ───────────────────────────── TIFF 结构 ─────────────────────────────

#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    field: [u8; 4],
}

impl Entry {
    /// 单个值的字节数；只处理整数类型。
    fn unit(&self) -> Option<u64> {
        match self.typ {
            1 | 2 | 6 | 7 => Some(1),
            3 | 8 => Some(2),
            4 | 9 | 13 => Some(4),
            _ => None,
        }
    }
}

/// 一个 IFD 里和预览相关的字段。
#[derive(Default)]
struct Fields {
    w: Option<u32>,
    h: Option<u32>,
    compression: Option<u32>,
    jpeg_offset: Option<u32>,
    jpeg_len: Option<u32>,
    strip_offsets: Option<Entry>,
    strip_counts: Option<Entry>,
}

struct Candidate {
    offset: u64,
    len: u64,
    w: u32,
    h: u32,
}

struct Tiff<'a, S> {
    src: &'a mut S,
    little: bool,
    seen: Vec<u64>,
    candidates: Vec<Candidate>,
    full: Option<(u32, u32)>,
    orientation: Option<u8>,
}

fn tiff_preview(src: &mut impl Source) -> Option<Preview> {
    let mut head = [0u8; 8];
    src.read_at(0, &mut head)?;
    let little = match &head[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let word = |b: [u8; 2]| {
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    // 42 是标准 TIFF；奥林巴斯（RO / RS）与松下（0x55）的魔数不同，但 IFD 结构一样
    if !matches!(word([head[2], head[3]]), 42 | 0x4F52 | 0x5352 | 0x55) {
        return None;
    }
    let first = if little {
        u32::from_le_bytes([head[4], head[5], head[6], head[7]])
    } else {
        u32::from_be_bytes([head[4], head[5], head[6], head[7]])
    };
    let mut t = Tiff {
        src,
        little,
        seen: Vec::new(),
        candidates: Vec::new(),
        full: None,
        orientation: None,
    };
    t.chain(u64::from(first), 0);
    let best = t
        .candidates
        .iter()
        .max_by_key(|c| u64::from(c.w) * u64::from(c.h))?;
    let mut jpeg = vec![0u8; best.len as usize];
    let (size, offset) = ((best.w, best.h), best.offset);
    t.src.read_at(offset, &mut jpeg)?;
    Some(Preview {
        jpeg,
        size,
        orientation: t.orientation,
        full: t.full,
    })
}

impl<S: Source> Tiff<'_, S> {
    fn u16_of(&self, b: [u8; 2]) -> u16 {
        if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    }

    fn u32_of(&self, b: [u8; 4]) -> u32 {
        if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    }

    fn u16_at(&mut self, off: u64) -> Option<u16> {
        let mut b = [0u8; 2];
        self.src.read_at(off, &mut b)?;
        Some(self.u16_of(b))
    }

    fn u32_at(&mut self, off: u64) -> Option<u32> {
        let mut b = [0u8; 4];
        self.src.read_at(off, &mut b)?;
        Some(self.u32_of(b))
    }

    /// 取条目的第 `i` 个整数值；值不超过 4 字节时就存在条目里，否则条目里是偏移。
    fn value(&mut self, e: &Entry, i: u32) -> Option<u32> {
        let unit = e.unit()?;
        if i >= e.count {
            return None;
        }
        let total = unit * u64::from(e.count);
        let at = unit * u64::from(i);
        if total <= 4 {
            let f = &e.field[at as usize..];
            return Some(match unit {
                1 => u32::from(f[0]),
                2 => u32::from(self.u16_of([f[0], f[1]])),
                _ => self.u32_of([f[0], f[1], f[2], f[3]]),
            });
        }
        let base = u64::from(self.u32_of(e.field));
        let off = base.checked_add(at)?;
        match unit {
            1 => {
                let mut b = [0u8; 1];
                self.src.read_at(off, &mut b)?;
                Some(u32::from(b[0]))
            }
            2 => self.u16_at(off).map(u32::from),
            _ => self.u32_at(off),
        }
    }

    /// 沿“下一个 IFD”链走到头。
    fn chain(&mut self, mut off: u64, depth: u32) {
        let mut first = true;
        while off != 0 && self.seen.len() < MAX_IFDS && !self.seen.contains(&off) {
            self.seen.push(off);
            match self.ifd(off, depth, depth == 0 && first) {
                Some(next) => off = u64::from(next),
                None => return,
            }
            first = false;
        }
    }

    /// 解析一个 IFD，收集预览候选；返回下一个 IFD 的偏移。`top` 表示它是 IFD0。
    fn ifd(&mut self, off: u64, depth: u32, top: bool) -> Option<u32> {
        let count = usize::from(self.u16_at(off)?);
        if count == 0 || count > MAX_ENTRIES {
            return None;
        }
        let mut raw = vec![0u8; count * 12];
        self.src.read_at(off + 2, &mut raw)?;
        let next = self.u32_at(off + 2 + raw.len() as u64).unwrap_or(0);
        let entries: Vec<Entry> = raw
            .chunks_exact(12)
            .map(|c| Entry {
                tag: self.u16_of([c[0], c[1]]),
                typ: self.u16_of([c[2], c[3]]),
                count: self.u32_of([c[4], c[5], c[6], c[7]]),
                field: [c[8], c[9], c[10], c[11]],
            })
            .collect();

        let mut f = Fields::default();
        for e in &entries {
            match e.tag {
                0x0100 => f.w = self.value(e, 0),
                0x0101 => f.h = self.value(e, 0),
                0x0103 => f.compression = self.value(e, 0),
                0x0111 => f.strip_offsets = Some(*e),
                0x0117 => f.strip_counts = Some(*e),
                0x0112 if top => {
                    self.orientation = self
                        .value(e, 0)
                        .filter(|o| (1..=8).contains(o))
                        .map(|o| o as u8);
                }
                0x0201 => f.jpeg_offset = self.value(e, 0),
                0x0202 => f.jpeg_len = self.value(e, 0),
                // 松下 RW2：IFD0 里直接放一整段 JPEG（UNDEFINED，偏移指向数据）
                0x002E if e.typ == 7 && e.count > 4 => {
                    let at = u64::from(self.u32_of(e.field));
                    self.add_candidate(at, u64::from(e.count));
                }
                _ => {}
            }
        }

        // 原图尺寸：所有 IFD 里面积最大的那个（预览与缩略图都比它小，或至多相等）
        if let (Some(w), Some(h)) = (f.w, f.h) {
            let area = u64::from(w) * u64::from(h);
            if self
                .full
                .is_none_or(|(fw, fh)| area > u64::from(fw) * u64::from(fh))
            {
                self.full = Some((w, h));
            }
        }
        // 候选一：JPEGInterchangeFormat（IFD1 缩略图、部分机型的预览）
        if let (Some(o), Some(l)) = (f.jpeg_offset, f.jpeg_len) {
            self.add_candidate(u64::from(o), u64::from(l));
        }
        // 候选二：JPEG 压缩的单条带（CR2 的 IFD0、DNG / NEF 子 IFD 里的预览）
        if matches!(f.compression, Some(6 | 7)) {
            if let (Some(so), Some(sc)) = (f.strip_offsets, f.strip_counts) {
                if so.count == 1 && sc.count == 1 {
                    if let (Some(o), Some(l)) = (self.value(&so, 0), self.value(&sc, 0)) {
                        self.add_candidate(u64::from(o), u64::from(l));
                    }
                }
            }
        }
        // 子 IFD（0x014A）：NEF / DNG / ARW 把预览与原始数据放在这里
        if depth < MAX_DEPTH {
            for e in entries.iter().filter(|e| e.tag == 0x014A) {
                for i in 0..e.count.min(8) {
                    if let Some(sub) = self.value(e, i) {
                        self.chain(u64::from(sub), depth + 1);
                    }
                }
            }
        }
        Some(next)
    }

    /// 校验并登记一个 JPEG 候选；不是能解的 JPEG 就丢弃。
    fn add_candidate(&mut self, offset: u64, len: u64) {
        let Some(end) = offset.checked_add(len) else {
            return;
        };
        if !(4..=MAX_PREVIEW).contains(&len) || end > self.src.len() {
            return;
        }
        if let Some((w, h)) = probe(self.src, offset, end) {
            self.candidates.push(Candidate { offset, len, w, h });
        }
    }
}

/// 沿标记走到 SOF，读出尺寸；只接受基线 / 渐进式，其余（无损、算术编码、层次）一律拒绝。
fn probe(src: &mut impl Source, start: u64, end: u64) -> Option<(u32, u32)> {
    let mut soi = [0u8; 2];
    src.read_at(start, &mut soi)?;
    if soi != [0xFF, 0xD8] {
        return None;
    }
    let mut pos = start + 2;
    // 预览的头部不会有太多段；设上限避免被畸形数据拖住
    for _ in 0..256 {
        if pos.checked_add(4)? > end {
            return None;
        }
        let mut m = [0u8; 4];
        src.read_at(pos, &mut m)?;
        if m[0] != 0xFF {
            return None;
        }
        match m[1] {
            0xFF => pos += 1,
            0xD8 | 0x01 | 0xD0..=0xD7 => pos += 2,
            0xC0..=0xC2 => {
                let mut sof = [0u8; 6];
                src.read_at(pos + 4, &mut sof)?;
                let h = u32::from(u16::from_be_bytes([sof[1], sof[2]]));
                let w = u32::from(u16::from_be_bytes([sof[3], sof[4]]));
                return (w > 0 && h > 0).then_some((w, h));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD9 | 0xDA => return None,
            _ => {
                let seg = u64::from(u16::from_be_bytes([m[2], m[3]]));
                if seg < 2 {
                    return None;
                }
                pos += 2 + seg;
            }
        }
    }
    None
}

// ───────────────────────────── 扫描模式 ─────────────────────────────

/// 扫描文件开头的所有 JPEG 流，取像素最多的一张。
fn scan_preview(src: &mut impl Source) -> Option<Preview> {
    let window = src.len().min(SCAN_WINDOW) as usize;
    let mut buf = vec![0u8; window];
    src.read_at(0, &mut buf)?;

    // (起点, 字节数, 宽, 高)
    let mut best: Option<(usize, usize, u32, u32)> = None;
    let area = |w: u32, h: u32| u64::from(w) * u64::from(h);
    let mut i = 0;
    while let Some(p) = buf[i..].windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) {
        let at = i + p;
        let found = probe(&mut Mem(&buf), at as u64, buf.len() as u64)
            .and_then(|(w, h)| Some((w, h, jpeg_extent(&buf[at..])?)));
        match found {
            Some((w, h, extent)) => {
                if best.is_none_or(|(_, _, bw, bh)| area(w, h) > area(bw, bh)) {
                    best = Some((at, extent, w, h));
                }
                // 越过整张 JPEG：它的 EXIF 里嵌的缩略图不必再看
                i = at + extent;
            }
            None => i = at + 1,
        }
    }
    let (at, extent, w, h) = best?;
    Some(Preview {
        jpeg: buf[at..at + extent].to_vec(),
        size: (w, h),
        orientation: container_orientation(&buf),
        full: None,
    })
}

/// 从头走完一张 JPEG 的标记结构，返回 EOI 之后的偏移（即整张 JPEG 的字节数）。
fn jpeg_extent(d: &[u8]) -> Option<usize> {
    let mut pos = 2;
    loop {
        if *d.get(pos)? != 0xFF {
            return None;
        }
        match *d.get(pos + 1)? {
            0xFF => pos += 1,
            0xD9 => return Some(pos + 2),
            0xD8 | 0x01 | 0xD0..=0xD7 => pos += 2,
            marker => {
                let seg = usize::from(u16::from_be_bytes([*d.get(pos + 2)?, *d.get(pos + 3)?]));
                if seg < 2 {
                    return None;
                }
                pos += 2 + seg;
                if marker == 0xDA {
                    // 扫描头之后是熵编码数据，直到下一个真正的标记
                    loop {
                        pos += d.get(pos..)?.iter().position(|&b| b == 0xFF)?;
                        match *d.get(pos + 1)? {
                            0x00 | 0xD0..=0xD7 => pos += 2,
                            0xFF => pos += 1,
                            _ => break,
                        }
                    }
                }
            }
        }
    }
}

/// CR3 把原片的 EXIF（含方向）放在 `CMT1` 盒子里；找不到返回 `None`。
fn container_orientation(buf: &[u8]) -> Option<u8> {
    let head = &buf[..buf.len().min(1 << 20)];
    let at = head.windows(4).position(|w| w == b"CMT1")?;
    exif::orientation(&head[at + 4..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::jpeg_with_orientation;

    const BIG: &[u8] = include_bytes!("../../tests/fixtures/gradient.jpg"); // 16x8
    const PROGRESSIVE: &[u8] = include_bytes!("../../tests/fixtures/gradient-prog.jpg"); // 16x8
    const THUMB: &[u8] = include_bytes!("../../tests/fixtures/thumb.jpg"); // 8x4

    /// 假的无损 JPEG（SOF3）：原始数据本体，不能当预览，尺寸却谎报得很大。
    fn lossless_decoy() -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8, 0xFF, 0xC3, 0x00, 0x0B, 8];
        v.extend(9000u16.to_be_bytes()); // 高
        v.extend(9000u16.to_be_bytes()); // 宽
        v.extend([1, 1, 0x11, 0]);
        v.extend([0xFF, 0xD9]);
        v
    }

    fn put16(le: bool, v: u16) -> [u8; 2] {
        if le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    fn put32(le: bool, v: u32) -> [u8; 4] {
        if le {
            v.to_le_bytes()
        } else {
            v.to_be_bytes()
        }
    }

    /// 序列化一个 IFD；值都直接放在条目里（SHORT 用 2 字节，其余 4 字节）。
    fn ifd(le: bool, entries: &[(u16, u16, u32)], next: u32) -> Vec<u8> {
        let mut out = put16(le, entries.len() as u16).to_vec();
        for &(tag, typ, value) in entries {
            out.extend(put16(le, tag));
            out.extend(put16(le, typ));
            out.extend(put32(le, 1));
            if typ == 3 {
                out.extend(put16(le, value as u16));
                out.extend([0, 0]);
            } else {
                out.extend(put32(le, value));
            }
        }
        out.extend(put32(le, next));
        out
    }

    const SHORT: u16 = 3;
    const LONG: u16 = 4;

    /// IFD0 里条目的字节偏移：下面的“下一个 IFD”字段就在条目之后。
    const IFD0_ENTRIES: u32 = 4;
    const IFD0_NEXT_AT: usize = 8 + 2 + IFD0_ENTRIES as usize * 12;

    /// 拼一个最小的 TIFF 原片：
    /// IFD0（方向、缩略图、子 IFD 指针）→ 子 IFD0（谎报尺寸的无损 JPEG 原始数据）
    /// → 子 IFD1（JPEG 预览，通过子 IFD0 的“下一个 IFD”链接到）。
    fn tiff_raw(le: bool, orientation: u16, preview: &[u8]) -> Vec<u8> {
        let ifd0_len = 2 + IFD0_ENTRIES * 12 + 4;
        let sub_len = 2 + 5 * 12 + 4;
        let ifd0 = 8u32;
        let sub0 = ifd0 + ifd0_len;
        let sub1 = sub0 + sub_len;
        let data = sub1 + sub_len;
        let (thumb_at, preview_at) = (data, data + THUMB.len() as u32);
        let decoy_at = preview_at + preview.len() as u32;
        let decoy = lossless_decoy();

        let mut out = if le { b"II".to_vec() } else { b"MM".to_vec() };
        out.extend(put16(le, 42));
        out.extend(put32(le, ifd0));
        out.extend(ifd(
            le,
            &[
                (0x0112, SHORT, u32::from(orientation)),
                (0x0201, LONG, thumb_at),
                (0x0202, LONG, THUMB.len() as u32),
                (0x014A, LONG, sub0),
            ],
            0,
        ));
        // 子 IFD0：原始数据（SOF3），下一个 IFD 指向预览
        out.extend(ifd(
            le,
            &[
                (0x0100, LONG, 9000),
                (0x0101, LONG, 9000),
                (0x0103, SHORT, 7),
                (0x0111, LONG, decoy_at),
                (0x0117, LONG, decoy.len() as u32),
            ],
            sub1,
        ));
        // 子 IFD1：JPEG 预览
        out.extend(ifd(
            le,
            &[
                (0x0100, LONG, 16),
                (0x0101, LONG, 8),
                (0x0103, SHORT, 7),
                (0x0111, LONG, preview_at),
                (0x0117, LONG, preview.len() as u32),
            ],
            0,
        ));
        out.extend(THUMB);
        out.extend(preview);
        out.extend(decoy);
        out
    }

    fn decode_bytes(data: &[u8]) -> Result<Decoded, Error> {
        decode_source(&mut Mem(data))
    }

    fn size_of(d: &Decoded) -> (usize, usize) {
        (d.frames[0].bmp.w, d.frames[0].bmp.h)
    }

    #[test]
    fn tiff_picks_largest_real_jpeg_and_skips_lossless_decoy() {
        for le in [true, false] {
            let d = decode_bytes(&tiff_raw(le, 1, BIG)).unwrap();
            assert_eq!(size_of(&d), (16, 8), "le={le}");
            assert_eq!(d.format, "RAW 预览");
            // 子 IFD0 谎报的 9000x9000 被当作原图尺寸记下来
            assert_eq!(d.note.as_deref(), Some("原图 9000×9000"), "le={le}");
        }
    }

    #[test]
    fn progressive_jpeg_is_accepted() {
        let d = decode_bytes(&tiff_raw(true, 1, PROGRESSIVE)).unwrap();
        assert_eq!(size_of(&d), (16, 8));
    }

    #[test]
    fn container_orientation_is_applied_and_swaps_note_dimensions() {
        let d = decode_bytes(&tiff_raw(true, 6, BIG)).unwrap();
        assert_eq!(size_of(&d), (8, 16));
        assert_eq!(d.note.as_deref(), Some("原图 9000×9000"));
    }

    #[test]
    fn preview_with_its_own_orientation_wins_over_the_container() {
        // 预览自带方向 3（旋转 180°，尺寸不变）；容器说 6，若再转一次尺寸会变成 8x16
        let own = jpeg_with_orientation(BIG, 3);
        let d = decode_bytes(&tiff_raw(false, 6, &own)).unwrap();
        assert_eq!(size_of(&d), (16, 8));
    }

    #[test]
    fn scan_finds_jpeg_in_unknown_container() {
        let mut data = vec![0u8; 40];
        data.extend(THUMB);
        data.extend([0xAA; 17]);
        data.extend(BIG);
        data.extend([0x55; 33]);
        let d = decode_bytes(&data).unwrap();
        assert_eq!(size_of(&d), (16, 8));
        assert_eq!(d.note, None);
    }

    #[test]
    fn scan_skips_thumbnail_nested_inside_a_larger_jpeg() {
        // 把缩略图塞进大图的 APP 段里：越过整张大图后不应再把内嵌缩略图当成候选
        let mut app = vec![0xFF, 0xE1];
        app.extend(((THUMB.len() + 2) as u16).to_be_bytes());
        app.extend(THUMB);
        let mut big = vec![0xFF, 0xD8];
        big.extend(app);
        big.extend(&BIG[2..]);
        let d = decode_bytes(&big).unwrap();
        assert_eq!(size_of(&d), (16, 8));
    }

    #[test]
    fn scan_reads_cr3_style_orientation_box() {
        let mut data = vec![0, 0, 0, 0x20];
        data.extend(b"CMT1");
        data.extend([
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0,
            0,
        ]);
        data.extend(BIG);
        let d = decode_bytes(&data).unwrap();
        assert_eq!(size_of(&d), (8, 16));
    }

    #[test]
    fn extent_covers_exactly_one_jpeg() {
        for jpeg in [BIG, PROGRESSIVE, THUMB] {
            assert_eq!(jpeg_extent(jpeg), Some(jpeg.len()));
            let mut padded = jpeg.to_vec();
            padded.extend([1, 2, 3, 4, 5]);
            assert_eq!(jpeg_extent(&padded), Some(jpeg.len()));
            // 缺了结尾就不是完整的 JPEG
            assert_eq!(jpeg_extent(&jpeg[..jpeg.len() - 2]), None);
        }
    }

    #[test]
    fn probe_rejects_non_jpeg_and_unsupported_coding() {
        let decoy = lossless_decoy();
        assert_eq!(probe(&mut Mem(&decoy), 0, decoy.len() as u64), None);
        assert_eq!(probe(&mut Mem(b"hello world"), 0, 11), None);
        assert_eq!(probe(&mut Mem(BIG), 0, BIG.len() as u64), Some((16, 8)));
        // 范围在 SOF 之前就结束
        assert_eq!(probe(&mut Mem(BIG), 0, 10), None);
    }

    #[test]
    fn non_images_and_broken_inputs_fail_without_panicking() {
        assert!(matches!(decode_bytes(b""), Err(Error::Unrecognized)));
        assert!(matches!(decode_bytes(b"II*\0"), Err(Error::Unrecognized)));
        assert!(matches!(
            decode_bytes(&[0x42; 4096]),
            Err(Error::Unrecognized)
        ));
        // 把一个合法原片逐字节截断：只能返回错误或较小的预览，绝不能 panic
        let full = tiff_raw(true, 1, BIG);
        for cut in 0..full.len() {
            let _ = decode_bytes(&full[..cut]);
        }
        // IFD 链自己指回自己：靠已访问集合终止
        let mut looped = tiff_raw(true, 1, BIG);
        looped[IFD0_NEXT_AT..IFD0_NEXT_AT + 4].copy_from_slice(&8u32.to_le_bytes());
        assert!(decode_bytes(&looped).is_ok());
    }

    #[test]
    fn decodes_from_a_file_on_disk() {
        let dir = std::env::temp_dir().join(format!("pikna-raw-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.arw");
        std::fs::write(&path, tiff_raw(true, 1, BIG)).unwrap();
        let d = decode(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(size_of(&d.unwrap()), (16, 8));
        assert!(matches!(
            decode(Path::new("no-such-dir/none.arw")),
            Err(Error::Failed(_))
        ));
    }
}
