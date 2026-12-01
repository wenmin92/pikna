//! `pikna rename`：按一条规则给一批文件批量改名（窗口里“批量重命名”面板的命令行版）。
//!
//! 规则与窗口里的完全一样（见 [`crate::rename::batch`]）；没写的选项按设置里的 `files.rename_*`。
//! 输入是文件、文件夹（其中全部图像）或带通配符的名字，按所在文件夹分成几批：
//! 每个文件夹各自是一批，序号各自从头数。文件夹与通配符展开出来的按名字的自然顺序排
//! （`img2` 在 `img10` 前面），点名的文件保持写的顺序。
//!
//! 先把每一批都算好、检查一遍：只要有一个文件改不了（撞了别的文件的名字、名字不合规矩……）
//! 就一个也不改。`--dry-run` 只列出会怎么改。真改的时候永不覆盖别的文件，
//! 对调、首尾相接这样的改名也行，中途出了岔子就把这一批已经改了的退回原名（见 [`batch::execute`]）。

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{self, Path, PathBuf};

use super::{as_text, expand_inputs, integer, take, Command};
use crate::folder::natural_cmp;
use crate::i18n::{tr, tr_fmt, trn};
use crate::rename::batch::{self, Entry, ExtCase, Plan, Rule, Verdict};
use crate::source::file_name;

/// `rename` 的全部设置；没写的选项（`None`）按设置里的 `files.rename_*`。
#[derive(Debug, PartialEq, Eq)]
pub struct Job {
    pub inputs: Vec<OsString>,
    pub pattern: Option<String>,
    pub find: String,
    pub replace: String,
    pub start: Option<u64>,
    pub digits: Option<usize>,
    pub ext: Option<ExtCase>,
    /// 只列出会怎么改，不动文件。
    pub dry_run: bool,
}

impl Job {
    /// 这次用的规则：命令行上写了的，盖在设置里的规则（`base`）上。
    fn rule(&self, base: &Rule) -> Rule {
        Rule {
            pattern: self.pattern.clone().unwrap_or_else(|| base.pattern.clone()),
            find: self.find.clone(),
            replace: self.replace.clone(),
            start: self.start.unwrap_or(base.start),
            digits: self.digits.unwrap_or(base.digits),
            ext: self.ext.unwrap_or(base.ext),
        }
    }
}

/// `rename` 后面的参数。
pub(super) fn parse(args: &[OsString]) -> Result<Command, String> {
    let mut job = Job {
        inputs: Vec::new(),
        pattern: None,
        find: String::new(),
        replace: String::new(),
        start: None,
        digits: None,
        ext: None,
        dry_run: false,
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
            "--pattern" => {
                let value = take(args, &mut at, name, inline)?;
                let pattern = as_text(name, &value)?;
                batch::check_pattern(pattern)
                    .map_err(|why| tr_fmt!("rename：{name}：{why}", name = name, why = why))?;
                job.pattern = Some(pattern.to_string());
            }
            "--find" => {
                let value = take(args, &mut at, name, inline)?;
                job.find = as_text(name, &value)?.to_string();
            }
            "--replace" => {
                let value = take(args, &mut at, name, inline)?;
                job.replace = as_text(name, &value)?.to_string();
            }
            "--start" => {
                let value = take(args, &mut at, name, inline)?;
                let top = batch::MAX_START as i64;
                job.start = Some(integer(name, as_text(name, &value)?, 0, top)? as u64);
            }
            "--digits" => {
                let value = take(args, &mut at, name, inline)?;
                let top = batch::MAX_DIGITS as i64;
                job.digits = Some(integer(name, as_text(name, &value)?, 1, top)? as usize);
            }
            "--ext" => {
                let value = take(args, &mut at, name, inline)?;
                let word = as_text(name, &value)?;
                job.ext = Some(ExtCase::parse(word).ok_or_else(|| {
                    let all: Vec<&str> = ExtCase::ALL.iter().map(|case| case.key()).collect();
                    tr_fmt!(
                        "rename：{name}：不认识“{word}”（可用：{all}）",
                        all = all.join(" "),
                        name = name,
                        word = word
                    )
                })?);
            }
            "-n" | "--dry-run" => job.dry_run = true,
            other => {
                return Err(tr_fmt!(
                    "rename：不认识的选项“{other}”（pikna --help 看用法）",
                    other = other
                ))
            }
        }
    }
    if job.inputs.is_empty() {
        return Err(tr("rename：没有指定要改名的文件（pikna --help 看用法）").to_string());
    }
    Ok(Command::Rename(job))
}

/// 命令行的入口；`base` 是设置里的规则（命令行没写的选项用它）。返回退出码。
pub(super) fn run(job: &Job, base: &Rule) -> i32 {
    run_with(job, base, &mut io::stdout(), &mut io::stderr())
}

/// 同一个文件夹里要一起改的一批。
struct Group {
    /// 各个文件在命令行上写的样子（相对路径就是相对的），打印用。
    shown: Vec<PathBuf>,
    plan: Plan,
}

impl Group {
    /// 这一批里要改名的：打印用的原路径，与改成的新路径。
    fn changes(&self) -> impl Iterator<Item = (&Path, PathBuf)> {
        self.shown
            .iter()
            .zip(&self.plan.items)
            .filter(|(_, item)| item.verdict == Verdict::Ready)
            .map(|(shown, item)| (shown.as_path(), shown.with_file_name(&item.new)))
    }
}

/// [`run`] 的内核：标准输出与标准错误由调用方给，方便测试。
/// 退出码：0 改了（或没有要改的，或只是预览），1 有文件改不了而一个也没改、或改的时候出了岔子，2 用法不对。
fn run_with(job: &Job, base: &Rule, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let rule = job.rule(base);
    let files = match gather(&job.inputs) {
        Ok(found) if !found.is_empty() => found,
        Ok(_) => {
            let _ = writeln!(err, "{}", tr("pikna: 没有找到要改名的文件"));
            return 2;
        }
        Err(why) => {
            let _ = writeln!(err, "pikna: {why}");
            return 2;
        }
    };
    let groups = match plan_groups(files, &rule) {
        Ok(groups) => groups,
        Err(why) => {
            let _ = writeln!(err, "pikna: {why}");
            return 2;
        }
    };

    // 有一个改不了就一个也不改
    let stuck: Vec<String> = groups
        .iter()
        .flat_map(|group| group.shown.iter().zip(&group.plan.items))
        .filter(|(_, item)| item.verdict.is_problem())
        .map(|(shown, item)| tr_fmt!("  {}：{}", shown.display(), item.verdict.explain()))
        .collect();
    if !stuck.is_empty() {
        let _ = writeln!(
            err,
            "{}",
            trn!(
                stuck.len(),
                "pikna: 有 {count} 个文件改不了，所以一个也没有改：",
                count = stuck.len()
            )
        );
        for line in &stuck {
            let _ = writeln!(err, "{line}");
        }
        return 1;
    }

    let changed: usize = groups.iter().map(|group| group.plan.changes()).sum();
    let unchanged: usize = groups.iter().map(|group| group.plan.unchanged()).sum();
    if job.dry_run {
        for (old, new) in groups.iter().flat_map(Group::changes) {
            let _ = writeln!(out, "{} → {}", old.display(), new.display());
        }
        let _ = writeln!(
            out,
            "{}",
            tr_fmt!(
                "预览：会改 {changed} 个，不变 {unchanged} 个（没有动任何文件，去掉 --dry-run 才真改）",
                changed = changed,
                unchanged = unchanged
            )
        );
        return 0;
    }
    if changed == 0 {
        let _ = writeln!(
            out,
            "{}",
            trn!(
                unchanged,
                "没有要改的：{unchanged} 个文件的名字都已经符合规则",
                unchanged = unchanged
            )
        );
        return 0;
    }
    for (index, group) in groups.iter().enumerate() {
        if let Err(why) = batch::execute(&group.plan.moves()) {
            let _ = writeln!(err, "pikna: {why}");
            if index > 0 {
                let _ = writeln!(
                    err,
                    "{}",
                    trn!(
                        index,
                        "pikna: 前面 {index} 个文件夹里的已经改好了",
                        index = index
                    )
                );
            }
            return 1;
        }
        for (old, new) in group.changes() {
            let _ = writeln!(out, "{} → {}", old.display(), new.display());
        }
    }
    let _ = writeln!(
        out,
        "{}",
        tr_fmt!(
            "完成：改了 {changed} 个，不变 {unchanged} 个",
            changed = changed,
            unchanged = unchanged
        )
    );
    0
}

/// 输入参数展开成要改名的文件，去掉重复的：文件夹与通配符展开出来的按名字的自然顺序排，
/// 单个点名的文件保持写的顺序。
fn gather(raw: &[OsString]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for item in raw {
        let mut found = expand_inputs(std::slice::from_ref(item))?;
        if Path::new(item).is_dir() || item.to_string_lossy().contains(['*', '?']) {
            found.sort_by(|a, b| natural_cmp(&file_name(a), &file_name(b)));
        }
        files.extend(found.into_iter().filter(|path| seen.insert(path.clone())));
    }
    Ok(files)
}

/// 按所在文件夹分批（文件夹按第一次出现的先后），每一批按规则算出新名字。
/// 算新名字用完整路径（`{folder}` 才有文件夹名可取），打印还用命令行上写的样子。
fn plan_groups(files: Vec<PathBuf>, rule: &Rule) -> Result<Vec<Group>, String> {
    let with_time = batch::needs_time(&rule.pattern);
    let mut order: Vec<PathBuf> = Vec::new();
    let mut members: HashMap<PathBuf, Vec<(PathBuf, PathBuf)>> = HashMap::new();
    for shown in files {
        let full = path::absolute(&shown).unwrap_or_else(|_| shown.clone());
        let folder = full.parent().map(Path::to_path_buf).unwrap_or_default();
        if !members.contains_key(&folder) {
            order.push(folder.clone());
        }
        members.entry(folder).or_default().push((shown, full));
    }
    let mut groups = Vec::new();
    for folder in order {
        let batch_files = members.remove(&folder).unwrap_or_default();
        let (shown, full): (Vec<PathBuf>, Vec<PathBuf>) = batch_files.into_iter().unzip();
        let others = batch::others_in(&folder, &full);
        let entries: Vec<Entry> = full
            .into_iter()
            .map(|path| Entry {
                modified: if with_time {
                    batch::modified_of(&path)
                } else {
                    None
                },
                path,
            })
            .collect();
        let plan = batch::plan(&entries, rule, &others)
            .map_err(|why| tr_fmt!("rename：{why}", why = why))?;
        groups.push(Group { shown, plan });
    }
    Ok(groups)
}

#[cfg(test)]
mod tests;
