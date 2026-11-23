//! 读文件头用的字节游标，以及两个读小端整数的小函数。

use super::corrupt;

/// 取开头 4 个字节，按小端读成整数（调用的地方保证够长）。
pub(super) fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// 取开头 8 个字节，按小端读成整数（调用的地方保证够长）。
pub(super) fn le64(bytes: &[u8]) -> u64 {
    let mut eight = [0u8; 8];
    eight.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(eight)
}

/// 文件头的字节游标：读不出来（越界）一律算数据损坏。
pub(super) struct Bytes<'a> {
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub(super) fn rest(&self) -> &'a [u8] {
        self.data
    }

    pub(super) fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.data.len() {
            return Err(corrupt());
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(head)
    }

    pub(super) fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn u32(&mut self) -> Result<u32, String> {
        Ok(le32(self.take(4)?))
    }

    /// 7z 的变长整数：第一个字节里从最高位起连续的 1，有几个后面就跟几个字节；
    /// 第一个字节剩下的低位是结果的最高部分，后面的字节由低到高排列。
    pub(super) fn number(&mut self) -> Result<u64, String> {
        let first = self.u8()?;
        let mut mask = 0x80u8;
        let mut value = 0u64;
        for i in 0..8 {
            if first & mask == 0 {
                return Ok(value | u64::from(first & (mask - 1)) << (8 * i));
            }
            value |= u64::from(self.u8()?) << (8 * i);
            mask >>= 1;
        }
        Ok(value)
    }

    /// 一个“个数”：后面每个元素至少占一个字节，所以不会比剩下的字节还多。
    pub(super) fn count(&mut self) -> Result<usize, String> {
        usize::try_from(self.number()?)
            .ok()
            .filter(|&n| n <= self.data.len())
            .ok_or_else(corrupt)
    }

    /// 一个小于 `below` 的编号。
    pub(super) fn index(&mut self, below: usize) -> Result<usize, String> {
        usize::try_from(self.number()?)
            .ok()
            .filter(|&i| i < below)
            .ok_or_else(corrupt)
    }

    /// 带长度的属性：不认的整个跳过去。
    pub(super) fn skip_property(&mut self) -> Result<(), String> {
        let len = self.count()?;
        self.take(len).map(|_| ())
    }

    /// 位向量：高位在前，`n` 位占 ⌈n/8⌉ 个字节。
    pub(super) fn bits(&mut self, n: usize) -> Result<Vec<bool>, String> {
        let bytes = self.take(n.div_ceil(8))?;
        Ok((0..n)
            .map(|i| bytes[i / 8] & (0x80 >> (i % 8)) != 0)
            .collect())
    }

    /// “全都有”的标志字节；不是全都有的话，后面跟一个位向量说哪些有。
    pub(super) fn defined(&mut self, n: usize) -> Result<Vec<bool>, String> {
        if self.u8()? != 0 {
            Ok(vec![true; n])
        } else {
            self.bits(n)
        }
    }

    /// 一串可能缺的 CRC32。
    pub(super) fn digests(&mut self, n: usize) -> Result<Vec<Option<u32>>, String> {
        let defined = self.defined(n)?;
        defined
            .into_iter()
            .map(|has| if has { self.u32().map(Some) } else { Ok(None) })
            .collect()
    }
}
