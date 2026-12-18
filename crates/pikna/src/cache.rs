//! 已解码图像的缓存：按最近使用淘汰，总内存有上限。
//!
//! - 失败也记下来：预读时发现坏文件，翻到它时不必再花几秒钟重新解码一遍；
//! - 条目带文件的修改时间与长度，文件被改过就视为过期；压缩包里的图像看压缩包本身。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use crate::picture::Picture;
use crate::source::Source;

/// 文件的“指纹”：修改时间与长度。取不到（文件不在了，或者图根本不来自文件）时为 `None`。
pub type Stamp = Option<(SystemTime, u64)>;

pub fn stamp_of(src: &Source) -> Stamp {
    let meta = std::fs::metadata(src.container()?).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

#[derive(Clone)]
pub enum Slot {
    Ready(Arc<Picture>),
    Failed(String),
}

impl Slot {
    fn bytes(&self) -> usize {
        match self {
            Slot::Ready(p) => p.bytes,
            Slot::Failed(e) => e.len() + 64,
        }
    }
}

struct Entry {
    stamp: Stamp,
    slot: Slot,
    used: u64,
}

pub struct Cache {
    map: HashMap<Source, Entry>,
    /// 单调递增的使用序号，越小越久没用。
    tick: u64,
    budget: usize,
    total: usize,
}

impl Cache {
    pub fn new(budget_bytes: usize) -> Self {
        Self {
            map: HashMap::new(),
            tick: 0,
            budget: budget_bytes,
            total: 0,
        }
    }

    /// 取缓存；文件已被改动的条目会被丢弃。命中算一次“使用”。
    pub fn get(&mut self, src: &Source) -> Option<Slot> {
        let valid = self.map.get(src).map(|e| e.stamp == stamp_of(src))?;
        if !valid {
            self.remove(src);
            return None;
        }
        self.tick += 1;
        let e = self.map.get_mut(src)?;
        e.used = self.tick;
        Some(e.slot.clone())
    }

    /// Whether anything sits under this key, without validating the stamp — validation
    /// stats the file, and on the UI thread one stat on a network drive down is one SMB
    /// timeout. Preloading only estimates "has this one been decoded already": a wrong
    /// answer costs at most one decode or one skipped preload, and flipping to the image
    /// validates for real (see [`Cache::get`]).
    pub fn peek(&self, src: &Source) -> bool {
        self.map.contains_key(src)
    }

    /// 放入缓存，随后淘汰最久没用的条目直到不超预算；`pinned` 是正在用的文件，不会被淘汰。
    pub fn put(&mut self, src: Source, stamp: Stamp, slot: Slot, pinned: &[&Source]) {
        self.remove(&src);
        self.tick += 1;
        self.total += slot.bytes();
        self.map.insert(
            src,
            Entry {
                stamp,
                slot,
                used: self.tick,
            },
        );
        self.evict(pinned);
    }

    /// 改内存上限；已经超出新上限的，淘汰最久没用的（`pinned` 照旧不动）。
    pub fn set_budget(&mut self, budget_bytes: usize, pinned: &[&Source]) {
        self.budget = budget_bytes;
        self.evict(pinned);
    }

    /// 淘汰最久没用的条目，直到不超预算（或只剩 `pinned`）。
    fn evict(&mut self, pinned: &[&Source]) {
        while self.total > self.budget {
            let victim = self
                .map
                .iter()
                .filter(|(s, _)| !pinned.contains(s))
                .min_by_key(|(_, e)| e.used)
                .map(|(s, _)| s.clone());
            match victim {
                Some(s) => self.remove(&s),
                None => break,
            }
        }
    }

    /// 丢掉一项（文件被删了，留着只占内存）；本来就没有就什么也不做。
    pub fn remove(&mut self, src: &Source) {
        if let Some(e) = self.map.remove(src) {
            self.total -= e.slot.bytes();
        }
    }

    /// 文件改了名（一个或一批，每项是旧名字与新名字）：旧名字下的条目改挂到新名字下。
    /// 改名不动文件的内容，修改时间与长度照旧，条目照样有效，翻回来时不必把整张图重新解码一遍；
    /// 图里记着的 JPEG 来源也跟着认新名字。
    /// 新名字下原有的条目（只可能是同名旧文件留下的）被顶掉；旧名字下本来没有条目就什么也不留。
    ///
    /// 对调（a↔b）、首尾相接（a→b、b→c）的改名里，一个文件的新名字正是另一个文件的旧名字，
    /// 一项项地改会让后一项顶掉前一项刚放好的条目，所以先把要搬的条目全取下来，再按新名字放回去。
    pub fn rekey_many(&mut self, moves: &[(Source, Source)]) {
        let taken: Vec<(Entry, &Source, &Source)> = moves
            .iter()
            .filter_map(|(from, to)| Some((self.map.remove(from)?, from, to)))
            .collect();
        for (_, to) in moves {
            self.remove(to);
        }
        for (entry, from, to) in taken {
            if let Slot::Ready(pic) = &entry.slot {
                if let Some(origin) = &pic.origin {
                    origin.moved(from, to);
                }
            }
            self.map.insert(to.clone(), entry);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.len()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::picture::blank;

    /// 临时目录里的真实文件（缓存要比对修改时间与长度）。每个文件独占一个文件夹，用完连文件夹一起删。
    struct TempFile {
        dir: PathBuf,
        path: PathBuf,
    }

    impl TempFile {
        fn new(name: &str, content: &[u8]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "pikna-cache-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            fs::write(&path, content).unwrap();
            Self { dir, path }
        }

        fn src(&self) -> Source {
            Source::file(&self.path)
        }

        fn entry(&self, name: &str) -> Source {
            Source::Entry {
                archive: self.path.clone(),
                name: name.into(),
            }
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn ready(w: usize, h: usize) -> Slot {
        Slot::Ready(Arc::new(blank(w, h)))
    }

    fn is_ready(s: Option<Slot>) -> bool {
        matches!(s, Some(Slot::Ready(_)))
    }

    /// 放入一张 `w`×`h` 的图，指纹取当前文件状态。
    fn put_ready(c: &mut Cache, src: Source, w: usize, h: usize, pinned: &[&Source]) {
        let stamp = stamp_of(&src);
        c.put(src, stamp, ready(w, h), pinned);
    }

    #[test]
    fn hit_miss_and_failure_entries() {
        let (a, b) = (
            TempFile::new("a.png", b"aaaa"),
            TempFile::new("b.png", b"bbbb"),
        );
        let mut c = Cache::new(1 << 20);
        assert!(c.get(&a.src()).is_none());
        put_ready(&mut c, a.src(), 10, 10, &[]);
        c.put(
            b.src(),
            stamp_of(&b.src()),
            Slot::Failed("坏了".into()),
            &[],
        );
        assert!(is_ready(c.get(&a.src())));
        match c.get(&b.src()) {
            Some(Slot::Failed(e)) => assert_eq!(e, "坏了"),
            _ => panic!("应命中失败条目"),
        }
    }

    /// Evidence that the presence probe never touches the disk: with the file unreadable
    /// (what a network drop looks like), `peek` still answers — the validating `get`
    /// would stat, and with a network drive down one stat is one SMB timeout eaten by
    /// the UI thread (the freeze in the sort cascade, follow-up of #71).
    #[test]
    fn peek_answers_presence_without_touching_the_disk() {
        let f = TempFile::new("p.png", b"aaaa");
        let mut c = Cache::new(1 << 20);
        assert!(!c.peek(&f.src()));
        put_ready(&mut c, f.src(), 10, 10, &[]);
        assert!(c.peek(&f.src()));
        // The file gone (unreachable): presence does not change — validation is get's affair
        fs::remove_file(&f.path).unwrap();
        assert!(c.peek(&f.src()));
    }

    #[test]
    fn changed_file_invalidates_the_entry() {
        let f = TempFile::new("c.png", b"one");
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, f.src(), 4, 4, &[]);
        assert!(is_ready(c.get(&f.src())));
        fs::write(&f.path, b"longer content").unwrap();
        assert!(c.get(&f.src()).is_none(), "长度变了，条目应过期");
        assert_eq!(c.len(), 0);
        assert_eq!(c.total, 0, "过期条目的内存要退还");
    }

    #[test]
    fn archive_entries_expire_with_their_archive() {
        let z = TempFile::new("pack.zip", b"zip-v1");
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, z.entry("a.png"), 4, 4, &[]);
        put_ready(&mut c, z.entry("b.png"), 4, 4, &[]);
        assert!(is_ready(c.get(&z.entry("a.png"))));
        // 同名条目与压缩包文件本身是两个不同的键
        assert!(c.get(&z.src()).is_none());
        fs::write(&z.path, b"zip-version-2").unwrap();
        assert!(
            c.get(&z.entry("a.png")).is_none(),
            "压缩包变了，里面的图都过期"
        );
        assert!(c.get(&z.entry("b.png")).is_none());
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn evicts_least_recently_used_and_keeps_pinned() {
        let files: Vec<TempFile> = (0..4)
            .map(|i| TempFile::new(&format!("lru{i}.png"), b"x"))
            .collect();
        let one = blank(100, 100).bytes;
        // 预算只够 2 张半
        let mut c = Cache::new(one * 5 / 2);
        for f in &files[..3] {
            put_ready(&mut c, f.src(), 100, 100, &[]);
        }
        assert_eq!(c.len(), 2, "第三张放入时淘汰最久没用的");
        assert!(c.get(&files[0].src()).is_none());
        // 摸一下 1，使 2 成为最久没用的
        assert!(is_ready(c.get(&files[1].src())));
        put_ready(&mut c, files[3].src(), 100, 100, &[]);
        assert!(c.get(&files[2].src()).is_none());
        assert!(is_ready(c.get(&files[1].src())));
        assert!(is_ready(c.get(&files[3].src())));

        // 钉住的条目即使最久没用也不淘汰
        let mut c = Cache::new(one * 3 / 2);
        put_ready(&mut c, files[0].src(), 100, 100, &[]);
        put_ready(&mut c, files[1].src(), 100, 100, &[&files[0].src()]);
        assert!(is_ready(c.get(&files[0].src())));
        assert!(c.get(&files[1].src()).is_none(), "新放入的未被钉住，被淘汰");
    }

    #[test]
    fn lowering_the_budget_drops_the_least_recently_used_but_never_the_pinned() {
        let files: Vec<TempFile> = (0..4)
            .map(|i| TempFile::new(&format!("budget{i}.png"), b"x"))
            .collect();
        let one = blank(100, 100).bytes;
        let mut c = Cache::new(one * 4);
        for f in &files {
            put_ready(&mut c, f.src(), 100, 100, &[]);
        }
        assert_eq!(c.len(), 4);
        // 摸一下 0：它不再是最久没用的，1 才是
        assert!(is_ready(c.get(&files[0].src())));
        // 上限降到只够两张：丢掉最久没用的 1、2；3 是钉住的，0 刚用过
        c.set_budget(one * 2, &[&files[3].src()]);
        assert_eq!(c.len(), 2);
        assert!(is_ready(c.get(&files[0].src())));
        assert!(is_ready(c.get(&files[3].src())));
        assert!(c.get(&files[1].src()).is_none());
        assert!(c.get(&files[2].src()).is_none());
        assert_eq!(c.total, one * 2, "丢掉的内存都退还了");
        // 钉住的比上限还大：留着它，别的都丢
        c.set_budget(1, &[&files[3].src()]);
        assert_eq!(c.len(), 1);
        assert!(is_ready(c.get(&files[3].src())));
        // 上限调高：不会凭空多出什么，之后放得下更多
        c.set_budget(one * 4, &[]);
        assert_eq!(c.len(), 1);
        for f in &files[..3] {
            put_ready(&mut c, f.src(), 100, 100, &[]);
        }
        assert_eq!(c.len(), 4);
    }

    #[test]
    fn oversized_pinned_entry_stays_alone() {
        let f = TempFile::new("big.png", b"x");
        let mut c = Cache::new(10);
        put_ready(&mut c, f.src(), 50, 50, &[&f.src()]);
        assert!(is_ready(c.get(&f.src())), "超过预算但正在显示，必须留着");
    }

    #[test]
    fn a_renamed_file_keeps_its_entry_under_the_new_name() {
        let f = TempFile::new("before.png", b"pixels");
        let to = f.path.with_file_name("after.png");
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, f.src(), 10, 10, &[]);
        let once = c.total;

        fs::rename(&f.path, &to).unwrap();
        c.rekey_many(&[(f.src(), Source::file(&to))]);
        assert!(c.get(&f.src()).is_none(), "旧名字下不该再有");
        assert!(is_ready(c.get(&Source::file(&to))), "条目跟着文件走了");
        assert_eq!(c.len(), 1);
        assert_eq!(c.total, once, "只是换了名字，占用的内存不变");
    }

    #[test]
    fn renaming_onto_a_name_with_a_stale_entry_replaces_it() {
        let (a, b) = (
            TempFile::new("a.png", b"aaaa"),
            TempFile::new("b.png", b"bbbb"),
        );
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, a.src(), 10, 10, &[]);
        put_ready(&mut c, b.src(), 20, 20, &[]);
        let one = blank(10, 10).bytes;

        // b 的位置上现在是另一个文件（a 改成了 b 的名字）：留下的旧条目让位
        c.rekey_many(&[(a.src(), b.src())]);
        assert_eq!(c.len(), 1);
        assert_eq!(c.total, one, "被顶掉的条目要退还内存");

        // 旧名字下没有条目：新名字下也不会留着别的文件的条目
        c.rekey_many(&[(a.src(), b.src())]);
        assert_eq!(c.len(), 0);
        assert_eq!(c.total, 0);
    }

    /// 某个名字下放着的条目是不是 `w`×`h` 的那一张（直接看内部，不经指纹检查：
    /// 测试里的文件并没有真的改名）。
    fn holds(c: &Cache, src: &Source, w: usize, h: usize) -> bool {
        c.map
            .get(src)
            .is_some_and(|e| e.slot.bytes() == blank(w, h).bytes)
    }

    #[test]
    fn a_batch_of_renames_can_swap_names_and_chain() {
        let (a, b, c3) = (
            TempFile::new("a.png", b"aaaa"),
            TempFile::new("b.png", b"bbbb"),
            TempFile::new("c.png", b"cccc"),
        );
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, a.src(), 10, 10, &[]);
        put_ready(&mut c, b.src(), 20, 20, &[]);
        let total = c.total;

        // 对调：一项项改的话，第二项会把第一项刚放好的条目顶掉
        c.rekey_many(&[(a.src(), b.src()), (b.src(), a.src())]);
        assert!(holds(&c, &b.src(), 10, 10), "a 的条目到了 b 的名字下");
        assert!(holds(&c, &a.src(), 20, 20), "b 的条目到了 a 的名字下");
        assert_eq!(c.len(), 2);
        assert_eq!(c.total, total, "只是换名字，内存不变");

        // 首尾相接：a→b、b→c（c 下面原有一条别的文件留下的旧条目，让位并退还内存）
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, a.src(), 10, 10, &[]);
        put_ready(&mut c, b.src(), 20, 20, &[]);
        put_ready(&mut c, c3.src(), 30, 30, &[]);
        c.rekey_many(&[(a.src(), b.src()), (b.src(), c3.src())]);
        assert!(holds(&c, &b.src(), 10, 10));
        assert!(holds(&c, &c3.src(), 20, 20));
        assert!(!c.map.contains_key(&a.src()), "a 的名字空出来了");
        assert_eq!(c.len(), 2);
        assert_eq!(c.total, blank(10, 10).bytes + blank(20, 20).bytes);

        // 旧名字下没有条目：新名字下也不会留着别的文件的条目
        c.rekey_many(&[(a.src(), c3.src())]);
        assert!(!c.map.contains_key(&c3.src()));
        assert_eq!(c.len(), 1);
        assert_eq!(c.total, blank(10, 10).bytes);
    }

    #[test]
    fn replacing_an_entry_does_not_double_count() {
        let f = TempFile::new("d.png", b"x");
        let mut c = Cache::new(1 << 20);
        put_ready(&mut c, f.src(), 10, 10, &[]);
        let once = c.total;
        put_ready(&mut c, f.src(), 10, 10, &[]);
        assert_eq!(c.total, once);
        // 指纹含文件长度（修改时间的精度各系统不同，所以长度是更可靠的变化信号）
        assert_eq!(stamp_of(&f.src()).map(|s| s.1), Some(1));
    }
}
