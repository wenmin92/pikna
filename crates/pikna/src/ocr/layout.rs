//! 识别出来的文字怎么整理：去掉引擎在汉字之间多加的空格，把各行接成一段。

/// 这个字是汉字、假名或中日文的标点与全角符号（这些字之间书写时不加空格）。
/// 韩文不算：韩文的词与词之间要空格。
pub fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{2E80}'..='\u{2FDF}'    // 部首补充、康熙部首
        | '\u{3000}'..='\u{303F}'  // 中日文标点与符号
        | '\u{3040}'..='\u{30FF}'  // 平假名、片假名
        | '\u{3100}'..='\u{312F}'  // 注音符号
        | '\u{31F0}'..='\u{31FF}'  // 片假名语音扩展
        | '\u{3200}'..='\u{33FF}'  // 带圈字符、兼容符号
        | '\u{3400}'..='\u{4DBF}'  // 扩展 A 区
        | '\u{4E00}'..='\u{9FFF}'  // 基本汉字
        | '\u{F900}'..='\u{FAFF}'  // 兼容汉字
        | '\u{FE30}'..='\u{FE4F}'  // 兼容形式
        | '\u{FF00}'..='\u{FFEF}'  // 全角与半角形式
        | '\u{20000}'..='\u{2FA1F}' // 扩展 B 区及以后
    )
}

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
