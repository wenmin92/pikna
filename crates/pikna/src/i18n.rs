//! 界面语言：源码里写中文原文，英文等其他语言靠一份语言包翻译。
//!
//! 做法的取舍与体积的账见 Issue #7；各处界面逐步迁到这套接口，进度见 Issue #8、#9。
//!
//! # 用法
//!
//! - [`tr`]`("原文")`：返回当前语言的文字。中文界面原样返回，不做任何查找。
//! - [`n_`]`("原文")`：给 `const` / `static` 表里的文字打标记，得到 [`Msg`]；用的时候 `.tr()`。
//!   `Msg` 不能当 `&str` 用，漏了 `.tr()` 编译不过，不会悄悄把中文漏进英文界面。
//! - [`tr_fmt!`]`("按 {key}", key = k)`：带占位符的文字。占位符与参数在编译期对账（同 `format!`），
//!   带格式的（`{:>3}`、`{x:?}`）不认：格式在参数里先做好，译文才不用管数字怎么排。
//! - [`trn!`]`(n, "共 {count} 张", count = n)`：随数量变化的文字，译文写成“单数|复数”。
//!
//! 这两个宏的参数是 `io::Error` 的，显示出来的是界面语言的原因，不是系统的原话（见 [`reason`]）；
//! 第三方库的报错原文要自己交给 [`reason::library`]。
//!
//! # 语言包
//!
//! `i18n/en.tsv`（原文 TAB 译文，每行一条，`\n` `\t` `\\` 转义；行首的 `#` 是注释，原文自己以 `#` 开头的
//! 写成 `\#`）是唯一的源。构建时 `build.rs` 把它压成
//! 一份二进制：原文只留 32 位哈希（原文本来就在可执行文件里，不必再存一遍），译文按哈希排序、
//! 用 deflate 压缩（`flate2` 是 ZIP 与 PNG 本来就带着的，解压不增加代码）。
//! 第一次用英文才解压，中文界面一个字节也不碰。
//!
//! 译文缺了就退回原文（中文）：不崩；测试里“英文界面不许出现汉字”会把缺的找出来。
//!
//! # 二进制格式
//!
//! ```text
//! "PKI1" | 条数 u32 | 解压后的长度 u32 | 条数 × 哈希 u32（升序） | deflate(各条译文，各以 NUL 结尾，顺序同哈希)
//! ```
//!
//! 数字都是小端。哈希是 FNV-1a（32 位）；`build.rs` 遇到两条原文哈希相同就停下，所以查到的一定是对的那条。

pub(crate) mod reason;
mod system;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
use std::cell::Cell;
use std::fmt::{self, Display, Write as _};
use std::io::Read as _;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use flate2::read::DeflateDecoder;

/// 界面语言。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// 中文：源码里写的就是它，不用查。
    Zh,
    En,
}

impl Lang {
    /// 内置的全部语言，中文在前。
    pub const ALL: [Lang; 2] = [Lang::Zh, Lang::En];

    /// 配置文件与环境变量里的写法。
    pub const fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }

    /// 认 `zh`、`zh-CN`、`zh_TW.UTF-8`、`en`、`en_US` 这样的写法（只看第一段）；认不出的是 `None`。
    pub fn parse(tag: &str) -> Option<Lang> {
        let primary: String = tag
            .trim()
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        match primary.to_ascii_lowercase().as_str() {
            "zh" => Some(Lang::Zh),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    #[cfg_attr(test, allow(dead_code))] // 测试里换语言只动本线程的覆盖，不写全局的
    fn to_u8(self) -> u8 {
        match self {
            Lang::Zh => 0,
            Lang::En => 1,
        }
    }

    fn from_u8(n: u8) -> Lang {
        match n {
            1 => Lang::En,
            _ => Lang::Zh,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    /// 测试各在自己的线程里跑：只改本线程的语言，别的测试照常用中文。
    static OVERRIDE: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// 现在的界面语言。
pub fn lang() -> Lang {
    #[cfg(test)]
    if let Some(lang) = OVERRIDE.with(Cell::get) {
        return lang;
    }
    Lang::from_u8(LANG.load(Ordering::Relaxed))
}

/// 并列几项时项与项之间的分隔：中文是顿号，英文是逗号加空格。
/// 它是各语言的标点习惯，不是一句要翻译的话，所以不放进语言包（译文也不许以空白结尾）。
pub fn list_sep() -> &'static str {
    match lang() {
        Lang::Zh => "、", // i18n: keep
        Lang::En => ", ",
    }
}

/// 并列几句话（比并列几项松一档，每一项自己带着逗号或说明）时的分隔：中文是分号，英文是分号加空格。
/// 同 [`list_sep`]：这是各语言的标点习惯，不进语言包。
pub fn clause_sep() -> &'static str {
    match lang() {
        Lang::Zh => "；", // i18n: keep
        Lang::En => "; ",
    }
}

/// 并列几个结果（“成功 3 个，失败 1 个”）时的分隔：中文是逗号，英文是逗号加空格。
/// 同 [`list_sep`]：这是各语言的标点习惯，不进语言包。
pub fn comma_sep() -> &'static str {
    match lang() {
        Lang::Zh => "，", // i18n: keep
        Lang::En => ", ",
    }
}

/// 一句话后面接上细节（外部程序说的原话、系统给的原因）时的分隔：中文是全角冒号，英文是冒号加空格。
/// 同 [`list_sep`]：这是各语言的标点习惯，不进语言包。
pub fn detail_sep() -> &'static str {
    match lang() {
        Lang::Zh => "：", // i18n: keep
        Lang::En => ": ",
    }
}

/// 一段原本接在冒号后面的话（“原因”：英文里是小写开头的片段，如 `not a recognized image`）单独摆出来时用：
/// 英文界面里首字母大写，别的语言原样。只动小写英文字母开头的，数字、符号开头与本来就大写的不变。
/// 同 [`list_sep`]：这是英文的排版习惯，不是一句要翻译的话。
pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if lang() == Lang::En && first.is_ascii_lowercase() => {
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
        }
        _ => text.to_string(),
    }
}

/// 换界面语言。测试里只换本线程的（见 [`with_lang`]），不连累同时在跑的别的测试。
fn set_lang(lang: Lang) {
    #[cfg(test)]
    OVERRIDE.with(|o| o.set(Some(lang)));
    #[cfg(not(test))]
    {
        LANG.store(lang.to_u8(), Ordering::Relaxed);
        pikna_ui::text::set_cjk_first(lang == Lang::Zh);
    }
}

/// The interface language setting: automatic (environment, then system), or one fixed language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pref {
    #[default]
    Auto,
    Fixed(Lang),
}

impl Pref {
    /// 设置里能选的，按显示的顺序。
    pub const ALL: [Pref; 3] = [Pref::Auto, Pref::Fixed(Lang::Zh), Pref::Fixed(Lang::En)];

    /// 配置文件与命令行里的写法。
    pub const fn key(self) -> &'static str {
        match self {
            Pref::Auto => "auto",
            Pref::Fixed(lang) => lang.code(),
        }
    }

    /// 读 `auto`、`zh`、`en`（也认 `zh-CN`、`en_US` 这样的写法）；认不出的是 `None`。
    pub fn from_key(text: &str) -> Option<Pref> {
        if text.trim().eq_ignore_ascii_case("auto") {
            Some(Pref::Auto)
        } else {
            Lang::parse(text).map(Pref::Fixed)
        }
    }

    /// 设置窗口里的名字。语言自己的名字用它自己的语言写，不随界面语言变：
    /// 找错了语言的人才认得出要点哪一项。
    pub fn label(self) -> &'static str {
        match self {
            Pref::Auto => tr("自动"),
            Pref::Fixed(Lang::Zh) => "中文",    // i18n: keep
            Pref::Fixed(Lang::En) => "English", // i18n: keep
        }
    }

    /// 设置窗口里的一句话说明。
    pub fn about(self) -> &'static str {
        match self {
            Pref::Auto => {
                tr("先按 PIKNA_LANG；没设或认不出再跟着系统（系统是中文用中文，其余英文）")
            }
            Pref::Fixed(Lang::Zh) => tr("总是用中文"),
            Pref::Fixed(Lang::En) => tr("总是用英文"),
        }
    }
}

/// 指定界面语言的环境变量。主进程拉起不读配置的帮手进程时，也靠它把现在用的语言交过去。
#[cfg_attr(test, allow(dead_code))] // 测试里不看环境变量；没开 `isolated` 就没有帮手进程
pub(crate) const LANG_VAR: &str = "PIKNA_LANG";

/// Decide the interface language: an explicit fixed setting wins; when the setting is automatic,
/// a valid [`LANG_VAR`] value wins; otherwise ask the system.
fn choose(env: Option<&str>, pref: Pref, system: impl FnOnce() -> Lang) -> Lang {
    match pref {
        Pref::Fixed(lang) => lang,
        Pref::Auto => env.and_then(Lang::parse).unwrap_or_else(system),
    }
}

/// 这个进程现在该用哪种语言。测试里不看环境变量与系统（结果不能随机器变），“自动”就是中文。
fn resolve(pref: Pref) -> Lang {
    #[cfg(test)]
    {
        choose(None, pref, || Lang::Zh)
    }
    #[cfg(not(test))]
    {
        let env = std::env::var(LANG_VAR).ok();
        choose(env.as_deref(), pref, || system::pick(&system::tags()))
    }
}

/// 按设置里的“界面语言”定下现在的语言（没写就是自动）。启动时、配置重新读进来之后调用；
/// 返回语言有没有变（变了的话，按语言排的东西，比如字体的先后，要重来一遍）。
pub fn configure(pref: Option<Pref>) -> bool {
    let before = lang();
    set_lang(resolve(pref.unwrap_or_default()));
    lang() != before
}

/// 启动时先调一次：语言按环境变量与系统定下来，这样读配置时出的提示也是对的语言；
/// 读完配置再用 [`configure`] 按设置里写的改一次。
pub fn init() {
    configure(None);
}

/// 只在测试里：在 `f` 期间让本线程用 `lang`（出来时恢复，`f` 里 panic 也一样）。
#[cfg(test)]
pub(crate) fn with_lang<R>(lang: Lang, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Lang>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|o| o.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|o| o.replace(Some(lang))));
    pikna_ui::text::with_cjk_first(lang == Lang::Zh, f)
}

/// 要把一件活交给别的线程做时，用它包一下，让那边说的话与本线程是同一种语言。
/// 正式运行时语言是整个进程共用的，原样返回，什么也不多做；测试里语言是各线程自己的覆盖
/// （见 [`with_lang`]），不带过去的话，别的线程就悄悄说回中文。
#[cfg_attr(not(feature = "isolated"), allow(dead_code))] // 眼下只有渲染用的栈大的线程用它
pub(crate) fn inherit<R>(work: impl FnOnce() -> R) -> impl FnOnce() -> R {
    #[cfg(test)]
    {
        let lang = lang();
        move || with_lang(lang, work)
    }
    #[cfg(not(test))]
    {
        work
    }
}

/// 当前语言的文字。`zh` 是源码里的中文原文，语言包里没有它（或者就是中文界面）就原样返回。
pub fn tr(zh: &'static str) -> &'static str {
    match lang() {
        Lang::Zh => zh,
        other => lookup(other, zh).unwrap_or(zh),
    }
}

/// 随数量变化的文字：译文写成“单数|复数”，`n` 为 1 取前者，其余取后者；
/// 只有一种写法的（语言没有单复数之分）整条用。中文没有单复数，原样返回。
#[allow(dead_code)] // 原型里 guide.rs 没有随数量变化的文字；测试里验证
pub fn tr_plural(zh: &'static str, n: u64) -> &'static str {
    let text = tr(zh);
    if lang() == Lang::Zh {
        text
    } else {
        pick_form(text, n)
    }
}

/// “单数|复数”里按数量挑一种写法。
#[allow(dead_code)] // 同 tr_plural
fn pick_form(text: &str, n: u64) -> &str {
    let mut forms = text.split('|');
    let one = forms.next().unwrap_or(text);
    if n == 1 {
        one
    } else {
        forms.next().unwrap_or(one)
    }
}

/// 延后翻译的文字：放在 `const` / `static` 表里（那里不能调用 [`tr`]），用的时候再 [`Msg::tr`]。
/// 故意不能当 `&str` 用：每个用到它的地方都得显式翻译，编译器替我们查漏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Msg(&'static str);

/// 给 `const` / `static` 里的文字打标记（见 [`Msg`]）。
pub const fn n_(zh: &'static str) -> Msg {
    Msg(zh)
}

impl Msg {
    /// 当前语言的文字。
    pub fn tr(self) -> &'static str {
        tr(self.0)
    }

    /// 源码里的中文原文（测试与排版规则要看原文时用）。
    #[cfg(test)]
    pub const fn zh(self) -> &'static str {
        self.0
    }

    /// `text` 是不是这句话：中文原文，或眼下界面语言里的译文（英文不分大小写）。配置与命令行里
    /// “也认中文名”这类地方用：换了界面语言，原来写下的名字照样认得。
    pub fn matches(self, text: &str) -> bool {
        self.0 == text || self.tr().eq_ignore_ascii_case(text)
    }

    /// `text` 里有没有这句话：中文原文，或任何一种语言里的译文。靠文字认一类提示（“内存不足”）
    /// 时用它，别只认眼下的语言：存在缓存里的、别的进程说出的，语言都可能不是眼下这一种。
    /// 前提是这一类的每条提示、每种语言的译文里都带着这句话，各类自己的测试把关。
    pub fn occurs_in(self, text: &str) -> bool {
        Lang::ALL.into_iter().any(|lang| {
            match lang {
                Lang::Zh => Some(self.0),
                other => lookup(other, self.0),
            }
            .is_some_and(|said| text.contains(said))
        })
    }
}

impl Display for Msg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.tr())
    }
}

/// 往模板里填参数：`{}`（按出现的顺序）、`{0}`（按序号）、`{名字}`，`{{` 与 `}}` 是花括号本身。
/// 对不上的占位符原样留着，让问题看得见（编译期的 [`placeholders_ok`] 已经拦过一道，
/// 译文里的才会走到这里）。
pub fn subst(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push('{');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("}}") {
            out.push('}');
            rest = after;
        } else if tail.starts_with('{') {
            let Some(end) = tail.find('}') else {
                out.push_str(tail);
                return out;
            };
            let name = &tail[1..end];
            let arg = if name.is_empty() {
                next += 1;
                args.get(next - 1)
            } else if let Ok(index) = name.parse::<usize>() {
                args.get(index)
            } else {
                args.iter().find(|(key, _)| *key == name)
            };
            match arg {
                Some((_, value)) => {
                    let _ = write!(out, "{value}");
                }
                None => out.push_str(&tail[..=end]),
            }
            rest = &tail[end + 1..];
        } else {
            out.push('}');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// 编译期对账（[`tr_fmt!`] 与 [`trn!`] 用）：`fmt` 里的占位符都有参数，每个参数都至少用了一次。
/// 占位符只认 `{}`、`{0}`、`{名字}`；`names` 是各参数的名字（按位置传的参数名字是空串）。
pub const fn placeholders_ok(fmt: &str, names: &[&str]) -> bool {
    const MAX: usize = 16;
    let bytes = fmt.as_bytes();
    if names.len() > MAX {
        return false;
    }
    let mut used = [false; MAX];
    let mut next = 0;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let doubled = i + 1 < bytes.len() && bytes[i + 1] == c;
        if c == b'}' {
            // 只有 `}}` 合法
            if !doubled {
                return false;
            }
            i += 2;
        } else if c != b'{' {
            i += 1;
        } else if doubled {
            i += 2;
        } else {
            let from = i + 1;
            let mut end = from;
            while end < bytes.len() && bytes[end] != b'}' {
                end += 1;
            }
            if end == bytes.len() {
                return false;
            }
            let index = if from == end {
                next += 1;
                next - 1
            } else if all_digits(bytes, from, end) {
                match parse_small(bytes, from, end) {
                    Some(n) => n,
                    None => return false,
                }
            } else {
                match find_name(bytes, from, end, names) {
                    Some(n) => n,
                    None => return false,
                }
            };
            if index >= names.len() {
                return false;
            }
            used[index] = true;
            i = end + 1;
        }
    }
    let mut k = 0;
    while k < names.len() {
        if !used[k] {
            return false;
        }
        k += 1;
    }
    true
}

const fn all_digits(bytes: &[u8], from: usize, to: usize) -> bool {
    let mut i = from;
    while i < to {
        if !bytes[i].is_ascii_digit() {
            return false;
        }
        i += 1;
    }
    true
}

/// `bytes[from..to]`（都是数字）当序号读；超过 99 的不是正常的占位符。
const fn parse_small(bytes: &[u8], from: usize, to: usize) -> Option<usize> {
    if to - from > 2 {
        return None;
    }
    let mut n = 0;
    let mut i = from;
    while i < to {
        n = n * 10 + (bytes[i] - b'0') as usize;
        i += 1;
    }
    Some(n)
}

/// `bytes[from..to]` 是哪个参数的名字。
const fn find_name(bytes: &[u8], from: usize, to: usize, names: &[&str]) -> Option<usize> {
    let mut k = 0;
    while k < names.len() {
        let name = names[k].as_bytes();
        if name.len() == to - from {
            let mut same = true;
            let mut j = 0;
            while j < name.len() {
                if name[j] != bytes[from + j] {
                    same = false;
                }
                j += 1;
            }
            if same {
                return Some(k);
            }
        }
        k += 1;
    }
    None
}

/// 带占位符的文字：`tr_fmt!("按 {key}，关闭", key = k)` 或按位置 `tr_fmt!("共 {} 张", n)`。
macro_rules! tr_fmt {
    ($fmt:literal $(,)?) => {{
        const _: () = assert!(
            $crate::i18n::placeholders_ok($fmt, &[]),
            "tr_fmt!：占位符与参数对不上"
        );
        $crate::i18n::subst($crate::i18n::tr($fmt), &[])
    }};
    ($fmt:literal, $($name:ident = $val:expr),+ $(,)?) => {{
        const _: () = assert!(
            $crate::i18n::placeholders_ok($fmt, &[$(stringify!($name)),+]),
            "tr_fmt!：占位符与参数对不上"
        );
        // 参数是 `io::Error` 的，显示出来的是界面语言的原因（见 `reason::Arg`）；别的原样
        #[allow(unused_imports)]
        use $crate::i18n::reason::{ViaDisplay as _, ViaIo as _};
        $crate::i18n::subst(
            $crate::i18n::tr($fmt),
            &[$((stringify!($name), (&$crate::i18n::reason::Arg(&$val)).shown())),+],
        )
    }};
    ($fmt:literal, $($val:expr),+ $(,)?) => {{
        const _: () = assert!(
            $crate::i18n::placeholders_ok($fmt, &[$({ let _ = stringify!($val); "" }),+]),
            "tr_fmt!：占位符与参数对不上"
        );
        #[allow(unused_imports)]
        use $crate::i18n::reason::{ViaDisplay as _, ViaIo as _};
        $crate::i18n::subst(
            $crate::i18n::tr($fmt),
            &[$(("", (&$crate::i18n::reason::Arg(&$val)).shown())),+],
        )
    }};
}
pub(crate) use tr_fmt;

/// 随数量变化的带占位符的文字：`trn!(n, "共 {count} 张", count = n)`，译文写成“单数|复数”。
#[allow(unused_macros)] // 原型里 guide.rs 没有随数量变化的文字；测试里验证
macro_rules! trn {
    ($n:expr, $fmt:literal, $($name:ident = $val:expr),+ $(,)?) => {{
        const _: () = assert!(
            $crate::i18n::placeholders_ok($fmt, &[$(stringify!($name)),+]),
            "trn!：占位符与参数对不上"
        );
        #[allow(unused_imports)]
        use $crate::i18n::reason::{ViaDisplay as _, ViaIo as _};
        $crate::i18n::subst(
            $crate::i18n::tr_plural($fmt, ($n) as u64),
            &[$((stringify!($name), (&$crate::i18n::reason::Arg(&$val)).shown())),+],
        )
    }};
}
#[allow(unused_imports)]
pub(crate) use trn;

/// 语言包里 `zh` 的译文；中文界面没有语言包。
pub(crate) fn lookup(lang: Lang, zh: &str) -> Option<&'static str> {
    match lang {
        Lang::Zh => None,
        Lang::En => english()?.get(zh),
    }
}

/// 构建时从 `i18n/en.tsv` 压出来的语言包（格式见模块文档）。
static ENGLISH_PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/en.pack"));

fn english() -> Option<&'static Pack> {
    static PACK: OnceLock<Option<Pack>> = OnceLock::new();
    PACK.get_or_init(|| Pack::load(ENGLISH_PACK)).as_ref()
}

const MAGIC: &[u8; 4] = b"PKI1";
const HEADER_LEN: usize = 12;
/// 解压后的上限：自己构建出来的包远小于它，只是不让一个损坏的包声称要几个 GiB。
const MAX_TEXT: usize = 16 << 20;

struct Pack {
    /// 升序的哈希，每个 4 字节小端，直接指着可执行文件里的数据。
    hashes: &'static [u8],
    /// 第 i 条译文在 `text` 里的起点；比条数多一项，最后一项是 `text` 的长度。
    offsets: Vec<u32>,
    /// 解压后的各条译文，各以 NUL 结尾。解压一次就留着（只有英文界面才会走到这里）。
    text: &'static str,
}

impl Pack {
    fn load(bytes: &'static [u8]) -> Option<Pack> {
        if bytes.get(..4)? != MAGIC {
            return None;
        }
        let count = read_u32(bytes, 4)? as usize;
        let raw_len = read_u32(bytes, 8)? as usize;
        if raw_len > MAX_TEXT {
            return None;
        }
        let table_end = HEADER_LEN.checked_add(count.checked_mul(4)?)?;
        let hashes = bytes.get(HEADER_LEN..table_end)?;
        let packed = bytes.get(table_end..)?;
        let mut raw = Vec::with_capacity(raw_len);
        // 多读一个字节：声明的长度与实际不符就当坏包
        DeflateDecoder::new(packed)
            .take(raw_len as u64 + 1)
            .read_to_end(&mut raw)
            .ok()?;
        if raw.len() != raw_len {
            return None;
        }
        let text: &'static str = Box::leak(String::from_utf8(raw).ok()?.into_boxed_str());
        let mut offsets = Vec::with_capacity(count + 1);
        offsets.push(0);
        for (at, byte) in text.bytes().enumerate() {
            if byte == 0 {
                offsets.push(u32::try_from(at + 1).ok()?);
            }
        }
        (offsets.len() == count + 1).then_some(Pack {
            hashes,
            offsets,
            text,
        })
    }

    fn get(&self, zh: &str) -> Option<&'static str> {
        let at = self.find(fnv1a(zh))?;
        let start = self.offsets[at] as usize;
        let end = self.offsets[at + 1] as usize - 1;
        self.text.get(start..end)
    }

    fn find(&self, hash: u32) -> Option<usize> {
        let (mut low, mut high) = (0, self.hashes.len() / 4);
        while low < high {
            let mid = low + (high - low) / 2;
            let at = mid * 4;
            let found = u32::from_le_bytes([
                self.hashes[at],
                self.hashes[at + 1],
                self.hashes[at + 2],
                self.hashes[at + 3],
            ]);
            match found.cmp(&hash) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
            }
        }
        None
    }
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// FNV-1a（32 位）。`build.rs` 里有同样的一份，`tests` 里核对两边一致。
pub(crate) const fn fnv1a(text: &str) -> u32 {
    let bytes = text.as_bytes();
    let mut hash = 0x811c_9dc5_u32;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
}
