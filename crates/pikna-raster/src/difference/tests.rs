use super::*;

/// 在 `base` 的副本上做一遍 [`difference`]，返回结果。
fn diff(base: &[u32], other: &[u32], width: usize, gain: u32) -> Vec<u32> {
    let mut out = base.to_vec();
    difference(&mut out, width, other, gain);
    out
}

#[test]
fn the_same_picture_is_all_black() {
    let px = [0xFF10_2030, 0xFFFF_FFFF, 0xFF00_0000, 0xFF80_8080];
    for gain in [1, 8, 64] {
        assert_eq!(diff(&px, &px, 4, gain), [0xFF00_0000; 4], "放大 {gain} 倍");
    }
}

#[test]
fn each_channel_is_the_absolute_difference_times_the_gain() {
    let a = [0xFF20_4080];
    let b = [0xFF28_3A90];
    // 红差 8、绿差 6、蓝差 16
    assert_eq!(diff(&a, &b, 1, 1), [0xFF08_0610]);
    assert_eq!(diff(&a, &b, 1, 4), [0xFF20_1840]);
}

#[test]
fn which_picture_is_brighter_does_not_matter() {
    let a = [0xFF20_4080, 0xFFC0_0010];
    let b = [0xFF28_3A90, 0xFF10_F020];
    assert_eq!(diff(&a, &b, 2, 3), diff(&b, &a, 2, 3));
}

#[test]
fn a_big_difference_stops_at_full_brightness_and_never_wraps() {
    // 黑对白：差 255；再放大也只到 255
    assert_eq!(diff(&[0xFF00_0000], &[0xFFFF_FFFF], 1, 64), [0xFFFF_FFFF]);
    // 差 100、放大 3 倍是 300：夹在 255；别的通道不受牵连
    assert_eq!(diff(&[0xFF64_0000], &[0xFF00_0001], 1, 3), [0xFFFF_0003]);
    // 放大倍数大到乘法本身会溢出（差 2 乘 u32::MAX），也只是夹住
    assert_eq!(
        diff(&[0xFF02_0000], &[0xFF00_0000], 1, u32::MAX),
        [0xFFFF_0000]
    );
}

#[test]
fn the_result_is_opaque_whatever_the_alpha_was() {
    let out = diff(
        &[0x0010_2030, 0x8000_0000],
        &[0x00FF_FFFF, 0x0000_0000],
        2,
        1,
    );
    assert!(out.iter().all(|p| p >> 24 == 0xFF), "{out:08X?}");
}

#[test]
fn a_gain_of_zero_shows_nothing_and_an_empty_width_is_harmless() {
    assert_eq!(diff(&[0xFF00_0000], &[0xFFFF_FFFF], 1, 0), [0xFF00_0000]);
    let mut empty: [u32; 0] = [];
    difference(&mut empty, 0, &[], 8);
    let mut some = [0xFF11_2233u32; 3];
    difference(&mut some, 0, &[0; 3], 8);
    assert_eq!(some, [0xFF11_2233; 3], "宽度是 0 时什么也不动");
}

#[test]
fn rows_the_other_buffer_does_not_have_are_left_alone() {
    // 两行，每行两个像素；另一块只有第一行
    let base = [0xFF10_1010, 0xFF20_2020, 0xFF30_3030, 0xFF40_4040];
    let other = [0xFF10_1010, 0xFF22_2020];
    assert_eq!(
        diff(&base, &other, 2, 1),
        [0xFF00_0000, 0xFF02_0000, 0xFF30_3030, 0xFF40_4040]
    );
}

#[test]
fn a_big_picture_goes_through_the_threads_with_the_same_result_as_pixel_by_pixel() {
    // 大到会分给几个线程；每个像素的结果只和它自己有关，逐点算一遍对照
    let (w, h) = (700, 400);
    let make = |seed: u32| -> Vec<u32> {
        (0..w * h)
            .map(|i| {
                let i = i as u32;
                0xFF00_0000 | (i.wrapping_mul(seed) & 0x00FF_FFFF)
            })
            .collect()
    };
    let (a, b) = (make(2_654_435_761), make(40_503));
    let got = diff(&a, &b, w, 5);
    for (i, ((&p, &q), &g)) in a.iter().zip(&b).zip(&got).enumerate() {
        let ch = |shift: u32| (((p >> shift) & 0xFF).abs_diff((q >> shift) & 0xFF) * 5).min(255);
        let want = 0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0);
        assert_eq!(g, want, "第 {i} 个像素");
    }
}
