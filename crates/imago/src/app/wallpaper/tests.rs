use std::cell::RefCell;
use std::fs;
use std::time::Duration;

use imago_raster::Bitmap;

use super::*;
use crate::codec::{self, Decoded};
use crate::edit::EditOp;

/// 48×32、4:2:0 的 JPEG：宽高都是 16 的整倍数。
const ALIGNED: &[u8] = include_bytes!("../../../tests/lossless/b420-48x32.jpg");
/// 同样大小，带 EXIF 方向 6（要顺时针转 90° 才是正的）。
const SIDEWAYS: &[u8] = include_bytes!("../../../tests/lossless/exif6-61x45.jpg");

const RED: u32 = 0xFFFF0000;
const BLUE: u32 = 0xFF0000FF;

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("imago-wallpaper-{tag}-{}", std::process::id()));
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

/// 磁盘上的 JPEG 文件，像程序那样打开。
fn jpeg_on_disk(dir: &Path, name: &str, bytes: &[u8]) -> (Source, Picture) {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    let src = Source::file(&path);
    let pic = Picture::load(&src).expect("能打开");
    (src, pic)
}

/// `dir` 里本程序放的壁纸文件。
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
    let d = codec::load_bytes(&fs::read(path).unwrap(), "x.png").expect("导出的是 PNG");
    d.frames[0].bmp.px[0]
}

// ---------- 能不能用原文件 ----------

#[test]
fn an_untouched_jpeg_png_or_bmp_file_is_used_as_it_is() {
    let dir = temp("original-yes");
    let (src, pic) = jpeg_on_disk(&dir, "a.jpg", ALIGNED);
    assert_eq!(original_file(&src, &pic, true), Some(dir.join("a.jpg")));

    // PNG、BMP 不记来源：没有 EXIF、没换算过色彩，就是文件里的像素
    for name in ["b.png", "c.BMP"] {
        let src = Source::file(dir.join(name));
        assert_eq!(
            original_file(&src, &solid(&[RED]), true),
            Some(dir.join(name)),
            "{name}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn anything_that_differs_from_the_file_on_disk_is_not_used_as_it_is() {
    let dir = temp("original-no");
    let (src, pic) = jpeg_on_disk(&dir, "a.jpg", ALIGNED);

    // 动过（撤销栈里有东西）
    assert_eq!(original_file(&src, &pic, false), None);
    // 转过：来源记着变换
    let turned = EditOp::RotateRight.apply_to(&pic);
    assert_eq!(original_file(&src, &turned, true), None);
    // 压缩包里的条目不是磁盘上的文件
    let entry = Source::Entry {
        archive: dir.join("pack.zip"),
        name: "a.png".into(),
    };
    assert_eq!(original_file(&entry, &solid(&[RED]), true), None);
    // 系统不直接认的格式
    for name in ["a.webp", "a.gif", "a.tif", "a.heic", "a.jxl", "a"] {
        let src = Source::file(dir.join(name));
        assert_eq!(original_file(&src, &solid(&[RED]), true), None, "{name}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_file_whose_pixels_were_turned_upright_or_converted_is_exported_instead() {
    let dir = temp("original-turned");
    // 带 EXIF 方向的 JPEG：画面是转正之后的，文件里的像素是横着的
    let (src, side) = jpeg_on_disk(&dir, "side.jpg", SIDEWAYS);
    assert_eq!(original_file(&src, &side, true), None);

    // 没有来源记录的 JPEG 无从核对
    let src = Source::file(dir.join("odd.jpg"));
    assert_eq!(original_file(&src, &solid(&[RED]), true), None);

    // 带 EXIF 的 PNG：像素可能已按方向转正过
    let mut d = Decoded::of(
        vec![codec::Frame {
            bmp: Bitmap::from_argb(2, 2, vec![RED; 4], true),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    );
    d.meta.exif = Some(vec![b'I', b'I', 42, 0]);
    let src = Source::file(dir.join("e.png"));
    assert_eq!(original_file(&src, &Picture::from_decoded(d), true), None);

    // 载入时换算过色彩的图：原文件里的颜色不是画面上的颜色
    let mut d = Decoded::of(
        vec![codec::Frame {
            bmp: Bitmap::from_argb(2, 2, vec![RED; 4], true),
            delay: Duration::ZERO,
        }],
        "TEST",
        None,
    );
    d.meta.converted_from = Some("Display P3".into());
    let src = Source::file(dir.join("p3.png"));
    assert_eq!(original_file(&src, &Picture::from_decoded(d), true), None);
    let _ = fs::remove_dir_all(&dir);
}

// ---------- 壁纸文件放哪 ----------

#[test]
fn the_wallpaper_is_kept_beside_the_config_or_in_the_temp_folder() {
    let config = Path::new("cfg").join("imago").join("config.toml");
    assert_eq!(keeping_place(Some(&config)), Path::new("cfg").join("imago"));
    assert_eq!(keeping_place(None), std::env::temp_dir());
}

// ---------- 备文件、交给系统、清理 ----------

#[test]
fn an_original_file_is_copied_byte_for_byte_and_handed_to_the_system() {
    let dir = temp("copy");
    let place = dir.join("keep");
    let (src, pic) = jpeg_on_disk(&dir, "a.jpg", ALIGNED);
    let original = original_file(&src, &pic, true).unwrap();

    let handed = RefCell::new(Vec::new());
    let set = |p: &Path| {
        handed.borrow_mut().push(p.to_path_buf());
        Ok(())
    };
    apply(&set, &place, Some(&original), &pic, 0).unwrap();

    let handed = handed.into_inner();
    assert_eq!(handed.len(), 1);
    let name = handed[0].file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.starts_with(PREFIX) && name.ends_with(".jpg"), "{name}");
    assert_eq!(handed[0].parent(), Some(place.as_path()));
    assert_eq!(fs::read(&handed[0]).unwrap(), ALIGNED, "原样的拷贝");
    assert_eq!(kept(&place), [name]);
    // 原文件原封不动
    assert_eq!(fs::read(&original).unwrap(), ALIGNED);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn what_is_shown_is_exported_as_a_png_of_the_frame_on_screen() {
    let dir = temp("export");
    let pic = solid(&[RED, BLUE]);

    let handed = RefCell::new(Vec::new());
    let set = |p: &Path| {
        handed.borrow_mut().push(p.to_path_buf());
        Ok(())
    };
    // 动画取正在显示的那一帧
    apply(&set, &dir, None, &pic, 1).unwrap();
    let handed = handed.into_inner();
    assert_eq!(handed.len(), 1);
    assert!(handed[0].extension().is_some_and(|e| e == "png"));
    assert_eq!(pixel_of_png(&handed[0]), BLUE);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_system_that_refuses_the_copy_gets_the_exported_png_instead() {
    let dir = temp("fallback");
    fs::write(dir.join("odd.bmp"), b"BM not really a bitmap").unwrap();
    let pic = solid(&[RED]);

    let tried = RefCell::new(Vec::new());
    let set = |p: &Path| {
        tried.borrow_mut().push(p.to_path_buf());
        if p.extension().is_some_and(|e| e == "png") {
            Ok(())
        } else {
            Err("系统没有接受这张图".to_string())
        }
    };
    apply(&set, &dir, Some(&dir.join("odd.bmp")), &pic, 0).unwrap();

    let tried = tried.into_inner();
    assert_eq!(tried.len(), 2, "先试拷贝，再试导出");
    assert!(tried[0].extension().is_some_and(|e| e == "bmp"));
    assert_ne!(tried[0], tried[1]);
    // 拒收的那份已经删了，留下的是被收下的
    assert_eq!(kept(&dir).len(), 1);
    assert_eq!(pixel_of_png(&tried[1]), RED);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_original_that_cannot_be_copied_is_replaced_by_the_picture_on_screen() {
    let dir = temp("vanished");
    let pic = solid(&[BLUE]);
    let handed = RefCell::new(Vec::new());
    let set = |p: &Path| {
        handed.borrow_mut().push(p.to_path_buf());
        Ok(())
    };
    // 原文件刚被删了
    apply(&set, &dir, Some(&dir.join("gone.png")), &pic, 0).unwrap();
    let handed = handed.into_inner();
    assert_eq!(handed.len(), 1, "拷不了的那一路不用交给系统");
    assert_eq!(pixel_of_png(&handed[0]), BLUE);
    assert_eq!(kept(&dir).len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_failure_reports_the_systems_reason_and_leaves_nothing_behind() {
    let dir = temp("refused");
    let pic = solid(&[RED]);
    fs::write(dir.join("mine.png"), b"x").unwrap();
    let set = |_: &Path| Err("没有桌面".to_string());
    let err = apply(&set, &dir, None, &pic, 0).unwrap_err();
    assert_eq!(err, "没有桌面");
    assert!(kept(&dir).is_empty());
    assert!(dir.join("mine.png").exists(), "别的文件不动");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_previous_wallpaper_files_are_cleared_but_nothing_else() {
    let dir = temp("tidy");
    for name in [
        "imago-wallpaper-1.png",
        "imago-wallpaper-2.jpg",
        "config.toml",
        "imago-state.toml",
        "wallpaper-of-mine.png",
        "photo.jpg",
    ] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    apply(&|_: &Path| Ok(()), &dir, None, &solid(&[RED]), 0).unwrap();

    let names = kept(&dir);
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(!names.contains(&"imago-wallpaper-1.png".to_string()));
    for stays in [
        "config.toml",
        "imago-state.toml",
        "wallpaper-of-mine.png",
        "photo.jpg",
    ] {
        assert!(dir.join(stays).exists(), "{stays}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_keeping_place_is_created_when_it_is_not_there_yet() {
    let dir = temp("mkdir");
    let place = dir.join("a").join("b");
    apply(&|_: &Path| Ok(()), &place, None, &solid(&[RED]), 0).unwrap();
    assert_eq!(kept(&place).len(), 1);

    // 建不出来（那一级是个文件）：说明原因，不 panic
    let blocked = dir.join("a").join("b").join(&kept(&place)[0]).join("c");
    let err = apply(&|_: &Path| Ok(()), &blocked, None, &solid(&[RED]), 0).unwrap_err();
    assert!(err.contains("无法创建文件夹"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}
