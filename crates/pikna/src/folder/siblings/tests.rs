use std::fs;
use std::path::PathBuf;

use super::*;
use crate::archive::testkit::{build, Item, Options};
use crate::i18n::{with_lang, Lang};

/// 临时目录树，离开作用域即删除。
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-siblings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// 建一个文件夹，里面放这些文件。
    fn folder(&self, name: &str, files: &[&str]) -> PathBuf {
        let dir = self.0.join(name);
        fs::create_dir_all(&dir).unwrap();
        for file in files {
            fs::write(dir.join(file), b"x").unwrap();
        }
        dir
    }

    /// 建一个压缩包，里面放这些条目。
    fn zip(&self, name: &str, entries: &[&str]) -> PathBuf {
        let items: Vec<Item> = entries.iter().map(|n| Item::stored(n, b"x")).collect();
        let path = self.0.join(name);
        fs::write(&path, build(&items, &Options::default())).unwrap();
        path
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn went(tree: &Tree, from: &str, way: Way, wrap: bool) -> Result<(String, bool), Miss> {
    hop(&tree.at(from), way, wrap).map(|h| (file_name(&h.path), h.wrapped))
}

#[test]
fn siblings_are_visited_in_the_natural_order_of_their_names() {
    let tree = Tree::new("natural");
    tree.folder("trip10", &["a.jpg"]);
    tree.folder("Trip2", &["a.jpg"]);
    tree.folder("trip1", &["a.jpg"]);
    assert_eq!(
        went(&tree, "trip1", Way::Next, false),
        Ok(("Trip2".into(), false))
    );
    assert_eq!(
        went(&tree, "Trip2", Way::Next, false),
        Ok(("trip10".into(), false))
    );
    assert_eq!(
        went(&tree, "trip10", Way::Previous, false),
        Ok(("Trip2".into(), false))
    );
    assert_eq!(
        went(&tree, "Trip2", Way::Previous, false),
        Ok(("trip1".into(), false))
    );
}

#[test]
fn folders_without_pictures_and_hidden_ones_are_skipped() {
    let tree = Tree::new("skip");
    tree.folder("a", &["1.png"]);
    tree.folder("b", &["notes.txt"]);
    tree.folder(".c", &["1.png"]);
    tree.folder("d", &[]);
    tree.folder("e", &["2.webp", "readme.md"]);
    assert_eq!(went(&tree, "a", Way::Next, false), Ok(("e".into(), false)));
    assert_eq!(
        went(&tree, "e", Way::Previous, false),
        Ok(("a".into(), false))
    );
}

#[test]
fn a_folder_named_like_a_picture_does_not_make_a_folder_count() {
    let tree = Tree::new("odd");
    tree.folder("a", &["1.png"]);
    // 里面只有一个名字像图的文件夹：没有图像
    tree.folder("b", &[]);
    fs::create_dir(tree.at("b").join("trip.jpg")).unwrap();
    assert_eq!(went(&tree, "a", Way::Next, true), Err(Miss::Alone));
}

#[test]
fn at_the_end_it_stops_unless_it_may_wrap_around() {
    let tree = Tree::new("wrap");
    tree.folder("a", &["1.png"]);
    tree.folder("b", &["1.png"]);
    assert_eq!(
        went(&tree, "b", Way::Next, false),
        Err(Miss::End(Way::Next))
    );
    assert_eq!(
        went(&tree, "a", Way::Previous, false),
        Err(Miss::End(Way::Previous))
    );
    assert_eq!(went(&tree, "b", Way::Next, true), Ok(("a".into(), true)));
    assert_eq!(
        went(&tree, "a", Way::Previous, true),
        Ok(("b".into(), true))
    );
    // 没到头就不算绕圈
    assert_eq!(went(&tree, "a", Way::Next, true), Ok(("b".into(), false)));
}

#[test]
fn a_folder_with_no_picture_folder_beside_it_is_alone() {
    let tree = Tree::new("alone");
    tree.folder("only", &["1.png"]);
    // 旁边的只有文件，没有文件夹
    fs::write(tree.at("loose.jpg"), b"x").unwrap();
    for wrap in [false, true] {
        for way in [Way::Previous, Way::Next] {
            assert_eq!(
                went(&tree, "only", way, wrap),
                Err(Miss::Alone),
                "{way:?} {wrap}"
            );
        }
    }
}

#[test]
fn when_every_other_sibling_is_empty_the_reason_depends_on_wrapping() {
    let tree = Tree::new("empties");
    tree.folder("a", &["1.png"]);
    tree.folder("b", &["notes.txt"]);
    // 不绕圈：往后一路走到了头
    assert_eq!(
        went(&tree, "a", Way::Next, false),
        Err(Miss::End(Way::Next))
    );
    // 绕圈：绕了一整圈也没有别的
    assert_eq!(went(&tree, "a", Way::Next, true), Err(Miss::Alone));
}

#[test]
fn a_folder_the_listing_missed_is_placed_by_its_name() {
    let tree = Tree::new("missing");
    tree.folder("a", &["1.png"]);
    tree.folder("c", &["1.png"]);
    // “b”不在磁盘上（刚被改名或删了）：按名字排在 a 与 c 之间
    assert_eq!(went(&tree, "b", Way::Next, false), Ok(("c".into(), false)));
    assert_eq!(
        went(&tree, "b", Way::Previous, false),
        Ok(("a".into(), false))
    );
}

#[test]
fn the_top_of_a_disk_has_no_siblings() {
    let temp = std::env::temp_dir();
    let root = temp.ancestors().last().unwrap();
    assert_eq!(hop(root, Way::Next, true), Err(Miss::NoParent));
}

#[test]
fn archives_hop_between_the_archives_in_the_same_folder() {
    let tree = Tree::new("zips");
    let first = tree.zip("a.cbz", &["p1.png"]);
    tree.zip("b.zip", &["readme.txt"]);
    tree.zip("c.cbz", &["p1.jpg"]);
    // 同一个文件夹里的文件夹与别的文件都不是同级
    tree.folder("d", &["1.png"]);
    fs::write(tree.at("e.png"), b"x").unwrap();
    assert!(is_archive_list(&first));
    assert_eq!(
        went(&tree, "a.cbz", Way::Next, false),
        Ok(("c.cbz".into(), false))
    );
    assert_eq!(
        went(&tree, "c.cbz", Way::Previous, false),
        Ok(("a.cbz".into(), false))
    );
    assert_eq!(
        went(&tree, "c.cbz", Way::Next, false),
        Err(Miss::End(Way::Next))
    );
    assert_eq!(
        went(&tree, "c.cbz", Way::Next, true),
        Ok(("a.cbz".into(), true))
    );
}

#[test]
fn a_folder_called_like_an_archive_is_still_a_folder() {
    let tree = Tree::new("zip-dir");
    let dir = tree.folder("book.cbz", &["1.png"]);
    assert!(!is_archive_list(&dir));
    tree.folder("other", &["1.png"]);
    assert_eq!(
        went(&tree, "book.cbz", Way::Next, false),
        Ok(("other".into(), false))
    );
}

#[test]
fn it_gives_up_after_a_bounded_number_of_empty_siblings() {
    let tree = Tree::new("limit");
    tree.folder("a", &["1.png"]);
    for i in 0..MAX_PROBES + 5 {
        tree.folder(&format!("b{i:04}"), &[]);
    }
    tree.folder("z", &["1.png"]);
    // 中间隔着太多空文件夹：不再往下探，而不是让界面卡在这里
    assert!(went(&tree, "a", Way::Next, false).is_err());
    assert!(went(&tree, "z", Way::Previous, false).is_err());
    // 隔得不远的照常找得到
    assert_eq!(
        went(&tree, "b0004", Way::Previous, false),
        Ok(("a".into(), false))
    );
}

#[test]
fn the_reasons_fit_a_narrow_window_and_name_what_was_looked_for() {
    for miss in [
        Miss::NoParent,
        Miss::Alone,
        Miss::End(Way::Next),
        Miss::End(Way::Previous),
    ] {
        for archive in [false, true] {
            let text = miss.why(archive);
            assert!(text.chars().count() <= 17, "{text}");
        }
    }
    assert!(Miss::Alone.why(false).contains("文件夹"));
    assert!(Miss::Alone.why(true).contains("压缩包"));
    assert!(Miss::End(Way::Next).why(false).contains("后面"));
    assert!(Miss::End(Way::Previous).why(true).contains("前面"));
}

#[test]
fn the_reasons_are_worded_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        for (miss, archive, said) in [
            (Miss::NoParent, false, "Top level: no sibling folders"),
            (Miss::NoParent, true, "Top level: no sibling folders"),
            (Miss::Alone, false, "No other folders with images"),
            (Miss::Alone, true, "No other archives with images"),
            (Miss::End(Way::Next), false, "No next folder with images"),
            (Miss::End(Way::Next), true, "No next archive with images"),
            (
                Miss::End(Way::Previous),
                false,
                "No previous folder with images",
            ),
            (
                Miss::End(Way::Previous),
                true,
                "No previous archive with images",
            ),
        ] {
            assert_eq!(miss.why(archive), said);
            // 英文的字更窄：中文限 17 个字，英文放宽到 34 个字符
            assert!(said.chars().count() <= 34, "{said}");
        }
    });
}
