//! 按 XCF 的规矩读数据：一律大端；“指针”在 XCF 11 之前是 4 字节，之后是 8 字节。

use crate::codec::Error;
use crate::i18n::tr;

/// 带上格式名的解码错误。
pub(super) fn bad(why: impl std::fmt::Display) -> Error {
    Error::Failed(format!("XCF: {why}"))
}

pub(super) type Res<T> = Result<T, Error>;

/// 在一段数据上往前读；读不够就是文件被截断了。
#[derive(Clone)]
pub(super) struct Reader<'a> {
    data: &'a [u8],
    pub pos: usize,
    /// 指针占 8 字节（XCF 11 起）。
    wide: bool,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8], pos: usize, wide: bool) -> Self {
        Self { data, pos, wide }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// 指针占几个字节。
    pub fn offset_size(&self) -> usize {
        if self.wide {
            8
        } else {
            4
        }
    }

    pub fn seek(&mut self, pos: usize) -> Res<()> {
        if pos > self.data.len() {
            return Err(bad(tr("位置超出了文件")));
        }
        self.pos = pos;
        Ok(())
    }

    pub fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| bad(tr("文件被截断")))?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    pub fn u32(&mut self) -> Res<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn i32(&mut self) -> Res<i32> {
        self.u32().map(|v| v as i32)
    }

    pub fn f32(&mut self) -> Res<f32> {
        self.u32().map(f32::from_bits)
    }

    /// 一个指针：文件里的位置。
    pub fn offset(&mut self) -> Res<usize> {
        if self.wide {
            let b = self.take(8)?;
            let v = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            usize::try_from(v).map_err(|_| bad(tr("指针太大")))
        } else {
            self.u32().map(|v| v as usize)
        }
    }

    /// 字符串：长度（含结尾的 0）加内容。返回的不含结尾的 0。
    pub fn string(&mut self) -> Res<&'a [u8]> {
        let n = self.u32()? as usize;
        let text = self.take(n)?;
        Ok(text.strip_suffix(&[0]).unwrap_or(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_big_endian_numbers_and_pointers_of_either_width() {
        let data = [0, 0, 1, 2, 0xC0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9];
        let mut r = Reader::new(&data, 0, false);
        assert_eq!(r.u32().unwrap(), 258);
        assert_eq!(r.f32().unwrap(), -4.0);
        assert_eq!(r.offset().unwrap(), 0);
        assert_eq!(r.u32().unwrap(), 9);
        let mut wide = Reader::new(&data, 8, true);
        assert_eq!(wide.offset().unwrap(), 9);
    }

    #[test]
    fn a_truncated_read_is_an_error_and_strings_lose_their_terminator() {
        let mut r = Reader::new(&[0, 0, 0], 0, false);
        assert!(r.u32().is_err());
        let mut s = Reader::new(b"\0\0\0\x03hi\0tail", 0, false);
        assert_eq!(s.string().unwrap(), b"hi");
        assert_eq!(s.take(4).unwrap(), b"tail");
        let mut lie = Reader::new(b"\0\0\0\x09hi", 0, false);
        assert!(lie.string().is_err());
        assert!(Reader::new(&[], 0, false).seek(1).is_err());
    }
}
