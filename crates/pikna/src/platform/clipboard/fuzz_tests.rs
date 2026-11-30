//! 剪贴板数据解析的模糊测试：剪贴板是别的程序（浏览器、远程桌面、文件管理器）填的，
//! 里面什么都可能有。这里测的是不碰系统的那些纯函数：位图数据 CF_DIB 补文件头、
//! UTF-16 文字、文件地址列表与格式清单（Linux）、osascript 的回答（macOS）。
//!
//! 样本的名字是“种类:名字”，种类决定数据交给谁（见 [`check`]）。

use std::path::PathBuf;

use pikna_raster::Bitmap;

use super::tools::{self, MacClip};
use super::{bmp_from_dib, dib_24, text_from_utf16, Effect, BMP_FILE_HEADER};
use crate::codec;
use crate::fuzz::{self, Sample};

/// 一份 DIB：信息头（补零到 `header` 字节）接着 `tail`（掩码、调色板、像素）。
fn dib(
    header: u32,
    w: i32,
    h: i32,
    bits: u16,
    compression: u32,
    colors: u32,
    tail: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(header.to_le_bytes());
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // biPlanes
    out.extend(bits.to_le_bytes());
    out.extend(compression.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // biSizeImage
    out.extend([0u8; 8]); // 分辨率
    out.extend(colors.to_le_bytes()); // biClrUsed
    out.extend(0u32.to_le_bytes()); // biClrImportant
    out.resize(header as usize, 0);
    out.extend_from_slice(tail);
    out
}

fn tiny() -> Bitmap {
    let px = (0..12u32)
        .map(|i| match i % 3 {
            0 => 0xFF00_0000 | (i * 20),
            1 => 0x8040_2010,
            _ => 0,
        })
        .collect();
    Bitmap::from_argb(4, 3, px, false)
}

fn seeds() -> Vec<Sample> {
    let masks: Vec<u8> = [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let pixels32: Vec<u8> = (0..4u32)
        .flat_map(|i| (0xFF10_2030 + i).to_le_bytes())
        .collect();
    let palette: Vec<u8> = (0..4u8)
        .flat_map(|i| [i * 60, 255 - i * 60, i * 20, 0])
        .collect();
    let mut out = Vec::new();
    let mut add = |kind: &str, name: &str, data: Vec<u8>| {
        out.push(Sample::new(&format!("{kind}:{name}"), data));
    };
    add("dib", "rgb24", dib_24(&tiny()).expect("小图装得下"));
    add(
        "dib",
        "bitfields",
        dib(
            40,
            2,
            2,
            32,
            3,
            0,
            &[masks.clone(), pixels32.clone()].concat(),
        ),
    );
    add("dib", "v4", dib(108, 2, 2, 32, 3, 0, &pixels32));
    add("dib", "v5", dib(124, 2, -2, 32, 0, 0, &pixels32));
    add(
        "dib",
        "pal8",
        dib(
            40,
            2,
            2,
            8,
            0,
            4,
            &[palette.clone(), vec![0, 1, 0, 0, 2, 3, 0, 0]].concat(),
        ),
    );
    add(
        "dib",
        "pal1",
        dib(
            40,
            8,
            2,
            1,
            0,
            0,
            &[
                vec![0, 0, 0, 0, 255, 255, 255, 0],
                vec![0xAA, 0, 0, 0, 0x55, 0, 0, 0],
            ]
            .concat(),
        ),
    );
    add(
        "dib",
        "rle8",
        dib(
            40,
            4,
            2,
            8,
            1,
            4,
            &[palette, vec![4, 1, 0, 0, 4, 2, 0, 1]].concat(),
        ),
    );
    add("dib", "short", vec![40, 0, 0, 0, 1, 0]);

    add("utf16", "text", utf16_of("你好，pikna 😀\0后面的不要"));
    add(
        "utf16",
        "surrogates",
        [0xD83D, 0x0061, 0xDE00, 0xD800, 0]
            .iter()
            .flat_map(|u: &u16| u.to_le_bytes())
            .collect(),
    );

    let text = |name: &str, s: &str| (name.to_string(), s.as_bytes().to_vec());
    for (name, data) in [
        text(
            "uri:gnome",
            "copy\nfile:///home/u/a%20b.png\nfile://localhost/tmp/%E4%B8%AD.jpg\n# 注释\nhttp://x/y.png\nfile://otherhost/z.png\nfile:///bad%zz\nfile:///cut%",
        ),
        text("uri:kde", "file:///a.png\r\nfile:///b%2Fc.png\r\nFILE:///UPPER.PNG\r\n"),
        text(
            "offers:full",
            "TARGETS\nimage/png\nimage/bmp\ntext/uri-list\nx-special/gnome-copied-files\nUTF8_STRING\n",
        ),
        text("offers:images", "image/x-ms-bmp\r\nIMAGE/JPEG\n image/tiff \n"),
        text("mac:file", "file:/Users/me/a b.png \n"),
        text("mac:png", "png\n"),
        text("mac:none", "none"),
        text("paths:odd", "a b\n100%\n中文 #1?.png\nx'\"y\né\u{301}\n.\n..\n%2F\n"),
    ] {
        let (kind, name) = name.split_once(':').expect("样本名是 种类:名字");
        add(kind, name, data);
    }
    out
}

fn utf16_of(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

// ───────────────────────────── 检查 ─────────────────────────────

/// 补好文件头的 BMP 要自成一体，并且交给解码器时只会成功或报错。
fn check_dib(data: &[u8]) -> Result<(), String> {
    let Ok(file) = bmp_from_dib(data) else {
        return Ok(());
    };
    if file.len() != data.len() + BMP_FILE_HEADER
        || &file[..2] != b"BM"
        || &file[BMP_FILE_HEADER..] != data
    {
        return Err("补出来的 BMP 不是“文件头 + 原数据”".to_string());
    }
    let size = u32::from_le_bytes([file[2], file[3], file[4], file[5]]) as usize;
    let offset = u32::from_le_bytes([file[10], file[11], file[12], file[13]]) as usize;
    if size != file.len() || !(BMP_FILE_HEADER..=file.len()).contains(&offset) {
        return Err(format!(
            "文件头写的大小 {size}、像素偏移 {offset}，与 {} 字节对不上",
            file.len()
        ));
    }
    let _ = codec::load_bytes(&file, "clipboard.bmp");
    Ok(())
}

fn check_utf16(data: &[u8]) -> Result<(), String> {
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    let text = text_from_utf16(&units);
    if text.contains('\0') {
        return Err("文字里留着 NUL".to_string());
    }
    Ok(())
}

/// 地址列表、格式清单与 osascript 的回答。
fn check_listing(data: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(data);
    for path in tools::parse_uri_list(&text) {
        if !path.is_absolute() && !path.to_string_lossy().starts_with('/') {
            return Err(format!("从地址里读出的路径 {path:?} 不是绝对路径"));
        }
    }
    let _ = tools::offers(&text);
    let _ = tools::offers_text(&text);
    match tools::macos_answer(&text) {
        MacClip::File(path) if path.as_os_str().is_empty() => {
            Err("回答是文件，路径却是空的".to_string())
        }
        _ => Ok(()),
    }
}

/// 每一行当一个文件名：做成地址列表再读回来，该是原样（Linux 的复制与粘贴靠这个来回）。
fn check_paths(data: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(data);
    let paths: Vec<PathBuf> = text
        .lines()
        .map(|line| PathBuf::from(format!("/home/用户/{line}")))
        .collect();
    for desktop in ["GNOME", "KDE"] {
        let (_, payload) = tools::file_payload(desktop, &paths, Effect::Copy).unwrap();
        let back = tools::parse_uri_list(&payload);
        if back != paths {
            return Err(format!(
                "{desktop}：{paths:?} 做成地址再读回来是 {back:?}\n{payload:?}"
            ));
        }
    }
    let _ = tools::macos_files_script(&paths);
    Ok(())
}

fn check(sample: &Sample, data: &[u8]) -> Result<(), String> {
    let kind = sample.name.split_once(':').map_or("", |(kind, _)| kind);
    match kind {
        "dib" => check_dib(data),
        "utf16" => check_utf16(data),
        "uri" | "offers" | "mac" => check_listing(data),
        "paths" => check_paths(data),
        other => Err(format!("不认识的样本种类 {other:?}")),
    }
}

#[test]
fn the_seeds_are_what_they_say() {
    for sample in seeds() {
        check(&sample, &sample.data).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
    }
    // 补上文件头之后，合法的 DIB 真能解码
    let rgb24 = seeds()
        .into_iter()
        .find(|s| s.name == "dib:rgb24")
        .expect("有这个样本");
    let file = bmp_from_dib(&rgb24.data).expect("合法的 DIB");
    let decoded = codec::load_bytes(&file, "clipboard.bmp").expect("合法的位图应能解码");
    assert_eq!((decoded.frames[0].bmp.w, decoded.frames[0].bmp.h), (4, 3));
}

/// 地址里常见的怪字符。
const WORDS: &[&[u8]] = &[
    b"%",
    b"%2",
    b"%00",
    b"%FF",
    b"%zz",
    b"file://",
    b"file:///",
    b"file://localhost/",
    b"\n",
    b"\r\n",
    b"/",
    b"#",
    b"?",
    b" ",
    "中".as_bytes(),
    "😀".as_bytes(),
    b"\xC3",
    b"\0",
    b"copy\n",
    b"image/png\n",
];

#[test]
fn clipboard_data_survives_mutation() {
    // 补好文件头的位图要交给真正的解码器，声称的尺寸一大，调试版里一份就要上百毫秒：变异只取 1/4
    fuzz::campaign_with_words(&seeds(), 4, WORDS, &check);
}

#[test]
#[ignore = "重现一份存下来的数据：见 fuzz::replay 的说明"]
fn replay() {
    fuzz::replay(&check);
}
