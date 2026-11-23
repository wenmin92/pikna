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

#[cfg(any(not(windows), test))]
mod tools;

use std::path::PathBuf;
use std::time::Duration;

use imago_raster::Bitmap;

use crate::encode::{self, Format, Frame, Options};

/// 一份 24 位 DIB 的字节数上限：再大的图一份位图就要吃掉太多内存，位图头里的大小字段也只有 32 位。
const MAX_DIB: usize = 1 << 30;
/// 读剪贴板里的文字最多读多少字节：文字框装不下那么多，再长的也没必要全读进来。
const MAX_TEXT: usize = 1 << 20;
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
        .ok_or_else(|| format!("图像太大（{}×{}），放不进剪贴板", bmp.w, bmp.h))?;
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

/// 把文件（不是文件内容）放进剪贴板，像在文件管理器里复制一样。
pub fn put_files(owner: usize, paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("没有要复制的文件".into());
    }
    sys::put_files(owner, paths)
}

#[cfg(windows)]
mod sys {
    use std::io;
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

    use super::{hdrop_for, text_from_utf16, utf16_bytes, Image, MAX_TEXT};

    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_HDROP: u32 = 15;
    /// “Preferred DropEffect”的值：复制（而不是剪切）。
    const DROPEFFECT_COPY: u32 = 1;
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
                    return Err(format!("无法清空剪贴板：{}", io::Error::last_os_error()));
                }
                return Ok(guard);
            }
            if attempt + 1 < OPEN_TRIES {
                thread::sleep(OPEN_GAP);
            }
        }
        Err("别的程序正占用着剪贴板，请稍后再试".into())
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
                return Err("内存不够，放不进剪贴板".into());
            }
            let dst = GlobalLock(handle);
            if dst.is_null() {
                GlobalFree(handle);
                return Err("内存不够，放不进剪贴板".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                let why = io::Error::last_os_error();
                GlobalFree(handle);
                return Err(format!("写入剪贴板失败：{why}"));
            }
        }
        Ok(())
    }

    pub fn put_image(owner: usize, image: &Image) -> Result<(), String> {
        let png = image.png.as_deref();
        let dib = image.dib.as_deref();
        if png.is_none() && dib.is_none() {
            return Err("没有可复制的图像数据".into());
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

    pub fn put_files(owner: usize, paths: &[PathBuf]) -> Result<(), String> {
        let _open = open(owner)?;
        set(CF_HDROP, &hdrop_for(paths))?;
        set(
            registered("Preferred DropEffect")?,
            &DROPEFFECT_COPY.to_le_bytes(),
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
                return Err("无法读取剪贴板里的文字".into());
            }
            let units = bytes.min(MAX_TEXT) / 2;
            let text = text_from_utf16(std::slice::from_raw_parts(ptr.cast::<u16>(), units));
            GlobalUnlock(handle);
            Ok(Some(text))
        }
    }
}

#[cfg(not(windows))]
mod sys {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Duration;

    use super::tools::{self, file_payload, macos_files_script, macos_image_script};
    use super::{Image, MAX_TEXT};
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
        let png = image.png.as_deref().ok_or("没有可复制的图像数据")?;
        if !cfg!(target_os = "macos") {
            return linux_put("image/png", png);
        }
        // osascript 读不了标准输入里的图，先落一个临时文件
        let tmp = std::env::temp_dir().join(format!("imago-copy-{}.png", std::process::id()));
        fs::write(&tmp, png).map_err(|e| format!("无法写临时文件：{e}"))?;
        let result = osascript(macos_image_script(&tmp));
        let _ = fs::remove_file(&tmp);
        result
    }

    pub fn put_files(_owner: usize, paths: &[PathBuf]) -> Result<(), String> {
        if cfg!(target_os = "macos") {
            return osascript(macos_files_script(paths));
        }
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let (mime, data) = file_payload(&desktop, paths);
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
}

#[cfg(test)]
mod tests;
