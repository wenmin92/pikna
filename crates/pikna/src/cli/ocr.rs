//! `pikna ocr`：识别图里的文字，打印到标准输出（或写进文件）。
//!
//! 引擎、语言与 tesseract 的位置，命令行上没写的按配置文件里的 `[ocr]` 来（见 [`crate::config`]）。
//! 每张图识别完立刻输出，不等整批做完。

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::{as_text, expand_inputs, integer, take, Command};
use crate::codec;
use crate::i18n::{tr, tr_fmt};
use crate::ocr::{self, langs, layout, Engine, Prefs, Recognized, Rect};

/// `ocr` 的全部设置。
#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub inputs: Vec<OsString>,
    /// 命令行上写的语言（先写的优先）；`None` 是按配置。
    pub languages: Option<Vec<String>>,
    pub engine: Option<Engine>,
    pub tesseract: Option<PathBuf>,
    /// PDF、多页 TIFF 等识别哪一页（从 0 数起）；`None` 是第一页。
    pub page: Option<usize>,
    /// 每张图一行 JSON，而不是纯文字。
    pub json: bool,
    /// 各行并成一段，不保留换行。
    pub single: bool,
    /// 结果写进这个文件，不打印。
    pub output: Option<PathBuf>,
    pub overwrite: bool,
    /// 只列出各引擎认得的语言。
    pub list_languages: bool,
}

/// `ocr` 后面的参数。
pub(super) fn parse(args: &[OsString]) -> Result<Command, String> {
    let mut job = Job {
        inputs: Vec::new(),
        languages: None,
        engine: None,
        tesseract: None,
        page: None,
        json: false,
        single: false,
        output: None,
        overwrite: false,
        list_languages: false,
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
            "-l" | "--lang" => {
                let value = take(args, &mut at, name, inline)?;
                let list = langs::parse_list(as_text(name, &value)?)
                    .map_err(|why| tr_fmt!("{name}：{why}", name = name, why = why))?;
                job.languages = Some(list);
            }
            "--engine" => {
                let value = take(args, &mut at, name, inline)?;
                let word = as_text(name, &value)?;
                job.engine = Some(Engine::from_key(word).ok_or_else(|| {
                    tr_fmt!(
                        "{name}：不认识的引擎“{word}”（可用：auto、system、tesseract）",
                        name = name,
                        word = word
                    )
                })?);
            }
            "--tesseract" => {
                job.tesseract = Some(PathBuf::from(take(args, &mut at, name, inline)?));
            }
            "--page" => {
                let value = take(args, &mut at, name, inline)?;
                let page = integer(name, as_text(name, &value)?, 1, 100_000)?;
                job.page = Some(usize::try_from(page - 1).unwrap_or(0));
            }
            "-o" | "--output" => {
                job.output = Some(PathBuf::from(take(args, &mut at, name, inline)?));
            }
            "--json" | "--single" | "--overwrite" | "--list-languages" if inline.is_some() => {
                return Err(tr_fmt!("ocr：{name} 不带参数", name = name));
            }
            "--json" => job.json = true,
            "--single" => job.single = true,
            "--overwrite" => job.overwrite = true,
            "--list-languages" => job.list_languages = true,
            other => {
                return Err(tr_fmt!(
                    "ocr：不认识的选项“{other}”（pikna --help 看用法）",
                    other = other
                ))
            }
        }
    }
    if job.list_languages {
        if !job.inputs.is_empty() {
            return Err(tr("ocr：--list-languages 后面不用写图像").to_string());
        }
    } else if job.inputs.is_empty() {
        return Err(tr("ocr：没有指定要识别的图像（pikna --help 看用法）").to_string());
    }
    if job.json && job.single {
        return Err(
            tr("ocr：--json 与 --single 不能一起用（JSON 里本来就带着每一行）").to_string(),
        );
    }
    Ok(Command::Ocr(job))
}

/// 这次识别用的偏好：命令行上写了的盖过配置里的。
fn prefs_for(job: &Job, configured: Prefs) -> Prefs {
    Prefs {
        engine: job.engine.unwrap_or(configured.engine),
        languages: job.languages.clone().unwrap_or(configured.languages),
        tesseract: job.tesseract.clone().or(configured.tesseract),
    }
}

/// 命令行的入口：结果打印到标准输出，`-o` 指定了文件就整批做完再写进去；返回退出码。
pub(super) fn run(job: &Job, configured: Prefs) -> i32 {
    run_with(job, configured, &mut io::stdout(), &mut io::stderr())
}

/// [`run`] 的内核：标准输出与标准错误由调用方给，方便测试。
fn run_with(job: &Job, configured: Prefs, stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    // 命令行没有“取消”：Ctrl+C 直接结束进程
    let never = AtomicBool::new(false);
    let Some(path) = &job.output else {
        return execute(job, configured, stdout, stderr, &never);
    };
    if path.exists() && !job.overwrite {
        let _ = writeln!(
            stderr,
            "{}",
            tr_fmt!(
                "pikna: {} 已经有了（要覆盖就加 --overwrite）",
                path.display()
            )
        );
        return 2;
    }
    let mut collected = Vec::new();
    let code = execute(job, configured, &mut collected, stderr, &never);
    // 一张都没识别出来就不留空文件
    if collected.is_empty() {
        return code;
    }
    match fs::write(path, &collected) {
        Ok(()) => code,
        Err(e) => {
            let _ = writeln!(
                stderr,
                "{}",
                tr_fmt!("pikna: 无法写 {path}：{e}", path = path.display(), e = e)
            );
            1
        }
    }
}

/// 执行：结果写进 `out`，说明与问题写进 `err`；返回退出码。
/// 0 全部识别了（没认出字的图不算失败，只提一句），1 有图没能识别或引擎用不了，2 用法不对。
fn execute(
    job: &Job,
    configured: Prefs,
    out: &mut dyn Write,
    err: &mut dyn Write,
    cancel: &AtomicBool,
) -> i32 {
    let prefs = prefs_for(job, configured);
    if job.list_languages {
        return list_languages(&prefs, out, err, cancel);
    }
    let inputs = match expand_inputs(&job.inputs) {
        Ok(found) if !found.is_empty() => found,
        Ok(_) => {
            let _ = writeln!(err, "{}", tr("pikna: 没有找到可识别的图像"));
            return 2;
        }
        Err(why) => {
            let _ = writeln!(err, "pikna: {why}");
            return 2;
        }
    };
    let many = inputs.len() > 1;
    let mut failed = false;
    for path in &inputs {
        let bitmap = match codec::load_first_frame(path, job.page) {
            Ok(bitmap) => bitmap,
            Err(why) => {
                let _ = writeln!(
                    err,
                    "{}",
                    tr_fmt!("pikna: {path}：{why}", path = path.display(), why = why)
                );
                failed = true;
                continue;
            }
        };
        match ocr::recognize(&bitmap, &prefs, cancel) {
            Ok(done) => {
                if done.lines.is_empty() {
                    let _ = writeln!(
                        err,
                        "{}",
                        tr_fmt!("pikna: {} 里没有识别出文字", path.display())
                    );
                }
                let shown = if job.json {
                    json_line(path, &done)
                } else {
                    plain(path, &done, job.single, many)
                };
                if let Err(e) = out.write_all(shown.as_bytes()).and_then(|()| out.flush()) {
                    let _ = writeln!(err, "{}", tr_fmt!("pikna: 写不出结果：{e}", e = e));
                    return 1;
                }
            }
            Err(ocr::Error::Cancelled) => {
                let _ = writeln!(err, "{}", tr("pikna: 已取消"));
                return 1;
            }
            Err(e) => {
                let _ = writeln!(
                    err,
                    "{}",
                    tr_fmt!("pikna: {path}：{e}", path = path.display(), e = e)
                );
                failed = true;
                // 引擎本身用不了：后面的图也一样，不必一张张试
                if matches!(e, ocr::Error::Unavailable(_)) {
                    break;
                }
            }
        }
    }
    i32::from(failed)
}

/// 纯文字的输出：一行一行，或并成一段；识别了好几张图时每张前面带一行 `==> 文件 <==`。
fn plain(path: &Path, done: &Recognized, single: bool, many: bool) -> String {
    let lines: Vec<&str> = done.lines.iter().map(|l| l.text.as_str()).collect();
    let mut text = layout::join(&lines, single);
    if !text.is_empty() {
        text.push('\n');
    }
    if many {
        format!("==> {} <==\n{text}\n", path.display())
    } else {
        text
    }
}

/// 带外框的文字的几个字段（不含花括号）：`"text":…,"x":…,"y":…,"w":…,"h":…`。
fn box_fields(text: &str, rect: &Rect) -> String {
    format!(
        "\"text\":{},\"x\":{},\"y\":{},\"w\":{},\"h\":{}",
        json_string(text),
        rect.x,
        rect.y,
        rect.w,
        rect.h
    )
}

/// 一张图一行 JSON：文件、引擎、语言、全文，以及每一行的文字与外框；
/// 每一行里还有 `words`：引擎给了各个词的外框时，每个词的文字与外框（没给就是空的）。
fn json_line(path: &Path, done: &Recognized) -> String {
    let lines: Vec<&str> = done.lines.iter().map(|l| l.text.as_str()).collect();
    let boxes: Vec<String> = done
        .lines
        .iter()
        .map(|l| {
            let words: Vec<String> = l
                .words
                .iter()
                .map(|w| format!("{{{}}}", box_fields(&w.text, &w.rect)))
                .collect();
            format!(
                "{{{},\"words\":[{}]}}",
                box_fields(&l.text, &l.rect),
                words.join(",")
            )
        })
        .collect();
    format!(
        "{{\"file\":{},\"engine\":{},\"language\":{},\"text\":{},\"lines\":[{}]}}\n",
        json_string(&path.display().to_string()),
        json_string(done.engine),
        json_string(&done.language),
        json_string(&layout::join(&lines, false)),
        boxes.join(",")
    )
}

/// JSON 的字符串写法：引号、反斜杠与控制字符转义，别的（包括中文）原样。
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `--list-languages`：各引擎认得的语言。
fn list_languages(
    prefs: &Prefs,
    out: &mut dyn Write,
    err: &mut dyn Write,
    cancel: &AtomicBool,
) -> i32 {
    let mut any = false;
    for (engine, result) in ocr::list_languages(prefs, cancel) {
        match result {
            Ok(list) => {
                any = true;
                let _ = writeln!(out, "{}", tr_fmt!("{engine}：", engine = engine));
                for (tag, name) in list {
                    let _ = if tag == name {
                        writeln!(out, "  {tag}")
                    } else {
                        writeln!(out, "  {tag}  {name}")
                    };
                }
            }
            Err(why) => {
                let _ = writeln!(
                    err,
                    "{}",
                    tr_fmt!("pikna: {engine}：{why}", engine = engine, why = why)
                );
            }
        }
    }
    i32::from(!any)
}

#[cfg(test)]
mod tests;
