//! DCX：多页的 PCX。老式传真软件（和一些扫描仪）用它把一份传真的各页装进一个文件：
//! 文件头是魔数与一张页偏移表（以 0 结束，最多 1023 页），每一页是一份完整的 PCX，页与页之间别无他物。
//!
//! 与 PDF 一样一页一页地解：整份文件只交出第一页（并记下共几页），翻页时再要另一页，
//! 几百页的传真不会把一页页的位图同时撑在内存里。

use super::{bad, pcx, truncated};
use crate::codec::{Decoded, DocPage, Error};
use crate::i18n::{tr, tr_fmt, trn};

const NAME: &str = "DCX";

/// 魔数（小端的 0x3ADE68B1）。
pub const MAGIC: [u8; 4] = [0xB1, 0x68, 0xDE, 0x3A];

/// 偏移表最多这么多项（规格是 1024 项，最后一项留给结尾的 0）。
const MAX_PAGES: usize = 1023;

/// 一页 PCX 至少要放得下的 128 字节文件头。
const PCX_HEAD: usize = 128;

/// 各页在文件里的片段：从页的偏移到下一页（偏移更大的里最近的那个）的偏移，最后一页到文件末尾。
/// 表里的页不一定按偏移从小到大排，所以按偏移的大小关系找下一页，不按表里的次序。
fn pages(data: &[u8]) -> Result<Vec<&[u8]>, Error> {
    let table = data.get(MAGIC.len()..).ok_or_else(|| truncated(NAME))?;
    let mut starts = Vec::new();
    for entry in table.chunks_exact(4).take(MAX_PAGES) {
        let at = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
        if at == 0 {
            break;
        }
        starts.push(usize::try_from(at).unwrap_or(usize::MAX));
    }
    if starts.is_empty() {
        return Err(bad(NAME, tr("没有页")));
    }
    let mut ordered = starts.clone();
    ordered.sort_unstable();
    ordered.dedup();
    starts
        .iter()
        .enumerate()
        .map(|(n, &at)| {
            let wrong = || bad(NAME, tr_fmt!("第 {page} 页的位置不对", page = n + 1));
            // 页不能落在魔数里，也得放得下一个 PCX 头
            if at < MAGIC.len() {
                return Err(wrong());
            }
            let next = ordered.partition_point(|&other| other <= at);
            let end = ordered.get(next).map_or(data.len(), |&e| e.min(data.len()));
            data.get(at..end)
                .filter(|page| page.len() >= PCX_HEAD)
                .ok_or_else(wrong)
        })
        .collect()
}

/// 一共几页。
pub fn page_count(data: &[u8]) -> Result<usize, Error> {
    pages(data).map(|all| all.len())
}

/// 第 `page` 页（从 0 数起）。不止一页的文件记下共几页，界面据此显示“第 N / M 页”并能翻页。
pub fn decode_page(data: &[u8], page: usize) -> Result<Decoded, Error> {
    let all = pages(data)?;
    let count = all.len();
    let bytes = all.get(page).ok_or_else(|| {
        Error::Failed(trn!(
            count,
            "只有 {count} 页，没有第 {page} 页",
            page = page + 1,
            count = count
        ))
    })?;
    let mut decoded = pcx(bytes).map_err(|e| {
        Error::Failed(tr_fmt!(
            "{name} 第 {page} 页: {e}",
            page = page + 1,
            e = e.reason(),
            name = NAME
        ))
    })?;
    decoded.format = NAME;
    if count > 1 {
        decoded.paged = true;
        decoded.doc = Some(DocPage { index: page, count });
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{with_lang, Lang};

    /// 一页没压缩的 8 位灰度 PCX：宽 `w`、高 `h`，所有像素都是 `value`（没有调色板，当灰度）。
    fn page(w: u16, h: u16, value: u8) -> Vec<u8> {
        let bpl = usize::from(w).next_multiple_of(2);
        let mut v = vec![0x0A, 5, 0, 8, 0, 0, 0, 0];
        v.extend((w - 1).to_le_bytes());
        v.extend((h - 1).to_le_bytes());
        v.resize(65, 0);
        v.push(1);
        v.extend((bpl as u16).to_le_bytes());
        v.resize(128, 0);
        v.resize(128 + bpl * usize::from(h), value);
        v
    }

    /// 按给定的偏移表拼一个 DCX（表之后是各页，`order` 说页在文件里的先后）。
    fn dcx(table: &[u32], body: &[u8]) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        for at in table {
            v.extend(at.to_le_bytes());
        }
        v.extend(0u32.to_le_bytes());
        v.extend(body);
        v
    }

    /// 三页：4×2 的 10、3×3 的 100、2×5 的 200，依次排在文件里。
    fn three() -> Vec<u8> {
        let pages = [page(4, 2, 10), page(3, 3, 100), page(2, 5, 200)];
        let first = (4 + 4 * 4) as u32;
        let mut table = vec![first];
        for p in &pages[..2] {
            table.push(table.last().unwrap() + p.len() as u32);
        }
        dcx(&table, &pages.concat())
    }

    fn gray(v: u8) -> u32 {
        0xFF00_0000 | (u32::from(v) * 0x0001_0101)
    }

    fn message(r: Result<Decoded, Error>) -> String {
        match r {
            Err(e) => e.reason().to_owned(),
            Ok(_) => panic!("本该失败"),
        }
    }

    #[test]
    fn pages_come_one_at_a_time_each_at_its_own_size() {
        let file = three();
        assert_eq!(page_count(&file).unwrap(), 3);
        for (n, (w, h, v)) in [(4, 2, 10), (3, 3, 100), (2, 5, 200)]
            .into_iter()
            .enumerate()
        {
            let d = decode_page(&file, n).unwrap();
            assert_eq!(d.format, "DCX");
            assert!(d.paged);
            assert_eq!(d.doc, Some(DocPage { index: n, count: 3 }));
            let bmp = &d.frames[0].bmp;
            assert_eq!((bmp.w, bmp.h), (w, h));
            assert!(bmp.px.iter().all(|&p| p == gray(v)), "第 {n} 页");
        }
    }

    #[test]
    fn a_single_page_has_nothing_to_flip() {
        let file = dcx(&[4 + 8], &page(5, 4, 77));
        assert_eq!(page_count(&file).unwrap(), 1);
        let d = decode_page(&file, 0).unwrap();
        assert!(!d.paged && d.doc.is_none());
        assert_eq!(d.format, "DCX");
        assert_eq!(d.frames[0].bmp.px[0], gray(77));
    }

    #[test]
    fn asking_for_a_page_past_the_end_says_how_many_there_are() {
        let file = three();
        assert_eq!(message(decode_page(&file, 3)), "只有 3 页，没有第 4 页");
        assert_eq!(message(decode_page(&file, 99)), "只有 3 页，没有第 100 页");
    }

    #[test]
    fn the_page_count_in_the_message_agrees_in_number() {
        with_lang(Lang::En, || {
            assert_eq!(
                message(decode_page(&three(), 3)),
                "the file has only 3 pages, so there is no page 4"
            );
            let one = dcx(&[4 + 8], &page(5, 4, 77));
            assert_eq!(
                message(decode_page(&one, 1)),
                "the file has only 1 page, so there is no page 2"
            );
        });
    }

    #[test]
    fn pages_may_be_stored_in_any_order() {
        // 文件里 a 在前、b 在后，表却先写 b 的位置：页的终点是文件里紧跟着它的下一页，不是表里的下一项
        let (a, b) = (page(2, 2, 50), page(3, 2, 150));
        let start = (4 + 3 * 4) as u32; // 两项加结尾的 0
        let file = dcx(&[start + a.len() as u32, start], &[a, b].concat());
        let first = decode_page(&file, 0).unwrap();
        let second = decode_page(&file, 1).unwrap();
        assert_eq!(first.frames[0].bmp.px[0], gray(150));
        assert_eq!(first.frames[0].bmp.w, 3);
        assert_eq!(second.frames[0].bmp.px[0], gray(50));
        assert_eq!(second.frames[0].bmp.w, 2);
    }

    #[test]
    fn pages_sharing_one_position_are_still_pages() {
        let start = (4 + 4 * 4) as u32; // 三项加结尾的 0
        let file = dcx(&[start, start, start], &page(2, 2, 9));
        assert_eq!(page_count(&file).unwrap(), 3);
        assert_eq!(decode_page(&file, 2).unwrap().frames[0].bmp.px[0], gray(9));
    }

    #[test]
    fn the_table_ends_at_zero_and_never_runs_past_1023_entries() {
        // 第一项就是 0：没有页
        let empty = dcx(&[], &[]);
        assert!(message(decode_page(&empty, 0)).contains("没有页"));
        // 1024 项都不是 0（该以 0 结束却没有）：只认前 1023 项，不会一路读下去
        let start = (4 + 4 * 1024) as u32;
        let mut file = MAGIC.to_vec();
        for _ in 0..=MAX_PAGES {
            file.extend(start.to_le_bytes());
        }
        file.extend(page(2, 2, 3));
        assert_eq!(page_count(&file).unwrap(), MAX_PAGES);
        assert_eq!(
            decode_page(&file, 1022).unwrap().doc.unwrap().count,
            MAX_PAGES
        );
    }

    #[test]
    fn broken_tables_are_refused_with_the_page_named() {
        // 文件太短，连页偏移表都放不下
        assert!(message(decode_page(&MAGIC, 0)).contains("没有页"));
        assert!(message(decode_page(&MAGIC[..3], 0)).contains("截断"));
        // 页的位置在文件之外 / 在魔数里 / 放不下一个 PCX 头
        let body = page(2, 2, 1);
        for (at, which) in [(9_999u32, 1), (2, 1), (4 + 8 + body.len() as u32 - 10, 1)] {
            let file = dcx(&[at], &body);
            let why = message(decode_page(&file, 0));
            assert!(
                why.contains(&format!("第 {which} 页的位置不对")),
                "{at}: {why}"
            );
        }
        // 第二页坏了：第一页照常，第二页的错误说是第几页
        let mut broken = page(2, 2, 1);
        broken.truncate(PCX_HEAD + 1);
        let good = page(2, 2, 1);
        let first = (4 + 12) as u32;
        let file = dcx(
            &[first, first + good.len() as u32],
            &[good, broken].concat(),
        );
        assert!(decode_page(&file, 0).is_ok());
        let why = message(decode_page(&file, 1));
        assert!(why.starts_with("DCX 第 2 页: PCX"), "{why}");
    }
}
