//! 霍夫曼表：DHT 里存的原始形式、解码用的查找表、编码用的码表，
//! 以及按符号出现次数生成最短码表（做法同 IJG libjpeg 的 `jpeg_gen_optimal_table`）。

use super::bits::{BitReader, BitWriter};
use super::{Error, Result};
use crate::i18n::tr;

/// DHT 段里的一张表：长度为 1..=16 的码各有几个，以及按码长排好的符号。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Table {
    pub counts: [u8; 16],
    pub symbols: Vec<u8>,
}

impl Table {
    /// 检查并收下一张表：符号个数要对得上，码空间不能超额（也不许用全 1 的码）。
    pub fn new(counts: [u8; 16], symbols: &[u8]) -> Result<Table> {
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if total != symbols.len() || total > 256 {
            return Err(Error::corrupt(tr("霍夫曼表的符号个数不对")));
        }
        let mut code = 0u32;
        for (i, &c) in counts.iter().enumerate() {
            code += u32::from(c);
            if code >= 1 << (i + 1) && c > 0 {
                return Err(Error::corrupt(tr("霍夫曼表的码空间超额")));
            }
            code <<= 1;
        }
        Ok(Table {
            counts,
            symbols: symbols.to_vec(),
        })
    }
}

/// 解码用：9 位以内的短码直接查表，更长的按码长逐位比较。
pub struct Decoder {
    /// 以接下来 9 位为下标：`码长 << 8 | 符号`，0 表示不是短码。
    fast: [u16; 512],
    /// 每种码长的最大码值（没有这种码长就是 -1），下标 1..=16。
    max_code: [i32; 17],
    /// 每种码长的第一个码值，下标 1..=16。
    min_code: [i32; 17],
    /// 每种码长的第一个符号在 `symbols` 里的位置，下标 1..=16。
    first: [usize; 17],
    symbols: Vec<u8>,
}

impl Decoder {
    pub fn new(table: &Table) -> Decoder {
        let mut d = Decoder {
            fast: [0; 512],
            max_code: [-1; 17],
            min_code: [0; 17],
            first: [0; 17],
            symbols: table.symbols.clone(),
        };
        let mut code = 0u32;
        let mut k = 0usize;
        for len in 1..=16usize {
            let n = usize::from(table.counts[len - 1]);
            d.first[len] = k;
            d.min_code[len] = code as i32;
            if len <= 9 {
                for i in 0..n {
                    let symbol = u16::from(table.symbols[k + i]);
                    let base = (code as usize + i) << (9 - len);
                    for slot in &mut d.fast[base..base + (1 << (9 - len))] {
                        *slot = ((len as u16) << 8) | symbol;
                    }
                }
            }
            code += n as u32;
            k += n;
            if n > 0 {
                d.max_code[len] = code as i32 - 1;
            }
            code <<= 1;
        }
        d
    }

    pub fn decode(&self, reader: &mut BitReader) -> Result<u8> {
        let window = reader.peek16();
        let hit = self.fast[(window >> 7) as usize];
        if hit != 0 {
            reader.skip(u32::from(hit >> 8))?;
            return Ok(hit as u8);
        }
        for len in 10..=16usize {
            let code = (window >> (16 - len)) as i32;
            if code <= self.max_code[len] {
                reader.skip(len as u32)?;
                let at = self.first[len] + (code - self.min_code[len]) as usize;
                return self
                    .symbols
                    .get(at)
                    .copied()
                    .ok_or_else(|| Error::corrupt(tr("霍夫曼码无效")));
            }
        }
        Err(Error::corrupt(tr("霍夫曼码无效")))
    }
}

/// 编码用：每个符号对应的码与码长。
pub struct Encoder {
    code: [u16; 256],
    size: [u8; 256],
}

impl Encoder {
    pub fn new(table: &Table) -> Encoder {
        let mut e = Encoder {
            code: [0; 256],
            size: [0; 256],
        };
        let mut code = 0u32;
        let mut k = 0usize;
        for len in 1..=16usize {
            for _ in 0..table.counts[len - 1] {
                let symbol = usize::from(table.symbols[k]);
                e.code[symbol] = code as u16;
                e.size[symbol] = len as u8;
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        e
    }

    pub fn put(&self, out: &mut BitWriter, symbol: u8) {
        let size = self.size[usize::from(symbol)];
        debug_assert!(size > 0, "符号 {symbol} 不在表里");
        out.put(u32::from(self.code[usize::from(symbol)]), u32::from(size));
    }
}

/// 码长最长允许多少位（JPEG 只许 16，先放宽到 32 做霍夫曼合并，再按规范压回 16）。
const LONGEST: usize = 32;

/// 霍夫曼合并：每个符号（含占位的 256）的码长。
fn code_sizes(freq: &[u64; 257]) -> [usize; 257] {
    let mut freq = *freq;
    let mut size = [0usize; 257];
    let mut chain = [usize::MAX; 257];
    loop {
        // 次数最小的两棵树，次数相同时取符号大的
        let pick = |skip: usize| {
            let mut found = usize::MAX;
            let mut least = u64::MAX;
            for (i, &f) in freq.iter().enumerate() {
                if f > 0 && f <= least && i != skip {
                    least = f;
                    found = i;
                }
            }
            found
        };
        let mut c1 = pick(usize::MAX);
        let mut c2 = pick(c1);
        if c2 == usize::MAX {
            return size;
        }
        freq[c1] += freq[c2];
        freq[c2] = 0;
        // c1 那一枝上的符号都深一层，并把 c2 那一枝接到它后面
        size[c1] += 1;
        while chain[c1] != usize::MAX {
            c1 = chain[c1];
            size[c1] += 1;
        }
        chain[c1] = c2;
        size[c2] += 1;
        while chain[c2] != usize::MAX {
            c2 = chain[c2];
            size[c2] += 1;
        }
    }
}

/// 按各符号出现的次数生成码总长最短、且码长不超过 16 的表。
/// 末位（256）是占位符号，保证没有哪个码是全 1（JPEG 不允许）。
pub fn optimal(freq: &[u64; 257]) -> Table {
    let mut freq = *freq;
    freq[256] = 1;
    let size = loop {
        let size = code_sizes(&freq);
        if size.iter().all(|&s| s <= LONGEST) {
            break size;
        }
        // 次数悬殊到连 32 位都装不下：压平一些再来（实际几乎不会发生）
        for f in freq.iter_mut().filter(|f| **f > 0) {
            *f = (*f >> 1) | 1;
        }
    };

    let mut bits = [0usize; LONGEST + 1];
    for &s in size.iter().filter(|&&s| s > 0) {
        bits[s] += 1;
    }
    // 码长超过 16 的，两个两个往上并，直到都不超过 16
    for i in (17..=LONGEST).rev() {
        while bits[i] > 0 {
            let mut j = i - 2;
            while bits[j] == 0 {
                j -= 1;
            }
            bits[i] -= 2;
            bits[i - 1] += 1;
            bits[j + 1] += 2;
            bits[j] -= 1;
        }
    }
    // 去掉占位符号占的那一个名额（在最长的码长里）
    let Some(longest) = (1..=16).rev().find(|&i| bits[i] > 0) else {
        // 一个符号都没用过：给个凑数的表，反正不会写进文件
        let mut counts = [0u8; 16];
        counts[0] = 1;
        return Table {
            counts,
            symbols: vec![0],
        };
    };
    bits[longest] -= 1;

    let mut counts = [0u8; 16];
    for (len, count) in counts.iter_mut().enumerate() {
        *count = bits[len + 1] as u8;
    }
    // 符号按原来的码长排，同样码长的按符号值排
    let mut symbols = Vec::new();
    for len in 1..=LONGEST {
        for (symbol, &s) in size.iter().enumerate().take(256) {
            if s == len {
                symbols.push(symbol as u8);
            }
        }
    }
    debug_assert_eq!(
        symbols.len(),
        counts.iter().map(|&c| usize::from(c)).sum::<usize>()
    );
    Table { counts, symbols }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn kraft_sum(table: &Table) -> f64 {
        table
            .counts
            .iter()
            .enumerate()
            .map(|(i, &c)| f64::from(c) * 0.5f64.powi(i as i32 + 1))
            .sum()
    }

    fn lengths(table: &Table) -> Vec<(u8, usize)> {
        let mut out = Vec::new();
        let mut k = 0;
        for (i, &c) in table.counts.iter().enumerate() {
            for _ in 0..c {
                out.push((table.symbols[k], i + 1));
                k += 1;
            }
        }
        out
    }

    fn freq_of(items: &[(u8, u64)]) -> [u64; 257] {
        let mut f = [0u64; 257];
        for &(s, n) in items {
            f[usize::from(s)] = n;
        }
        f
    }

    #[test]
    fn frequent_symbols_get_short_codes_and_the_code_is_complete_enough() {
        let table = optimal(&freq_of(&[(1, 1000), (2, 100), (3, 10), (4, 1)]));
        let len: std::collections::HashMap<u8, usize> = lengths(&table).into_iter().collect();
        assert!(len[&1] <= len[&2] && len[&2] <= len[&3] && len[&3] <= len[&4]);
        let k = kraft_sum(&table);
        assert!(k < 1.0, "全 1 的码被留空了：{k}");
        assert!(k > 0.5);
    }

    #[test]
    fn a_single_symbol_still_gets_a_valid_one_bit_code() {
        let table = optimal(&freq_of(&[(42, 7)]));
        assert_eq!(lengths(&table), vec![(42, 1)]);
        assert!(Table::new(table.counts, &table.symbols).is_ok());
    }

    #[test]
    fn an_unused_table_is_still_well_formed() {
        let table = optimal(&[0u64; 257]);
        assert!(Table::new(table.counts, &table.symbols).is_ok());
    }

    #[test]
    fn code_lengths_never_exceed_sixteen_even_for_skewed_counts() {
        // 斐波那契式的次数会让纯霍夫曼码长疯长到 30 多位
        let mut items = Vec::new();
        let (mut a, mut b) = (1u64, 1u64);
        for s in 0..40u8 {
            items.push((s, a));
            let next = a + b;
            a = b;
            b = next;
        }
        let table = optimal(&freq_of(&items));
        assert!(lengths(&table).iter().all(|&(_, l)| l <= 16));
        assert_eq!(table.symbols.len(), 40);
        assert!(kraft_sum(&table) < 1.0);
        Table::new(table.counts, &table.symbols).expect("合法");
    }

    #[test]
    fn all_two_hundred_fifty_six_symbols_fit() {
        let items: Vec<(u8, u64)> = (0..=255u8).map(|s| (s, u64::from(s) + 1)).collect();
        let table = optimal(&freq_of(&items));
        assert_eq!(table.symbols.len(), 256);
        let mut seen = table.symbols.clone();
        seen.sort_unstable();
        assert_eq!(seen, (0..=255u8).collect::<Vec<_>>());
        Table::new(table.counts, &table.symbols).expect("合法");
    }

    #[test]
    fn encoder_and_decoder_agree_on_every_symbol() {
        let items: Vec<(u8, u64)> = (0..200u8)
            .map(|s| (s, 1 + u64::from(s % 17) * 50))
            .collect();
        let table = optimal(&freq_of(&items));
        let encoder = Encoder::new(&table);
        let decoder = Decoder::new(&table);
        let stream: Vec<u8> = (0..2000usize).map(|i| ((i * 7919) % 200) as u8).collect();
        let mut w = BitWriter::new();
        for &s in &stream {
            encoder.put(&mut w, s);
        }
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes, 0);
        for &s in &stream {
            assert_eq!(decoder.decode(&mut r).unwrap(), s);
        }
    }

    #[test]
    fn long_codes_decode_through_the_slow_path() {
        // 逼出长度超过 9 位的码
        let mut items = Vec::new();
        for s in 0..30u8 {
            items.push((s, 1u64 << (s / 2)));
        }
        let table = optimal(&freq_of(&items));
        assert!(lengths(&table).iter().any(|&(_, l)| l > 9));
        let encoder = Encoder::new(&table);
        let decoder = Decoder::new(&table);
        let mut w = BitWriter::new();
        for s in 0..30u8 {
            encoder.put(&mut w, s);
        }
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes, 0);
        for s in 0..30u8 {
            assert_eq!(decoder.decode(&mut r).unwrap(), s);
        }
    }

    #[test]
    fn malformed_tables_are_rejected() {
        // 符号个数对不上
        let mut counts = [0u8; 16];
        counts[1] = 3;
        assert!(Table::new(counts, &[1, 2]).is_err());
        // 两位的码只有 4 个，要 5 个就超额
        counts[1] = 5;
        assert!(Table::new(counts, &[1, 2, 3, 4, 5]).is_err());
        // 两位的码 4 个会用掉全 1 的码，JPEG 不允许
        counts[1] = 4;
        assert!(Table::new(counts, &[1, 2, 3, 4]).is_err());
        counts[1] = 3;
        assert!(Table::new(counts, &[1, 2, 3]).is_ok());
    }

    #[test]
    fn an_unassigned_code_is_an_error_not_garbage() {
        // 只有 00、01、10 三个码，读到 11 就没有对应的符号
        let mut counts = [0u8; 16];
        counts[1] = 3;
        let table = Table::new(counts, &[10, 20, 30]).unwrap();
        let decoder = Decoder::new(&table);
        let data = [0b1100_0000u8];
        let mut r = BitReader::new(&data, 0);
        assert!(decoder.decode(&mut r).is_err());
    }
}
