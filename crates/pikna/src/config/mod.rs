//! 配置与状态。
//!
//! 两个文件，各管一摊：
//! - `config.toml` 是用户自己的：快捷键、外部工具、颜色、单实例……程序只读不写
//!   （写了会冲掉用户的注释）。改完保存，窗口一获得焦点就会重新载入。
//! - `state.toml` 是程序自己的：信息条开关、转换面板上次的选项……见 [`State`]。
//!
//! 位置：可执行文件旁边有 `pikna.toml` 就用它（便携模式，状态存进旁边的 `pikna-state.toml`，
//! 整个文件夹拷走就行）；否则放在各系统约定的配置目录里。环境变量 `PIKNA_CONFIG_DIR`
//! 可以强制指定一个目录。

pub mod edit;
pub mod setting;
mod state;
pub mod toml;

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub use state::{ColorPrefs, ConvertPrefs, ExportPrefs, JpegPrefs, State};

use self::toml::{Entry, Value};
use crate::i18n::{self, n_, tr, tr_fmt, Msg, Pref};
use crate::ocr::{self, langs, Engine};
use crate::pick::Format as PickFormat;
use crate::pin;
use crate::platform::assoc::choice;
use crate::rename::batch::{self, ExtCase};
use crate::view::OpenZoom;

/// 外部工具最多几个（和 Vieas 一样是 8 个槽）。
pub const MAX_TOOLS: usize = 8;

/// 找不到存放配置的位置时的说明。
pub const NO_CONFIG_DIR: Msg = n_("找不到存放配置的位置（没有 HOME 或 APPDATA？），\
                                 可以用环境变量 PIKNA_CONFIG_DIR 指定一个文件夹");

/// `[keys]` 里的一条：想绑定的按键或鼠标动作，和要执行的命令（空串表示取消默认绑定）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub trigger: String,
    pub command: String,
    pub line: usize,
}

/// 一个 `[[tool]]`：从菜单或快捷键启动的外部程序。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: String,
    /// 命令行；`%f` 之类的占位符由启动外部工具的代码展开。
    pub run: String,
    /// 顺手绑个快捷键（等于在 `[keys]` 里写一条）。
    pub key: Option<String>,
    pub line: usize,
}

/// 用户写的配置。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// 再次启动时把文件交给已经开着的窗口，而不是另开一个。
    pub single_instance: bool,
    /// 画布底色与鼠标进入时的边框色（不透明 ARGB）；没写就用内置的。
    pub background: Option<u32>,
    pub border: Option<u32>,
    /// 边框宽度（像素，0 是不画）与滚轮每格缩放的百分比；没写就用内置的。
    pub border_width: Option<u32>,
    pub zoom_step: Option<u32>,
    /// 键盘平移一下看窗口的百分之几；没写就用内置的。
    pub pan_step: Option<u32>,
    /// 新打开一张图时怎么定缩放；没写就是 [`OpenZoom::Auto`]。
    pub open_zoom: Option<OpenZoom>,
    /// 取色（`pick-color`）点一下复制哪种写法的颜色值；没写就是 [`PickFormat::Hex`]。
    pub pick_format: Option<PickFormat>,
    /// 颜色通道查看（`channel-next`）里红、绿、蓝用各自的颜色画，而不是灰度；没写就是灰度。
    pub channel_color: Option<bool>,
    /// 对比的“差异”看法（`compare` 切到差异）把差别放大几倍再画；没写就是 8 倍。
    pub diff_gain: Option<u32>,
    /// `[slideshow]`：每张停留多久、播到最后一张之后要不要回到第一张、开始时进不进全屏；
    /// 没写就用内置的。
    pub slideshow_interval: Option<Duration>,
    pub slideshow_loop: Option<bool>,
    pub slideshow_fullscreen: Option<bool>,
    /// `[window]`：窗口是不是总在别的窗口前面；拖窗口的四个角能不能改缩放；
    /// 窗口的角往里多大一块算“在角上”（100% 缩放下的像素数）。
    pub on_top: Option<bool>,
    pub corner_zoom: Option<bool>,
    pub corner_reach: Option<u32>,
    /// `[ui]`：指针碰到窗口顶边时弹不弹工具栏；图比窗口大时指针移到右上角弹不弹导航小窗；
    /// 界面正文字号（100% 缩放下的像素数）；工具栏与导航小窗在指针离开后多久收起（毫秒）；
    /// 信息条上提示停留时间的倍数（百分数）。
    pub toolbar: Option<bool>,
    pub navigator: Option<bool>,
    pub font_size: Option<u32>,
    pub toolbar_delay: Option<u32>,
    pub navigator_delay: Option<u32>,
    pub flash_time: Option<u32>,
    /// `[ui]`：界面用哪种语言；没写就是 [`Pref::Auto`]（跟着系统）。
    pub language: Option<Pref>,
    /// `[ui]`：窗口底部的缩略图条一启动就开着没有；条上缩略图的最长边（100% 缩放下的像素数）。
    pub strip: Option<bool>,
    pub strip_size: Option<u32>,
    /// `[ui]`：画廊里缩略图的最长边（100% 缩放下的像素数）；每张缩略图下面要不要写名字。
    pub gallery_size: Option<u32>,
    pub gallery_names: Option<bool>,
    /// `[ui]`：欢迎页要不要记着、列出最近打开的文件（关掉就不记，已经记下的也清掉）；没写就是要。
    pub recent_files: Option<bool>,
    /// `[browse]`：翻到头之后接着从另一头翻；提前解码相邻的图；超过多大（MB）的文件不预读。
    pub wrap: Option<bool>,
    pub preload: Option<bool>,
    pub preload_max: Option<u32>,
    /// `[cache]`：已解码图像缓存的内存上限（MB）；缩略图缓存的内存上限（MB）。
    pub cache_mb: Option<u32>,
    pub thumb_cache_mb: Option<u32>,
    /// `[edit]`：撤销历史最多保留多少步、最多占多少内存（MB）；编辑视图里参数面板钉在右边一列
    /// 还是浮在画面上、底部要不要状态栏。
    pub undo_steps: Option<u32>,
    pub undo_memory: Option<u32>,
    pub edit_dock: Option<bool>,
    pub edit_status: Option<bool>,
    /// `[files]`：粘贴（Ctrl+V）时，剪贴板里没有图像、也没有文件，但有一段文字是已有文件或文件夹的路径
    /// （可带引号，也认 `file://` 地址），要不要把它打开；没写就是要。
    pub paste_path: Option<bool>,
    /// `[files]`：批量重命名（`Shift+F2`、`pikna rename`）的规则里能预先定好的四项：新名字的模板、
    /// 序号从几开始、补零到几位、扩展名的大小写；没写就是 [`batch::Rule::default`]。
    /// 查找与替换每次现填，不进配置。
    pub rename_pattern: Option<String>,
    pub rename_start: Option<u32>,
    pub rename_digits: Option<u32>,
    pub rename_ext: Option<ExtCase>,
    /// `[default_app]`：`pikna set-default` 与设置里“默认程序”页要设成默认的格式（格式表达式，
    /// 见 [`crate::platform::assoc::choice`]；存的是规范写法）。只有 Windows 用得上；没写就用内置的。
    pub default_formats: Option<String>,
    /// `[ocr]`：文字识别用哪个引擎、认哪些语言（BCP-47 标签，先写的优先）、tesseract 在哪；
    /// 没写就是自动挑引擎、按系统的语言认、自己去找 tesseract。
    pub ocr_engine: Option<Engine>,
    pub ocr_languages: Option<Vec<String>>,
    pub ocr_tesseract: Option<PathBuf>,
    /// `[pin]`：贴图刚贴出来时的不透明度（百分数）、画不画边框、是不是总在最前；
    /// 没写就是完全不透明、画边框、总在最前。
    pub pin_opacity: Option<u32>,
    pub pin_border: Option<bool>,
    pub pin_on_top: Option<bool>,
    pub keys: Vec<Binding>,
    pub tools: Vec<ToolSpec>,
    /// 读配置时发现的问题，每条一句话，带行号，给用户看。
    pub problems: Vec<String>,
}

/// 幻灯片每张停留的秒数能填多少（太短翻得人头晕，太长没有意义）。
pub const SLIDESHOW_SECS: std::ops::RangeInclusive<f64> = 0.5..=3600.0;

/// 整数设置能填多少：字号（再小看不清，再大一屏放不下多少）、边框宽度、滚轮每格缩放的百分比、
/// 缓存上限（MB；最小留够缓存一张大图，最大 16 GiB）。
pub const FONT_SIZE: std::ops::RangeInclusive<i64> = 10..=24;
pub const BORDER_WIDTH: std::ops::RangeInclusive<i64> = 0..=8;
pub const ZOOM_STEP: std::ops::RangeInclusive<i64> = 2..=50;
pub const CACHE_MB: std::ops::RangeInclusive<i64> = 64..=16384;
/// 贴图的不透明度能填多少（百分数；再淡就找不到了）。
pub const PIN_OPACITY: std::ops::RangeInclusive<i64> = 10..=100;
/// 对比的差异看法能放大几倍：1 是原样（差得少的地方几乎全黑），再大也没有意义（差 4 就已经全亮）。
pub const DIFF_GAIN: std::ops::RangeInclusive<i64> = 1..=64;
/// 拖角的判定范围（像素；再小点不中，再大会吃掉窗口边上的操作）、工具栏与导航小窗收起前的等待
/// （毫秒；0 是指针一离开就收）、提示停留时间的倍数（百分数）、键盘平移一下看窗口的百分之几。
pub const CORNER_REACH: std::ops::RangeInclusive<i64> = 4..=40;
pub const HIDE_DELAY_MS: std::ops::RangeInclusive<i64> = 0..=5000;
pub const FLASH_TIME: std::ops::RangeInclusive<i64> = 25..=400;
pub const PAN_STEP: std::ops::RangeInclusive<i64> = 1..=100;
/// 不预读的文件大小（MB，下限留出一张普通照片，上限 1 GiB）、撤销的步数、撤销占内存的上限（MB）。
pub const PRELOAD_MAX_MB: std::ops::RangeInclusive<i64> = 1..=1024;
/// 缩略图条上缩略图的最长边（100% 缩放下的像素数；再小认不出是哪张，再大一条就占去大半个窗口）、
/// 缩略图缓存的内存上限（MB；96 像素的缩略图一张不到 40 KB，大一点的格子才吃内存）、
/// 画廊里缩略图的最长边（再小认不出是哪张；再大一屏只放得下几张，也就失去了“墙”的意思）。
pub const STRIP_SIZE: std::ops::RangeInclusive<i64> = 48..=256;
pub const THUMB_CACHE_MB: std::ops::RangeInclusive<i64> = 16..=2048;
pub const GALLERY_SIZE: std::ops::RangeInclusive<i64> = 64..=384;
pub const UNDO_STEPS: std::ops::RangeInclusive<i64> = 1..=200;
pub const UNDO_MB: std::ops::RangeInclusive<i64> = 64..=16384;
/// 批量重命名的序号：从几开始、补零到几位。
pub const RENAME_START: std::ops::RangeInclusive<i64> = 0..=batch::MAX_START as i64;
pub const RENAME_DIGITS: std::ops::RangeInclusive<i64> = 1..=batch::MAX_DIGITS as i64;

/// 没写的设置用什么：画布底色与边框色（不透明 ARGB）、幻灯片每张停留多久、播完要不要回到第一张，
/// 以及其余的开关与数值。
pub const DEFAULT_BACKGROUND: u32 = 0xFF1B_1B1B;
pub const DEFAULT_BORDER: u32 = 0xFF4C_9AFF;
pub const DEFAULT_BORDER_WIDTH: u32 = 2;
pub const DEFAULT_ZOOM_STEP: u32 = 10;
pub const DEFAULT_SLIDESHOW_INTERVAL: Duration = Duration::from_secs(3);
pub const DEFAULT_SLIDESHOW_LOOP: bool = true;
pub const DEFAULT_ON_TOP: bool = false;
pub const DEFAULT_CORNER_ZOOM: bool = true;
pub const DEFAULT_TOOLBAR: bool = true;
pub const DEFAULT_NAVIGATOR: bool = true;
pub const DEFAULT_FONT_SIZE: u32 = 14;
pub const DEFAULT_WRAP: bool = true;
pub const DEFAULT_PRELOAD: bool = true;
pub const DEFAULT_CACHE_MB: u32 = 512;
pub const DEFAULT_CORNER_REACH: u32 = 14;
pub const DEFAULT_TOOLBAR_DELAY_MS: u32 = 500;
pub const DEFAULT_NAVIGATOR_DELAY_MS: u32 = 400;
pub const DEFAULT_FLASH_TIME: u32 = 100;
pub const DEFAULT_PAN_STEP: u32 = 10;
pub const DEFAULT_PRELOAD_MAX_MB: u32 = 48;
pub const DEFAULT_STRIP: bool = false;
pub const DEFAULT_STRIP_SIZE: u32 = 96;
pub const DEFAULT_GALLERY_SIZE: u32 = 160;
pub const DEFAULT_GALLERY_NAMES: bool = true;
pub const DEFAULT_RECENT_FILES: bool = true;
pub const DEFAULT_THUMB_CACHE_MB: u32 = 128;
pub const DEFAULT_UNDO_STEPS: u32 = 32;
pub const DEFAULT_UNDO_MB: u32 = 768;
pub const DEFAULT_EDIT_DOCK: bool = true;
pub const DEFAULT_EDIT_STATUS: bool = true;
pub const DEFAULT_CHANNEL_COLOR: bool = false;
pub const DEFAULT_DIFF_GAIN: u32 = 8;
pub const DEFAULT_PASTE_PATH: bool = true;
pub const DEFAULT_RENAME_START: u32 = batch::DEFAULT_START;
pub const DEFAULT_RENAME_DIGITS: u32 = batch::DEFAULT_DIGITS;
pub const DEFAULT_SLIDESHOW_FULLSCREEN: bool = true;

/// 给一条问题加上“第 N 行”的开头。
pub(crate) fn at_line(line: usize, what: &str) -> String {
    tr_fmt!("第 {line} 行：{what}", line = line, what = what)
}

/// [`at_line`] 的逆运算：拆出行号与后面的话；没有行号的问题（比如读不了文件）是 `None`。
/// 开头怎么写要问当前语言的模板，别在这里写死“第”字：译成别的语言之后两边才对得上。
pub(crate) fn split_at_line(problem: &str) -> Option<(usize, &str)> {
    let template = tr("第 {line} 行：{what}");
    let (before, rest) = template.split_once("{line}")?;
    let (between, _) = rest.split_once("{what}")?;
    let (digits, what) = problem.strip_prefix(before)?.split_once(between)?;
    Some((digits.parse().ok()?, what))
}

/// 收集问题：先带着行号攒着，最后按行号排好、写成一句话。
#[derive(Default)]
struct Problems(Vec<(usize, String)>);

impl Problems {
    fn add(&mut self, line: usize, what: impl Into<String>) {
        self.0.push((line, what.into()));
    }

    /// 取出 `entry` 的值；类型不对就记一条问题。
    fn want<'a, T>(
        &mut self,
        entry: &'a Entry,
        kind: &str,
        get: impl Fn(&'a Value) -> Option<T>,
    ) -> Option<T> {
        let got = get(&entry.value);
        if got.is_none() {
            self.add(
                entry.line,
                tr_fmt!(
                    "“{entry}”应该是{kind}，这里写的是{arg1}",
                    entry = entry.key,
                    arg1 = entry.value.kind(),
                    kind = kind
                ),
            );
        }
        got
    }

    /// 取出 `entry` 的值，要求是 `range` 里的整数；类型不对或超出范围就记一条问题。
    fn whole(
        &mut self,
        entry: &Entry,
        what: &str,
        range: &std::ops::RangeInclusive<i64>,
    ) -> Option<u32> {
        let Value::Int(n) = entry.value else {
            self.add(
                entry.line,
                tr_fmt!(
                    "“{}”应该是整数，这里写的是{}",
                    entry.key,
                    entry.value.kind()
                ),
            );
            return None;
        };
        if let Some(n) = range.contains(&n).then(|| u32::try_from(n).ok()).flatten() {
            return Some(n);
        }
        self.add(
            entry.line,
            tr_fmt!(
                "{what} {n} 不合适，应在 {range}～{arg1} 之间",
                range = range.start(),
                arg1 = range.end(),
                what = what,
                n = n
            ),
        );
        None
    }

    fn finish(mut self) -> Vec<String> {
        self.0.sort_by_key(|(line, _)| *line);
        self.0
            .into_iter()
            .map(|(line, what)| at_line(line, &what))
            .collect()
    }
}

/// `#rgb` 或 `#rrggbb`，得到不透明的 ARGB。
pub fn parse_color(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        3 => {
            let [r, g, b] = [(n >> 8) & 0xF, (n >> 4) & 0xF, n & 0xF].map(|v| v * 17);
            Some(0xFF00_0000 | (r << 16) | (g << 8) | b)
        }
        6 => Some(0xFF00_0000 | n),
        _ => None,
    }
}

impl Config {
    /// 读一份配置文本。有问题的行跳过，问题记在 `problems` 里；一个字都不写就是默认配置。
    pub fn parse(text: &str) -> Config {
        let doc = toml::parse(text);
        let mut cfg = Config::default();
        let mut problems = Problems::default();
        for p in &doc.problems {
            problems.add(p.line, p.what.clone());
        }

        for e in &doc.root().entries {
            match e.key.as_str() {
                "single_instance" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        cfg.single_instance = v;
                    }
                }
                other => problems.add(e.line, tr_fmt!("不认识的设置“{other}”", other = other)),
            }
        }

        for table in doc.tables.iter().skip(1) {
            // 同名的普通表只认第一个（重复的在读文本时已经记过问题）
            if !table.repeated
                && doc
                    .table(&table.name)
                    .is_some_and(|first| !std::ptr::eq(first, table))
            {
                continue;
            }
            match (table.name.as_str(), table.repeated) {
                ("view", false) => cfg.read_view(table, &mut problems),
                ("slideshow", false) => cfg.read_slideshow(table, &mut problems),
                ("window", false) => cfg.read_window(table, &mut problems),
                ("ui", false) => cfg.read_ui(table, &mut problems),
                ("browse", false) => cfg.read_browse(table, &mut problems),
                ("cache", false) => cfg.read_cache(table, &mut problems),
                ("edit", false) => cfg.read_edit(table, &mut problems),
                ("files", false) => cfg.read_files(table, &mut problems),
                ("default_app", false) => cfg.read_default_app(table, &mut problems),
                ("ocr", false) => cfg.read_ocr(table, &mut problems),
                ("pin", false) => cfg.read_pin(table, &mut problems),
                ("keys", false) => cfg.read_keys(table, &mut problems),
                ("tool", true) => cfg.read_tool(table, &mut problems),
                ("tool", false) => problems.add(
                    table.line,
                    tr("外部工具要写成 [[tool]]（两层方括号，每个工具一段）"),
                ),
                (
                    name @ ("view" | "slideshow" | "window" | "ui" | "browse" | "cache" | "edit"
                    | "files" | "default_app" | "ocr" | "pin" | "keys"),
                    true,
                ) => problems.add(
                    table.line,
                    tr_fmt!("应写成 [{name}]（一层方括号）", name = name),
                ),
                (name, true) => {
                    problems.add(table.line, tr_fmt!("不认识的 [[{name}]]", name = name))
                }
                (name, false) => {
                    problems.add(table.line, tr_fmt!("不认识的 [{name}]", name = name))
                }
            }
        }
        cfg.problems = problems.finish();
        cfg
    }

    fn read_view(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "background" => &mut self.background,
                "border" => &mut self.border,
                "border_width" => {
                    self.border_width = problems.whole(e, tr("边框宽度"), &BORDER_WIDTH);
                    continue;
                }
                "zoom_step" => {
                    self.zoom_step = problems.whole(e, tr("滚轮每格缩放的百分比"), &ZOOM_STEP);
                    continue;
                }
                "pan_step" => {
                    self.pan_step = problems.whole(e, tr("键盘平移一下看窗口的百分比"), &PAN_STEP);
                    continue;
                }
                "open_zoom" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        match OpenZoom::from_key(text) {
                            Some(mode) => self.open_zoom = Some(mode),
                            None => problems.add(
                                e.line,
                                tr_fmt!(
                                    "[view] open_zoom：“{text}”不是打开时的缩放方式，\
                                     应写 auto、actual、fit、fit-width、fit-height、fill 或 keep",
                                    text = text
                                ),
                            ),
                        }
                    }
                    continue;
                }
                "pick_format" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        match PickFormat::from_key(text) {
                            Some(format) => self.pick_format = Some(format),
                            None => problems.add(
                                e.line,
                                tr_fmt!(
                                    "[view] pick_format：“{text}”不是颜色值的写法，\
                                     应写 hex、rgb、hsl、hsv 或 cmyk",
                                    text = text
                                ),
                            ),
                        }
                    }
                    continue;
                }
                "channel_color" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.channel_color = Some(v);
                    }
                    continue;
                }
                "diff_gain" => {
                    self.diff_gain = problems.whole(e, tr("差异的放大倍数"), &DIFF_GAIN);
                    continue;
                }
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[view] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            let Some(text) = problems.want(e, tr("颜色字符串"), Value::as_str) else {
                continue;
            };
            match parse_color(text) {
                Some(color) => *slot = Some(color),
                None => problems.add(
                    e.line,
                    tr_fmt!(
                        "“{text}”不是颜色，应写成 \"#rrggbb\" 或 \"#rgb\"",
                        text = text
                    ),
                ),
            }
        }
    }

    fn read_window(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "on_top" => &mut self.on_top,
                "corner_zoom" => &mut self.corner_zoom,
                "corner_reach" => {
                    self.corner_reach =
                        problems.whole(e, tr("拖角的判定范围（像素）"), &CORNER_REACH);
                    continue;
                }
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[window] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    fn read_ui(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "font_size" => {
                    self.font_size = problems.whole(e, tr("字号"), &FONT_SIZE);
                    continue;
                }
                "toolbar_delay" => {
                    self.toolbar_delay =
                        problems.whole(e, tr("工具栏收起前的等待（毫秒）"), &HIDE_DELAY_MS);
                    continue;
                }
                "navigator_delay" => {
                    self.navigator_delay =
                        problems.whole(e, tr("导航小窗收起前的等待（毫秒）"), &HIDE_DELAY_MS);
                    continue;
                }
                "flash_time" => {
                    self.flash_time = problems.whole(e, tr("提示停留时间的倍数（%）"), &FLASH_TIME);
                    continue;
                }
                "language" => {
                    if let Some(text) = problems.want(e, tr("字符串"), Value::as_str) {
                        match Pref::from_key(text) {
                            Some(pref) => self.language = Some(pref),
                            None => problems.add(
                                e.line,
                                tr_fmt!(
                                    "[ui] language：“{text}”不是界面语言，应写 auto、zh 或 en",
                                    text = text
                                ),
                            ),
                        }
                    }
                    continue;
                }
                "strip_size" => {
                    self.strip_size = problems.whole(e, tr("缩略图的最长边（像素）"), &STRIP_SIZE);
                    continue;
                }
                "gallery_size" => {
                    self.gallery_size =
                        problems.whole(e, tr("画廊缩略图的最长边（像素）"), &GALLERY_SIZE);
                    continue;
                }
                "toolbar" => &mut self.toolbar,
                "navigator" => &mut self.navigator,
                "strip" => &mut self.strip,
                "gallery_names" => &mut self.gallery_names,
                "recent_files" => &mut self.recent_files,
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[ui] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    fn read_browse(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "wrap" => &mut self.wrap,
                "preload" => &mut self.preload,
                "preload_max" => {
                    self.preload_max =
                        problems.whole(e, tr("不预读的文件大小（MB）"), &PRELOAD_MAX_MB);
                    continue;
                }
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[browse] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    fn read_cache(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "size" => self.cache_mb = problems.whole(e, tr("缓存上限（MB）"), &CACHE_MB),
                "thumbs" => {
                    self.thumb_cache_mb =
                        problems.whole(e, tr("缩略图缓存上限（MB）"), &THUMB_CACHE_MB);
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[cache] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    fn read_edit(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "undo_steps" => {
                    self.undo_steps = problems.whole(e, tr("撤销的步数"), &UNDO_STEPS);
                }
                "undo_memory" => {
                    self.undo_memory = problems.whole(e, tr("撤销占内存的上限（MB）"), &UNDO_MB);
                }
                "dock_panels" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.edit_dock = Some(v);
                    }
                }
                "status_bar" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.edit_status = Some(v);
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[edit] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    fn read_files(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "paste_path" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.paste_path = Some(v);
                    }
                }
                "rename_pattern" => {
                    let Some(text) = problems.want(e, tr("字符串"), Value::as_str) else {
                        continue;
                    };
                    match batch::check_pattern(text) {
                        Ok(()) => self.rename_pattern = Some(text.trim().to_string()),
                        Err(why) => {
                            problems
                                .add(e.line, tr_fmt!("[files] rename_pattern：{why}", why = why));
                        }
                    }
                }
                "rename_start" => {
                    self.rename_start =
                        problems.whole(e, tr("批量重命名的起始序号"), &RENAME_START);
                }
                "rename_digits" => {
                    self.rename_digits =
                        problems.whole(e, tr("批量重命名的序号位数"), &RENAME_DIGITS);
                }
                "rename_ext" => {
                    let Some(text) = problems.want(e, tr("字符串"), Value::as_str) else {
                        continue;
                    };
                    match ExtCase::parse(text) {
                        Some(case) => self.rename_ext = Some(case),
                        None => problems.add(
                            e.line,
                            tr_fmt!(
                                "[files] rename_ext：“{text}”不是扩展名的写法，\
                                 应写 keep、lower 或 upper",
                                text = text
                            ),
                        ),
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[files] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    /// 批量重命名的规则（没写的用默认，见 [`batch::Rule::default`]）；
    /// 查找与替换不进配置，这里是空的，由面板与命令行各自去填。
    pub fn rename_rule(&self) -> batch::Rule {
        let default = batch::Rule::default();
        batch::Rule {
            pattern: self.rename_pattern.clone().unwrap_or(default.pattern),
            start: self.rename_start.map_or(default.start, u64::from),
            digits: self.rename_digits.map_or(default.digits, |n| n as usize),
            ext: self.rename_ext.unwrap_or(default.ext),
            ..default
        }
    }

    fn read_default_app(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "formats" => {
                    let Some(text) = problems.want(e, tr("格式表达式（字符串）"), Value::as_str)
                    else {
                        continue;
                    };
                    match choice::parse(text) {
                        Ok(_) => self.default_formats = Some(choice::normalize(text)),
                        Err(why) => {
                            problems.add(e.line, tr_fmt!("[default_app] formats：{why}", why = why))
                        }
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[default_app] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    fn read_ocr(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let key = e.key.as_str();
            if !matches!(key, "engine" | "languages" | "tesseract") {
                problems.add(e.line, tr_fmt!("[ocr] 里不认识的设置“{key}”", key = key));
                continue;
            }
            let Some(text) = problems.want(e, tr("字符串"), Value::as_str) else {
                continue;
            };
            match key {
                "engine" => match Engine::from_key(text) {
                    Some(engine) => self.ocr_engine = Some(engine),
                    None => problems.add(
                        e.line,
                        tr_fmt!(
                            "[ocr] engine：“{text}”不是识别引擎，应写 auto、system 或 tesseract",
                            text = text
                        ),
                    ),
                },
                "languages" => match langs::parse_list(text) {
                    Ok(list) => self.ocr_languages = Some(list),
                    Err(why) => problems.add(e.line, tr_fmt!("[ocr] languages：{why}", why = why)),
                },
                // 空串是“自己去找”
                _ => {
                    self.ocr_tesseract = Some(text.trim())
                        .filter(|t| !t.is_empty())
                        .map(PathBuf::from);
                }
            }
        }
    }

    /// 识别文字时的偏好（没写的用默认：自动挑引擎、按系统语言、自己找 tesseract）。
    pub fn ocr_prefs(&self) -> ocr::Prefs {
        ocr::Prefs {
            engine: self.ocr_engine.unwrap_or_default(),
            languages: self.ocr_languages.clone().unwrap_or_default(),
            tesseract: self.ocr_tesseract.clone(),
        }
    }

    fn read_pin(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "opacity" => {
                    self.pin_opacity = problems.whole(e, tr("贴图的不透明度"), &PIN_OPACITY);
                    continue;
                }
                "border" => &mut self.pin_border,
                "on_top" => &mut self.pin_on_top,
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[pin] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                *slot = Some(v);
            }
        }
    }

    /// 窗口的角往里多大一块算“在角上”（`window.corner_reach`，100% 缩放下的像素数）。
    pub fn corner_reach_px(&self) -> f64 {
        f64::from(self.corner_reach.unwrap_or(DEFAULT_CORNER_REACH))
    }

    /// 工具栏（`ui.toolbar_delay`）与导航小窗（`ui.navigator_delay`）在指针离开后多久收起。
    pub fn toolbar_hide_delay(&self) -> Duration {
        let ms = self.toolbar_delay.unwrap_or(DEFAULT_TOOLBAR_DELAY_MS);
        Duration::from_millis(u64::from(ms))
    }

    pub fn navigator_hide_delay(&self) -> Duration {
        let ms = self.navigator_delay.unwrap_or(DEFAULT_NAVIGATOR_DELAY_MS);
        Duration::from_millis(u64::from(ms))
    }

    /// 信息条上提示停留时间的倍数（`ui.flash_time`，1.0 是原样）。
    pub fn flash_scale(&self) -> f64 {
        f64::from(self.flash_time.unwrap_or(DEFAULT_FLASH_TIME)) / 100.0
    }

    /// 键盘平移一下看窗口的几分之几（`view.pan_step`，0.1 是十分之一）。
    pub fn pan_fraction(&self) -> f64 {
        f64::from(self.pan_step.unwrap_or(DEFAULT_PAN_STEP)) / 100.0
    }

    /// 超过多少字节的文件不预读（`browse.preload_max`）。
    pub fn preload_max_bytes(&self) -> u64 {
        u64::from(self.preload_max.unwrap_or(DEFAULT_PRELOAD_MAX_MB)) << 20
    }

    /// 缩略图缓存最多占多少字节（`cache.thumbs`）。
    pub fn thumb_cache_bytes(&self) -> usize {
        (self.thumb_cache_mb.unwrap_or(DEFAULT_THUMB_CACHE_MB) as usize) << 20
    }

    /// 撤销历史最多多少步、最多占多少字节（`edit.undo_steps`、`edit.undo_memory`）。
    pub fn undo_limits(&self) -> (usize, usize) {
        let steps = self.undo_steps.unwrap_or(DEFAULT_UNDO_STEPS) as usize;
        let bytes = (self.undo_memory.unwrap_or(DEFAULT_UNDO_MB) as usize) << 20;
        (steps, bytes)
    }

    /// 开始幻灯片时进不进全屏（`slideshow.fullscreen`）。
    pub fn slideshow_goes_fullscreen(&self) -> bool {
        self.slideshow_fullscreen
            .unwrap_or(DEFAULT_SLIDESHOW_FULLSCREEN)
    }

    /// 贴图的设置（没写的用默认，见 [`pin::Options::default`]）。
    pub fn pin_options(&self) -> pin::Options {
        let default = pin::Options::default();
        pin::Options {
            opacity: self
                .pin_opacity
                .and_then(|n| u8::try_from(n).ok())
                .unwrap_or(default.opacity),
            border: self.pin_border.unwrap_or(default.border),
            on_top: self.pin_on_top.unwrap_or(default.on_top),
        }
    }

    fn read_slideshow(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            match e.key.as_str() {
                "interval" => {
                    let Some(secs) = problems.want(e, tr("秒数（数字）"), Value::as_number)
                    else {
                        continue;
                    };
                    if SLIDESHOW_SECS.contains(&secs) {
                        self.slideshow_interval = Some(Duration::from_secs_f64(secs));
                    } else {
                        problems.add(
                            e.line,
                            tr_fmt!(
                                "幻灯片每张停留 {secs} 秒不合适，应在 {start}～{end} 之间",
                                start = SLIDESHOW_SECS.start(),
                                end = SLIDESHOW_SECS.end(),
                                secs = secs
                            ),
                        );
                    }
                }
                "loop" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.slideshow_loop = Some(v);
                    }
                }
                "fullscreen" => {
                    if let Some(v) = problems.want(e, tr("true 或 false"), Value::as_bool) {
                        self.slideshow_fullscreen = Some(v);
                    }
                }
                other => problems.add(
                    e.line,
                    tr_fmt!("[slideshow] 里不认识的设置“{other}”", other = other),
                ),
            }
        }
    }

    fn read_keys(&mut self, table: &toml::Table, problems: &mut Problems) {
        for e in &table.entries {
            if let Some(command) = problems.want(e, tr("命令名（字符串）"), Value::as_str) {
                self.keys.push(Binding {
                    trigger: e.key.clone(),
                    command: command.trim().to_string(),
                    line: e.line,
                });
            }
        }
    }

    fn read_tool(&mut self, table: &toml::Table, problems: &mut Problems) {
        let mut name = None;
        let mut run = None;
        let mut key = None;
        for e in &table.entries {
            let slot = match e.key.as_str() {
                "name" => &mut name,
                "run" => &mut run,
                "key" => &mut key,
                other => {
                    problems.add(
                        e.line,
                        tr_fmt!("[[tool]] 里不认识的设置“{other}”", other = other),
                    );
                    continue;
                }
            };
            *slot = problems
                .want(e, tr("字符串"), Value::as_str)
                .map(str::to_string);
        }
        let Some(run) = run.filter(|r| !r.trim().is_empty()) else {
            problems.add(
                table.line,
                tr("[[tool]] 缺少 run（要执行的命令行），这一项被忽略"),
            );
            return;
        };
        if self.tools.len() >= MAX_TOOLS {
            problems.add(
                table.line,
                tr_fmt!(
                    "外部工具最多 {MAX_TOOLS} 个，这一项被忽略",
                    MAX_TOOLS = MAX_TOOLS
                ),
            );
            return;
        }
        let name = name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| program_name(&run));
        self.tools.push(ToolSpec {
            name,
            run,
            key: key.filter(|k| !k.trim().is_empty()),
            line: table.line,
        });
    }
}

/// 命令行里程序的名字（不含目录与扩展名），没起名的外部工具拿它当菜单上的字。
fn program_name(run: &str) -> String {
    let run = run.trim();
    let first = match run.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => run.split_whitespace().next().unwrap_or(""),
    };
    // 两种分隔符都认：配置在哪个系统上写的，路径就是哪个系统的写法
    let file = first.rsplit(['/', '\\']).next().unwrap_or(first);
    file.rsplit_once('.')
        .map(|(stem, _)| stem)
        .filter(|stem| !stem.is_empty())
        .unwrap_or(file)
        .to_string()
}

/// 配置与状态文件的位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
    /// 单实例的登记文件（见 [`crate::instance`]）。
    pub instance: PathBuf,
}

impl Paths {
    /// 按当前环境找；找不到可写的位置（例如没有 HOME）就是 `None`，那就不存也不读。
    pub fn locate() -> Option<Paths> {
        Paths::locate_with(
            |name| std::env::var_os(name),
            std::env::current_exe().ok().as_deref(),
        )
    }

    fn locate_with(env: impl Fn(&str) -> Option<OsString>, exe: Option<&Path>) -> Option<Paths> {
        let nonempty = |name: &str| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let in_dir = |dir: PathBuf| Paths {
            config: dir.join("config.toml"),
            state: dir.join("state.toml"),
            instance: dir.join("instance"),
        };
        if let Some(dir) = nonempty("PIKNA_CONFIG_DIR") {
            return Some(in_dir(dir));
        }
        if let Some(dir) = exe.and_then(Path::parent) {
            let portable = dir.join("pikna.toml");
            if portable.is_file() {
                return Some(Paths {
                    config: portable,
                    state: dir.join("pikna-state.toml"),
                    instance: dir.join("pikna-instance"),
                });
            }
        }
        let base = if cfg!(windows) {
            nonempty("APPDATA")
        } else if cfg!(target_os = "macos") {
            nonempty("HOME").map(|home| home.join("Library").join("Application Support"))
        } else {
            nonempty("XDG_CONFIG_HOME")
                .filter(|dir| dir.is_absolute())
                .or_else(|| nonempty("HOME").map(|home| home.join(".config")))
        };
        base.map(|base| in_dir(base.join("pikna")))
    }
}

/// 运行时持有的配置与状态。
pub struct Settings {
    paths: Option<Paths>,
    pub config: Config,
    /// 读 `config.toml` 时它的修改时间；文件没有就是 `None`。
    stamp: Option<SystemTime>,
    pub state: State,
    /// 状态文件上次读到（或写出）的内容，没变就不用再写。
    saved: String,
}

impl Settings {
    /// 按环境找到文件并读进来，界面语言也按配置里写的定下来。
    pub fn load() -> Settings {
        let settings = Settings::open(Paths::locate());
        i18n::configure(settings.config.language);
        settings
    }

    /// 读 `paths` 指的文件；`None` 表示不读不写（全用默认）。
    pub fn open(paths: Option<Paths>) -> Settings {
        let (config, stamp) = paths
            .as_ref()
            .map_or_else(|| (Config::default(), None), |p| read_config(&p.config));
        let saved = paths
            .as_ref()
            .and_then(|p| fs::read(&p.state).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        Settings {
            paths,
            config,
            stamp,
            state: State::parse(&saved),
            saved,
        }
    }

    pub fn config_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|p| p.config.as_path())
    }

    pub fn state_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|p| p.state.as_path())
    }

    pub fn instance_path(&self) -> Option<&Path> {
        self.paths.as_ref().map(|p| p.instance.as_path())
    }

    /// `config.toml` 在磁盘上变过（改了、新建了、删了）就重新读，返回是不是重读了。
    pub fn reload_config(&mut self) -> bool {
        let Some(paths) = &self.paths else {
            return false;
        };
        let now = fs::metadata(&paths.config).and_then(|m| m.modified()).ok();
        if now == self.stamp {
            return false;
        }
        self.reread_config();
        true
    }

    /// 不管文件变没变，重新读一遍 `config.toml`（刚由程序自己改过它时用：
    /// 有的文件系统修改时间只精确到秒，一秒内改两次会被 [`reload_config`](Self::reload_config) 漏掉）。
    pub fn reread_config(&mut self) {
        if let Some(paths) = &self.paths {
            let (config, stamp) = read_config(&paths.config);
            self.config = config;
            self.stamp = stamp;
            // 配置里的界面语言改了（或删了）立刻生效；界面上随语言排的东西由调用的一方去重排
            i18n::configure(self.config.language);
        }
    }

    /// 把 `ops` 写进配置文件（只动要改的那几行，见 [`setting`]）并重新读一遍；
    /// 返回文件是不是真的变了。没有存放配置的位置、值不合适或写不进去，都说明为什么，不改文件。
    pub fn change(&mut self, ops: &[setting::Op]) -> Result<bool, String> {
        let path = self
            .config_path()
            .ok_or_else(|| NO_CONFIG_DIR.tr())?
            .to_path_buf();
        let changed = setting::apply_to_file(&path, ops)?;
        if changed {
            self.reread_config();
        }
        Ok(changed)
    }

    /// 眼下的状态已经写进了状态文件（或者本来就没有变）。没有地方写、写不进去时是假。
    pub fn state_is_saved(&self) -> bool {
        State::parse(&self.saved) == self.state
    }

    /// 状态有变化才写；写失败不打扰用户，下次还会再试。
    pub fn save_state(&mut self) {
        let Some(paths) = &self.paths else {
            return;
        };
        let text = self.state.render();
        // 读回来的旧文本可能排版不同，按解析结果比，免得白写
        if self.state_is_saved() {
            return;
        }
        match write_atomically(&paths.state, &text) {
            Ok(()) => self.saved = text,
            Err(e) => eprintln!("{}", tr_fmt!("pikna: 保存状态失败：{e}", e = e)),
        }
    }
}

fn read_config(path: &Path) -> (Config, Option<SystemTime>) {
    let stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
    let config = match fs::read(path) {
        Ok(bytes) => Config::parse(&String::from_utf8_lossy(&bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Config::default(),
        Err(e) => Config {
            problems: vec![tr_fmt!(
                "读不了配置文件 {path}：{e}",
                path = path.display(),
                e = e
            )],
            ..Config::default()
        },
    };
    (config, stamp)
}

/// 文件还不存在才建出来（连同目录）并写入 `contents`；已经有了就一个字也不动。
/// 返回是不是新建了。
pub fn create_if_missing(path: &Path, contents: &str) -> io::Result<bool> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            file.write_all(contents.as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// 先写临时文件再改名：写到一半断电，也不会留下半份状态。
pub fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod tests;
