use super::*;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn never(_: &OsStr) -> bool {
    false
}

#[test]
fn the_three_options_can_stand_before_or_after_the_path() {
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
    for (fullscreen, slideshow, edit) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
        (true, true, true),
    ] {
        let start = Start {
            fullscreen,
            slideshow,
            edit,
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
