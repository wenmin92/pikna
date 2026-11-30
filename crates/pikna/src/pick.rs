//! 取色（`pick-color`）：把指针下的一个像素说成常见的几种写法。纯计算，不依赖窗口，便于测试。

use pikna_raster::Bitmap;

use crate::view::View;

/// 复制颜色值时用哪种写法（`view.pick_format`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    /// `#3a7bd5`；半透明的带上不透明度：`#3a7bd580`。
    #[default]
    Hex,
    /// `rgb(58, 123, 213)`；半透明的是 `rgba(58, 123, 213, 0.5)`。
    Rgb,
    /// `hsl(215, 65%, 53%)`；半透明的是 `hsla(215, 65%, 53%, 0.5)`。
    Hsl,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Hex, Format::Rgb, Format::Hsl];

    /// 在配置里的写法。
    pub fn key(self) -> &'static str {
        match self {
            Format::Hex => "hex",
            Format::Rgb => "rgb",
            Format::Hsl => "hsl",
        }
    }

    /// 读配置里的写法：不分大小写、不计前后空白；不认识的是 `None`。
    pub fn from_key(text: &str) -> Option<Format> {
        let text = text.trim().to_ascii_lowercase();
        Format::ALL.into_iter().find(|f| f.key() == text)
    }
}

/// 一个像素的颜色（非预乘：红绿蓝与不透明度各自独立）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pixel {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Pixel {
    /// 位图里存的是预乘的 `0xAARRGGBB`：半透明的像素要除回不透明度，才是用户在图上看到、想要的颜色。
    pub fn from_premultiplied(argb: u32) -> Pixel {
        let a = argb >> 24;
        let straight = |shift: u32| {
            let c = (argb >> shift) & 0xFF;
            if a == 0 || a == 255 {
                c as u8
            } else {
                ((c * 255 + a / 2) / a).min(255) as u8
            }
        };
        Pixel {
            r: straight(16),
            g: straight(8),
            b: straight(0),
            a: a as u8,
        }
    }

    /// 不透明度，0～1，最多两位小数（`0.5`、`0.25`、`1`）。
    fn alpha_text(self) -> String {
        let alpha = (f64::from(self.a) / 255.0 * 100.0).round() / 100.0;
        alpha.to_string()
    }

    /// `#rrggbb`；半透明的在后面再跟两位不透明度。
    pub fn hex(self) -> String {
        let Pixel { r, g, b, a } = self;
        if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }

    /// `rgb(r, g, b)`；半透明的是 `rgba(r, g, b, 不透明度)`。
    pub fn rgb(self) -> String {
        let Pixel { r, g, b, a } = self;
        if a == 255 {
            format!("rgb({r}, {g}, {b})")
        } else {
            format!("rgba({r}, {g}, {b}, {})", self.alpha_text())
        }
    }

    /// 色相（度，0～359）、饱和度与亮度（百分数），都四舍五入到整数。
    pub fn hsl_parts(self) -> (u16, u8, u8) {
        let unit = |c: u8| f64::from(c) / 255.0;
        let (r, g, b) = (unit(self.r), unit(self.g), unit(self.b));
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let lightness = (max + min) / 2.0;
        let span = max - min;
        let (hue, saturation) = if span == 0.0 {
            (0.0, 0.0)
        } else {
            let saturation = span / (1.0 - (2.0 * lightness - 1.0).abs());
            let sector = if max == r {
                ((g - b) / span).rem_euclid(6.0)
            } else if max == g {
                (b - r) / span + 2.0
            } else {
                (r - g) / span + 4.0
            };
            (sector * 60.0, saturation)
        };
        (
            // 359.6 度四舍五入成 360，就是 0 度
            (hue.round() as u16) % 360,
            (saturation * 100.0).round() as u8,
            (lightness * 100.0).round() as u8,
        )
    }

    /// `hsl(h, s%, l%)`；半透明的是 `hsla(h, s%, l%, 不透明度)`。
    pub fn hsl(self) -> String {
        let (h, s, l) = self.hsl_parts();
        if self.a == 255 {
            format!("hsl({h}, {s}%, {l}%)")
        } else {
            format!("hsla({h}, {s}%, {l}%, {})", self.alpha_text())
        }
    }

    /// 按 `format` 写成文字。
    pub fn text(self, format: Format) -> String {
        match format {
            Format::Hex => self.hex(),
            Format::Rgb => self.rgb(),
            Format::Hsl => self.hsl(),
        }
    }

    /// 完全透明的像素：颜色没有意义（预乘之后红绿蓝都成了 0）。
    pub fn is_clear(self) -> bool {
        self.a == 0
    }

    /// 信息条里的一行：图上的位置（从 0 数起，与“详细信息”里的尺寸同一套坐标）与三种写法。
    pub fn readout(self, x: u32, y: u32) -> String {
        if self.is_clear() {
            return format!("{x}, {y} · 透明（这一点没有颜色）");
        }
        format!(
            "{x}, {y} · {} · {} · {}",
            self.hex(),
            self.rgb(),
            self.hsl()
        )
    }

    /// 不带不透明度的 `0xFFRRGGBB`：色卡里的“颜色本身”。
    pub fn solid(self) -> u32 {
        0xFF00_0000 | u32::from(self.r) << 16 | u32::from(self.g) << 8 | u32::from(self.b)
    }
}

/// 窗口里 `p` 处对着的原图像素：位置（从 0 数起）与颜色。指在图外就没有。
/// 取的是原图（缩放、抗锯齿之前）的像素，放大再多倍也是图里真有的那一点。
pub fn sample(bmp: &Bitmap, view: View, p: (f64, f64)) -> Option<((u32, u32), Pixel)> {
    let (x, y) = view.to_image(p);
    if !(x >= 0.0 && y >= 0.0 && x < bmp.w as f64 && y < bmp.h as f64) {
        return None;
    }
    let (col, row) = (x as usize, y as usize);
    let argb = *bmp.px.get(row * bmp.w + col)?;
    Some(((col as u32, row as u32), Pixel::from_premultiplied(argb)))
}

/// 色卡的边长（单位 em）。
pub const SWATCH_EM: f64 = 2.2;
/// 色卡与指针之间的空隙（单位 em）。
pub const SWATCH_GAP_EM: f64 = 1.1;

/// 跟在指针旁的色卡（`side` 见方）的左上角：先放在指针右下方空开 `gap`；
/// 右边放不下就翻到指针左边，下边放不下就翻到上边；窗口太小两边都放不下时贴着窗口的左上。
pub fn swatch_origin(pointer: (f64, f64), side: i32, gap: i32, win: (i32, i32)) -> (i32, i32) {
    let place = |at: f64, room: i32| {
        let at = at.round() as i32;
        let after = at + gap;
        if after + side <= room {
            after
        } else {
            (at - gap - side).max(0)
        }
    };
    (place(pointer.0, win.0), place(pointer.1, win.1))
}

#[cfg(test)]
mod tests;
