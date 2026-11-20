//! 精确调色板：图像不超过 256 种颜色时，PNG / GIF / BMP 可以改用索引色，体积小得多
//! （截图、图标、插画尤其明显），而且一个像素都不会变。

use imago_raster::Bitmap;

/// 索引色图像。
pub struct Indexed {
    /// 调色板：预乘 ARGB，按首次出现的顺序排列；全透明统一记作 0。
    pub colors: Vec<u32>,
    /// 每个像素的调色板下标，行优先。
    pub pixels: Vec<u8>,
}

/// 哈希表槽数：2 的幂，且远大于 256，保证探测很短。
const SLOTS: usize = 1024;
const EMPTY: u16 = u16::MAX;

fn slot_of(p: u32) -> usize {
    (p.wrapping_mul(0x9E37_79B1) >> 22) as usize
}

/// 颜色种类不超过 `limit`（至多 256）时返回索引色图像，否则 `None`。
///
/// 照片几百个像素之内就会超过上限，提前退出，所以对大图也很便宜。
pub fn index(bmp: &Bitmap, limit: usize) -> Option<Indexed> {
    assert!(limit <= 256, "索引色最多 256 种颜色");
    let mut table = [EMPTY; SLOTS];
    let mut colors: Vec<u32> = Vec::new();
    let mut pixels = Vec::with_capacity(bmp.px.len());
    for &raw in &bmp.px {
        // 全透明像素的颜色分量没有意义，归并成同一种
        let p = if raw >> 24 == 0 { 0 } else { raw };
        let mut slot = slot_of(p);
        let found = loop {
            let at = table[slot];
            if at == EMPTY {
                if colors.len() == limit {
                    return None;
                }
                table[slot] = colors.len() as u16;
                colors.push(p);
                break colors.len() - 1;
            }
            if colors[at as usize] == p {
                break at as usize;
            }
            slot = (slot + 1) % SLOTS;
        };
        pixels.push(found as u8);
    }
    Some(Indexed { colors, pixels })
}

/// 调色板颜色的非预乘 `(r, g, b, a)`。
pub fn straight(color: u32) -> [u8; 4] {
    Bitmap::from_argb(1, 1, vec![color], color >> 24 == 255).to_rgba8()[..4]
        .try_into()
        .expect("一个像素就是 4 个字节")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_palettes_are_exact_and_in_first_seen_order() {
        let px = vec![
            0xFF0000FF, 0xFF00FF00, 0xFF0000FF, 0, 0x00123456, 0xFF00FF00,
        ];
        let b = Bitmap::from_argb(6, 1, px, false);
        let ix = index(&b, 256).unwrap();
        // 全透明的两种写法归成一种
        assert_eq!(ix.colors, vec![0xFF0000FF, 0xFF00FF00, 0]);
        assert_eq!(ix.pixels, vec![0, 1, 0, 2, 2, 1]);
    }

    #[test]
    fn too_many_colors_give_up_early() {
        let px: Vec<u32> = (0..300u32).map(|i| 0xFF00_0000 | i).collect();
        let b = Bitmap::from_argb(300, 1, px, true);
        assert!(index(&b, 256).is_none());
    }

    #[test]
    fn exactly_the_limit_still_fits() {
        let px: Vec<u32> = (0..256u32).map(|i| 0xFF00_0000 | (i * 0x010101)).collect();
        let b = Bitmap::from_argb(256, 1, px.clone(), true);
        let ix = index(&b, 256).unwrap();
        assert_eq!(ix.colors, px);
        assert_eq!(ix.pixels, (0..=255u8).collect::<Vec<_>>());
        assert!(index(&b, 255).is_none());
    }

    #[test]
    fn straight_colors_undo_premultiplication() {
        assert_eq!(straight(0xFF102030), [0x10, 0x20, 0x30, 255]);
        assert_eq!(straight(0), [0, 0, 0, 0]);
        assert_eq!(straight(0x80402000), [128, 64, 0, 128]);
    }
}
