//! 只够从一张表里读出几行的 SQLite 读取器：Clip Studio Paint 的 `.clip` 把画布预览（PNG）放在内嵌的
//! SQLite 数据库里，没有它就读不到。不执行 SQL，不碰索引、日志（WAL）与加密，只认 UTF-8 编码的库；
//! 文件格式见 <https://www.sqlite.org/fileformat2.html>。
//!
//! 数据库按不可信的数据对待：页号、偏移、长度都先核对再用；遍历 b 树有页数与层数的限制，环与自引用不会死循环；
//! 一行的内容超过 [`MAX_PAYLOAD`] 就跳过这一行，声明的长度不会变成一次性的内存预留。

use crate::i18n::tr;
use std::borrow::Cow;

const MAGIC: &[u8; 16] = b"SQLite format 3\0";
/// 一行的内容（含溢出页里的）至多这么多字节；再大的行不要。预览 PNG 远小于它。
const MAX_PAYLOAD: usize = 64 << 20;
/// 一次遍历里，溢出页链拼出来的字节总共至多这么多：行再大也是有限的，但一份恶意的库可以让成千上万行
/// 都指着同一条很长的链，每行都拷一遍。
const MAX_ASSEMBLED: usize = 256 << 20;
/// 页头的长度：叶子页 8 字节，内部页 12 字节（多一个最右子页的页号）。
const LEAF_HEADER: usize = 8;
/// 内部页的页头里，最右子页的页号在这个偏移（4 字节）。
const RIGHT_CHILD_AT: usize = 8;
const INTERIOR_HEADER: usize = 12;
/// b 树至多这么深；真实的库不过三五层。
const MAX_DEPTH: usize = 24;
/// 一行至多这么多列（SQLite 自己的默认上限是 2000）。
const MAX_COLUMNS: usize = 2048;

/// 表里一列的值。
#[derive(Debug, PartialEq)]
pub(super) enum Value<'a> {
    Null,
    Int(i64),
    Text(&'a [u8]),
    Blob(&'a [u8]),
    /// 浮点数：用不上。
    Other,
}

pub(super) struct Database<'a> {
    data: &'a [u8],
    page_size: usize,
    /// 每页能用的字节数：页大小减去页尾保留的。
    usable: usize,
    /// 数据一共有几整页。
    pages: usize,
    /// 一次遍历里溢出页拼出的字节总量的上限。
    assembled_limit: usize,
}

fn corrupt() -> String {
    tr("数据库已损坏").into()
}

fn incomplete() -> String {
    tr("数据库不完整").into()
}

/// SQLite 的变长整数（1 到 9 字节，大端，前 8 字节每个只用低 7 位）。返回（值，用了几字节）。
fn varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (i, &byte) in bytes.iter().take(9).enumerate() {
        if i == 8 {
            return Some((value << 8 | u64::from(byte), 9));
        }
        value = value << 7 | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

fn be_u16(bytes: &[u8], at: usize) -> Option<usize> {
    let pair: [u8; 2] = bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(usize::from(u16::from_be_bytes(pair)))
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let quad: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(quad))
}

/// 1 到 8 字节的大端有符号整数。
fn be_signed(bytes: &[u8]) -> i64 {
    let mut value = if bytes.first().is_some_and(|b| b & 0x80 != 0) {
        -1
    } else {
        0
    };
    for &byte in bytes {
        value = value << 8 | i64::from(byte);
    }
    value
}

/// 一行的内容拆成各列。格式：头长度（变长整数，含它自己）、每列的类型码（变长整数），然后各列的数据。
fn columns(payload: &[u8]) -> Option<Vec<Value<'_>>> {
    let (header_len, used) = varint(payload)?;
    let header = payload.get(used..usize::try_from(header_len).ok()?)?;
    let mut body = payload.get(usize::try_from(header_len).ok()?..)?;
    let mut values = Vec::new();
    let mut at = 0;
    while at < header.len() {
        let (serial, used) = varint(&header[at..])?;
        at += used;
        if values.len() >= MAX_COLUMNS {
            return None;
        }
        let size = match serial {
            0 | 8 | 9 => 0,
            1..=4 => serial as usize,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => return None,
            n => usize::try_from((n - 12) / 2).ok()?,
        };
        let bytes = body.get(..size)?;
        body = &body[size..];
        values.push(match serial {
            0 => Value::Null,
            1..=6 => Value::Int(be_signed(bytes)),
            7 => Value::Other,
            8 => Value::Int(0),
            9 => Value::Int(1),
            n if n % 2 == 0 => Value::Blob(bytes),
            _ => Value::Text(bytes),
        });
    }
    Some(values)
}

impl<'a> Database<'a> {
    pub(super) fn open(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 100 || !data.starts_with(MAGIC) {
            return Err(tr("不是 SQLite 数据库").into());
        }
        // 页大小：2 的幂，512 到 32768；写成 1 的是 65536
        let page_size = match be_u16(data, 16) {
            Some(1) => 65536,
            Some(n) if (512..=32768).contains(&n) && n.is_power_of_two() => n,
            _ => return Err(corrupt()),
        };
        let reserved = usize::from(data[20]);
        let usable = page_size
            .checked_sub(reserved)
            .filter(|&n| n >= 480)
            .ok_or_else(corrupt)?;
        // 文本编码：0（没写）或 1 是 UTF-8，2、3 是 UTF-16
        if be_u32(data, 56).is_none_or(|encoding| encoding > 1) {
            return Err(tr("数据库的文本不是 UTF-8 编码，不支持").into());
        }
        let pages = data.len() / page_size;
        if pages == 0 {
            return Err(incomplete());
        }
        Ok(Self {
            data,
            page_size,
            usable,
            pages,
            assembled_limit: MAX_ASSEMBLED,
        })
    }

    /// 第 `number` 页（从 1 数起）。
    fn page(&self, number: u32) -> Option<&'a [u8]> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        if index >= self.pages {
            return None;
        }
        self.data
            .get(index * self.page_size..(index + 1) * self.page_size)
    }

    /// 表 `name` 的根页号。没有这张表是 `Ok(None)`。
    pub(super) fn table_root(&self, name: &str) -> Result<Option<u32>, String> {
        let mut found = None;
        // 第 1 页是 sqlite_master 的根：每行是（类型，名字，所属的表，根页号，建表语句）
        self.each_row(1, |row| {
            if let [Value::Text(kind), Value::Text(entry), _, Value::Int(root), ..] = row {
                if *kind == b"table" && entry.eq_ignore_ascii_case(name.as_bytes()) {
                    found = u32::try_from(*root).ok();
                    return true;
                }
            }
            false
        })?;
        Ok(found)
    }

    /// 本页的这一格在页内的偏移：第 `i` 个单元指针，指针数组从 `pointers` 起、共 `cells` 个。
    /// 单元在页头与指针数组之后。
    fn cell_at(page: &[u8], pointers: usize, cells: usize, i: usize) -> Option<usize> {
        let at = be_u16(page, pointers.checked_add(i.checked_mul(2)?)?)?;
        (at >= pointers.checked_add(cells.checked_mul(2)?)?).then_some(at)
    }

    /// 以 `root` 为根的表（rowid 表）的每一行，从左到右；`visit` 返回 `true` 就不再往下读。
    pub(super) fn each_row(
        &self,
        root: u32,
        mut visit: impl FnMut(&[Value<'_>]) -> bool,
    ) -> Result<(), String> {
        let mut stack = vec![(root, 0usize)];
        let mut visited = 0usize;
        let mut assembled = 0usize;
        while let Some((number, depth)) = stack.pop() {
            // 好好的树里每页只会到一次；多了就是有环
            visited += 1;
            if visited > self.pages || depth > MAX_DEPTH {
                return Err(corrupt());
            }
            let page = self.page(number).ok_or_else(incomplete)?;
            // 第 1 页开头还有 100 字节的文件头
            let base = if number == 1 { 100 } else { 0 };
            let kind = *page.get(base).ok_or_else(corrupt)?;
            let cells = be_u16(page, base + 3).ok_or_else(corrupt)?;
            match kind {
                // 内部页：每格是（左子页号，键）；最右的子页号在页头里
                0x05 => {
                    // 好好的树里，等着读的页各不相同，总数不会比整个库的页数多；一页上有成千个子页号的恶意文件
                    // 不能把栈撑到几个 GB
                    if stack.len() + cells + 1 > self.pages
                        || base + INTERIOR_HEADER + cells * 2 > page.len()
                    {
                        return Err(corrupt());
                    }
                    let right = be_u32(page, base + RIGHT_CHILD_AT).ok_or_else(corrupt)?;
                    stack.push((right, depth + 1));
                    for i in (0..cells).rev() {
                        let cell = Self::cell_at(page, base + INTERIOR_HEADER, cells, i)
                            .ok_or_else(corrupt)?;
                        let child = be_u32(page, cell).ok_or_else(corrupt)?;
                        stack.push((child, depth + 1));
                    }
                }
                // 叶子页：每格是（内容长度，rowid，内容，溢出页号）
                0x0D => {
                    if base + LEAF_HEADER + cells * 2 > page.len() {
                        return Err(corrupt());
                    }
                    for i in 0..cells {
                        let cell = Self::cell_at(page, base + LEAF_HEADER, cells, i)
                            .ok_or_else(corrupt)?;
                        let cell = page.get(cell..).ok_or_else(corrupt)?;
                        let Some(payload) = self.payload(cell, &mut assembled)? else {
                            continue;
                        };
                        if let Some(values) = columns(&payload) {
                            if visit(&values) {
                                return Ok(());
                            }
                        }
                    }
                }
                _ => return Err(tr("不是表的 b 树页，数据库已损坏").into()),
            }
        }
        Ok(())
    }

    /// 叶子格里的内容：页里放得下的部分，加上溢出页链上的其余。太大的行是 `None`。
    fn payload<'p>(
        &self,
        cell: &'p [u8],
        assembled: &mut usize,
    ) -> Result<Option<Cow<'p, [u8]>>, String> {
        let (total, first) = varint(cell).ok_or_else(corrupt)?;
        let (_rowid, second) = varint(&cell[first..]).ok_or_else(corrupt)?;
        let start = first + second;
        let Some(total) = usize::try_from(total).ok().filter(|&n| n <= MAX_PAYLOAD) else {
            return Ok(None);
        };
        let local = self.local_size(total);
        let here = cell.get(start..start + local).ok_or_else(corrupt)?;
        if local == total {
            return Ok(Some(Cow::Borrowed(here)));
        }
        *assembled = assembled.saturating_add(total - local);
        if *assembled > self.assembled_limit {
            return Err(tr("数据库已损坏（溢出页里的内容太多）").into());
        }
        let mut next = be_u32(cell, start + local).ok_or_else(corrupt)?;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(here);
        let mut left = total - local;
        let mut hops = 0;
        while left > 0 {
            hops += 1;
            if hops > self.pages || next == 0 {
                return Err(corrupt());
            }
            let page = self.page(next).ok_or_else(incomplete)?;
            let take = left.min(self.usable - 4);
            bytes.extend_from_slice(page.get(4..4 + take).ok_or_else(corrupt)?);
            left -= take;
            next = be_u32(page, 0).ok_or_else(corrupt)?;
        }
        Ok(Some(Cow::Owned(bytes)))
    }

    /// 内容长 `total` 字节时，有多少放在 b 树页里（其余在溢出页）。规则见文件格式文档的“B-tree Pages”一节。
    fn local_size(&self, total: usize) -> usize {
        let max = self.usable - 35;
        if total <= max {
            return total;
        }
        let min = (self.usable - 12) * 32 / 255 - 23;
        let with_overflow = min + (total - min) % (self.usable - 4);
        if with_overflow <= max {
            with_overflow
        } else {
            min
        }
    }
}

#[cfg(test)]
mod tests;
