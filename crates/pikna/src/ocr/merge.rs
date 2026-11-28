//! 几种语言各认一遍之后，合成一份。
//!
//! Windows 自带的识别引擎一次只认一种语言：中英混排的图，英文的引擎认不出汉字，
//! 中文的引擎认英文又不如英文的准（会读成 “jumps ove r”“2026 · 1 1 · 27”）。
//! 所以装了几种语言的识别就各认一遍，再按位置把同一处的行并成一行：
//!
//! - 同一处有几种读法时，**带特殊字母（汉字、假名、谚文、西里尔字母、带音标的字母……）更多的那一种胜出**：
//!   引擎只有懂这种文字才读得出它；
//! - 都没有特殊字母的（纯英文数字），取排在前面的语言；
//! - 汉字、假名、谚文的语言无论写在哪儿都排在最后：它们读拉丁字母不如拉丁语系的引擎；
//! - 只有一遍读到的行照单全收，按它在页面上的位置插进去。
//!
//! macOS 的 Vision 与 tesseract 本来就能一次认几种语言，用不着这一步。

use super::{Line, Rect};

/// 一种语言的引擎认出的行。
pub struct Pass {
    /// 语言标签（`en-US`、`zh-Hans-CN`）。
    pub tag: String,
    /// 识别出的行，坐标相对同一张图。
    pub lines: Vec<Line>,
}

/// 汉字、假名、谚文的语言：认拉丁字母不如别的语言的引擎，同一处都读得出时让位。
fn reads_cjk(tag: &str) -> bool {
    let primary = tag
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(primary.as_str(), "zh" | "ja" | "ko")
}

/// 字里不属于 ASCII 的字母有几个：汉字、假名、谚文、西里尔字母、带音标的拉丁字母……
/// 能读出这些字的引擎，一定懂这种文字。
fn special_letters(text: &str) -> usize {
    text.chars()
        .filter(|c| c.is_alphabetic() && !c.is_ascii())
        .count()
}

/// 两个框重叠到小的那个有一半以上落在对方里面，就算同一处的字。只是挨着不算。
fn same_place(a: &Rect, b: &Rect) -> bool {
    let edge = |r: &Rect| {
        (
            i64::from(r.x),
            i64::from(r.y),
            i64::from(r.x) + i64::from(r.w),
            i64::from(r.y) + i64::from(r.h),
        )
    };
    let (al, at, ar, ab) = edge(a);
    let (bl, bt, br, bb) = edge(b);
    let width = ar.min(br) - al.max(bl);
    let height = ab.min(bb) - at.max(bt);
    if width <= 0 || height <= 0 {
        return false;
    }
    let smaller = (ar - al)
        .saturating_mul(ab - at)
        .min((br - bl).saturating_mul(bb - bt));
    width.saturating_mul(height).saturating_mul(2) >= smaller
}

/// 把各种语言认出的行合成一份：行的先后以排在前面的语言的为准，
/// 只有后面的语言读到的行按纵向位置插进去。同一遍里的行互相不比（那是引擎自己分的行）。
pub fn combine(mut passes: Vec<Pass>) -> Vec<Line> {
    // 稳定排序：除了汉字、假名、谚文的语言挪到最后，其余仍是写的顺序
    passes.sort_by_key(|pass| reads_cjk(&pass.tag));
    // 每行带着“是第几遍留下的”：只拿更早几遍的行来比
    let mut merged: Vec<(usize, Line)> = Vec::new();
    for (generation, pass) in passes.into_iter().enumerate() {
        for line in pass.lines {
            let hits: Vec<usize> = merged
                .iter()
                .enumerate()
                .filter(|(_, (made, seen))| {
                    *made < generation && same_place(&seen.rect, &line.rect)
                })
                .map(|(i, _)| i)
                .collect();
            let Some((&first, others)) = hits.split_first() else {
                // 新的一处。头一遍的行照引擎说的顺序排下去；后面的插在第一个整体比它靠下的行前面
                // （单栏的页面上就是阅读的先后）
                let at = if generation == 0 {
                    merged.len()
                } else {
                    let centre = line.rect.centre().1;
                    merged
                        .iter()
                        .position(|(_, seen)| seen.rect.y > centre)
                        .unwrap_or(merged.len())
                };
                merged.insert(at, (generation, line));
                continue;
            };
            let known: usize = hits
                .iter()
                .map(|&i| special_letters(&merged[i].1.text))
                .sum();
            if special_letters(&line.text) > known {
                merged[first] = (generation, line);
                // 它一行盖住了好几行：被盖住的其余几行是另一种读法的碎片，去掉
                for &i in others.iter().rev() {
                    merged.remove(i);
                }
            }
        }
    }
    merged.into_iter().map(|(_, line)| line).collect()
}

#[cfg(test)]
mod tests;
