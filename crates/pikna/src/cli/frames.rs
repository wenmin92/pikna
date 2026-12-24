//! `pikna frames`：把动画（GIF、APNG、动画 WebP 等）的每一帧各存成一个文件。
//!
//! 每个输入在 `-o` 指定的文件夹里（省略就是输入文件旁边）新建一个 `名字-frames` 文件夹，
//! 里面是 `名字-1.png`、`名字-2.png`……（起名与写法见 [`crate::frames`]）。从不顶替已有的东西。
//! 不是动画的输入跳过并说一声；多页文档的页另有 `pikna convert --page`。

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::{as_text, expand_inputs, integer, take, Command};
use crate::encode::{Format, Options};
use crate::frames;
use crate::i18n::{comma_sep, tr, tr_fmt, trn};
use crate::picture::Picture;
use crate::source::Source;

/// `frames` 的全部设置。
#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub inputs: Vec<OsString>,
    /// 帧存成什么格式；默认 PNG。
    pub format: Format,
    /// 存成 JPEG 或有损 WebP 时的质量。
    pub quality: u8,
    /// WebP 用无损保存；`--webp-lossy` 改成有损（质量同 `quality`）。
    pub webp_lossless: bool,
    /// 在这个文件夹里新建装帧的文件夹；`None` 是各个输入文件自己的旁边。
    pub output: Option<PathBuf>,
}

/// `frames` 后面的参数。
pub(super) fn parse(args: &[OsString]) -> Result<Command, String> {
    let mut job = Job {
        inputs: Vec::new(),
        format: Format::Png,
        quality: Options::default().jpeg_quality,
        webp_lossless: true,
        output: None,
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
            "-o" | "--output" => {
                job.output = Some(PathBuf::from(take(args, &mut at, name, inline)?));
            }
            "-f" | "--format" => {
                let value = take(args, &mut at, name, inline)?;
                let word = as_text(name, &value)?;
                job.format = Format::from_ext(word).ok_or_else(|| {
                    let all: Vec<&str> = Format::ALL.iter().map(|f| f.exts()[0]).collect();
                    tr_fmt!(
                        "frames：{name}：不认识的格式“{word}”（可用：{all}）",
                        all = all.join(" "),
                        name = name,
                        word = word
                    )
                })?;
            }
            "-q" | "--quality" => {
                let value = take(args, &mut at, name, inline)?;
                job.quality = integer(name, as_text(name, &value)?, 1, 100)? as u8;
            }
            "--webp-lossy" => job.webp_lossless = false,
            other => {
                return Err(tr_fmt!(
                    "frames：不认识的选项“{other}”（pikna --help 看用法）",
                    other = other
                ))
            }
        }
    }
    if job.inputs.is_empty() {
        return Err(tr("frames：没有指定要导出的动画（pikna --help 看用法）").to_string());
    }
    Ok(Command::Frames(job))
}

/// 命令行的入口：每个输入一行结果；返回退出码。
pub(super) fn run(job: &Job) -> i32 {
    run_with(job, &mut io::stdout(), &mut io::stderr())
}

/// 一个输入的下场。
enum Outcome {
    /// 导出了：放帧的文件夹、帧数、写出的字节数，还有载入时留下的附注。
    Exported(frames::Exported),
    /// 不是动画：跳过。
    NotAnimation(&'static str),
    /// 读不出来或没写成。
    Failed(String),
}

/// [`run`] 的内核：标准输出与标准错误由调用方给，方便测试。
/// 退出码：0 至少导出了一个动画而且没有失败的，1 有失败的、或一个也没导出，2 用法不对。
fn run_with(job: &Job, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let inputs = match expand_inputs(&job.inputs) {
        Ok(found) if !found.is_empty() => found,
        Ok(_) => {
            let _ = writeln!(err, "{}", tr("pikna: 没有找到可导出的动画"));
            return 2;
        }
        Err(why) => {
            let _ = writeln!(err, "pikna: {why}");
            return 2;
        }
    };
    let opts = Options {
        jpeg_quality: job.quality,
        webp_quality: job.quality,
        webp_lossless: job.webp_lossless,
        #[cfg(feature = "avif-out")]
        avif_quality: job.quality,
        ..Options::default()
    };
    let total = inputs.len();
    let (mut exported, mut failed, mut frame_count) = (0usize, 0usize, 0usize);
    for (index, path) in inputs.iter().enumerate() {
        let progress = format!("[{}/{total}]", index + 1);
        match export_one(path, job, &opts) {
            Outcome::Exported(done) => {
                exported += 1;
                frame_count += done.count;
                let _ = writeln!(
                    out,
                    "{}",
                    tr_fmt!(
                        "{progress} {path} → {dir}  {frames}  {bytes} 字节",
                        path = path.display(),
                        dir = done.dir.display(),
                        frames = trn!(done.count, "{count} 帧", count = done.count),
                        bytes = done.bytes,
                        progress = progress
                    )
                );
                // 载入时被截短的动画（太大、文件不完整）：导出的只是前面载入了的，要说一声
                if let Some(note) = &done.note {
                    let _ = writeln!(
                        err,
                        "{}",
                        tr_fmt!(
                            "{progress} 提示 {path}：{note}",
                            path = path.display(),
                            progress = progress,
                            note = note
                        )
                    );
                }
            }
            Outcome::NotAnimation(why) => {
                let _ = writeln!(
                    err,
                    "{}",
                    tr_fmt!(
                        "{progress} 跳过 {path}：{why}",
                        path = path.display(),
                        progress = progress,
                        why = why
                    )
                );
            }
            Outcome::Failed(why) => {
                failed += 1;
                let _ = writeln!(
                    err,
                    "{}",
                    tr_fmt!(
                        "{progress} 失败 {path}：{why}",
                        path = path.display(),
                        progress = progress,
                        why = why
                    )
                );
            }
        }
    }
    let mut parts = vec![tr_fmt!(
        "导出 {animations}，共 {frames}",
        animations = trn!(exported, "{count} 个动画", count = exported),
        frames = trn!(frame_count, "{count} 帧", count = frame_count)
    )];
    let skipped = total - exported - failed;
    if skipped > 0 {
        parts.push(tr_fmt!("跳过 {skipped} 个（不是动画）", skipped = skipped));
    }
    if failed > 0 {
        parts.push(tr_fmt!("失败 {failed} 个", failed = failed));
    }
    let _ = writeln!(out, "{}", tr_fmt!("完成：{}", parts.join(comma_sep())));
    i32::from(failed > 0 || exported == 0)
}

/// 导出一个输入。
fn export_one(path: &Path, job: &Job, opts: &Options) -> Outcome {
    let src = Source::file(path);
    let pic = match Picture::load(&src) {
        Ok(pic) => pic,
        Err(why) => return Outcome::Failed(why),
    };
    if !pic.animated() {
        return Outcome::NotAnimation(if pic.flippable() {
            tr("是多页文档，它的页请用 pikna convert --page all 转")
        } else {
            tr("不是动画")
        });
    }
    let parent = job
        .output
        .clone()
        .or_else(|| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    match frames::export(&pic, &parent, &src.stem(), job.format, opts) {
        Ok(done) => Outcome::Exported(done),
        Err(why) => Outcome::Failed(why),
    }
}

#[cfg(test)]
mod tests;
