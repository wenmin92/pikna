//! Photo CD 的测试。哈夫曼的差值流用这里自带的编码器造，整个文件也在这里拼出来，
//! 各个部件都与另外写的朴素算法对照：放大与颜色换算各有一份逐点计算的参照，整张图逐像素比。
//!
//! 随仓库带的真实文件只有一个 Base 级的（见 `codec/fixture_tests.rs`）；4Base 与 16Base 的真实文件
//! 是柯达与各个机构的样张，不能随仓库发布，那一层的核对（与独立的 numpy 实现逐像素相同、
//! 与 ImageMagick 的原始分量相同）只在本地做过，见 `docs/usage.md` 里的说明与本文末尾被忽略的那个测试。

use super::*;
use crate::codec::retro::{self, Format};
use crate::fuzz::{self, Sample};

// ---------- 造数据的小工具 ----------

/// 一位一位写进字节流。
struct Writer {
    bytes: Vec<u8>,
    bits: usize,
}

impl Writer {
    /// 接在已有的（整字节的）内容后面写。
    fn after(bytes: Vec<u8>) -> Self {
        let bits = bytes.len() * 8;
        Self { bytes, bits }
    }

    fn put(&mut self, value: u32, len: u32) {
        for shift in (0..len).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (value >> shift) & 1 == 1 {
                let last = self.bytes.len() - 1;
                self.bytes[last] |= 0x80 >> (self.bits % 8);
            }
            self.bits += 1;
        }
    }

    /// 写 `n` 个 0 位。差值 0 的码就是一个 0 位，整行整行地写，要快。
    fn zeros(&mut self, mut n: usize) {
        while n > 0 && !self.bits.is_multiple_of(8) {
            self.put(0, 1);
            n -= 1;
        }
        self.bytes.resize(self.bytes.len() + n / 8, 0);
        self.bits += n / 8 * 8;
        for _ in 0..n % 8 {
            self.put(0, 1);
        }
    }
}

/// 测试用的码是一元码：第 k 个差值的码是 k 个 1 加一个 0，所以连续的 1 至多 7 个，撞不上同步标记（23 个 1），
/// 8 个以上连续的 1 在表里没有对应的码，拿来造“不认得的码”。
/// 三张表的差值各不相同，好看出每个色面用的是自己的那一张。
fn keys(variant: usize) -> [i8; 8] {
    match variant {
        0 => [0, 1, -1, 2, -2, 9, -9, 40],
        1 => [0, -1, 1, -2, 2, -9, 9, -40],
        _ => [0, 2, -2, 4, -4, 18, -18, 80],
    }
}

/// 色面号用哪一张表。
fn variant_of(plane: u32) -> usize {
    slot_of(plane).expect("色面号不对")
}

/// 一张表的字节：项数减一，然后每项 4 个字节（码长减一，向左对齐的 16 位码，差值）。
fn table_bytes(variant: usize) -> Vec<u8> {
    let mut out = vec![7u8];
    for (k, key) in keys(variant).into_iter().enumerate() {
        let len = k as u32 + 1;
        let code = (((1u32 << k) - 1) << 1) << (16 - len);
        out.extend([len as u8 - 1, (code >> 8) as u8, code as u8, key as u8]);
    }
    out
}

/// 一个差值的码（值，位数）。
fn code_of(variant: usize, delta: i8) -> (u32, u32) {
    let k = keys(variant)
        .iter()
        .position(|&key| key == delta)
        .expect("测试用的差值不在表里") as u32;
    (((1u32 << k) - 1) << 1, k + 1)
}

/// 色面号 `plane` 取一个会出现在它那张表里的差值（`n` 取 0 是差值 0）。
fn pick(plane: u32, n: usize) -> i8 {
    keys(variant_of(plane))[n % 8]
}

/// 流里的一行。
#[derive(Clone)]
struct Line {
    plane: u32,
    row: usize,
    deltas: Vec<i8>,
    /// 在第 3 个差值后面塞一个不认得的码（10 个 1 再一个 0）：这一行读到那里就坏了。
    junk: bool,
}

impl Line {
    fn new(plane: u32, row: usize, deltas: Vec<i8>) -> Self {
        Self {
            plane,
            row,
            deltas,
            junk: false,
        }
    }
}

/// 拼好的一份差值数据。
struct Built {
    bytes: Vec<u8>,
    /// 每一行的同步标记的位置（位）。
    syncs: Vec<usize>,
    /// 结束标记的同步标记的位置（位）。
    end: usize,
}

/// 按真实文件的样子拼：各张表，补零到扇区末尾，各行，结束标记，再补零到扇区末尾。
/// 色面号 0 的行用 `variants[0]` 那张表，2 用 `variants[1]`，3 用 `variants[2]`。
fn build(variants: &[usize], lines: &[Line], height: usize) -> Built {
    let mut bytes = Vec::new();
    for &variant in variants {
        bytes.extend(table_bytes(variant));
    }
    bytes.resize(bytes.len().next_multiple_of(SECTOR), 0);
    let mut w = Writer::after(bytes);
    let mut syncs = Vec::new();
    for line in lines {
        syncs.push(w.bits);
        w.put(0xFF_FFFE, 24);
        w.put((line.plane << 14) | ((line.row as u32) << 1), 16);
        let variant = variants[slot_of(line.plane)
            .filter(|&s| s < variants.len())
            .unwrap_or(0)];
        let mut zero_run = 0;
        for (i, &delta) in line.deltas.iter().enumerate() {
            if delta == 0 {
                zero_run += 1;
            } else {
                w.zeros(zero_run);
                zero_run = 0;
                let (code, len) = code_of(variant, delta);
                w.put(code, len);
            }
            if line.junk && i == 2 {
                w.zeros(zero_run);
                zero_run = 0;
                w.put(0b111_1111_1110, 11);
            }
        }
        w.zeros(zero_run);
    }
    let end = w.bits;
    w.put(0xFF_FFFE, 24);
    w.put(
        (lines.last().map_or(0, |l| l.plane) << 14) | ((height as u32) << 1),
        16,
    );
    // 这份数据占整数个扇区，数到读完结束标记以后解码时往前多取的 32 位为止（与 ImageMagick 一样）
    let size = ((w.bits + 32) / 8).next_multiple_of(SECTOR);
    let mut bytes = w.bytes;
    bytes.resize(size, 0);
    Built { bytes, syncs, end }
}

/// 整行整行的差值，按真实文件里的次序：每两行亮度（行号 2r、2r+1），后面跟 Cb 与 Cr 各一行（行头里写亮度行的行号 2r）。
/// `f(色面号, x, 行号)` 给每个点的差值。
fn lines_for(
    width: usize,
    height: usize,
    with_chroma: bool,
    f: impl Fn(u32, usize, usize) -> i8,
) -> Vec<Line> {
    let mut lines = Vec::new();
    for pair in 0..height / 2 {
        for row in [2 * pair, 2 * pair + 1] {
            let deltas = (0..width).map(|x| f(0, x, row)).collect();
            lines.push(Line::new(0, row, deltas));
        }
        if with_chroma {
            for plane in [2, 3] {
                let deltas = (0..width / 2).map(|x| f(plane, x, 2 * pair)).collect();
                lines.push(Line::new(plane, 2 * pair, deltas));
            }
        }
    }
    lines
}

/// 把差值流放在 `at` 处，打开、加到全是 `start` 的平面上。
fn run(
    data: &[u8],
    at: usize,
    width: usize,
    height: usize,
    tables: usize,
    start: u8,
) -> Option<(Outcome, Vec<Vec<u8>>)> {
    let stream = open(data, at, tables, height)?;
    let chroma = width / 2 * (height / 2);
    let mut planes = vec![
        vec![start; width * height],
        vec![start; chroma],
        vec![start; chroma],
    ];
    let outcome = {
        let [luma, cb, cr] = &mut planes[..] else {
            panic!("要三个平面");
        };
        let mut targets = vec![Target::new(luma, width, height, false)];
        if tables == 3 {
            targets.push(Target::new(cb, width / 2, height / 2, true));
            targets.push(Target::new(cr, width / 2, height / 2, true));
        }
        apply(data, &stream, height, &mut targets)
    };
    Some((outcome, planes))
}

/// 这一行落在哪个平面的第几行（平面 0 亮度、1 Cb、2 Cr）。
fn place(line: &Line) -> (usize, usize) {
    match line.plane {
        0 => (0, line.row),
        2 => (1, line.row / 2),
        _ => (2, line.row / 2),
    }
}

fn row_of<'a>(planes: &'a [Vec<u8>], line: &Line, width: usize) -> &'a [u8] {
    let (plane, row) = place(line);
    let width = if plane == 0 { width } else { width / 2 };
    &planes[plane][row * width..(row + 1) * width]
}

/// 这一行的每个点是不是都等于 `start` 加上差值。
fn assert_row_added(planes: &[Vec<u8>], line: &Line, width: usize, start: u8, what: &str) {
    for (x, (&got, &delta)) in row_of(planes, line, width)
        .iter()
        .zip(&line.deltas)
        .enumerate()
    {
        assert_eq!(
            i16::from(got),
            i16::from(start) + i16::from(delta),
            "{what}：色面 {} 行 {} 第 {x} 个点",
            line.plane,
            line.row
        );
    }
}

/// 这一行是不是原样没动。
fn assert_row_untouched(planes: &[Vec<u8>], line: &Line, width: usize, start: u8, what: &str) {
    assert!(
        row_of(planes, line, width).iter().all(|&p| p == start),
        "{what}：色面 {} 行 {} 应当原样不动",
        line.plane,
        line.row
    );
}

// ---------- 差值流 ----------

#[test]
fn rows_are_added_to_the_prediction() {
    let (w, h) = (32, 8);
    let lines = lines_for(w, h, true, |plane, x, row| {
        pick(plane, x * 3 + row * 5 + plane as usize)
    });
    let built = build(&[0, 1, 2], &lines, h);
    assert_eq!(
        open(&built.bytes, 0, 3, h).map(|s| s.first),
        Some(built.syncs[0])
    );
    let (outcome, planes) = run(&built.bytes, 0, w, h, 3, 100).expect("流打得开");
    // 8 行亮度、4 行 Cb、4 行 Cr
    assert_eq!(outcome.rows, 16);
    assert_eq!(outcome.end, Some(built.end + SYNC_BITS + HEADER_BITS));
    for line in &lines {
        assert_row_added(&planes, line, w, 100, "整份");
    }
}

#[test]
fn a_luma_only_stream_has_one_table() {
    // 4Base 只有亮度，一张表；色度的行头在这样的流里不算数
    let (w, h) = (16, 4);
    let lines = lines_for(w, h, false, |plane, x, row| pick(plane, x + row));
    let built = build(&[0], &lines, h);
    let (outcome, planes) = run(&built.bytes, 0, w, h, 1, 60).expect("流打得开");
    assert_eq!(outcome.rows, 4);
    for line in &lines {
        assert_row_added(&planes, line, w, 60, "亮度");
    }
}

#[test]
fn sums_stop_at_the_ends_of_the_range() {
    let (w, h) = (16, 2);
    let lines = lines_for(w, h, false, |_, x, _| keys(0)[x % 8]);
    let built = build(&[0], &lines, h);
    for (start, low, high) in [(250u8, 241, 255), (5, 0, 45)] {
        let (_, planes) = run(&built.bytes, 0, w, h, 1, start).expect("流打得开");
        for (x, &got) in planes[0][..w].iter().enumerate() {
            let want = (i16::from(start) + i16::from(keys(0)[x % 8])).clamp(0, 255);
            assert_eq!(i16::from(got), want, "起点 {start} 第 {x} 个点");
        }
        let all = &planes[0];
        assert_eq!(all.iter().copied().min(), Some(low), "起点 {start}");
        assert_eq!(all.iter().copied().max(), Some(high), "起点 {start}");
    }
}

#[test]
fn a_damaged_row_costs_only_that_row() {
    let (w, h) = (32, 8);
    let mut lines = lines_for(w, h, true, |plane, x, row| pick(plane, x + 2 * row + 1));
    // 亮度的第 3 行与 Cb 的第 1 行读到一半碰上不认得的码
    lines[5].junk = true;
    let cb = lines
        .iter()
        .position(|l| l.plane == 2 && l.row == 2)
        .expect("有这一行");
    lines[cb].junk = true;
    let built = build(&[0, 1, 2], &lines, h);
    let (outcome, planes) = run(&built.bytes, 0, w, h, 3, 100).expect("流打得开");
    assert_eq!(outcome.rows, 14);
    assert!(outcome.end.is_some());
    for (i, line) in lines.iter().enumerate() {
        if i == 5 || i == cb {
            assert_row_untouched(&planes, line, w, 100, "坏行");
        } else {
            assert_row_added(&planes, line, w, 100, "好行");
        }
    }
}

#[test]
fn rows_with_the_wrong_number_of_points_are_dropped() {
    let (w, h) = (32, 8);
    let mut lines = lines_for(w, h, false, |plane, x, row| pick(plane, x + row + 1));
    lines[1].deltas.pop();
    lines[4].deltas.push(pick(0, 1));
    lines[6].deltas.truncate(1);
    let built = build(&[0], &lines, h);
    let (outcome, planes) = run(&built.bytes, 0, w, h, 1, 100).expect("流打得开");
    assert_eq!(outcome.rows, 5);
    for (i, line) in lines.iter().enumerate() {
        if [1, 4, 6].contains(&i) {
            assert_row_untouched(&planes, line, w, 100, "短了或长了的行");
        } else {
            assert_row_added(&planes, line, w, 100, "好行");
        }
    }
}

#[test]
fn bad_headers_and_repeated_rows_are_ignored() {
    let (w, h) = (16, 8);
    let mut lines = lines_for(w, h, false, |plane, x, row| pick(plane, x + row + 1));
    // 同一行出现第二次，先到的算数
    let mut again = lines[2].clone();
    again.deltas = vec![pick(0, 5); w];
    let strangers = [
        // 色面号 1 不存在
        (1, Line::new(1, 3, vec![pick(0, 1); w])),
        // 行号过界
        (3, Line::new(0, h + 40, vec![pick(0, 1); w])),
        // 色度的行头出现在只有亮度的流里
        (5, Line::new(2, 2, vec![pick(0, 1); w / 2])),
        (7, again),
    ];
    // 从后往前插，前面的位置才不会被挤动
    for (at, line) in strangers.into_iter().rev() {
        lines.insert(at, line);
    }
    let built = build(&[0], &lines, h);
    let (outcome, planes) = run(&built.bytes, 0, w, h, 1, 100).expect("流打得开");
    assert_eq!(outcome.rows, 8);
    let again = vec![pick(0, 5); w];
    for line in lines.iter().filter(|l| l.plane == 0 && l.row < h) {
        if line.deltas != again {
            assert_row_added(&planes, line, w, 100, "各行第一次出现的");
        }
    }
}

#[test]
fn a_stream_cut_short_keeps_the_rows_before_the_cut() {
    let (w, h) = (32, 8);
    let lines = lines_for(w, h, false, |plane, x, row| pick(plane, x + row + 1));
    let built = build(&[0], &lines, h);
    // 在第 6 行的中间切断：前 6 行是完整的，第 6 行没有后面的同步标记，也算坏
    let cut = (built.syncs[6] + 60) / 8;
    let (outcome, planes) = run(&built.bytes[..cut], 0, w, h, 1, 100).expect("流打得开");
    assert_eq!(outcome.rows, 6);
    assert_eq!(outcome.end, None);
    for line in &lines[..6] {
        assert_row_added(&planes, line, w, 100, "切断以前的");
    }
    assert!(planes[0][6 * w..].iter().all(|&p| p == 100));
}

// ---------- 同步标记与表 ----------

#[test]
fn a_sync_marker_is_found_at_every_bit_alignment() {
    for lead in 0..16usize {
        for pad in [0usize, 1, 7, 8, 9] {
            let mut w = Writer::after(vec![0u8; 3]);
            w.zeros(lead);
            let start = w.bits;
            w.put(0xFF_FFFE, 24);
            w.put(0x1234, 16);
            w.zeros(pad + 40);
            assert_eq!(find_sync(&w.bytes, 0), Some(start), "前面 {lead} 位");
            assert_eq!(find_sync(&w.bytes, start), Some(start));
            assert_eq!(find_sync(&w.bytes, start + 1), None);
        }
    }
}

#[test]
fn only_exactly_23_ones_and_a_zero_make_a_sync_marker() {
    // 22 个 1 加一个 0 不是；23 个 1 加一个 0 是；前面再多几个 1，同步标记是紧挨着 0 的那 23 个
    for ones in [20usize, 22] {
        let mut w = Writer::after(vec![0u8; 2]);
        for _ in 0..ones {
            w.put(1, 1);
        }
        w.zeros(40);
        assert_eq!(find_sync(&w.bytes, 0), None, "{ones} 个 1");
    }
    for (ones, start) in [(23usize, 16usize), (24, 17), (30, 16 + 7)] {
        let mut w = Writer::after(vec![0u8; 2]);
        for _ in 0..ones {
            w.put(1, 1);
        }
        w.zeros(40);
        assert_eq!(find_sync(&w.bytes, 0), Some(start), "{ones} 个 1");
    }
    assert_eq!(find_sync(&[], 0), None);
    assert_eq!(find_sync(&[0xFF], 0), None);
    assert_eq!(find_sync(&[0xFF, 0xFF], 0), None);
}

#[test]
fn peek_reads_32_bits_and_pads_with_zeros() {
    let data = [0b1010_1010, 0xFF, 0x00, 0x0F, 0xF0];
    assert_eq!(peek(&data, 0), 0xAAFF_000F);
    assert_eq!(peek(&data, 3), 0x57F8_007F);
    assert_eq!(peek(&data, 28), 0xFF00_0000);
    assert_eq!(peek(&data, 32), 0xF000_0000);
    assert_eq!(peek(&data, 36), 0);
    assert_eq!(peek(&data, 400), 0);
    assert_eq!(peek(&[], 5), 0);
    assert_eq!(peek(&[0xFF], 3), 0xF800_0000);
}

#[test]
fn tables_with_overlapping_codes_keep_the_first() {
    // 第二项的码把第一项的范围包在里面：先出现的算数，没人占的部分归后来的，没人要的码保持空着
    let table = Table::build(&[
        Entry {
            len: 2,
            code: 0x0000,
            key: 7,
        },
        Entry {
            len: 1,
            code: 0x0000,
            key: 9,
        },
        Entry {
            len: 3,
            code: 0xC000,
            key: 11,
        },
    ]);
    let at = |code: usize| (table.lut[code] >> 8, table.lut[code] as u8);
    assert_eq!(at(0x0000), (2, 7));
    assert_eq!(at(0x3FFF), (2, 7));
    assert_eq!(at(0x4000), (1, 9));
    assert_eq!(at(0x7FFF), (1, 9));
    assert_eq!(at(0x8000), (0, 0));
    assert_eq!(at(0xBFFF), (0, 0));
    assert_eq!(at(0xC000), (3, 11));
    assert_eq!(at(0xDFFF), (3, 11));
    assert_eq!(at(0xE000), (0, 0));
    // 差值是带符号的
    let signed = Table::build(&[Entry {
        len: 16,
        code: 0xFFFF,
        key: 0xFB,
    }]);
    assert_eq!(signed.lut[0xFFFF] >> 8, 16);
    assert_eq!(signed.lut[0xFFFF] as u8 as i8, -5);
}

/// 一张合法的表：两项，码 0 与码 1 各一位。
const TINY_TABLE: [u8; 9] = [1, 0, 0x00, 0x00, 0, 0, 0x80, 0x00, 1];

/// `tables` 张一样的表，后面跟着 `gap` 个零字节、一个同步标记和行头。
fn tiny_stream(tables: usize, table: &[u8], gap: usize, header: u32) -> Vec<u8> {
    let mut data = table.repeat(tables);
    data.extend(vec![0u8; gap]);
    data.extend([0xFF, 0xFF, 0xFE]);
    data.extend((header as u16).to_be_bytes());
    data.extend([0u8; 16]);
    data
}

#[test]
fn something_that_is_not_a_stream_is_not_opened() {
    // 好的：色面 0、行 0
    assert!(open(&tiny_stream(1, &TINY_TABLE, 100, 0), 0, 1, 8).is_some());
    // 码长超过 16
    let long_code = [1, 16, 0, 0, 0, 0, 0x80, 0, 1];
    assert!(open(&tiny_stream(1, &long_code, 100, 0), 0, 1, 8).is_none());
    // 码在有用的位之外还有 1（长度 2 的码只该用前 2 位）
    let loose = [1, 1, 0, 1, 0, 0, 0x80, 0, 1];
    assert!(open(&tiny_stream(1, &loose, 100, 0), 0, 1, 8).is_none());
    // 只有一项的表不是哈夫曼表：全是零的空白就会读成这样
    let single = [0, 0, 0, 0, 0];
    assert!(open(&tiny_stream(1, &single, 100, 0), 0, 1, 8).is_none());
    assert!(open(&[0u8; 4096], 0, 1, 8).is_none());
    assert!(open(&[0u8; 4096], 0, 3, 8).is_none());
    // 表不全
    assert!(open(&TINY_TABLE[..8], 0, 1, 8).is_none());
    assert!(open(&[], 0, 1, 8).is_none());
    // 同步标记离表太远，或者根本没有
    assert!(open(&tiny_stream(1, &TINY_TABLE, SYNC_REACH, 0), 0, 1, 8).is_some());
    assert!(open(&tiny_stream(1, &TINY_TABLE, SYNC_REACH + 1, 0), 0, 1, 8).is_none());
    assert!(open(&TINY_TABLE, 0, 1, 8).is_none());
    // 第一个行头不像样：色面号 1、行号等于图高、色度的行头出现在只有亮度的流里
    assert!(open(&tiny_stream(1, &TINY_TABLE, 10, 1 << 14), 0, 1, 8).is_none());
    assert!(open(&tiny_stream(1, &TINY_TABLE, 10, 8 << 1), 0, 1, 8).is_none());
    assert!(open(&tiny_stream(1, &TINY_TABLE, 10, 2 << 14), 0, 1, 8).is_none());
    // 三张表的流里色度的行头是可以的
    assert!(open(&tiny_stream(3, &TINY_TABLE, 10, 2 << 14), 0, 3, 8).is_some());
}

#[test]
fn the_end_of_a_stream_is_counted_in_whole_sectors() {
    // 与 ImageMagick 一样：读完结束标记，解码时已往前多取了 32 位，取到的字节要算进去，再进到整扇区
    let at = 3 * SECTOR;
    for (end_byte, sectors) in [
        (0, 1),
        (100, 1),
        (SECTOR - 4, 1),
        (SECTOR - 3, 2),
        (SECTOR, 2),
        (SECTOR + 100, 2),
        (2 * SECTOR - 4, 2),
        (2 * SECTOR - 3, 3),
    ] {
        assert_eq!(
            sector_end(at, (at + end_byte) * 8),
            at + sectors * SECTOR,
            "结束标记读完在 {end_byte} 字节处"
        );
    }
    // 位的零头也算：多出来的位把取到的字节数推过扇区的边
    assert_eq!(sector_end(at, (at + SECTOR - 4) * 8 + 7), at + SECTOR);
    assert_eq!(sector_end(at, (at + SECTOR - 4) * 8 + 8), at + 2 * SECTOR);
}

// ---------- 放大与颜色 ----------

/// 逐点的朴素算法：偶数位置取原来的点，奇数位置取相邻点的平均（四舍五入），越界的取最后一个点。
fn model_up(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let at = |x: usize, y: usize| i32::from(src[y.min(h - 1) * w + x.min(w - 1)]);
    let mut out = Vec::with_capacity(4 * w * h);
    for y in 0..2 * h {
        for x in 0..2 * w {
            let (sx, sy) = (x / 2, y / 2);
            let v = match (x % 2, y % 2) {
                (0, 0) => at(sx, sy),
                (1, 0) => (at(sx, sy) + at(sx + 1, sy) + 1) >> 1,
                (0, _) => (at(sx, sy) + at(sx, sy + 1) + 1) >> 1,
                _ => (at(sx, sy) + at(sx + 1, sy) + at(sx, sy + 1) + at(sx + 1, sy + 1) + 2) >> 2,
            };
            out.push(v as u8);
        }
    }
    out
}

#[test]
fn upsampling_matches_a_known_result() {
    // 参照值来自另写的 numpy 实现（它的放大又与 ImageMagick 的 PCD 解码器的原始分量逐点对过）
    let got = upsample(&[10, 200, 30, 60, 70, 250], 3, 2);
    let want: [&[u8]; 4] = [
        &[10, 105, 200, 115, 30, 30],
        &[35, 85, 135, 138, 140, 140],
        &[60, 65, 70, 160, 250, 250],
        &[60, 65, 70, 160, 250, 250],
    ];
    assert_eq!(got, want.concat());
    let got = upsample(&[255, 0, 0, 255, 17, 99], 2, 3);
    let want: [&[u8]; 6] = [
        &[255, 128, 0, 0],
        &[128, 128, 128, 128],
        &[0, 128, 255, 255],
        &[9, 93, 177, 177],
        &[17, 58, 99, 99],
        &[17, 58, 99, 99],
    ];
    assert_eq!(got, want.concat());
}

#[test]
fn upsampling_agrees_with_the_pointwise_reference() {
    let mut seed = 42u32;
    for (w, h) in [(1, 1), (1, 5), (5, 1), (2, 2), (3, 7), (16, 9), (33, 4)] {
        let src: Vec<u8> = (0..w * h)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 16) as u8
            })
            .collect();
        assert_eq!(upsample(&src, w, h), model_up(&src, w, h), "{w}×{h}");
    }
    // 常数的平面放大了还是常数，也不会溢出
    assert!(upsample(&[255; 12], 4, 3).iter().all(|&v| v == 255));
    assert!(upsample(&[0; 12], 4, 3).iter().all(|&v| v == 0));
}

/// 柯达公式的另一种写法（先算放大 10⁷ 倍的 C1、C2，再乘 0.194 与 0.509，用 128 位整数，不做任何近似）。
fn model_rgb(y: u8, cb: u8, cr: u8) -> u32 {
    let (y, cb, cr) = (i128::from(y), i128::from(cb), i128::from(cr));
    let l = 13_584_000 * y;
    let c1 = 22_179_000 * (cb - 156);
    let c2 = 18_215_000 * (cr - 137);
    let channel = |v: i128| (v + 5_000_000).div_euclid(10_000_000).clamp(0, 255) as u32;
    let r = channel(l + c2);
    let g = channel(l - c1 * 194 / 1000 - c2 * 509 / 1000);
    let b = channel(l + c1);
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

#[test]
fn colours_follow_kodaks_equations() {
    let colour = Colour::new();
    // 灰：色度在中点（156、137）时 R=G=B=1.3584·Y，Y=188 正好到顶，再往上削顶
    for (y, grey) in [
        (0, 0),
        (1, 1),
        (100, 136),
        (128, 174),
        (187, 254),
        (188, 255),
        (255, 255),
    ] {
        let want = 0xFF00_0000 | (grey << 16) | (grey << 8) | grey;
        assert_eq!(colour.pack(y, 156, 137), want, "Y = {y}");
    }
    // 偏离中点：Cb 管蓝（B = L + 2.2179·(Cb−156)），Cr 管红（R = L + 1.8215·(Cr−137)），绿两样都减。
    // 下面的值是手算的（Y=100 时 L=135.84）：
    // Cb 高 50：R=135.84，G=135.84−0.194·110.895=114.33，B=135.84+110.895=246.74
    assert_eq!(colour.pack(100, 156 + 50, 137), 0xFF88_72F7);
    // Cr 高 50：R=135.84+91.075=226.92，G=135.84−0.509·91.075=89.48，B=135.84
    assert_eq!(colour.pack(100, 156, 137 + 50), 0xFFE3_5988);
    // 削顶与触底：红与蓝超过 255，绿的另一半被拉低；全零时红与蓝为负，绿被两个负的色度推高
    assert_eq!(colour.pack(255, 255, 255), 0xFFFF_C2FF);
    assert_eq!(colour.pack(0, 0, 0), 0xFF00_C200);
}

#[test]
fn the_colour_tables_agree_with_exact_arithmetic() {
    let colour = Colour::new();
    for y in (0..=255u8).step_by(5).chain([1, 187, 188, 189, 254, 255]) {
        for cb in (0..=255u8).step_by(5).chain([155, 156, 157, 255]) {
            for cr in (0..=255u8).step_by(5).chain([136, 137, 138, 255]) {
                assert_eq!(
                    colour.pack(y, cb, cr),
                    model_rgb(y, cb, cr),
                    "{y} {cb} {cr}"
                );
            }
        }
    }
    // 每个分量单独走一遍全程
    for v in 0..=255u8 {
        assert_eq!(colour.pack(v, 156, 137), model_rgb(v, 156, 137));
        assert_eq!(colour.pack(100, v, 137), model_rgb(100, v, 137));
        assert_eq!(colour.pack(100, 156, v), model_rgb(100, 156, v));
    }
}

// ---------- 整个文件 ----------

/// 只有文件头的空白文件，长度到 Base 的末尾。
fn blank_file(rotation: u8) -> Vec<u8> {
    let mut file = vec![0u8; BASE.at + BASE.len()];
    file[SECTOR..SECTOR + MAGIC.len()].copy_from_slice(MAGIC);
    file[ROTATION_AT] = rotation;
    file
}

/// 把三个平面按原样存的次序写进 `p` 那一份。
fn put_plain(file: &mut [u8], p: Plain, planes: &Planes) {
    let chroma = p.w / 2;
    let mut at = p.at;
    for group in 0..p.h / 2 {
        file[at..at + 2 * p.w].copy_from_slice(&planes.y[2 * group * p.w..(2 * group + 2) * p.w]);
        at += 2 * p.w;
        file[at..at + chroma].copy_from_slice(&planes.cb[group * chroma..(group + 1) * chroma]);
        at += chroma;
        file[at..at + chroma].copy_from_slice(&planes.cr[group * chroma..(group + 1) * chroma]);
        at += chroma;
    }
}

/// 有花样的三个平面（亮度、Cb、Cr 都跟位置有关，放大与颜色换算出了岔子都看得出来）。
fn patterned(p: Plain) -> Planes {
    let (w, h) = (p.w, p.h);
    let chroma = |f: &dyn Fn(usize, usize) -> usize| -> Vec<u8> {
        (0..h / 2)
            .flat_map(|y| (0..w / 2).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y) as u8)
            .collect()
    };
    Planes {
        w,
        h,
        y: (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| ((x / 3 + y / 2 + ((x ^ y) & 15)) % 256) as u8)
            .collect(),
        cb: chroma(&|x, y| 136 + (x * 5 + y * 3) % 41),
        cr: chroma(&|x, y| 122 + (x * 3 + y * 7) % 31),
    }
}

fn decode_bitmap(data: &[u8]) -> (Bitmap, Option<String>) {
    let mut decoded = decode(data).expect("解得出来");
    assert_eq!(decoded.format, "PCD");
    let note = decoded.note.take();
    (decoded.frames.swap_remove(0).bmp, note)
}

#[test]
fn only_the_complete_levels_are_shown() {
    let mut file = blank_file(0);
    for plain in [BASE_16, BASE_4, BASE] {
        put_plain(&mut file, plain, &patterned(plain));
    }
    // Base 读得全：768×512，没有说明
    let (bmp, note) = decode_bitmap(&file);
    assert_eq!((bmp.w, bmp.h), (768, 512));
    assert_eq!(note, None);
    assert!(bmp.opaque);
    // 后面的字节不够 Base 了：退到 Base/4，并说一声
    let (bmp, note) = decode_bitmap(&file[..BASE.at + BASE.len() - 1]);
    assert_eq!((bmp.w, bmp.h), (384, 256));
    assert!(note.expect("该有说明").contains("384×256"));
    let (bmp, _) = decode_bitmap(&file[..BASE.at]);
    assert_eq!((bmp.w, bmp.h), (384, 256));
    let (bmp, note) = decode_bitmap(&file[..BASE_4.at + BASE_4.len() - 1]);
    assert_eq!((bmp.w, bmp.h), (192, 128));
    assert!(note.expect("该有说明").contains("192×128"));
    let (bmp, _) = decode_bitmap(&file[..BASE_16.at + BASE_16.len()]);
    assert_eq!((bmp.w, bmp.h), (192, 128));
    // 连 Base/16 都读不全
    for len in [ROTATION_AT + 1, BASE_16.at, BASE_16.at + BASE_16.len() - 1] {
        let error = decode(&file[..len]).err().expect("不够");
        assert!(error.reason().contains("截断"), "{len}: {}", error.reason());
    }
    // 连文件头都没读到旋转的字节
    assert!(decode(&file[..ROTATION_AT]).is_err());
    assert!(decode(&file[..SECTOR]).is_err());
}

#[test]
fn a_plain_level_decodes_to_the_expected_pixels() {
    let mut file = blank_file(0);
    let planes = patterned(BASE);
    put_plain(&mut file, BASE, &planes);
    let (bmp, _) = decode_bitmap(&file);
    // 色度放大一次再换算颜色
    let cb = model_up(&planes.cb, 384, 256);
    let cr = model_up(&planes.cr, 384, 256);
    let want: Vec<u32> = (0..768 * 512)
        .map(|i| model_rgb(planes.y[i], cb[i], cr[i]))
        .collect();
    assert_eq!(bmp.px, want);
}

#[test]
fn the_rotation_byte_turns_the_picture_upright() {
    // 亮度从左到右变亮，色度居中：左边暗、右边亮
    let mut planes = patterned(BASE);
    planes.y = (0..512usize)
        .flat_map(|_| (0..768usize).map(|x| (x / 4) as u8))
        .collect();
    planes.cb = vec![156; 384 * 256];
    planes.cr = vec![137; 384 * 256];
    let grey = |bmp: &Bitmap, x: usize, y: usize| bmp.px[y * bmp.w + x] & 0xFF;
    let sample = |rotation: u8| {
        let mut file = blank_file(rotation);
        put_plain(&mut file, BASE, &planes);
        decode_bitmap(&file).0
    };
    let upright = sample(0);
    assert_eq!((upright.w, upright.h), (768, 512));
    assert!(grey(&upright, 10, 256) < 30 && grey(&upright, 757, 256) > 220);
    // 1：逆时针转 90°，原来的右边到了上面
    let ccw = sample(1);
    assert_eq!((ccw.w, ccw.h), (512, 768));
    assert!(grey(&ccw, 256, 10) > 220 && grey(&ccw, 256, 757) < 30);
    // 2：转 180°，左右对调
    let half = sample(2);
    assert_eq!((half.w, half.h), (768, 512));
    assert!(grey(&half, 10, 256) > 220 && grey(&half, 757, 256) < 30);
    // 3：顺时针转 90°，原来的左边到了上面
    let cw = sample(3);
    assert_eq!((cw.w, cw.h), (512, 768));
    assert!(grey(&cw, 256, 10) < 30 && grey(&cw, 256, 757) > 220);
    // 字节里别的位（真实文件里常有）不影响
    assert_eq!(sample(0b0100_1001).px, ccw.px);
    assert_eq!(sample(0b0100_1000).px, upright.px);
}

#[test]
fn an_overview_file_is_refused_with_an_explanation() {
    let mut data = vec![0u8; 0x4000];
    data[..7].copy_from_slice(OVERVIEW_MAGIC);
    assert_eq!(retro::sniff(&data, Some("pcd")), Some(Format::Pcd));
    let error = decode(&data).err().expect("总览文件不是一张照片");
    assert!(error.reason().contains("总览"), "{}", error.reason());
}

#[test]
fn sniffing_needs_the_marker_in_the_second_sector() {
    let file = blank_file(0);
    assert_eq!(retro::sniff(&file, None), Some(Format::Pcd));
    assert_eq!(retro::sniff(&file, Some("pcd")), Some(Format::Pcd));
    // 标记差一个字节也不认
    for shift in [SECTOR - 1, SECTOR + 1, 0] {
        let mut moved = vec![0u8; file.len()];
        moved[shift..shift + MAGIC.len()].copy_from_slice(MAGIC);
        assert_eq!(retro::sniff(&moved, Some("pcd")), None, "移到 {shift}");
    }
    // 同一个扩展名 .pcd 还有 PCL 的点云：文本，开头是 `# .PCD`
    let cloud = b"# .PCD v0.7 - Point Cloud Data file format\nVERSION 0.7\nFIELDS x y z\n";
    assert_eq!(retro::sniff(cloud, Some("pcd")), None);
    // 太短的、全零的不认
    assert_eq!(retro::sniff(&file[..SECTOR + 6], Some("pcd")), None);
    assert_eq!(retro::sniff(&[0u8; 4096], Some("pcd")), None);
    assert!(is_pcd(&file));
    assert!(!is_pcd(&[]));
}

#[test]
fn junk_after_base_is_not_mistaken_for_more_levels() {
    let planes = patterned(BASE);
    let mut file = blank_file(0);
    put_plain(&mut file, BASE, &planes);
    let (plain, _) = decode_bitmap(&file);
    // Base 后面跟着各种东西（零、乱码、像表的东西但没有同步标记）：还是 Base，没有说明
    let mut seed = 7u32;
    for tail in [0usize, 100, 4 * SECTOR, 5 * SECTOR + 17, 40 * SECTOR] {
        for kind in 0..3 {
            let mut data = file.clone();
            data.extend((0..tail).map(|i| match kind {
                0 => 0,
                1 => {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                }
                _ => [7u8, 0, 0, 0, 0][i % 5],
            }));
            let (bmp, note) = decode_bitmap(&data);
            assert_eq!((bmp.w, bmp.h), (768, 512), "尾巴 {tail} 种类 {kind}");
            assert_eq!(note, None, "尾巴 {tail} 种类 {kind}");
            assert_eq!(bmp.px, plain.px);
        }
    }
}

// ---------- 整个金字塔：Base、4Base、16Base ----------

/// 一个文件的各级数据，也是算期望值的依据。
struct Spec {
    base: Planes,
    four: Vec<Line>,
    sixteen: Vec<Line>,
}

/// 稀疏的差值：七个点里约有一个不是 0，各个色面各有各的值。
fn sparse(plane: u32, x: usize, row: usize) -> i8 {
    if (x + 3 * row).is_multiple_of(7) {
        pick(plane, 1 + (x / 7 + row) % 7)
    } else {
        0
    }
}

fn spec() -> Spec {
    Spec {
        base: patterned(BASE),
        four: lines_for(1536, 1024, false, sparse),
        sixteen: lines_for(3072, 2048, true, sparse),
    }
}

/// 拼好的整个文件。
struct Assembled {
    file: Vec<u8>,
    /// 4Base 的数据（起点是 `FOUR_BASE_AT`）。
    four: Built,
    /// 16Base 的数据与它在文件里的起点。
    sixteen: Built,
    sixteen_at: usize,
}

/// 拼出整个文件：4Base 的数据在 Base 后面空 4 个扇区处，16Base 的表在 4Base 数据读完后隔 `gap` 个扇区处。
fn assemble(spec: &Spec, gap: usize, rotation: u8) -> Assembled {
    let mut file = blank_file(rotation);
    put_plain(&mut file, BASE, &spec.base);
    file.resize(FOUR_BASE_AT, 0);
    let four = build(&[0], &spec.four, 1024);
    file.extend(&four.bytes);
    file.resize(file.len() + gap * SECTOR, 0);
    let sixteen_at = file.len();
    let sixteen = build(&[0, 1, 2], &spec.sixteen, 2048);
    file.extend(&sixteen.bytes);
    Assembled {
        file,
        four,
        sixteen,
        sixteen_at,
    }
}

/// 照朴素算法一级一级算出来的最终像素（0xAARRGGBB）。`skip4` 与 `skip16` 说哪些行丢掉不加。
fn model_image(
    spec: &Spec,
    skip4: impl Fn(usize, &Line) -> bool,
    skip16: impl Fn(usize, &Line) -> bool,
) -> Vec<u32> {
    let add = |plane: &mut [u8], width: usize, line: &Line| {
        let (_, row) = place(line);
        for (p, &d) in plane[row * width..(row + 1) * width]
            .iter_mut()
            .zip(&line.deltas)
        {
            *p = (i16::from(*p) + i16::from(d)).clamp(0, 255) as u8;
        }
    };
    let base = &spec.base;
    let mut y = model_up(&base.y, 768, 512);
    let mut cb = model_up(&base.cb, 384, 256);
    let mut cr = model_up(&base.cr, 384, 256);
    let (mut w, mut h) = (1536, 1024);
    for (i, line) in spec.four.iter().enumerate() {
        if !skip4(i, line) {
            add(&mut y, w, line);
        }
    }
    if !spec.sixteen.is_empty() {
        y = model_up(&y, w, h);
        cb = model_up(&cb, w / 2, h / 2);
        cr = model_up(&cr, w / 2, h / 2);
        (w, h) = (3072, 2048);
        for (i, line) in spec.sixteen.iter().enumerate() {
            if skip16(i, line) {
                continue;
            }
            match line.plane {
                0 => add(&mut y, w, line),
                2 => add(&mut cb, w / 2, line),
                _ => add(&mut cr, w / 2, line),
            }
        }
    }
    let cb = model_up(&cb, w / 2, h / 2);
    let cr = model_up(&cr, w / 2, h / 2);
    (0..w * h).map(|i| model_rgb(y[i], cb[i], cr[i])).collect()
}

fn assert_same_pixels(bmp: &Bitmap, want: &[u32]) {
    assert_eq!(bmp.px.len(), want.len());
    let first = bmp.px.iter().zip(want).position(|(a, b)| a != b);
    assert_eq!(first, None, "第一个不同的像素的下标");
}

#[test]
fn a_full_pyramid_decodes_to_the_naive_result() {
    let spec = spec();
    let made = assemble(&spec, GAP_SECTORS, 0);
    let (bmp, note) = decode_bitmap(&made.file);
    assert_eq!(note, None);
    assert_eq!((bmp.w, bmp.h), (3072, 2048));
    assert_same_pixels(&bmp, &model_image(&spec, |_, _| false, |_, _| false));
}

#[test]
fn damage_and_truncation_only_cost_the_rows_they_touch() {
    let mut spec = spec();
    // 4Base：第 100 行读到一半碰上不认得的码，第 7 行少一个点
    spec.four[100].junk = true;
    spec.four[7].deltas.pop();
    // 16Base：亮度第 300 行是坏的，第 200 行的 Cb 多一个点；16Base 的数据在第 700 组行之后被截断
    let junk = spec
        .sixteen
        .iter()
        .position(|l| l.plane == 0 && l.row == 300)
        .expect("有这一行");
    spec.sixteen[junk].junk = true;
    let long = spec
        .sixteen
        .iter()
        .position(|l| l.plane == 2 && l.row == 200)
        .expect("有这一行");
    spec.sixteen[long].deltas.push(pick(2, 1));
    // 16Base 的起点不是常见的 12 个扇区，而是 13 个：要靠搜索找到
    let mut made = assemble(&spec, GAP_SECTORS + 1, 0);
    let cut_line = 4 * 700;
    // 留下第 cut_line 行的同步标记与行头（整个放得下），后面的数据都没有
    made.file
        .truncate(made.sixteen_at + made.sixteen.syncs[cut_line] / 8 + 6);
    let (bmp, note) = decode_bitmap(&made.file);
    assert_eq!((bmp.w, bmp.h), (3072, 2048));
    let note = note.expect("该有说明");
    // 4Base 坏了两行；16Base 坏了两行，加上截断掉的 4 × (1024 − 700) 行
    assert!(note.contains("4Base 的数据不全：2 行读不出来"), "{note}");
    let missing16 = 2 + 4 * (1024 - 700);
    assert!(
        note.contains(&format!("16Base 的数据不全：{missing16} 行读不出来")),
        "{note}"
    );
    let want = model_image(
        &spec,
        |i, _| i == 100 || i == 7,
        |i, _| i == junk || i == long || i >= cut_line,
    );
    assert_same_pixels(&bmp, &want);
}

#[test]
fn the_search_finds_sixteen_base_a_few_sectors_off() {
    // 只放一小段 16Base（前 8 组行），其余靠搜索定位：16Base 的表在 4Base 之后 10、11、12、14 个扇区都找得到
    let mut spec = spec();
    spec.sixteen.truncate(4 * 8);
    let want = model_image(&spec, |_, _| false, |_, _| false);
    for gap in [10, 11, GAP_SECTORS, 14] {
        let made = assemble(&spec, gap, 0);
        let (bmp, note) = decode_bitmap(&made.file);
        assert_eq!((bmp.w, bmp.h), (3072, 2048), "隔 {gap} 个扇区");
        let note = note.expect("缺的行要说明");
        assert!(
            note.contains("16Base 的数据不全：4064 行读不出来"),
            "隔 {gap} 个扇区：{note}"
        );
        assert_same_pixels(&bmp, &want);
    }
}

#[test]
fn four_base_alone_is_shown_when_there_is_no_sixteen_base() {
    let mut spec = spec();
    spec.sixteen.clear();
    let want = model_image(&spec, |_, _| false, |_, _| false);
    let made = assemble(&spec, GAP_SECTORS, 0);
    // 后面有一份没有行的 16Base，或者文件就在 4Base 之后结束，都只显示 4Base
    let ends = [made.file.len(), made.sixteen_at, made.sixteen_at - 1];
    for len in ends {
        let (bmp, note) = decode_bitmap(&made.file[..len]);
        assert_eq!(note, None, "长 {len}");
        assert_eq!((bmp.w, bmp.h), (1536, 1024), "长 {len}");
        assert_same_pixels(&bmp, &want);
    }
}

#[test]
fn a_cut_four_base_stream_keeps_its_rows() {
    let mut spec = spec();
    spec.sixteen.clear();
    let mut made = assemble(&spec, GAP_SECTORS, 0);
    let cut_line = 300;
    made.file
        .truncate(FOUR_BASE_AT + made.four.syncs[cut_line] / 8 + 6);
    let (bmp, note) = decode_bitmap(&made.file);
    assert_eq!((bmp.w, bmp.h), (1536, 1024));
    let note = note.expect("该有说明");
    assert!(
        note.contains(&format!("4Base 的数据不全：{} 行读不出来", 1024 - cut_line)),
        "{note}"
    );
    assert_same_pixels(
        &bmp,
        &model_image(&spec, |i, _| i >= cut_line, |_, _| false),
    );
}

#[test]
fn a_four_base_stream_that_gives_no_rows_leaves_base_alone() {
    // 4Base 的位置上有表、也有同步标记，但每一行都是坏的：不显示放大了的 Base，原样给 Base
    let mut spec = spec();
    spec.sixteen.clear();
    for line in &mut spec.four {
        line.junk = true;
    }
    let made = assemble(&spec, GAP_SECTORS, 0);
    let (bmp, note) = decode_bitmap(&made.file);
    assert_eq!(note, None);
    assert_eq!((bmp.w, bmp.h), (768, 512));
}

// ---------- 乱改也不出事 ----------

#[test]
fn damaged_streams_survive_mutation() {
    // 一份小的 16Base 式的流（三张表、亮度与色度的行）；乱改表、同步标记、行头、码流，只要不 panic、不挂住
    let (w, h) = (48, 16);
    let lines = lines_for(w, h, true, |plane, x, row| pick(plane, x * 5 + row * 3 + 1));
    let built = build(&[0, 1, 2], &lines, h);
    let mut samples = vec![Sample::new("pcd-stream-three.bin", built.bytes)];
    let luma = lines_for(w, h, false, |plane, x, row| pick(plane, x + row));
    samples.push(Sample::new(
        "pcd-stream-luma.bin",
        build(&[0], &luma, h).bytes,
    ));
    let check = |sample: &Sample, data: &[u8]| -> Result<(), String> {
        let tables = if sample.name.contains("three") { 3 } else { 1 };
        if let Some((outcome, planes)) = run(data, 0, w, h, tables, 128) {
            let expected = if tables == 3 { h + h } else { h };
            if outcome.rows > expected {
                return Err(format!(
                    "加了 {} 行，不可能超过 {expected} 行",
                    outcome.rows
                ));
            }
            if planes.iter().any(|p| p.len() > w * h) {
                return Err("平面变大了".into());
            }
        }
        Ok(())
    };
    fuzz::campaign(&samples, &check);
}

#[test]
fn damaged_files_survive_mutation() {
    // 整个文件的各个角落（文件头、三份原样的数据、4Base 的表与流）都被改过，也只能是解出来或报错
    let mut spec = spec();
    spec.sixteen.clear();
    spec.four.truncate(64);
    let made = assemble(&spec, GAP_SECTORS, 0);
    let check = |_: &Sample, data: &[u8]| -> Result<(), String> {
        if let Ok(decoded) = decode(data) {
            let bmp = &decoded.frames[0].bmp;
            if bmp.w * bmp.h != bmp.px.len() {
                return Err("尺寸与像素数对不上".into());
            }
        }
        Ok(())
    };
    fuzz::campaign_thinned(&[Sample::new("pcd-file.pcd", made.file)], 8, &check);
}

// ---------- 真实文件（本地） ----------

/// 本地有真实的 Photo CD 文件时用：`PIKNA_PCD_DIR` 指向放它们的目录，每个 `.pcd` 都要能解出来。
/// 随仓库带不了这些文件（柯达与各个机构的样张），对照的结果见 `docs/usage.md`。
#[test]
#[ignore = "要本地有真实的 Photo CD 文件，用环境变量 PIKNA_PCD_DIR 指向它们所在的目录"]
fn real_photo_cds_decode() {
    let dir = std::env::var("PIKNA_PCD_DIR").expect("没有设置 PIKNA_PCD_DIR");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).expect("读不了目录") {
        let path = entry.expect("目录项").path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .as_deref()
            != Some("pcd")
        {
            continue;
        }
        let data = std::fs::read(&path).expect("读不了文件");
        let decoded = decode(&data).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        let bmp = &decoded.frames[0].bmp;
        eprintln!("{}: {}×{} {:?}", path.display(), bmp.w, bmp.h, decoded.note);
        count += 1;
    }
    assert!(count > 0, "目录里没有 .pcd 文件");
}
