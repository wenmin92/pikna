//! 识别出来的文字怎么整理：去掉引擎在汉字之间多加的空格，把各行接成一段。

pub use pikna_ui::text::is_cjk;

/// 去掉夹在两个中日文字之间的空格，两头的空白也一并去掉；别处连着的几个空白折成一个空格。
///
/// Windows 自带的识别与 tesseract 的中文模型都是一个字一个字地认，输出时字与字之间带着空格
/// （“你 好 世 界”）；这样的空格本来就不存在。汉字与英文、数字之间的空格不动：那里原文可能有。
pub fn tidy(text: &str) -> String {
    let chars: Vec<char> = text.trim().chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            // 一串空白：前后都是中日文字就整串去掉，否则折成一个空格
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let before = out.chars().next_back();
            let after = chars.get(j).copied();
            let between_cjk =
                matches!((before, after), (Some(a), Some(b)) if is_cjk(a) && is_cjk(b));
            if !between_cjk {
                out.push(' ');
            }
            i = j;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// 把一行里的词接成这一行的文字，并交回每个词在文字里的字符范围 `(起, 止)`（数的是字符，不是字节）。
///
/// 接法和 [`tidy`] 一样：两个中日文字之间不加空格，别处隔一个空格。空的词不收，也不占位，
/// 所以交回的范围一个对一个词（空的除外）。
pub fn join_words<'a>(words: impl IntoIterator<Item = &'a str>) -> (String, Vec<(usize, usize)>) {
    let mut text = String::new();
    let mut count = 0;
    let mut spans = Vec::new();
    for word in words {
        let Some(first) = word.chars().next() else {
            continue;
        };
        if let Some(last) = text.chars().next_back() {
            if !(is_cjk(last) && is_cjk(first)) {
                text.push(' ');
                count += 1;
            }
        }
        let start = count;
        text.push_str(word);
        count += word.chars().count();
        spans.push((start, count));
    }
    (text, spans)
}

/// 把各行接成文字。
///
/// 默认一行一行（换行符分隔）；`single` 为真时去掉换行、并成一段：两行相接处有中日文字就直接连上，
/// 否则隔一个空格（英文的词不能粘在一起）。
pub fn join(lines: &[&str], single: bool) -> String {
    if !single {
        return lines.join("\n");
    }
    let mut out = String::new();
    for line in lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        if let Some(last) = out.chars().next_back() {
            let first = line.chars().next();
            let glued = is_cjk(last) || first.is_some_and(is_cjk);
            if !glued {
                out.push(' ');
            }
        }
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests;
