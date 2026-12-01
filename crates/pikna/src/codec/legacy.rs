//! 传统小格式：BMP / ICO / CUR / TGA / PNM / QOI，交给 image 库解码。
//! 图标与光标的目录（挑哪一项）和 PNG 条目自己处理：image 库挑项先比色深、再比尺寸，
//! 会把 16×16 的 32 位图当成最好的；PNG 条目又只认带 alpha 的（Windows 自带的图标工具
//! 与许多转换器写出来的是不带 alpha 的 RGB），整个文件就打不开了。

use ::image::{DynamicImage, ImageFormat};
use pikna_raster::Bitmap;

use super::{check_size, fail, png, Decoded, Error, PNG_MAGIC};
use crate::i18n::tr;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Bmp,
    /// 图标（`.ico`）与光标（`.cur`）：同一种容器，光标把“色彩平面数”“每像素位数”两栏借去放热点坐标。
    Ico,
    Tga,
    Pnm,
    Qoi,
}

impl Format {
    fn image_format(self) -> ImageFormat {
        match self {
            Format::Bmp => ImageFormat::Bmp,
            Format::Ico => ImageFormat::Ico,
            Format::Tga => ImageFormat::Tga,
            Format::Pnm => ImageFormat::Pnm,
            Format::Qoi => ImageFormat::Qoi,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Bmp => "BMP",
            Format::Ico => "ICO",
            Format::Tga => "TGA",
            Format::Pnm => "PNM",
            Format::Qoi => "QOI",
        }
    }
}

pub fn decode(data: &[u8], format: Format) -> Result<Decoded, Error> {
    if format == Format::Ico {
        return decode_icon(data);
    }
    let name = format.name();
    let img =
        ::image::load_from_memory_with_format(data, format.image_format()).map_err(fail(name))?;
    check_size(img.width() as usize, img.height() as usize)?;
    Ok(Decoded::still(name, to_bitmap(img)))
}

fn to_bitmap(img: DynamicImage) -> Bitmap {
    let (w, h) = (img.width() as usize, img.height() as usize);
    match img {
        DynamicImage::ImageLuma8(b) => Bitmap::from_gray8(w, h, b.as_raw()),
        DynamicImage::ImageLumaA8(b) => Bitmap::from_gray_alpha8(w, h, b.as_raw()),
        DynamicImage::ImageRgb8(b) => Bitmap::from_rgb8(w, h, b.as_raw()),
        DynamicImage::ImageRgba8(b) => Bitmap::from_rgba8(w, h, b.as_raw()),
        other if other.color().has_alpha() => Bitmap::from_rgba8(w, h, other.to_rgba8().as_raw()),
        other => Bitmap::from_rgb8(w, h, other.to_rgb8().as_raw()),
    }
}

/// 文件头 `ICONDIR`：保留字、类型、条目数，各两个字节。
const ICON_DIR_LEN: usize = 6;
/// 目录里每个条目 `ICONDIRENTRY` 的长度。
const ICON_ENTRY_LEN: usize = 16;
/// 类型：1 是图标，2 是光标。
const ICON_TYPES: [u16; 2] = [1, 2];

/// 目录里的一项：宽、高（0 表示 256）、每像素位数，以及它的图像数据（PNG，或者不带文件头的 DIB）。
struct IconEntry<'a> {
    /// 目录项原样的 16 个字节，拼单条目图标时用。
    raw: &'a [u8],
    w: usize,
    h: usize,
    bits: u16,
    image: &'a [u8],
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// 目录里数据落在文件之内的那些项。数据区超出文件末尾的按“截断了的文件”处理：能读多少读多少，
/// 解码器自己会判断够不够；起点就在文件之外的整项不要。
fn icon_entries(data: &[u8]) -> Result<impl Iterator<Item = IconEntry<'_>>, Error> {
    let fail_dir = |why: &str| Error::Failed(format!("ICO: {why}"));
    if data.len() < ICON_DIR_LEN || le16(data, 0) != 0 || !ICON_TYPES.contains(&le16(data, 2)) {
        return Err(fail_dir(tr("图标文件头不对")));
    }
    let count = usize::from(le16(data, 4));
    if count == 0 {
        return Err(fail_dir(tr("没有图像")));
    }
    let dir = data
        .get(ICON_DIR_LEN..ICON_DIR_LEN + count * ICON_ENTRY_LEN)
        .ok_or_else(|| fail_dir(tr("目录被截断")))?;
    Ok(dir.chunks_exact(ICON_ENTRY_LEN).filter_map(move |raw| {
        let size = le32(raw, 8) as usize;
        let at = le32(raw, 12) as usize;
        let image = data.get(at..)?;
        Some(IconEntry {
            raw,
            w: if raw[0] == 0 {
                256
            } else {
                usize::from(raw[0])
            },
            h: if raw[1] == 0 {
                256
            } else {
                usize::from(raw[1])
            },
            bits: le16(raw, 6),
            image: &image[..size.min(image.len())],
        })
    }))
}

/// 面积最大的一项（面积相同取位数多的）：看图要的是最清楚的那张，不是色深最高的那张。
pub(super) fn decode_icon(data: &[u8]) -> Result<Decoded, Error> {
    let best = icon_entries(data)?
        .max_by_key(|e| (e.w * e.h, e.bits))
        .ok_or_else(|| Error::Failed(tr("ICO: 目录里的图像数据都不在文件里").into()))?;
    if best.image.starts_with(PNG_MAGIC) {
        let png = png::decode(best.image)?;
        return Ok(Decoded {
            format: Format::Ico.name(),
            ..png
        });
    }
    // DIB 条目：拼成只有这一项的图标交给 image 库（它管色板、掩码、各种位数）
    let mut single = Vec::with_capacity(ICON_DIR_LEN + ICON_ENTRY_LEN + best.image.len());
    single.extend([0, 0, 1, 0, 1, 0]);
    single.extend(&best.raw[..8]);
    single.extend((best.image.len() as u32).to_le_bytes());
    single.extend(((ICON_DIR_LEN + ICON_ENTRY_LEN) as u32).to_le_bytes());
    single.extend(best.image);
    let name = Format::Ico.name();
    let img =
        ::image::load_from_memory_with_format(&single, ImageFormat::Ico).map_err(fail(name))?;
    check_size(img.width() as usize, img.height() as usize)?;
    Ok(Decoded::still(name, to_bitmap(img)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 把（宽、高、位数、数据）拼成图标文件；`kind` 是 1（图标）或 2（光标）。
    fn icon_file(kind: u16, entries: &[(u8, u8, u16, &[u8])]) -> Vec<u8> {
        let mut out = vec![0, 0];
        out.extend(kind.to_le_bytes());
        out.extend((entries.len() as u16).to_le_bytes());
        let mut at = ICON_DIR_LEN + entries.len() * ICON_ENTRY_LEN;
        for &(w, h, bits, image) in entries {
            out.extend([w, h, 0, 0, 1, 0]);
            out.extend(bits.to_le_bytes());
            out.extend((image.len() as u32).to_le_bytes());
            out.extend((at as u32).to_le_bytes());
            at += image.len();
        }
        for &(.., image) in entries {
            out.extend(image);
        }
        out
    }

    /// 单色的 PNG。
    fn solid_png(color: ::png::ColorType, w: u32, h: u32, pixel: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = ::png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(::png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = pixel.repeat((w * h) as usize);
        writer.write_image_data(&data).unwrap();
        writer.finish().unwrap();
        out
    }

    fn first(d: Decoded) -> Bitmap {
        d.frames.into_iter().next().unwrap().bmp
    }

    #[test]
    fn png_entry_without_alpha() {
        // 不带 alpha 的 PNG 条目：image 库会报“The PNG is not in RGBA format”
        let png = solid_png(::png::ColorType::Rgb, 4, 4, &[10, 20, 30]);
        let d = decode(&icon_file(1, &[(4, 4, 24, &png)]), Format::Ico).unwrap();
        assert_eq!(d.format, "ICO");
        let b = first(d);
        assert_eq!((b.w, b.h, b.opaque), (4, 4, true));
        assert!(b.px.iter().all(|&p| p == 0xFF0A_141E));
    }

    #[test]
    fn largest_entry_wins_over_deepest() {
        let small = solid_png(::png::ColorType::Rgba, 2, 2, &[255, 0, 0, 255]);
        let big = solid_png(::png::ColorType::Rgb, 4, 4, &[0, 255, 0]);
        let file = icon_file(1, &[(2, 2, 32, &small), (4, 4, 24, &big)]);
        let b = first(decode(&file, Format::Ico).unwrap());
        assert_eq!((b.w, b.h), (4, 4));
        assert_eq!(b.px[0], 0xFF00_FF00);
    }

    #[test]
    fn size_zero_means_256() {
        let png = solid_png(::png::ColorType::Rgb, 256, 256, &[1, 2, 3]);
        let one = icon_file(1, &[(0, 0, 32, &png)]);
        let small = solid_png(::png::ColorType::Rgba, 16, 16, &[9, 9, 9, 255]);
        let file = icon_file(1, &[(16, 16, 32, &small), (0, 0, 24, &png)]);
        assert_eq!(first(decode(&one, Format::Ico).unwrap()).w, 256);
        assert_eq!(first(decode(&file, Format::Ico).unwrap()).w, 256);
    }

    #[test]
    fn cursor_is_the_same_container() {
        let png = solid_png(::png::ColorType::Rgb, 3, 3, &[7, 8, 9]);
        let b = first(decode(&icon_file(2, &[(3, 3, 0, &png)]), Format::Ico).unwrap());
        assert_eq!((b.w, b.h, b.px[0]), (3, 3, 0xFF07_0809));
    }

    #[test]
    fn broken_directories_are_errors() {
        let png = solid_png(::png::ColorType::Rgb, 2, 2, &[1, 2, 3]);
        let good = icon_file(1, &[(2, 2, 24, &png)]);
        let broken = [
            vec![],
            good[..5].to_vec(),
            // 目录被截断
            good[..ICON_DIR_LEN + 8].to_vec(),
            // 条目数为 0
            [&good[..4], &[0, 0][..], &good[6..]].concat(),
            // 类型不对
            [&good[..2], &[3, 0][..], &good[4..]].concat(),
            // 数据的起点在文件之外
            good[..ICON_DIR_LEN + ICON_ENTRY_LEN].to_vec(),
        ];
        for case in &broken {
            assert!(matches!(decode(case, Format::Ico), Err(Error::Failed(_))));
        }
        // 截断的数据、声明得比文件还长：解不解得开不一定，但不能 panic
        let mut long = good.clone();
        long[ICON_DIR_LEN + 8..ICON_DIR_LEN + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        for case in [&good[..good.len() - 20], &long[..]] {
            let _ = decode(case, Format::Ico);
        }
    }
}
