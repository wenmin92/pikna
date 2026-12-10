//! Linux / BSD：登记默认看图软件，就是照 freedesktop 的几份规范写三个文件。
//!
//! - `$XDG_DATA_HOME/applications/pikna.desktop`：桌面入口，写明能打开哪些 MIME 类型；
//! - `$XDG_DATA_HOME/icons/hicolor/256x256/apps/pikna.png`：它的图标；
//! - `$XDG_CONFIG_HOME/mimeapps.list`：用户自己的默认程序表，把 pikna 排到各图像类型的最前面。
//!
//! 只动当前用户自己的文件，不碰系统目录，也不需要 root。是“排到最前面”而不是整个替换：
//! 原来的默认程序留在后面当备选，撤销时只把 pikna 摘掉，就恢复成原样。
//!
//! 文本处理都是纯函数，位置从环境变量推出来；这个模块在 Windows 上也编译，只为让它们的测试能在开发机上跑。

#![cfg_attr(windows, allow(dead_code))]

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{enabled_families, Family, OPEN_WITH_ONLY};
use crate::i18n::{tr, tr_fmt};
use crate::platform::appicon;

/// 桌面入口文件的名字，同时也是它在默认程序表里的 id。
const DESKTOP_ID: &str = "pikna.desktop";
const ICON_NAME: &str = "pikna";
/// 默认程序表里我们会动的两个组：默认程序，与“另外也能打开”的补充。
const DEFAULTS: &str = "Default Applications";
const ADDED: &str = "Added Associations";

/// 要写的几个位置。
#[derive(Debug, PartialEq, Eq)]
struct Layout {
    /// 放 `.desktop` 文件的目录。
    applications: PathBuf,
    /// 图标文件（完整路径）。
    icon: PathBuf,
    /// 用户的默认程序表。
    mimeapps: PathBuf,
}

impl Layout {
    fn new(data_home: &Path, config_home: &Path) -> Layout {
        Layout {
            applications: data_home.join("applications"),
            icon: data_home
                .join("icons")
                .join("hicolor")
                .join("256x256")
                .join("apps")
                .join(format!("{ICON_NAME}.png")),
            mimeapps: config_home.join("mimeapps.list"),
        }
    }

    /// 按 XDG 基础目录规范找位置：环境变量给了绝对路径就用，否则用 `$HOME` 下的默认位置。
    /// 相对路径按规范要当作没设。
    fn from_env(var: impl Fn(&str) -> Option<OsString>) -> Result<Layout, String> {
        let home = var("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute());
        let base = |name: &str, fallback: &[&str]| -> Result<PathBuf, String> {
            if let Some(dir) = var(name).map(PathBuf::from).filter(|dir| dir.is_absolute()) {
                return Ok(dir);
            }
            let home = home.as_ref().ok_or_else(|| {
                tr_fmt!(
                    "找不到存放文件的位置：{name} 与 HOME 都没有可用的值",
                    name = name
                )
            })?;
            Ok(fallback
                .iter()
                .fold(home.clone(), |dir, part| dir.join(part)))
        };
        Ok(Layout::new(
            &base("XDG_DATA_HOME", &[".local", "share"])?,
            &base("XDG_CONFIG_HOME", &[".config"])?,
        ))
    }

    fn desktop_file(&self) -> PathBuf {
        self.applications.join(DESKTOP_ID)
    }
}

// ---------- 桌面入口 ----------

/// 一个参数写进 `Exec=` 的样子。规范里有两层转义：先按“参数引用”规则——含保留字符的参数要用双引号括起来，
/// 引号里的 `"`、`` ` ``、`$`、`\` 前面加反斜杠，`%` 写成 `%%`；再按“字符串值”规则，把反斜杠全部加倍。
fn exec_arg(arg: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let percent_doubled = arg.replace('%', "%%");
    let quoted = if arg.contains(|c: char| RESERVED.contains(c)) {
        let mut out = String::from("\"");
        for c in percent_doubled.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        out
    } else {
        percent_doubled
    };
    quoted.replace('\\', "\\\\")
}

/// 桌面入口文件的内容。`mimes` 是能打开的 MIME 类型。
fn desktop_entry(exe: &Path, mimes: &[&str]) -> Result<String, String> {
    let exe = exe
        .to_str()
        .ok_or_else(|| tr("程序所在的路径不是合法的文字，没法写进桌面入口文件"))?;
    if exe.contains(['\n', '\r']) {
        return Err(tr("程序所在的路径里有换行，没法写进桌面入口文件").into());
    }
    let mime_list: String = mimes.iter().map(|m| format!("{m};")).collect();
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=pikna\n\
         GenericName=Image Viewer\n\
         GenericName[zh_CN]=看图软件\n\
         Comment=A tiny, fast image viewer\n\
         Comment[zh_CN]=小巧、快速的看图软件\n\
         Keywords=image;picture;photo;viewer;看图;图片;\n\
         Exec={exec} %f\n\
         TryExec={try_exec}\n\
         Icon={ICON_NAME}\n\
         Terminal=false\n\
         StartupNotify=false\n\
         StartupWMClass=pikna\n\
         Categories=Graphics;Viewer;\n\
         MimeType={mime_list}\n", // i18n: keep（桌面入口文件自带各语言的字段，不随界面语言变）
        exec = exec_arg(exe),
        // TryExec 指向的文件没了，桌面环境就会把这个入口藏起来：删了程序不会留下点不开的菜单项
        try_exec = exe.replace('\\', "\\\\"),
    ))
}

// ---------- 默认程序表（mimeapps.list） ----------

/// 一行若是组头 `[名字]`，给出名字。
fn group_name(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.strip_suffix(']')
}

/// `键=值` 行拆成（键，值）；空行、注释与组头都不是。
fn key_value(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim_end(), value.trim()))
}

/// 值是以分号隔开的 desktop 文件 id 列表。
fn ids(value: &str) -> impl Iterator<Item = &str> {
    value.split(';').map(str::trim).filter(|id| !id.is_empty())
}

fn joined<'a>(ids: impl IntoIterator<Item = &'a str>) -> String {
    ids.into_iter().map(|id| format!("{id};")).collect()
}

fn lines_to_text(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// 在“默认程序”组里把 `id` 排到每个 `mimes` 类型的最前面：原来写着别的程序就留在后面，没有这一行就新添。
/// 不认识的行、注释与别的组原样不动。
fn set_defaults(text: &str, mimes: &[&str], id: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let start = match lines.iter().position(|l| group_name(l) == Some(DEFAULTS)) {
        Some(start) => start,
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{DEFAULTS}]"));
            lines.len() - 1
        }
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| group_name(l).is_some())
        .map_or(lines.len(), |i| start + 1 + i);
    // 新添的行接在组内最后一个非空行后面，别把组与组之间的空行隔到它们前面
    let insert_at = lines[start + 1..end]
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map_or(start + 1, |i| start + 2 + i);

    let mut missing = Vec::new();
    for mime in mimes {
        let mut found = false;
        for line in &mut lines[start + 1..end] {
            let Some((key, value)) = key_value(line) else {
                continue;
            };
            if key != *mime {
                continue;
            }
            found = true;
            let rest = ids(value).filter(|existing| *existing != id);
            *line = format!("{key}={}", joined(std::iter::once(id).chain(rest)));
        }
        if !found {
            missing.push(format!("{mime}={id};"));
        }
    }
    lines.splice(insert_at..insert_at, missing);
    lines_to_text(&lines)
}

/// 把 `id` 从“默认程序”与“补充”两个组的每一行里摘掉；摘空了的行整行删去。别的程序与别的组不动。
fn remove_id(text: &str, id: &str) -> String {
    let mut ours = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(name) = group_name(line) {
            ours = name == DEFAULTS || name == ADDED;
        } else if let Some((key, value)) = key_value(line).filter(|_| ours) {
            if ids(value).any(|existing| existing == id) {
                let rest: Vec<&str> = ids(value).filter(|existing| *existing != id).collect();
                if !rest.is_empty() {
                    out.push(format!("{key}={}", joined(rest)));
                }
                continue;
            }
        }
        out.push(line.to_string());
    }
    lines_to_text(&out)
}

// ---------- 写文件 ----------

fn describe(what: &str, path: &Path, e: &io::Error) -> String {
    tr_fmt!(
        "{what} {path}：{error}",
        what = what,
        path = path.display(),
        error = e
    )
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| describe(tr("无法创建目录"), dir, &e))?;
    }
    fs::write(path, bytes).map_err(|e| describe(tr("无法写入"), path, &e))
}

/// 读文本文件；还没有这个文件就当空的。
fn read_or_empty(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(describe(tr("无法读取"), path, &e)),
    }
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(describe(tr("无法删除"), path, &e)),
    }
}

/// 写下桌面入口与图标，并把 pikna 排到默认程序表里 `defaults` 各类型的最前面。
/// `mimes` 都会列进桌面入口（出现在“打开方式”里），`defaults` 是其中真要抢成默认的那几个。
fn register_in(
    layout: &Layout,
    exe: &Path,
    mimes: &[&str],
    defaults: &[&str],
    icon: &[u8],
) -> Result<(), String> {
    let entry = desktop_entry(exe, mimes)?;
    // 先读默认程序表：读不了（比如不是合法的文字）就在动手之前报错，不留下半截登记
    let old = read_or_empty(&layout.mimeapps)?;
    write_file(&layout.desktop_file(), entry.as_bytes())?;
    write_file(&layout.icon, icon)?;
    let new = set_defaults(&old, defaults, DESKTOP_ID);
    // 直接写原文件而不是换一个新文件：用户常把它做成指向点文件仓库的符号链接，换文件会把链接弄断
    write_file(&layout.mimeapps, new.as_bytes())
}

/// 删掉桌面入口与图标，把 pikna 从默认程序表里摘掉。没登记过也不算错，也不去碰不含 pikna 的默认程序表。
fn unregister_in(layout: &Layout) -> Result<(), String> {
    remove_if_exists(&layout.desktop_file())?;
    remove_if_exists(&layout.icon)?;
    let old = read_or_empty(&layout.mimeapps)?;
    if old.contains(DESKTOP_ID) {
        write_file(&layout.mimeapps, remove_id(&old, DESKTOP_ID).as_bytes())?;
    }
    Ok(())
}

/// 请系统重建“哪些程序能打开哪些类型”的缓存，让新的桌面入口马上出现在“打开方式”里。
/// 有这个工具才做，做不成也没关系（默认程序表是直接读的，不靠缓存）。
fn refresh(layout: &Layout) {
    let _ = Command::new("update-desktop-database")
        .arg(&layout.applications)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn real_layout() -> Result<Layout, String> {
    Layout::from_env(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
}

/// 把 pikna 登记为默认看图软件，返回给用户看的说明（第一行是一句话的结果）。
pub fn register(exe: &Path) -> Result<String, String> {
    let layout = real_layout()?;
    let families = enabled_families();
    let mimes_of = |wanted: &dyn Fn(&Family) -> bool| -> Vec<&str> {
        families
            .iter()
            .filter(|(family, _)| wanted(family))
            .flat_map(|(family, _)| family.mimes.iter().copied())
            .collect()
    };
    let mimes = mimes_of(&|_| true);
    let defaults = mimes_of(&|family| !OPEN_WITH_ONLY.contains(&family.id));
    let exts: Vec<&str> = families
        .iter()
        .filter(|(family, _)| !OPEN_WITH_ONLY.contains(&family.id))
        .flat_map(|(_, exts)| exts.iter().copied())
        .collect();
    let open_with: Vec<&str> = families
        .iter()
        .filter(|(family, _)| OPEN_WITH_ONLY.contains(&family.id))
        .flat_map(|(_, exts)| exts.iter().copied())
        .collect();
    register_in(&layout, exe, &mimes, &defaults, appicon::PNG)?;
    refresh(&layout);
    let open_with = if open_with.is_empty() {
        String::new()
    } else {
        tr_fmt!(
            "只列进“打开方式”、没有改默认：{list}（pikna 只把 PDF 一页页画成位图、EPS 里存的预览图，当预览用）\n",
            list = open_with.join(" ")
        )
    };
    Ok(tr_fmt!(
        "已把 pikna 设为默认看图软件（只改了你自己的文件，没有动系统）。\n\
         程序：{exe}\n\
         类型：{count} 种扩展名（{list}）\n\
         {open_with}\
         桌面入口：{desktop}\n\
         默认程序表：{mimeapps}\n\
         想恢复原样：pikna unregister\n",
        exe = exe.display(),
        count = exts.len(),
        list = exts.join(" "),
        open_with = open_with,
        desktop = layout.desktop_file().display(),
        mimeapps = layout.mimeapps.display()
    ))
}

/// 撤销登记：删掉 [`register`] 写下的内容，原来的默认程序自然顶上来。
pub fn unregister() -> Result<String, String> {
    let layout = real_layout()?;
    unregister_in(&layout)?;
    refresh(&layout);
    Ok(tr("已撤销 pikna 的默认程序登记，原来的默认程序已恢复。\n").into())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    /// 测试用的临时目录，用完删掉。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "pikna-xdg-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn layout(&self) -> Layout {
            Layout::new(&self.0.join("data"), &self.0.join("config"))
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const PNG_MIMES: &[&str] = &["image/png", "image/jpeg"];

    #[test]
    fn plain_paths_need_no_quoting() {
        assert_eq!(exec_arg("/usr/bin/pikna"), "/usr/bin/pikna");
        assert_eq!(
            exec_arg("/opt/pikna-1.0/bin/pikna_x"),
            "/opt/pikna-1.0/bin/pikna_x"
        );
    }

    #[test]
    fn paths_with_reserved_characters_are_quoted_and_escaped() {
        assert_eq!(exec_arg("/home/a b/pikna"), "\"/home/a b/pikna\"");
        // 引号里的 " ` $ \ 前加反斜杠，再整体把反斜杠加倍
        assert_eq!(exec_arg("/x/a\"b"), "\"/x/a\\\\\"b\"");
        assert_eq!(exec_arg("/x/$HOME"), "\"/x/\\\\$HOME\"");
        assert_eq!(exec_arg("/x/`id`"), "\"/x/\\\\`id\\\\`\"");
        // 字面的反斜杠要写成四个
        assert_eq!(exec_arg("/x/a\\b c"), "\"/x/a\\\\\\\\b c\"");
        // 括号等也算保留字符
        assert_eq!(exec_arg("/x/(1)"), "\"/x/(1)\"");
    }

    #[test]
    fn a_percent_sign_is_doubled_even_without_quoting() {
        assert_eq!(exec_arg("/x/100%"), "/x/100%%");
        assert_eq!(exec_arg("/x/100% done"), "\"/x/100%% done\"");
    }

    #[test]
    fn the_desktop_entry_has_the_fields_launchers_need() {
        let text = desktop_entry(Path::new("/opt/pikna/pikna"), PNG_MIMES).unwrap();
        assert!(text.starts_with("[Desktop Entry]\n"));
        assert!(text.ends_with('\n'));
        for line in [
            "Type=Application",
            "Name=pikna",
            "Exec=/opt/pikna/pikna %f",
            "TryExec=/opt/pikna/pikna",
            "Icon=pikna",
            "Terminal=false",
            "StartupWMClass=pikna",
            "Categories=Graphics;Viewer;",
            "MimeType=image/png;image/jpeg;",
        ] {
            assert!(text.lines().any(|l| l == line), "缺少 {line}\n{text}");
        }
        assert!(!text.contains("NoDisplay"), "要出现在菜单与“打开方式”里");
    }

    #[test]
    fn the_desktop_entry_quotes_a_path_with_spaces() {
        let text = desktop_entry(Path::new("/home/me/my apps/pikna"), PNG_MIMES).unwrap();
        assert!(text.contains("\nExec=\"/home/me/my apps/pikna\" %f\n"));
        assert!(text.contains("\nTryExec=/home/me/my apps/pikna\n"));
    }

    #[test]
    fn a_path_with_a_newline_cannot_be_written() {
        assert!(desktop_entry(Path::new("/x/a\nb"), PNG_MIMES).is_err());
    }

    #[test]
    fn the_data_and_config_homes_follow_the_xdg_rules() {
        let home = std::env::temp_dir().join("pikna-xdg-home");
        let data = std::env::temp_dir().join("pikna-xdg-data");
        let config = std::env::temp_dir().join("pikna-xdg-config");

        // 都没设：用 HOME 下的默认位置
        let only_home = |name: &str| (name == "HOME").then(|| home.clone().into_os_string());
        let layout = Layout::from_env(only_home).unwrap();
        assert_eq!(
            layout,
            Layout::new(&home.join(".local").join("share"), &home.join(".config"))
        );

        // 设了绝对路径：用设的
        let all = |name: &str| match name {
            "HOME" => Some(home.clone().into_os_string()),
            "XDG_DATA_HOME" => Some(data.clone().into_os_string()),
            "XDG_CONFIG_HOME" => Some(config.clone().into_os_string()),
            _ => None,
        };
        assert_eq!(Layout::from_env(all).unwrap(), Layout::new(&data, &config));

        // 相对路径当作没设
        let relative = |name: &str| match name {
            "HOME" => Some(home.clone().into_os_string()),
            "XDG_DATA_HOME" | "XDG_CONFIG_HOME" => Some(OsString::from("relative/dir")),
            _ => None,
        };
        assert_eq!(
            Layout::from_env(relative).unwrap(),
            Layout::new(&home.join(".local").join("share"), &home.join(".config"))
        );
    }

    #[test]
    fn without_any_usable_location_it_says_so() {
        let nothing = |_: &str| None;
        assert!(Layout::from_env(nothing).is_err());
        // 只设了一个：另一个仍要靠 HOME
        let data_only =
            |name: &str| (name == "XDG_DATA_HOME").then(|| std::env::temp_dir().into_os_string());
        assert!(Layout::from_env(data_only).is_err());
    }

    #[test]
    fn in_english_the_trouble_with_a_location_a_path_or_a_file_is_explained_in_english() {
        with_lang(Lang::En, || {
            let nothing = |_: &str| None;
            let why = Layout::from_env(nothing).unwrap_err();
            assert!(
                why.starts_with("Can’t find a place to put files: neither ")
                    && why.ends_with(" nor HOME has a usable value"),
                "{why}"
            );
            let why = desktop_entry(Path::new("/x/a\nb"), PNG_MIMES).unwrap_err();
            assert_eq!(
                why,
                "The program’s path contains a line break, \
                 so it can’t be written into the desktop entry file"
            );
            assert!(!has_cjk(&why), "{why}");

            // 出错的文件操作：先说做什么，再是路径，最后是系统的原话（可能是本地语言，不查）
            let temp = TempDir::new("english-errors");
            let blocker = temp.0.join("blocker");
            fs::write(&blocker, b"x").unwrap();
            let why = write_file(&blocker.join("sub").join("file"), b"").unwrap_err();
            assert!(why.starts_with("Can’t create folder "), "{why}");
            let why = read_or_empty(&temp.0).unwrap_err();
            assert!(why.starts_with("Can’t read "), "{why}");
            let why = remove_if_exists(&temp.0).unwrap_err();
            assert!(why.starts_with("Can’t delete "), "{why}");
        });
    }

    #[test]
    fn defaults_are_added_to_a_new_list() {
        let text = set_defaults("", &["image/png", "image/gif"], "pikna.desktop");
        assert_eq!(
            text,
            "[Default Applications]\nimage/png=pikna.desktop;\nimage/gif=pikna.desktop;\n"
        );
    }

    #[test]
    fn an_existing_default_stays_behind_pikna() {
        let before = "[Default Applications]\nimage/png=eog.desktop;\ntext/plain=gedit.desktop;\n";
        let after = set_defaults(before, &["image/png"], "pikna.desktop");
        assert_eq!(
            after,
            "[Default Applications]\nimage/png=pikna.desktop;eog.desktop;\ntext/plain=gedit.desktop;\n"
        );
    }

    #[test]
    fn setting_defaults_twice_changes_nothing_more() {
        let once = set_defaults(
            "[Default Applications]\nimage/png=eog.desktop;\n",
            &["image/png", "image/webp"],
            "pikna.desktop",
        );
        let twice = set_defaults(&once, &["image/png", "image/webp"], "pikna.desktop");
        assert_eq!(once, twice);
        assert_eq!(once.matches("pikna.desktop").count(), 2);
    }

    #[test]
    fn pikna_moves_to_the_front_when_it_was_further_back() {
        let before = "[Default Applications]\nimage/png=eog.desktop;pikna.desktop;gimp.desktop;\n";
        let after = set_defaults(before, &["image/png"], "pikna.desktop");
        assert_eq!(
            after,
            "[Default Applications]\nimage/png=pikna.desktop;eog.desktop;gimp.desktop;\n"
        );
    }

    #[test]
    fn new_lines_join_the_group_and_leave_other_groups_alone() {
        let before = "\
# 我的设置
[Added Associations]
image/png=eog.desktop;

[Default Applications]
text/plain=gedit.desktop;

[Removed Associations]
image/gif=viewnior.desktop;
";
        let after = set_defaults(before, &["image/png"], "pikna.desktop");
        let expected = "\
# 我的设置
[Added Associations]
image/png=eog.desktop;

[Default Applications]
text/plain=gedit.desktop;
image/png=pikna.desktop;

[Removed Associations]
image/gif=viewnior.desktop;
";
        assert_eq!(after, expected);
    }

    #[test]
    fn a_missing_group_is_appended_after_a_blank_line() {
        let before = "[Added Associations]\nimage/png=eog.desktop;\n";
        let after = set_defaults(before, &["image/png"], "pikna.desktop");
        assert_eq!(
            after,
            "[Added Associations]\nimage/png=eog.desktop;\n\n[Default Applications]\nimage/png=pikna.desktop;\n"
        );
    }

    #[test]
    fn the_same_key_written_twice_gets_pikna_in_both() {
        let before = "[Default Applications]\nimage/png=a.desktop;\nimage/png=b.desktop;\n";
        let after = set_defaults(before, &["image/png"], "pikna.desktop");
        assert_eq!(
            after,
            "[Default Applications]\nimage/png=pikna.desktop;a.desktop;\nimage/png=pikna.desktop;b.desktop;\n"
        );
    }

    #[test]
    fn removing_pikna_restores_what_was_there() {
        let before = "\
[Added Associations]
image/png=eog.desktop;

[Default Applications]
image/png=eog.desktop;
text/plain=gedit.desktop;
";
        let mimes = ["image/png", "image/jpeg", "image/gif"];
        let set = set_defaults(before, &mimes, "pikna.desktop");
        assert_ne!(set, before);
        assert_eq!(remove_id(&set, "pikna.desktop"), before);
    }

    #[test]
    fn removing_drops_lines_that_only_named_pikna_and_keeps_the_rest() {
        let text = "\
[Default Applications]
image/png=pikna.desktop;
image/gif=pikna.desktop;eog.desktop;
[Removed Associations]
image/bmp=pikna.desktop;
";
        let after = remove_id(text, "pikna.desktop");
        assert_eq!(
            after,
            "[Default Applications]\nimage/gif=eog.desktop;\n[Removed Associations]\nimage/bmp=pikna.desktop;\n",
            "“已移除”组里的写法是用户的意思，不去动"
        );
    }

    #[test]
    fn removing_from_text_without_pikna_is_a_no_op() {
        let text = "[Default Applications]\nimage/png=eog.desktop;\n";
        assert_eq!(remove_id(text, "pikna.desktop"), text);
        assert_eq!(remove_id("", "pikna.desktop"), "");
    }

    #[test]
    fn registering_writes_the_three_files() {
        let tmp = TempDir::new("register");
        let layout = tmp.layout();
        fs::create_dir_all(layout.mimeapps.parent().unwrap()).unwrap();
        fs::write(
            &layout.mimeapps,
            "[Default Applications]\nimage/png=eog.desktop;\n",
        )
        .unwrap();

        register_in(
            &layout,
            Path::new("/opt/pikna"),
            PNG_MIMES,
            PNG_MIMES,
            b"icon-bytes",
        )
        .unwrap();

        let entry = fs::read_to_string(layout.desktop_file()).unwrap();
        assert!(entry.contains("MimeType=image/png;image/jpeg;"));
        assert_eq!(fs::read(&layout.icon).unwrap(), b"icon-bytes");
        let list = fs::read_to_string(&layout.mimeapps).unwrap();
        assert_eq!(
            list,
            "[Default Applications]\nimage/png=pikna.desktop;eog.desktop;\nimage/jpeg=pikna.desktop;\n"
        );
    }

    #[test]
    fn a_type_that_is_only_listed_shows_up_in_open_with_but_never_becomes_the_default() {
        let tmp = TempDir::new("open-with-only");
        let layout = tmp.layout();
        fs::create_dir_all(layout.mimeapps.parent().unwrap()).unwrap();
        fs::write(
            &layout.mimeapps,
            "[Default Applications]\napplication/pdf=evince.desktop;\n",
        )
        .unwrap();

        let all = ["image/png", "application/pdf"];
        register_in(&layout, Path::new("/opt/pikna"), &all, &["image/png"], b"x").unwrap();

        let entry = fs::read_to_string(layout.desktop_file()).unwrap();
        assert!(
            entry.contains("MimeType=image/png;application/pdf;"),
            "{entry}"
        );
        let list = fs::read_to_string(&layout.mimeapps).unwrap();
        assert_eq!(
            list,
            "[Default Applications]\napplication/pdf=evince.desktop;\nimage/png=pikna.desktop;\n",
            "用户的 PDF 阅读器原样不动"
        );
    }

    #[test]
    fn registering_without_a_default_list_creates_one() {
        let tmp = TempDir::new("fresh");
        let layout = tmp.layout();
        register_in(&layout, Path::new("/opt/pikna"), PNG_MIMES, PNG_MIMES, b"x").unwrap();
        let list = fs::read_to_string(&layout.mimeapps).unwrap();
        assert_eq!(
            list,
            "[Default Applications]\nimage/png=pikna.desktop;\nimage/jpeg=pikna.desktop;\n"
        );
    }

    #[test]
    fn registering_twice_is_the_same_as_once() {
        let tmp = TempDir::new("twice");
        let layout = tmp.layout();
        register_in(&layout, Path::new("/opt/pikna"), PNG_MIMES, PNG_MIMES, b"x").unwrap();
        let first = fs::read_to_string(&layout.mimeapps).unwrap();
        register_in(&layout, Path::new("/opt/pikna"), PNG_MIMES, PNG_MIMES, b"x").unwrap();
        assert_eq!(fs::read_to_string(&layout.mimeapps).unwrap(), first);
    }

    #[test]
    fn unregistering_removes_the_files_and_restores_the_list() {
        let tmp = TempDir::new("unregister");
        let layout = tmp.layout();
        let original = "[Default Applications]\nimage/png=eog.desktop;\n";
        fs::create_dir_all(layout.mimeapps.parent().unwrap()).unwrap();
        fs::write(&layout.mimeapps, original).unwrap();

        register_in(&layout, Path::new("/opt/pikna"), PNG_MIMES, PNG_MIMES, b"x").unwrap();
        unregister_in(&layout).unwrap();

        assert!(!layout.desktop_file().exists());
        assert!(!layout.icon.exists());
        assert_eq!(fs::read_to_string(&layout.mimeapps).unwrap(), original);
    }

    #[test]
    fn unregistering_when_nothing_was_registered_is_fine_and_leaves_the_list_alone() {
        let tmp = TempDir::new("never");
        let layout = tmp.layout();
        unregister_in(&layout).unwrap();
        assert!(!layout.mimeapps.exists(), "没有的文件不用建出来");

        // 默认程序表里没有 pikna 就连字节都不动（这里故意写成没有结尾换行）
        fs::create_dir_all(layout.mimeapps.parent().unwrap()).unwrap();
        fs::write(
            &layout.mimeapps,
            "[Default Applications]\nimage/png=eog.desktop;",
        )
        .unwrap();
        unregister_in(&layout).unwrap();
        assert_eq!(
            fs::read_to_string(&layout.mimeapps).unwrap(),
            "[Default Applications]\nimage/png=eog.desktop;"
        );
    }

    #[test]
    fn an_unreadable_list_stops_registration_before_anything_is_written() {
        let tmp = TempDir::new("bad-list");
        let layout = tmp.layout();
        fs::create_dir_all(layout.mimeapps.parent().unwrap()).unwrap();
        // 不是合法的 UTF-8：不能拿它当文字改，也不能覆盖掉
        fs::write(&layout.mimeapps, [0xff, 0xfe, 0x00, 0x41]).unwrap();

        let err =
            register_in(&layout, Path::new("/opt/pikna"), PNG_MIMES, PNG_MIMES, b"x").unwrap_err();
        assert!(err.contains("mimeapps.list"), "{err}");
        assert!(!layout.desktop_file().exists());
        assert!(!layout.icon.exists());
        assert_eq!(
            fs::read(&layout.mimeapps).unwrap(),
            [0xff, 0xfe, 0x00, 0x41]
        );
    }

    #[test]
    fn the_desktop_entry_shipped_in_the_linux_package_matches_registration() {
        // 包里那份是给“程序已经在 PATH 里”的手工安装与打包者用的：`Exec=pikna %f`。
        // 它必须与 register 写出的那份同一份模板、同一张 MIME 清单，新增格式时这里会提醒一起改。
        let mimes: Vec<&str> = enabled_families()
            .iter()
            // 这份模板给 Linux 用。Windows 的开发机上跑测试时，把只有 Windows 开得动的两类去掉，
            // 免得开发机与 Linux 成品各自算出来的清单不一样。
            .filter(|(family, _)| !(cfg!(windows) && (family.id == "emf" || family.id == "jxr")))
            .flat_map(|(family, _)| family.mimes.iter().copied())
            .collect();
        let expected = desktop_entry(Path::new("pikna"), &mimes).unwrap();
        let shipped_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/linux/pikna.desktop");
        let shipped = fs::read_to_string(&shipped_path)
            .unwrap_or_else(|e| panic!("读不到 {}：{e}", shipped_path.display()));
        assert_eq!(shipped, expected);
    }
}
