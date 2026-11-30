use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use super::*;

/// 临时目录，离开作用域即删除。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-order-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// 写一个 `size` 字节、修改时间是“1970 年后第 `secs` 秒”的文件。
    fn add(&self, name: &str, size: usize, secs: u64) -> Source {
        let path = self.0.join(name);
        fs::write(&path, vec![b'x'; size]).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
        Source::File(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const KEYS: [SortKey; 6] = SortKey::ALL;

fn names(items: &[Source]) -> Vec<String> {
    items.iter().map(Source::label).collect()
}

fn by(key: SortKey, reverse: bool) -> Order {
    Order { key, reverse }
}

#[test]
fn names_sort_naturally_and_reverse_exactly() {
    let items: Vec<Source> = ["img10.png", "img2.png", "Img1.png", "img02.png"]
        .into_iter()
        .map(Source::file)
        .collect();
    assert_eq!(
        names(&sorted(items.clone(), Order::default())),
        ["Img1.png", "img2.png", "img02.png", "img10.png"]
    );
    assert_eq!(
        names(&sorted(items, by(SortKey::Name, true))),
        ["img10.png", "img02.png", "img2.png", "Img1.png"]
    );
}

#[test]
fn size_orders_by_bytes_and_names_break_ties() {
    let dir = TempDir::new("size");
    let items = vec![
        dir.add("b.png", 5, 100),
        dir.add("d.png", 9, 100),
        dir.add("a.png", 5, 100),
        dir.add("c.png", 1, 100),
    ];
    assert_eq!(
        names(&sorted(items.clone(), by(SortKey::Size, false))),
        ["c.png", "a.png", "b.png", "d.png"]
    );
    assert_eq!(
        names(&sorted(items, by(SortKey::Size, true))),
        ["d.png", "b.png", "a.png", "c.png"]
    );
}

#[test]
fn modified_time_orders_old_to_new_and_names_break_ties() {
    let dir = TempDir::new("date");
    let items = vec![
        dir.add("b.png", 1, 300),
        dir.add("a.png", 1, 300),
        dir.add("z.png", 1, 100),
        dir.add("m.png", 1, 200),
    ];
    assert_eq!(
        names(&sorted(items.clone(), by(SortKey::Modified, false))),
        ["z.png", "m.png", "a.png", "b.png"]
    );
    assert_eq!(
        names(&sorted(items, by(SortKey::Modified, true))),
        ["b.png", "a.png", "m.png", "z.png"]
    );
}

#[test]
fn files_that_cannot_be_read_sort_first_instead_of_failing() {
    let dir = TempDir::new("gone");
    let there = dir.add("there.png", 3, 500);
    let gone = Source::File(dir.0.join("gone.png"));
    for key in [SortKey::Modified, SortKey::Size] {
        let list = sorted(vec![there.clone(), gone.clone()], by(key, false));
        assert_eq!(names(&list), ["gone.png", "there.png"], "{key:?}");
    }
}

#[test]
fn archive_entries_only_sort_by_name_whatever_the_key() {
    let entry = |name: &str| Source::Entry {
        archive: PathBuf::from("book.cbz"),
        name: name.into(),
    };
    let items = vec![entry("p10.png"), entry("p2.png"), entry("p1.png")];
    for key in KEYS {
        assert_eq!(
            names(&sorted(items.clone(), by(key, false))),
            [
                "book.cbz › p1.png",
                "book.cbz › p2.png",
                "book.cbz › p10.png"
            ],
            "{key:?}"
        );
        assert_eq!(
            names(&sorted(items.clone(), by(key, true))),
            [
                "book.cbz › p10.png",
                "book.cbz › p2.png",
                "book.cbz › p1.png"
            ],
            "{key:?}"
        );
    }
}

#[test]
fn sorting_nothing_or_one_thing_is_fine() {
    assert!(sorted(Vec::new(), by(SortKey::Size, true)).is_empty());
    let one = vec![Source::file("only.png")];
    assert_eq!(sorted(one.clone(), by(SortKey::Modified, true)), one);
}

#[test]
fn state_names_round_trip_and_unknown_ones_are_rejected() {
    for key in KEYS {
        assert_eq!(SortKey::parse(key.key()), Some(key));
    }
    assert_eq!(SortKey::parse(" DATE "), Some(SortKey::Modified));
    assert_eq!(SortKey::parse("time"), None);
    assert_eq!(SortKey::parse(""), None);
}

#[test]
fn every_order_has_its_own_description() {
    let all: Vec<&str> = KEYS
        .into_iter()
        .flat_map(|key| [false, true].map(|reverse| by(key, reverse).describe()))
        .collect();
    let unique: HashSet<&&str> = all.iter().collect();
    // 随机没有方向，两个方向说同一句话；其余各有各的
    assert_eq!(unique.len(), 2 * (KEYS.len() - 1) + 1);
    assert_eq!(
        by(SortKey::Random, false).describe(),
        by(SortKey::Random, true).describe()
    );
}

#[test]
fn by_name_keeps_the_direction() {
    assert_eq!(
        by(SortKey::Size, true).by_name(),
        by(SortKey::Name, true),
        "压缩包里倒序照样倒序"
    );
    assert_eq!(by(SortKey::Modified, false).by_name(), Order::default());
}

#[test]
fn extension_groups_formats_together_and_names_break_ties() {
    let items: Vec<Source> = ["b.png", "a.JPG", "c.PNG", "d.gif", "noext", "A.png"]
        .into_iter()
        .map(Source::file)
        .collect();
    // 扩展名不分大小写；没有扩展名的排最前；同一种里按名字（不分大小写）
    assert_eq!(
        names(&sorted(items.clone(), by(SortKey::Extension, false))),
        ["noext", "d.gif", "a.JPG", "A.png", "b.png", "c.PNG"]
    );
    assert_eq!(
        names(&sorted(items, by(SortKey::Extension, true))),
        ["c.PNG", "b.png", "A.png", "a.JPG", "d.gif", "noext"]
    );
}

fn row(name: &str, created: Option<u64>) -> Row {
    let mut row = Row::new(Source::file(name), SortKey::Name, 0);
    row.created = created.map(|secs| UNIX_EPOCH + Duration::from_secs(secs));
    row
}

#[test]
fn created_time_orders_old_to_new_and_unreadable_ones_come_first() {
    // 创建时间没法在测试里随手设（文件系统自己记），直接比两行
    let (old, new, unknown) = (
        row("z.png", Some(10)),
        row("a.png", Some(20)),
        row("m.png", None),
    );
    assert_eq!(compare(&old, &new, SortKey::Created), Ordering::Less);
    assert_eq!(compare(&new, &old, SortKey::Created), Ordering::Greater);
    assert_eq!(compare(&unknown, &old, SortKey::Created), Ordering::Less);
    // 一样新就看名字
    let (a, b) = (row("a.png", Some(10)), row("b.png", Some(10)));
    assert_eq!(compare(&a, &b, SortKey::Created), Ordering::Less);
}

#[test]
fn sorting_real_files_by_creation_time_is_deterministic() {
    // 同一批文件，不论文件系统记不记创建时间，两次排出来一样，而且一个不少
    let dir = TempDir::new("created");
    let items: Vec<Source> = ["c.png", "a.png", "b.png"]
        .into_iter()
        .map(|n| dir.add(n, 1, 100))
        .collect();
    let once = names(&sorted(items.clone(), by(SortKey::Created, false)));
    let again = names(&sorted(items.clone(), by(SortKey::Created, false)));
    assert_eq!(once, again);
    let mut all = once;
    all.sort();
    assert_eq!(all, ["a.png", "b.png", "c.png"]);
    assert_eq!(
        names(&sorted(items.clone(), by(SortKey::Created, true))),
        names(&sorted(items, by(SortKey::Created, false)))
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
    );
}

#[test]
fn random_is_stable_for_one_seed_and_a_new_seed_deals_a_new_hand() {
    let dir = TempDir::new("random");
    let items: Vec<Source> = (0..16)
        .map(|n| dir.add(&format!("img{n:02}.png"), 1, 100))
        .collect();
    let random = by(SortKey::Random, false);
    let hand = |seed| names(&sorted_with(items.clone(), random, seed));
    // 同一个种子：每次一样，而且是原来那些文件的一个排列
    assert_eq!(hand(7), hand(7));
    let mut all = hand(7);
    all.sort();
    let mut expected = names(&items);
    expected.sort();
    assert_eq!(all, expected);
    // 换种子：16 张图排得一模一样的概率微乎其微，五个种子总有不同的
    let hands: HashSet<Vec<String>> = (1..=5).map(hand).collect();
    assert!(hands.len() > 1, "换了种子顺序还是同一个");
    // 洗出来的不是按名字排的老样子
    assert_ne!(hand(7), names(&sorted(items.clone(), Order::default())));
    // 倒序是把洗好的牌整个翻过来
    let reversed = names(&sorted_with(items.clone(), by(SortKey::Random, true), 7));
    assert_eq!(reversed, hand(7).into_iter().rev().collect::<Vec<_>>());
}

#[test]
fn reshuffling_changes_the_seed_every_time_and_never_to_zero() {
    let seeds: Vec<u64> = (0..50).map(|_| reshuffle()).collect();
    assert!(seeds.iter().all(|&s| s != 0));
    let unique: HashSet<&u64> = seeds.iter().collect();
    assert_eq!(unique.len(), seeds.len(), "连着洗牌，种子撞了");
}

#[test]
fn only_random_looks_at_the_seed() {
    let items: Vec<Source> = ["b.png", "a.png", "c.png"]
        .into_iter()
        .map(Source::file)
        .collect();
    for key in [SortKey::Name, SortKey::Extension] {
        assert_eq!(
            names(&sorted_with(items.clone(), by(key, false), 1)),
            names(&sorted_with(items.clone(), by(key, false), 2)),
            "{key:?}"
        );
    }
}
