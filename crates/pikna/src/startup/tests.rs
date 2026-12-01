use super::*;
use crate::i18n::{with_lang, Lang};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn never(_: &OsStr) -> bool {
    false
}

#[test]
fn the_gallery_option_is_read_and_handed_to_the_window_that_is_already_open() {
    let (start, paths) = split_with(&args(&["a.jpg", "--gallery"]), false, never).unwrap();
    assert_eq!(
        start,
        Start {
            gallery: true,
            ..Start::default()
        }
    );
    assert_eq!(paths, args(&["a.jpg"]));
    // 同别的选项一起也行
    let (start, _) = split_with(&args(&["--gallery", "--fullscreen", "a"]), false, never).unwrap();
    assert!(start.gallery && start.fullscreen && !start.edit);
    // 单实例开着时，它和别的起始参数一样交给已经开着的窗口，读回来还是它
    let wire = start.to_wire();
    assert_eq!(wire, "fullscreen,gallery");
    assert_eq!(Start::from_wire(&wire), start);
    // Vieas 没有这个选项：斜杠写法里没有它，当路径
    let (start, paths) = split_with(&args(&["/g"]), true, never).unwrap();
    assert_eq!(start, Start::default());
    assert_eq!(paths, args(&["/g"]));
}

#[test]
fn the_options_can_stand_before_or_after_the_path() {
    let (start, paths) = split_with(&args(&["--fullscreen", "a.jpg"]), false, never).unwrap();
    assert_eq!(
        start,
        Start {
            fullscreen: true,
            ..Start::default()
        }
    );
    assert_eq!(paths, args(&["a.jpg"]));
    let (start, paths) =
        split_with(&args(&["a.jpg", "--slideshow", "--edit"]), false, never).unwrap();
    assert_eq!(
        start,
        Start {
            slideshow: true,
            edit: true,
            ..Start::default()
        }
    );
    assert_eq!(paths, args(&["a.jpg"]));
}

#[test]
fn the_new_window_option_is_read_and_is_never_handed_to_another_process() {
    let (start, paths) = split_with(&args(&["--new-window", "--", "a.jpg"]), false, never).unwrap();
    assert_eq!(
        start,
        Start {
            new_window: true,
            ..Start::default()
        }
    );
    assert_eq!(paths, args(&["a.jpg"]));
    // 同别的选项一起也行，放在路径后面也行
    let (start, paths) =
        split_with(&args(&["a.jpg", "--edit", "--new-window"]), false, never).unwrap();
    assert!(start.new_window && start.edit && !start.fullscreen);
    assert_eq!(paths, args(&["a.jpg"]));
    // 它是对自己说的：交给别的进程的写法里没有它，读回来也不会冒出来
    let all = Start {
        fullscreen: true,
        slideshow: true,
        edit: true,
        gallery: true,
        new_window: true,
    };
    assert_eq!(all.to_wire(), "fullscreen,slideshow,edit,gallery");
    assert!(!Start::from_wire("new-window,new_window,fullscreen").new_window);
    assert_eq!(Start::default().to_wire(), "");
    // 路径本身叫 --new-window 时，写在 -- 之后
    let (start, paths) = split_with(&args(&["--", "--new-window"]), false, never).unwrap();
    assert_eq!(start, Start::default());
    assert_eq!(paths, args(&["--new-window"]));
}

#[test]
fn no_options_leaves_everything_as_it_was() {
    let (start, paths) = split_with(&args(&["a.jpg", "b.jpg"]), false, never).unwrap();
    assert_eq!(start, Start::default());
    assert_eq!(paths, args(&["a.jpg", "b.jpg"]));
    let (start, paths) = split_with(&[], true, never).unwrap();
    assert_eq!(start, Start::default());
    assert!(paths.is_empty());
}

#[test]
fn a_typo_is_an_error_not_a_file_name() {
    let why = split_with(&args(&["--fullscren", "a.jpg"]), false, never).unwrap_err();
    assert!(
        why.contains("--fullscren") && why.contains("--help"),
        "{why}"
    );
    // 单个短横线的当路径：文件名可以是 -1.jpg
    let (_, paths) = split_with(&args(&["-1.jpg"]), false, never).unwrap();
    assert_eq!(paths, args(&["-1.jpg"]));
}

#[test]
fn a_typo_is_reported_in_english_too() {
    with_lang(Lang::En, || {
        let why = split_with(&args(&["--fullscren", "a.jpg"]), false, never).unwrap_err();
        assert_eq!(
            why,
            "Unknown option --fullscren (see pikna --help for usage)"
        );
    });
}

#[test]
fn after_a_double_dash_everything_is_a_path() {
    let (start, paths) = split_with(&args(&["--", "--fullscreen", "/f"]), true, never).unwrap();
    assert_eq!(start, Start::default());
    assert_eq!(paths, args(&["--fullscreen", "/f"]));
}

#[test]
fn vieas_switches_work_only_in_dos_style_and_only_when_no_file_has_that_name() {
    let (start, paths) = split_with(&args(&["/F", "C:\\image.bmp", "/v"]), true, never).unwrap();
    assert_eq!(
        start,
        Start {
            fullscreen: true,
            ..Start::default()
        }
    );
    assert_eq!(paths, args(&["C:\\image.bmp"]));
    let (start, _) = split_with(&args(&["/a"]), true, never).unwrap();
    assert!(start.slideshow);
    let (start, _) = split_with(&args(&["/S"]), true, never).unwrap();
    assert!(start.edit);
    // 别的系统上 /f 是根目录下的一个文件
    let (start, paths) = split_with(&args(&["/f"]), false, never).unwrap();
    assert_eq!(start, Start::default());
    assert_eq!(paths, args(&["/f"]));
    // 真有这么个文件：当路径
    let (start, paths) = split_with(&args(&["/f"]), true, |_| true).unwrap();
    assert_eq!(start, Start::default());
    assert_eq!(paths, args(&["/f"]));
    // 别的以斜杠开头的是路径
    let (_, paths) = split_with(&args(&["/tmp/a.png"]), true, never).unwrap();
    assert_eq!(paths, args(&["/tmp/a.png"]));
}

#[test]
fn the_wire_form_round_trips_and_ignores_what_it_does_not_know() {
    for (fullscreen, slideshow, edit, gallery) in [
        (false, false, false, false),
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
        (true, true, true, true),
    ] {
        let start = Start {
            fullscreen,
            slideshow,
            edit,
            gallery,
            ..Start::default()
        };
        assert_eq!(Start::from_wire(&start.to_wire()), start);
    }
    assert_eq!(Start::default().to_wire(), "");
    assert_eq!(
        Start::from_wire(" fullscreen , zoom,edit "),
        Start {
            fullscreen: true,
            edit: true,
            ..Start::default()
        }
    );
    assert_eq!(Start::from_wire(""), Start::default());
}
