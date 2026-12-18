//! 图像列表：同一目录、文件夹或压缩包里的图像，默认按名字自然排序（也可以按修改时间、大小，
//! 或倒过来排，见 [`Order`]），支持前后翻页（首尾循环）。

mod order;
mod siblings;
mod taken;

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use self::order::sorted;
pub use self::order::{reshuffle, Order, SortKey};
pub use self::siblings::{hop, Hop, Miss, Way};
pub use self::taken::fill as read_dates;
use crate::archive;
use crate::codec;
use crate::guard;
use crate::i18n::tr;
use crate::source::{same_file, Source};

/// The file facts sorting and taken-date checks need: modification time, creation time
/// (some filesystems do not keep one) and size. Gathered along with directory enumeration
/// (on Windows `DirEntry::metadata` costs no extra system call) so that neither sorting
/// nor date checks ever touch the disk again for them — with a network drive down, one
/// stat is one SMB timeout, and picking a sort order must not freeze the window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Meta {
    pub modified: Option<std::time::SystemTime>,
    pub created: Option<std::time::SystemTime>,
    pub size: u64,
}

impl Meta {
    fn of(meta: &std::fs::Metadata) -> Meta {
        Meta {
            modified: meta.modified().ok(),
            created: meta.created().ok(),
            size: meta.len(),
        }
    }

    /// The stamp the taken-date cache keys on (see [`taken::Stamp`]): the same facts the
    /// cache recorded when the file was read.
    pub fn stamp(&self) -> taken::Stamp {
        taken::Stamp::of_carried(self)
    }
}

/// The outcome of one directory enumeration: the sorted entries plus the metadata gathered
/// along the way (keyed by each entry's path). Entries missing from the table (the current
/// file appended at the end, archive entries, a pasted image) sort as oldest and smallest.
pub struct Listing {
    pub items: Vec<Source>,
    pub meta: HashMap<PathBuf, Meta>,
}

/// 是否是能打开的图像（只看扩展名，用于列目录；打开时仍以文件头为准）。
pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(codec::is_image_ext)
}

/// 用户给的路径是什么。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    Archive,
    /// 其余一律当作图像：是不是真的图像由解码器看文件头决定。
    Image,
}

pub fn kind_of(path: &Path) -> Kind {
    if path.is_dir() {
        Kind::Folder
    } else if archive::is_archive(path) {
        Kind::Archive
    } else {
        Kind::Image
    }
}

#[derive(Default)]
pub struct FileList {
    items: Vec<Source>,
    idx: usize,
    /// 列表实际的排序（压缩包里只有名字可排，所以依据可能与用户选的不同）。
    order: Order,
    /// Metadata gathered at enumeration time (keyed by each entry's path): sorting and
    /// taken-date checks only consult this table, never the disk.
    meta: HashMap<PathBuf, Meta>,
}

impl FileList {
    /// 打开用户给的路径，按 `order` 排：
    /// - 图像文件：列出同目录的图像，并定位到它；
    /// - 文件夹：列出里面的图像；
    /// - 压缩包：列出里面的图像。
    ///
    /// 文件夹或压缩包打不开、里面没有图像时返回原因。
    pub fn open(path: &Path, order: Order) -> Result<Self, String> {
        match kind_of(path) {
            Kind::Image => Ok(Self::from_file(path, order)),
            Kind::Folder => {
                let listing = list_folder(path, order);
                if listing.items.is_empty() {
                    return Err(tr("文件夹里没有可显示的图像").into());
                }
                Ok(Self {
                    items: listing.items,
                    idx: 0,
                    order,
                    meta: listing.meta,
                })
            }
            Kind::Archive => {
                // 压缩包的目录是不可信的数据：解析库出了岔子（panic）也只算这个文件打不开
                let names =
                    guard::run_fallible(tr("读取压缩包"), || archive::list_images(path))?;
                let entries = names
                    .into_iter()
                    .map(|name| Source::Entry {
                        archive: path.to_path_buf(),
                        name,
                    })
                    .collect();
                let order = order.by_name();
                Ok(Self {
                    items: sorted(entries, order, &HashMap::new()),
                    idx: 0,
                    order,
                    meta: HashMap::new(),
                })
            }
        }
    }

    /// 以 `path` 所在目录建表，并定位到 `path`。目录读取失败时只含它自己。
    pub fn from_file(path: &Path, order: Order) -> Self {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let listing = list_folder(dir, order);
        // Inside the open pipeline's background thread, canonicalizing paths can afford
        // the disk: opening a differently-spelled path (case, short name) still finds the file
        Self::from_listing(listing, path, order, false)
    }

    /// Builds the list from already-enumerated directory contents (`scan_folder`/`list_folder`)
    /// and the current file: enumeration finished in the background, only locating happens here.
    /// The metadata enters the list along with `listing`, so sorting and taken-date checks stay
    /// off the disk afterwards. `exact` restricts locating to spelling equality (for merging on
    /// the UI thread: same_file canonicalizes paths, one disk touch per entry — with a network
    /// drive down each is an SMB timeout, Issue #71). Entries and the current item normally come
    /// from the same enumeration (the same spelling), so spellings line up; a differently-spelled
    /// command-line path (letter case and the like) that matches nothing gets appended at the end
    /// instead, keeping the current file in the list — at the cost that in that rare case the twin
    /// entry stays (self-healing on the next open) and carries no metadata to sort by.
    fn from_listing(listing: Listing, file: &Path, order: Order, exact: bool) -> Self {
        let mut items = listing.items;
        let found = if exact {
            items
                .iter()
                .position(|s| matches!(s, Source::File(p) if p == file))
        } else {
            items
                .iter()
                .position(|s| s.container().is_some_and(|c| same_file(c, file)))
        };
        let idx = found.unwrap_or_else(|| {
            items.push(Source::file(file));
            items.len() - 1
        });
        Self {
            items,
            idx,
            order,
            meta: listing.meta,
        }
    }

    /// Builds the list from background-scanned directory contents (`scan_folder`) and the
    /// current file: used when merging a re-enumeration on the UI thread — locating is by
    /// spelling equality only, the disk is unaffordable (see [`FileList::from_listing`]).
    pub fn from_scanned(listing: Listing, file: &Path, order: Order) -> Self {
        Self::from_listing(listing, file, order, true)
    }

    /// 只有 `src` 这一张的列表：粘贴来的图没有文件夹可翻。用户选的排序（`order`）照旧记着，
    /// 之后打开别的文件夹时仍按它排。
    pub fn single(src: Source, order: Order) -> Self {
        Self {
            items: vec![src],
            idx: 0,
            order,
            meta: HashMap::new(),
        }
    }

    pub fn current(&self) -> Option<&Source> {
        self.items.get(self.idx)
    }

    /// 列表现在的排序方式。
    pub fn order(&self) -> Order {
        self.order
    }

    /// 换一种排序，当前项不变（位置跟着它走）。压缩包里的列表只有名字可排，依据一律当作名称。
    pub fn resort(&mut self, order: Order) {
        let current = self.current().cloned();
        let archive = matches!(self.items.first(), Some(Source::Entry { .. }));
        self.order = if archive { order.by_name() } else { order };
        self.items = sorted(std::mem::take(&mut self.items), self.order, &self.meta);
        self.idx = current
            .and_then(|cur| self.items.iter().position(|s| *s == cur))
            .unwrap_or(0);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 把第 `i` 项从列表里去掉（它的文件被删了），返回被去掉的那一项；`i` 越界是 `None`。
    /// 当前位置跟着当前那一项走：去掉的在它前面，位置往前挪一格，当前项不变；
    /// 去掉的在它后面，位置不动；去掉的正是当前项，当前位置落在原来的下一项上，
    /// 原来是最后一项，就落在新的最后一项上。
    pub fn remove_at(&mut self, i: usize) -> Option<Source> {
        if i >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(i);
        if let Source::File(path) = &removed {
            self.meta.remove(path);
        }
        if i < self.idx {
            self.idx -= 1;
        }
        self.idx = self.idx.min(self.items.len().saturating_sub(1));
        Some(removed)
    }

    /// 一个或一批文件被改了名（每项是旧路径与新路径）：列表里的条目换成新路径，
    /// 按新名字重新排——名字变了，它在翻页顺序里的位置多半也跟着变，当前位置随它的文件走。
    /// 不在这批里的条目与压缩包里的条目（没有路径可改）不动。
    /// 对调（a↔b）这样的改名里新路径正是别项的旧路径，所以是整批一起换，而不是一项项换。
    pub fn rename_many(&mut self, moves: &[(PathBuf, PathBuf)]) {
        let target: HashMap<&Path, &PathBuf> = moves
            .iter()
            .map(|(from, to)| (from.as_path(), to))
            .collect();
        for item in &mut self.items {
            if let Source::File(path) = item {
                if let Some(to) = target.get(path.as_path()) {
                    *path = (*to).clone();
                }
            }
        }
        // Taken dates already read and metadata already gathered move along with the file:
        // a renamed file's content is unchanged, so re-sorting needs neither a re-read
        // nor another disk touch
        taken::moved(moves);
        let carried: Vec<(PathBuf, Meta)> = moves
            .iter()
            .filter_map(|(from, to)| self.meta.remove(from).map(|m| (to.clone(), m)))
            .collect();
        self.meta.extend(carried);
        self.resort(self.order);
    }

    /// 列表里的全部条目，按翻页的顺序。
    pub fn sources(&self) -> &[Source] {
        &self.items
    }

    /// 列表里的文件（压缩包里的条目、粘贴来的图没有路径，不在其内）。
    fn files(&self) -> impl Iterator<Item = &Path> {
        self.items.iter().filter_map(|item| match item {
            Source::File(path) => Some(path.as_path()),
            _ => None,
        })
    }

    /// 按拍摄日期排着、而有的文件还没读过日期（或读过之后文件变了）时，这些文件的路径，
    /// 好交给后台去读（见 [`read_dates`]）；读完再 [`resort`](FileList::resort) 一次，顺序才对。
    /// 别的排法、压缩包里的列表，永远是空的。
    pub fn dates_to_read(&self) -> Vec<PathBuf> {
        if self.order.key != SortKey::Taken {
            return Vec::new();
        }
        self.files()
            .filter(|path| {
                // The check relies on enumeration-time metadata alone, never the disk
                // (with a network drive down, one stat is one SMB timeout). Entries without
                // metadata (the current file appended at the end) count as to-be-read: the
                // background fill touches the disk itself and can tell either way.
                match self.meta.get(*path) {
                    Some(meta) => !taken::is_known_at(path, &meta.stamp()),
                    None => true,
                }
            })
            .map(Path::to_path_buf)
            .collect()
    }

    /// 按拍摄日期排着时，排在最后的、没有拍摄日期的文件有几个（没有 EXIF、格式不带、读不出来）。
    /// 别的排法下是 0。
    pub fn undated(&self) -> usize {
        if self.order.key != SortKey::Taken {
            return 0;
        }
        self.files()
            .filter(|path| {
                // The same lookup sorting uses (see `order::Row`): enumeration-time metadata
                // only, never the disk; entries without metadata have no date to speak of
                // and count too (they sort last anyway)
                match self.meta.get(*path) {
                    Some(meta) => taken::lookup(path, &meta.stamp()).is_none(),
                    None => true,
                }
            })
            .count()
    }

    /// The size the preload decision goes by: the metadata gathered at enumeration time,
    /// never the disk — with a network drive down, one stat is one SMB timeout, and flipping
    /// or re-sorting must not freeze the window. Files missing from the table (the current
    /// file appended at the end) answer `None`, the same "cannot tell" a failed stat would
    /// produce, so preloading skips them either way. Archive entries are not in the table
    /// and are measured on the spot as before.
    pub fn preload_len(&self, src: &Source) -> Option<u64> {
        match src {
            Source::File(path) => self.meta.get(path).map(|m| m.size),
            Source::Page { of, .. } => self.preload_len(of),
            _ => src.byte_len(),
        }
    }

    /// 相对当前位置偏移 `delta` 的那一项（首尾循环），不移动当前位置。
    pub fn peek(&self, delta: isize) -> Option<&Source> {
        if self.items.is_empty() {
            return None;
        }
        let n = self.items.len() as isize;
        let i = (self.idx as isize + delta).rem_euclid(n) as usize;
        self.items.get(i)
    }

    pub fn position(&self) -> usize {
        self.idx
    }

    /// 相对当前位置偏移 `delta` 的那一项还在列表里（不绕圈）：往后翻已经在最后一张、
    /// 往前翻已经在第一张就不在。
    pub fn reaches(&self, delta: isize) -> bool {
        self.idx
            .checked_add_signed(delta)
            .is_some_and(|i| i < self.items.len())
    }

    /// 前进/后退 `delta` 张，首尾循环。
    pub fn step(&mut self, delta: isize) -> Option<&Source> {
        if self.items.is_empty() {
            return None;
        }
        let n = self.items.len() as isize;
        self.idx = (self.idx as isize + delta).rem_euclid(n) as usize;
        self.current()
    }

    pub fn first(&mut self) -> Option<&Source> {
        self.idx = 0;
        self.current()
    }

    pub fn last(&mut self) -> Option<&Source> {
        self.idx = self.items.len().saturating_sub(1);
        self.current()
    }
}

/// All supported image files in the directory, sorted by `order`, metadata gathered along
/// the way. An unreadable directory yields an empty listing. Folders merely named like an
/// image (`trip.jpg`, say) do not count: they cannot be opened, nor renamed as files.
fn list_folder(dir: &Path, order: Order) -> Listing {
    scan_folder(dir, order).unwrap_or_else(|_| Listing {
        items: Vec::new(),
        meta: HashMap::new(),
    })
}

/// The error-propagating variant of `list_folder`: an unreadable directory (an unreachable
/// network drive — asked from a background thread, see the asynchronous re-enumeration in
/// [`App`](crate::app::App)) reports as-is, so the caller can tell "the folder is empty"
/// apart from "could not even ask" — the latter must not replace the existing list with an
/// empty one (Issue #71). Metadata is gathered along with enumeration (on Windows
/// `DirEntry::metadata` costs no extra system call): however many times the list is sorted
/// or checked for taken dates afterwards, none of it touches the disk again.
pub fn scan_folder(dir: &Path, order: Order) -> std::io::Result<Listing> {
    let mut meta = HashMap::new();
    let files: Vec<Source> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|e| !e.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|e| is_supported(&e.path()))
        .map(|e| {
            let path = e.path();
            if let Ok(m) = e.metadata() {
                meta.insert(path.clone(), Meta::of(&m));
            }
            Source::File(path)
        })
        .collect();
    let items = sorted(files, order, &meta);
    Ok(Listing { items, meta })
}

/// 不区分大小写的自然排序：连续数字按数值比较（img2 < img10）。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (na, nb) = (take_number(&mut a), take_number(&mut b));
                match cmp_digits(&na, &nb) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(x), Some(y)) => {
                let (lx, ly) = (
                    x.to_lowercase().next().unwrap_or(x),
                    y.to_lowercase().next().unwrap_or(y),
                );
                match lx.cmp(&ly) {
                    Ordering::Equal => {
                        a.next();
                        b.next();
                    }
                    o => return o,
                }
            }
        }
    }
}

fn take_number(it: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut s = String::new();
    while let Some(&c) = it.peek() {
        if !c.is_ascii_digit() {
            break;
        }
        s.push(c);
        it.next();
    }
    s
}

fn cmp_digits(a: &str, b: &str) -> Ordering {
    let (ta, tb) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::archive::testkit::{build, Item, Options};
    use crate::i18n::{with_lang, Lang};
    use crate::source::file_name;

    /// 临时目录，离开作用域即删除。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pikna-folder-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn add(&self, name: &str, data: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, data).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn list_of(names: &[&str]) -> FileList {
        FileList {
            items: names.iter().map(|n| Source::file(*n)).collect(),
            ..FileList::default()
        }
    }

    /// 按默认的顺序（名字）打开。
    fn open(path: &Path) -> Result<FileList, String> {
        FileList::open(path, Order::default())
    }

    fn by(key: SortKey, reverse: bool) -> Order {
        Order { key, reverse }
    }

    fn label_of(s: Option<&Source>) -> Option<String> {
        s.map(Source::label)
    }

    #[test]
    fn natural_order_compares_numbers_by_value() {
        let mut v = vec!["img10.png", "img2.png", "Img1.png", "img02.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["Img1.png", "img2.png", "img02.png", "img10.png"]);
    }

    #[test]
    fn natural_order_prefix_is_smaller() {
        assert_eq!(natural_cmp("a", "a1"), Ordering::Less);
        assert_eq!(natural_cmp("a1", "a"), Ordering::Greater);
        assert_eq!(natural_cmp("", ""), Ordering::Equal);
    }

    #[test]
    fn extension_check_ignores_case() {
        assert!(is_supported(Path::new("a/B.JPG")));
        assert!(is_supported(Path::new("x.png")));
        assert!(!is_supported(Path::new("x.txt")));
        assert!(!is_supported(Path::new("noext")));
    }

    #[test]
    fn step_wraps_around() {
        let mut l = list_of(&["a", "b", "c"]);
        assert_eq!(label_of(l.step(-1)).as_deref(), Some("c"));
        assert_eq!(label_of(l.step(1)).as_deref(), Some("a"));
        assert_eq!(label_of(l.step(4)).as_deref(), Some("b"));
    }

    #[test]
    fn reaches_says_whether_a_step_stays_inside_the_list_without_wrapping() {
        let mut l = list_of(&["a", "b", "c"]);
        // 在第一张：往前翻到不了，往后可以
        assert!(!l.reaches(-1));
        assert!(l.reaches(1) && l.reaches(2));
        assert!(!l.reaches(3), "再多一张就出界了");
        assert!(l.reaches(0));
        l.step(1);
        assert!(l.reaches(-1) && l.reaches(1));
        assert!(!l.reaches(-2));
        l.last();
        assert!(!l.reaches(1), "已经在最后一张");
        assert!(l.reaches(-2) && !l.reaches(-3));
        // 步子很大也不溢出
        assert!(!l.reaches(isize::MAX) && !l.reaches(isize::MIN));
        // 空表什么都够不到
        let empty = list_of(&[]);
        assert!(!empty.reaches(0) && !empty.reaches(1) && !empty.reaches(-1));
        // 一张：怎么翻都在原地
        let one = list_of(&["a"]);
        assert!(one.reaches(0) && !one.reaches(1) && !one.reaches(-1));
    }

    #[test]
    fn removing_the_current_item_lands_on_the_next_one() {
        let mut l = list_of(&["a", "b", "c", "d"]);
        l.step(1);
        let gone = l.remove_at(l.position());
        assert_eq!(label_of(gone.as_ref()).as_deref(), Some("b"));
        assert_eq!(label_of(l.current()).as_deref(), Some("c"));
        assert_eq!(l.position(), 1);
        assert_eq!(l.len(), 3);
    }

    #[test]
    fn removing_the_last_item_lands_on_the_new_last_one() {
        let mut l = list_of(&["a", "b", "c"]);
        l.last();
        let gone = l.remove_at(l.position());
        assert_eq!(label_of(gone.as_ref()).as_deref(), Some("c"));
        assert_eq!(label_of(l.current()).as_deref(), Some("b"));
        assert_eq!(l.position(), 1);
    }

    #[test]
    fn removing_everything_leaves_an_empty_list() {
        let mut l = list_of(&["a", "b"]);
        assert!(l.remove_at(l.position()).is_some());
        assert!(l.remove_at(l.position()).is_some());
        assert!(l.current().is_none());
        assert_eq!(l.len(), 0);
        // 空了再删：什么也没有，也不会 panic
        assert!(l.remove_at(l.position()).is_none());
        assert!(FileList::default().remove_at(0).is_none());
        assert!(l.step(1).is_none());
    }

    #[test]
    fn removing_one_before_the_current_item_keeps_the_current_item() {
        let mut l = list_of(&["a", "b", "c", "d"]);
        l.step(2);
        assert_eq!(label_of(l.current()).as_deref(), Some("c"));
        let gone = l.remove_at(0);
        assert_eq!(label_of(gone.as_ref()).as_deref(), Some("a"));
        // 当前还是 c，只是排到了第 2 位
        assert_eq!(label_of(l.current()).as_deref(), Some("c"));
        assert_eq!(l.position(), 1);
        assert_eq!(l.len(), 3);
    }

    #[test]
    fn removing_one_after_the_current_item_leaves_the_position_alone() {
        let mut l = list_of(&["a", "b", "c", "d"]);
        l.step(1);
        assert_eq!(label_of(l.remove_at(3).as_ref()).as_deref(), Some("d"));
        assert_eq!(label_of(l.current()).as_deref(), Some("b"));
        assert_eq!(l.position(), 1);
        assert_eq!(label_of(l.remove_at(2).as_ref()).as_deref(), Some("c"));
        assert_eq!(label_of(l.current()).as_deref(), Some("b"));
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn removing_a_position_that_is_not_there_does_nothing() {
        let mut l = list_of(&["a", "b"]);
        l.step(1);
        assert!(l.remove_at(2).is_none() && l.remove_at(usize::MAX).is_none());
        assert_eq!(l.len(), 2);
        assert_eq!(l.position(), 1);
        assert!(FileList::default().remove_at(0).is_none());
    }

    #[test]
    fn removing_the_ones_before_the_current_one_by_one_never_loses_it() {
        // 画廊里从前往后一张张删：眼前这张（最后一张 e）始终是当前项
        let mut l = list_of(&["a", "b", "c", "d", "e"]);
        l.last();
        for expected_len in (1..5).rev() {
            assert!(l.remove_at(0).is_some());
            assert_eq!(l.len(), expected_len);
            assert_eq!(label_of(l.current()).as_deref(), Some("e"));
            assert_eq!(l.position(), expected_len - 1);
        }
    }

    #[test]
    fn a_renamed_current_item_takes_its_new_place_in_the_order() {
        let dir = TempDir::new("rename");
        dir.add("a.png", b"x");
        let b = dir.add("b.png", b"x");
        dir.add("c.png", b"x");
        let mut l = open(&b).unwrap();
        assert_eq!(l.position(), 1);

        // 改成排在最后的名字：当前项还是它，位置跟着名字走
        l.rename_many(&[(dir.0.join("b.png"), dir.0.join("z.png"))]);
        assert_eq!(label_of(l.current()).as_deref(), Some("z.png"));
        assert_eq!((l.position(), l.len()), (2, 3));
        assert_eq!(label_of(l.peek(-1)).as_deref(), Some("c.png"));
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("a.png"));

        // 改成排在最前的名字
        l.rename_many(&[(dir.0.join("z.png"), dir.0.join("0.png"))]);
        assert_eq!(label_of(l.current()).as_deref(), Some("0.png"));
        assert_eq!(l.position(), 0);
    }

    #[test]
    fn renaming_leaves_archive_entries_and_an_empty_list_alone() {
        let dir = TempDir::new("rename-zip");
        let zip = dir.add(
            "book.cbz",
            &build(
                &[Item::stored("p1.png", b"x"), Item::stored("p2.png", b"x")],
                &Options::default(),
            ),
        );
        let mut book = open(&zip).unwrap();
        let before = book.current().cloned();
        book.rename_many(&[(zip.clone(), dir.0.join("other.png"))]);
        assert_eq!(book.current().cloned(), before);
        assert!(matches!(book.current(), Some(Source::Entry { .. })));
        assert_eq!(book.len(), 2);

        let mut empty = FileList::default();
        empty.rename_many(&[(dir.0.join("x.png"), dir.0.join("y.png"))]);
        assert_eq!(empty.len(), 0);
    }

    #[test]
    fn a_batch_rename_replaces_names_all_at_once_and_the_position_follows_the_file() {
        let dir = TempDir::new("rename-many");
        dir.add("a.png", b"x");
        let b = dir.add("b.png", b"x");
        dir.add("c.png", b"x");
        dir.add("d.png", b"x");
        let mut l = open(&b).unwrap();
        assert_eq!(l.position(), 1);

        // a、b 对调，c 改成 z，d 不在这批里
        l.rename_many(&[
            (dir.0.join("a.png"), dir.0.join("b.png")),
            (dir.0.join("b.png"), dir.0.join("a.png")),
            (dir.0.join("c.png"), dir.0.join("z.png")),
        ]);
        let names: Vec<String> = l.sources().iter().map(Source::label).collect();
        assert_eq!(names, ["a.png", "b.png", "d.png", "z.png"]);
        // 当前项还是原来的那个文件（现在叫 a.png），位置随名字走
        assert_eq!(label_of(l.current()).as_deref(), Some("a.png"));
        assert_eq!(l.position(), 0);

        // 空的一批什么也不改；压缩包里的条目不受影响
        l.rename_many(&[]);
        assert_eq!(l.len(), 4);
        assert_eq!(label_of(l.current()).as_deref(), Some("a.png"));
        let zip = dir.add(
            "book.cbz",
            &build(&[Item::stored("p1.png", b"x")], &Options::default()),
        );
        let mut book = open(&zip).unwrap();
        let before = book.current().cloned();
        book.rename_many(&[(dir.0.join("p1.png"), dir.0.join("q.png"))]);
        assert_eq!(book.current().cloned(), before);
    }

    #[test]
    fn a_single_item_list_has_nothing_to_flip_to_and_keeps_the_order() {
        let pasted = Source::Pasted(crate::source::Pasted::new(vec![1], "png"));
        let order = by(SortKey::Size, true);
        let mut l = FileList::single(pasted.clone(), order);
        assert_eq!(l.len(), 1);
        assert_eq!(l.current(), Some(&pasted));
        assert_eq!(l.order(), order);
        assert_eq!(l.step(1), Some(&pasted), "翻页绕回自己");
        assert_eq!(l.peek(-1), Some(&pasted));
        // 重新排序、改名都不会动它（它没有文件）
        l.resort(by(SortKey::Name, false));
        l.rename_many(&[(PathBuf::from("x.png"), PathBuf::from("y.png"))]);
        assert_eq!(l.current(), Some(&pasted));
        assert_eq!(l.order(), by(SortKey::Name, false));
    }

    #[test]
    fn peek_looks_around_without_moving() {
        let l = list_of(&["a", "b", "c"]);
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("b"));
        assert_eq!(label_of(l.peek(-1)).as_deref(), Some("c"));
        assert_eq!(label_of(l.peek(0)).as_deref(), Some("a"));
        assert_eq!(l.position(), 0);
        assert!(FileList::default().peek(1).is_none());
    }

    #[test]
    fn kinds_are_told_apart() {
        let dir = TempDir::new("kind");
        let zip = dir.add("a.CBZ", b"x");
        let img = dir.add("a.png", b"x");
        let unknown = dir.add("a.bin", b"x");
        assert_eq!(kind_of(&dir.0), Kind::Folder);
        assert_eq!(kind_of(&zip), Kind::Archive);
        assert_eq!(kind_of(&img), Kind::Image);
        assert_eq!(kind_of(&unknown), Kind::Image);
        assert_eq!(kind_of(&dir.0.join("missing.zip")), Kind::Archive);
    }

    #[test]
    fn opening_an_image_lists_its_folder_and_selects_it() {
        let dir = TempDir::new("image");
        dir.add("img10.png", b"x");
        dir.add("notes.txt", b"x");
        let two = dir.add("img2.png", b"x");
        dir.add("Img1.JPG", b"x");
        let l = open(&two).unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(l.position(), 1);
        assert_eq!(label_of(l.current()).as_deref(), Some("img2.png"));
        assert_eq!(label_of(l.peek(-1)).as_deref(), Some("Img1.JPG"));
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("img10.png"));
    }

    /// 异步重枚举的合并（后台 `scan_folder` + 界面线程 `from_scanned`）：
    /// 与从前同步 refresh 一个效果——新文件进列表，当前项跟着自己的文件走（Issue #71）。
    #[test]
    fn a_scan_merged_back_picks_up_new_files_and_keeps_the_current_one() {
        let dir = TempDir::new("refresh");
        dir.add("a.png", b"x");
        let b = dir.add("b.png", b"x");
        dir.add("d.png", b"x");
        let l = open(&b).unwrap();
        assert_eq!((l.len(), l.position()), (3, 1));
        // 另存为在当前目录里多出两个文件，一个排在前面、一个排在后面
        dir.add("a0.png", b"x");
        dir.add("c.png", b"x");
        let items = scan_folder(&dir.0, l.order()).unwrap();
        let cur = l.current().cloned().unwrap();
        let file = match &cur {
            Source::File(p) => p.clone(),
            _ => unreachable!(),
        };
        let merged = FileList::from_scanned(items, &file, l.order());
        assert_eq!(merged.len(), 5);
        assert_eq!(label_of(merged.current()).as_deref(), Some("b.png"));
        assert_eq!(label_of(merged.peek(-1)).as_deref(), Some("a0.png"));
        assert_eq!(label_of(merged.peek(1)).as_deref(), Some("c.png"));
    }

    #[test]
    fn scan_folder_tells_an_unreadable_dir_from_an_empty_one() {
        let dir = TempDir::new("scan");
        // 读不了的（根本不存在）目录是 Err——调用方好留着旧列表，
        // 不把“够不着”当成“空了”（Issue #71）
        assert!(scan_folder(&dir.0.join("no-such-dir"), Order::default()).is_err());
        // 真的空目录是 Ok 的空表：文件都删了就该收成空
        assert_eq!(
            scan_folder(&dir.0, Order::default()).unwrap().items.len(),
            0
        );
        dir.add("a.png", b"x");
        dir.add("notes.txt", b"x");
        assert_eq!(
            scan_folder(&dir.0, Order::default()).unwrap().items.len(),
            1
        );
    }

    /// Evidence that sorting never touches the disk: with every file unreadable after
    /// enumeration (what a network drop looks like), re-sorting still works off the
    /// metadata gathered at enumeration time — the old implementation statted every file,
    /// which was the root of sort-freezes-the-window on network drives (the follow-up of #71).
    #[test]
    fn resorting_after_the_folder_becomes_unreachable_still_uses_the_gathered_meta() {
        let dir = TempDir::new("meta-carried");
        dir.add("small.png", b"x");
        dir.add("big.png", b"xxxxxxxxxx");
        let small = dir.0.join("small.png");
        let mut l = open(&small).unwrap();
        // Switching to size order: the metadata is already in the list from enumeration
        l.resort(by(SortKey::Size, false));
        assert_eq!(label_of(l.current()).as_deref(), Some("small.png"));
        // Every file unreadable now: re-sorting any number of times cannot change — the
        // lookup consults the gathered metadata, not the disk
        std::fs::remove_file(dir.0.join("big.png")).unwrap();
        std::fs::remove_file(dir.0.join("small.png")).unwrap();
        l.resort(by(SortKey::Size, true));
        assert_eq!(label_of(l.current()).as_deref(), Some("small.png"));
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("big.png"));
        l.resort(by(SortKey::Size, false));
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("big.png"));
    }

    #[test]
    fn from_scanned_pushes_a_current_file_that_is_missing_from_the_scan() {
        let dir = TempDir::new("scan-push");
        dir.add("a.png", b"x");
        let items = scan_folder(&dir.0, Order::default()).unwrap();
        // The current file missing from the scan (renamed away, or spelled differently on
        // the command line): do not lose it — append an entry at the end
        let stranger = dir.0.join("stranger.png");
        let merged = FileList::from_scanned(items, &stranger, Order::default());
        assert_eq!(merged.len(), 2);
        assert_eq!(label_of(merged.current()).as_deref(), Some("stranger.png"));
        assert_eq!(merged.position(), 1);
    }

    /// Evidence that the preload size check never touches the disk: with every file
    /// unreadable after enumeration (what a network drop looks like), the answer is
    /// still the size gathered at enumeration time. A file missing from the table
    /// answers `None` — the same a failed stat would say — so preloading skips it
    /// either way, and no stat ever happens (the old per-file stat was the freeze
    /// in the sort cascade on network drives, the follow-up of #71).
    #[test]
    fn preload_len_comes_from_the_gathered_meta_without_touching_the_disk() {
        let dir = TempDir::new("preload-len");
        let small = dir.add("small.png", b"x");
        dir.add("big.png", b"xxxxxxxxxx");
        let l = open(&small).unwrap();
        let big_src = l
            .sources()
            .iter()
            .find(|s| s.label() == "big.png")
            .unwrap()
            .clone();
        assert_eq!(l.preload_len(&big_src), Some(10));
        // Every file unreadable now: the answer cannot change — the table, not the disk
        std::fs::remove_file(dir.0.join("big.png")).unwrap();
        std::fs::remove_file(dir.0.join("small.png")).unwrap();
        assert_eq!(l.preload_len(&big_src), Some(10));
        // A file missing from the table (the stranger appended at the end): None —
        // the same "cannot tell" a failed stat produces, preloading skips it either way
        let stranger = Source::file(dir.0.join("stranger.png"));
        assert_eq!(l.preload_len(&stranger), None);
    }

    #[test]
    fn an_image_the_extension_filter_rejects_is_still_listed() {
        let dir = TempDir::new("odd");
        dir.add("a.png", b"x");
        let odd = dir.add("photo.xyz", b"x");
        let l = open(&odd).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(label_of(l.current()).as_deref(), Some("photo.xyz"));
    }

    #[test]
    fn a_folder_named_like_a_picture_is_not_a_picture() {
        let dir = TempDir::new("odd-folder");
        dir.add("a.png", b"x");
        fs::create_dir(dir.0.join("trip.jpg")).unwrap();
        let l = open(&dir.0).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(label_of(l.current()).as_deref(), Some("a.png"));
    }

    #[test]
    fn opening_a_folder_lists_images_or_explains_why_not() {
        let dir = TempDir::new("folder");
        dir.add("b.png", b"x");
        dir.add("a.jpeg", b"x");
        dir.add("c.txt", b"x");
        let l = open(&dir.0).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(label_of(l.current()).as_deref(), Some("a.jpeg"));

        let empty = TempDir::new("folder-empty");
        empty.add("only.txt", b"x");
        assert_eq!(
            open(&empty.0).err().as_deref(),
            Some("文件夹里没有可显示的图像")
        );
        with_lang(Lang::En, || {
            assert_eq!(
                open(&empty.0).err().as_deref(),
                Some("There are no images to show in the folder")
            );
        });
    }

    #[test]
    fn opening_an_archive_lists_its_images_in_natural_order() {
        let dir = TempDir::new("archive");
        let zip = dir.add(
            "book.cbz",
            &build(
                &[
                    Item::stored("p10.png", b"x"),
                    Item::stored("p2.png", b"x"),
                    Item::stored("readme.txt", b"x"),
                    Item::stored("sub/p1.jpg", b"x"),
                ],
                &Options::default(),
            ),
        );
        let l = open(&zip).unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(
            label_of(l.current()).as_deref(),
            Some("book.cbz › p2.png"),
            "p2 < p10 < sub/p1"
        );
        assert_eq!(
            l.current(),
            Some(&Source::Entry {
                archive: zip.clone(),
                name: "p2.png".into()
            })
        );
        assert_eq!(
            label_of(l.peek(2)).as_deref(),
            Some("book.cbz › sub/p1.jpg")
        );
    }

    #[test]
    fn unreadable_archives_report_the_reason() {
        let dir = TempDir::new("bad-archive");
        let fake = dir.add("fake.zip", b"this is not a zip file at all");
        assert!(open(&fake)
            .err()
            .unwrap()
            .starts_with("不是有效的 ZIP 文件"));
        let missing = dir.0.join("missing.zip");
        assert!(open(&missing).err().unwrap().contains("无法打开压缩包"));
        let textual = dir.add(
            "text.zip",
            &build(&[Item::stored("a.txt", b"x")], &Options::default()),
        );
        assert_eq!(
            open(&textual).err().as_deref(),
            Some("压缩包里没有可显示的图像")
        );
    }

    /// 三个文件：名字 a b c，大小 4 1 2 字节。
    fn sized_folder(tag: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new(tag);
        dir.add("a.png", b"xxxx");
        let b = dir.add("b.png", b"x");
        dir.add("c.png", b"xx");
        (dir, b)
    }

    #[test]
    fn an_image_opens_into_the_chosen_order_and_stays_selected() {
        let (_dir, b) = sized_folder("order-open");
        // 小的在前：b(1) c(2) a(4)
        let l = FileList::open(&b, by(SortKey::Size, false)).unwrap();
        assert_eq!(l.order(), by(SortKey::Size, false));
        assert_eq!(
            (label_of(l.current()).as_deref(), l.position()),
            (Some("b.png"), 0)
        );
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("c.png"));
        assert_eq!(label_of(l.peek(2)).as_deref(), Some("a.png"));
        // 大的在前：a c b
        let l = FileList::open(&b, by(SortKey::Size, true)).unwrap();
        assert_eq!(
            (label_of(l.current()).as_deref(), l.position()),
            (Some("b.png"), 2)
        );
        assert_eq!(label_of(l.peek(-1)).as_deref(), Some("c.png"));
    }

    #[test]
    fn resorting_keeps_the_current_picture_and_moves_its_position() {
        let (_dir, b) = sized_folder("order-resort");
        let mut l = open(&b).unwrap();
        assert_eq!(l.position(), 1, "名字顺序 a b c");
        l.resort(by(SortKey::Size, false));
        assert_eq!(
            (label_of(l.current()).as_deref(), l.position()),
            (Some("b.png"), 0)
        );
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("c.png"));
        l.resort(by(SortKey::Name, true));
        assert_eq!(
            (label_of(l.current()).as_deref(), l.position()),
            (Some("b.png"), 1)
        );
        assert_eq!(label_of(l.peek(-1)).as_deref(), Some("c.png"));
        assert_eq!(l.order(), by(SortKey::Name, true));
        assert_eq!(l.len(), 3);
    }

    #[test]
    fn resorting_an_empty_list_is_harmless() {
        let mut l = FileList::default();
        l.resort(by(SortKey::Modified, true));
        assert!(l.current().is_none());
        assert_eq!(l.order(), by(SortKey::Modified, true));
    }

    #[test]
    fn a_scan_merged_back_keeps_the_chosen_order() {
        let dir = TempDir::new("order-refresh");
        dir.add("a.png", b"xxx");
        let b = dir.add("b.png", b"x");
        let l = FileList::open(&b, by(SortKey::Size, false)).unwrap();
        assert_eq!(label_of(l.peek(1)).as_deref(), Some("a.png"));
        // 另存为多出一个居中大小的文件
        dir.add("c.png", b"xx");
        let items = scan_folder(&dir.0, l.order()).unwrap();
        let merged = FileList::from_scanned(items, &b, l.order());
        assert_eq!(merged.order(), by(SortKey::Size, false));
        assert_eq!(label_of(merged.current()).as_deref(), Some("b.png"));
        assert_eq!(label_of(merged.peek(1)).as_deref(), Some("c.png"));
        assert_eq!(label_of(merged.peek(2)).as_deref(), Some("a.png"));
    }

    #[test]
    fn archives_only_sort_by_name_and_their_order_says_so() {
        let dir = TempDir::new("order-archive");
        let zip = dir.add(
            "book.cbz",
            &build(
                &[
                    Item::stored("p1.png", b"x"),
                    Item::stored("p2.png", b"xx"),
                    Item::stored("p10.png", b"x"),
                ],
                &Options::default(),
            ),
        );
        // 选了按大小倒序：压缩包里照样按名字，方向保留
        let l = FileList::open(&zip, by(SortKey::Size, true)).unwrap();
        assert_eq!(l.order(), by(SortKey::Name, true));
        assert_eq!(label_of(l.current()).as_deref(), Some("book.cbz › p10.png"));
        // 看到一半换排序：当前页不变
        let mut l = open(&zip).unwrap();
        assert_eq!(l.order(), Order::default());
        l.step(1);
        l.resort(by(SortKey::Modified, true));
        assert_eq!(l.order(), by(SortKey::Name, true));
        assert_eq!(label_of(l.current()).as_deref(), Some("book.cbz › p2.png"));
        assert_eq!(l.position(), 1, "p10 p2 p1");
        // 拍摄日期同理：压缩包里没有可读的文件，也就没有日期要读
        let l = FileList::open(&zip, by(SortKey::Taken, false)).unwrap();
        assert_eq!(l.order(), by(SortKey::Name, false));
        assert!(l.dates_to_read().is_empty());
        assert_eq!(l.undated(), 0);
    }

    /// 排序按拍摄日期的列表里，要去读日期的文件的名字（排过序）。
    fn wanted(l: &FileList) -> Vec<String> {
        let mut names: Vec<String> = l.dates_to_read().iter().map(|p| file_name(p)).collect();
        names.sort();
        names
    }

    #[test]
    fn dates_are_only_wanted_while_sorting_by_taken_and_only_for_files_not_read_yet() {
        let dir = TempDir::new("dates-wanted");
        let a = dir.add("a.jpg", b"x");
        let b = dir.add("b.jpg", b"xx");
        let c = dir.add("c.jpg", b"xxx");
        // 别的排法用不着日期
        let by_name = FileList::open(&b, Order::default()).unwrap();
        assert!(by_name.dates_to_read().is_empty());
        assert_eq!(by_name.undated(), 0);
        // 按拍摄日期排：一个都没读过，三个都要读；还没读到的都算没有日期
        let mut l = FileList::open(&b, by(SortKey::Taken, false)).unwrap();
        assert_eq!(wanted(&l), ["a.jpg", "b.jpg", "c.jpg"]);
        assert_eq!(l.undated(), 3);
        // 读过 a（有日期）、b（读过了，没有日期）：只剩 c；没有日期的是 b 与 c
        taken::seed(&a, Some("2020:01:01 10:00:00"));
        taken::seed(&b, None);
        assert_eq!(wanted(&l), ["c.jpg"]);
        assert_eq!(l.undated(), 2);
        // 全读过了：没有要读的；重排之后有日期的在前
        taken::seed(&c, Some("2019:01:01 10:00:00"));
        assert!(l.dates_to_read().is_empty());
        l.resort(by(SortKey::Taken, false));
        let order: Vec<String> = l.sources().iter().map(Source::label).collect();
        assert_eq!(order, ["c.jpg", "a.jpg", "b.jpg"], "2019、2020、没有日期的");
        assert_eq!(l.undated(), 1);
    }

    #[test]
    fn a_file_that_changed_after_its_date_was_read_is_wanted_again() {
        let dir = TempDir::new("dates-changed");
        let a = dir.add("a.jpg", b"x");
        let b = dir.add("b.jpg", b"x");
        let l = FileList::open(&a, by(SortKey::Taken, false)).unwrap();
        taken::seed(&a, Some("2020:01:01 10:00:00"));
        taken::seed(&b, Some("2020:01:02 10:00:00"));
        assert!(l.dates_to_read().is_empty());
        // a is rewritten (its size changes): invalidation checking goes by the metadata
        // gathered at enumeration time (sorting cannot afford the disk), so until the list
        // is re-enumerated the old stamp is what the check sees — the program does not watch
        // the filesystem anyway, external changes only become visible through a reload (which
        // re-enumerates), and invalidation follows the enumeration's freshness consistently
        dir.add("a.jpg", b"xxxxx");
        assert!(
            l.dates_to_read().is_empty(),
            "not re-enumerated yet: the check still sees the old stamp"
        );
        // After re-enumeration (the refresh merge): the new stamp no longer matches the
        // cached date, a re-read is due
        let l = FileList::from_scanned(scan_folder(&dir.0, l.order()).unwrap(), &a, l.order());
        assert_eq!(wanted(&l), ["a.jpg"]);
        assert_eq!(l.undated(), 1, "在重读之前先当作没有日期");
    }

    #[test]
    fn renaming_files_carries_their_dates_so_the_order_does_not_flicker() {
        let dir = TempDir::new("dates-renamed");
        let a = dir.add("a.jpg", b"x");
        let b = dir.add("b.jpg", b"xx");
        taken::seed(&a, Some("2020:01:01 10:00:00"));
        taken::seed(&b, Some("2019:01:01 10:00:00"));
        let mut l = FileList::open(&a, by(SortKey::Taken, false)).unwrap();
        let first = |l: &FileList| l.sources().iter().map(Source::label).collect::<Vec<_>>();
        assert_eq!(first(&l), ["b.jpg", "a.jpg"]);
        // 磁盘上改了名，再告诉列表（和程序里的做法一样）；对调着改：a↔b 的新路径正是对方的旧路径
        let tmp = dir.0.join("tmp.jpg");
        fs::rename(&a, &tmp).unwrap();
        fs::rename(&b, &a).unwrap();
        fs::rename(&tmp, &b).unwrap();
        l.rename_many(&[(a.clone(), b.clone()), (b.clone(), a.clone())]);
        // 日期跟着文件走：原来的 a（2020）现在叫 b，原来的 b（2019）现在叫 a
        assert_eq!(first(&l), ["a.jpg", "b.jpg"]);
        assert!(l.dates_to_read().is_empty(), "不必重读");
        assert_eq!(l.undated(), 0);
    }
}
