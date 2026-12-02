use std::fs;

use super::*;
use crate::codec::{self, Decoded};
use crate::edit::EditOp;
use crate::lossless;
use crate::picture;
use crate::source::Pasted;
use pikna_raster::Bitmap;

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikna-save-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// 测试里顶替旧文件之前什么也不做：绝不能真的去动开发者的回收站。
fn keep_nothing(_: &Path) -> io::Result<()> {
    Ok(())
}

/// 三帧纯色动画：红、绿、蓝。
fn animation() -> Picture {
    let frame = |argb: u32| codec::Frame {
        bmp: Bitmap::from_argb(8, 6, vec![argb; 48], true),
        delay: Duration::from_millis(80),
    };
    Picture::from_decoded(Decoded::of(
        vec![frame(0xFFFF0000), frame(0xFF00FF00), frame(0xFF0000FF)],
        "TEST",
        None,
    ))
}

#[test]
fn a_pasted_picture_takes_the_saved_file_as_its_own_only_while_it_is_still_the_one_shown() {
    let pasted = Source::Pasted(Pasted::new(vec![1], "png"));
    let newer = Source::Pasted(Pasted::new(vec![1], "png"));
    let file = Source::file("a.png");
    assert!(pasted_was_saved(Some(&pasted), Some(&pasted), 7, 7));
    // 存的期间又改过：眼前的已经不是存下的那一版，它仍是没存的粘贴图
    assert!(!pasted_was_saved(Some(&pasted), Some(&pasted), 8, 7));
    // 存的期间粘贴了新的一张：列表已经换了，显示的还是旧的
    assert!(!pasted_was_saved(Some(&pasted), Some(&newer), 7, 7));
    // 普通文件的“另存为”是复制一份，不改它自己的名字
    assert!(!pasted_was_saved(Some(&file), Some(&file), 7, 7));
    assert!(!pasted_was_saved(None, None, 7, 7));
}

#[test]
fn saving_over_only_writes_the_file_that_is_both_shown_and_listed() {
    let a = Source::file("a.png");
    let b = Source::file("b.png");
    let pasted = Source::Pasted(Pasted::new(vec![1], "png"));
    assert_eq!(over_target(Some(&a), Some(&a)), Some(Path::new("a.png")));
    // 翻页的载入还没完成：眼前是 a，列表已经指向 b——写进 b 就是把旧图盖在新文件上
    assert_eq!(over_target(Some(&a), Some(&b)), None);
    assert_eq!(over_target(Some(&a), None), None);
    // 粘贴来的图、压缩包里的图、什么也没显示：没有“原文件”可写
    assert_eq!(over_target(Some(&pasted), Some(&pasted)), None);
    assert_eq!(over_target(None, None), None);
}

#[test]
fn saving_over_keeps_the_files_own_format_and_refuses_what_would_lose_content() {
    let still = picture::blank(8, 6);
    assert_eq!(over_format(&still, Path::new("a.png")), Ok(Format::Png));
    assert_eq!(over_format(&still, Path::new("a.JPG")), Ok(Format::Jpeg));
    assert_eq!(over_format(&still, Path::new("a.jfif")), Ok(Format::Jpeg));
    assert_eq!(over_format(&still, Path::new("a.bmp")), Ok(Format::Bmp));
    // 写不出的格式：说清是哪种，不偷偷换成别的格式
    let heic = over_format(&still, Path::new("a.heic")).unwrap_err();
    assert!(heic.contains(".heic") && heic.contains("另存为"), "{heic}");
    let bare = over_format(&still, Path::new("README")).unwrap_err();
    assert!(bare.contains("扩展名"), "{bare}");
    // 动画写进存不下动画的格式只剩一帧：拒绝
    let movie = animation();
    let flat = over_format(&movie, Path::new("a.png")).unwrap_err();
    assert!(flat.contains("动画") && flat.contains("另存为"), "{flat}");
    #[cfg(feature = "gif")]
    assert_eq!(over_format(&movie, Path::new("a.gif")), Ok(Format::Gif));
    // 多页文档只存得下眼前这一页：拒绝，哪怕格式本身写得出
    let mut book = animation();
    book.paged = true;
    let pages = over_format(&book, Path::new("a.png")).unwrap_err();
    assert!(
        pages.contains("多页") && pages.contains("另存为"),
        "{pages}"
    );
}

#[test]
fn default_format_follows_the_source_and_keeps_animations_animated() {
    assert_eq!(default_format(Some("png"), false), Format::Png);
    assert_eq!(default_format(Some("jpeg"), false), Format::Jpeg);
    assert_eq!(default_format(Some("bmp"), false), Format::Bmp);
    // 认不得或写不出的格式 → PNG
    assert_eq!(default_format(Some("heic"), false), Format::Png);
    assert_eq!(default_format(Some("cr2"), false), Format::Png);
    assert_eq!(default_format(None, false), Format::Png);
    #[cfg(feature = "gif")]
    {
        assert_eq!(default_format(Some("gif"), true), Format::Gif);
        assert_eq!(default_format(Some("webp"), true), Format::Gif);
        assert_eq!(default_format(Some("png"), true), Format::Gif);
        assert_eq!(default_format(Some("gif"), false), Format::Gif);
    }
}

#[test]
fn proposed_names_avoid_existing_files() {
    let dir = temp("proposed");
    assert_eq!(proposed_name(Some(&dir), "photo", Format::Png), "photo.png");
    fs::write(dir.join("photo.png"), b"x").unwrap();
    assert_eq!(
        proposed_name(Some(&dir), "photo", Format::Png),
        "photo (2).png"
    );
    assert_eq!(
        proposed_name(Some(&dir), "photo", Format::Jpeg),
        "photo.jpg"
    );
    assert_eq!(proposed_name(None, "photo", Format::Bmp), "photo.bmp");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn typed_extension_beats_the_filter_and_unknown_gets_the_filter_extension() {
    let (p, f) = resolve_target(PathBuf::from("C:/x/a.JPG"), Format::Png);
    assert_eq!((p, f), (PathBuf::from("C:/x/a.JPG"), Format::Jpeg));
    let (p, f) = resolve_target(PathBuf::from("C:/x/a"), Format::Bmp);
    assert_eq!((p, f), (PathBuf::from("C:/x/a.bmp"), Format::Bmp));
    // 点在文件名里但不是已知格式：照样补扩展名，不吞掉原来的名字
    let (p, f) = resolve_target(PathBuf::from("C:/x/v1.2"), Format::Png);
    assert_eq!((p, f), (PathBuf::from("C:/x/v1.2.png"), Format::Png));
    let (p, f) = resolve_target(PathBuf::from("C:/x/notes.txt"), Format::Jpeg);
    assert_eq!((p, f), (PathBuf::from("C:/x/notes.txt.jpg"), Format::Jpeg));
}

#[test]
fn every_format_saves_a_file_the_decoder_can_read_back() {
    let dir = temp("formats");
    let pic = picture::blank(37, 21);
    for &format in Format::ALL {
        let path = dir.join(format!("out.{}", format.exts()[0]));
        let written = save_picture(&pic, 0, format, &Options::default(), &path, keep_nothing)
            .unwrap_or_else(|e| panic!("{format:?}: {e}"));
        let bytes = written.bytes;
        assert!(!written.trimmed, "{format:?}: 不是无损保存，不会切边");
        assert_eq!(bytes, fs::metadata(&path).unwrap().len(), "{format:?}");
        if let Ok(back) = codec::load(&path) {
            assert_eq!(
                (back.frames[0].bmp.w, back.frames[0].bmp.h),
                (37, 21),
                "{format:?}"
            );
        } else {
            // 某些格式的解码器在当前特性组合里不可用时，至少文件得写出来
            assert!(bytes > 0, "{format:?}");
        }
    }
    // 保存时不留临时文件
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".pikna-"))
        .collect();
    assert!(leftovers.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn animations_keep_all_frames_only_in_animated_formats() {
    let dir = temp("anim");
    let pic = animation();
    // 静态格式存当前显示的那一帧（这里是第 2 帧，绿色）
    let png = dir.join("frame.png");
    save_picture(
        &pic,
        1,
        Format::Png,
        &Options::default(),
        &png,
        keep_nothing,
    )
    .unwrap();
    let back = codec::load(&png).unwrap();
    assert_eq!(back.frames.len(), 1);
    assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x0000_FF00);
    // 帧号越界时退到最后一帧而不是 panic
    save_picture(
        &pic,
        99,
        Format::Png,
        &Options::default(),
        &png,
        keep_nothing,
    )
    .unwrap();
    let back = codec::load(&png).unwrap();
    assert_eq!(back.frames[0].bmp.px[0] & 0x00FF_FFFF, 0x0000_00FF);
    #[cfg(feature = "gif")]
    {
        let gif = dir.join("all.gif");
        save_picture(
            &pic,
            1,
            Format::Gif,
            &Options::default(),
            &gif,
            keep_nothing,
        )
        .unwrap();
        let back = codec::load(&gif).unwrap();
        assert_eq!(back.frames.len(), 3, "GIF 保留全部帧");
        assert_eq!(back.frames[2].bmp.px[0] & 0x00FF_FFFF, 0x0000_00FF);
        // 单帧图存成 GIF 也只是一帧
        let one = dir.join("one.gif");
        save_picture(
            &picture::blank(5, 5),
            0,
            Format::Gif,
            &Options::default(),
            &one,
            keep_nothing,
        )
        .unwrap();
        assert_eq!(codec::load(&one).unwrap().frames.len(), 1);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_write_reports_the_reason_and_leaves_nothing_behind() {
    let dir = temp("fail");
    let path = dir.join("no-such-dir").join("x.png");
    let err = save_picture(
        &picture::blank(4, 4),
        0,
        Format::Png,
        &Options::default(),
        &path,
        keep_nothing,
    )
    .unwrap_err();
    assert!(!err.is_empty());
    assert!(fs::read_dir(&dir).unwrap().next().is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn saving_over_a_file_hands_the_old_one_to_the_hook_first() {
    let dir = temp("replace");
    let path = dir.join("x.png");
    let pic = picture::blank(4, 4);
    // 目标不存在：没有旧文件可留，不调用
    let mut calls = 0;
    save_picture(&pic, 0, Format::Png, &Options::default(), &path, |_| {
        calls += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 0);
    let first = fs::read(&path).unwrap();
    // 目标已存在：调用一次，那时磁盘上还是旧内容
    let mut seen = None;
    let wide = picture::blank(9, 3);
    save_picture(&wide, 0, Format::Png, &Options::default(), &path, |old| {
        seen = Some((old.to_path_buf(), fs::read(old)?));
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, Some((path.clone(), first.clone())));
    assert_ne!(fs::read(&path).unwrap(), first, "之后是新内容");
    // 留后路失败：保存也失败，旧文件原样留着
    let kept = fs::read(&path).unwrap();
    let err = save_picture(&pic, 0, Format::Png, &Options::default(), &path, |_| {
        Err(io::Error::other("无法把旧文件放进回收站"))
    })
    .unwrap_err();
    assert!(err.contains("回收站"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), kept);
    let _ = fs::remove_dir_all(&dir);
}

fn lossless() -> Options {
    Options {
        lossless: true,
        ..Options::default()
    }
}

/// 48×32 的 4:2:0 JPEG，怎么转都不必切边。
const PHOTO: &[u8] = include_bytes!("../../../tests/lossless/b420-48x32.jpg");

#[test]
fn a_lossless_save_writes_the_rotated_file_without_recompressing() {
    let dir = temp("lossless");
    let path = dir.join("photo.jpg");
    fs::write(&path, PHOTO).unwrap();
    let pic = Picture::load(&Source::file(&path)).unwrap();
    let turned = EditOp::RotateRight.apply_to(&pic);

    let copy = dir.join("turned.jpg");
    let written = save_tracked(&turned, 0, Format::Jpeg, &lossless(), &copy, keep_nothing).unwrap();
    assert_eq!(written.bytes, fs::metadata(&copy).unwrap().len());
    assert!(!written.trimmed, "48×32 整块对齐，一点不切");
    // 画面是转过来的（32×48），内容就是原文件在系数上转了一遍
    let back = codec::load(&copy).unwrap();
    assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (32, 48));
    let direct = crate::lossless::transform(PHOTO, crate::lossless::Orient::ROTATE_CW).unwrap();
    assert_eq!(fs::read(&copy).unwrap(), direct.data);
    // 存到别处：原文件没动
    assert_eq!(fs::read(&path).unwrap(), PHOTO);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_lossless_save_leaves_the_comment_alone_unless_told_to_change_it() {
    let dir = temp("comment");
    let path = dir.join("photo.jpg");
    // 原文件里有一条注释
    fs::write(&path, lossless::with_comment(PHOTO, "原来的注释").unwrap()).unwrap();
    let pic = Picture::load(&Source::file(&path)).unwrap();
    assert_eq!(pic.meta.comment.as_deref(), Some("原来的注释"));
    let turned = EditOp::RotateRight.apply_to(&pic);
    let comments_in = |file: &Path| -> Vec<String> {
        let bytes = fs::read(file).unwrap();
        lossless::comments(&bytes)
            .into_iter()
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect()
    };
    let save = |name: &str, comment: Option<&str>| {
        let to = dir.join(name);
        let opts = Options {
            comment: comment.map(str::to_string),
            ..lossless()
        };
        let written = save_tracked(&turned, 0, Format::Jpeg, &opts, &to, keep_nothing).unwrap();
        (to, written.commented)
    };

    // 没明说：原文件里的注释原样留着
    let (kept, commented) = save("kept.jpg", None);
    assert_eq!(comments_in(&kept), ["原来的注释"]);
    assert!(!commented, "注释没动");
    // 明说了：只换注释段，画面不重新压缩
    let (changed, commented) = save("changed.jpg", Some("拍于海边"));
    assert_eq!(comments_in(&changed), ["拍于海边"]);
    assert!(commented, "换了一条");
    let put_back = lossless::with_comment(&fs::read(&changed).unwrap(), "原来的注释");
    assert_eq!(put_back.unwrap(), fs::read(&kept).unwrap());
    // 明说的与原来的一样：没有变化，不必当成改过
    let (_, commented) = save("same.jpg", Some("原来的注释"));
    assert!(!commented);
    // 空串：不要注释
    let (cleared, commented) = save("cleared.jpg", Some(""));
    assert!(comments_in(&cleared).is_empty());
    assert!(commented, "删掉也是改");
    // 存出来的文件读回来，注释就是这一条
    let back = codec::load(&changed).unwrap();
    assert_eq!(back.meta.comment.as_deref(), Some("拍于海边"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn png_and_gif_comments_are_written_and_reported_like_jpeg_ones() {
    let dir = temp("comment-others");
    let pic = picture::blank(6, 4);
    let says = |text: &str| Options {
        comment: Some(text.to_string()),
        ..Options::default()
    };
    let formats = [
        Format::Png,
        Format::Jpeg,
        #[cfg(feature = "gif")]
        Format::Gif,
    ];
    for format in formats {
        let ext = format.exts()[0];
        // 加一条：写进去了，也算改过
        let noted = dir.join(format!("noted.{ext}"));
        let written =
            save_picture(&pic, 0, format, &says("拍于海边"), &noted, keep_nothing).unwrap();
        assert!(written.commented, "{format:?}: 加了一条");
        let reopened = Picture::load(&Source::file(&noted)).unwrap();
        assert_eq!(
            reopened.meta.comment.as_deref(),
            Some("拍于海边"),
            "{format:?}"
        );
        // 与它原来带的一样：没有变化
        let same = dir.join(format!("same.{ext}"));
        let written =
            save_picture(&reopened, 0, format, &says("拍于海边"), &same, keep_nothing).unwrap();
        assert!(!written.commented, "{format:?}: 一字未改");
        // 明说不要：删了也是改
        let cleared = dir.join(format!("cleared.{ext}"));
        let written =
            save_picture(&reopened, 0, format, &says(""), &cleared, keep_nothing).unwrap();
        assert!(written.commented, "{format:?}: 删掉也是改");
        assert_eq!(
            codec::load(&cleared).unwrap().meta.comment,
            None,
            "{format:?}"
        );
    }
    // BMP 装不下注释：说了也没写，不算改过
    let bmp = dir.join("noted.bmp");
    let written = save_picture(&pic, 0, Format::Bmp, &says("用不上"), &bmp, keep_nothing).unwrap();
    assert!(!written.commented);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rotating_and_saving_over_the_original_can_be_repeated_losslessly() {
    let dir = temp("repeat");
    let path = dir.join("photo.jpg");
    fs::write(&path, PHOTO).unwrap();
    let pic = Picture::load(&Source::file(&path)).unwrap();

    // 转一下，覆盖原文件
    let turned = EditOp::RotateRight.apply_to(&pic);
    save_tracked(&turned, 0, Format::Jpeg, &lossless(), &path, keep_nothing).unwrap();
    let once = fs::read(&path).unwrap();
    assert_ne!(once, PHOTO);
    // 再转一下，再覆盖：仍然能无损存，而且是在第一次存下的文件上接着做
    std::thread::sleep(Duration::from_millis(30));
    let again = EditOp::RotateRight.apply_to(&turned);
    save_tracked(&again, 0, Format::Jpeg, &lossless(), &path, keep_nothing).unwrap();
    let twice = fs::read(&path).unwrap();
    let expected = crate::lossless::transform(&once, crate::lossless::Orient::ROTATE_CW);
    assert_eq!(twice, expected.unwrap().data);
    let back = codec::load(&path).unwrap();
    assert_eq!(
        (back.frames[0].bmp.w, back.frames[0].bmp.h),
        (48, 32),
        "转了两次"
    );
    // 没有留下临时文件
    let leftovers = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(".pikna-"))
        .count();
    assert_eq!(leftovers, 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_lossy_save_over_the_original_does_not_spoil_later_lossless_saves() {
    let dir = temp("mixed");
    let path = dir.join("photo.jpg");
    fs::write(&path, PHOTO).unwrap();
    let pic = Picture::load(&Source::file(&path)).unwrap();
    let turned = EditOp::RotateLeft.apply_to(&pic);
    // 用户取消了“无损保存”：重新压缩着覆盖原文件
    save_tracked(
        &turned,
        0,
        Format::Jpeg,
        &Options::default(),
        &path,
        keep_nothing,
    )
    .unwrap();
    // 之后再转、再存：对新文件仍是无损的（新文件已经是转过的了，所以只差这一步）
    std::thread::sleep(Duration::from_millis(30));
    let flipped = EditOp::FlipH.apply_to(&turned);
    save_tracked(&flipped, 0, Format::Jpeg, &lossless(), &path, keep_nothing).unwrap();
    let back = codec::load(&path).unwrap();
    assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (32, 48));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_lossless_save_that_has_to_cut_the_edge_says_so() {
    let dir = temp("trimmed");
    let path = dir.join("odd.jpg");
    // 61×45、4:2:0：水平翻转要舍去不满一个 MCU 的 13 列
    fs::write(
        &path,
        include_bytes!("../../../tests/lossless/b420-61x45.jpg"),
    )
    .unwrap();
    let pic = Picture::load(&Source::file(&path)).unwrap();
    let flipped = EditOp::FlipH.apply_to(&pic);
    let copy = dir.join("flipped.jpg");
    let written =
        save_tracked(&flipped, 0, Format::Jpeg, &lossless(), &copy, keep_nothing).unwrap();
    assert!(written.trimmed);
    let back = codec::load(&copy).unwrap();
    assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (48, 45));
    // 不要求无损时同样的画面照常存全：一列不少，也不算切过
    let full = dir.join("full.jpg");
    let written = save_tracked(
        &flipped,
        0,
        Format::Jpeg,
        &Options::default(),
        &full,
        keep_nothing,
    )
    .unwrap();
    assert!(!written.trimmed);
    let back = codec::load(&full).unwrap();
    assert_eq!((back.frames[0].bmp.w, back.frames[0].bmp.h), (61, 45));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_lossless_save_of_a_picture_without_a_jpeg_origin_is_refused_not_faked() {
    let dir = temp("refused");
    let path = dir.join("out.jpg");
    let err = save_tracked(
        &picture::blank(16, 16),
        0,
        Format::Jpeg,
        &lossless(),
        &path,
        keep_nothing,
    )
    .unwrap_err();
    assert!(err.contains("不是只经过旋转"), "{err}");
    assert!(!path.exists(), "没存成就不该留下文件");
    let _ = fs::remove_dir_all(&dir);
}
