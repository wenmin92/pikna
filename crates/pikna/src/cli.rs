//! 命令行：`pikna convert` 批量转换格式，顺带做缩放、裁剪、旋转与滤镜。
//!
//! 第一个参数不是子命令（比如是一张图的路径）就不归这里管，照常打开窗口看图。
//! 处理按命令行上出现的先后顺序依次进行（和 ImageMagick 一样）：`--crop … --resize …`
//! 与 `--resize … --crop …` 结果不同。色彩校正的几个选项合成一步，放在第一个出现的位置。

mod canvas;
mod commands;
mod effects;
mod frames;
mod help;
mod ocr;
mod parse;
mod pin;
mod rename;
mod settings;

pub(crate) use help::help;
pub use parse::parse;
use parse::*;
pub use settings::ConfigCmd;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use pikna_raster::{Adjust, Filter, Fx};

use crate::batch::{self, Conflict, Event, Item, Pages, Pool, Summary, Target};
use crate::codec;
use crate::config::{JpegPrefs, Settings};
use crate::convert::{Dim, Request, Step};
use crate::edit::{EditOp, MAX_SIDE};
use crate::encode::{Format, Options, PngLevel, Sampling};
use crate::i18n::{comma_sep, tr, tr_fmt};
use crate::keymap::{self, Keymap};
use crate::lossless;
use crate::platform::assoc::choice;
use crate::platform::{self, assoc};
use crate::source::Source;

/// 解析出的命令。
#[derive(Debug)]
pub enum Command {
    Help,
    Version,
    Convert(Job),
    /// 识别图里的文字。
    Ocr(ocr::Job),
    /// 把动画的每一帧各存成一个文件。
    Frames(frames::Job),
    /// 把图钉在屏幕最上层。
    Pin(pin::Job),
    /// 批量改名。
    Rename(rename::Job),
    /// 列出命令与按键绑定。
    Keys,
    /// 查看、修改配置文件。
    Config(ConfigCmd),
    /// 登记为默认看图软件；`open_settings` 为真时再打开系统里完成最后一步的设置页。
    Register {
        open_settings: bool,
    },
    /// 撤销登记。
    Unregister,
    /// 把格式设成默认程序（实验性，仅 Windows），或换回去、列出能写的名字。
    /// `open_settings`：试不成而退回到登记时，要不要打开系统里的设置页。
    SetDefault {
        action: DefaultAction,
        open_settings: bool,
    },
}

/// `set-default` 要做的事。
#[derive(Debug, PartialEq, Eq)]
pub enum DefaultAction {
    /// 把这份格式表达式（已规范化）里的格式设成默认程序；`None` 用配置里的 `default_app.formats`。
    Claim(Option<String>),
    /// `--undo`：换回设成默认之前的程序。
    Undo,
    /// `--list`：列出能写的组合与格式名。
    List,
}

/// `convert` 的全部设置。
#[derive(Debug)]
pub struct Job {
    pub inputs: Vec<OsString>,
    pub target: Target,
    pub format: Option<Format>,
    pub quality: u8,
    /// WebP 用无损保存；`--webp-lossy` 改成有损（质量同 `quality`）。
    pub webp_lossless: bool,
    /// AVIF 编码速度（1..=10，`--avif-speed`）；越大越快、文件越大。
    #[cfg(feature = "avif-out")]
    pub avif_speed: u8,
    /// JPEG 的色度采样、渐进式、大小上限（字节）；只对输出成 JPEG 的有用。
    pub sampling: Sampling,
    pub progressive: bool,
    pub max_bytes: Option<u64>,
    /// 给输出的 JPEG、PNG、GIF 写的注释：`Some("")` 是不要注释，`None` 跟着元数据走（见 [`Options::comment`]）。
    pub comment: Option<String>,
    /// PNG、GIF、BMP 的颜色数上限、抖动、PNG 压缩力度；`None` 是不限颜色数。
    pub colors: Option<u16>,
    pub dither: bool,
    pub png_level: PngLevel,
    pub steps: Vec<Step>,
    pub conflict: Conflict,
    /// 文档（PDF、AI、多页 TIFF、DCX）转哪几页；默认只转第一页。
    pub pages: Pages,
    /// 不把原图的 EXIF、色彩配置文件与 PNG 的别的文字块带进输出。
    pub strip: bool,
    /// 带进的元数据里抹掉拍摄地点（GPS 坐标、城市名等），其余照常保留。
    pub strip_location: bool,
    /// 同时做几个；`None` 按处理器核数。
    pub jobs: Option<usize>,
}

impl Job {
    /// 每个文件都要做的处理与编码参数。
    fn request(&self) -> Request {
        Request {
            steps: self.steps.clone(),
            options: Options {
                jpeg_quality: self.quality,
                webp_quality: self.quality,
                webp_lossless: self.webp_lossless,
                #[cfg(feature = "avif-out")]
                avif_quality: self.quality,
                #[cfg(feature = "avif-out")]
                avif_speed: self.avif_speed,
                jpeg_sampling: self.sampling,
                jpeg_progressive: self.progressive,
                jpeg_max_bytes: self.max_bytes,
                comment: self.comment.clone(),
                colors: self.colors,
                dither: self.dither,
                png_level: self.png_level,
                strip_location: self.strip_location,
                ..Options::default()
            },
            keep_meta: !self.strip,
            // 命令行是脚本用法：--overwrite 就是直接覆盖
            recycle_old: false,
        }
    }
}

/// `*` 与 `?` 通配（不分大小写）。
fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    // 最近一个 `*` 的位置，以及它当前吞到了名字的哪里
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        // `*` 先于逐字比较：名字里本来就有 `*`（Linux、macOS 的文件名允许）时，模式里的 `*` 仍是通配
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// 目录里的文件（不含子目录），按名字排序；`keep` 决定留哪些。
fn files_in(dir: &Path, keep: impl Fn(&str) -> bool) -> Result<Vec<PathBuf>, String> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = fs::read_dir(dir)
        .map_err(|e| tr_fmt!("无法读取 {dir}：{e}", dir = dir.display(), e = e))?;
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| keep(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    found.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    Ok(found)
}

/// 输入参数展开成文件列表：文件夹取其中的全部图像，带通配符的按名字匹配。
fn expand_inputs(raw: &[OsString]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for item in raw {
        let path = PathBuf::from(item);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if path.is_dir() {
            out.extend(files_in(&path, |n| {
                Path::new(n)
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(codec::is_image_ext)
            })?);
        } else if path.exists() {
            out.push(path);
        } else if let Some(pattern) = name.filter(|n| n.contains(['*', '?'])) {
            let dir = path.parent().unwrap_or(Path::new(""));
            let found = files_in(dir, |n| wildcard_match(&pattern, n))?;
            if found.is_empty() {
                return Err(tr_fmt!("没有文件匹配 {}", path.display()));
            }
            out.extend(found);
        } else {
            return Err(tr_fmt!("找不到 {path}", path = path.display()));
        }
    }
    Ok(out)
}

/// 多线程各做各的，结果到达的先后不定；这里把它们攒起来，按输入的顺序一条条打印。
#[derive(Default)]
struct Report {
    /// 一共要做几个（排好计划之后才知道）。
    total: usize,
    /// 下一条该打印的序号。
    next: usize,
    waiting: BTreeMap<usize, Item>,
}

impl Report {
    fn push(&mut self, item: Item) {
        self.waiting.insert(item.index, item);
        while let Some(item) = self.waiting.remove(&self.next) {
            self.show(&item);
            self.next += 1;
        }
    }

    fn show(&self, item: &Item) {
        let progress = format!("[{}/{}]", item.index + 1, self.total);
        let file = item
            .source
            .container()
            .map_or_else(|| item.source.label(), |p| p.display().to_string());
        // 转的是文档的某一页：写明第几页，失败时才知道是哪一页
        let input = match item.page {
            Some(page) => tr_fmt!("{file} 第 {page} 页", page = page + 1, file = file),
            None => file,
        };
        match &item.result {
            Ok(done) => println!("{}", done_line(&progress, &input, done)),
            Err(e) => eprintln!(
                "{}",
                tr_fmt!(
                    "{progress} 失败 {input}：{e}",
                    progress = progress,
                    input = input,
                    e = e
                )
            ),
        }
    }
}

/// 转成功的那一行：序号、输入、输出、前后的尺寸、字节数，大小超限时再加一句附注。
fn done_line(progress: &str, input: &str, done: &batch::Converted) -> String {
    let (from, to) = (done.done.from, done.done.to);
    let note = if done.done.over_limit {
        tr("（压到最低质量仍超出 --max-size）")
    } else {
        ""
    };
    let line = tr_fmt!(
        "{progress} {input} → {output}  {w1}×{h1} → {w2}×{h2}  {bytes} 字节{note}",
        progress = progress,
        input = input,
        output = done.output.display(),
        w1 = from.0,
        h1 = from.1,
        w2 = to.0,
        h2 = to.1,
        bytes = done.done.bytes,
        note = note
    );
    // 没有附注时，译文里隔开附注的那个空格不能留在行尾
    line.trim_end().to_string()
}

fn summary_line(s: &Summary) -> String {
    let mut parts = vec![tr_fmt!("成功 {ok} 个", ok = s.ok)];
    if s.failed > 0 {
        parts.push(tr_fmt!("失败 {failed} 个", failed = s.failed));
    }
    if s.skipped > 0 {
        parts.push(tr_fmt!(
            "跳过 {skipped} 个（输出已存在）",
            skipped = s.skipped
        ));
    }
    if s.over_limit > 0 {
        parts.push(tr_fmt!(
            "{over} 个压到最低质量仍超出大小上限",
            over = s.over_limit
        ));
    }
    tr_fmt!("完成：{}", parts.join(comma_sep()))
}

fn convert_all(job: &Job) -> i32 {
    let inputs = match expand_inputs(&job.inputs) {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => {
            eprintln!("{}", tr("pikna: 没有找到可转换的图像"));
            return 2;
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            return 2;
        }
    };
    if let Target::Dir(dir) = &job.target {
        if let Err(e) = fs::create_dir_all(dir) {
            eprintln!(
                "{}",
                tr_fmt!("pikna: 无法创建 {dir}：{e}", dir = dir.display(), e = e)
            );
            return 2;
        }
    }
    let batch = batch::Job {
        sources: inputs.into_iter().map(Source::file).collect(),
        pages: job.pages.clone(),
        target: job.target.clone(),
        format: job.format,
        conflict: job.conflict,
        request: job.request(),
        pool: Pool {
            workers: job.jobs.unwrap_or_else(batch::default_workers),
            gentle: false,
        },
    };
    let report = Mutex::new(Report::default());
    let outcome = Mutex::new(None);
    // 命令行没有“取消”：Ctrl+C 直接结束进程（写文件先写临时文件再改名，不会留下半个输出）
    let never = AtomicBool::new(false);
    batch::execute(&batch, &never, &|event| {
        let mut report = report.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            Event::Planned { total } => report.total = total,
            Event::Item(item) => report.push(item),
            Event::Done(result) => {
                *outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            }
        }
    });
    match outcome.into_inner().unwrap_or_else(PoisonError::into_inner) {
        Some(Ok(summary)) => {
            println!("{}", summary_line(&summary));
            i32::from(summary.failed > 0)
        }
        Some(Err(why)) => {
            eprintln!("pikna: {why}");
            2
        }
        None => {
            eprintln!("{}", tr("pikna: 内部错误：转换没有给出结果"));
            1
        }
    }
}

/// `pikna keys` 的输出，以及配置里读不懂的地方（按键表是默认设置加上配置文件里的改动）。
fn keys_report(settings: &Settings) -> (String, Vec<String>) {
    let (keymap, problems) = Keymap::from_config(&settings.config);
    (keymap::listing(&keymap), problems)
}

/// `pikna register`：登记为默认看图软件，并（要求时）打开系统里完成最后一步的设置页。
fn register_command(open_settings: bool) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("{}", tr_fmt!("pikna: 找不到程序自己的位置：{e}", e = e));
            return 1;
        }
    };
    match platform::assoc::register(&exe) {
        Ok(text) => {
            print!("{text}");
            if open_settings {
                if let Err(e) = platform::assoc::open_settings() {
                    eprintln!("pikna: {e}");
                }
            }
            0
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            1
        }
    }
}

/// `pikna set-default`：见 [`Command::SetDefault`]。
fn set_default_command(action: DefaultAction, open_settings: bool) -> i32 {
    match action {
        DefaultAction::List => {
            print!("{}", choice::listing());
            0
        }
        DefaultAction::Undo => match assoc::restore() {
            Ok(done) => {
                print!("{}", done.report());
                0
            }
            Err(e) => {
                eprintln!("pikna: {e}");
                1
            }
        },
        DefaultAction::Claim(formats) => claim_command(formats, open_settings),
    }
}

/// 把格式设成默认程序；系统不收（或不是 Windows）就说原因，Windows 上再退回到 `register` 的做法。
/// 没能一键设好都是退出码 1：脚本里能看出来还差用户点选。
fn claim_command(formats: Option<String>, open_settings: bool) -> i32 {
    if !assoc::CAN_CLAIM {
        eprintln!(
            "{}",
            tr("pikna: 一键设为默认只有 Windows 上有；这个系统请运行 pikna register")
        );
        return 1;
    }
    let formats = formats.unwrap_or_else(|| {
        Settings::load()
            .config
            .default_formats
            .unwrap_or_else(|| choice::DEFAULT_FORMATS.to_string())
    });
    let chosen = match choice::parse(&formats) {
        Ok(chosen) => chosen,
        Err(why) => {
            eprintln!("pikna: {why}");
            return 2;
        }
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("{}", tr_fmt!("pikna: 找不到程序自己的位置：{e}", e = e));
            return 1;
        }
    };
    match assoc::claim(&exe, &chosen) {
        Ok(done) => {
            print!("{}", done.report());
            0
        }
        Err(why) => {
            eprintln!("{}", tr_fmt!("pikna: 实验性做法没成：{why}", why = why));
            eprintln!("{}", tr("退回到登记，由你在系统设置页里点选："));
            register_command(open_settings);
            1
        }
    }
}

/// `pikna unregister`：撤销登记。
fn unregister_command() -> i32 {
    match platform::assoc::unregister() {
        Ok(text) => {
            print!("{text}");
            0
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            1
        }
    }
}

/// 版本号，后面跟着编出这一版的提交（括号里；取不到提交就只有版本号，见 `build.rs`）。
/// 报缺陷时贴这一行，就知道是哪一版。
fn version_label(commit: Option<&str>) -> String {
    match commit {
        Some(commit) => format!("{} ({commit})", env!("CARGO_PKG_VERSION")),
        None => env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// `--version` 的输出：版本号，再交代许可证与源码在哪里取
/// （MPL-2.0 第 3.2 条：发布可执行文件要告诉收到的人源码的获取方式）。
fn version_text() -> String {
    tr_fmt!(
        "pikna {version}\n\
         以 MPL-2.0 许可发布；源码：{source}\n\
         第三方组件的许可证见随程序发布的 THIRD-PARTY-NOTICES.txt\n",
        version = version_label(option_env!("PIKNA_COMMIT")),
        source = env!("CARGO_PKG_REPOSITORY")
    )
}

/// 命令行模式的入口：不是命令行用法就返回 `None`（该开窗口了），否则做完事返回退出码。
pub fn run(args: &[OsString]) -> Option<i32> {
    let first = args.first()?.to_str()?;
    if !commands::is_command(first) {
        return None;
    }
    platform::attach_console();
    Some(match parse(args) {
        Ok(Command::Help) => {
            print!("{}", help());
            0
        }
        Ok(Command::Version) => {
            print!("{}", version_text());
            0
        }
        Ok(Command::Keys) => {
            let (text, problems) = keys_report(&Settings::load());
            print!("{text}");
            for problem in &problems {
                eprintln!(
                    "{}",
                    tr_fmt!("pikna: 配置文件有问题：{problem}", problem = problem)
                );
            }
            0
        }
        Ok(Command::Config(cmd)) => {
            let done = settings::execute(cmd, &mut Settings::load());
            print!("{}", done.out);
            eprint!("{}", done.err);
            done.code
        }
        Ok(Command::Register { open_settings }) => register_command(open_settings),
        Ok(Command::Unregister) => unregister_command(),
        Ok(Command::SetDefault {
            action,
            open_settings,
        }) => set_default_command(action, open_settings),
        Ok(Command::Convert(job)) => convert_all(&job),
        Ok(Command::Ocr(job)) => ocr::run(&job, Settings::load().config.ocr_prefs()),
        Ok(Command::Frames(job)) => frames::run(&job),
        Ok(Command::Pin(job)) => pin::run(&job, Settings::load().config.pin_options()),
        Ok(Command::Rename(job)) => rename::run(&job, &Settings::load().config.rename_rule()),
        Err(e) => {
            eprintln!("pikna: {e}");
            2
        }
    })
}

#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod tests;
