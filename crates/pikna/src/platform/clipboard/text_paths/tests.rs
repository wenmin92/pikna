use std::path::{Path, PathBuf};

use super::{paths_in_text_as, MAX_LINE, MAX_LINES};

fn p(path: &str) -> PathBuf {
    PathBuf::from(path)
}

/// 按 Linux、macOS 的规矩读，主目录是 `/home/u`。
fn unix(text: &str) -> Vec<PathBuf> {
    paths_in_text_as(text, false, Some(Path::new("/home/u")))
}

/// 按 Windows 的规矩读，主目录是 `C:\Users\u`。
fn windows(text: &str) -> Vec<PathBuf> {
    paths_in_text_as(text, true, Some(Path::new(r"C:\Users\u")))
}

#[test]
fn absolute_paths_are_taken_one_per_line_in_order() {
    assert_eq!(
        unix("/home/u/a b.png\n/tmp/图.jpg\n/srv/c.gif"),
        [p("/home/u/a b.png"), p("/tmp/图.jpg"), p("/srv/c.gif")]
    );
    assert_eq!(
        windows("C:\\Users\\u\\图 (1).png\nD:/photos/b.jpg"),
        [p("C:\\Users\\u\\图 (1).png"), p("D:/photos/b.jpg")]
    );
}

#[test]
fn quotes_around_a_path_are_removed() {
    // 资源管理器的“复制为路径”给每个路径套双引号；终端里常见单引号；聊天软件会换成弯引号
    assert_eq!(
        windows("\"C:\\Users\\u\\a b.png\"\r\n\"C:\\Users\\u\\c.png\""),
        [p("C:\\Users\\u\\a b.png"), p("C:\\Users\\u\\c.png")]
    );
    assert_eq!(unix("'/home/u/a b.png'"), [p("/home/u/a b.png")]);
    assert_eq!(unix("“/home/u/a.png”"), [p("/home/u/a.png")]);
    assert_eq!(unix("‘/home/u/a.png’"), [p("/home/u/a.png")]);
    // 引号里头的空白不算
    assert_eq!(unix("\"  /home/u/a.png \""), [p("/home/u/a.png")]);
    // 只有一头的引号不是一对：不是路径
    assert!(unix("\"/home/u/a.png").is_empty());
    assert_eq!(
        unix("/home/u/a.png\""),
        [p("/home/u/a.png\"")],
        "路径尾巴上的引号是文件名的一部分"
    );
}

#[test]
fn relative_paths_and_ordinary_text_are_not_paths() {
    assert!(unix("pictures/a.png").is_empty());
    assert!(unix("./a.png").is_empty());
    assert!(unix("a.png").is_empty());
    assert!(unix("今天天气不错").is_empty());
    assert!(unix("https://example.com/a.png").is_empty());
    assert!(unix("").is_empty());
    assert!(unix("   \n\t\n").is_empty());
    // Windows 的盘符路径在别的系统上不是绝对路径，反过来也是
    assert!(unix("C:\\Users\\u\\a.png").is_empty());
    assert!(windows("/home/u/a.png").is_empty());
    assert!(
        windows("C:a.png").is_empty(),
        "盘符后面没有斜杠是“该盘的当前目录”"
    );
    assert!(windows("1:\\a.png").is_empty());
}

#[test]
fn only_the_lines_that_are_paths_are_kept() {
    assert_eq!(
        unix("看这张图：\n/home/u/a.png\n\n  /home/u/b.png  \n谢谢"),
        [p("/home/u/a.png"), p("/home/u/b.png")]
    );
}

#[test]
fn file_uris_are_decoded() {
    assert_eq!(
        unix("file:///home/u/a%20b.png\nfile:///home/u/%E5%9B%BE.jpg"),
        [p("/home/u/a b.png"), p("/home/u/图.jpg")]
    );
    assert_eq!(
        unix("file://localhost/home/u/a.png\nFILE:///b.png"),
        [p("/home/u/a.png"), p("/b.png")]
    );
    assert_eq!(unix("\"file:///home/u/a.png\""), [p("/home/u/a.png")]);
    // 别的主机上的文件、坏掉的编码都不收
    assert!(unix("file://otherhost/home/u/a.png").is_empty());
    assert!(unix("file:///bad%2.png\nfile:///bad%zz.png").is_empty());
    assert!(unix("file://").is_empty());
}

#[test]
fn windows_file_uris_give_drive_and_network_paths() {
    assert_eq!(
        windows("file:///C:/Users/u/a%20b.png"),
        [p("C:\\Users\\u\\a b.png")]
    );
    assert_eq!(
        windows("file://localhost/C:/x.png"),
        [p("C:\\x.png")],
        "localhost 就是本机"
    );
    assert_eq!(
        windows("file://server/share/a.png"),
        [p("\\\\server\\share\\a.png")]
    );
    assert_eq!(
        windows("file://///server/share/a.png"),
        [p("\\\\server\\share\\a.png")],
        "多写几个斜杠的网络路径"
    );
    // 没有盘符的根路径、只有主机名都指不到文件
    assert!(windows("file:///home/u/a.png").is_empty());
    assert!(windows("file://server").is_empty());
}

#[test]
fn windows_network_paths_are_absolute() {
    assert_eq!(
        windows("\\\\server\\share\\a.png"),
        [p("\\\\server\\share\\a.png")]
    );
    assert_eq!(
        windows("\\\\?\\C:\\Users\\u\\a.png"),
        [p("\\\\?\\C:\\Users\\u\\a.png")]
    );
}

#[test]
fn the_home_shorthand_needs_a_known_home_directory() {
    assert_eq!(
        unix("~/图片/a b.png\n~"),
        [p("/home/u/图片/a b.png"), p("/home/u/")]
    );
    assert_eq!(
        windows("~\\Pictures\\a.png"),
        [PathBuf::from(r"C:\Users\u").join("Pictures\\a.png")]
    );
    // 不知道主目录就没法展开
    assert!(paths_in_text_as("~/a.png", false, None).is_empty());
    // 别人的主目录（~user）与带波浪号的普通文件名不展开
    assert!(unix("~root/a.png").is_empty());
    assert!(unix("~a.png").is_empty());
    // Windows 的写法在别的系统上不展开
    assert!(unix("~\\Pictures").is_empty());
}

#[test]
fn windows_line_endings_are_fine() {
    assert_eq!(
        unix("/a.png\r\n/b.png\r\n"),
        [p("/a.png"), p("/b.png")],
        "行尾的回车不是文件名的一部分"
    );
}

#[test]
fn a_huge_clipboard_text_is_cut_off_instead_of_scanned_to_the_end() {
    let many = "/a.png\n".repeat(MAX_LINES + 50);
    assert_eq!(unix(&many).len(), MAX_LINES);
    let long = format!("/{}", "a".repeat(MAX_LINE));
    assert!(unix(&long).is_empty(), "比路径能有的长度还长的行不是路径");
    assert!(unix("/home/u/a\0b.png").is_empty(), "路径里不会有 NUL");
}
