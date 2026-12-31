//! 文字识别（OCR）：把图里的字认出来，连同每一行在图里的位置。
//!
//! 不自带识别模型（模型动辄几十兆，而且每种语言一份），用的是各系统本来就有的引擎：
//! Windows 在进程内直接调用 `Windows.Media.Ocr`（WinRT，不写临时文件、不拉起 PowerShell）；
//! macOS 的 Vision 与用户自己装的 tesseract（Linux 只有它）是外挂的程序，由 [`exec`] 启动，
//! 一张图先落成临时的 PNG 文件（大图按 [`tiles`] 切成几块，各块分别识别再拼回来），
//! 识别完临时文件随 [`Staged`] 一起删掉。
//!
//! 这里只管“图进、行出”（行里再有词、有每个字的位置），不管界面怎么展示、文字存到哪去。

mod exec;
pub mod glyphs;
pub mod langs;
pub mod layout;
mod merge;
mod protocol;
pub mod select;
mod tesseract;
#[cfg(test)]
pub mod testing;
mod tiles;
mod vision;
mod windows;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use pikna_raster::Bitmap;

use crate::encode::{self, Format, Frame, Options, PngLevel};
use crate::i18n::{n_, tr, tr_fmt, Msg};
use tiles::Tile;

/// 图里的一个矩形（像素；原点在图的左上角）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// 中心点。
    pub fn centre(&self) -> (i32, i32) {
        (
            self.x.saturating_add(self.w / 2),
            self.y.saturating_add(self.h / 2),
        )
    }
}

/// 一行里的一个词，和它在图里的外框。词怎么分由引擎定：英文多是一个单词，中文往往一个字一个词。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    pub rect: Rect,
}

/// 识别出来的一行字，和它在图里的位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
    /// 引擎交回的各个词与它们的外框，接起来正是 `text`；引擎没给（或对不上）就是空的，
    /// 这时逐字的位置只能按整行的外框匀着估（见 [`glyphs`]）。
    pub words: Vec<Word>,
}

impl Line {
    /// 只有整行文字与外框、没有逐词位置的一行。
    pub fn plain(text: impl Into<String>, rect: Rect) -> Line {
        Line {
            text: text.into(),
            rect,
            words: Vec::new(),
        }
    }

    /// 整理文字（见 [`layout::tidy`]）。带着逐词位置的，核对词接起来确是这行字（只差空白）：
    /// 对得上就让文字与词一字不差地对上（逐字定位靠它），对不上就丢掉词，文字以引擎说的整行为准。
    /// 整理完一个字也不剩的行不要。
    fn tidied(mut self) -> Option<Line> {
        self.words.retain(|word| !word.text.trim().is_empty());
        for word in &mut self.words {
            word.text = word.text.trim().to_string();
        }
        self.text = layout::tidy(&self.text);
        if !self.words.is_empty() {
            let (joined, _) = layout::join_words(self.words.iter().map(|word| word.text.as_str()));
            if without_space(&joined) == without_space(&self.text) {
                self.text = joined;
            } else {
                self.words.clear();
            }
        }
        (!self.text.is_empty()).then_some(self)
    }
}

/// 去掉所有空白之后的文字：比较两种接法是不是同一句话。
fn without_space(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 用哪个引擎。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    /// 系统自带的先试；不行（没装语言、跑不起来）再换 tesseract。Linux 上没有自带的，就是 tesseract。
    #[default]
    Auto,
    /// 只用系统自带的（Windows 的 Windows.Media.Ocr、macOS 的 Vision）。
    System,
    /// 只用 tesseract。
    Tesseract,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Auto, Engine::System, Engine::Tesseract];

    /// 配置文件与命令行里的写法。
    pub fn key(self) -> &'static str {
        match self {
            Engine::Auto => "auto",
            Engine::System => "system",
            Engine::Tesseract => "tesseract",
        }
    }

    /// 读配置文件与命令行里的写法（也认中文名与眼下界面语言里的名字）。
    pub fn from_key(text: &str) -> Option<Engine> {
        let text = text.trim();
        Engine::ALL.into_iter().find(|e| {
            e.key().eq_ignore_ascii_case(text) || e.name().is_some_and(|name| name.matches(text))
        })
    }

    /// 给人看的名字（tesseract 是个专有名词，不翻译，没有 [`Msg`]）。
    fn name(self) -> Option<Msg> {
        match self {
            Engine::Auto => Some(n_("自动")),
            Engine::System => Some(n_("系统自带")),
            Engine::Tesseract => None,
        }
    }

    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        self.name().map_or("tesseract", Msg::tr)
    }

    /// 设置窗口里的一句话说明（两行说明的第二行，放得下一行）。
    pub fn about(self) -> &'static str {
        match self {
            Engine::Auto => tr("系统自带的先试，不行再换 tesseract"),
            Engine::System => tr("只用系统自带的（Windows 与 macOS 上才有）"),
            Engine::Tesseract => tr("只用 tesseract（要另外装，位置在下一项设）"),
        }
    }
}

/// 一个引擎认得的语言，一项是（标签，给人看的名字）。
pub type Languages = Vec<(String, String)>;

/// 识别时的偏好（来自设置与命令行）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    pub engine: Engine,
    /// 想识别的语言（BCP-47 标签，先写的优先）；空就按系统的语言来。
    pub languages: Vec<String>,
    /// tesseract 的位置；没写就自己找。
    pub tesseract: Option<PathBuf>,
}

/// 识别没成的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// 这个引擎用不了（没装、没有这种语言）：换个引擎或装上就行。字里是怎么回事、怎么办。
    Unavailable(String),
    /// 引擎出了错（启动失败、超时、输出读不懂）。
    Failed(String),
    /// 有人叫停了。
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unavailable(why) | Error::Failed(why) => f.write_str(why),
            Error::Cancelled => f.write_str(tr("已取消")),
        }
    }
}

impl std::error::Error for Error {}

/// 一次识别的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recognized {
    /// 识别出的行，按阅读的先后（从上到下）。坐标是整张图里的像素。
    pub lines: Vec<Line>,
    /// 用的引擎。
    pub engine: &'static str,
    /// 实际识别的语言（给人看的）。
    pub language: String,
}

/// 引擎交回的结果：还没拼回整张图。
#[derive(Debug, PartialEq, Eq)]
struct Output {
    /// 实际用的语言（给人看的）。
    language: String,
    /// 每一块图识别出的行，坐标相对那一块。
    tiles: Vec<Vec<Line>>,
}

const TESSERACT: &str = "tesseract";

/// 系统自带的引擎叫什么（给人看的名字要经 [`Msg::tr`] 取：它随界面语言变）。
#[cfg(windows)]
const SYSTEM: Msg = windows::NAME;
#[cfg(target_os = "macos")]
const SYSTEM: Msg = vision::NAME;
#[cfg(not(any(windows, target_os = "macos")))]
const SYSTEM: Msg = n_("系统自带的识别");

/// 这个系统有没有自带的识别引擎。
pub const HAS_SYSTEM: bool = cfg!(any(windows, target_os = "macos"));

/// 认出 `bitmap` 里的字。`cancel` 变成真就尽快停下（[`Error::Cancelled`]）。
pub fn recognize(bitmap: &Bitmap, prefs: &Prefs, cancel: &AtomicBool) -> Result<Recognized, Error> {
    if bitmap.w == 0 || bitmap.h == 0 {
        return Err(Error::Failed(tr("图像是空的").to_string()));
    }
    let tiles_used = std::cell::RefCell::new(None::<Vec<Tile>>);
    let staged_cache = std::cell::RefCell::new(None::<Staged>);
    let (output, engine) = choose(
        prefs.engine,
        HAS_SYSTEM,
        || {
            let (tiles, out) = system_bitmap(
                bitmap,
                &mut staged_cache.borrow_mut(),
                &prefs.languages,
                cancel,
            )?;
            *tiles_used.borrow_mut() = Some(tiles);
            Ok(out)
        },
        || tesseract::locate(prefs.tesseract.as_deref()).is_ok(),
        || {
            let mut slot = staged_cache.borrow_mut();
            if slot.is_none() {
                *slot = Some(Staged::new(bitmap, cancel)?);
            }
            let staged = slot.as_ref().unwrap();
            let out = with_tesseract(staged, prefs, cancel)?;
            *tiles_used.borrow_mut() = Some(staged.tiles.clone());
            Ok(out)
        },
    )?;
    let tiles = tiles_used
        .into_inner()
        .unwrap_or_else(|| tiles::plan(bitmap.w, bitmap.h));
    Ok(Recognized {
        lines: assemble(&tiles, output.tiles),
        engine,
        language: output.language,
    })
}

/// 引擎各自能认哪些语言：引擎的名字，与（标签，显示名）的清单或者没法列出的原因。
pub fn list_languages(
    prefs: &Prefs,
    cancel: &AtomicBool,
) -> Vec<(&'static str, Result<Languages, Error>)> {
    let mut out = Vec::new();
    if HAS_SYSTEM && prefs.engine != Engine::Tesseract {
        out.push((SYSTEM.tr(), system_languages(cancel)));
    }
    if prefs.engine != Engine::System {
        let found = tesseract::locate(prefs.tesseract.as_deref()).and_then(|exe| {
            tesseract::installed_languages(&exe, cancel).map(|codes| {
                codes
                    .into_iter()
                    .filter(|code| tesseract::is_language(code))
                    .map(|code| (langs::from_tesseract(&code), code))
                    .collect()
            })
        });
        // 自动挑引擎时，没装 tesseract 不算问题，不必说
        if !(prefs.engine == Engine::Auto && HAS_SYSTEM && found.is_err()) {
            out.push((TESSERACT, found));
        }
    }
    out
}

#[cfg(windows)]
fn system_languages(cancel: &AtomicBool) -> Result<Languages, Error> {
    windows::languages(cancel)
}

#[cfg(target_os = "macos")]
fn system_languages(cancel: &AtomicBool) -> Result<Languages, Error> {
    vision::languages(cancel)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_languages(_: &AtomicBool) -> Result<Languages, Error> {
    Err(no_system())
}

#[cfg(windows)]
fn system_bitmap(
    bitmap: &Bitmap,
    _staged: &mut Option<Staged>,
    wanted: &[String],
    cancel: &AtomicBool,
) -> Result<(Vec<Tile>, Output), Error> {
    windows::recognize(bitmap, wanted, cancel)
}

#[cfg(target_os = "macos")]
fn system_bitmap(
    bitmap: &Bitmap,
    staged: &mut Option<Staged>,
    wanted: &[String],
    cancel: &AtomicBool,
) -> Result<(Vec<Tile>, Output), Error> {
    if staged.is_none() {
        *staged = Some(Staged::new(bitmap, cancel)?);
    }
    let s = staged.as_ref().unwrap();
    let out = vision::recognize(&s.files, &s.sizes, wanted, cancel)?;
    Ok((s.tiles.clone(), out))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_bitmap(
    _bitmap: &Bitmap,
    _staged: &mut Option<Staged>,
    _wanted: &[String],
    _cancel: &AtomicBool,
) -> Result<(Vec<Tile>, Output), Error> {
    Err(no_system())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn no_system() -> Error {
    Error::Unavailable(tr("这个系统没有自带的文字识别，请安装 tesseract").to_string())
}

fn with_tesseract(staged: &Staged, prefs: &Prefs, cancel: &AtomicBool) -> Result<Output, Error> {
    let exe = tesseract::locate(prefs.tesseract.as_deref())?;
    tesseract::recognize(&exe, &staged.files, &prefs.languages, cancel)
}

/// 引擎的挑选与退路（识别本身由传进来的三个闭包做）：
/// “自动”先用系统自带的；它不行（没装语言、跑不起来）而 tesseract 装着，就换 tesseract；
/// 没有自带引擎的系统上，“自动”就是 tesseract。被叫停不换。
fn choose(
    engine: Engine,
    has_system: bool,
    system: impl FnOnce() -> Result<Output, Error>,
    tesseract_present: impl FnOnce() -> bool,
    tesseract: impl FnOnce() -> Result<Output, Error>,
) -> Result<(Output, &'static str), Error> {
    match engine {
        Engine::System => system().map(|out| (out, SYSTEM.tr())),
        Engine::Tesseract => tesseract().map(|out| (out, TESSERACT)),
        Engine::Auto if !has_system => tesseract().map(|out| (out, TESSERACT)),
        Engine::Auto => match system() {
            Ok(out) => Ok((out, SYSTEM.tr())),
            Err(Error::Cancelled) => Err(Error::Cancelled),
            // 自带的不行：有 tesseract 就换它试；没有就照实说自带的怎么了
            Err(first) => {
                if !tesseract_present() {
                    return Err(first);
                }
                match tesseract() {
                    Ok(out) => Ok((out, TESSERACT)),
                    Err(Error::Cancelled) => Err(Error::Cancelled),
                    Err(second) => Err(both_failed(first, &second)),
                }
            }
        },
    }
}

/// 自带的引擎与 tesseract 都没成：两边的原因都说。自带的是“不可用”（缺语言），整体就还是“不可用”。
fn both_failed(first: Error, second: &Error) -> Error {
    match first {
        Error::Unavailable(a) => Error::Unavailable(tr_fmt!(
            "{a}\n改用 tesseract 也不行：{second}",
            a = a,
            second = second
        )),
        Error::Failed(a) => Error::Failed(tr_fmt!(
            "{a}\n改用 tesseract 也不行：{second}",
            a = a,
            second = second
        )),
        Error::Cancelled => Error::Cancelled,
    }
}

/// 把各块的识别结果放回整张图：每一行（连同各词）换成整图的坐标，不归这一块管的丢掉，
/// 文字整理干净，空行不要。
fn assemble(tiles: &[Tile], found: Vec<Vec<Line>>) -> Vec<Line> {
    let mut lines = Vec::new();
    for (tile, found) in tiles.iter().zip(found) {
        for line in found {
            if let Some(placed) = tile.place(line).and_then(Line::tidied) {
                lines.push(placed);
            }
        }
    }
    lines
}

/// 落成临时文件的图块。离开作用域时整个临时文件夹一起删掉。
struct Staged {
    dir: PathBuf,
    tiles: Vec<Tile>,
    /// 各块的 PNG 文件。
    files: Vec<PathBuf>,
    /// 各块的宽高（像素）。
    sizes: Vec<(usize, usize)>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// 临时文件夹的名字前缀（同一次运行里的不同识别靠序号区分）。
const DIR_PREFIX: &str = "pikna-ocr-";
/// 上次异常退出落下的临时文件夹，过了这么久就清掉。
const STALE_AFTER: Duration = Duration::from_secs(24 * 3600);

impl Staged {
    fn new(bitmap: &Bitmap, cancel: &AtomicBool) -> Result<Staged, Error> {
        let base = std::env::temp_dir();
        sweep(&base, SystemTime::now());
        let mut staged = Staged {
            dir: make_dir(&base)?,
            tiles: Vec::new(),
            files: Vec::new(),
            sizes: Vec::new(),
        };
        let plan = tiles::plan(bitmap.w, bitmap.h);
        // 识别引擎不认透明：垫上白底（文字多半是深色的）
        let flattened;
        let opaque: &Bitmap = if bitmap.opaque {
            bitmap
        } else {
            flattened = bitmap.flattened(0xFF_FFFF);
            &flattened
        };
        let options = Options {
            png_level: PngLevel::Fast,
            ..Options::default()
        };
        for (i, tile) in plan.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let cropped;
            let part: &Bitmap = if tile.w == opaque.w && tile.h == opaque.h {
                opaque
            } else {
                cropped = opaque
                    .cropped(tile.x, tile.y, tile.w, tile.h)
                    .ok_or_else(|| Error::Failed(tr("切不出要识别的那一块图").to_string()))?;
                &cropped
            };
            let frame = Frame {
                bmp: part,
                delay: Duration::ZERO,
            };
            let png = encode::encode(&[frame], Format::Png, &options).map_err(Error::Failed)?;
            let path = staged.dir.join(format!("tile-{i}.png"));
            fs::write(&path, png).map_err(|e| {
                Error::Failed(tr_fmt!(
                    "写不了临时文件 {path}：{e}",
                    path = path.display(),
                    e = e
                ))
            })?;
            staged.files.push(path);
            staged.sizes.push((part.w, part.h));
        }
        staged.tiles = plan;
        Ok(staged)
    }
}

/// 在 `base` 里新建一个本次识别专用的临时文件夹。
fn make_dir(base: &Path) -> Result<PathBuf, Error> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let pid = std::process::id();
    for _ in 0..1000 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("{DIR_PREFIX}{pid}-{n}"));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(Error::Failed(tr_fmt!(
                    "建不了临时文件夹 {dir}：{e}",
                    dir = dir.display(),
                    e = e
                )))
            }
        }
    }
    Err(Error::Failed(
        tr("建不了临时文件夹：名字都被占了").to_string(),
    ))
}

/// 清掉 `base` 里过期的识别临时文件夹（程序上次被强行结束时落下的）。
fn sweep(base: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with(DIR_PREFIX) {
            continue;
        }
        let stale = entry
            .metadata()
            .ok()
            .filter(|m| m.is_dir())
            .and_then(|m| m.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > STALE_AFTER);
        if stale {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests;
