//! 把文件放进回收站（Windows 的回收站、Linux 的回收站、macOS 的废纸篓），以及从回收站还原。
//!
//! 三处要用：用户删除文件（删除时记住下落，供撤销删除）；覆盖保存之前给旧文件留后路；
//! 撤销删除时照记住的下落挪回去。各平台的做法：
//!
//! - Windows：`ITransferSource::RecycleItem` 把文件放进回收站，返回值就是它在回收站里的
//!   新位置；还原用 `IFileOperation::MoveItem` 挪回原位。回收不了的位置（网络共享、太大的
//!   文件）删除直接失败——文件原封不动——与 Linux 一致，而不是问一声就永久删除。
//! - Linux：照 freedesktop.org 的回收站规范自己做——文件在家目录所在的文件系统上就挪进
//!   `$XDG_DATA_HOME/Trash`，在别的文件系统（外接磁盘）上就挪进那块盘根目录下的
//!   `.Trash-<uid>`；还原是同一套操作倒过来。文件管理器都认这两处，在里面能看到、能还原。
//! - macOS：`trashItemAtURL:resultingItemURL:`（osascript + JXA 的 ObjC bridge）放进废纸篓，
//!   输出参数就是下落；还原用 `moveItemAtURL:`。没有人在 Mac 上验证过。

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use crate::i18n::{tr, tr_fmt, Lang};

/// 放不进回收站的原因。
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// 这个位置用不了回收站（例如只读的外接磁盘、网络共享）。文件原封不动。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Unavailable,
    /// 其他原因（没有权限、文件被占用、已经不存在……），附一句说明。
    Failed(String),
}

/// The bin's name in the current language on this platform: macOS calls it 废纸篓/Trash,
/// Windows 回收站/Recycle Bin, Linux 回收站/Trash. macOS and Windows each own their Chinese
/// key, so the pack carries their translations as usual; Linux is the exception — its zh is
/// the same 回收站 as Windows, and the pack's one-key-one-translation lookup cannot express
/// that the English differs there (Trash vs Recycle Bin) for the same Chinese, so non-zh
/// Linux is answered directly instead of through the pack.
pub fn trash_name() -> &'static str {
    if cfg!(target_os = "macos") {
        // 废纸篓 is macOS-only, so the pack expresses both languages fine
        return tr("废纸篓");
    }
    if cfg!(windows) || crate::i18n::lang() == Lang::Zh {
        // Linux zh uses the same 回收站 as Windows, so this key is correct here for
        // Windows in both languages and for Linux in Chinese
        return tr("回收站");
    }
    // Linux in English (or any future non-zh language): the shared Chinese key above means
    // the pack's one-key-one-translation lookup cannot give Linux its own rendering —
    // English says Trash there, not Recycle Bin
    "Trash"
}

/// Substitute the `{trash}` placeholder in an already-translated text with the bin's name
/// (see [`trash_name`]). Borrows the text unchanged when there is no placeholder — the common
/// case — so callers can run every user-facing string through here without allocating.
pub fn with_trash(text: &'static str) -> Cow<'static, str> {
    if !text.contains("{trash}") {
        return Cow::Borrowed(text);
    }
    Cow::Owned(crate::i18n::subst(text, &[("trash", &trash_name())]))
}

/// 一批文件删除后的下落。
pub struct Batch {
    /// 进了回收站的，按删除顺序排：（原始路径，回收站里的位置）。
    pub trashed: Vec<(PathBuf, PathBuf)>,
    /// 没删成的：路径与原因。一个的失败不挡后面的。
    pub failed: Vec<(PathBuf, Failure)>,
}

/// 用户删除一批文件：放进回收站并记住下落（供撤销删除）。一个个删，失败不影响其余。
pub fn delete_files(paths: &[PathBuf]) -> Batch {
    imp::trash_batch(paths)
}

/// 还原（撤销删除）的结果。
#[derive(Default)]
pub struct Restored {
    /// 回到原位的（原始路径）。
    pub restored: Vec<PathBuf>,
    /// 原位置已被同名文件占了、留在回收站没动的（原始路径）。
    pub collided: Vec<PathBuf>,
    /// 回收站里已经找不到的（清空过、在外面还原过；原始路径）。
    pub missing: Vec<PathBuf>,
    /// 别的原因没能还原的：（原始路径，一句原因）。
    pub failed: Vec<(PathBuf, String)>,
}

/// 把一批（原始路径，回收站位置）配对挪回原位：撤销一次删除。
/// 原位置的上级目录没了就重建——用户要的是"文件回到当初的地方"。
pub fn restore(pairs: &[(PathBuf, PathBuf)]) -> Restored {
    imp::restore_batch(pairs)
}

/// 覆盖旧文件之前给它留后路，供 [`crate::encode::write_file_with`] 在顶替之前调用。
/// 不弹任何提问；没有回收站的位置照常覆盖——用户已经答应过覆盖了——别的原因放不进去
/// （没有权限、被占用）就别覆盖，免得旧内容丢了没有后路。
pub fn before_overwrite(old: &Path) -> io::Result<()> {
    keep_old(imp::to_trash(old), true)
}

/// 覆盖保存（不经保存对话框，用户没有点过“替换”）之前给旧文件留后路。与 [`before_overwrite`]
/// 不同，这一回用户没有答应过覆盖，所以不能悄悄丢了旧内容：没有回收站的位置直接不覆盖。
pub fn before_overwrite_safely(old: &Path) -> io::Result<()> {
    keep_old(imp::to_trash(old), false)
}

/// 把“旧文件放进回收站”的结果读成覆盖能不能继续。`lenient` 时，没有回收站的位置当作没事。
fn keep_old(result: Result<(), Failure>, lenient: bool) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(Failure::Unavailable) if lenient => Ok(()),
        Err(Failure::Unavailable) => Err(io::Error::other(tr_fmt!(
            "这个位置没有{BIN}，覆盖了旧文件就找不回来，请用“另存为”",
            BIN = trash_name()
        ))),
        Err(Failure::Failed(why)) => Err(io::Error::other(tr_fmt!(
            "无法把旧文件放进{BIN}：{why}",
            BIN = trash_name(),
            why = why
        ))),
    }
}

/// 系统错误读成一句话：找不到、没权限有专门的说法，其余照系统错误念。
pub(crate) fn plain_io(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => tr("找不到这个文件").to_string(),
        io::ErrorKind::PermissionDenied => tr("没有权限").to_string(),
        _ => crate::i18n::reason::io_error(e),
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
        assert!(
            why.contains(trash_name()) && why.contains("另存为"),
            "{why}"
        );
    }

    #[test]
    fn whatever_else_goes_wrong_the_old_file_stays_where_it_is() {
        for lenient in [true, false] {
            assert!(keep_old(Ok(()), lenient).is_ok());
            let failed = keep_old(Err(Failure::Failed("没有权限".into())), lenient)
                .unwrap_err()
                .to_string();
            assert!(
                failed.contains(trash_name()) && failed.contains("没有权限"),
                "{failed}"
            );
        }
    }

    #[test]
    fn the_bins_name_follows_platform_and_language() {
        // zh: macOS calls it 废纸篓, everywhere else 回收站
        if cfg!(target_os = "macos") {
            assert_eq!(trash_name(), "废纸篓");
        } else {
            assert_eq!(trash_name(), "回收站");
        }
        with_lang(Lang::En, || {
            // en: Windows keeps Recycle Bin, everything else is Trash — the case the pack
            // cannot express (Linux zh shares the Windows key, so a pack lookup would collide)
            if cfg!(windows) {
                assert_eq!(trash_name(), "Recycle Bin");
            } else {
                assert_eq!(trash_name(), "Trash");
            }
        });
    }

    #[test]
    fn with_trash_substitutes_the_placeholder_and_borrows_otherwise() {
        // no placeholder: borrowed, zero allocation, text unchanged
        let plain = with_trash("一句话");
        assert!(matches!(plain, Cow::Borrowed(_)), "{plain:?}");
        assert_eq!(plain, "一句话");
        // with placeholder: the platform's name lands in place, no residue — in either language
        // (the text here is a stand-in for an already-translated string, so no tr() wrapping)
        for render in [
            || with_trash("放进{trash}里找得回来"),
            || with_trash("found in the {trash}"),
        ] {
            let rendered = render();
            assert!(!rendered.contains("{trash}"), "{rendered}");
            assert!(rendered.contains(trash_name()), "{rendered}");
        }
    }

    #[test]
    fn in_english_the_bin_has_its_english_name_and_the_advice_reads_in_english() {
        with_lang(Lang::En, || {
            let bin = trash_name();
            assert!(bin == "Recycle Bin" || bin == "Trash", "{bin}");
            let why = keep_old(Err(Failure::Unavailable), false)
                .unwrap_err()
                .to_string();
            assert!(why.contains(bin) && why.contains("“Save as”"), "{why}");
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
    use std::path::{Path, PathBuf};

    use windows::core::{HRESULT, PCWSTR, PWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{
        BHID_Transfer, FOLDERID_RecycleBinFolder, FileOperation, IFileOperation, IShellItem,
        ITransferSource, SHCreateItemFromParsingName, SHGetKnownFolderItem, FOF_NOCONFIRMATION,
        FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_SILENT, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH,
        TSF_NORMAL,
    };

    use super::{Batch, Failure, Restored};
    use crate::i18n::{tr, tr_fmt};
    use crate::platform::com::Apartment;

    /// 删除一批文件：一个个请 shell 放进回收站，记住每份下落。回收不了就失败，
    /// 文件原封不动——不做"那就永久删除吧"的提问，永久删除不是这个操作该干的事。
    pub fn trash_batch(paths: &[PathBuf]) -> Batch {
        let _com = Apartment::enter();
        let mut batch = Batch {
            trashed: Vec::new(),
            failed: Vec::new(),
        };
        let bin = recycle_bin();
        for path in paths {
            let full = match absolutize(path) {
                Ok(full) => full,
                Err(why) => {
                    batch.failed.push((path.clone(), Failure::Failed(why)));
                    continue;
                }
            };
            match &bin {
                Err(why) => batch.failed.push((full, Failure::Failed(why.clone()))),
                Ok(bin) => match recycle_one(&full, bin) {
                    Ok(trashed) => batch.trashed.push((full, trashed)),
                    Err(failure) => batch.failed.push((full, failure)),
                },
            }
        }
        batch
    }

    /// 单文件的留后路入口（覆盖保存用）：删除一份，不关心下落。
    pub fn to_trash(path: &Path) -> Result<(), Failure> {
        let mut batch = trash_batch(std::slice::from_ref(&path.to_path_buf()));
        debug_assert!(batch.trashed.len() + batch.failed.len() == 1);
        match batch.failed.pop() {
            Some((_, failure)) => Err(failure),
            None => Ok(()),
        }
    }

    /// 还原：把回收站里的项挪回原始位置。上级目录没了先重建；撞车的跳过。
    pub fn restore_batch(pairs: &[(PathBuf, PathBuf)]) -> Restored {
        let _com = Apartment::enter();
        let mut outcome = Restored::default();
        for (original, trashed) in pairs {
            if original.exists() {
                outcome.collided.push(original.clone());
                continue;
            }
            if !trashed.exists() {
                outcome.missing.push(original.clone());
                continue;
            }
            match move_back(original, trashed) {
                Ok(()) => outcome.restored.push(original.clone()),
                Err(why) => outcome.failed.push((original.clone(), why)),
            }
        }
        outcome
    }

    /// 回收站本身的 shell 项。拿不到时这一批个个失败。
    fn recycle_bin() -> Result<IShellItem, String> {
        // SAFETY: 无特殊前提；参数都是合法的常量。
        unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }.map_err(
            |e| {
                tr_fmt!(
                    "打不开{BIN}：{e}",
                    BIN = super::trash_name(),
                    e = e.message()
                )
            },
        )
    }

    /// 一份文件进回收站：从它所在的文件夹借 transfer source，回收后的返回值就是下落。
    fn recycle_one(path: &Path, bin: &IShellItem) -> Result<PathBuf, Failure> {
        // SAFETY: 下面每步的 COM 调用都按文档使用；宽字符缓冲区在本函数内存活。
        unsafe {
            let item = shell_item(path).map_err(|e| describe_failure(e.code(), &e.message()))?;
            let folder = item.GetParent().map_err(|e| Failure::Failed(e.message()))?;
            let source: ITransferSource = folder
                .BindToHandler(None, &BHID_Transfer)
                .map_err(|e| Failure::Failed(e.message()))?;
            let recycled = source
                .RecycleItem(&item, bin, TSF_NORMAL.0 as u32)
                .map_err(|e| describe_failure(e.code(), &e.message()))?;
            display_path(&recycled)
                .ok_or_else(|| Failure::Failed(tr("读不出回收站里的位置").to_string()))
        }
    }

    /// 把回收站里的项挪回原始位置：shell 的 MoveItem，回收站的簿记由 shell 自己收拾。
    fn move_back(original: &Path, trashed: &Path) -> Result<(), String> {
        let parent = original
            .parent()
            .ok_or_else(|| tr("没有上级目录").to_string())?;
        std::fs::create_dir_all(parent).map_err(|e| super::plain_io(&e))?;
        let name = original
            .file_name()
            .ok_or_else(|| tr("没有文件名").to_string())?;
        let name_wide: Vec<u16> = name.encode_wide().chain(Some(0)).collect();
        // SAFETY: COM 调用按文档使用；宽字符缓冲区存活到调用结束。
        unsafe {
            let op: IFileOperation =
                CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.message())?;
            op.SetOperationFlags(
                FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOCONFIRMMKDIR | FOF_NOERRORUI,
            )
            .map_err(|e| e.message())?;
            let item = shell_item(trashed).map_err(|e| e.message())?;
            let folder = shell_item(parent).map_err(|e| e.message())?;
            op.MoveItem(&item, &folder, PCWSTR(name_wide.as_ptr()), None)
                .map_err(|e| e.message())?;
            op.PerformOperations()
                .map_err(|e| describe_hresult(e.code(), &e.message()))?;
            let aborted = op.GetAnyOperationsAborted().map_err(|e| e.message())?;
            if aborted.as_bool() {
                return Err(tr("操作被系统取消").to_string());
            }
        }
        if original.exists() {
            Ok(())
        } else {
            Err(tr("系统说挪好了，但文件不在").to_string())
        }
    }

    /// 路径变成 shell 项。
    fn shell_item(path: &Path) -> windows::core::Result<IShellItem> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: wide 存活到调用结束；第二个参数留空。
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
    }

    /// shell 项的文件系统路径（回收站里的项读出来是 `$R…` 的实路径）。
    fn display_path(item: &IShellItem) -> Option<PathBuf> {
        // SAFETY: GetDisplayName 返回的内存归调用者，读后立刻 CoTaskMemFree。
        unsafe {
            let name: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let text = name.to_string().ok();
            CoTaskMemFree(Some(name.0 as *const _));
            text.map(PathBuf::from)
        }
    }

    /// 绝对化；shell 只认绝对路径。
    fn absolutize(path: &Path) -> Result<PathBuf, String> {
        std::path::absolute(path).map_err(|e| super::plain_io(&e))
    }

    /// 回收站相关错误的 HRESULT 读成失败的原因：0x80070032（不支持，网络共享等位置没有
    /// 回收站）与 Linux 对齐成 [`Failure::Unavailable`]，覆盖保存的留后路好照常放行；
    /// 其余的读成一句话。
    fn describe_failure(code: HRESULT, fallback: &str) -> Failure {
        match code.0 as u32 {
            0x80070032 => Failure::Unavailable,
            _ => Failure::Failed(describe_hresult(code, fallback)),
        }
    }

    /// HRESULT 读成一句话。
    fn describe_hresult(code: HRESULT, fallback: &str) -> String {
        // 0x80070005 拒绝访问；0x80070020 占用；0x80070002/03 找不到；其余照系统的话念
        match code.0 as u32 {
            0x80070005 => tr("没有权限").to_string(),
            0x80070020 => tr("文件正被其他程序使用").to_string(),
            0x80070002 | 0x80070003 => tr("找不到这个文件").to_string(),
            _ => fallback.to_string(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::i18n::{with_lang, Lang};

        fn hr(code: u32) -> HRESULT {
            HRESULT(code as i32)
        }

        #[test]
        fn a_missing_file_is_a_readable_failure_and_nothing_else_happens() {
            let path =
                std::env::temp_dir().join(format!("pikna-trash-missing-{}", std::process::id()));
            let batch = trash_batch(&[path]);
            assert!(batch.trashed.is_empty());
            match &batch.failed[..] {
                [(_, Failure::Failed(why))] => assert!(!why.is_empty()),
                other => panic!("找不到的文件应当报失败：{other:?}"),
            }
        }

        #[test]
        fn known_hresults_read_as_plain_chinese_and_unknown_ones_pass_through() {
            assert_eq!(describe_hresult(hr(0x80070002), "x"), "找不到这个文件");
            assert_eq!(describe_hresult(hr(0x80070005), "x"), "没有权限");
            assert_eq!(
                describe_hresult(hr(0x80070020), "x"),
                "文件正被其他程序使用"
            );
            assert_eq!(describe_hresult(hr(0x8000000b), "原始说明"), "原始说明");
            assert_eq!(describe_failure(hr(0x80070032), "x"), Failure::Unavailable);
            assert_eq!(
                describe_failure(hr(0x80070002), "x"),
                Failure::Failed("找不到这个文件".to_string())
            );
        }

        #[test]
        fn in_english_the_known_codes_read_as_plain_english_too() {
            with_lang(Lang::En, || {
                assert_eq!(describe_hresult(hr(0x80070002), "x"), "File not found");
                assert_eq!(describe_hresult(hr(0x80070005), "x"), "No permission");
                assert_eq!(
                    describe_hresult(hr(0x80070020), "x"),
                    "The file is in use by another program"
                );
            });
        }

        /// 真删除一份文件再还原：回收站走一个来回。这份测试动真的回收站，
        /// 用的都是自己刚建的临时文件。
        #[test]
        fn a_real_file_survives_a_round_trip_through_the_recycle_bin() {
            let dir =
                std::env::temp_dir().join(format!("pikna-trash-roundtrip-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("roundtrip.png");
            std::fs::write(&file, b"pixels").unwrap();
            let batch = trash_batch(std::slice::from_ref(&file));
            assert!(batch.failed.is_empty(), "{:?}", batch.failed);
            assert_eq!(batch.trashed.len(), 1);
            assert!(!file.exists(), "原文件要消失");
            let (original, trashed) = batch.trashed[0].clone();
            assert_eq!(original, file);
            assert!(trashed.exists(), "回收站里的项要在：{trashed:?}");
            let outcome = restore_batch(&batch.trashed);
            assert!(
                outcome.collided.is_empty()
                    && outcome.missing.is_empty()
                    && outcome.failed.is_empty(),
                "restored={:?} collided={:?} missing={:?} failed={:?}",
                outcome.restored,
                outcome.collided,
                outcome.missing,
                outcome.failed
            );
            assert_eq!(outcome.restored, std::slice::from_ref(&file));
            assert_eq!(std::fs::read(&file).unwrap(), b"pixels");
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// 还原撞车：原位置被新文件占了就不动，照实报。
        #[test]
        fn a_collision_keeps_the_new_file_and_reports() {
            let dir =
                std::env::temp_dir().join(format!("pikna-trash-collide-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("collide.png");
            std::fs::write(&file, b"old").unwrap();
            let batch = trash_batch(std::slice::from_ref(&file));
            assert_eq!(batch.trashed.len(), 1, "{:?}", batch.failed);
            std::fs::write(&file, b"new").unwrap();
            let outcome = restore_batch(&batch.trashed);
            assert_eq!(outcome.collided, std::slice::from_ref(&file));
            assert!(outcome.restored.is_empty());
            assert_eq!(std::fs::read(&file).unwrap(), b"new", "新文件不能被顶掉");
            // 善后：把还在回收站里的那份还原到别处清理干净
            let trashed = batch.trashed[0].1.clone();
            if trashed.exists() {
                let _ = std::fs::remove_file(&trashed);
            }
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// 上级目录没了：还原时重建，文件回到当初的地方。
        #[test]
        fn a_missing_parent_directory_is_recreated_on_restore() {
            let dir =
                std::env::temp_dir().join(format!("pikna-trash-reparent-{}", std::process::id()));
            let nested = dir.join("a").join("b");
            std::fs::create_dir_all(&nested).unwrap();
            let file = nested.join("deep.png");
            std::fs::write(&file, b"x").unwrap();
            let batch = trash_batch(std::slice::from_ref(&file));
            assert_eq!(batch.trashed.len(), 1, "{:?}", batch.failed);
            std::fs::remove_dir_all(dir.join("a")).unwrap();
            let outcome = restore_batch(&batch.trashed);
            assert_eq!(
                outcome.restored,
                std::slice::from_ref(&file),
                "{:?}",
                outcome.failed
            );
            assert_eq!(std::fs::read(&file).unwrap(), b"x");
            let _ = std::fs::remove_dir_all(&dir);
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

    use super::{Batch, Failure, Restored};
    use crate::i18n::{reason, tr};
    use crate::platform::reveal::file_uri;

    /// 一份文件进回收站，返回它在回收站里的位置。
    fn trash_one(path: &Path) -> Result<PathBuf, Failure> {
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

    /// 删除一批文件：一个个挪进回收站，记住每份下落；一个的失败不挡后面的。
    pub fn trash_batch(paths: &[PathBuf]) -> Batch {
        let mut batch = Batch {
            trashed: Vec::new(),
            failed: Vec::new(),
        };
        for path in paths {
            match trash_one(path) {
                Ok(trashed) => batch.trashed.push((path.clone(), trashed)),
                Err(failure) => batch.failed.push((path.clone(), failure)),
            }
        }
        batch
    }

    /// 单文件的留后路入口（覆盖保存用）：删除一份，不关心下落。
    pub fn to_trash(path: &Path) -> Result<(), Failure> {
        trash_one(path).map(|_| ())
    }

    /// 还原：把回收站里的文件挪回原始位置，顺手清掉 `.trashinfo` 记录。
    /// 上级目录没了先重建；撞车的跳过。回收站与原始位置总在同一文件系统上，
    /// 所以 rename 一定挪得动（当初就是这么挪进去的）。
    pub fn restore_batch(pairs: &[(PathBuf, PathBuf)]) -> Restored {
        let mut outcome = Restored::default();
        for (original, trashed) in pairs {
            if original.exists() {
                outcome.collided.push(original.clone());
                continue;
            }
            if !trashed.exists() {
                outcome.missing.push(original.clone());
                continue;
            }
            let result = (|| {
                if let Some(parent) = original.parent() {
                    fs::create_dir_all(parent).map_err(|e| super::plain_io(&e))?;
                }
                fs::rename(trashed, original).map_err(|e| super::plain_io(&e))
            })();
            match result {
                Ok(()) => {
                    // files/<名字> 的记录是 info/<名字>.trashinfo；清不掉也不碍事
                    if let Some(root) = trashed.parent().and_then(Path::parent) {
                        if let Some(name) = trashed.file_name() {
                            let record = root
                                .join("info")
                                .join(format!("{}.trashinfo", name.to_string_lossy()));
                            let _ = fs::remove_file(record);
                        }
                    }
                    outcome.restored.push(original.clone());
                }
                Err(why) => outcome.failed.push((original.clone(), why)),
            }
        }
        outcome
    }

    /// 文件在别的文件系统上：放进那块盘根目录下的 `.Trash-<uid>`，记录里的路径相对盘根目录。
    fn by_topdir(path: &Path) -> Result<PathBuf, Failure> {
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
    pub(super) fn trash_into(
        path: &Path,
        root: &Path,
        recorded: &Path,
    ) -> Result<PathBuf, Trouble> {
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
                Ok(()) => Ok(target),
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

        /// 真走一遍用户回收站：批量删除记住下落，还原回来，`.trashinfo` 记录也清掉。
        /// 与 Windows 的往返测试同一个形状；用的是自己刚建的临时文件。
        #[test]
        fn a_real_file_survives_a_round_trip_through_batch_and_restore() {
            let dir = temp("roundtrip");
            let file = dir.join("roundtrip.png");
            fs::write(&file, b"pixels").unwrap();
            let batch = trash_batch(std::slice::from_ref(&file));
            assert!(batch.failed.is_empty(), "{:?}", batch.failed);
            assert_eq!(batch.trashed.len(), 1);
            assert!(!file.exists(), "原文件要消失");
            let (original, trashed) = batch.trashed[0].clone();
            assert!(trashed.exists(), "回收站里的项要在：{trashed:?}");
            let outcome = restore_batch(&batch.trashed);
            assert!(
                outcome.collided.is_empty() && outcome.missing.is_empty(),
                "collided={:?} missing={:?}",
                outcome.collided,
                outcome.missing
            );
            assert_eq!(
                outcome.restored,
                std::slice::from_ref(&original),
                "{:?}",
                outcome.failed
            );
            assert_eq!(fs::read(&file).unwrap(), b"pixels");
            // `.trashinfo` 记录也清掉了
            let root = trashed.parent().and_then(Path::parent).unwrap();
            let name = trashed.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                !root.join("info").join(format!("{name}.trashinfo")).exists(),
                "trashinfo 记录要清掉"
            );
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(target_os = "macos")]
use self::mac as imp;

#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use super::{Batch, Failure, Restored};
    use crate::i18n::{reason, tr, tr_fmt};

    /// 删除一批文件：一个个请系统放进废纸篓，记住每份下落；一个的失败不挡后面的。
    ///
    /// 走 osascript 的 JXA（JavaScript for Automation）ObjC bridge 调
    /// `NSFileManager trashItemAtURL:resultingItemURL:error:`——输出参数当场给
    /// 文件在废纸篓里的位置。没有人在 Mac 上验证过。
    pub fn trash_batch(paths: &[PathBuf]) -> Batch {
        let mut batch = Batch {
            trashed: Vec::new(),
            failed: Vec::new(),
        };
        for path in paths {
            match std::path::absolute(path) {
                Err(e) => batch
                    .failed
                    .push((path.clone(), Failure::Failed(reason::io_error(&e)))),
                Ok(full) => match trash_one(&full) {
                    Ok(trashed) => batch.trashed.push((full, trashed)),
                    Err(failure) => batch.failed.push((full, failure)),
                },
            }
        }
        batch
    }

    /// 单文件的留后路入口（覆盖保存用）：删除一份，不关心下落。
    pub fn to_trash(path: &Path) -> Result<(), Failure> {
        match std::path::absolute(path) {
            Err(e) => Err(Failure::Failed(reason::io_error(&e))),
            Ok(full) => trash_one(&full).map(|_| ()),
        }
    }

    /// 还原：用 `moveItemAtURL:toURL:error:` 把废纸篓里的项挪回原始位置。
    /// 上级目录没了先重建；撞车的跳过。没有人在 Mac 上验证过。
    pub fn restore_batch(pairs: &[(PathBuf, PathBuf)]) -> Restored {
        let mut outcome = Restored::default();
        for (original, trashed) in pairs {
            if original.exists() {
                outcome.collided.push(original.clone());
                continue;
            }
            if !trashed.exists() {
                outcome.missing.push(original.clone());
                continue;
            }
            if let Some(parent) = original.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    outcome.failed.push((original.clone(), super::plain_io(&e)));
                    continue;
                }
            }
            match run(&move_script(trashed, original)) {
                Ok(_) => outcome.restored.push(original.clone()),
                Err(why) => outcome.failed.push((original.clone(), why)),
            }
        }
        outcome
    }

    /// 一份文件进废纸篓，返回它在废纸篓里的位置。
    fn trash_one(path: &Path) -> Result<PathBuf, Failure> {
        let out = run(&trash_script(path)).map_err(Failure::Failed)?;
        // 脚本最后一行打印捕获到的下落；没有输出就是没捕获到
        let trashed = out.lines().last().unwrap_or("").trim();
        if trashed.is_empty() {
            return Err(Failure::Failed(tr("读不出废纸篓里的位置").to_string()));
        }
        Ok(PathBuf::from(trashed))
    }

    /// 跑一段 JXA，成功时给 stdout，失败时给第一句系统的话。
    fn run(script: &str) -> Result<String, String> {
        let output = Command::new("osascript")
            .arg("-l")
            .arg("JavaScript")
            .arg("-e")
            .arg(script)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| tr_fmt!("无法启动 osascript：{e}", e = e))?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        // 报错在哪一路不总一致：stderr 空了就翻 stdout，哪一路有字念哪一路的第一句；
        // 都没有才是那句“系统没有照办”
        fn first_line(text: &str) -> Option<&str> {
            text.lines().find(|line| !line.trim().is_empty())
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let why = first_line(&stderr)
            .or_else(|| first_line(&stdout))
            .unwrap_or(tr("系统没有照办"));
        Err(why.to_string())
    }

    /// 把文件放进废纸篓并打印下落的 JXA。`trashItemAtURL:resultingItemURL:error:` 的
    /// 第二个参数是输出参数：对象型的输出参数在 JXA 里用 `$()`（nil 引用），`Ref()` 只是
    /// 标量（整数、布尔）的；调用后直读这个引用本身（不是 `[0]`）。错误也是 `$()`，
    /// 非 nil 才是失败——返回的 BOOL 桥接得不总可靠，所以以错误为准。
    fn trash_script(path: &Path) -> String {
        format!(
            concat!(
                "ObjC.import('Foundation');",
                "var fm = $.NSFileManager.defaultManager;",
                "var url = $.NSURL.fileURLWithPath(\"{quoted}\");",
                "var out = $();",
                "var err = $();",
                "var r = fm.trashItemAtURLResultingItemURLError(url, out, err);",
                "if (!err.isNil()) {{ var m = 'trash failed'; try {{ m = err.localizedDescription.js; }} catch (e) {{}} throw new Error(m); }}",
                "if (!r) {{ throw new Error('trash failed'); }}",
                "out.path.js;"
            ),
            quoted = quoted(path)
        )
    }

    /// 把废纸篓里的项挪回原始位置的 JXA。
    fn move_script(trashed: &Path, original: &Path) -> String {
        format!(
            concat!(
                "ObjC.import('Foundation');",
                "var fm = $.NSFileManager.defaultManager;",
                "var from = $.NSURL.fileURLWithPath(\"{from}\");",
                "var to = $.NSURL.fileURLWithPath(\"{to}\");",
                "var err = $();",
                "var r = fm.moveItemAtURLToURLError(from, to, err);",
                "if (!err.isNil()) {{ var m = 'move failed'; try {{ m = err.localizedDescription.js; }} catch (e) {{}} throw new Error(m); }}",
                "if (!r) {{ throw new Error('move failed'); }}",
                "'ok';"
            ),
            from = quoted(trashed),
            to = quoted(original)
        )
    }

    /// 路径放进 JXA 字符串字面量：反斜杠与双引号要转义。
    fn quoted(path: &Path) -> String {
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_script_escapes_quotes_and_backslashes_in_the_path() {
            assert_eq!(
                trash_script(Path::new("/Users/me/a \"b\" \\c.png")),
                concat!(
                    "ObjC.import('Foundation');",
                    "var fm = $.NSFileManager.defaultManager;",
                    "var url = $.NSURL.fileURLWithPath(\"/Users/me/a \\\"b\\\" \\\\c.png\");",
                    "var out = $();",
                    "var err = $();",
                    "var r = fm.trashItemAtURLResultingItemURLError(url, out, err);",
                    "if (!err.isNil()) { var m = 'trash failed'; try { m = err.localizedDescription.js; } catch (e) {} throw new Error(m); }",
                    "if (!r) { throw new Error('trash failed'); }",
                    "out.path.js;"
                )
            );
        }

        /// 真走一遍废纸篓：批量删除记住下落，还原回来。osascript 是系统自带的，
        /// 用的是自己刚建的临时文件。这条测试在 mac 上才真正走得起来。
        #[test]
        fn a_real_file_survives_a_round_trip_through_the_trash() {
            let dir =
                std::env::temp_dir().join(format!("pikna-trash-roundtrip-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("roundtrip.png");
            std::fs::write(&file, b"pixels").unwrap();
            let batch = trash_batch(std::slice::from_ref(&file));
            assert!(batch.failed.is_empty(), "{:?}", batch.failed);
            assert_eq!(batch.trashed.len(), 1);
            assert!(!file.exists(), "原文件要消失");
            let (original, trashed) = batch.trashed[0].clone();
            assert!(trashed.exists(), "废纸篓里的项要在：{trashed:?}");
            let outcome = restore_batch(&batch.trashed);
            assert!(
                outcome.collided.is_empty() && outcome.missing.is_empty(),
                "collided={:?} missing={:?}",
                outcome.collided,
                outcome.missing
            );
            assert_eq!(
                outcome.restored,
                std::slice::from_ref(&original),
                "{:?}",
                outcome.failed
            );
            assert_eq!(std::fs::read(&file).unwrap(), b"pixels");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
