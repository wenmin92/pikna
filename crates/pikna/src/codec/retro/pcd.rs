//! Kodak Photo CD（`.pcd`）：九十年代柯达把胶片扫进光盘用的格式。
//!
//! 一个文件（ImagePac）把同一张照片存成五份清晰度，每一份的像素是上一份的四倍：
//!
//! - Base/16（192×128）、Base/4（384×256）、Base（768×512）：原样存；
//! - 4Base（1536×1024）：先把 Base 放大一倍，文件里只存亮度与放大结果的差，用哈夫曼编码；
//! - 16Base（3072×2048）：先把 4Base 放大一倍，存亮度与两个色度的差。
//!
//! 取最清晰的一份：Base 以下的直接读；4Base 与 16Base 要把差值加到放大的结果上。放大是 Photo CD 规定的那一种
//! （偶数位置照抄，奇数位置取相邻点的平均，与 ImageMagick 的 PCD 解码器一致）。
//! 文件被截断或中间坏了，就用解到的最高一级，读不到的行只好留在低一级放大的样子，并说明一句。
//!
//! 颜色是 PhotoYCC（亮度 Y 与两个色度 Cb、Cr，色度的宽高只有亮度的一半），按柯达的公式换成视频 RGB：
//! 亮度被放大了 1.3584 倍，Y 在 188 以上会削顶，那一段留给胶片上过曝的高光，显示时是纯白。
//! 文件头里还有照片该怎么转才是正的，也照着转。
//!
//! 不认的：Pro Photo CD 的 64Base 及更大的清晰度、光盘上的总览文件（OVERVIEW.PCD，里面只有各张照片的缩略图）。

use pikna_raster::Bitmap;

use super::{bad, truncated};
use crate::codec::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt, trn};

#[cfg(test)]
mod tests;

const NAME: &str = "PCD";
/// Photo CD 光盘上的扇区：各份数据都从扇区的开头起。
const SECTOR: usize = 0x800;
/// 第二个扇区开头的标记。
const MAGIC: &[u8] = b"PCD_IPI";
/// 光盘上的总览文件开头是另一个标记。
const OVERVIEW_MAGIC: &[u8] = b"PCD_OPA";
/// 照片该怎么转才是正的：文件头里这个字节的低两位。
const ROTATION_AT: usize = 0xE02;

/// 原样存的清晰度：每两行亮度后面跟一行 Cb 与一行 Cr，再接下一组。
#[derive(Clone, Copy)]
struct Plain {
    w: usize,
    h: usize,
    at: usize,
}

impl Plain {
    /// 一共多少字节：每组 `2w + w/2 + w/2 = 3w` 个，有 `h/2` 组。
    const fn len(self) -> usize {
        self.w * self.h * 3 / 2
    }
}

const BASE_16: Plain = Plain {
    w: 192,
    h: 128,
    at: 0x2000,
};
const BASE_4: Plain = Plain {
    w: 384,
    h: 256,
    at: 0xB800,
};
const BASE: Plain = Plain {
    w: 768,
    h: 512,
    at: 0x30000,
};
/// 4Base 的哈夫曼表，在 Base 后面空出 4 个扇区的地方。
const FOUR_BASE_AT: usize = BASE.at + BASE.len() + 4 * SECTOR;
/// 4Base 的数据读完以后，隔这么多扇区才是 16Base 的哈夫曼表。
const GAP_SECTORS: usize = 12;
/// 数不准的话（别的软件写的文件），在这么多个扇区的范围里找 16Base 的起点。
const SEARCH_SECTORS: usize = 24;

/// 同步标记：23 个 1 加一个 0，哈夫曼码里不会出现。
const SYNC: u32 = 0xFFFF_FE00;
const SYNC_MASK: u32 = 0xFFFF_FF00;
const SYNC_BITS: usize = 24;
/// 同步标记后面的行头：2 位色面号、13 位行号、1 位保留。
const HEADER_BITS: usize = 16;
/// 哈夫曼表后面，第一个同步标记至多隔这么远。
const SYNC_REACH: usize = 8 * SECTOR;

/// 一张图的三个平面：亮度 Y，以及宽高各只有一半的 Cb、Cr。
struct Planes {
    w: usize,
    h: usize,
    y: Vec<u8>,
    cb: Vec<u8>,
    cr: Vec<u8>,
}

/// 是不是 Photo CD：第二个扇区开头有标记（总览文件也认，好给出说明）。
pub(super) fn is_pcd(data: &[u8]) -> bool {
    data.get(SECTOR..)
        .is_some_and(|rest| rest.starts_with(MAGIC))
        || data.starts_with(OVERVIEW_MAGIC)
}

pub(super) fn decode(data: &[u8]) -> Result<Decoded, Error> {
    if data.starts_with(OVERVIEW_MAGIC) {
        return Err(bad(
            NAME,
            tr("这是光盘上的总览文件（OVERVIEW.PCD），里面只有各张照片的缩略图；照片在 IMAGES 文件夹里，文件名像 IMG0001.PCD"),
        ));
    }
    let rotation = *data.get(ROTATION_AT).ok_or_else(|| truncated(NAME))? & 3;
    // 文件被截断也尽量显示：取读得全的最大一份
    let plain = [BASE, BASE_4, BASE_16]
        .into_iter()
        .find(|p| data.len() >= p.at + p.len())
        .ok_or_else(|| truncated(NAME))?;
    let mut notes = Vec::new();
    let mut planes = read_plain(data, plain);
    if plain.at == BASE.at {
        refine(data, &mut planes, &mut notes);
    } else {
        notes.push(tr_fmt!(
            "文件被截断，只读到 {w}×{h} 的那一份",
            w = plain.w,
            h = plain.h
        ));
    }
    check_size(planes.w, planes.h)?;
    // 文件头里的数：1 要逆时针转 90°，2 转 180°，3 顺时针转 90°
    let orientation = match rotation {
        1 => 8,
        2 => 3,
        3 => 6,
        _ => 1,
    };
    let mut decoded = Decoded::still(NAME, to_bitmap(&planes).oriented(orientation));
    if !notes.is_empty() {
        decoded.note = Some(notes.join(clause_sep()));
    }
    Ok(decoded)
}

/// 读原样存的一份。
fn read_plain(data: &[u8], p: Plain) -> Planes {
    let chroma = p.w / 2;
    let mut planes = Planes {
        w: p.w,
        h: p.h,
        y: Vec::with_capacity(p.w * p.h),
        cb: Vec::with_capacity(chroma * p.h / 2),
        cr: Vec::with_capacity(chroma * p.h / 2),
    };
    for group in data[p.at..p.at + p.len()].chunks_exact(3 * p.w) {
        let (luma, rest) = group.split_at(2 * p.w);
        let (cb, cr) = rest.split_at(chroma);
        planes.y.extend_from_slice(luma);
        planes.cb.extend_from_slice(cb);
        planes.cr.extend_from_slice(cr);
    }
    planes
}

/// 在 Base 的基础上往上读 4Base 与 16Base：哪一级没有（或一行也读不出来），就停在上一级。
fn refine(data: &[u8], planes: &mut Planes, notes: &mut Vec<String>) {
    let Some(four) = climb(data, planes, &[FOUR_BASE_AT], false, "4Base", notes) else {
        return;
    };
    // 4Base 没读到头，就不知道 16Base 从哪里起
    let Some(next) = four.next else {
        return;
    };
    let first = next + GAP_SECTORS * SECTOR;
    let starts: Vec<usize> = std::iter::once(first)
        .chain(
            (0..=SEARCH_SECTORS)
                .map(|k| next + k * SECTOR)
                .filter(|&at| at != first),
        )
        .collect();
    climb(data, planes, &starts, true, "16Base", notes);
}

/// 爬上一级的结果。
struct Climbed {
    /// 这一级的数据读完以后，下一份从哪里起；没读到头（数据中途断了）就不知道。
    next: Option<usize>,
}

/// 把 `planes` 放大一倍，再把 `starts` 里第一个能加上行的位置上的差值加上去（一个位置读出表来、也找到同步标记，
/// 还不能算数：数据中间的某处碰巧像表的话，要真的加上了行才算找对）。
/// 没有这样一份数据，`planes` 原样不动，返回 `None`。
fn climb(
    data: &[u8],
    planes: &mut Planes,
    starts: &[usize],
    with_chroma: bool,
    label: &str,
    notes: &mut Vec<String>,
) -> Option<Climbed> {
    let (w, h) = (planes.w * 2, planes.h * 2);
    let tables = if with_chroma { 3 } else { 1 };
    // 放大的结果只在真有这一级数据时才做；加不上行的尝试不会改动它，所以几个位置可以共用
    let mut up: Option<Planes> = None;
    for &start in starts {
        let Some(stream) = open(data, start, tables, h) else {
            continue;
        };
        if up.is_none() {
            if check_size(w, h).is_err() {
                notes.push(tr_fmt!(
                    "内存不够，没有展开 {label}（{w}×{h}）的数据",
                    label = label,
                    w = w,
                    h = h
                ));
                return None;
            }
            up = Some(Planes {
                w,
                h,
                y: upsample(&planes.y, planes.w, planes.h),
                cb: upsample(&planes.cb, planes.w / 2, planes.h / 2),
                cr: upsample(&planes.cr, planes.w / 2, planes.h / 2),
            });
        }
        let level = up.as_mut()?;
        let mut targets = vec![Target::new(&mut level.y, w, h, false)];
        if with_chroma {
            targets.push(Target::new(&mut level.cb, w / 2, h / 2, true));
            targets.push(Target::new(&mut level.cr, w / 2, h / 2, true));
        }
        let expected: usize = targets.iter().map(|t| t.rows).sum();
        let outcome = apply(data, &stream, h, &mut targets);
        if outcome.rows == 0 {
            continue;
        }
        if outcome.rows < expected {
            notes.push(trn!(
                expected - outcome.rows,
                "{label} 的数据不全：{expected} 行读不出来（文件损坏或被截断），这几行只有低一级的清晰度",
                expected = expected - outcome.rows,
                label = label
            ));
        }
        *planes = up?;
        return Some(Climbed {
            next: outcome.end.map(|bit| sector_end(start, bit)),
        });
    }
    None
}

/// 一份差值数据结束的地方：读完结束标记以后，解码时已往前多取了 32 位，取到的字节要算上，再进到整扇区。
fn sector_end(start: usize, end_bit: usize) -> usize {
    let fetched = (end_bit + 32) / 8;
    start + fetched.saturating_sub(start).div_ceil(SECTOR) * SECTOR
}

// ---------- 放大 ----------

/// 把一个平面的宽高各放大一倍。偶数位置照抄原来的点，奇数位置取它两边（或四角）的平均、四舍五入；
/// 最后一行与最后一列没有“下一个点”，取自己。
fn upsample(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let out_w = w * 2;
    let mut out = vec![0u8; out_w * h * 2];
    for (r, pair) in out.chunks_exact_mut(out_w * 2).enumerate() {
        let top = &src[r * w..(r + 1) * w];
        let bottom = &src[(r + 1).min(h - 1) * w..][..w];
        let (even, odd) = pair.split_at_mut(out_w);
        for (i, (&a, &c)) in top.iter().zip(bottom).enumerate() {
            let next = (i + 1).min(w - 1);
            let (b, d) = (u16::from(top[next]), u16::from(bottom[next]));
            let (a, c) = (u16::from(a), u16::from(c));
            even[2 * i] = a as u8;
            even[2 * i + 1] = ((a + b + 1) >> 1) as u8;
            odd[2 * i] = ((a + c + 1) >> 1) as u8;
            odd[2 * i + 1] = ((a + b + c + d + 2) >> 2) as u8;
        }
    }
    out
}

// ---------- 差值数据 ----------

/// 4Base 与 16Base 的数据：先是哈夫曼表，然后是一行一行的差值，每行前面有同步标记与行头：
///
/// - 同步标记：23 个 1 加一个 0（哈夫曼码里不会出现这么长的 1，所以可以在乱码里重新找到行的开头）；
/// - 行头 16 位：2 位色面（0 亮度，2 是 Cb，3 是 Cr）、13 位行号（色度的行号是对应亮度行的行号，要除以二）、1 位保留；
/// - 然后是这一行的每个点的差值，一个点一个哈夫曼码，行里不补位；
/// - 最后是一个行号等于图高的行头，当结束标记。
struct Stream {
    tables: Vec<Table>,
    /// 第一个同步标记的位置（位）。
    first: usize,
}

/// 一份哈夫曼表：按接下来的 16 位查，得到码长与差值。
struct Table {
    /// 每项高 8 位是码长（0 是这样的码不存在），低 8 位是差值（带符号）。
    lut: Box<[u16]>,
}

/// 表里的一项：码是向左对齐的 16 位，只有前 `len` 位有用。
struct Entry {
    len: u32,
    code: usize,
    key: u8,
}

impl Table {
    /// 码重叠的话先出现的算数（与 ImageMagick 一致）。
    fn build(entries: &[Entry]) -> Self {
        let mut lut = vec![0u16; 1 << 16];
        for e in entries {
            let span = 1usize << (16 - e.len);
            for slot in &mut lut[e.code..e.code + span] {
                if *slot == 0 {
                    *slot = (e.len as u16) << 8 | u16::from(e.key);
                }
            }
        }
        Self {
            lut: lut.into_boxed_slice(),
        }
    }
}

/// 读 `count` 张表：每张先是项数减一，然后每项 4 个字节（码长减一，16 位的码，差值）。
/// 返回各张表的各项，以及表结束的位置（字节）。码长超过 16、或码在有用的位之外还有 1 的，不是表。
fn read_entries(data: &[u8], at: usize, count: usize) -> Option<(Vec<Vec<Entry>>, usize)> {
    let mut at = at;
    let mut tables = Vec::with_capacity(count);
    for _ in 0..count {
        let n = usize::from(*data.get(at)?) + 1;
        let raw = data.get(at + 1..at + 1 + n * 4)?;
        at += 1 + n * 4;
        let mut entries = Vec::with_capacity(n);
        for e in raw.chunks_exact(4) {
            let len = u32::from(e[0]) + 1;
            if len > 16 {
                return None;
            }
            let code = usize::from(u16::from_be_bytes([e[1], e[2]]));
            if code & ((1 << (16 - len)) - 1) != 0 {
                return None;
            }
            entries.push(Entry {
                len,
                code,
                key: e[3],
            });
        }
        tables.push(entries);
    }
    Some((tables, at))
}

/// 取从 `bit` 位起的 32 位；超出文件的部分当 0。
fn peek(data: &[u8], bit: usize) -> u32 {
    let at = bit / 8;
    let word = match data.get(at..at.saturating_add(8)) {
        Some(b) => u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
        None => (0..8).fold(0u64, |w, k| {
            w << 8 | u64::from(data.get(at + k).copied().unwrap_or(0))
        }),
    };
    ((word << (bit % 8)) >> 32) as u32
}

fn is_sync(window: u32) -> bool {
    window & SYNC_MASK == SYNC
}

/// 找 `from` 位（含）以后的第一个同步标记，返回它开头的位置。
/// 23 个连续的 1 不管怎么对齐，里面总有两个整字节的 0xFF，先按字节找这个，再在附近逐位核对。
fn find_sync(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from.div_ceil(8);
    while i + 1 < data.len() {
        if data[i] == 0xFF && data[i + 1] == 0xFF {
            let lo = (i * 8).saturating_sub(7).max(from);
            if let Some(found) = (lo..=i * 8).find(|&bit| is_sync(peek(data, bit))) {
                return Some(found);
            }
        }
        i += 1;
    }
    None
}

/// 行头里的（色面号，行号）。`sync` 是同步标记的位置。
fn header(data: &[u8], sync: usize) -> (u32, usize) {
    let bits = peek(data, sync + SYNC_BITS) >> 16;
    (bits >> 14, ((bits >> 1) & 0x1FFF) as usize)
}

/// 色面号对应第几个目标（亮度、Cb、Cr）；1 不是合法的色面号。
fn slot_of(plane: u32) -> Option<usize> {
    match plane {
        0 => Some(0),
        2 => Some(1),
        3 => Some(2),
        _ => None,
    }
}

/// 打开 `at` 处的一份差值数据：读表、找第一个同步标记、看第一个行头说得过去。不像的话返回 `None`。
fn open(data: &[u8], at: usize, tables: usize, height: usize) -> Option<Stream> {
    let (entries, end) = read_entries(data, at, tables)?;
    // 哈夫曼表不会只有一项（那样每个点的差值都一样，用不着存）；全是零的空白却能读成只有一项的表，要排除
    if entries.iter().any(|table| table.len() < 2) {
        return None;
    }
    let first = find_sync(data, end * 8)?;
    if first / 8 - end > SYNC_REACH {
        return None;
    }
    let (plane, row) = header(data, first);
    if slot_of(plane)? >= tables || row >= height {
        return None;
    }
    Some(Stream {
        tables: entries.iter().map(|e| Table::build(e)).collect(),
        first,
    })
}

/// 要加差值的一个平面。
struct Target<'a> {
    px: &'a mut [u8],
    width: usize,
    rows: usize,
    /// 色度平面：行头里的行号是亮度行的行号，要除以二。
    halved: bool,
}

impl<'a> Target<'a> {
    fn new(px: &'a mut [u8], width: usize, rows: usize, halved: bool) -> Self {
        Self {
            px,
            width,
            rows,
            halved,
        }
    }
}

struct Outcome {
    /// 加上了多少行（各个平面的行一起数）。
    rows: usize,
    /// 结束标记读完的位置（位）；`None` 是还没读到结束标记数据就没了。
    end: Option<usize>,
}

/// 一行的差值：读 `count` 个点，行里碰到不认得的码、没到数就撞上同步标记、或数完了后面不是同步标记，都是坏行。
/// 成功时返回后面那个同步标记的位置，差值留在 `deltas` 里。
fn read_row(
    data: &[u8],
    table: &Table,
    mut at: usize,
    count: usize,
    deltas: &mut Vec<i8>,
) -> Option<usize> {
    deltas.clear();
    for _ in 0..count {
        let window = peek(data, at);
        if is_sync(window) {
            return None;
        }
        let entry = table.lut[(window >> 16) as usize];
        if entry == 0 {
            return None;
        }
        deltas.push(entry as u8 as i8);
        at += usize::from(entry >> 8);
    }
    is_sync(peek(data, at)).then_some(at)
}

/// 把整份数据里的行加到各个平面上。
/// 一行要整行都对（码都认得、点数正好、后面接着同步标记）才加，坏了的整行丢掉，往后找下一个同步标记接着读；
/// 同一行出现两次、行号越界、色面号不对的，同样丢掉。这样文件中间坏一段，只损失那一段的行。
fn apply(data: &[u8], stream: &Stream, height: usize, targets: &mut [Target]) -> Outcome {
    let mut outcome = Outcome { rows: 0, end: None };
    let mut seen: Vec<Vec<bool>> = targets.iter().map(|t| vec![false; t.rows]).collect();
    let mut deltas = Vec::new();
    let mut at = stream.first;
    loop {
        let (plane, row) = header(data, at);
        let body = at + SYNC_BITS + HEADER_BITS;
        if row == height {
            outcome.end = Some(body);
            break;
        }
        let slot = slot_of(plane).filter(|&s| s < targets.len());
        let next = slot.and_then(|slot| {
            let target = &mut targets[slot];
            let line = if target.halved { row >> 1 } else { row };
            if line >= target.rows || seen[slot][line] {
                return None;
            }
            let next = read_row(data, &stream.tables[slot], body, target.width, &mut deltas)?;
            let px = &mut target.px[line * target.width..(line + 1) * target.width];
            for (p, &d) in px.iter_mut().zip(&deltas) {
                *p = (i16::from(*p) + i16::from(d)).clamp(0, 255) as u8;
            }
            seen[slot][line] = true;
            outcome.rows += 1;
            Some(next)
        });
        match next.or_else(|| find_sync(data, body)) {
            Some(sync) => at = sync,
            None => break,
        }
    }
    outcome
}

// ---------- 颜色 ----------

/// 放大的倍数：公式里的系数各有 4 位小数，乘起来 7 位，所以用放大 10⁷ 倍的整数算，四舍五入时不受浮点误差影响。
const SCALE: i64 = 10_000_000;

/// PhotoYCC 换成视频 RGB 的公式（柯达）：
///
/// ```text
/// L  = 1.3584 · Y
/// C1 = 2.2179 · (Cb − 156)
/// C2 = 1.8215 · (Cr − 137)
/// R = L + C2
/// G = L − 0.194 · C1 − 0.509 · C2
/// B = L + C1
/// ```
///
/// 各项只取决于一个分量，先按分量排成表。
struct Colour {
    luma: [i64; 256],
    blue: [i64; 256],
    red: [i64; 256],
    green_from_blue: [i64; 256],
    green_from_red: [i64; 256],
}

impl Colour {
    fn new() -> Self {
        fn table(term: impl Fn(i64) -> i64) -> [i64; 256] {
            std::array::from_fn(|v| term(v as i64))
        }
        Self {
            luma: table(|y| y * 13_584_000),
            blue: table(|cb| (cb - 156) * 22_179_000),
            red: table(|cr| (cr - 137) * 18_215_000),
            // 0.194 × 2.2179 与 0.509 × 1.8215，各自正好 7 位小数
            green_from_blue: table(|cb| (cb - 156) * 4_302_726),
            green_from_red: table(|cr| (cr - 137) * 9_271_435),
        }
    }

    /// 换成不透明的 0xAARRGGBB。
    fn pack(&self, y: u8, cb: u8, cr: u8) -> u32 {
        let (y, cb, cr) = (usize::from(y), usize::from(cb), usize::from(cr));
        let l = self.luma[y];
        let r = l + self.red[cr];
        let g = l - self.green_from_blue[cb] - self.green_from_red[cr];
        let b = l + self.blue[cb];
        0xFF00_0000 | level(r) << 16 | level(g) << 8 | level(b)
    }
}

/// 放大了 10⁷ 倍的值，四舍五入到 0..=255。
fn level(v: i64) -> u32 {
    let v = v + SCALE / 2;
    if v <= 0 {
        0
    } else {
        (v / SCALE).min(255) as u32
    }
}

fn to_bitmap(planes: &Planes) -> Bitmap {
    let cb = upsample(&planes.cb, planes.w / 2, planes.h / 2);
    let cr = upsample(&planes.cr, planes.w / 2, planes.h / 2);
    let colour = Colour::new();
    let px = planes
        .y
        .iter()
        .zip(&cb)
        .zip(&cr)
        .map(|((&y, &cb), &cr)| colour.pack(y, cb, cr))
        .collect();
    Bitmap::from_argb(planes.w, planes.h, px, true)
}
