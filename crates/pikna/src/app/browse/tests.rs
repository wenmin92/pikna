use super::*;
use crate::source::Pasted;
use crate::startup;

fn abs(rel: &str) -> PathBuf {
    std::path::absolute(rel).unwrap()
}

#[test]
fn a_new_window_is_asked_for_with_the_file_after_a_double_dash() {
    assert_eq!(new_window_args(None), vec![OsString::from("--new-window")]);
    assert_eq!(
        new_window_args(Some(Path::new("--odd.jpg"))),
        ["--new-window", "--", "--odd.jpg"].map(OsString::from)
    );
}

#[test]
fn what_the_new_window_is_told_is_read_back_as_the_same_request() {
    // 走一遍真正的命令行解析：选项认得出来，路径原样留下（哪怕像个选项或带空格），没有别的选项冒出来
    for name in ["a.jpg", "--odd name.jpg", "-1.png"] {
        let args = new_window_args(Some(Path::new(name)));
        let (start, paths) = startup::split(&args).unwrap();
        assert_eq!(
            start,
            startup::Start {
                new_window: true,
                ..startup::Start::default()
            },
            "{name}"
        );
        assert_eq!(paths, vec![OsString::from(name)]);
    }
    let (start, paths) = startup::split(&new_window_args(None)).unwrap();
    assert!(start.new_window && paths.is_empty());
}

#[test]
fn a_picture_stands_in_its_folder_and_an_archive_entry_in_its_archive() {
    let file = abs("pics/trip/a.jpg");
    assert_eq!(
        home_of(&Source::file(&file)),
        Some((abs("pics/trip"), false))
    );

    let archive = abs("pics/book.cbz");
    let entry = Source::Entry {
        archive: archive.clone(),
        name: "p1.png".into(),
    };
    assert_eq!(home_of(&entry), Some((archive, true)));

    // 文档的页站在文档所在的文件夹里
    assert_eq!(
        home_of(&Source::file(&file).only_page(2)),
        Some((abs("pics/trip"), false))
    );

    // 相对路径先变成绝对的：当前目录就是它的文件夹
    assert_eq!(
        home_of(&Source::file("a.jpg")),
        Some((std::env::current_dir().unwrap(), false))
    );
}

/// The archive flag travels with the home, not with the outermost source variant:
/// a document page inside an archive still hops between archives. The flag exists
/// so that the wording never has to ask the disk (a dead network share would take
/// the whole SMB timeout just to answer `is_dir`).
#[test]
fn a_page_inside_an_archive_still_stands_in_the_archive() {
    let archive = abs("pics/book.cbz");
    let entry = Source::Entry {
        archive: archive.clone(),
        name: "doc.pdf".into(),
    };
    assert_eq!(home_of(&entry.only_page(3)), Some((archive, true)));
}

#[test]
fn a_pasted_picture_stands_nowhere() {
    assert_eq!(
        home_of(&Source::Pasted(Pasted::new(vec![1, 2, 3], "png"))),
        None
    );
}

#[test]
fn the_arrival_message_names_the_place_and_says_when_it_came_around() {
    assert_eq!(
        arrival_text(false, "旅行-2024", 38, false),
        "文件夹 旅行-2024 · 38 张"
    );
    assert_eq!(
        arrival_text(true, "book.cbz", 1, false),
        "压缩包 book.cbz · 1 张"
    );
    assert_eq!(arrival_text(false, "a", 2, true), "绕回到文件夹 a · 2 张");
}
