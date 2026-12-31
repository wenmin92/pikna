//! 大图切成几块分别识别，再把各块的结果拼回整张图。
//!
//! 识别引擎对图的大小有上限（Windows 的最多一万像素一边），再大的图一口气交给它也慢、也吃内存。
//! 相邻两块重叠一截（[`OVERLAP`]），一行字落在块的边界上时总有一块把它完整收进去；
//! 每块又只“管”自己那一半重叠区以内的范围（见 [`Tile::place`]），一行字只算在管着它中心的那块名下，
//! 重叠区里两块都读到的那一行就不会出现两次。

use super::{Line, Rect, Word};

/// 一块的边长上限（像素）。
pub const MAX_SIDE: usize = 6000;
/// 相邻两块重叠这么多：比它矮的行都能被某一块整行收进去。
pub const OVERLAP: usize = 480;

/// 图里的一个半开区间 `[start, end)`：块的位置，或归它管的范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    start: usize,
    end: usize,
}

impl Span {
    fn len(self) -> usize {
        self.end - self.start
    }

    fn contains(self, v: i64) -> bool {
        v >= self.start as i64 && v < self.end as i64
    }
}

/// 一块：在原图里的位置，以及归它管的范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    own_x: Span,
    own_y: Span,
}

impl Tile {
    /// 一整张图就是一块。
    fn whole(w: usize, h: usize) -> Tile {
        Tile {
            x: 0,
            y: 0,
            w,
            h,
            own_x: Span { start: 0, end: w },
            own_y: Span { start: 0, end: h },
        }
    }

    /// 把这块里的一行（坐标相对于块，连同各词的外框）放回整张图的坐标；
    /// 中心不在这块管的范围里就不要（别的块会收它）。
    pub fn place(&self, line: Line) -> Option<Line> {
        let shift = |rect: Rect| Rect {
            x: rect.x + self.x as i32,
            y: rect.y + self.y as i32,
            w: rect.w,
            h: rect.h,
        };
        let rect = shift(line.rect);
        let (cx, cy) = rect.centre();
        (self.own_x.contains(i64::from(cx)) && self.own_y.contains(i64::from(cy))).then(|| Line {
            text: line.text,
            rect,
            words: line
                .words
                .into_iter()
                .map(|word| Word {
                    text: word.text,
                    rect: shift(word.rect),
                })
                .collect(),
        })
    }
}

/// 一条轴上的一段：它盖住的范围，和归它管的范围。
struct Segment {
    span: Span,
    owns: Span,
}

/// 把长 `len` 的一条轴切成若干段：每段不超过 `max`，相邻两段至少重叠 `overlap`。
/// 段的长度尽量匀（不会切出一个极短的尾巴）。
fn axis(len: usize, max: usize, overlap: usize) -> Vec<Segment> {
    if len <= max {
        let whole = Span { start: 0, end: len };
        return vec![Segment {
            span: whole,
            owns: whole,
        }];
    }
    let step = max - overlap;
    // 段数：头一段盖住 max，之后每段多盖 step
    let count = (len - overlap).div_ceil(step);
    // n 段、相邻重叠 overlap，刚好盖满 len 时每段的长度
    let each = (len + (count - 1) * overlap).div_ceil(count);
    let spans: Vec<Span> = (0..count)
        .map(|i| {
            // 最后一段贴着末端放：它与前一段的重叠只会比 overlap 更多
            let start = (i * (each - overlap)).min(len - each);
            Span {
                start,
                end: start + each,
            }
        })
        .collect();
    // 两段之间的分界取重叠区的正中：各管一半
    let cuts: Vec<usize> = spans
        .windows(2)
        .map(|pair| (pair[0].end + pair[1].start) / 2)
        .collect();
    spans
        .iter()
        .enumerate()
        .map(|(i, &span)| Segment {
            span,
            owns: Span {
                start: if i == 0 { 0 } else { cuts[i - 1] },
                end: cuts.get(i).copied().unwrap_or(len),
            },
        })
        .collect()
}

/// 一张 `w`×`h` 的图要切成哪几块（先一行一行、每行从左到右）。
pub fn plan(w: usize, h: usize) -> Vec<Tile> {
    plan_with(w, h, MAX_SIDE, OVERLAP)
}

pub(super) fn plan_with(w: usize, h: usize, max: usize, overlap: usize) -> Vec<Tile> {
    if w == 0 || h == 0 {
        return vec![Tile::whole(w, h)];
    }
    let columns = axis(w, max, overlap);
    let rows = axis(h, max, overlap);
    rows.iter()
        .flat_map(|row| {
            columns.iter().map(move |col| Tile {
                x: col.span.start,
                y: row.span.start,
                w: col.span.len(),
                h: row.span.len(),
                own_x: col.owns,
                own_y: row.owns,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
