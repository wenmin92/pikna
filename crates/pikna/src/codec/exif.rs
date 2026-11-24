//! EXIF 的 TIFF 数据：读方向标签（JPEG / PNG / WebP 共用），以及整理出能随图带走的那一份。
//! 把整张表读出来给人看是 [`tags`] 的事（相机厂商私有的 MakerNote 那一块由 [`maker`] 认版式）；
//! TIFF 文件自己的元数据散在整个文件里，由 `tiff_file` 搬成这样一小份。

pub mod maker;
pub mod tags;
#[cfg(feature = "tiff")]
pub mod tiff_file;

/// 去掉部分容器（WebP、PNG）在 TIFF 数据前附带的 `Exif\0\0` 前缀。
pub fn tiff_data(exif: &[u8]) -> &[u8] {
    exif.strip_prefix(b"Exif\0\0").unwrap_or(exif)
}

/// 方向标签。
const ORIENTATION: u16 = 0x0112;
/// TIFF 字段类型：16 位与 32 位无符号整数，以及 IFD（值是子表的偏移，Olympus 的 MakerNote 用它）。
const SHORT: u16 = 3;
const LONG: u16 = 4;
const IFD: u16 = 13;
/// IFD 里每个条目占的字节数：标签、类型、个数、值（或值的偏移）。
const ENTRY: usize = 12;
/// 每张表最多读多少个条目：相机的主表一般几十个，别把畸形的计数当真。
const MAX_ENTRIES: usize = 256;

/// 按 TIFF 头里声明的字节序读整数。
struct Reader<'a> {
    data: &'a [u8],
    little: bool,
    /// 放不进条目的值，条目里存的偏移要加上这个数才是它在 `data` 里的位置。
    /// 一般是 0；MakerNote 随图被别的软件挪过位置、里面存的还是原来的偏移时，由 [`maker`] 设置。
    shift: i64,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        let little = match data.get(0..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        Some(Self::order(data, little))
    }

    /// 字节序已经知道的数据（没有 TIFF 头）。
    fn order(data: &'a [u8], little: bool) -> Self {
        Self {
            data,
            little,
            shift: 0,
        }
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

    /// 位于 `ifd` 的表里各个条目的位置，最多 [`MAX_ENTRIES`] 个；表头读不出来就一个也没有。
    fn positions(&self, ifd: usize) -> impl Iterator<Item = usize> {
        let count = self.u16(ifd).map_or(0, usize::from).min(MAX_ENTRIES);
        (0..count).filter_map(move |i| Self::entry(ifd, i))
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

    /// 位置 `entry` 处的条目，连同值的原始字节：值不超过 4 字节就在条目里，否则条目里是它的偏移。
    /// 类型不认识、值超过 `max` 字节、或者跑到数据之外的，是 `None`。
    fn raw_entry(&self, entry: usize, max: usize) -> Option<RawEntry<'a>> {
        let tag = self.u16(entry)?;
        let kind = self.u16(entry + 2)?;
        let size = unit(kind)?.checked_mul(self.u32(entry + 4)? as usize)?;
        if size > max {
            return None;
        }
        let at = if size <= 4 {
            entry + 8
        } else {
            let offset = i64::from(self.u32(entry + 8)?).checked_add(self.shift)?;
            usize::try_from(offset).ok()?
        };
        let value = self.data.get(at..at.checked_add(size)?)?;
        Some(RawEntry {
            tag,
            kind,
            value,
            at,
        })
    }
}

/// 一个条目：标签、类型，和值的原始字节（按数据的字节序，没有换算；个数是字节数除以类型的宽度），
/// 以及这些字节在数据里的位置。
struct RawEntry<'a> {
    tag: u16,
    kind: u16,
    value: &'a [u8],
    at: usize,
}

/// 字段类型的单个元素占几个字节；不认识的类型（EXIF 里用不到的 FLOAT、DOUBLE 等）是 `None`。
fn unit(kind: u16) -> Option<usize> {
    Some(match kind {
        // BYTE、ASCII、UNDEFINED
        1 | 2 | 7 => 1,
        // SHORT、SSHORT
        3 | 8 => 2,
        // LONG、SLONG、IFD
        LONG | 9 | IFD => 4,
        // RATIONAL、SRATIONAL
        5 | 10 => 8,
        _ => return None,
    })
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

/// 指向 Exif 子 IFD 与 GPS 子 IFD 的标签，以及 Exif 子 IFD 里记录有效图像宽、高的两个标签。
const EXIF_IFD: u16 = 0x8769;
const GPS_IFD: u16 = 0x8825;
const PIXEL_X_DIMENSION: u16 = 0xA002;
const PIXEL_Y_DIMENSION: u16 = 0xA003;

/// 宽、高标签的值要写在哪里：（值的位置，字段类型，新值）。
fn pixel_dimension_slots(tiff: &[u8], width: u32, height: u32) -> Option<Vec<(usize, u16, u32)>> {
    let r = Reader::new(tiff)?;
    let (ifd, count) = r.first_ifd()?;
    let mut sub = None;
    for i in 0..count {
        let entry = Reader::entry(ifd, i)?;
        if r.u16(entry)? == EXIF_IFD {
            sub = Some(r.u32(entry + 8)? as usize);
        }
    }
    let sub = sub?;
    let mut slots = Vec::new();
    for i in 0..usize::from(r.u16(sub)?) {
        let entry = Reader::entry(sub, i)?;
        let value = match r.u16(entry)? {
            PIXEL_X_DIMENSION => width,
            PIXEL_Y_DIMENSION => height,
            _ => continue,
        };
        slots.push((entry + 8, r.u16(entry + 2)?, value));
    }
    Some(slots)
}

/// 把 Exif 里记的图像尺寸（PixelXDimension、PixelYDimension）改成 `width`×`height`。
/// 图像旋转或裁切之后不改这两个数，有些软件读到的尺寸就和实际对不上。
/// 没有这两个标签、或者数据读不懂，就什么也不做。
pub fn set_pixel_dimensions(tiff: &mut [u8], width: u32, height: u32) {
    let Some(little) = Reader::new(tiff).map(|r| r.little) else {
        return;
    };
    for (at, kind, value) in pixel_dimension_slots(tiff, width, height).unwrap_or_default() {
        let bytes: Vec<u8> = match (kind, little) {
            (SHORT, _) => match u16::try_from(value) {
                Ok(v) if little => v.to_le_bytes().to_vec(),
                Ok(v) => v.to_be_bytes().to_vec(),
                // 装不进 16 位：不动它
                Err(_) => continue,
            },
            (LONG, true) => value.to_le_bytes().to_vec(),
            (LONG, false) => value.to_be_bytes().to_vec(),
            _ => continue,
        };
        if let Some(slot) = tiff.get_mut(at..at + bytes.len()) {
            slot.copy_from_slice(&bytes);
        }
    }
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

    /// 一个带 Exif 子 IFD 的 TIFF：IFD0 里只有指向子 IFD 的指针，
    /// 子 IFD 里有 PixelXDimension（SHORT）与 PixelYDimension（LONG）。
    fn tiff_with_dimensions(little: bool, x: u16, y: u32) -> Vec<u8> {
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
        // IFD0：一个条目，指向 26 处的子 IFD
        t.extend(u16b(1));
        t.extend(u16b(EXIF_IFD));
        t.extend(u16b(LONG));
        t.extend(u32b(1));
        t.extend(u32b(26));
        t.extend(u32b(0));
        // 子 IFD：两个条目
        t.extend(u16b(2));
        t.extend(u16b(PIXEL_X_DIMENSION));
        t.extend(u16b(SHORT));
        t.extend(u32b(1));
        t.extend(u16b(x));
        t.extend([0, 0]);
        t.extend(u16b(PIXEL_Y_DIMENSION));
        t.extend(u16b(LONG));
        t.extend(u32b(1));
        t.extend(u32b(y));
        t.extend(u32b(0));
        t
    }

    #[test]
    fn the_pixel_dimensions_follow_the_picture() {
        for little in [true, false] {
            let mut t = tiff_with_dimensions(little, 4000, 3000);
            let before = t.clone();
            set_pixel_dimensions(&mut t, 3000, 4000);
            assert_eq!(t, tiff_with_dimensions(little, 3000, 4000), "le={little}");
            // 同样的尺寸再写一遍：什么也不变
            set_pixel_dimensions(&mut t, 3000, 4000);
            assert_eq!(t, tiff_with_dimensions(little, 3000, 4000));
            assert_ne!(before, t);
        }
    }

    #[test]
    fn a_width_that_does_not_fit_a_short_field_is_left_alone() {
        let mut t = tiff_with_dimensions(true, 4000, 3000);
        set_pixel_dimensions(&mut t, 70000, 70000);
        assert_eq!(t, tiff_with_dimensions(true, 4000, 70000));
    }

    #[test]
    fn setting_dimensions_ignores_data_without_them() {
        let mut none = tiff_with_orientation(true, SHORT, 6, 0);
        let before = none.clone();
        set_pixel_dimensions(&mut none, 10, 20);
        assert_eq!(none, before);
        set_pixel_dimensions(&mut [], 10, 20);
        set_pixel_dimensions(&mut [1, 2, 3], 10, 20);
        // 子 IFD 指针指到数据之外
        let mut broken = tiff_with_dimensions(true, 1, 2);
        broken[18..22].copy_from_slice(&1000u32.to_le_bytes());
        let before = broken.clone();
        set_pixel_dimensions(&mut broken, 10, 20);
        assert_eq!(broken, before);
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
