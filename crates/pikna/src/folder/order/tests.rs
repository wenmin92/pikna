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

const KEYS: [SortKey; 3] = [SortKey::Name, SortKey::Modified, SortKey::Size];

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
    assert_eq!(unique.len(), 6);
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
