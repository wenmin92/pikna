//! 命令行里降噪、柔焦、扩散、油画、颜色滤镜与替换颜色这几个选项的解析：
//! 参数写成逗号分隔的几项，靠后的可以省略，省略的取界面里面板的初始值。

use pikna_raster::Fx;

use super::{effect, integer, number};
use crate::convert::Step;

/// 把 `spec` 按逗号拆开，最多 `most` 项；`names` 是各项的名字，出错时提示用。
fn split<'a>(name: &str, spec: &'a str, most: usize, names: &str) -> Result<Vec<&'a str>, String> {
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() > most {
        return Err(format!("{name}：“{spec}”最多写 {most} 项：{names}"));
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

/// `--denoise 半径[,强度]`：半径 1..16 像素，强度 1..100（%，默认 100）。
pub(super) fn parse_denoise(spec: &str) -> Result<Step, String> {
    let parts = split("--denoise", spec, 2, "半径,强度")?;
    Ok(effect(Fx::Denoise {
        radius: integer("--denoise 半径", parts[0], 1, 16)? as u32,
        amount: int_or("--denoise 强度", parts.get(1), (1, 100), 100)? as u32,
    }))
}

/// `--soft-focus 半径[,强度]`：半径 0.1..100 像素，强度 1..100（%，默认 60）。
pub(super) fn parse_soft_focus(spec: &str) -> Result<Step, String> {
    let parts = split("--soft-focus", spec, 2, "半径,强度")?;
    let radius = number("--soft-focus 半径", parts[0], 0.1, 100.0)?;
    Ok(effect(Fx::SoftFocus {
        radius: (radius * 10.0).round() as u32,
        amount: int_or("--soft-focus 强度", parts.get(1), (1, 100), 60)? as u32,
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
    let parts = split("--oil-paint", spec, 2, "笔触,层次")?;
    Ok(effect(Fx::OilPaint {
        radius: integer("--oil-paint 笔触", parts[0], 1, 16)? as u32,
        levels: int_or("--oil-paint 层次", parts.get(1), (2, 64), 24)? as u32,
    }))
}

/// `--tint 色相[,浓度]`：色相 0..360 度，浓度 1..100（%，默认 25）。
pub(super) fn parse_tint(spec: &str) -> Result<Step, String> {
    let parts = split("--tint", spec, 2, "色相,浓度")?;
    Ok(effect(Fx::Tint {
        hue: integer("--tint 色相", parts[0], 0, 360)? as u32 % 360,
        density: int_or("--tint 浓度", parts.get(1), (1, 100), 25)? as u32,
    }))
}

/// `--replace-color 目标色相,范围,色相偏移[,饱和度[,明度]]`：目标色相 0..360 度，范围 1..180 度，
/// 偏移 −180..180 度，饱和度与明度 −100..100（默认 0）。偏移、饱和度、明度至少要改一项。
pub(super) fn parse_replace_color(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--replace-color";
    let parts = split(NAME, spec, 5, "目标色相,范围,色相偏移,饱和度,明度")?;
    if parts.len() < 3 {
        return Err(format!(
            "{NAME}：“{spec}”至少要写三项：目标色相,范围,色相偏移"
        ));
    }
    let shift = integer("--replace-color 色相偏移", parts[2], -180, 180)? as i32;
    let saturation = int_or("--replace-color 饱和度", parts.get(3), (-100, 100), 0)? as i32;
    let lightness = int_or("--replace-color 明度", parts.get(4), (-100, 100), 0)? as i32;
    if shift == 0 && saturation == 0 && lightness == 0 {
        return Err(format!(
            "{NAME}：色相偏移、饱和度、明度至少要改一项，否则什么也不会变"
        ));
    }
    Ok(effect(Fx::Recolor {
        hue: integer("--replace-color 目标色相", parts[0], 0, 360)? as u32 % 360,
        range: integer("--replace-color 范围", parts[1], 1, 180)? as u32,
        shift,
        saturation,
        lightness,
    }))
}

#[cfg(test)]
mod tests;
