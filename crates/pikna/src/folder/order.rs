//! 列表的排序：按什么排、正序还是倒序，以及怎样比较两个条目。
//!
//! 名字永远参与比较（依据相同时用名字定先后），所以排出来的顺序总是确定的。
//! 压缩包里的图像只有名字可排：依据选了修改时间或大小，也一样按名字排。

use std::cmp::Ordering;
use std::time::SystemTime;

use super::natural_cmp;
use crate::source::{file_name, Source};

/// 按什么排。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    /// 文件名，自然排序（img2 排在 img10 前面）。
    #[default]
    Name,
    /// 修改时间。
    Modified,
    /// 文件大小。
    Size,
}

impl SortKey {
    /// 状态文件里的写法。
    pub fn key(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Modified => "date",
            SortKey::Size => "size",
        }
    }

    /// 读状态文件里的写法（不分大小写）；不认识就是 `None`。
    pub fn parse(text: &str) -> Option<SortKey> {
        [SortKey::Name, SortKey::Modified, SortKey::Size]
            .into_iter()
            .find(|k| k.key().eq_ignore_ascii_case(text.trim()))
    }
}

/// 列表的排序方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Order {
    pub key: SortKey,
    /// 倒序：名字 Z→A、新的在前、大的在前。
    pub reverse: bool,
}

impl Order {
    /// 换成按名字排，方向不变：压缩包里的列表就是这样。
    pub fn by_name(self) -> Order {
        Order {
            key: SortKey::Name,
            ..self
        }
    }

    /// 一句话说明，换排序之后提示用。
    pub fn describe(self) -> &'static str {
        match (self.key, self.reverse) {
            (SortKey::Name, false) => "按名称排序（A → Z）",
            (SortKey::Name, true) => "按名称排序（Z → A）",
            (SortKey::Modified, false) => "按修改时间排序（旧的在前）",
            (SortKey::Modified, true) => "按修改时间排序（新的在前）",
            (SortKey::Size, false) => "按大小排序（小的在前）",
            (SortKey::Size, true) => "按大小排序（大的在前）",
        }
    }
}

/// 排序要用的信息：名字总有，修改时间与大小只在需要时才去读文件。
struct Row {
    source: Source,
    name: String,
    modified: Option<SystemTime>,
    size: u64,
}

impl Row {
    fn new(source: Source, key: SortKey) -> Row {
        let (name, path) = match &source {
            Source::File(path) => (file_name(path), Some(path)),
            Source::Entry { name, .. } => (name.clone(), None),
            Source::Pasted(_) | Source::Page { .. } => (source.label(), None),
        };
        // 读不到（文件刚被删了、没有权限）的当作最旧、最小，排在最前面，不影响别的
        let (modified, size) = match (path, key) {
            (Some(path), SortKey::Modified | SortKey::Size) => std::fs::metadata(path)
                .map(|m| (m.modified().ok(), m.len()))
                .unwrap_or((None, 0)),
            _ => (None, 0),
        };
        Row {
            source,
            name,
            modified,
            size,
        }
    }
}

fn compare(a: &Row, b: &Row, key: SortKey) -> Ordering {
    let by_key = match key {
        SortKey::Name => Ordering::Equal,
        SortKey::Modified => a.modified.cmp(&b.modified),
        SortKey::Size => a.size.cmp(&b.size),
    };
    by_key.then_with(|| natural_cmp(&a.name, &b.name))
}

/// 把 `items` 按 `order` 排好。压缩包里的条目没有修改时间与大小，比到依据那一步就算相等，
/// 自然落到按名字排。
pub(super) fn sorted(items: Vec<Source>, order: Order) -> Vec<Source> {
    let mut rows: Vec<Row> = items.into_iter().map(|s| Row::new(s, order.key)).collect();
    rows.sort_by(|a, b| compare(a, b, order.key));
    if order.reverse {
        rows.reverse();
    }
    rows.into_iter().map(|r| r.source).collect()
}

#[cfg(test)]
mod tests;
