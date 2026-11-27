//! PVR 容器的测试：手拼的文件，像素是已知的。真实文件与独立实现的比对在 `real` 里。

use pikna_raster::Bitmap;

use super::super::format::{from_gl, from_vk};
use super::super::is_ktx;
use super::super::samples::{noise, Ktx1, Ktx2};
use super::super::tests::{
    bytes, expected, mirrored, opened, picture, pixels, refused, upside_down,
};
use super::samples::{self, ccz, legacy, Pvr3};
use super::*;
use crate::codec::{self, Kind};

/// 把图按通道名字的顺序（也就是内存里的顺序）排成字节；`l` 取红色，别的名字（`x`）补 0。
fn in_order(pic: &[[u8; 4]], names: &str) -> Vec<u8> {
    pic.iter()
        .flat_map(|&[r, g, b, a]| {
            names.bytes().map(move |name| match name {
                b'r' | b'l' | b'i' => r,
                b'g' => g,
                b'b' => b,
                b'a' => a,
                _ => 0,
            })
        })
        .collect()
}

fn opaque(pic: &[[u8; 4]]) -> Vec<[u8; 4]> {
    pic.iter().map(|&[r, g, b, _]| [r, g, b, 255]).collect()
}

// ───────────────────────────── 没压缩的像素 ─────────────────────────────

#[test]
fn whole_byte_channels_follow_the_order_of_the_names() {
    let pic = picture(5, 3);
    // (名字，应有的画面)：名字就是内存里的顺序；没有透明度的不透明，没有的通道（g、b）是 0
    let cases: [(&str, Vec<[u8; 4]>); 8] = [
        ("rgba", pic.clone()),
        ("bgra", pic.clone()),
        ("argb", pic.clone()),
        ("abgr", pic.clone()),
        ("rgb", opaque(&pic)),
        ("bgr", opaque(&pic)),
        ("rgbx", opaque(&pic)),
        (
            "rg",
            pic.iter().map(|&[r, g, _, _]| [r, g, 0, 255]).collect(),
        ),
    ];
    for (names, want) in cases {
        let bits = vec![8; names.len()];
        let file = Pvr3::plain(names.as_bytes(), &bits, 0, 5, 3).build(&in_order(&pic, names));
        let decoded = opened(&file);
        assert_eq!(decoded.format, "PVR");
        assert_eq!(decoded.note, None);
        assert_eq!(pixels(&decoded), expected(5, &want), "{names}");
    }
}

#[test]
fn gray_and_alpha_only_layouts() {
    let pic = picture(4, 3);
    let gray = |f: fn(&[u8; 4]) -> [u8; 4]| pic.iter().map(f).collect::<Vec<_>>();
    // (名字，位数，应有的画面)：单个红色与亮度都是灰度；只有透明度的当灰度显示；亮度加透明度
    #[allow(clippy::type_complexity)]
    let cases: [(&str, &[u8], Vec<[u8; 4]>); 5] = [
        ("l", &[8], gray(|&[r, ..]| [r, r, r, 255])),
        ("r", &[8], gray(|&[r, ..]| [r, r, r, 255])),
        ("i", &[8], gray(|&[r, ..]| [r, r, r, 255])),
        ("a", &[8], gray(|&[.., a]| [a, a, a, 255])),
        ("la", &[8, 8], gray(|&[r, _, _, a]| [r, r, r, a])),
    ];
    for (names, bits, want) in cases {
        let file = Pvr3::plain(names.as_bytes(), bits, 0, 4, 3).build(&in_order(&pic, names));
        assert_eq!(pixels(&opened(&file)), expected(4, &want), "{names}");
    }
}

#[test]
fn sixteen_bit_channels_keep_the_high_byte_of_each_value() {
    // 16 位的 UnsignedShortNorm：值 0xFFFF 是 255，0x8000 约是 128；小端
    let words =
        |values: &[u16]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let file = Pvr3::plain(b"rgba", &[16; 4], 4, 2, 1)
        .build(&words(&[0xFFFF, 0, 0, 0xFFFF, 0, 0xFFFF, 0x8000, 0xFFFF]));
    let decoded = opened(&file);
    assert_eq!(
        pixels(&decoded),
        expected(2, &[[255, 0, 0, 255], [0, 255, 128, 255]])
    );
}

#[test]
fn packed_pixels_put_the_first_named_channel_in_the_top_bits() {
    // 名字、位数、一个小端整数的值，和这个像素应有的颜色
    #[allow(clippy::type_complexity)]
    let cases: [(&str, &[u8], u64, [u8; 4]); 16] = [
        ("rgb", &[5, 6, 5], 0xF800, [255, 0, 0, 255]),
        ("rgb", &[5, 6, 5], 0x07E0, [0, 255, 0, 255]),
        ("rgb", &[5, 6, 5], 0x001F, [0, 0, 255, 255]),
        ("rgba", &[4, 4, 4, 4], 0xF00F, [255, 0, 0, 255]),
        ("rgba", &[4, 4, 4, 4], 0x0F0F, [0, 255, 0, 255]),
        ("rgba", &[4, 4, 4, 4], 0x00FF, [0, 0, 255, 255]),
        ("rgba", &[4, 4, 4, 4], 0x000F, [0, 0, 0, 255]),
        ("rgba", &[5, 5, 5, 1], 0xF801, [255, 0, 0, 255]),
        ("rgba", &[5, 5, 5, 1], 0xF800, [255, 0, 0, 0]),
        // 透明度在最高位
        ("argb", &[1, 5, 5, 5], 0xFC00, [255, 0, 0, 255]),
        ("argb", &[1, 5, 5, 5], 0x7C00, [255, 0, 0, 0]),
        // 填充位不是透明度
        ("rgbx", &[5, 5, 5, 1], 0xF800, [255, 0, 0, 255]),
        ("rgbx", &[5, 5, 5, 1], 0x0000, [0, 0, 0, 255]),
        // 10-10-10-2，装在 32 位里；红在最高的位置
        ("rgba", &[10, 10, 10, 2], 0xFFC0_0003, [255, 0, 0, 255]),
        ("rgba", &[10, 10, 10, 2], 0x003F_F000, [0, 255, 0, 0]),
        ("bgra", &[8, 8, 8, 8], 0x0000_00FF, [0, 0, 255, 0]),
    ];
    for (names, bits, value, want) in cases {
        let total: u32 = bits.iter().map(|&b| u32::from(b)).sum();
        let unit = value.to_le_bytes();
        let mut data = unit[..total as usize / 8].to_vec();
        data.truncate(total as usize / 8);
        let file = Pvr3::plain(names.as_bytes(), bits, 4, 1, 1).build(&data);
        let got = pixels(&opened(&file))[0];
        let want = Bitmap::from_rgba8(1, 1, &want).px[0];
        assert_eq!(got, want, "{names} {bits:?} {value:#X}");
    }
}

#[test]
fn float_pixels_look_the_same_as_in_ktx2() {
    // 同样的字节，PVR 里与 KTX2 里（vkFormat）是同一种格式的，画出来要一样（KTX2 的已经单独验证过）
    let cases: [(&str, &[u8], u32, u32, usize); 6] = [
        ("rgba", &[16; 4], 12, 97, 8),
        ("rgb", &[16; 3], 12, 90, 6),
        ("rg", &[16; 2], 12, 83, 4),
        ("r", &[16], 12, 76, 2),
        ("rgba", &[32; 4], 12, 109, 16),
        ("rgb", &[32; 3], 13, 106, 12),
    ];
    for (names, bits, channel, vk, size) in cases {
        let data = noise(5 * 3 * size, 9);
        let pvr = Pvr3::plain(names.as_bytes(), bits, channel, 5, 3).build(&data);
        let ktx = Ktx2::new(vk, 5, 3).build(&data);
        assert_eq!(
            pixels(&opened(&pvr)),
            pixels(&opened(&ktx)),
            "{names} {bits:?}"
        );
    }
    // R11G10B10 与 RGB9E5
    let data = noise(5 * 3 * 4, 10);
    let small = Pvr3::plain(b"bgr", &[10, 11, 11], 13, 5, 3).build(&data);
    assert_eq!(
        pixels(&opened(&small)),
        pixels(&opened(&Ktx2::new(122, 5, 3).build(&data)))
    );
    let shared = Pvr3::compressed(19, 5, 3).build(&data);
    assert_eq!(
        pixels(&opened(&shared)),
        pixels(&opened(&Ktx2::new(123, 5, 3).build(&data)))
    );
}

#[test]
fn float_pixels_beyond_the_screen_range_are_compressed_and_said() {
    // 半精度的 8.0（亮度超出屏幕范围）：压缩之后才能显示，并说明
    let eight = 0x4800u16.to_le_bytes();
    let data: Vec<u8> = [eight, eight, eight, 0x3C00u16.to_le_bytes()].concat();
    let decoded = opened(&Pvr3::plain(b"rgba", &[16; 4], 12, 1, 1).build(&data));
    assert!(decoded.note.is_some_and(|n| n.contains("亮度")), "要有说明");
}

// ───────────────────────────── 压缩的像素 ─────────────────────────────

#[test]
fn compressed_formats_look_the_same_as_in_ktx2() {
    // (PVR 的格式编号，通道类型，KTX2 的 vkFormat)。同样的块，装在两个容器里，画出来要一样
    let cases: [(u32, u32, u32); 20] = [
        (6, 0, 147),
        (7, 0, 133),
        (9, 0, 135),
        (11, 0, 137),
        (12, 0, 139),
        (12, 1, 140),
        (13, 0, 141),
        (13, 1, 142),
        (14, 13, 143),
        (14, 12, 144),
        (15, 0, 145),
        (22, 0, 147),
        (23, 0, 151),
        (24, 0, 149),
        (25, 0, 153),
        (25, 1, 154),
        (26, 0, 155),
        (26, 1, 156),
        // ASTC：4×4 与 12×12
        (27, 0, 157),
        (40, 0, 183),
    ];
    for (id, channel, vk) in cases {
        let size = from_vk(vk).unwrap().image_bytes(13, 11, 1);
        let data = noise(size, id + channel);
        let mut pvr = Pvr3::compressed(id, 13, 11);
        pvr.channel_type = channel;
        let ktx = Ktx2::new(vk, 13, 11);
        assert_eq!(
            pixels(&opened(&pvr.build(&data))),
            pixels(&opened(&ktx.build(&data))),
            "格式 {id}（通道类型 {channel}）与 vkFormat {vk}"
        );
    }
}

#[test]
fn the_other_astc_block_sizes_follow_the_same_order_as_the_graphics_apis() {
    // PVR 的编号 27 起，依次是 4×4、5×4、5×5、……、12×12，与 OpenGL、Vulkan 里的顺序一样
    for n in 0..14 {
        let texels = from_gl(0x93B0 + n, 0, 0).unwrap();
        let data = noise(texels.image_bytes(25, 19, 1), n);
        let pvr = Pvr3::compressed(27 + n, 25, 19).build(&data);
        let ktx = Ktx1::compressed(0x93B0 + n, 25, 19).build(&data);
        assert_eq!(pixels(&opened(&pvr)), pixels(&opened(&ktx)), "ASTC {n}");
    }
}

#[test]
fn dxt2_and_dxt4_keep_their_premultiplied_colors() {
    // DXT2 与 DXT4 是颜色已乘过透明度的 DXT3 与 DXT5：解出的颜色原样当作预乘的，不再乘一遍
    for (premultiplied, straight, size) in [(8, 9, 16), (10, 11, 16)] {
        let data = noise(size * 4, premultiplied);
        let a = opened(&Pvr3::compressed(premultiplied, 8, 8).build(&data));
        let b = opened(&Pvr3::compressed(straight, 8, 8).build(&data));
        assert_ne!(pixels(&a), pixels(&b), "格式 {premultiplied}");
        let mut flagged = Pvr3::compressed(straight, 8, 8);
        flagged.flags = 2;
        assert_eq!(pixels(&opened(&flagged.build(&data))), pixels(&a));
    }
}

#[test]
fn pvrtc_comes_out_the_same_in_every_container() {
    // 4 位与 2 位的 RGBA、RGB；GL、Vulkan 的各种叫法（含 sRGB），KTX1、KTX2、PVR 里一样
    let four = noise(16 * 8 / 2, 20);
    let two = noise(16 * 8 / 4, 21);
    let rgba4 = pixels(&opened(&Pvr3::compressed(3, 16, 8).build(&four))).to_vec();
    let rgb4 = pixels(&opened(&Pvr3::compressed(2, 16, 8).build(&four))).to_vec();
    let rgba2 = pixels(&opened(&Pvr3::compressed(1, 16, 8).build(&two))).to_vec();
    let rgb2 = pixels(&opened(&Pvr3::compressed(0, 16, 8).build(&two))).to_vec();
    assert_ne!(rgba4, rgb4, "RGB 版没有透明度，RGBA 版有");
    assert_ne!(rgba2, rgb2);
    for (gl, want, data) in [
        (0x8C02, &rgba4, &four),
        (0x8A57, &rgba4, &four),
        (0x8C00, &rgb4, &four),
        (0x8A55, &rgb4, &four),
        (0x8C03, &rgba2, &two),
        (0x8A56, &rgba2, &two),
        (0x8C01, &rgb2, &two),
        (0x8A54, &rgb2, &two),
    ] {
        let got = pixels(&opened(&Ktx1::compressed(gl, 16, 8).build(data))).to_vec();
        assert_eq!(&got, want, "OpenGL {gl:#X}");
    }
    for (vk, want, data) in [
        (1_000_054_001, &rgba4, &four),
        (1_000_054_005, &rgba4, &four),
        (1_000_054_000, &rgba2, &two),
        (1_000_054_004, &rgba2, &two),
    ] {
        let got = pixels(&opened(&Ktx2::new(vk, 16, 8).build(data))).to_vec();
        assert_eq!(&got, want, "Vulkan {vk}");
    }
    // RGB 版的画面是不透明的
    assert!(
        opened(&Pvr3::compressed(2, 16, 8).build(&four)).frames[0]
            .bmp
            .opaque
    );
    assert!(
        opened(&Pvr3::compressed(0, 16, 8).build(&two)).frames[0]
            .bmp
            .opaque
    );
}

#[test]
fn pvrtc_smaller_than_the_minimum_is_stored_at_the_minimum_and_cropped() {
    // 4 位的最小是 8×8（32 字节），2 位的是 16×8（32 字节）：3×5 的图也要这么多数据，解出来裁成 3×5
    for (id, bytes_needed) in [(3, 32), (1, 32)] {
        let data = noise(bytes_needed, 30);
        let small = opened(&Pvr3::compressed(id, 3, 5).build(&data));
        assert_eq!((small.frames[0].bmp.w, small.frames[0].bmp.h), (3, 5));
        let (w, h) = if id == 3 { (8, 8) } else { (16, 8) };
        let large = opened(&Pvr3::compressed(id, w, h).build(&data));
        let (large, small) = (&large.frames[0].bmp, &small.frames[0].bmp);
        for y in 0..5 {
            for x in 0..3 {
                assert_eq!(
                    small.px[y * 3 + x],
                    large.px[y * large.w + x],
                    "格式 {id} ({x}, {y})"
                );
            }
        }
        // 少一个字节就是少了像素
        let file = Pvr3::compressed(id, 3, 5).build(&data);
        assert!(refused(&file[..HEADER + bytes_needed - 1]).contains("截断"));
        assert!(decode(&file[..HEADER + bytes_needed]).is_ok());
    }
}

#[test]
fn pvrtc_needs_power_of_two_sides_and_says_so() {
    // 补到最小尺寸之后（4 位的宽高至少 8，2 位的宽至少 16、高至少 8）还不是 2 的幂的
    let cases = [
        (3, 12, 8),
        (3, 8, 12),
        (3, 24, 24),
        (3, 17, 8),
        (1, 17, 8),
        (1, 16, 12),
        (1, 24, 24),
        (1, 40, 8),
    ];
    for (id, w, h) in cases {
        let why = refused(&Pvr3::compressed(id, w, h).build(&noise(1 << 12, 1)));
        assert!(
            why.starts_with("PVR: ")
                && why.contains("2 的幂")
                && why.contains(&format!("{w}×{h}"))
                && why.ends_with("暂不支持"),
            "{why}"
        );
    }
    // 窄的 2 位图补到 16 宽就是 2 的幂，不算
    assert!(decode(&Pvr3::compressed(1, 12, 8).build(&noise(32, 1))).is_ok());
}

// ───────────────────────────── 方向、多面、多层 ─────────────────────────────

#[test]
fn the_orientation_decides_which_way_up_the_picture_is() {
    let pic = picture(5, 3);
    let raw = bytes(&pic);
    // 横向的第 0 位是“朝左”（第一列在右边），纵向的第 1 位是“朝上”（第一行在下面）；三个字节是横、纵、深
    let cases = [
        ([0, 0, 0], pic.clone()),
        ([1, 0, 0], mirrored(5, &pic)),
        ([0, 2, 0], upside_down(5, &pic)),
        ([1, 2, 0], upside_down(5, &mirrored(5, &pic))),
        // 深度方向的与纵向的第 0 位没有意义，不碍事
        ([0, 1, 4], pic.clone()),
        ([0, 2, 4], upside_down(5, &pic)),
    ];
    for (axes, want) in cases {
        let file = Pvr3::plain(b"rgba", &[8; 4], 0, 5, 3)
            .oriented(axes)
            .build(&raw);
        assert_eq!(pixels(&opened(&file)), expected(5, &want), "{axes:?}");
    }
}

#[test]
fn the_orientation_is_found_among_other_metadata() {
    let pic = picture(5, 3);
    let raw = bytes(&pic);
    let mut file = Pvr3::plain(b"rgba", &[8; 4], 0, 5, 3);
    // 别的键在前面，值多长都不碍事；朝向在后面
    file.meta = vec![
        (0, vec![1, 2, 3, 4, 5, 6, 7]),
        (6, Vec::new()),
        (0xFD00_0001, vec![9; 100]),
        (3, vec![0, 2, 0]),
    ];
    assert_eq!(
        pixels(&opened(&file.build(&raw))),
        expected(5, &upside_down(5, &pic))
    );
    // 只写了两个字节的朝向也认
    file.meta = vec![(3, vec![1, 2])];
    assert_eq!(
        pixels(&opened(&file.build(&raw))),
        expected(5, &upside_down(5, &mirrored(5, &pic)))
    );
}

#[test]
fn a_damaged_metadata_block_means_no_orientation_and_no_crash() {
    let pic = picture(5, 3);
    let raw = bytes(&pic);
    let file = Pvr3::plain(b"rgba", &[8; 4], 0, 5, 3)
        .oriented([1, 2, 0])
        .build(&raw);
    // 元数据块里 `PVR\x03`、键、长度三个字，把长度改成指到块外面去：当作没有朝向
    for len in [100u32, 0xFFFF_FFFF] {
        let mut wild = file.clone();
        wild[52 + 8..52 + 12].copy_from_slice(&len.to_le_bytes());
        assert_eq!(pixels(&opened(&wild)), expected(5, &pic), "{len:#X}");
    }
    // 标识不是 PVR 的块，不算
    let mut other = file.clone();
    other[52..56].copy_from_slice(b"ABCD");
    assert_eq!(pixels(&opened(&other)), expected(5, &pic));
    // 元数据的总长度指到文件外面去
    let mut long = file.clone();
    long[48..52].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    assert!(refused(&long).contains("截断"));
    // 块的头只有一半：没有朝向（块的长度本来就信不过的话，后面的数据也就错位了，那是没办法的事）
    let mut half = file;
    half[48..52].copy_from_slice(&7u32.to_le_bytes());
    assert!(decode(&half).is_ok());
}

#[test]
fn cube_array_and_volume_textures_show_only_the_first_image_and_say_so() {
    let pic = picture(4, 3);
    let raw = bytes(&pic);
    let plain = pixels(&opened(&Pvr3::plain(b"rgba", &[8; 4], 0, 4, 3).build(&raw))).to_vec();
    // (面数，张数，深度，说明)
    let cases: [(u32, u32, u32, Option<&str>); 6] = [
        (6, 1, 1, Some("立方体贴图，只显示第一个面")),
        (1, 4, 1, Some("纹理数组，只显示第一张")),
        (1, 1, 5, Some("三维纹理，只显示第一层")),
        (
            1,
            2,
            3,
            Some("纹理数组，只显示第一张；三维纹理，只显示第一层"),
        ),
        (6, 2, 1, Some("立方体贴图，只显示第一个面")),
        (1, 1, 1, None),
    ];
    for (faces, surfaces, depth, note) in cases {
        let mut file = Pvr3::plain(b"rgba", &[8; 4], 0, 4, 3);
        (file.faces, file.surfaces, file.depth) = (faces, surfaces, depth);
        let decoded = opened(&file.build(&raw));
        assert_eq!(decoded.note.as_deref(), note, "{faces} {surfaces} {depth}");
        assert_eq!(pixels(&decoded), plain);
    }
}

#[test]
fn only_the_first_level_is_read_and_a_short_one_is_refused() {
    let pic = picture(5, 3);
    let raw = bytes(&pic);
    let mut file = Pvr3::plain(b"rgba", &[8; 4], 0, 5, 3);
    file.mips = 3;
    let full = file.build(&raw);
    assert_eq!(pixels(&opened(&full)), expected(5, &pic));
    // 第一级少一个字节
    let cut = 52 + raw.len() - 1;
    assert!(refused(&full[..cut]).contains("截断"));
    assert!(decode(&full[..cut + 1]).is_ok());
}

// ───────────────────────────── 旧版的头 ─────────────────────────────

#[test]
fn legacy_files_have_their_formats_in_the_low_byte_of_the_flags() {
    let pic = picture(5, 3);
    // (像素类型，数据，应有的画面)
    let rgb565 = {
        let value = |[r, g, b, _]: [u8; 4]| {
            let (r, g, b) = (u16::from(r) >> 3, u16::from(g) >> 2, u16::from(b) >> 3);
            (r << 11 | g << 5 | b).to_le_bytes()
        };
        pic.iter().flat_map(|&p| value(p)).collect::<Vec<u8>>()
    };
    let truncated_565: Vec<[u8; 4]> = pic
        .iter()
        .map(|&[r, g, b, _]| {
            let up = |v: u8, bits: u32| {
                let max = (1u32 << bits) - 1;
                ((u32::from(v) >> (8 - bits)) * 255 + max / 2) / max
            };
            [up(r, 5) as u8, up(g, 6) as u8, up(b, 5) as u8, 255]
        })
        .collect();
    let cases: [(u32, Vec<u8>, Vec<[u8; 4]>); 7] = [
        (0x12, in_order(&pic, "rgba"), pic.clone()),
        (0x1A, in_order(&pic, "bgra"), pic.clone()),
        (0x15, in_order(&pic, "rgb"), opaque(&pic)),
        (
            0x16,
            in_order(&pic, "l"),
            opaque(
                &pic.iter()
                    .map(|&[r, ..]| [r, r, r, 255])
                    .collect::<Vec<_>>(),
            ),
        ),
        (
            0x17,
            in_order(&pic, "la"),
            pic.iter().map(|&[r, _, _, a]| [r, r, r, a]).collect(),
        ),
        (
            0x1B,
            in_order(&pic, "a"),
            pic.iter().map(|&[.., a]| [a, a, a, 255]).collect(),
        ),
        (0x13, rgb565, truncated_565),
    ];
    for (kind, data, want) in cases {
        let file = legacy(kind, 1 << 15, (5, 3), 1, &data);
        assert_eq!(pixels(&opened(&file)), expected(5, &want), "类型 {kind:#X}");
    }
}

#[test]
fn legacy_compressed_types_map_to_the_same_formats_as_version_three() {
    // (旧版的类型，PVR 3 的格式编号，宽，高，数据的字节数)。MGL 的 PVRTC 是最早写的
    let cases = [
        (0x0C, 1, 16, 8, 16 * 8 / 4),
        (0x0D, 3, 16, 8, 16 * 8 / 2),
        (0x18, 1, 16, 8, 16 * 8 / 4),
        (0x19, 3, 16, 8, 16 * 8 / 2),
        (0x20, 7, 8, 8, 2 * 2 * 8),
        (0x21, 8, 8, 8, 2 * 2 * 16),
        (0x22, 9, 8, 8, 2 * 2 * 16),
        (0x23, 10, 8, 8, 2 * 2 * 16),
        (0x24, 11, 8, 8, 2 * 2 * 16),
        (0x36, 6, 8, 8, 2 * 2 * 8),
    ];
    for (kind, id, w, h, size) in cases {
        let data = noise(size, kind);
        let old = opened(&legacy(kind, 1 << 15, (w, h), 1, &data));
        let new = opened(&Pvr3::compressed(id, w, h).build(&data));
        assert_eq!(pixels(&old), pixels(&new), "类型 {kind:#X}");
    }
    // 第二代 PVRTC 不认
    for kind in [0x1C, 0x1D] {
        let why = refused(&legacy(kind, 0, (8, 8), 1, &noise(64, 1)));
        assert!(why.contains("PVRTC2") && why.ends_with("暂不支持"), "{why}");
    }
}

#[test]
fn a_legacy_header_can_say_flipped_cube_or_volume() {
    let pic = picture(4, 3);
    let raw = bytes(&pic);
    let plain = pixels(&opened(&legacy(0x12, 0, (4, 3), 1, &raw))).to_vec();
    // 纵向翻转的标志
    let flipped = opened(&legacy(0x12, 1 << 16, (4, 3), 1, &raw));
    assert_eq!(pixels(&flipped), expected(4, &upside_down(4, &pic)));
    // 立方体：表面数是 6 的倍数；三维：表面数是层数
    let cube = opened(&legacy(0x12, 1 << 12, (4, 3), 6, &raw));
    assert_eq!(cube.note.as_deref(), Some("立方体贴图，只显示第一个面"));
    assert_eq!(pixels(&cube), plain);
    let volume = opened(&legacy(0x12, 1 << 14, (4, 3), 5, &raw));
    assert_eq!(volume.note.as_deref(), Some("三维纹理，只显示第一层"));
    let array = opened(&legacy(0x12, 0, (4, 3), 5, &raw));
    assert_eq!(array.note.as_deref(), Some("纹理数组，只显示第一张"));
    // 有些文件把表面数写成 0：当作 1
    let zero = opened(&legacy(0x12, 0, (4, 3), 0, &raw));
    assert_eq!(zero.note, None);
    assert_eq!(pixels(&zero), plain);
    // 带 mipmap 的：数据里更小的级放在后面，不读
    let mut mips = legacy(0x12, 1 << 8, (4, 3), 1, &raw);
    mips[12..16].copy_from_slice(&2u32.to_le_bytes());
    mips.extend([0xEE; 40]);
    assert_eq!(pixels(&opened(&mips)), plain);
}

#[test]
fn an_unknown_legacy_type_is_refused_and_a_short_one_too() {
    let why = refused(&legacy(0x77, 0, (4, 4), 1, &noise(64, 1)));
    assert!(
        why.starts_with("PVR: ") && why.contains("0x77") && why.ends_with("暂不支持"),
        "{why}"
    );
    // 44 字节的第一版没有魔数：认不出来
    let mut v1 = legacy(0x12, 0, (4, 4), 1, &noise(64, 1));
    v1[0] = 44;
    assert!(!is_pvr(&v1));
    assert_eq!(refused(&v1), "没认出来");
}

// ───────────────────────────── CCZ ─────────────────────────────

#[test]
fn a_ccz_wraps_a_pvr_and_comes_out_the_same() {
    let pic = picture(5, 3);
    let inner = Pvr3::plain(b"rgba", &[8; 4], 0, 5, 3)
        .oriented([0, 2, 0])
        .build(&bytes(&pic));
    let wrapped = ccz(&inner, inner.len() as u32);
    assert!(is_ccz(&wrapped) && !is_pvr(&wrapped) && !is_ccz(&inner));
    let decoded = opened(&wrapped);
    assert_eq!(decoded.format, "PVR");
    assert_eq!(pixels(&decoded), pixels(&opened(&inner)));
    // 旧版的头一样
    let old = legacy(0x12, 1 << 15, (5, 3), 1, &bytes(&pic));
    assert_eq!(
        pixels(&opened(&ccz(&old, old.len() as u32))),
        pixels(&opened(&old))
    );
}

#[test]
fn a_ccz_with_a_wrong_header_is_refused_with_a_reason() {
    let inner = Pvr3::plain(b"rgba", &[8; 4], 0, 5, 3).build(&noise(60, 1));
    let good = ccz(&inner, inner.len() as u32);
    // 带密钥加密的
    let mut encrypted = good.clone();
    encrypted[3] = b'p';
    assert!(refused(&encrypted).contains("加密"));
    // 压缩方式不是 zlib（0）
    let mut method = good.clone();
    method[4..6].copy_from_slice(&1u16.to_be_bytes());
    assert!(refused(&method).contains("压缩方式 1"));
    // 头被截断
    assert!(refused(&good[..15]).contains("截断"));
    assert!(refused(&good[..4]).contains("截断"));
    // 声明的长度大得离谱
    let huge = ccz(&inner, u32::MAX);
    assert!(refused(&huge).contains("过大"));
    // zlib 流坏了
    let mut broken = good.clone();
    let at = broken.len() / 2;
    broken[at] ^= 0xFF;
    broken[at + 1] ^= 0xFF;
    assert!(!refused(&broken).is_empty());
    assert!(
        refused(&good[..good.len() - 8]).contains("解压失败")
            || refused(&good[..good.len() - 8]).contains("截断")
    );
    // 里面不是 PVR
    let other = ccz(b"hello, this is not a texture", 28);
    assert!(refused(&other).contains("不是 PVR"));
    // 声明的长度比实际的短：只取这么多，PVR 被截断
    let short = ccz(&inner, 60);
    assert!(refused(&short).contains("截断"));
}

// ───────────────────────────── 拒绝 ─────────────────────────────

#[test]
fn the_formats_that_are_known_but_not_drawn_say_so() {
    let cases: [(u32, &str); 11] = [
        (4, "PVRTC2"),
        (5, "PVRTC2"),
        (16, "YUV"),
        (17, "YUV"),
        (18, "黑白"),
        (20, "YUV"),
        (21, "YUV"),
        (41, "三维的 ASTC"),
        (50, "三维的 ASTC"),
        (51, "Basis Universal"),
        (486, "486"),
    ];
    for (id, what) in cases {
        let why = refused(&Pvr3::compressed(id, 8, 8).build(&noise(256, 1)));
        assert!(
            why.starts_with("PVR: ") && why.contains(what) && why.ends_with("暂不支持"),
            "{id}: {why}"
        );
    }
}

#[test]
fn pixel_layouts_without_a_sensible_picture_are_refused() {
    let signed = Pvr3::plain(b"rgba", &[8; 4], 1, 4, 4).build(&noise(64, 1));
    assert!(refused(&signed).contains("有符号"));
    let integer = Pvr3::plain(b"rgba", &[8; 4], 10, 4, 4).build(&noise(64, 1));
    assert!(refused(&integer).contains("纯整数"));
    let unknown_type = Pvr3::plain(b"rgba", &[8; 4], 99, 4, 4).build(&noise(64, 1));
    assert!(refused(&unknown_type).contains("通道类型 99"));
    // 不认识的通道（深度、模板、……）、只有填充、没有通道、位数不成样子
    let cases: [(&[u8], &[u8], u32); 7] = [
        (b"d", &[16], 4),
        (b"rgba", &[8, 8, 8, 9], 0),
        (b"x", &[8], 0),
        (b"rl", &[8, 8], 0),
        (b"rgba", &[32, 32, 32, 32], 0),
        (b"rgb", &[5, 5, 5], 4),
        (b"rgba", &[8, 8, 8, 8], 12),
    ];
    for (names, bits, channel) in cases {
        let file = Pvr3::plain(names, bits, channel, 4, 4).build(&noise(256, 1));
        let why = refused(&file);
        assert!(
            why.starts_with("PVR: ") && why.ends_with("暂不支持"),
            "{names:?} {bits:?}: {why}"
        );
    }
    // 第一个通道就是 0 位：没有通道
    let none = Pvr3::plain(b"rg", &[0, 8], 0, 4, 4).build(&noise(256, 1));
    assert!(refused(&none).contains("没有颜色通道"));
}

#[test]
fn big_endian_files_are_recognized_but_refused() {
    let mut file = Pvr3::compressed(3, 8, 8).build(&noise(32, 1));
    file[..4].copy_from_slice(b"\x03RVP");
    assert!(is_pvr(&file));
    let why = refused(&file);
    assert!(why.contains("大端") && why.ends_with("暂不支持"), "{why}");
}

#[test]
fn damaged_headers_are_refused_instead_of_trusted() {
    let file = Pvr3::plain(b"rgba", &[8; 4], 0, 4, 4).build(&noise(64, 1));
    // 头被截断
    for len in [4, 8, 20, 51] {
        assert!(refused(&file[..len]).contains("截断"), "{len}");
    }
    // 宽或高为 0，或者大得离谱
    for (w, h) in [(0, 4), (4, 0), (1 << 20, 1), (1 << 16, 1 << 16)] {
        let why = refused(&Pvr3::plain(b"rgba", &[8; 4], 0, w, h).build(&noise(64, 1)));
        assert!(
            why.starts_with("PVR: ") && why.contains("尺寸"),
            "{w}×{h}: {why}"
        );
    }
    // 旧版的头同样
    for (w, h) in [(0, 4), (4, 0), (1 << 20, 1)] {
        assert!(refused(&legacy(0x12, 0, (w, h), 1, &noise(64, 1))).contains("尺寸"));
    }
    assert!(refused(&legacy(0x12, 0, (4, 4), 1, &[])[..51]).contains("截断"));
}

#[test]
fn no_cut_of_a_sample_file_panics_and_the_header_cannot_be_cut() {
    for (name, file) in samples::files().into_iter().chain(samples::rejected()) {
        for len in 0..file.len() {
            let result = decode_any(&file[..len]);
            if len < HEADER {
                assert!(result.is_err(), "{name} 截到 {len} 字节");
            }
        }
    }
    // 没压缩的、带元数据的一个：少一个字节，就是少了像素
    let (_, file) = samples::files()
        .into_iter()
        .find(|(name, _)| *name == "rgba8-oriented.pvr")
        .unwrap();
    let needed = HEADER + 3 + 12 + 6 * 5 * 4;
    assert!(decode(&file[..needed - 1]).is_err());
    assert!(decode(&file[..needed]).is_ok());
}

/// 与总入口一样：先认出是哪种，再解。
fn decode_any(data: &[u8]) -> Result<Decoded, Error> {
    super::super::decode(data)
}

#[test]
fn every_sample_decodes_or_is_refused_as_intended() {
    for (name, file) in samples::files() {
        let decoded = opened(&file);
        assert_eq!(decoded.format, "PVR", "{name}");
    }
    for (name, file) in samples::rejected() {
        match decode_any(&file) {
            Err(Error::Failed(why)) => assert!(why.contains("PVR"), "{name}: {why}"),
            other => panic!("{name} 本该被拒绝：{:?}", other.map(|d| d.format)),
        }
    }
}

// ───────────────────────────── 识别 ─────────────────────────────

#[test]
fn the_extensions_and_magic_numbers_are_recognized() {
    let v3 = Pvr3::plain(b"rgba", &[8; 4], 0, 2, 2).build(&noise(16, 1));
    let old = legacy(0x12, 0, (2, 2), 1, &noise(16, 1));
    let wrapped = ccz(&v3, v3.len() as u32);
    for file in [&v3, &old, &wrapped] {
        for ext in [None, Some("pvr"), Some("ccz"), Some("png")] {
            assert_eq!(codec::sniff(file, ext), Some(Kind::Ktx), "{ext:?}");
        }
        assert!(is_ktx(file));
    }
    assert!(codec::is_image_ext("pvr") && codec::is_image_ext("CCZ"));
    assert!(!is_pvr(b"PVR") && !is_pvr(b"") && !is_ccz(b"CCZ"));
    // 走总入口一样打得开
    for (file, name) in [(&v3, "texture.pvr"), (&wrapped, "texture.pvr.ccz")] {
        let decoded = codec::load_bytes(file, name).unwrap();
        assert_eq!(decoded.format, "PVR");
    }
}
