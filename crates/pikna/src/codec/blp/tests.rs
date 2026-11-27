//! BLP 的测试：别的工具写出来的真实样本（逐一对照它们的参考图或来源图）、手工拼的小文件
//! （透明度的各种位数、未压缩的 BGRA、DXT 的各种块）、各种坏文件。

use pikna_raster::Bitmap;

use super::*;
use crate::codec::fixture_tests::{still, OPAQUE};
use crate::codec::{decode as decode_any, is_image_ext, sniff, Kind};

/// 嵌进 `tests/fixtures/blp/` 里的一个文件。
macro_rules! sample {
    ($name:literal) => {
        include_bytes!(concat!("../../../tests/fixtures/blp/", $name)) as &[u8]
    };
}

fn put(v: &mut [u8], at: usize, bytes: &[u8]) {
    v[at..at + bytes.len()].copy_from_slice(bytes);
}

fn reason(result: Result<Decoded, Error>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "没认出来".into(),
        Ok(_) => panic!("本该失败"),
    }
}

fn picture(data: &[u8]) -> Bitmap {
    still(decode_any(data).unwrap_or_else(|e| panic!("{e:?}")))
}

/// 两张图相差最大的那个通道差多少（预乘之后的 ARGB 各通道）。
fn worst_difference(a: &Bitmap, b: &Bitmap) -> u32 {
    assert_eq!((a.w, a.h), (b.w, b.h), "尺寸不同");
    a.px.iter()
        .zip(&b.px)
        .flat_map(|(&p, &q)| {
            (0..4).map(move |i| ((p >> (8 * i)) & 0xFF).abs_diff((q >> (8 * i)) & 0xFF))
        })
        .max()
        .unwrap_or(0)
}

/// 解出的 BLP 与参考图相差不超过 `tolerance`。
fn assert_matches(name: &str, blp: &[u8], reference: &[u8], tolerance: u32) {
    let worst = worst_difference(&picture(blp), &picture(reference));
    assert!(
        worst <= tolerance,
        "{name}: 与参考图最大相差 {worst}，该在 {tolerance} 以内"
    );
}

/// 直通透明度的 RGBA 摆成位图，用来写“应该是这样”。
fn expected(w: usize, h: usize, rgba: &[[u8; 4]]) -> Bitmap {
    Bitmap::from_rgba8(w, h, &rgba.concat())
}

/// BLP1 调色板型的文件，第一级的数据是 `mip`（索引，加上透明度板）。
fn blp1_palette(w: u32, h: u32, alpha_bits: u32, palette: &[[u8; 4]], mip: &[u8]) -> Vec<u8> {
    let mut v = vec![0; 1180];
    put(&mut v, 0, b"BLP1");
    put(&mut v, 4, &1u32.to_le_bytes());
    put(&mut v, 8, &alpha_bits.to_le_bytes());
    put(&mut v, 12, &w.to_le_bytes());
    put(&mut v, 16, &h.to_le_bytes());
    put(&mut v, 28, &1180u32.to_le_bytes());
    put(&mut v, 92, &(mip.len() as u32).to_le_bytes());
    for (i, color) in palette.iter().enumerate() {
        put(&mut v, 156 + 4 * i, color);
    }
    v.extend(mip);
    v
}

/// BLP2 的文件：`encoding` 1 调色板、2 DXT、3 BGRA；`mip` 是第一级的数据；调色板（用得到时）是 `palette`。
fn blp2(
    encoding: u8,
    alpha_bits: u8,
    alpha_encoding: u8,
    (w, h): (u32, u32),
    palette: &[[u8; 4]],
    mip: &[u8],
) -> Vec<u8> {
    let mut v = vec![0; 1172];
    put(&mut v, 0, b"BLP2");
    put(&mut v, 4, &1u32.to_le_bytes());
    v[8] = encoding;
    v[9] = alpha_bits;
    v[10] = alpha_encoding;
    v[11] = 1;
    put(&mut v, 12, &w.to_le_bytes());
    put(&mut v, 16, &h.to_le_bytes());
    put(&mut v, 20, &1172u32.to_le_bytes());
    put(&mut v, 84, &(mip.len() as u32).to_le_bytes());
    for (i, color) in palette.iter().enumerate() {
        put(&mut v, 148 + 4 * i, color);
    }
    v.extend(mip);
    v
}

/// 四个颜色的调色板（B、G、R、A）：红、绿、蓝，还有一个第四字节随便写的（该被无视）。
const PALETTE: [[u8; 4]; 4] = [
    [0, 0, 255, 0],
    [0, 255, 0, 0],
    [255, 0, 0, 0],
    [10, 20, 30, 77],
];
/// 调色板各项对应的 RGB。
const COLORS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [30, 20, 10]];
/// 3×3 的索引：9 个像素，透明度板的各种位数都装不满整数个字节，正好查位序。
const INDICES: [u8; 9] = [0, 1, 2, 3, 0, 1, 2, 3, 0];

/// 3×3 的图，颜色按 [`INDICES`]，透明度是 `alpha`。
fn paletted_expectation(alpha: [u8; 9]) -> Bitmap {
    let rgba: Vec<[u8; 4]> = INDICES
        .iter()
        .zip(alpha)
        .map(|(&i, a)| {
            let [r, g, b] = COLORS[usize::from(i)];
            [r, g, b, a]
        })
        .collect();
    expected(3, 3, &rgba)
}

/// 索引接上透明度板。
fn with_plane(plane: &[u8]) -> Vec<u8> {
    [&INDICES[..], plane].concat()
}

// ---- 别的工具写出来的真实样本 ----

#[test]
fn pillow_samples_match_their_references() {
    // Pillow 自己的解码器解出来的图；DXT 的 5、6 位通道它不补低位（我们按标准补，所以差几级）
    assert_matches(
        "blp1_jpeg",
        sample!("blp1_jpeg.blp"),
        sample!("blp1_jpeg.png"),
        3,
    );
    assert_matches(
        "blp2_dxt1",
        sample!("blp2_dxt1.blp"),
        sample!("blp2_dxt1.png"),
        8,
    );
    assert_matches(
        "blp2_dxt1a",
        sample!("blp2_dxt1a.blp"),
        sample!("blp2_dxt1a.png"),
        8,
    );
    assert_matches(
        "blp2_raw",
        sample!("blp2_raw.blp"),
        sample!("blp2_raw.png"),
        0,
    );
}

#[test]
fn the_one_bit_alpha_of_dxt1_is_kept_only_when_the_header_says_so() {
    let with_alpha = picture(sample!("blp2_dxt1a.blp"));
    let transparent = with_alpha.px.iter().filter(|&&p| p >> 24 == 0).count();
    assert!(transparent > 0, "样本里该有透明的像素");
    // 把头里的透明度位数改成 0：同一份数据，整张图不透明
    let mut opaque_header = sample!("blp2_dxt1a.blp").to_vec();
    opaque_header[9] = 0;
    let opaque = picture(&opaque_header);
    assert!(opaque.px.iter().all(|&p| p >> 24 == 0xFF));
    assert!(opaque.opaque);
}

#[test]
fn war3net_samples_are_the_same_picture_in_four_storages() {
    let source = sample!("color.png");
    // 调色板型无损，与来源图一模一样；DXT5 的色块都是纯色，也无损
    assert_matches(
        "BLP1 调色板",
        sample!("colorPalettedMip8Blp1.blp"),
        source,
        0,
    );
    assert_matches(
        "BLP2 调色板",
        sample!("colorPalettedMip8Blp2.blp"),
        source,
        0,
    );
    assert_matches("BLP2 DXT5", sample!("colorDxtMip8Blp2.blp"), source, 0);
    // JPEG（质量 75）有损，在笔画边缘上有误差；只看远离边缘的点：五条纵纹的颜色都对
    let jpeg = picture(sample!("colorJpg75Mip8Blp1.blp"));
    let want = picture(source);
    let mut checked = 0;
    for y in (8..120).step_by(16) {
        for x in 0..jpeg.w {
            let near_edge = [-3isize, 3].iter().any(|&dx| {
                let nx = (x as isize + dx).clamp(0, jpeg.w as isize - 1) as usize;
                want.px[y * want.w + nx] != want.px[y * want.w + x]
            });
            if near_edge {
                continue;
            }
            let (got, exact) = (jpeg.px[y * jpeg.w + x], want.px[y * want.w + x]);
            let worst = (0..4)
                .map(|i| ((got >> (8 * i)) & 0xFF).abs_diff((exact >> (8 * i)) & 0xFF))
                .max()
                .unwrap_or(0);
            assert!(
                worst <= 24,
                "({x}, {y}): {got:#010X} 与 {exact:#010X} 相差 {worst}"
            );
            checked += 1;
        }
    }
    assert!(checked > 200, "只对了 {checked} 个点");
}

#[test]
fn war3net_map_preview_matches_its_picture() {
    // 魔兽争霸 III 的地图预览（BLP1 的 JPEG，不透明），参考图是 War3Net 解出来的
    assert_matches("map101", sample!("map101.blp"), sample!("map101.png"), 3);
}

#[test]
fn warcraft_rs_palette_samples_are_exact() {
    // 2×2 与 2×3 的小图：一个像素全透明，其余不透明（透明度板是 8 位的）
    assert_matches(
        "test_simple_with_alpha",
        sample!("test_simple_with_alpha.blp"),
        sample!("test_image_source.png"),
        0,
    );
    assert_matches(
        "test_rect_with_alpha",
        sample!("test_rect_with_alpha.blp"),
        sample!("test_image_source_rect.png"),
        0,
    );
    // 没有透明度时整张图不透明：来源图里透明的那个像素是黑的
    let got = picture(sample!("test_simple_without_alpha.blp"));
    let source = picture(sample!("test_image_source.png"));
    let (first, second) = (got.px[0], got.px[1]);
    assert_eq!(first, source.px[0]);
    assert_eq!(
        second, 0xFF00_0000,
        "没有透明度的调色板型，第二个像素是不透明的黑"
    );
    assert!(got.opaque);
}

#[test]
fn warcraft_rs_jpeg_samples_keep_their_alpha() {
    // 2×3，不透明：与来源图相差不多（JPEG 有损，这么小的图误差更明显：这个样本最多差 29）
    let rect = picture(sample!("test_rect_without_alpha.blp"));
    let rect_source = picture(sample!("test_image_source_rect_no_alpha.png"));
    assert!(worst_difference(&rect, &rect_source) <= 32);
    assert!(rect.opaque);
    // 2×2，带透明度：第二个像素是全透明的（透明度就是第四个分量），别的不透明
    let with_alpha = picture(sample!("test_simple_jpg.blp"));
    let alpha: Vec<u32> = with_alpha.px.iter().map(|p| p >> 24).collect();
    assert!(alpha[1] <= 8, "该是透明的：{alpha:?}");
    assert!(
        alpha[0] >= 247 && alpha[2] >= 247 && alpha[3] >= 247,
        "该是不透明的：{alpha:?}"
    );
    // 同一份数据，头里的透明度位数写成 0：第四个分量不再当透明度，整张图不透明
    let mut opaque_header = sample!("test_simple_jpg.blp").to_vec();
    put(&mut opaque_header, 8, &0u32.to_le_bytes());
    let opaque = picture(&opaque_header);
    assert!(opaque.px.iter().all(|&p| p >> 24 == 0xFF));
}

#[test]
fn a_jpeg_whose_size_differs_from_the_header_is_shown_with_a_note() {
    let mut data = sample!("test_simple_jpg.blp").to_vec();
    put(&mut data, 12, &4u32.to_le_bytes());
    let d = decode_any(&data).unwrap();
    assert_eq!(
        d.note.as_deref(),
        Some("头里写的尺寸是 4×2，JPEG 里的是 2×2，按 JPEG 里的显示")
    );
    let shown = still(d);
    assert_eq!((shown.w, shown.h), (2, 2));
    // 尺寸对得上就没有说明
    assert!(decode_any(sample!("test_simple_jpg.blp"))
        .unwrap()
        .note
        .is_none());
}

// ---- 手工拼的文件 ----

#[test]
fn palette_alpha_planes_are_packed_low_bits_first() {
    // 1 位：像素 0 在字节 0 的最低位；9 个像素占 2 个字节
    let bits: [u8; 9] = [1, 0, 1, 1, 0, 0, 1, 1, 0];
    let plane = [0b1100_1101, 0];
    let want = paletted_expectation(bits.map(|b| b * 255));
    let one = blp1_palette(3, 3, 1, &PALETTE, &with_plane(&plane));
    assert_eq!(picture(&one).px, want.px);
    let two = blp2(1, 1, 0, (3, 3), &PALETTE, &with_plane(&plane));
    assert_eq!(picture(&two).px, want.px);

    // 4 位：像素 0 在字节 0 的低半字节；9 个像素占 5 个字节，乘 17 铺满 0 到 255
    let nibbles: [u8; 9] = [0, 1, 2, 3, 4, 5, 6, 15, 8];
    let plane = [0x10, 0x32, 0x54, 0xF6, 0x08];
    let want = paletted_expectation(nibbles.map(|n| n * 17));
    let one = blp1_palette(3, 3, 4, &PALETTE, &with_plane(&plane));
    assert_eq!(picture(&one).px, want.px);
    let two = blp2(1, 4, 0, (3, 3), &PALETTE, &with_plane(&plane));
    assert_eq!(picture(&two).px, want.px);

    // 8 位：一个像素一个字节，255 不透明
    let bytes: [u8; 9] = [255, 0, 128, 7, 8, 9, 10, 11, 12];
    let want = paletted_expectation(bytes);
    let one = blp1_palette(3, 3, 8, &PALETTE, &with_plane(&bytes));
    assert_eq!(picture(&one).px, want.px);
    let two = blp2(1, 8, 0, (3, 3), &PALETTE, &with_plane(&bytes));
    assert_eq!(picture(&two).px, want.px);

    // 没有透明度：没有板，整张图不透明，调色板第四个字节无视
    let want = paletted_expectation([255; 9]);
    let one = blp1_palette(3, 3, 0, &PALETTE, &INDICES);
    assert_eq!(picture(&one).px, want.px);
    let two = blp2(1, 0, 0, (3, 3), &PALETTE, &INDICES);
    assert_eq!(picture(&two).px, want.px);
    assert!(picture(&two).opaque);
}

#[test]
fn uncompressed_bgra_is_stored_blue_first() {
    let bgra = [1, 2, 3, 255, 4, 5, 6, 128, 7, 8, 9, 0, 10, 11, 12, 255];
    let data = blp2(3, 8, 8, (2, 2), &[], &bgra);
    let want = expected(
        2,
        2,
        &[
            [3, 2, 1, 255],
            [6, 5, 4, 128],
            [9, 8, 7, 0],
            [12, 11, 10, 255],
        ],
    );
    assert_eq!(picture(&data).px, want.px);
}

/// 一个 4×4 的 DXT 块的颜色部分：两个端点与 16 个 2 位的索引（前几个像素的）。
fn color_half(c0: u16, c1: u16, indices: u32) -> Vec<u8> {
    [c0.to_le_bytes(), c1.to_le_bytes()]
        .concat()
        .into_iter()
        .chain(indices.to_le_bytes())
        .collect()
}

#[test]
fn dxt1_blocks_and_the_alpha_bits() {
    // 红、蓝两个端点，c0 > c1：四色模式，索引 0、1、2、3 依次是红、蓝、2/3 红加 1/3 蓝、1/3 红加 2/3 蓝
    let four = color_half(0xF800, 0x001F, 0b11_10_01_00);
    let d = picture(&blp2(2, 0, 0, (4, 4), &[], &four));
    let [red, blue, mix_a, mix_b] = [d.px[0], d.px[1], d.px[2], d.px[3]];
    assert_eq!([red, blue], [0xFFFF_0000, 0xFF00_00FF]);
    let (red_of, blue_of) = (|p: u32| (p >> 16) & 0xFF, |p: u32| p & 0xFF);
    assert!(red_of(mix_a) > blue_of(mix_a), "{mix_a:#X}");
    assert!(red_of(mix_b) < blue_of(mix_b), "{mix_b:#X}");
    // c0 <= c1：三色模式，索引 3 是透明的黑；头里说有 1 位透明度时才透明，否则是不透明的黑
    let three = color_half(0x001F, 0xF800, 0b11_10_01_00);
    let with = picture(&blp2(2, 1, 0, (4, 4), &[], &three));
    assert_eq!(with.px[3], 0, "有 1 位透明度：索引 3 透明");
    let without = picture(&blp2(2, 0, 0, (4, 4), &[], &three));
    assert_eq!(
        without.px[3], 0xFF00_0000,
        "没有透明度：索引 3 是不透明的黑"
    );
    assert_eq!(with.px[..3], without.px[..3]);
}

#[test]
fn dxt3_alpha_is_four_bits_low_nibble_first() {
    // 16 个像素每个 4 位：像素 0 是 0xF，像素 1 是 0，像素 2 是 8，像素 3 是 1
    let mut block = vec![0x0F, 0x18, 0, 0, 0, 0, 0, 0];
    block.extend(color_half(0xFFFF, 0xFFFF, 0));
    let d = picture(&blp2(2, 8, 1, (4, 4), &[], &block));
    let alpha: Vec<u32> = d.px.iter().map(|p| p >> 24).collect();
    assert_eq!(alpha[..4], [255, 0, 136, 17]);
    // 颜色是白的：预乘之后的各通道等于透明度
    assert_eq!(d.px[2], 0x8888_8888);
}

#[test]
fn dxt5_alpha_has_two_modes() {
    // a0 <= a1：六个插值加上 0 与 255 两个固定值；索引 0、1、6、7
    let mut block = vec![10, 20, 0x88, 0x0F, 0, 0, 0, 0];
    block.extend(color_half(0xFFFF, 0xFFFF, 0));
    let d = picture(&blp2(2, 8, 7, (4, 4), &[], &block));
    let alpha: Vec<u32> = d.px.iter().map(|p| p >> 24).collect();
    assert_eq!(alpha[..4], [10, 20, 0, 255]);
}

#[test]
fn odd_sizes_crop_the_blocks() {
    // 5×3 的 DXT1：2×1 个块（16 字节），多出来的像素丢掉
    let mut blocks = color_half(0xF800, 0xF800, 0);
    blocks.extend(color_half(0x07E0, 0x07E0, 0));
    let d = picture(&blp2(2, 0, 0, (5, 3), &[], &blocks));
    assert_eq!((d.w, d.h), (5, 3));
    assert_eq!(d.px[0], 0xFFFF_0000);
    assert_eq!(d.px[3], 0xFFFF_0000);
    assert_eq!(d.px[4], 0xFF00_FF00);
    assert_eq!(d.px[14], 0xFF00_FF00);
}

// ---- 坏文件 ----

#[test]
fn bad_headers_are_explained() {
    // BLP0：mipmap 在旁边的文件里
    assert!(reason(decode(b"BLP0........")).contains(".b00"));
    // 认不出的内容类型、类型、编码、DXT 变体
    let mut data = blp1_palette(1, 1, 0, &PALETTE, &[0]);
    put(&mut data, 4, &7u32.to_le_bytes());
    assert!(reason(decode(&data)).contains("内容类型 7"));
    let mut data = blp2(2, 0, 0, (4, 4), &[], &[0; 8]);
    put(&mut data, 4, &0u32.to_le_bytes());
    assert!(reason(decode(&data)).contains("类型 0"));
    data = blp2(9, 0, 0, (4, 4), &[], &[0; 8]);
    assert!(reason(decode(&data)).contains("编码 9"));
    data = blp2(2, 0, 3, (4, 4), &[], &[0; 8]);
    assert!(reason(decode(&data)).contains("DXT 变体 3"));
    // 调色板型认的透明度位数只有 0、1、4、8
    let data = blp1_palette(2, 2, 2, &PALETTE, &[0; 8]);
    assert!(reason(decode(&data)).contains("透明度位数 2"));
    // 尺寸为 0
    let data = blp2(3, 8, 8, (0, 4), &[], &[]);
    assert!(reason(decode(&data)).contains("尺寸"));
    // 头不全
    assert!(reason(decode(b"BLP2")).contains("截断"));
    // 魔数不对
    assert!(matches!(decode(b"BLP3"), Err(Error::Unrecognized)));
    assert!(matches!(decode(b"BL"), Err(Error::Unrecognized)));
}

#[test]
fn a_jpeg_that_is_not_four_components_is_refused() {
    // 普通的三分量 JPEG 当 BLP 的数据：说明白要四个
    let plain = include_bytes!("../../../tests/fixtures/gradient.jpg") as &[u8];
    let mut data = blp1_palette(8, 8, 0, &PALETTE, plain);
    put(&mut data, 4, &0u32.to_le_bytes());
    // 内容类型 0：共用的头长度写 0（156 起的 4 个字节本来是调色板的头 4 个字节，这里是 PALETTE 的第一项）
    put(&mut data, 156, &0u32.to_le_bytes());
    assert!(reason(decode(&data)).contains("四个分量"));
}

#[test]
fn absurd_sizes_fail_without_allocating() {
    for (encoding, alpha_encoding) in [(1, 0), (2, 0), (2, 1), (2, 7), (3, 0)] {
        let data = blp2(encoding, 8, alpha_encoding, (65535, 65535), &[], &[]);
        assert!(
            reason(decode(&data)).contains("尺寸过大"),
            "编码 {encoding}"
        );
    }
    // 尺寸还能收，但数据不够
    let data = blp2(3, 8, 0, (4096, 1), &[], &[0; 16]);
    assert!(reason(decode(&data)).contains("截断"));
    // 第一级的位置或长度大得离谱
    let mut data = blp2(3, 8, 0, (1, 1), &[], &[0; 4]);
    put(&mut data, 20, &u32::MAX.to_le_bytes());
    let why = reason(decode(&data));
    assert!(why.contains("截断") || why.contains("太大"), "{why}");
    put(&mut data, 84, &u32::MAX.to_le_bytes());
    put(&mut data, 20, &1172u32.to_le_bytes());
    let why = reason(decode(&data));
    assert!(why.contains("截断") || why.contains("太大"), "{why}");
}

#[test]
fn every_truncation_of_a_real_file_fails() {
    // 第一级之前、之中少任何一个字节都解不出来（后面更小的 mipmap 缺了不碍事）
    let mip0_end = |data: &[u8], tables: usize| {
        let at = u32::from_le_bytes(data[tables..tables + 4].try_into().unwrap()) as usize;
        let len = u32::from_le_bytes(data[tables + 64..tables + 68].try_into().unwrap()) as usize;
        at + len
    };
    let blp2_files = [
        sample!("blp2_dxt1a.blp"),
        sample!("colorPalettedMip8Blp2.blp"),
    ];
    let blp1_files = [
        sample!("test_simple_with_alpha.blp"),
        sample!("test_rect_with_alpha.blp"),
        sample!("test_simple_jpg.blp"),
        sample!("colorPalettedMip8Blp1.blp"),
    ];
    for (files, tables) in [
        (&blp2_files[..], BLP2_TABLES),
        (&blp1_files[..], BLP1_TABLES),
    ] {
        for data in files {
            let end = mip0_end(data, tables);
            assert!(decode(&data[..end]).is_ok());
            for len in 0..end {
                assert!(decode(&data[..len]).is_err(), "{len} 字节不该解得出来");
            }
        }
    }
}

#[test]
fn damaged_samples_fail_without_hanging() {
    // Pillow 的读取器曾被这些文件拖得停不下来
    let samples: [&[u8]; 8] = [
        sample!("blp1_jpeg2.blp"),
        sample!("timeout-060745d3f534ad6e4128c51d336ea5489182c69d.blp"),
        sample!("timeout-31c8f86233ea728339c6e586be7af661a09b5b98.blp"),
        sample!("timeout-60d8b7c8469d59fc9ffff6b3a3dc0faeae6ea8ee.blp"),
        sample!("timeout-8073b430977660cdd48d96f6406ddfd4114e69c7.blp"),
        sample!("timeout-bba4f2e026b5786529370e5dfe9a11b1bf991f07.blp"),
        sample!("timeout-d6ec061c4afdef39d3edf6da8927240bb07fe9b7.blp"),
        sample!("timeout-ef9112a065e7183fa7faa2e18929b03e44ee16bf.blp"),
    ];
    for (i, data) in samples.iter().enumerate() {
        assert!(decode_any(data).is_err(), "第 {i} 个损坏样本不该解得出来");
    }
}

#[test]
fn sniffing_goes_by_the_magic() {
    let data = blp2(3, 8, 8, (1, 1), &[], &[1, 2, 3, 4]);
    assert_eq!(sniff(&data, None), Some(Kind::Blp));
    // 扩展名不管事
    assert_eq!(sniff(&data, Some("png")), Some(Kind::Blp));
    assert_eq!(sniff(&data[..3], Some("blp")), None);
    // 扩展名一样的 GNOME Blueprint 界面描述是文本：不认，说没认出来
    let blueprint =
        b"using Gtk 4.0;\n\ntemplate $Window: Gtk.ApplicationWindow {\n  title: _(\"Hi\");\n}\n";
    assert_eq!(sniff(blueprint, Some("blp")), None);
    assert!(matches!(decode_any(blueprint), Err(Error::Unrecognized)));
    assert!(is_image_ext("blp"));
}

#[test]
fn first_picture_of_a_hand_made_file_is_what_the_helper_says() {
    // 帮手本身别写错：调色板的前三项是红、绿、蓝
    let data = blp1_palette(3, 1, 0, &PALETTE, &[0, 1, 2]);
    let d = picture(&data);
    assert_eq!(d.px, [OPAQUE[0], 0xFF00_FF00, OPAQUE[1]]);
}
