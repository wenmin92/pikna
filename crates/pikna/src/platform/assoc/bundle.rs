//! macOS 应用包（`Pikna.app`）的 `Info.plist`：声明 pikna 能打开哪些文件，访达才会在“打开方式”里列出它，
//! 文件与文件夹才能拖到 Dock 图标上。
//!
//! 内容由 [`FAMILIES`] 生成（Windows 与 Linux 登记的也是这张表），提交在
//! `crates/pikna/resources/macos/Info.plist`；测试核对两者一致，加格式时忘了更新会在这里失败。
//! 重新生成：`PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle`。
//! 版本号留作 `@VERSION@`，打包脚本 `tools/make-macos-app.sh` 换成可执行文件自己报的版本。
//!
//! 声明的方式（见 Apple 文档的 `CFBundleDocumentTypes`）：
//! - 系统认识的所有图像（`public.image`）与每一类格式的扩展名，角色是“查看”、优先级是“备选”——
//!   出现在“打开方式”里，但不抢走 Preview 等已有的默认程序；
//! - 压缩包与文件夹的优先级是“无”：不进“打开方式”的菜单（免得每个 ZIP 都问一遍），
//!   但拖到 Dock 图标上能收下，在“其他…”里也选得到。

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use super::{Family, FAMILIES};
use crate::archive;

/// 打包脚本要换掉的版本号占位符。
const VERSION: &str = "@VERSION@";

/// 文件里写进去的应用包标识：反向域名的写法，没有自己的域名就用 GitHub Pages 的。
const IDENTIFIER: &str = "io.github.wenmin92.pikna";

/// 一个 `<string>` 元素里的文字要转义的几个字符。
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn strings(out: &mut String, indent: &str, values: &[&str]) {
    let _ = writeln!(out, "{indent}<array>");
    for value in values {
        let _ = writeln!(out, "{indent}  <string>{}</string>", escape(value));
    }
    let _ = writeln!(out, "{indent}</array>");
}

/// 一项文档类型：名字、角色、优先级，再加扩展名或系统的类型标识。
fn document_type(
    out: &mut String,
    name: &str,
    rank: &str,
    extensions: &[&str],
    content_types: &[&str],
) {
    out.push_str("    <dict>\n");
    let _ = writeln!(
        out,
        "      <key>CFBundleTypeName</key>\n      <string>{}</string>",
        escape(name)
    );
    out.push_str("      <key>CFBundleTypeRole</key>\n      <string>Viewer</string>\n");
    let _ = writeln!(
        out,
        "      <key>LSHandlerRank</key>\n      <string>{rank}</string>"
    );
    if !extensions.is_empty() {
        out.push_str("      <key>CFBundleTypeExtensions</key>\n");
        strings(out, "      ", extensions);
    }
    if !content_types.is_empty() {
        out.push_str("      <key>LSItemContentTypes</key>\n");
        strings(out, "      ", content_types);
    }
    out.push_str("    </dict>\n");
}

/// 要声明的压缩包扩展名：漫画的 CBZ 等已经在上面的类别里，这里是剩下的 ZIP、RAR、7z、TAR 之类。
/// 带点的（`tar.gz`）不写：系统只看最后一个点之后的部分，那样的写法永远对不上，
/// `.tar.gz` 文件认的是 `gz`，那个另有归属，不去声明（`tgz` 与 `txz` 这样的单扩展名照写）。
fn archive_extensions() -> Vec<&'static str> {
    archive::archive_exts()
        .filter(|ext| !ext.starts_with("cb") && !ext.contains('.'))
        .collect()
}

/// 整份 `Info.plist`。
fn info_plist() -> String {
    let mut out = String::new();
    out.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in [
        ("CFBundleDevelopmentRegion", "zh-Hans"),
        ("CFBundleDisplayName", "Pikna"),
        ("CFBundleExecutable", "pikna"),
        ("CFBundleIconFile", "pikna"),
        ("CFBundleIdentifier", IDENTIFIER),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleName", "Pikna"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", VERSION),
        ("CFBundleVersion", VERSION),
        (
            "LSApplicationCategoryType",
            "public.app-category.photography",
        ),
        ("LSMinimumSystemVersion", "11.0"),
    ] {
        let _ = writeln!(
            out,
            "  <key>{key}</key>\n  <string>{}</string>",
            escape(value)
        );
    }
    // 屏幕是高分辨率的就按物理像素画；不写这一项，系统会把窗口当成低分辨率的放大
    out.push_str("  <key>NSHighResolutionCapable</key>\n  <true/>\n");
    out.push_str(
        "  <key>NSHumanReadableCopyright</key>\n  <string>MPL-2.0 · github.com/wenmin92/pikna</string>\n",
    );
    out.push_str("  <key>CFBundleDocumentTypes</key>\n  <array>\n");
    document_type(&mut out, "图像", "Alternate", &[], &["public.image"]);
    for Family { label, exts, .. } in FAMILIES {
        // 提交在仓库里的 Info.plist 是中文类型名，生成时取中文原文（不随界面语言变）
        document_type(&mut out, label.zh(), "Alternate", exts, &[]);
    }
    let archives = archive_extensions();
    document_type(&mut out, "压缩包", "None", &archives, &[]);
    document_type(&mut out, "文件夹", "None", &[], &["public.folder"]);
    out.push_str("  </array>\n</dict>\n</plist>\n");
    out
}

/// 提交在仓库里的那一份。
fn committed_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/macos/Info.plist")
}

#[test]
fn the_committed_info_plist_matches_the_format_table() {
    let wanted = info_plist();
    let path = committed_path();
    if std::env::var_os("PIKNA_UPDATE_DOCS").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &wanted).unwrap();
        return;
    }
    let found = fs::read_to_string(&path).unwrap_or_default();
    assert!(
        found == wanted,
        "{} 与格式表对不上；运行 PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle 重新生成",
        path.display()
    );
}

#[test]
fn every_openable_extension_is_declared_in_the_plist() {
    let text = info_plist();
    for family in FAMILIES {
        for ext in family.exts {
            assert!(
                text.contains(&format!("<string>{ext}</string>")),
                "Info.plist 里没有扩展名 {ext}"
            );
        }
    }
    let archives = archive_extensions();
    assert!(archives.contains(&"zip") && archives.contains(&"7z"));
    for ext in archives {
        assert!(
            text.contains(&format!("<string>{ext}</string>")),
            "Info.plist 里没有压缩包扩展名 {ext}"
        );
    }
}

#[test]
fn the_plist_is_well_formed_enough_for_the_packaging_script() {
    let text = info_plist();
    // 打包脚本只换版本号占位符；两处都得有，且别处不能出现 @（每个占位符头尾各一个）
    assert_eq!(text.matches(VERSION).count(), 2);
    assert_eq!(text.matches('@').count(), 4);
    // 扩展名不带点
    assert!(!text.contains("<string>.") && !text.contains("tar.gz"));
    // 标签成对（粗略核对：打包时 plutil 会真正检查）
    for tag in ["dict", "array", "plist"] {
        assert_eq!(
            text.matches(&format!("<{tag}>")).count() + text.matches(&format!("<{tag} ")).count(),
            text.matches(&format!("</{tag}>")).count(),
            "<{tag}> 没有成对"
        );
    }
    assert!(text.contains("<key>NSHighResolutionCapable</key>\n  <true/>"));
}

#[test]
fn text_is_escaped() {
    assert_eq!(escape("A&B <c>"), "A&amp;B &lt;c&gt;");
}
