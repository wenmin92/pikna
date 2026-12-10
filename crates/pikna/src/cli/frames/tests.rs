use std::ffi::OsString;

use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn job(list: &[&str]) -> Job {
    match parse(&args(list)).expect("能解析") {
        Command::Frames(job) => job,
        other => panic!("不是 frames：{other:?}"),
    }
}

fn usage_error(list: &[&str]) -> String {
    match parse(&args(list)) {
        Err(why) => why,
        Ok(command) => panic!("该报用法错，却解析出了 {command:?}"),
    }
}

#[test]
fn the_defaults_are_png_at_quality_90_beside_the_input() {
    assert_eq!(
        job(&["spinner.gif"]),
        Job {
            inputs: args(&["spinner.gif"]),
            format: Format::Png,
            quality: 90,
            webp_lossless: true,
            output: None,
        }
    );
}

#[test]
fn options_go_before_or_after_the_inputs_in_either_spelling() {
    let parsed = job(&["-o", "out", "a.gif", "--format=jpg", "-q", "80", "b.gif"]);
    assert_eq!(parsed.inputs, args(&["a.gif", "b.gif"]));
    assert_eq!(parsed.format, Format::Jpeg);
    assert_eq!(parsed.quality, 80);
    assert_eq!(parsed.output, Some(PathBuf::from("out")));
    let long = job(&["a.gif", "--output=x", "--quality", "5"]);
    assert_eq!((long.quality, long.output), (5, Some(PathBuf::from("x"))));
    // 路径本身以 - 开头：写在单独的 -- 之后
    let dashed = job(&["--", "-odd.gif"]);
    assert_eq!(dashed.inputs, args(&["-odd.gif"]));
    // WebP 默认无损，显式给了 --webp-lossy 才是有损
    assert!(job(&["a.gif"]).webp_lossless);
    assert!(!job(&["a.gif", "--webp-lossy"]).webp_lossless);
}

#[test]
fn a_wrong_command_line_says_what_is_wrong() {
    assert!(usage_error(&[]).contains("没有指定"));
    assert!(usage_error(&["--bogus", "a.gif"]).contains("不认识的选项“--bogus”"));
    let format = usage_error(&["a.gif", "-f", "xyz"]);
    assert!(
        format.contains("不认识的格式“xyz”") && format.contains("png"),
        "{format}"
    );
    assert!(usage_error(&["a.gif", "-q", "0"]).contains("-q"));
    assert!(usage_error(&["a.gif", "-q", "101"]).contains("-q"));
    assert!(usage_error(&["a.gif", "-o"]).contains("-o"));
    assert!(matches!(parse(&args(&["--help"])), Ok(Command::Help)));
}

#[test]
fn in_english_a_wrong_command_line_says_what_is_wrong_in_english() {
    with_lang(Lang::En, || {
        let none = usage_error(&[]);
        assert!(
            none.starts_with("frames: no animations given to export"),
            "{none}"
        );
        assert!(usage_error(&["--bogus", "a.gif"]).contains("unknown option “--bogus”"));
        let format = usage_error(&["a.gif", "-f", "xyz"]);
        assert!(
            format.contains("unknown format “xyz”") && format.contains("png"),
            "{format}"
        );
        for why in [&none, &format] {
            assert!(!has_cjk(why), "{why}");
        }
        assert!(usage_error(&["a.gif", "-q", "0"]).contains("is out of range"));
    });
}

#[cfg(feature = "gif")]
mod on_disk {
    use std::fs;
    use std::time::Duration;

    use pikna_raster::Bitmap;

    use super::*;
    use crate::codec;
    use crate::encode::{self, Frame};

    /// 一个随手建的临时文件夹，用完（包括测试失败时）自己删掉。
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pikna-cli-frames-{tag}-{}", std::process::id()));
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

    /// 三帧、各是一种纯色的 GIF。
    fn write_gif(path: &Path) {
        let bitmaps: Vec<Bitmap> = [0xFFFF0000u32, 0xFF00FF00, 0xFF0000FF]
            .iter()
            .map(|&color| Bitmap::from_argb(6, 4, vec![color; 24], true))
            .collect();
        let frames: Vec<Frame> = bitmaps
            .iter()
            .map(|bmp| Frame {
                bmp,
                delay: Duration::from_millis(80),
            })
            .collect();
        let bytes = encode::encode(&frames, Format::Gif, &Options::default()).expect("编码 GIF");
        fs::write(path, bytes).expect("写 GIF");
    }

    /// 一张静态的 PNG。
    fn write_still(path: &Path) {
        let bitmap = Bitmap::from_argb(6, 4, vec![0xFF123456; 24], true);
        let frame = Frame {
            bmp: &bitmap,
            delay: Duration::ZERO,
        };
        let bytes = encode::encode(&[frame], Format::Png, &Options::default()).expect("编码 PNG");
        fs::write(path, bytes).expect("写 PNG");
    }

    fn run_job(list: &[OsString]) -> (i32, String, String) {
        let Command::Frames(job) = parse(list).expect("能解析") else {
            panic!("不是 frames");
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_with(&job, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).expect("标准输出是 UTF-8"),
            String::from_utf8(err).expect("标准错误是 UTF-8"),
        )
    }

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

    fn with_paths(options: &[&str], paths: &[&Path]) -> Vec<OsString> {
        let mut list = args(options);
        list.extend(paths.iter().map(|p| p.as_os_str().to_owned()));
        list
    }

    #[test]
    fn a_gif_becomes_a_folder_of_numbered_pngs_beside_it() {
        let dir = Scratch::new("beside");
        let gif = dir.0.join("spinner.gif");
        write_gif(&gif);
        let (code, out, err) = run_job(&with_paths(&[], &[&gif]));
        assert_eq!(code, 0, "{err}");
        assert_eq!(
            names(&dir.0.join("spinner-frames")),
            ["spinner-1.png", "spinner-2.png", "spinner-3.png"]
        );
        assert!(out.contains("[1/1]") && out.contains("3 帧"), "{out}");
        assert!(out.contains("完成：导出 1 个动画，共 3 帧"), "{out}");
        // 读回来：三帧三种颜色，各是单独的一张
        let second =
            codec::load(&dir.0.join("spinner-frames").join("spinner-2.png")).expect("读回来");
        assert_eq!(second.frames.len(), 1);
        assert_eq!(second.frames[0].bmp.px[0], 0xFF00FF00);
    }

    #[test]
    fn the_output_folder_holds_the_frame_folders_and_a_second_run_does_not_overwrite() {
        let dir = Scratch::new("output");
        let gif = dir.0.join("spinner.gif");
        write_gif(&gif);
        let out_dir = dir.0.join("deep").join("out");
        let (code, _, err) = run_job(&with_paths(
            &["-o", &out_dir.display().to_string(), "-f", "bmp"],
            &[&gif],
        ));
        assert_eq!(code, 0, "{err}");
        assert_eq!(
            names(&out_dir.join("spinner-frames")),
            ["spinner-1.bmp", "spinner-2.bmp", "spinner-3.bmp"]
        );
        assert!(!dir.0.join("spinner-frames").exists(), "没有写到 GIF 旁边");
        // 再来一次：新开一个文件夹，旧的原样留着
        let (code, _, err) = run_job(&with_paths(
            &["-o", &out_dir.display().to_string(), "-f", "bmp"],
            &[&gif],
        ));
        assert_eq!(code, 0, "{err}");
        assert_eq!(names(&out_dir), ["spinner-frames", "spinner-frames (2)"]);
        assert_eq!(names(&out_dir.join("spinner-frames")).len(), 3);
    }

    #[cfg(feature = "webp")]
    #[test]
    fn webp_frames_are_lossless_by_default_and_lossy_when_asked() {
        let dir = Scratch::new("webp");
        let (lossless, lossy) = (dir.0.join("lossless.gif"), dir.0.join("lossy.gif"));
        write_gif(&lossless);
        write_gif(&lossy);
        let (code, _, err) = run_job(&with_paths(&["-f", "webp"], &[&lossless]));
        assert_eq!(code, 0, "{err}");
        let (code, _, err) = run_job(&with_paths(&["-f", "webp", "--webp-lossy"], &[&lossy]));
        assert_eq!(code, 0, "{err}");
        let lossless = fs::read(dir.0.join("lossless-frames").join("lossless-1.webp")).unwrap();
        let lossy = fs::read(dir.0.join("lossy-frames").join("lossy-1.webp")).unwrap();
        assert_eq!(&lossless[12..16], b"VP8L");
        assert_eq!(&lossy[12..16], b"VP8 ");
    }

    #[test]
    fn a_still_picture_is_skipped_but_the_rest_still_go_ahead() {
        let dir = Scratch::new("mixed");
        let (gif, still) = (dir.0.join("spinner.gif"), dir.0.join("still.png"));
        write_gif(&gif);
        write_still(&still);
        let (code, out, err) = run_job(&with_paths(&[], &[&still, &gif]));
        assert_eq!(code, 0, "跳过不算失败：{err}");
        assert!(err.contains("跳过") && err.contains("不是动画"), "{err}");
        assert!(
            out.contains("完成：导出 1 个动画，共 3 帧，跳过 1 个"),
            "{out}"
        );
        assert!(!dir.0.join("still-frames").exists());
        assert!(dir.0.join("spinner-frames").is_dir());
    }

    #[test]
    fn nothing_exported_is_a_failure_for_the_exit_code() {
        let dir = Scratch::new("none");
        let still = dir.0.join("still.png");
        write_still(&still);
        let (code, out, err) = run_job(&with_paths(&[], &[&still]));
        assert_eq!(code, 1, "{out}{err}");
        assert!(out.contains("导出 0 个动画"), "{out}");
    }

    #[test]
    fn a_file_that_cannot_be_read_fails_and_the_others_are_still_done() {
        let dir = Scratch::new("broken");
        let (broken, gif) = (dir.0.join("broken.gif"), dir.0.join("spinner.gif"));
        fs::write(&broken, b"this is not a picture").expect("写坏文件");
        write_gif(&gif);
        let (code, out, err) = run_job(&with_paths(&[], &[&broken, &gif]));
        assert_eq!(code, 1);
        assert!(err.contains("失败") && err.contains("broken.gif"), "{err}");
        assert!(
            out.contains("失败 1 个") && out.contains("导出 1 个动画"),
            "{out}"
        );
        assert!(dir.0.join("spinner-frames").is_dir());
    }

    #[test]
    fn an_input_that_is_not_there_is_a_usage_problem() {
        let dir = Scratch::new("missing");
        let (code, out, err) = run_job(&with_paths(&[], &[&dir.0.join("nope.gif")]));
        assert_eq!(code, 2, "{out}{err}");
        assert!(err.starts_with("pikna: "), "{err}");
    }

    #[test]
    fn in_english_the_progress_and_the_summary_read_in_english() {
        let dir = Scratch::new("english");
        let (gif, still) = (dir.0.join("spinner.gif"), dir.0.join("still.png"));
        write_gif(&gif);
        write_still(&still);
        let (code, out, err) = with_lang(Lang::En, || run_job(&with_paths(&[], &[&still, &gif])));
        assert_eq!(code, 0, "跳过不算失败：{err}");
        // 每个文件一行：写到哪个文件夹、几帧、几个字节
        assert!(out.contains("[2/2]") && out.contains("3 frames"), "{out}");
        assert!(out.contains(" bytes"), "{out}");
        // 跳过的那个，原因在错误输出里
        assert!(
            err.contains("skipped") && err.contains("not an animation"),
            "{err}"
        );
        assert!(
            out.contains("Done: exported 1 animation, 3 frames in total, 1 skipped (not animated)"),
            "{out}"
        );
        assert!(!has_cjk(&out), "{out}");

        // 一个动画也没导出：数目照实说，退出码是 1
        let (code, out, _) = with_lang(Lang::En, || run_job(&with_paths(&[], &[&still])));
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("exported 0 animations"), "{out}");

        // 读不了的文件：失败，写在错误输出里，汇总里数一个
        let broken = dir.0.join("broken.gif");
        fs::write(&broken, b"this is not a picture").expect("写坏文件");
        let (code, out, err) = with_lang(Lang::En, || run_job(&with_paths(&[], &[&broken, &gif])));
        assert_eq!(code, 1);
        assert!(
            err.contains("failed") && err.contains("broken.gif"),
            "{err}"
        );
        assert!(out.contains("1 failed"), "{out}");
    }
}
