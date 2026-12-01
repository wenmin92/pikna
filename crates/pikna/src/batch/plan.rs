//! 批量转换的计划：每个输入转成什么格式、写到哪里。
//!
//! 名字在动手之前一次排完（单线程、结果确定），之后各线程只管写自己的文件，不会撞名：
//!
//! - 输出绝不会盖掉不该盖的东西：重名就改成 `名字 (2).扩展名`；
//! - 同一批里两个输入转出同一个名字（`a.png` 与 `a.jpg` 都转成 JPEG），后到的改名，覆盖模式下也一样；
//! - 覆盖模式只盖磁盘上已有的“别人的”文件，不会盖掉这一批里还没读的输入；
//! - 比较路径不分大小写（Windows 与默认的 macOS 文件系统本来就不分；Linux 上多改个名也无妨）。
//!
//! 文档（PDF、AI、多页 TIFF）可以选页（见 [`Pages`]）：转几页就是几个任务，输出名是“文档名-页码”，
//! 页码补零到最大那页的位数（`book-08.png`、`book-12.png`），按名字排序时页就是顺序的。
//! 只转第一页（默认）的名字还是文档名，和没有选页时一样。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::pages::{Pages, Selection, MAX_TASKS};
use crate::codec::Decoded;
use crate::encode::Format;
use crate::i18n::{tr, tr_fmt};
use crate::source::Source;

/// 输出放哪儿。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// 放在输入文件旁边；压缩包里的图像放在压缩包旁、与压缩包同名的文件夹里。
    Beside,
    /// 放进这个文件夹；压缩包里的图像保持条目原来的目录结构。
    Dir(PathBuf),
    /// 就写这个文件（只对单个输入有意义）。
    File(PathBuf),
}

/// 输出文件已经存在时怎么办。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// 换个名字：`名字 (2).扩展名`。
    Rename,
    Overwrite,
    /// 这个输入不转了。
    Skip,
}

/// 一件要做的事：把 `source`（文档的话是它的第 `page` 页）转成 `format`，写到 `output`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub source: Source,
    /// 转文档的哪一页（从 0 数起）；`None` 是整个文件当一张图转（不分页的输入，或只转第一页）。
    pub page: Option<usize>,
    pub output: PathBuf,
    pub format: Format,
    /// 输入的大小算进总账：同一个文档转出好几页，它的大小只记一次。
    pub counts_input: bool,
}

impl Task {
    /// 要解码的那个来源：文档的这一页（连第一页也只取这一页），或文件本身。
    pub fn input(&self) -> Source {
        match self.page {
            Some(page) => self.source.only_page(page),
            None => self.source.clone(),
        }
    }

    /// 读出并解码要转的这张图。整个文件当一张图转时，多页的 TIFF 也只解第一页：
    /// 各页大小不一，第一页就是它自己的大小，也不必把后面的页都载入。这条路走不通（内置解码器不认、
    /// 只有系统解码器能解）就照常整个文件解。
    pub fn decode(&self) -> Result<Decoded, String> {
        let is_tiff = matches!(self.source.ext().as_deref(), Some("tif" | "tiff"));
        match self.page {
            None if is_tiff => self
                .source
                .only_page(0)
                .decode()
                .or_else(|_| self.source.decode()),
            _ => self.input().decode(),
        }
    }
}

/// 排好的计划。
#[derive(Debug, PartialEq, Eq)]
pub struct Planned {
    pub tasks: Vec<Task>,
    /// 因为输出已存在而跳过的输入个数（只有 [`Conflict::Skip`] 会跳过）。
    pub skipped: usize,
}

/// 不指定格式时这个输入转成什么：输入自己的格式（认得扩展名、写得出时），否则 PNG。
pub fn native_format(source: &Source) -> Format {
    source
        .ext()
        .and_then(|e| Format::from_ext(&e))
        .unwrap_or(Format::Png)
}

/// 这个输入转成什么格式：明确指定的 > 输出文件名的扩展名 > 输入自己的格式（写得出时）> PNG。
fn choose_format(
    explicit: Option<Format>,
    target: &Target,
    source: &Source,
) -> Result<Format, String> {
    let from_file = match target {
        Target::File(path) => Format::from_path(path),
        Target::Beside | Target::Dir(_) => None,
    };
    if let (Some(a), Some(b)) = (explicit, from_file) {
        if a != b {
            return Err(tr("-f 与 -o 文件的扩展名不一致").into());
        }
    }
    Ok(explicit
        .or(from_file)
        .unwrap_or_else(|| native_format(source)))
}

/// 排计划。`format` 为 `None` 时各个输入沿用自己的格式（写不出的改成 PNG）。
///
/// `counts` 是各输入的页数，与 `sources` 一一对应（见 [`super::pages::count_all`]）；
/// `pages` 只选一页时用不着页数，给空的就行。
pub fn plan(
    sources: &[Source],
    pages: &Pages,
    counts: &[Option<usize>],
    target: &Target,
    format: Option<Format>,
    conflict: Conflict,
) -> Result<Planned, String> {
    if matches!(target, Target::File(_)) && sources.len() > 1 {
        return Err(tr_fmt!(
            "输出指定成了单个文件，不能同时转换 {} 个输入（输出文件夹请以 / 结尾）",
            sources.len()
        ));
    }
    let mut names = Names::new(sources, conflict);
    let mut tasks = Vec::with_capacity(sources.len());
    let mut skipped = 0;
    for (index, source) in sources.iter().enumerate() {
        let format = choose_format(format, target, source)?;
        let (list, width) = match pages.select(counts.get(index).copied().flatten()) {
            Selection::Whole => (vec![None], 1),
            Selection::Pages { pages, width } => (pages.into_iter().map(Some).collect(), width),
        };
        if matches!(target, Target::File(_)) && list.len() > 1 {
            return Err(tr_fmt!(
                "输出指定成了单个文件，不能同时转 {} 页（输出文件夹请以 / 结尾）",
                list.len()
            ));
        }
        if tasks.len() + list.len() > MAX_TASKS {
            return Err(tr_fmt!(
                "要转的页太多了（超过 {MAX_TASKS} 页），请分几次转",
                MAX_TASKS = MAX_TASKS
            ));
        }
        let mut first = true;
        for page in list {
            let numbering = page.map(|page| (page, width));
            match names.allocate(source, target, format, numbering)? {
                Some(output) => tasks.push(Task {
                    source: source.clone(),
                    page,
                    output,
                    format,
                    counts_input: std::mem::take(&mut first),
                }),
                None => skipped += 1,
            }
        }
    }
    Ok(Planned { tasks, skipped })
}

/// 路径的比较用键：绝对化（不碰磁盘）、统一分隔符、不分大小写。
fn key_of(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    abs.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// Windows 上不能当文件名的设备名。
const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// 压缩包里的名字拿来当磁盘上的文件（夹）名：去掉各系统都不让用的字符、
/// Windows 会悄悄吞掉的结尾点与空格，避开设备名。
fn safe_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = cleaned.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "_".into();
    }
    let head = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&head.as_str()) {
        format!("_{name}")
    } else {
        name.to_string()
    }
}

/// 压缩包条目所在的那一层层目录（已洗干净；`..` 与空段直接丢掉，出不了目标文件夹）。
fn entry_dir(name: &str) -> PathBuf {
    let parts: Vec<&str> = name
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    let mut dir = PathBuf::new();
    if let Some((_file, dirs)) = parts.split_last() {
        for d in dirs {
            dir.push(safe_name(d));
        }
    }
    dir
}

fn under(base: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        base.to_path_buf()
    } else {
        base.join(rel)
    }
}

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// 一个候选名字现在的状况。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Probe {
    Free,
    /// 不能用：已分给前面的任务，或（视冲突策略）磁盘上已有，或是这一批里别的输入。
    Taken,
    /// 磁盘上已有，而策略是跳过。
    Exists,
}

/// 一批任务的起名册。
struct Names {
    conflict: Conflict,
    /// 这一批输入自己所在的磁盘文件（图像文件或压缩包）。
    inputs: HashSet<String>,
    /// 已经分给前面任务的输出。
    claimed: HashSet<String>,
}

impl Names {
    fn new(sources: &[Source], conflict: Conflict) -> Self {
        Self {
            conflict,
            inputs: sources
                .iter()
                .filter_map(Source::container)
                .map(key_of)
                .collect(),
            claimed: HashSet::new(),
        }
    }

    fn probe(&self, path: &Path, source: &Source) -> Probe {
        let key = key_of(path);
        if self.claimed.contains(&key) {
            return Probe::Taken;
        }
        match self.conflict {
            Conflict::Rename => {
                if path.exists() {
                    Probe::Taken
                } else {
                    Probe::Free
                }
            }
            // 盖自己的输入没问题（先读完才写）；别的输入这时还没读，不能盖
            Conflict::Overwrite => {
                let own = source.container().map(key_of);
                if self.inputs.contains(&key) && own.as_ref() != Some(&key) {
                    Probe::Taken
                } else {
                    Probe::Free
                }
            }
            Conflict::Skip => {
                if path.exists() {
                    Probe::Exists
                } else {
                    Probe::Free
                }
            }
        }
    }

    fn claim(&mut self, path: PathBuf) -> Option<PathBuf> {
        self.claimed.insert(key_of(&path));
        Some(path)
    }

    /// 给 `source` 起输出名；`None` 表示这个输入跳过。
    /// `numbering` 是文档的某一页要带进名字的页码：（页的序号，从 0 数起；补零到几位）。
    fn allocate(
        &mut self,
        source: &Source,
        target: &Target,
        format: Format,
        numbering: Option<(usize, usize)>,
    ) -> Result<Option<PathBuf>, String> {
        let ext = format.exts()[0];
        let dir = match target {
            Target::File(path) => {
                // 只给了不带扩展名的文件名：补上格式的扩展名
                let path = if path.extension().is_none() {
                    path.with_extension(ext)
                } else {
                    path.clone()
                };
                return self.explicit(path);
            }
            Target::Beside => beside(source),
            Target::Dir(dir) => match source.document() {
                Source::File(_) | Source::Pasted(_) | Source::Page { .. } => dir.clone(),
                Source::Entry { name, .. } => under(dir, &entry_dir(name)),
            },
        };
        let stem = match numbering {
            // 转文档的一页：主名是“文档名-页码”，页码补零，按名字排序时页就是顺序的
            Some((page, width)) => {
                let document = source.document();
                let name = match document {
                    Source::Entry { .. } => safe_name(&document.stem()),
                    Source::File(_) | Source::Pasted(_) | Source::Page { .. } => document.stem(),
                };
                format!("{name}-{:0width$}", page + 1)
            }
            // 来源本身就是文档的某一页时，主名已经是“文档名-页码”，见 `Source::stem`
            None => match source.document() {
                Source::File(_) | Source::Pasted(_) | Source::Page { .. } => source.stem(),
                Source::Entry { .. } => safe_name(&source.stem()),
            },
        };
        let first = dir.join(format!("{stem}.{ext}"));
        match self.probe(&first, source) {
            Probe::Free => return Ok(self.claim(first)),
            Probe::Exists => return Ok(None),
            Probe::Taken => {}
        }
        let next = (2..)
            .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
            .find(|p| self.probe(p, source) == Probe::Free)
            .expect("总能找到没用过的名字");
        Ok(self.claim(next))
    }

    /// 用户点名的输出文件：已经存在就按策略办，不悄悄改名。
    fn explicit(&mut self, path: PathBuf) -> Result<Option<PathBuf>, String> {
        if path.exists() {
            match self.conflict {
                Conflict::Rename => {
                    return Err(tr_fmt!(
                        "{} 已存在（要覆盖请加 --overwrite）",
                        path.display()
                    ))
                }
                Conflict::Overwrite => {}
                Conflict::Skip => return Ok(None),
            }
        }
        Ok(self.claim(path))
    }
}

/// “放在旁边”时输出所在的文件夹。
fn beside(source: &Source) -> PathBuf {
    match source {
        Source::File(path) => parent_of(path).to_path_buf(),
        Source::Entry { archive, name } => {
            let folder = archive
                .file_stem()
                .map_or_else(|| "images".into(), |s| safe_name(&s.to_string_lossy()));
            under(&parent_of(archive).join(folder), &entry_dir(name))
        }
        // 粘贴来的图没有“旁边”；批量转换也收不到它（面板只对磁盘上的文件开），稳妥起见放在当前文件夹
        Source::Pasted(_) => PathBuf::from("."),
        // 页跟着它的文档
        Source::Page { of, .. } => beside(of),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::i18n::{with_lang, Lang};

    /// 只转第一页（平常的情形）。
    fn plan_first(
        sources: &[Source],
        target: &Target,
        format: Option<Format>,
        conflict: Conflict,
    ) -> Result<Planned, String> {
        plan(sources, &Pages::first(), &[], target, format, conflict)
    }

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pikna-plan-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &Path, names: &[&str]) -> Vec<Source> {
        names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                fs::write(&p, b"x").unwrap();
                Source::file(p)
            })
            .collect()
    }

    fn entry(archive: &Path, name: &str) -> Source {
        Source::Entry {
            archive: archive.to_path_buf(),
            name: name.into(),
        }
    }

    fn outputs(p: &Planned, base: &Path) -> Vec<String> {
        p.tasks
            .iter()
            .map(|t| {
                t.output
                    .strip_prefix(base)
                    .unwrap_or(&t.output)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn outputs_sit_beside_their_inputs_and_never_collide() {
        let dir = temp("beside");
        let src = touch(&dir, &["a.png", "a.jpg", "b.png"]);
        let got = plan_first(&src, &Target::Beside, Some(Format::Jpeg), Conflict::Rename).unwrap();
        // a.png 想叫 a.jpg，但 a.jpg 已经在了；a.jpg 自己也一样，且 (2) 已被前一个占用
        assert_eq!(outputs(&got, &dir), ["a (2).jpg", "a (3).jpg", "b.jpg"]);
        assert_eq!(got.skipped, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overwrite_never_eats_an_input_that_is_still_to_be_read() {
        let dir = temp("overwrite");
        let src = touch(&dir, &["a.png", "a.jpg", "b.png"]);
        fs::write(dir.join("b.jpg"), b"stale").unwrap();
        let got = plan_first(
            &src,
            &Target::Beside,
            Some(Format::Jpeg),
            Conflict::Overwrite,
        )
        .unwrap();
        // a.png 不能盖掉还没读的 a.jpg；a.jpg 转成自己（原地）可以；
        // b.png 盖掉磁盘上陈旧的 b.jpg（它不是这一批的输入）
        assert_eq!(outputs(&got, &dir), ["a (2).jpg", "a.jpg", "b.jpg"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn skip_leaves_existing_outputs_alone_and_counts_them() {
        let dir = temp("skip");
        let src = touch(&dir, &["a.png", "b.png"]);
        fs::write(dir.join("a.jpg"), b"done before").unwrap();
        let got = plan_first(&src, &Target::Beside, Some(Format::Jpeg), Conflict::Skip).unwrap();
        assert_eq!(outputs(&got, &dir), ["b.jpg"]);
        assert_eq!(got.skipped, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_inputs_with_one_target_name_get_different_names_even_when_overwriting() {
        let dir = temp("dup");
        // 不分大小写：A.png 与 a.PNG 在 Windows 上是同一个名字
        let src = vec![
            Source::file(dir.join("A.png")),
            Source::file(dir.join("a.PNG")),
        ];
        for conflict in [Conflict::Rename, Conflict::Overwrite, Conflict::Skip] {
            let got = plan_first(
                &src,
                &Target::Dir(dir.join("out")),
                Some(Format::Png),
                conflict,
            )
            .unwrap();
            assert_eq!(
                outputs(&got, &dir),
                ["out/A.png", "out/a (2).png"],
                "{conflict:?}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_target_folder_receives_every_output_and_need_not_exist_yet() {
        let dir = temp("dir");
        let src = touch(&dir, &["a.png", "b.png"]);
        let out = dir.join("not").join("yet");
        let got = plan_first(
            &src,
            &Target::Dir(out.clone()),
            Some(Format::Bmp),
            Conflict::Rename,
        )
        .unwrap();
        assert_eq!(outputs(&got, &out), ["a.bmp", "b.bmp"]);
        assert!(!out.exists(), "计划阶段不动磁盘");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_named_file_is_used_as_given_and_only_for_one_input() {
        let dir = temp("file");
        let src = touch(&dir, &["a.png", "b.png"]);
        let target = Target::File(dir.join("out.jpg"));
        let one = plan_first(&src[..1], &target, None, Conflict::Rename).unwrap();
        assert_eq!(one.tasks[0].output, dir.join("out.jpg"));
        assert_eq!(one.tasks[0].format, Format::Jpeg, "格式取自文件名的扩展名");
        // 没带扩展名：补上
        let bare = plan_first(
            &src[..1],
            &Target::File(dir.join("bare")),
            Some(Format::Bmp),
            Conflict::Rename,
        )
        .unwrap();
        assert_eq!(bare.tasks[0].output, dir.join("bare.bmp"));
        // 两个输入写一个文件：不行
        let e = plan_first(&src, &target, None, Conflict::Rename).unwrap_err();
        assert!(e.contains("2 个输入"), "{e}");
        // 已存在：默认报错，覆盖照办，跳过就跳过
        fs::write(dir.join("out.jpg"), b"x").unwrap();
        let e = plan_first(&src[..1], &target, None, Conflict::Rename).unwrap_err();
        assert!(e.contains("已存在"), "{e}");
        let over = plan_first(&src[..1], &target, None, Conflict::Overwrite).unwrap();
        assert_eq!(over.tasks.len(), 1);
        let skip = plan_first(&src[..1], &target, None, Conflict::Skip).unwrap();
        assert_eq!((skip.tasks.len(), skip.skipped), (0, 1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_format_comes_from_the_flag_then_the_file_name_then_the_input() {
        let dir = temp("format");
        let src = touch(&dir, &["a.bmp", "b.cr2"]);
        let any = |t: &Target, f: Option<Format>, i: usize| {
            choose_format(f, t, &src[i]).map_err(|e| e.to_string())
        };
        let beside = Target::Beside;
        assert_eq!(any(&beside, None, 0), Ok(Format::Bmp));
        // 读得了写不出的格式：转成 PNG
        assert_eq!(any(&beside, None, 1), Ok(Format::Png));
        // 面板事先算“原格式”会存成什么，用的是同一条规矩
        assert_eq!(native_format(&src[0]), Format::Bmp);
        assert_eq!(native_format(&src[1]), Format::Png);
        assert_eq!(any(&beside, Some(Format::Jpeg), 0), Ok(Format::Jpeg));
        let file = Target::File(dir.join("x.png"));
        assert_eq!(any(&file, None, 0), Ok(Format::Png));
        assert_eq!(any(&file, Some(Format::Png), 0), Ok(Format::Png));
        assert!(any(&file, Some(Format::Jpeg), 0).is_err());
        // 输出是文件夹时扩展名不参与
        assert_eq!(any(&Target::Dir(dir.join("out")), None, 0), Ok(Format::Bmp));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archive_entries_keep_their_folders_and_cannot_escape() {
        let dir = temp("archive");
        let zip = dir.join("Pack 1.cbz");
        let src = vec![
            entry(&zip, "ch1/p01.png"),
            entry(&zip, "ch2/p01.png"),
            entry(&zip, "cover.jpg"),
            entry(&zip, "../../evil.png"),
            entry(&zip, "C:/abs/win.png"),
            entry(&zip, "x/CON.png"),
            entry(&zip, "we:ird?/na*me.png"),
        ];
        // “放在旁边”：压缩包旁边、与压缩包同名的文件夹里
        let beside =
            plan_first(&src, &Target::Beside, Some(Format::Jpeg), Conflict::Rename).unwrap();
        assert_eq!(
            outputs(&beside, &dir),
            [
                "Pack 1/ch1/p01.jpg",
                "Pack 1/ch2/p01.jpg",
                "Pack 1/cover.jpg",
                "Pack 1/evil.jpg",
                "Pack 1/C_/abs/win.jpg",
                "Pack 1/x/_CON.jpg",
                "Pack 1/we_ird_/na_me.jpg",
            ]
        );
        // 指定文件夹：直接保持条目的目录结构
        let out = dir.join("out");
        let into =
            plan_first(&src[..3], &Target::Dir(out.clone()), None, Conflict::Rename).unwrap();
        assert_eq!(
            outputs(&into, &out),
            ["ch1/p01.png", "ch2/p01.png", "cover.jpg"]
        );
        for t in beside.tasks.iter().chain(&into.tasks) {
            assert!(
                t.output.starts_with(&dir),
                "{} 跑到目标之外了",
                t.output.display()
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn safe_names_drop_forbidden_characters_and_device_names() {
        assert_eq!(safe_name("a:b*c?.png"), "a_b_c_.png");
        assert_eq!(safe_name("name. . "), "name");
        assert_eq!(safe_name("..."), "_");
        assert_eq!(safe_name(""), "_");
        assert_eq!(safe_name("nul"), "_nul");
        assert_eq!(safe_name("Com1.final"), "_Com1.final");
        assert_eq!(safe_name("console"), "console", "只有整个设备名才算");
        assert_eq!(safe_name("中文 名字"), "中文 名字");
        assert_eq!(safe_name("tab\there"), "tab_here");
    }

    #[test]
    fn entry_folders_are_cleaned_part_by_part() {
        assert_eq!(entry_dir("p.png"), PathBuf::new());
        assert_eq!(entry_dir("a/b/p.png"), PathBuf::from("a").join("b"));
        assert_eq!(entry_dir("/a//b/./p.png"), PathBuf::from("a").join("b"));
        assert_eq!(entry_dir("../../p.png"), PathBuf::new());
        assert_eq!(entry_dir("a/../b/p.png"), PathBuf::from("a").join("b"));
        assert_eq!(entry_dir("a:/p.png"), PathBuf::from("a_"));
    }

    #[test]
    fn path_keys_ignore_case_and_separator_style() {
        let a = key_of(Path::new("Some/Dir/File.PNG"));
        let b = key_of(Path::new("some\\dir\\file.png"));
        assert_eq!(a, b);
        assert_ne!(key_of(Path::new("a.png")), key_of(Path::new("b.png")));
        assert_eq!(key_of(Path::new("./a.png")), key_of(Path::new("a.png")));
    }

    fn pages(text: &str) -> Pages {
        Pages::parse(text).unwrap()
    }

    /// 选页转换：`counts` 是各输入的页数。
    fn plan_pages(
        sources: &[Source],
        text: &str,
        counts: &[Option<usize>],
        target: &Target,
        conflict: Conflict,
    ) -> Result<Planned, String> {
        plan(sources, &pages(text), counts, target, None, conflict)
    }

    fn page_of(task: &Task) -> Option<usize> {
        task.page
    }

    #[test]
    fn the_first_page_keeps_the_document_name_and_a_named_page_is_numbered() {
        let dir = temp("page-named");
        let book = vec![Source::file(dir.join("book.pdf"))];
        // 默认只转第一页：名字就是文档名，和选页之前一样
        let first = plan_pages(&book, "1", &[], &Target::Beside, Conflict::Rename).unwrap();
        assert_eq!(outputs(&first, &dir), ["book.png"]);
        assert_eq!(page_of(&first.tasks[0]), None);
        // 点名别的页：文档名-页码，页码不补零
        let third = plan_pages(&book, "3", &[], &Target::Beside, Conflict::Rename).unwrap();
        assert_eq!(outputs(&third, &dir), ["book-3.png"]);
        assert_eq!(page_of(&third.tasks[0]), Some(2));
        let twelfth = plan_pages(&book, "12", &[], &Target::Beside, Conflict::Rename).unwrap();
        assert_eq!(outputs(&twelfth, &dir), ["book-12.png"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn several_pages_are_several_numbered_tasks_padded_to_the_widest_number() {
        let dir = temp("page-many");
        let book = vec![Source::file(dir.join("book.pdf"))];
        let all = plan_pages(&book, "all", &[Some(12)], &Target::Beside, Conflict::Rename).unwrap();
        let names: Vec<String> = (1..=12).map(|n| format!("book-{n:02}.png")).collect();
        assert_eq!(outputs(&all, &dir), names);
        assert_eq!(
            all.tasks.iter().map(page_of).collect::<Vec<_>>(),
            (0..12).map(Some).collect::<Vec<_>>()
        );
        // 文档的大小只记一次
        let counted: Vec<bool> = all.tasks.iter().map(|t| t.counts_input).collect();
        assert_eq!(counted.iter().filter(|&&c| c).count(), 1);
        assert!(counted[0]);
        // 位数看选到的最大页码，不是文档的总页数
        let some = plan_pages(
            &book,
            "2-4",
            &[Some(500)],
            &Target::Beside,
            Conflict::Rename,
        );
        assert_eq!(
            outputs(&some.unwrap(), &dir),
            ["book-2.png", "book-3.png", "book-4.png"]
        );
        let from = plan_pages(
            &book,
            "98-",
            &[Some(101)],
            &Target::Beside,
            Conflict::Rename,
        );
        assert_eq!(
            outputs(&from.unwrap(), &dir),
            [
                "book-098.png",
                "book-099.png",
                "book-100.png",
                "book-101.png"
            ]
        );
        // 范围超出文档就取到最后一页
        let over = plan_pages(&book, "2-9", &[Some(3)], &Target::Beside, Conflict::Rename);
        assert_eq!(outputs(&over.unwrap(), &dir), ["book-2.png", "book-3.png"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_images_and_one_page_documents_stay_whole_in_a_mixed_batch() {
        let dir = temp("page-mixed");
        let src = touch(&dir, &["photo.png", "book.pdf", "memo.pdf", "scan.tif"]);
        let counts = [Some(1), Some(2), Some(1), None];
        let target = Target::Dir(dir.join("out"));
        let got = plan_pages(&src, "all", &counts, &target, Conflict::Rename).unwrap();
        // 数不出页数的（坏文件）转它最靠前的一页，让转换时说明原因
        assert_eq!(
            outputs(&got, &dir.join("out")),
            [
                "photo.png",
                "book-1.png",
                "book-2.png",
                "memo.png",
                "scan.tif"
            ]
        );
        let pages: Vec<Option<usize>> = got.tasks.iter().map(page_of).collect();
        assert_eq!(pages, [None, Some(0), Some(1), None, None]);
        // 每个文档各自记一次大小
        let counted: Vec<bool> = got.tasks.iter().map(|t| t.counts_input).collect();
        assert_eq!(counted, [true, true, false, true, true]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_document_that_cannot_be_counted_is_tried_at_its_first_wanted_page() {
        let dir = temp("page-uncounted");
        let book = vec![Source::file(dir.join("book.pdf"))];
        let got = plan_pages(&book, "4-6", &[None], &Target::Beside, Conflict::Rename).unwrap();
        assert_eq!(outputs(&got, &dir), ["book-4.png"]);
        assert_eq!(page_of(&got.tasks[0]), Some(3));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn named_pages_beyond_the_end_stay_in_the_plan_so_they_fail_with_a_reason() {
        let dir = temp("page-beyond");
        let book = vec![Source::file(dir.join("book.pdf"))];
        let got = plan_pages(&book, "1,5", &[Some(3)], &Target::Beside, Conflict::Rename);
        let got = got.unwrap();
        assert_eq!(outputs(&got, &dir), ["book-1.png", "book-5.png"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pages_of_different_documents_never_collide() {
        let dir = temp("page-docs");
        let src = touch(&dir, &["a.pdf", "a.tif", "b.pdf"]);
        let counts = [Some(2), Some(2), Some(3)];
        let target = Target::Dir(dir.join("out"));
        let png = Some(Format::Png);
        let got = plan(&src, &pages("all"), &counts, &target, png, Conflict::Rename).unwrap();
        // a.pdf 与 a.tif 转成同一个名字：后到的改名
        assert_eq!(
            outputs(&got, &dir.join("out")),
            [
                "a-1.png",
                "a-2.png",
                "a-1 (2).png",
                "a-2 (2).png",
                "b-1.png",
                "b-2.png",
                "b-3.png"
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pages_that_exist_are_renamed_or_skipped_one_by_one() {
        let dir = temp("page-exist");
        let book = touch(&dir, &["book.pdf"]);
        fs::write(dir.join("book-2.png"), b"done before").unwrap();
        let counts = [Some(3)];
        let renamed = plan_pages(&book, "all", &counts, &Target::Beside, Conflict::Rename);
        assert_eq!(
            outputs(&renamed.unwrap(), &dir),
            ["book-1.png", "book-2 (2).png", "book-3.png"]
        );
        let skipped = plan_pages(&book, "all", &counts, &Target::Beside, Conflict::Skip).unwrap();
        assert_eq!(outputs(&skipped, &dir), ["book-1.png", "book-3.png"]);
        assert_eq!(skipped.skipped, 1);
        // 第一页的输出已经在了：文档的大小改记在转出来的第一个上
        let first_exists = touch(&dir, &["memo.pdf"]);
        fs::write(dir.join("memo-1.png"), b"done before").unwrap();
        let memo = plan_pages(
            &first_exists,
            "all",
            &[Some(2)],
            &Target::Beside,
            Conflict::Skip,
        );
        let memo = memo.unwrap();
        assert_eq!(outputs(&memo, &dir), ["memo-2.png"]);
        assert!(memo.tasks[0].counts_input);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_single_output_file_takes_one_page_only() {
        let dir = temp("page-file");
        let book = touch(&dir, &["book.pdf"]);
        let target = Target::File(dir.join("page.png"));
        let one = plan_pages(&book, "3", &[], &target, Conflict::Rename).unwrap();
        assert_eq!(one.tasks[0].output, dir.join("page.png"));
        assert_eq!(page_of(&one.tasks[0]), Some(2));
        let why = plan_pages(&book, "all", &[Some(3)], &target, Conflict::Rename).unwrap_err();
        assert!(why.contains("3 页") && why.contains("单个文件"), "{why}");
        // 选了好几页，文档却只有一页：就是一个输出，写进指定的文件
        let single = plan_pages(&book, "all", &[Some(1)], &target, Conflict::Rename).unwrap();
        assert_eq!(single.tasks.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pages_in_archives_are_numbered_inside_their_folders() {
        let dir = temp("page-archive");
        let zip = dir.join("Pack.zip");
        let src = vec![entry(&zip, "docs/book.pdf"), entry(&zip, "cover.png")];
        let counts = [Some(2), Some(1)];
        let got = plan_pages(&src, "all", &counts, &Target::Beside, Conflict::Rename).unwrap();
        assert_eq!(
            outputs(&got, &dir),
            [
                "Pack/docs/book-1.png",
                "Pack/docs/book-2.png",
                "Pack/cover.png"
            ]
        );
        let into = Target::Dir(dir.join("out"));
        let got = plan_pages(&src[..1], "2", &[], &into, Conflict::Rename).unwrap();
        assert_eq!(outputs(&got, &dir.join("out")), ["docs/book-2.png"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn asking_for_a_crazy_number_of_pages_is_refused() {
        let dir = temp("page-crazy");
        let book = vec![Source::file(dir.join("book.pdf"))];
        let why = plan_pages(
            &book,
            "all",
            &[Some(MAX_TASKS + 1)],
            &Target::Beside,
            Conflict::Rename,
        )
        .unwrap_err();
        assert!(why.contains("页太多"), "{why}");
        // 正好是上限的放行（覆盖模式不必一个个问磁盘，快）
        let all = [Some(MAX_TASKS)];
        let fits = plan_pages(&book, "all", &all, &Target::Beside, Conflict::Overwrite);
        assert_eq!(fits.unwrap().tasks.len(), MAX_TASKS);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_cannot_be_planned_is_explained_in_english_when_asked_to() {
        let dir = temp("english");
        let src = touch(&dir, &["a.png", "b.png"]);
        let book = touch(&dir, &["book.pdf"]);
        let file = Target::File(dir.join("out.jpg"));
        with_lang(Lang::En, || {
            // 两个输入写一个文件
            assert_eq!(
                plan_first(&src, &file, None, Conflict::Rename).unwrap_err(),
                "The output is a single file, so 2 inputs cannot be converted at once \
                 (end the output folder with /)"
            );
            // 输出文件已经在了
            fs::write(dir.join("out.jpg"), b"x").unwrap();
            let exists = plan_first(&src[..1], &file, None, Conflict::Rename).unwrap_err();
            assert!(exists.contains("out.jpg"), "{exists}");
            assert!(
                exists.ends_with(" already exists (add --overwrite to overwrite it)"),
                "{exists}"
            );
            // -f 与 -o 的扩展名对不上
            assert_eq!(
                plan_first(&src[..1], &file, Some(Format::Png), Conflict::Rename).unwrap_err(),
                "-f does not match the extension of the -o file"
            );
            // 一个文件装不下好几页
            let several = plan_pages(
                &book,
                "all",
                &[Some(3)],
                &Target::File(dir.join("page.png")),
                Conflict::Rename,
            )
            .unwrap_err();
            assert_eq!(
                several,
                "The output is a single file, so 3 pages cannot be converted at once \
                 (end the output folder with /)"
            );
            // 页数多得离谱
            let crazy = plan_pages(
                &book,
                "all",
                &[Some(MAX_TASKS + 1)],
                &Target::Beside,
                Conflict::Rename,
            )
            .unwrap_err();
            assert_eq!(
                crazy,
                format!(
                    "Too many pages to convert (more than {MAX_TASKS}); \
                     please convert them in several runs"
                )
            );
        });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_task_decodes_its_page_of_the_document() {
        let book = Source::file("dir/book.pdf");
        let whole = Task {
            source: book.clone(),
            page: None,
            output: PathBuf::from("o.png"),
            format: Format::Png,
            counts_input: true,
        };
        assert_eq!(whole.input(), book);
        let third = Task {
            page: Some(2),
            ..whole.clone()
        };
        assert_eq!(third.input(), book.page(2));
        let first = Task {
            page: Some(0),
            ..whole
        };
        // 连第一页也只取这一页，不载入整个文档（看图时第一页才是文档自己）
        assert_eq!(first.input(), book.only_page(0));
        assert_ne!(first.input(), book);
        assert_eq!(first.input().page_index(), 0);
        assert_eq!(first.input().document(), &book);
    }
}
