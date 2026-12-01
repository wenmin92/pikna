//! EPS（封装的 PostScript：`.eps` `.epsf` `.epsi`，也包括 PostScript 型的老 Illustrator 文件）：
//! 没有 PostScript 解释器，只把文件里事先存好的预览图取出来。
//!
//! 预览有这么几种存法（Adobe 的《EPSF 规范》3.0 版，第 5、6 节），这里认前两种：
//!
//! - **DOS 二进制头**（魔数 `C5 D0 D3 C6`）：头里记着 PostScript 段、Windows 图元文件（WMF）与 TIFF
//!   各自的位置和长度。TIFF 预览整个接在后面，交给 TIFF 解码器。Windows 上的 Illustrator、Photoshop、
//!   InDesign、CorelDRAW 存 EPS 时选了“TIFF 预览”就是这样。WMF 预览（选了“Windows 图元文件预览”的）
//!   交给图元文件解码器（见 [`super::metafile`]，只有 Windows 画得了，别的系统会说明原因）；两种都有时先用 TIFF；
//! - **EPSI**：PostScript 注释 `%%BeginPreview: 宽 高 位深 行数` 与 `%%EndPreview` 之间，每行以 `%` 开头的
//!   十六进制位图。规范写的是“0 是白、1 是黑”（位深大于 1 时 0 是白、最大值是黑），Ghostscript 的
//!   `ps2epsi.ps`（位深 8 的灰度）与 netpbm 的 `pbmtoepsi.c`（位深 1）写出来的都是这样；
//!   行序规范的字面像是自下而上，可这两个工具写的是自上而下，这里按它们来；
//! - Macintosh 的 PICT 预览放在文件的资源叉里，文件本身看不到，认不了。
//!
//! 这些都没有，再找 Adobe 软件写进 XMP 的缩略图（见 [`preview::xmp_thumbnail`]）：最长边至多 256 像素，总比什么也看不到强，
//! 说明里会写明。什么预览也没有的 EPS（Inkscape、LaTeX、matplotlib 导出的多半如此）给出明确的原因：
//! 画它需要 PostScript 解释器，这里没有，得先用 Ghostscript 之类转成 PNG 或 PDF。
//!
//! 文件按不可信的数据对待：全程只读字节，不执行任何 PostScript；十六进制预览按声明的尺寸收，
//! 数据不够就报错，不会为了凑够尺寸去申请声明的那么多内存。

#[cfg(test)]
mod tests;

use pikna_raster::Bitmap;

#[cfg(feature = "metafile")]
use super::metafile;
use super::preview::{adopt, find, xmp_thumbnail};
use super::{check_size, tiff, Decoded, Error};
use crate::i18n::{clause_sep, n_, tr, tr_fmt, Msg};

const FORMAT: &str = "EPS";
/// DOS 二进制头的魔数。
const DOS_MAGIC: [u8; 4] = [0xC5, 0xD0, 0xD3, 0xC6];
/// DOS 头的长度：魔数，PostScript、WMF、TIFF 各自的位置与长度（六个小端 u32），两个字节的校验和。
const DOS_HEADER: usize = 30;
/// `%%BeginPreview` 要紧跟在头部注释后面；往后找这么远还没有，就当没有。
const PREVIEW_WITHIN: usize = 1 << 20;
const BEGIN_PREVIEW: &[u8] = b"%%BeginPreview:";
const PREVIEW_NOTE: Msg = n_("显示的是文件里存的预览图，不是 EPS 本身的矢量图，没有那么精细");
#[cfg(feature = "metafile")]
const METAFILE_NOTE: Msg =
    n_("显示的是文件里存的预览（Windows 图元文件），不是 EPS 本身画的，可能与实际有出入");

/// 数据像不像 EPS：DOS 二进制头，或者 PostScript 的 `%!PS` 开头。
pub fn is_eps(data: &[u8]) -> bool {
    data.starts_with(&DOS_MAGIC) || data.starts_with(b"%!PS")
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let sections = if data.starts_with(&DOS_MAGIC) {
        dos_sections(data)?
    } else {
        Sections {
            postscript: data,
            tiff: None,
            metafile: None,
        }
    };
    let mut tiff_trouble = None;
    if let Some(tiff) = sections.tiff {
        match tiff_preview(tiff) {
            Ok(decoded) => return Ok(decoded),
            Err(why) => tiff_trouble = Some(why),
        }
    }
    // 图元文件预览是矢量的，画得出来的话比 EPSI 的小位图好
    let mut metafile_trouble = None;
    if let Some(metafile) = sections.metafile {
        match metafile_preview(metafile) {
            Ok(decoded) => return Ok(decoded),
            Err(why) => metafile_trouble = Some(why),
        }
    }
    if let Some(decoded) = epsi(sections.postscript)? {
        return Ok(decoded);
    }
    if let Some(decoded) = xmp_thumbnail(data, FORMAT) {
        return Ok(decoded);
    }
    Err(Error::Failed(match (tiff_trouble, metafile_trouble) {
        (Some(why), _) => tr_fmt!("{format}: 文件里的 TIFF 预览打不开（{why}）", format = FORMAT, why = why),
        (None, Some(why)) => tr_fmt!("{format}: 文件里的预览是 Windows 图元文件（WMF），没能画出来（{why}）；\
             EPS 本身是 PostScript 程序，这里没有解释器，画不了。可以先用 Ghostscript 之类转成 PNG 或 PDF", format = FORMAT, why = why),
        (None, None) => tr_fmt!("{format}: 文件里没有预览图。EPS 是 PostScript 程序，这里没有解释器，画不了，只能显示事先存好的预览\
             （Inkscape、LaTeX、matplotlib 导出的 EPS 多半没有）。可以先用 Ghostscript 之类转成 PNG 或 PDF", format = FORMAT),
    }))
}

fn corrupt(what: &str) -> Error {
    Error::Failed(format!("{FORMAT}: {what}"))
}

/// DOS 头指出的几段。
struct Sections<'a> {
    postscript: &'a [u8],
    tiff: Option<&'a [u8]>,
    /// Windows 图元文件形式的预览。
    metafile: Option<&'a [u8]>,
}

/// 头里的一个小端 u32。
fn word(data: &[u8], at: usize) -> Option<usize> {
    let bytes: [u8; 4] = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes) as usize)
}

/// 头里在 `at` 处记着（位置，长度）的那一段；长度为 0 就是没有这一段，超出文件就是文件不完整。
fn part(data: &[u8], at: usize) -> Result<Option<&[u8]>, Error> {
    let (Some(start), Some(len)) = (word(data, at), word(data, at + 4)) else {
        return Err(corrupt(tr("文件头不完整")));
    };
    if len == 0 {
        return Ok(None);
    }
    start
        .checked_add(len)
        .and_then(|end| data.get(start..end))
        .map(Some)
        .ok_or_else(|| corrupt(tr("文件头里记的位置超出了文件，文件不完整")))
}

fn dos_sections(data: &[u8]) -> Result<Sections<'_>, Error> {
    if data.len() < DOS_HEADER {
        return Err(corrupt(tr("文件头不完整")));
    }
    // PostScript 段的记录有误时不死心：整个文件里反正找得到预览注释（找不到也只是少一条路）
    let postscript = part(data, 4).ok().flatten().unwrap_or(&data[DOS_HEADER..]);
    Ok(Sections {
        postscript,
        tiff: part(data, 20)?,
        // 这一段记错了不至于让整个文件打不开：别的预览还可能在
        metafile: part(data, 12).ok().flatten(),
    })
}

/// DOS 头里的 TIFF 预览。出错时返回原因（已带 TIFF 解码器的前缀）。
fn tiff_preview(tiff_data: &[u8]) -> Result<Decoded, String> {
    match tiff::decode(tiff_data) {
        // 预览只有一幅图；附带的 EXIF、XMP 是预览自己的，不是这份 EPS 的
        Ok(decoded) => Ok(adopt(decoded, FORMAT, PREVIEW_NOTE.tr())),
        Err(Error::Failed(why)) => Err(why),
        Err(Error::Unrecognized) => Err(tr("不是有效的 TIFF").into()),
    }
}

/// DOS 头里的图元文件预览。出错时返回原因（已带图元文件解码器的前缀）。
#[cfg(feature = "metafile")]
fn metafile_preview(data: &[u8]) -> Result<Decoded, String> {
    match metafile::decode(data) {
        Ok(decoded) => {
            let note = match decoded.note.as_deref() {
                Some(inner) => format!("{}{}{inner}", METAFILE_NOTE.tr(), clause_sep()),
                None => METAFILE_NOTE.tr().into(),
            };
            Ok(adopt(decoded, FORMAT, &note))
        }
        Err(Error::Failed(why)) => Err(why),
        Err(Error::Unrecognized) => Err(tr("不是有效的 WMF").into()),
    }
}

#[cfg(not(feature = "metafile"))]
fn metafile_preview(_: &[u8]) -> Result<Decoded, String> {
    Err(tr("这个构建没有图元文件的支持").into())
}

fn hex_value(c: u8) -> Option<u8> {
    char::from(c).to_digit(16).map(|d| d as u8)
}

/// EPSI 的十六进制预览。没有 `%%BeginPreview` 注释就是 `Ok(None)`；有，但内容不对，是错误。
fn epsi(postscript: &[u8]) -> Result<Option<Decoded>, Error> {
    let head = &postscript[..postscript.len().min(PREVIEW_WITHIN)];
    let Some(at) = find(head, BEGIN_PREVIEW) else {
        return Ok(None);
    };
    let params = at + BEGIN_PREVIEW.len();
    let params_end = postscript[params..]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .map_or(postscript.len(), |n| params + n);
    // 宽 高 位深 行数：行数只是给“不想看预览的程序”跳过用的，我们不依赖它
    let mut numbers = postscript[params..params_end]
        .split(u8::is_ascii_whitespace)
        .filter(|token| !token.is_empty())
        .map(|token| {
            std::str::from_utf8(token)
                .ok()
                .and_then(|text| text.parse::<usize>().ok())
        });
    let (Some(Some(width)), Some(Some(height)), Some(Some(depth))) =
        (numbers.next(), numbers.next(), numbers.next())
    else {
        return Err(corrupt(tr("预览的头（%%BeginPreview）缺宽、高或位深")));
    };
    if !matches!(depth, 1 | 2 | 4 | 8) {
        return Err(corrupt(&tr_fmt!(
            "预览的位深是 {depth}，只认 1、2、4、8",
            depth = depth
        )));
    }
    check_size(width, height)?;
    // 每行的数据补齐到整字节
    let row_bytes = (width * depth).div_ceil(8);
    let wanted = row_bytes * height;

    // 数据行都以一个 `%` 开头；`%%` 开头的（`%%EndImage`、`%%EndPreview`）是注释，预览到此为止。
    // 一行里的非十六进制字符一概忽略，一行数据也可以折成几行：所以按字节流收，不按行数算。
    let mut bytes: Vec<u8> = Vec::with_capacity(wanted.min(postscript.len() / 2));
    let mut high: Option<u8> = None;
    'collect: for line in postscript[params_end..].split(|&b| b == b'\n' || b == b'\r') {
        let line = line.trim_ascii_start();
        if line.is_empty() {
            continue;
        }
        let Some(digits) = line.strip_prefix(b"%") else {
            break;
        };
        if digits.starts_with(b"%") {
            break;
        }
        for nibble in digits.iter().filter_map(|&c| hex_value(c)) {
            match high.take() {
                Some(h) => {
                    bytes.push(h << 4 | nibble);
                    if bytes.len() == wanted {
                        break 'collect;
                    }
                }
                None => high = Some(nibble),
            }
        }
    }
    if bytes.len() < wanted {
        return Err(corrupt(&tr_fmt!("预览的数据不完整（{width}×{height}、位深 {depth} 需要 {wanted} 字节，文件里只有 {bytes}）", bytes = bytes.len(), width = width, height = height, depth = depth, wanted = wanted)));
    }

    let max = (1u16 << depth) - 1;
    let mut gray = Vec::with_capacity(width * height);
    for row in bytes.chunks_exact(row_bytes) {
        for x in 0..width {
            let bit = x * depth;
            // 高位在前；规范：0 是白、最大值是黑
            let sample = u16::from(row[bit / 8] >> (8 - depth - bit % 8)) & max;
            gray.push((255 - sample * 255 / max) as u8);
        }
    }
    let mut decoded = Decoded::still(FORMAT, Bitmap::from_gray8(width, height, &gray));
    decoded.note = Some(PREVIEW_NOTE.tr().into());
    Ok(Some(decoded))
}
