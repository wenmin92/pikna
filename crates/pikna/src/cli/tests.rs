use std::collections::BTreeSet;
use std::time::Duration;

use pikna_raster::Bitmap;

use super::settings::config_report;
use super::*;
use crate::config;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn job(list: &[&str]) -> Job {
    match parse(&args(list)) {
        Ok(Command::Convert(j)) => j,
        other => panic!("{list:?} 没解析成转换命令：{other:?}"),
    }
}

fn fails(list: &[&str]) -> String {
    match parse(&args(list)) {
        Err(e) => e,
        Ok(c) => panic!("{list:?} 应当报错，却得到 {c:?}"),
    }
}

#[test]
fn only_known_subcommands_are_taken_by_the_cli() {
    assert!(run(&args(&[])).is_none());
    assert!(run(&args(&["C:\\photos\\a.png"])).is_none());
    assert!(run(&args(&["a.png", "convert"])).is_none());
    // 解析层面
    assert!(matches!(parse(&args(&["--help"])), Ok(Command::Help)));
    assert!(matches!(
        parse(&args(&["convert", "-h"])),
        Ok(Command::Help)
    ));
    assert!(matches!(parse(&args(&["-V"])), Ok(Command::Version)));
    assert!(parse(&args(&["a.png"])).is_err());
}

#[test]
fn the_version_label_says_which_commit_the_build_came_from_when_that_is_known() {
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(version_label(None), version);
    assert_eq!(
        version_label(Some("a1b2c3d4e")),
        format!("{version} (a1b2c3d4e)")
    );
}

#[test]
fn the_version_text_names_the_license_and_where_to_get_the_source() {
    let text = version_text();
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(format!("pikna {}", version_label(option_env!("PIKNA_COMMIT"))).as_str())
    );
    let license = lines.next().expect("第二行写许可证与源码");
    assert!(license.contains("MPL-2.0"), "{license}");
    assert!(license.contains("https://"), "源码地址是个网址：{license}");
    assert!(license.ends_with(env!("CARGO_PKG_REPOSITORY")), "{license}");
    let notices = lines.next().expect("第三行指向第三方声明");
    assert!(notices.contains("THIRD-PARTY-NOTICES.txt"), "{notices}");
    assert_eq!(lines.next(), None);
    assert!(text.ends_with('\n'));
}

#[test]
fn plain_conversion_options() {
    let j = job(&[
        "convert",
        "a.png",
        "b.png",
        "-f",
        "jpg",
        "-q",
        "70",
        "--overwrite",
    ]);
    assert_eq!(j.inputs, args(&["a.png", "b.png"]));
    assert_eq!(j.format, Some(Format::Jpeg));
    assert_eq!(j.quality, 70);
    assert_eq!(j.conflict, Conflict::Overwrite);
    assert!(j.steps.is_empty());
    assert_eq!(j.target, Target::Beside);
    // 默认值与 --opt=值 写法
    let j = job(&["convert", "a.png", "--quality=33", "--format=bmp"]);
    assert_eq!(j.quality, 33);
    assert_eq!(j.format, Some(Format::Bmp));
    assert_eq!(job(&["convert", "a.png"]).quality, 90);
}

#[cfg(feature = "webp")]
#[test]
fn webp_lossy_is_explicit_and_uses_the_shared_quality() {
    let plain = job(&["convert", "a.png", "--format=webp"]);
    assert!(plain.webp_lossless);
    assert!(plain.request().options.webp_lossless);
    let lossy = job(&[
        "convert",
        "a.png",
        "--format=webp",
        "--webp-lossy",
        "--quality=72",
    ]);
    assert!(!lossy.webp_lossless);
    let opts = lossy.request().options;
    assert!(!opts.webp_lossless);
    assert_eq!(opts.webp_quality, 72);
    assert!(help().contains("--webp-lossy"));
}

#[cfg(feature = "avif-out")]
#[test]
fn avif_speed_defaults_to_six_and_is_clamped_into_range() {
    let plain = job(&["convert", "a.png", "--format=avif"]);
    assert_eq!(plain.avif_speed, 6);
    let opts = plain.request().options;
    assert_eq!(opts.avif_speed, 6);
    assert_eq!(opts.avif_quality, 90, "-q 的默认跟着共享质量走");
    let fast = job(&[
        "convert",
        "a.png",
        "--format=avif",
        "--avif-speed=10",
        "--quality=72",
    ]);
    let opts = fast.request().options;
    assert_eq!(opts.avif_speed, 10);
    assert_eq!(opts.avif_quality, 72);
    assert!(help().contains("--avif-speed"));
}

#[test]
fn output_is_a_directory_when_it_ends_with_a_separator() {
    assert_eq!(
        job(&["convert", "a.png", "-o", "out/"]).target,
        Target::Dir(PathBuf::from("out/"))
    );
    assert_eq!(
        job(&["convert", "a.png", "-o", "out\\"]).target,
        Target::Dir(PathBuf::from("out\\"))
    );
    assert_eq!(
        job(&["convert", "a.png", "--output=x.jpg"]).target,
        Target::File(PathBuf::from("x.jpg"))
    );
    // 已存在的文件夹
    let dir = std::env::temp_dir();
    let t = job(&["convert", "a.png", "-o", dir.to_str().unwrap()]).target;
    assert_eq!(t, Target::Dir(dir));
}

#[test]
fn resize_specs() {
    let step = |spec: &str| job(&["convert", "a.png", "--resize", spec]).steps[0].clone();
    let resize = |w, h, filter| Step::Resize { w, h, filter };
    assert_eq!(
        step("800x600"),
        resize(Dim::Px(800), Dim::Px(600), Filter::Lanczos)
    );
    assert_eq!(
        step("800x"),
        resize(Dim::Px(800), Dim::Auto, Filter::Lanczos)
    );
    assert_eq!(
        step("x600"),
        resize(Dim::Auto, Dim::Px(600), Filter::Lanczos)
    );
    assert_eq!(
        step("50%"),
        resize(Dim::Percent(50.0), Dim::Percent(50.0), Filter::Lanczos)
    );
    assert_eq!(
        step("640X480:Bicubic"),
        resize(Dim::Px(640), Dim::Px(480), Filter::Bicubic)
    );
    assert_eq!(
        step("200x100:nearest"),
        resize(Dim::Px(200), Dim::Px(100), Filter::Nearest)
    );
    for bad in [
        "x",
        "0x10",
        "10",
        "abc%",
        "800x600:blurry",
        "99999x1",
        "-5x5",
    ] {
        let e = fails(&["convert", "a.png", "--resize", bad]);
        assert!(e.contains("--resize"), "{bad}: {e}");
    }
}

#[test]
fn crop_rotate_and_flip() {
    assert_eq!(
        job(&["convert", "a.png", "--crop", "10,20,300,200"]).steps,
        [Step::Edit(EditOp::Crop {
            x: 10,
            y: 20,
            w: 300,
            h: 200
        })]
    );
    for bad in ["1,2,3", "1,2,3,4,5", "a,b,c,d", "0,0,0,5", "-1,0,5,5"] {
        assert!(
            fails(&["convert", "a.png", "--crop", bad]).contains("--crop"),
            "{bad}"
        );
    }
    let turns = |deg: &str| job(&["convert", "a.png", "--rotate", deg]).steps;
    let right = || Step::Edit(EditOp::RotateRight);
    let left = || Step::Edit(EditOp::RotateLeft);
    assert_eq!(turns("90"), [right()]);
    assert_eq!(turns("-270"), [right()]);
    assert_eq!(turns("180"), [right(), right()]);
    assert_eq!(turns("270"), [left()]);
    assert_eq!(turns("-90"), [left()]);
    assert!(turns("0").is_empty());
    assert!(fails(&["convert", "a.png", "--rotate", "abc"]).contains("--rotate"));
    assert_eq!(
        job(&["convert", "a.png", "--flip", "h", "--flip=V"]).steps,
        [Step::Edit(EditOp::FlipH), Step::Edit(EditOp::FlipV)]
    );
    assert!(fails(&["convert", "a.png", "--flip", "x"]).contains("--flip"));
}

#[test]
fn effects_map_to_filter_parameters() {
    let steps = |opts: &[&str]| {
        let mut a = vec!["convert", "a.png"];
        a.extend_from_slice(opts);
        job(&a).steps
    };
    assert_eq!(steps(&["--blur", "2.5"]), [effect(Fx::Blur { radius: 25 })]);
    assert_eq!(
        steps(&["--sharpen", "150"]),
        [effect(Fx::Sharpen {
            amount: 150,
            radius: 10,
            threshold: 0
        })]
    );
    assert_eq!(
        steps(&["--sharpen", "80,0.5,3"]),
        [effect(Fx::Sharpen {
            amount: 80,
            radius: 5,
            threshold: 3
        })]
    );
    assert_eq!(
        steps(&["--gray", "--sepia", "--invert", "--emboss", "--edges"]),
        [
            effect(Fx::Grayscale),
            effect(Fx::Sepia),
            effect(Fx::Invert),
            effect(Fx::Emboss),
            effect(Fx::Edges)
        ]
    );
    assert_eq!(
        steps(&["--pixelate", "8", "--posterize", "4"]),
        [
            effect(Fx::Pixelate { block: 8 }),
            effect(Fx::Posterize { levels: 4 })
        ]
    );
    for bad in [
        ["--blur", "0"],
        ["--blur", "99"],
        ["--sharpen", "0"],
        ["--sharpen", "1,2,3,4"],
        ["--pixelate", "1"],
        ["--posterize", "256"],
        ["--blur", "nan"],
    ] {
        let mut a = vec!["convert", "a.png"];
        a.extend_from_slice(&bad);
        assert!(parse(&args(&a)).is_err(), "{bad:?}");
    }
}

#[test]
fn color_options_merge_into_one_step_at_the_first_position() {
    let j = job(&[
        "convert",
        "a.png",
        "--rotate",
        "90",
        "--brightness",
        "20",
        "--blur",
        "1",
        "--contrast=-30",
        "--gamma",
        "1.5",
        "--saturation",
        "10",
        "--hue",
        "-40",
    ]);
    assert_eq!(j.steps.len(), 3);
    assert_eq!(
        j.steps[1],
        effect(Fx::Adjust(Adjust {
            brightness: 20,
            contrast: -30,
            gamma: 150,
            saturation: 10,
            hue: -40,
        }))
    );
    // 范围外报错
    for bad in [
        ["--brightness", "101"],
        ["--gamma", "0"],
        ["--hue", "181"],
        ["--saturation", "x"],
    ] {
        let mut a = vec!["convert", "a.png"];
        a.extend_from_slice(&bad);
        assert!(parse(&args(&a)).is_err(), "{bad:?}");
    }
}

#[test]
fn steps_keep_the_command_line_order() {
    let j = job(&[
        "convert",
        "a.png",
        "--crop",
        "0,0,10,10",
        "--resize",
        "50%",
        "--gray",
    ]);
    assert!(matches!(j.steps[0], Step::Edit(EditOp::Crop { .. })));
    assert!(matches!(j.steps[1], Step::Resize { .. }));
    assert!(matches!(
        j.steps[2],
        Step::Edit(EditOp::Effect(Fx::Grayscale))
    ));
}

#[test]
fn mistakes_are_reported_in_words() {
    assert!(fails(&["convert"]).contains("没有指定输入"));
    assert!(fails(&["convert", "a.png", "--wobble"]).contains("--wobble"));
    assert!(fails(&["convert", "a.png", "-q"]).contains("缺少参数"));
    assert!(fails(&["convert", "a.png", "-q", "0"]).contains("超出范围"));
    assert!(fails(&["convert", "a.png", "-q", "high"]).contains("不是整数"));
    assert!(fails(&["convert", "a.png", "-f", "xcf"]).contains("可用"));
}

#[test]
fn double_dash_ends_the_options() {
    let j = job(&["convert", "--", "-weird.png", "--gray"]);
    assert_eq!(j.inputs, args(&["-weird.png", "--gray"]));
    assert!(j.steps.is_empty());
    // 单独的 - 与不以 - 开头的都是输入
    assert_eq!(job(&["convert", "-", "x"]).inputs, args(&["-", "x"]));
}

#[test]
fn wildcards_match_names_case_insensitively() {
    assert!(wildcard_match("*.png", "a.PNG"));
    assert!(wildcard_match("*.png", ".png"));
    assert!(!wildcard_match("*.png", "a.jpg"));
    assert!(wildcard_match("img_??.jpg", "IMG_07.jpg"));
    assert!(!wildcard_match("img_??.jpg", "img_7.jpg"));
    assert!(wildcard_match("a*b*c", "aXXbYYc"));
    assert!(wildcard_match("a*b*c", "abc"));
    assert!(!wildcard_match("a*b*c", "abcd"));
    assert!(wildcard_match("*", ""));
    assert!(wildcard_match("**x", "x"));
    assert!(!wildcard_match("?", ""));
    // 需要回溯：* 先吞太少会失败
    assert!(wildcard_match("*ab*ab", "abab_ab"));
}

#[test]
fn inputs_expand_files_folders_and_wildcards() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).unwrap();
    for name in ["b.png", "A.jpg", "c.txt", "d.PNG"] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    fs::write(dir.join("sub").join("deep.png"), b"x").unwrap();
    let names = |v: Vec<PathBuf>| -> Vec<String> {
        v.iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    // 文件夹：只要图像，不进子文件夹，按名字排序
    let got = expand_inputs(&[dir.clone().into_os_string()]).unwrap();
    assert_eq!(names(got), ["A.jpg", "b.png", "d.PNG"]);
    // 通配符
    let pattern = dir.join("*.png").into_os_string();
    assert_eq!(
        names(expand_inputs(&[pattern]).unwrap()),
        ["b.png", "d.PNG"]
    );
    // 具体文件原样保留；顺序按参数
    let one = dir.join("c.txt").into_os_string();
    let two = dir.join("b.png").into_os_string();
    assert_eq!(
        names(expand_inputs(&[one, two]).unwrap()),
        ["c.txt", "b.png"]
    );
    // 找不到
    assert!(expand_inputs(&[dir.join("zzz.png").into_os_string()])
        .unwrap_err()
        .contains("找不到"));
    assert!(expand_inputs(&[dir.join("*.gif").into_os_string()])
        .unwrap_err()
        .contains("没有文件匹配"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fit_is_a_step_in_command_line_order() {
    let fit = |spec: &str| job(&["convert", "a.png", "--fit", spec]).steps;
    assert_eq!(
        fit("1920"),
        [Step::Fit {
            max: 1920,
            filter: Filter::Lanczos
        }]
    );
    assert_eq!(
        fit("640:nearest"),
        [Step::Fit {
            max: 640,
            filter: Filter::Nearest
        }]
    );
    let j = job(&[
        "convert",
        "a.png",
        "--crop",
        "0,0,9,9",
        "--fit=100",
        "--gray",
    ]);
    assert!(matches!(j.steps[0], Step::Edit(EditOp::Crop { .. })));
    assert!(matches!(j.steps[1], Step::Fit { max: 100, .. }));
    assert!(matches!(
        j.steps[2],
        Step::Edit(EditOp::Effect(Fx::Grayscale))
    ));
    for bad in ["0", "-3", "x", "800x600", "99999999", "100:blurry", ""] {
        let e = fails(&["convert", "a.png", "--fit", bad]);
        assert!(e.contains("--fit"), "{bad}: {e}");
    }
}

#[test]
fn batch_options_and_their_defaults() {
    let j = job(&["convert", "a.png"]);
    assert_eq!(j.conflict, Conflict::Rename);
    assert!(!j.strip);
    assert_eq!(j.jobs, None);
    let j = job(&["convert", "a.png", "--skip-existing", "--strip", "-j", "3"]);
    assert_eq!(j.conflict, Conflict::Skip);
    assert!(j.strip);
    assert!(!j.strip_location);
    assert_eq!(j.jobs, Some(3));
    assert!(job(&["convert", "a.png", "--strip-location"]).strip_location);
    assert_eq!(job(&["convert", "a.png", "--jobs=1"]).jobs, Some(1));
    for bad in ["0", "65", "many"] {
        assert!(
            fails(&["convert", "a.png", "-j", bad]).contains("-j"),
            "{bad}"
        );
    }
    assert!(fails(&["convert", "a.png", "--overwrite", "--skip-existing"]).contains("不能同时"));
}

#[test]
fn the_commands_are_the_ones_the_parser_knows_and_nothing_else_is() {
    // pikna.com（crates/pikna-com）靠这份清单决定等不等 pikna.exe：清单里写了、解析不认，
    // 或者解析认、清单没写，都会让两边各说各话
    for name in commands::COMMANDS {
        assert!(commands::is_command(name), "{name}");
        // 命令给全没给全是另一回事（convert 没给输入会报别的错），这里只看不会被当成“不认识的命令”
        if let Err(why) = parse(&[OsString::from(name)]) {
            assert!(!why.contains("不认识的命令"), "{name}：{why}");
        }
    }
    // 文件路径与别的写法不是命令：要开窗口
    for other in [
        "photo.jpg",
        "C:\\a\\b.png",
        "convertx",
        "Convert",
        "--page",
        "-",
        "",
        "-v",
    ] {
        assert!(!commands::is_command(other), "{other}");
        assert!(run(&[OsString::from(other)]).is_none(), "{other}");
        assert!(parse(&[OsString::from(other)]).is_err(), "{other}");
    }
    // 反过来：解析认得的名字，清单里都得有（从 parse 的源码里把它认的名字摘出来）
    let source = include_str!("parse.rs");
    let start = source
        .find("pub fn parse(args: &[OsString])")
        .expect("找不到 parse");
    let end = start
        + source[start..]
            .find("不认识的命令")
            .expect("找不到 parse 的兜底分支");
    let known: Vec<&str> = source[start..end]
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|name| !name.is_empty())
        .collect();
    assert!(
        known.len() >= 9,
        "摘到的名字太少，这个测试该修了：{known:?}"
    );
    for name in known {
        assert!(commands::is_command(name), "解析认得 {name}，清单里没有");
    }
}

#[test]
fn the_page_option_and_its_default() {
    assert_eq!(job(&["convert", "a.pdf"]).pages, Pages::default());
    assert_eq!(
        job(&["convert", "a.pdf", "--page", "1"]).pages,
        Pages::first()
    );
    let j = job(&["convert", "a.pdf", "--page", "2-4,8"]);
    assert_eq!(j.pages, Pages::parse("2-4,8").unwrap());
    assert_eq!(
        job(&["convert", "a.pdf", "--page=all"]).pages,
        Pages::parse("all").unwrap()
    );
    for bad in ["0", "x", "5-3", "", "1,,2", "-3"] {
        let why = fails(&["convert", "a.pdf", "--page", bad]);
        assert!(why.starts_with("--page："), "{bad}: {why}");
    }
    assert!(fails(&["convert", "a.pdf", "--page"]).contains("--page"));
    // 帮助里写了这个选项
    assert!(help().contains("--page <页码>"));
}

#[test]
fn jpeg_options_and_their_defaults() {
    let j = job(&["convert", "a.png"]);
    assert_eq!(
        (j.sampling, j.progressive, j.max_bytes),
        (Sampling::Auto, false, None)
    );
    let j = job(&[
        "convert",
        "a.png",
        "--max-size",
        "200k",
        "--sampling",
        "4:2:2",
        "--progressive",
    ]);
    assert_eq!(j.max_bytes, Some(200 * 1024));
    assert_eq!(j.sampling, Sampling::Half);
    assert!(j.progressive);
    let j = job(&["convert", "a.png", "--max-size=1.5m", "--sampling=420"]);
    assert_eq!(
        (j.max_bytes, j.sampling),
        (Some(1_572_864), Sampling::Quarter)
    );
    for name in ["auto", "444", "422", "420", "4:4:4", "AUTO"] {
        job(&["convert", "a.png", "--sampling", name]);
    }
    let e = fails(&["convert", "a.png", "--sampling", "411"]);
    assert!(
        e.contains("--sampling") && e.contains("auto 444 422 420"),
        "{e}"
    );
    assert!(fails(&["convert", "a.png", "--sampling"]).contains("--sampling"));
}

#[test]
fn the_comment_option_and_its_defaults() {
    let comment = |extra: &[&str]| {
        let mut a = vec!["convert", "a.png"];
        a.extend_from_slice(extra);
        job(&a).comment
    };
    assert_eq!(comment(&[]), None);
    assert_eq!(
        comment(&["--comment", "拍于海边"]).as_deref(),
        Some("拍于海边")
    );
    assert_eq!(
        comment(&["--comment=带 空格 和 = 号"]).as_deref(),
        Some("带 空格 和 = 号")
    );
    // 写成空是“不要注释”，和没写不一样
    assert_eq!(comment(&["--comment="]).as_deref(), Some(""));
    assert_eq!(comment(&["--comment", ""]).as_deref(), Some(""));
    // 值以 - 开头也还是值
    assert_eq!(comment(&["--comment", "-v2"]).as_deref(), Some("-v2"));
    assert!(fails(&["convert", "a.png", "--comment"]).contains("--comment"));
    // 一个段装得下的最长一条；再长就报错，而不是悄悄截断
    let longest = format!("--comment={}", "a".repeat(lossless::MAX_COMMENT_BYTES));
    assert_eq!(
        comment(&[longest.as_str()]).map(|c| c.len()),
        Some(lossless::MAX_COMMENT_BYTES)
    );
    let too_long = format!("--comment={}", "字".repeat(30_000));
    let e = fails(&["convert", "a.png", too_long.as_str()]);
    assert!(e.contains("--comment") && e.contains("太长"), "{e}");
}

#[test]
fn sizes_are_bytes_unless_a_unit_says_otherwise() {
    let size = |t: &str| job(&["convert", "a.png", "--max-size", t]).max_bytes;
    assert_eq!(size("150000"), Some(150_000));
    assert_eq!(size("1b"), Some(1));
    for text in ["200k", "200K", "200kb", "200KiB", " 200 k ", "0.1953125m"] {
        assert_eq!(size(text), Some(204_800), "{text}");
    }
    assert_eq!(size("1m"), Some(1_048_576));
    assert_eq!(size("1.5MB"), Some(1_572_864));
    assert_eq!(size(".5k"), Some(512));
    assert_eq!(
        size("1000000k"),
        Some(1_000_000 * 1024),
        "面板里能填的最大值"
    );
    for bad in [
        "", "k", "abc", "12x", "0", "0k", "0.0001k", "5g", "1.2.3k", "1,5m", "1000001k",
    ] {
        let e = fails(&["convert", "a.png", "--max-size", bad]);
        assert!(e.contains("--max-size"), "{bad}: {e}");
    }
}

#[test]
fn the_summary_line_mentions_only_what_happened() {
    let line = |ok, failed, skipped| {
        summary_line(&Summary {
            ok,
            failed,
            skipped,
            ..Summary::default()
        })
    };
    assert_eq!(line(5, 0, 0), "完成：成功 5 个");
    assert_eq!(line(5, 2, 0), "完成：成功 5 个，失败 2 个");
    assert_eq!(line(0, 0, 4), "完成：成功 0 个，跳过 4 个（输出已存在）");
    assert_eq!(
        line(1, 1, 1),
        "完成：成功 1 个，失败 1 个，跳过 1 个（输出已存在）"
    );
    let over = summary_line(&Summary {
        ok: 3,
        over_limit: 2,
        ..Summary::default()
    });
    assert_eq!(over, "完成：成功 3 个，2 个压到最低质量仍超出大小上限");
}

#[test]
fn in_english_the_summary_joins_its_parts_with_commas() {
    with_lang(Lang::En, || {
        let line = |ok, failed, skipped| {
            summary_line(&Summary {
                ok,
                failed,
                skipped,
                ..Summary::default()
            })
        };
        assert_eq!(line(5, 0, 0), "Done: 5 succeeded");
        assert_eq!(line(5, 2, 0), "Done: 5 succeeded, 2 failed");
        assert_eq!(
            line(1, 1, 1),
            "Done: 1 succeeded, 1 failed, 1 skipped (output already exists)"
        );
        let over = summary_line(&Summary {
            ok: 3,
            over_limit: 2,
            ..Summary::default()
        });
        assert_eq!(
            over,
            "Done: 3 succeeded, 2 still over the size limit at the lowest quality"
        );
        assert!(!has_cjk(&over), "{over}");
    });
}

#[test]
fn the_done_line_has_no_trailing_space_when_there_is_no_note() {
    let done = |over_limit| batch::Converted {
        output: PathBuf::from("out.jpg"),
        done: crate::convert::Done {
            from: (100, 80),
            to: (50, 40),
            bytes: 1234,
            over_limit,
        },
        input_bytes: 0,
    };
    assert_eq!(
        done_line("[1/3]", "a.png", &done(false)),
        "[1/3] a.png → out.jpg  100×80 → 50×40  1234 字节"
    );
    assert_eq!(
        done_line("[1/3]", "a.png", &done(true)),
        "[1/3] a.png → out.jpg  100×80 → 50×40  1234 字节（压到最低质量仍超出 --max-size）"
    );
    // 英文的附注前面要隔一个空格，空格在模板里：没有附注时这个空格得去掉
    with_lang(Lang::En, || {
        let plain = done_line("[1/3]", "a.png", &done(false));
        assert_eq!(plain, "[1/3] a.png → out.jpg  100×80 → 50×40  1234 bytes");
        let noted = done_line("[1/3]", "a.png", &done(true));
        assert_eq!(
            noted,
            "[1/3] a.png → out.jpg  100×80 → 50×40  1234 bytes \
             (still over --max-size at the lowest quality)"
        );
        assert!(!has_cjk(&noted), "{noted}");
    });
}

/// 帮助里出现的长选项（`--xxx`）。中英文两份帮助讲的应当是同一批选项。
fn long_options(text: &str) -> BTreeSet<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.starts_with("--") && word.len() > 2)
        .collect()
}

#[test]
fn the_english_help_covers_what_the_chinese_one_does_and_fits_a_terminal() {
    let zh = help();
    let en = with_lang(Lang::En, help);
    assert!(!has_cjk(&en), "英文帮助里不许有汉字与中文标点");
    // 一节一条译文：每一节都译了（没译的会原样留着中文，上面就拦住了），节数与分隔不变
    assert_eq!(en.matches("\n\n").count(), zh.matches("\n\n").count());
    assert!(en.ends_with("\n") && !en.ends_with("\n\n"));
    // 选项名与示例命令不翻译：两份讲的是同一批
    assert_eq!(long_options(&en), long_options(&zh));
    for line in zh
        .lines()
        .filter(|line| line.starts_with("  pikna ") && !has_cjk(line))
    {
        assert!(en.contains(line), "示例命令在英文帮助里不见了：{line}");
    }
    for name in &commands::COMMANDS[..10] {
        assert!(en.contains(&format!("pikna {name}")), "{name}");
    }
    // 终端默认 80 列；英文是按这个宽度排的版，别让以后的改动悄悄挤出去
    for (n, line) in en.lines().enumerate() {
        assert!(
            line.chars().count() <= 80,
            "英文帮助第 {} 行超过 80 列：{line}",
            n + 1
        );
    }
}

#[test]
fn in_english_mistakes_are_reported_in_english() {
    with_lang(Lang::En, || {
        let cases: [(&[&str], &str); 8] = [
            (&["convert"], "no input files given"),
            (&["convert", "a.png", "--wobble"], "unknown option --wobble"),
            (&["convert", "a.png", "-q"], "-q is missing its argument"),
            (
                &["convert", "a.png", "-q", "0"],
                "is out of range (1 to 100)",
            ),
            (
                &["convert", "a.png", "-q", "high"],
                "“high” is not an integer",
            ),
            (
                &["convert", "a.png", "-f", "xcf"],
                "unknown format “xcf” (available: ",
            ),
            (
                &["convert", "a.png", "--resize", "big"],
                "--resize: write “big” as 800x600",
            ),
            (
                &["convert", "a.png", "--overwrite", "--skip-existing"],
                "--overwrite and --skip-existing can’t be used together",
            ),
        ];
        for (list, want) in cases {
            let why = fails(list);
            assert!(why.contains(want), "{list:?}：{why}");
            assert!(!has_cjk(&why), "{list:?}：{why}");
        }
        assert!(fails(&["ocr"]).contains("no images given to recognize"));
        assert!(fails(&["frames"]).contains("no animations given to export"));
        assert!(fails(&["pin"]).contains("no images given to pin"));
        assert!(fails(&["rename"]).contains("no files given to rename"));
    });
}

#[test]
fn in_english_the_version_text_names_the_license_and_where_to_get_the_source() {
    let text = with_lang(Lang::En, version_text);
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some(format!("pikna {}", version_label(option_env!("PIKNA_COMMIT"))).as_str())
    );
    let license = lines.next().expect("第二行写许可证与源码");
    assert!(license.contains("MPL-2.0"), "{license}");
    assert!(license.ends_with(env!("CARGO_PKG_REPOSITORY")), "{license}");
    let notices = lines.next().expect("第三行指向第三方声明");
    assert!(notices.contains("THIRD-PARTY-NOTICES.txt"), "{notices}");
    assert_eq!(lines.next(), None);
    assert!(!has_cjk(&text), "{text}");
}

#[test]
fn in_english_config_tells_where_the_file_is_and_what_it_found() {
    let (dir, mut settings) = temp_settings("config-en", None);
    let path = settings.config_path().unwrap().to_path_buf();
    // 建好配置文件之后，配置会重新读进来、界面语言按它重新定（测试里“自动”是中文，
    // 会把 with_lang 压掉），所以每一次都重新套一层英文
    let mut report = |init: bool| with_lang(Lang::En, || config_report(&mut settings, init));

    let (text, code) = report(false);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(&format!(
            "Config file: {} (not there yet; pikna config --init creates one with explanations)",
            path.display()
        )),
        "{text}"
    );
    assert!(!has_cjk(&text), "{text}");
    assert!(!path.exists(), "只是看一眼，不该建文件");

    // 建文件那一句是在重新读配置之前说的，还是英文
    let (text, code) = report(true);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.starts_with(&format!("Created {}\n", path.display())),
        "{text}"
    );

    let (text, code) = report(false);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("(exists)") && text.contains("Read OK"),
        "带说明的模板本身不能有问题：{text}"
    );
    assert!(text.contains("State file: "), "{text}");
    assert!(!has_cjk(&text), "{text}");

    // 已经有了就不动它
    fs::write(&path, "single_instance = true\n").unwrap();
    let (text, code) = report(true);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("The config file already exists, nothing changed"),
        "{text}"
    );
    let _ = fs::remove_dir_all(&dir);

    // 问题的个数：一个是单数，两个是复数
    let (one, mut settings) = temp_settings("config-bad-en-1", Some("nonsense\n"));
    let (text, code) = with_lang(Lang::En, || config_report(&mut settings, false));
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("Found 1 problem:\n"), "{text}");
    let _ = fs::remove_dir_all(&one);
    let (two, mut settings) = temp_settings(
        "config-bad-en-2",
        Some("nonsense\n[keys]\n\"X\" = \"nope\"\n"),
    );
    let (text, code) = with_lang(Lang::En, || config_report(&mut settings, false));
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("Found 2 problems:\n"), "{text}");
    let _ = fs::remove_dir_all(&two);

    // 没有地方放配置文件
    let mut nowhere = Settings::open(None);
    let (text, code) = with_lang(Lang::En, || config_report(&mut nowhere, true));
    assert_eq!(code, 1);
    assert!(text.contains("PIKNA_CONFIG_DIR"), "{text}");
}

#[test]
fn results_are_printed_in_input_order_whatever_the_arrival_order() {
    let item = |index| Item {
        index,
        source: Source::file(format!("{index}.png")),
        page: None,
        result: Err("x".into()),
    };
    let mut report = Report::default();
    report.push(item(2));
    report.push(item(1));
    assert_eq!(report.next, 0, "0 还没到，后面的先等着");
    assert_eq!(report.waiting.len(), 2);
    report.push(item(0));
    assert_eq!(report.next, 3);
    assert!(report.waiting.is_empty());
}

/// 写一张小 PNG 当输入。
fn write_png(path: &Path, w: usize, h: usize) {
    let bmp = Bitmap::from_argb(w, h, vec![0xFF33_6699; w * h], true);
    let frame = crate::encode::Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    };
    let bytes = crate::encode::encode(&[frame], Format::Png, &Options::default()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_whole_folder_converts_in_parallel_and_reruns_skip() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-batch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let shots = dir.join("shots");
    fs::create_dir_all(&shots).unwrap();
    for i in 0..6 {
        write_png(&shots.join(format!("s{i}.png")), 40, 30);
    }
    fs::write(shots.join("broken.png"), b"nope").unwrap();
    let shots_arg = shots.display().to_string();
    let out_arg = format!("{}/", dir.join("small").display());
    let run_with = |extra: &[&str]| {
        let mut a = vec!["convert", shots_arg.as_str(), "-o", out_arg.as_str()];
        a.extend_from_slice(&["-f", "jpg", "--fit", "20", "-j", "3"]);
        a.extend_from_slice(extra);
        convert_all(&job(&a))
    };
    // 有一张坏的：其余照转，退出码非 0
    assert_eq!(run_with(&[]), 1);
    let converted = |dir: PathBuf| -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let small = dir.join("small");
    assert_eq!(
        converted(small.clone()),
        ["s0.jpg", "s1.jpg", "s2.jpg", "s3.jpg", "s4.jpg", "s5.jpg"]
    );
    let first = fs::read(small.join("s3.jpg")).unwrap();
    let (w, h) = crate::codec::load_bytes(&first, "s3.jpg")
        .map(|d| (d.frames[0].bmp.w, d.frames[0].bmp.h))
        .unwrap();
    assert_eq!((w, h), (20, 15), "40×30 缩到最长边 20");
    // 再转一次、加 --skip-existing：好的全跳过，只有坏的再失败一次
    assert_eq!(run_with(&["--skip-existing"]), 1);
    assert_eq!(converted(small.clone()).len(), 6, "没有生出 (2)");
    // 去掉坏的，全部跳过 → 成功退出
    fs::remove_file(shots.join("broken.png")).unwrap();
    assert_eq!(run_with(&["--skip-existing"]), 0);
    // 默认遇到已有的就改名
    assert_eq!(run_with(&[]), 0);
    assert_eq!(converted(small).len(), 12);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_named_output_that_exists_is_an_error_not_a_silent_rename() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-named-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("a.png");
    write_png(&input, 8, 8);
    let out = dir.join("a.jpg");
    fs::write(&out, b"keep me").unwrap();
    let input_arg = input.display().to_string();
    let out_arg = out.display().to_string();
    let convert = |extra: &[&str]| {
        let mut a = vec!["convert", input_arg.as_str(), "-o", out_arg.as_str()];
        a.extend_from_slice(extra);
        convert_all(&job(&a))
    };
    assert_eq!(convert(&[]), 2);
    assert_eq!(fs::read(&out).unwrap(), b"keep me");
    // 明说覆盖才覆盖
    assert_eq!(convert(&["--overwrite"]), 0);
    assert_ne!(fs::read(&out).unwrap(), b"keep me");
    // 两个输入写进同一个文件：不行
    let second = dir.join("b.png");
    write_png(&second, 8, 8);
    let second_arg = second.display().to_string();
    assert_eq!(convert(&[second_arg.as_str()]), 2);
    let _ = fs::remove_dir_all(&dir);
}

/// 文档的各页转成什么文件：名字（排好序）。
fn page_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn the_pages_of_a_document_are_written_as_numbered_files() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-pages-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let tif = dir.join("book.tif");
    fs::write(&tif, include_bytes!("../../tests/fixtures/pages3.tif")).unwrap();
    let pdf = dir.join("memo.pdf");
    fs::write(&pdf, include_bytes!("../../tests/fixtures/pages3.pdf")).unwrap();
    let (tif_arg, pdf_arg) = (tif.display().to_string(), pdf.display().to_string());
    let convert = |input: &str, out: &str, extra: &[&str]| {
        let out_arg = format!("{}/", dir.join(out).display());
        let mut a = vec!["convert", input, "-o", out_arg.as_str(), "-f", "png"];
        a.extend_from_slice(extra);
        convert_all(&job(&a))
    };

    // 不写 --page：只转第一页，名字就是文档名
    assert_eq!(convert(&tif_arg, "first", &[]), 0);
    assert_eq!(page_files(&dir.join("first")), ["book.png"]);
    // 全部页：文档名-页码
    assert_eq!(convert(&tif_arg, "all", &["--page", "all"]), 0);
    assert_eq!(
        page_files(&dir.join("all")),
        ["book-1.png", "book-2.png", "book-3.png"]
    );
    // 点名几页（PDF 一页页渲）
    assert_eq!(convert(&pdf_arg, "some", &["--page", "1,3"]), 0);
    assert_eq!(page_files(&dir.join("some")), ["memo-1.png", "memo-3.png"]);
    // 点名的页文档里没有：那一页失败，别的页照转，退出码是 1
    assert_eq!(convert(&tif_arg, "beyond", &["--page", "2,7"]), 1);
    assert_eq!(page_files(&dir.join("beyond")), ["book-2.png"]);
    // 范围超出文档：取到最后一页，不算错
    assert_eq!(convert(&tif_arg, "range", &["--page", "2-9"]), 0);
    assert_eq!(page_files(&dir.join("range")), ["book-2.png", "book-3.png"]);
    // 单个输出文件只装得下一页
    let one = dir.join("page2.png");
    let one_arg = one.display().to_string();
    let single = |pages: &str| {
        let a: [&str; 6] = ["convert", &tif_arg, "-o", &one_arg, "--page", pages];
        convert_all(&job(&a))
    };
    assert_eq!(single("all"), 2, "三页写不进一个文件");
    assert!(!one.exists());
    assert_eq!(single("2"), 0);
    assert!(one.is_file());
    let _ = fs::remove_dir_all(&dir);
}

/// 写一张带杂点的 PNG：JPEG 压出来的大小随质量明显变化。
fn write_noisy_png(path: &Path, w: usize, h: usize) {
    let mut seed = 12345_u32;
    let px = (0..w * h)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = seed >> 24;
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            0xFF00_0000 | ((x * 3 + n) & 0xFF) << 16 | ((y * 2 + n / 2) & 0xFF) << 8 | (n & 0xFF)
        })
        .collect();
    let bmp = Bitmap::from_argb(w, h, px, true);
    let frame = crate::encode::Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    };
    let bytes = crate::encode::encode(&[frame], Format::Png, &Options::default()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn the_jpeg_options_reach_the_files_that_are_written() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-jpeg-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("noise.png");
    write_noisy_png(&input, 160, 120);
    let (input_arg, plain, small, hopeless, lined_up) = (
        input.display().to_string(),
        dir.join("plain.jpg"),
        dir.join("small.jpg"),
        dir.join("hopeless.jpg"),
        dir.join("lined_up.jpg"),
    );
    let convert = |out: &Path, extra: &[&str]| {
        let out_arg = out.display().to_string();
        let mut a = vec!["convert", input_arg.as_str(), "-o", out_arg.as_str()];
        a.extend_from_slice(extra);
        convert_all(&job(&a))
    };
    // 渐进式的标志：帧头是 SOF2（0xFF 0xC2），基线是 SOF0
    let has_marker = |path: &Path, marker: u8| {
        fs::read(path)
            .unwrap()
            .windows(2)
            .any(|pair| pair == [0xFF, marker])
    };
    assert_eq!(convert(&plain, &[]), 0);
    assert!(has_marker(&plain, 0xC0) && !has_marker(&plain, 0xC2));
    let plain_size = fs::metadata(&plain).unwrap().len();
    // 上限定在不限时的三分之二：质量自己降下来
    let limit = plain_size * 2 / 3;
    assert_eq!(convert(&small, &["--max-size", &limit.to_string()]), 0);
    let small_size = fs::metadata(&small).unwrap().len();
    assert!(small_size <= limit, "{small_size} 字节，上限 {limit}");
    assert!(small_size > limit / 2, "不该压得远低于上限：{small_size}");
    // 小到不可能：仍然写出，退出码仍是 0（只是提示）
    assert_eq!(convert(&hopeless, &["--max-size", "1"]), 0);
    assert!(fs::metadata(&hopeless).unwrap().len() > 1);
    // 渐进式 + 指定采样
    assert_eq!(
        convert(&lined_up, &["--progressive", "--sampling", "420"]),
        0
    );
    assert!(has_marker(&lined_up, 0xC2) && !has_marker(&lined_up, 0xC0));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_comment_reaches_the_files_that_are_written() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-comment-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("noise.png");
    write_noisy_png(&input, 64, 48);
    let convert = |from: &Path, to: &str, extra: &[&str]| -> (i32, PathBuf) {
        let (from_arg, out) = (from.display().to_string(), dir.join(to));
        let out_arg = out.display().to_string();
        let mut a = vec!["convert", from_arg.as_str(), "-o", out_arg.as_str()];
        a.extend_from_slice(extra);
        (convert_all(&job(&a)), out)
    };
    let comments = |path: &Path| -> Vec<String> {
        let bytes = fs::read(path).unwrap();
        lossless::comments(&bytes)
            .into_iter()
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect()
    };

    // PNG 转成 JPEG，写上一段；没写就没有
    let (code, noted) = convert(&input, "noted.jpg", &["--comment", "拍于海边"]);
    assert_eq!(code, 0);
    assert_eq!(comments(&noted), ["拍于海边"]);
    let (_, plain) = convert(&input, "plain.jpg", &[]);
    assert!(comments(&plain).is_empty());

    // JPEG 转 JPEG：原图的注释默认带走，--strip 不带，--comment 换掉，--comment= 去掉
    let (_, kept) = convert(&noted, "kept.jpg", &[]);
    assert_eq!(comments(&kept), ["拍于海边"]);
    let (_, stripped) = convert(&noted, "stripped.jpg", &["--strip"]);
    assert!(comments(&stripped).is_empty());
    let (_, replaced) = convert(&noted, "replaced.jpg", &["--comment", "新的"]);
    assert_eq!(comments(&replaced), ["新的"]);
    let (_, removed) = convert(&noted, "removed.jpg", &["--comment="]);
    assert!(comments(&removed).is_empty());
    // --strip 只管原图自带的，明说要写的照写
    let (_, both) = convert(&noted, "both.jpg", &["--strip", "--comment", "仍然写"]);
    assert_eq!(comments(&both), ["仍然写"]);

    // PNG 与 GIF 也装得下注释，规矩一样：默认带走，--strip 不带，--comment 换掉，--comment= 去掉
    let comment_in = |path: &Path| codec::load(path).unwrap().meta.comment;
    let exts = [
        "png",
        #[cfg(feature = "gif")]
        "gif",
    ];
    for ext in exts {
        let (code, out) = convert(&noted, &format!("noted.{ext}"), &[]);
        assert_eq!(code, 0);
        assert_eq!(comment_in(&out).as_deref(), Some("拍于海边"), "{ext}");
        let (_, stripped) = convert(&noted, &format!("stripped.{ext}"), &["--strip"]);
        assert_eq!(comment_in(&stripped), None, "{ext}");
        let (_, replaced) = convert(&noted, &format!("replaced.{ext}"), &["--comment=Hello"]);
        assert_eq!(comment_in(&replaced).as_deref(), Some("Hello"), "{ext}");
        let (_, removed) = convert(&noted, &format!("removed.{ext}"), &["--comment="]);
        assert_eq!(comment_in(&removed), None, "{ext}");
        // 再转回 JPEG，注释一路跟着
        let (_, back) = convert(&out, &format!("back-from-{ext}.jpg"), &[]);
        assert_eq!(comments(&back), ["拍于海边"], "{ext}");
    }

    // 输出是装不下注释的格式：注释用不上，不碍事
    let (code, bmp) = convert(&noted, "out.bmp", &["--comment", "用不上"]);
    assert_eq!(code, 0);
    assert!(codec::load(&bmp).is_ok());
    let _ = fs::remove_dir_all(&dir);
}

/// `--strip-location`：GPS 抹掉，其余元数据照带（长度不变）；`--strip` 什么都不带。
#[test]
fn strip_location_erases_gps_but_keeps_the_rest() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-strip-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // 造一张带 GPS 的 JPEG：EXIF 有 GPS 子表与 Make，另有 ICC 配置
    let input = dir.join("gps.jpg");
    let (w, h) = (16, 16);
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    let bmp = Bitmap::from_argb(w, h, px, true);
    let (tiff, _) = crate::meta::testkit::gps_exif();
    let meta = std::sync::Arc::new(crate::meta::Metadata {
        exif: Some(tiff),
        icc: Some(crate::meta::testkit::icc_profile(b"RGB ", 3000, 0x5A)),
        ..Default::default()
    });
    let frames = [crate::encode::Frame {
        bmp: &bmp,
        delay: Duration::ZERO,
    }];
    let bytes = crate::encode::encode(
        &frames,
        crate::encode::Format::Jpeg,
        &crate::encode::Options {
            meta: Some(meta),
            ..crate::encode::Options::default()
        },
    )
    .unwrap();
    fs::write(&input, bytes).unwrap();
    let convert = |to: &str, extra: &[&str]| -> Vec<u8> {
        let (from_arg, out) = (input.display().to_string(), dir.join(to));
        let out_arg = out.display().to_string();
        let mut a = vec!["convert", from_arg.as_str(), "-o", out_arg.as_str()];
        a.extend_from_slice(extra);
        assert_eq!(convert_all(&job(&a)), 0, "{to}");
        fs::read(&out).unwrap()
    };

    // 默认：GPS 指针标签（小端 0x8825→25 88）在
    let kept = convert("kept.jpg", &[]);
    assert!(kept.windows(2).any(|w| w == [0x25, 0x88]), "默认 GPS 在");
    // --strip-location：GPS 没了，Make 与 ICC 照带，长度不变（抹除是保长的）
    let stripped = convert("stripped-loc.jpg", &["--strip-location"]);
    assert!(
        !stripped.windows(2).any(|w| w == [0x25, 0x88]),
        "GPS 指针标签没了"
    );
    assert!(
        !stripped.windows(4).any(|w| w == [35, 0, 0, 0]),
        "纬度数值没了"
    );
    assert!(stripped.windows(3).any(|w| w == b"Cam"), "Make 照带");
    assert!(stripped.windows(4).any(|w| w == b"acsp"), "ICC 照带");
    assert_eq!(stripped.len(), kept.len(), "抹保长度");
    // --strip：什么都不带
    let bare = convert("bare.jpg", &["--strip"]);
    assert!(!bare.windows(3).any(|w| w == b"Cam"), "Make 也不在了");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn colour_options_and_their_defaults() {
    let j = job(&["convert", "a.png"]);
    assert_eq!(
        (j.colors, j.dither, j.png_level),
        (None, false, PngLevel::Normal)
    );
    let j = job(&[
        "convert",
        "a.png",
        "--colors",
        "16",
        "--dither",
        "--png-level",
        "best",
    ]);
    assert_eq!(j.colors, Some(16));
    assert!(j.dither);
    assert_eq!(j.png_level, PngLevel::Best);
    let j = job(&["convert", "a.png", "--colors=256", "--png-level=FAST"]);
    assert_eq!((j.colors, j.png_level), (Some(256), PngLevel::Fast));
    // 界面上的中文也认
    assert_eq!(
        job(&["convert", "a.png", "--png-level", "最小"]).png_level,
        PngLevel::Best
    );
    // 颜色数 2～256
    for bad in ["1", "0", "257", "-3", "many", ""] {
        let e = fails(&["convert", "a.png", "--colors", bad]);
        assert!(e.contains("--colors"), "{bad}: {e}");
    }
    assert_eq!(job(&["convert", "a.png", "--colors", "2"]).colors, Some(2));
    let e = fails(&["convert", "a.png", "--png-level", "ultra"]);
    assert!(
        e.contains("--png-level") && e.contains("fast normal best"),
        "{e}"
    );
    assert!(fails(&["convert", "a.png", "--colors"]).contains("--colors"));
}

/// PNG 文件头里的位深与颜色类型（3 是索引色）。
fn png_depth_and_kind(path: &Path) -> (u8, u8) {
    let bytes = fs::read(path).unwrap();
    assert_eq!(&bytes[1..4], b"PNG", "{}", path.display());
    (bytes[24], bytes[25])
}

#[test]
fn the_colour_options_reach_the_files_that_are_written() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-colors-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("noise.png");
    write_noisy_png(&input, 96, 64);
    let input_arg = input.display().to_string();
    let convert = |name: &str, extra: &[&str]| {
        let out = dir.join(name);
        let out_arg = out.display().to_string();
        let mut a = vec!["convert", input_arg.as_str(), "-o", out_arg.as_str()];
        a.extend_from_slice(extra);
        assert_eq!(convert_all(&job(&a)), 0, "{name}");
        out
    };
    // 不限：杂点图的颜色远超 256，存成真彩（颜色类型 2）
    let plain = convert("plain.png", &[]);
    assert_eq!(png_depth_and_kind(&plain), (8, 2));
    // 减到 16 色：索引色，4 位
    let sixteen = convert("sixteen.png", &["--colors", "16"]);
    assert_eq!(png_depth_and_kind(&sixteen), (4, 3));
    assert!(fs::metadata(&sixteen).unwrap().len() < fs::metadata(&plain).unwrap().len());
    // 2 色：1 位；3～4 色：2 位
    assert_eq!(
        png_depth_and_kind(&convert("two.png", &["--colors", "2"])),
        (1, 3)
    );
    assert_eq!(
        png_depth_and_kind(&convert("four.png", &["--colors", "4", "--dither"])),
        (2, 3)
    );
    // 压缩力度只改大小，画面不变
    let fast = convert("fast.png", &["--colors", "64", "--png-level", "fast"]);
    let best = convert("best.png", &["--colors", "64", "--png-level", "best"]);
    assert!(fs::metadata(&best).unwrap().len() <= fs::metadata(&fast).unwrap().len());
    let pixels = |path: &Path| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        crate::codec::load_bytes(&fs::read(path).unwrap(), &name).unwrap()
    };
    assert_eq!(
        pixels(&fast).frames[0].bmp.px,
        pixels(&best).frames[0].bmp.px
    );
    // BMP：8 位索引，文件比 24 位的小得多
    let bmp_plain = convert("plain.bmp", &[]);
    let bmp_256 = convert("small.bmp", &["--colors", "256"]);
    assert!(fs::metadata(&bmp_256).unwrap().len() < fs::metadata(&bmp_plain).unwrap().len() / 2);
    let _ = fs::remove_dir_all(&dir);
}

// ---------- keys 与 config ----------

fn temp_settings(tag: &str, config_text: Option<&str>) -> (PathBuf, Settings) {
    let dir = std::env::temp_dir().join(format!("pikna-cli-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let paths = config::Paths {
        config: dir.join("config.toml"),
        state: dir.join("state.toml"),
        instance: dir.join("instance"),
    };
    if let Some(text) = config_text {
        fs::write(&paths.config, text).unwrap();
    }
    (dir, Settings::open(Some(paths)))
}

#[test]
fn keys_and_config_take_only_their_few_options() {
    assert!(matches!(parse(&args(&["keys"])), Ok(Command::Keys)));
    assert!(matches!(
        parse(&args(&["config"])),
        Ok(Command::Config(ConfigCmd::Show { init: false }))
    ));
    assert!(matches!(
        parse(&args(&["config", "--init"])),
        Ok(Command::Config(ConfigCmd::Show { init: true }))
    ));
    assert!(matches!(parse(&args(&["config", "-h"])), Ok(Command::Help)));
    assert!(matches!(
        parse(&args(&["keys", "--help"])),
        Ok(Command::Help)
    ));
    assert!(fails(&["keys", "x"]).contains("keys"));
    assert!(fails(&["config", "--bogus"]).contains("--bogus"));
    assert!(
        fails(&["keys", "--init"]).contains("--init"),
        "--init 只属于 config"
    );
}

#[test]
fn register_and_unregister_take_only_their_few_options() {
    assert!(matches!(
        parse(&args(&["register"])),
        Ok(Command::Register {
            open_settings: true
        })
    ));
    assert!(matches!(
        parse(&args(&["register", "--no-settings"])),
        Ok(Command::Register {
            open_settings: false
        })
    ));
    assert!(matches!(
        parse(&args(&["unregister"])),
        Ok(Command::Unregister)
    ));
    assert!(matches!(
        parse(&args(&["register", "-h"])),
        Ok(Command::Help)
    ));
    assert!(matches!(
        parse(&args(&["unregister", "--help"])),
        Ok(Command::Help)
    ));
    assert!(fails(&["register", "x"]).contains("register"));
    assert!(
        fails(&["unregister", "--no-settings"]).contains("--no-settings"),
        "--no-settings 只属于 register"
    );
}

#[test]
fn set_default_takes_formats_or_one_of_a_few_options() {
    let parsed = |a: &[&str]| match parse(&args(a)) {
        Ok(Command::SetDefault {
            action,
            open_settings,
        }) => (action, open_settings),
        other => panic!("{a:?}：{other:?}"),
    };
    let claim = |expr: &str| DefaultAction::Claim(Some(expr.into()));
    assert_eq!(
        parsed(&["set-default"]),
        (DefaultAction::Claim(None), true),
        "不写格式：用配置里的"
    );
    assert_eq!(
        parsed(&["set-default", "photos", "heic"]),
        (claim("photos heic"), true)
    );
    // 带 - 的词是格式（去掉），不是选项；逗号分隔的也行，留下的是规范写法
    assert_eq!(
        parsed(&["set-default", "photos,raw", "-gif"]).0,
        claim("photos raw -gif")
    );
    assert_eq!(
        parsed(&["set-default", "--no-settings"]),
        (DefaultAction::Claim(None), false)
    );
    assert_eq!(parsed(&["set-default", "--undo"]).0, DefaultAction::Undo);
    assert_eq!(parsed(&["set-default", "--list"]).0, DefaultAction::List);
    assert!(matches!(
        parse(&args(&["set-default", "-h"])),
        Ok(Command::Help)
    ));
    // 写错了在解析时就说，不会等到去动系统的时候
    assert!(fails(&["set-default", "xyzzy"]).contains("不认识“xyzzy”"));
    assert!(fails(&["set-default", "--bogus"]).contains("--bogus"));
    assert!(fails(&["set-default", "pdf"]).contains("不会被设成默认"));
    assert!(fails(&["set-default", "--undo", "png"]).contains("--undo"));
    assert!(fails(&["set-default", "--list", "png"]).contains("--list"));
    assert!(fails(&["set-default", "--undo", "--list"]).contains("不能一起用"));
    assert!(fails(&["set-default", "gif", "-gif"]).contains("一种格式也不剩"));
}

#[test]
fn the_help_mentions_set_default_and_its_options() {
    for word in [
        "pikna set-default",
        "--list",
        "--undo",
        "default_app.formats",
    ] {
        assert!(help().contains(word), "{word}");
    }
}

#[test]
fn the_keys_listing_shows_the_defaults_and_the_users_changes() {
    let (dir, settings) = temp_settings(
        "keys",
        Some("[keys]\n\"G\" = \"grayscale\"\n\"Banana\" = \"next\"\n"),
    );
    let (text, problems) = keys_report(&settings);
    let triggers = |command: &str| -> Vec<String> {
        let line = text
            .lines()
            .find(|l| l.starts_with(command))
            .unwrap_or_else(|| panic!("清单里没有 {command}：\n{text}"));
        line.split_whitespace().map(str::to_string).collect()
    };
    assert!(triggers("grayscale").iter().any(|t| t == "g"));
    assert!(
        triggers("next").iter().any(|t| t == "Space"),
        "默认的按键还在"
    );
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("Banana"), "{problems:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn config_tells_where_the_file_is_and_init_makes_one_that_reads_cleanly() {
    let (dir, mut settings) = temp_settings("config", None);
    let path = settings.config_path().unwrap().to_path_buf();
    let (text, code) = config_report(&mut settings, false);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(&path.display().to_string()), "{text}");
    assert!(text.contains("还没有"), "{text}");
    assert!(!path.exists(), "只是看一眼，不该建文件");

    let (text, code) = config_report(&mut settings, true);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("已创建"), "{text}");
    assert!(text.contains("已有"), "{text}");
    assert!(
        text.contains("读取正常"),
        "带说明的模板本身不能有问题：{text}"
    );
    assert!(path.is_file());

    // 已经有了就不动它
    fs::write(&path, "single_instance = true\n").unwrap();
    let (text, code) = config_report(&mut settings, true);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("没有改动"), "{text}");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "single_instance = true\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn config_exits_with_one_and_lists_every_problem_in_line_order() {
    let (dir, mut settings) =
        temp_settings("config-bad", Some("nonsense\n[keys]\n\"X\" = \"nope\"\n"));
    let (text, code) = config_report(&mut settings, false);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("发现 2 处问题"), "{text}");
    let first = text.find("第 1 行").expect("语法错误在清单里");
    let second = text.find("第 3 行").expect("读不懂的命令在清单里");
    assert!(first < second, "{text}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn config_without_a_place_to_keep_it_says_so() {
    let mut settings = Settings::open(None);
    let (text, code) = config_report(&mut settings, true);
    assert_eq!(code, 1);
    assert!(text.contains("PIKNA_CONFIG_DIR"), "{text}");
}

// ---- 命令行水印 ----------------------------------------------------------------

#[test]
fn watermark_text_becomes_one_step_with_defaults() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    let j = job(&["convert", "a.png", "--watermark-text", "pikna"]);
    assert_eq!(j.steps.len(), 1);
    match &j.steps[0] {
        Step::Edit(EditOp::Watermark(tw)) => {
            assert_eq!(tw.opacity, 40, "默认不透明度");
            assert_eq!(tw.margin, 16, "默认边距");
            assert_eq!(tw.pos, pikna_raster::WatermarkPos::BottomRight, "默认右下");
            assert_eq!(tw.color, 0xFFFF_FFFF, "默认白色");
            assert!(tw.w > 0 && tw.h > 0);
        }
        other => panic!("应当是文字水印：{other:?}"),
    }
}

#[test]
fn watermark_modifiers_apply_and_the_group_keeps_the_first_position() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    // 修饰写在前、内容写在后，也是一步
    let j = job(&[
        "convert",
        "a.png",
        "--gray",
        "--watermark-position",
        "tl",
        "--watermark-opacity",
        "70",
        "--watermark-margin",
        "8",
        "--watermark-font-size",
        "20",
        "--watermark-color",
        "red",
        "--watermark-text",
        "x",
        "--invert",
    ]);
    assert_eq!(j.steps.len(), 3);
    assert!(matches!(
        j.steps[0],
        Step::Edit(EditOp::Effect(Fx::Grayscale))
    ));
    match &j.steps[1] {
        Step::Edit(EditOp::Watermark(tw)) => {
            assert_eq!(tw.pos, pikna_raster::WatermarkPos::TopLeft);
            assert_eq!(tw.opacity, 70);
            assert_eq!(tw.margin, 8);
            assert_eq!(tw.color, 0xFFE5_3935);
        }
        other => panic!("应当是文字水印：{other:?}"),
    }
    assert!(matches!(j.steps[2], Step::Edit(EditOp::Effect(Fx::Invert))));
}

#[test]
fn watermark_color_accepts_hex() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    let j = job(&[
        "convert",
        "a.png",
        "--watermark-text",
        "x",
        "--watermark-color",
        "#112233",
    ]);
    match &j.steps[0] {
        Step::Edit(EditOp::Watermark(tw)) => assert_eq!(tw.color, 0xFF11_2233),
        other => panic!("应当是文字水印：{other:?}"),
    }
}

/// 写一张 4×4 红 PNG 当图片水印，返回路径。
fn red_mark_file(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("pikna-cli-wm-{tag}-{}.png", std::process::id()));
    let bmp = pikna_raster::Bitmap::from_argb(4, 4, vec![0xFFFF_0000; 16], true);
    let frame = crate::encode::Frame {
        bmp: &bmp,
        delay: std::time::Duration::ZERO,
    };
    let png = crate::encode::encode(
        &[frame],
        crate::encode::Format::Png,
        &crate::encode::Options::default(),
    )
    .unwrap();
    std::fs::write(&path, png).unwrap();
    path
}

#[test]
fn watermark_image_decodes_once_and_scales_by_percent() {
    let mark = red_mark_file("img");
    let path = mark.to_str().unwrap().to_string();
    let j = job(&[
        "convert",
        "a.png",
        "--watermark-image",
        &path,
        "--watermark-scale",
        "25",
    ]);
    match &j.steps[0] {
        Step::Edit(EditOp::ImageWatermark(iw)) => {
            assert_eq!((iw.mark.w, iw.mark.h), (4, 4));
            assert_eq!(iw.scale, pikna_raster::WatermarkScale::WidthPercent(25));
            // 没写 --watermark-scale 时是原始尺寸
        }
        other => panic!("应当是图片水印：{other:?}"),
    }
    let plain = job(&["convert", "a.png", "--watermark-image", &path]);
    match &plain.steps[0] {
        Step::Edit(EditOp::ImageWatermark(iw)) => {
            assert_eq!(iw.scale, pikna_raster::WatermarkScale::Original);
        }
        other => panic!("应当是图片水印：{other:?}"),
    }
    let _ = std::fs::remove_file(&mark);
}

#[test]
fn watermark_rejects_bad_usage() {
    // 只有修饰没有内容
    let e = fails(&["convert", "a.png", "--watermark-position", "tl"]);
    assert!(e.contains("--watermark-text"), "{e}");
    // 文字与图片同时出现
    let mark = red_mark_file("both");
    let path = mark.to_str().unwrap().to_string();
    let e = fails(&[
        "convert",
        "a.png",
        "--watermark-text",
        "x",
        "--watermark-image",
        &path,
    ]);
    assert!(e.contains("只能选一种"), "{e}");
    // 缩放用在文字上
    let e = fails(&[
        "convert",
        "a.png",
        "--watermark-text",
        "x",
        "--watermark-scale",
        "20",
    ]);
    assert!(e.contains("--watermark-scale"), "{e}");
    // 空文字
    let e = fails(&["convert", "a.png", "--watermark-text", " "]);
    assert!(e.contains("空的"), "{e}");
    // 不认识的位置与颜色
    let e = fails(&[
        "convert",
        "a.png",
        "--watermark-text",
        "x",
        "--watermark-position",
        "middle",
    ]);
    assert!(e.contains("--watermark-position"), "{e}");
    let e = fails(&[
        "convert",
        "a.png",
        "--watermark-text",
        "x",
        "--watermark-color",
        "pink",
    ]);
    assert!(e.contains("--watermark-color"), "{e}");
    // 图片不存在
    let e = fails(&[
        "convert",
        "a.png",
        "--watermark-image",
        "不存在的水印图.png",
    ]);
    assert!(e.contains("--watermark-image"), "{e}");
    let _ = std::fs::remove_file(&mark);
}

#[test]
fn watermark_step_anchors_where_the_content_option_appears() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    // 修饰在 --gray 前、内容在 --gray 后：水印锚在内容出现的地方（灰度之后）
    let j = job(&[
        "convert",
        "a.png",
        "--watermark-position",
        "tl",
        "--gray",
        "--watermark-text",
        "x",
    ]);
    assert_eq!(j.steps.len(), 2);
    assert!(matches!(
        j.steps[0],
        Step::Edit(EditOp::Effect(Fx::Grayscale))
    ));
    assert!(matches!(j.steps[1], Step::Edit(EditOp::Watermark(_))));
}

/// 底图 0xFF33_6699 上与底色的差距够大的像素数（在某区域里）。
fn pixels_away_from_base(bmp: &Bitmap, x0: usize, y0: usize, x1: usize, y1: usize) -> usize {
    let base = 0xFF33_6699u32;
    let mut n = 0;
    for y in y0..y1.min(bmp.h) {
        for x in x0..x1.min(bmp.w) {
            let px = bmp.px[y * bmp.w + x];
            let drift = |a: u32, b: u32| (a as i32 - b as i32).abs();
            let d = drift(px & 0xFF, base & 0xFF)
                + drift((px >> 8) & 0xFF, (base >> 8) & 0xFF)
                + drift((px >> 16) & 0xFF, (base >> 16) & 0xFF);
            if d > 40 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn text_watermark_lands_in_the_output_bottom_right() {
    if !crate::ui::text::Text::new_gray().available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("pikna-cli-wm-text-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("a.png");
    // 160×120：默认字号 32 的墨迹（几十像素宽）放得下，不溢出
    write_png(&input, 160, 120);
    let input_arg = input.display().to_string();
    let out_arg = format!("{}/", dir.join("out").display());
    let code = convert_all(&job(&[
        "convert",
        input_arg.as_str(),
        "-o",
        out_arg.as_str(),
        "--watermark-text",
        "x",
        "--watermark-opacity",
        "100",
    ]));
    assert_eq!(code, 0);
    let bytes = fs::read(dir.join("out").join("a.png")).unwrap();
    let bmp = crate::codec::load_bytes(&bytes, "a.png").unwrap().frames[0]
        .bmp
        .clone();
    assert_eq!((bmp.w, bmp.h), (160, 120));
    // 与输入逐像素对比：改动必须全在右下区域，且右沿贴近边距 16
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let base = 0xFF33_6699u32;
    for y in 0..bmp.h {
        for x in 0..bmp.w {
            if bmp.px[y * bmp.w + x] != base {
                xs.push(x);
                ys.push(y);
            }
        }
    }
    assert!(xs.len() > 20, "墨迹太少：{}", xs.len());
    let (x0, x1) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
    let (y0, y1) = (*ys.iter().min().unwrap(), *ys.iter().max().unwrap());
    assert!(x0 >= 80, "不许越进左半：x0={x0}");
    assert!(y0 >= 50, "不许越进上半：y0={y0}");
    assert!(
        (160 - 16 - 6..=160 - 16).contains(&(x1 + 1)),
        "右沿应贴近边距：x1={x1}"
    );
    assert!(
        (120 - 16 - 6..=120 - 16).contains(&(y1 + 1)),
        "底沿应贴近边距：y1={y1}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn image_watermark_lands_in_the_output_and_positions_per_size() {
    let dir = std::env::temp_dir().join(format!("pikna-cli-wm-img-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // 两个不同尺寸的输入
    let big = dir.join("big.png");
    let small = dir.join("small.png");
    write_png(&big, 80, 60);
    write_png(&small, 40, 30);
    let mark = red_mark_file("e2e");
    let (big_arg, small_arg, mark_arg) = (
        big.display().to_string(),
        small.display().to_string(),
        mark.display().to_string(),
    );
    let out_arg = format!("{}/", dir.join("out").display());
    let code = convert_all(&job(&[
        "convert",
        big_arg.as_str(),
        small_arg.as_str(),
        "-o",
        out_arg.as_str(),
        "--watermark-image",
        mark_arg.as_str(),
        "--watermark-opacity",
        "100",
    ]));
    assert_eq!(code, 0);
    for (name, w, h) in [
        ("big.png", 80usize, 60usize),
        ("small.png", 40usize, 30usize),
    ] {
        let bytes = fs::read(dir.join("out").join(name)).unwrap();
        let bmp = crate::codec::load_bytes(&bytes, name).unwrap().frames[0]
            .bmp
            .clone();
        assert_eq!((bmp.w, bmp.h), (w, h));
        // 4×4 红块原始尺寸放在右下：右下角的中心处必是纯红
        let cx = w - 16 - 2;
        let cy = h - 16 - 2;
        let px = bmp.px[cy * bmp.w + cx];
        assert_eq!(
            px & 0x00FF_FFFF,
            0x00FF_0000,
            "{name} 右下中心应纯红，得 {px:#x}"
        );
        // 左上角不动
        assert_eq!(
            pixels_away_from_base(&bmp, 0, 0, w / 2, h / 2),
            0,
            "{name} 左上角不该动"
        );
    }
    let _ = fs::remove_file(&mark);
    let _ = fs::remove_dir_all(&dir);
}
