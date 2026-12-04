//! GIF：不超过 256 色的画面原样保存，更多颜色用 Wu 量化减到 256 色（可以选抖动，见 [`Options::dither`]）；
//! 多帧存成循环播放的动画。
//!
//! GIF 的透明只有“有 / 无”：完全透明的像素保持透明，半透明的叠到背景色上。

use std::time::Duration;

use gif::{DisposalMethod, Encoder, EncodingError, Extension, Frame as GifFrame, Repeat};
use pikna_raster::Bitmap;

use super::{palette, Frame, Options};
use crate::i18n::{reason, tr, tr_fmt};

/// GIF 单边最大像素数。
const MAX_EDGE: usize = u16::MAX as usize;

pub fn encode(frames: &[Frame<'_>], opts: &Options) -> Result<Vec<u8>, String> {
    let first = frames.first().ok_or(tr("没有可保存的帧"))?;
    let (w, h) = (first.bmp.w, first.bmp.h);
    if w > MAX_EDGE || h > MAX_EDGE {
        return Err(tr_fmt!(
            "GIF 最大 65535×65535，这张图是 {w}×{h}",
            w = w,
            h = h
        ));
    }
    if frames.iter().any(|f| (f.bmp.w, f.bmp.h) != (w, h)) {
        return Err(tr("GIF: 各帧尺寸不一致").into());
    }
    write(frames, opts, (w as u16, h as u16))
        .map_err(|e| format!("GIF: {}", reason::library(&e.to_string())))
}

fn write(frames: &[Frame<'_>], opts: &Options, size: (u16, u16)) -> Result<Vec<u8>, EncodingError> {
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, size.0, size.1, &[])?;
    let animated = frames.len() > 1;
    if animated {
        enc.set_repeat(Repeat::Infinite)?;
    }
    // 注释扩展块：紧跟在循环次数的那一块之后、第一帧之前，老的解码器也认这个位置
    if let Some(text) = opts.comment_to_write() {
        enc.write_raw_extension(Extension::Comment.into(), &[text.as_bytes()])?;
    }
    // 动画里有透明像素时，每帧显示完要清回透明，否则上一帧会从透明处透出来
    let clear = animated && frames.iter().any(|f| !f.bmp.opaque);
    for f in frames {
        let mut frame = quantize(f.bmp, opts);
        frame.delay = centiseconds(f.delay);
        if clear {
            frame.dispose = DisposalMethod::Background;
        }
        enc.write_frame(&frame)?;
    }
    // 写出结尾标记
    enc.into_inner()?;
    Ok(out)
}

/// GIF 的帧延时以 1/100 秒计。
fn centiseconds(d: Duration) -> u16 {
    ((d.as_millis() + 5) / 10).min(u16::MAX as u128) as u16
}

/// 一帧的索引色图像：颜色不超过上限（默认 256）就原样索引，否则减色。
fn quantize(bmp: &Bitmap, opts: &Options) -> GifFrame<'static> {
    let limit = opts.palette_limit().unwrap_or(256);
    let ix = palette::fit(bmp, limit, opts.dither, opts.background, false);
    let transparent = ix
        .colors
        .iter()
        .position(|&c| c >> 24 == 0)
        .map(|i| i as u8);
    let rgb: Vec<u8> = ix
        .colors
        .iter()
        .flat_map(|&c| [(c >> 16) as u8, (c >> 8) as u8, c as u8])
        .collect();
    GifFrame::from_palette_pixels(bmp.w as u16, bmp.h as u16, ix.pixels, rgb, transparent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_round_to_hundredths_and_saturate() {
        assert_eq!(centiseconds(Duration::from_millis(100)), 10);
        assert_eq!(centiseconds(Duration::from_millis(104)), 10);
        assert_eq!(centiseconds(Duration::from_millis(105)), 11);
        assert_eq!(centiseconds(Duration::ZERO), 0);
        assert_eq!(centiseconds(Duration::from_secs(10_000_000)), u16::MAX);
    }
}
