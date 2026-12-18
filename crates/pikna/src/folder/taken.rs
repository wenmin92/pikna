//! 拍摄日期：“按拍摄日期排序”要用的东西。
//!
//! 日期取自 EXIF 的拍摄时间（`DateTimeOriginal`），没有就用数字化时间（`DateTimeDigitized`）。
//! 读的是文件头里的 EXIF，不解码像素：一张图只读开头那一小段（JPEG 的头几个段、PNG 与 WebP 的
//! 头几块、HEIC 的 `meta` 盒子……），见 [`exif_of`]。认得的容器有 JPEG、PNG、WebP、TIFF 家族
//! （TIFF、DNG 与大多数相机的 RAW）、HEIC 与 AVIF；别的格式没有日期可读。
//!
//! 一个文件夹几千张图读下来要几秒，不能放在界面线程里：排序（见 [`super::order`]）只查缓存，
//! 缓存里没有的当作没有日期；缺的由 [`fill`] 在后台补上，补完再排一次。缓存按路径记，
//! 文件的修改时间或大小变了就作废；读过而没有日期的也记着，免得每次都白读一遍。

use std::collections::HashMap;
use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::SystemTime;

use crate::codec::exif::tags::{self, Stamps};
use crate::guard;
use crate::i18n::tr;

/// 一份 EXIF 数据最多读多大：JPEG 的 APP1 段本来就装不下更多（64 KiB），HEIC 里的 Exif 项也不会大到哪去。
const MAX_EXIF: u64 = 1 << 20;
/// HEIC 的 `meta` 盒子最多读多大：里面是各个项的清单，几十 KB 已经很多了。
const MAX_META: u64 = 4 << 20;
/// TIFF 家族先读多少：相机 RAW 的目录与拍摄时间都在文件最前面，这么多一般够了。
const TIFF_FIRST: u64 = 64 << 10;
/// 前面那一段里没找到日期，TIFF 再往后读到这么多为止。目录排在更后面的（有的 TIFF 把目录写在
/// 图像数据之后）读不到，当作没有日期。
const TIFF_PREFIX: u64 = 1 << 20;
/// 找一个段、一块或一个盒子时最多翻过多少个：畸形的文件不能让这一步没完没了。
const MAX_STEPS: usize = 4096;
/// `iloc` 里最多看多少项。
const MAX_ITEMS: u64 = 4096;
/// 同时读文件的线程数上限：再多，磁盘也跟不上。
const MAX_WORKERS: usize = 4;
/// 缓存最多记多少个文件：记满了就从头记起（几十万张图的目录也够用了）。
const MAX_CACHED: usize = 200_000;
/// 比这更早的年份当作相机没设好时间。
const MIN_YEAR: u32 = 1826;

/// 一张图的拍摄时刻：EXIF 里的本地时间，不带时区（相机一般也没记）。
/// 字段按先后排列，所以直接比大小就是比早晚。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Taken {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    /// 亚秒，换算成微秒：连拍的几张同在一秒里，靠它分先后。
    micros: u32,
}

impl Taken {
    /// 读 EXIF 的时间文字：`2024:05:01 12:34:56`；用 `-` 或 `/` 分隔日期、用 `T` 分隔日期与时间的
    /// 个别软件也这么写，一并认。`sub` 是亚秒位（`"45"` 是 0.45 秒）。
    /// 相机没设时间的（全是 0 或空白）、月日时分秒超出范围的不算。
    pub fn parse(text: &str, sub: Option<&str>) -> Option<Taken> {
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        let (date, time) = match text.split_once([' ', 'T']) {
            Some((date, time)) => (date, time.trim_start()),
            None => (text, ""),
        };
        let mut parts = date.split([':', '-', '/']);
        let year = digits(parts.next()?, 4..=4)?;
        let month = digits(parts.next()?, 1..=2)?;
        let day = digits(parts.next()?, 1..=2)?;
        if parts.next().is_some() {
            return None;
        }
        let (hour, minute, second) = if time.is_empty() {
            (0, 0, 0)
        } else {
            let mut clock = time.split(':');
            let hour = digits(clock.next()?, 1..=2)?;
            let minute = digits(clock.next()?, 1..=2)?;
            // 秒后面可能还跟着小数或时区（`30.5`、`30+08`），只要开头的两位
            let second = clock
                .next()
                .map_or(Some(0), |s| digits(leading_digits(s), 1..=2))?;
            (hour, minute, second)
        };
        let fits = (MIN_YEAR..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && hour <= 23
            && minute <= 59
            && second <= 60;
        fits.then(|| Taken {
            year: year as u16,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
            second: second as u8,
            micros: micros(sub),
        })
    }
}

/// `part` 是不是 `width` 位的纯数字，是的话就是它的值。
fn digits(part: &str, width: std::ops::RangeInclusive<usize>) -> Option<u32> {
    if !width.contains(&part.len()) || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// 开头的（最多两位）数字。
fn leading_digits(text: &str) -> &str {
    let count = text.bytes().take(2).take_while(u8::is_ascii_digit).count();
    &text[..count]
}

/// 亚秒位换算成微秒：`"45"` 是 0.45 秒，也就是 450000 微秒；读不出来是 0。
fn micros(sub: Option<&str>) -> u32 {
    let text = sub.unwrap_or("").trim();
    let digits: Vec<u32> = text.chars().map_while(|c| c.to_digit(10)).take(6).collect();
    let value = digits.iter().fold(0, |n, d| n * 10 + d);
    value * 10u32.pow(6 - digits.len() as u32)
}

/// 从一份 EXIF 里挑出拍摄日期：拍摄时间，没有（或读不懂）就用数字化时间。
fn from_exif(exif: &[u8]) -> Option<Taken> {
    let Stamps {
        original,
        original_sub,
        digitized,
        digitized_sub,
    } = tags::stamps(exif)?;
    let parsed =
        |text: Option<String>, sub: Option<String>| Taken::parse(text.as_deref()?, sub.as_deref());
    parsed(original, original_sub).or_else(|| parsed(digitized, digitized_sub))
}

/// 文件的“版本”：缓存里的日期只在文件的修改时间与大小都没变时才算数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl Stamp {
    pub fn of(meta: &Metadata) -> Stamp {
        Stamp {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }

    /// Converts from the metadata gathered at enumeration time (see [`super::Meta`]):
    /// the same facts `of` would read out, without touching the disk again (with a network
    /// drive down, one stat is one SMB timeout).
    pub fn of_carried(meta: &super::Meta) -> Stamp {
        Stamp {
            modified: meta.modified,
            len: meta.size,
        }
    }
}

/// 缓存里的一项：读的时候文件是什么样，以及读出了什么（`None` 是读过了、没有日期）。
struct Slot {
    stamp: Stamp,
    taken: Option<Taken>,
}

fn cache() -> MutexGuard<'static, HashMap<PathBuf, Slot>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Slot>>> = OnceLock::new();
    CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// 缓存里 `path` 的日期：外层的 `None` 是还没读过（或读过之后文件变了），内层的 `None` 是读过了、没有日期。
fn cached(path: &Path, stamp: &Stamp) -> Option<Option<Taken>> {
    cache()
        .get(path)
        .filter(|slot| slot.stamp == *stamp)
        .map(|slot| slot.taken)
}

fn remember(path: &Path, stamp: Stamp, taken: Option<Taken>) {
    let mut cache = cache();
    if cache.len() >= MAX_CACHED {
        cache.clear();
    }
    cache.insert(path.to_path_buf(), Slot { stamp, taken });
}

/// 测试用：把 `path` 当下这一版的拍摄日期定为 `text`（`None` 是读过了、没有），就像后台已经读过它一样。
#[cfg(test)]
pub(super) fn seed(path: &Path, text: Option<&str>) {
    let stamp = Stamp::of(&fs::metadata(path).unwrap());
    remember(path, stamp, text.and_then(|t| Taken::parse(t, None)));
}

/// 排序用：缓存里这个文件的拍摄日期。没读过、读过没有、读过之后文件又变了，都是 `None`——
/// 排序不去读文件，缺的由 [`fill`] 补。
pub fn lookup(path: &Path, stamp: &Stamp) -> Option<Taken> {
    cached(path, stamp).flatten()
}

/// Whether the cache holds this file's current version's date (either outcome counts:
/// having read one that has no date is still "known"). A file that can no longer be read
/// needs no re-reading and counts as known. The per-file statting check only serves tests
/// now: the UI goes through the disk-free [`is_known_at`].
#[cfg(test)]
pub fn is_known(path: &Path) -> bool {
    fs::metadata(path).map_or(true, |meta| cached(path, &Stamp::of(&meta)).is_some())
}

/// The disk-free variant of `is_known`: the stamp comes from the metadata gathered at
/// enumeration time ([`super::Meta`]), so checks on the UI thread need no per-file stat
/// (with a network drive down, one stat is one SMB timeout).
pub fn is_known_at(path: &Path, stamp: &Stamp) -> bool {
    cached(path, stamp).is_some()
}

/// The cached taken-date of this file's current version. The per-file statting lookup only
/// serves tests now: sorting and checks on the UI rely on enumeration-time metadata alone.
#[cfg(test)]
pub fn known_date(path: &Path) -> Option<Taken> {
    let meta = fs::metadata(path).ok()?;
    lookup(path, &Stamp::of(&meta))
}

/// 一批文件改了名（每项是旧路径与新路径）：缓存里的日期跟着走，不必重读。
/// 对调（a↔b）这样的改名里新路径正是别项的旧路径，所以先全取下来再放回去。
pub fn moved(moves: &[(PathBuf, PathBuf)]) {
    let mut cache = cache();
    let carried: Vec<(PathBuf, Slot)> = moves
        .iter()
        .filter_map(|(from, to)| cache.remove(from).map(|slot| (to.clone(), slot)))
        .collect();
    cache.extend(carried);
}

/// 读 `path` 的拍摄日期：缓存里有就用缓存，没有就读文件头，读完记进缓存。
/// 文件头是不可信的数据，解析出了岔子（panic）也只算这个文件没有日期。
fn date_of(path: &Path) -> Option<Taken> {
    let Ok(meta) = fs::metadata(path) else {
        return None;
    };
    let stamp = Stamp::of(&meta);
    if let Some(known) = cached(path, &stamp) {
        return known;
    }
    let taken = guard::run(tr("读拍摄日期"), || read(path)).ok().flatten();
    remember(path, stamp, taken);
    taken
}

/// 打开文件，读出它的拍摄日期。
fn read(path: &Path) -> Option<Taken> {
    let mut file = File::open(path).ok()?;
    from_exif(&exif_of(&mut file)?)
}

/// 读 `paths` 里每个文件的拍摄日期，记进缓存：几个线程一起读，`live` 返回 `false`（这一轮已经没人要了）
/// 就停；每读完一个文件调一次 `progress`，参数是到目前为止读完了几个。读完（或被叫停）才返回。
pub fn fill(paths: &[PathBuf], live: impl Fn() -> bool + Sync, progress: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let workers = thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, MAX_WORKERS)
        .min(paths.len());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                while live() {
                    let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    date_of(path);
                    progress(done.fetch_add(1, Ordering::Relaxed) + 1);
                }
            });
        }
    });
}

/// 认出文件是哪种容器，把里面的 EXIF（TIFF 版式的那一份，不带 `Exif\0\0` 前缀）读出来。
/// 认的是文件头而不是扩展名；没有 EXIF、不认得的容器、或者文件是畸形的，都是 `None`。
fn exif_of<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    let mut magic = [0u8; 12];
    file.read_exact(&mut magic).ok()?;
    match magic {
        [0xFF, 0xD8, ..] => jpeg(file),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => png(file),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => webp(file),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => tiff(file),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => heif(file),
        _ => None,
    }
}

/// 从当前位置读 `len` 个字节；比 `cap` 大（头里写的长度不可信）或者文件里没有这么多就是 `None`。
fn take<R: Read>(file: &mut R, len: u64, cap: u64) -> Option<Vec<u8>> {
    if len > cap {
        return None;
    }
    let mut bytes = Vec::new();
    file.by_ref().take(len).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == len).then_some(bytes)
}

/// 越过 `len` 个字节。
fn skip<R: Seek>(file: &mut R, len: u64) -> Option<()> {
    file.seek(SeekFrom::Current(i64::try_from(len).ok()?))
        .ok()
        .map(drop)
}

/// JPEG：EXIF 在 `Exif\0\0` 打头的 APP1 段里，排在图像数据（SOS）之前。
fn jpeg<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(2)).ok()?;
    for _ in 0..MAX_STEPS {
        let mut byte = [0u8; 1];
        file.read_exact(&mut byte).ok()?;
        if byte[0] != 0xFF {
            return None;
        }
        // 标记前面可以垫任意多个 0xFF
        while byte[0] == 0xFF {
            file.read_exact(&mut byte).ok()?;
        }
        let marker = byte[0];
        match marker {
            // 图像数据开始（SOS）或文件结束（EOI）：再往后没有头部的段了
            0xDA | 0xD9 | 0x00 => return None,
            // 不带长度的标记
            0x01 | 0xD0..=0xD7 => continue,
            _ => {}
        }
        let mut len = [0u8; 2];
        file.read_exact(&mut len).ok()?;
        let body = u64::from(u16::from_be_bytes(len)).checked_sub(2)?;
        if marker == 0xE1 && body >= 6 {
            let mut name = [0u8; 6];
            file.read_exact(&mut name).ok()?;
            if &name == b"Exif\0\0" {
                return take(file, body - 6, MAX_EXIF);
            }
            skip(file, body - 6)?;
        } else {
            skip(file, body)?;
        }
    }
    None
}

/// PNG：EXIF 在 `eXIf` 块里；它要排在图像数据（IDAT）前面才读得到——数据后面的块不去翻，
/// 那要把整个文件的块头都过一遍。
fn png<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(8)).ok()?;
    for _ in 0..MAX_STEPS {
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let len = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        match &head[4..] {
            b"eXIf" => return take(file, len, MAX_EXIF),
            b"IDAT" | b"IEND" => return None,
            // 内容之后还有 4 字节的校验
            _ => skip(file, len + 4)?,
        }
    }
    None
}

/// WebP：EXIF 在 `EXIF` 块里，按规范排在图像数据后面，所以要一块块跳过去找。
fn webp<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(12)).ok()?;
    for _ in 0..MAX_STEPS {
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let len = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        if &head[..4] == b"EXIF" {
            return take(file, len, MAX_EXIF);
        }
        // 块的内容补成偶数个字节
        skip(file, len + (len & 1))?;
    }
    None
}

/// TIFF 家族：整个文件就是 EXIF 的版式，读开头一段当 EXIF 用。先读一小段，里面没有日期再多读一些。
fn tiff<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut data = Vec::new();
    for window in [TIFF_FIRST, TIFF_PREFIX] {
        let more = window - data.len() as u64;
        file.by_ref().take(more).read_to_end(&mut data).ok()?;
        // 读满了才可能还有后文；文件已经读完，或者已经找到日期，就不必再读
        if (data.len() as u64) < window || from_exif(&data).is_some() {
            break;
        }
    }
    Some(data)
}

/// HEIC 与 AVIF（ISO 基础媒体文件）：`meta` 盒子里 `iinf` 列着各个项的类型，`iloc` 说各项的数据在文件
/// 的什么位置；类型是 `Exif` 的那一项，数据就是 EXIF（开头 4 个字节是它与 TIFF 头之间隔了多少）。
fn heif<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    let meta = meta_box(file)?;
    // `meta` 是带版本与标志（4 个字节）的盒子，之后才是子盒子
    let parts = children(meta.get(4..)?);
    let part = |kind: &[u8; 4]| parts.iter().find(|(k, _)| k == kind).map(|(_, body)| *body);
    let id = exif_item(part(b"iinf")?)?;
    let (offset, len) = locate(part(b"iloc")?, id)?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let item = take(file, len, MAX_EXIF)?;
    let gap = usize::try_from(be(&item, 0, 4)?).ok()?;
    item.get(gap.checked_add(4)?..).map(<[u8]>::to_vec)
}

/// 顶层盒子里的 `meta`（内容部分）；顶层的盒子一个个跳过去找，`mdat` 那样的大盒子不会被读进来。
fn meta_box<R: Read + Seek>(file: &mut R) -> Option<Vec<u8>> {
    let mut at = 0u64;
    for _ in 0..MAX_STEPS {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let kind = [head[4], head[5], head[6], head[7]];
        let (size, header) = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            // 一直到文件末尾：只有 `meta` 本身会在乎，但它这样写的话就没法知道有多大了
            0 => return None,
            1 => {
                let mut large = [0u8; 8];
                file.read_exact(&mut large).ok()?;
                (u64::from_be_bytes(large), 16)
            }
            n => (u64::from(n), 8),
        };
        let body = size.checked_sub(header)?;
        if &kind == b"meta" {
            return take(file, body, MAX_META);
        }
        at = at.checked_add(size)?;
    }
    None
}

/// `data` 里开头 `width`（0 到 8）个字节按大端读成整数。
fn be(data: &[u8], at: usize, width: usize) -> Option<u64> {
    if width > 8 {
        return None;
    }
    let bytes = data.get(at..at.checked_add(width)?)?;
    Some(bytes.iter().fold(0, |n, &b| (n << 8) | u64::from(b)))
}

/// 切下开头的一个盒子：（类型，内容，其后的数据）。大小写成 0 是一直到末尾，写成 1 是后面跟着 64 位的大小。
fn split_box(data: &[u8]) -> Option<([u8; 4], &[u8], &[u8])> {
    let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
    let (size, header) = match be(data, 0, 4)? {
        0 => (data.len() as u64, 8),
        1 => (be(data, 8, 8)?, 16),
        n => (n, 8),
    };
    let size = usize::try_from(size).ok()?;
    if size < header || size > data.len() {
        return None;
    }
    Some((kind, &data[header..size], &data[size..]))
}

/// 一段数据里并排的各个盒子：（类型，内容）。后面的数据残缺就到此为止。
fn children(mut data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    while found.len() < MAX_STEPS {
        let Some((kind, body, rest)) = split_box(data) else {
            break;
        };
        found.push((kind, body));
        data = rest;
    }
    found
}

/// `iinf`（各个项的清单）里类型是 `Exif` 的那一项的编号。
fn exif_item(iinf: &[u8]) -> Option<u64> {
    let version = *iinf.first()?;
    // 版本与标志占 4 个字节，然后是项数（版本 0 是 16 位，往后是 32 位），再往后才是各项的 `infe` 盒子
    let entries = iinf.get(if version == 0 { 6 } else { 8 }..)?;
    children(entries)
        .into_iter()
        .filter(|(kind, _)| kind == b"infe")
        .find_map(|(_, infe)| {
            // 版本 2 以前的 `infe` 没有类型字段，装不了 Exif
            let (id, at) = match *infe.first()? {
                2 => (be(infe, 4, 2)?, 6),
                3 => (be(infe, 4, 4)?, 8),
                _ => return None,
            };
            // 编号后面是 16 位的保护标记，再后面才是四个字母的项类型
            (infe.get(at + 2..at + 6)? == b"Exif").then_some(id)
        })
}

/// `iloc`（各项数据的位置）里项 `id` 的数据在文件中的起点与长度；只认放在文件本身里（构造方法 0）、
/// 不分段的。
fn locate(iloc: &[u8], id: u64) -> Option<(u64, u64)> {
    let version = *iloc.first()?;
    if version > 2 {
        return None;
    }
    // 版本与标志占 4 个字节；接下来两个字节各拆成两个 4 位的字段：位置与长度各占几个字节、
    // 基准偏移占几个字节、（版本 1 起）区段编号占几个字节
    let (sizes, more) = (*iloc.get(4)?, *iloc.get(5)?);
    let offset_size = usize::from(sizes >> 4);
    let length_size = usize::from(sizes & 0xF);
    let base_size = usize::from(more >> 4);
    let index_size = if version >= 1 {
        usize::from(more & 0xF)
    } else {
        0
    };
    let (count, mut at) = if version < 2 {
        (be(iloc, 6, 2)?, 8)
    } else {
        (be(iloc, 6, 4)?, 10)
    };
    for _ in 0..count.min(MAX_ITEMS) {
        let item = if version < 2 {
            be(iloc, at, 2)?
        } else {
            be(iloc, at, 4)?
        };
        at += if version < 2 { 2 } else { 4 };
        // 版本 1 起有一个字段，低 4 位是构造方法
        let method = if version >= 1 {
            at += 2;
            be(iloc, at - 2, 2)? & 0xF
        } else {
            0
        };
        // 数据引用编号
        at += 2;
        let base = be(iloc, at, base_size)?;
        at += base_size;
        let extents = be(iloc, at, 2)?;
        at += 2;
        let mut first = None;
        // 区段数是头里写的，宽度全是 0 的畸形数据不耗数据，所以也要自己限个数
        for i in 0..extents.min(MAX_ITEMS) {
            at += index_size;
            let offset = be(iloc, at, offset_size)?;
            at += offset_size;
            let length = be(iloc, at, length_size)?;
            at += length_size;
            if i == 0 {
                first = Some((offset, length));
            }
        }
        if item == id {
            let (offset, length) = first.filter(|_| method == 0 && extents == 1)?;
            return Some((base.checked_add(offset)?, length));
        }
    }
    None
}

#[cfg(test)]
mod tests;
