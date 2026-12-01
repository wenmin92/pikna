//! GDI：把 WMF 转成 EMF。
//!
//! 系统自带这个转换（`SetWinMetaFileBits`），连 WMF 里藏着的 EMF（Windows 把 EMF 存成 WMF 时会把原来的
//! EMF 整个塞进注释记录）也认得出来还原。转出来的 EMF 同样要过 [`super::super::emf::clean`] 这一道筛。

use std::ptr;

use crate::i18n::tr;
use windows_sys::Win32::Graphics::Gdi::{
    DeleteEnhMetaFile, GetDC, GetEnhMetaFileBits, ReleaseDC, HENHMETAFILE, MM_ANISOTROPIC,
};
use windows_sys::Win32::System::DataExchange::{SetWinMetaFileBits, METAFILEPICT};

/// 转出来的 EMF 最大多少：真实的 WMF 转出来不会比原来大几倍，这个上限只是防坏数据。
const MAX_EMF: u32 = 512 << 20;

/// 把 WMF（没有可放置的头的那种）转成 EMF 的字节。`extent` 是画面的大小（0.01 毫米），
/// 没有就让系统自己定（按参考设备的一半，比例多半不对）。
pub(in super::super) fn wmf_to_emf(
    wmf: &[u8],
    extent: Option<(i32, i32)>,
) -> Result<Vec<u8>, String> {
    let len = u32::try_from(wmf.len()).map_err(|_| tr("WMF 太大").to_string())?;
    let picture = extent.map(|(x, y)| METAFILEPICT {
        mm: MM_ANISOTROPIC,
        xExt: x,
        yExt: y,
        hMF: ptr::null_mut(),
    });
    // SAFETY: `wmf` 在调用期间有效，`len` 就是它的长度；参考设备取自屏幕，用完当场还；
    // `picture` 活到调用之后，没有就传空指针（系统文档允许）。
    let converted = unsafe {
        let screen = GetDC(ptr::null_mut());
        if screen.is_null() {
            return Err(tr("拿不到显示设备，没法转换 WMF").into());
        }
        let picture = picture.as_ref().map_or(ptr::null(), ptr::from_ref);
        let converted = SetWinMetaFileBits(len, wmf.as_ptr(), screen, picture);
        ReleaseDC(ptr::null_mut(), screen);
        converted
    };
    if converted.is_null() {
        return Err(tr("系统打不开这份 WMF（文件有问题）").into());
    }
    let owned = Converted(converted);
    owned.bytes()
}

/// 系统给的 EMF 句柄：离开时释放。
struct Converted(HENHMETAFILE);

impl Converted {
    fn bytes(&self) -> Result<Vec<u8>, String> {
        // SAFETY: 句柄有效；传空缓冲区是问长度。
        let size = unsafe { GetEnhMetaFileBits(self.0, 0, ptr::null_mut()) };
        if size == 0 || size > MAX_EMF {
            return Err(tr("转换出来的 EMF 大小不对").into());
        }
        let mut bytes = vec![0u8; size as usize];
        // SAFETY: 缓冲区正好 `size` 字节。
        let got = unsafe { GetEnhMetaFileBits(self.0, size, bytes.as_mut_ptr()) };
        if got != size {
            return Err(tr("读不出转换后的 EMF").into());
        }
        Ok(bytes)
    }
}

impl Drop for Converted {
    fn drop(&mut self) {
        // SAFETY: 句柄是 `SetWinMetaFileBits` 给的，只在这里释放一次。
        unsafe { DeleteEnhMetaFile(self.0) };
    }
}
