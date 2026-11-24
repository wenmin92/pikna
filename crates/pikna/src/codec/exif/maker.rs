//! MakerNote（Exif 子表里的 0x927C）：相机厂商自己的那一块。
//!
//! 各家的版式不同：有没有前缀、表从哪里起、值的偏移从哪里算起、字节序跟不跟外层。
//! 这里只认版式，把那张表读成 [`Ifd`]；各个标签是什么意思，是 `sheet::exif::maker` 的事。
//!
//! 认得的：Canon、Nikon（带 TIFF 头的那一版：D1 以来的单反与后来的卡片机）、Fujifilm、
//! Panasonic、Sony、Olympus。其余牌子、老机型、整块加密的，当作没有，不去猜。
//! 数据是外来的：偏移、个数都可能是假的，读不出来就丢掉，不能 panic。

use super::tags::Ifd;
use super::{unit, Reader, IFD, LONG, MAX_ENTRIES};

/// Exif 子表里 MakerNote 的标签。
const MAKER_NOTE: u16 = 0x927C;
/// Olympus 主表里指向设备信息（机身序号、镜头……）子表的标签。
const OLYMPUS_EQUIPMENT: u16 = 0x2010;

/// 相机牌子。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    Canon,
    Nikon,
    Fujifilm,
    Panasonic,
    Sony,
    Olympus,
}

/// 读出来的 MakerNote。
#[derive(Debug)]
pub struct Note {
    pub brand: Brand,
    /// 厂商的主表。
    pub main: Ifd,
    /// 主表指向的第二张表：Olympus 的设备信息；别的牌子没有，是空的。
    pub extra: Ifd,
}

/// 表在哪里、值的偏移从哪里算起；位置都是在整块 EXIF 数据里的位置。
struct Layout {
    brand: Brand,
    /// 值的偏移的零点。
    base: usize,
    /// 表的位置。
    ifd: usize,
    /// 这一块自己声明的字节序；`None` 是没说，要看外层、再核对一下。
    little: Option<bool>,
}

/// 读 `exif_ifd`（Exif 子表）里的 MakerNote。`make` 是主表里的厂商名，没有前缀的版式靠它认。
pub(super) fn read(outer: &Reader<'_>, exif_ifd: usize, make: Option<&str>) -> Option<Note> {
    let entry = outer
        .positions(exif_ifd)
        .find(|&e| outer.u16(e) == Some(MAKER_NOTE))?;
    let raw = outer.raw_entry(entry, usize::MAX)?;
    let layout = layout(outer, raw.value, raw.at, make)?;
    let little = layout
        .little
        .unwrap_or_else(|| guess_order(outer, layout.ifd));
    let mut note = Reader::order(outer.data.get(layout.base..)?, little);
    let ifd = layout.ifd.checked_sub(layout.base)?;
    if layout.brand == Brand::Canon {
        note.shift = footer_shift(&note, raw.value, raw.at.checked_sub(layout.base)?, ifd);
    }
    let main = note.ifd(ifd);
    let extra = match layout.brand {
        Brand::Olympus => olympus_equipment(&note, ifd),
        _ => Ifd::default(),
    };
    Some(Note {
        brand: layout.brand,
        main,
        extra,
    })
}

/// Olympus 主表里 0x2010 指向的设备信息（机身序号、固件、镜头……）子表。新机型的条目是 IFD 类型，
/// 值就是子表的位置；E-1 那一代把它写成 UNDEFINED，子表的内容就是那个值，位置是值所在的地方。
fn olympus_equipment(note: &Reader<'_>, ifd: usize) -> Ifd {
    let entry = note
        .positions(ifd)
        .find(|&e| note.u16(e) == Some(OLYMPUS_EQUIPMENT));
    let at = entry.and_then(|entry| {
        let raw = note.raw_entry(entry, usize::MAX)?;
        match raw.kind {
            IFD | LONG => note.u32(raw.at).map(|at| at as usize),
            _ => (raw.value.len() > 4).then_some(raw.at),
        }
    });
    at.map_or_else(Ifd::default, |at| note.ifd(at))
}

/// Canon 的 MakerNote 末尾常有 8 个字节的“尾巴”：同字节序的 TIFF 标记（`II*\0` 或 `MM\0*`）加一个
/// 4 字节整数，记着这块 MakerNote 原先在文件里的位置。图被别的软件重存、MakerNote 挪了地方，
/// 而里面存的值偏移还是老的，两个位置之差就是要补上的数：`bytes` 是这一块的字节，`at` 是它现在的位置，
/// `ifd` 是表的位置（都以 `note` 的数据为准）。返回 0 是不用补：没有尾巴、没挪过，或者尾巴过时了
/// ——有的软件改了偏移却没改尾巴，那时值正好排到尾巴跟前，偏移本来就是对的。
fn footer_shift(note: &Reader<'_>, bytes: &[u8], at: usize, ifd: usize) -> i64 {
    let Some(footer) = bytes.len().checked_sub(8).map(|from| &bytes[from..]) else {
        return 0;
    };
    let mark: &[u8] = if note.little { b"II*\0" } else { b"MM\0*" };
    if !footer.starts_with(mark) {
        return 0;
    }
    let Some(old) = Reader::order(footer, note.little).u32(4) else {
        return 0;
    };
    let shift = at as i64 - i64::from(old);
    // 放在表外的值里，最靠后的一块排到哪里
    let mut last: Option<(usize, usize)> = None;
    for entry in note.positions(ifd) {
        let (Some(kind), Some(count), Some(start)) = (
            note.u16(entry + 2),
            note.u32(entry + 4),
            note.u32(entry + 8),
        ) else {
            continue;
        };
        let Some(size) = unit(kind).and_then(|width| width.checked_mul(count as usize)) else {
            continue;
        };
        let start = start as usize;
        if size > 4 && last.is_none_or(|(before, _)| start > before) {
            last = Some((start, size));
        }
    }
    let Some((start, size)) = last else {
        return 0;
    };
    let spare = (at + bytes.len()) as i64 - 8 - (start + size) as i64;
    if matches!(spare, 0 | 1) {
        0
    } else {
        shift
    }
}

/// 认版式：`note` 是这一块的字节，`at` 是它在整块数据里的位置。
fn layout(outer: &Reader<'_>, note: &[u8], at: usize, make: Option<&str>) -> Option<Layout> {
    // 值的偏移从整块数据的开头算、表跟在 `header` 字节的前缀后面
    let plain = |brand, header: usize| {
        Some(Layout {
            brand,
            base: 0,
            ifd: at.checked_add(header)?,
            little: None,
        })
    };
    if let Some(rest) = note.strip_prefix(b"Nikon\0") {
        // 只认版本 2：版本号和两个字节的填充之后，是自带的 TIFF 头，表的位置与偏移都从那个头算起
        // （版本 1 是老卡片机的另一套标签，不读）
        if rest.first() != Some(&2) {
            return None;
        }
        let base = at.checked_add(10)?;
        let inner = Reader::new(outer.data.get(base..)?)?;
        let (ifd, _) = inner.first_ifd()?;
        return Some(Layout {
            brand: Brand::Nikon,
            base,
            ifd: base.checked_add(ifd)?,
            little: Some(inner.little),
        });
    }
    if note.starts_with(b"FUJIFILM") {
        // 一律小端；8 起的 4 个字节是表的位置，偏移都从这一块的开头算起
        let ifd = Reader::order(note, true).u32(8)? as usize;
        return Some(Layout {
            brand: Brand::Fujifilm,
            base: at,
            ifd: at.checked_add(ifd)?,
            little: Some(true),
        });
    }
    if note.starts_with(b"Panasonic\0\0\0") {
        return plain(Brand::Panasonic, 12);
    }
    if note.starts_with(b"SONY DSC \0\0\0") || note.starts_with(b"SONY CAM \0\0\0") {
        return plain(Brand::Sony, 12);
    }
    if note.starts_with(b"OLYMPUS\0") {
        // 8 起两个字节是字节序标记，表在 12；偏移从这一块的开头算起
        let little = match note.get(8..10)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        return Some(Layout {
            brand: Brand::Olympus,
            base: at,
            ifd: at.checked_add(12)?,
            little: Some(little),
        });
    }
    if note.starts_with(b"OLYMP\0") {
        return plain(Brand::Olympus, 8);
    }
    // Canon 没有前缀，表从头开始；只好看主表里写的厂商
    if make.is_some_and(|m| m.to_ascii_lowercase().starts_with("canon")) {
        return plain(Brand::Canon, 0);
    }
    None
}

/// 没有声明字节序的表：按外层的字节序读，除非条目数那样读不成样子、反过来读才像样
/// ——图被别的软件重存过时，外层换了字节序而 MakerNote 原样带着没动，是常有的事。
fn guess_order(outer: &Reader<'_>, ifd: usize) -> bool {
    let plausible = |little| {
        Reader::order(outer.data, little)
            .u16(ifd)
            .is_some_and(|n| (1..=MAX_ENTRIES).contains(&usize::from(n)))
    };
    if plausible(outer.little) || !plausible(!outer.little) {
        outer.little
    } else {
        !outer.little
    }
}

#[cfg(test)]
pub(crate) mod tests;
