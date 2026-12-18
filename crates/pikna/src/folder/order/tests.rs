use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::i18n::{with_lang, Lang};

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

const KEYS: [SortKey; 7] = SortKey::ALL;

fn names(items: &[Source]) -> Vec<String> {
    items.iter().map(Source::label).collect()
}

fn by(key: SortKey, reverse: bool) -> Order {
    Order { key, reverse }
}

/// Gathers metadata the way enumeration does (tests can afford the disk): keyed by path.
fn meta_of(items: &[Source]) -> std::collections::HashMap<PathBuf, crate::folder::Meta> {
    items
        .iter()
        .filter_map(|s| match s {
            Source::File(path) => std::fs::metadata(path)
                .ok()
                .map(|m| (path.clone(), crate::folder::Meta::of(&m))),
            _ => None,
        })
        .collect()
}

/// Sorting in tests: bring the metadata enumeration would have gathered, then sort.
fn sort(items: Vec<Source>, order: Order) -> Vec<Source> {
    let meta = meta_of(&items);
    sorted(items, order, &meta)
}

#[test]
fn names_sort_naturally_and_reverse_exactly() {
    let items: Vec<Source> = ["img10.png", "img2.png", "Img1.png", "img02.png"]
        .into_iter()
        .map(Source::file)
        .collect();
    assert_eq!(
        names(&sort(items.clone(), Order::default())),
        ["Img1.png", "img2.png", "img02.png", "img10.png"]
    );
    assert_eq!(
        names(&sort(items, by(SortKey::Name, true))),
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
        names(&sort(items.clone(), by(SortKey::Size, false))),
        ["c.png", "a.png", "b.png", "d.png"]
    );
    assert_eq!(
        names(&sort(items, by(SortKey::Size, true))),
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
        names(&sort(items.clone(), by(SortKey::Modified, false))),
        ["z.png", "m.png", "a.png", "b.png"]
    );
    assert_eq!(
        names(&sort(items, by(SortKey::Modified, true))),
        ["b.png", "a.png", "m.png", "z.png"]
    );
}

#[test]
fn files_that_cannot_be_read_sort_first_instead_of_failing() {
    let dir = TempDir::new("gone");
    let there = dir.add("there.png", 3, 500);
    let gone = Source::File(dir.0.join("gone.png"));
    for key in [SortKey::Modified, SortKey::Size] {
        let list = sort(vec![there.clone(), gone.clone()], by(key, false));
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
            names(&sort(items.clone(), by(key, false))),
            [
                "book.cbz › p1.png",
                "book.cbz › p2.png",
                "book.cbz › p10.png"
            ],
            "{key:?}"
        );
        assert_eq!(
            names(&sort(items.clone(), by(key, true))),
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
    assert!(sort(Vec::new(), by(SortKey::Size, true)).is_empty());
    let one = vec![Source::file("only.png")];
    assert_eq!(sort(one.clone(), by(SortKey::Modified, true)), one);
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
fn every_order_describes_itself_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        for (key, reverse, said) in [
            (SortKey::Name, false, "Sorted by name (A → Z)"),
            (SortKey::Name, true, "Sorted by name (Z → A)"),
            (
                SortKey::Modified,
                false,
                "Sorted by modified time (oldest first)",
            ),
            (
                SortKey::Modified,
                true,
                "Sorted by modified time (newest first)",
            ),
            (SortKey::Size, false, "Sorted by size (smallest first)"),
            (SortKey::Size, true, "Sorted by size (largest first)"),
            (SortKey::Extension, false, "Sorted by extension (A → Z)"),
            (SortKey::Extension, true, "Sorted by extension (Z → A)"),
            (
                SortKey::Created,
                false,
                "Sorted by created time (oldest first)",
            ),
            (
                SortKey::Created,
                true,
                "Sorted by created time (newest first)",
            ),
            (
                SortKey::Taken,
                false,
                "Sorted by date taken (earliest first)",
            ),
            (SortKey::Taken, true, "Sorted by date taken (latest first)"),
            (
                SortKey::Random,
                false,
                "Random order (choose it again to reshuffle)",
            ),
            (
                SortKey::Random,
                true,
                "Random order (choose it again to reshuffle)",
            ),
        ] {
            assert_eq!(by(key, reverse).describe(), said, "{key:?} {reverse}");
        }
    });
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
        names(&sort(items.clone(), by(SortKey::Extension, false))),
        ["noext", "d.gif", "a.JPG", "A.png", "b.png", "c.PNG"]
    );
    assert_eq!(
        names(&sort(items, by(SortKey::Extension, true))),
        ["c.PNG", "b.png", "A.png", "a.JPG", "d.gif", "noext"]
    );
}

fn row(name: &str, created: Option<u64>) -> Row {
    let mut row = Row::new(Source::file(name), SortKey::Name, 0, &|_| None);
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
    let once = names(&sort(items.clone(), by(SortKey::Created, false)));
    let again = names(&sort(items.clone(), by(SortKey::Created, false)));
    assert_eq!(once, again);
    let mut all = once;
    all.sort();
    assert_eq!(all, ["a.png", "b.png", "c.png"]);
    assert_eq!(
        names(&sort(items.clone(), by(SortKey::Created, true))),
        names(&sort(items, by(SortKey::Created, false)))
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
    );
}

/// 在 `dir` 里建一个文件，定下它的修改时间（1970 年后第 `secs` 秒），并把拍摄日期 `taken`
/// 记进缓存（`None` 是读过了、没有），就像后台已经读过它一样。
fn photo(dir: &TempDir, name: &str, secs: u64, taken: Option<&str>) -> Source {
    let source = dir.add(name, 1, secs);
    let Source::File(path) = &source else {
        unreachable!("add 建的是文件")
    };
    taken::seed(path, taken);
    source
}

#[test]
fn taken_orders_early_to_late_and_files_without_a_date_are_always_last() {
    let dir = TempDir::new("taken");
    let items = vec![
        photo(&dir, "a.jpg", 100, Some("2021:05:01 10:00:00")),
        photo(&dir, "b.jpg", 100, Some("2019:12:31 23:59:59")),
        // 读过了，没有日期
        photo(&dir, "c.jpg", 300, None),
        // 压根没读过（缓存里没有它）：同样没有日期
        dir.add("d.jpg", 1, 200),
        photo(&dir, "e.jpg", 100, Some("2020:02:29 08:00:00")),
    ];
    // 早的在前；没有日期的排在最后，它们之间按修改时间（d 比 c 早）
    assert_eq!(
        names(&sort(items.clone(), by(SortKey::Taken, false))),
        ["b.jpg", "e.jpg", "a.jpg", "d.jpg", "c.jpg"]
    );
    // 倒序：晚的在前；没有日期的仍然在最后（而不是冲到最前面），它们之间也倒过来
    assert_eq!(
        names(&sort(items, by(SortKey::Taken, true))),
        ["a.jpg", "e.jpg", "b.jpg", "c.jpg", "d.jpg"]
    );
}

#[test]
fn a_burst_inside_one_second_is_told_apart_by_the_sub_second_digits() {
    let early = Taken::parse("2024:05:01 12:34:56", Some("05")).unwrap();
    let middle = Taken::parse("2024:05:01 12:34:56", Some("5")).unwrap();
    let late = Taken::parse("2024:05:01 12:34:56", Some("500001")).unwrap();
    let next = Taken::parse("2024:05:01 12:34:57", None).unwrap();
    assert!(early < middle && middle < late && late < next);
    // “5” 是 0.5 秒，不是 0.000005 秒
    assert_eq!(
        middle,
        Taken::parse("2024:05:01 12:34:56", Some("500000")).unwrap()
    );
}

#[test]
fn equal_dates_fall_back_to_modification_time_and_then_to_the_name() {
    let dir = TempDir::new("taken-ties");
    let when = Some("2020:01:01 00:00:00");
    let items = vec![
        photo(&dir, "z.jpg", 10, when),
        photo(&dir, "b.jpg", 20, when),
        photo(&dir, "a.jpg", 20, when),
    ];
    assert_eq!(
        names(&sort(items, by(SortKey::Taken, false))),
        ["z.jpg", "a.jpg", "b.jpg"]
    );
}

#[test]
fn a_date_read_for_an_older_version_of_the_file_does_not_count() {
    let dir = TempDir::new("taken-stale");
    let items = vec![
        photo(&dir, "late.jpg", 100, Some("2022:01:01 00:00:00")),
        photo(&dir, "early.jpg", 100, Some("2018:01:01 00:00:00")),
    ];
    assert_eq!(
        names(&sort(items.clone(), by(SortKey::Taken, false))),
        ["early.jpg", "late.jpg"]
    );
    // early.jpg 被改写了（大小变了）：缓存里那份日期是旧版本的，作废，它就排到没有日期的一边去
    dir.add("early.jpg", 5, 100);
    assert_eq!(
        names(&sort(items, by(SortKey::Taken, false))),
        ["late.jpg", "early.jpg"]
    );
}

#[test]
fn random_is_stable_for_one_seed_and_a_new_seed_deals_a_new_hand() {
    let dir = TempDir::new("random");
    let items: Vec<Source> = (0..16)
        .map(|n| dir.add(&format!("img{n:02}.png"), 1, 100))
        .collect();
    let random = by(SortKey::Random, false);
    let hand = |seed| names(&sorted_with(items.clone(), random, seed, &|_| None));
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
    assert_ne!(hand(7), names(&sort(items.clone(), Order::default())));
    // 倒序是把洗好的牌整个翻过来
    let reversed = names(&sorted_with(
        items.clone(),
        by(SortKey::Random, true),
        7,
        &|_| None,
    ));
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
            names(&sorted_with(items.clone(), by(key, false), 1, &|_| None)),
            names(&sorted_with(items.clone(), by(key, false), 2, &|_| None)),
            "{key:?}"
        );
    }
}
