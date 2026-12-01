//! 熵编码数据的按位读写。JPEG 的熵编码段里，字节 0xFF 之后必须跟 0x00（字节填充）；
//! 跟别的值就是标记，数据到此为止。

use super::{Error, Result};
use crate::i18n::tr;

/// 按位读熵编码数据。读到标记（或文件末尾）就不再前进，之后补出来的是零，
/// 并且记着补了多少；真读到补出来的位，说明数据在这里提前结束了。
pub struct BitReader<'a> {
    data: &'a [u8],
    /// 下一个还没拿进缓冲的字节。
    pos: usize,
    /// 缓冲，有效位靠右放。
    acc: u64,
    /// 缓冲里的有效位数（含补出来的零）。
    n: u32,
    /// 缓冲里补出来的零有几位（它们排在最低位，最后才会被读到）。
    fed: u32,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            acc: 0,
            n: 0,
            fed: 0,
        }
    }

    /// 缓冲补到 56 位以上。
    fn fill(&mut self) {
        while self.n <= 56 {
            let byte = match self.data.get(self.pos) {
                Some(&0xFF) => match self.data.get(self.pos + 1) {
                    Some(&0) => {
                        self.pos += 2;
                        Some(0xFF)
                    }
                    // 标记，或文件末尾孤零零的 0xFF
                    _ => None,
                },
                Some(&b) => {
                    self.pos += 1;
                    Some(b)
                }
                None => None,
            };
            match byte {
                Some(b) => self.acc = (self.acc << 8) | u64::from(b),
                None => {
                    self.acc <<= 8;
                    self.fed += 8;
                }
            }
            self.n += 8;
        }
    }

    fn overrun() -> Error {
        Error::corrupt(tr("图像数据提前结束"))
    }

    /// 读 `k`（0..=16）位。
    pub fn bits(&mut self, k: u32) -> Result<u32> {
        debug_assert!(k <= 16);
        if k == 0 {
            return Ok(0);
        }
        if self.n < k {
            self.fill();
        }
        self.n -= k;
        if self.n < self.fed {
            return Err(Self::overrun());
        }
        Ok(((self.acc >> self.n) & ((1u64 << k) - 1)) as u32)
    }

    pub fn bit(&mut self) -> Result<bool> {
        Ok(self.bits(1)? != 0)
    }

    /// 预看接下来 16 位（不消耗；数据不足的部分是零）。
    pub fn peek16(&mut self) -> u32 {
        if self.n < 16 {
            self.fill();
        }
        ((self.acc >> (self.n - 16)) & 0xFFFF) as u32
    }

    /// 丢掉 `k` 位（先 `peek16` 过的）。
    pub fn skip(&mut self, k: u32) -> Result<()> {
        debug_assert!(k <= self.n);
        self.n -= k;
        if self.n < self.fed {
            return Err(Self::overrun());
        }
        Ok(())
    }

    /// 到了重启点：丢掉缓冲里剩下的位（编码方用 1 补齐到字节边界），
    /// 读走 `RST<index % 8>` 标记，位流从头开始。
    pub fn restart(&mut self, index: usize) -> Result<()> {
        self.acc = 0;
        self.n = 0;
        self.fed = 0;
        let mut at = self.pos;
        // 标记前允许有若干填充用的 0xFF
        while self.data.get(at) == Some(&0xFF) && self.data.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let want = 0xD0 + (index % 8) as u8;
        if self.data.get(at) == Some(&0xFF) && self.data.get(at + 1) == Some(&want) {
            self.pos = at + 2;
            Ok(())
        } else {
            Err(Error::corrupt(tr("缺少重启标记")))
        }
    }

    /// 一段扫描读完之后，下一段数据（标记）该从哪里开始找。
    pub fn position(&self) -> usize {
        self.pos
    }
}

/// 按位写熵编码数据，自动做 0xFF 后补 0x00 的字节填充。
#[derive(Default)]
pub struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 写 `len`（0..=16）位的 `code`（高位在前）。
    pub fn put(&mut self, code: u32, len: u32) {
        debug_assert!(len <= 16 && u64::from(code) < (1u64 << len));
        self.acc = (self.acc << len) | u64::from(code);
        self.n += len;
        while self.n >= 8 {
            self.n -= 8;
            let byte = (self.acc >> self.n) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0);
            }
        }
    }

    /// 用 1 把最后一个字节补齐。
    pub fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            let pad = 8 - self.n;
            self.put((1 << pad) - 1, pad);
        }
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back_bits_with_byte_stuffing() {
        let mut w = BitWriter::new();
        let items: Vec<(u32, u32)> = vec![
            (0b1, 1),
            (0xFF, 8),
            (0x1FF, 9),
            (0, 3),
            (0xABCD, 16),
            (5, 3),
        ];
        for &(code, len) in &items {
            w.put(code, len);
        }
        let bytes = w.finish();
        // 里面确实出现了 0xFF，后面一定紧跟 0x00
        for pair in bytes.windows(2) {
            if pair[0] == 0xFF {
                assert_eq!(pair[1], 0);
            }
        }
        let mut r = BitReader::new(&bytes, 0);
        for &(code, len) in &items {
            assert_eq!(r.bits(len).unwrap(), code, "{len} 位");
        }
    }

    #[test]
    fn padding_is_made_of_ones() {
        let mut w = BitWriter::new();
        w.put(0b101, 3);
        assert_eq!(w.finish(), vec![0b1011_1111]);
        assert_eq!(BitWriter::new().finish(), Vec::<u8>::new());
    }

    #[test]
    fn reading_past_the_end_is_an_error_not_a_panic() {
        let data = [0xA5u8, 0x5A];
        let mut r = BitReader::new(&data, 0);
        assert_eq!(r.bits(16).unwrap(), 0xA55A);
        assert!(r.bits(1).is_err());
    }

    #[test]
    fn a_marker_ends_the_data() {
        let data = [0xF0u8, 0xFF, 0xD9, 0x12];
        let mut r = BitReader::new(&data, 0);
        assert_eq!(r.bits(8).unwrap(), 0xF0);
        assert!(r.bits(1).is_err(), "标记之后没有数据");
        let mut r = BitReader::new(&data, 0);
        assert_eq!(r.bits(8).unwrap(), 0xF0);
        assert_eq!(r.position(), 1, "没有越过标记");
    }

    #[test]
    fn peeking_does_not_consume_and_pads_with_zeros() {
        let data = [0b1100_0000u8];
        let mut r = BitReader::new(&data, 0);
        assert_eq!(r.peek16(), 0b1100_0000_0000_0000);
        assert_eq!(r.peek16(), 0b1100_0000_0000_0000);
        r.skip(2).unwrap();
        assert_eq!(r.bits(6).unwrap(), 0);
        assert!(r.skip(1).is_err());
    }

    #[test]
    fn restart_markers_reset_the_bit_position() {
        // 第一段 0b101 + 1 补齐，RST0；第二段 0b01 + 1 补齐，RST1
        let data = [
            0b1011_1111u8,
            0xFF,
            0xD0,
            0b0111_1111,
            0xFF,
            0xD1,
            0xFF,
            0xD9,
        ];
        let mut r = BitReader::new(&data, 0);
        assert_eq!(r.bits(3).unwrap(), 0b101);
        r.restart(0).unwrap();
        assert_eq!(r.bits(2).unwrap(), 0b01);
        r.restart(1).unwrap();
        assert_eq!(r.position(), 6);
        // 编号不对就是错
        let mut r = BitReader::new(&data, 0);
        assert_eq!(r.bits(3).unwrap(), 0b101);
        assert!(r.restart(1).is_err());
    }

    #[test]
    fn restart_markers_tolerate_fill_bytes() {
        let data = [0xFFu8, 0xFF, 0xFF, 0xD3, 0x80];
        let mut r = BitReader::new(&data, 0);
        r.restart(3).unwrap();
        assert_eq!(r.bits(1).unwrap(), 1);
    }
}
