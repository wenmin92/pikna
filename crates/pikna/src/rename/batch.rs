//! 批量重命名：按一条规则给一批文件起新名字。
//!
//! 分两步，面板与命令行共用：[`plan`] 只算、不碰磁盘——谁改成什么、哪些名字有问题
//! （面板的预览与 `--dry-run` 看的就是它）；[`execute`] 才真去改——永不覆盖别的文件，
//! 对调、首尾相接这样的改名靠临时名过渡，中途出了岔子就把已经改了的退回原名。
//!
//! 规则（[`Rule`]）按这个顺序用在每个文件的名字上：
//! 1. “查找”的文字换成“替换为”（只动扩展名之前的部分，区分大小写）；
//! 2. 套模板：`{name}` 是上一步之后的名字，`{n}` 序号，`{date}`、`{time}` 文件的修改日期与时间，
//!    `{folder}` 所在文件夹的名字；要写花括号本身，写成 `{{`、`}}`；
//! 3. 扩展名接在后面：改名不动格式，只按 [`ExtCase`] 调整大小写。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{check_as, clean, explain, Problem};
use crate::i18n::{list_sep, tr, tr_fmt, trn};
use crate::platform::clock::{local_civil, Civil};
use crate::source::{file_name, same_file};

/// 序号最多补零到几位。
pub const MAX_DIGITS: usize = 9;
/// 序号最大从几开始（再大没有意义，也免得算到溢出）。
pub const MAX_START: u64 = 999_999;
/// 模板里写什么都不写时当作的模板：名字原样不动（只靠“查找与替换”或扩展名大小写来改）。
pub const DEFAULT_PATTERN: &str = "{name}";
/// 规则没另外指定时：序号从几开始、补零到几位。
pub const DEFAULT_START: u32 = 1;
pub const DEFAULT_DIGITS: u32 = 3;
/// 模板能用的词，写在错误提示里。
pub const TOKENS: &str = "{name} {n} {date} {time} {folder}";
/// 模板最多多长（字符）：再长的名字也放不进文件名。
pub const MAX_PATTERN_CHARS: usize = 200;

/// 扩展名的大小写。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtCase {
    /// 照原样。
    #[default]
    Keep,
    /// 全部小写（`.JPG` 变成 `.jpg`）。
    Lower,
    /// 全部大写。
    Upper,
}

impl ExtCase {
    pub const ALL: [ExtCase; 3] = [ExtCase::Keep, ExtCase::Lower, ExtCase::Upper];

    /// 配置文件、命令行里的写法。
    pub fn key(self) -> &'static str {
        match self {
            ExtCase::Keep => "keep",
            ExtCase::Lower => "lower",
            ExtCase::Upper => "upper",
        }
    }

    /// 面板里的叫法。
    pub fn label(self) -> &'static str {
        match self {
            ExtCase::Keep => tr("保持原样"),
            ExtCase::Lower => tr("小写"),
            ExtCase::Upper => tr("大写"),
        }
    }

    /// 设置窗口里的一句话说明（两行说明的第二行，放得下一行）。
    pub fn about(self) -> &'static str {
        match self {
            ExtCase::Keep => tr("扩展名照原样，不改大小写"),
            ExtCase::Lower => tr("扩展名全改成小写，如 .JPG 变成 .jpg"),
            ExtCase::Upper => tr("扩展名全改成大写，如 .jpg 变成 .JPG"),
        }
    }

    /// 认 [`ExtCase::key`] 的写法（不分大小写），认不出是 `None`。
    pub fn parse(text: &str) -> Option<ExtCase> {
        let text = text.trim();
        ExtCase::ALL
            .into_iter()
            .find(|case| case.key().eq_ignore_ascii_case(text))
    }

    fn apply(self, ext: &str) -> String {
        match self {
            ExtCase::Keep => ext.to_string(),
            ExtCase::Lower => ext.to_lowercase(),
            ExtCase::Upper => ext.to_uppercase(),
        }
    }
}

/// 批量改名的规则。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// 新名字的模板（不含扩展名）；空的当作 [`DEFAULT_PATTERN`]。
    pub pattern: String,
    /// `{n}` 第一个文件的序号。
    pub start: u64,
    /// `{n}` 补零到几位（1～[`MAX_DIGITS`]）；号码本身更长就照写。
    pub digits: usize,
    /// 名字里要换掉的文字；空的就不换。
    pub find: String,
    /// 换成什么。
    pub replace: String,
    /// 扩展名的大小写。
    pub ext: ExtCase,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            pattern: DEFAULT_PATTERN.to_string(),
            start: u64::from(DEFAULT_START),
            digits: DEFAULT_DIGITS as usize,
            find: String::new(),
            replace: String::new(),
            ext: ExtCase::Keep,
        }
    }
}

/// 模板里的一段。
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Name,
    Number,
    Date,
    Time,
    Folder,
}

/// 把模板拆成一段段；写法不对返回原因。
fn parse_pattern(pattern: &str) -> Result<Vec<Piece>, String> {
    if pattern.chars().count() > MAX_PATTERN_CHARS {
        return Err(tr_fmt!(
            "模板太长了（最多 {MAX_PATTERN_CHARS} 个字符）",
            MAX_PATTERN_CHARS = MAX_PATTERN_CHARS
        ));
    }
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                text.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                text.push('}');
            }
            // 花括号在 tr_fmt! 里要写成两个：显示出来的是 `}` 与 `}}`
            '}' => return Err(tr_fmt!("多出一个“}}”（花括号本身要写成 }}}}）")),
            '{' => {
                let mut word = String::new();
                let mut closed = false;
                for t in chars.by_ref() {
                    if t == '}' {
                        closed = true;
                        break;
                    }
                    word.push(t);
                }
                if !closed {
                    return Err(tr_fmt!("“{{”没有配对的“}}”（花括号本身要写成 {{{{）"));
                }
                let piece = match word.to_ascii_lowercase().as_str() {
                    "name" => Piece::Name,
                    "n" => Piece::Number,
                    "date" => Piece::Date,
                    "time" => Piece::Time,
                    "folder" => Piece::Folder,
                    _ => {
                        return Err(tr_fmt!(
                            "不认识“{{{word}}}”（可用：{TOKENS}）",
                            word = word,
                            TOKENS = TOKENS
                        ))
                    }
                };
                if !text.is_empty() {
                    pieces.push(Piece::Text(std::mem::take(&mut text)));
                }
                pieces.push(piece);
            }
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Ok(pieces)
}

/// 检查模板写法对不对（不用等到有文件才知道）。
pub fn check_pattern(pattern: &str) -> Result<(), String> {
    parse_pattern(pattern).map(|_| ())
}

/// 模板里用没用 `{date}`、`{time}`：用了才要去读每个文件的修改时间。写法不对的模板当作没用。
pub fn needs_time(pattern: &str) -> bool {
    parse_pattern(pattern).is_ok_and(|pieces| {
        pieces
            .iter()
            .any(|piece| matches!(piece, Piece::Date | Piece::Time))
    })
}

/// 文件的修改时间（本地时间）；读不出来是 `None`。
pub fn modified_of(path: &Path) -> Option<Civil> {
    let when = fs::metadata(path).ok()?.modified().ok()?;
    local_civil(when)
}

/// 文件夹 `folder` 里不在这一批（`listed`）里的东西的名字：别的文件、子文件夹、认不得的格式……
/// 新名字不能和它们重（交给 [`plan`] 的 `others`）。读不了文件夹就当一个也没有：
/// 真改的时候 [`execute`] 还会再查一遍，不会覆盖谁。
pub fn others_in(folder: &Path, listed: &[PathBuf]) -> Vec<String> {
    let mine: HashSet<String> = listed.iter().map(|path| file_name(path)).collect();
    // 相对路径的文件（命令行里直接写的 `a.jpg`）所在的文件夹是空路径，读不了，要换成当前文件夹
    let dir = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !mine.contains(name))
        .collect()
}

/// 这一批改名（`done`）是不是改在文件夹 `folder` 里的：撤销只管改在当前这个文件夹里的那一批。
pub fn happened_in(done: &[Move], folder: &Path) -> bool {
    done.first()
        .is_some_and(|(_, to)| to.parent() == Some(folder))
}

/// 参与批量改名的一个文件。
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    /// 文件的修改时间（本地时间）；读不出来是 `None`，规则里用了 `{date}`、`{time}` 时这个文件就改不了。
    pub modified: Option<Civil>,
}

/// 一个文件的改名结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// 新名字和现在的一样，不用改。
    Same,
    /// 可以改。
    Ready,
    /// 新名字不合规矩。
    Refused(Problem),
    /// 规则里用了 `{date}`、`{time}`，而读不出这个文件的修改时间。
    NoTime,
    /// 和这一批里别的文件改出来的名字重了。
    Duplicate,
    /// 文件夹里已经有一个别的文件叫这个名字。
    Taken,
}

impl Verdict {
    /// 这个结论会让整批改不成。
    pub fn is_problem(&self) -> bool {
        !matches!(self, Verdict::Same | Verdict::Ready)
    }

    /// 给人看的说明；没问题的是空串。
    pub fn explain(&self) -> String {
        match self {
            Verdict::Same | Verdict::Ready => String::new(),
            Verdict::Refused(why) => why.to_string(),
            Verdict::NoTime => tr("读不出这个文件的修改时间").to_string(),
            Verdict::Duplicate => tr("和别的文件改出来的名字重了").to_string(),
            Verdict::Taken => tr("文件夹里已经有叫这个名字的文件").to_string(),
        }
    }
}

/// 一个文件改成什么。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub path: PathBuf,
    /// 现在的文件名。
    pub old: String,
    /// 规则算出来的新文件名（不合规矩的也留着，让人看清错在哪）；算不出来是空串。
    pub new: String,
    pub verdict: Verdict,
}

/// 按规则算出的整批改名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub items: Vec<Planned>,
}

impl Plan {
    /// 要改名的有几个。
    pub fn changes(&self) -> usize {
        self.count(|v| *v == Verdict::Ready)
    }

    /// 名字不用动的有几个。
    pub fn unchanged(&self) -> usize {
        self.count(|v| *v == Verdict::Same)
    }

    /// 有问题的有几个。
    pub fn problems(&self) -> usize {
        self.count(Verdict::is_problem)
    }

    /// 能动手吗：有要改的，而且一个有问题的也没有（有问题就整批不改，免得改一半的局面）。
    pub fn is_ready(&self) -> bool {
        self.changes() > 0 && self.problems() == 0
    }

    /// 要做的改名（只含能改的，路径是完整的）。
    pub fn moves(&self) -> Vec<Move> {
        self.items
            .iter()
            .filter(|item| item.verdict == Verdict::Ready)
            .map(|item| (item.path.clone(), item.path.with_file_name(&item.new)))
            .collect()
    }

    fn count(&self, pick: impl Fn(&Verdict) -> bool) -> usize {
        self.items.iter().filter(|item| pick(&item.verdict)).count()
    }
}

/// 文件系统的脾气：影响“名字合不合规矩”与“哪些名字算重了”。
#[derive(Clone, Copy)]
struct Fs {
    /// 按 Windows 的规矩查名字（一排不能用的字符、设备名……）。
    windows: bool,
    /// 名字不分大小写（Windows、macOS 默认如此）：`A.jpg` 与 `a.jpg` 是同一个名字。
    insensitive: bool,
}

impl Fs {
    const fn here() -> Self {
        Self {
            windows: cfg!(windows),
            insensitive: cfg!(any(windows, target_os = "macos")),
        }
    }

    fn fold(self, name: &str) -> String {
        if self.insensitive {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    }
}

/// 按 `rule` 给 `entries`（按它们的先后排序号）算新名字。
/// `others` 是同一个文件夹里不在这一批的东西的名字（别的文件、子文件夹），新名字不能和它们重。
/// 模板写得不对返回原因。
pub fn plan(entries: &[Entry], rule: &Rule, others: &[String]) -> Result<Plan, String> {
    plan_as(entries, rule, others, Fs::here())
}

fn plan_as(entries: &[Entry], rule: &Rule, others: &[String], fs: Fs) -> Result<Plan, String> {
    let pattern = if rule.pattern.trim().is_empty() {
        DEFAULT_PATTERN
    } else {
        rule.pattern.as_str()
    };
    let pieces = parse_pattern(pattern)?;
    let digits = rule.digits.clamp(1, MAX_DIGITS);
    let start = rule.start.min(MAX_START);
    let mut items: Vec<Planned> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let number = start + index as u64;
            let old = file_name(&entry.path);
            let (new, verdict) = compose(entry, &old, number, digits, rule, &pieces, fs);
            Planned {
                path: entry.path.clone(),
                old,
                new,
                verdict,
            }
        })
        .collect();
    flag_collisions(&mut items, others, fs);
    Ok(Plan { items })
}

/// 一个文件按模板组出的新名字，以及它合不合规矩（撞名要等所有名字都出来才看得出）。
fn compose(
    entry: &Entry,
    old: &str,
    number: u64,
    digits: usize,
    rule: &Rule,
    pieces: &[Piece],
    fs: Fs,
) -> (String, Verdict) {
    let (stem, ext) = split_ext(old);
    let base = if rule.find.is_empty() {
        stem.to_string()
    } else {
        stem.replace(&rule.find, &rule.replace)
    };
    let folder = entry
        .path
        .parent()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Name => out.push_str(&base),
            Piece::Number => out.push_str(&format!("{number:0digits$}")),
            Piece::Folder => out.push_str(&folder),
            Piece::Date | Piece::Time => match &entry.modified {
                Some(when) if *piece == Piece::Date => out.push_str(&when.date()),
                Some(when) => out.push_str(&when.time()),
                None => return (String::new(), Verdict::NoTime),
            },
        }
    }
    // 两头的空白去掉（Windows 上结尾的空格不让用，别处也几乎都是手滑）
    let stem = clean(&out);
    if stem.is_empty() {
        // 只剩扩展名的话，成了没有名字的隐藏文件，翻页的列表里也就看不到它了
        return (String::new(), Verdict::Refused(Problem::Empty));
    }
    let ext = rule.ext.apply(ext);
    let new = if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    };
    let verdict = match check_as(&new, fs.windows) {
        Err(why) => Verdict::Refused(why),
        Ok(()) if new == old => Verdict::Same,
        Ok(()) => Verdict::Ready,
    };
    (new, verdict)
}

/// 文件名拆成（扩展名之前的部分，扩展名）：只有开头一个点的隐藏文件、没有点的，都没有扩展名。
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at + 1..]),
        _ => (name, ""),
    }
}

/// 找出撞名的：和文件夹里别的东西撞（`Taken`），或这一批里改完叫同一个名字（`Duplicate`，各方都标上）。
/// 一个文件改走原来的名字、另一个改成它——首尾相接——不算撞名：看的是改完之后的名字。
fn flag_collisions(items: &mut [Planned], others: &[String], fs: Fs) {
    let taken: HashSet<String> = others.iter().map(|name| fs.fold(name)).collect();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (at, item) in items.iter().enumerate() {
        if matches!(item.verdict, Verdict::Same | Verdict::Ready) {
            groups.entry(fs.fold(&item.new)).or_default().push(at);
        }
    }
    for (name, members) in groups {
        let verdict = if taken.contains(&name) {
            Verdict::Taken
        } else if members.len() > 1 {
            Verdict::Duplicate
        } else {
            continue;
        };
        for at in members {
            items[at].verdict = verdict.clone();
        }
    }
}

/// 一次改名：文件 `.0` 改成 `.1`（都是完整路径，在同一个文件夹里）。
pub type Move = (PathBuf, PathBuf);

/// 把这些改名一次做完：要么全改成，要么（中途出了岔子）退回原样。
///
/// - 动手之前先查：文件都在、新名字没有被不相干的东西占着、没有两个文件要改成同一个名字，
///   有毛病就一个也不改；
/// - 永不覆盖：目标已经有东西（而且不是这一批里要让出来的）就停下；
/// - 对调（a↔b）、首尾相接（a→b、b→c）、只改大小写这类“目标正是这批里某个文件现在的名字”的，
///   先挪到临时名，等大家都让开了再挪到最终的名字；
/// - 中途失败：已经做了的倒着退回，说明哪一个没改成、原因是什么。
pub fn execute(moves: &[Move]) -> Result<(), String> {
    execute_as(moves, Fs::here())
}

fn execute_as(moves: &[Move], fs: Fs) -> Result<(), String> {
    let moves: Vec<&Move> = moves.iter().filter(|(from, to)| from != to).collect();
    let key = |path: &Path| fs.fold(&path.to_string_lossy());
    let sources: HashSet<String> = moves.iter().map(|(from, _)| key(from)).collect();
    let mut targets: HashSet<String> = HashSet::new();
    for (from, to) in &moves {
        if from.symlink_metadata().is_err() {
            return Err(tr_fmt!("找不到“{}”，一个也没有改", file_name(from)));
        }
        if !targets.insert(key(to)) {
            return Err(tr_fmt!(
                "有两个文件都要改成“{}”，一个也没有改",
                file_name(to)
            ));
        }
        if !sources.contains(&key(to)) && to.symlink_metadata().is_ok() {
            return Err(tr_fmt!(
                "这个文件夹里已经有叫“{}”的文件了，一个也没有改",
                file_name(to)
            ));
        }
    }

    // 目标是这批里某个文件现在的名字：要绕一下临时名
    let (indirect, direct): (Vec<&Move>, Vec<&Move>) = moves
        .iter()
        .copied()
        .partition(|(_, to)| sources.contains(&key(to)));
    let mut done: Vec<Move> = Vec::new();
    let mut staged: Vec<(PathBuf, &Move)> = Vec::new();
    for (at, &mv) in indirect.iter().enumerate() {
        let temp = temp_name(&mv.0, at);
        step(&mv.0, &temp, mv, &mut done)?;
        staged.push((temp, mv));
    }
    for &mv in &direct {
        step(&mv.0, &mv.1, mv, &mut done)?;
    }
    for (temp, mv) in staged {
        step(&temp, &mv.1, mv, &mut done)?;
    }
    Ok(())
}

/// 做一步改名（`from` 到 `to`）；`wanted` 是这一步属于哪个改名，出错时用它说话。
/// 失败时先把 `done` 里已经做的倒着退回，再返回说明。
fn step(from: &Path, to: &Path, wanted: &Move, done: &mut Vec<Move>) -> Result<(), String> {
    let renamed = if to.symlink_metadata().is_ok() && !same_file(from, to) {
        Err(tr_fmt!("已经有叫“{}”的文件了", file_name(to)))
    } else {
        fs::rename(from, to).map_err(|e| explain(&e))
    };
    match renamed {
        Ok(()) => {
            done.push((from.to_path_buf(), to.to_path_buf()));
            Ok(())
        }
        Err(why) => Err(failure(wanted, &why, done)),
    }
}

/// 一步没改成：把 `done` 倒着退回，拼出给人看的说明。
fn failure(wanted: &Move, why: &str, done: &[Move]) -> String {
    let stuck: Vec<String> = done
        .iter()
        .rev()
        .filter(|(from, to)| fs::rename(to, from).is_err())
        .map(|(_, to)| file_name(to))
        .collect();
    let head = tr_fmt!(
        "“{from}”改不成“{to}”：{why}",
        from = file_name(&wanted.0),
        to = file_name(&wanted.1),
        why = why
    );
    if done.is_empty() {
        tr_fmt!("{head}。一个也没有改", head = head)
    } else if stuck.is_empty() {
        tr_fmt!("{head}。已经改了的都退回了原来的名字", head = head)
    } else {
        let shown: Vec<&str> = stuck.iter().take(5).map(String::as_str).collect();
        let shown = shown.join(list_sep());
        // 名单只列前 5 个，还有的用省略号表示（英文与中文的省略号写法不同，所以各是一句）
        if stuck.len() > 5 {
            tr_fmt!(
                "{head}。有 {count} 个没能退回原来的名字，现在叫：{shown}……",
                head = head,
                count = stuck.len(),
                shown = shown
            )
        } else {
            trn!(
                stuck.len(),
                "{head}。有 {count} 个没能退回原来的名字，现在叫：{shown}",
                head = head,
                count = stuck.len(),
                shown = shown
            )
        }
    }
}

/// 给 `from` 在它旁边找个没人用的临时名（`at` 让同一批里的各个不重）。
fn temp_name(from: &Path, at: usize) -> PathBuf {
    let base = format!(".pikna-rename-{}-{at}", std::process::id());
    let mut name = base.clone();
    let mut tries = 0;
    while from.with_file_name(&name).symlink_metadata().is_ok() && tries < 1000 {
        tries += 1;
        name = format!("{base}-{tries}");
    }
    from.with_file_name(name)
}

#[cfg(test)]
mod tests;
