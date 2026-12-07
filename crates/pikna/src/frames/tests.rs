use std::time::Duration;

use pikna_raster::Bitmap;

use super::*;
use crate::codec::{self, Decoded};
use crate::i18n::{with_lang, Lang};

/// 一个随手建的临时文件夹，用完（包括测试失败时）自己删掉。
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pikna-frames-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建临时文件夹");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 4×3 的不透明一帧：底色是 `color`，右下角一点换成另一种颜色，免得整帧一个颜色看不出错位。
fn frame(color: u32) -> codec::Frame {
    let mut px = vec![0xFF00_0000 | color; 12];
    px[11] = 0xFF00_0000 | !color;
    codec::Frame {
        bmp: Bitmap::from_argb(4, 3, px, true),
        delay: Duration::from_millis(40),
    }
}

fn animation(colors: &[u32]) -> Picture {
    let frames = colors.iter().map(|&c| frame(c)).collect();
    Picture::from_decoded(Decoded::of(frames, "GIF", None))
}

/// 文件夹里的文件名，排好序。
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("读文件夹")
        .map(|e| {
            e.expect("读条目")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn frame_numbers_start_at_one_and_pad_to_the_last_frame() {
    assert_eq!(file_name("cat", 0, 9, "png"), "cat-1.png");
    assert_eq!(file_name("cat", 8, 9, "png"), "cat-9.png");
    assert_eq!(file_name("cat", 0, 12, "png"), "cat-01.png");
    assert_eq!(file_name("cat", 7, 12, "png"), "cat-08.png");
    assert_eq!(file_name("cat", 0, 100, "png"), "cat-001.png");
    assert_eq!(file_name("cat", 99, 100, "png"), "cat-100.png");
    // 补的位数只由总帧数定：排序时 2 不会跑到 10 后面
    let mut sorted: Vec<String> = (0..12).map(|i| file_name("cat", i, 12, "png")).collect();
    let in_order = sorted.clone();
    sorted.sort();
    assert_eq!(sorted, in_order);
    // 没有帧的动画不存在，但也别算出 0 位来
    assert_eq!(file_name("cat", 0, 0, "png"), "cat-1.png");
}

#[test]
fn the_folder_is_named_after_the_picture_and_never_reuses_a_name() {
    assert_eq!(folder_name("cat"), "cat-frames");
    let dir = Scratch::new("names");
    let first = make_folder(&dir.0, "cat").expect("第一个");
    assert_eq!(first, dir.0.join("cat-frames"));
    let second = make_folder(&dir.0, "cat").expect("第二个");
    assert_eq!(second, dir.0.join("cat-frames (2)"));
    // 同名的是个文件也一样要让开
    fs::write(dir.0.join("cat-frames (3)"), b"x").expect("占名字");
    let fourth = make_folder(&dir.0, "cat").expect("第四个");
    assert_eq!(fourth, dir.0.join("cat-frames (4)"));
    // 上一级还不存在：一并建出来
    let deep = make_folder(&dir.0.join("a").join("b"), "cat").expect("深处");
    assert_eq!(deep, dir.0.join("a").join("b").join("cat-frames"));
}

#[test]
fn every_frame_becomes_its_own_png_that_reads_back_unchanged() {
    let dir = Scratch::new("png");
    let colors = [0x0000FF, 0x00FF00, 0xFF0000];
    let pic = animation(&colors);
    let done = export(&pic, &dir.0, "cat", Format::Png, &Options::default()).expect("导出");
    assert_eq!(done.dir, dir.0.join("cat-frames"));
    assert_eq!(done.count, 3);
    assert_eq!(names(&done.dir), ["cat-1.png", "cat-2.png", "cat-3.png"]);
    let sizes: u64 = names(&done.dir)
        .iter()
        .map(|n| fs::metadata(done.dir.join(n)).expect("文件信息").len())
        .sum();
    assert_eq!(done.bytes, sizes, "字节数就是各文件大小的总和");
    for (index, color) in colors.iter().enumerate() {
        let back = codec::load(&done.dir.join(file_name("cat", index, 3, "png"))).expect("读回来");
        assert_eq!(back.frames.len(), 1, "一个文件一帧");
        assert_eq!(
            back.frames[0].bmp.px,
            frame(*color).bmp.px,
            "第 {} 帧",
            index + 1
        );
    }
}

#[test]
fn a_taken_folder_name_is_left_alone() {
    let dir = Scratch::new("taken");
    let old = dir.0.join("cat-frames");
    fs::create_dir_all(&old).expect("旧文件夹");
    fs::write(old.join("cat-1.png"), b"old").expect("旧文件");
    let done = export(
        &animation(&[0x112233, 0x445566]),
        &dir.0,
        "cat",
        Format::Png,
        &Options::default(),
    )
    .expect("导出");
    assert_eq!(done.dir, dir.0.join("cat-frames (2)"));
    assert_eq!(fs::read(old.join("cat-1.png")).expect("旧文件还在"), b"old");
    assert_eq!(names(&old), ["cat-1.png"], "旧文件夹里没有多出东西");
    assert_eq!(names(&done.dir), ["cat-1.png", "cat-2.png"]);
}

#[test]
fn the_other_still_formats_work_too() {
    let dir = Scratch::new("jpeg");
    let pic = animation(&[0x808080, 0x909090]);
    let done = export(&pic, &dir.0, "cat", Format::Jpeg, &Options::default()).expect("导出");
    assert_eq!(names(&done.dir), ["cat-1.jpg", "cat-2.jpg"]);
    let back = codec::load(&done.dir.join("cat-2.jpg")).expect("读回来");
    assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (4, 3));
}

#[cfg(feature = "gif")]
#[test]
fn choosing_gif_still_writes_one_frame_per_file() {
    let dir = Scratch::new("gif");
    let pic = animation(&[0x0000FF, 0x00FF00, 0xFF0000]);
    let done = export(&pic, &dir.0, "cat", Format::Gif, &Options::default()).expect("导出");
    assert_eq!(names(&done.dir), ["cat-1.gif", "cat-2.gif", "cat-3.gif"]);
    for name in names(&done.dir) {
        let back = codec::load(&done.dir.join(&name)).expect("读回来");
        assert_eq!(back.frames.len(), 1, "{name} 不该又是一整段动画");
    }
}

#[test]
fn a_frame_that_cannot_be_written_says_where_it_stopped_and_keeps_the_rest() {
    let dir = Scratch::new("stopped");
    let mut frames = vec![frame(0x0000FF), frame(0x00FF00)];
    // JPEG 最大 65535 像素宽：第 2 帧存不下
    frames[1].bmp = Bitmap::from_argb(65536, 1, vec![0xFF00_FF00; 65536], true);
    let pic = Picture::from_decoded(Decoded::of(frames, "GIF", None));
    let why = export(&pic, &dir.0, "cat", Format::Jpeg, &Options::default()).unwrap_err();
    assert!(why.contains("第 2 帧没存成"), "{why}");
    assert!(why.contains("前 1 帧已写在"), "{why}");
    assert!(why.contains("cat-frames"), "{why}");
    assert_eq!(names(&dir.0.join("cat-frames")), ["cat-1.jpg"]);
}

#[test]
fn a_parent_that_is_a_file_is_reported_before_anything_is_written() {
    let dir = Scratch::new("parent");
    let blocker = dir.0.join("in-the-way");
    fs::write(&blocker, b"x").expect("挡路的文件");
    let why = export(
        &animation(&[0x010203, 0x040506]),
        &blocker,
        "cat",
        Format::Png,
        &Options::default(),
    )
    .unwrap_err();
    assert!(why.contains("无法在"), "{why}");
    assert!(why.contains("in-the-way"), "{why}");
    assert_eq!(names(&dir.0), ["in-the-way"]);
}

#[test]
fn the_summary_names_the_folder_and_the_format() {
    let done = Exported {
        dir: PathBuf::from("pics").join("cat-frames (2)"),
        count: 12,
        bytes: 1,
        note: None,
    };
    assert_eq!(
        done.summary(Format::Png),
        "已把 12 帧导出到“cat-frames (2)”（PNG）"
    );
    assert_eq!(
        done.summary(Format::Jpeg),
        "已把 12 帧导出到“cat-frames (2)”（JPG）"
    );
    let trimmed = Exported {
        note: Some("动画过大，仅载入前 12 帧".to_string()),
        ..done
    };
    assert_eq!(
        trimmed.summary(Format::Png),
        "已把 12 帧导出到“cat-frames (2)”（PNG） · 动画过大，仅载入前 12 帧"
    );
}

#[test]
fn the_results_read_in_english_with_the_right_plural() {
    with_lang(Lang::En, || {
        let done = |count| Exported {
            dir: PathBuf::from("pics").join("cat-frames"),
            count,
            bytes: 1,
            note: None,
        };
        assert_eq!(
            done(1).summary(Format::Png),
            "Exported 1 frame to “cat-frames” (PNG)"
        );
        assert_eq!(
            done(12).summary(Format::Jpeg),
            "Exported 12 frames to “cat-frames” (JPG)"
        );

        // 停在第几帧、前面写成了几帧：一帧与几帧的说法不同
        let stopped_at = |good: usize| {
            let dir = Scratch::new(&format!("english-{good}"));
            let mut frames: Vec<_> = (0..=good).map(|i| frame(0x01 << i)).collect();
            // JPEG 最大 65535 像素宽：最后一帧存不下
            frames[good].bmp = Bitmap::from_argb(65536, 1, vec![0xFF00_FF00; 65536], true);
            let pic = Picture::from_decoded(Decoded::of(frames, "GIF", None));
            export(&pic, &dir.0, "cat", Format::Jpeg, &Options::default()).unwrap_err()
        };
        let one = stopped_at(1);
        assert!(one.starts_with("Frame 2 was not saved: "), "{one}");
        assert!(one.contains("(1 earlier frame was saved in "), "{one}");
        let two = stopped_at(2);
        assert!(two.starts_with("Frame 3 was not saved: "), "{two}");
        assert!(two.contains("(2 earlier frames were saved in "), "{two}");
        assert!(two.contains("cat-frames"), "{two}");

        // 父目录是个文件：说明在哪里建不了
        let dir = Scratch::new("english-parent");
        let blocker = dir.0.join("in-the-way");
        fs::write(&blocker, b"x").expect("挡路的文件");
        let why = export(
            &animation(&[0x010203, 0x040506]),
            &blocker,
            "cat",
            Format::Png,
            &Options::default(),
        )
        .unwrap_err();
        assert!(why.starts_with("Cannot create a folder in "), "{why}");
    });
}

#[test]
fn an_animation_that_was_cut_short_when_loaded_says_so_in_the_result() {
    let dir = Scratch::new("note");
    let frames = vec![frame(0x0000FF), frame(0x00FF00)];
    let note = "动画过大，仅载入前 2 帧".to_string();
    let pic = Picture::from_decoded(Decoded::of(frames, "GIF", Some(note.clone())));
    let done = export(&pic, &dir.0, "cat", Format::Png, &Options::default()).expect("导出");
    assert_eq!(done.count, 2, "导出的是载入了的那些帧");
    assert_eq!(done.note.as_deref(), Some(note.as_str()));
    // 没有附注的动画，结果里也没有
    let whole = export(
        &animation(&[0x010101, 0x020202]),
        &dir.0,
        "dog",
        Format::Png,
        &Options::default(),
    )
    .expect("导出");
    assert_eq!(whole.note, None);
}
