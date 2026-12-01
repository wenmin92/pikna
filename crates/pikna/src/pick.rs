//! 取色（`pick-color`）：把指针下的一个像素说成常见的五种写法（十六进制、RGB、HSL、HSV、CMYK）。
//! 纯计算，不依赖窗口，便于测试。

use pikna_raster::Bitmap;

use crate::i18n::{tr, tr_fmt};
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
    /// `hsv(215, 73%, 84%)`（色相、饱和度、明度，设计软件里常叫 HSB）；半透明的是 `hsva(215, 73%, 84%, 0.5)`。
    Hsv,
    /// `cmyk(73%, 42%, 0%, 16%)`（青、品红、黄、黑）；半透明的是 `cmyka(73%, 42%, 0%, 16%, 0.5)`。
    /// 按公式从红绿蓝直接换算，没有经过印刷用的色彩配置。
    Cmyk,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Hex,
        Format::Rgb,
        Format::Hsl,
        Format::Hsv,
        Format::Cmyk,
    ];

    /// 在配置里的写法。
    pub fn key(self) -> &'static str {
        match self {
            Format::Hex => "hex",
            Format::Rgb => "rgb",
            Format::Hsl => "hsl",
            Format::Hsv => "hsv",
            Format::Cmyk => "cmyk",
        }
    }

    /// 设置窗口里的名字。
    pub fn label(self) -> &'static str {
        match self {
            Format::Hex => "HEX",
            Format::Rgb => "RGB",
            Format::Hsl => "HSL",
            Format::Hsv => "HSV",
            Format::Cmyk => "CMYK",
        }
    }

    /// 设置窗口里的一句话说明（两行说明的第二行，放得下一行）。
    pub fn about(self) -> &'static str {
        match self {
            Format::Hex => tr("如 #3a7bd5，半透明的带上不透明度"),
            Format::Rgb => tr("如 rgb(58, 123, 213)"),
            Format::Hsl => tr("如 hsl(215, 65%, 53%)"),
            Format::Hsv => tr("如 hsv(215, 73%, 84%)，设计软件里常叫 HSB"),
            Format::Cmyk => tr("如 cmyk(73%, 42%, 0%, 16%)，按公式换算，不是印刷分色"),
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

    /// 红、绿、蓝各自换成 0～1。
    fn unit_rgb(self) -> (f64, f64, f64) {
        let unit = |c: u8| f64::from(c) / 255.0;
        (unit(self.r), unit(self.g), unit(self.b))
    }

    /// 色相（度，0～359）、饱和度与亮度（百分数），都四舍五入到整数。
    pub fn hsl_parts(self) -> (u16, u8, u8) {
        let (r, g, b) = self.unit_rgb();
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let lightness = (max + min) / 2.0;
        let span = max - min;
        let saturation = if span == 0.0 {
            0.0
        } else {
            span / (1.0 - (2.0 * lightness - 1.0).abs())
        };
        (
            round_hue(hue_degrees(r, g, b, max, span)),
            percent(saturation),
            percent(lightness),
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

    /// 色相（度，0～359，与 HSL 的同一个）、饱和度与明度（百分数），都四舍五入到整数。
    pub fn hsv_parts(self) -> (u16, u8, u8) {
        let (r, g, b) = self.unit_rgb();
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let span = max - min;
        let saturation = if max == 0.0 { 0.0 } else { span / max };
        (
            round_hue(hue_degrees(r, g, b, max, span)),
            percent(saturation),
            percent(max),
        )
    }

    /// `hsv(h, s%, v%)`；半透明的是 `hsva(h, s%, v%, 不透明度)`。
    pub fn hsv(self) -> String {
        let (h, s, v) = self.hsv_parts();
        if self.a == 255 {
            format!("hsv({h}, {s}%, {v}%)")
        } else {
            format!("hsva({h}, {s}%, {v}%, {})", self.alpha_text())
        }
    }

    /// 青、品红、黄、黑（百分数），四舍五入到整数。
    /// 按公式从红绿蓝直接换算：黑取最亮那个通道的补数，其余三色是各通道扣掉黑之后剩下的；
    /// 没有经过印刷用的色彩配置，所以和设计软件按 ICC 配置分色出来的数不会一样。
    pub fn cmyk_parts(self) -> (u8, u8, u8, u8) {
        let (r, g, b) = self.unit_rgb();
        let black = 1.0 - r.max(g).max(b);
        if black >= 1.0 {
            // 纯黑：只有黑墨，三色没有可算的（分母是 0）
            return (0, 0, 0, 100);
        }
        let ink = |c: f64| percent((1.0 - c - black) / (1.0 - black));
        (ink(r), ink(g), ink(b), percent(black))
    }

    /// `cmyk(c%, m%, y%, k%)`；半透明的是 `cmyka(c%, m%, y%, k%, 不透明度)`。
    pub fn cmyk(self) -> String {
        let (c, m, y, k) = self.cmyk_parts();
        if self.a == 255 {
            format!("cmyk({c}%, {m}%, {y}%, {k}%)")
        } else {
            format!("cmyka({c}%, {m}%, {y}%, {k}%, {})", self.alpha_text())
        }
    }

    /// 按 `format` 写成文字。
    pub fn text(self, format: Format) -> String {
        match format {
            Format::Hex => self.hex(),
            Format::Rgb => self.rgb(),
            Format::Hsl => self.hsl(),
            Format::Hsv => self.hsv(),
            Format::Cmyk => self.cmyk(),
        }
    }

    /// 完全透明的像素：颜色没有意义（预乘之后红绿蓝都成了 0）。
    pub fn is_clear(self) -> bool {
        self.a == 0
    }

    /// 信息条里的一行：图上的位置（从 0 数起，与“详细信息”里的尺寸同一套坐标）与几种写法。
    ///
    /// `first` 排在最前，点一下复制的就是它；后面按十六进制、RGB、HSL、HSV、CMYK 的顺序接着排，
    /// 能放下几种放几种：`fits` 回答“这么长的一行放得下吗”，放不下的就不再往后接，
    /// 免得整行被信息条从中间一刀省略，连写法的名字都吃掉了一半。第一种不管放不放得下都留着。
    pub fn readout(self, x: u32, y: u32, first: Format, fits: impl Fn(&str) -> bool) -> String {
        if self.is_clear() {
            return tr_fmt!("{x}, {y} · 透明（这一点没有颜色）", x = x, y = y);
        }
        let mut line = format!("{x}, {y} · {}", self.text(first));
        for format in Format::ALL.into_iter().filter(|&f| f != first) {
            let longer = format!("{line} · {}", self.text(format));
            if !fits(&longer) {
                break;
            }
            line = longer;
        }
        line
    }

    /// 不带不透明度的 `0xFFRRGGBB`：色卡里的“颜色本身”。
    pub fn solid(self) -> u32 {
        0xFF00_0000 | u32::from(self.r) << 16 | u32::from(self.g) << 8 | u32::from(self.b)
    }
}

/// 色相（度，还没取整）：`max` 是红绿蓝里最大的，`span` 是最大与最小的差；灰色没有色相，算 0。
fn hue_degrees(r: f64, g: f64, b: f64, max: f64, span: f64) -> f64 {
    if span == 0.0 {
        return 0.0;
    }
    let sector = if max == r {
        ((g - b) / span).rem_euclid(6.0)
    } else if max == g {
        (b - r) / span + 2.0
    } else {
        (r - g) / span + 4.0
    };
    sector * 60.0
}

/// 色相四舍五入到整数度：359.6 度进成 360，就是 0 度。
fn round_hue(degrees: f64) -> u16 {
    (degrees.round() as u16) % 360
}

/// 0～1 的比例写成四舍五入的百分数（浮点误差带来的微小负数当 0）。
fn percent(ratio: f64) -> u8 {
    (ratio * 100.0).round() as u8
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
