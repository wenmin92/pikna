//! 画图元文件要用的系统部分：Windows 的 GDI（把 WMF 转成 EMF）与 GDI+（画）。
//! 别的系统没有对应的东西，两个入口都直接说画不了。

#[cfg(windows)]
mod gdi;
#[cfg(windows)]
mod gdip;

#[cfg(windows)]
pub(super) use gdi::wmf_to_emf;
#[cfg(windows)]
pub(super) use gdip::draw;

#[cfg(not(windows))]
use super::super::isolated::Rendered;
#[cfg(not(windows))]
use crate::i18n::{n_, Msg};

#[cfg(not(windows))]
const ABSENT: Msg = n_("图元文件要靠 Windows 自带的 GDI+ 才画得出来，这个系统上打不开");

/// 非 Windows：没有转换 WMF 的系统接口。
#[cfg(not(windows))]
pub(super) fn wmf_to_emf(_wmf: &[u8], _extent: Option<(i32, i32)>) -> Result<Vec<u8>, String> {
    Err(ABSENT.tr().into())
}

/// 非 Windows：没有画 EMF 的系统接口。
#[cfg(not(windows))]
pub(super) fn draw(_emf: &[u8], _frame: (i64, i64)) -> Result<Rendered, String> {
    Err(ABSENT.tr().into())
}
