//! 混合公式：图层的颜色与背景的颜色混成什么颜色（还没按透明度合成）。
//!
//! `blend` 是 GIMP 2.10 起的新公式，`legacy` 是 2.8 及以前的老公式（只用在老模式上）。
//! 输入输出都是三个颜色通道，值可以超出 0..1（加法之类的模式会冒出去，最后输出时才夹）。
//! 公式照 GIMP 文档与源码里的数学定义自己写出（GIMP 是 GPL，这里没有搬代码）。

use super::color::LUMA;
use super::modes::Op;

type Rgb = [f32; 3];

const EPSILON: f32 = 1e-6;
const SAFE_DIV_MAX: f32 = 1.0 / EPSILON;

/// 除法：被除数几乎是 0 就给 0；结果夹在 ±1e6 里，不会冒出无穷大。
fn safe_div(a: f32, b: f32) -> f32 {
    if a.abs() > EPSILON {
        (a / b).clamp(-SAFE_DIV_MAX, SAFE_DIV_MAX)
    } else {
        0.0
    }
}

/// 三个通道各自算。
fn each(i: Rgb, l: Rgb, f: impl Fn(f32, f32) -> f32) -> Rgb {
    [f(i[0], l[0]), f(i[1], l[1]), f(i[2], l[2])]
}

fn min3(c: Rgb) -> f32 {
    c[0].min(c[1]).min(c[2])
}

fn max3(c: Rgb) -> f32 {
    c[0].max(c[1]).max(c[2])
}

fn luma(c: Rgb) -> f32 {
    LUMA[0] * c[0] + LUMA[1] * c[1] + LUMA[2] * c[2]
}

fn scale(c: Rgb, ratio: f32, offset: f32) -> Rgb {
    [
        c[0] * ratio + offset,
        c[1] * ratio + offset,
        c[2] * ratio + offset,
    ]
}

/// 新公式。`i` 是背景（in），`l` 是图层（layer），都已经在混合空间里；
/// LCH 一类的模式吃的是 Lab 值。
pub(super) fn blend(op: Op, i: Rgb, l: Rgb) -> Rgb {
    match op {
        // 这几个不走这里（不混颜色，或者有自己的合成办法）
        Op::Normal | Op::Dissolve | Op::ColorErase | Op::Erase | Op::Merge | Op::Split => l,
        Op::Multiply => each(i, l, |i, l| i * l),
        Op::Screen => each(i, l, |i, l| 1.0 - (1.0 - i) * (1.0 - l)),
        Op::Overlay => each(i, l, |i, l| {
            if i < 0.5 {
                2.0 * i * l
            } else {
                1.0 - 2.0 * (1.0 - l) * (1.0 - i)
            }
        }),
        Op::Difference => each(i, l, |i, l| (i - l).abs()),
        Op::Addition => each(i, l, |i, l| i + l),
        Op::Subtract => each(i, l, |i, l| i - l),
        Op::DarkenOnly => each(i, l, f32::min),
        Op::LightenOnly => each(i, l, f32::max),
        Op::Divide => each(i, l, safe_div),
        Op::Dodge => each(i, l, |i, l| safe_div(i, 1.0 - l)),
        Op::Burn => each(i, l, |i, l| 1.0 - safe_div(1.0 - i, l)),
        Op::HardLight => each(i, l, |i, l| {
            if l > 0.5 {
                let v = (1.0 - i) * (1.0 - (l - 0.5) * 2.0);
                (1.0 - v).min(1.0)
            } else {
                (i * (l * 2.0)).min(1.0)
            }
        }),
        Op::SoftLight => each(i, l, |i, l| {
            let multiply = i * l;
            let screen = 1.0 - (1.0 - i) * (1.0 - l);
            (1.0 - i) * multiply + i * screen
        }),
        Op::GrainExtract => each(i, l, |i, l| i - l + 0.5),
        Op::GrainMerge => each(i, l, |i, l| i + l - 0.5),
        Op::VividLight => each(i, l, |i, l| {
            if l <= 0.5 {
                (1.0 - safe_div(1.0 - i, 2.0 * l)).max(0.0)
            } else {
                safe_div(i, 2.0 * (1.0 - l)).min(1.0)
            }
        }),
        Op::PinLight => each(i, l, |i, l| {
            if l > 0.5 {
                i.max(2.0 * (l - 0.5))
            } else {
                i.min(2.0 * l)
            }
        }),
        Op::LinearLight => each(i, l, |i, l| {
            if l <= 0.5 {
                i + 2.0 * l - 1.0
            } else {
                i + 2.0 * (l - 0.5)
            }
        }),
        Op::HardMix => each(i, l, |i, l| if i + l < 1.0 { 0.0 } else { 1.0 }),
        Op::Exclusion => each(i, l, |i, l| 0.5 - 2.0 * (i - 0.5) * (l - 0.5)),
        Op::LinearBurn => each(i, l, |i, l| i + l - 1.0),
        Op::LumaDarkenOnly => {
            if luma(i) <= luma(l) {
                i
            } else {
                l
            }
        }
        Op::LumaLightenOnly => {
            if luma(i) >= luma(l) {
                i
            } else {
                l
            }
        }
        Op::Luminance => scale(i, safe_div(luma(l), luma(i)), 0.0),
        Op::HsvHue => hsv_hue(i, l),
        Op::HsvSaturation => hsv_saturation(i, l),
        Op::HslColor => hsl_color(i, l),
        Op::HsvValue => hsv_value(i, l),
        Op::LchHue => lch_hue(i, l),
        Op::LchChroma => lch_chroma(i, l),
        Op::LchColor => [i[0], l[1], l[2]],
        Op::LchLightness => [l[0], i[1], i[2]],
    }
}

fn hsv_hue(i: Rgb, l: Rgb) -> Rgb {
    let src_max = max3(l);
    let src_delta = src_max - min3(l);
    if src_delta <= EPSILON {
        return i;
    }
    let dest_max = max3(i);
    let dest_delta = dest_max - min3(i);
    let dest_s = if dest_max != 0.0 {
        dest_delta / dest_max
    } else {
        0.0
    };
    let ratio = dest_s * dest_max / src_delta;
    scale(l, ratio, dest_max - src_max * ratio)
}

fn hsv_saturation(i: Rgb, l: Rgb) -> Rgb {
    let dest_max = max3(i);
    let dest_delta = dest_max - min3(i);
    if dest_delta <= EPSILON {
        return [dest_max; 3];
    }
    let src_max = max3(l);
    let src_s = if src_max != 0.0 {
        (src_max - min3(l)) / src_max
    } else {
        0.0
    };
    let ratio = src_s * dest_max / dest_delta;
    scale(i, ratio, (1.0 - ratio) * dest_max)
}

fn hsv_value(i: Rgb, l: Rgb) -> Rgb {
    let dest_v = max3(i);
    let src_v = max3(l);
    if dest_v.abs() > EPSILON {
        scale(i, src_v / dest_v, 0.0)
    } else {
        [src_v; 3]
    }
}

fn hsl_color(i: Rgb, l: Rgb) -> Rgb {
    let mut dest_l = (min3(i) + max3(i)) / 2.0;
    let mut src_l = (min3(l) + max3(l)) / 2.0;
    if src_l.abs() <= EPSILON || (1.0 - src_l).abs() <= EPSILON {
        return [dest_l; 3];
    }
    let dest_high = dest_l > 0.5;
    let src_high = src_l > 0.5;
    dest_l = dest_l.min(1.0 - dest_l);
    src_l = src_l.min(1.0 - src_l);
    let ratio = dest_l / src_l;
    let mut offset = 0.0;
    if dest_high {
        offset += 1.0 - 2.0 * dest_l;
    }
    if src_high {
        offset += 2.0 * dest_l - ratio;
    }
    scale(l, ratio, offset)
}

/// 颜色擦除：把图层的颜色当“底色”，从背景里擦掉能归到这个底色上的成分。
/// 返回（剩下的颜色，剩下的不透明度）；结果的不透明度是相对原来的，由减法类的合成去用。
pub(super) fn color_erase(i: Rgb, l: Rgb) -> (Rgb, f32) {
    let mut alpha = 0.0f32;
    for c in 0..3 {
        let color = i[c].clamp(0.0, 1.0);
        let base = l[c].clamp(0.0, 1.0);
        if (color - base).abs() > EPSILON {
            let a = if color > base {
                (color - base) / (1.0 - base)
            } else {
                (base - color) / base
            };
            alpha = alpha.max(a);
        }
    }
    if alpha > EPSILON {
        let inv = 1.0 / alpha;
        (each(i, l, |i, l| (i - l) * inv + l), alpha)
    } else {
        ([0.0; 3], alpha)
    }
}

/// Lab 里的色相：保持背景的明度与彩度，把 (a, b) 转到图层的方向上。
fn lch_hue(i: Rgb, l: Rgb) -> Rgb {
    let c2 = l[1].hypot(l[2]);
    if c2 <= EPSILON {
        return i;
    }
    let c1 = i[1].hypot(i[2]);
    [i[0], c1 * l[1] / c2, c1 * l[2] / c2]
}

/// Lab 里的彩度：保持背景的明度与色相，把彩度换成图层的。
fn lch_chroma(i: Rgb, l: Rgb) -> Rgb {
    let c1 = i[1].hypot(i[2]);
    if c1 <= EPSILON {
        return i;
    }
    let c2 = l[1].hypot(l[2]);
    [i[0], c2 * i[1] / c1, c2 * i[2] / c1]
}

/// 老公式：和新公式的差别主要是夹在 0..1、用 128/255 当中点，HSV、HSL 类的走老的换算。
pub(super) fn legacy(op: Op, i: Rgb, l: Rgb) -> Rgb {
    const MID: f32 = 128.0 / 255.0;
    // 燃烧：0/0 算不出的当成 1（GIMP 源码里特意这么写）
    let unit = |v: f32| {
        if v < 0.0 {
            0.0
        } else if v < 1.0 {
            v
        } else {
            1.0
        }
    };
    // 除法与减淡：0/0 算不出的当成 0
    let safe = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    match op {
        Op::Multiply => each(i, l, |i, l| i * l),
        Op::Screen => each(i, l, |i, l| 1.0 - (1.0 - i) * (1.0 - l)),
        Op::SoftLight => each(i, l, |i, l| {
            let multiply = i * l;
            let screen = 1.0 - (1.0 - i) * (1.0 - l);
            (1.0 - i) * multiply + i * screen
        }),
        Op::Difference => each(i, l, |i, l| (i - l).abs()),
        Op::Addition => each(i, l, |i, l| (i + l).clamp(0.0, 1.0)),
        Op::Subtract => each(i, l, |i, l| (i - l).clamp(0.0, 1.0)),
        Op::DarkenOnly => each(i, l, f32::min),
        Op::LightenOnly => each(i, l, f32::max),
        Op::Divide => each(i, l, |i, l| safe(i / l)),
        Op::Dodge => each(i, l, |i, l| safe(i / (1.0 - l))),
        Op::Burn => each(i, l, |i, l| unit(1.0 - (1.0 - i) / l)),
        Op::HardLight => each(i, l, |i, l| {
            if l > MID {
                let v = (1.0 - i) * (1.0 - (l - MID) * 2.0);
                (1.0 - v).min(1.0)
            } else {
                (i * (l * 2.0)).min(1.0)
            }
        }),
        Op::GrainExtract => each(i, l, |i, l| (i - l + MID).clamp(0.0, 1.0)),
        Op::GrainMerge => each(i, l, |i, l| (i + l - MID).clamp(0.0, 1.0)),
        Op::HsvHue => {
            let layer = rgb_to_hsv(l);
            let mut out = rgb_to_hsv(i);
            // 图层没有饱和度时色相不起作用，否则黑色会被涂成红色
            if layer[1] != 0.0 {
                out[0] = layer[0];
            }
            hsv_to_rgb(out)
        }
        Op::HsvSaturation => {
            let mut out = rgb_to_hsv(i);
            out[1] = rgb_to_hsv(l)[1];
            hsv_to_rgb(out)
        }
        Op::HsvValue => {
            let mut out = rgb_to_hsv(i);
            out[2] = rgb_to_hsv(l)[2];
            hsv_to_rgb(out)
        }
        Op::HslColor => {
            let layer = rgb_to_hsl(l);
            let mut out = rgb_to_hsl(i);
            out[0] = layer[0];
            out[1] = layer[1];
            hsl_to_rgb(out)
        }
        // 其余的模式没有老版本
        other => blend(other, i, l),
    }
}

/// 色相（0..1）：HSV 与 HSL 共用。
fn hue_of(c: Rgb, max: f32, delta: f32) -> f32 {
    let mut h = if c[0] == max {
        (c[1] - c[2]) / delta
    } else if c[1] == max {
        2.0 + (c[2] - c[0]) / delta
    } else {
        4.0 + (c[0] - c[1]) / delta
    };
    h /= 6.0;
    if h < 0.0 {
        h += 1.0;
    } else if h > 1.0 {
        h -= 1.0;
    }
    h
}

fn rgb_to_hsv(c: Rgb) -> Rgb {
    let max = max3(c);
    let delta = max - min3(c);
    let s = if max != 0.0 { delta / max } else { 0.0 };
    let h = if s == 0.0 { 0.0 } else { hue_of(c, max, delta) };
    [h, s, max]
}

fn hsv_to_rgb(hsv: Rgb) -> Rgb {
    let [h, s, v] = hsv;
    if s == 0.0 {
        return [v; 3];
    }
    let h = if h == 1.0 { 0.0 } else { h } * 6.0;
    let sector = h.floor();
    let f = h - sector;
    let w = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match sector as i32 {
        0 => [v, t, w],
        1 => [q, v, w],
        2 => [w, v, t],
        3 => [w, q, v],
        4 => [t, w, v],
        _ => [v, w, q],
    }
}

fn rgb_to_hsl(c: Rgb) -> Rgb {
    let max = max3(c);
    let min = min3(c);
    let l = (max + min) / 2.0;
    if max == min {
        return [0.0, 0.0, l];
    }
    let delta = max - min;
    let s = if l <= 0.5 {
        delta / (max + min)
    } else {
        delta / (2.0 - max - min)
    };
    [hue_of(c, max, delta), s, l]
}

fn hsl_to_rgb(hsl: Rgb) -> Rgb {
    let [h, s, l] = hsl;
    if s == 0.0 {
        return [l; 3];
    }
    let m2 = if l <= 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let m1 = 2.0 * l - m2;
    let part = |hue: f32| {
        let hue = if hue > 1.0 {
            hue - 1.0
        } else if hue < 0.0 {
            hue + 1.0
        } else {
            hue
        };
        if hue < 1.0 / 6.0 {
            m1 + (m2 - m1) * hue * 6.0
        } else if hue < 0.5 {
            m2
        } else if hue < 2.0 / 3.0 {
            m1 + (m2 - m1) * (2.0 / 3.0 - hue) * 6.0
        } else {
            m1
        }
    };
    [part(h + 1.0 / 3.0), part(h), part(h - 1.0 / 3.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Rgb, b: Rgb) {
        for c in 0..3 {
            assert!((a[c] - b[c]).abs() < 1e-4, "{a:?} != {b:?}");
        }
    }

    #[test]
    fn the_simple_formulas_do_what_their_names_say() {
        let (i, l) = ([0.8, 0.5, 0.2], [0.5, 0.5, 0.5]);
        near(blend(Op::Multiply, i, l), [0.4, 0.25, 0.1]);
        near(blend(Op::Screen, i, l), [0.9, 0.75, 0.6]);
        near(blend(Op::Difference, i, l), [0.3, 0.0, 0.3]);
        near(blend(Op::Addition, i, l), [1.3, 1.0, 0.7]);
        near(blend(Op::Subtract, i, l), [0.3, 0.0, -0.3]);
        near(blend(Op::DarkenOnly, i, l), [0.5, 0.5, 0.2]);
        near(blend(Op::LightenOnly, i, l), [0.8, 0.5, 0.5]);
        near(blend(Op::GrainExtract, i, l), [0.8, 0.5, 0.2]);
        near(blend(Op::GrainMerge, i, l), [0.8, 0.5, 0.2]);
        near(blend(Op::LinearBurn, i, l), [0.3, 0.0, -0.3]);
        near(blend(Op::Exclusion, i, l), [0.5, 0.5, 0.5]);
        near(blend(Op::HardMix, i, l), [1.0, 1.0, 0.0]);
        // 50% 灰的叠加、线性光、点光都不改变颜色
        near(blend(Op::Overlay, i, l), i);
        near(blend(Op::LinearLight, i, l), i);
        near(
            blend(Op::PinLight, [0.8, 0.5, 0.2], [0.5, 0.5, 0.5]),
            [0.8, 0.5, 0.2],
        );
    }

    #[test]
    fn division_never_produces_infinities_or_nans() {
        for op in [
            Op::Divide,
            Op::Dodge,
            Op::Burn,
            Op::VividLight,
            Op::Luminance,
        ] {
            for i in [0.0, 0.3, 1.0] {
                for l in [0.0, 0.5, 1.0] {
                    let out = blend(op, [i; 3], [l; 3]);
                    assert!(out.iter().all(|v| v.is_finite()), "{op:?} {i} {l}: {out:?}");
                }
            }
        }
        near(blend(Op::Divide, [0.25; 3], [0.5; 3]), [0.5; 3]);
        near(blend(Op::Divide, [0.0; 3], [0.0; 3]), [0.0; 3]);
        assert_eq!(blend(Op::Dodge, [0.5; 3], [1.0; 3])[0], SAFE_DIV_MAX);
        let out = legacy(Op::Burn, [0.0; 3], [0.0; 3]);
        assert!(out.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn color_modes_keep_what_they_promise_to_keep() {
        let (i, l) = ([0.2, 0.6, 0.4], [0.9, 0.1, 0.3]);
        // 明度：HSV 的 V 取图层的，色相与饱和度不变
        let out = blend(Op::HsvValue, i, l);
        assert!((max3(out) - 0.9).abs() < 1e-4);
        assert!((out[0] / out[1] - i[0] / i[1]).abs() < 1e-4);
        // 色相：换成图层的，V 不变
        let out = blend(Op::HsvHue, i, l);
        assert!((max3(out) - max3(i)).abs() < 1e-4);
        // 饱和度：图层是灰色时，结果是没有饱和度的灰
        let out = blend(Op::HsvSaturation, i, [0.5; 3]);
        near(out, [0.6; 3]);
        // HSL 颜色：明度取背景的
        let out = blend(Op::HslColor, i, l);
        assert!(
            ((min3(out) + max3(out)) / 2.0 - 0.4).abs() < 1e-3,
            "{out:?}"
        );
        // 图层是纯黑纯白时 HSL 颜色没有色彩可给，得到背景明度的灰
        near(blend(Op::HslColor, i, [0.0; 3]), [0.4; 3]);
        // 亮度模式：背景按亮度比例缩放
        let out = blend(Op::Luminance, [0.4; 3], [0.2; 3]);
        near(out, [0.2; 3]);
        // LCH：色相换成图层的但彩度不变
        let lab_i = [50.0, 30.0, 0.0];
        let lab_l = [70.0, 0.0, 10.0];
        let out = blend(Op::LchHue, lab_i, lab_l);
        near(out, [50.0, 0.0, 30.0]);
        near(blend(Op::LchChroma, lab_i, lab_l), [50.0, 10.0, 0.0]);
        near(blend(Op::LchColor, lab_i, lab_l), [50.0, 0.0, 10.0]);
        near(blend(Op::LchLightness, lab_i, lab_l), [70.0, 30.0, 0.0]);
        // 图层没有色彩时，色相不变
        near(blend(Op::LchHue, lab_i, [70.0, 0.0, 0.0]), lab_i);
    }

    #[test]
    fn hsv_and_hsl_conversions_round_trip() {
        for c in [
            [0.2, 0.5, 0.8],
            [0.9, 0.1, 0.1],
            [0.0, 0.0, 0.0],
            [0.4, 0.4, 0.4],
            [1.0, 1.0, 0.0],
        ] {
            near(hsv_to_rgb(rgb_to_hsv(c)), c);
            near(hsl_to_rgb(rgb_to_hsl(c)), c);
        }
        near(rgb_to_hsv([1.0, 0.0, 0.0]), [0.0, 1.0, 1.0]);
        near(rgb_to_hsv([0.0, 1.0, 0.0]), [1.0 / 3.0, 1.0, 1.0]);
        near(rgb_to_hsl([0.0, 0.0, 1.0]), [2.0 / 3.0, 1.0, 0.5]);
    }

    #[test]
    fn legacy_formulas_clamp_and_use_the_old_midpoint() {
        near(legacy(Op::Addition, [0.8; 3], [0.5; 3]), [1.0; 3]);
        near(legacy(Op::Subtract, [0.2; 3], [0.5; 3]), [0.0; 3]);
        near(
            legacy(Op::GrainMerge, [0.3; 3], [128.0 / 255.0; 3]),
            [0.3; 3],
        );
        near(legacy(Op::Divide, [0.5; 3], [0.25; 3]), [1.0; 3]);
        // 图层没有饱和度，色相不起作用
        near(
            legacy(Op::HsvHue, [0.5, 0.2, 0.1], [0.5; 3]),
            [0.5, 0.2, 0.1],
        );
        near(
            legacy(Op::HsvValue, [0.5, 0.25, 0.0], [0.0, 1.0, 0.0]),
            [1.0, 0.5, 0.0],
        );
        // 老模式里没有的，退回新公式
        near(
            legacy(Op::PinLight, [0.8; 3], [0.5; 3]),
            blend(Op::PinLight, [0.8; 3], [0.5; 3]),
        );
    }
}
