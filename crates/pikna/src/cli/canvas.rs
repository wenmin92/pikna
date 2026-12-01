//! 命令行里扩展画布（`--expand`）、补成比例（`--pad`）与旋转（`--rotate`）的解析：
//! 它们都可以在末尾用 `:填充` 指定新增（或转出来）的空白处怎么填。

use pikna_raster::{Extent, Fill, Filter};

use super::{integer, number};
use crate::convert::Step;
use crate::edit::{EditOp, MAX_SIDE};
use crate::i18n::tr_fmt;

/// 比例的每一项最大多少：再大也没有意义，只是怕输错了算出离谱的尺寸。
const MAX_RATIO: i64 = 1000;

/// 填充：`transparent`、`white`、`black`、`gray`、`edge`（复制边缘），
/// 或 `#RRGGBB`、`#RRGGBBAA`；不区分大小写。
fn parse_fill(name: &str, text: &str) -> Result<Fill, String> {
    let lower = text.trim().to_ascii_lowercase();
    match lower.as_str() {
        "transparent" => return Ok(Fill::TRANSPARENT),
        "white" => return Ok(Fill::WHITE),
        "black" => return Ok(Fill::BLACK),
        "gray" | "grey" => return Ok(Fill::GRAY),
        "edge" => return Ok(Fill::Edge),
        _ => {}
    }
    let color = lower.strip_prefix('#').and_then(|hex| {
        let value = u32::from_str_radix(hex, 16).ok()?;
        match hex.len() {
            6 => Some(0xFF00_0000 | value),
            // RRGGBBAA → AARRGGBB
            8 => Some(value.rotate_right(8)),
            _ => None,
        }
    });
    color.map(Fill::Color).ok_or_else(|| {
        tr_fmt!(
            "{name}：不认识的填充“{text}”，可以写 transparent、white、black、gray、edge 或 #RRGGBB",
            name = name,
            text = text
        )
    })
}

/// 把 `前面[:填充]` 拆开；没写填充就是白色。
fn split_fill<'a>(name: &str, spec: &'a str) -> Result<(&'a str, Fill), String> {
    match spec.split_once(':') {
        Some((head, fill)) => Ok((head, parse_fill(name, fill)?)),
        None => Ok((spec, Fill::WHITE)),
    }
}

/// `--expand 边距[:填充]`：边距写 `N`（四边相同）、`纵,横` 或 `上,右,下,左`，单位像素；
/// 四边不能都是 0。
pub(super) fn parse_expand(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--expand";
    let (margins, fill) = split_fill(NAME, spec)?;
    let nums = margins
        .split(',')
        .map(|text| integer(NAME, text, 0, MAX_SIDE as i64).map(|v| v as usize))
        .collect::<Result<Vec<_>, _>>()?;
    let (top, right, bottom, left) = match nums[..] {
        [all] => (all, all, all, all),
        [vertical, horizontal] => (vertical, horizontal, vertical, horizontal),
        [top, right, bottom, left] => (top, right, bottom, left),
        _ => {
            return Err(tr_fmt!(
                "{NAME}：边距写成 N、纵,横 或 上,右,下,左，不是“{margins}”",
                NAME = NAME,
                margins = margins
            ))
        }
    };
    if top + right + bottom + left == 0 {
        return Err(tr_fmt!("{NAME}：四边都是 0，没有要加的边", NAME = NAME));
    }
    Ok(Step::Edit(EditOp::Expand {
        left,
        top,
        right,
        bottom,
        fill,
    }))
}

/// `--rotate 角度[:画布[:填充]]`：顺时针转这么多度（负数是逆时针，可以带小数，精确到 0.01°）。
///
/// 整 90° 的倍数、又没写画布与填充时，只是挪动像素；别的角度要重新取样（双三次）。画布是
/// `expand`（默认：放大到装下整张转过的图，四角留白）、`keep`（大小不变，转出去的角截掉）、
/// `crop`（裁成里面最大的、与原图同比例的矩形，不留空白）。
pub(super) fn parse_rotate(spec: &str) -> Result<Vec<Step>, String> {
    const NAME: &str = "--rotate";
    let mut parts = spec.split(':');
    let angle = parts.next().unwrap_or_default();
    let (canvas, fill) = (parts.next(), parts.next());
    if parts.next().is_some() {
        return Err(tr_fmt!(
            "{NAME}：写成 角度[:画布[:填充]]，不是“{spec}”",
            NAME = NAME,
            spec = spec
        ));
    }
    let centi = (number(NAME, angle, -360.0, 360.0)? * 100.0).round() as i32;
    if canvas.is_none() && fill.is_none() && centi % 9000 == 0 {
        let turn = |op| Step::Edit(op);
        return Ok(match (centi / 9000).rem_euclid(4) {
            0 => vec![],
            1 => vec![turn(EditOp::RotateRight)],
            2 => vec![turn(EditOp::RotateRight), turn(EditOp::RotateRight)],
            _ => vec![turn(EditOp::RotateLeft)],
        });
    }
    let extent = match canvas.map(|c| c.trim().to_ascii_lowercase()).as_deref() {
        None | Some("expand") => Extent::Expand,
        Some("keep") => Extent::Keep,
        Some("crop") => Extent::Crop,
        Some(other) => {
            return Err(tr_fmt!(
                "{NAME}：不认识的画布“{other}”，可以写 expand、keep 或 crop",
                NAME = NAME,
                other = other
            ))
        }
    };
    let fill = fill.map_or(Ok(Fill::WHITE), |text| parse_fill(NAME, text))?;
    Ok(vec![Step::Edit(EditOp::Rotate {
        centi,
        extent,
        fill,
        filter: Filter::Bicubic,
    })])
}

/// `--pad 宽x高[:填充]`：把画布补成这个宽高比，例如 `1x1`、`16x9`。
pub(super) fn parse_pad(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--pad";
    let (ratio, fill) = split_fill(NAME, spec)?;
    let Some((a, b)) = ratio.split_once(['x', 'X']) else {
        return Err(tr_fmt!(
            "{NAME}：比例写成 宽x高，例如 1x1、16x9，不是“{ratio}”",
            NAME = NAME,
            ratio = ratio
        ));
    };
    Ok(Step::Pad {
        a: integer(NAME, a, 1, MAX_RATIO)? as usize,
        b: integer(NAME, b, 1, MAX_RATIO)? as usize,
        fill,
    })
}

#[cfg(test)]
mod tests;
