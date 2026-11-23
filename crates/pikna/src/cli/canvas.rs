//! 命令行里扩展画布（`--expand`）与补成比例（`--pad`）的解析：
//! 两个选项都可以在末尾用 `:填充` 指定新增部分怎么填。

use pikna_raster::Fill;

use super::integer;
use crate::convert::Step;
use crate::edit::{EditOp, MAX_SIDE};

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
        format!(
            "{name}：不认识的填充“{text}”，可以写 transparent、white、black、gray、edge 或 #RRGGBB"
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
            return Err(format!(
                "{NAME}：边距写成 N、纵,横 或 上,右,下,左，不是“{margins}”"
            ))
        }
    };
    if top + right + bottom + left == 0 {
        return Err(format!("{NAME}：四边都是 0，没有要加的边"));
    }
    Ok(Step::Edit(EditOp::Expand {
        left,
        top,
        right,
        bottom,
        fill,
    }))
}

/// `--pad 宽x高[:填充]`：把画布补成这个宽高比，例如 `1x1`、`16x9`。
pub(super) fn parse_pad(spec: &str) -> Result<Step, String> {
    const NAME: &str = "--pad";
    let (ratio, fill) = split_fill(NAME, spec)?;
    let Some((a, b)) = ratio.split_once(['x', 'X']) else {
        return Err(format!(
            "{NAME}：比例写成 宽x高，例如 1x1、16x9，不是“{ratio}”"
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
