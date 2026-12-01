//! 转文档（PDF、AI、多页 TIFF）的哪几页：命令行的 `--page` 与转换面板的“页码”写的都是这个。
//!
//! 写法（页码从 1 数起，和阅读器里看到的一样）：
//!
//! - `3`：只转第 3 页；
//! - `2-5`：第 2 到第 5 页；`4-`：从第 4 页到最后一页；`all`：全部；
//! - 用逗号连起来：`1,3,5-8`。重叠的、挨着的会合并，先后顺序不拘，转出来总是从前往后。
//!
//! 范围（`2-5`、`4-`、`all`）超出文档的页数就取到最后一页为止；点名的某一页（`3`）文档里没有，
//! 那一页算失败、原因写明白，不会悄悄少转。默认只转第一页，和没有这个功能时一样。

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use crate::guard;
use crate::i18n::{n_, tr, tr_fmt, Msg};
use crate::source::Source;

/// 写法的提示，放进出错的话里。
const SYNTAX: Msg = n_("写 3、2-5、4-、all，可以用逗号连起来");

/// 一次最多排多少个任务：选的页再多，也不该排出几十万个文件来。
pub(super) const MAX_TASKS: usize = 1 << 17;

/// 页码范围里的一段：闭区间，页码从 0 数起；`last` 为 `None` 是一直到最后一页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    first: usize,
    last: Option<usize>,
}

/// 要转哪几页。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages {
    /// 按起点排好、合并过，不会是空的。
    spans: Vec<Span>,
}

impl Default for Pages {
    fn default() -> Self {
        Self::first()
    }
}

/// 一个输入要怎么转。
#[derive(Debug, PartialEq, Eq)]
pub enum Selection {
    /// 整个文件当一张图转：不分页的输入，或只转第一页（平常的情形，输出名里不带页码）。
    Whole,
    /// 转文档的这几页（从 0 数起，由前往后），输出名里带页码，补零到 `width` 位。
    Pages { pages: Vec<usize>, width: usize },
}

impl Pages {
    /// 只转第一页。
    pub fn first() -> Self {
        Self {
            spans: vec![Span {
                first: 0,
                last: Some(0),
            }],
        }
    }

    /// 读用户写的页码（见模块说明）。
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut spans = Vec::new();
        for item in text.split([',', '，']) {
            spans.push(parse_span(item.trim())?);
        }
        Ok(Self {
            spans: merged(spans),
        })
    }

    /// 只要某一页（从 0 数起）就是它；要不止一页（或不知道要几页，如 `all`）是 `None`。
    pub fn single(&self) -> Option<usize> {
        match self.spans.as_slice() {
            [Span {
                first,
                last: Some(last),
            }] if first == last => Some(*first),
            _ => None,
        }
    }

    /// 最靠前的一页（从 0 数起）。
    fn lowest(&self) -> usize {
        self.spans[0].first
    }

    /// 文档有 `count` 页时要转的页（从 0 数起，由前往后）：范围取到最后一页为止，点名的页照列，
    /// 范围的起点已经在文档之外的，也列它的第一页——转的时候会说明“没有第几页”。
    /// 列到比 [`MAX_TASKS`] 多一页就停：计划反正会因为“页太多”被拒绝，不必真的列出几百万页。
    fn pick(&self, count: usize) -> Vec<usize> {
        let end = count.saturating_sub(1);
        let enough = MAX_TASKS + 1;
        let mut pages = Vec::new();
        for span in &self.spans {
            match span.last {
                Some(last) if last == span.first => pages.push(last),
                _ if span.first > end => pages.push(span.first),
                last => {
                    let upto = last.map_or(end, |l| l.min(end));
                    let room = enough - pages.len();
                    pages.extend((span.first..=upto).take(room));
                }
            }
            if pages.len() >= enough {
                break;
            }
        }
        pages
    }

    /// 一个输入要怎么转。`count` 是它的页数；只要一页时用不着，数不出来（文件坏了、设了打开密码）是 `None`，
    /// 这时就转最靠前的那一页，让解码把真正的原因说出来。
    pub fn select(&self, count: Option<usize>) -> Selection {
        let mut pages = match (self.single(), count) {
            (Some(page), _) => vec![page],
            (None, Some(count)) => self.pick(count),
            (None, None) => Vec::new(),
        };
        if pages.is_empty() {
            pages.push(self.lowest());
        }
        match pages.as_slice() {
            [0] => Selection::Whole,
            _ => {
                let last = pages.iter().max().copied().unwrap_or(0);
                Selection::Pages {
                    pages,
                    width: digits(last + 1),
                }
            }
        }
    }
}

/// 十进制有几位。
fn digits(n: usize) -> usize {
    n.max(1).ilog10() as usize + 1
}

fn parse_span(item: &str) -> Result<Span, String> {
    if item.is_empty() {
        return Err(tr_fmt!("页码里有空的一项（{SYNTAX}）", SYNTAX = SYNTAX));
    }
    // 中文的“全部”在哪种界面语言下都认：这是输入的写法，不是给人看的话
    let all = item.eq_ignore_ascii_case("all") || item == "*" || item == "全部"; // i18n: keep
    if all {
        return Ok(Span {
            first: 0,
            last: None,
        });
    }
    let Some((from, to)) = item.split_once(['-', '–', '~']) else {
        let page = page_number(item)?;
        return Ok(Span {
            first: page,
            last: Some(page),
        });
    };
    let first = page_number(from.trim())?;
    if to.trim().is_empty() {
        return Ok(Span { first, last: None });
    }
    let last = page_number(to.trim())?;
    if last < first {
        return Err(tr_fmt!("“{item}”的起止颠倒了，应当小的在前", item = item));
    }
    Ok(Span {
        first,
        last: Some(last),
    })
}

/// 一个页码，换成从 0 数起的序号。
fn page_number(text: &str) -> Result<usize, String> {
    match text.parse::<usize>() {
        Ok(0) => Err(tr("页码从 1 数起，没有第 0 页").into()),
        Ok(n) => Ok(n - 1),
        Err(_) => Err(tr_fmt!(
            "“{text}”不是页码（{SYNTAX}）",
            text = text,
            SYNTAX = SYNTAX
        )),
    }
}

/// 排好序，重叠与挨着的并成一段。
fn merged(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by_key(|span| span.first);
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            // 前一段一直到最后一页，或者与这一段重叠、挨着：并起来
            Some(prev)
                if prev
                    .last
                    .is_none_or(|end| span.first <= end.saturating_add(1)) =>
            {
                prev.last = match (prev.last, span.last) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    _ => None,
                };
            }
            _ => out.push(span),
        }
    }
    out
}

/// 每个输入有几页，和 `sources` 一一对应：不分页的格式是 1 页（不读文件），数不出来的是 `None`。
/// 一份份读文件、数目录要点时间，所以几个线程一起数；取消了就不再数了（剩下的是 `None`）。
pub fn count_all(sources: &[Source], workers: usize, cancel: &AtomicBool) -> Vec<Option<usize>> {
    let counts = Mutex::new(vec![None; sources.len()]);
    let next = AtomicUsize::new(0);
    let work = || loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some(source) = sources.get(index) else {
            return;
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        // 解析 PDF、TIFF 的库偶尔会 panic：数不出来就当不知道，转换时会说明真正的原因
        let count = guard::run_fallible(tr("数页数"), || source.page_count()).ok();
        counts.lock().unwrap_or_else(PoisonError::into_inner)[index] = count;
    };
    let helpers = workers.clamp(1, sources.len().max(1)) - 1;
    thread::scope(|scope| {
        for n in 0..helpers {
            // 开不出线程就算了：当前线程自己也在数
            let _ = thread::Builder::new()
                .name(format!("pikna-pages-{n}"))
                .spawn_scoped(scope, work);
        }
        work();
    });
    counts.into_inner().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_lang, Lang};

    fn pages(text: &str) -> Pages {
        Pages::parse(text).unwrap_or_else(|why| panic!("{text}：{why}"))
    }

    fn picked(text: &str, count: usize) -> Vec<usize> {
        pages(text).pick(count)
    }

    #[test]
    fn the_default_is_the_first_page_alone() {
        assert_eq!(Pages::default(), Pages::first());
        assert_eq!(Pages::first().single(), Some(0));
        assert_eq!(pages("1"), Pages::first());
        assert_eq!(Pages::first().select(None), Selection::Whole);
        assert_eq!(Pages::first().select(Some(40)), Selection::Whole);
    }

    #[test]
    fn pages_count_from_one_in_every_notation() {
        assert_eq!(pages("3").single(), Some(2));
        assert_eq!(picked("2-4", 10), [1, 2, 3]);
        assert_eq!(picked("8-", 10), [7, 8, 9]);
        assert_eq!(picked("all", 3), [0, 1, 2]);
        assert_eq!(picked("ALL", 3), [0, 1, 2]);
        assert_eq!(picked("*", 2), [0, 1]);
        assert_eq!(picked("全部", 2), [0, 1]);
        assert_eq!(picked("1,3,5-6", 10), [0, 2, 4, 5]);
        // 空格、全角逗号与别的连字符也认
        assert_eq!(picked(" 1 ， 3 – 4 ", 10), [0, 2, 3]);
        assert_eq!(picked("2 ~ 3", 10), [1, 2]);
        assert_eq!(picked("2 - 3", 10), [1, 2]);
    }

    #[test]
    fn overlapping_and_adjacent_pieces_merge_and_come_out_in_order() {
        assert_eq!(pages("5-8,1-6"), pages("1-8"));
        assert_eq!(pages("1,2,3"), pages("1-3"));
        assert_eq!(pages("9,2,2"), pages("2,9"));
        assert_eq!(pages("3-,1"), pages("1,3-"));
        assert_eq!(pages("2-,5-6,all"), pages("all"));
        assert_eq!(picked("7,2-3,5", 10), [1, 2, 4, 6]);
        // 一直到最后一页的，把后面的都吞掉
        assert_eq!(picked("4-,6,9-10", 12), [3, 4, 5, 6, 7, 8, 9, 10, 11]);
        // 只有同一页写了几遍：还是只要一页
        assert_eq!(pages("4,4,4-4").single(), Some(3));
    }

    #[test]
    fn ranges_stop_at_the_last_page_but_a_named_page_is_kept() {
        assert_eq!(picked("1-9", 3), [0, 1, 2]);
        assert_eq!(picked("2-", 3), [1, 2]);
        assert_eq!(picked("all", 1), [0]);
        // 点名的页不删：转的时候说“没有第 5 页”
        assert_eq!(picked("1,5", 3), [0, 4]);
        // 范围的起点已经在文档之外：留下它的第一页，同样会说明
        assert_eq!(picked("5-9", 3), [4]);
        assert_eq!(picked("1-2,7-", 3), [0, 1, 6]);
    }

    #[test]
    fn an_absurd_page_count_does_not_make_an_absurd_list() {
        // 文档声称有几十亿页：只列到比上限多一页就停（计划会拒绝它），不会真去分配几十亿个数
        let listed = |text: &str| pages(text).pick(usize::MAX).len();
        assert_eq!(listed("all"), MAX_TASKS + 1);
        assert_eq!(listed("2-"), MAX_TASKS + 1);
        assert_eq!(listed("1-5,9-"), MAX_TASKS + 1);
        // 点名的页与有限的范围不受影响
        assert_eq!(listed("7"), 1);
        assert_eq!(listed("1-5,9"), 6);
        // 正好装得下的文档照常列全
        assert_eq!(pages("all").pick(MAX_TASKS).len(), MAX_TASKS);
    }

    #[test]
    fn bad_notation_says_what_is_wrong() {
        let bad = |text: &str| Pages::parse(text).unwrap_err();
        assert!(bad("").contains("空的一项"));
        assert!(bad("1,,2").contains("空的一项"));
        assert!(bad("1,").contains("空的一项"));
        assert!(bad("0").contains("从 1 数起"));
        assert!(bad("3-0").contains("从 1 数起"));
        assert!(bad("x").contains("“x”不是页码"));
        assert!(bad("-3").contains("不是页码"), "{}", bad("-3"));
        assert!(bad("1-x").contains("“x”不是页码"));
        assert!(bad("1.5").contains("不是页码"));
        assert!(bad("5-3").contains("“5-3”的起止颠倒了"));
        assert!(bad("99999999999999999999999").contains("不是页码"));
        // 每条错误都带着写法的提示
        assert!(bad("x").contains("2-5"));
    }

    #[test]
    fn bad_notation_is_explained_in_english_when_asked_to() {
        with_lang(Lang::En, || {
            let hint = "write 3, 2-5, 4- or all, and join several with commas";
            let bad = |text: &str| Pages::parse(text).unwrap_err();
            assert_eq!(
                bad("1,,2"),
                format!("The page numbers contain an empty item ({hint})")
            );
            assert_eq!(bad("0"), "Pages are numbered from 1; there is no page 0");
            assert_eq!(bad("x"), format!("“x” is not a page number ({hint})"));
            assert_eq!(
                bad("5-3"),
                "“5-3” runs backwards; the smaller page must come first"
            );
            // 写法是输入，不随界面语言变：中文的“全部”照样认
            assert_eq!(picked("全部", 2), [0, 1]);
        });
    }

    #[test]
    fn what_to_convert_follows_the_page_count() {
        let many = pages("all");
        assert_eq!(
            many.select(Some(12)),
            Selection::Pages {
                pages: (0..12).collect(),
                width: 2
            }
        );
        // 一页的文档：不带页码，和没有这个功能时一样
        assert_eq!(many.select(Some(1)), Selection::Whole);
        // 页码补零到最大那页的位数
        assert_eq!(
            pages("2-3").select(Some(500)),
            Selection::Pages {
                pages: vec![1, 2],
                width: 1
            }
        );
        assert_eq!(
            pages("5-").select(Some(100)),
            Selection::Pages {
                pages: (4..100).collect(),
                width: 3
            }
        );
        // 点名的单页：带页码、不补零；第一页以外都是这样，第一页是默认的“整个文件”
        assert_eq!(
            pages("12").select(None),
            Selection::Pages {
                pages: vec![11],
                width: 2
            }
        );
        assert_eq!(pages("1").select(None), Selection::Whole);
    }

    #[test]
    fn an_uncountable_document_gets_its_first_wanted_page_so_the_real_reason_shows() {
        assert_eq!(pages("all").select(None), Selection::Whole);
        assert_eq!(
            pages("4-6").select(None),
            Selection::Pages {
                pages: vec![3],
                width: 1
            }
        );
    }

    #[test]
    fn digits_of_numbers() {
        assert_eq!(
            [0, 1, 9, 10, 99, 100, 12345].map(digits),
            [1, 1, 1, 2, 2, 3, 5]
        );
    }

    #[test]
    fn counting_leaves_plain_images_alone_and_knows_what_it_cannot_count() {
        let dir = std::env::temp_dir().join(format!("pikna-pages-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("broken.pdf");
        std::fs::write(&broken, b"%PDF-1.7\n1 0 obj\n<< /Type /Cata").unwrap();
        let not_a_document = dir.join("plain.pdf");
        std::fs::write(&not_a_document, b"not a pdf at all").unwrap();
        let sources = vec![
            // 不分页的格式连文件都不读，不在也无所谓
            Source::file(dir.join("photo.png")),
            // 是 PDF 但坏了：数不出来，转换时会说明原因
            Source::file(&broken),
            // 读不到
            Source::file(dir.join("missing.tif")),
            // 扩展名叫 PDF 却不是文档：当一页，转换时由解码说它是什么
            Source::file(&not_a_document),
        ];
        for workers in [1, 4] {
            let counts = count_all(&sources, workers, &AtomicBool::new(false));
            assert_eq!(counts, [Some(1), None, None, Some(1)], "{workers} 个线程");
        }
        // 已经取消：不再数
        let counts = count_all(&sources, 1, &AtomicBool::new(true));
        assert_eq!(counts, [None, None, None, None]);
        assert!(count_all(&[], 4, &AtomicBool::new(false)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
