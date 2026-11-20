//! 从 EXIF 的 TIFF 数据里读方向标签（JPEG / PNG / WebP 共用）。

/// 去掉部分容器（WebP、PNG）在 TIFF 数据前附带的 `Exif\0\0` 前缀。
pub fn tiff_data(exif: &[u8]) -> &[u8] {
    exif.strip_prefix(b"Exif\0\0").unwrap_or(exif)
}

/// 读取方向标签（0x0112），取值 1..=8；没有或非法时返回 `None`。
pub fn orientation(tiff: &[u8]) -> Option<u8> {
    let little = match tiff.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(o..o + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b: [u8; 4] = tiff.get(o..o + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count {
        let entry = ifd + 2 + i * 12;
        if u16_at(entry)? == 0x0112 {
            let v = u16_at(entry + 8)?;
            return (1..=8).contains(&v).then_some(v as u8);
        }
    }
    None
}

/// 容器里取出的 EXIF 数据 → 方向，缺省为 1（不变换）。
pub fn orientation_or_default(exif: Option<&[u8]>) -> u8 {
    exif.and_then(|e| orientation(tiff_data(e))).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
