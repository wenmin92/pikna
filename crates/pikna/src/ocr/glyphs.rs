//! 一行字里每个字在图里的位置。
//!
//! 引擎只说到“词”：Windows 与 tesseract 给每个词一个外框（中文往往一个字一个词），macOS 的 Vision 能按范围
//! 问出词的外框（问不出时就只有整行）。要在图上逐字划选，得把词的外框再分给词里的每个字；
//! 一行里没有词的位置，就把整行的外框分给整行的字。
//!
//! 分法按字的“宽度”比例：中日韩的字一格，英文字母、数字与标点各按常见字体里大致的宽窄。这是估计，
//! 版式特别的字体上会差几个像素；词的外框是引擎量出来的，估计的误差被限制在一个词以内。
//! 竖排的行（框明显高过宽、不止一个字）沿纵向分。

use super::{layout, Line, Rect};

/// 一个字在图里的框（像素，可以带小数；空格也占一格）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Glyph {
    /// 外框 `rect` 的浮点写法。
    pub fn of_rect(rect: Rect) -> Glyph {
        let (x, y) = (f64::from(rect.x), f64::from(rect.y));
        Glyph {
            x0: x,
            y0: y,
            x1: x + f64::from(rect.w),
            y1: y + f64::from(rect.h),
        }
    }

    pub fn centre(&self) -> (f64, f64) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }

    /// 与 `other` 合起来的外框。
    pub fn union(&self, other: &Glyph) -> Glyph {
        Glyph {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

/// 韩文音节与字母：和汉字一样是方块字，占一格（韩文不算 [`layout::is_cjk`]：词与词之间要空格）。
fn is_hangul(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}')
}

/// 这个字占的宽度（相对值，一个汉字是 1）。
fn advance(c: char) -> f64 {
    if layout::is_cjk(c) || is_hangul(c) {
        return 1.0;
    }
    match c {
        ' ' | '\u{a0}' => 0.30,
        'i' | 'j' | 'l' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' | '\u{2019}' => 0.28,
        'f' | 't' | 'r' | 'I' | '(' | ')' | '[' | ']' | '{' | '}' | '-' | '"' | '/' | '\\'
        | '*' => 0.40,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.86,
        c if c.is_ascii_uppercase() => 0.66,
        c if c.is_ascii_digit() => 0.56,
        _ => 0.54,
    }
}

/// 这一行是不是竖排的：框明显比宽高，又不止一个字。
pub fn is_vertical(line: &Line) -> bool {
    line.text.chars().nth(1).is_some() && f64::from(line.rect.h) > 2.0 * f64::from(line.rect.w)
}

/// 把 `chars` 按宽度比例排进 `rect`：横排沿横向分，竖排沿纵向分。
fn spread(chars: &[char], rect: Rect, vertical: bool) -> Vec<Glyph> {
    let whole = Glyph::of_rect(rect);
    let total: f64 = chars.iter().map(|&c| advance(c)).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut seen = 0.0;
    chars
        .iter()
        .map(|&c| {
            let (from, to) = (seen / total, (seen + advance(c)) / total);
            seen += advance(c);
            if vertical {
                let h = whole.y1 - whole.y0;
                Glyph {
                    y0: whole.y0 + from * h,
                    y1: whole.y0 + to * h,
                    ..whole
                }
            } else {
                let w = whole.x1 - whole.x0;
                Glyph {
                    x0: whole.x0 + from * w,
                    x1: whole.x0 + to * w,
                    ..whole
                }
            }
        })
        .collect()
}

/// 一行里每个字的框，一个字一个，顺序和 `line.text` 的字符一致。
///
/// 行里有各词的外框、而且词接起来正是这行字，就以词的外框为准；否则整行的外框匀着分。
pub fn of(line: &Line) -> Vec<Glyph> {
    let chars: Vec<char> = line.text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let vertical = is_vertical(line);
    let (joined, spans) = layout::join_words(line.words.iter().map(|w| w.text.as_str()));
    let by_words = !line.words.is_empty() && joined == line.text && spans.len() == line.words.len();
    if !by_words {
        return spread(&chars, line.rect, vertical);
    }
    let mut out: Vec<Glyph> = Vec::with_capacity(chars.len());
    for (word, &(from, to)) in line.words.iter().zip(&spans) {
        let this = Glyph::of_rect(word.rect);
        // 词与词之间隔着的空格：占上一个词的右边到这个词的左边（竖排是下边到上边）
        if let Some(prev) = out.last().copied().filter(|_| from > out.len()) {
            let gap = if vertical {
                Glyph {
                    x0: prev.x0.min(this.x0),
                    y0: prev.y1,
                    x1: prev.x1.max(this.x1),
                    y1: this.y0.max(prev.y1),
                }
            } else {
                Glyph {
                    x0: prev.x1,
                    y0: prev.y0.min(this.y0),
                    x1: this.x0.max(prev.x1),
                    y1: prev.y1.max(this.y1),
                }
            };
            while out.len() < from {
                out.push(gap);
            }
        }
        out.extend(spread(&chars[from..to], word.rect, vertical));
    }
    if out.len() == chars.len() {
        out
    } else {
        spread(&chars, line.rect, vertical)
    }
}

#[cfg(test)]
mod tests;
