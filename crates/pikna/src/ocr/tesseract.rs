//! tesseract：开源的文字识别程序，各个系统都有（装了才能用；识别哪种语言，就要装哪种语言的数据）。
//!
//! 它是外挂的：不随本程序发行（引擎与语言数据合起来几十兆，不值得让每个人都背着），
//! 找得到就用、找不到就说清楚怎么装。给它一张图，它从标准输出按 TSV 交回每个词与词的外框，
//! 这里再把同一行的词拼成一行。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::{exec, langs, Error, Line, Output, Rect, Word};
use crate::i18n::{tr, tr_fmt};

/// 列出语言只是问一句话，不该花多久。
const LIST_TIMEOUT: Duration = Duration::from_secs(30);

/// 找 tesseract：设置里写明了位置就只认那个位置；没写就看 PATH，再看各系统常见的安装位置
/// （从访达或开始菜单启动的程序，PATH 里往往没有 Homebrew 或安装目录）。
pub fn locate(configured: Option<&Path>) -> Result<PathBuf, Error> {
    find(
        configured,
        std::env::var_os("PATH").as_deref(),
        &usual_places(),
    )
}

fn find(
    configured: Option<&Path>,
    path_var: Option<&OsStr>,
    places: &[PathBuf],
) -> Result<PathBuf, Error> {
    if let Some(path) = configured {
        return if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            Err(Error::Unavailable(tr_fmt!(
                "设置 ocr.tesseract 写的“{}”不是一个文件",
                path.display()
            )))
        };
    }
    let name = if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    };
    let in_path = path_var
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(name));
    in_path
        .chain(places.iter().cloned())
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| Error::Unavailable(not_installed()))
}

/// 各系统里 tesseract 常装在哪。
fn usual_places() -> Vec<PathBuf> {
    if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|dir| PathBuf::from(dir).join(r"Tesseract-OCR\tesseract.exe"))
            .chain(
                std::env::var_os("LOCALAPPDATA")
                    .map(|dir| PathBuf::from(dir).join(r"Programs\Tesseract-OCR\tesseract.exe")),
            )
            .collect()
    } else if cfg!(target_os = "macos") {
        [
            "/opt/homebrew/bin/tesseract",
            "/usr/local/bin/tesseract",
            "/opt/local/bin/tesseract",
        ]
        .map(PathBuf::from)
        .to_vec()
    } else {
        [
            "/usr/bin/tesseract",
            "/usr/local/bin/tesseract",
            "/snap/bin/tesseract",
            "/home/linuxbrew/.linuxbrew/bin/tesseract",
        ]
        .map(PathBuf::from)
        .to_vec()
    }
}

/// 没找到 tesseract 时说什么：各系统怎么装不一样。
fn not_installed() -> String {
    let how = if cfg!(windows) {
        tr("用 winget install UB-Mannheim.TesseractOCR 或 scoop install tesseract 安装")
    } else if cfg!(target_os = "macos") {
        tr("用 brew install tesseract 安装（要认中文再 brew install tesseract-lang）")
    } else {
        tr(
            "用系统的软件包管理器安装（Debian 与 Ubuntu 是 sudo apt install tesseract-ocr，\
         再装需要的语言，如 tesseract-ocr-chi-sim）",
        )
    };
    tr_fmt!(
        "没有找到 tesseract。{how}；装在别处就把它的位置写进设置 ocr.tesseract",
        how = how
    )
}

/// 装了哪些语言数据（tesseract 的名字，如 `eng`、`chi_sim`，包括 `osd` 这样不是语言的）。
pub fn installed_languages(exe: &Path, cancel: &AtomicBool) -> Result<Vec<String>, Error> {
    let mut cmd = Command::new(exe);
    cmd.arg("--list-langs");
    let done = exec::run(&mut cmd, LIST_TIMEOUT, cancel)?;
    // 老版本把清单写在错误输出里，新版本写在标准输出里：合起来读
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    );
    let list = parse_languages(&text);
    if list.is_empty() {
        let said = exec::first_complaint(&done.stderr)
            .map(|s| format!("：{s}"))
            .unwrap_or_default();
        return Err(Error::Failed(tr_fmt!(
            "tesseract 没有说出它装了哪些语言{said}",
            said = said
        )));
    }
    Ok(list)
}

/// `tesseract --list-langs` 的输出：一行说明（`List of available languages ...`），之后一行一种语言。
fn parse_languages(text: &str) -> Vec<String> {
    let mut seen = false;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with("List of available languages") {
            seen = true;
        } else if seen && !line.is_empty() && !out.iter().any(|known| known == line) {
            out.push(line.to_string());
        }
    }
    out
}

/// 能拿来认字的语言：`osd`（方向与文字检测）与 `script/…`（按文字种类的模型）不算一门语言。
pub fn is_language(code: &str) -> bool {
    code != "osd" && !code.starts_with("script/") && !code.starts_with("script\\")
}

/// 这次用哪些语言。
///
/// - `wanted` 是设置里写的标签（先写的优先）：已经装了的才用；一种也没装是 `Err`，里头是想要却没有的名字。
/// - `wanted` 没写，就按系统语言环境猜出的 `locale` 里已经装了的；一种也没有就退到英文，再退到装了的第一种。
fn pick(
    wanted: &[String],
    installed: &[String],
    locale: &[String],
) -> Result<Vec<String>, Vec<String>> {
    let have = |code: &str| installed.iter().any(|i| i == code);
    let names = |tags: &[String]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for tag in tags {
            let code = langs::to_tesseract(tag).unwrap_or_else(|| tag.clone());
            if !out.contains(&code) {
                out.push(code);
            }
        }
        out
    };
    if !wanted.is_empty() {
        let all = names(wanted);
        let present: Vec<String> = all.iter().filter(|c| have(c)).cloned().collect();
        return if present.is_empty() {
            Err(all)
        } else {
            Ok(present)
        };
    }
    let guess: Vec<String> = names(locale).into_iter().filter(|c| have(c)).collect();
    if !guess.is_empty() {
        return Ok(guess);
    }
    if have("eng") {
        return Ok(vec!["eng".to_string()]);
    }
    installed
        .iter()
        .find(|code| is_language(code))
        .map(|first| vec![first.clone()])
        .ok_or_else(Vec::new)
}

/// 系统语言环境（Linux 与 macOS 的 `LANG` 一类变量）猜出的语言标签。
fn locale_tags() -> Vec<String> {
    let vars: Vec<Option<String>> = ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
        .iter()
        .map(|name| std::env::var(name).ok())
        .collect();
    let refs: Vec<Option<&str>> = vars.iter().map(Option::as_deref).collect();
    langs::from_locale(&refs)
}

/// 识别 `images`（每张是一个图片文件）。`wanted` 是想用的语言（标签，空就按系统语言环境）。
pub fn recognize(
    exe: &Path,
    images: &[PathBuf],
    wanted: &[String],
    cancel: &AtomicBool,
) -> Result<Output, Error> {
    let installed = installed_languages(exe, cancel)?;
    let codes = match pick(wanted, &installed, &locale_tags()) {
        Ok(codes) => codes,
        Err(missing) => return Err(Error::Unavailable(no_data(&missing, &installed))),
    };
    let mut tiles = Vec::with_capacity(images.len());
    for image in images {
        tiles.push(read_one(exe, image, &codes, &installed, cancel)?);
    }
    Ok(Output {
        language: codes.join("+"),
        tiles,
    })
}

/// 想要的语言 tesseract 一种也没装：说清缺什么、有什么、怎么办。
fn no_data(missing: &[String], installed: &[String]) -> String {
    let have: Vec<&str> = installed
        .iter()
        .map(String::as_str)
        .filter(|code| is_language(code))
        .collect();
    let have = if have.is_empty() {
        tr("一种语言的数据也没有").to_string()
    } else {
        tr_fmt!("装了的有：{}", have.join("、"))
    };
    let want = if missing.is_empty() {
        tr("tesseract 没有可用的语言数据").to_string()
    } else {
        tr_fmt!("tesseract 没有装“{}”的语言数据", missing.join("、"))
    };
    tr_fmt!(
        "{want}（{have}）。装上这种语言的数据（Debian 与 Ubuntu 的包叫 tesseract-ocr-<语言>，\
         Homebrew 的 tesseract-lang 里有全部），或者把设置 ocr.languages 改成已有的语言",
        want = want,
        have = have
    )
}

/// 认一张图。
fn read_one(
    exe: &Path,
    image: &Path,
    codes: &[String],
    installed: &[String],
    cancel: &AtomicBool,
) -> Result<Vec<Line>, Error> {
    let mut cmd = Command::new(exe);
    cmd.arg(image)
        .arg("stdout")
        .arg("-l")
        .arg(codes.join("+"))
        .arg("tsv");
    let done = exec::run(&mut cmd, exec::timeout_for(1), cancel)?;
    if !done.status.success() {
        let said = exec::first_complaint(&done.stderr);
        // 语言数据在 --list-langs 里有、真读的时候却打不开（数据损坏或版本不合）
        let broken = said.as_deref().is_some_and(|s| {
            s.contains("Failed loading language") || s.contains("Error opening data file")
        });
        return Err(if broken {
            Error::Unavailable(no_data(codes, installed))
        } else {
            Error::Failed(tr_fmt!(
                "tesseract 没有识别成功{}",
                said.map(|s| format!("：{s}")).unwrap_or_default()
            ))
        });
    }
    Ok(parse_tsv(&String::from_utf8_lossy(&done.stdout)))
}

/// tesseract 的 TSV 输出：第一行是列名，之后一行一个块、段、行或词（第一列是层级，词是 5）。
/// 同一行（同一页、块、段、行号）的词拼成一行，外框是各词外框的并集；每个词的外框也留着（逐字划选用）。
fn parse_tsv(text: &str) -> Vec<Line> {
    struct Building {
        key: [i64; 4],
        words: Vec<Word>,
        // 左、上、右、下
        bounds: [i32; 4],
    }
    impl Building {
        fn finish(self) -> Option<Line> {
            let text = self
                .words
                .iter()
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            (!text.trim().is_empty()).then(|| Line {
                text,
                rect: Rect {
                    x: self.bounds[0],
                    y: self.bounds[1],
                    w: (self.bounds[2] - self.bounds[0]).max(1),
                    h: (self.bounds[3] - self.bounds[1]).max(1),
                },
                words: self.words,
            })
        }
    }

    let mut lines = Vec::new();
    let mut current: Option<Building> = None;
    for row in text.lines() {
        let fields: Vec<&str> = row.split('\t').collect();
        // 词在第 6 层；列名那一行的第一列不是数字，也就跳过了
        if fields.len() < 12 || fields[0].trim() != "5" {
            continue;
        }
        let number = |i: usize| fields[i].trim().parse::<i64>().ok();
        let word = fields[11..].join("\t").trim().to_string();
        let (Some(page), Some(block), Some(par), Some(line)) =
            (number(1), number(2), number(3), number(4))
        else {
            continue;
        };
        let (Some(left), Some(top), Some(width), Some(height)) =
            (number(6), number(7), number(8), number(9))
        else {
            continue;
        };
        if word.is_empty() {
            continue;
        }
        let clamp = |v: i64| v.clamp(-1_000_000_000, 1_000_000_000) as i32;
        let (left, top) = (clamp(left), clamp(top));
        let (right, bottom) = (
            clamp(i64::from(left) + width.max(0)),
            clamp(i64::from(top) + height.max(0)),
        );
        let key = [page, block, par, line];
        let word = Word {
            text: word,
            rect: Rect {
                x: left,
                y: top,
                w: (right - left).max(1),
                h: (bottom - top).max(1),
            },
        };
        match current.as_mut() {
            Some(open) if open.key == key => {
                open.words.push(word);
                open.bounds = [
                    open.bounds[0].min(left),
                    open.bounds[1].min(top),
                    open.bounds[2].max(right),
                    open.bounds[3].max(bottom),
                ];
            }
            _ => {
                lines.extend(current.take().and_then(Building::finish));
                current = Some(Building {
                    key,
                    words: vec![word],
                    bounds: [left, top, right, bottom],
                });
            }
        }
    }
    lines.extend(current.and_then(Building::finish));
    lines
}

#[cfg(test)]
mod tests;
