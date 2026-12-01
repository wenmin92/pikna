//! JPEG 2000（JP2 容器，以及裸码流 J2K / J2C / JPC）：交给 hayro-jpeg2000 解码。
//!
//! 它是纯 Rust 实现，并且禁用了 unsafe。调色板、通道定义、sYCC / Lab / CMYK 等色彩空间由它处理，
//! 样本一律缩到 8 位；内嵌的 ICC 配置文件挂在 `meta` 上，由入口统一换成 sRGB。
//! 只取第一张图（JPX 里的多图、动画不管）。

use hayro_jpeg2000::{ColorSpace, DecodeSettings, DecoderContext, Image};
use pikna_raster::Bitmap;

use super::{check, check_size, fail, Decoded, Error};
use crate::i18n::tr_fmt;
use crate::memory;

/// JP2 容器开头的签名盒子（`jP  `）。
const CONTAINER: &[u8] = b"\x00\x00\x00\x0CjP  ";
/// 裸码流的开头：SOC 与 SIZ 两个标记。
const CODESTREAM: &[u8] = b"\xFF\x4F\xFF\x51";
/// 内嵌的 ICC 配置文件的大小上限；超过的不要了（图像本身仍照常显示）。
const MAX_ICC_BYTES: usize = 8 << 20;
/// 解码的耗时与画布成正比，而 JPEG 2000 缺了数据照样能“解”出整张图（残缺的下载可以看个大概，这是好事），
/// 所以几百字节的文件声称一张上亿像素的画布，就要白算几十秒。样本（像素 × 通道）数不超过这个数的不过问……
const FREE_SAMPLES: u64 = 8 << 20;
/// ……超过之后，文件每个字节最多“管”这么多个样本。真正的图片远低于这个比例
/// （无损约 2～3，很低的码率也不过两三百），整幅空白的画布才会碰到它。
const SAMPLES_PER_BYTE: u64 = 2048;
/// 一个瓦片至少有一个瓦片部分：SOT 标记段 12 字节，加 SOD 标记 2 字节。
const MIN_TILE_BYTES: u64 = 14;
/// 是 JPEG 2000：JP2 容器或裸码流。
pub fn is_jp2(data: &[u8]) -> bool {
    data.starts_with(CONTAINER) || data.starts_with(CODESTREAM)
}

/// CMYK 的样本是油墨量（255 是满墨），换成红绿蓝：各色的“余量”乘上黑色的余量。
/// 不经色彩配置文件，颜色会比印刷出来的鲜。
fn cmyk_to_rgb(samples: &[u8]) -> Vec<u8> {
    samples
        .chunks_exact(4)
        .flat_map(|p| {
            let k = 255 - u32::from(p[3]);
            [0, 1, 2].map(|i| ((255 - u32::from(p[i])) * k / 255) as u8)
        })
        .collect()
}

/// 码流头（SIZ）里声称的瓦片数；找不到码流或头部不完整时返回 `None`，交给解码器去报错。
fn tile_count(data: &[u8]) -> Option<u64> {
    let at = data
        .windows(CODESTREAM.len())
        .position(|w| w == CODESTREAM)?;
    // 标记（4 字节）、长度与能力（各 2 字节）之后：图像宽高与偏移、瓦片宽高与偏移，各 4 字节
    let siz = data.get(at + 8..at + 40)?;
    let word = |i: usize| {
        u64::from(u32::from_be_bytes([
            siz[i],
            siz[i + 1],
            siz[i + 2],
            siz[i + 3],
        ]))
    };
    let (width, height, tile_w, tile_h, offset_x, offset_y) =
        (word(0), word(4), word(16), word(20), word(24), word(28));
    if tile_w == 0 || tile_h == 0 {
        return None;
    }
    let across = width.saturating_sub(offset_x).div_ceil(tile_w);
    let down = height.saturating_sub(offset_y).div_ceil(tile_h);
    Some(across.saturating_mul(down))
}

/// 拒绝“声称的内容远超数据装得下的”文件：瓦片数与样本数，两样都受文件大小的约束
/// （每个瓦片自带固定的开销，瓦片数多得没道理会把解码拖成平方级）。
fn check_plausible(data: &[u8], w: usize, h: usize, channels: u64) -> Result<(), Error> {
    let bytes = data.len() as u64;
    if let Some(tiles) = tile_count(data).filter(|&n| n > bytes / MIN_TILE_BYTES + 1) {
        return Err(Error::Failed(tr_fmt!(
            "JPEG 2000 文件已损坏：声称有 {tiles} 个瓦片，这点数据装不下",
            tiles = tiles
        )));
    }
    let samples = (w as u64).saturating_mul(h as u64).saturating_mul(channels);
    if samples > FREE_SAMPLES.saturating_add(bytes.saturating_mul(SAMPLES_PER_BYTE)) {
        return Err(Error::Failed(tr_fmt!(
            "JPEG 2000 文件已损坏：数据太少，对不上声称的 {w}×{h} 画面",
            w = w,
            h = h
        )));
    }
    Ok(())
}

pub fn decode(data: &[u8]) -> Result<Decoded, Error> {
    let image = Image::new(data, &DecodeSettings::default()).map_err(fail("JPEG 2000"))?;
    let (w, h) = (image.width() as usize, image.height() as usize);
    check_size(w, h)?;
    let space = image.color_space();
    let alpha = image.has_alpha();
    let planes = u64::from(space.num_channels()) + u64::from(alpha);
    check_plausible(data, w, h, planes)?; // 解码时每个分量是一张 f32 的平面，再加上交错后的 8 位样本、解码过程中的中间缓冲与最终的位图
    memory::ensure(
        (w * h) as u64 * (8 * planes + 4),
        &tr_fmt!("打开这张 {w}×{h} 的图", w = w, h = h),
    )
    .map_err(Error::Failed)?;

    let mut context = DecoderContext::default();
    let decoded = image.decode(&mut context).map_err(fail("JPEG 2000"))?;
    let samples = decoded.data_u8();
    let components = decoded.components().len();

    let bitmap = match (space, alpha, components) {
        (
            ColorSpace::Gray
            | ColorSpace::Icc {
                num_channels: 1, ..
            },
            false,
            1,
        ) => check(w, h, 1, samples.len()).map(|_| Bitmap::from_gray8(w, h, &samples)),
        (
            ColorSpace::Gray
            | ColorSpace::Icc {
                num_channels: 1, ..
            },
            true,
            2,
        ) => check(w, h, 2, samples.len()).map(|_| Bitmap::from_gray_alpha8(w, h, &samples)),
        (
            ColorSpace::RGB
            | ColorSpace::Icc {
                num_channels: 3, ..
            },
            false,
            3,
        ) => check(w, h, 3, samples.len()).map(|_| Bitmap::from_rgb8(w, h, &samples)),
        (
            ColorSpace::RGB
            | ColorSpace::Icc {
                num_channels: 3, ..
            },
            true,
            4,
        ) => check(w, h, 4, samples.len()).map(|_| Bitmap::from_rgba8(w, h, &samples)),
        (
            ColorSpace::CMYK
            | ColorSpace::Icc {
                num_channels: 4, ..
            },
            false,
            4,
        ) => check(w, h, 4, samples.len()).map(|_| Bitmap::from_rgb8(w, h, &cmyk_to_rgb(&samples))),
        _ => Err(Error::Failed(tr_fmt!(
            "JPEG 2000: 不支持的通道组合（{components} 个通道，色彩空间 {space}）",
            components = components,
            space = format!("{:?}", space)
        ))),
    }?;

    let mut out = Decoded::still("JPEG 2000", bitmap);
    if let ColorSpace::Icc { profile, .. } = space {
        if profile.len() <= MAX_ICC_BYTES {
            out.meta.icc = Some(profile.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffing() {
        assert!(is_jp2(b"\x00\x00\x00\x0CjP  \r\n\x87\n"));
        assert!(is_jp2(b"\xFF\x4F\xFF\x51\x00"));
        // JPEG XL 的容器签名只差一个盒子类型，不能认成 JPEG 2000
        assert!(!is_jp2(b"\x00\x00\x00\x0CJXL \r\n\x87\n"));
        assert!(!is_jp2(b"\xFF\xD8\xFF\xE0"));
        assert!(!is_jp2(b""));
    }

    #[test]
    fn cmyk_means_ink() {
        // 无油墨 = 白，纯 K = 黑，纯 C = 青
        let samples = [0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0];
        assert_eq!(cmyk_to_rgb(&samples), [255, 255, 255, 0, 0, 0, 0, 255, 255]);
    }

    #[test]
    fn a_tiny_file_cannot_claim_a_huge_canvas() {
        // 取自模糊测试：325 字节、改了一个字节的宽度，声称 16711696×8 的 3 通道画面，
        // 不加限制要算 40 多秒
        let sample = include_bytes!("../../tests/fixtures/quad-im.jp2");
        let mut huge = sample.to_vec();
        let at = huge.windows(4).position(|w| w == CODESTREAM).unwrap();
        // 瓦片跟着画布一起变宽，仍是一个瓦片：只有样本数的核对能拦住它
        huge[at + 9] = 0xFF;
        huge[at + 8 + 16 + 1] = 0xFF;
        assert!(
            matches!(decode(&huge), Err(Error::Failed(m)) if m.contains("已损坏")),
            "应当当场拒绝"
        );
        // 瓦片还是原来那么大：画布一变宽，瓦片就成了上百万个，解码库自己就不收（见下面的测试）
        let mut many_tiles = sample.to_vec();
        many_tiles[at + 9] = 0xFF;
        assert!(matches!(decode(&many_tiles), Err(Error::Failed(_))));
        // 瓦片数也一样：每个瓦片都有固定的开销
        let mut tiny_tiles = sample.to_vec();
        tiny_tiles[at + 8 + 16..at + 8 + 24].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
        assert!(matches!(decode(&tiny_tiles), Err(Error::Failed(m)) if m.contains("瓦片")));
    }

    #[test]
    fn the_decoder_itself_refuses_more_tiles_than_a_codestream_can_address() {
        // PDF 里的 JPX 图像不经过上面 `decode` 的核对，直接交给解码库，所以库自己也得拒绝
        // （`vendor/hayro-jpeg2000` 的修补）。取自模糊测试：头被改坏，声称上千万个瓦片，
        // 库曾为每个瓦片先备好一份内存，一份几百字节的数据要几十 GiB。
        let sample = include_bytes!("../../tests/fixtures/quad.jp2");
        let at = sample.windows(4).position(|w| w == CODESTREAM).unwrap();
        let mut claimed = sample.to_vec();
        // 画布 4096×4096，瓦片 1×1
        claimed[at + 8..at + 16].copy_from_slice(&[0, 0, 0x10, 0, 0, 0, 0x10, 0]);
        claimed[at + 24..at + 32].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
        let (refused, peak) = crate::fuzz::measure(|| {
            let Ok(image) = Image::new(&claimed, &DecodeSettings::default()) else {
                return true;
            };
            let mut context = DecoderContext::default();
            let outcome = image.decode(&mut context);
            outcome.is_err()
        });
        assert!(refused);
        assert!(peak < 16 << 20, "内存峰值 {} MiB", peak >> 20);
    }

    #[test]
    fn tiles_are_counted_from_the_header() {
        let sample = include_bytes!("../../tests/fixtures/quad.jp2");
        assert_eq!(tile_count(sample), Some(1));
        assert_eq!(tile_count(b"\xFF\x4F\xFF\x51"), None);
        assert_eq!(tile_count(b""), None);
    }

    #[test]
    fn broken_data_is_an_error_not_a_panic() {
        assert!(matches!(decode(b"\xFF\x4F\xFF\x51"), Err(Error::Failed(_))));
        let mut truncated = b"\x00\x00\x00\x0CjP  \r\n\x87\n".to_vec();
        truncated.extend([0; 20]);
        assert!(matches!(decode(&truncated), Err(Error::Failed(_))));
    }
}
