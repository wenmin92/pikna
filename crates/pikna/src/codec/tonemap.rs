//! 浮点图像（线性光，数值可以超出 0..=1）→ 8 位 sRGB：PSD 的 32 位通道、Radiance HDR 与 PFM、DDS 的浮点像素共用。
//!
//! 两种用法：[`srgb8`] 只是编码并截断（Photoshop 的 32 位文档本来就是这样显示的）；
//! 亮度可以高出几个数量级的图像（Radiance、PFM、浮点 DDS）则先用 [`Survey`] 扫一遍，
//! 范围没超出普通图像的原样编码，超出的由 [`Tone`] 用 Reinhard 算子压进屏幕范围。

// PSD、HDR/PFM、DDS 三个解码器各取所需（PSD 只用编码，HDR 不用 `unit8`……）：
// 只开其中一部分特性时，另一部分代码自然没人调用。
#![cfg_attr(
    not(all(feature = "psd", feature = "hdr", feature = "dds")),
    allow(dead_code)
)]

use crate::i18n::{n_, Msg};
use std::sync::OnceLock;

/// sRGB 的传递函数：线性光 → 编码值（0..=1）。
fn encode(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// 查表的格数。暗部最陡（斜率 12.92），一格对应的编码值变化也只有 12.92 × 255 / 4096 ≈ 0.8 个色阶，
/// 取最近的格，连同取整，误差不超过一个色阶。
const STEPS: usize = 4096;

fn table() -> &'static [u8; STEPS + 1] {
    static TABLE: OnceLock<[u8; STEPS + 1]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0; STEPS + 1];
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = (encode(i as f32 / STEPS as f32) * 255.0 + 0.5) as u8;
        }
        table
    })
}

/// 线性光 → 8 位 sRGB 编码值。负数、NaN 当 0，大于 1 的当 1。
pub fn srgb8(linear: f32) -> u8 {
    // NaN 过不了第一个比较，落到 0
    let v = if linear > 0.0 { linear.min(1.0) } else { 0.0 };
    table()[(v * STEPS as f32 + 0.5) as usize]
}

/// 不做编码、只是把 0..=1 的数摆进 8 位（透明度这类本来就线性的量）。
pub fn unit8(v: f32) -> u8 {
    if v > 0.0 {
        (v.min(1.0) * 255.0 + 0.5) as u8
    } else {
        0
    }
}

/// 比这个更暗的像素不算进平均亮度：纯黑的背景会把对数平均拉到无穷小，整幅图随之被提得过亮。
const DARKEST: f32 = 1.0e-6;
/// 白点（见 [`Survey`]）不超过这个值的图像当作普通范围：留出一点余量，免得量化误差
/// （例如 RGBE 里的“白色”是 1.0078）让一幅本来正常的图被当成高动态范围压暗。
const ORDINARY_WHITE: f32 = 1.2;
/// Reinhard 的“中间灰”：几何平均亮度被放到这个值上。
const KEY: f32 = 0.18;
/// 亮度直方图：以 2 为底取对数，每一倍分 8 格，从 2^-24 起共 512 格，即到 2^40 为止，更亮的并进最后一格。
const BINS_PER_STOP: f32 = 8.0;
const MIN_STOP: f32 = -24.0;
const BINS: usize = 512;
/// 亮度的这个分位数当白点：渲染图里零星的过曝点（“萤火虫”）、坏点不该决定整幅图的压缩力度。
const WHITE_QUANTILE: f64 = 0.999;
/// 把无穷大压到一个仍然安全的有限值，后面的乘法不至于溢出成 NaN。
const HUGE: f32 = 1.0e18;

/// 拿 Rec.709 的权重算亮度。
fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// 样本整理成非负有限值：NaN 与负数当 0，无穷大压到 [`HUGE`]。
fn sane(v: f32) -> f32 {
    if v > 0.0 {
        v.min(HUGE)
    } else {
        0.0
    }
}

/// 第一遍：看一遍整幅图的亮度分布，再决定怎么压缩。
///
/// 记下几何平均亮度与一张对数亮度直方图；“白点”取亮度的 99.9% 分位数（而不是最大值），
/// 白点不超过 [`ORDINARY_WHITE`] 的图像原样编码，否则按下面的 [`Reinhard`] 压缩。
/// 不是有限数的样本（NaN、无穷大）不参与统计，渲染软件偶尔会留下这样的坏点。
pub struct Survey {
    histogram: [u32; BINS],
    /// 亮度的自然对数之和，以及参与求和的像素数。
    log_sum: f64,
    counted: u64,
}

impl Default for Survey {
    fn default() -> Self {
        Survey {
            histogram: [0; BINS],
            log_sum: 0.0,
            counted: 0,
        }
    }
}

impl Survey {
    pub fn add(&mut self, rgb: [f32; 3]) {
        if !rgb.iter().all(|v| v.is_finite()) {
            return;
        }
        let l = luma(rgb.map(sane));
        if l > DARKEST {
            let ln = l.ln();
            self.log_sum += f64::from(ln);
            self.counted += 1;
            // 负数与超出范围的值转成下标时自动落到两端
            let bin = ((ln * std::f32::consts::LOG2_E - MIN_STOP) * BINS_PER_STOP) as usize;
            self.histogram[bin.min(BINS - 1)] += 1;
        }
    }

    pub fn finish(self) -> Tone {
        // 分位数所在的那一格；取它的上沿当白点
        let target = (self.counted as f64 * WHITE_QUANTILE).ceil() as u64;
        let mut seen = 0;
        let bin = self.histogram.iter().position(|&n| {
            seen += u64::from(n);
            seen >= target
        });
        let Some(bin) = bin.filter(|_| self.counted > 0) else {
            return Tone { reinhard: None };
        };
        let white = ((bin + 1) as f32 / BINS_PER_STOP + MIN_STOP).exp2();
        if white <= ORDINARY_WHITE {
            return Tone { reinhard: None };
        }
        // 几何平均亮度放到“中间灰”上
        let mean = (self.log_sum / self.counted as f64).exp() as f32;
        let scale = KEY / mean;
        let white = white * scale;
        Tone {
            reinhard: Some(Reinhard {
                scale,
                inv_white2: 1.0 / (white * white),
            }),
        }
    }
}

/// 扩展的 Reinhard 算子：亮度先按平均值定标，再用 `L·(1 + L/Lw²)/(1 + L)` 压缩，
/// `Lw` 是白点，亮度到了那里恰好是白色，更亮的一律是白色。颜色按亮度的比例缩放，色相不变。
struct Reinhard {
    scale: f32,
    inv_white2: f32,
}

/// 第二遍：逐个像素映射成 8 位 sRGB。
pub struct Tone {
    /// `None`：不压缩，样本直接编码。
    reinhard: Option<Reinhard>,
}

impl Tone {
    /// 这幅图的亮度超出了普通范围，被压缩过。
    pub fn compresses(&self) -> bool {
        self.reinhard.is_some()
    }

    pub fn rgb(&self, rgb: [f32; 3]) -> [u8; 3] {
        let rgb = rgb.map(sane);
        let Some(Reinhard { scale, inv_white2 }) = &self.reinhard else {
            return rgb.map(srgb8);
        };
        let l = luma(rgb);
        if l <= 0.0 {
            return [0; 3];
        }
        // 压缩后的亮度除以原亮度：每个样本乘上它
        let scaled = (l * scale).min(HUGE);
        let k = scale * (1.0 + scaled * inv_white2) / (1.0 + scaled);
        rgb.map(|c| srgb8(c * k))
    }
}

/// 图像被压缩过亮度范围时给用户的说明。
pub const COMPRESSED_NOTE: Msg = n_("亮度范围超出普通图像，已压缩后显示");

/// 整幅浮点图按两遍处理：先统计，再映射成不透明的 ARGB。`pixel(x, y)` 给出 `(x, y)` 处的线性光 RGB。
/// 第二个返回值说明亮度范围是否超出普通图像、已被压缩。
pub fn render(w: usize, h: usize, pixel: impl Fn(usize, usize) -> [f32; 3]) -> (Vec<u32>, bool) {
    let mut survey = Survey::default();
    for y in 0..h {
        for x in 0..w {
            survey.add(pixel(x, y));
        }
    }
    let tone = survey.finish();
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = tone.rgb(pixel(x, y));
            px.push(0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b));
        }
    }
    (px, tone.compresses())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_and_middle() {
        assert_eq!(srgb8(0.0), 0);
        assert_eq!(srgb8(1.0), 255);
        // 线性 0.5 编码后约为 0.735（188）
        assert!(srgb8(0.5).abs_diff(188) <= 1);
        // 线性 0.18（18% 灰卡）约为 118
        assert!(srgb8(0.18).abs_diff(118) <= 1);
    }

    #[test]
    fn out_of_range_and_nan_are_clamped() {
        assert_eq!(srgb8(-3.0), 0);
        assert_eq!(srgb8(f32::NAN), 0);
        assert_eq!(srgb8(f32::NEG_INFINITY), 0);
        assert_eq!(srgb8(7.5), 255);
        assert_eq!(srgb8(f32::INFINITY), 255);
        assert_eq!((unit8(-1.0), unit8(f32::NAN), unit8(2.0)), (0, 0, 255));
    }

    #[test]
    fn monotonic() {
        let mut last = 0;
        for i in 0..=1000 {
            let v = srgb8(i as f32 / 1000.0);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn matches_the_formula_within_one_level() {
        for i in 0..=2000 {
            let x = i as f32 / 2000.0;
            let exact = (encode(x) * 255.0).round() as i32;
            assert!((i32::from(srgb8(x)) - exact).abs() <= 1, "x = {x}");
        }
    }

    fn tone_of(pixels: &[[f32; 3]]) -> Tone {
        let mut survey = Survey::default();
        for &p in pixels {
            survey.add(p);
        }
        survey.finish()
    }

    #[test]
    fn an_ordinary_range_is_only_encoded() {
        let pixels = [[0.0, 0.5, 1.0], [1.0078, 0.18, 0.01], [0.25; 3]];
        let tone = tone_of(&pixels);
        assert!(!tone.compresses());
        for p in pixels {
            assert_eq!(tone.rgb(p), p.map(srgb8));
        }
    }

    #[test]
    fn a_high_dynamic_range_is_compressed_into_the_screen() {
        // 暗处 0.05、中间 0.5、高光 400：不压缩的话只有中间以上全是白
        let dark = [0.05; 3];
        let mid = [0.5; 3];
        let sun = [400.0; 3];
        let tone = tone_of(&[dark, mid, sun]);
        assert!(tone.compresses());
        let [d, m, s] = [dark, mid, sun].map(|p| tone.rgb(p)[0]);
        assert!(s >= 250, "最亮处接近白色：{s}");
        assert!(0 < d && d < m && m < s, "{d} {m} {s}");
        assert!(m < 250, "中间调不能被高光挤到白里去：{m}");
    }

    #[test]
    fn a_hot_pixel_does_not_decide_how_the_picture_is_shown() {
        // 一万个 0.5，夹着一个 1e9 的坏点与一个无穷大：仍是普通范围，0.5 原样编码
        let mut survey = Survey::default();
        for _ in 0..10_000 {
            survey.add([0.5; 3]);
        }
        survey.add([1.0e9; 3]);
        survey.add([f32::INFINITY; 3]);
        let tone = survey.finish();
        assert!(!tone.compresses());
        assert_eq!(tone.rgb([0.5; 3]), [srgb8(0.5); 3]);
        assert_eq!(tone.rgb([1.0e9; 3]), [255; 3]);

        // 真正的高动态范围图（0.1 到 50 分布开）里混进同样的坏点：压缩，而且中间调不被压没
        let mut survey = Survey::default();
        for i in 0..10_000 {
            survey.add([0.1 * 500f32.powf(i as f32 / 10_000.0); 3]);
        }
        survey.add([1.0e9; 3]);
        let tone = survey.finish();
        assert!(tone.compresses());
        let mid = tone.rgb([2.0; 3])[0];
        assert!((60..240).contains(&mid), "{mid}");
    }

    #[test]
    fn brighter_never_comes_out_darker() {
        let tone = tone_of(&[[0.001; 3], [3.0; 3], [5000.0; 3]]);
        let mut last = 0;
        for i in 0..=400 {
            // 从 2^-10 到 2^14，跨过整个范围
            let v = tone.rgb([(i as f32 * 0.06 - 10.0).exp2(); 3])[1];
            assert!(v >= last, "i = {i}");
            last = v;
        }
    }

    #[test]
    fn colors_keep_their_hue_when_compressed() {
        let tone = tone_of(&[[8.0, 4.0, 2.0], [0.01; 3]]);
        let [r, g, b] = tone.rgb([8.0, 4.0, 2.0]);
        assert!(r > g && g > b, "{r} {g} {b}");
    }

    #[test]
    fn black_and_broken_samples_do_not_poison_the_picture() {
        let nasty = [
            [0.0; 3],
            [f32::NAN, 1.0, 2.0],
            [f32::INFINITY, -4.0, f32::NEG_INFINITY],
            [f32::MAX, f32::MAX, f32::MAX],
            [f32::MIN_POSITIVE; 3],
        ];
        let mut survey = Survey::default();
        for _ in 0..2000 {
            survey.add([3.0; 3]);
        }
        for p in nasty {
            survey.add(p);
        }
        let tone = survey.finish();
        assert!(tone.compresses());
        // 每一个都得到确定的值，且不 panic；正常的像素不受牵连变黑
        for p in nasty {
            tone.rgb(p);
        }
        assert_eq!(tone.rgb([0.0; 3]), [0; 3]);
        assert!(tone.rgb([3.0; 3])[0] > 100);
        assert_eq!(tone.rgb([f32::MAX; 3]), [255; 3]);
    }

    #[test]
    fn an_empty_or_all_black_picture_is_fine() {
        assert!(!tone_of(&[]).compresses());
        let tone = tone_of(&[[0.0; 3]; 4]);
        assert_eq!(tone.rgb([0.0; 3]), [0; 3]);
    }
}
