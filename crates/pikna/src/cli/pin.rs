//! `pikna pin`：把图钉在屏幕最上层（贴图）。
//!
//! 图在这里读好，再交给单独的贴图进程（见 [`crate::pin`]）；贴图出现了命令就返回，
//! 贴图一直开着，直到用户把它关掉。不透明度、边框、总在最前，命令行上没写的按配置文件里的 `[pin]` 来。

use std::ffi::OsString;
use std::io::{self, Write};

use super::{as_text, expand_inputs, integer, number, take, Command};
use crate::i18n::{tr, tr_fmt, trn};
use crate::pin::{self, Loaded, Options, Pin, MAX_PINS};

/// 倍率的范围（百分数）。
const ZOOM_PERCENT: (f64, f64) = (2.0, 3200.0);

/// `pin` 的全部设置。
#[derive(Debug, PartialEq)]
pub struct Job {
    pub inputs: Vec<OsString>,
    /// 也贴剪贴板里的图。
    pub clipboard: bool,
    /// PDF 等文档贴哪一页（从 0 数起）；`None` 是第一页。
    pub page: Option<usize>,
    /// 窗口左上角在屏幕上的位置（像素）；好几张时依次错开。`None` 是放在屏幕中间。
    pub at: Option<(i32, i32)>,
    /// 倍率（1.0 是 100%）；`None` 是原大小，放不下屏幕就缩到放得下。
    pub zoom: Option<f64>,
    pub opacity: Option<u8>,
    pub border: Option<bool>,
    pub on_top: Option<bool>,
    /// Toggle hide/show of all live pins (falls back to restoring the last closed pin).
    pub toggle: bool,
    /// Restore the most recently closed pin with all live annotations intact.
    pub restore: bool,
}

/// `pin` 后面的参数。
pub(super) fn parse(args: &[OsString]) -> Result<Command, String> {
    let mut job = Job {
        inputs: Vec::new(),
        clipboard: false,
        page: None,
        at: None,
        zoom: None,
        opacity: None,
        border: None,
        on_top: None,
        toggle: false,
        restore: false,
    };
    let mut at = 0;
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
        match name {
            "-h" | "--help" => return Ok(Command::Help),
            "--page" => {
                let value = take(args, &mut at, name, inline)?;
                let page = integer(name, as_text(name, &value)?, 1, 100_000)?;
                job.page = Some(usize::try_from(page - 1).unwrap_or(0));
            }
            "--at" => {
                let value = take(args, &mut at, name, inline)?;
                job.at = Some(point(name, as_text(name, &value)?)?);
            }
            "--zoom" => {
                let value = take(args, &mut at, name, inline)?;
                let (lo, hi) = ZOOM_PERCENT;
                job.zoom = Some(percent(name, as_text(name, &value)?, lo, hi)? / 100.0);
            }
            "--opacity" => {
                let value = take(args, &mut at, name, inline)?;
                let text = as_text(name, &value)?;
                let opacity = integer(name, text.trim().trim_end_matches('%'), 10, 100)?;
                job.opacity = Some(u8::try_from(opacity).unwrap_or(100));
            }
            "-c" | "--clipboard" | "--border" | "--no-border" | "--top" | "--no-top"
            | "--toggle" | "--restore"
                if inline.is_some() =>
            {
                return Err(tr_fmt!("pin：{name} 不带参数", name = name));
            }
            "-c" | "--clipboard" => job.clipboard = true,
            "--border" => job.border = Some(true),
            "--no-border" => job.border = Some(false),
            "--top" => job.on_top = Some(true),
            "--no-top" => job.on_top = Some(false),
            "--toggle" => job.toggle = true,
            "--restore" => job.restore = true,
            other => {
                return Err(tr_fmt!(
                    "pin：不认识的选项“{other}”（pikna --help 看用法）",
                    other = other
                ))
            }
        }
    }
    if job.inputs.is_empty() && !job.clipboard && !job.toggle && !job.restore {
        return Err(
            tr("pin：没有指定要贴的图像（写文件，或者用 --clipboard 贴剪贴板里的；pikna --help 看用法）")
                .to_string(),
        );
    }
    Ok(Command::Pin(job))
}

/// `x,y`：屏幕上的一个位置，两个整数（可以是负数：副屏在主屏左边或上边时）。
fn point(name: &str, text: &str) -> Result<(i32, i32), String> {
    let wrong = || {
        tr_fmt!(
            "{name}：“{text}”要写成 x,y（像素，如 100,50）",
            name = name,
            text = text
        )
    };
    let (x, y) = text.split_once(',').ok_or_else(wrong)?;
    let axis = |part: &str| -> Result<i32, String> {
        let value = integer(name, part, -1_000_000, 1_000_000).map_err(|_| wrong())?;
        Ok(i32::try_from(value).unwrap_or(0))
    };
    Ok((axis(x)?, axis(y)?))
}

/// 百分数：`50`、`150%` 都行。
fn percent(name: &str, text: &str, lo: f64, hi: f64) -> Result<f64, String> {
    number(name, text.trim().trim_end_matches('%'), lo, hi)
}

/// 命令行的入口；返回退出码。
pub(super) fn run(job: &Job, configured: Options) -> i32 {
    if job.toggle {
        return match pin::toggle_hide() {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("{}", tr_fmt!("pikna: 贴不出来：{why}", why = why));
                1
            }
        };
    }
    if job.restore {
        return match pin::restore_closed() {
            Ok(true) => 0,
            Ok(false) => {
                println!("{}", tr("没有已关闭的贴图可恢复"));
                0
            }
            Err(why) => {
                eprintln!("{}", tr_fmt!("pikna: 贴不出来：{why}", why = why));
                1
            }
        };
    }
    execute(
        job,
        configured,
        &mut io::stdout(),
        &mut io::stderr(),
        &|pins, options| pin::start(pins, options).map(drop),
    )
}

/// 把图交给贴图进程的那一步；测试里换成假的。
type Launch<'a> = &'a dyn Fn(&[Pin], Options) -> Result<(), String>;

/// 执行：说明写进 `out`，问题写进 `err`；返回退出码。
/// 0 全部贴出来了，1 有图没能贴（其余的照贴），2 用法不对。
fn execute(
    job: &Job,
    configured: Options,
    out: &mut dyn Write,
    err: &mut dyn Write,
    launch: Launch<'_>,
) -> i32 {
    let loaded = match plan(job) {
        Ok(loaded) => loaded,
        Err(why) => {
            let _ = writeln!(err, "pikna: {why}");
            return 2;
        }
    };
    for problem in &loaded.problems {
        let _ = writeln!(err, "pikna: {problem}");
    }
    if loaded.pins.is_empty() {
        return 1;
    }
    let options = options_for(job, configured);
    if let Err(why) = launch(&loaded.pins, options) {
        let _ = writeln!(err, "{}", tr_fmt!("pikna: 贴不出来：{why}", why = why));
        return 1;
    }
    let count = loaded.pins.len();
    let _ = writeln!(out, "{}", trn!(count, "已贴出 {count} 张", count = count));
    i32::from(!loaded.problems.is_empty())
}

/// 这次贴图的设置：命令行上写了的盖过配置里的。
fn options_for(job: &Job, configured: Options) -> Options {
    Options {
        opacity: job.opacity.unwrap_or(configured.opacity),
        border: job.border.unwrap_or(configured.border),
        on_top: job.on_top.unwrap_or(configured.on_top),
    }
}

/// 读出要贴的所有图，按命令行的要求摆好位置与倍率；读不出来的原因另外带回去。
fn plan(job: &Job) -> Result<Loaded, String> {
    let mut loaded = Loaded::default();
    if !job.inputs.is_empty() {
        let files = expand_inputs(&job.inputs)?;
        if files.len() > MAX_PINS {
            return Err(tr_fmt!(
                "找到 {count} 张图，一次最多贴 {max} 张",
                count = files.len(),
                max = MAX_PINS
            ));
        }
        loaded.append(pin::from_files(&files, job.page));
    }
    if job.clipboard {
        match pin::from_clipboard(job.page) {
            Ok(more) => loaded.append(more),
            Err(why) => loaded.problems.push(tr_fmt!("剪贴板：{why}", why = why)),
        }
    }
    for (index, one) in loaded.pins.iter_mut().enumerate() {
        one.at = job.at.map(|first| pin::cascaded(first, index));
        one.zoom = job.zoom;
    }
    Ok(loaded)
}

#[cfg(test)]
mod tests;
