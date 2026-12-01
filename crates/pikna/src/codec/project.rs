//! 设计软件的工程文件：不碰图层，只把文件里事先存好的预览图取出来。
//!
//! 绝大多数软件存工程时都顺手存一张合成图或缩略图（给文件管理器和启动页用的），放在固定的位置，
//! 取出来就是一张普通的 PNG、JPEG 或 BMP：
//!
//! | 软件 | 扩展名 | 容器 | 预览在哪 |
//! | --- | --- | --- | --- |
//! | OpenRaster（Krita、GIMP、MyPaint） | `ora` | ZIP | `mergedimage.png`（整张合成图），否则 `Thumbnails/thumbnail.png` |
//! | Krita | `kra` | ZIP | `mergedimage.png`（整张合成图），否则 `preview.png` |
//! | Procreate | `procreate` | ZIP | `QuickLook/Thumbnail.png` |
//! | Sketch | `sketch` | ZIP | `previews/preview.png` |
//! | Adobe XD | `xd` | ZIP | `preview.png`，否则 `thumbnail.png` |
//! | Figma | `fig` | ZIP（老式的不是，没有预览） | `thumbnail.png` |
//! | CorelDRAW X4 起 | `cdr` `cdt` | ZIP | `metadata/thumbnails/thumbnail.bmp` |
//! | CorelDRAW X3 及更早 | `cdr` `cdt` | RIFF | `DISP` 块：4 字节剪贴板格式编号（8 = DIB）加一幅 DIB |
//! | Affinity Photo、Designer、Publisher | `afphoto` `afdesign` `afpub` | 自家的二进制 | 文件里明文存着的 PNG，取最大的 |
//! | Paint.NET | `pdn` | 魔数 `PDN3` 加一段 XML | XML 里 `<thumb png="…">`，base64 的 PNG |
//! | Clip Studio Paint | `clip` | 块的容器，里面一个 SQLite 库 | `CanvasPreview` 表里的 PNG（见 [`clip`]） |
//! | InDesign | `indd` `indt` | 自家的二进制 | XMP 里的缩略图，base64 的 JPEG（最长边至多 256 像素） |
//!
//! 这些位置来自各软件社区的提取工具与文档（libcdr、ClipSync、afphoto、Paint.NET 的 Document.cs 等），
//! 不靠逆向图层。有的存的是整张画布的合成图（ORA、KRA），多数只是缩略图：信息条会说明，
//! 看到的不是完整的作品——放大会糊，图层、笔刷、动画之类更看不到。
//!
//! 文件按不可信的数据对待：全程只读字节，声明的长度只拿来限定范围；取出的预览再交给本来就有的
//! PNG、JPEG、BMP 解码器，它们自己检查尺寸与内存。

mod clip;
#[cfg(test)]
pub(super) mod samples;
mod sqlite;
#[cfg(test)]
mod tests;

use std::io::Cursor;

use super::legacy;
use super::preview::{adopt, base64, find, xmp_thumbnail};
use super::{jpeg, png, Decoded, Error, JPEG_MAGIC, PNG_MAGIC};
use crate::archive::zip;
use crate::i18n::{list_sep, tr, tr_fmt};
use crate::memory;

/// 预览图（PNG、JPEG 或 BMP 的文件本身）至多这么大：合成图是整张画布的 PNG，几十 MB 也有。
const MAX_PREVIEW: u64 = 256 << 20;
/// Paint.NET 缩略图的 base64 文本至多这么长（缩略图最长边 256 像素）。
const MAX_THUMB_TEXT: usize = 8 << 20;
/// Affinity 的文件里最多试几处 PNG 的开头、几张 PNG 解码。
const MAX_PNG_SEEN: usize = 64;
const MAX_PNG_TRIED: usize = 4;
/// RIFF 的列表最多往里找几层。
const MAX_RIFF_DEPTH: usize = 3;

const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
const AFFINITY_MAGIC: &[u8] = &[0x00, 0xFF, 0x4B, 0x41];
const PAINT_NET_MAGIC: &[u8] = b"PDN3";
/// InDesign 的“主页”头：16 字节的固定 GUID，后面写着文档的种类（`DOCUMENT`、`BOOK`……）。
const INDESIGN_MAGIC: &[u8] = &[
    0x06, 0x06, 0xED, 0xF5, 0xD8, 0x1D, 0x46, 0xE5, 0xBD, 0x31, 0xEF, 0xE7, 0xFE, 0x74, 0xB7, 0x1D,
];
/// 新式 `.fig` 是 ZIP；老式的是这两种魔数之一（Figma 与 FigJam），不带预览。
const FIGMA_RAW_MAGICS: &[&[u8]] = &[b"fig-kiwi", b"fig-makr"];

/// 认得的工程文件。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Project {
    OpenRaster,
    Krita,
    Procreate,
    Sketch,
    Xd,
    Figma,
    /// CorelDRAW X4 起（ZIP）。
    Corel,
    /// CorelDRAW X3 及更早（RIFF）。
    CorelRiff,
    Affinity,
    PaintNet,
    ClipStudio,
    InDesign,
}

/// 一张预览是整张画布的合成图，还是缩略图。
#[derive(Clone, Copy)]
enum Scale {
    Merged,
    Thumbnail,
}

impl Project {
    /// 给人看的格式名。
    fn format(self) -> &'static str {
        match self {
            Self::OpenRaster => "OpenRaster",
            Self::Krita => "Krita",
            Self::Procreate => "Procreate",
            Self::Sketch => "Sketch",
            Self::Xd => "Adobe XD",
            Self::Figma => "Figma",
            Self::Corel | Self::CorelRiff => "CorelDRAW",
            Self::Affinity => "Affinity",
            Self::PaintNet => "Paint.NET",
            Self::ClipStudio => "Clip Studio",
            Self::InDesign => "InDesign",
        }
    }

    /// ZIP 型的工程文件里预览的位置（不分大小写），先试前面的。
    fn zip_previews(self) -> &'static [(&'static str, Scale)] {
        match self {
            Self::OpenRaster => &[
                ("mergedimage.png", Scale::Merged),
                ("Thumbnails/thumbnail.png", Scale::Thumbnail),
            ],
            Self::Krita => &[
                ("mergedimage.png", Scale::Merged),
                ("preview.png", Scale::Thumbnail),
            ],
            Self::Procreate => &[("QuickLook/Thumbnail.png", Scale::Thumbnail)],
            Self::Sketch => &[("previews/preview.png", Scale::Thumbnail)],
            Self::Xd => &[
                ("preview.png", Scale::Thumbnail),
                ("thumbnail.png", Scale::Thumbnail),
            ],
            Self::Figma => &[("thumbnail.png", Scale::Thumbnail)],
            Self::Corel => &[
                ("metadata/thumbnails/thumbnail.bmp", Scale::Thumbnail),
                ("metadata/thumbnails/page1.bmp", Scale::Thumbnail),
            ],
            Self::CorelRiff
            | Self::Affinity
            | Self::PaintNet
            | Self::ClipStudio
            | Self::InDesign => &[],
        }
    }
}

/// 数据是不是认得的工程文件。ZIP 型的只能看扩展名（ZIP 的魔数谁都用），其余的认文件头。
pub(super) fn sniff(data: &[u8], ext: Option<&str>) -> Option<Project> {
    if data.starts_with(ZIP_MAGIC) {
        return match ext? {
            "ora" => Some(Project::OpenRaster),
            "kra" => Some(Project::Krita),
            "procreate" => Some(Project::Procreate),
            "sketch" => Some(Project::Sketch),
            "xd" => Some(Project::Xd),
            "fig" => Some(Project::Figma),
            "cdr" | "cdt" => Some(Project::Corel),
            _ => None,
        };
    }
    if data.starts_with(AFFINITY_MAGIC) {
        Some(Project::Affinity)
    } else if data.starts_with(PAINT_NET_MAGIC) {
        Some(Project::PaintNet)
    } else if data.starts_with(clip::MAGIC) {
        Some(Project::ClipStudio)
    } else if data.starts_with(INDESIGN_MAGIC) {
        Some(Project::InDesign)
    } else if data.starts_with(b"RIFF")
        && data
            .get(8..11)
            .is_some_and(|form| form.eq_ignore_ascii_case(b"CDR"))
    {
        Some(Project::CorelRiff)
    } else if FIGMA_RAW_MAGICS.iter().any(|magic| data.starts_with(magic)) {
        Some(Project::Figma)
    } else {
        None
    }
}

pub(super) fn decode(data: &[u8], project: Project) -> Result<Decoded, Error> {
    match project {
        Project::OpenRaster
        | Project::Krita
        | Project::Procreate
        | Project::Sketch
        | Project::Xd
        | Project::Figma
        | Project::Corel => zipped(data, project),
        Project::CorelRiff => riff(data),
        Project::Affinity => affinity(data),
        Project::PaintNet => paint_net(data),
        Project::ClipStudio => clip_studio(data),
        Project::InDesign => in_design(data),
    }
}

fn failed(format: &str, why: &str) -> Error {
    Error::Failed(format!("{format}: {why}"))
}

/// 取出的预览是个 PNG、JPEG 或 BMP 文件：交给对应的解码器。
fn inner(bytes: &[u8], format: &'static str) -> Result<Decoded, Error> {
    let decoded = if bytes.starts_with(PNG_MAGIC) {
        png::decode(bytes)
    } else if bytes.starts_with(JPEG_MAGIC) {
        jpeg::decode(bytes)
    } else if bytes.starts_with(b"BM") {
        legacy::decode(bytes, legacy::Format::Bmp)
    } else {
        return Err(failed(format, tr("文件里的预览图不是 PNG、JPEG 或 BMP")));
    };
    decoded.map_err(|why| match why {
        Error::Failed(why) => failed(format, &tr_fmt!("文件里的预览图打不开（{why}）", why = why)),
        Error::Unrecognized => failed(format, tr("文件里的预览图打不开")),
    })
}

/// 预览解出来之后：改成这个工程文件的图，信息条里写明它是预览。`canvas` 是知道的话画布的尺寸。
fn finish(
    decoded: Decoded,
    format: &'static str,
    scale: Scale,
    canvas: Option<(usize, usize)>,
) -> Decoded {
    let (w, h) = (decoded.frames[0].bmp.w, decoded.frames[0].bmp.h);
    let note = match (scale, canvas) {
        (Scale::Merged, _) => {
            tr("显示的是文件里存的合成图（各图层合在一起的样子），不含图层本身").to_string()
        }
        (Scale::Thumbnail, Some((cw, ch))) => tr_fmt!(
            "显示的是文件里存的预览图（{w}×{h}），不是完整的画布（{cw}×{ch}），细节会少一些",
            w = w,
            h = h,
            cw = cw,
            ch = ch
        ),
        (Scale::Thumbnail, None) => {
            tr_fmt!(
                "显示的是文件里存的预览图（{w}×{h}），不是完整的画布，细节会少一些",
                w = w,
                h = h
            )
        }
    };
    adopt(decoded, format, &note)
}

// ───────────────────────────── ZIP 型 ─────────────────────────────

/// 从 ZIP 里读出一条预览（`entry`）并解码。
fn zipped_preview(
    file: &mut Cursor<&[u8]>,
    entry: &zip::Entry,
    format: &'static str,
) -> Result<Decoded, Error> {
    if entry.size() > MAX_PREVIEW {
        return Err(failed(
            format,
            &tr_fmt!("文件里的预览图（{}）太大", entry.name),
        ));
    }
    memory::ensure(entry.size().saturating_mul(2), tr("读出文件里的预览图"))
        .map_err(Error::Failed)?;
    let bytes = zip::read_entry(file, entry).map_err(|why| failed(format, &why))?;
    inner(&bytes, format)
}

fn zipped(data: &[u8], project: Project) -> Result<Decoded, Error> {
    let format = project.format();
    if !data.starts_with(ZIP_MAGIC) {
        // 只有 Figma 会走到这里：老式的 .fig 不是 ZIP
        return Err(failed(
            format,
            tr(
                "这是 Figma（或 FigJam）的二进制格式（fig-kiwi），里面没有预览图。\
             在 Figma 里导出成 PNG 或 SVG 就能看了",
            ),
        ));
    }
    let mut file = Cursor::new(data);
    let index = zip::parse(&mut file).map_err(|why| failed(format, &why))?;
    let mut trouble = None;
    for &(name, scale) in project.zip_previews() {
        let Some(entry) = index
            .entries
            .iter()
            .find(|entry| !entry.is_dir() && entry.name.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        match zipped_preview(&mut file, entry, format) {
            Ok(decoded) => return Ok(finish(decoded, format, scale, None)),
            // 这一处不行，换下一处；全不行就报最先遇到的那个原因
            Err(why) => trouble = trouble.or(Some(why)),
        }
    }
    Err(trouble.unwrap_or_else(|| {
        let names: Vec<&str> = project
            .zip_previews()
            .iter()
            .map(|(name, _)| *name)
            .collect();
        failed(
            format,
            &tr_fmt!(
                "文件里没有预览图（找过 {}）；可能是别的版本存的，在原软件里导出成 PNG 就能看了",
                names.join(list_sep())
            ),
        )
    }))
}

// ───────────────────────────── CorelDRAW X3 及更早 ─────────────────────────────

/// RIFF 的块序列（每块：4 字节名字，4 字节小端长度，内容，长度是奇数的补 1 字节）里第一个叫 `id` 的块的内容；
/// 列表块（`LIST`）里面也找，它们的内容前 4 个字节是列表的类型。
fn riff_chunk<'a>(chunks: &'a [u8], id: &[u8; 4], depth: usize) -> Option<&'a [u8]> {
    let mut at = 0usize;
    while let Some(head) = chunks.get(at..at.checked_add(8)?) {
        let size = usize::try_from(u32::from_le_bytes(head[4..8].try_into().ok()?)).ok()?;
        let start = at + 8;
        let content = chunks.get(start..start.checked_add(size)?)?;
        if &head[..4] == id {
            return Some(content);
        }
        if depth < MAX_RIFF_DEPTH && matches!(&head[..4], b"LIST" | b"RIFF") {
            if let Some(found) = content
                .get(4..)
                .and_then(|inner| riff_chunk(inner, id, depth + 1))
            {
                return Some(found);
            }
        }
        // 块都对齐到偶数位置
        at = start + size + (size & 1);
    }
    None
}

/// `DISP` 块的内容拼成 BMP 文件：开头 4 个字节是剪贴板格式编号（8 = DIB），后面是不带文件头的 DIB；
/// 少了这 4 个字节的（紧跟着就是位图信息头的长度）也认。拼出来的 BMP 交给 BMP 解码器。
fn dib_as_bmp(disp: &[u8]) -> Option<Vec<u8>> {
    const HEADER_SIZES: [usize; 6] = [12, 40, 52, 56, 108, 124];
    let word = |bytes: &[u8], at: usize| -> Option<usize> {
        let quad: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(quad)).ok()
    };
    let dib = if word(disp, 4).is_some_and(|size| HEADER_SIZES.contains(&size)) {
        &disp[4..]
    } else if word(disp, 0).is_some_and(|size| HEADER_SIZES.contains(&size)) {
        disp
    } else {
        return None;
    };
    let header = word(dib, 0)?;
    // 老的 OS/2 核心头（12 字节）连调色板的写法都不同，预览不会用它
    if header < 40 {
        return None;
    }
    let bits = usize::from(u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?));
    let compression = word(dib, 16)?;
    let image_size = word(dib, 20)?;
    let colors_used = word(dib, 32)?;
    // 像素数据在 DIB 的末尾，长度写在头里：从后往前数最稳妥（libcdr 也是这么取的）；没写长度再从头算
    let offset = if image_size != 0 && image_size < dib.len() {
        dib.len() - image_size
    } else {
        let colors = if bits <= 8 && colors_used == 0 {
            1usize << bits
        } else {
            colors_used
        };
        let masks = match (header, compression) {
            (40, 3) => 12,
            (40, 6) => 16,
            _ => 0,
        };
        header + masks + colors.min(256) * 4
    };
    if offset < header || offset > dib.len() {
        return None;
    }
    let file_size = u32::try_from(14 + dib.len()).ok()?;
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&u32::try_from(14 + offset).ok()?.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

fn riff(data: &[u8]) -> Result<Decoded, Error> {
    let format = Project::CorelRiff.format();
    // 前 12 字节是 `RIFF`、总长度（常常不准）与类型（`CDR4`……`CDRD`），其后是一个个块
    let disp = data
        .get(12..)
        .and_then(|chunks| riff_chunk(chunks, b"DISP", 0))
        .ok_or_else(|| failed(format, tr("文件里没有预览图（DISP 块）")))?;
    let bmp = dib_as_bmp(disp)
        .ok_or_else(|| failed(format, tr("文件里的预览图（DISP 块）不是认得的位图")))?;
    let decoded = inner(&bmp, format)?;
    Ok(finish(decoded, format, Scale::Thumbnail, None))
}

// ───────────────────────────── Affinity ─────────────────────────────

/// 文件里一段完整的 PNG：从签名到 `IEND` 块的末尾，以及它自己声明的宽高。
struct PngStream {
    start: usize,
    end: usize,
    width: u32,
    height: u32,
}

/// 从 `start`（PNG 签名的位置）起，顺着块走到 `IEND`。开头不是 `IHDR`、或者走不到头就不是。
fn png_stream(data: &[u8], start: usize) -> Option<PngStream> {
    let ihdr = data.get(start + 8..start + 8 + 16)?;
    if ihdr[..4] != 13u32.to_be_bytes() || &ihdr[4..8] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(ihdr[8..12].try_into().ok()?);
    let height = u32::from_be_bytes(ihdr[12..16].try_into().ok()?);
    let mut at = start + 8;
    loop {
        let head = data.get(at..at.checked_add(8)?)?;
        let length = usize::try_from(u32::from_be_bytes(head[..4].try_into().ok()?)).ok()?;
        // 长度、类型、内容、校验各占的
        at = at.checked_add(12)?.checked_add(length)?;
        if at > data.len() {
            return None;
        }
        if &head[4..8] == b"IEND" {
            return Some(PngStream {
                start,
                end: at,
                width,
                height,
            });
        }
    }
}

/// 文件里按明文存着的 PNG（没压缩，从头到尾原样）；最多留意 [`MAX_PNG_SEEN`] 处。
fn png_streams(data: &[u8]) -> Vec<PngStream> {
    let mut found = Vec::new();
    let mut from = 0;
    for _ in 0..MAX_PNG_SEEN {
        let Some(at) = find(&data[from..], PNG_MAGIC) else {
            break;
        };
        let start = from + at;
        from = match png_stream(data, start) {
            Some(stream) => {
                let end = stream.end;
                if (end - start) as u64 <= MAX_PREVIEW && stream.width > 0 && stream.height > 0 {
                    found.push(stream);
                }
                end
            }
            None => start + PNG_MAGIC.len(),
        };
    }
    found
}

fn affinity(data: &[u8]) -> Result<Decoded, Error> {
    let format = Project::Affinity.format();
    let mut streams = png_streams(data);
    // 面积大的在前，一样大的先出现的在前
    streams.sort_by_key(|s| std::cmp::Reverse(u64::from(s.width) * u64::from(s.height)));
    let mut trouble = None;
    for stream in streams.iter().take(MAX_PNG_TRIED) {
        match inner(&data[stream.start..stream.end], format) {
            Ok(decoded) => return Ok(finish(decoded, format, Scale::Thumbnail, None)),
            Err(why) => trouble = trouble.or(Some(why)),
        }
    }
    Err(trouble.unwrap_or_else(|| {
        failed(
            format,
            tr("文件里没有找到预览图（Affinity 把预览存成明文的 PNG，这份文件里一张也没有）"),
        )
    }))
}

// ───────────────────────────── Paint.NET ─────────────────────────────

/// XML 里第一个叫 `name` 的标签：从 `<name` 到它的 `>`。
fn xml_tag<'a>(xml: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let start = find(xml, name)?;
    let rest = &xml[start..];
    let end = rest.iter().position(|&b| b == b'>')?;
    Some(&rest[..end])
}

/// 标签里属性 `name` 的值（双引号或单引号括着的）。
fn xml_attribute<'a>(tag: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut from = 0;
    while let Some(at) = find(&tag[from..], name.as_bytes()) {
        let start = from + at;
        let after = start + name.len();
        // 前面要是空白（不是别的属性名的结尾），后面是“=”和引号
        if start > 0 && tag[start - 1].is_ascii_whitespace() && tag.get(after) == Some(&b'=') {
            let quote = *tag.get(after + 1)?;
            if quote == b'"' || quote == b'\'' {
                let value = &tag[after + 2..];
                let end = value.iter().position(|&b| b == quote)?;
                return Some(&value[..end]);
            }
        }
        from = start + 1;
    }
    None
}

fn xml_number(tag: &[u8], name: &str) -> Option<usize> {
    std::str::from_utf8(xml_attribute(tag, name)?)
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn paint_net(data: &[u8]) -> Result<Decoded, Error> {
    let format = Project::PaintNet.format();
    // 魔数之后是 3 个字节的小端长度，然后是这么长的 XML 头；头后面才是图层，不碰
    let length = data
        .get(4..7)
        .map(|b| usize::from(b[0]) | usize::from(b[1]) << 8 | usize::from(b[2]) << 16)
        .ok_or_else(|| failed(format, tr("文件头不完整")))?;
    let header = data
        .get(7..)
        .and_then(|rest| rest.get(..length))
        .ok_or_else(|| failed(format, tr("文件头不完整")))?;
    let thumb = xml_tag(header, b"<thumb")
        .and_then(|tag| xml_attribute(tag, "png"))
        .filter(|text| text.len() <= MAX_THUMB_TEXT)
        .ok_or_else(|| failed(format, tr("文件里没有缩略图")))?;
    let png = base64(thumb).ok_or_else(|| failed(format, tr("文件里的缩略图不是有效的 base64")))?;
    let decoded = inner(&png, format)?;
    let canvas = xml_tag(header, b"<pdnImage")
        .and_then(|tag| Some((xml_number(tag, "width")?, xml_number(tag, "height")?)));
    Ok(finish(decoded, format, Scale::Thumbnail, canvas))
}

// ───────────────────────────── Clip Studio Paint ─────────────────────────────

fn clip_studio(data: &[u8]) -> Result<Decoded, Error> {
    let format = Project::ClipStudio.format();
    let png = clip::preview(data).map_err(|why| failed(format, &why))?;
    let decoded = inner(&png, format)?;
    Ok(finish(decoded, format, Scale::Thumbnail, None))
}

// ───────────────────────────── InDesign ─────────────────────────────

fn in_design(data: &[u8]) -> Result<Decoded, Error> {
    let format = Project::InDesign.format();
    xmp_thumbnail(data, format).ok_or_else(|| {
        failed(
            format,
            tr("文件里没有预览图。InDesign 要在首选项的“文件处理”里勾选“总是存储文档预览图像”，存出来的文件才带"),
        )
    })
}
