//! The ETC1 intensity modifiers and the two block-colour helpers the ETC1S
//! transcode needs (`decoder_etc_block::get_block_colors5` and
//! `get_block_colors5_g` in the reference transcoder).

use crate::color::Color32;

/// ETC1 intensity modifiers indexed `[table][selector]`, added to the subblock
/// base color to form its four candidate colors.
static INTEN_TABLES: [[i32; 4]; 8] = [
    [-8, -2, 2, 8],
    [-17, -5, 5, 17],
    [-29, -9, 9, 29],
    [-42, -13, 13, 42],
    [-60, -18, 18, 60],
    [-80, -24, 24, 80],
    [-106, -33, 33, 106],
    [-183, -47, 47, 183],
];

/// Clamp a signed intermediate to the 0..=255 byte range.
#[inline]
fn clamp255(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// The 4 green-channel candidate values for a 5-bit base color + intensity
/// table (an ETC1S alpha slice keeps its alpha in the green channel).
/// `inten_table` is a 3-bit value, so the table lookup is always in range.
pub fn get_block_colors5_g(base_color5: Color32, inten_table: u32) -> [i32; 4] {
    let g = ((base_color5.g() as i32) << 3) | ((base_color5.g() as i32) >> 2);
    let inten = &INTEN_TABLES[(inten_table & 7) as usize];
    core::array::from_fn(|i| clamp255(g + inten[i]) as i32)
}

/// The 4 candidate colors for a 5-bit base color + intensity table (scales the
/// 5-bit color and applies the modifiers). `inten_table` is a 3-bit value, so
/// the table lookup is always in range.
pub fn get_block_colors5(base_color5: Color32, inten_table: u32) -> [Color32; 4] {
    let r = ((base_color5.r() as u32) << 3) | ((base_color5.r() as u32) >> 2);
    let g = ((base_color5.g() as u32) << 3) | ((base_color5.g() as u32) >> 2);
    let b = ((base_color5.b() as u32) << 3) | ((base_color5.b() as u32) >> 2);
    let inten = &INTEN_TABLES[(inten_table & 7) as usize];
    let mut out = [Color32::default(); 4];
    for (i, c) in out.iter_mut().enumerate() {
        *c = Color32::new(
            clamp255(r as i32 + inten[i]) as u32,
            clamp255(g as i32 + inten[i]) as u32,
            clamp255(b as i32 + inten[i]) as u32,
            255,
        );
    }
    out
}
