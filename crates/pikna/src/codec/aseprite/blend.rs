//! Aseprite 的像素混合：8 位整数，与 Aseprite 画出来的结果逐位一致。
//!
//! 公式出自 PDF 规范的混合模式附录（分离的与非分离的两组），Aseprite 在上面用 8 位整数的
//! 乘除法（`MUL_UN8`、`DIV_UN8`，pixman 的写法）实现，并有两处自己的约定：
//! 先把“混合后的颜色”当成源色按普通模式盖上去，再按底色的不透明度在“普通”与“混合”两个结果之间过渡；
//! 饱和度调整里挑最小、中间、最大分量的写法在两个分量相等时是错的，照错的写，才与 Aseprite 一致。
//! 像素都是不预乘的 RGBA。

pub(super) type Rgba = [u8; 4];

/// 图层的混合模式（文件里的编号 0 到 18）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Addition,
    Subtract,
    Divide,
}

impl Mode {
    /// 文件里的编号；不认识的（比这份规范还新的）是 `None`。
    pub fn from_id(id: u16) -> Option<Mode> {
        Some(match id {
            0 => Mode::Normal,
            1 => Mode::Multiply,
            2 => Mode::Screen,
            3 => Mode::Overlay,
            4 => Mode::Darken,
            5 => Mode::Lighten,
            6 => Mode::ColorDodge,
            7 => Mode::ColorBurn,
            8 => Mode::HardLight,
            9 => Mode::SoftLight,
            10 => Mode::Difference,
            11 => Mode::Exclusion,
            12 => Mode::Hue,
            13 => Mode::Saturation,
            14 => Mode::Color,
            15 => Mode::Luminosity,
            16 => Mode::Addition,
            17 => Mode::Subtract,
            18 => Mode::Divide,
            _ => return None,
        })
    }
}

/// `a * b / 255`，四舍五入；`a` 可以是负的（过渡时用）。
fn mul(a: i32, b: i32) -> i32 {
    let t = a * b + 0x80;
    ((t >> 8) + t) >> 8
}

/// `a * 255 / b`，四舍五入。
fn div(a: i32, b: i32) -> i32 {
    (a * 255 + b / 2) / b
}

/// 两个 0 到 255 的不透明度相乘（图层的与图元的）。
pub(super) fn scale(a: u8, b: u8) -> u8 {
    mul(i32::from(a), i32::from(b)) as u8
}

/// 把 `src` 以 `opacity` 的不透明度盖到 `backdrop` 上（普通模式）。
pub(super) fn normal(backdrop: Rgba, src: Rgba, opacity: u8) -> Rgba {
    let [br, bg, bb, ba] = backdrop.map(i32::from);
    let [sr, sg, sb, sa] = src.map(i32::from);
    if ba == 0 {
        return [src[0], src[1], src[2], mul(sa, i32::from(opacity)) as u8];
    }
    if sa == 0 {
        return backdrop;
    }
    let sa = mul(sa, i32::from(opacity));
    let alpha = sa + ba - mul(ba, sa);
    let over = |b: i32, s: i32| (b + (s - b) * sa / alpha) as u8;
    [over(br, sr), over(bg, sg), over(bb, sb), alpha as u8]
}

/// 在两个颜色之间按 `opacity` 过渡（`opacity` 为 0 是 `backdrop`，255 是 `src`）。
fn merge(backdrop: Rgba, src: Rgba, opacity: i32) -> Rgba {
    let [br, bg, bb, ba] = backdrop.map(i32::from);
    let [sr, sg, sb, sa] = src.map(i32::from);
    let (r, g, b) = if ba == 0 {
        (sr, sg, sb)
    } else if sa == 0 {
        (br, bg, bb)
    } else {
        (
            br + mul(sr - br, opacity),
            bg + mul(sg - bg, opacity),
            bb + mul(sb - bb, opacity),
        )
    };
    let a = ba + mul(sa - ba, opacity);
    if a == 0 {
        [0; 4]
    } else {
        [r as u8, g as u8, b as u8, a as u8]
    }
}

/// 把 `src` 以 `mode` 混合到 `backdrop` 上；`opacity` 是图层与图元合起来的不透明度。
pub(super) fn composite(mode: Mode, backdrop: Rgba, src: Rgba, opacity: u8) -> Rgba {
    if mode == Mode::Normal || backdrop[3] == 0 {
        return normal(backdrop, src, opacity);
    }
    let plain = normal(backdrop, src, opacity);
    let mixed = normal(backdrop, mix(mode, backdrop, src), opacity);
    let backdrop_alpha = i32::from(backdrop[3]);
    let toward_mixed = merge(plain, mixed, backdrop_alpha);
    let source_alpha = mul(i32::from(src[3]), i32::from(opacity));
    merge(toward_mixed, mixed, mul(backdrop_alpha, source_alpha))
}

/// 源色换成混合之后的颜色，不透明度仍是源的。
fn mix(mode: Mode, backdrop: Rgba, src: Rgba) -> Rgba {
    let separable = |f: fn(i32, i32) -> i32| {
        let channel = |i: usize| f(i32::from(backdrop[i]), i32::from(src[i])) as u8;
        [channel(0), channel(1), channel(2), src[3]]
    };
    match mode {
        Mode::Normal => src,
        Mode::Multiply => separable(mul),
        Mode::Screen => separable(screen),
        Mode::Overlay => separable(|b, s| hard_light(s, b)),
        Mode::Darken => separable(i32::min),
        Mode::Lighten => separable(i32::max),
        Mode::ColorDodge => separable(color_dodge),
        Mode::ColorBurn => separable(color_burn),
        Mode::HardLight => separable(hard_light),
        Mode::SoftLight => separable(soft_light),
        Mode::Difference => separable(|b, s| (b - s).abs()),
        Mode::Exclusion => separable(|b, s| b + s - 2 * mul(b, s)),
        Mode::Divide => separable(divide),
        Mode::Addition => separable(|b, s| (b + s).min(255)),
        Mode::Subtract => separable(|b, s| (b - s).max(0)),
        Mode::Hue | Mode::Saturation | Mode::Color | Mode::Luminosity => {
            let unit = |c: Rgba| [c[0], c[1], c[2]].map(|v| f64::from(v) / 255.0);
            let [r, g, b] = non_separable(mode, unit(backdrop), unit(src));
            // 向零取整，不是四舍五入：与 Aseprite 一致
            let byte = |v: f64| ((v * 255.0) as i32).clamp(0, 255) as u8;
            [byte(r), byte(g), byte(b), src[3]]
        }
    }
}

fn screen(b: i32, s: i32) -> i32 {
    b + s - mul(b, s)
}

fn hard_light(b: i32, s: i32) -> i32 {
    if s < 128 {
        mul(b, s << 1)
    } else {
        screen(b, (s << 1) - 255)
    }
}

fn color_dodge(b: i32, s: i32) -> i32 {
    if b == 0 {
        return 0;
    }
    let s = 255 - s;
    if b >= s {
        255
    } else {
        div(b, s)
    }
}

fn color_burn(b: i32, s: i32) -> i32 {
    if b == 255 {
        return 255;
    }
    let b = 255 - b;
    if b >= s {
        0
    } else {
        255 - div(b, s)
    }
}

fn divide(b: i32, s: i32) -> i32 {
    if b == 0 {
        0
    } else if b >= s {
        255
    } else {
        div(b, s)
    }
}

/// W3C 的柔光公式，用 f64 算，结果四舍五入。
fn soft_light(b: i32, s: i32) -> i32 {
    let b = f64::from(b) / 255.0;
    let s = f64::from(s) / 255.0;
    let d = if b <= 0.25 {
        ((16.0 * b - 12.0) * b + 4.0) * b
    } else {
        b.sqrt()
    };
    let r = if s <= 0.5 {
        b - (1.0 - 2.0 * s) * b * (1.0 - b)
    } else {
        b + (2.0 * s - 1.0) * (d - b)
    };
    (r * 255.0 + 0.5) as u32 as i32
}

/// 色相、饱和度、颜色、明度：按 PDF 规范的非分离混合模式，颜色是 0 到 1 的浮点数。
fn non_separable(mode: Mode, backdrop: [f64; 3], src: [f64; 3]) -> [f64; 3] {
    match mode {
        Mode::Hue => set_lum(set_sat(src, sat(backdrop)), lum(backdrop)),
        Mode::Saturation => set_lum(set_sat(backdrop, sat(src)), lum(backdrop)),
        Mode::Color => set_lum(src, lum(backdrop)),
        _ => set_lum(backdrop, lum(src)),
    }
}

fn lum([r, g, b]: [f64; 3]) -> f64 {
    0.3 * r + 0.59 * g + 0.11 * b
}

/// 规范里叫饱和度，其实是最大分量减最小分量（色度）。
fn sat([r, g, b]: [f64; 3]) -> f64 {
    r.max(g.max(b)) - r.min(g.min(b))
}

fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

/// 颜色越出 0..1 的话，朝着它的明度收拢回来。
fn clip_color(c: [f64; 3]) -> [f64; 3] {
    let l = lum(c);
    let lowest = c[0].min(c[1].min(c[2]));
    let highest = c[0].max(c[1].max(c[2]));
    let mut c = c;
    if lowest < 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - lowest));
    }
    if highest > 1.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (highest - l));
    }
    c
}

/// 把色度调成 `s`，保持三个分量的大小次序。
fn set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
    let (min, mid, max) = ranks(c);
    let mut out = c;
    if c[max] > c[min] {
        out[mid] = (c[mid] - c[min]) * s / (c[max] - c[min]);
        out[max] = s;
    } else {
        out[mid] = 0.0;
        out[max] = 0.0;
    }
    out[min] = 0.0;
    out
}

/// 最小、中间、最大的分量是哪一个（0 红、1 绿、2 蓝）。
///
/// 照 Aseprite 的写法，不是排序：两个分量相等且小于第三个（r == g < b）时，它挑出来的
/// 最小与中间是同一个。要与 Aseprite 的画面一致，只能照错的来。
fn ranks([r, g, b]: [f64; 3]) -> (usize, usize, usize) {
    let min = if r < g.min(b) {
        0
    } else if g < b {
        1
    } else {
        2
    };
    let max = if r > g.max(b) {
        0
    } else if g > b {
        1
    } else {
        2
    };
    let mid = if r > g {
        if g > b {
            1
        } else if r > b {
            2
        } else {
            0
        }
    } else if g > b {
        if b > r {
            2
        } else {
            0
        }
    } else {
        1
    };
    (min, mid, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: [Mode; 19] = [
        Mode::Normal,
        Mode::Multiply,
        Mode::Screen,
        Mode::Overlay,
        Mode::Darken,
        Mode::Lighten,
        Mode::ColorDodge,
        Mode::ColorBurn,
        Mode::HardLight,
        Mode::SoftLight,
        Mode::Difference,
        Mode::Exclusion,
        Mode::Hue,
        Mode::Saturation,
        Mode::Color,
        Mode::Luminosity,
        Mode::Addition,
        Mode::Subtract,
        Mode::Divide,
    ];

    #[test]
    fn ids_cover_exactly_the_nineteen_modes_in_file_order() {
        for (id, mode) in MODES.iter().enumerate() {
            assert_eq!(Mode::from_id(id as u16), Some(*mode));
        }
        assert_eq!(Mode::from_id(19), None);
        assert_eq!(Mode::from_id(u16::MAX), None);
    }

    #[test]
    fn rounding_helpers_match_pixman() {
        assert_eq!(mul(255, 255), 255);
        assert_eq!(mul(128, 128), 64);
        assert_eq!(mul(0, 200), 0);
        assert_eq!(mul(-100, 255), -100);
        assert_eq!(div(1, 2), 128);
        assert_eq!(div(100, 200), 128);
    }

    #[test]
    fn normal_follows_the_over_operator() {
        let opaque_blue = [0, 205, 249, 255];
        let orange = [237, 118, 20, 255];
        assert_eq!(normal(opaque_blue, orange, 128), [118, 162, 135, 255]);
        assert_eq!(normal(opaque_blue, orange, 255), orange);
        assert_eq!(normal(opaque_blue, orange, 0), opaque_blue);
        assert_eq!(normal([0; 4], [9, 8, 7, 200], 255), [9, 8, 7, 200]);
        assert_eq!(normal([9, 8, 7, 200], [1, 2, 3, 0], 255), [9, 8, 7, 200]);
        // 半透明盖半透明：不透明度 = a + b - a*b
        let [_, _, _, alpha] = normal([100, 100, 100, 128], [200, 200, 200, 128], 255);
        assert_eq!(alpha, 192);
    }

    #[test]
    fn merge_moves_between_the_two_colors() {
        let a = [10, 20, 30, 255];
        let b = [210, 120, 30, 255];
        assert_eq!(merge(a, b, 0), a);
        assert_eq!(merge(a, b, 255), b);
        assert_eq!(merge(a, b, 128), [110, 70, 30, 255]);
        // 底下什么也没有：颜色取源的，不透明度照比例过渡
        assert_eq!(merge([0; 4], b, 7), [210, 120, 30, 7]);
    }

    #[test]
    fn every_mode_over_nothing_is_just_the_source() {
        let src = [30, 140, 250, 200];
        for mode in MODES {
            assert_eq!(composite(mode, [0; 4], src, 255), src, "{mode:?}");
        }
    }

    #[test]
    fn a_fully_transparent_source_changes_nothing() {
        let backdrop = [30, 140, 250, 200];
        for mode in MODES {
            assert_eq!(composite(mode, backdrop, [9, 9, 9, 0], 255), backdrop);
        }
    }

    #[test]
    fn separable_modes_on_opaque_pixels() {
        let b = [200, 100, 50, 255];
        let s = [100, 200, 255, 255];
        let on = |mode| {
            let [r, g, b, a] = composite(mode, b, s, 255);
            assert_eq!(a, 255);
            [r, g, b]
        };
        assert_eq!(on(Mode::Multiply), [78, 78, 50]);
        assert_eq!(on(Mode::Screen), [222, 222, 255]);
        assert_eq!(on(Mode::Darken), [100, 100, 50]);
        assert_eq!(on(Mode::Lighten), [200, 200, 255]);
        assert_eq!(on(Mode::Difference), [100, 100, 205]);
        assert_eq!(on(Mode::Addition), [255, 255, 255]);
        assert_eq!(on(Mode::Subtract), [100, 0, 0]);
        assert_eq!(on(Mode::Divide), [255, 128, 50]);
        // 白色的源让减淡顶到头，让加深原样不动
        let white = [255, 255, 255, 255];
        assert_eq!(composite(Mode::ColorDodge, b, white, 255), white);
        assert_eq!(
            composite(Mode::ColorBurn, b, white, 255),
            [b[0], b[1], b[2], 255]
        );
    }

    #[test]
    fn color_burn_and_dodge_edges() {
        assert_eq!(color_dodge(0, 0), 0);
        assert_eq!(color_dodge(255, 0), 255);
        assert_eq!(color_dodge(100, 255), 255);
        assert_eq!(color_burn(255, 0), 255);
        assert_eq!(color_burn(0, 0), 0);
        assert_eq!(color_burn(100, 255), 255 - div(155, 255));
    }

    #[test]
    fn luminosity_and_color_keep_the_backdrop_brightness() {
        let b = [200, 100, 50, 255];
        let s = [10, 220, 90, 255];
        let [r, g, bl, _] = composite(Mode::Color, b, s, 255);
        let luma = |c: [f64; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        let before = luma([200.0, 100.0, 50.0]);
        let after = luma([f64::from(r), f64::from(g), f64::from(bl)]);
        assert!((before - after).abs() < 2.0, "{before} {after}");
        let [r, g, bl, _] = composite(Mode::Luminosity, b, s, 255);
        let want = luma([10.0, 220.0, 90.0]);
        let got = luma([f64::from(r), f64::from(g), f64::from(bl)]);
        assert!((want - got).abs() < 2.0, "{want} {got}");
    }

    #[test]
    fn no_chroma_means_gray_under_the_hue_and_saturation_modes() {
        // 要被调色度的那个颜色三个分量互不相等：排序没有歧义，不会撞上 `ranks` 的写法错误
        let gray = [120, 120, 120, 255];
        let tint = [250, 40, 90, 255];
        // 色相：源色的色相，配底色的色度（灰的是 0）
        let [r, g, b, _] = composite(Mode::Hue, gray, tint, 255);
        assert!(r == g && g == b, "{r} {g} {b}");
        // 饱和度：底色的色相，配源色的色度（灰的是 0）
        let [r, g, b, _] = composite(Mode::Saturation, tint, gray, 255);
        assert!(r == g && g == b, "{r} {g} {b}");
    }

    #[test]
    fn equal_components_trip_the_same_bug_as_aseprite() {
        // 色相模式：源色 g == b < r 时，Aseprite 的挑选把最小与中间都当成蓝，绿一直没被清零，
        // 所以底色是灰的也画不出灰来
        let tint = [250, 40, 40, 255];
        let gray = [120, 120, 120, 255];
        let [r, g, b, _] = composite(Mode::Hue, gray, tint, 255);
        assert!(!(r == g && g == b), "{r} {g} {b}");
        // 饱和度模式被调色度的是底色：灰的底色三个分量全相等，同样撞上
        let [r, g, b, _] = composite(Mode::Saturation, gray, [250, 40, 90, 255], 255);
        assert!(!(r == g && g == b), "{r} {g} {b}");
    }

    #[test]
    fn the_saturation_ranking_keeps_aseprites_quirk() {
        assert_eq!(ranks([0.1, 0.5, 0.9]), (0, 1, 2));
        assert_eq!(ranks([0.9, 0.5, 0.1]), (2, 1, 0));
        assert_eq!(ranks([0.5, 0.1, 0.9]), (1, 0, 2));
        // r == g < b：规范的排序会给 (0 或 1, 另一个, 2)，Aseprite 的写法把最小与中间都挑成了绿
        assert_eq!(ranks([0.2, 0.2, 0.8]), (1, 1, 2));
    }

    #[test]
    fn blending_at_half_opacity_lies_between_the_two_extremes() {
        let b = [200, 100, 50, 255];
        let s = [100, 200, 255, 255];
        for mode in MODES {
            let none = composite(mode, b, s, 0);
            let all = composite(mode, b, s, 255);
            let half = composite(mode, b, s, 128);
            assert_eq!(none, b, "{mode:?}");
            for i in 0..3 {
                let (lo, hi) = (none[i].min(all[i]), none[i].max(all[i]));
                let inside = half[i] >= lo.saturating_sub(1) && half[i] <= hi.saturating_add(1);
                assert!(inside, "{mode:?}");
            }
        }
    }
}
