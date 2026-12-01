use std::fs;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::*;
use crate::encode::{self, Format};
use crate::i18n::{with_lang, Lang};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-pin-source-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_png(path: &Path, w: usize, h: usize) {
    let bmp = Bitmap::from_argb(w, h, vec![0xFF33_6699; w * h], true);
    let frame = encode::Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    };
    let bytes = encode::encode(&[frame], Format::Png, &encode::Options::default()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn readable_files_become_pins_named_after_the_file_in_the_order_given() {
    let dir = scratch("order");
    let (b, a) = (dir.join("b.png"), dir.join("a.png"));
    write_png(&b, 7, 3);
    write_png(&a, 5, 9);

    let loaded = from_files(&[b, a], None);
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    let seen: Vec<(&str, usize, usize)> = loaded
        .pins
        .iter()
        .map(|p| (p.title.as_str(), p.bitmap.w, p.bitmap.h))
        .collect();
    assert_eq!(seen, [("b.png", 7, 3), ("a.png", 5, 9)]);
    // 位置、倍率、不透明度都留给调用方定
    assert!(loaded
        .pins
        .iter()
        .all(|p| p.at.is_none() && p.zoom.is_none() && p.opacity.is_none()));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_or_missing_file_is_a_problem_and_does_not_stop_the_others() {
    let dir = scratch("problems");
    let (bad, good, gone) = (
        dir.join("bad.png"),
        dir.join("good.png"),
        dir.join("gone.png"),
    );
    fs::write(&bad, b"definitely not a png").unwrap();
    write_png(&good, 4, 4);

    let loaded = from_files(&[bad.clone(), good, gone.clone()], None);
    assert_eq!(loaded.pins.len(), 1);
    assert_eq!(loaded.pins[0].title, "good.png");
    assert_eq!(loaded.problems.len(), 2, "{:?}", loaded.problems);
    // 每条都写明是哪个文件
    assert!(loaded.problems[0].starts_with(&format!("{}：", bad.display())));
    assert!(loaded.problems[1].starts_with(&format!("{}：", gone.display())));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_problem_names_the_file_with_each_languages_own_colon() {
    let dir = scratch("english");
    let gone = dir.join("gone.png");
    // 冒号后面是解码器给的原因，读不到文件时那一半是系统的话，随系统的语言；这里只看文件名与冒号
    let said = |lang| {
        with_lang(lang, || {
            from_files(std::slice::from_ref(&gone), None).problems
        })
    };
    let zh = said(Lang::Zh);
    assert!(
        zh[0].starts_with(&format!("{}：", gone.display())),
        "{zh:?}"
    );
    let en = said(Lang::En);
    assert!(
        en[0].starts_with(&format!("{}: ", gone.display())),
        "{en:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_page_that_a_plain_picture_does_not_have_is_a_problem() {
    let dir = scratch("page");
    let one = dir.join("one.png");
    write_png(&one, 4, 4);

    assert_eq!(
        from_files(std::slice::from_ref(&one), Some(0)).pins.len(),
        1
    );
    let second = from_files(&[one], Some(1));
    assert!(second.pins.is_empty());
    assert_eq!(second.problems.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn only_images_are_taken_from_copied_files_in_order() {
    let paths: Vec<PathBuf> = ["a.PNG", "notes.txt", "c.jpg", "noext", "d.JpEg", "e.docx"]
        .iter()
        .map(PathBuf::from)
        .collect();
    assert_eq!(
        images_among(paths),
        [PathBuf::from("a.PNG"), "c.jpg".into(), "d.JpEg".into()]
    );
}

#[test]
fn copying_a_whole_album_does_not_pin_more_than_the_limit() {
    let many: Vec<PathBuf> = (0..MAX_PINS + 5)
        .map(|i| PathBuf::from(format!("{i:03}.png")))
        .collect();
    let taken = images_among(many);
    assert_eq!(taken.len(), MAX_PINS);
    assert_eq!(taken[0], PathBuf::from("000.png"), "取的是开头的");
}

#[test]
fn a_path_without_a_file_name_is_titled_by_the_whole_path() {
    assert_eq!(
        title_of(Path::new("shots").join("a b.png").as_path()),
        "a b.png"
    );
    assert_eq!(title_of(Path::new("/")), "/");
}

#[test]
fn batches_are_appended_in_order() {
    let pin = |name: &str| Pin::new(Bitmap::from_argb(1, 1, vec![0xFF00_0000], true), name);
    let mut first = Loaded {
        pins: vec![pin("a")],
        problems: vec!["x".to_string()],
    };
    first.append(Loaded {
        pins: vec![pin("b"), pin("c")],
        problems: vec!["y".to_string()],
    });
    let titles: Vec<&str> = first.pins.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(titles, ["a", "b", "c"]);
    assert_eq!(first.problems, ["x", "y"]);
}
