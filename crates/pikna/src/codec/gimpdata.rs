//! GIMP 的笔刷（GBR）与图案（PAT）：都是一小块没有压缩的像素，前面一个大端的头。
//!
//! 头的前五个字是：头长（连名字在内）、版本、宽、高、每像素字节数。
//! GBR 的版本 2 在后面接魔数 `GIMP` 与笔刷间距（最早的版本 1 没有这两样，名字紧接着第五个字），
//! PAT 在后面接魔数 `GPAT`；名字是头里剩下的字节（以 0 结尾，这里用不着）；像素紧接着头，从上到下逐行。
//!
//! 笔刷的 1 字节像素是一张蒙版（255 = 画上去，GIMP 预览时按前景色、以它当不透明度画），所以这里画成黑墨水加透明度；
//! 4 字节是带透明度的彩色。图案的 1、2、3、4 字节是灰度、灰度加透明度、RGB、RGBA。
//! CinePaint 的第 3 版笔刷（半精度浮点）与早已废弃的 GPB（笔刷与图案拼在一起）不支持。

use pikna_raster::Bitmap;

use super::{check_size, Decoded, Error};
use crate::i18n::{tr, tr_fmt};

/// 认得的 GIMP 数据文件。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Brush,
    Pattern,
}

const BRUSH_MAGIC: &[u8] = b"GIMP";
const PATTERN_MAGIC: &[u8] = b"GPAT";

fn bad(name: &str, why: impl std::fmt::Display) -> Error {
    Error::Failed(format!("{name}: {why}"))
}

fn be32(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).ok()
}

/// 头的前五个字。
struct Head {
    size: usize,
    version: usize,
    w: usize,
    h: usize,
    bytes: usize,
}

impl Head {
    fn read(data: &[u8], name: &str) -> Result<Self, Error> {
        let word = |at| be32(data, at).ok_or_else(|| bad(name, tr("文件被截断")));
        Ok(Self {
            size: word(0)?,
            version: word(4)?,
            w: word(8)?,
            h: word(12)?,
            bytes: word(16)?,
        })
    }

    /// 版本 1 的笔刷是不是说得通：它没有魔数可认，只能看头和大小对不对得上。
    fn is_plain_brush(&self, len: usize) -> bool {
        self.version == 1
            && self.size > 20
            && matches!(self.bytes, 1 | 4)
            && self.w > 0
            && self.h > 0
            && self
                .w
                .checked_mul(self.h)
                .and_then(|n| n.checked_mul(self.bytes))
                .and_then(|n| n.checked_add(self.size))
                .is_some_and(|total| total <= len)
    }

    /// 像素：头之后 `w × h × bytes` 个字节。`fixed` 是这种头至少该有的长度，`allowed` 是认的每像素字节数。
    fn pixels<'a>(
        &self,
        data: &'a [u8],
        name: &str,
        fixed: usize,
        allowed: &[usize],
    ) -> Result<&'a [u8], Error> {
        if self.size < fixed || self.size > data.len() {
            return Err(bad(name, tr("头的长度不对")));
        }
        if !allowed.contains(&self.bytes) {
            return Err(bad(name, tr_fmt!("不支持每个像素 {} 字节", self.bytes)));
        }
        check_size(self.w, self.h)?;
        let len = self.w * self.h * self.bytes;
        data.get(self.size..self.size + len)
            .ok_or_else(|| bad(name, tr("文件被截断")))
    }
}

/// 按文件头认。版本 2 的笔刷与图案有魔数；版本 1 的笔刷什么标记都没有，只在扩展名是 `gbr` 且头与大小都对得上时才认。
pub fn sniff(data: &[u8], ext: Option<&str>) -> Option<Format> {
    let head = Head::read(data, "").ok()?;
    match data.get(20..24) {
        Some(magic) if magic == BRUSH_MAGIC && matches!(head.version, 2 | 3) => Some(Format::Brush),
        Some(magic) if magic == PATTERN_MAGIC && head.version == 1 => Some(Format::Pattern),
        _ => (ext == Some("gbr") && head.is_plain_brush(data.len())).then_some(Format::Brush),
    }
}

pub fn decode(data: &[u8], format: Format) -> Result<Decoded, Error> {
    match format {
        Format::Brush => brush(data),
        Format::Pattern => pattern(data),
    }
}

fn brush(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "GBR";
    let head = Head::read(data, NAME)?;
    let fixed = match head.version {
        1 => 20,
        2 => {
            if data.get(20..24) != Some(BRUSH_MAGIC) {
                return Err(bad(NAME, tr("文件头的魔数不对")));
            }
            28
        }
        3 => {
            return Err(bad(
                NAME,
                tr("CinePaint 的第 3 版笔刷（半精度浮点的像素）不支持"),
            ))
        }
        version => {
            return Err(bad(
                NAME,
                tr_fmt!("不认识的版本 {version}", version = version),
            ))
        }
    };
    let px = head.pixels(data, NAME, fixed, &[1, 4])?;
    let (w, h) = (head.w, head.h);
    if head.bytes == 4 {
        return Ok(Decoded::still(NAME, Bitmap::from_rgba8(w, h, px)));
    }
    // 灰度的是蒙版：墨水是黑的，灰度值当不透明度
    let ink: Vec<u8> = px.iter().flat_map(|&mask| [0, 0, 0, mask]).collect();
    let mut decoded = Decoded::still(NAME, Bitmap::from_rgba8(w, h, &ink));
    decoded.note = Some(
        tr("灰度的笔刷只是一张蒙版：这里按黑色的墨水画，灰度值当不透明度（GIMP 预览笔刷也是这样）")
            .into(),
    );
    Ok(decoded)
}

fn pattern(data: &[u8]) -> Result<Decoded, Error> {
    const NAME: &str = "PAT";
    let head = Head::read(data, NAME)?;
    if head.version != 1 || data.get(20..24) != Some(PATTERN_MAGIC) {
        return Err(bad(NAME, tr("文件头的魔数或版本不对")));
    }
    let px = head.pixels(data, NAME, 24, &[1, 2, 3, 4])?;
    let (w, h) = (head.w, head.h);
    let bmp = match head.bytes {
        1 => Bitmap::from_gray8(w, h, px),
        2 => {
            let rgba: Vec<u8> = px
                .chunks_exact(2)
                .flat_map(|ga| [ga[0], ga[0], ga[0], ga[1]])
                .collect();
            Bitmap::from_rgba8(w, h, &rgba)
        }
        3 => Bitmap::from_rgb8(w, h, px),
        _ => Bitmap::from_rgba8(w, h, px),
    };
    Ok(Decoded::still(NAME, bmp))
}

#[cfg(test)]
mod tests;
