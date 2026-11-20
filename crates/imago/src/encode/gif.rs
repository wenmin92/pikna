//! GIF：不超过 256 色的画面原样保存，更多颜色用 NeuQuant 量化；多帧存成循环播放的动画。
//!
//! GIF 的透明只有“有 / 无”：完全透明的像素保持透明，半透明的叠到背景色上。

use std::time::Duration;

use gif::{DisposalMethod, Encoder, EncodingError, Frame as GifFrame, Repeat};
use imago_raster::Bitmap;

use super::{palette, Frame, Options};

/// GIF 单边最大像素数。
const MAX_EDGE: usize = u16::MAX as usize;

pub fn encode(frames: &[Frame<'_>], opts: &Options) -> Result<Vec<u8>, String> {
    let first = frames.first().ok_or("没有可保存的帧")?;
    let (w, h) = (first.bmp.w, first.bmp.h);
    if w > MAX_EDGE || h > MAX_EDGE {
        return Err(format!("GIF 最大 65535×65535，这张图是 {w}×{h}"));
    }
    if frames.iter().any(|f| (f.bmp.w, f.bmp.h) != (w, h)) {
        return Err("GIF: 各帧尺寸不一致".into());
    }
    write(frames, opts, (w as u16, h as u16)).map_err(|e| format!("GIF: {e}"))
}

fn write(frames: &[Frame<'_>], opts: &Options, size: (u16, u16)) -> Result<Vec<u8>, EncodingError> {
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, size.0, size.1, &[])?;
    let animated = frames.len() > 1;
    if animated {
        enc.set_repeat(Repeat::Infinite)?;
    }
    // 动画里有透明像素时，每帧显示完要清回透明，否则上一帧会从透明处透出来
    let clear = animated && frames.iter().any(|f| !f.bmp.opaque);
    for f in frames {
        let mut frame = quantize(f.bmp, opts.background);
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

/// 去掉半透明：完全透明的保持透明，其余叠到 `bg` 上，得到只有“透明/不透明”两种像素的位图。
fn binary_alpha(bmp: &Bitmap, bg: u32) -> Bitmap {
    let mut flat = bmp.flattened(bg);
    for (f, o) in flat.px.iter_mut().zip(&bmp.px) {
        if o >> 24 == 0 {
            *f = 0;
        }
    }
    flat.opaque = bmp.opaque;
    flat
}

fn quantize(bmp: &Bitmap, bg: u32) -> GifFrame<'static> {
    let bin;
    let bmp = if bmp.opaque {
        bmp
    } else {
        bin = binary_alpha(bmp, bg);
        &bin
    };
    let (w, h) = (bmp.w as u16, bmp.h as u16);
    if let Some(ix) = palette::index(bmp, 256) {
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
        return GifFrame::from_palette_pixels(w, h, ix.pixels, rgb, transparent);
    }
    // 颜色太多：NeuQuant 训练只取部分像素，越大的图取得越稀，免得几百万像素跑太久
    let speed = (10 + bmp.px.len() / 1_000_000).min(30) as i32;
    let mut rgba = bmp.to_rgba8();
    GifFrame::from_rgba_speed(w, h, &mut rgba, speed)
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

    #[test]
    fn semi_transparent_pixels_are_matted_but_empty_ones_stay_empty() {
        let b = Bitmap::from_rgba8(3, 1, &[255, 0, 0, 255, 0, 0, 255, 128, 9, 9, 9, 0]);
        let bin = binary_alpha(&b, 0xFFFFFF);
        assert_eq!(bin.px[0], 0xFFFF0000);
        assert_eq!(bin.px[1] >> 24, 255, "半透明变成不透明");
        assert!(
            bin.px[1] & 0xFF == 255 && (bin.px[1] >> 16) & 0xFF >= 126,
            "叠在白色上"
        );
        assert_eq!(bin.px[2], 0, "全透明保持透明");
        assert!(!bin.opaque);
    }
}
