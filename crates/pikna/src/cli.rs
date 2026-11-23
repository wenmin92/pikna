//! 命令行：`pikna convert` 批量转换格式，顺带做缩放、裁剪、旋转与滤镜。
//!
//! 第一个参数不是子命令（比如是一张图的路径）就不归这里管，照常打开窗口看图。
//! 处理按命令行上出现的先后顺序依次进行（和 ImageMagick 一样）：`--crop … --resize …`
//! 与 `--resize … --crop …` 结果不同。色彩校正的几个选项合成一步，放在第一个出现的位置。

mod canvas;
mod effects;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use pikna_raster::{Adjust, Filter, Fx};

use crate::batch::{self, Conflict, Event, Item, Pool, Summary, Target};
use crate::codec;
use crate::config::{self, JpegPrefs, Settings};
use crate::convert::{Dim, Request, Step};
use crate::edit::{EditOp, MAX_SIDE};
use crate::encode::{Format, Options, PngLevel, Sampling};
use crate::keymap::{self, Keymap};
use crate::lossless;
use crate::platform;
use crate::source::Source;

const HELP: &str = "\
pikna：小巧的看图与转换工具

用法：
  pikna [图像或压缩包]              打开窗口看图
  pikna convert [选项] <输入>...    转换格式，可顺带编辑
  pikna keys                        列出每个命令现在绑定的按键与鼠标动作
  pikna config [--init]             显示配置文件的位置并检查内容；--init 在还没有时建一份带说明的
  pikna register [--no-settings]    登记为默认看图软件，只改当前用户的设置；
                                    Windows 上还会打开设置页让你点选，--no-settings 则不打开
  pikna unregister                  撤销登记，原来的默认程序恢复
  pikna --help | --version

convert 的输入可以是文件、文件夹（其中所有图像）或带 * ? 的通配符。
配置文件里可以重新映射按键与鼠标动作、挂接外部工具，改完回到窗口就生效。

输出：
  -o, --output <路径>   输出文件（只转一张时）或输出文件夹（以 / 结尾或已存在的文件夹）；
                        省略则写在输入文件旁边，不会覆盖已有文件，重名就加 (2)
  -f, --format <格式>   png jpg webp gif tif bmp；省略时看 -o 的扩展名，再看输入的格式
  -q, --quality <1-100> JPEG 质量，默认 90
      --max-size <大小> JPEG 不超过这个大小：写 200k、1.5m 或字节数（k 是 1024 字节）；
                        在不超过 -q 的前提下取尽量高的质量，质量降到 1 也超出的会提示
      --sampling <采样> JPEG 色度采样：auto 444 422 420，默认 auto（质量低于 90 用 420）
      --progressive     JPEG 存成渐进式（先模糊后清晰）
      --comment <文字>  给输出的 JPEG、PNG、GIF 写这段注释，换掉原图的；写 --comment= 是不要注释。
                        省略时原图的注释跟着 EXIF 一起带走（--strip 则不带）
      --colors <2-256>  PNG、GIF、BMP 减色：颜色数不超过这个值；省略则不限（GIF 总是至多 256）
      --dither          减色时用抖动，渐变过渡更平滑，代价是文件略大
      --png-level <力度> PNG 压缩力度：fast normal best，默认 normal；只改耗时与文件大小，画面不变
      --overwrite       允许覆盖已有的输出文件
      --skip-existing   输出已存在的就不转了（中断后可以接着转）
      --strip           不带 EXIF、色彩配置文件与 PNG 的作者、标题等文字（默认会带上，输出格式装得下的话）
  -j, --jobs <个数>     同时转几张，默认按处理器核数（最多 8）

编辑（按出现的顺序依次进行）：
      --resize <规格>   800x600 | 800x | x600 | 50%，末尾可加 :nearest|bilinear|bicubic|lanczos（默认 lanczos）
      --fit <像素>      最长边缩到不超过这个值，小图不放大；同样可加 :算法
      --crop <x,y,宽,高>
      --expand <边距[:填充]>   扩展画布：边距写 N（四边相同）、纵,横 或 上,右,下,左（像素）；
                        填充写 transparent white black gray edge（复制边缘）或 #RRGGBB[AA]，默认 white
      --pad <宽x高[:填充]>    把画布补成这个宽高比，如 1x1、16x9：只加不减、居中；竖图按竖的算（4x3 即 3x4）
      --rotate <角度[:画布[:填充]]>   顺时针转这么多度（负数逆时针，可带小数）：整 90° 的倍数只挪动像素，
                        别的角度用双三次取样。画布写 expand（默认，放大到装下整张图）、keep（大小不变）
                        或 crop（裁成里面最大的同比例矩形，不留空白，拉直照片用）；填充同 --expand
      --flip <h|v>      水平 | 垂直翻转
      --brightness <-100..100>  --contrast <-100..100>  --gamma <0.1..3>
      --saturation <-100..100>  --hue <-180..180>
      --blur <半径>             0.1..50 像素
      --sharpen <数量[,半径[,阈值]]>   数量 1..500（%），半径默认 1.0，阈值默认 0
      --gray  --sepia  --invert  --emboss  --edges
      --pixelate <方块边长>     2..256
      --posterize <色阶数>      2..255
      --equalize                均衡化：把明暗的分布拉匀
      --denoise <半径[,强度]>    降噪（中值滤波）：半径 1..16 像素，强度 1..100（%，默认 100）
      --soft-focus <半径[,强度]> 柔焦：半径 0.1..100 像素，强度 1..100（%，默认 60）
      --diffuse <距离>          扩散：1..100 像素
      --oil-paint <笔触[,层次]>  油画：笔触 1..16 像素，层次 2..64（默认 24）
      --tint <色相[,浓度]>       颜色滤镜：色相 0..360 度，浓度 1..100（%，默认 25），明暗不变
      --replace-color <目标色相,范围,偏移[,饱和度[,明度]]>
                                替换颜色：色相 0..360、范围 1..180、色相偏移 -180..180（度），
                                饱和度与明度 -100..100，偏移、饱和度、明度至少改一项

示例：
  pikna convert photo.png -o photo.jpg -q 85
  pikna convert photo.png -o photo.jpg --max-size 300k --progressive
  pikna convert shots\\ -o web\\ -f jpg --comment \"© 2026 某某摄影\"
  pikna convert logo.png -o logo16.png --colors 16 --dither
  pikna convert shots\\ -o small\\ --fit 1920 -f jpg --strip
  pikna convert *.png --gray --blur 1.5
";

/// 解析出的命令。
#[derive(Debug)]
pub enum Command {
    Help,
    Version,
    Convert(Job),
    /// 列出命令与按键绑定。
    Keys,
    /// 查看配置文件；`init` 为真时没有就先建一份。
    Config {
        init: bool,
    },
    /// 登记为默认看图软件；`open_settings` 为真时再打开系统里完成最后一步的设置页。
    Register {
        open_settings: bool,
    },
    /// 撤销登记。
    Unregister,
}

/// `convert` 的全部设置。
#[derive(Debug)]
pub struct Job {
    pub inputs: Vec<OsString>,
    pub target: Target,
    pub format: Option<Format>,
    pub quality: u8,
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
    /// 不把原图的 EXIF、色彩配置文件与 PNG 的别的文字块带进输出。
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

/// `200k`、`1.5m`、`150000`：不带单位是字节；k、m 按 1024 算（`kb`、`kib`、`mb`、`mib` 也行，不分大小写）。
fn parse_size(name: &str, text: &str) -> Result<u64, String> {
    let lower = text.trim().to_ascii_lowercase();
    let (digits, unit) = lower.split_at(
        lower
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(lower.len()),
    );
    let unit: f64 = match unit.trim() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        other => {
            return Err(format!(
                "{name}：“{other}”不是大小的单位（可用 k、m，不写就是字节）"
            ))
        }
    };
    let count: f64 = digits
        .parse()
        .map_err(|_| format!("{name}：“{text}”不是大小，应写成 200k、1.5m 或 150000"))?;
    let bytes = (count * unit).round();
    let most = u64::from(JpegPrefs::MAX_KB) * 1024;
    if bytes < 1.0 || bytes > most as f64 {
        return Err(format!(
            "{name}：{text} 超出范围（1 字节～{} KB）",
            JpegPrefs::MAX_KB
        ));
    }
    Ok(bytes as u64)
}

/// 注释最长就是一个 JPEG 注释段装得下的（PNG、GIF 也守这个上限，转来转去才不会各截各的）：
/// 太长就报错，不悄悄截断。
fn parse_comment(name: &str, text: String) -> Result<String, String> {
    if text.len() > lossless::MAX_COMMENT_BYTES {
        return Err(format!(
            "{name}：注释太长（{} 字节，最多 {}）",
            text.len(),
            lossless::MAX_COMMENT_BYTES
        ));
    }
    Ok(text)
}

fn parse_sampling(name: &str, text: &str) -> Result<Sampling, String> {
    Sampling::parse(text).ok_or_else(|| {
        let all: Vec<&str> = Sampling::ALL.iter().map(|s| s.key()).collect();
        format!("{name}：不认识的采样“{text}”（可用：{}）", all.join(" "))
    })
}

fn parse_png_level(name: &str, text: &str) -> Result<PngLevel, String> {
    PngLevel::parse(text).ok_or_else(|| {
        let all: Vec<&str> = PngLevel::ALL.iter().map(|l| l.key()).collect();
        format!(
            "{name}：不认识的压缩力度“{text}”（可用：{}）",
            all.join(" ")
        )
    })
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

/// `keys` 与 `config` 的参数：只认 `-h`，`config` 另认 `--init`。
fn parse_settings_command(name: &str, rest: &[OsString]) -> Result<Command, String> {
    let mut init = false;
    for arg in rest {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("--init") if name == "config" => init = true,
            _ => {
                let shown = arg.to_string_lossy();
                return Err(format!("{name}：不认识的参数“{shown}”"));
            }
        }
    }
    Ok(if name == "keys" {
        Command::Keys
    } else {
        Command::Config { init }
    })
}

/// `register` 与 `unregister` 的参数：只认 `-h`，`register` 另认 `--no-settings`。
fn parse_register_command(name: &str, rest: &[OsString]) -> Result<Command, String> {
    let mut open_settings = true;
    for arg in rest {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("--no-settings") if name == "register" => open_settings = false,
            _ => {
                let shown = arg.to_string_lossy();
                return Err(format!("{name}：不认识的参数“{shown}”"));
            }
        }
    }
    Ok(if name == "register" {
        Command::Register { open_settings }
    } else {
        Command::Unregister
    })
}

/// 解析整条命令行（含第一个参数，即子命令）。
pub fn parse(args: &[OsString]) -> Result<Command, String> {
    match args.first().and_then(|a| a.to_str()) {
        Some("convert") => {}
        Some(name @ ("keys" | "config")) => return parse_settings_command(name, &args[1..]),
        Some(name @ ("register" | "unregister")) => {
            return parse_register_command(name, &args[1..])
        }
        Some("help" | "-h" | "--help") => return Ok(Command::Help),
        Some("-V" | "--version") => return Ok(Command::Version),
        _ => return Err("不认识的命令（用 pikna --help 查看用法）".into()),
    }
    let mut job = Job {
        inputs: Vec::new(),
        target: Target::Beside,
        format: None,
        quality: Options::default().jpeg_quality,
        sampling: Sampling::default(),
        progressive: false,
        max_bytes: None,
        comment: None,
        colors: None,
        dither: false,
        png_level: PngLevel::default(),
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
            "--max-size" => job.max_bytes = Some(parse_size(name, &arg_text!())?),
            "--sampling" => job.sampling = parse_sampling(name, &arg_text!())?,
            "--progressive" => job.progressive = true,
            "--comment" => job.comment = Some(parse_comment(name, arg_text!())?),
            "--colors" => job.colors = Some(integer(name, &arg_text!(), 2, 256)? as u16),
            "--dither" => job.dither = true,
            "--png-level" => job.png_level = parse_png_level(name, &arg_text!())?,
            "--overwrite" => overwrite = true,
            "--skip-existing" => skip_existing = true,
            "--strip" => job.strip = true,
            "-j" | "--jobs" => job.jobs = Some(integer(name, &arg_text!(), 1, 64)? as usize),
            "--resize" => job.steps.push(parse_resize(&arg_text!())?),
            "--fit" => job.steps.push(parse_fit(&arg_text!())?),
            "--crop" => job.steps.push(parse_crop(&arg_text!())?),
            "--rotate" => job.steps.extend(canvas::parse_rotate(&arg_text!())?),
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
            "--expand" => job.steps.push(canvas::parse_expand(&arg_text!())?),
            "--pad" => job.steps.push(canvas::parse_pad(&arg_text!())?),
            "--equalize" => job.steps.push(effect(Fx::Equalize)),
            "--denoise" => job.steps.push(effects::parse_denoise(&arg_text!())?),
            "--soft-focus" => job.steps.push(effects::parse_soft_focus(&arg_text!())?),
            "--diffuse" => job.steps.push(effects::parse_diffuse(&arg_text!())?),
            "--oil-paint" => job.steps.push(effects::parse_oil_paint(&arg_text!())?),
            "--tint" => job.steps.push(effects::parse_tint(&arg_text!())?),
            "--replace-color" => job.steps.push(effects::parse_replace_color(&arg_text!())?),
            other => return Err(format!("不认识的选项 {other}（用 pikna --help 查看用法）")),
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
        return Err("没有指定输入文件（用 pikna --help 查看用法）".into());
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
        let input = item
            .source
            .container()
            .map_or_else(|| item.source.label(), |p| p.display().to_string());
        match &item.result {
            Ok(done) => println!(
                "{progress} {input} → {}  {}×{} → {}×{}  {} 字节{}",
                done.output.display(),
                done.done.from.0,
                done.done.from.1,
                done.done.to.0,
                done.done.to.1,
                done.done.bytes,
                if done.done.over_limit {
                    "（压到最低质量仍超出 --max-size）"
                } else {
                    ""
                }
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
    if s.over_limit > 0 {
        parts.push(format!("{} 个压到最低质量仍超出大小上限", s.over_limit));
    }
    format!("完成：{}", parts.join("，"))
}

fn convert_all(job: &Job) -> i32 {
    let inputs = match expand_inputs(&job.inputs) {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => {
            eprintln!("pikna: 没有找到可转换的图像");
            return 2;
        }
        Err(e) => {
            eprintln!("pikna: {e}");
            return 2;
        }
    };
    if let Target::Dir(dir) = &job.target {
        if let Err(e) = fs::create_dir_all(dir) {
            eprintln!("pikna: 无法创建 {}：{e}", dir.display());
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
                jpeg_sampling: job.sampling,
                jpeg_progressive: job.progressive,
                jpeg_max_bytes: job.max_bytes,
                comment: job.comment.clone(),
                colors: job.colors,
                dither: job.dither,
                png_level: job.png_level,
                ..Options::default()
            },
            keep_meta: !job.strip,
            // 命令行是脚本用法：--overwrite 就是直接覆盖
            recycle_old: false,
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
            eprintln!("pikna: {why}");
            2
        }
        None => {
            eprintln!("pikna: 内部错误：转换没有给出结果");
            1
        }
    }
}

/// `pikna keys` 的输出，以及配置里读不懂的地方（按键表是默认设置加上配置文件里的改动）。
fn keys_report(settings: &Settings) -> (String, Vec<String>) {
    let (keymap, problems) = Keymap::from_config(&settings.config);
    (keymap::listing(&keymap), problems)
}

/// `pikna config` 的输出与退出码：配置文件在哪、读起来有没有问题（有问题退出码为 1）。
/// `init` 为真而文件还没有时，先建一份带说明的。
fn config_report(settings: &mut Settings, init: bool) -> (String, i32) {
    let Some(path) = settings.config_path().map(Path::to_path_buf) else {
        let text = "找不到存放配置的位置（没有 HOME 或 APPDATA？），\
                    可以用环境变量 PIKNA_CONFIG_DIR 指定一个文件夹\n";
        return (text.to_string(), 1);
    };
    let mut out = String::new();
    if init {
        match config::create_if_missing(&path, &keymap::template()) {
            Ok(true) => {
                out.push_str(&format!("已创建 {}\n", path.display()));
                settings.reload_config();
            }
            Ok(false) => out.push_str("配置文件已经有了，没有改动\n"),
            Err(e) => return (format!("无法创建 {}：{e}\n", path.display()), 1),
        }
    }
    let state = if path.is_file() {
        "已有"
    } else {
        "还没有，pikna config --init 可以建一份带说明的"
    };
    out.push_str(&format!("配置文件：{}（{state}）\n", path.display()));
    if let Some(state) = settings.state_path() {
        out.push_str(&format!("状态文件：{}\n", state.display()));
    }
    let (_, problems) = Keymap::from_config(&settings.config);
    if problems.is_empty() {
        out.push_str("读取正常\n");
        return (out, 0);
    }
    out.push_str(&format!("发现 {} 处问题：\n", problems.len()));
    for problem in &problems {
        out.push_str(&format!("  {problem}\n"));
    }
    (out, 1)
}

/// `pikna register`：登记为默认看图软件，并（要求时）打开系统里完成最后一步的设置页。
fn register_command(open_settings: bool) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("pikna: 找不到程序自己的位置：{e}");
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

/// `--version` 的输出：版本号，再交代许可证与源码在哪里取
/// （MPL-2.0 第 3.2 条：发布可执行文件要告诉收到的人源码的获取方式）。
fn version_text() -> String {
    format!(
        "pikna {}\n以 MPL-2.0 许可发布；源码：{}\n第三方组件的许可证见随程序发布的 THIRD-PARTY-NOTICES.txt\n",
        env!("CARGO_PKG_VERSION"),
        env!("CARGO_PKG_REPOSITORY"),
    )
}

/// 命令行模式的入口：不是命令行用法就返回 `None`（该开窗口了），否则做完事返回退出码。
pub fn run(args: &[OsString]) -> Option<i32> {
    let first = args.first()?.to_str()?;
    if !matches!(
        first,
        "convert"
            | "keys"
            | "config"
            | "register"
            | "unregister"
            | "help"
            | "-h"
            | "--help"
            | "-V"
            | "--version"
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
            print!("{}", version_text());
            0
        }
        Ok(Command::Keys) => {
            let (text, problems) = keys_report(&Settings::load());
            print!("{text}");
            for problem in &problems {
                eprintln!("pikna: 配置文件有问题：{problem}");
            }
            0
        }
        Ok(Command::Config { init }) => {
            let (text, code) = config_report(&mut Settings::load(), init);
            print!("{text}");
            code
        }
        Ok(Command::Register { open_settings }) => register_command(open_settings),
        Ok(Command::Unregister) => unregister_command(),
        Ok(Command::Convert(job)) => convert_all(&job),
        Err(e) => {
            eprintln!("pikna: {e}");
            2
        }
    })
}

#[cfg(test)]
mod tests;
