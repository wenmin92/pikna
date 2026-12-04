//! macOS 应用包（`Pikna.app`）的 `Info.plist`：声明 pikna 能打开哪些文件，访达才会在“打开方式”里列出它，
//! 文件与文件夹才能拖到 Dock 图标上。
//!
//! 内容由 [`FAMILIES`] 生成（Windows 与 Linux 登记的也是这张表），提交在
//! `crates/pikna/resources/macos/Info.plist`；测试核对两者一致，加格式时忘了更新会在这里失败。
//! 重新生成：`PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle`。
//! 版本号留作 `@VERSION@`，打包脚本 `tools/make-macos-app.sh` 换成可执行文件自己报的版本。
//!
//! 语言：开发区域是 `en`，Info.plist 里的文档类型名写英文（任何语言的 Mac 上都有这一份底）；
//! 中文名放在 `zh-Hans.lproj/InfoPlist.strings` 里（`"English" = "中文";`，系统按英文名查），
//! 同样由 [`FAMILIES`] 生成、由测试核对，打包脚本把它放进应用包。
//! 这套本地化没有在真机上验证过：结构与语法在 CI 的 Mac 上检查（`plutil -lint`），
//! 但中文系统里访达的“种类”一栏真的显示中文，没有人看过。
//!
//! 声明的方式（见 Apple 文档的 `CFBundleDocumentTypes`）：
//! - 系统认识的所有图像（`public.image`）与每一类格式的扩展名，角色是“查看”、优先级是“备选”——
//!   出现在“打开方式”里，但不抢走 Preview 等已有的默认程序；
//! - 压缩包与文件夹的优先级是“无”：不进“打开方式”的菜单（免得每个 ZIP 都问一遍），
//!   但拖到 Dock 图标上能收下，在“其他…”里也选得到。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use super::{Family, FAMILIES};
use crate::archive;
use crate::i18n::reason::has_han;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

/// 打包脚本要换掉的版本号占位符。
const VERSION: &str = "@VERSION@";

/// 应用包支持的界面语言（`CFBundleLocalizations`）：英文是开发区域，中文有自己的 `.lproj`。
const LOCALIZATIONS: [&str; 2] = ["en", "zh-Hans"];

/// 几个不属于格式表的文档类型的名字：（英文，中文）。
const IMAGES: (&str, &str) = ("Images", "图像");
const ARCHIVES: (&str, &str) = ("Archives", "压缩包");
const FOLDERS: (&str, &str) = ("Folders", "文件夹");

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

/// 格式表里每一类的类型名：（英文，中文）。英文取语言包里的译文（`PNG image`），不随当前的界面语言变。
fn family_names() -> Vec<(String, String)> {
    FAMILIES
        .iter()
        .map(|family| {
            let en = with_lang(Lang::En, || family.label.tr());
            (en.to_string(), family.label.zh().to_string())
        })
        .collect()
}

/// 所有文档类型的名字：（英文，中文），按它们在 `Info.plist` 里出现的次序。
fn type_names() -> Vec<(String, String)> {
    let own = |(en, zh): (&str, &str)| (en.to_string(), zh.to_string());
    let mut names = vec![own(IMAGES)];
    names.extend(family_names());
    names.extend([own(ARCHIVES), own(FOLDERS)]);
    names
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
        ("CFBundleDevelopmentRegion", "en"),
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
    // 应用包带哪几种语言：系统按用户的语言偏好在里面挑，没有合适的就用开发区域（en）
    out.push_str("  <key>CFBundleLocalizations</key>\n");
    strings(&mut out, "  ", &LOCALIZATIONS);
    out.push_str("  <key>CFBundleDocumentTypes</key>\n  <array>\n");
    // 类型名次序与 `type_names()` 一致：图像、格式表里每一类、压缩包、文件夹
    let names = type_names();
    document_type(&mut out, &names[0].0, "Alternate", &[], &["public.image"]);
    for (Family { exts, .. }, (en, _)) in FAMILIES.iter().zip(&names[1..]) {
        document_type(&mut out, en, "Alternate", exts, &[]);
    }
    let archives = archive_extensions();
    document_type(&mut out, ARCHIVES.0, "None", &archives, &[]);
    document_type(&mut out, FOLDERS.0, "None", &[], &["public.folder"]);
    out.push_str("  </array>\n</dict>\n</plist>\n");
    out
}

/// `.strings` 文件里一个字符串的写法：反斜杠与双引号转义。
fn quote(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 英文名对中文名：`zh-Hans.lproj/InfoPlist.strings` 按英文名（Info.plist 里写的）查出中文名。
/// 两类的英文名相同的话只写一次（测试保证它们的中文名也相同，否则查哪个都不对）。
fn zh_names() -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    for (en, zh) in type_names() {
        names.entry(en).or_insert(zh);
    }
    names
}

/// 整份 `zh-Hans.lproj/InfoPlist.strings`（UTF-8，不带 BOM）。
fn zh_strings() -> String {
    let mut out = String::from(
        "/* 由 platform/assoc/bundle.rs 的测试生成，别手改：改了格式表，\n   运行 PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle 重新生成 */\n",
    );
    for (en, zh) in zh_names() {
        let _ = writeln!(out, "\"{}\" = \"{}\";", quote(&en), quote(&zh));
    }
    out
}

/// 提交在仓库里的 `Info.plist`。
fn committed_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/macos/Info.plist")
}

/// 提交在仓库里的中文名对照。
fn committed_strings_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources/macos/zh-Hans.lproj/InfoPlist.strings")
}

/// 生成的内容与提交的那份一致；设了 `PIKNA_UPDATE_DOCS` 就改写那份。
fn matches_committed(path: &Path, wanted: &str) {
    if std::env::var_os("PIKNA_UPDATE_DOCS").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, wanted).unwrap();
        return;
    }
    let found = fs::read_to_string(path).unwrap_or_default();
    assert!(
        found == wanted,
        "{} 与格式表对不上；运行 PIKNA_UPDATE_DOCS=1 cargo test -p pikna --bins -- assoc::bundle 重新生成",
        path.display()
    );
}

#[test]
fn the_committed_info_plist_matches_the_format_table() {
    matches_committed(&committed_path(), &info_plist());
}

#[test]
fn the_committed_chinese_names_match_the_format_table() {
    matches_committed(&committed_strings_path(), &zh_strings());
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
    assert_eq!(quote("a\"b\\c"), "a\\\"b\\\\c");
}

#[test]
fn the_plist_is_english_and_names_both_languages() {
    let text = info_plist();
    // 开发区域是英文：Info.plist 里的字是什么语言的 Mac 上都有的底，里面一个汉字都不该有
    assert!(
        text.contains("<key>CFBundleDevelopmentRegion</key>\n  <string>en</string>"),
        "开发区域要是 en"
    );
    assert!(!has_cjk(&text), "Info.plist 里有汉字");
    // 声明的语言：英文（开发区域）与简体中文（有自己的 .lproj）
    for tag in LOCALIZATIONS {
        assert!(
            text.contains(&format!("    <string>{tag}</string>")),
            "CFBundleLocalizations 里没有 {tag}"
        );
    }
    assert!(text.contains("<key>CFBundleLocalizations</key>"));
}

#[test]
fn every_type_name_has_an_english_name_in_the_plist_and_a_chinese_one_in_the_strings() {
    let plist = info_plist();
    let strings = zh_strings();
    let names = type_names();
    // 图像、格式表里的每一类、压缩包、文件夹
    assert_eq!(names.len(), FAMILIES.len() + 3);
    for (en, zh) in &names {
        assert!(
            !en.is_empty() && en.is_ascii() && !en.contains(['"', '\\']),
            "英文类型名要是朴素的英文：{en:?}"
        );
        assert!(has_han(zh), "{en}：中文类型名里没有汉字：{zh:?}");
        assert!(
            plist.contains(&format!("<string>{en}</string>")),
            "Info.plist 里没有类型名 {en}"
        );
        assert!(
            strings.contains(&format!("\"{en}\" = \"{zh}\";\n")),
            "InfoPlist.strings 里没有 {en}"
        );
    }
}

#[test]
fn two_types_with_the_same_english_name_have_the_same_chinese_name() {
    // 系统按英文名查中文名：同名而中文不同的话，其中一类会显示成另一类的名字
    let mut seen = BTreeMap::new();
    let mut repeats = 0;
    for (en, zh) in type_names() {
        if let Some(first) = seen.insert(en.clone(), zh.clone()) {
            assert_eq!(first, zh, "{en} 对应了两个中文名");
            repeats += 1;
        }
    }
    // 同名的几类只在对照里写一次
    assert_eq!(zh_names().len() + repeats, type_names().len());
}

#[test]
fn the_chinese_names_file_is_a_well_formed_strings_file() {
    let text = zh_strings();
    assert!(!text.starts_with('\u{feff}'), "UTF-8，不带 BOM");
    assert!(text.starts_with("/*") && text.contains("*/\n"));
    // 注释之后每行一条 `"英文" = "中文";`
    let body = text.split_once("*/\n").unwrap().1;
    assert_eq!(body.lines().count(), zh_names().len());
    for line in body.lines() {
        assert!(
            line.starts_with('"') && line.ends_with("\";") && line.contains("\" = \""),
            "{line}"
        );
    }
}
