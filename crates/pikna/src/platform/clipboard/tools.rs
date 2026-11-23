//! 借外部程序写剪贴板（Windows 以外）：选程序、拼命令行与要喂给它的数据。
//!
//! Linux 的 wl-copy 与 xclip 都是读完标准输入就把数据交给显示服务、自己留一份在后台守着，
//! 前台这个进程很快退出；macOS 用 osascript。命令行与数据的拼装都是纯函数；
//! 真去运行它们见 [`super::super::runner`]。

// Windows 上这个模块只为让纯函数的测试能在开发机上跑
#![cfg_attr(windows, allow(dead_code))]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::super::dialogs::{applescript_quote, is_program, on_path};
use super::super::reveal::file_uri;

/// 借来写剪贴板的程序（Linux）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    WlCopy,
    Xclip,
}

impl Tool {
    pub fn program(self) -> &'static str {
        match self {
            Tool::WlCopy => "wl-copy",
            Tool::Xclip => "xclip",
        }
    }

    /// 把标准输入的内容以 `mime` 类型放进剪贴板的命令行参数。
    pub fn args(self, mime: &str) -> Vec<String> {
        let args: &[&str] = match self {
            Tool::WlCopy => &["--type", mime],
            Tool::Xclip => &["-selection", "clipboard", "-t", mime, "-i"],
        };
        args.iter().map(|a| a.to_string()).collect()
    }

    /// 把标准输入的 UTF-8 文字放进剪贴板的命令行参数。xclip 的文字类型不叫 MIME 名，
    /// 叫 UTF8_STRING：GTK、Qt 的程序头一个问的就是它。
    pub fn text_args(self) -> Vec<String> {
        match self {
            Tool::WlCopy => self.args("text/plain;charset=utf-8"),
            Tool::Xclip => self.args("UTF8_STRING"),
        }
    }

    /// 读剪贴板的程序：wl-copy 配 wl-paste（同一个软件包），xclip 自己就能读。
    pub fn paste_program(self) -> &'static str {
        match self {
            Tool::WlCopy => "wl-paste",
            Tool::Xclip => "xclip",
        }
    }

    /// 把剪贴板里的文字写到标准输出的命令行参数。剪贴板里没有文字（比如放着别的程序复制的图）时，
    /// 两个程序都以失败退出。wl-paste 要明说不在末尾添换行，否则粘贴出来会多一个换行；
    /// xclip 要明说只要 UTF8_STRING，不靠它自己挑格式（它自己放进去的数据另有毛病，见 [`Tool::list_args`]）。
    pub fn paste_args(self) -> Vec<String> {
        let args: &[&str] = match self {
            Tool::WlCopy => &["--no-newline", "--type", "text"],
            Tool::Xclip => &["-selection", "clipboard", "-t", "UTF8_STRING", "-o"],
        };
        args.iter().map(|a| a.to_string()).collect()
    }

    /// 问剪贴板里有哪些格式（一行一个）的命令行参数；读文字时只有 xclip 要先问这一句，wl-paste 自己会挑。
    /// xclip 自己放进剪贴板的数据，被问到什么格式都当什么格式交出去（放着图，问它 UTF8_STRING，
    /// 它也把图的字节交出来），所以读文字之前得先看清单里有没有文字：它报的清单是老实的。
    pub fn list_args(self) -> Option<Vec<String>> {
        match self {
            Tool::WlCopy => None,
            Tool::Xclip => Some(self.types_args()),
        }
    }

    /// 问剪贴板里有哪些格式（一行一个）的命令行参数；读图像、文件时两个程序都要先问，
    /// 看清单才知道该要哪一种（见 [`offers`]）。
    pub fn types_args(self) -> Vec<String> {
        let args: &[&str] = match self {
            Tool::WlCopy => &["--list-types"],
            Tool::Xclip => &["-selection", "clipboard", "-t", "TARGETS", "-o"],
        };
        args.iter().map(|a| a.to_string()).collect()
    }

    /// 把剪贴板里 `mime` 类型的数据原样写到标准输出的命令行参数（wl-paste 不要自作主张添换行）。
    pub fn fetch_args(self, mime: &str) -> Vec<String> {
        match self {
            Tool::WlCopy => ["--no-newline", "--type", mime]
                .iter()
                .map(|a| a.to_string())
                .collect(),
            Tool::Xclip => ["-selection", "clipboard", "-t", mime, "-o"]
                .iter()
                .map(|a| a.to_string())
                .collect(),
        }
    }
}

/// 剪贴板里一类可以取来打开的东西，以及取它要用的类型名（原样取自剪贴板报的清单）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Offer {
    /// 文件列表：`mime` 的数据里是一行一个的文件地址。
    Files { mime: String },
    /// 图像：`format` 是解码器认格式用的扩展名。
    Image { mime: String, format: &'static str },
}

/// 文件列表的类型：GNOME 系的文件管理器放前一种（第一行写着“copy”或“cut”，其后是地址），
/// KDE 与别的放后一种（只有地址）。
const FILE_TYPES: &[&str] = &["x-special/gnome-copied-files", "text/uri-list"];

/// 图像的类型，按偏好排：PNG 无损又带透明度，最好；JPEG、WebP 其次……
/// BMP 有几种写法，各个程序用的不一样。
const IMAGE_TYPES: &[(&str, &str)] = &[
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
    ("image/bmp", "bmp"),
    ("image/x-bmp", "bmp"),
    ("image/x-ms-bmp", "bmp"),
    ("image/tiff", "tiff"),
];

/// 按剪贴板报的格式清单（一行一个类型名）列出能取来打开的东西，先试的在前：
/// 文件在图像前（文件管理器里复制来的图像文件，打开的是原文件，能翻同一文件夹里的邻居）。
pub fn offers(listing: &str) -> Vec<Offer> {
    let find = |wanted: &str| {
        listing
            .lines()
            .map(str::trim)
            .find(|line| line.eq_ignore_ascii_case(wanted))
            .map(str::to_string)
    };
    let files = FILE_TYPES
        .iter()
        .find_map(|wanted| find(wanted))
        .map(|mime| Offer::Files { mime });
    let image = IMAGE_TYPES
        .iter()
        .find_map(|&(wanted, format)| find(wanted).map(|mime| Offer::Image { mime, format }));
    files.into_iter().chain(image).collect()
}

/// 文件列表（`text/uri-list` 或 GNOME 的 `x-special/gnome-copied-files`）里的本机文件路径，按原来的顺序。
/// 只认 `file://` 开头的本机地址；“copy”“cut”那一行、注释、网址、别的机器上的文件都略过。
pub fn parse_uri_list(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| path_from_uri(line.trim()))
        .collect()
}

fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("file://"))
        .map(|_| &uri[7..])?;
    // `file:///路径`（主机留空）与 `file://localhost/路径`；别的主机上的文件打不开
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let bytes = percent_decode(path)?;
    Some(PathBuf::from(String::from_utf8_lossy(&bytes).into_owned()))
}

/// `%XX` 还原成字节；`%` 后面不是两个十六进制数字就是坏地址。
fn percent_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hi = char::from(bytes.next()?).to_digit(16)?;
        let lo = char::from(bytes.next()?).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

/// xclip 报的格式清单里有没有 UTF-8 文字。只认 UTF8_STRING：现在的图形程序都提供它，
/// 只有老旧的 STRING（Latin-1）就当没有文字，免得把字读成乱码。
pub fn offers_text(listing: &str) -> bool {
    listing.lines().any(|line| line.trim() == "UTF8_STRING")
}

/// 用哪个程序：Wayland 会话先找 wl-copy；有 X11 显示（纯 X11 会话，或 Wayland 下的 XWayland）
/// 就还能用 xclip；两种显示都没有就没法复制。
pub fn pick(
    wayland: bool,
    x11: bool,
    path: &OsStr,
    is_prog: impl Fn(&Path) -> bool,
) -> Option<Tool> {
    let mut order = Vec::new();
    if wayland {
        order.push(Tool::WlCopy);
    }
    if x11 {
        order.push(Tool::Xclip);
    }
    order
        .into_iter()
        .find(|t| on_path(t.program(), path, &is_prog))
}

/// 找不到程序时给用户的说明。
pub fn missing_hint(wayland: bool, x11: bool) -> String {
    if !wayland && !x11 {
        "没有图形会话（没有 WAYLAND_DISPLAY 或 DISPLAY），无法使用剪贴板".to_string()
    } else {
        "没有找到 wl-copy 或 xclip，无法使用剪贴板：请安装其中一个\
         （例如 sudo apt install wl-clipboard xclip）"
            .to_string()
    }
}

/// 这台机器上现成的剪贴板程序，找不到就说明为什么。
pub fn installed() -> Result<Tool, String> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let (wayland, x11) = (set("WAYLAND_DISPLAY"), set("DISPLAY"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    pick(wayland, x11, &path, is_program).ok_or_else(|| missing_hint(wayland, x11))
}

/// 要放进剪贴板的文件列表：（类型，内容）。KDE 的文件管理器认 `text/uri-list`；
/// GNOME 系（Nautilus、Nemo、Caja、Thunar、PCManFM 等）认 `x-special/gnome-copied-files`。
pub fn file_payload(desktop: &str, paths: &[PathBuf]) -> (&'static str, String) {
    let uris: Vec<String> = paths.iter().map(|p| file_uri(p)).collect();
    if desktop.to_ascii_lowercase().contains("kde") {
        ("text/uri-list", uris.join("\r\n") + "\r\n")
    } else {
        (
            "x-special/gnome-copied-files",
            format!("copy\n{}", uris.join("\n")),
        )
    }
}

/// macOS：把 PNG 文件的内容放进剪贴板的脚本。
pub fn macos_image_script(png: &Path) -> String {
    format!(
        "set the clipboard to (read (POSIX file {}) as «class PNGf»)",
        applescript_quote(&png.to_string_lossy())
    )
}

/// macOS：把这些文件放进剪贴板的脚本（Finder 里可以直接粘贴）。
pub fn macos_files_script(paths: &[PathBuf]) -> String {
    let items: Vec<String> = paths
        .iter()
        .map(|p| format!("POSIX file {}", applescript_quote(&p.to_string_lossy())))
        .collect();
    format!("set the clipboard to {{{}}}", items.join(", "))
}

/// macOS：看剪贴板里有什么的脚本，回答见 [`macos_answer`]。
/// 是文件（Finder 里复制的）就回答它的路径；是图像就先要 PNG、没有再要 TIFF，写到 `out`
/// 这个文件里（脚本不能把二进制数据从标准输出交出来），回答是哪一种。
pub fn macos_read_script(out: &Path) -> String {
    format!(
        "try\n\
         \treturn \"file:\" & POSIX path of (the clipboard as «class furl»)\n\
         end try\n\
         set theKind to \"png\"\n\
         try\n\
         \tset theImage to the clipboard as «class PNGf»\n\
         on error\n\
         \tset theKind to \"tiff\"\n\
         \ttry\n\
         \t\tset theImage to the clipboard as «class TIFF»\n\
         \ton error\n\
         \t\treturn \"none\"\n\
         \tend try\n\
         end try\n\
         set theFile to open for access POSIX file {} with write permission\n\
         try\n\
         \tset eof of theFile to 0\n\
         \twrite theImage to theFile\n\
         \tclose access theFile\n\
         on error\n\
         \ttry\n\
         \t\tclose access theFile\n\
         \tend try\n\
         \treturn \"none\"\n\
         end try\n\
         return theKind",
        applescript_quote(&out.to_string_lossy())
    )
}

/// [`macos_read_script`] 的回答。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MacClip {
    /// 剪贴板里是文件，这是它的路径。
    File(PathBuf),
    /// 剪贴板里是图像，已写进临时文件；`format` 是解码器认格式用的扩展名。
    Image(&'static str),
    /// 什么能打开的也没有。
    Nothing,
}

/// 读懂脚本的回答：`file:路径`、`png`、`tiff`，其余（`none`、空）都是什么也没有。
pub fn macos_answer(stdout: &str) -> MacClip {
    // 只去掉末尾的换行：路径本身可以以空格结尾
    let text = stdout.trim_end_matches(['\r', '\n']);
    if let Some(path) = text.strip_prefix("file:") {
        return if path.is_empty() {
            MacClip::Nothing
        } else {
            MacClip::File(PathBuf::from(path))
        };
    }
    match text {
        "png" => MacClip::Image("png"),
        "tiff" => MacClip::Image("tiff"),
        _ => MacClip::Nothing,
    }
}
