//! PNG：在灰度、索引色、RGB、RGBA 里挑最省的一种，一个像素都不改。

use std::io::Write;

use imago_raster::Bitmap;
use png::{AdaptiveFilterType, BitDepth, ColorType, Compression, Encoder, EncodingError};

use super::{palette, Options};

pub fn encode(bmp: &Bitmap, _opts: &Options) -> Result<Vec<u8>, String> {
    write(bmp).map_err(|e| format!("PNG: {e}"))
}

fn write(bmp: &Bitmap) -> Result<Vec<u8>, EncodingError> {
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, bmp.w as u32, bmp.h as u32);
    enc.set_depth(BitDepth::Eight);
    enc.set_compression(Compression::Default);
    enc.set_adaptive_filter(AdaptiveFilterType::Adaptive);
    // 灰度图本身就是一个字节一个像素，不必再找调色板
    let gray = bmp.is_gray();
    let indexed = if gray { None } else { palette::index(bmp, 256) };
    if gray {
        enc.set_color(ColorType::Grayscale);
    } else if let Some(ix) = &indexed {
        let straight: Vec<[u8; 4]> = ix.colors.iter().map(|&c| palette::straight(c)).collect();
        enc.set_color(ColorType::Indexed);
        enc.set_palette(
            straight
                .iter()
                .flat_map(|c| [c[0], c[1], c[2]])
                .collect::<Vec<u8>>(),
        );
        if straight.iter().any(|c| c[3] != 255) {
            enc.set_trns(straight.iter().map(|c| c[3]).collect::<Vec<u8>>());
        }
    } else {
        enc.set_color(if bmp.opaque {
            ColorType::Rgb
        } else {
            ColorType::Rgba
        });
    }
    let mut writer = enc.write_header()?;
    {
        let mut w = writer.stream_writer()?;
        if gray {
            w.write_all(&bmp.to_gray8())?;
        } else if let Some(ix) = &indexed {
            w.write_all(&ix.pixels)?;
        } else {
            let mut row = Vec::with_capacity(bmp.w * 4);
            for y in 0..bmp.h {
                row.clear();
                if bmp.opaque {
                    bmp.push_rgb8_row_over(y, 0, &mut row);
                } else {
                    bmp.push_rgba8_row(y, &mut row);
                }
                w.write_all(&row)?;
            }
        }
        w.finish()?;
    }
    writer.finish()?;
    Ok(out)
}
