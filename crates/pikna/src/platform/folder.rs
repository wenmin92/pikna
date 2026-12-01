//! 原生的“选择文件夹”对话框（Windows：文件对话框的选文件夹模式，和资源管理器里的一模一样）。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IBindCtx, CLSCTX_INPROC_SERVER,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

use super::com::Apartment;
use super::wide;
use crate::i18n::tr;

/// 弹出对话框让用户选一个文件夹，从 `start` 开始浏览；取消或出错返回 `None`。
pub fn pick(owner: HWND, start: Option<&Path>) -> Option<PathBuf> {
    let _com = Apartment::enter();
    // SAFETY: 传给系统的指针都指向本函数内仍然有效的数据；COM 对象的引用计数由 windows 封装负责。
    unsafe { run(owner, start).ok().flatten() }
}

/// 建好对话框并设成“只选文件夹”。拆出来是为了不弹窗也能检查设置。
///
/// # Safety
/// 调用线程必须已经初始化过 COM。
unsafe fn create(start: Option<&Path>) -> windows::core::Result<IFileOpenDialog> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    // 保留系统默认的选项，只加上：选文件夹、必须是真正的文件系统路径（不要库、回收站这类虚拟位置）
    let options = dialog.GetOptions()?;
    dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
    let title = wide(tr("选择输出文件夹"));
    dialog.SetTitle(PCWSTR(title.as_ptr()))?;
    if let Some(dir) = start {
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        // 起始位置不存在、不可访问都不要紧：对话框会用它自己记得的位置
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            PCWSTR(wide.as_ptr()),
            None::<&IBindCtx>,
        ) {
            let _ = dialog.SetFolder(&item);
        }
    }
    Ok(dialog)
}

/// # Safety
/// 调用线程必须已经初始化过 COM。
unsafe fn run(owner: HWND, start: Option<&Path>) -> windows::core::Result<Option<PathBuf>> {
    let dialog = create(start)?;
    // 用户取消时 Show 以 ERROR_CANCELLED 失败：这不是错误，只是“没选”
    if dialog.Show(Some(owner)).is_err() {
        return Ok(None);
    }
    let item = dialog.GetResult()?;
    let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = PathBuf::from(OsString::from_wide(name.as_wide()));
    CoTaskMemFree(Some(name.0 as *const _));
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS;

    use super::*;

    fn has(options: FILEOPENDIALOGOPTIONS, flag: FILEOPENDIALOGOPTIONS) -> bool {
        options.0 & flag.0 == flag.0
    }

    #[test]
    fn the_dialog_is_set_up_to_pick_real_folders_and_accepts_any_start() {
        let _com = Apartment::enter();
        let existing = std::env::temp_dir();
        let missing = existing.join("pikna-no-such-folder-for-sure");
        // 只建对象、读回设置，不弹窗
        for start in [None, Some(existing.as_path()), Some(missing.as_path())] {
            // SAFETY: 本线程已经进入 COM 套间。
            let dialog = unsafe { create(start) }.expect("对话框建不出来");
            // SAFETY: 同上。
            let options = unsafe { dialog.GetOptions() }.unwrap();
            assert!(has(options, FOS_PICKFOLDERS), "{start:?}");
            assert!(has(options, FOS_FORCEFILESYSTEM), "{start:?}");
            assert!(has(options, FOS_PATHMUSTEXIST), "{start:?}");
        }
    }
}
