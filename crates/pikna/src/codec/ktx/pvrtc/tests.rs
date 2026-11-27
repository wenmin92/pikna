use super::*;

/// 按文件里的顺序排好的字：（调制数据，颜色数据），各自小端。
fn bytes(words: &[(u32, u32)]) -> Vec<u8> {
    words
        .iter()
        .flat_map(|&(bits, color)| {
            let mut word = bits.to_le_bytes().to_vec();
            word.extend(color.to_le_bytes());
            word
        })
        .collect()
}

fn pixel(rgba: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let at = (y * w + x) * 4;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

/// 不透明的颜色 A：红绿各 5 位，蓝 4 位；`mode` 是颜色数据最低位（调制数据的写法）。
fn opaque_a(r: u32, g: u32, b: u32, mode: u32) -> u32 {
    0x8000 | r << 10 | g << 5 | b << 1 | mode
}

/// 不透明的颜色 B：红绿蓝各 5 位，放在高 16 位。
fn opaque_b(r: u32, g: u32, b: u32) -> u32 {
    (0x8000 | r << 10 | g << 5 | b) << 16
}

/// 颜色 A 全黑，颜色 B 全白：调制值 `m` 的像素就是 `255 * m / 8`。
fn black_to_white(mode: u32) -> u32 {
    opaque_b(31, 31, 31) | opaque_a(0, 0, 0, mode)
}

/// 16×8 的 2 位图是 2×2 个字，Morton 序是左上、左下、右上、右下；这里四个字相同。
fn two_bpp_image(word: (u32, u32)) -> Vec<u8> {
    rgba(16, 8, true, &bytes(&[word; 4])).unwrap()
}

#[test]
fn each_word_colors_the_pixel_at_its_center() {
    // 8×8 的 4 位：四个字，Morton 序是左上、左下、右上、右下；调制全 0，字中央那个像素（第 2 列、第 2 行）就是颜色 A 本身
    let at = |r, g, b| opaque_a(r, g, b, 0) | opaque_b(0, 0, 0);
    let data = bytes(&[
        (0, at(31, 0, 0)),
        (0, at(0, 0, 15)),
        (0, at(0, 31, 0)),
        (0, at(16, 8, 8)),
    ]);
    let rgba = rgba(8, 8, false, &data).unwrap();
    assert_eq!(rgba.len(), 8 * 8 * 4);
    assert_eq!(pixel(&rgba, 8, 2, 2), [255, 0, 0, 255], "左上");
    assert_eq!(pixel(&rgba, 8, 6, 2), [0, 255, 0, 255], "右上");
    assert_eq!(pixel(&rgba, 8, 2, 6), [0, 0, 255, 255], "左下");
    // 5 位的 16 放大到 132，8 放大到 66；4 位的 8 先补成 5 位的 17，放大到 140
    assert_eq!(pixel(&rgba, 8, 6, 6), [132, 66, 140, 255], "右下");
}

#[test]
fn colors_blend_between_the_four_surrounding_words() {
    // 四个字的颜色 A 是红、蓝（左下）、绿（右上）、白；字与字之间的像素是双线性插值，图像是环绕的
    let at = |r, g, b| opaque_a(r, g, b, 0) | opaque_b(0, 0, 0);
    let data = bytes(&[
        (0, at(31, 0, 0)),
        (0, at(0, 0, 15)),
        (0, at(0, 31, 0)),
        (0, at(31, 31, 15)),
    ]);
    let rgba = rgba(8, 8, false, &data).unwrap();
    // 红字与绿字中央连线的正中：红绿各一半
    assert_eq!(pixel(&rgba, 8, 4, 2), [127, 127, 0, 255]);
    // 四个字中央围成的方块的正中心，也是图像的四个角（环绕）：四色平均
    assert_eq!(pixel(&rgba, 8, 0, 0), [127, 127, 127, 255]);
    // 右下角：夹在白字与环绕过来的蓝字、绿字、红字之间，离白字近（横纵各 1/4）
    assert_eq!(pixel(&rgba, 8, 7, 7), [159, 191, 191, 255]);
}

#[test]
fn four_bit_modulation_steps() {
    // 调制数据每像素两位：0 取 A，1 取 3/8 的 B，2 取 5/8 的 B，3 全取 B；A 黑 B 白
    for (bits, expected) in [
        (0u32, 0u8),
        (0x5555_5555, 95),
        (0xAAAA_AAAA, 159),
        (u32::MAX, 255),
    ] {
        let data = bytes(&[(bits, black_to_white(0)); 4]);
        let rgba = rgba(8, 8, false, &data).unwrap();
        assert_eq!(
            pixel(&rgba, 8, 3, 3),
            [expected, expected, expected, 255],
            "{bits:#X}"
        );
    }
}

#[test]
fn four_bit_punch_through() {
    // 颜色数据最低位为 1：两位值 1、2、3 依次是 4/8、“透明穿透”（颜色取 4/8，透明度归零）、8/8
    for (bits, expected) in [
        (0u32, [0, 0, 0, 255]),
        (0x5555_5555, [127, 127, 127, 255]),
        (0xAAAA_AAAA, [127, 127, 127, 0]),
        (u32::MAX, [255, 255, 255, 255]),
    ] {
        let data = bytes(&[(bits, black_to_white(1)); 4]);
        let rgba = rgba(8, 8, false, &data).unwrap();
        assert_eq!(pixel(&rgba, 8, 5, 4), expected, "{bits:#X}");
    }
}

#[test]
fn translucent_colors_use_the_other_layout() {
    // 颜色 A 的最高位为 0：半透明的 ARGB 3-4-4-3：透明度 7（放大成 14），红 15；颜色 B 全 0：全透明的黑
    let a = 7 << 12 | 15 << 8;
    for (bits, expected) in [
        (0u32, [255, 0, 0, 238]),
        (0x5555_5555, [159, 0, 0, 148]),
        (u32::MAX, [0, 0, 0, 0]),
    ] {
        let data = bytes(&[(bits, a); 4]);
        let rgba = rgba(8, 8, false, &data).unwrap();
        assert_eq!(pixel(&rgba, 8, 2, 2), expected, "{bits:#X}");
    }
}

#[test]
fn two_bit_words_choose_between_a_and_b_per_pixel() {
    // 2 位的字管 8×4 个像素；每像素一位，1 取 B，从左到右、从上到下。每个字的第 0 行（低 8 位）全是 1
    let rgba = two_bpp_image((0xFF, black_to_white(0)));
    for (y, expected) in [(0, 255), (1, 0), (2, 0), (3, 0), (4, 255), (5, 0)] {
        assert_eq!(pixel(&rgba, 16, 3, y)[0], expected, "第 {y} 行");
        assert_eq!(pixel(&rgba, 16, 12, y)[0], expected, "第 {y} 行");
    }
}

#[test]
fn two_bit_checkerboard_stores_only_half_of_the_pixels() {
    // 颜色数据最低位为 1：只存横纵坐标之和为偶数的那一半像素，按行排；没存的由邻居算。
    // 第 0 个存下来的值（左上角那个像素）的低位被模式标志占了，取高位的复制
    // 这个字除了左上角（值 0）全是 3（取 B）；第 0 位清掉（四个邻居取平均）
    let rgba = two_bpp_image((0xFFFF_FFFC, black_to_white(1)));
    assert_eq!(pixel(&rgba, 16, 0, 0), [0, 0, 0, 255], "左上角存的是 A");
    assert_eq!(pixel(&rgba, 16, 2, 2), [255; 4], "存下来的");
    assert_eq!(pixel(&rgba, 16, 3, 2), [255; 4], "没存的：四个邻居都是 B");
}

#[test]
fn two_bit_checkerboard_averages_left_and_right() {
    // 第 0 位为 1、第 20 位为 0：没存的像素只取左右邻居的平均。第 1 个存下来的值（第 0 行的第 2 列）是 3，第 2 个（第 4 列）是 0
    let rgba = two_bpp_image((0xD, black_to_white(1)));
    assert_eq!(pixel(&rgba, 16, 2, 0)[0], 255);
    assert_eq!(pixel(&rgba, 16, 4, 0)[0], 0);
    // (8 + 0 + 1) / 2 = 4，一半的 B
    assert_eq!(pixel(&rgba, 16, 3, 0)[0], 127);
}

#[test]
fn two_bit_checkerboard_averages_above_and_below() {
    // 第 0 位与第 20 位都是 1：只取上下邻居的平均。(2, 0) 是 3，(2, 2) 是 1（3/8），
    // 第 20、21 位是第 10 个存下来的值，其中第 20 位被标志占了，取第 21 位的复制
    let bits = 0xC | 1 | 1 << 18 | 1 << 20 | 1 << 21;
    let rgba = two_bpp_image((bits, black_to_white(1)));
    assert_eq!(pixel(&rgba, 16, 2, 0)[0], 255);
    assert_eq!(pixel(&rgba, 16, 2, 2)[0], 95);
    // (8 + 3 + 1) / 2 = 6
    assert_eq!(pixel(&rgba, 16, 2, 1)[0], 191);
}

#[test]
fn two_bit_checkerboard_averages_all_four_neighbors() {
    // 第 0 位为 0：上 (2, 0) 是 3，下 (2, 2) 是 1，左 (1, 1) 是 2，右 (3, 1) 是 0：(8 + 3 + 5 + 0 + 2) / 4 = 4
    let bits = 0xC | 2 << 8 | 1 << 18;
    let rgba = two_bpp_image((bits, black_to_white(1)));
    assert_eq!(pixel(&rgba, 16, 2, 1)[0], 127);
}

#[test]
fn two_bit_neighbors_reach_into_the_next_word() {
    // 只取左右的字，在第 0 行第 7 列（没存的）的右边是右边那个字的第 0 列（值 3）、左边是自己的第 6 列（值 1）：(3 + 8 + 1) / 2 = 6
    let left = (0x41, black_to_white(1));
    let right = (u32::MAX, black_to_white(1));
    let other = (0, black_to_white(0));
    let rgba = rgba(16, 8, true, &bytes(&[left, other, right, other])).unwrap();
    assert_eq!(pixel(&rgba, 16, 7, 0)[0], 191);
}

#[test]
fn sizes_and_lengths() {
    // 不到最小尺寸的图，数据按最小尺寸算：4 位的 8×8、2 位的 16×8
    assert_eq!(stored(1, 1, false), (8, 8));
    assert_eq!(stored(1, 1, true), (16, 8));
    assert_eq!(stored(32, 4, false), (32, 8));
    assert_eq!(data_len(8, 8, false), 32);
    assert_eq!(data_len(4, 4, false), 32);
    assert_eq!(data_len(16, 8, true), 32);
    assert_eq!(data_len(8, 4, true), 32);
    assert_eq!(data_len(64, 16, true), 256);
    assert_eq!(data_len(256, 256, false), 32768);
    assert_eq!(data_len(256, 256, true), 16384);
}

#[test]
fn only_powers_of_two_are_accepted() {
    assert!(check(256, 128, false).is_ok());
    assert!(check(3, 5, true).is_ok(), "补到最小尺寸之后是 2 的幂");
    for (w, h, two_bpp) in [
        (12, 8, false),
        (8, 12, false),
        (17, 8, true),
        (24, 24, false),
        (16, 24, true),
    ] {
        let why = check(w, h, two_bpp).unwrap_err();
        assert!(
            why.contains("2 的幂") && why.contains(&format!("{w}×{h}")),
            "{why}"
        );
        assert!(rgba(w, h, two_bpp, &vec![0; 1 << 16]).is_none());
    }
}

#[test]
fn short_data_is_refused() {
    assert!(rgba(8, 8, false, &[0; 31]).is_none());
    assert!(rgba(8, 8, false, &[0; 32]).is_some());
    assert!(rgba(16, 8, true, &[0; 31]).is_none());
    assert!(rgba(16, 8, true, &[]).is_none());
}

/// 一个很小的伪随机数发生器（xorshift64*），好让测试的数据可以在别处照样生成。
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

fn fnv1a(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// 随机的数据（各种写法都会遇到），解出来的哈希与 PowerVR SDK 参考解码器的逐行转写（Python）算出来的一致：
/// 包括 Morton 序、环绕、两种颜色写法、四种调制写法，以及不到最小尺寸的裁剪。
#[test]
fn random_data_matches_the_reference_decoder() {
    let cases: [(usize, usize, bool, u64, u64); 13] = [
        (8, 8, false, 1, 0xBBEA_9A16_3162_BACB),
        (32, 16, false, 2, 0x9889_33A5_34DB_AA3D),
        (16, 32, false, 3, 0x820B_0D0E_BB9B_90AE),
        (64, 8, false, 4, 0x2D3F_750E_1FFB_7CAC),
        (8, 64, false, 5, 0x9E2E_82B7_D8D6_57AC),
        (16, 8, true, 6, 0x6C41_357F_9DB9_35C4),
        (64, 16, true, 7, 0x8062_13A1_41E5_7083),
        (16, 64, true, 8, 0x6657_ACA7_CF8C_F873),
        (32, 32, true, 9, 0x47D5_B70A_2824_01E1),
        (4, 4, false, 10, 0x5671_5E43_52EA_5DD8),
        (1, 1, false, 11, 0xD163_2815_804E_6AF9),
        (8, 4, true, 12, 0x39D7_F22B_BE97_6F4A),
        (3, 5, true, 13, 0xEC9E_9DEF_C5F9_7520),
    ];
    for (w, h, two_bpp, seed, hash) in cases {
        let (sw, sh) = stored(w, h, two_bpp);
        let words = sw / if two_bpp { 8 } else { 4 } * (sh / 4);
        let mut random = Random(seed);
        let data = bytes(
            &(0..words)
                .map(|_| {
                    let v = random.next();
                    ((v >> 32) as u32, v as u32)
                })
                .collect::<Vec<_>>(),
        );
        let rgba = rgba(w, h, two_bpp, &data).unwrap();
        assert_eq!(rgba.len(), w * h * 4);
        let bits = if two_bpp { "2 位" } else { "4 位" };
        assert_eq!(fnv1a(&rgba), hash, "{w}×{h} {bits}");
    }
}
