//! 注册表的几个小工具（Windows）：都是对 `HKEY_CURRENT_USER` 下的某个键做一件事，
//! 路径相对 `HKEY_CURRENT_USER`，用 `\` 隔开。登记（[`super::windows`]）与一键设为默认（[`super::claim`]）共用。

use std::ptr::{null, null_mut};

#[cfg(test)]
use windows_sys::Win32::System::Registry::RRF_RT_ANY;
use windows_sys::Win32::{
    Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, FILETIME,
    },
    System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW,
        RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_NONE, REG_OPTION_NON_VOLATILE,
        REG_SZ, RRF_RT_REG_SZ,
    },
};

use crate::platform::wide;

/// Win32 错误码。
pub(super) type Code = u32;

pub(super) fn ok_if(code: Code, also_fine: &[Code]) -> Result<(), Code> {
    if code == ERROR_SUCCESS || also_fine.contains(&code) {
        Ok(())
    } else {
        Err(code)
    }
}

/// 要删的东西本来就不存在，不算错。
pub(super) const MISSING: [Code; 2] = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND];

fn name_ptr(name: &Option<Vec<u16>>) -> *const u16 {
    name.as_ref().map_or(null(), |n| n.as_ptr())
}

/// 值的内容：文字、数字，或者没有数据。
pub(super) enum Data<'a> {
    Text(&'a str),
    Dword(u32),
    None,
}

/// 创建（已有就打开）键，写一个值。
pub(super) fn set_value(key: &str, name: Option<&str>, data: Data) -> Result<(), Code> {
    let key = wide(key);
    let name = name.map(wide);
    let mut hkey: HKEY = null_mut();
    // SAFETY: 路径以 0 结尾且在调用期间有效；其余指针为空或指向局部变量。
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        )
    };
    ok_if(code, &[])?;
    let code = match data {
        Data::Text(s) => {
            let w = wide(s);
            // SAFETY: `hkey` 刚打开；数据是以 0 结尾的 UTF-16，字节数把结尾的 0 也算上。
            unsafe {
                RegSetValueExW(
                    hkey,
                    name_ptr(&name),
                    0,
                    REG_SZ,
                    w.as_ptr().cast(),
                    (w.len() * 2) as u32,
                )
            }
        }
        Data::Dword(n) => {
            let bytes = n.to_le_bytes();
            // SAFETY: 同上；数据是四个字节的小端整数。
            unsafe {
                RegSetValueExW(
                    hkey,
                    name_ptr(&name),
                    0,
                    REG_DWORD,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            }
        }
        // SAFETY: 同上；没有数据，指针为空、长度为 0。
        Data::None => unsafe { RegSetValueExW(hkey, name_ptr(&name), 0, REG_NONE, null(), 0) },
    };
    // SAFETY: `hkey` 是上面成功打开的句柄，只关一次。
    unsafe { RegCloseKey(hkey) };
    ok_if(code, &[])
}

pub(super) fn delete_value(key: &str, name: &str) -> Result<(), Code> {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: 两个字符串都以 0 结尾且在调用期间有效。
    let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
    ok_if(code, &MISSING)
}

pub(super) fn delete_tree(key: &str) -> Result<(), Code> {
    let key = wide(key);
    // SAFETY: 路径以 0 结尾且在调用期间有效。
    let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
    ok_if(code, &MISSING)
}

/// 删一个没有子键的键，不递归。
///
/// 系统给已有的 `UserChoice` 加了“禁止写值”的权限，里面的值改不了，只能把整个键删掉再重建。
/// 删键本身只要删除权限，不依赖写值的权限，所以那个键用这个来删，比递归删除更稳。
pub(super) fn delete_key(key: &str) -> Result<(), Code> {
    let key = wide(key);
    // SAFETY: 路径以 0 结尾且在调用期间有效。
    let code = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, key.as_ptr()) };
    ok_if(code, &MISSING)
}

/// 打开键读一读；成功就把句柄交给 `read`，用完关掉。键不存在是 `Err`。
fn with_key<T>(key: &str, read: impl FnOnce(HKEY) -> T) -> Result<T, Code> {
    let key = wide(key);
    let mut hkey: HKEY = null_mut();
    // SAFETY: 路径以 0 结尾且在调用期间有效；句柄成功才用、用完只关一次。
    unsafe {
        let code = RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut hkey);
        ok_if(code, &[])?;
        let out = read(hkey);
        RegCloseKey(hkey);
        Ok(out)
    }
}

#[cfg(test)]
pub(super) fn key_exists(key: &str) -> bool {
    with_key(key, |_| ()).is_ok()
}

#[cfg(test)]
pub(super) fn value_exists(key: &str, name: &str) -> bool {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: 字符串以 0 结尾；不取数据，只问有没有。
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            null_mut(),
            null_mut(),
        )
    };
    code == ERROR_SUCCESS
}

/// 读字符串值（`name` 为 `None` 读键的默认值）。键或值不在、不是字符串、长过 1024 个字符都是 `None`。
pub(super) fn read_text(key: &str, name: Option<&str>) -> Option<String> {
    let (key, name) = (wide(key), name.map(wide));
    let mut buf = vec![0u16; 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: 缓冲区长度与 `bytes` 一致；字符串以 0 结尾。
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name_ptr(&name),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let units = (bytes as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..units]))
}

/// 键最后写入的时间：FILETIME（1601 年起，每刻度 100 纳秒）。
pub(super) fn last_write(key: &str) -> Result<u64, Code> {
    with_key(key, |hkey| {
        let mut time = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        // SAFETY: `hkey` 有效；除最后写入时间之外，其余参数都不要，传空。
        let code = unsafe {
            RegQueryInfoKeyW(
                hkey,
                null_mut(),
                null_mut(),
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut time,
            )
        };
        ok_if(code, &[])
            .map(|()| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime))
    })?
}

/// 键下每个值的名字（默认值的名字是空串）；没有这个键就是空的。
pub(super) fn value_names(key: &str) -> Result<Vec<String>, Code> {
    // 值名最长 16383 个字符
    const MAX_NAME: usize = 16_384;
    let found = with_key(key, |hkey| -> Result<Vec<String>, Code> {
        let mut names = Vec::new();
        let mut buf = vec![0u16; MAX_NAME];
        for index in 0.. {
            let mut len = MAX_NAME as u32;
            // SAFETY: 名字缓冲区的长度与 `len` 一致；类型、数据都不要，传空。
            let code = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    buf.as_mut_ptr(),
                    &mut len,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if code == ERROR_NO_MORE_ITEMS {
                break;
            }
            ok_if(code, &[])?;
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        Ok(names)
    });
    match found {
        Ok(names) => names,
        Err(code) if MISSING.contains(&code) => Ok(Vec::new()),
        Err(code) => Err(code),
    }
}
