//! 给文件改名：新名字合不合规矩，以及真正去改。
//!
//! 合不合规矩只看名字本身、不碰磁盘，所以输入一个字查一次也不心疼；会不会撞上别的文件，
//! 要等到真改的那一刻才查（见 [`apply`]）。规矩按当前系统来：Windows 的最严
//! （一排不能用的字符、系统保留的设备名、不能以句点结尾），别的系统只有路径分隔符与空字符不行。

pub mod batch;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cache::Cache;
use crate::folder::FileList;
use crate::i18n::{tr, tr_fmt};
use crate::picture::Picture;
use crate::source::{same_file, Source};

/// 文件名最多多少个字符。各系统的上限都是 255 个存储单位（Windows 按 UTF-16，Linux 按 UTF-8 字节），
/// 输入框先按字符数拦一道，剩下的由 [`check`] 按系统的算法精确地判。
pub const MAX_CHARS: usize = 255;

/// 新名字不能用的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Empty,
    /// 只有句点（`.`、`..` 是目录自己与上一级）。
    Dots,
    /// 名字里有这个字符。
    BadChar(char),
    /// Windows 上不能以句点结尾（去掉空格之后）。
    TrailingDot,
    /// Windows 的设备名（`CON`、`NUL`、`COM1`……），带不带扩展名都不行。
    Reserved(String),
    TooLong,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Empty => f.write_str(tr("名字不能是空的")),
            Problem::Dots => f.write_str(tr("名字不能只有句点")),
            Problem::BadChar(c) if c.is_control() => f.write_str(tr("名字里不能有控制字符")),
            Problem::BadChar(c) => write!(f, "{}", tr_fmt!("名字里不能有“{c}”", c = c)),
            Problem::TrailingDot => f.write_str(tr("名字不能以句点结尾")),
            Problem::Reserved(name) => {
                write!(f, "{}", tr_fmt!("“{name}”是系统保留的名字", name = name))
            }
            Problem::TooLong => write!(
                f,
                "{}",
                tr_fmt!(
                    "名字太长了（最多 {MAX_CHARS} 个字符）",
                    MAX_CHARS = MAX_CHARS
                )
            ),
        }
    }
}

/// 用户键入的名字去掉两头的空白之后的样子：真正拿去改名的是它。
/// （资源管理器也是这么做的；两头的空格几乎都是手滑，Windows 上结尾的空格更是不让用。）
pub fn clean(typed: &str) -> &str {
    typed.trim()
}

/// `name`（已经 [`clean`] 过）能不能当文件名，按当前系统的规矩。
pub fn check(name: &str) -> Result<(), Problem> {
    check_as(name, cfg!(windows))
}

/// 同 [`check`]，规矩按 `windows` 选：Windows 的规矩在别的系统上也能测。
pub fn check_as(name: &str, windows: bool) -> Result<(), Problem> {
    if name.is_empty() {
        return Err(Problem::Empty);
    }
    if name.chars().all(|c| c == '.') {
        return Err(Problem::Dots);
    }
    if let Some(bad) = name.chars().find(|&c| is_bad_char(c, windows)) {
        return Err(Problem::BadChar(bad));
    }
    if windows {
        if name.ends_with('.') {
            return Err(Problem::TrailingDot);
        }
        if let Some(device) = reserved_device(name) {
            return Err(Problem::Reserved(device.to_string()));
        }
    }
    if too_long(name, windows) {
        return Err(Problem::TooLong);
    }
    Ok(())
}

fn is_bad_char(c: char, windows: bool) -> bool {
    match c {
        '/' | '\0' => true,
        '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => windows,
        c => windows && c.is_control(),
    }
}

/// Windows 的设备名：名字里第一个句点之前的那段（忽略大小写与结尾的空格）是设备名，
/// 整个名字就用不得，加上什么扩展名都一样。返回那一段原样的写法。
fn reserved_device(name: &str) -> Option<&str> {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    let numbered = |prefix: &str| {
        upper
            .strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    let device = matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT");
    device.then_some(stem)
}

fn too_long(name: &str, windows: bool) -> bool {
    if windows {
        name.encode_utf16().count() > MAX_CHARS
    } else {
        name.len() > MAX_CHARS
    }
}

/// 名字里扩展名之前那段有几个字符（只有一个点开头的隐藏文件、没有扩展名的，整个名字都算）。
/// 改名面板打开时选中这一段，直接键入就换掉名字、留下扩展名。
pub fn stem_chars(name: &str) -> usize {
    match name.rfind('.') {
        Some(at) if at > 0 => name[..at].chars().count(),
        _ => name.chars().count(),
    }
}

/// 把 `from` 改成同一个文件夹里叫 `name`（已经 [`clean`]、[`check`] 过）的文件，返回新路径。
///
/// 目标已经有别的文件就不改：`fs::rename` 在 Windows 与 Unix 上都会悄悄把对方覆盖掉，
/// 这里不允许。只改大小写时（在不区分大小写的文件系统上目标就是它自己）照改。
pub fn apply(from: &Path, name: &str) -> Result<PathBuf, String> {
    let to = from.with_file_name(name);
    if to.symlink_metadata().is_ok() && !same_file(from, &to) {
        return Err(tr_fmt!("这个文件夹里已经有叫“{name}”的文件了", name = name));
    }
    fs::rename(from, &to).map_err(|e| explain(&e))?;
    Ok(to)
}

/// 一个或一批文件已经被改了名（见 [`apply`]、[`batch::execute`]；`moves` 是每个文件的旧路径与新路径）：
/// 让各处记着的名字都跟上。
/// - 翻页的列表：条目换成新路径，并按新名字重新排位，当前位置随它的文件走；
/// - 解码缓存：条目改挂到新名字下，翻回来时不必重新解码；
/// - 图里记着的 JPEG 来源：无损保存要回头读原文件，得知道它现在叫什么。
///   `pictures` 是还在用的那些图（当前图与撤销历史里的各步）。
///
/// 对调（a↔b）、首尾相接的改名里，一个文件的新路径正是别的文件的旧路径，
/// 所以列表与缓存都是整批一起换的，不是一项项换。
///
/// `current` 是改名之前列表里当前那个文件的路径：`pictures` 都来自它，
/// 它们记着的 JPEG 来源只跟着它自己那一项走，不能再按别的项各告知一遍（对调时会又被换回去）。
pub fn follow_many<'a>(
    moves: &[batch::Move],
    current: Option<&Path>,
    list: &mut FileList,
    cache: &mut Cache,
    pictures: impl Iterator<Item = &'a Arc<Picture>>,
) {
    let pairs: Vec<(Source, Source)> = moves
        .iter()
        .map(|(from, to)| (Source::file(from), Source::file(to)))
        .collect();
    list.rename_many(moves);
    cache.rekey_many(&pairs);
    let own = current.and_then(|cur| moves.iter().find(|(from, _)| from == cur));
    if let Some((from, to)) = own {
        let (old, new) = (Source::file(from), Source::file(to));
        for origin in pictures.filter_map(|pic| pic.origin.as_ref()) {
            origin.moved(&old, &new);
        }
    }
}

/// 系统的错误翻成用户看得懂的话。
fn explain(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => tr("这个文件已经不在原来的位置了").into(),
        io::ErrorKind::PermissionDenied => {
            tr("没有权限给它改名（文件是只读的，或者文件夹不让改）").into()
        }
        io::ErrorKind::ReadOnlyFilesystem => tr("这个位置是只读的，不能改名").into(),
        _ if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) => {
            tr("文件正被别的程序占用着，关掉那个程序再试").into()
        }
        _ => tr_fmt!("改名没有成功：{e}", e = e),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::cache::{stamp_of, Slot};
    use crate::edit::EditOp;
    use crate::folder::Order;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};
    use crate::lossless::{self, Orient};

    /// 48×32 的 JPEG。
    const JPEG: &[u8] = include_bytes!("../tests/lossless/b420-48x32.jpg");

    /// 一个独占的临时文件夹，用完即删。
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pikna-rename-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn add(&self, name: &str, data: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, data).unwrap();
            path
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ordinary_names_pass_on_every_system() {
        for name in [
            "photo.jpg",
            "照片 2024.png",
            "a.b.c.webp",
            ".hidden",
            "noext",
            "x-y_z (1).gif",
            "CONSOLE.png",
            "com10.png",
            "nul_.png",
            "COM0.png",
            "LPT.png",
        ] {
            for windows in [false, true] {
                assert_eq!(
                    check_as(name, windows),
                    Ok(()),
                    "{name}（windows={windows}）"
                );
            }
        }
    }

    #[test]
    fn an_empty_name_or_one_made_of_dots_is_refused_everywhere() {
        for windows in [false, true] {
            assert_eq!(check_as("", windows), Err(Problem::Empty));
            for dots in [".", "..", "..."] {
                assert_eq!(check_as(dots, windows), Err(Problem::Dots), "{dots}");
            }
        }
    }

    #[test]
    fn path_separators_and_nul_are_refused_everywhere() {
        for c in ['/', '\0'] {
            for windows in [false, true] {
                let name = format!("a{c}b.png");
                assert_eq!(check_as(&name, windows), Err(Problem::BadChar(c)));
            }
        }
        // 反斜杠只在 Windows 上是分隔符；别处它就是个普通字符
        assert_eq!(check_as("a\\b.png", true), Err(Problem::BadChar('\\')));
        assert_eq!(check_as("a\\b.png", false), Ok(()));
    }

    #[test]
    fn windows_also_refuses_the_characters_its_file_system_cannot_store() {
        for c in [':', '*', '?', '"', '<', '>', '|', '\u{1}', '\n', '\u{1f}'] {
            let name = format!("a{c}b.png");
            assert_eq!(check_as(&name, true), Err(Problem::BadChar(c)), "{c:?}");
            assert_eq!(check_as(&name, false), Ok(()), "别的系统不拦 {c:?}");
        }
    }

    #[test]
    fn windows_device_names_are_refused_with_or_without_an_extension() {
        for name in [
            "CON",
            "con.png",
            "Nul.tar.gz",
            "aux .txt",
            "COM1.png",
            "lpt9.jpg",
            "CONIN$",
            "conout$.png",
            "PRN",
        ] {
            assert!(
                matches!(check_as(name, true), Err(Problem::Reserved(_))),
                "{name}"
            );
            assert_eq!(check_as(name, false), Ok(()), "别的系统不拦 {name}");
        }
        // 提示里原样说出用户写的那一段
        assert_eq!(
            check_as("Con.png", true),
            Err(Problem::Reserved("Con".into()))
        );
    }

    #[test]
    fn a_trailing_dot_is_a_windows_only_problem() {
        assert_eq!(check_as("photo.", true), Err(Problem::TrailingDot));
        assert_eq!(check_as("photo.", false), Ok(()));
    }

    #[test]
    fn the_length_limit_counts_what_the_system_stores() {
        let longest = "a".repeat(MAX_CHARS);
        let too_many = "a".repeat(MAX_CHARS + 1);
        for windows in [false, true] {
            assert_eq!(check_as(&longest, windows), Ok(()));
            assert_eq!(check_as(&too_many, windows), Err(Problem::TooLong));
        }
        // 汉字在 Windows 上占一个单位，在别处按 UTF-8 占三个字节
        let han = "照".repeat(100);
        assert_eq!(check_as(&han, true), Ok(()));
        assert_eq!(check_as(&han, false), Err(Problem::TooLong));
    }

    #[test]
    fn every_problem_explains_itself() {
        assert_eq!(Problem::Empty.to_string(), "名字不能是空的");
        assert_eq!(Problem::BadChar('?').to_string(), "名字里不能有“?”");
        assert_eq!(Problem::BadChar('\n').to_string(), "名字里不能有控制字符");
        assert_eq!(
            Problem::Reserved("CON".into()).to_string(),
            "“CON”是系统保留的名字"
        );
        assert!(Problem::TooLong.to_string().contains("255"));
        assert!(!Problem::Dots.to_string().is_empty());
        assert!(!Problem::TrailingDot.to_string().is_empty());
    }

    #[test]
    fn every_problem_explains_itself_in_english_too() {
        with_lang(Lang::En, || {
            assert_eq!(Problem::Empty.to_string(), "The name can’t be empty");
            assert_eq!(Problem::Dots.to_string(), "The name can’t be just dots");
            assert_eq!(
                Problem::BadChar('?').to_string(),
                "The name can’t contain “?”"
            );
            assert_eq!(
                Problem::BadChar('\n').to_string(),
                "The name can’t contain control characters"
            );
            assert_eq!(
                Problem::TrailingDot.to_string(),
                "The name can’t end with a dot"
            );
            assert_eq!(
                Problem::Reserved("CON".into()).to_string(),
                "“CON” is a reserved system name"
            );
            let long = Problem::TooLong.to_string();
            assert!(
                long.starts_with("The name is too long (at most 255"),
                "{long}"
            );
            assert!(!has_cjk(&long), "{long}");
        });
    }

    #[test]
    fn a_rename_that_fails_says_why_in_english_too() {
        let dir = Dir::new("english");
        let a = dir.add("a.png", b"A");
        dir.add("b.png", b"B");
        with_lang(Lang::En, || {
            let taken = apply(&a, "b.png").unwrap_err();
            assert_eq!(taken, "A file named “b.png” already exists in this folder");
            let gone = apply(&dir.0.join("missing.png"), "c.png").unwrap_err();
            assert_eq!(gone, "This file is no longer where it was");
            assert_eq!(
                explain(&io::Error::from(io::ErrorKind::PermissionDenied)),
                "No permission to rename it (the file is read-only, or the folder doesn’t allow it)"
            );
            assert_eq!(
                explain(&io::Error::from(io::ErrorKind::ReadOnlyFilesystem)),
                "This location is read-only, so it can’t be renamed"
            );
            let other = explain(&io::Error::from(io::ErrorKind::TimedOut));
            assert!(other.starts_with("Rename failed: "), "{other}");
        });
    }

    #[test]
    fn surrounding_whitespace_is_not_part_of_the_name() {
        assert_eq!(clean("  a.jpg \t"), "a.jpg");
        assert_eq!(clean("　全角空格.png　"), "全角空格.png");
        assert_eq!(clean("a b.jpg"), "a b.jpg");
        assert_eq!(clean("   "), "");
    }

    #[test]
    fn the_stem_is_everything_before_the_last_dot() {
        assert_eq!(stem_chars("photo.jpg"), 5);
        assert_eq!(stem_chars("照片.png"), 2);
        assert_eq!(stem_chars("a.tar.gz"), 5);
        assert_eq!(stem_chars(".hidden"), 7);
        assert_eq!(stem_chars("noext"), 5);
        assert_eq!(stem_chars("a."), 1);
        assert_eq!(stem_chars(""), 0);
    }

    #[test]
    fn renaming_moves_the_file_inside_its_folder() {
        let dir = Dir::new("move");
        let from = dir.add("a.png", b"pixels");
        let to = apply(&from, "b.png").unwrap();
        assert_eq!(to, dir.0.join("b.png"));
        assert_eq!(dir.names(), ["b.png"]);
        assert_eq!(fs::read(&to).unwrap(), b"pixels");
    }

    #[test]
    fn a_name_that_is_taken_is_never_overwritten() {
        let dir = Dir::new("taken");
        let a = dir.add("a.png", b"A");
        let b = dir.add("b.png", b"B");
        let why = apply(&a, "b.png").unwrap_err();
        assert!(why.contains("已经有叫“b.png”的文件"), "{why}");
        assert_eq!(fs::read(&a).unwrap(), b"A");
        assert_eq!(fs::read(&b).unwrap(), b"B");
    }

    #[test]
    fn changing_only_the_case_is_allowed() {
        let dir = Dir::new("case");
        let from = dir.add("case.png", b"x");
        let to = apply(&from, "CASE.png").unwrap();
        assert_eq!(to, dir.0.join("CASE.png"));
        // 不区分大小写的文件系统上目标“已存在”的就是它自己；区分的话本来就是两个名字。
        // 不论哪种，改完文件夹里只剩新写法这一个
        assert_eq!(dir.names(), ["CASE.png"]);
    }

    #[test]
    fn a_file_that_has_gone_is_reported_in_words() {
        let dir = Dir::new("gone");
        let why = apply(&dir.0.join("missing.png"), "b.png").unwrap_err();
        assert!(why.contains("不在原来的位置"), "{why}");
        assert!(dir.names().is_empty());
    }

    #[test]
    fn every_place_that_remembers_the_name_follows_a_rename() {
        let dir = Dir::new("follow");
        let a = dir.add("a.jpg", JPEG);
        dir.add("b.jpg", JPEG);
        let mut list = FileList::open(&a, Order::default()).unwrap();
        assert_eq!(list.position(), 0);
        // 解码过的图在缓存里，旋转过的那一步在撤销历史里：它们都记着来源文件的名字
        let pic = Arc::new(Picture::load(&Source::file(&a)).unwrap());
        let mut cache = Cache::new(1 << 26);
        let old = Source::file(&a);
        cache.put(old.clone(), stamp_of(&old), Slot::Ready(pic.clone()), &[]);
        let turned = Arc::new(EditOp::RotateRight.apply_to(&pic));

        let to = apply(&a, "z.jpg").unwrap();
        follow_many(
            &[(a.clone(), to.clone())],
            Some(&a),
            &mut list,
            &mut cache,
            [&pic, &turned].into_iter(),
        );

        // 列表：当前项是新名字，按名字排到了 b 的后面
        assert_eq!(list.current(), Some(&Source::file(&to)));
        assert_eq!((list.position(), list.len()), (1, 2));
        // 缓存：新名字下直接命中，旧名字下没有了
        assert!(matches!(
            cache.unvalidated(&Source::file(&to)),
            Some((Slot::Ready(_), _))
        ));
        assert!(cache.unvalidated(&old).is_none());
        // 来源：旋转过的那张仍然能从（改了名的）原文件里无损地重做出来
        let shown = (turned.w as usize, turned.h as usize);
        let origin = turned.origin.as_ref().expect("旋转之后还认得来源");
        let out = origin.render(shown).expect("找得到改了名的原文件");
        assert_eq!(
            out.data,
            lossless::transform(JPEG, Orient::ROTATE_CW).unwrap().data
        );
    }

    #[test]
    fn a_swap_of_two_names_is_followed_everywhere_without_flipping_back() {
        let dir = Dir::new("follow-swap");
        let a = dir.add("a.jpg", JPEG);
        let b = dir.add("b.jpg", JPEG);
        // 两个文件内容一样，修改时间错开：来源是不是跟对了，要靠修改时间才分得出
        fs::OpenOptions::new()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(1000))
            .unwrap();
        let mut list = FileList::open(&a, Order::default()).unwrap();
        let (old_a, old_b) = (Source::file(&a), Source::file(&b));
        let pic_a = Arc::new(Picture::load(&old_a).unwrap());
        let pic_b = Arc::new(Picture::load(&old_b).unwrap());
        let mut cache = Cache::new(1 << 26);
        cache.put(
            old_a.clone(),
            stamp_of(&old_a),
            Slot::Ready(pic_a.clone()),
            &[],
        );
        cache.put(
            old_b.clone(),
            stamp_of(&old_b),
            Slot::Ready(pic_b.clone()),
            &[],
        );
        let turned = Arc::new(EditOp::RotateRight.apply_to(&pic_a));

        let moves = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];
        batch::execute(&moves).unwrap();
        follow_many(
            &moves,
            Some(&a),
            &mut list,
            &mut cache,
            [&pic_a, &turned].into_iter(),
        );

        // 列表：当前项是原来的 a 文件，现在叫 b.jpg，排在第二
        assert_eq!(list.current(), Some(&old_b));
        assert_eq!((list.position(), list.len()), (1, 2));
        // 缓存：各条目跟着自己的文件走了
        let held = |cache: &mut Cache, src: &Source| match cache.unvalidated(src) {
            Some((Slot::Ready(pic), _)) => Some(pic),
            _ => None,
        };
        assert!(Arc::ptr_eq(&held(&mut cache, &old_b).unwrap(), &pic_a));
        assert!(Arc::ptr_eq(&held(&mut cache, &old_a).unwrap(), &pic_b));
        // 来源：旋转过的那张认的是改名后的 b.jpg（原来的 a 文件），能无损地重做出来
        let shown = (turned.w as usize, turned.h as usize);
        let origin = turned.origin.as_ref().expect("旋转之后还认得来源");
        assert!(origin.render(shown).is_ok(), "来源被又换了回去");
    }

    #[test]
    fn a_batch_of_renames_leaves_unrelated_entries_alone() {
        let dir = Dir::new("follow-rest");
        let a = dir.add("a.jpg", JPEG);
        let b = dir.add("b.jpg", JPEG);
        let c = dir.add("c.jpg", JPEG);
        let mut list = FileList::open(&c, Order::default()).unwrap();
        let (old_a, old_b, old_c) = (Source::file(&a), Source::file(&b), Source::file(&c));
        let pic_c = Arc::new(Picture::load(&old_c).unwrap());
        let mut cache = Cache::new(1 << 26);
        for src in [&old_a, &old_c] {
            cache.put(src.clone(), stamp_of(src), Slot::Ready(pic_c.clone()), &[]);
        }

        // 只改 a；当前项 c 与没缓存的 b 都不受影响，也不会被当成要改的
        let to = dir.0.join("z.jpg");
        let moves = vec![(a.clone(), to.clone())];
        batch::execute(&moves).unwrap();
        follow_many(
            &moves,
            Some(&c),
            &mut list,
            &mut cache,
            [&pic_c].into_iter(),
        );

        assert_eq!(list.current(), Some(&old_c));
        let names: Vec<String> = list.sources().iter().map(Source::label).collect();
        assert_eq!(names, ["b.jpg", "c.jpg", "z.jpg"]);
        assert!(cache.unvalidated(&old_a).is_none());
        assert!(matches!(
            cache.unvalidated(&Source::file(&to)),
            Some((Slot::Ready(_), _))
        ));
        assert!(matches!(
            cache.unvalidated(&old_c),
            Some((Slot::Ready(_), _))
        ));
        assert!(cache.unvalidated(&old_b).is_none());
        // 当前图的来源还指着自己的文件
        assert!(pic_c.origin.as_ref().is_none_or(|o| o.is_unchanged()));
    }
}
