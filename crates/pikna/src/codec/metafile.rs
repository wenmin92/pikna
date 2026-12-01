//! Windows 图元文件：EMF（含 EMF+）、WMF，以及 gzip 压缩的 EMZ、WMZ（Office 与 Inkscape 常用）。
//!
//! 图元文件记的不是像素，而是一串绘图调用（画线、填色、输出文字、贴位图），字体、笔刷、栅格操作的细节
//! 都是 Windows 的 GDI 定义的，别处没有一份能画得一模一样的实现。所以这里借系统来画：
//! WMF 先由 GDI 转成 EMF，EMF 交给 GDI+ 画到内存里的位图上（见 [`native`]）。这也意味着只有
//! Windows 打得开；别的系统认得出文件，但会明说画不了。画在不透明的白底上（和资源管理器、Office 一样）。
//!
//! 图元文件和 SVG、PDF 一样，是别人给的“程序”，按不可信的数据对待：
//! - 画图在另一个进程里做（[`super::isolated`]）：系统的解析与重放出了问题，只是那个进程没了，有内存上限与时限；
//! - 交给系统之前，EMF 的每条记录都要过一遍（见 [`emf`]）：只放行画图与改状态的，会让系统去读文件
//!   （色彩配置文件，路径可以是网络共享）、碰打印机、碰 OpenGL 的一概丢掉；
//! - 不读它引用的外部文件，gzip 解压限制大小（压缩炸弹）。
//!
//! 图元文件是矢量的，没有“原始像素”：长边按 96 dpi 折成像素后夹在 [`MIN_EDGE`]、[`MAX_EDGE`] 之间，
//! 和 SVG、PDF 一个做法。

mod emf;
mod native;
#[cfg(test)]
pub(super) mod samples;
#[cfg(test)]
mod tests;
mod wmf;

use std::borrow::Cow;

use pikna_raster::Bitmap;

use super::gzip;
use super::isolated::{self, Failure, Rendered};
use super::{check_size, Decoded, Error};
use crate::i18n::{clause_sep, tr, tr_fmt, trn};

/// 交给 [`isolated`] 的活的名字。
pub(super) const JOB: &str = "metafile";
/// 渲染后长边的下限：小图标放大到这么大再显示。
#[cfg(any(windows, test))]
const MIN_EDGE: f64 = 2048.0;
/// 渲染后长边的上限：更大的画面缩小渲染。
#[cfg(any(windows, test))]
const MAX_EDGE: f64 = 4096.0;
/// 0.01 毫米对应的像素数的倒数：96 dpi 下一个像素是 2540 / 96 个 0.01 毫米。
#[cfg(any(windows, test))]
const HUNDREDTHS_MM_PER_PIXEL: f64 = 2540.0 / 96.0;
/// 解压后的图元文件上限：真实的最多几十 MiB（带着大位图的）。
const MAX_PLAIN: u64 = 256 << 20;

/// 图元文件的两种格式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Format {
    Emf,
    Wmf,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Emf => "EMF",
            Self::Wmf => "WMF",
        }
    }
}

/// 没解开的数据按文件头认格式。
fn format_of(data: &[u8]) -> Option<Format> {
    if emf::is_emf(data) {
        Some(Format::Emf)
    } else if wmf::is_wmf(data) {
        Some(Format::Wmf)
    } else {
        None
    }
}

/// 数据像不像图元文件：EMF 或 WMF 的文件头；gzip 压缩的（EMZ、WMZ）看不出内容，只在扩展名这么说时才认。
pub fn is_metafile(data: &[u8], ext: Option<&str>) -> bool {
    format_of(data).is_some()
        || (data.starts_with(gzip::MAGIC) && matches!(ext, Some("emz" | "wmz")))
}

/// 解开 gzip（压缩的话），认出格式。
fn unpack(data: &[u8]) -> Result<(Cow<'_, [u8]>, Format), String> {
    if let Some(format) = format_of(data) {
        return Ok((Cow::Borrowed(data), format));
    }
    if data.starts_with(gzip::MAGIC) {
        let plain = gzip::gunzip(data, MAX_PLAIN)?;
        let format = format_of(&plain).ok_or(tr("压缩的内容不是 EMF 或 WMF"))?;
        return Ok((Cow::Owned(plain), format));
    }
    Err(tr("文件头不是 EMF 或 WMF 的").into())
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let (plain, format) = unpack(data).map_err(|why| Error::Failed(format!("EMF / WMF: {why}")))?;
    // 测试与模糊测试在本进程里做：快，出了 panic 当场看得到；隔离本身有专门的测试
    if cfg!(test) {
        decode_here(&plain, format)
    } else {
        decode_apart(&plain, format)
    }
}

/// 在另一个进程里画。传过去的是解压后的内容。
fn decode_apart(plain: &[u8], format: Format) -> Result<Decoded, Error> {
    match isolated::run(JOB, 0, plain) {
        Ok(rendered) => {
            check_size(rendered.width, rendered.height)?;
            Ok(decoded(rendered, format))
        }
        Err(Failure::Failed(why)) => Err(Error::Failed(format!("{}: {why}", format.name()))),
        Err(Failure::NoHelper(why)) => {
            // 起不了另一个进程（极少见）：退回本进程里做，并让用户知道少了一层保护
            let mut fallback = decode_here(plain, format)?;
            let warning = tr_fmt!("没能另起进程渲染（{why}），改在本进程里画的", why = why);
            fallback.note = Some(match fallback.note.take() {
                Some(note) => format!("{note}{}{warning}", clause_sep()),
                None => warning,
            });
            Ok(fallback)
        }
    }
}

/// 在本进程里画。测试里直接在本线程做；正式运行时这是起不了另一个进程时的退路，放进栈大的线程。
fn decode_here(plain: &[u8], format: Format) -> Result<Decoded, Error> {
    let rendered = if cfg!(test) {
        render(plain)
    } else {
        isolated::on_big_stack(|| render(plain))
    };
    rendered
        .map(|rendered| decoded(rendered, format))
        .map_err(|why| Error::Failed(format!("{}: {why}", format.name())))
}

fn decoded(rendered: Rendered, format: Format) -> Decoded {
    let bmp = Bitmap::from_premul_rgba8(rendered.width, rendered.height, &rendered.rgba);
    let mut decoded = Decoded::still(format.name(), bmp);
    decoded.note = rendered.note;
    decoded
}

/// [`isolated`] 的子进程里做的活：图元文件只有一页，页码不看。
pub(super) fn job(data: &[u8], _page: usize) -> Result<Rendered, String> {
    render(data)
}

/// 画。失败的原因不带格式名，由调用方加。
fn render(data: &[u8]) -> Result<Rendered, String> {
    let (plain, format) = unpack(data)?;
    let emf = match format {
        Format::Emf => plain,
        Format::Wmf => {
            let wmf = wmf::parse(&plain)?;
            let extent = wmf.extent.map(wmf::conversion_extent);
            Cow::Owned(native::wmf_to_emf(wmf.body, extent)?)
        }
    };
    let clean = emf::clean(&emf)?;
    let mut rendered = native::draw(&clean.bytes, clean.frame)?;
    rendered.note = notes(&clean);
    Ok(rendered)
}

/// 要告诉用户的话。
fn notes(clean: &emf::Clean) -> Option<String> {
    let mut notes = Vec::new();
    if clean.cut_short {
        notes.push(tr("文件不完整，只画了读得到的部分").to_string());
    }
    if clean.refused > 0 {
        notes.push(trn!(
            clean.refused,
            "出于安全跳过了 {count} 条记录（色彩配置文件、打印机设置、嵌套的图元文件之类）",
            count = clean.refused
        ));
    }
    (!notes.is_empty()).then(|| notes.join(clause_sep()))
}

/// 渲染的像素尺寸：画面（0.01 毫米）按 96 dpi 折成像素，长边夹在 [`MIN_EDGE`]、[`MAX_EDGE`] 之间，比例不变。
#[cfg(any(windows, test))]
fn target_size(width: f64, height: f64) -> Option<(usize, usize)> {
    if !(width.is_finite() && height.is_finite()) || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let long = width.max(height);
    let natural = long / HUNDREDTHS_MM_PER_PIXEL;
    let scale = natural.clamp(MIN_EDGE, MAX_EDGE) / long;
    Some((
        ((width * scale).round() as usize).max(1),
        ((height * scale).round() as usize).max(1),
    ))
}
