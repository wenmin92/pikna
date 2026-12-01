//! 剪贴板：把当前图像或文件放进系统剪贴板，好粘贴到别的程序里；文字框里的复制、粘贴也走这里
//! （[`put_text`]、[`get_text`]，Windows 用 CF_UNICODETEXT，其他平台用同一批命令行程序，macOS 用
//! pbcopy / pbpaste）。
//!
//! Windows 直接用系统接口。图像放一份 24 位 DIB（透明处叠白，所有程序都认；系统会据此补出
//! CF_BITMAP 与 CF_DIBV5），带透明度的再附一份 PNG（浏览器、Office、GIMP 等认它，透明度不丢）；
//! 文件放 CF_HDROP 并标明“复制”，与资源管理器里的 Ctrl+C 一样，可以直接粘贴到资源管理器、
//! 邮件与聊天窗口。
//!
//! 其他平台不绑定窗口系统的库，借系统里现成的命令行程序：Linux 用 wl-copy 或 xclip，
//! macOS 用 osascript（和文件对话框一个路数，见 `dialogs`；这部分在 [`tools`]）。
//!
//! 大图编码要几秒，所以先 [`prepare`] 好再 [`put_image`]，两步都该在后台线程里做。
//! 数据的拼装（DIB、HDROP、URI 列表、命令行）都是纯函数，在任何平台上都能测试。
//!
//! 反过来，[`read`] 看剪贴板里有什么能打开的：文件管理器里复制的文件（Windows 的 CF_HDROP、
//! Linux 的文件地址列表、macOS 的 Finder 文件），或者图像本身（截图、浏览器里“复制图片”：
//! Windows 的 PNG 与 CF_DIB，Linux 的 `image/*` 类型，macOS 的 PNG 与 TIFF）。它可能被别的程序拖住
//! （远程桌面、延迟渲染的剪贴板），所以也该在后台线程里做。

#[cfg(any(not(windows), test))]
mod tools;

mod text_paths;
pub use text_paths::paths_in_text;

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use pikna_raster::Bitmap;

use crate::encode::{self, Format, Frame, Options};
#[cfg(any(windows, test))]
use crate::i18n::{n_, Msg};
use crate::i18n::{tr, tr_fmt};

/// 一份 24 位 DIB 的字节数上限：再大的图一份位图就要吃掉太多内存，位图头里的大小字段也只有 32 位。
const MAX_DIB: usize = 1 << 30;
/// 读剪贴板里的文字最多读多少字节：文字框装不下那么多，再长的也没必要全读进来。
const MAX_TEXT: usize = 1 << 20;
/// 读剪贴板里的一幅图最多读多少字节：再大的不是正常的截图或网页上的图，也怕一口气吃光内存。
const MAX_IMAGE: usize = 1 << 29;
/// 文件头的字节数（BITMAPFILEHEADER）。
#[cfg(any(windows, test))]
const BMP_FILE_HEADER: usize = 14;
/// DIB 里透明处叠的底色。
const WHITE: u32 = 0xFF_FFFF;
/// 位图信息头（BITMAPINFOHEADER）的字节数。
const DIB_HEADER: usize = 40;

/// 预先编好的、要放进剪贴板的图像。
pub struct Image {
    /// 24 位 DIB（只有 Windows 要）。
    #[cfg_attr(not(windows), allow(dead_code))]
    dib: Option<Vec<u8>>,
    /// PNG：Windows 上带透明度的图才附一份；其他平台总要这一份。
    png: Option<Vec<u8>>,
    pub w: usize,
    pub h: usize,
}

/// 把位图编成各平台要的样子。
pub fn prepare(bmp: &Bitmap) -> Result<Image, String> {
    let dib = cfg!(windows).then(|| dib_24(bmp)).transpose()?;
    let png = (!cfg!(windows) || !bmp.opaque)
        .then(|| png_bytes(bmp))
        .transpose()?;
    Ok(Image {
        dib,
        png,
        w: bmp.w,
        h: bmp.h,
    })
}

fn png_bytes(bmp: &Bitmap) -> Result<Vec<u8>, String> {
    let frame = Frame {
        bmp,
        delay: Duration::ZERO,
    };
    encode::encode(&[frame], Format::Png, &Options::default())
}

/// 一幅 `w`×`h` 的 24 位 DIB 的（行距，总字节数）；空图或大得放不下就是 `None`。
fn dib_layout(w: usize, h: usize) -> Option<(usize, usize)> {
    let limit = i32::MAX as usize;
    if w == 0 || h == 0 || w > limit || h > limit {
        return None;
    }
    // 每行补齐到 4 字节
    let stride = w.checked_mul(3)?.checked_add(3)? & !3;
    let total = stride.checked_mul(h)?.checked_add(DIB_HEADER)?;
    (total <= MAX_DIB).then_some((stride, total))
}

/// 位图 → 24 位 DIB：信息头加自下而上的 BGR 行；透明处叠在白色上。
fn dib_24(bmp: &Bitmap) -> Result<Vec<u8>, String> {
    let (stride, total) = dib_layout(bmp.w, bmp.h)
        .ok_or_else(|| tr_fmt!("图像太大（{}×{}），放不进剪贴板", bmp.w, bmp.h))?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&(DIB_HEADER as u32).to_le_bytes()); // biSize
    out.extend_from_slice(&(bmp.w as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(bmp.h as i32).to_le_bytes()); // biHeight：正数表示自下而上
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&24u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression：BI_RGB
    out.extend_from_slice(&((total - DIB_HEADER) as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&[0; 16]); // 分辨率与调色板的四项：都不用
    let pad = stride - bmp.w * 3;
    let mut row = Vec::with_capacity(bmp.w * 3);
    for y in (0..bmp.h).rev() {
        row.clear();
        bmp.push_rgb8_row_over(y, WHITE, &mut row);
        for px in row.chunks_exact_mut(3) {
            px.swap(0, 2); // RGB → BGR
        }
        out.extend_from_slice(&row);
        out.resize(out.len() + pad, 0);
    }
    debug_assert_eq!(out.len(), total);
    Ok(out)
}

/// 剪贴板里能打开的东西。
pub enum Content {
    /// 文件管理器里复制的文件（路径按剪贴板里的顺序）。
    Files(Vec<PathBuf>),
    /// 一幅图：编码后的字节，与解码器认格式用的扩展名（`png`、`bmp`……）。
    Image { data: Vec<u8>, format: &'static str },
}

/// 图像的字节动辄几十 MB，调试输出里不列它们。
impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Content::Files(paths) => f.debug_tuple("Files").field(paths).finish(),
            Content::Image { data, format } => f
                .debug_struct("Image")
                .field("bytes", &data.len())
                .field("format", format)
                .finish(),
        }
    }
}

/// 看剪贴板里有什么能打开的：文件优先（文件管理器里复制来的图像文件，打开的是原文件，
/// 能翻同一文件夹里的邻居、能无损旋转），其次是图像本身；都没有是 `Ok(None)`。
///
/// `owner` 是主窗口的系统句柄（用不上就给 0）。
pub fn read(owner: usize) -> Result<Option<Content>, String> {
    sys::read(owner)
}

/// 剪贴板里的 CF_DIB（信息头与像素，没有文件头）→ 一个完整的 BMP 文件：补上 14 字节的文件头，
/// 像素从哪里开始要算上信息头、掩码与调色板。认得的信息头：40、52、56、108、124 字节。
///
/// 一次就把整份数据拷进新的缓冲区（图可能有几百 MB），不先另存一份再拼。
#[cfg(any(windows, test))]
fn bmp_from_dib(dib: &[u8]) -> Result<Vec<u8>, String> {
    const BAD: Msg = n_("剪贴板里的位图数据不完整");
    let u16_at = |at: usize| {
        dib.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| {
        dib.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let header = u32_at(0).ok_or(BAD.tr())? as usize;
    if !matches!(header, 40 | 52 | 56 | 108 | 124) {
        return Err(tr_fmt!(
            "不认得的位图格式（信息头 {header} 字节）",
            header = header
        ));
    }
    let bits = u16_at(14).ok_or(BAD.tr())?;
    let compression = u32_at(16).ok_or(BAD.tr())?;
    let colors = u32_at(32).ok_or(BAD.tr())? as usize;
    // 40 字节的旧式信息头后面另跟颜色掩码（BI_BITFIELDS 三个，BI_ALPHABITFIELDS 四个）；
    // 更长的信息头里已经含着它们
    let masks = match (header, compression) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    // 调色板：256 色以内的图按颜色数（没写就是满的），真彩色图里的只是给显示器挑色用的参考
    let palette = match bits {
        1..=8 => match colors {
            0 => 1usize << bits,
            n => n.min(1usize << bits),
        },
        _ => colors,
    }
    .checked_mul(4)
    .ok_or(BAD.tr())?;
    let pixels_at = BMP_FILE_HEADER
        .checked_add(header + masks)
        .and_then(|n| n.checked_add(palette))
        .filter(|&n| n <= BMP_FILE_HEADER + dib.len())
        .ok_or(BAD.tr())?;
    let total = BMP_FILE_HEADER + dib.len();
    // 文件头里的大小与偏移只有 32 位（调用方已经把数据限制在 `MAX_IMAGE` 以内，这里只是不靠它）
    let (size, offset) = (
        u32::try_from(total).map_err(|_| BAD.tr())?,
        u32::try_from(pixels_at).map_err(|_| BAD.tr())?,
    );
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // 保留字
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(dib);
    Ok(out)
}

/// CF_HDROP 的内容：DROPFILES 头（20 字节，路径是 UTF-16），接着每条路径以 NUL 结尾，
/// 整个列表再以一个 NUL 收尾。
#[cfg(any(windows, test))]
fn hdrop_bytes(paths: &[Vec<u16>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&20u32.to_le_bytes()); // pFiles：路径从哪里开始
    out.extend_from_slice(&[0; 8]); // pt：落点，不用
    out.extend_from_slice(&0u32.to_le_bytes()); // fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide：路径是 UTF-16
    for path in paths {
        for unit in path {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// 路径转成放进 HDROP 的 UTF-16：去掉 `\\?\` 前缀（不少程序不认），网络路径 `\\?\UNC\` 还原成 `\\`。
/// 设壁纸时系统接口也认这种写法（见 [`super::wallpaper`]）。
#[cfg(any(windows, test))]
pub(super) fn drop_path(path: &str) -> Vec<u16> {
    let plain = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    };
    plain.encode_utf16().collect()
}

/// 把文件放进剪贴板需要的 HDROP 数据。
#[cfg(any(windows, test))]
fn hdrop_for(paths: &[PathBuf]) -> Vec<u8> {
    let wide: Vec<Vec<u16>> = paths
        .iter()
        .map(|p| drop_path(&p.to_string_lossy()))
        .collect();
    hdrop_bytes(&wide)
}

/// 文字 → 放进 CF_UNICODETEXT 的数据：UTF-16（小端），以一个 NUL 收尾。
#[cfg(any(windows, test))]
fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// CF_UNICODETEXT 的内容 → 文字：到第一个 NUL 为止（内存块往往比文字长）；坏掉的代理对换成 �。
#[cfg(any(windows, test))]
fn text_from_utf16(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// 把图像放进剪贴板（`owner` 是主窗口的系统句柄，Windows 要靠它当剪贴板的主人）。
pub fn put_image(owner: usize, image: &Image) -> Result<(), String> {
    sys::put_image(owner, image)
}

/// 把文字放进剪贴板（会替换掉剪贴板里原有的东西）。
pub fn put_text(owner: usize, text: &str) -> Result<(), String> {
    sys::put_text(owner, text)
}

/// 取剪贴板里的文字（太长的只取开头一段）；里面没有文字是 `Ok(None)`。
pub fn get_text(owner: usize) -> Result<Option<String>, String> {
    sys::get_text(owner)
}

/// 文件放进剪贴板时标明的用意：到别处粘贴，是复制一份，还是把原文件移过去（剪切）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Copy,
    Move,
}

/// Windows 剪贴板里“Preferred DropEffect”的值：1 是复制、2 是移动（剪切）。
#[cfg(any(windows, test))]
fn drop_effect(effect: Effect) -> u32 {
    match effect {
        Effect::Copy => 1,
        Effect::Move => 2,
    }
}

/// 把文件（不是文件内容）放进剪贴板，像在文件管理器里复制（或剪切）一样；
/// 剪切时粘贴的那一头才真的移动文件，这里什么也不动。
///
/// macOS 的访达没有“剪切文件”，只有复制之后在目的地选“移动到这里”（Option+Command+V）：
/// 所以那里放进去的就是复制，由调用方告诉用户怎么移。
pub fn put_files(owner: usize, paths: &[PathBuf], effect: Effect) -> Result<(), String> {
    if paths.is_empty() {
        return Err(match effect {
            Effect::Copy => tr("没有要复制的文件"),
            Effect::Move => tr("没有要剪切的文件"),
        }
        .into());
    }
    sys::put_files(owner, paths, effect)
}

#[cfg(windows)]
mod sys {
    use std::ffi::OsString;
    use std::io;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::thread;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{GlobalFree, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows_sys::Win32::UI::Shell::DragQueryFileW;

    use super::{
        bmp_from_dib, drop_effect, hdrop_for, text_from_utf16, utf16_bytes, Content, Effect, Image,
        MAX_IMAGE, MAX_TEXT,
    };
    use crate::i18n::{tr, tr_fmt};

    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    /// 剪贴板里复制了成千上万个文件时，只看头这么多个：粘贴只会打开其中一个。
    const MAX_FILES: u32 = 256;
    /// 别的程序（剪贴板管理器、远程桌面）正好占着剪贴板时，最多重试几次、每次隔多久。
    const OPEN_TRIES: u32 = 12;
    const OPEN_GAP: Duration = Duration::from_millis(25);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 打开着的剪贴板；丢掉就关上。
    struct Open;

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: `Open` 只在 `OpenClipboard` 成功之后才会建出来，这个线程正占着剪贴板。
            unsafe {
                CloseClipboard();
            }
        }
    }

    /// 打开剪贴板；`empty` 为真还要清空它，让 `owner` 成为它的主人（没有主人的剪贴板写不进东西）。
    fn open_with(owner: usize, empty: bool) -> Result<Open, String> {
        for attempt in 0..OPEN_TRIES {
            // SAFETY: 句柄只是个编号：不是有效窗口时调用会失败，不会出别的事。
            if unsafe { OpenClipboard(owner as HWND) } != 0 {
                let guard = Open;
                // SAFETY: 剪贴板已由本线程打开。
                if empty && unsafe { EmptyClipboard() } == 0 {
                    return Err(tr_fmt!("无法清空剪贴板：{}", io::Error::last_os_error()));
                }
                return Ok(guard);
            }
            if attempt + 1 < OPEN_TRIES {
                thread::sleep(OPEN_GAP);
            }
        }
        Err(tr("别的程序正占用着剪贴板，请稍后再试").into())
    }

    /// 打开并清空剪贴板，准备往里写。
    fn open(owner: usize) -> Result<Open, String> {
        open_with(owner, true)
    }

    fn registered(name: &str) -> Result<u32, String> {
        // SAFETY: 名字以 0 结尾，调用期间有效。
        let id = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        if id == 0 {
            Err(format!(
                "无法登记剪贴板格式 {name}：{}",
                io::Error::last_os_error()
            ))
        } else {
            Ok(id)
        }
    }

    /// 把 `bytes` 拷进一块全局内存交给剪贴板；成功后这块内存归系统，失败就自己释放。
    fn set(format: u32, bytes: &[u8]) -> Result<(), String> {
        // SAFETY: 分配的内存在锁住期间可写，长度正好是 `bytes.len()`；
        // `SetClipboardData` 成功后句柄归系统，之后不再碰；失败才由我们释放。
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if handle.is_null() {
                return Err(tr("内存不够，放不进剪贴板").into());
            }
            let dst = GlobalLock(handle);
            if dst.is_null() {
                GlobalFree(handle);
                return Err(tr("内存不够，放不进剪贴板").into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                let why = io::Error::last_os_error();
                GlobalFree(handle);
                return Err(tr_fmt!("写入剪贴板失败：{why}", why = why));
            }
        }
        Ok(())
    }

    pub fn put_image(owner: usize, image: &Image) -> Result<(), String> {
        let png = image.png.as_deref();
        let dib = image.dib.as_deref();
        if png.is_none() && dib.is_none() {
            return Err(tr("没有可复制的图像数据").into());
        }
        let _open = open(owner)?;
        // 先放更讲究的：多数程序取它认得的第一种格式
        if let Some(png) = png {
            set(registered("PNG")?, png)?;
        }
        if let Some(dib) = dib {
            set(CF_DIB, dib)?;
        }
        Ok(())
    }

    pub fn put_files(owner: usize, paths: &[PathBuf], effect: Effect) -> Result<(), String> {
        let _open = open(owner)?;
        set(CF_HDROP, &hdrop_for(paths))?;
        set(
            registered("Preferred DropEffect")?,
            &drop_effect(effect).to_le_bytes(),
        )
    }

    pub fn put_text(owner: usize, text: &str) -> Result<(), String> {
        let _open = open(owner)?;
        set(CF_UNICODETEXT, &utf16_bytes(text))
    }

    pub fn get_text(owner: usize) -> Result<Option<String>, String> {
        // SAFETY: 只是问有没有这种格式，不用先打开剪贴板。
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
            return Ok(None);
        }
        let _open = open_with(owner, false)?;
        // SAFETY: 剪贴板由本线程打开着。取到的句柄归剪贴板，只在锁住期间读，
        // 读的长度不超过 `GlobalSize`（再封顶 `MAX_TEXT`），读完解锁、不释放。
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return Ok(None);
            }
            let bytes = GlobalSize(handle);
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err(tr("无法读取剪贴板里的文字").into());
            }
            let units = bytes.min(MAX_TEXT) / 2;
            let text = text_from_utf16(std::slice::from_raw_parts(ptr.cast::<u16>(), units));
            GlobalUnlock(handle);
            Ok(Some(text))
        }
    }

    /// 取剪贴板里 `format` 的数据块（剪贴板得是打开着的），让 `look` 看一眼里面的字节；
    /// 没有这种格式、块是空的就是 `None`。
    fn with_block<T>(format: u32, look: impl FnOnce(&[u8]) -> T) -> Result<Option<T>, String> {
        // SAFETY: 剪贴板由本线程打开着。取到的句柄归剪贴板，只在锁住期间读，
        // 读的长度就是 `GlobalSize` 报的块大小，读完解锁、不释放。
        unsafe {
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return Ok(None);
            }
            let size = GlobalSize(handle);
            if size == 0 {
                return Ok(None);
            }
            if size > MAX_IMAGE {
                return Err(tr_fmt!("剪贴板里的数据太大（{} MB）", size >> 20));
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err(tr("无法读取剪贴板里的数据").into());
            }
            let out = look(std::slice::from_raw_parts(ptr.cast::<u8>(), size));
            GlobalUnlock(handle);
            Ok(Some(out))
        }
    }

    /// CF_HDROP 里的路径。交给系统的 `DragQueryFileW` 去读：ANSI 与 UTF-16 两种写法它都认。
    fn dropped_files() -> Vec<PathBuf> {
        // SAFETY: 剪贴板由本线程打开着；CF_HDROP 的句柄正是 `DragQueryFileW` 要的那种；
        // 缓冲区按它先报的字数留够，再加结尾的 NUL。
        unsafe {
            let hdrop = GetClipboardData(CF_HDROP);
            if hdrop.is_null() {
                return Vec::new();
            }
            let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
            (0..count.min(MAX_FILES))
                .filter_map(|i| {
                    let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0) as usize;
                    if len == 0 {
                        return None;
                    }
                    let mut buf = vec![0u16; len + 1];
                    let got = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32) as usize;
                    Some(PathBuf::from(OsString::from_wide(&buf[..got.min(len)])))
                })
                .collect()
        }
    }

    pub fn read(owner: usize) -> Result<Option<Content>, String> {
        let png = registered("PNG")?;
        // SAFETY: 只是问有没有这种格式，不用先打开剪贴板。
        let has = |format: u32| unsafe { IsClipboardFormatAvailable(format) } != 0;
        let (files, has_png, has_dib) = (has(CF_HDROP), has(png), has(CF_DIB));
        if !(files || has_png || has_dib) {
            return Ok(None);
        }
        let _open = open_with(owner, false)?;
        // 文件在前：打开的是原文件（微信、QQ 复制图片也会附一份文件）
        if files {
            let paths = dropped_files();
            if !paths.is_empty() {
                return Ok(Some(Content::Files(paths)));
            }
        }
        // 再是带透明度的 PNG，最后是所有程序都放的 DIB（系统会据任何一种位图格式补出它）
        if has_png {
            if let Some(data) = with_block(png, <[u8]>::to_vec)? {
                return Ok(Some(Content::Image {
                    data,
                    format: "png",
                }));
            }
        }
        if has_dib {
            if let Some(bmp) = with_block(CF_DIB, bmp_from_dib)? {
                return Ok(Some(Content::Image {
                    data: bmp?,
                    format: "bmp",
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(not(windows))]
mod sys {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use super::tools::{
        self, file_payload, macos_answer, macos_files_script, macos_image_script,
        macos_read_script, MacClip, Offer,
    };
    use super::{Content, Effect, Image, MAX_IMAGE, MAX_TEXT};
    use crate::i18n::{tr, tr_fmt};
    use crate::platform::runner::{run_capture, run_with_input, TOOL_TIMEOUT};

    /// 文字这么一点点，程序该立刻就好；等得比图像短，免得它卡住时界面跟着卡。
    const TEXT_TIMEOUT: Duration = Duration::from_secs(3);
    /// 剪贴板格式清单最多读多少字节：清单就是几行名字，再长的不是正常的清单。
    const MAX_LISTING: usize = 1 << 16;

    /// 用 Linux 的剪贴板程序放一份 `mime` 类型的数据。
    fn linux_put(mime: &str, data: &[u8]) -> Result<(), String> {
        let tool = tools::installed()?;
        run_with_input(
            Command::new(tool.program()).args(tool.args(mime)),
            data,
            TOOL_TIMEOUT,
        )
    }

    fn osascript(script: String) -> Result<(), String> {
        run_with_input(
            Command::new("osascript").arg("-e").arg(script),
            &[],
            TOOL_TIMEOUT,
        )
    }

    pub fn put_image(_owner: usize, image: &Image) -> Result<(), String> {
        let png = image.png.as_deref().ok_or(tr("没有可复制的图像数据"))?;
        if !cfg!(target_os = "macos") {
            return linux_put("image/png", png);
        }
        // osascript 读不了标准输入里的图，先落一个临时文件
        let tmp = std::env::temp_dir().join(format!("pikna-copy-{}.png", std::process::id()));
        fs::write(&tmp, png).map_err(|e| tr_fmt!("无法写临时文件：{e}", e = e))?;
        let result = osascript(macos_image_script(&tmp));
        let _ = fs::remove_file(&tmp);
        result
    }

    pub fn put_files(_owner: usize, paths: &[PathBuf], effect: Effect) -> Result<(), String> {
        if cfg!(target_os = "macos") {
            // 访达没有“剪切”，放进去的就是复制（见 `super::put_files`）
            return osascript(macos_files_script(paths));
        }
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let (mime, data) = file_payload(&desktop, paths, effect)?;
        linux_put(mime, data.as_bytes())
    }

    /// macOS 的 pbcopy / pbpaste 按环境里的语言设置认编码；从图形程序里启动时往往没有，要明说是 UTF-8。
    fn mac_tool(program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("LC_CTYPE", "UTF-8");
        cmd
    }

    pub fn put_text(_owner: usize, text: &str) -> Result<(), String> {
        let mut cmd = if cfg!(target_os = "macos") {
            mac_tool("pbcopy")
        } else {
            let tool = tools::installed()?;
            let mut cmd = Command::new(tool.program());
            cmd.args(tool.text_args());
            cmd
        };
        run_with_input(&mut cmd, text.as_bytes(), TEXT_TIMEOUT)
    }

    /// 先问一句剪贴板里有没有文字（只有 xclip 要这样，原因见 [`tools::Tool::list_args`]）。
    fn has_text(tool: tools::Tool) -> Result<bool, String> {
        let Some(args) = tool.list_args() else {
            return Ok(true);
        };
        let mut cmd = Command::new(tool.paste_program());
        cmd.args(args);
        // 清单读不出来（里面什么也没有时 xclip 就以失败退出）也就是没有文字
        let listing = run_capture(&mut cmd, TEXT_TIMEOUT, MAX_LISTING)?;
        Ok(listing.is_some_and(|bytes| tools::offers_text(&String::from_utf8_lossy(&bytes))))
    }

    pub fn get_text(_owner: usize) -> Result<Option<String>, String> {
        let mut cmd = if cfg!(target_os = "macos") {
            mac_tool("pbpaste")
        } else {
            let tool = tools::installed()?;
            if !has_text(tool)? {
                return Ok(None);
            }
            let mut cmd = Command::new(tool.paste_program());
            cmd.args(tool.paste_args());
            cmd
        };
        // 剪贴板里没有文字时，wl-paste、xclip 以失败退出，pbpaste 什么也不输出：都算没有文字
        let bytes = run_capture(&mut cmd, TEXT_TIMEOUT, MAX_TEXT)?;
        Ok(bytes
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .filter(|text| !text.is_empty()))
    }

    /// macOS 的 osascript 回答的是一句话（`file:路径`、`png`……），留这么多字节足够。
    const MAX_ANSWER: usize = 1 << 16;

    /// macOS：问 osascript 剪贴板里是什么；是图像它就写进一个临时文件，在这里读回来。
    fn mac_read() -> Result<Option<Content>, String> {
        // 被丢下的那次读取也许还在写它的文件：每次各用各的名字，新的一次不会读到旧的
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let tmp = std::env::temp_dir().join(format!(
            "pikna-paste-{}-{}.img",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let mut cmd = Command::new("osascript");
        cmd.arg("-e").arg(macos_read_script(&tmp));
        let result = match run_capture(&mut cmd, TOOL_TIMEOUT, MAX_ANSWER)? {
            None => Ok(None),
            Some(said) => match macos_answer(&String::from_utf8_lossy(&said)) {
                MacClip::File(path) => Ok(Some(Content::Files(vec![path]))),
                MacClip::Image(format) => fs::read(&tmp)
                    .map(|data| Some(Content::Image { data, format }))
                    .map_err(|e| tr_fmt!("无法读取剪贴板里的图像：{e}", e = e)),
                MacClip::Nothing => Ok(None),
            },
        };
        let _ = fs::remove_file(&tmp);
        result
    }

    pub fn read(_owner: usize) -> Result<Option<Content>, String> {
        if cfg!(target_os = "macos") {
            return mac_read();
        }
        let tool = tools::installed()?;
        let mut cmd = Command::new(tool.paste_program());
        cmd.args(tool.types_args());
        // 里面什么也没有时两个程序都以失败退出：没东西可读，不算出错
        let Some(listing) = run_capture(&mut cmd, TEXT_TIMEOUT, MAX_LISTING)? else {
            return Ok(None);
        };
        for offer in tools::offers(&String::from_utf8_lossy(&listing)) {
            let (mime, limit) = match &offer {
                Offer::Files { mime } => (mime, MAX_TEXT),
                Offer::Image { mime, .. } => (mime, MAX_IMAGE),
            };
            let mut cmd = Command::new(tool.paste_program());
            cmd.args(tool.fetch_args(mime));
            let Some(bytes) = run_capture(&mut cmd, TOOL_TIMEOUT, limit)? else {
                continue;
            };
            match offer {
                Offer::Files { .. } => {
                    let paths = tools::parse_uri_list(&String::from_utf8_lossy(&bytes));
                    if !paths.is_empty() {
                        return Ok(Some(Content::Files(paths)));
                    }
                }
                Offer::Image { format, .. } => {
                    if !bytes.is_empty() {
                        return Ok(Some(Content::Image {
                            data: bytes,
                            format,
                        }));
                    }
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod tests;
