//! 把文件放进回收站（Windows 的回收站、Linux 的回收站、macOS 的废纸篓）。
//!
//! 两处要用：用户删除当前文件；覆盖保存之前给旧文件留后路。各平台的做法：
//!
//! - Windows：`SHFileOperationW` 删除并允许撤销（即放进回收站）。
//! - Linux：照 freedesktop.org 的回收站规范自己做——文件在家目录所在的文件系统上就挪进
//!   `$XDG_DATA_HOME/Trash`，在别的文件系统（外接磁盘）上就挪进那块盘根目录下的
//!   `.Trash-<uid>`；文件管理器都认这两处，在里面能看到、能还原。
//! - macOS：请 Finder 删除（`osascript`）。没有人在 Mac 上验证过。

use std::io;
use std::path::Path;

use crate::i18n::{n_, tr, tr_fmt, Msg};

/// 放不进回收站的原因。
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// 这个位置用不了回收站（例如只读的外接磁盘、网络共享）。文件原封不动。
    /// 只有 Linux 会出现：Windows 回收不了时系统自己会问要不要永久删除（见 [`Failure::Declined`]），
    /// macOS 上 Finder 会自己处理。
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Unavailable,
    /// 回收不了、系统问要不要永久删除，用户选了“不”。文件原封不动。只有 Windows 会出现。
    #[cfg_attr(not(windows), allow(dead_code))]
    Declined,
    /// 其他原因（没有权限、文件被占用、已经不存在……），附一句说明。
    Failed(String),
}

/// 用户删除一个文件：放进回收站。Windows 上回收不了、只能永久删除时，系统会自己问一声
/// （`owner` 是主窗口的句柄，好让提问挂在它上面；其他平台忽略）。
pub fn delete(path: &Path, owner: usize) -> Result<(), Failure> {
    imp::to_trash(path, owner, true)
}

/// 回收站这个地方在各系统上叫什么。
const BIN: Msg = if cfg!(target_os = "macos") {
    n_("废纸篓")
} else {
    n_("回收站")
};

/// 覆盖旧文件之前给它留后路，供 [`crate::encode::write_file_with`] 在顶替之前调用。
/// 不弹任何提问（批量覆盖时不能一张问一次）；没有回收站的位置照常覆盖——
/// 用户已经答应过覆盖了——别的原因放不进去（没有权限、被占用）就别覆盖，免得旧内容丢了没有后路。
pub fn before_overwrite(old: &Path) -> io::Result<()> {
    keep_old(imp::to_trash(old, 0, false), true)
}

/// 覆盖保存（不经保存对话框，用户没有点过“替换”）之前给旧文件留后路。与 [`before_overwrite`]
/// 不同，这一回用户没有答应过覆盖，所以不能悄悄丢了旧内容：Windows 上放不进回收站时
/// 由系统问一声“要不要永久删除”（`owner` 是主窗口的句柄，提问挂在它上面），选“否”就不覆盖；
/// Linux 上没有回收站的位置（只读的外接盘、网络共享）直接不覆盖。
pub fn before_overwrite_safely(old: &Path, owner: usize) -> io::Result<()> {
    keep_old(imp::to_trash(old, owner, true), false)
}

/// 把“旧文件放进回收站”的结果读成覆盖能不能继续。`lenient` 时，没有回收站的位置当作没事。
fn keep_old(result: Result<(), Failure>, lenient: bool) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(Failure::Unavailable) if lenient => Ok(()),
        Err(Failure::Unavailable) => Err(io::Error::other(tr_fmt!(
            "这个位置没有{BIN}，覆盖了旧文件就找不回来，请用“另存为”",
            BIN = BIN
        ))),
        Err(Failure::Declined) => Err(io::Error::other(tr("已取消"))),
        Err(Failure::Failed(why)) => Err(io::Error::other(tr_fmt!(
            "无法把旧文件放进{BIN}：{why}",
            BIN = BIN,
            why = why
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::has_cjk;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn overwriting_without_a_bin_goes_ahead_only_when_the_user_already_agreed() {
        // 保存对话框里点过“替换”：没有回收站也照常覆盖
        assert!(keep_old(Err(Failure::Unavailable), true).is_ok());
        // 覆盖保存没问过用户：没有回收站就不覆盖，免得旧内容丢了没有后路，并指向“另存为”
        let why = keep_old(Err(Failure::Unavailable), false)
            .unwrap_err()
            .to_string();
        assert!(why.contains(BIN.zh()) && why.contains("另存为"), "{why}");
    }

    #[test]
    fn whatever_else_goes_wrong_the_old_file_stays_where_it_is() {
        for lenient in [true, false] {
            assert!(keep_old(Ok(()), lenient).is_ok());
            let declined = keep_old(Err(Failure::Declined), lenient).unwrap_err();
            assert_eq!(declined.to_string(), "已取消");
            let failed = keep_old(Err(Failure::Failed("没有权限".into())), lenient)
                .unwrap_err()
                .to_string();
            assert!(
                failed.contains(BIN.zh()) && failed.contains("没有权限"),
                "{failed}"
            );
        }
    }

    #[test]
    fn in_english_the_bin_has_its_english_name_and_the_advice_reads_in_english() {
        with_lang(Lang::En, || {
            let bin = BIN.tr();
            assert!(bin == "Recycle Bin" || bin == "Trash", "{bin}");
            let why = keep_old(Err(Failure::Unavailable), false)
                .unwrap_err()
                .to_string();
            assert!(why.contains(bin) && why.contains("“Save as”"), "{why}");
            let declined = keep_old(Err(Failure::Declined), true).unwrap_err();
            assert_eq!(declined.to_string(), "Canceled");
            let failed = keep_old(Err(Failure::Failed("No permission".into())), false)
                .unwrap_err()
                .to_string();
            assert_eq!(
                failed,
                format!("Can’t move the old file to the {bin}: No permission")
            );
            assert!(!has_cjk(&why) && !has_cjk(&failed), "{why}｜{failed}");
        });
    }
}

#[cfg(windows)]
use self::windows as imp;

#[cfg(windows)]
mod windows {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW,
    };

    use super::Failure;
    use crate::i18n::{tr, tr_fmt};

    pub fn to_trash(path: &Path, owner: usize, ask: bool) -> Result<(), Failure> {
        // pFrom 是以两个 0 结尾的路径列表：一个路径后面跟两个 0
        let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
        from.extend([0, 0]);
        // 允许撤销 = 进回收站；不弹“确定放进回收站吗”、进度与出错的界面；
        // WANTNUKEWARNING 让“回收不了、只能永久删除”（路径太长、驱动器没有回收站）时仍然问一声
        let mut flags = FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT;
        if ask {
            flags |= FOF_WANTNUKEWARNING;
        }
        // SAFETY: 全零的 SHFILEOPSTRUCTW 是合法初值；pFrom 指向本函数内存活到调用结束的缓冲区，
        // 以两个 0 结尾；pTo、标题与名称映射留空。
        let (code, aborted) = unsafe {
            let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
            op.hwnd = owner as _;
            op.wFunc = FO_DELETE;
            op.pFrom = from.as_ptr();
            op.fFlags = flags as u16;
            let code = SHFileOperationW(&mut op);
            (code, op.fAnyOperationsAborted != 0)
        };
        match (code, aborted) {
            (_, true) => Err(Failure::Declined),
            (0, false) => Ok(()),
            (code, false) => Err(Failure::Failed(describe(code))),
        }
    }

    /// `SHFileOperation` 的返回值（旧的 DE_* 码与 Win32 错误码混在一起）读成一句话。
    pub(super) fn describe(code: i32) -> String {
        match code {
            // ERROR_FILE_NOT_FOUND、ERROR_PATH_NOT_FOUND、DE_INVALIDFILES、DE_FILENAMETOOLONG
            // 与“路径无效”的未知错误
            0x2 | 0x3 | 0x7C | 0x402 => tr("找不到这个文件").to_string(),
            // ERROR_ACCESS_DENIED、DE_ACCESSDENIEDSRC
            0x5 | 0x78 => tr("没有权限").to_string(),
            // ERROR_SHARING_VIOLATION、ERROR_LOCK_VIOLATION
            0x20 | 0x21 => tr("文件正被其他程序使用").to_string(),
            other => tr_fmt!("系统错误 0x{other}", other = format!("{:X}", other)),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::i18n::{with_lang, Lang};

        #[test]
        fn a_missing_file_is_a_readable_failure_and_nothing_else_happens() {
            let path =
                std::env::temp_dir().join(format!("pikna-trash-missing-{}", std::process::id()));
            match to_trash(&path, 0, false) {
                Err(Failure::Failed(why)) => assert!(!why.is_empty()),
                other => panic!("找不到的文件应当报失败：{other:?}"),
            }
        }

        #[test]
        fn known_codes_read_as_plain_chinese_and_unknown_ones_show_the_number() {
            assert_eq!(describe(0x7C), "找不到这个文件");
            assert_eq!(describe(0x78), "没有权限");
            assert_eq!(describe(0x20), "文件正被其他程序使用");
            assert_eq!(describe(0x1234), "系统错误 0x1234");
        }

        #[test]
        fn in_english_the_known_codes_read_as_plain_english_too() {
            with_lang(Lang::En, || {
                assert_eq!(describe(0x7C), "File not found");
                assert_eq!(describe(0x78), "No permission");
                assert_eq!(describe(0x20), "The file is in use by another program");
                assert_eq!(describe(0x1234), "System error 0x1234");
            });
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
use self::xdg as imp;

#[cfg(all(unix, not(target_os = "macos")))]
mod xdg {
    use std::fs::{self, OpenOptions};
    use std::io::{self, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::{Path, PathBuf};

    use super::Failure;
    use crate::i18n::{reason, tr};
    use crate::platform::reveal::file_uri;

    pub fn to_trash(path: &Path, _owner: usize, _ask: bool) -> Result<(), Failure> {
        let path = std::path::absolute(path).map_err(|e| Failure::Failed(reason::io_error(&e)))?;
        let home = data_home().map(|d| d.join("Trash"));
        match home {
            // 先试家目录的回收站：同一个文件系统上，挪一下就行
            Some(root) => match trash_into(&path, &root, &path) {
                Err(Trouble::OtherDevice) => by_topdir(&path),
                other => other.map_err(Trouble::into_failure),
            },
            None => by_topdir(&path),
        }
    }

    /// 文件在别的文件系统上：放进那块盘根目录下的 `.Trash-<uid>`，记录里的路径相对盘根目录。
    fn by_topdir(path: &Path) -> Result<(), Failure> {
        let top = topdir(path).map_err(|_| Failure::Unavailable)?;
        // SAFETY: getuid 没有参数，也不会失败。
        let uid = unsafe { libc::getuid() };
        let root = top.join(format!(".Trash-{uid}"));
        let recorded = path.strip_prefix(&top).unwrap_or(path);
        trash_into(path, &root, recorded).map_err(|trouble| match trouble {
            // 盘根目录不能写（只读的盘）、又跨设备：这里就是没有回收站
            Trouble::OtherDevice | Trouble::NoRoot => Failure::Unavailable,
            Trouble::Failed(why) => Failure::Failed(why),
        })
    }

    /// 放进回收站时遇到的情况。
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Trouble {
        /// 文件与这个回收站不在同一个文件系统上，挪不过去。
        OtherDevice,
        /// 回收站目录建不出来。
        NoRoot,
        Failed(String),
    }

    impl Trouble {
        fn into_failure(self) -> Failure {
            match self {
                Trouble::OtherDevice | Trouble::NoRoot => Failure::Unavailable,
                Trouble::Failed(why) => Failure::Failed(why),
            }
        }
    }

    /// `$XDG_DATA_HOME`（要是绝对路径），没有就是 `~/.local/share`。
    fn data_home() -> Option<PathBuf> {
        let absolute = |v: std::ffi::OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
        std::env::var_os("XDG_DATA_HOME")
            .and_then(absolute)
            .or_else(|| {
                std::env::var_os("HOME")
                    .and_then(absolute)
                    .map(|home| home.join(".local").join("share"))
            })
    }

    /// `path` 所在文件系统的根（挂载点）：一路往上走，到设备号变了为止。
    pub(super) fn topdir(path: &Path) -> io::Result<PathBuf> {
        let mut top = path.parent().unwrap_or(path).to_path_buf();
        let dev = fs::metadata(&top)?.dev();
        while let Some(up) = top.parent() {
            if fs::metadata(up)?.dev() != dev {
                break;
            }
            top = up.to_path_buf();
        }
        Ok(top)
    }

    /// 回收站里这一刻的本地时间，规范要求的写法：`2026-11-21T16:30:00`（没有时区）。
    fn local_timestamp() -> String {
        // SAFETY: time 与 localtime_r 都按标准用法调用；tm 是本函数里的局部变量，全零是合法初值。
        let tm = unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return "1970-01-01T00:00:00".to_string();
            }
            tm
        };
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }

    /// `.trashinfo` 的内容：原路径（百分号编码）与删除时间。
    pub(super) fn trashinfo(recorded: &Path, date: &str) -> String {
        let encoded = file_uri(recorded);
        let encoded = encoded.strip_prefix("file://").unwrap_or(&encoded);
        // 相对路径（盘根目录下的回收站）编码出来没有开头的 `/`，file_uri 只给绝对路径加了
        format!("[Trash Info]\nPath={encoded}\nDeletionDate={date}\n")
    }

    /// 把 `path` 挪进 `root`（一个回收站目录，下面是 `files` 与 `info`），记录里写 `recorded`。
    pub(super) fn trash_into(path: &Path, root: &Path, recorded: &Path) -> Result<(), Trouble> {
        let name = path
            .file_name()
            .ok_or_else(|| Trouble::Failed(tr("没有文件名").to_string()))?
            .to_string_lossy()
            .into_owned();
        // 文件不在了就别建一堆目录
        fs::symlink_metadata(path).map_err(|e| Trouble::Failed(plain(&e)))?;
        let (files, info) = (root.join("files"), root.join("info"));
        for dir in [&files, &info] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(|_| Trouble::NoRoot)?;
        }
        let date = local_timestamp();
        for n in 1.. {
            let unique = if n == 1 {
                name.clone()
            } else {
                format!("{name}.{n}")
            };
            let target = files.join(&unique);
            if target.symlink_metadata().is_ok() {
                continue;
            }
            // 先用独占创建占住 `.trashinfo`：同一时刻有别的程序也在往回收站里放同名文件也不会撞车
            let record = info.join(format!("{unique}.trashinfo"));
            let mut f = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&record)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Trouble::Failed(plain(&e))),
            };
            let written = f.write_all(trashinfo(recorded, &date).as_bytes());
            drop(f);
            let moved = written.and_then(|()| fs::rename(path, &target));
            return match moved {
                Ok(()) => Ok(()),
                Err(e) => {
                    let _ = fs::remove_file(&record);
                    Err(if e.kind() == io::ErrorKind::CrossesDevices {
                        Trouble::OtherDevice
                    } else {
                        Trouble::Failed(plain(&e))
                    })
                }
            };
        }
        unreachable!("总能找到没用过的名字")
    }

    /// 系统错误读成一句话。
    fn plain(e: &io::Error) -> String {
        match e.kind() {
            io::ErrorKind::NotFound => tr("找不到这个文件").to_string(),
            io::ErrorKind::PermissionDenied => tr("没有权限").to_string(),
            _ => reason::io_error(e),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 一个干净的临时目录。
        fn temp(tag: &str) -> PathBuf {
            let dir =
                std::env::temp_dir().join(format!("pikna-trash-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        }

        /// 时间戳长得像 `2026-11-21T16:30:00`。
        fn looks_like_a_timestamp(s: &str) -> bool {
            let b = s.as_bytes();
            b.len() == 19
                && b.iter().enumerate().all(|(i, &c)| match i {
                    4 | 7 => c == b'-',
                    10 => c == b'T',
                    13 | 16 => c == b':',
                    _ => c.is_ascii_digit(),
                })
        }

        #[test]
        fn a_file_moves_into_the_trash_with_a_record_of_where_it_came_from() {
            let dir = temp("basic");
            let file = dir.join("My Photo (1).png");
            fs::write(&file, b"pixels").unwrap();
            let root = dir.join("Trash");
            trash_into(&file, &root, &file).unwrap();
            assert!(!file.exists(), "原文件要消失");
            assert_eq!(
                fs::read(root.join("files").join("My Photo (1).png")).unwrap(),
                b"pixels"
            );
            let info =
                fs::read_to_string(root.join("info").join("My Photo (1).png.trashinfo")).unwrap();
            let mut lines = info.lines();
            assert_eq!(lines.next(), Some("[Trash Info]"));
            let path_line = lines.next().unwrap();
            assert!(
                path_line.starts_with("Path=/") && path_line.ends_with("/My%20Photo%20%281%29.png"),
                "{path_line}"
            );
            let date = lines.next().unwrap().strip_prefix("DeletionDate=").unwrap();
            assert!(looks_like_a_timestamp(date), "{date}");
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn the_trash_directories_are_private() {
            let dir = temp("mode");
            let file = dir.join("a.png");
            fs::write(&file, b"x").unwrap();
            let root = dir.join("Trash");
            trash_into(&file, &root, &file).unwrap();
            for sub in ["files", "info"] {
                let mode = fs::metadata(root.join(sub)).unwrap().mode() & 0o777;
                assert_eq!(mode, 0o700, "{sub}");
            }
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn same_names_never_overwrite_each_other_in_the_trash() {
            let dir = temp("same");
            let root = dir.join("Trash");
            for (i, sub) in ["x", "y", "z"].iter().enumerate() {
                let folder = dir.join(sub);
                fs::create_dir_all(&folder).unwrap();
                let file = folder.join("a.png");
                fs::write(&file, [i as u8]).unwrap();
                trash_into(&file, &root, &file).unwrap();
            }
            assert_eq!(fs::read(root.join("files/a.png")).unwrap(), [0]);
            assert_eq!(fs::read(root.join("files/a.png.2")).unwrap(), [1]);
            assert_eq!(fs::read(root.join("files/a.png.3")).unwrap(), [2]);
            for name in ["a.png", "a.png.2", "a.png.3"] {
                assert!(root
                    .join("info")
                    .join(format!("{name}.trashinfo"))
                    .is_file());
            }
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn names_already_taken_in_files_or_info_are_skipped() {
            let dir = temp("taken");
            let root = dir.join("Trash");
            fs::create_dir_all(root.join("files")).unwrap();
            fs::create_dir_all(root.join("info")).unwrap();
            // 一个只有 files、一个只有 info：都不能占用
            fs::write(root.join("files/a.png"), b"old").unwrap();
            fs::write(root.join("info/a.png.2.trashinfo"), b"old").unwrap();
            let file = dir.join("a.png");
            fs::write(&file, b"new").unwrap();
            trash_into(&file, &root, &file).unwrap();
            assert_eq!(fs::read(root.join("files/a.png")).unwrap(), b"old");
            assert_eq!(fs::read(root.join("files/a.png.3")).unwrap(), b"new");
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_missing_file_fails_without_creating_the_trash() {
            let dir = temp("missing");
            let root = dir.join("Trash");
            let err = trash_into(&dir.join("nope.png"), &root, &dir).unwrap_err();
            assert_eq!(err, Trouble::Failed("找不到这个文件".to_string()));
            assert!(!root.exists());
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn a_symlink_is_trashed_itself_not_what_it_points_to() {
            let dir = temp("link");
            let target = dir.join("real.png");
            fs::write(&target, b"real").unwrap();
            let link = dir.join("link.png");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            let root = dir.join("Trash");
            trash_into(&link, &root, &link).unwrap();
            assert!(link.symlink_metadata().is_err());
            assert_eq!(fs::read(&target).unwrap(), b"real", "链接指向的文件不动");
            assert!(root.join("files/link.png").symlink_metadata().is_ok());
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn records_under_a_top_directory_trash_use_relative_paths() {
            let text = trashinfo(Path::new("photos/图 1.png"), "2026-01-02T03:04:05");
            assert_eq!(
                text,
                "[Trash Info]\nPath=photos/%E5%9B%BE%201.png\nDeletionDate=2026-01-02T03:04:05\n"
            );
        }

        #[test]
        fn topdir_is_an_ancestor_on_the_same_filesystem() {
            let dir = temp("top");
            let file = dir.join("deep").join("er").join("a.png");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let top = topdir(&file).unwrap();
            assert!(file.starts_with(&top));
            let dev = |p: &Path| fs::metadata(p).unwrap().dev();
            assert_eq!(dev(&top), dev(file.parent().unwrap()));
            if let Some(up) = top.parent() {
                assert_ne!(dev(up), dev(&top), "再往上就是另一个文件系统了");
            }
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn another_filesystem_cannot_be_renamed_into_and_is_reported_as_such() {
            // /dev/shm 通常是内存盘，与临时目录不在同一个文件系统上；不是的话（容器里常见）跳过
            let shm = Path::new("/dev/shm");
            let dir = temp("xdev");
            let same = |a: &Path, b: &Path| {
                fs::metadata(a).unwrap().dev() == fs::metadata(b).unwrap().dev()
            };
            if !shm.is_dir() || same(shm, &dir) {
                return;
            }
            let file = shm.join(format!("pikna-trash-xdev-{}.png", std::process::id()));
            fs::write(&file, b"x").unwrap();
            let err = trash_into(&file, &dir.join("Trash"), &file).unwrap_err();
            assert_eq!(err, Trouble::OtherDevice);
            assert!(file.exists(), "挪不过去时原文件不动");
            let leftovers = fs::read_dir(dir.join("Trash/info")).unwrap().count();
            assert_eq!(leftovers, 0, "不留下半截的记录");
            let _ = fs::remove_file(&file);
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(target_os = "macos")]
use self::mac as imp;

#[cfg(target_os = "macos")]
mod mac {
    use std::path::Path;
    use std::process::{Command, Stdio};

    use super::Failure;
    use crate::i18n::{reason, tr, tr_fmt};

    pub fn to_trash(path: &Path, _owner: usize, _ask: bool) -> Result<(), Failure> {
        let path = std::path::absolute(path).map_err(|e| Failure::Failed(reason::io_error(&e)))?;
        let output = Command::new("osascript")
            .arg("-e")
            .arg(script(&path))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| Failure::Failed(tr_fmt!("无法启动 osascript：{e}", e = e)))?;
        if output.status.success() {
            return Ok(());
        }
        let why = String::from_utf8_lossy(&output.stderr);
        Err(Failure::Failed(
            why.lines()
                .next()
                .unwrap_or(tr("Finder 没有照办"))
                .to_string(),
        ))
    }

    /// 让 Finder 把文件放进废纸篓的 AppleScript；路径里的反斜杠与双引号要转义。
    fn script(path: &Path) -> String {
        let quoted = path
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        format!("tell application \"Finder\" to delete POSIX file \"{quoted}\"")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_script_escapes_quotes_and_backslashes_in_the_path() {
            assert_eq!(
                script(Path::new("/Users/me/a \"b\" \\c.png")),
                "tell application \"Finder\" to delete POSIX file \"/Users/me/a \\\"b\\\" \\\\c.png\""
            );
        }
    }
}
