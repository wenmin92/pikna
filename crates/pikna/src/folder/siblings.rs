//! 同级的文件夹：从眼前这个文件夹跳到上一个、下一个装着图像的同级文件夹；
//! 眼前打开的是压缩包时，同样的跳法在同一个文件夹里的压缩包之间走。
//!
//! 同级按名字自然排序（和翻页的默认顺序一致，不随图像的排序变）；没有图像的文件夹
//! 与点开头的隐藏文件夹直接跳过。读目录、探里面有没有图像都在调用的线程里做，
//! 所以探的个数有上限（[`MAX_PROBES`]）。

use std::path::{Path, PathBuf};

use super::{is_supported, natural_cmp};
use crate::archive;
use crate::guard;
use crate::i18n::tr;
use crate::source::{file_name, same_file};

/// 一次最多探多少个同级：有的目录下有成千上万个空文件夹，不能让界面卡在这里。
const MAX_PROBES: usize = 400;

/// 往哪个方向跳。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Previous,
    Next,
}

/// 跳到的地方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    /// 要打开的文件夹（或压缩包）。
    pub path: PathBuf,
    /// 是走到头之后从另一头绕过来的。
    pub wrapped: bool,
}

/// 跳不成的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// 眼前的文件夹没有上一级（磁盘的根目录），谈不上“同级”。
    NoParent,
    /// 同级没有别的装着图像的了。
    Alone,
    /// 已经走到那一头了，又不绕圈。
    End(Way),
}

impl Miss {
    /// 给人看的说明（要能放进窄窗口的信息条）；`archive` 说明眼前打开的是压缩包。
    pub fn why(self, archive: bool) -> String {
        // 文件夹与压缩包各写一句整话：别的语言里名词的单复数与词序都不一样，零件拼不出来
        match (self, archive) {
            (Miss::NoParent, _) => tr("这里是最上层，没有同级的文件夹"),
            (Miss::Alone, false) => tr("没有别的装着图像的文件夹"),
            (Miss::Alone, true) => tr("没有别的装着图像的压缩包"),
            (Miss::End(Way::Next), false) => tr("后面没有装着图像的文件夹了"),
            (Miss::End(Way::Next), true) => tr("后面没有装着图像的压缩包了"),
            (Miss::End(Way::Previous), false) => tr("前面没有装着图像的文件夹了"),
            (Miss::End(Way::Previous), true) => tr("前面没有装着图像的压缩包了"),
        }
        .into()
    }
}

/// 眼前打开的是不是压缩包（不是的话就是文件夹）。
pub fn is_archive_list(current: &Path) -> bool {
    !current.is_dir() && archive::is_archive(current)
}

/// 从 `current`（一个文件夹，或一个压缩包）往 `way` 方向找下一个装着图像的同级。
/// `wrap` 为真时走到头会从另一头接着找。
pub fn hop(current: &Path, way: Way, wrap: bool) -> Result<Hop, Miss> {
    let archive = is_archive_list(current);
    let parent = current
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or(Miss::NoParent)?;
    let mut peers = peers(parent, archive);
    // 先按写法找（省得对成百上千个同级逐个解析路径），找不到再认“同一个文件”（大小写、符号链接）
    let found = peers
        .iter()
        .position(|p| p == current)
        .or_else(|| peers.iter().position(|p| same_file(p, current)));
    let at = match found {
        Some(at) => at,
        None => {
            // 眼前这个读目录时没读到（没有权限、刚被改名）：自己补进去，位置才对得上
            peers.push(current.to_path_buf());
            sort_by_name(&mut peers);
            peers.iter().position(|p| p == current).unwrap_or(0)
        }
    };
    let n = peers.len();
    for step in 1..n.min(MAX_PROBES + 1) {
        let (index, wrapped) = match way {
            Way::Next => ((at + step) % n, at + step >= n),
            Way::Previous => ((at + n - step) % n, step > at),
        };
        if wrapped && !wrap {
            return Err(Miss::End(way));
        }
        if holds_images(&peers[index], archive) {
            return Ok(Hop {
                path: peers[index].clone(),
                wrapped,
            });
        }
    }
    // 只剩自己、或绕了一整圈都是空的：没有别的了；没绕圈就是一路走到了头
    if n == 1 || wrap {
        Err(Miss::Alone)
    } else {
        Err(Miss::End(way))
    }
}

/// `parent` 下的同级：文件夹，或（`archive`）压缩包；按名字自然排序，点开头的不算。
fn peers(parent: &Path, archive: bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut list: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| {
            if archive {
                !p.is_dir() && archive::is_archive(p)
            } else {
                p.is_dir()
            }
        })
        .collect();
    sort_by_name(&mut list);
    list
}

fn sort_by_name(list: &mut [PathBuf]) {
    list.sort_by(|a, b| natural_cmp(&file_name(a), &file_name(b)));
}

/// 里面有没有能显示的图像：文件夹看有没有一个受支持的文件，压缩包看能不能列出图像。
fn holds_images(path: &Path, archive: bool) -> bool {
    if archive {
        // 压缩包的目录是不可信的数据：解析库出了岔子也只算这个压缩包不行
        return guard::run_fallible(tr("读取压缩包"), || archive::list_images(path)).is_ok();
    }
    std::fs::read_dir(path).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|e| !e.file_type().is_ok_and(|kind| kind.is_dir()) && is_supported(&e.path()))
    })
}

#[cfg(test)]
mod tests;
