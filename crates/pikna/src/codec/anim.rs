//! 多帧动画的公共部分：画布合成（GIF / APNG 共用）与内存预算。

use std::time::Duration;

use pikna_raster::Bitmap;

use super::{check_size, Decoded, Error, Frame};
use crate::i18n::{tr_fmt, trn};

/// 一段动画的全部帧（含缩放金字塔，约为位图的 4/3）可占用的内存上限。
const BUDGET_BYTES: usize = 256 << 20;

/// 动画画布的像素数上限（约 3350 万，如 8K×4K）。每一帧都是整幅画布，再大就没法逐帧载入内存；
/// 真实的动画没有这么大的，损坏的头部却常常声称这样的尺寸——一个几百字节的文件，
/// 就能让解码白白折腾上几个 GB 内存与几秒钟。
pub const MAX_CANVAS_PIXELS: usize = 1 << 25;

/// 校验动画画布的尺寸（先过通用的尺寸校验，再看是不是大得离谱）。
pub fn check_canvas(w: usize, h: usize) -> Result<(), Error> {
    check_size(w, h)?;
    if w * h > MAX_CANVAS_PIXELS {
        return Err(Error::Failed(tr_fmt!(
            "动画画布 {w}×{h} 过大",
            w = w,
            h = h
        )));
    }
    Ok(())
}

/// 把文件里的帧延迟（毫秒）规整为实际播放间隔。
///
/// 与浏览器一致：0 / 10 ms 视为 100 ms，否则很多 GIF 会快放。
pub fn frame_delay(ms: u32) -> Duration {
    Duration::from_millis(if ms <= 10 { 100 } else { ms as u64 })
}

/// 逐帧收集解码结果，并按内存预算截断过长的动画。
pub struct Sink {
    frames: Vec<Frame>,
    used: usize,
    budget: usize,
    note: Option<String>,
}

impl Sink {
    pub fn new() -> Self {
        Self::with_budget(BUDGET_BYTES)
    }

    fn with_budget(budget: usize) -> Self {
        Self {
            frames: Vec::new(),
            used: 0,
            budget,
            note: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// 追加一帧。返回 `false` 表示内存预算已满（该帧被丢弃），调用方应停止解码。
    /// 第一帧总是接受。
    pub fn push(&mut self, bmp: Bitmap, delay_ms: u32) -> bool {
        let cost = bmp.px.len() * 16 / 3;
        if !self.frames.is_empty() && self.used + cost > self.budget {
            self.note = Some(trn!(
                self.frames.len(),
                "动画过大，仅载入前 {count} 帧",
                count = self.frames.len()
            ));
            return false;
        }
        self.used += cost;
        self.frames.push(Frame {
            bmp,
            delay: frame_delay(delay_ms),
        });
        true
    }

    /// 后续帧损坏或文件被截断：保留已解出的帧并给出提示。
    pub fn mark_incomplete(&mut self) {
        self.note = Some(trn!(
            self.frames.len(),
            "文件不完整，仅载入前 {count} 帧",
            count = self.frames.len()
        ));
    }

    pub fn finish(self, format: &'static str) -> Option<Decoded> {
        if self.frames.is_empty() {
            return None;
        }
        Some(Decoded::of(self.frames, format, self.note))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dispose {
    /// 保留当前画面。
    Keep,
    /// 把该帧占用的区域清成透明。
    Background,
    /// 恢复到绘制该帧之前的画面。
    Previous,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blend {
    /// 覆盖。
    Source,
    /// 按 alpha 叠加到现有画面上。
    Over,
}

/// 非预乘 RGBA8 画布。
pub struct Canvas {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    saved: Option<Vec<u8>>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            rgba: vec![0; w * h * 4],
            saved: None,
        }
    }

    /// 绘制一帧之前调用：该帧结束后需要恢复时，先存档。
    pub fn begin(&mut self, dispose: Dispose) {
        self.saved = (dispose == Dispose::Previous).then(|| self.rgba.clone());
    }

    /// 把 `fw`×`fh` 的非预乘 RGBA8 子图画到 `(x, y)`，超出画布的部分裁掉。
    pub fn draw(&mut self, x: usize, y: usize, fw: usize, fh: usize, src: &[u8], blend: Blend) {
        let n = fw.min(self.w.saturating_sub(x));
        if n == 0 {
            return;
        }
        for row in 0..fh {
            let dy = y + row;
            if dy >= self.h {
                break;
            }
            let Some(s) = src.get(row * fw * 4..row * fw * 4 + n * 4) else {
                break;
            };
            let at = (dy * self.w + x) * 4;
            let d = &mut self.rgba[at..at + n * 4];
            match blend {
                Blend::Source => d.copy_from_slice(s),
                Blend::Over => {
                    for (dp, sp) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                        over(dp, sp);
                    }
                }
            }
        }
    }

    /// 一帧显示完毕后按处置方式整理画布。
    pub fn dispose(&mut self, x: usize, y: usize, fw: usize, fh: usize, how: Dispose) {
        match how {
            Dispose::Keep => {}
            Dispose::Background => {
                let n = fw.min(self.w.saturating_sub(x));
                for row in 0..fh {
                    let dy = y + row;
                    if dy >= self.h || n == 0 {
                        break;
                    }
                    let at = (dy * self.w + x) * 4;
                    self.rgba[at..at + n * 4].fill(0);
                }
            }
            Dispose::Previous => {
                if let Some(saved) = self.saved.take() {
                    self.rgba = saved;
                }
            }
        }
    }

    pub fn snapshot(&self) -> Bitmap {
        Bitmap::from_rgba8(self.w, self.h, &self.rgba)
    }
}

/// 非预乘 RGBA 的 "over" 合成：`dst = src over dst`。
fn over(dst: &mut [u8], src: &[u8]) {
    let sa = src[3] as u32;
    if sa == 255 {
        dst.copy_from_slice(src);
        return;
    }
    if sa == 0 {
        return;
    }
    let da = dst[3] as u32;
    // 以 255² 为分母的输出 alpha；颜色按 alpha 加权后归一
    let oa = sa * 255 + da * (255 - sa);
    for i in 0..3 {
        let num = src[i] as u32 * sa * 255 + dst[i] as u32 * da * (255 - sa);
        dst[i] = ((num + oa / 2) / oa) as u8;
    }
    dst[3] = ((oa + 127) / 255) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_lang, Lang};

    #[test]
    fn delay_follows_browser_convention() {
        assert_eq!(frame_delay(0), Duration::from_millis(100));
        assert_eq!(frame_delay(10), Duration::from_millis(100));
        assert_eq!(frame_delay(20), Duration::from_millis(20));
        assert_eq!(frame_delay(500), Duration::from_millis(500));
    }

    #[test]
    fn over_blends_straight_alpha() {
        // 半透明红叠在不透明蓝上
        let mut d = [0, 0, 255, 255];
        over(&mut d, &[255, 0, 0, 128]);
        assert_eq!(d[3], 255);
        assert!((d[0] as i32 - 128).abs() <= 1 && (d[2] as i32 - 127).abs() <= 1);
        // 完全透明不改变目标，完全不透明直接覆盖
        let mut d = [10, 20, 30, 40];
        over(&mut d, &[1, 2, 3, 0]);
        assert_eq!(d, [10, 20, 30, 40]);
        over(&mut d, &[1, 2, 3, 255]);
        assert_eq!(d, [1, 2, 3, 255]);
        // 目标透明时结果取源颜色
        let mut d = [0, 0, 0, 0];
        over(&mut d, &[200, 100, 50, 100]);
        assert_eq!(&d[..3], &[200, 100, 50]);
        assert_eq!(d[3], 100);
    }

    #[test]
    fn canvas_dispose_modes() {
        let red = [255, 0, 0, 255];
        let mut c = Canvas::new(2, 1);
        // Previous：画红色后恢复成画之前的透明
        c.begin(Dispose::Previous);
        c.draw(0, 0, 1, 1, &red, Blend::Source);
        assert_eq!(c.snapshot().px[0], 0xFFFF0000);
        c.dispose(0, 0, 1, 1, Dispose::Previous);
        assert_eq!(c.snapshot().px[0], 0);
        // Background：只清掉该帧区域
        c.begin(Dispose::Keep);
        c.draw(0, 0, 1, 1, &red, Blend::Source);
        c.draw(1, 0, 1, 1, &red, Blend::Source);
        c.dispose(0, 0, 1, 1, Dispose::Background);
        let px = c.snapshot().px;
        assert_eq!((px[0], px[1]), (0, 0xFFFF0000));
    }

    #[test]
    fn draw_clips_to_canvas() {
        let mut c = Canvas::new(2, 2);
        let sub = [255u8; 3 * 3 * 4];
        c.draw(1, 1, 3, 3, &sub, Blend::Source);
        let px = c.snapshot().px;
        assert_eq!(px, vec![0, 0, 0, 0xFFFFFFFF]);
    }

    #[test]
    fn sink_truncates_over_budget_but_keeps_first_frame() {
        // 16x16 像素的一帧记 16*16*16/3 = 1365 字节；预算 3000 只够两帧
        let frame = || Bitmap::from_argb(16, 16, vec![0xFF000000; 256], true);
        let mut s = Sink::with_budget(3000);
        assert!(s.push(frame(), 100));
        assert!(s.push(frame(), 100));
        assert!(!s.push(frame(), 100));
        let d = s.finish("T").unwrap();
        assert_eq!(d.frames.len(), 2);
        assert!(d.note.unwrap().contains('2'));
        // 预算连一帧都放不下时，第一帧仍然接受
        let mut s = Sink::with_budget(1);
        assert!(s.push(frame(), 100));
        assert!(!s.push(frame(), 100));
    }

    #[test]
    fn the_note_about_dropped_frames_agrees_in_number() {
        let frame = || Bitmap::from_argb(16, 16, vec![0xFF000000; 256], true);
        let said_after = |budget: usize| {
            let mut s = Sink::with_budget(budget);
            while s.push(frame(), 100) {}
            s.finish("T").unwrap().note.unwrap()
        };
        assert_eq!(said_after(3000), "动画过大，仅载入前 2 帧");
        with_lang(Lang::En, || {
            assert_eq!(
                said_after(1),
                "animation too large, so only 1 frame was loaded"
            );
            assert_eq!(
                said_after(3000),
                "animation too large, so only the first 2 frames were loaded"
            );
            let mut s = Sink::new();
            assert!(s.push(frame(), 100));
            s.mark_incomplete();
            assert_eq!(
                s.finish("T").unwrap().note.unwrap(),
                "the file is incomplete, so only 1 frame was loaded"
            );
        });
    }

    #[test]
    fn empty_sink_finishes_to_none() {
        assert!(Sink::new().finish("T").is_none());
    }

    #[test]
    fn a_canvas_must_be_small_enough_for_every_frame_to_be_kept() {
        assert!(check_canvas(4096, 4096).is_ok());
        assert!(check_canvas(1 << 12, 1 << 13).is_ok(), "刚好等于上限");
        assert!(check_canvas(1 << 12, (1 << 13) + 1).is_err());
        // 一个几百字节的文件就能声称的尺寸
        let huge = check_canvas(8_388_616, 8);
        assert!(
            matches!(&huge, Err(Error::Failed(why)) if why.contains("过大")),
            "{huge:?}"
        );
        // 通用的尺寸校验仍然生效：零尺寸、乘起来溢出
        assert!(check_canvas(0, 10).is_err());
        assert!(check_canvas(usize::MAX, 2).is_err());
    }
}
