use std::ffi::OsString;
use std::io::Cursor;
use std::path::Path;

use super::tools::{
    file_payload, macos_files_script, macos_image_script, missing_hint, offers_text, pick, Tool,
};
use super::*;

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

// ---------- DIB ----------

#[test]
fn a_dib_has_the_header_then_bottom_up_bgr_rows_padded_to_four_bytes() {
    // 2×2：上排红、绿；下排蓝、白
    let bmp = Bitmap::from_rgba8(
        2,
        2,
        &[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ],
    );
    let dib = dib_24(&bmp).unwrap();
    assert_eq!(u32_at(&dib, 0), 40, "biSize");
    assert_eq!(u32_at(&dib, 4), 2, "biWidth");
    assert_eq!(u32_at(&dib, 8), 2, "biHeight：正数是自下而上");
    assert_eq!(u16::from_le_bytes([dib[12], dib[13]]), 1, "biPlanes");
    assert_eq!(u16::from_le_bytes([dib[14], dib[15]]), 24, "biBitCount");
    assert_eq!(u32_at(&dib, 16), 0, "BI_RGB");
    assert_eq!(u32_at(&dib, 20), 16, "两行，每行 6 字节补到 8");
    assert_eq!(&dib[24..40], &[0; 16], "分辨率与调色板都不用");
    assert_eq!(dib.len(), 40 + 16);
    // 下面一排先写：蓝、白（BGR 顺序），补 2 个字节
    assert_eq!(&dib[40..48], &[255, 0, 0, 255, 255, 255, 0, 0]);
    // 然后是上面一排：红、绿
    assert_eq!(&dib[48..56], &[0, 0, 255, 0, 255, 0, 0, 0]);
}

#[test]
fn every_width_pads_its_rows_to_a_multiple_of_four() {
    for (w, stride) in [(1usize, 4usize), (2, 8), (3, 12), (4, 12), (5, 16), (8, 24)] {
        let bmp = Bitmap::from_rgb8(w, 3, &vec![7u8; w * 9]);
        let dib = dib_24(&bmp).unwrap();
        assert_eq!(dib.len(), 40 + stride * 3, "宽 {w}");
        assert_eq!(u32_at(&dib, 20) as usize, stride * 3, "宽 {w}");
    }
}

#[test]
fn transparent_pixels_are_laid_over_white() {
    let bmp = Bitmap::from_rgba8(3, 1, &[10, 20, 30, 0, 0, 0, 0, 128, 1, 2, 3, 255]);
    let dib = dib_24(&bmp).unwrap();
    assert_eq!(&dib[40..43], &[255, 255, 255], "全透明就是白");
    // 半透明的黑盖在白上：约 127
    assert!(
        dib[43..46].iter().all(|&v| (126..=128).contains(&v)),
        "{:?}",
        &dib[43..46]
    );
    assert_eq!(&dib[46..49], &[3, 2, 1], "不透明的保持原色（BGR）");
}

#[test]
fn a_dib_is_refused_for_empty_or_huge_pictures() {
    assert_eq!(dib_layout(0, 5), None);
    assert_eq!(dib_layout(5, 0), None);
    assert_eq!(dib_layout(3, 2), Some((12, 40 + 24)));
    assert_eq!(dib_layout(usize::MAX, 2), None, "乘法溢出也不能出岔子");
    assert!(
        dib_layout(10_000, 10_000).is_some(),
        "一亿像素约 300 MB，放得下"
    );
    assert_eq!(dib_layout(20_000, 20_000), None, "四亿像素 1.2 GB，不放");
}

// ---------- 预先编码 ----------

/// PNG 解出来的（宽，高，非预乘 RGBA 像素）。编码器会按颜色数挑索引色或 RGBA，这里一律展开成 RGBA。
fn decode_png(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(
        info.color_type,
        png::ColorType::Rgba,
        "有透明度，展开后是 RGBA"
    );
    pixels.truncate(info.buffer_size());
    (info.width, info.height, pixels)
}

#[test]
fn what_is_prepared_depends_on_the_platform_and_on_transparency() {
    let opaque = Bitmap::from_rgb8(2, 3, &[9u8; 18]);
    let image = prepare(&opaque).unwrap();
    assert_eq!((image.w, image.h), (2, 3));
    // Windows 上不透明的图只要 DIB（所有程序都认）；其他平台只有 PNG 一种可放
    assert_eq!(image.dib.is_some(), cfg!(windows));
    assert_eq!(image.png.is_some(), !cfg!(windows));

    let seen_through = Bitmap::from_rgba8(2, 2, &[200, 10, 10, 100].repeat(4));
    let image = prepare(&seen_through).unwrap();
    assert_eq!(image.dib.is_some(), cfg!(windows));
    let png = image.png.as_deref().expect("有透明度的图都要附一份 PNG");
    let (w, h, pixels) = decode_png(png);
    assert_eq!((w, h), (2, 2));
    // 透明度原样保留（颜色经过预乘再还原，误差不超过 2）
    for px in pixels.chunks_exact(4) {
        assert_eq!(px[3], 100);
        assert!(
            px[0].abs_diff(200) <= 2 && px[1].abs_diff(10) <= 2,
            "{px:?}"
        );
    }
}

#[test]
fn an_empty_picture_cannot_be_prepared() {
    let empty = Bitmap::from_rgb8(0, 0, &[]);
    assert!(prepare(&empty).is_err());
}

// ---------- HDROP ----------

#[test]
fn a_hdrop_lists_utf16_paths_and_ends_with_an_empty_one() {
    let bytes = hdrop_for(&[PathBuf::from(r"C:\图\a.png"), PathBuf::from(r"D:\b.jpg")]);
    assert_eq!(u32_at(&bytes, 0), 20, "pFiles：头是 20 字节");
    assert_eq!(&bytes[4..12], &[0; 8], "落点不用");
    assert_eq!(u32_at(&bytes, 12), 0, "fNC");
    assert_eq!(u32_at(&bytes, 16), 1, "fWide：UTF-16");
    let units: Vec<u16> = bytes[20..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    assert_eq!(
        String::from_utf16(&units).unwrap(),
        "C:\\图\\a.png\0D:\\b.jpg\0\0"
    );
}

#[test]
fn verbatim_prefixes_are_removed_from_dropped_paths() {
    assert_eq!(drop_path(r"\\?\C:\x\y.png"), wide(r"C:\x\y.png"));
    assert_eq!(
        drop_path(r"\\?\UNC\srv\share\y.png"),
        wide(r"\\srv\share\y.png")
    );
    assert_eq!(drop_path(r"C:\plain.png"), wide(r"C:\plain.png"));
    assert_eq!(drop_path(r"\\srv\share\y.png"), wide(r"\\srv\share\y.png"));
}

#[test]
fn copying_no_files_is_an_error() {
    assert!(put_files(0, &[]).is_err());
}

// ---------- 文字 ----------

fn units(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect()
}

#[test]
fn text_goes_to_the_clipboard_as_nul_terminated_utf16() {
    assert_eq!(utf16_bytes(""), [0, 0]);
    assert_eq!(utf16_bytes("a字"), [0x61, 0, 0x57, 0x5B, 0, 0]);
    // 补充平面的字符用代理对：U+1F600 → D83D DE00
    assert_eq!(utf16_bytes("😀"), [0x3D, 0xD8, 0x00, 0xDE, 0, 0]);
}

#[test]
fn text_comes_back_up_to_the_first_nul() {
    assert_eq!(text_from_utf16(&wide("拍于海边")), "拍于海边");
    // 内存块往往比文字长，NUL 之后是别的东西
    let mut block = wide("ab");
    block.extend([0, 0x41, 0x42]);
    assert_eq!(text_from_utf16(&block), "ab");
    assert_eq!(text_from_utf16(&[]), "");
    assert_eq!(text_from_utf16(&[0, 0x41]), "");
    // 孤零零的半个代理对不能让程序出错
    assert_eq!(text_from_utf16(&[0x61, 0xD83D, 0x62]), "a\u{FFFD}b");
    // 来回一趟
    let sent = utf16_bytes("拍于😀 abc");
    assert_eq!(text_from_utf16(&units(&sent)), "拍于😀 abc");
}

// ---------- 外部程序（Windows 以外） ----------

fn present(names: &[&str]) -> impl Fn(&Path) -> bool {
    let have: Vec<PathBuf> = names.iter().map(|n| Path::new("/bin").join(n)).collect();
    move |p: &Path| have.iter().any(|h| h == p)
}

#[test]
fn the_tool_follows_the_display_server_and_what_is_installed() {
    let path = OsString::from("/bin");
    let both = ["wl-copy", "xclip"];
    assert_eq!(
        pick(true, false, &path, present(&both)),
        Some(Tool::WlCopy),
        "纯 Wayland"
    );
    assert_eq!(
        pick(true, true, &path, present(&both)),
        Some(Tool::WlCopy),
        "Wayland 加 XWayland：原生的优先"
    );
    assert_eq!(
        pick(true, true, &path, present(&["xclip"])),
        Some(Tool::Xclip),
        "没装 wl-copy 就走 XWayland"
    );
    assert_eq!(
        pick(false, true, &path, present(&both)),
        Some(Tool::Xclip),
        "X11 会话用不上 wl-copy"
    );
    assert_eq!(pick(true, false, &path, present(&["xclip"])), None);
    assert_eq!(pick(false, true, &path, present(&["wl-copy"])), None);
    assert_eq!(
        pick(false, false, &path, present(&both)),
        None,
        "没有图形会话"
    );
}

#[test]
fn the_tools_take_the_data_type_on_their_command_lines() {
    assert_eq!(Tool::WlCopy.program(), "wl-copy");
    assert_eq!(Tool::WlCopy.args("image/png"), ["--type", "image/png"]);
    assert_eq!(Tool::Xclip.program(), "xclip");
    assert_eq!(
        Tool::Xclip.args("text/uri-list"),
        ["-selection", "clipboard", "-t", "text/uri-list", "-i"]
    );
}

#[test]
fn the_tools_take_and_give_text_on_their_command_lines() {
    // xclip 的文字类型叫 UTF8_STRING（GTK、Qt 先问它），不是 MIME 名
    assert_eq!(
        Tool::WlCopy.text_args(),
        ["--type", "text/plain;charset=utf-8"]
    );
    assert_eq!(
        Tool::Xclip.text_args(),
        ["-selection", "clipboard", "-t", "UTF8_STRING", "-i"]
    );
    // 读：wl-copy 配 wl-paste（不要多添的换行，也只要文字），xclip 自己就能读
    assert_eq!(Tool::WlCopy.paste_program(), "wl-paste");
    assert_eq!(
        Tool::WlCopy.paste_args(),
        ["--no-newline", "--type", "text"]
    );
    assert_eq!(Tool::Xclip.paste_program(), "xclip");
    // xclip 读的时候明说要 UTF8_STRING，不靠它自己挑格式
    assert_eq!(
        Tool::Xclip.paste_args(),
        ["-selection", "clipboard", "-t", "UTF8_STRING", "-o"]
    );
}

#[test]
fn xclip_is_asked_what_the_clipboard_holds_before_the_text_is_read() {
    // xclip 自己放进去的数据，问它什么格式它都交出去（放着图，问 UTF8_STRING 也给图的字节），
    // 只有它报的格式清单是老实的；wl-paste 自己会挑，不用先问
    assert_eq!(
        Tool::Xclip.list_args().unwrap(),
        ["-selection", "clipboard", "-t", "TARGETS", "-o"]
    );
    assert_eq!(Tool::WlCopy.list_args(), None);
    // 真实的 xclip 0.13 在三种情形下的回答（见 WSLg 里的实测）
    assert!(!offers_text("TARGETS\nimage/png\n"));
    assert!(offers_text("TARGETS\nUTF8_STRING\n"));
    assert!(offers_text("TIMESTAMP\nTARGETS\nUTF8_STRING\nTEXT\n"));
    // 清单是空的、只有老旧的 Latin-1 STRING、格式名只是相近：都不当作有文字
    assert!(!offers_text(""));
    assert!(!offers_text("TARGETS\nSTRING\nTEXT\n"));
    assert!(!offers_text(
        "TARGETS\ntext/plain;charset=utf-8\nUTF8_STRING_X\n"
    ));
    // 行尾多一个回车、行首行尾多空白也认得
    assert!(offers_text("TARGETS\r\nUTF8_STRING\r\n"));
    assert!(offers_text("  UTF8_STRING  "));
}

#[test]
fn a_missing_tool_is_explained() {
    assert!(missing_hint(true, false).contains("wl-copy"));
    assert!(missing_hint(false, true).contains("xclip"));
    assert!(missing_hint(false, false).contains("图形会话"));
}

#[test]
fn files_go_in_the_flavour_the_file_manager_understands() {
    let paths = [
        PathBuf::from("/home/u/a b.png"),
        PathBuf::from("/home/u/图.jpg"),
    ];
    let (mime, data) = file_payload("KDE", &paths);
    assert_eq!(mime, "text/uri-list");
    assert_eq!(
        data,
        "file:///home/u/a%20b.png\r\nfile:///home/u/%E5%9B%BE.jpg\r\n"
    );
    for desktop in ["GNOME", "X-Cinnamon", "XFCE", ""] {
        let (mime, data) = file_payload(desktop, &paths);
        assert_eq!(mime, "x-special/gnome-copied-files", "{desktop:?}");
        assert_eq!(
            data,
            "copy\nfile:///home/u/a%20b.png\nfile:///home/u/%E5%9B%BE.jpg"
        );
    }
    // 桌面的名字不分大小写
    assert_eq!(file_payload("plasma:kde", &paths).0, "text/uri-list");
}

#[test]
fn the_macos_scripts_quote_their_paths() {
    assert_eq!(
        macos_image_script(Path::new("/tmp/we\"ird.png")),
        "set the clipboard to (read (POSIX file \"/tmp/we\\\"ird.png\") as «class PNGf»)"
    );
    assert_eq!(
        macos_files_script(&[PathBuf::from("/a/b.png"), PathBuf::from("/c d/e.png")]),
        "set the clipboard to {POSIX file \"/a/b.png\", POSIX file \"/c d/e.png\"}"
    );
}

// ---------- 真正的 Linux 剪贴板 ----------

/// 用真的 wl-copy / xclip 放进去，再用 wl-paste / xclip 读回来。
/// 会改写系统剪贴板，所以默认不跑：`cargo test -- --ignored linux_clipboard`（要有图形会话）。
#[cfg(all(unix, not(target_os = "macos")))]
mod linux_clipboard {
    use std::process::Command;

    use super::tools::installed;
    use super::*;

    fn read(tool: Tool, mime: &str) -> Vec<u8> {
        let mut cmd = match tool {
            Tool::WlCopy => {
                let mut c = Command::new("wl-paste");
                c.args(["--no-newline", "--type", mime]);
                c
            }
            Tool::Xclip => {
                let mut c = Command::new("xclip");
                c.args(["-selection", "clipboard", "-t", mime, "-o"]);
                c
            }
        };
        cmd.output().expect("读剪贴板的程序").stdout
    }

    #[test]
    #[ignore = "会改写系统剪贴板"]
    fn an_image_and_files_make_it_to_the_real_clipboard() {
        let tool = installed().expect("需要图形会话和 wl-copy 或 xclip");
        let bmp = Bitmap::from_rgba8(3, 2, &[200, 10, 10, 255, 10, 200, 10, 0].repeat(3));
        let image = prepare(&bmp).unwrap();
        put_image(0, &image).unwrap();
        let (w, h, pixels) = decode_png(&read(tool, "image/png"));
        assert_eq!((w, h), (3, 2));
        assert_eq!(pixels[3], 255, "第一个像素不透明");
        assert_eq!(pixels[7], 0, "第二个像素全透明");

        let files = [PathBuf::from("/tmp/a b.png"), PathBuf::from("/tmp/图.jpg")];
        put_files(0, &files).unwrap();
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let (mime, data) = file_payload(&desktop, &files);
        assert_eq!(read(tool, mime), data.as_bytes());
    }

    #[test]
    #[ignore = "会改写系统剪贴板"]
    fn text_makes_it_to_the_real_clipboard_and_back() {
        installed().expect("需要图形会话和 wl-copy 或 xclip");
        // 汉字、emoji、结尾的空格都原样回来，不会多出一个换行
        for note in ["拍于海边 😀 abc ", "一行", "第一行\n第二行"] {
            put_text(0, note).unwrap();
            assert_eq!(get_text(0).unwrap().as_deref(), Some(note));
        }
        // 剪贴板里放着图的时候，没有文字可取
        let image = prepare(&Bitmap::from_rgb8(2, 2, &[5u8; 12])).unwrap();
        put_image(0, &image).unwrap();
        assert_eq!(get_text(0).unwrap(), None);
    }
}

// ---------- 真正的 Windows 剪贴板 ----------

/// 会改写系统剪贴板，所以默认不跑：`cargo test -- --ignored windows_clipboard`。
#[cfg(windows)]
mod windows_clipboard {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    use super::*;

    /// 读剪贴板里某种格式的全部字节。
    fn read(format: u32) -> Option<Vec<u8>> {
        // SAFETY: 剪贴板由这个线程打开，读完就关；锁住的内存只在锁住期间读取，长度取自 `GlobalSize`。
        unsafe {
            if OpenClipboard(0 as HWND) == 0 {
                return None;
            }
            let mut out = None;
            if IsClipboardFormatAvailable(format) != 0 {
                let h = GetClipboardData(format);
                if !h.is_null() {
                    let p = GlobalLock(h);
                    if !p.is_null() {
                        let n = GlobalSize(h);
                        out = Some(std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec());
                        GlobalUnlock(h);
                    }
                }
            }
            CloseClipboard();
            out
        }
    }

    fn registered(name: &str) -> u32 {
        let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: 名字以 0 结尾。
        unsafe { RegisterClipboardFormatW(w.as_ptr()) }
    }

    fn owner() -> usize {
        // SAFETY: 只是取桌面窗口的句柄。
        unsafe { GetDesktopWindow() as usize }
    }

    #[test]
    #[ignore = "会改写系统剪贴板"]
    fn an_image_and_files_make_it_to_the_real_clipboard() {
        // 带透明度：PNG 与 DIB 两份都在
        let bmp = Bitmap::from_rgba8(3, 2, &[200, 10, 10, 255, 10, 200, 10, 0].repeat(3));
        let image = prepare(&bmp).unwrap();
        put_image(owner(), &image).unwrap();
        let dib = read(8).expect("CF_DIB");
        assert_eq!(Some(dib), image.dib.clone());
        let png = read(registered("PNG")).expect("PNG");
        let (w, h, pixels) = decode_png(&png);
        assert_eq!((w, h), (3, 2));
        assert_eq!(pixels[3], 255, "第一个像素不透明");
        assert_eq!(pixels[7], 0, "第二个像素全透明");
        // 不透明：只有 DIB，没有上一次留下的 PNG
        let opaque = prepare(&Bitmap::from_rgb8(2, 2, &[5u8; 12])).unwrap();
        put_image(owner(), &opaque).unwrap();
        assert!(read(8).is_some());
        assert!(read(registered("PNG")).is_none(), "上次的 PNG 要一并清掉");
        // 文件：HDROP 加“复制”的效果
        let files = [PathBuf::from(r"C:\Windows\notepad.exe")];
        put_files(owner(), &files).unwrap();
        assert_eq!(read(15), Some(hdrop_for(&files)));
        assert_eq!(
            read(registered("Preferred DropEffect")),
            Some(vec![1, 0, 0, 0])
        );
        assert!(read(8).is_none(), "换成文件之后图像要清掉");
    }

    #[test]
    #[ignore = "会改写系统剪贴板"]
    fn text_makes_it_to_the_real_clipboard_and_back() {
        let note = "拍于海边 😀 abc ";
        put_text(owner(), note).unwrap();
        // 内存块可能比数据大一点，数据在最前面
        let raw = read(13).expect("CF_UNICODETEXT");
        assert!(raw.starts_with(&utf16_bytes(note)));
        assert_eq!(get_text(owner()).unwrap().as_deref(), Some(note));
        // 空串也能放，取回来是空串（不是“没有文字”）
        put_text(owner(), "").unwrap();
        assert_eq!(get_text(owner()).unwrap().as_deref(), Some(""));
        // 换成图之后就没有文字了
        let image = prepare(&Bitmap::from_rgb8(2, 2, &[5u8; 12])).unwrap();
        put_image(owner(), &image).unwrap();
        assert_eq!(get_text(owner()).unwrap(), None);
    }
}
