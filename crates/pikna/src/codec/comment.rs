//! 文件里的注释怎么交给 [`crate::meta::Metadata::comment`]：各格式的解码器把读到的几段文字交上来，
//! 这里合成一条，保存时能原样写回。

use crate::lossless::MAX_COMMENT_BYTES;

/// 把几段注释合成一条：各段去掉首尾空白、空的不要，用换行隔开；一段也没有就是 `None`。
///
/// 合起来超过 [`MAX_COMMENT_BYTES`]（写出时的上限，见 `Options::comment_to_write`）就当没有：
/// 写回去只能截断，带半截不如不带，读到的原文仍然留在“说明”里给人看。
pub(super) fn join<'a>(parts: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut text = String::new();
    for part in parts.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(part);
        if text.len() > MAX_COMMENT_BYTES {
            return None;
        }
    }
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_trimmed_and_joined_by_newlines() {
        assert_eq!(join(["a"]).as_deref(), Some("a"));
        assert_eq!(join(["  a \n", "", "   ", "\tb"]).as_deref(), Some("a\nb"));
        // 段内的换行不动
        assert_eq!(join(["第一行\n第二行"]).as_deref(), Some("第一行\n第二行"));
    }

    #[test]
    fn nothing_to_join_is_none() {
        assert_eq!(join([]), None);
        assert_eq!(join(["", "  ", "\n"]), None);
    }

    #[test]
    fn a_comment_the_writers_could_only_cut_is_left_out() {
        let exact = "a".repeat(MAX_COMMENT_BYTES);
        assert_eq!(join([exact.as_str()]).as_deref(), Some(exact.as_str()));
        let over = "a".repeat(MAX_COMMENT_BYTES + 1);
        assert_eq!(join([over.as_str()]), None);
        // 几段加起来超出也一样（换行也占一个字节）
        let half = "a".repeat(MAX_COMMENT_BYTES / 2 + 1);
        assert_eq!(join([half.as_str(), half.as_str()]), None);
    }
}
