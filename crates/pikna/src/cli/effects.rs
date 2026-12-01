//! 命令行里色阶、色彩平衡、降噪、柔焦、扩散、油画、颜色滤镜与替换颜色这几个选项的解析：
//! 参数写成逗号分隔的几项，靠后的可以省略，省略的取界面里面板的初始值。

use pikna_raster::{Channel, Fx};

use super::{effect, integer, number};
use crate::convert::Step;
use crate::i18n::{tr, tr_fmt};

/// 把 `spec` 按逗号拆开，最多 `most` 项；`names` 是各项的名字，出错时提示用。
fn split<'a>(name: &str, spec: &'a str, most: usize, names: &str) -> Result<Vec<&'a str>, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() > most {
        return Err(tr_fmt!(
            "{name}：“{spec}”最多写 {most} 项：{names}",
            name = name,
            spec = spec,
            most = most,
            names = names
        ));
    }
    Ok(parts)
}

/// 可以省略的整数项：没写就取 `default`。
fn int_or(
    name: &str,
    part: Option<&&str>,
    (lo, hi): (i64, i64),
    default: i64,
) -> Result<i64, String> {
    match part {
        Some(text) => integer(name, text, lo, hi),
        None => Ok(default),
    }
}

/// 色阶的通道：`all`、`red`、`green`、`blue`，也可以只写首字母（不分大小写）。
fn parse_channel(text: &str) -> Result<Channel, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "all" | "a" => Ok(Channel::All),
        "red" | "r" => Ok(Channel::Red),
        "green" | "g" => Ok(Channel::Green),
        "blue" | "b" => Ok(Channel::Blue),
        _ => Err(tr_fmt!(
            "--levels 通道：不认识“{text}”（可用：all red green blue，或写 a r g b）",
            text = text
        )),
    }
}

/// `--levels 黑点,白点[,伽马[,通道]]`：黑点 0..254、白点 1..255（黑点要比白点小），
/// 伽马 0.1..3（默认 1），通道默认 all。三项都在原位（0、255、1）等于没改，当作写错了。
pub(super) fn parse_levels(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--levels";
    let parts = split(NAME, spec, 4, tr("黑点,白点,伽马,通道"))?;
    if parts.len() < 2 {
        return Err(tr_fmt!(
            "{NAME}：“{spec}”至少要写两项：黑点,白点",
            NAME = NAME,
            spec = spec
        ));
    }
    let black = integer(tr("--levels 黑点"), parts[0], 0, 254)? as u32;
    let white = integer(tr("--levels 白点"), parts[1], 1, 255)? as u32;
    if black >= white {
        return Err(tr_fmt!(
            "{NAME}：黑点（{black}）要比白点（{white}）小",
            NAME = NAME,
            black = black,
            white = white
        ));
    }
    let gamma = match parts.get(2) {
        Some(text) => (number(tr("--levels 伽马"), text, 0.1, 3.0)? * 100.0).round() as u32,
        None => 100,
    };
    let channel = match parts.get(3) {
        Some(text) => parse_channel(text)?,
        None => Channel::All,
    };
    if black == 0 && white == 255 && gamma == 100 {
        return Err(tr_fmt!(
            "{NAME}：黑点 0、白点 255、伽马 1 等于没改动",
            NAME = NAME
        ));
    }
    Ok(effect(Fx::Levels {
        channel,
        black,
        white,
        gamma,
    }))
}

/// `--balance 青红[,洋红绿[,黄蓝]]`：各项 −100..100（默认 0），正数偏红、偏绿、偏蓝，至少要改一项。
pub(super) fn parse_balance(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--balance";
    let parts = split(NAME, spec, 3, tr("青红,洋红绿,黄蓝"))?;
    let red = integer(tr("--balance 青—红"), parts[0], -100, 100)? as i32;
    let green = int_or(tr("--balance 洋红—绿"), parts.get(1), (-100, 100), 0)? as i32;
    let blue = int_or(tr("--balance 黄—蓝"), parts.get(2), (-100, 100), 0)? as i32;
    if red == 0 && green == 0 && blue == 0 {
        return Err(tr_fmt!("{NAME}：三项都是 0，什么也不会变", NAME = NAME));
    }
    Ok(effect(Fx::Balance { red, green, blue }))
}

/// `--denoise 半径[,强度]`：半径 1..16 像素，强度 1..100（%，默认 100）。
pub(super) fn parse_denoise(spec: &str) -> Result<Step, String> {
    let parts = split("--denoise", spec, 2, tr("半径,强度"))?;
    Ok(effect(Fx::Denoise {
        radius: integer(tr("--denoise 半径"), parts[0], 1, 16)? as u32,
        amount: int_or(tr("--denoise 强度"), parts.get(1), (1, 100), 100)? as u32,
    }))
}

/// `--soft-focus 半径[,强度]`：半径 0.1..100 像素，强度 1..100（%，默认 60）。
pub(super) fn parse_soft_focus(spec: &str) -> Result<Step, String> {
    let parts = split("--soft-focus", spec, 2, tr("半径,强度"))?;
    let radius = number(tr("--soft-focus 半径"), parts[0], 0.1, 100.0)?;
    Ok(effect(Fx::SoftFocus {
        radius: (radius * 10.0).round() as u32,
        amount: int_or(tr("--soft-focus 强度"), parts.get(1), (1, 100), 60)? as u32,
    }))
}

/// `--diffuse 距离`：1..100 像素。
pub(super) fn parse_diffuse(spec: &str) -> Result<Step, String> {
    Ok(effect(Fx::Diffuse {
        distance: integer("--diffuse", spec, 1, 100)? as u32,
    }))
}

/// `--oil-paint 笔触[,层次]`：笔触 1..16 像素，层次 2..64（默认 24）。
pub(super) fn parse_oil_paint(spec: &str) -> Result<Step, String> {
    let parts = split("--oil-paint", spec, 2, tr("笔触,层次"))?;
    Ok(effect(Fx::OilPaint {
        radius: integer(tr("--oil-paint 笔触"), parts[0], 1, 16)? as u32,
        levels: int_or(tr("--oil-paint 层次"), parts.get(1), (2, 64), 24)? as u32,
    }))
}

/// `--tint 色相[,浓度]`：色相 0..360 度，浓度 1..100（%，默认 25）。
pub(super) fn parse_tint(spec: &str) -> Result<Step, String> {
    let parts = split("--tint", spec, 2, tr("色相,浓度"))?;
    Ok(effect(Fx::Tint {
        hue: integer(tr("--tint 色相"), parts[0], 0, 360)? as u32 % 360,
        density: int_or(tr("--tint 浓度"), parts.get(1), (1, 100), 25)? as u32,
    }))
}

/// `--replace-color 目标色相,范围,色相偏移[,饱和度[,明度]]`：目标色相 0..360 度，范围 1..180 度，
/// 偏移 −180..180 度，饱和度与明度 −100..100（默认 0）。偏移、饱和度、明度至少要改一项。
pub(super) fn parse_replace_color(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--replace-color";
    let parts = split(NAME, spec, 5, tr("目标色相,范围,色相偏移,饱和度,明度"))?;
    if parts.len() < 3 {
        return Err(tr_fmt!(
            "{NAME}：“{spec}”至少要写三项：目标色相,范围,色相偏移",
            NAME = NAME,
            spec = spec
        ));
    }
    let shift = integer(tr("--replace-color 色相偏移"), parts[2], -180, 180)? as i32;
    let saturation = int_or(tr("--replace-color 饱和度"), parts.get(3), (-100, 100), 0)? as i32;
    let lightness = int_or(tr("--replace-color 明度"), parts.get(4), (-100, 100), 0)? as i32;
    if shift == 0 && saturation == 0 && lightness == 0 {
        return Err(tr_fmt!(
            "{NAME}：色相偏移、饱和度、明度至少要改一项，否则什么也不会变",
            NAME = NAME
        ));
    }
    Ok(effect(Fx::Recolor {
        hue: integer(tr("--replace-color 目标色相"), parts[0], 0, 360)? as u32 % 360,
        range: integer(tr("--replace-color 范围"), parts[1], 1, 180)? as u32,
        shift,
        saturation,
        lightness,
    }))
}

#[cfg(test)]
mod tests;
