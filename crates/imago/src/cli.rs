//! 命令行：`imago convert` 批量转换格式，顺带做缩放、裁剪、旋转与滤镜。
//!
//! 第一个参数不是子命令（比如是一张图的路径）就不归这里管，照常打开窗口看图。
//! 处理按命令行上出现的先后顺序依次进行（和 ImageMagick 一样）：`--crop … --resize …`
//! 与 `--resize … --crop …` 结果不同。色彩校正的几个选项合成一步，放在第一个出现的位置。

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use imago_raster::{Adjust, Filter, Fx};

use crate::batch::{self, Conflict, Event, Item, Pool, Summary, Target};
use crate::codec;
use crate::convert::{Dim, Request, Step};
use crate::edit::{EditOp, MAX_SIDE};
use crate::encode::{Format, Options};
use crate::platform;
use crate::source::Source;

const HELP: &str = "\
imago：小巧的看图与转换工具

用法：
  imago [图像或压缩包]              打开窗口看图
  imago convert [选项] <输入>...    转换格式，可顺带编辑
  imago --help | --version

convert 的输入可以是文件、文件夹（其中所有图像）或带 * ? 的通配符。

输出：
  -o, --output <路径>   输出文件（只转一张时）或输出文件夹（以 / 结尾或已存在的文件夹）；
                        省略则写在输入文件旁边，不会覆盖已有文件，重名就加 (2)
  -f, --format <格式>   png jpg webp gif tif bmp；省略时看 -o 的扩展名，再看输入的格式
  -q, --quality <1-100> JPEG 质量，默认 90
      --overwrite       允许覆盖已有的输出文件
      --skip-existing   输出已存在的就不转了（中断后可以接着转）
      --strip           不带 EXIF 与色彩配置文件（默认会带上，输出格式装得下的话）
  -j, --jobs <个数>     同时转几张，默认按处理器核数（最多 8）

编辑（按出现的顺序依次进行）：
      --resize <规格>   800x600 | 800x | x600 | 50%，末尾可加 :nearest|bilinear|bicubic|lanczos（默认 lanczos）
      --fit <像素>      最长边缩到不超过这个值，小图不放大；同样可加 :算法
      --crop <x,y,宽,高>
      --rotate <90|180|270|-90>   顺时针
      --flip <h|v>      水平 | 垂直翻转
      --brightness <-100..100>  --contrast <-100..100>  --gamma <0.1..3>
      --saturation <-100..100>  --hue <-180..180>
      --blur <半径>             0.1..50 像素
      --sharpen <数量[,半径[,阈值]]>   数量 1..500（%），半径默认 1.0，阈值默认 0
      --gray  --sepia  --invert  --emboss  --edges
      --pixelate <方块边长>     2..256
      --posterize <色阶数>      2..255

示例：
  imago convert photo.png -o photo.jpg -q 85
  imago convert shots\\ -o small\\ --fit 1920 -f jpg --strip
  imago convert *.png --gray --blur 1.5
";

/// 解析出的命令。
#[derive(Debug)]
pub enum Command {
    Help,
    Version,
    Convert(Job),
}

/// `convert` 的全部设置。
#[derive(Debug)]
pub struct Job {
    pub inputs: Vec<OsString>,
    pub target: Target,
    pub format: Option<Format>,
    pub quality: u8,
    pub steps: Vec<Step>,
    pub conflict: Conflict,
    /// 不把原图的 EXIF 与色彩配置文件带进输出。
    pub strip: bool,
    /// 同时做几个；`None` 按处理器核数。
    pub jobs: Option<usize>,
}

fn number(name: &str, text: &str, lo: f64, hi: f64) -> Result<f64, String> {
    let v: f64 = text
        .trim()
        .parse()
        .map_err(|_| format!("{name}：“{text}”不是数字"))?;
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{name}：{text} 超出范围 {lo}～{hi}"))
    }
}

fn integer(name: &str, text: &str, lo: i64, hi: i64) -> Result<i64, String> {
    let v: i64 = text
        .trim()
        .parse()
        .map_err(|_| format!("{name}：“{text}”不是整数"))?;
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{name}：{text} 超出范围 {lo}～{hi}"))
    }
}

fn parse_filter(option: &str, name: &str) -> Result<Filter, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "nearest" => Ok(Filter::Nearest),
        "bilinear" => Ok(Filter::Bilinear),
        "bicubic" => Ok(Filter::Bicubic),
        "lanczos" => Ok(Filter::Lanczos),
        other => Err(format!(
            "{option}：不认识的算法“{other}”（可用：nearest bilinear bicubic lanczos）"
        )),
    }
}

/// `规格[:算法]`：冒号后面是重采样算法，省略用 Lanczos。
fn with_filter<'a>(option: &str, spec: &'a str) -> Result<(&'a str, Filter), String> {
    match spec.split_once(':') {
        Some((size, f)) => Ok((size, parse_filter(option, f)?)),
        None => Ok((spec, Filter::Lanczos)),
    }
}

fn parse_fit(spec: &str) -> Result<Step, String> {
    let (size, filter) = with_filter("--fit", spec)?;
    let max = integer("--fit", size, 1, MAX_SIDE as i64)? as usize;
    Ok(Step::Fit { max, filter })
}

fn parse_resize(spec: &str) -> Result<Step, String> {
    let (size, filter) = with_filter("--resize", spec)?;
    if let Some(percent) = size.strip_suffix('%') {
        let v = number("--resize", percent, 0.1, 10_000.0)?;
        return Ok(Step::Resize {
            w: Dim::Percent(v),
            h: Dim::Percent(v),
            filter,
        });
    }
    let side = |t: &str| -> Result<Dim, String> {
        let t = t.trim();
        if t.is_empty() {
            return Ok(Dim::Auto);
        }
        Ok(Dim::Px(integer("--resize", t, 1, MAX_SIDE as i64)? as usize))
    };
    let (w, h) = size
        .split_once(['x', 'X', '×'])
        .ok_or_else(|| format!("--resize：“{size}”应写成 800x600、800x、x600 或 50%"))?;
    let (w, h) = (side(w)?, side(h)?);
    if w == Dim::Auto && h == Dim::Auto {
        return Err("--resize：宽和高不能都省略".into());
    }
    Ok(Step::Resize { w, h, filter })
}

fn parse_crop(spec: &str) -> Result<Step, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    let [x, y, w, h] = parts[..] else {
        return Err(format!("--crop：“{spec}”应写成 x,y,宽,高"));
    };
    let max = MAX_SIDE as i64;
    Ok(Step::Edit(EditOp::Crop {
        x: integer("--crop", x, 0, max)? as usize,
        y: integer("--crop", y, 0, max)? as usize,
        w: integer("--crop", w, 1, max)? as usize,
        h: integer("--crop", h, 1, max)? as usize,
    }))
}

fn parse_rotate(spec: &str) -> Result<Vec<Step>, String> {
    let turn = |op| Step::Edit(op);
    match integer("--rotate", spec, -360, 360)? {
        0 | 360 | -360 => Ok(vec![]),
        90 | -270 => Ok(vec![turn(EditOp::RotateRight)]),
        180 | -180 => Ok(vec![turn(EditOp::RotateRight), turn(EditOp::RotateRight)]),
        270 | -90 => Ok(vec![turn(EditOp::RotateLeft)]),
        other => Err(format!("--rotate：只能转 90、180、270 度，不能是 {other}")),
    }
}

fn parse_flip(spec: &str) -> Result<Step, String> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "h" | "horizontal" => Ok(Step::Edit(EditOp::FlipH)),
        "v" | "vertical" => Ok(Step::Edit(EditOp::FlipV)),
        other => Err(format!("--flip：“{other}”应是 h（水平）或 v（垂直）")),
    }
}

fn parse_sharpen(spec: &str) -> Result<Step, String> {
    let mut parts = spec.split(',');
    let amount = integer("--sharpen 数量", parts.next().unwrap_or(""), 1, 500)?;
    let radius = match parts.next() {
        Some(t) => number("--sharpen 半径", t, 0.1, 20.0)?,
        None => 1.0,
    };
    let threshold = match parts.next() {
        Some(t) => integer("--sharpen 阈值", t, 0, 255)?,
        None => 0,
    };
    if parts.next().is_some() {
        return Err(format!("--sharpen：“{spec}”最多写三项：数量,半径,阈值"));
    }
    Ok(Step::Edit(EditOp::Effect(Fx::Sharpen {
        amount: amount as u32,
        radius: (radius * 10.0).round() as u32,
        threshold: threshold as u32,
    })))
}

/// 取选项的参数：`--opt=值` 里等号后面的，否则是下一个参数。
fn take(
    args: &[OsString],
    at: &mut usize,
    name: &str,
    inline: Option<&str>,
) -> Result<OsString, String> {
    if let Some(v) = inline {
        return Ok(OsString::from(v));
    }
    let v = args
        .get(*at)
        .ok_or_else(|| format!("{name} 后面缺少参数"))?;
    *at += 1;
    Ok(v.clone())
}

fn as_text<'a>(name: &str, v: &'a OsStr) -> Result<&'a str, String> {
    v.to_str()
        .ok_or_else(|| format!("{name}：参数不是有效的文字"))
}

/// `-o` 的参数是文件夹（以分隔符结尾或已存在）还是文件。
fn target_from(v: &OsStr) -> Target {
    let path = PathBuf::from(v);
    let text = v.to_string_lossy();
    if text.ends_with(['/', '\\']) || path.is_dir() {
        Target::Dir(path)
    } else {
        Target::File(path)
    }
}

fn effect(fx: Fx) -> Step {
    Step::Edit(EditOp::Effect(fx))
}

/// 解析整条命令行（含第一个参数，即子命令）。
pub fn parse(args: &[OsString]) -> Result<Command, String> {
    match args.first().and_then(|a| a.to_str()) {
        Some("convert") => {}
        Some("help" | "-h" | "--help") => return Ok(Command::Help),
        Some("-V" | "--version") => return Ok(Command::Version),
        _ => return Err("不认识的命令（用 imago --help 查看用法）".into()),
    }
    let mut job = Job {
        inputs: Vec::new(),
        target: Target::Beside,
        format: None,
        quality: Options::default().jpeg_quality,
        steps: Vec::new(),
        conflict: Conflict::Rename,
        strip: false,
        jobs: None,
    };
    let (mut overwrite, mut skip_existing) = (false, false);
    // 色彩校正的各选项合成一步，占第一个出现的位置
    let mut adjust = Adjust::NEUTRAL;
    let mut adjust_at: Option<usize> = None;
    let mut at = 1;
    let mut only_inputs = false;
    while at < args.len() {
        let arg = &args[at];
        at += 1;
        let text = arg.to_str().filter(|t| t.len() > 1 && t.starts_with('-'));
        let Some(text) = text.filter(|_| !only_inputs) else {
            job.inputs.push(arg.clone());
            continue;
        };
        if text == "--" {
            only_inputs = true;
            continue;
        }
        let (name, inline) = match text.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (text, None),
        };
        // 取出参数文字（每个要参数的选项都会走到这里）
        macro_rules! arg_text {
            () => {{
                let v = take(args, &mut at, name, inline)?;
                as_text(name, &v)?.to_string()
            }};
        }
        match name {
            "-h" | "--help" => return Ok(Command::Help),
            "-o" | "--output" => job.target = target_from(&take(args, &mut at, name, inline)?),
            "-f" | "--format" => {
                let t = arg_text!();
                job.format = Some(Format::from_ext(&t).ok_or_else(|| {
                    let all: Vec<&str> = Format::ALL.iter().map(|f| f.exts()[0]).collect();
                    format!("-f：不认识的格式“{t}”（可用：{}）", all.join(" "))
                })?);
            }
            "-q" | "--quality" => job.quality = integer(name, &arg_text!(), 1, 100)? as u8,
            "--overwrite" => overwrite = true,
            "--skip-existing" => skip_existing = true,
            "--strip" => job.strip = true,
            "-j" | "--jobs" => job.jobs = Some(integer(name, &arg_text!(), 1, 64)? as usize),
            "--resize" => job.steps.push(parse_resize(&arg_text!())?),
            "--fit" => job.steps.push(parse_fit(&arg_text!())?),
            "--crop" => job.steps.push(parse_crop(&arg_text!())?),
            "--rotate" => job.steps.extend(parse_rotate(&arg_text!())?),
            "--flip" => job.steps.push(parse_flip(&arg_text!())?),
            "--blur" => {
                let r = number(name, &arg_text!(), 0.1, 50.0)?;
                job.steps.push(effect(Fx::Blur {
                    radius: (r * 10.0).round() as u32,
                }));
            }
            "--sharpen" => job.steps.push(parse_sharpen(&arg_text!())?),
            "--brightness" | "--contrast" | "--gamma" | "--saturation" | "--hue" => {
                let t = arg_text!();
                match name {
                    "--brightness" => adjust.brightness = integer(name, &t, -100, 100)? as i32,
                    "--contrast" => adjust.contrast = integer(name, &t, -100, 100)? as i32,
                    "--gamma" => {
                        adjust.gamma = (number(name, &t, 0.1, 3.0)? * 100.0).round() as u32
                    }
                    "--saturation" => adjust.saturation = integer(name, &t, -100, 100)? as i32,
                    _ => adjust.hue = integer(name, &t, -180, 180)? as i32,
                }
                if adjust_at.is_none() {
                    adjust_at = Some(job.steps.len());
                    job.steps.push(effect(Fx::Adjust(Adjust::NEUTRAL)));
                }
            }
            "--gray" | "--grey" => job.steps.push(effect(Fx::Grayscale)),
            "--sepia" => job.steps.push(effect(Fx::Sepia)),
            "--invert" => job.steps.push(effect(Fx::Invert)),
            "--emboss" => job.steps.push(effect(Fx::Emboss)),
            "--edges" => job.steps.push(effect(Fx::Edges)),
            "--pixelate" => {
                let block = integer(name, &arg_text!(), 2, 256)? as u32;
                job.steps.push(effect(Fx::Pixelate { block }));
            }
            "--posterize" => {
                let levels = integer(name, &arg_text!(), 2, 255)? as u32;
                job.steps.push(effect(Fx::Posterize { levels }));
            }
            other => return Err(format!("不认识的选项 {other}（用 imago --help 查看用法）")),
        }
    }
    if let Some(i) = adjust_at {
        job.steps[i] = effect(Fx::Adjust(adjust));
    }
    job.conflict = match (overwrite, skip_existing) {
        (true, true) => return Err("--overwrite 与 --skip-existing 不能同时使用".into()),
        (true, false) => Conflict::Overwrite,
        (false, true) => Conflict::Skip,
        (false, false) => Conflict::Rename,
    };
    if job.inputs.is_empty() {
        return Err("没有指定输入文件（用 imago --help 查看用法）".into());
    }
    Ok(Command::Convert(job))
}

/// `*` 与 `?` 通配（不分大小写）。
fn wildcard_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0, 0);
    // 最近一个 `*` 的位置，以及它当前吞到了名字的哪里
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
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
    let entries = fs::read_dir(dir).map_err(|e| format!("无法读取 {}：{e}", dir.display()))?;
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
                return Err(format!("没有文件匹配 {}", path.display()));
            }
            out.extend(found);
        } else {
            return Err(format!("找不到 {}", path.display()));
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
        let input = item.source.container().display();
        match &item.result {
            Ok(done) => println!(
                "{progress} {input} → {}  {}×{} → {}×{}  {} 字节",
                done.output.display(),
                done.done.from.0,
                done.done.from.1,
                done.done.to.0,
                done.done.to.1,
                done.done.bytes
            ),
            Err(e) => eprintln!("{progress} 失败 {input}：{e}"),
        }
    }
}

fn summary_line(s: &Summary) -> String {
    let mut parts = vec![format!("成功 {} 个", s.ok)];
    if s.failed > 0 {
        parts.push(format!("失败 {} 个", s.failed));
    }
    if s.skipped > 0 {
        parts.push(format!("跳过 {} 个（输出已存在）", s.skipped));
    }
    format!("完成：{}", parts.join("，"))
}

fn convert_all(job: &Job) -> i32 {
    let inputs = match expand_inputs(&job.inputs) {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => {
            eprintln!("imago: 没有找到可转换的图像");
            return 2;
        }
        Err(e) => {
            eprintln!("imago: {e}");
            return 2;
        }
    };
    if let Target::Dir(dir) = &job.target {
        if let Err(e) = fs::create_dir_all(dir) {
            eprintln!("imago: 无法创建 {}：{e}", dir.display());
            return 2;
        }
    }
    let batch = batch::Job {
        sources: inputs.into_iter().map(Source::file).collect(),
        target: job.target.clone(),
        format: job.format,
        conflict: job.conflict,
        request: Request {
            steps: job.steps.clone(),
            options: Options {
                jpeg_quality: job.quality,
                ..Options::default()
            },
            keep_meta: !job.strip,
        },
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
            eprintln!("imago: {why}");
            2
        }
        None => {
            eprintln!("imago: 内部错误：转换没有给出结果");
            1
        }
    }
}

/// 命令行模式的入口：不是命令行用法就返回 `None`（该开窗口了），否则做完事返回退出码。
pub fn run(args: &[OsString]) -> Option<i32> {
    let first = args.first()?.to_str()?;
    if !matches!(
        first,
        "convert" | "help" | "-h" | "--help" | "-V" | "--version"
    ) {
        return None;
    }
    platform::attach_console();
    Some(match parse(args) {
        Ok(Command::Help) => {
            print!("{HELP}");
            0
        }
        Ok(Command::Version) => {
            println!("imago {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Ok(Command::Convert(job)) => convert_all(&job),
        Err(e) => {
            eprintln!("imago: {e}");
            2
        }
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use imago_raster::Bitmap;

    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn job(list: &[&str]) -> Job {
        match parse(&args(list)) {
            Ok(Command::Convert(j)) => j,
            other => panic!("{list:?} 没解析成转换命令：{other:?}"),
        }
    }

    fn fails(list: &[&str]) -> String {
        match parse(&args(list)) {
            Err(e) => e,
            Ok(c) => panic!("{list:?} 应当报错，却得到 {c:?}"),
        }
    }

    #[test]
    fn only_known_subcommands_are_taken_by_the_cli() {
        assert!(run(&args(&[])).is_none());
        assert!(run(&args(&["C:\\photos\\a.png"])).is_none());
        assert!(run(&args(&["a.png", "convert"])).is_none());
        // 解析层面
        assert!(matches!(parse(&args(&["--help"])), Ok(Command::Help)));
        assert!(matches!(
            parse(&args(&["convert", "-h"])),
            Ok(Command::Help)
        ));
        assert!(matches!(parse(&args(&["-V"])), Ok(Command::Version)));
        assert!(parse(&args(&["a.png"])).is_err());
    }

    #[test]
    fn plain_conversion_options() {
        let j = job(&[
            "convert",
            "a.png",
            "b.png",
            "-f",
            "jpg",
            "-q",
            "70",
            "--overwrite",
        ]);
        assert_eq!(j.inputs, args(&["a.png", "b.png"]));
        assert_eq!(j.format, Some(Format::Jpeg));
        assert_eq!(j.quality, 70);
        assert_eq!(j.conflict, Conflict::Overwrite);
        assert!(j.steps.is_empty());
        assert_eq!(j.target, Target::Beside);
        // 默认值与 --opt=值 写法
        let j = job(&["convert", "a.png", "--quality=33", "--format=bmp"]);
        assert_eq!(j.quality, 33);
        assert_eq!(j.format, Some(Format::Bmp));
        assert_eq!(job(&["convert", "a.png"]).quality, 90);
    }

    #[test]
    fn output_is_a_directory_when_it_ends_with_a_separator() {
        assert_eq!(
            job(&["convert", "a.png", "-o", "out/"]).target,
            Target::Dir(PathBuf::from("out/"))
        );
        assert_eq!(
            job(&["convert", "a.png", "-o", "out\\"]).target,
            Target::Dir(PathBuf::from("out\\"))
        );
        assert_eq!(
            job(&["convert", "a.png", "--output=x.jpg"]).target,
            Target::File(PathBuf::from("x.jpg"))
        );
        // 已存在的文件夹
        let dir = std::env::temp_dir();
        let t = job(&["convert", "a.png", "-o", dir.to_str().unwrap()]).target;
        assert_eq!(t, Target::Dir(dir));
    }

    #[test]
    fn resize_specs() {
        let step = |spec: &str| job(&["convert", "a.png", "--resize", spec]).steps[0];
        let resize = |w, h, filter| Step::Resize { w, h, filter };
        assert_eq!(
            step("800x600"),
            resize(Dim::Px(800), Dim::Px(600), Filter::Lanczos)
        );
        assert_eq!(
            step("800x"),
            resize(Dim::Px(800), Dim::Auto, Filter::Lanczos)
        );
        assert_eq!(
            step("x600"),
            resize(Dim::Auto, Dim::Px(600), Filter::Lanczos)
        );
        assert_eq!(
            step("50%"),
            resize(Dim::Percent(50.0), Dim::Percent(50.0), Filter::Lanczos)
        );
        assert_eq!(
            step("640X480:Bicubic"),
            resize(Dim::Px(640), Dim::Px(480), Filter::Bicubic)
        );
        assert_eq!(
            step("200x100:nearest"),
            resize(Dim::Px(200), Dim::Px(100), Filter::Nearest)
        );
        for bad in [
            "x",
            "0x10",
            "10",
            "abc%",
            "800x600:blurry",
            "99999x1",
            "-5x5",
        ] {
            let e = fails(&["convert", "a.png", "--resize", bad]);
            assert!(e.contains("--resize"), "{bad}: {e}");
        }
    }

    #[test]
    fn crop_rotate_and_flip() {
        assert_eq!(
            job(&["convert", "a.png", "--crop", "10,20,300,200"]).steps,
            [Step::Edit(EditOp::Crop {
                x: 10,
                y: 20,
                w: 300,
                h: 200
            })]
        );
        for bad in ["1,2,3", "1,2,3,4,5", "a,b,c,d", "0,0,0,5", "-1,0,5,5"] {
            assert!(
                fails(&["convert", "a.png", "--crop", bad]).contains("--crop"),
                "{bad}"
            );
        }
        let turns = |deg: &str| job(&["convert", "a.png", "--rotate", deg]).steps;
        let (right, left) = (
            Step::Edit(EditOp::RotateRight),
            Step::Edit(EditOp::RotateLeft),
        );
        assert_eq!(turns("90"), [right]);
        assert_eq!(turns("-270"), [right]);
        assert_eq!(turns("180"), [right, right]);
        assert_eq!(turns("270"), [left]);
        assert_eq!(turns("-90"), [left]);
        assert!(turns("0").is_empty());
        assert!(fails(&["convert", "a.png", "--rotate", "45"]).contains("90"));
        assert_eq!(
            job(&["convert", "a.png", "--flip", "h", "--flip=V"]).steps,
            [Step::Edit(EditOp::FlipH), Step::Edit(EditOp::FlipV)]
        );
        assert!(fails(&["convert", "a.png", "--flip", "x"]).contains("--flip"));
    }

    #[test]
    fn effects_map_to_filter_parameters() {
        let steps = |opts: &[&str]| {
            let mut a = vec!["convert", "a.png"];
            a.extend_from_slice(opts);
            job(&a).steps
        };
        assert_eq!(steps(&["--blur", "2.5"]), [effect(Fx::Blur { radius: 25 })]);
        assert_eq!(
            steps(&["--sharpen", "150"]),
            [effect(Fx::Sharpen {
                amount: 150,
                radius: 10,
                threshold: 0
            })]
        );
        assert_eq!(
            steps(&["--sharpen", "80,0.5,3"]),
            [effect(Fx::Sharpen {
                amount: 80,
                radius: 5,
                threshold: 3
            })]
        );
        assert_eq!(
            steps(&["--gray", "--sepia", "--invert", "--emboss", "--edges"]),
            [
                effect(Fx::Grayscale),
                effect(Fx::Sepia),
                effect(Fx::Invert),
                effect(Fx::Emboss),
                effect(Fx::Edges)
            ]
        );
        assert_eq!(
            steps(&["--pixelate", "8", "--posterize", "4"]),
            [
                effect(Fx::Pixelate { block: 8 }),
                effect(Fx::Posterize { levels: 4 })
            ]
        );
        for bad in [
            ["--blur", "0"],
            ["--blur", "99"],
            ["--sharpen", "0"],
            ["--sharpen", "1,2,3,4"],
            ["--pixelate", "1"],
            ["--posterize", "256"],
            ["--blur", "nan"],
        ] {
            let mut a = vec!["convert", "a.png"];
            a.extend_from_slice(&bad);
            assert!(parse(&args(&a)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn color_options_merge_into_one_step_at_the_first_position() {
        let j = job(&[
            "convert",
            "a.png",
            "--rotate",
            "90",
            "--brightness",
            "20",
            "--blur",
            "1",
            "--contrast=-30",
            "--gamma",
            "1.5",
            "--saturation",
            "10",
            "--hue",
            "-40",
        ]);
        assert_eq!(j.steps.len(), 3);
        assert_eq!(
            j.steps[1],
            effect(Fx::Adjust(Adjust {
                brightness: 20,
                contrast: -30,
                gamma: 150,
                saturation: 10,
                hue: -40,
            }))
        );
        // 范围外报错
        for bad in [
            ["--brightness", "101"],
            ["--gamma", "0"],
            ["--hue", "181"],
            ["--saturation", "x"],
        ] {
            let mut a = vec!["convert", "a.png"];
            a.extend_from_slice(&bad);
            assert!(parse(&args(&a)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn steps_keep_the_command_line_order() {
        let j = job(&[
            "convert",
            "a.png",
            "--crop",
            "0,0,10,10",
            "--resize",
            "50%",
            "--gray",
        ]);
        assert!(matches!(j.steps[0], Step::Edit(EditOp::Crop { .. })));
        assert!(matches!(j.steps[1], Step::Resize { .. }));
        assert!(matches!(
            j.steps[2],
            Step::Edit(EditOp::Effect(Fx::Grayscale))
        ));
    }

    #[test]
    fn mistakes_are_reported_in_words() {
        assert!(fails(&["convert"]).contains("没有指定输入"));
        assert!(fails(&["convert", "a.png", "--wobble"]).contains("--wobble"));
        assert!(fails(&["convert", "a.png", "-q"]).contains("缺少参数"));
        assert!(fails(&["convert", "a.png", "-q", "0"]).contains("超出范围"));
        assert!(fails(&["convert", "a.png", "-q", "high"]).contains("不是整数"));
        assert!(fails(&["convert", "a.png", "-f", "xcf"]).contains("可用"));
    }

    #[test]
    fn double_dash_ends_the_options() {
        let j = job(&["convert", "--", "-weird.png", "--gray"]);
        assert_eq!(j.inputs, args(&["-weird.png", "--gray"]));
        assert!(j.steps.is_empty());
        // 单独的 - 与不以 - 开头的都是输入
        assert_eq!(job(&["convert", "-", "x"]).inputs, args(&["-", "x"]));
    }

    #[test]
    fn wildcards_match_names_case_insensitively() {
        assert!(wildcard_match("*.png", "a.PNG"));
        assert!(wildcard_match("*.png", ".png"));
        assert!(!wildcard_match("*.png", "a.jpg"));
        assert!(wildcard_match("img_??.jpg", "IMG_07.jpg"));
        assert!(!wildcard_match("img_??.jpg", "img_7.jpg"));
        assert!(wildcard_match("a*b*c", "aXXbYYc"));
        assert!(wildcard_match("a*b*c", "abc"));
        assert!(!wildcard_match("a*b*c", "abcd"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("**x", "x"));
        assert!(!wildcard_match("?", ""));
        // 需要回溯：* 先吞太少会失败
        assert!(wildcard_match("*ab*ab", "abab_ab"));
    }

    #[test]
    fn inputs_expand_files_folders_and_wildcards() {
        let dir = std::env::temp_dir().join(format!("imago-cli-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["b.png", "A.jpg", "c.txt", "d.PNG"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        fs::write(dir.join("sub").join("deep.png"), b"x").unwrap();
        let names = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        // 文件夹：只要图像，不进子文件夹，按名字排序
        let got = expand_inputs(&[dir.clone().into_os_string()]).unwrap();
        assert_eq!(names(got), ["A.jpg", "b.png", "d.PNG"]);
        // 通配符
        let pattern = dir.join("*.png").into_os_string();
        assert_eq!(
            names(expand_inputs(&[pattern]).unwrap()),
            ["b.png", "d.PNG"]
        );
        // 具体文件原样保留；顺序按参数
        let one = dir.join("c.txt").into_os_string();
        let two = dir.join("b.png").into_os_string();
        assert_eq!(
            names(expand_inputs(&[one, two]).unwrap()),
            ["c.txt", "b.png"]
        );
        // 找不到
        assert!(expand_inputs(&[dir.join("zzz.png").into_os_string()])
            .unwrap_err()
            .contains("找不到"));
        assert!(expand_inputs(&[dir.join("*.gif").into_os_string()])
            .unwrap_err()
            .contains("没有文件匹配"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fit_is_a_step_in_command_line_order() {
        let fit = |spec: &str| job(&["convert", "a.png", "--fit", spec]).steps;
        assert_eq!(
            fit("1920"),
            [Step::Fit {
                max: 1920,
                filter: Filter::Lanczos
            }]
        );
        assert_eq!(
            fit("640:nearest"),
            [Step::Fit {
                max: 640,
                filter: Filter::Nearest
            }]
        );
        let j = job(&[
            "convert",
            "a.png",
            "--crop",
            "0,0,9,9",
            "--fit=100",
            "--gray",
        ]);
        assert!(matches!(j.steps[0], Step::Edit(EditOp::Crop { .. })));
        assert!(matches!(j.steps[1], Step::Fit { max: 100, .. }));
        assert!(matches!(
            j.steps[2],
            Step::Edit(EditOp::Effect(Fx::Grayscale))
        ));
        for bad in ["0", "-3", "x", "800x600", "99999999", "100:blurry", ""] {
            let e = fails(&["convert", "a.png", "--fit", bad]);
            assert!(e.contains("--fit"), "{bad}: {e}");
        }
    }

    #[test]
    fn batch_options_and_their_defaults() {
        let j = job(&["convert", "a.png"]);
        assert_eq!(j.conflict, Conflict::Rename);
        assert!(!j.strip);
        assert_eq!(j.jobs, None);
        let j = job(&["convert", "a.png", "--skip-existing", "--strip", "-j", "3"]);
        assert_eq!(j.conflict, Conflict::Skip);
        assert!(j.strip);
        assert_eq!(j.jobs, Some(3));
        assert_eq!(job(&["convert", "a.png", "--jobs=1"]).jobs, Some(1));
        for bad in ["0", "65", "many"] {
            assert!(
                fails(&["convert", "a.png", "-j", bad]).contains("-j"),
                "{bad}"
            );
        }
        assert!(
            fails(&["convert", "a.png", "--overwrite", "--skip-existing"]).contains("不能同时")
        );
    }

    #[test]
    fn the_summary_line_mentions_only_what_happened() {
        let line = |ok, failed, skipped| {
            summary_line(&Summary {
                ok,
                failed,
                skipped,
                ..Summary::default()
            })
        };
        assert_eq!(line(5, 0, 0), "完成：成功 5 个");
        assert_eq!(line(5, 2, 0), "完成：成功 5 个，失败 2 个");
        assert_eq!(line(0, 0, 4), "完成：成功 0 个，跳过 4 个（输出已存在）");
        assert_eq!(
            line(1, 1, 1),
            "完成：成功 1 个，失败 1 个，跳过 1 个（输出已存在）"
        );
    }

    #[test]
    fn results_are_printed_in_input_order_whatever_the_arrival_order() {
        let item = |index| Item {
            index,
            source: Source::file(format!("{index}.png")),
            result: Err("x".into()),
        };
        let mut report = Report::default();
        report.push(item(2));
        report.push(item(1));
        assert_eq!(report.next, 0, "0 还没到，后面的先等着");
        assert_eq!(report.waiting.len(), 2);
        report.push(item(0));
        assert_eq!(report.next, 3);
        assert!(report.waiting.is_empty());
    }

    /// 写一张小 PNG 当输入。
    fn write_png(path: &Path, w: usize, h: usize) {
        let bmp = Bitmap::from_argb(w, h, vec![0xFF33_6699; w * h], true);
        let frame = crate::encode::Frame {
            bmp: &bmp,
            delay: Duration::ZERO,
        };
        let bytes = crate::encode::encode(&[frame], Format::Png, &Options::default()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn a_whole_folder_converts_in_parallel_and_reruns_skip() {
        let dir = std::env::temp_dir().join(format!("imago-cli-batch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let shots = dir.join("shots");
        fs::create_dir_all(&shots).unwrap();
        for i in 0..6 {
            write_png(&shots.join(format!("s{i}.png")), 40, 30);
        }
        fs::write(shots.join("broken.png"), b"nope").unwrap();
        let shots_arg = shots.display().to_string();
        let out_arg = format!("{}/", dir.join("small").display());
        let run_with = |extra: &[&str]| {
            let mut a = vec!["convert", shots_arg.as_str(), "-o", out_arg.as_str()];
            a.extend_from_slice(&["-f", "jpg", "--fit", "20", "-j", "3"]);
            a.extend_from_slice(extra);
            convert_all(&job(&a))
        };
        // 有一张坏的：其余照转，退出码非 0
        assert_eq!(run_with(&[]), 1);
        let converted = |dir: PathBuf| -> Vec<String> {
            let mut v: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        let small = dir.join("small");
        assert_eq!(
            converted(small.clone()),
            ["s0.jpg", "s1.jpg", "s2.jpg", "s3.jpg", "s4.jpg", "s5.jpg"]
        );
        let first = fs::read(small.join("s3.jpg")).unwrap();
        let (w, h) = crate::codec::load_bytes(&first, "s3.jpg")
            .map(|d| (d.frames[0].bmp.w, d.frames[0].bmp.h))
            .unwrap();
        assert_eq!((w, h), (20, 15), "40×30 缩到最长边 20");
        // 再转一次、加 --skip-existing：好的全跳过，只有坏的再失败一次
        assert_eq!(run_with(&["--skip-existing"]), 1);
        assert_eq!(converted(small.clone()).len(), 6, "没有生出 (2)");
        // 去掉坏的，全部跳过 → 成功退出
        fs::remove_file(shots.join("broken.png")).unwrap();
        assert_eq!(run_with(&["--skip-existing"]), 0);
        // 默认遇到已有的就改名
        assert_eq!(run_with(&[]), 0);
        assert_eq!(converted(small).len(), 12);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_named_output_that_exists_is_an_error_not_a_silent_rename() {
        let dir = std::env::temp_dir().join(format!("imago-cli-named-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("a.png");
        write_png(&input, 8, 8);
        let out = dir.join("a.jpg");
        fs::write(&out, b"keep me").unwrap();
        let input_arg = input.display().to_string();
        let out_arg = out.display().to_string();
        let convert = |extra: &[&str]| {
            let mut a = vec!["convert", input_arg.as_str(), "-o", out_arg.as_str()];
            a.extend_from_slice(extra);
            convert_all(&job(&a))
        };
        assert_eq!(convert(&[]), 2);
        assert_eq!(fs::read(&out).unwrap(), b"keep me");
        // 明说覆盖才覆盖
        assert_eq!(convert(&["--overwrite"]), 0);
        assert_ne!(fs::read(&out).unwrap(), b"keep me");
        // 两个输入写进同一个文件：不行
        let second = dir.join("b.png");
        write_png(&second, 8, 8);
        let second_arg = second.display().to_string();
        assert_eq!(convert(&[second_arg.as_str()]), 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
