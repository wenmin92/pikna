//! 批量转换的计划：每个输入转成什么格式、写到哪里。
//!
//! 名字在动手之前一次排完（单线程、结果确定），之后各线程只管写自己的文件，不会撞名：
//!
//! - 输出绝不会盖掉不该盖的东西：重名就改成 `名字 (2).扩展名`；
//! - 同一批里两个输入转出同一个名字（`a.png` 与 `a.jpg` 都转成 JPEG），后到的改名，覆盖模式下也一样；
//! - 覆盖模式只盖磁盘上已有的“别人的”文件，不会盖掉这一批里还没读的输入；
//! - 比较路径不分大小写（Windows 与默认的 macOS 文件系统本来就不分；Linux 上多改个名也无妨）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::encode::Format;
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

/// 一件要做的事：把 `source` 转成 `format`，写到 `output`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub source: Source,
    pub output: PathBuf,
    pub format: Format,
}

/// 排好的计划。
#[derive(Debug, PartialEq, Eq)]
pub struct Planned {
    pub tasks: Vec<Task>,
    /// 因为输出已存在而跳过的输入个数（只有 [`Conflict::Skip`] 会跳过）。
    pub skipped: usize,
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
            return Err("-f 与 -o 文件的扩展名不一致".into());
        }
    }
    Ok(explicit
        .or(from_file)
        .or_else(|| source.ext().and_then(|e| Format::from_ext(&e)))
        .unwrap_or(Format::Png))
}

/// 排计划。`format` 为 `None` 时各个输入沿用自己的格式（写不出的改成 PNG）。
pub fn plan(
    sources: &[Source],
    target: &Target,
    format: Option<Format>,
    conflict: Conflict,
) -> Result<Planned, String> {
    if matches!(target, Target::File(_)) && sources.len() > 1 {
        return Err(format!(
            "输出指定成了单个文件，不能同时转换 {} 个输入（输出文件夹请以 / 结尾）",
            sources.len()
        ));
    }
    let mut names = Names::new(sources, conflict);
    let mut tasks = Vec::with_capacity(sources.len());
    let mut skipped = 0;
    for source in sources {
        let format = choose_format(format, target, source)?;
        match names.allocate(source, target, format)? {
            Some(output) => tasks.push(Task {
                source: source.clone(),
                output,
                format,
            }),
            None => skipped += 1,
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
    fn allocate(
        &mut self,
        source: &Source,
        target: &Target,
        format: Format,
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
        // 文档的某一页的主名是“文档名-页码”，见 `Source::stem`
        let stem = match source.document() {
            Source::File(_) | Source::Pasted(_) | Source::Page { .. } => source.stem(),
            Source::Entry { .. } => safe_name(&source.stem()),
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
                    return Err(format!(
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
        let got = plan(&src, &Target::Beside, Some(Format::Jpeg), Conflict::Rename).unwrap();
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
        let got = plan(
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
        let got = plan(&src, &Target::Beside, Some(Format::Jpeg), Conflict::Skip).unwrap();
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
            let got = plan(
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
        let got = plan(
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
        let one = plan(&src[..1], &target, None, Conflict::Rename).unwrap();
        assert_eq!(one.tasks[0].output, dir.join("out.jpg"));
        assert_eq!(one.tasks[0].format, Format::Jpeg, "格式取自文件名的扩展名");
        // 没带扩展名：补上
        let bare = plan(
            &src[..1],
            &Target::File(dir.join("bare")),
            Some(Format::Bmp),
            Conflict::Rename,
        )
        .unwrap();
        assert_eq!(bare.tasks[0].output, dir.join("bare.bmp"));
        // 两个输入写一个文件：不行
        let e = plan(&src, &target, None, Conflict::Rename).unwrap_err();
        assert!(e.contains("2 个输入"), "{e}");
        // 已存在：默认报错，覆盖照办，跳过就跳过
        fs::write(dir.join("out.jpg"), b"x").unwrap();
        let e = plan(&src[..1], &target, None, Conflict::Rename).unwrap_err();
        assert!(e.contains("已存在"), "{e}");
        let over = plan(&src[..1], &target, None, Conflict::Overwrite).unwrap();
        assert_eq!(over.tasks.len(), 1);
        let skip = plan(&src[..1], &target, None, Conflict::Skip).unwrap();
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
        let beside = plan(&src, &Target::Beside, Some(Format::Jpeg), Conflict::Rename).unwrap();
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
        let into = plan(&src[..3], &Target::Dir(out.clone()), None, Conflict::Rename).unwrap();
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
}
