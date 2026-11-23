//! 换色的滤镜：颜色滤镜（给整幅图蒙一层色调）与替换颜色（把某段色相里的颜色换掉）。
//!
//! 都在非预乘颜色上做、alpha 不动，见 [`map_rgb`]。

use super::pointwise::map_rgb;
use crate::straight::unpremultiply;
use crate::Bitmap;

// ---------- 颜色滤镜 ----------

/// 亮度：W3C 合成规范里的 `Lum`（0.30R + 0.59G + 0.11B），权重凑成 256。
#[inline]
fn lum(c: [i32; 3]) -> i32 {
    (77 * c[0] + 151 * c[1] + 28 * c[2] + 128) >> 8
}

/// 色相 `hue`（度）、饱和度与明度都拉满的纯色。
fn pure(hue: u32) -> [i32; 3] {
    let h = f64::from(hue % 360) / 60.0;
    let (up, down) = (h.fract(), 1.0 - h.fract());
    let rgb = match h as u32 {
        0 => [1.0, up, 0.0],
        1 => [down, 1.0, 0.0],
        2 => [0.0, 1.0, up],
        3 => [0.0, down, 1.0],
        4 => [up, 0.0, 1.0],
        _ => [1.0, 0.0, down],
    };
    rgb.map(|v: f64| (v * 255.0).round() as i32)
}

/// W3C 的 `ClipColor`：分量越出 0..=255 时，沿着与同亮度灰色的连线拉回来，亮度不变。
fn clip(c: [i32; 3]) -> [i32; 3] {
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let mut out = c;
    if n < 0 {
        out = out.map(|v| l + (v - l) * l / (l - n).max(1));
    }
    if x > 255 {
        out = out.map(|v| l + (v - l) * (255 - l) / (x - l).max(1));
    }
    out.map(|v| v.clamp(0, 255))
}

/// 保留 `c` 的色相与饱和度、把亮度换成 `l`（W3C 的 `SetLum`）。
fn with_lum(c: [i32; 3], l: i32) -> [i32; 3] {
    let d = l - lum(c);
    clip(c.map(|v| v + d))
}

/// 颜色滤镜：每个像素向“同亮度的滤镜色”靠拢 `density`（0..=100）%。滤镜色是色相 `hue`（度）
/// 的纯色，混合前先调到该像素的亮度，所以只改颜色、不改明暗——暖色、冷色的“照片滤镜”就是这么回事，
/// 浓度拉满则是单色调。同亮度的滤镜色只取决于亮度，一张 256 项的表就够。
pub(super) fn tint(bmp: &Bitmap, hue: u32, density: u32) -> Bitmap {
    let density = density.min(100) as i32;
    let filter = pure(hue);
    let toned: Vec<[i32; 3]> = (0..256).map(|l| with_lum(filter, l)).collect();
    map_rgb(bmp, move |r, g, b| {
        let t = toned[lum([r as i32, g as i32, b as i32]) as usize];
        let mix = |c: u32, t: i32| ((c as i32 * (100 - density) + t * density + 50) / 100) as u32;
        (mix(r, t[0]), mix(g, t[1]), mix(b, t[2]))
    })
}

// ---------- 替换颜色 ----------

/// 两个色相（度，0..360）之间的角距离，0..=180。
fn gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(360.0 - d)
}

/// 0 到 1 之间平滑过渡。
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// RGB（0..=1）→ 色相（度，0..360）、饱和度、明度（0..=1）。灰色（三个分量相等）的色相算 0、饱和度为 0。
fn hsv([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    if d <= 0.0 {
        return (0.0, 0.0, max);
    }
    let sector = if max == r {
        (g - b) / d
    } else if max == g {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    };
    ((sector * 60.0).rem_euclid(360.0), d / max, max)
}

/// 预乘 ARGB 像素的色相，度（0..360）。透明的、灰色一类饱和度不到 10% 的像素没有可靠的色相，
/// 返回 `None`。界面用它从图上点选“要替换的颜色”。
pub fn hue_of(p: u32) -> Option<u32> {
    let a = p >> 24;
    if a == 0 {
        return None;
    }
    let rgb =
        [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF].map(|c| unpremultiply(c, a) as f32 / 255.0);
    let (h, s, _) = hsv(rgb);
    (s >= 0.1).then(|| h.round() as u32 % 360)
}

/// 色相（度）、饱和度、明度（0..=1）→ RGB（0..=1）。
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let sector = (h.floor() as u32).min(5);
    let f = h - sector as f32;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match sector {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// 替换颜色。色相落在 `hue`（度）两侧各 `range` 度以内的像素算选中的：里面一半（离 `hue` 不超过
/// `range/2`）全选，再往外渐渐淡出；灰色、近乎灰色的像素没有稳定的色相，不选。选中的像素色相转 `shift` 度，
/// 饱和度（离同亮度灰色的距离）按比例增减，最后向白（`lightness` 为正）或向黑（为负）混合 `lightness`（−100..=100）%；
/// 各项都按选中的程度施加，没选中的像素分毫不动。
pub(super) fn recolor(
    bmp: &Bitmap,
    hue: u32,
    range: u32,
    shift: i32,
    saturation: i32,
    lightness: i32,
) -> Bitmap {
    let target = (hue % 360) as f32;
    let range = range.clamp(1, 180) as f32;
    let shift = shift.clamp(-180, 180) as f32;
    let saturation = saturation.clamp(-100, 100) as f32 / 100.0;
    let lightness = lightness.clamp(-100, 100) as f32 / 100.0;
    map_rgb(bmp, move |r, g, b| {
        let (h, s, max) = hsv([r, g, b].map(|c| c as f32 / 255.0));
        if s <= 0.0 {
            return (r, g, b);
        }
        let w = smooth((range - gap(h, target)) / (range * 0.5)) * smooth((s - 0.05) / 0.2);
        if w <= 0.0 {
            return (r, g, b);
        }
        // 色相转过之后，再相对同亮度的灰色拉开或收拢颜色，最后向白或黑混合
        let turned = hsv_to_rgb(h + shift * w, s, max);
        let gray = 0.30 * turned[0] + 0.59 * turned[1] + 0.11 * turned[2];
        let spread = (1.0 + saturation * w).max(0.0);
        let k = lightness * w;
        let [r, g, b] = turned.map(|c| {
            let c = (gray + (c - gray) * spread).clamp(0.0, 1.0);
            let c = if k >= 0.0 {
                c + (1.0 - c) * k
            } else {
                c * (1.0 + k)
            };
            (c * 255.0 + 0.5) as u32
        });
        (r, g, b)
    })
}

#[cfg(test)]
mod tests;
