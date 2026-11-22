use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::path::PathBuf;

use imago_raster::Bitmap;

use super::*;
use crate::codec::{self, Decoded};

const RED: u32 = 0xFFFF0000;
const BLUE: u32 = 0xFF0000FF;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imago-print-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// 一张每帧一种纯色的图（4×3），多帧就是动画。
fn solid(colors: &[u32]) -> Picture {
    let frames = colors
        .iter()
        .map(|&c| codec::Frame {
            bmp: Bitmap::from_argb(4, 3, vec![c; 12], true),
            delay: Duration::from_millis(100),
        })
        .collect();
    Picture::from_decoded(Decoded::of(frames, "TEST", None))
}

/// `dir` 里本程序放的临时文件。
fn kept(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(PREFIX))
        .collect();
    names.sort();
    names
}

fn pixel_of_png(path: &Path) -> u32 {
    let d = codec::load_bytes(&fs::read(path).unwrap(), "x.png").expect("交出去的是 PNG");
    d.frames[0].bmp.px[0]
}

/// 把文件的修改时间改成 `ago` 以前。
fn age(path: &Path, ago: Duration) {
    OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - ago)
        .unwrap();
}

/// 记下交到手里的是哪些文件，并当场读走内容（交出去以后文件可能就删了）。
struct Spy {
    handed: RefCell<Vec<PathBuf>>,
    pixels: RefCell<Vec<Option<u32>>>,
}

impl Spy {
    fn new() -> Self {
        Spy {
            handed: RefCell::new(Vec::new()),
            pixels: RefCell::new(Vec::new()),
        }
    }

    fn print(&self, file: &Path) -> Result<(), String> {
        self.handed.borrow_mut().push(file.to_path_buf());
        let png = file.extension().is_some_and(|e| e == "png");
        let pixel = png
            .then(|| fs::read(file).ok())
            .flatten()
            .and_then(|bytes| codec::load_bytes(&bytes, "x.png").ok())
            .map(|d| d.frames[0].bmp.px[0]);
        self.pixels.borrow_mut().push(pixel);
        Ok(())
    }
}

// ---------- 交原文件 ----------

#[test]
fn an_untouched_file_the_system_can_print_is_handed_over_as_it_is() {
    let dir = temp("original");
    let original = dir.join("photo.png");
    fs::write(&original, b"not even decoded").unwrap();

    let spy = Spy::new();
    hand_over(
        &|f| spy.print(f),
        true,
        &dir,
        Some(&original),
        &solid(&[RED]),
        0,
    )
    .unwrap();

    assert_eq!(spy.handed.into_inner(), std::slice::from_ref(&original));
    assert!(kept(&dir).is_empty(), "不用另备文件");
    assert_eq!(
        fs::read(&original).unwrap(),
        b"not even decoded",
        "原文件不动"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_original_the_system_refuses_is_reported_and_left_alone() {
    let dir = temp("refused-original");
    let original = dir.join("photo.jpg");
    fs::write(&original, b"x").unwrap();

    let err = hand_over(
        &|_| Err("没有默认打印机".to_string()),
        true,
        &dir,
        Some(&original),
        &solid(&[RED]),
        0,
    )
    .unwrap_err();

    assert_eq!(err, "没有默认打印机");
    assert!(original.exists() && kept(&dir).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn which_files_can_go_as_they_are_follows_the_printing_systems_types() {
    let dir = temp("types");
    let png = Source::file(dir.join("a.png"));
    let pic = solid(&[RED]);
    let printable = |source: &Source, unedited: bool| {
        unchanged_file(source, &pic, unedited, &printing::accepts)
    };
    assert_eq!(printable(&png, true), Some(dir.join("a.png")));
    // 动过的不是文件里的样子
    assert_eq!(printable(&png, false), None);
    // 系统不直接认的格式要先转
    for name in ["a.webp", "a.gif", "a.tif", "a.heic", "a.jxl"] {
        assert_eq!(
            printable(&Source::file(dir.join(name)), true),
            None,
            "{name}"
        );
    }
    // BMP 只有 Windows 的向导认
    let bmp = Source::file(dir.join("a.bmp"));
    assert_eq!(printable(&bmp, true).is_some(), cfg!(windows));
    // 压缩包里的条目不是磁盘上的文件
    let entry = Source::Entry {
        archive: dir.join("pack.zip"),
        name: "a.png".into(),
    };
    assert_eq!(printable(&entry, true), None);
    let _ = fs::remove_dir_all(&dir);
}

// ---------- 备临时 PNG ----------

#[test]
fn what_is_shown_is_exported_as_a_png_of_the_frame_on_screen() {
    let dir = temp("export");
    let spy = Spy::new();
    // 动画取正在显示的那一帧
    hand_over(&|f| spy.print(f), true, &dir, None, &solid(&[RED, BLUE]), 1).unwrap();

    let handed = spy.handed.into_inner();
    assert_eq!(handed.len(), 1);
    assert_eq!(handed[0].parent(), Some(dir.as_path()));
    let name = handed[0].file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.starts_with(PREFIX) && name.ends_with(".png"), "{name}");
    assert_eq!(spy.pixels.into_inner(), [Some(BLUE)]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_temporary_png_stays_for_a_system_that_reads_it_later_and_goes_otherwise() {
    let dir = temp("later");
    let spy = Spy::new();
    hand_over(&|f| spy.print(f), true, &dir, None, &solid(&[RED]), 0).unwrap();
    let left = kept(&dir);
    assert_eq!(left.len(), 1, "向导还要读它：{left:?}");
    assert_eq!(pixel_of_png(&dir.join(&left[0])), RED);

    let dir2 = temp("now");
    hand_over(&|f| spy.print(f), false, &dir2, None, &solid(&[RED]), 0).unwrap();
    assert!(
        kept(&dir2).is_empty(),
        "lp 返回时文件已经进了队列，用不着了"
    );
    // 交出去的时候文件是在的
    assert_eq!(spy.pixels.into_inner(), [Some(RED), Some(RED)]);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&dir2);
}

#[test]
fn a_failed_print_reports_the_reason_and_leaves_no_temporary_file() {
    for reads_later in [true, false] {
        let dir = temp(&format!("failed-{reads_later}"));
        fs::write(dir.join("mine.png"), b"x").unwrap();
        let err = hand_over(
            &|_| Err("没有默认打印机".to_string()),
            reads_later,
            &dir,
            None,
            &solid(&[RED]),
            0,
        )
        .unwrap_err();
        assert_eq!(err, "没有默认打印机");
        assert!(kept(&dir).is_empty(), "reads_later = {reads_later}");
        assert!(dir.join("mine.png").exists(), "别的文件不动");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_picture_that_cannot_be_written_is_never_handed_over() {
    let dir = temp("unwritable");
    let missing = dir.join("no").join("such").join("folder");
    let spy = Spy::new();
    let err = hand_over(&|f| spy.print(f), true, &missing, None, &solid(&[RED]), 0).unwrap_err();
    assert!(err.contains("无法写入"), "{err}");
    assert!(spy.handed.into_inner().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

// ---------- 清理 ----------

#[test]
fn old_temporary_files_are_cleared_but_recent_ones_and_other_files_stay() {
    let dir = temp("tidy");
    for name in [
        "imago-print-old.png",
        "imago-print-new.png",
        "imago-printer.txt",
        "imago-wallpaper-old.png",
        "photo.jpg",
    ] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    for name in [
        "imago-print-old.png",
        "imago-printer.txt",
        "imago-wallpaper-old.png",
        "photo.jpg",
    ] {
        age(&dir.join(name), DAY * 2);
    }

    hand_over(&|_| Ok(()), true, &dir, None, &solid(&[RED]), 0).unwrap();

    assert!(
        !dir.join("imago-print-old.png").exists(),
        "过了一天的临时文件清掉"
    );
    assert!(
        dir.join("imago-print-new.png").exists(),
        "刚放的也许向导还在读"
    );
    for stays in ["imago-printer.txt", "imago-wallpaper-old.png", "photo.jpg"] {
        assert!(dir.join(stays).exists(), "{stays}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clearing_a_folder_that_cannot_be_read_is_harmless() {
    tidy(
        &std::env::temp_dir().join("imago-print-no-such-folder"),
        KEEP,
    );
    let dir = temp("tidy-file");
    let file = dir.join("not-a-folder");
    fs::write(&file, b"x").unwrap();
    tidy(&file, KEEP);
    let _ = fs::remove_dir_all(&dir);
}
