use super::super::tonemap::srgb8;
use super::*;

const FOURCC: u32 = 0x4;
const RGB: u32 = 0x40;
const ALPHAPIXELS: u32 = 0x1;
const ALPHA: u32 = 0x2;
const LUMINANCE: u32 = 0x2_0000;

/// 魔数加 124 字节的头。
fn header(w: u32, h: u32, pf_flags: u32, fourcc: &[u8; 4], bits: u32, masks: [u32; 4]) -> Vec<u8> {
    let mut v = b"DDS ".to_vec();
    v.extend(124u32.to_le_bytes());
    v.extend(0x1007u32.to_le_bytes()); // 标志：CAPS | HEIGHT | WIDTH | PIXELFORMAT
    v.extend(h.to_le_bytes());
    v.extend(w.to_le_bytes());
    v.extend(0u32.to_le_bytes()); // 行距 / 线性大小
    v.extend(1u32.to_le_bytes()); // 深度
    v.extend(1u32.to_le_bytes()); // mipmap 级数
    v.extend([0; 44]);
    v.extend(32u32.to_le_bytes());
    v.extend(pf_flags.to_le_bytes());
    v.extend(fourcc);
    v.extend(bits.to_le_bytes());
    for m in masks {
        v.extend(m.to_le_bytes());
    }
    v.extend(0x1000u32.to_le_bytes()); // caps：TEXTURE
    v.extend([0; 16]); // caps2..4、保留
    assert_eq!(v.len(), 128);
    v
}

fn compressed(w: u32, h: u32, code: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut f = header(w, h, FOURCC, code, 0, [0; 4]);
    f.extend(payload);
    f
}

fn dx10(w: u32, h: u32, dxgi: u32, misc: u32, array: u32, misc2: u32, payload: &[u8]) -> Vec<u8> {
    let mut f = header(w, h, FOURCC, b"DX10", 0, [0; 4]);
    for v in [dxgi, 3, misc, array, misc2] {
        f.extend(v.to_le_bytes());
    }
    f.extend(payload);
    f
}

fn decoded(data: &[u8]) -> Decoded {
    decode(data).unwrap_or_else(|e| panic!("{e:?}"))
}

fn message(data: &[u8]) -> String {
    match decode(data) {
        Err(Error::Failed(msg)) => msg,
        Err(Error::Unrecognized) => "Unrecognized".into(),
        Ok(_) => panic!("本该失败"),
    }
}

fn pixels(d: &Decoded) -> Vec<u32> {
    d.frames[0].bmp.px.clone()
}

/// 非预乘的 RGBA 像素 → 位图里的预乘 ARGB。
fn argb(rgba: [u8; 4]) -> u32 {
    Bitmap::from_rgba8(1, 1, &rgba).px[0]
}

/// 一个 BC1 颜色块：两个端点，16 个像素的下标按 `index(i)` 取。
fn bc1_block(c0: u16, c1: u16, index: impl Fn(usize) -> u32) -> Vec<u8> {
    let mut b = c0.to_le_bytes().to_vec();
    b.extend(c1.to_le_bytes());
    let indices: u32 = (0..16).map(|i| (index(i) & 3) << (2 * i)).sum();
    b.extend(indices.to_le_bytes());
    b
}

/// 一个 BC4 单通道块。
fn bc4_block(a0: u8, a1: u8, index: impl Fn(usize) -> u64) -> Vec<u8> {
    let bits: u64 = (0..16).map(|i| (index(i) & 7) << (3 * i)).sum();
    let mut b = vec![a0, a1];
    b.extend(&bits.to_le_bytes()[..6]);
    b
}

const RED565: u16 = 0xF800;
const BLUE565: u16 = 0x001F;

#[test]
fn bc1_four_colors_and_the_transparent_one() {
    // c0 > c1：端点加两个三等分点
    let f = compressed(4, 4, b"DXT1", &bc1_block(RED565, BLUE565, |i| i as u32 % 4));
    let d = decoded(&f);
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (4, 4));
    assert!(d.frames[0].bmp.opaque);
    let want = [[255, 0, 0], [0, 0, 255], [170, 0, 85], [85, 0, 170]]
        .map(|[r, g, b]| argb([r, g, b, 255]));
    assert_eq!(&pixels(&d)[..4], &want);
    assert_eq!(&pixels(&d)[12..], &want);

    // c0 <= c1：端点、中点和全透明
    let f = compressed(4, 4, b"DXT1", &bc1_block(BLUE565, RED565, |i| i as u32 % 4));
    let d = decoded(&f);
    assert!(!d.frames[0].bmp.opaque);
    assert_eq!(
        &pixels(&d)[..4],
        &[
            argb([0, 0, 255, 255]),
            argb([255, 0, 0, 255]),
            argb([127, 0, 127, 255]),
            0
        ]
    );
}

#[test]
fn the_color_part_of_bc2_and_bc3_has_no_transparent_color() {
    // c0 < c1，下标 3：BC1 里是透明，BC2 / BC3 里是第二个三等分点 (170, 0, 85)
    let color = bc1_block(BLUE565, RED565, |_| 3);
    let mut bc2 = vec![0xFF; 8];
    bc2.extend(&color);
    let mut bc3 = bc4_block(255, 255, |_| 0);
    bc3.extend(&color);
    for (code, block) in [(b"DXT3", bc2), (b"DXT5", bc3)] {
        let d = decoded(&compressed(4, 4, code, &block));
        assert!(d.frames[0].bmp.opaque);
        assert!(
            pixels(&d).iter().all(|&p| p == argb([170, 0, 85, 255])),
            "{code:?}"
        );
    }
}

#[test]
fn bc2_has_explicit_four_bit_alpha() {
    // 像素 i 的透明度是 i·17；颜色是纯红，预乘之后红色分量等于透明度
    let mut block: Vec<u8> = (0..8).map(|k| (2 * k) | (2 * k + 1) << 4).collect();
    block.extend(bc1_block(RED565, RED565, |_| 0));
    let d = decoded(&compressed(4, 4, b"DXT3", &block));
    for (i, p) in pixels(&d).into_iter().enumerate() {
        let a = (i * 17) as u32;
        assert_eq!(p, a << 24 | a << 16, "像素 {i}");
    }
}

#[test]
fn bc3_alpha_interpolates_in_both_modes() {
    let red = bc1_block(RED565, RED565, |_| 0);
    for (a0, a1, table) in [
        // a0 > a1：端点加六个七等分点
        (255, 0, [255, 0, 218, 182, 145, 109, 72, 36]),
        // a0 <= a1：端点加四个五等分点，再加 0 与 255
        (0, 255, [0, 255, 51, 102, 153, 204, 0, 255]),
    ] {
        let mut block = bc4_block(a0, a1, |i| i as u64 % 8);
        block.extend(&red);
        let d = decoded(&compressed(4, 4, b"DXT5", &block));
        for (i, p) in pixels(&d).into_iter().enumerate() {
            assert_eq!(p >> 24, table[i % 8], "a0={a0} 像素 {i}");
        }
    }
}

#[test]
fn premultiplied_variants_keep_their_colors() {
    // DXT4 的颜色已经乘过透明度：半透明的 (64, 0, 0) 就是 (64, 0, 0, 128)，而 DXT5 里要先乘
    let mut block = bc4_block(128, 128, |_| 0);
    block.extend(bc1_block(0x4000, 0x4000, |_| 0)); // 565 的 (66, 0, 0)
    let straight = pixels(&decoded(&compressed(4, 4, b"DXT5", &block)))[0];
    let premul = pixels(&decoded(&compressed(4, 4, b"DXT4", &block)))[0];
    assert_eq!(premul >> 16 & 0xFF, 66);
    assert!(straight >> 16 & 0xFF < 66);
}

#[test]
fn bc4_is_gray_and_bc5_rebuilds_the_normal() {
    let d = decoded(&compressed(4, 4, b"ATI1", &bc4_block(200, 100, |_| 0)));
    assert!(pixels(&d).iter().all(|&p| p == argb([200, 200, 200, 255])));

    // x = y = 128 即 (+0.004, +0.004)：z 几乎是 1
    let mut block = bc4_block(128, 128, |_| 0);
    block.extend(bc4_block(128, 128, |_| 0));
    let d = decoded(&compressed(4, 4, b"ATI2", &block));
    assert!(pixels(&d).iter().all(|&p| p == argb([128, 128, 255, 255])));
    // x = 255、y = 127：长度已超过 1，z 取 0 → 128
    let mut block = bc4_block(255, 255, |_| 0);
    block.extend(bc4_block(127, 127, |_| 0));
    let d = decoded(&compressed(4, 4, b"BC5U", &block));
    assert_eq!(pixels(&d)[0], argb([255, 127, 128, 255]));
}

#[test]
fn signed_bc4_and_bc5_map_minus_one_to_one_onto_the_byte_range() {
    let gray = |v: u8| argb([v, v, v, 255]);
    let check = |d: &Decoded, expect: [u8; 8]| {
        for (i, p) in pixels(d).iter().enumerate() {
            assert_eq!(*p, gray(expect[i % 8]), "像素 {i}");
        }
    };
    // 端点 +127（+1.0）与 −127（−1.0）：a0 > a1，八个值是端点加六个七等分点；下标依次是 0 到 7
    let ramp = bc4_block(127, 0x81, |i| i as u64 % 8);
    let d = decoded(&compressed(4, 4, b"BC4S", &ramp));
    check(&d, [255, 0, 219, 182, 146, 109, 73, 36]);
    // −128 与 −127 一样都是 −1.0
    let same = decoded(&compressed(
        4,
        4,
        b"BC4S",
        &bc4_block(127, 0x80, |i| i as u64 % 8),
    ));
    assert_eq!(pixels(&same), pixels(&d));
    // a0 <= a1：六个值（四个五等分点），下标 6、7 是 −1.0 与 +1.0
    let d = decoded(&dx10(
        4,
        4,
        81,
        0,
        1,
        0,
        &bc4_block(0x81, 127, |i| i as u64 % 8),
    ));
    check(&d, [0, 255, 51, 102, 153, 204, 0, 255]);
    // BC5S：全 0 是平坦的法线 (0, 0, 1)，摆进字节就是 (128, 128, 255)
    for d in [
        decoded(&compressed(4, 4, b"BC5S", &[0; 16])),
        decoded(&dx10(4, 4, 84, 0, 1, 0, &[0; 16])),
    ] {
        assert!(pixels(&d).iter().all(|&p| p == argb([128, 128, 255, 255])));
    }
    // x = +1、y = −1：长度已超过 1，z 取 0 → 128
    let mut block = bc4_block(127, 127, |_| 0);
    block.extend(bc4_block(0x81, 0x81, |_| 0));
    let d = decoded(&compressed(4, 4, b"BC5S", &block));
    assert_eq!(pixels(&d)[0], argb([255, 0, 128, 255]));
}

#[test]
fn bc6h_blocks_are_decoded_and_tone_mapped() {
    // 模式 11（无符号）：第一个端点 (495, 0, 0) 恰好是半精度的 (1.0, 0, 0)，下标全 0，整块纯红；
    // 5×3 的图占两块，超出图像的像素丢掉。TYPELESS 与 UF16 都按无符号读
    let red = (0b00011 | 495u128 << 5).to_le_bytes();
    for dxgi in [94, 95] {
        let d = decoded(&dx10(5, 3, dxgi, 0, 1, 0, &[red, red].concat()));
        assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (5, 3));
        assert!(d.note.is_none(), "普通范围的图像不该被压缩");
        assert_eq!(pixels(&d), [argb([255, 0, 0, 255]); 15]);
    }
    // 满幅的白（65504）远超普通范围：压缩后显示，并说明
    let white = (0b00011 | 1023u128 << 5 | 1023 << 15 | 1023 << 25).to_le_bytes();
    let d = decoded(&dx10(4, 4, 95, 0, 1, 0, &white));
    assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
    // 有符号（SF16）的版本：保留的模式（低 5 位 10011）解成黑
    let mut reserved = [0xFF; 16];
    reserved[0] = 0b1111_0011;
    let d = decoded(&dx10(4, 4, 96, 0, 1, 0, &reserved));
    assert!(pixels(&d).iter().all(|&p| p == argb([0, 0, 0, 255])));
}

#[test]
fn sizes_that_are_not_multiples_of_four_are_clipped() {
    // 5×3：两块，左边红、右边蓝，右边那块只有第一列在图里
    let mut data = bc1_block(RED565, RED565, |_| 0);
    data.extend(bc1_block(BLUE565, BLUE565, |_| 0));
    let d = decoded(&compressed(5, 3, b"DXT1", &data));
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (5, 3));
    let (red, blue) = (argb([255, 0, 0, 255]), argb([0, 0, 255, 255]));
    for row in pixels(&d).chunks(5) {
        assert_eq!(row, [red, red, red, red, blue]);
    }
}

/// 一个像素的整数格式：(标志, 位数, 四个掩码, 像素字节, 期望的非预乘 RGBA)。
#[test]
fn integer_formats_follow_their_masks() {
    type Case = (u32, u32, [u32; 4], &'static [u8], [u8; 4]);
    let cases: [Case; 9] = [
        // B8G8R8A8
        (
            RGB | ALPHAPIXELS,
            32,
            [0xFF0000, 0xFF00, 0xFF, 0xFF00_0000],
            &[0, 0, 255, 128],
            [255, 0, 0, 128],
        ),
        // X8R8G8B8：有 Alpha 掩码但没有 ALPHAPIXELS 标志，透明度不算数
        (
            RGB,
            32,
            [0xFF0000, 0xFF00, 0xFF, 0xFF00_0000],
            &[10, 20, 30, 77],
            [30, 20, 10, 255],
        ),
        // R8G8B8
        (
            RGB,
            24,
            [0xFF0000, 0xFF00, 0xFF, 0],
            &[1, 2, 3],
            [3, 2, 1, 255],
        ),
        // R5G6B5
        (
            RGB,
            16,
            [0xF800, 0x07E0, 0x001F, 0],
            &[0x1F, 0xF8],
            [255, 0, 255, 255],
        ),
        // A4R4G4B4
        (
            RGB | ALPHAPIXELS,
            16,
            [0x0F00, 0x00F0, 0x000F, 0xF000],
            &[0x00, 0x8F],
            [255, 0, 0, 136],
        ),
        // L8
        (LUMINANCE, 8, [0xFF, 0, 0, 0], &[77], [77, 77, 77, 255]),
        // L8A8
        (
            LUMINANCE | ALPHAPIXELS,
            16,
            [0x00FF, 0, 0, 0xFF00],
            &[100, 200],
            [100, 100, 100, 200],
        ),
        // A8：当作灰度看
        (ALPHA, 8, [0, 0, 0, 0xFF], &[150], [150, 150, 150, 255]),
        // 每个通道 5 位：满值 31 → 255，中间值按比例
        (
            RGB,
            16,
            [0x7C00, 0x03E0, 0x001F, 0],
            &[0x0F, 0x3C],
            [123, 0, 123, 255],
        ),
    ];
    for (flags, bits, masks, payload, want) in cases {
        let mut f = header(1, 1, flags, b"\0\0\0\0", bits, masks);
        f.extend(payload);
        assert_eq!(
            pixels(&decoded(&f)),
            [argb(want)],
            "标志 {flags:#X}，{bits} 位"
        );
    }
}

#[test]
fn a_header_row_pitch_larger_than_the_row_is_honored() {
    // 2×2 的 24 位图，行距 8（每行补 2 字节），补的字节里放不同的值，不该被当成像素
    let mut f = header(2, 2, RGB, b"\0\0\0\0", 24, [0xFF0000, 0xFF00, 0xFF, 0]);
    f[8..12].copy_from_slice(&0x100Fu32.to_le_bytes()); // 标志里加上 PITCH
    f[20..24].copy_from_slice(&8u32.to_le_bytes());
    f.extend([1, 2, 3, 4, 5, 6, 0xEE, 0xEE, 7, 8, 9, 10, 11, 12]);
    assert_eq!(
        pixels(&decoded(&f)),
        [[3, 2, 1], [6, 5, 4], [9, 8, 7], [12, 11, 10]].map(|[r, g, b]| argb([r, g, b, 255]))
    );
}

#[test]
fn typeless_formats_are_read_as_unorm() {
    let red = [argb([255, 0, 0, 255]); 16];
    for code in [70, 71, 72] {
        let f = dx10(4, 4, code, 0, 1, 0, &bc1_block(RED565, RED565, |_| 0));
        assert_eq!(pixels(&decoded(&f)), red, "DXGI {code}");
    }
    // R8G8B8A8_TYPELESS、B8G8R8A8_TYPELESS
    let f = dx10(1, 1, 27, 0, 1, 0, &[10, 20, 30, 255]);
    assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
    let f = dx10(1, 1, 90, 0, 1, 0, &[30, 20, 10, 255]);
    assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
}

#[test]
fn ten_bit_colors_with_two_bit_alpha() {
    // R10G10B10A2_UNORM：红 1023、绿 0、蓝 512（→ 127.6，四舍五入为 128）、透明度 3（满）
    let v: u32 = 1023 | 512 << 20 | 3 << 30;
    let f = dx10(1, 1, 24, 0, 1, 0, &v.to_le_bytes());
    assert_eq!(pixels(&decoded(&f)), [argb([255, 0, 128, 255])]);
    // 透明度 1（1/3）
    let v: u32 = 1023 | 1 << 30;
    let f = dx10(1, 1, 24, 0, 1, 0, &v.to_le_bytes());
    assert_eq!(pixels(&decoded(&f)), [argb([255, 0, 0, 85])]);
}
#[test]
fn dx10_header_formats() {
    // R8G8B8A8_UNORM
    let f = dx10(1, 1, 28, 0, 1, 0, &[10, 20, 30, 255]);
    assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
    // B8G8R8A8_UNORM_SRGB
    let f = dx10(1, 1, 91, 0, 1, 0, &[30, 20, 10, 255]);
    assert_eq!(pixels(&decoded(&f)), [argb([10, 20, 30, 255])]);
    // R8_UNORM
    let f = dx10(1, 1, 61, 0, 1, 0, &[99]);
    assert_eq!(pixels(&decoded(&f)), [argb([99, 99, 99, 255])]);
    // BC1_UNORM_SRGB，并且数据在 DX10 头之后
    let f = dx10(4, 4, 72, 0, 1, 0, &bc1_block(RED565, RED565, |_| 0));
    assert!(pixels(&decoded(&f))
        .iter()
        .all(|&p| p == argb([255, 0, 0, 255])));
    // BC5_UNORM
    let mut block = bc4_block(128, 128, |_| 0);
    block.extend(bc4_block(128, 128, |_| 0));
    let f = dx10(4, 4, 83, 0, 1, 0, &block);
    assert_eq!(pixels(&decoded(&f))[0], argb([128, 128, 255, 255]));
}

#[test]
fn dx10_alpha_mode_and_multiple_surfaces() {
    let mut block = bc4_block(128, 128, |_| 0);
    block.extend(bc1_block(0x4000, 0x4000, |_| 0));
    let straight = pixels(&decoded(&dx10(4, 4, 77, 0, 1, 0, &block)))[0];
    // 透明度模式 2：颜色已经乘过透明度
    let premul = pixels(&decoded(&dx10(4, 4, 77, 0, 1, 2, &block)))[0];
    assert!(straight >> 16 & 0xFF < premul >> 16 & 0xFF);

    let array = decoded(&dx10(1, 1, 28, 0, 3, 0, &[1, 2, 3, 255, 4, 5, 6, 255]));
    assert_eq!(array.note.as_deref(), Some("纹理数组，只显示第一张"));
    assert_eq!(pixels(&array), [argb([1, 2, 3, 255])]);
    let cube = decoded(&dx10(1, 1, 28, 4, 6, 0, &[1, 2, 3, 255]));
    assert_eq!(cube.note.as_deref(), Some("立方体贴图，只显示第一个面"));
    assert!(decoded(&dx10(1, 1, 28, 0, 1, 0, &[1, 2, 3, 255]))
        .note
        .is_none());
}

#[test]
fn legacy_cubemap_and_volume_notes() {
    let mut f = compressed(4, 4, b"DXT1", &bc1_block(RED565, RED565, |_| 0));
    f[112..116].copy_from_slice(&0x200u32.to_le_bytes());
    assert_eq!(
        decoded(&f).note.as_deref(),
        Some("立方体贴图，只显示第一个面")
    );
    f[112..116].copy_from_slice(&0x20_0000u32.to_le_bytes());
    f[24..28].copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(decoded(&f).note.as_deref(), Some("体积纹理，只显示第一层"));
}

#[test]
fn half_floats_convert_exactly() {
    assert_eq!(half(0x3C00), 1.0);
    assert_eq!(half(0xC000), -2.0);
    assert_eq!(half(0x3800), 0.5);
    assert_eq!(half(0x7BFF), 65504.0);
    assert_eq!(half(0x0001), (-24f32).exp2());
    assert_eq!(half(0x0400), (-14f32).exp2());
    assert_eq!(half(0x8000), 0.0);
    assert_eq!(half(0x7C00), f32::INFINITY);
    assert_eq!(half(0xFC00), f32::NEG_INFINITY);
    assert!(half(0x7E00).is_nan());
}

#[test]
fn float_formats_are_encoded_and_alpha_is_kept() {
    // R16G16B16A16_FLOAT：(0.5, 0.5, 0.5, 1.0) 与 (0.25, 0, 0, 0.5)
    let mut data = Vec::new();
    for v in [0x3800u16, 0x3800, 0x3800, 0x3C00, 0x3400, 0, 0, 0x3800] {
        data.extend(v.to_le_bytes());
    }
    let d = decoded(&dx10(2, 1, 10, 0, 1, 0, &data));
    assert!(d.note.is_none());
    let half_red = (u32::from(srgb8(0.25)) * 128 + 127) / 255;
    let gray = srgb8(0.5);
    assert_eq!(
        pixels(&d),
        [argb([gray, gray, gray, 255]), 128 << 24 | half_red << 16]
    );
    assert!(!d.frames[0].bmp.opaque);

    // 老式代号 114：单通道 R32F，灰度；数值超出 1 时压缩并说明
    let mut data = Vec::new();
    for v in [0.01f32, 0.5, 2.0, 400.0] {
        data.extend(v.to_le_bytes());
    }
    let d = decoded(&compressed(4, 1, &114u32.to_le_bytes(), &data));
    assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
    let gray: Vec<u32> = pixels(&d).iter().map(|p| p & 0xFF).collect();
    assert!(gray.windows(2).all(|w| w[0] < w[1]), "{gray:?}");

    // R32G32B32_FLOAT（DXGI 6）：三个通道
    let mut data = Vec::new();
    for v in [1.0f32, 0.0, 0.5] {
        data.extend(v.to_le_bytes());
    }
    assert_eq!(
        pixels(&decoded(&dx10(1, 1, 6, 0, 1, 0, &data))),
        [argb([255, 0, srgb8(0.5), 255])]
    );
}

#[test]
fn sixteen_bit_integer_channels() {
    // 老式代号 36：A16B16G16R16，每通道 16 位
    let mut data = Vec::new();
    for v in [0xFFFFu16, 0x8080, 0, 0xFFFF] {
        data.extend(v.to_le_bytes());
    }
    let d = decoded(&compressed(1, 1, &36u32.to_le_bytes(), &data));
    assert_eq!(pixels(&d), [argb([255, 128, 0, 255])]);
}

#[test]
fn bc7_blocks_are_decoded() {
    // 模式 6：端点 0 = (100, 50, 25, 127) 加 p 位 1（→ 201, 101, 51, 255），端点 1 全 0；
    // 下标全 0，整块都是端点 0。
    let mut v: u128 = 1 << 6;
    let mut at = 7;
    for (value, bits) in [
        (100u128, 7),
        (0, 7),
        (50, 7),
        (0, 7),
        (25, 7),
        (0, 7),
        (127, 7),
        (0, 7),
        (1, 1),
        (0, 1),
    ] {
        v |= value << at;
        at += bits;
    }
    let d = decoded(&dx10(4, 4, 98, 0, 1, 0, &v.to_le_bytes()));
    assert_eq!(pixels(&d), [argb([201, 101, 51, 255]); 16]);
    // 第一个字节为 0 的块是保留模式，解成透明的黑
    let d = decoded(&dx10(4, 4, 99, 0, 1, 0, &[0; 16]));
    assert_eq!(pixels(&d), [0; 16]);
}

#[test]
fn unsupported_and_broken_files_are_errors_not_panics() {
    // YUV、不认识的 FourCC 与 DXGI 格式：说明原因
    assert!(message(&compressed(4, 4, b"UYVY", &[0; 32])).contains("UYVY"));
    assert!(message(&dx10(4, 4, 999, 0, 1, 0, &[0; 16])).contains("999"));
    assert!(message(&header(1, 1, 0x200, b"\0\0\0\0", 16, [0; 4])).contains("YUV"));
    assert!(message(&header(1, 1, RGB, b"\0\0\0\0", 12, [0; 4])).contains("12 位"));
    // 头部、尺寸、数据不够
    assert!(message(b"DDS ").contains("截断"));
    let mut f = compressed(4, 4, b"DXT1", &[0; 8]);
    f[4] = 100;
    assert!(message(&f).contains("头的大小"));
    for (w, h) in [(0, 4), (4, 0), (1 << 20, 4)] {
        assert!(
            message(&compressed(w, h, b"DXT1", &[0; 8])).contains("尺寸"),
            "{w}×{h}"
        );
    }
    assert!(message(&compressed(8, 8, b"DXT1", &[0; 8])).contains("截断"));
    assert!(message(&dx10(2, 2, 28, 0, 1, 0, &[0; 15])).contains("截断"));
    assert!(message(&compressed(4, 4, b"DXT5", &[0; 8])).contains("截断"));
    assert!(message(&dx10(4, 4, 95, 0, 1, 0, &[0; 15])).contains("截断"));
    assert!(message(&compressed(4, 4, b"BC4S", &[0; 7])).contains("截断"));
    let mut f = compressed(4, 4, b"DX10", &[]);
    assert!(message(&f).contains("截断"), "DX10 头缺失");
    f.truncate(60);
    assert!(message(&f).contains("截断"));
    // 声称很大、数据却没有：在申请内存之前就被拒绝
    assert!(matches!(
        decode(&compressed(30000, 30000, b"DXT1", &[0; 8])),
        Err(Error::Failed(_))
    ));
    // 行距大得离谱：算出的数据量远超文件
    let mut f = header(2, 2, RGB, b"\0\0\0\0", 24, [0xFF0000, 0xFF00, 0xFF, 0]);
    f[8..12].copy_from_slice(&0x100Fu32.to_le_bytes());
    f[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    f.extend([0; 12]);
    assert!(message(&f).contains("截断"));
}

#[test]
fn sniffing() {
    assert!(is_dds(b"DDS |"));
    assert!(!is_dds(b"DDS"));
    assert!(matches!(decode(b"nope"), Err(Error::Unrecognized)));
}
