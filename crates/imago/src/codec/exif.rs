//! EXIF 的 TIFF 数据：读方向标签（JPEG / PNG / WebP 共用），以及整理出能随图带走的那一份。

/// 去掉部分容器（WebP、PNG）在 TIFF 数据前附带的 `Exif\0\0` 前缀。
pub fn tiff_data(exif: &[u8]) -> &[u8] {
    exif.strip_prefix(b"Exif\0\0").unwrap_or(exif)
}

/// 方向标签。
const ORIENTATION: u16 = 0x0112;
/// TIFF 字段类型：16 位与 32 位无符号整数。
const SHORT: u16 = 3;
const LONG: u16 = 4;
/// IFD 里每个条目占的字节数：标签、类型、个数、值（或值的偏移）。
const ENTRY: usize = 12;

/// 按 TIFF 头里声明的字节序读整数。
struct Reader<'a> {
    data: &'a [u8],
    little: bool,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        let little = match data.get(0..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        Some(Self { data, little })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.data.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    /// 第一个 IFD：它的位置与条目数。
    fn first_ifd(&self) -> Option<(usize, usize)> {
        let at = self.u32(4)? as usize;
        Some((at, self.u16(at)? as usize))
    }

    /// 第 `i` 个条目的位置。
    fn entry(ifd: usize, i: usize) -> Option<usize> {
        ifd.checked_add(2)?.checked_add(i.checked_mul(ENTRY)?)
    }

    /// 第一个 IFD 里方向标签的条目位置。
    fn orientation_entry(&self) -> Option<usize> {
        let (ifd, count) = self.first_ifd()?;
        for i in 0..count {
            let entry = Self::entry(ifd, i)?;
            if self.u16(entry)? == ORIENTATION {
                return Some(entry);
            }
        }
        None
    }

    /// 条目里存的整数（个数为 1 的 SHORT 或 LONG；值就放在条目里，不用再跳转）。
    fn scalar(&self, entry: usize) -> Option<u32> {
        match self.u16(entry + 2)? {
            SHORT => self.u16(entry + 8).map(u32::from),
            LONG => self.u32(entry + 8),
            _ => None,
        }
    }
}

/// 读取方向标签（0x0112），取值 1..=8；没有或非法时返回 `None`。
pub fn orientation(tiff: &[u8]) -> Option<u8> {
    let r = Reader::new(tiff)?;
    let v = r.scalar(r.orientation_entry()?)?;
    u8::try_from(v).ok().filter(|v| (1..=8).contains(v))
}

/// 容器里取出的 EXIF 数据 → 方向，缺省为 1（不变换）。
pub fn orientation_or_default(exif: Option<&[u8]>) -> u8 {
    exif.and_then(|e| orientation(tiff_data(e))).unwrap_or(1)
}

/// 整理出能随图像带走的 EXIF：
/// - 方向标签改成 1：像素在解码时已经按方向摆正，带着原来的方向写出去，
///   别的看图软件会再转一次；
/// - 掐断通往缩略图（第二个 IFD）的链接：缩略图是原图的样子，图一编辑就过时了。
///   缩略图的字节还留在数据里，只是没有谁再指向它。
///
/// 不是合法的 TIFF 数据（字节序标记、魔数 42、第一个 IFD 的条目表有一样对不上）时返回 `None`。
pub fn portable(exif: &[u8]) -> Option<Vec<u8>> {
    let mut tiff = tiff_data(exif).to_vec();
    let reader = Reader::new(&tiff)?;
    if reader.u16(2)? != 42 {
        return None;
    }
    let little = reader.little;
    let (ifd, count) = reader.first_ifd()?;
    let table_end = Reader::entry(ifd, count)?;
    if table_end > tiff.len() {
        return None;
    }
    if let Some(entry) = reader.orientation_entry() {
        let value: Option<&[u8]> = match (reader.u16(entry + 2)?, little) {
            (SHORT, true) => Some(&[1, 0]),
            (SHORT, false) => Some(&[0, 1]),
            (LONG, true) => Some(&[1, 0, 0, 0]),
            (LONG, false) => Some(&[0, 0, 0, 1]),
            _ => None,
        };
        if let Some(v) = value {
            let at = entry + 8;
            tiff.get_mut(at..at + v.len())?.copy_from_slice(v);
        }
    }
    if let Some(next) = tiff.get_mut(table_end..table_end + 4) {
        next.fill(0);
    }
    Some(tiff)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个只有一条方向标签的 TIFF 数据，后面跟着“下一个 IFD”的偏移 `next`。
    fn tiff_with_orientation(little: bool, kind: u16, value: u16, next: u32) -> Vec<u8> {
        let u16b: fn(u16) -> [u8; 2] = if little {
            u16::to_le_bytes
        } else {
            u16::to_be_bytes
        };
        let u32b: fn(u32) -> [u8; 4] = if little {
            u32::to_le_bytes
        } else {
            u32::to_be_bytes
        };
        let mut t = if little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        t.extend(u16b(42));
        t.extend(u32b(8));
        t.extend(u16b(1));
        t.extend(u16b(ORIENTATION));
        t.extend(u16b(kind));
        t.extend(u32b(1));
        if kind == SHORT {
            t.extend(u16b(value));
            t.extend([0, 0]);
        } else {
            t.extend(u32b(u32::from(value)));
        }
        t.extend(u32b(next));
        t
    }

    #[test]
    fn parser_handles_both_byte_orders() {
        // 小端：IFD 偏移 8，1 个条目，方向 = 6
        let le = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0,
        ];
        assert_eq!(orientation(&le), Some(6));
        let be = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 3, 0, 0,
        ];
        assert_eq!(orientation(&be), Some(3));
        assert_eq!(orientation(&[1, 2, 3]), None);
    }

    #[test]
    fn exif_prefix_is_stripped() {
        let mut with_prefix = b"Exif\0\0".to_vec();
        with_prefix.extend_from_slice(&[
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 8, 0, 0, 0,
        ]);
        assert_eq!(orientation_or_default(Some(&with_prefix)), 8);
        assert_eq!(orientation_or_default(None), 1);
        assert_eq!(orientation_or_default(Some(b"garbage")), 1);
    }

    #[test]
    fn out_of_range_orientation_is_ignored() {
        let bad = [
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 9, 0, 0, 0,
        ];
        assert_eq!(orientation(&bad), None);
    }

    #[test]
    fn a_portable_copy_is_already_upright() {
        for little in [true, false] {
            for kind in [SHORT, LONG] {
                let src = tiff_with_orientation(little, kind, 6, 0);
                assert_eq!(orientation(&src), Some(6), "le={little} kind={kind}");
                let out = portable(&src).expect("合法的数据");
                assert_eq!(orientation(&out), Some(1), "le={little} kind={kind}");
                // 除了方向的值，别的字节原样不动
                let diff: Vec<usize> = (0..src.len()).filter(|&i| src[i] != out[i]).collect();
                assert!(diff.len() <= 2 && diff.iter().all(|&i| (18..22).contains(&i)));
            }
        }
    }

    #[test]
    fn the_link_to_the_thumbnail_is_cut() {
        // 第一个 IFD 之后还有一个 IFD（缩略图）：偏移 0x40
        let src = tiff_with_orientation(true, SHORT, 1, 0x40);
        let out = portable(&src).unwrap();
        assert_eq!(src.len(), out.len());
        assert_eq!(&src[src.len() - 4..], &[0x40, 0, 0, 0]);
        assert_eq!(&out[out.len() - 4..], &[0, 0, 0, 0]);
        // 其余部分不变
        assert_eq!(&src[..src.len() - 4], &out[..out.len() - 4]);
    }

    #[test]
    fn exif_prefix_and_a_missing_orientation_are_fine() {
        // 没有方向标签的 IFD（0 个条目）：原样带走（只是掐掉下一个 IFD 的链接）
        let mut empty = b"II".to_vec();
        empty.extend([42, 0, 8, 0, 0, 0, 0, 0, 0x10, 0, 0, 0]);
        let mut prefixed = b"Exif\0\0".to_vec();
        prefixed.extend(&empty);
        let out = portable(&prefixed).unwrap();
        assert_eq!(&out[..10], &empty[..10]);
        assert_eq!(
            &out[10..],
            &[0, 0, 0, 0],
            "前缀去掉了，下一个 IFD 的链接清零"
        );
        assert_eq!(orientation(&out), None);
    }

    #[test]
    fn broken_data_is_not_carried_along() {
        assert_eq!(portable(b"garbage"), None);
        assert_eq!(portable(&[]), None);
        // 魔数不是 42（BigTIFF 是 43）
        let mut bigtiff = tiff_with_orientation(true, SHORT, 6, 0);
        bigtiff[2] = 43;
        assert_eq!(portable(&bigtiff), None);
        // 条目表被截断
        let full = tiff_with_orientation(true, SHORT, 6, 0);
        assert_eq!(portable(&full[..16]), None);
        // IFD 的偏移指到数据之外
        let mut far = full.clone();
        far[4..8].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(portable(&far), None);
    }

    #[test]
    fn the_tail_without_a_next_ifd_field_is_still_usable() {
        // 有的写入者连“下一个 IFD”的 4 个字节都省了：方向照样改，不报错
        let full = tiff_with_orientation(true, SHORT, 8, 0);
        let short = &full[..full.len() - 4];
        let out = portable(short).unwrap();
        assert_eq!(orientation(&out), Some(1));
        assert_eq!(out.len(), short.len());
    }
}
