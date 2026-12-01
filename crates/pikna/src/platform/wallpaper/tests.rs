use std::path::{Path, PathBuf};

use super::plan::{explain, gvariant_string, macos_script, steps, Desktop, Step};
use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

/// 把一条命令写成一行，好整齐地比对。
fn line(step: &Step) -> String {
    let tail = if step.optional {
        "（可有可无）"
    } else {
        ""
    };
    format!("{} {}{tail}", step.program, step.args.join(" "))
}

fn lines(desktop: Desktop, path: &str) -> Vec<String> {
    steps(desktop, Path::new(path)).iter().map(line).collect()
}

#[test]
fn the_system_takes_jpeg_png_and_bmp_files_as_they_are() {
    for name in ["a.jpg", "a.JPG", "a.jpeg", "b.PNG", "c.bmp", "/x/y z/d.Bmp"] {
        assert!(accepts(Path::new(name)), "{name}");
    }
    for name in [
        "a.webp",
        "a.gif",
        "a.tif",
        "a.heic",
        "a.jxl",
        "a.jpg.txt",
        "jpg",
        "a.",
    ] {
        assert!(!accepts(Path::new(name)), "{name}");
    }
}

#[test]
fn a_file_that_is_not_there_is_refused_before_anything_is_touched() {
    let missing = std::env::temp_dir().join(format!(
        "pikna-no-such-wallpaper-{}.png",
        std::process::id()
    ));
    let err = set(&missing).unwrap_err();
    assert!(err.contains("找不到文件"), "{err}");
    // 目录不是图像文件
    let err = set(&std::env::temp_dir()).unwrap_err();
    assert!(err.contains("找不到文件"), "{err}");
}

#[test]
fn the_desktop_is_told_from_the_session_variable() {
    for (value, want) in [
        ("GNOME", Desktop::Gnome),
        ("ubuntu:GNOME", Desktop::Gnome),
        ("GNOME-Classic:GNOME", Desktop::Gnome),
        ("Unity", Desktop::Gnome),
        ("Budgie:GNOME", Desktop::Gnome),
        ("Pantheon", Desktop::Gnome),
        ("X-Cinnamon", Desktop::Cinnamon),
        ("MATE", Desktop::Mate),
        ("KDE", Desktop::Kde),
        ("plasma:KDE", Desktop::Kde),
        ("XFCE", Desktop::Other),
        ("LXQt", Desktop::Other),
        ("sway", Desktop::Other),
        ("", Desktop::Other),
        // 只认整项，不认子串
        ("my-gnomeish-thing", Desktop::Other),
    ] {
        assert_eq!(Desktop::from_env(value), want, "{value:?}");
    }
}

#[test]
fn gnome_gets_the_picture_for_both_the_light_and_the_dark_theme() {
    assert_eq!(
        lines(Desktop::Gnome, "/home/u/pics/a b.jpg"),
        [
            "gsettings set org.gnome.desktop.background picture-options 'zoom'",
            "gsettings set org.gnome.desktop.background picture-uri 'file:///home/u/pics/a%20b.jpg'",
            "gsettings set org.gnome.desktop.background picture-uri-dark 'file:///home/u/pics/a%20b.jpg'（可有可无）",
        ]
    );
}

#[test]
fn the_other_gnome_family_desktops_use_their_own_keys() {
    assert_eq!(
        lines(Desktop::Cinnamon, "/p/a.png"),
        [
            "gsettings set org.cinnamon.desktop.background picture-options 'zoom'",
            "gsettings set org.cinnamon.desktop.background picture-uri 'file:///p/a.png'",
        ]
    );
    // MATE 要的是路径，不是 URI
    assert_eq!(
        lines(Desktop::Mate, "/p/a b.png"),
        [
            "gsettings set org.mate.background picture-options 'zoom'",
            "gsettings set org.mate.background picture-filename '/p/a b.png'",
        ]
    );
}

#[test]
fn kde_and_the_rest_take_the_plain_path() {
    assert_eq!(
        lines(Desktop::Kde, "/p/a b.png"),
        ["plasma-apply-wallpaperimage /p/a b.png"]
    );
    assert_eq!(
        lines(Desktop::Other, "/p/a b.png"),
        ["feh --bg-fill /p/a b.png"]
    );
    // 路径是作为一个参数交给程序的（不经过 shell），带空格也不会被拆开
    let step = &steps(Desktop::Kde, Path::new("/p/a b.png"))[0];
    assert_eq!(step.args, ["/p/a b.png"]);
}

#[test]
fn gvariant_strings_escape_quotes_and_backslashes() {
    assert_eq!(gvariant_string("zoom"), "'zoom'");
    assert_eq!(gvariant_string(""), "''");
    assert_eq!(gvariant_string("it's"), r"'it\'s'");
    assert_eq!(gvariant_string(r"a\b"), r"'a\\b'");
    // MATE 的值是原样的路径：撇号、反斜杠都不会提前结束字符串
    assert_eq!(
        lines(Desktop::Mate, "/p/it's a\\b.png")[1],
        r"gsettings set org.mate.background picture-filename '/p/it\'s a\\b.png'"
    );
    // 图里中文的名字不受影响
    assert_eq!(gvariant_string("图.jpg"), "'图.jpg'");
}

#[test]
fn macos_sets_every_desktop_through_system_events() {
    assert_eq!(
        macos_script(Path::new("/Users/u/a b.jpg")),
        "tell application \"System Events\" to tell every desktop to set picture to \"/Users/u/a b.jpg\""
    );
    // 路径里的引号与反斜杠要转义
    let script = macos_script(&PathBuf::from("/tmp/we\"ird\\.png"));
    assert!(
        script.ends_with(r#"set picture to "/tmp/we\"ird\\.png""#),
        "{script}"
    );
}

#[test]
fn failures_say_what_to_install_where_that_helps() {
    assert_eq!(
        explain(Desktop::Gnome, "GNOME", "gsettings 没有成功"),
        "gsettings 没有成功"
    );
    assert!(
        explain(Desktop::Kde, "KDE", "无法启动 plasma-apply-wallpaperimage")
            .contains("Plasma 5.25")
    );
    let other = explain(Desktop::Other, "XFCE", "无法启动 feh：找不到");
    assert!(
        other.contains("XFCE") && other.contains("feh") && other.contains("手动"),
        "{other}"
    );
    assert!(explain(Desktop::Other, "", "x").contains("未知"));
}

#[test]
fn in_english_failures_say_what_to_install_where_that_helps() {
    with_lang(Lang::En, || {
        assert_eq!(
            explain(Desktop::Gnome, "GNOME", "gsettings failed"),
            "gsettings failed"
        );
        let kde = explain(
            Desktop::Kde,
            "KDE",
            "Can’t start plasma-apply-wallpaperimage",
        );
        assert!(
            kde.starts_with("Can’t start plasma-apply-wallpaperimage (requires")
                && kde.contains("Plasma 5.25"),
            "{kde}"
        );
        let other = explain(Desktop::Other, "XFCE", "Can’t start feh: not found");
        assert!(
            other.contains("(XFCE)") && other.contains("feh") && other.contains("by hand"),
            "{other}"
        );
        let unknown = explain(Desktop::Other, "", "x");
        assert!(unknown.contains("(unknown)"), "{unknown}");
        for text in [&kde, &other, &unknown] {
            assert!(!has_cjk(text), "{text}");
        }
        // 文件不在：先于任何改动报
        let missing = std::env::temp_dir().join(format!(
            "pikna-no-such-wallpaper-{}.png",
            std::process::id()
        ));
        let err = set(&missing).unwrap_err();
        assert!(err.starts_with("File not found: "), "{err}");
    });
}
