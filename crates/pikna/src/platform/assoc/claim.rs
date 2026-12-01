//! 一键设为默认（实验性，Windows）。
//!
//! Windows 不让程序替用户决定默认程序：`FileExts\.<扩展名>\UserChoice` 里除了 `ProgId`，还要一个只有系统
//! 才“应该”算得出来的 `Hash`，对不上就当没设过（还会把这一项删掉）。这个算法早已被人逆向并公开
//! （见 [`super::userchoice`]），所以这里自己算一个写进去，等于替用户在“设置 → 默认应用”里点了一遍。
//! 这是系统不保证支持的做法，所以：
//!
//! - 只在用户明确点了按钮、或运行了 `pikna set-default` 时才做；
//! - 动手之前先把原来的默认程序记在 `Software\pikna\DefaultBackup`，随时可以换回去（[`restore`]）；
//! - 写完马上问系统“这个扩展名现在的默认程序是谁”（和资源管理器双击时走同一条路），不是 pikna 的就撤回，
//!   不留半成品；
//! - 系统已改用新版校验（`HashVersion` 不是 0：旧写法会被整个忽略，新算法没有公开）、或者任何一步失败，
//!   都如实说出原因，由调用方退回到“登记 + 打开系统设置”的老办法。
//!
//! 与系统打交道的几件事收在 [`System`] 里，测试换成假的；注册表的读写则真做，但只写私有的子树。

use std::path::Path;
use std::ptr::{null_mut, NonNull};

use windows::core::PCWSTR;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    ApplicationAssociationRegistration, IApplicationAssociationRegistration, AL_EFFECTIVE,
    AT_FILEEXTENSION,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, ERROR_SUCCESS, HANDLE},
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::{
        Registry::{
            RegCloseKey, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, HKEY_LOCAL_MACHINE,
            KEY_READ, RRF_RT_REG_DWORD,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

use super::regkit::{
    delete_key, delete_value, last_write, read_text, set_value, value_names, Code, Data,
};
use super::report::{Claimed, Restored};
use super::userchoice;
use super::windows::{apply, notify_shell, prog_id, register_plan, Layout};
use super::{choice::Selection, enabled_families, Family};
use crate::i18n::{clause_sep, list_sep, tr, tr_fmt};
use crate::platform::com::Apartment;
use crate::platform::wide;

/// pikna 自己的 ProgID 都以这个开头。
const OURS: &str = "pikna.";

/// 写 `Hash` 时遇到时间恰好跨分钟，最多重试几次。
const TRIES: usize = 3;

/// `HRESULT_FROM_WIN32(ERROR_NO_ASSOCIATION)`：这个扩展名没有默认程序。
const NO_ASSOCIATION: i32 = 0x8007_0483_u32 as i32;

/// 与系统打交道的几件事。
pub(super) trait System {
    /// 不能动手的理由（系统用了新版校验之类）；可以动手就是 `None`。
    fn refusal(&self, sid: &str) -> Option<String>;
    /// 当前用户的 SID，形如 `S-1-5-21-…`。
    fn sid(&self) -> Result<String, String>;
    /// 系统认下来的这个扩展名（不带点）的默认程序：ProgID，没有默认程序是空串。
    fn effective_default(&self, ext: &str) -> Result<String, String>;
    /// 这个 ProgID 在系统里还登记着吗？卸载了的程序不能再设回去。
    fn knows(&self, prog_id: &str) -> bool;
    /// 告诉资源管理器关联变了。
    fn changed(&self);
}

/// 真的系统。调用线程要已经初始化过 COM（[`claim`]、[`restore`] 会做）。
struct Real;

impl System for Real {
    fn refusal(&self, sid: &str) -> Option<String> {
        match hash_version(sid) {
            Some(version) if version != 0 => Some(tr_fmt!(
                "这台电脑的 Windows 已改用新版的默认程序校验（HashVersion={version}），\
                 旧的写法会被系统整个忽略，而新算法没有公开，所以不能替你设",
                version = version
            )),
            _ => None,
        }
    }

    fn sid(&self) -> Result<String, String> {
        current_sid()
    }

    fn effective_default(&self, ext: &str) -> Result<String, String> {
        let query = wide(&format!(".{ext}"));
        // SAFETY: COM 已由调用方初始化；字符串以 0 结尾且在调用期间有效；
        // 系统返回的字符串用 CoTaskMemFree 释放，只释放一次。
        unsafe {
            let registration: IApplicationAssociationRegistration = CoCreateInstance(
                &ApplicationAssociationRegistration,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| tr_fmt!("没能向系统询问默认程序：{e}", e = e))?;
            match registration.QueryCurrentDefault(
                PCWSTR(query.as_ptr()),
                AT_FILEEXTENSION,
                AL_EFFECTIVE,
            ) {
                Ok(answer) => {
                    let text = String::from_utf16_lossy(answer.as_wide());
                    CoTaskMemFree(Some(answer.0 as *const _));
                    Ok(text)
                }
                Err(e) if e.code().0 == NO_ASSOCIATION => Ok(String::new()),
                Err(e) => Err(tr_fmt!("没能向系统询问默认程序：{e}", e = e)),
            }
        }
    }

    fn knows(&self, prog_id: &str) -> bool {
        let key = wide(prog_id);
        let mut hkey: HKEY = null_mut();
        // SAFETY: 路径以 0 结尾且在调用期间有效；句柄成功才关。
        unsafe {
            let code = RegOpenKeyExW(HKEY_CLASSES_ROOT, key.as_ptr(), 0, KEY_READ, &mut hkey);
            if code == ERROR_SUCCESS {
                RegCloseKey(hkey);
            }
            code == ERROR_SUCCESS
        }
    }

    fn changed(&self) {
        notify_shell();
    }
}

/// 系统的 `HashVersion`：不是 0 就是已改用新版校验。没有这个值（旧系统）是 `None`。
fn hash_version(sid: &str) -> Option<u32> {
    let key = wide(&format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\SystemProtectedUserData\{sid}\AnyoneRead\AppDefaults"
    ));
    let name = wide("HashVersion");
    let mut value = 0u32;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    // SAFETY: 缓冲区是一个 u32，长度与 `bytes` 一致；字符串以 0 结尾且在调用期间有效。
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        )
    };
    (code == ERROR_SUCCESS).then_some(value)
}

/// 当前用户的 SID 字符串。
fn current_sid() -> Result<String, String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: 只取当前进程自己的令牌；成功拿到的句柄在 `token_sid` 之后关掉，只关一次。
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(tr_fmt!(
                "没能取得当前用户的身份：{}",
                std::io::Error::last_os_error()
            ));
        }
        let sid = token_sid(token);
        CloseHandle(token);
        sid
    }
}

/// # Safety
/// `token` 必须是有 `TOKEN_QUERY` 权限的有效令牌句柄。
unsafe fn token_sid(token: HANDLE) -> Result<String, String> {
    let broken = |what: &str| {
        tr_fmt!(
            "没能取得当前用户的身份（{what}）：{error}",
            what = what,
            error = std::io::Error::last_os_error()
        )
    };
    // 先问要多大的缓冲区；这一问按约定是失败的，只为拿到 `needed`
    let mut needed = 0u32;
    GetTokenInformation(token, TokenUser, null_mut(), 0, &mut needed);
    if needed == 0 {
        return Err(broken(tr("令牌信息")));
    }
    // TOKEN_USER 里有指针，缓冲区要按 8 字节对齐，所以用 u64 来装
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    if GetTokenInformation(
        token,
        TokenUser,
        buf.as_mut_ptr().cast(),
        needed,
        &mut needed,
    ) == 0
    {
        return Err(broken(tr("令牌信息")));
    }
    let user = &*buf.as_ptr().cast::<TOKEN_USER>();
    let mut text = null_mut();
    if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
        return Err(broken("SID"));
    }
    let Some(text) = NonNull::new(text) else {
        return Err(broken("SID"));
    };
    let len = (0..).take_while(|&i| *text.as_ptr().add(i) != 0).count();
    let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text.as_ptr(), len));
    LocalFree(text.as_ptr().cast());
    Ok(sid)
}

fn fail(key: &str, code: Code) -> String {
    tr_fmt!(
        "{key}：{error}",
        key = key,
        error = std::io::Error::from_raw_os_error(code as i32)
    )
}

/// 把某个扩展名的默认程序写成 `prog_id`，附上系统要的校验值。
fn write_choice(layout: &Layout, sid: &str, ext: &str, prog_id: &str) -> Result<(), String> {
    let key = layout.user_choice(ext);
    // 已有的键被系统加了“禁止写值”的权限，只能整个删掉重建
    delete_key(&key).map_err(|c| fail(&key, c))?;
    set_value(&key, Some("ProgId"), Data::Text(prog_id)).map_err(|c| fail(&key, c))?;
    // 校验值里有这个键最后写入的时间（精确到分钟）；写 Hash 本身又会更新这个时间，
    // 所以写完再核对一遍：恰好跨了分钟，就按新的时间重算重写
    let mut stamp = last_write(&key).map_err(|c| fail(&key, c))?;
    for _ in 0..TRIES {
        let hash = userchoice::hash(&format!(".{ext}"), sid, prog_id, stamp);
        set_value(&key, Some("Hash"), Data::Text(&hash)).map_err(|c| fail(&key, c))?;
        let now = last_write(&key).map_err(|c| fail(&key, c))?;
        if userchoice::minute_of(now) == userchoice::minute_of(stamp) {
            return Ok(());
        }
        stamp = now;
    }
    Err(tr_fmt!(
        "{key}：写入时时间一直在跨分钟，没能写出有效的校验值，请稍后再试",
        key = key
    ))
}

/// 系统用来记“这个类型已经提示过用户了”的值名（值是 0）。
fn toast_name(prog_id: &str, ext: &str) -> String {
    format!("{prog_id}_.{ext}")
}

/// 动手改某个扩展名之前它是什么样，撤回时要用。
struct Undo {
    ext: String,
    /// 设成的 ProgID（pikna 的）。
    ours: String,
    /// 原来的默认程序；原来没有选过、或本来就是 pikna 的是 `None`。
    prev: Option<String>,
    /// 这次改过备份：改之前这条备份的内容（原本没有是 `None`）。没改过备份是 `None`。
    backup: Option<Option<String>>,
}

/// 把一个扩展名换回动手之前的样子。
fn put_back(layout: &Layout, sys: &dyn System, sid: &str, undo: &Undo) -> Result<(), String> {
    let key = layout.user_choice(&undo.ext);
    delete_key(&key).map_err(|c| fail(&key, c))?;
    if let Some(prev) = undo.prev.as_deref().filter(|p| sys.knows(p)) {
        write_choice(layout, sid, &undo.ext, prev)?;
    }
    // 下面两样只是整理，没做成也不影响默认程序，不当成错误
    let _ = delete_value(&layout.toasts(), &toast_name(&undo.ours, &undo.ext));
    if let Some(before) = &undo.backup {
        let (backup, name) = (layout.backup(), format!(".{}", undo.ext));
        let _ = match before {
            Some(was) => set_value(&backup, Some(&name), Data::Text(was)),
            None => delete_value(&backup, &name),
        };
    }
    Ok(())
}

/// 备份里一条也没有了，键也不留。
fn tidy_backup(layout: &Layout) {
    let backup = layout.backup();
    if value_names(&backup).is_ok_and(|rest| rest.is_empty()) {
        let _ = delete_key(&backup);
    }
}

/// 把已动过的扩展名全撤回；返回没撤回成的（每项一句话）。
fn roll_back(layout: &Layout, sys: &dyn System, sid: &str, done: &[Undo]) -> Vec<String> {
    let stuck = done
        .iter()
        .filter_map(|undo| {
            put_back(layout, sys, sid, undo)
                .err()
                .map(|why| tr_fmt!(".{ext}：{why}", ext = undo.ext, why = why))
        })
        .collect();
    tidy_backup(layout);
    sys.changed();
    stuck
}

/// 中途出错：把已动过的撤回，错误里带上原因（撤回也出了问题的一并说）。
fn abort(layout: &Layout, sys: &dyn System, sid: &str, done: &[Undo], why: String) -> String {
    let stuck = roll_back(layout, sys, sid, done);
    if stuck.is_empty() {
        tr_fmt!("{why}；已撤回刚才改的", why = why)
    } else {
        tr_fmt!(
            "{why}；撤回时又出错：{stuck}",
            why = why,
            stuck = stuck.join(clause_sep())
        )
    }
}

/// 设成默认：`chosen` 里的格式，在 `enabled`（这个构建打得开的类别与扩展名）里挑。
///
/// 先登记（系统要认得 ProgID 才肯用），逐个扩展名记下原来的程序、再改写，改完逐个问系统认不认。
/// 系统不认的撤回，认的留下；一个也没成就返回错误，说明原因。
pub(super) fn claim_with(
    layout: &Layout,
    sys: &dyn System,
    exe: &Path,
    enabled: &[(&Family, Vec<&str>)],
    chosen: &Selection,
) -> Result<Claimed, String> {
    let sid = sys.sid()?;
    if let Some(why) = sys.refusal(&sid) {
        return Err(why);
    }
    let picks: Vec<_> = enabled
        .iter()
        .filter(|(family, _)| chosen.contains(family.id))
        .collect();
    if picks.is_empty() {
        return Err(tr("这个构建打不开所选的格式，没有可设的").into());
    }
    // ProgID 与“可选的默认程序”条目得先在，系统才认
    apply(&register_plan(layout, exe, enabled))
        .map_err(|e| tr_fmt!("无法写入注册表：{e}", e = e))?;

    let mut result = Claimed::default();
    let mut done: Vec<Undo> = Vec::new();
    let backup = layout.backup();
    for (family, exts) in picks {
        let ours = prog_id(family);
        for ext in exts {
            let current = read_text(&layout.user_choice(ext), Some("ProgId"));
            // 已经是 pikna、系统也认的，不去动它（也就没有什么要记、要撤回的）
            if current.as_deref() == Some(ours.as_str()) && is_default(sys, ext, &ours) {
                result.already.push((*ext).to_owned());
                continue;
            }
            let prev = current.filter(|p| !p.starts_with(OURS));
            // 备份记“最近一次不是 pikna 的默认程序”：这回的当前值若不是 pikna，就以它为准（可能是用户
            // 在上次恢复之前又换过的）；是 pikna 或没有选过，就保留已有的备份，没有才记一条“原来没有”
            let name = format!(".{ext}");
            let before = read_text(&backup, Some(&name));
            let remember = match (&prev, &before) {
                (Some(p), _) => Some(p.as_str()),
                (None, None) => Some(""),
                (None, Some(_)) => None,
            };
            // 先登记进撤回表再动手：写到一半出错，也能撤回
            done.push(Undo {
                ext: (*ext).to_owned(),
                ours: ours.clone(),
                prev: prev.clone(),
                backup: remember.map(|_| before.clone()),
            });
            if let Some(value) = remember {
                if let Err(code) = set_value(&backup, Some(&name), Data::Text(value)) {
                    return Err(abort(layout, sys, &sid, &done, fail(&backup, code)));
                }
            }
            if let Err(why) = write_choice(layout, &sid, ext, &ours) {
                return Err(abort(layout, sys, &sid, &done, why));
            }
            // 系统“提示过用户了”的记号：不写也无妨，写上免得它又弹提示
            let _ = set_value(
                &layout.toasts(),
                Some(&toast_name(&ours, ext)),
                Data::Dword(0),
            );
        }
    }
    sys.changed();

    // 逐个问系统认不认；不认的撤回，认的留下
    let mut rejected: Vec<Undo> = Vec::new();
    for undo in done {
        match sys.effective_default(&undo.ext) {
            Ok(now) if now.eq_ignore_ascii_case(&undo.ours) => result.set.push(undo.ext),
            Ok(now) => {
                let shown = if now.is_empty() {
                    tr("没有默认程序")
                } else {
                    &now
                };
                result.refused.push((
                    undo.ext.clone(),
                    tr_fmt!("系统认的仍是 {shown}", shown = shown),
                ));
                rejected.push(undo);
            }
            Err(why) => {
                result.refused.push((undo.ext.clone(), why));
                rejected.push(undo);
            }
        }
    }
    result.stuck = roll_back(layout, sys, &sid, &rejected);
    if result.count() == 0 {
        return Err(refused_everything(&result));
    }
    Ok(result)
}

/// 系统认这个扩展名的默认程序就是 `prog_id` 吗？
fn is_default(sys: &dyn System, ext: &str, prog_id: &str) -> bool {
    sys.effective_default(ext)
        .is_ok_and(|now| now.eq_ignore_ascii_case(prog_id))
}

/// 一个都没成：把原因讲清楚。
fn refused_everything(result: &Claimed) -> String {
    let shown: Vec<String> = result
        .refused
        .iter()
        .take(3)
        .map(|(ext, why)| tr_fmt!(".{ext}（{why}）", ext = ext, why = why))
        .collect();
    let mut text = tr_fmt!(
        "系统没有采用写进去的设置，已撤回：{}。这是实验性做法，在这台电脑上行不通",
        shown.join(list_sep())
    );
    if !result.stuck.is_empty() {
        text.push_str(&tr_fmt!(
            "；撤回时又出错：{}",
            result.stuck.join(clause_sep())
        ));
    }
    text
}

/// 换回设成默认之前的程序（按 [`claim_with`] 记下的备份）。
pub(super) fn restore_with(layout: &Layout, sys: &dyn System) -> Result<Restored, String> {
    let backup = layout.backup();
    let names = value_names(&backup).map_err(|c| fail(&backup, c))?;
    let mut result = Restored::default();
    if names.is_empty() {
        return Ok(result);
    }
    let sid = sys.sid()?;
    for name in names {
        let ext = name.trim_start_matches('.').to_owned();
        if ext.is_empty() {
            continue;
        }
        let was = read_text(&backup, Some(&name)).unwrap_or_default();
        let key = layout.user_choice(&ext);
        match read_text(&key, Some("ProgId")) {
            // 还是 pikna：换回去
            Some(now) if now.starts_with(OURS) => {
                match put_back_from_backup(layout, sys, &sid, &ext, &was) {
                    Ok(true) => result.back.push(ext.clone()),
                    Ok(false) => result.gone.push((ext.clone(), was)),
                    Err(why) => {
                        // 这条备份留着，下次还能再试
                        result.failed.push((ext, why));
                        continue;
                    }
                }
                let _ = delete_value(&layout.toasts(), &toast_name(&now, &ext));
            }
            // 用户后来自己换过了（或者已经清掉）：不碰
            _ => result.changed.push(ext.clone()),
        }
        let _ = delete_value(&backup, &name);
    }
    tidy_backup(layout);
    sys.changed();
    Ok(result)
}

/// 把一个还是 pikna 的扩展名换回备份里的程序。返回 `false` 表示原来的程序已经不在了，只能留给系统。
fn put_back_from_backup(
    layout: &Layout,
    sys: &dyn System,
    sid: &str,
    ext: &str,
    was: &str,
) -> Result<bool, String> {
    let key = layout.user_choice(ext);
    delete_key(&key).map_err(|c| fail(&key, c))?;
    if was.is_empty() {
        // 原来就没选过：删掉就回到系统自己的默认
        Ok(true)
    } else if sys.knows(was) {
        write_choice(layout, sid, ext, was).map(|()| true)
    } else {
        Ok(false)
    }
}

/// 记着多少个扩展名可以恢复。
pub(super) fn backed_up_with(layout: &Layout) -> usize {
    value_names(&layout.backup()).map_or(0, |names| names.len())
}

/// 把 `chosen` 里的格式设成 pikna 的默认程序（实验性）。
/// 失败返回原因，调用方应退回到“登记 + 打开系统设置”。
pub fn claim(exe: &Path, chosen: &Selection) -> Result<Claimed, String> {
    let _com = Apartment::enter();
    claim_with(&Layout::real(), &Real, exe, &enabled_families(), chosen)
}

/// 换回原来的默认程序。
pub fn restore() -> Result<Restored, String> {
    let _com = Apartment::enter();
    restore_with(&Layout::real(), &Real)
}

/// 还记着多少个扩展名的原默认程序，也就是 [`restore`] 能恢复几个。
pub fn backed_up() -> usize {
    backed_up_with(&Layout::real())
}

#[cfg(test)]
mod tests;
