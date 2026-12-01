//! 脚本引擎（Windows 的 PowerShell、macOS 的 osascript）交回的结果怎么读。
//!
//! 两个脚本说同一种话：标准输出里一行一条，字段用制表符隔开，文字里的制表符与换行已经被脚本换成了空格。
//!
//! ```text
//! lang   <标签> <显示名>                   实际用的识别语言；认几种语言就一种一条，先用的在前
//! langs  <标签> <显示名>                   列出一种可用的语言（只列语言的时候）
//! line   <第几张> <x> <y> <宽> <高> <文字>   一行文字与它在那张图里的外框（像素，可以带小数）
//! line   <第几张> <x> <y> <宽> <高> <第几遍> <文字>
//!                                         同上；每种语言各认一遍的时候，说明这一行是哪一遍认的
//!                                         （从 0 数起，对应第几条 lang；不说就是第一遍）
//! word   <x> <y> <宽> <高> <文字>           紧跟在一条 line 后面：那一行里的一个词与它的外框（同一张图的像素），
//!                                         按从前到后的顺序，一行有几个词就几条；没有就是引擎没给词的位置
//! error  <类别> <说明>                     出错了；类别是 nolang（没有可用的语言，说明里是已有的）或 other
//! ```
//!
//! 不认得的行（以后加的、或脚本之外的杂音）一律跳过。

use super::merge::{self, Pass};
use super::{exec, Error, Line, Output, Rect, Word};
use crate::i18n::tr_fmt;

/// 脚本说它出了什么错。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// 没有可用的识别语言；字里是系统里已有的语言（逗号隔开，可能是空的）。
    NoLanguage(String),
    /// 别的错；字里是原因。
    Other(String),
}

/// 脚本交回的一行文字：哪张图里的、哪一遍认出来的、认出了什么。
#[derive(Debug, PartialEq, Eq)]
pub struct Found {
    /// 第几张图（从 0 数起）。
    pub image: usize,
    /// 第几遍（从 0 数起，对应第几种用到的语言）。
    pub pass: usize,
    pub line: Line,
}

/// 一次脚本运行交回的全部。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// 实际用的语言：标签与显示名，先用的在前。
    pub used: Vec<(String, String)>,
    /// 列出来的可用语言：标签与显示名。
    pub languages: Vec<(String, String)>,
    pub lines: Vec<Found>,
    pub error: Option<Problem>,
}

/// 读脚本的标准输出。
pub fn parse(text: &str) -> Report {
    let mut report = Report::default();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // 上一条 line 读懂了没有：没读懂的那一行的词不能挂到更早的行上
    let mut attach = false;
    for raw in text.split('\n') {
        let row = raw.strip_suffix('\r').unwrap_or(raw);
        let mut fields = row.splitn(8, '\t');
        match fields.next() {
            Some("lang") => report.used.extend(pair(&mut fields)),
            Some("langs") => report.languages.extend(pair(&mut fields)),
            Some("line") => {
                let rest: Vec<&str> = fields.collect();
                let entry = line(&rest);
                attach = entry.is_some();
                if let Some(entry) = entry {
                    report.lines.push(entry);
                }
            }
            Some("word") => {
                let rest: Vec<&str> = fields.collect();
                // 词跟在它那一行后面；前面没有行（或那一行没读懂）的词无处可挂，跳过
                if let (true, Some(last), Some(entry)) =
                    (attach, report.lines.last_mut(), word(&rest))
                {
                    last.line.words.push(entry);
                }
            }
            Some("error") => {
                let kind = fields.next().unwrap_or_default();
                // 说明里要是带了制表符，被 splitn 切在了后面：接回去
                let why = fields.collect::<Vec<_>>().join("\t");
                report.error = Some(match kind {
                    "nolang" => Problem::NoLanguage(why),
                    _ => Problem::Other(why),
                });
            }
            _ => {}
        }
    }
    report
}

impl Report {
    /// 把脚本的输出整理成引擎的结果：`images` 张图各一份行的列表。
    ///
    /// - `engine` 是引擎的名字，出错时写在话里；
    /// - `host` 是跑脚本的程序（PowerShell、osascript），它没交回结果时这样称呼；
    /// - `success` 是它的退出状态，`stderr` 是它的错误输出（带上头一句话）；
    /// - `no_language` 把脚本说的“系统里已有的语言”写成一段给人看的话（没有可用语言是 [`Error::Unavailable`]：
    ///   换个引擎也许行）。
    pub fn into_output(
        self,
        engine: &str,
        host: &str,
        success: bool,
        stderr: &[u8],
        images: usize,
        no_language: impl FnOnce(&str) -> String,
    ) -> Result<Output, Error> {
        let complaint = || {
            exec::first_complaint(stderr)
                .map(|s| format!("：{s}"))
                .unwrap_or_default()
        };
        match self.error {
            Some(Problem::NoLanguage(installed)) => {
                return Err(Error::Unavailable(no_language(&installed)))
            }
            Some(Problem::Other(why)) => {
                return Err(Error::Failed(tr_fmt!(
                    "{engine}出了错：{why}",
                    engine = engine,
                    why = why
                )))
            }
            None => {}
        }
        if self.used.is_empty() {
            // 脚本连“用了哪种语言”都没来得及说就结束了
            return Err(Error::Failed(format!(
                "{host} 没有交回识别结果{}",
                complaint()
            )));
        }
        if !success {
            return Err(Error::Failed(format!(
                "{host} 在识别到一半时退出了{}",
                complaint()
            )));
        }
        let language = self
            .used
            .iter()
            .map(|(_, name)| name.as_str())
            .collect::<Vec<_>>()
            .join("、");
        // 每张图、每一遍各一份行
        let mut found = vec![vec![Vec::new(); self.used.len()]; images];
        for Found { image, pass, line } in self.lines {
            if let Some(slot) = found.get_mut(image).and_then(|p| p.get_mut(pass)) {
                slot.push(line);
            }
        }
        let tiles = found
            .into_iter()
            .map(|passes| {
                let passes = self
                    .used
                    .iter()
                    .zip(passes)
                    .map(|((tag, _), lines)| Pass {
                        tag: tag.clone(),
                        lines,
                    })
                    .collect();
                merge::combine(passes)
            })
            .collect();
        Ok(Output { language, tiles })
    }
}

/// 标签与显示名；没有显示名就用标签。标签是空的不算。
fn pair<'a>(fields: &mut impl Iterator<Item = &'a str>) -> Option<(String, String)> {
    let tag = fields.next().filter(|t| !t.is_empty())?;
    let name = fields.next().filter(|n| !n.is_empty()).unwrap_or(tag);
    Some((tag.to_string(), name.to_string()))
}

/// `line` 记录去掉记录名之后的字段：第几张、x、y、宽、高，（第几遍，）文字。
/// 第六个字段是个整数、后面还有字段，它就是“第几遍”；否则它已经是文字了（文字里的制表符接回去）。
fn line(fields: &[&str]) -> Option<Found> {
    let [index, x, y, w, h, tail @ ..] = fields else {
        return None;
    };
    let (pass, text) = match tail {
        [pass, text @ ..] if !text.is_empty() && pass.trim().parse::<usize>().is_ok() => {
            (pass.trim().parse().ok()?, text.join("\t"))
        }
        [] => return None,
        text => (0, text.join("\t")),
    };
    Some(Found {
        image: index.trim().parse().ok()?,
        pass,
        line: Line::plain(text, rect_of(x, y, w, h)?),
    })
}

/// `word` 记录去掉记录名之后的字段：x、y、宽、高，文字（文字里的制表符接回去）。文字是空的不算。
fn word(fields: &[&str]) -> Option<Word> {
    let [x, y, w, h, text @ ..] = fields else {
        return None;
    };
    let text = text.join("\t");
    (!text.trim().is_empty()).then_some(())?;
    Some(Word {
        text,
        rect: rect_of(x, y, w, h)?,
    })
}

/// 四个数（像素，可以带小数）围成的框；有读不懂的数就不算。
fn rect_of(x: &str, y: &str, w: &str, h: &str) -> Option<Rect> {
    let number = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let to_px = |v: f64| v.round().clamp(-1e9, 1e9) as i32;
    Some(Rect {
        x: to_px(number(x)?),
        y: to_px(number(y)?),
        // 引擎偶尔给出零宽、零高的框：至少一个像素，免得点不中、画不出
        w: to_px(number(w)?).max(1),
        h: to_px(number(h)?).max(1),
    })
}

#[cfg(test)]
mod tests;
