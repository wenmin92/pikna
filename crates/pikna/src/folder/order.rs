//! 列表的排序：按什么排、正序还是倒序，以及怎样比较两个条目。
//!
//! 名字永远参与比较（依据相同时用名字定先后），所以排出来的顺序总是确定的。
//! 压缩包里的图像只有名字可排：依据选了修改时间、大小、创建时间、拍摄日期或随机，也一样按名字排
//! （扩展名在压缩包里倒是读得到，但列表整个只按名字排，见 [`super::FileList::resort`]）。

use std::cmp::Ordering;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as Atomic};
use std::time::{SystemTime, UNIX_EPOCH};

use super::natural_cmp;
use super::taken::{self, Taken};
use crate::i18n::tr;
use crate::source::{file_name, Source};

/// 按什么排。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    /// 文件名，自然排序（img2 排在 img10 前面）。
    #[default]
    Name,
    /// 修改时间。
    Modified,
    /// 文件大小。
    Size,
    /// 扩展名（不分大小写）：同一种格式排在一起，同一种里再按名字排；没有扩展名的排在最前。
    Extension,
    /// 创建时间。有的文件系统不记，读不到的当作最旧。
    Created,
    /// 拍摄日期（EXIF 里的拍摄时间，见 [`super::taken`]）。排序本身不读文件，只查已经读好的缓存，
    /// 缓存里没有日期的（没有 EXIF、格式不带、还没读到）一律排在最后，不论正序倒序，它们之间按修改时间；
    /// 缺的日期由后台补上，补完再排一次。
    Taken,
    /// 随机：每选一次重新洗牌（[`reshuffle`]），洗好之后列表重排（改名、重新载入）顺序不变。
    Random,
}

impl SortKey {
    /// 全部的排序依据，按菜单上的顺序。
    pub const ALL: [SortKey; 7] = [
        SortKey::Name,
        SortKey::Modified,
        SortKey::Size,
        SortKey::Extension,
        SortKey::Created,
        SortKey::Taken,
        SortKey::Random,
    ];

    /// 状态文件里的写法。
    pub fn key(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Modified => "date",
            SortKey::Size => "size",
            SortKey::Extension => "ext",
            SortKey::Created => "created",
            SortKey::Taken => "taken",
            SortKey::Random => "random",
        }
    }

    /// 读状态文件里的写法（不分大小写）；不认识就是 `None`。
    pub fn parse(text: &str) -> Option<SortKey> {
        SortKey::ALL
            .into_iter()
            .find(|k| k.key().eq_ignore_ascii_case(text.trim()))
    }
}

/// 列表的排序方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Order {
    pub key: SortKey,
    /// 倒序：名字 Z→A、新的（晚的）在前、大的在前。随机排序没有顺序可倒，这一位对它只是把洗好的牌整个翻过来。
    pub reverse: bool,
}

impl Order {
    /// 换成按名字排，方向不变：压缩包里的列表就是这样。
    pub fn by_name(self) -> Order {
        Order {
            key: SortKey::Name,
            ..self
        }
    }

    /// 一句话说明，换排序之后提示用。
    pub fn describe(self) -> &'static str {
        match (self.key, self.reverse) {
            (SortKey::Name, false) => tr("按名称排序（A → Z）"),
            (SortKey::Name, true) => tr("按名称排序（Z → A）"),
            (SortKey::Modified, false) => tr("按修改时间排序（旧的在前）"),
            (SortKey::Modified, true) => tr("按修改时间排序（新的在前）"),
            (SortKey::Size, false) => tr("按大小排序（小的在前）"),
            (SortKey::Size, true) => tr("按大小排序（大的在前）"),
            (SortKey::Extension, false) => tr("按扩展名排序（A → Z）"),
            (SortKey::Extension, true) => tr("按扩展名排序（Z → A）"),
            (SortKey::Created, false) => tr("按创建时间排序（旧的在前）"),
            (SortKey::Created, true) => tr("按创建时间排序（新的在前）"),
            (SortKey::Taken, false) => tr("按拍摄日期排序（早的在前）"),
            (SortKey::Taken, true) => tr("按拍摄日期排序（晚的在前）"),
            (SortKey::Random, _) => tr("随机排序（再选一次重新洗牌）"),
        }
    }
}

/// 随机排序用的种子：同一个种子排出来的顺序是确定的，所以列表重排时顺序不会又洗一遍；
/// 只有 [`reshuffle`] 才换种子。0 是还没定。
static SEED: AtomicU64 = AtomicU64::new(0);

/// 眼下的种子；第一次用到时按时间定一个。
fn seed() -> u64 {
    match SEED.load(Atomic::Relaxed) {
        0 => reshuffle(),
        seed => seed,
    }
}

/// 换一个新种子：下一次按随机排，就是另一种顺序。
pub fn reshuffle() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    // 连着换两次、时钟又粗的话时间可能一样：混进上一个种子，保证每次都不同；种子不能是 0
    let next = (nanos ^ SEED.load(Atomic::Relaxed).rotate_left(17)).max(1);
    SEED.store(next, Atomic::Relaxed);
    next
}

/// 排序要用的信息：名字总有，别的只在需要时才去读文件（或算）。
struct Row {
    source: Source,
    name: String,
    /// 小写的扩展名，没有就是空串。
    ext: String,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
    size: u64,
    /// 缓存里的拍摄日期；没有（没读到、没有 EXIF、压缩包里的条目）是 `None`。
    taken: Option<Taken>,
    /// 洗牌后的名次：同一个种子下每个文件有固定的一个数。
    shuffled: u64,
}

impl Row {
    /// `meta_of` looks up the metadata gathered along with directory enumeration (see
    /// [`super::Meta`]): sorting is a pure-memory affair and cannot afford the disk — with
    /// a network drive down, one stat is one SMB timeout, and picking a sort order must not
    /// freeze the window. Entries the lookup misses (the current file appended at the end,
    /// archive entries) count as oldest and smallest and sort first, disturbing nothing else.
    fn new(
        source: Source,
        key: SortKey,
        seed: u64,
        meta_of: &dyn Fn(&Path) -> Option<super::Meta>,
    ) -> Row {
        let (name, path) = match &source {
            Source::File(path) => (file_name(path), Some(path)),
            Source::Entry { name, .. } => (name.clone(), None),
            Source::Pasted(_) | Source::Page { .. } => (source.label(), None),
        };
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let meta = match (path, key) {
            (Some(path), SortKey::Modified | SortKey::Size | SortKey::Created | SortKey::Taken) => {
                meta_of(path)
            }
            _ => None,
        };
        let (modified, created, size) =
            meta.map_or((None, None, 0), |m| (m.modified, m.created, m.size));
        // 拍摄日期只查缓存（读文件头是后台的事，见 `super::taken`），查不到的当作没有
        let taken = match (path, meta, key) {
            (Some(path), Some(meta), SortKey::Taken) => taken::lookup(path, &meta.stamp()),
            _ => None,
        };
        // 压缩包里的条目没有“洗牌”可言（整个列表只按名字排）：都算 0，落到按名字排
        let shuffled = match (path, key) {
            (Some(_), SortKey::Random) => {
                let mut hasher = DefaultHasher::new();
                seed.hash(&mut hasher);
                source.hash(&mut hasher);
                hasher.finish()
            }
            _ => 0,
        };
        Row {
            source,
            name,
            ext,
            modified,
            created,
            size,
            taken,
            shuffled,
        }
    }
}

fn compare(a: &Row, b: &Row, key: SortKey) -> Ordering {
    let by_key = match key {
        SortKey::Name => Ordering::Equal,
        SortKey::Modified => a.modified.cmp(&b.modified),
        SortKey::Size => a.size.cmp(&b.size),
        SortKey::Extension => a.ext.cmp(&b.ext),
        SortKey::Created => a.created.cmp(&b.created),
        // 同一时刻（相机连拍时亚秒位也没记、或者都没有日期）的先看修改时间，再看名字
        SortKey::Taken => a
            .taken
            .cmp(&b.taken)
            .then_with(|| a.modified.cmp(&b.modified)),
        SortKey::Random => a.shuffled.cmp(&b.shuffled),
    };
    by_key.then_with(|| natural_cmp(&a.name, &b.name))
}

/// Sorts `items` by `order`. Archive entries have no modification time, size or creation
/// time, so they compare equal at the key step and fall back to name order. `meta` is the
/// metadata gathered at enumeration time (keyed by each entry's path) — sorting consults
/// it alone, never the disk.
pub(super) fn sorted(
    items: Vec<Source>,
    order: Order,
    meta: &std::collections::HashMap<PathBuf, super::Meta>,
) -> Vec<Source> {
    let seed = match order.key {
        SortKey::Random => seed(),
        _ => 0,
    };
    sorted_with(items, order, seed, &|path| meta.get(path).copied())
}

/// Like [`sorted`], with a given seed for the random shuffle and a given metadata lookup
/// (tests want a fixed seed and contents of their own making).
fn sorted_with(
    items: Vec<Source>,
    order: Order,
    seed: u64,
    meta_of: &dyn Fn(&Path) -> Option<super::Meta>,
) -> Vec<Source> {
    let mut rows: Vec<Row> = items
        .into_iter()
        .map(|s| Row::new(s, order.key, seed, meta_of))
        .collect();
    rows.sort_by(|a, b| compare(a, b, order.key));
    if order.reverse {
        rows.reverse();
    }
    if order.key == SortKey::Taken {
        // 没有拍摄日期的没有“早晚”可言：不论正序倒序都排在最后，倒序时也不该冲到最前面
        // （稳定排序，两组各自的先后不变）
        rows.sort_by_key(|row| row.taken.is_none());
    }
    rows.into_iter().map(|r| r.source).collect()
}

#[cfg(test)]
mod tests;
