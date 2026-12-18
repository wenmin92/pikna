//! 报错里的“原因”。操作系统与第三方库说的原话是英文的（Windows 上是系统界面的语言），
//! 直接拿来给界面语言不同的人看，中文界面里就会冒出一句英文，英文界面里也可能冒出一句中文
//! （中文版 Windows 的系统文字）。所以原因先换成界面语言再说：
//!
//! - [`io_error`]：一个 `io::Error` 的原因。按种类说成一句话（Windows 上再认几个没有种类的错误码），
//!   认不出的才用系统的原话；
//! - [`library`]：第三方库的原话。认得的换成一句人话，认不出的原样留着（中文界面里标明“这是原文”）；
//! - [`decoder`]：解码器失败的原因。同 [`library`]，只是认不出时先给一句总的说法（文件坏了，或者用了不支持的特性），
//!   原话放在括号里；
//! - [`Arg`]、[`ViaIo`]、[`ViaDisplay`]：[`tr_fmt!`](super::tr_fmt) 与 [`trn!`](super::trn) 的参数是
//!   `io::Error` 时自动走 [`io_error`]，调用的地方什么都不用改，也就漏不掉。
//!
//! 这里只管“原因”；哪件事没做成，仍由各处自己的话说清楚。

use std::fmt::{self, Display};
use std::io::{self, ErrorKind as K};

use super::{n_, tr_fmt, Msg};
use crate::memory;

#[cfg(test)]
mod tests;

// ───────────────────────── io::Error ─────────────────────────

/// 一个 `io::Error` 的原因，说成界面语言的一句话。
pub fn io_error(e: &io::Error) -> String {
    // 自己或别的库带着说明造出来的（`io::Error::new(种类, "说明")`）：说明才是原因，按种类说反而丢了信息
    if e.get_ref().is_some() {
        return library(&e.to_string());
    }
    // 这几个 Windows 错误码标准库没给它们种类（归在“未分类”里），都是“被别的程序占着”
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33 | 1224)) {
        return IN_USE.tr().to_string();
    }
    // Windows network-level failures: the server could not even be asked
    // (51 remote not listening, 53 bad network path, 64 network name gone,
    // 67 bad network name, 1231 network unreachable). std maps some of them
    // to `NotFound`, which would read as "the file is not there" — wrong:
    // the file may be back when the network is.
    if cfg!(windows) && matches!(e.raw_os_error(), Some(51 | 53 | 64 | 67 | 1231)) {
        return NET_AWAY.tr().to_string();
    }
    match kind_text(e.kind()) {
        Some(said) => said.tr().to_string(),
        // 认不出的种类：系统的原话（带着错误码），总比什么都不说强
        None => e.to_string(),
    }
}

/// 文件被别的程序占着：删不掉、写不了、改不了名。
const IN_USE: Msg = n_("文件正被其他程序使用");

/// Network unreachable: the server did not answer (off, offline, share gone)
/// — the file itself may well exist.
const NET_AWAY: Msg = n_("网络位置够不着，服务器没有应答");

/// 种类对应的话。`ErrorKind` 是 `non_exhaustive` 的，没列出的退回系统的原话。
fn kind_text(kind: io::ErrorKind) -> Option<Msg> {
    Some(match kind {
        K::NotFound => n_("找不到这个文件"),
        K::PermissionDenied => n_("没有权限"),
        K::AlreadyExists => n_("已经存在"),
        K::StorageFull => n_("磁盘空间不足"),
        K::ReadOnlyFilesystem => n_("这个位置是只读的"),
        K::InvalidFilename => n_("文件名不合法，或者太长"),
        K::IsADirectory => n_("这是个文件夹，不是文件"),
        K::NotADirectory => n_("这不是文件夹"),
        K::DirectoryNotEmpty => n_("文件夹不是空的"),
        K::FileTooLarge => n_("文件太大了"),
        K::ResourceBusy | K::ExecutableFileBusy => IN_USE,
        K::OutOfMemory => memory::SHORTAGE,
        K::UnexpectedEof => TOO_SHORT,
        K::InvalidData | K::InvalidInput => n_("数据不对，文件可能已损坏"),
        K::TimedOut => n_("等得太久，超时了"),
        K::Unsupported => n_("不支持这个操作"),
        _ => return None,
    })
}

/// 数据比应有的短：文件被截断、没下载完。
pub(crate) const TOO_SHORT: Msg = n_("文件不完整，数据提前结束了");

// ───────────────────────── 第三方库的原话 ─────────────────────────

/// 文件里有读不懂的地方（JPEG、JPEG 2000 的“标记”出了问题）。
const UNREADABLE: Msg = n_("文件里有读不懂的部分，可能已损坏");

/// 图太大：超出了解码库自己的尺寸或内存上限。
const TOO_BIG: Msg = n_("图像太大");

/// 认得的第三方原话：小写的片段（出现在原话里就算）→ 换成的话。
/// 把各格式的样本弄坏再解码，看冒出来哪些原话，常见的、意思确定的收在这里（其余的走 [`decoder`] 的总说法）；
/// 测试 `what_the_decoders_say_in_chinese_has_no_english_left_in_it` 把同样的事再做一遍，认得的话漏出来它会报。
/// 片段要够具体：我们自己的英文译文里也有 “restart marker” 这类字眼，不能被它们误伤。
const KNOWN: &[(&str, Msg)] = &[
    // 文件被截断
    ("failed to fill whole buffer", TOO_SHORT),
    ("unexpected end of file", TOO_SHORT),
    ("unexpected eof", TOO_SHORT),
    ("unexpected end of stream", TOO_SHORT),
    ("not enough bytes", TOO_SHORT),
    ("image truncated", TOO_SHORT),
    ("premature end of image", TOO_SHORT),
    ("frame data is incomplete", TOO_SHORT),
    ("reader ended before", TOO_SHORT),
    ("exhausteddata", TOO_SHORT),
    // 压缩数据（flate2）；gzip 自己的校验失败说的是 “corrupt gzip stream does not have a matching checksum”
    ("incomplete deflate stream", n_("压缩数据不完整")),
    ("corrupt deflate stream", n_("压缩数据已损坏")),
    ("corrupt gzip stream", n_("压缩数据已损坏")),
    // 校验和对不上（PNG 的块）
    ("crc error", n_("数据校验没有通过，文件可能已损坏")),
    // JPEG（zune-jpeg）与 JPEG 2000 的“标记”出了问题
    ("invalid marker", UNREADABLE),
    ("marker with invalid", UNREADABLE),
    ("failed to parse", UNREADABLE),
    ("sof marker", UNREADABLE),
    // PNG：块的次序或长度不对（原话里还带着一大段块类型的调试输出，没有读的价值）
    ("chunk appeared before", UNREADABLE),
    ("chunk length wrong", UNREADABLE),
    // 压缩流的开头不是该有的魔数（ruzstd）
    ("badmagicnumber", UNREADABLE),
    // WebP
    ("chunk was missing", n_("缺少必要的数据块，文件可能已损坏")),
    // 超出了解码库自己的尺寸或内存上限
    ("memory limit exceeded", TOO_BIG),
    ("soft limit", TOO_BIG),
    ("width limit", TOO_BIG),
    ("height limit", TOO_BIG),
    ("largedimensions", TOO_BIG),
    ("image is too large", TOO_BIG),
];

/// 一段原话的归类。
enum Said {
    /// 已经是人话（带汉字，我们自己的话），或者根本不是话（一个错误码）：原样。
    AsIs(String),
    /// 认得的原话。
    Known(Msg),
    /// 不认得的原话（引号、换行已收拾过）。
    Unknown(String),
}

fn classify(text: &str) -> Said {
    let text = text.trim();
    if has_han(text) || !has_word(text) {
        return Said::AsIs(text.to_string());
    }
    let lower = text.to_ascii_lowercase();
    match KNOWN.iter().find(|(needle, _)| lower.contains(needle)) {
        Some((_, said)) => Said::Known(*said),
        None => Said::Unknown(tidy(text)),
    }
}

/// 第三方库（压缩库、嵌在别处的解码）的原话说成界面语言：认得的换成一句人话；认不出的留着原话，
/// 中文界面里前面加一句“原始报错：”，让人知道这一段英文是库自己说的，不是排版错了。
/// 已经带汉字的（我们自己的话）原样返回。
pub fn library(text: &str) -> String {
    match classify(text) {
        Said::AsIs(text) => text,
        Said::Known(said) => said.tr().to_string(),
        Said::Unknown(text) => tr_fmt!("原始报错：{text}", text = text),
    }
}

/// 解码器失败时说的原因：认得的换成一句人话；认不出的，前面先给一句总的说法（文件坏了，或者用了解码器不支持的特性——
/// 解码失败不外乎这两种），库自己的原话放在括号里，留给想查的人。
pub fn decoder(text: &str) -> String {
    match classify(text) {
        Said::AsIs(text) => text,
        Said::Known(said) => said.tr().to_string(),
        Said::Unknown(text) => tr_fmt!(
            "文件已损坏，或者用了不支持的特性（原始报错：{text}）",
            text = text
        ),
    }
}

/// 文本里还留着哪一句认得的第三方原话（测试用：这些话该换成人话，界面里不该再有它们）。
#[cfg(test)]
pub(crate) fn known_phrase_in(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    KNOWN
        .iter()
        .map(|(needle, _)| *needle)
        .find(|needle| lower.contains(needle))
}

/// 原话整理一下：`Debug` 格式出来的带着引号与 `\n`，句末的句号也不要。
fn tidy(text: &str) -> String {
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    inner
        .replace("\\n", " ")
        .replace(['\r', '\n'], " ")
        .trim()
        .trim_end_matches('.')
        .to_string()
}

/// 有没有汉字（含兼容汉字）。
pub(crate) fn has_han(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'))
}

/// 有没有成词的英文字母（连着三个以上）：`0x80004005` 这样的错误码不算话，不去动它。
fn has_word(text: &str) -> bool {
    text.as_bytes()
        .split(|b| !b.is_ascii_alphabetic())
        .any(|run| run.len() >= 3)
}

// ───────────────────────── 宏参数 ─────────────────────────

/// `tr_fmt!` / `trn!` 的参数包装：靠 autoref 在“`io::Error`”与“别的能显示的”之间选路，
/// 展开的样子是 `(&Arg(&值)).shown()`：先试 [`ViaIo`]（值是 `io::Error` 或指向它的引用才有这个方法），
/// 不行才退到 [`ViaDisplay`]（任何 `Display`）。别的类型的参数与原来一模一样，只是多走了一层不占地方的包装。
pub struct Arg<'a, T>(pub &'a T);

/// 是（或指向）`io::Error` 的类型。
pub trait AsIo {
    fn as_io(&self) -> &io::Error;
}

impl AsIo for io::Error {
    fn as_io(&self) -> &io::Error {
        self
    }
}

impl<T: AsIo + ?Sized> AsIo for &T {
    fn as_io(&self) -> &io::Error {
        (**self).as_io()
    }
}

/// `io::Error` 的那条路：显示出来的是 [`io_error`] 的话。
pub trait ViaIo {
    fn shown(&self) -> &dyn Display;
}

impl<T: AsIo> ViaIo for Arg<'_, T> {
    fn shown(&self) -> &dyn Display {
        self
    }
}

impl<T: AsIo> Display for Arg<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&io_error(self.0.as_io()))
    }
}

/// 别的参数的那条路：原样显示。要的 autoref 层级比 [`ViaIo`] 多一层，所以排在它后面。
pub trait ViaDisplay {
    fn shown(&self) -> &dyn Display;
}

impl<T: Display> ViaDisplay for &Arg<'_, T> {
    fn shown(&self) -> &dyn Display {
        self.0
    }
}
