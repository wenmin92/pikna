//! KTX 容器与像素格式的测试：手拼的文件，像素是已知的。真实文件与独立实现的比对在 `real` 里。

use super::etc::Etc;
use super::format::{from_gl, from_vk};
use super::samples::{self, noise, Ktx1, Ktx2, Scheme};
use super::*;
use crate::codec::dds::Bc;
use crate::codec::{self, Kind};

pub(super) fn opened(data: &[u8]) -> Decoded {
    match decode(data) {
        Ok(decoded) => decoded,
        Err(why) => panic!("应当打得开：{why:?}"),
    }
}

/// 打不开的原因（原话）。
pub(super) fn refused(data: &[u8]) -> String {
    match decode(data) {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "没认出来".to_string(),
        Ok(_) => panic!("不该打得开"),
    }
}

pub(super) fn pixels(decoded: &Decoded) -> &[u32] {
    assert_eq!(decoded.frames.len(), 1);
    &decoded.frames[0].bmp.px
}

/// 把文件里 `at` 处起的字节换掉。
pub(super) fn patched(mut file: Vec<u8>, at: usize, value: &[u8]) -> Vec<u8> {
    file[at..at + value.len()].copy_from_slice(value);
    file
}

/// `w`×`h` 个像素，每个像素的四个通道互不相同：通道错位、哪一行哪一列倒了都看得出来（透明度都在 50 以上）。
pub(super) fn picture(w: usize, h: usize) -> Vec<[u8; 4]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as u8, (i / w) as u8);
            [
                10 + 20 * x,
                5 + 30 * y,
                250 - 7 * x - 11 * y,
                255 - 9 * x - 17 * y,
            ]
        })
        .collect()
}

pub(super) fn bytes(pixels: &[[u8; 4]]) -> Vec<u8> {
    pixels.iter().flatten().copied().collect()
}

/// 位图里应有的像素：非预乘的 RGBA 变成预乘的 ARGB。
pub(super) fn expected(w: usize, pixels: &[[u8; 4]]) -> Vec<u32> {
    Bitmap::from_rgba8(w, pixels.len() / w, &bytes(pixels)).px
}

pub(super) fn upside_down(w: usize, pixels: &[[u8; 4]]) -> Vec<[u8; 4]> {
    pixels.chunks(w).rev().flatten().copied().collect()
}

pub(super) fn mirrored(w: usize, pixels: &[[u8; 4]]) -> Vec<[u8; 4]> {
    pixels
        .chunks(w)
        .flat_map(|row| row.iter().rev().copied())
        .collect()
}

// ───────────────────────────── 容器 ─────────────────────────────

#[test]
fn plain_rgba_comes_out_as_stored_in_both_versions() {
    let pic = picture(5, 3);
    let raw = bytes(&pic);
    let files = [
        ("KTX", Ktx1::rgba8(5, 3).build(&raw)),
        // 8 位 RGBA 的各种叫法：UNORM、SRGB，以及 32 位里按 ABGR 排的（内存里还是 R、G、B、A）
        ("KTX2", Ktx2::new(37, 5, 3).build(&raw)),
        ("KTX2", Ktx2::new(43, 5, 3).build(&raw)),
        ("KTX2", Ktx2::new(51, 5, 3).build(&raw)),
        ("KTX2", Ktx2::new(57, 5, 3).build(&raw)),
    ];
    for (name, file) in files {
        let decoded = opened(&file);
        assert_eq!(decoded.format, name);
        assert_eq!(decoded.note, None);
        assert_eq!(pixels(&decoded), expected(5, &pic), "{name}");
        assert!(!decoded.frames[0].bmp.opaque);
    }
}

#[test]
fn ktx1_pads_every_row_to_four_bytes_but_ktx2_does_not() {
    // 5×3 的 RGB：一行 15 字节，KTX1 里补到 16（补的字节不是像素）
    let pic: Vec<[u8; 4]> = picture(5, 3)
        .into_iter()
        .map(|[r, g, b, _]| [r, g, b, 255])
        .collect();
    let mut padded = Vec::new();
    for row in pic.chunks(5) {
        padded.extend(row.iter().flat_map(|p| [p[0], p[1], p[2]]));
        padded.push(0xEE);
    }
    let tight: Vec<u8> = pic.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();

    let one = opened(&Ktx1::plain(0x1907, 0x1401, 1, 5, 3).build(&padded));
    assert_eq!(pixels(&one), expected(5, &pic));
    assert!(one.frames[0].bmp.opaque);
    // 最后一行后面的补位用不着：少了也行
    let short = Ktx1::plain(0x1907, 0x1401, 1, 5, 3).build(&padded[..padded.len() - 1]);
    assert_eq!(pixels(&opened(&short)), expected(5, &pic));

    let two = opened(&Ktx2::new(23, 5, 3).build(&tight));
    assert_eq!(pixels(&two), expected(5, &pic));
    // KTX2 的数据一补就错位了
    assert_ne!(
        pixels(&opened(&Ktx2::new(23, 5, 3).build(&padded))),
        expected(5, &pic)
    );
}

#[test]
fn the_orientation_decides_which_way_up_the_picture_is() {
    let pic = picture(5, 3);
    let raw = bytes(&pic);
    // (KTX1 的写法, KTX2 的写法, 画面应当是)
    let cases = [
        ("S=r,T=d", "rd", pic.clone()),
        ("S=r,T=u", "ru", upside_down(5, &pic)),
        ("S=l,T=d", "ld", mirrored(5, &pic)),
        ("S=l,T=u", "lu", upside_down(5, &mirrored(5, &pic))),
        // 三维的纹理还有第三个轴，不碍事
        ("S=r,T=u,R=i", "rui", upside_down(5, &pic)),
        ("T=u,S=r", "ru", upside_down(5, &pic)),
    ];
    for (one, two, want) in cases {
        let mut file = Ktx1::rgba8(5, 3);
        file.pairs = vec![("KTXorientation", one)];
        assert_eq!(
            pixels(&opened(&file.build(&raw))),
            expected(5, &want),
            "{one}"
        );
        // 大端的文件，键值对的长度也是大端的
        file.big_endian = true;
        assert_eq!(
            pixels(&opened(&file.build(&raw))),
            expected(5, &want),
            "{one}（大端）"
        );

        let mut file = Ktx2::new(37, 5, 3);
        file.pairs = vec![("KTXorientation", two)];
        assert_eq!(
            pixels(&opened(&file.build(&raw))),
            expected(5, &want),
            "{two}"
        );
    }
}

#[test]
fn the_orientation_is_found_among_other_pairs() {
    let pic = picture(4, 2);
    let raw = bytes(&pic);
    let mut one = Ktx1::rgba8(4, 2);
    one.pairs = vec![
        ("KTXwriter", "somebody's exporter"),
        ("KTXorientation", "S=r,T=u"),
        ("Other", "x"),
    ];
    assert_eq!(
        pixels(&opened(&one.build(&raw))),
        expected(4, &upside_down(4, &pic))
    );
    let mut two = Ktx2::new(37, 4, 2);
    two.pairs = vec![("KTXorientation", "ru"), ("KTXwriter", "ktx create")];
    assert_eq!(
        pixels(&opened(&two.build(&raw))),
        expected(4, &upside_down(4, &pic))
    );
    // 没有这一项：数据怎么存就怎么显示
    let mut none = Ktx2::new(37, 4, 2);
    none.pairs = vec![("KTXwriter", "ktx create")];
    assert_eq!(pixels(&opened(&none.build(&raw))), expected(4, &pic));
}

#[test]
fn a_damaged_list_of_pairs_means_no_orientation_and_no_crash() {
    let none = Flip::default();
    assert_eq!(orientation(&[], false), none);
    // 长度超出了数据
    assert_eq!(orientation(&[0xFF, 0xFF, 0xFF, 0x7F, 1, 2, 3], false), none);
    assert_eq!(orientation(&[0xFF, 0xFF, 0xFF, 0xFF, 1, 2, 3], true), none);
    // 长度为 0 就不往下找了
    assert_eq!(orientation(&[0, 0, 0, 0, 9, 9, 9, 9], false), none);
    // 键没有结尾的 0
    assert_eq!(
        orientation(&[4, 0, 0, 0, b'K', b'T', b'X', b'o'], false),
        none
    );
    // 值：只写了一个轴、顺序颠倒、不是文字、空
    let flip = |text: &[u8]| parse_orientation(text);
    let (h, v) = (|f: Flip| f.horizontal, |f: Flip| f.vertical);
    assert!(h(flip(b"S=l\0")) && !v(flip(b"S=l\0")));
    assert!(v(flip(b"T=u,S=r\0")) && !h(flip(b"T=u,S=r\0")));
    assert_eq!(flip(b"\xFF\xFE\0"), none);
    assert_eq!(flip(b"\0"), none);
    assert_eq!(flip(b""), none);
    // 两个字母的写法里，第一个管左右，第二个管上下：反过来的不算
    assert_eq!(flip(b"ul\0"), none);
    assert_eq!(
        flip(b"lu\0"),
        Flip {
            horizontal: true,
            vertical: true
        }
    );
}

#[test]
fn one_dimensional_textures_are_a_single_row() {
    let pic = picture(6, 1);
    let raw = bytes(&pic);
    let one = opened(&Ktx1::rgba8(6, 0).build(&raw));
    assert_eq!((one.frames[0].bmp.w, one.frames[0].bmp.h), (6, 1));
    assert_eq!(pixels(&one), expected(6, &pic));
    let two = opened(&Ktx2::new(37, 6, 0).build(&raw));
    assert_eq!(pixels(&two), expected(6, &pic));
}

#[test]
fn big_endian_ktx1_files_are_read_too() {
    // 16 位的 RGBA：每个样本两个字节，大端的文件里高字节在前
    let mut file = Ktx1::plain(0x1908, 0x1403, 2, 2, 1);
    file.big_endian = true;
    let samples: [u16; 8] = [0xFFFF, 0x8000, 0, 0xFFFF, 0, 0xFFFF, 0x8000, 0xFFFF];
    let raw: Vec<u8> = samples.iter().flat_map(|v| v.to_be_bytes()).collect();
    let decoded = opened(&file.build(&raw));
    assert_eq!(
        pixels(&decoded),
        expected(2, &[[255, 128, 0, 255], [0, 255, 128, 255]])
    );
    // 8 位的与压缩的：文件头是大端的，像素与块不用换
    let mut bytes8 = Ktx1::rgba8(2, 1);
    bytes8.big_endian = true;
    let raw = [1, 2, 3, 255, 4, 5, 6, 255];
    assert_eq!(
        pixels(&opened(&bytes8.build(&raw))),
        expected(2, &[[1, 2, 3, 255], [4, 5, 6, 255]])
    );
    let blocks = noise(16, 5);
    let little = Ktx1::compressed(0x9278, 4, 4);
    let mut big = little.clone();
    big.big_endian = true;
    assert_eq!(
        pixels(&opened(&big.build(&blocks))),
        pixels(&opened(&little.build(&blocks)))
    );
}

#[test]
fn the_image_size_in_a_ktx1_file_is_not_trusted() {
    let pic = picture(3, 2);
    let file = Ktx1::rgba8(3, 2).build(&bytes(&pic));
    // 没有键值对：imageSize 在 64 字节处
    for size in [0u32, 1, 0xFFFF_FFFF] {
        let odd = patched(file.clone(), 64, &size.to_le_bytes());
        assert_eq!(pixels(&opened(&odd)), expected(3, &pic), "{size}");
    }
}

#[test]
fn premultiplied_colors_are_taken_as_they_are() {
    let raw = [100, 50, 25, 128, 200, 100, 50, 255];
    let plain = opened(&Ktx2::new(43, 2, 1).build(&raw));
    assert_eq!(pixels(&plain), Bitmap::from_rgba8(2, 1, &raw).px);
    let mut flagged = Ktx2::new(43, 2, 1);
    flagged.premultiplied = true;
    let decoded = opened(&flagged.build(&raw));
    assert_eq!(pixels(&decoded), Bitmap::from_premul_rgba8(2, 1, &raw).px);
    assert_ne!(pixels(&decoded), pixels(&plain));
}

#[test]
fn a_missing_descriptor_or_level_count_is_no_obstacle() {
    let pic = picture(3, 2);
    let file = Ktx2::new(37, 3, 2).build(&bytes(&pic));
    // 数据格式描述符的长度写 0；levelCount 写 0（规范里是“请自己生成 mipmap”，索引里仍有第一级）
    for at in [52, 40] {
        let odd = patched(file.clone(), at, &0u32.to_le_bytes());
        assert_eq!(pixels(&opened(&odd)), expected(3, &pic), "@{at}");
    }
}

// ───────────────────────────── 超压缩 ─────────────────────────────

#[test]
fn zstd_and_zlib_levels_open_the_same_as_plain_ones() {
    let pic = picture(7, 5);
    let raw = bytes(&pic);
    for scheme in [Scheme::Zstd, Scheme::Zlib] {
        let mut file = Ktx2::new(43, 7, 5);
        file.scheme = scheme;
        assert_eq!(
            pixels(&opened(&file.build(&raw))),
            expected(7, &pic),
            "{scheme:?}"
        );
        // 压缩的 BC 块一样
        let blocks = noise(2 * 2 * 16, 31);
        let mut bc7 = Ktx2::new(145, 7, 5);
        let plain = pixels(&opened(&bc7.build(&blocks))).to_vec();
        bc7.scheme = scheme;
        assert_eq!(pixels(&opened(&bc7.build(&blocks))), plain, "{scheme:?}");
    }
}

#[test]
fn only_the_first_image_of_a_compressed_level_is_unpacked() {
    // 三维纹理：一级里有三层，只要第一层。后面两层是压不动的噪声，数据够长，解到第一层的末尾就停
    let pic = picture(6, 4);
    let mut data = bytes(&pic);
    data.extend(noise(2 * 6 * 4 * 4, 8));
    for scheme in [Scheme::None, Scheme::Zstd, Scheme::Zlib] {
        let mut file = Ktx2::new(43, 6, 4);
        file.depth = 3;
        file.scheme = scheme;
        let decoded = opened(&file.build(&data));
        assert_eq!(pixels(&decoded), expected(6, &pic), "{scheme:?}");
        assert_eq!(decoded.note.as_deref(), Some("三维纹理，只显示第一层"));
    }
}

#[test]
fn a_broken_or_short_level_is_refused() {
    let raw = bytes(&picture(7, 5));
    for scheme in [Scheme::None, Scheme::Zstd, Scheme::Zlib] {
        let mut file = Ktx2::new(43, 7, 5);
        file.scheme = scheme;
        let good = file.build(&raw);
        // 数据被截断
        let why = refused(&good[..good.len() - 7]);
        assert!(
            why.contains("截断") || why.contains("解压"),
            "{scheme:?}：{why}"
        );
        if scheme == Scheme::None {
            continue;
        }
        // 索引里写的“压缩前的长度”比这张图需要的短
        let short = patched(good.clone(), 96, &10u64.to_le_bytes());
        assert!(refused(&short).contains("比这张图需要的短"), "{scheme:?}");
        // 压缩流的后半截坏了：要么拒绝，要么至少不是原来的图，不能当成一张正常的图
        let at = u64::from_le_bytes(good[80..88].try_into().unwrap()) as usize;
        let length = u64::from_le_bytes(good[88..96].try_into().unwrap()) as usize;
        let mut broken = good.clone();
        for byte in &mut broken[at + length / 2..at + length] {
            *byte ^= 0x5A;
        }
        match decode(&broken) {
            Err(_) => {}
            Ok(decoded) => assert_ne!(pixels(&decoded), expected(7, &picture(7, 5)), "{scheme:?}"),
        }
    }
}

// ───────────────────────────── 立方体、数组、三维 ─────────────────────────────

#[test]
fn cube_array_and_volume_textures_show_only_the_first_image_and_say_so() {
    let pic = picture(4, 3);
    let raw = bytes(&pic);
    let plain = pixels(&opened(&Ktx2::new(37, 4, 3).build(&raw))).to_vec();
    let cases: [(u32, u32, u32, &str); 5] = [
        // (faces, layers 或 array, depth, 说明)
        (6, 0, 0, "立方体贴图，只显示第一个面"),
        (1, 4, 0, "纹理数组，只显示第一张"),
        (1, 0, 5, "三维纹理，只显示第一层"),
        (1, 2, 3, "纹理数组，只显示第一张；三维纹理，只显示第一层"),
        (6, 2, 0, "立方体贴图，只显示第一个面"),
    ];
    for (faces, layers, depth, note) in cases {
        let mut two = Ktx2::new(37, 4, 3);
        (two.faces, two.layers, two.depth) = (faces, layers, depth);
        let decoded = opened(&two.build(&raw));
        assert_eq!(
            decoded.note.as_deref(),
            Some(note),
            "KTX2 {faces} {layers} {depth}"
        );
        assert_eq!(pixels(&decoded), plain);

        let mut one = Ktx1::rgba8(4, 3);
        (one.faces, one.array, one.depth) = (faces, layers, depth);
        let decoded = opened(&one.build(&raw));
        assert_eq!(
            decoded.note.as_deref(),
            Some(note),
            "KTX {faces} {layers} {depth}"
        );
        assert_eq!(pixels(&decoded), plain);
    }
    // 深度 1 就是平常的二维图
    let mut flat = Ktx2::new(37, 4, 3);
    flat.depth = 1;
    assert_eq!(opened(&flat.build(&raw)).note, None);
}

// ───────────────────────────── 像素格式 ─────────────────────────────

fn half_bytes(values: &[f32]) -> Vec<u8> {
    // 只用到 0、0.25、0.5、1、8 这几个值：半精度的位直接写出来
    values
        .iter()
        .flat_map(|v| {
            let bits: u16 = match *v {
                0.0 => 0x0000,
                0.25 => 0x3400,
                0.5 => 0x3800,
                1.0 => 0x3C00,
                8.0 => 0x4800,
                x => panic!("没有为 {x} 写半精度的位"),
            };
            bits.to_le_bytes()
        })
        .collect()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn shorts(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// 1×1 的文件，和这一个像素应有的颜色（非预乘的 RGBA）。
fn single_pixels() -> Vec<(&'static str, Vec<u8>, [u8; 4])> {
    // 1.0 的小浮点：B10G11R11 里红绿是 11 位（指数 15、尾数 0），蓝是 10 位；E5B9G9R9 里尾数 256、指数 16
    let white_small = 0x3C0 | 0x3C0 << 11 | 0x1E0 << 22;
    let white_shared = 256 | 256 << 9 | 256 << 18 | 16 << 27;
    let half_gray = 0x380 | 0x380 << 11 | 0x1C0 << 22;
    let k2 = |vk: u32, pixel: &[u8]| Ktx2::new(vk, 1, 1).build(pixel);
    let k1 = |format: u32, ty: u32, size: u32, pixel: &[u8]| {
        Ktx1::plain(format, ty, size, 1, 1).build(pixel)
    };
    vec![
        // KTX2：每通道 8 位
        ("BGRA8", k2(44, &[30, 20, 10, 200]), [10, 20, 30, 200]),
        ("BGR8", k2(30, &[30, 20, 10]), [10, 20, 30, 255]),
        ("RG8", k2(16, &[10, 20]), [10, 20, 0, 255]),
        ("R8", k2(9, &[77]), [77, 77, 77, 255]),
        // KTX2：挤在 16 位里的，名字里排第一的通道在最高位
        ("R5G6B5", k2(4, &shorts(&[0xF800])), [255, 0, 0, 255]),
        ("B5G6R5", k2(5, &shorts(&[0xF800])), [0, 0, 255, 255]),
        ("R4G4B4A4", k2(2, &shorts(&[0xF00F])), [255, 0, 0, 255]),
        ("B4G4R4A4", k2(3, &shorts(&[0xF00F])), [0, 0, 255, 255]),
        ("R5G5B5A1", k2(6, &shorts(&[0xF801])), [255, 0, 0, 255]),
        ("A1R5G5B5", k2(8, &shorts(&[0xFC00])), [255, 0, 0, 255]),
        (
            "A2R10G10B10",
            k2(58, &words(&[0xFFF0_0000])),
            [255, 0, 0, 255],
        ),
        (
            "A2B10G10R10",
            k2(64, &words(&[0xC000_03FF])),
            [255, 0, 0, 255],
        ),
        // 两位的透明度：1/3
        (
            "A2B10G10R10 α",
            k2(64, &words(&[0x4000_03FF])),
            [255, 0, 0, 85],
        ),
        // KTX2：16 位
        (
            "RGBA16",
            k2(91, &shorts(&[0xFFFF, 0x8000, 0, 0xFFFF])),
            [255, 128, 0, 255],
        ),
        (
            "RGB16",
            k2(84, &shorts(&[0xFFFF, 0, 0x8000])),
            [255, 0, 128, 255],
        ),
        (
            "RG16",
            k2(77, &shorts(&[0x8000, 0xFFFF])),
            [128, 255, 0, 255],
        ),
        ("R16", k2(70, &shorts(&[0x8000])), [128, 128, 128, 255]),
        // KTX2：浮点
        (
            "RGBA16F",
            k2(97, &half_bytes(&[1.0, 0.0, 0.0, 1.0])),
            [255, 0, 0, 255],
        ),
        (
            "RGBA32F",
            k2(109, &floats(&[1.0, 0.0, 0.0, 1.0])),
            [255, 0, 0, 255],
        ),
        ("RG16F", k2(83, &half_bytes(&[1.0, 0.0])), [255, 0, 0, 255]),
        ("R32F", k2(100, &floats(&[1.0])), [255, 255, 255, 255]),
        (
            "B10G11R11",
            k2(122, &words(&[white_small])),
            [255, 255, 255, 255],
        ),
        (
            "E5B9G9R9",
            k2(123, &words(&[white_shared])),
            [255, 255, 255, 255],
        ),
        // KTX1：按 glFormat 排的通道
        ("LUMINANCE", k1(0x1909, 0x1401, 1, &[77]), [77, 77, 77, 255]),
        ("RED", k1(0x1903, 0x1401, 1, &[77]), [77, 77, 77, 255]),
        // 只有透明度：当灰度显示
        ("ALPHA", k1(0x1906, 0x1401, 1, &[128]), [128, 128, 128, 255]),
        (
            "LUMINANCE_ALPHA",
            k1(0x190A, 0x1401, 1, &[100, 200]),
            [100, 100, 100, 200],
        ),
        ("RG", k1(0x8227, 0x1401, 1, &[10, 20]), [10, 20, 0, 255]),
        (
            "BGR",
            k1(0x80E0, 0x1401, 1, &[30, 20, 10]),
            [10, 20, 30, 255],
        ),
        (
            "BGRA",
            k1(0x80E1, 0x1401, 1, &[30, 20, 10, 200]),
            [10, 20, 30, 200],
        ),
        (
            "RGB16",
            k1(0x1907, 0x1403, 2, &shorts(&[0xFFFF, 0, 0x8000])),
            [255, 0, 128, 255],
        ),
        // KTX1：挤在一个整数里的，不带 _REV 的第一个通道在最高位，带 _REV 的在最低位
        (
            "5_6_5",
            k1(0x1907, 0x8363, 2, &shorts(&[0x07E0])),
            [0, 255, 0, 255],
        ),
        (
            "5_6_5_REV",
            k1(0x1907, 0x8364, 2, &shorts(&[0xF800])),
            [0, 0, 255, 255],
        ),
        (
            "4_4_4_4",
            k1(0x1908, 0x8033, 2, &shorts(&[0xF00F])),
            [255, 0, 0, 255],
        ),
        (
            "4_4_4_4 BGRA",
            k1(0x80E1, 0x8033, 2, &shorts(&[0xF00F])),
            [0, 0, 255, 255],
        ),
        (
            "4_4_4_4_REV",
            k1(0x1908, 0x8365, 2, &shorts(&[0xF00F])),
            [255, 0, 0, 255],
        ),
        (
            "5_5_5_1",
            k1(0x1908, 0x8034, 2, &shorts(&[0xF801])),
            [255, 0, 0, 255],
        ),
        (
            "1_5_5_5_REV",
            k1(0x1908, 0x8366, 2, &shorts(&[0x801F])),
            [255, 0, 0, 255],
        ),
        (
            "2_10_10_10_REV",
            k1(0x1908, 0x8368, 4, &words(&[0xC000_03FF])),
            [255, 0, 0, 255],
        ),
        // KTX1：浮点
        (
            "HALF_FLOAT",
            k1(0x1908, 0x140B, 2, &half_bytes(&[1.0, 0.0, 0.0, 1.0])),
            [255, 0, 0, 255],
        ),
        (
            "FLOAT",
            k1(0x1908, 0x1406, 4, &floats(&[1.0, 0.0, 0.0, 1.0])),
            [255, 0, 0, 255],
        ),
        (
            "10F_11F_11F_REV",
            k1(0x1907, 0x8C3B, 4, &words(&[white_small])),
            [255, 255, 255, 255],
        ),
        (
            "5_9_9_9_REV",
            k1(0x1907, 0x8C3E, 4, &words(&[white_shared])),
            [255, 255, 255, 255],
        ),
        // 半值（线性光 0.5 ≈ sRGB 188）见下一个测试
        ("zero", k2(122, &words(&[0])), [0, 0, 0, 255]),
        ("half", k2(122, &words(&[half_gray])), [188, 188, 188, 255]),
    ]
}

#[test]
fn every_pixel_layout_puts_each_channel_where_it_belongs() {
    for (what, file, want) in single_pixels() {
        let decoded = opened(&file);
        let bmp = &decoded.frames[0].bmp;
        assert_eq!((bmp.w, bmp.h), (1, 1), "{what}");
        let want_px = Bitmap::from_rgba8(1, 1, &want).px[0];
        // 浮点要过一次色调曲线：差一个级别不算错
        let (got, want_channels) = (bmp.px[0].to_be_bytes(), want_px.to_be_bytes());
        for (g, w) in got.into_iter().zip(want_channels) {
            assert!(
                g.abs_diff(w) <= 1,
                "{what}：{:08X} 而不是 {want_px:08X}",
                bmp.px[0]
            );
        }
    }
}

#[test]
fn dynamic_range_beyond_the_screen_is_compressed_and_said() {
    let normal = Ktx2::new(97, 1, 1).build(&half_bytes(&[1.0, 0.5, 0.25, 1.0]));
    assert_eq!(opened(&normal).note, None);
    let bright = Ktx2::new(97, 1, 1).build(&half_bytes(&[8.0, 0.5, 0.25, 1.0]));
    assert_eq!(
        opened(&bright).note.as_deref(),
        Some(tonemap::COMPRESSED_NOTE.tr())
    );
}

#[test]
fn bc_formats_use_the_same_blocks_as_dds_and_rgb_bc1_has_no_hole() {
    // 一块 BC1：c0 <= c1，下标 3 在“有透明”的写法里是全透明，RGB 版（0x83F0）要当黑色
    let block = [0x1F, 0x00, 0x00, 0xF8, 0xFF, 0xFF, 0xFF, 0xFF];
    let rgba = Ktx1::compressed(0x83F1, 4, 4);
    let decoded = opened(&rgba.build(&block));
    assert!(!decoded.frames[0].bmp.opaque);
    assert_eq!(decoded.frames[0].bmp.px[0], 0);
    let rgb = Ktx1::compressed(0x83F0, 4, 4);
    let decoded = opened(&rgb.build(&block));
    assert!(decoded.frames[0].bmp.opaque);
    assert_eq!(decoded.frames[0].bmp.px[0], 0xFF00_0000);
    // KTX2 的 BC1 RGB（131）与 RGBA（133）一样
    assert_eq!(
        pixels(&opened(&Ktx2::new(131, 4, 4).build(&block))),
        pixels(&decoded)
    );
}

// ───────────────────────────── 格式表 ─────────────────────────────

#[test]
fn astc_block_sizes_follow_the_order_of_both_enumerations() {
    const BLOCKS: [(usize, usize); 14] = [
        (4, 4),
        (5, 4),
        (5, 5),
        (6, 5),
        (6, 6),
        (8, 5),
        (8, 6),
        (8, 8),
        (10, 5),
        (10, 6),
        (10, 8),
        (10, 10),
        (12, 10),
        (12, 12),
    ];
    for (n, block) in BLOCKS.into_iter().enumerate() {
        let want = Ok(Texels::Astc { block });
        let n = n as u32;
        // OpenGL：线性的从 0x93B0 起，sRGB 的从 0x93D0 起
        assert_eq!(from_gl(0x93B0 + n, 0, 0), want, "GL {n}");
        assert_eq!(from_gl(0x93D0 + n, 0, 0), want, "GL sRGB {n}");
        // Vulkan：每种块大小两个枚举（UNORM、SRGB）
        assert_eq!(from_vk(157 + 2 * n), want, "VK {n}");
        assert_eq!(from_vk(158 + 2 * n), want, "VK sRGB {n}");
    }
    assert!(from_gl(0x93BE, 0, 0).is_err());
    assert!(from_vk(185).is_err());
}

#[test]
fn opengl_and_vulkan_name_the_same_formats_the_same_way() {
    const RED: u32 = 0x1903;
    const RG: u32 = 0x8227;
    const RGB: u32 = 0x1907;
    const RGBA: u32 = 0x1908;
    const BGR: u32 = 0x80E0;
    const BGRA: u32 = 0x80E1;
    const BYTE: u32 = 0x1401;
    const SHORT: u32 = 0x1403;
    const FLOAT: u32 = 0x1406;
    const HALF: u32 = 0x140B;
    // ((glInternalFormat, glFormat, glType), vkFormat)：两份规范里各自的数字，说的是同一种东西
    let pairs = [
        // S3TC、RGTC、BPTC
        ((0x83F0, 0, 0), 131),
        ((0x8C4C, 0, 0), 132),
        ((0x83F1, 0, 0), 133),
        ((0x8C4D, 0, 0), 134),
        ((0x83F2, 0, 0), 135),
        ((0x8C4E, 0, 0), 136),
        ((0x83F3, 0, 0), 137),
        ((0x8C4F, 0, 0), 138),
        ((0x8DBB, 0, 0), 139),
        ((0x8DBC, 0, 0), 140),
        ((0x8DBD, 0, 0), 141),
        ((0x8DBE, 0, 0), 142),
        ((0x8E8F, 0, 0), 143),
        ((0x8E8E, 0, 0), 144),
        ((0x8E8C, 0, 0), 145),
        ((0x8E8D, 0, 0), 146),
        // ETC2 与 EAC
        ((0x9274, 0, 0), 147),
        ((0x9275, 0, 0), 148),
        ((0x9276, 0, 0), 149),
        ((0x9277, 0, 0), 150),
        ((0x9278, 0, 0), 151),
        ((0x9279, 0, 0), 152),
        ((0x9270, 0, 0), 153),
        ((0x9271, 0, 0), 154),
        ((0x9272, 0, 0), 155),
        ((0x9273, 0, 0), 156),
        // 每通道 8 位与 16 位
        ((0, RED, BYTE), 9),
        ((0, RG, BYTE), 16),
        ((0, RGB, BYTE), 23),
        ((0, BGR, BYTE), 30),
        ((0, RGBA, BYTE), 37),
        ((0, BGRA, BYTE), 44),
        ((0, RED, SHORT), 70),
        ((0, RG, SHORT), 77),
        ((0, RGB, SHORT), 84),
        ((0, RGBA, SHORT), 91),
        // 浮点
        ((0, RED, HALF), 76),
        ((0, RG, HALF), 83),
        ((0, RGB, HALF), 90),
        ((0, RGBA, HALF), 97),
        ((0, RED, FLOAT), 100),
        ((0, RG, FLOAT), 103),
        ((0, RGB, FLOAT), 106),
        ((0, RGBA, FLOAT), 109),
        // 挤在一个整数里的
        ((0, RGB, 0x8363), 4),
        ((0, RGB, 0x8364), 5),
        ((0, RGBA, 0x8033), 2),
        ((0, BGRA, 0x8033), 3),
        ((0, RGBA, 0x8034), 6),
        ((0, BGRA, 0x8034), 7),
        ((0, BGRA, 0x8366), 8),
        ((0, BGRA, 0x8368), 58),
        ((0, RGBA, 0x8368), 64),
        ((0, RGB, 0x8C3B), 122),
        ((0, RGB, 0x8C3E), 123),
        // OES 的半精度写法
        ((0, RGBA, 0x8D61), 97),
        ((0, RGB, 0x8D61), 90),
        ((0, RG, 0x8D61), 83),
        ((0, RED, 0x8D61), 76),
        // 亮度与红色都是单通道灰度
        ((0, 0x1909, BYTE), 9),
        ((0, 0x1909, SHORT), 70),
        ((0, 0x1909, HALF), 76),
        ((0, 0x1909, FLOAT), 100),
        // sRGB 的 8 位（Vulkan 里另有枚举，像素布局一样）
        ((0, RGBA, BYTE), 43),
        ((0, RGB, BYTE), 29),
    ];
    for ((internal, format, ty), vk) in pairs {
        let gl = from_gl(internal, format, ty);
        assert!(
            gl.is_ok(),
            "GL 0x{internal:X}/0x{format:X}/0x{ty:X}：{gl:?}"
        );
        assert_eq!(
            gl,
            from_vk(vk),
            "GL 0x{internal:X}/0x{format:X}/0x{ty:X} 与 VK {vk}"
        );
    }
}

#[test]
fn the_formats_that_are_known_but_not_drawn_say_so() {
    let gl = |code: u32| from_gl(code, 0, 0).unwrap_err();
    assert!(gl(0x9137).contains("PVRTC2") && gl(0x9138).contains("PVRTC2"));
    assert!(gl(0x8C92).contains("ATC") && gl(0x87EE).contains("ATC"));
    assert!(gl(0x93C0).contains("三维的 ASTC") && gl(0x93E9).contains("三维的 ASTC"));
    assert!(gl(0xDEAD).contains("0xDEAD"));
    let vk = |code: u32| from_vk(code).unwrap_err();
    assert!(vk(1_000_066_000).contains("HDR 的 ASTC"));
    assert!(vk(1_000_054_003).contains("PVRTC2"));
    assert!(vk(38).contains("有符号"));
    assert!(vk(999).contains("999"));
    // 不认识的像素类型
    let why = from_gl(0, 0x1908, 0x1234).unwrap_err();
    assert!(why.contains("0x1234"), "{why}");
    assert!(from_gl(0, 0x1234, 0x1401).is_err());
}

#[test]
fn the_size_of_the_first_image_follows_the_format() {
    let etc2 = from_gl(0x9278, 0, 0).unwrap();
    assert_eq!(etc2.image_bytes(9, 7, 1), 3 * 2 * 16);
    assert_eq!(Texels::Etc(Etc::Rgb).image_bytes(9, 7, 1), 3 * 2 * 8);
    let astc = Texels::Astc { block: (12, 10) };
    assert_eq!(astc.image_bytes(25, 11, 1), 3 * 2 * 16);
    let bc1 = Texels::Bc {
        kind: Bc::Bc1,
        opaque: false,
    };
    assert_eq!(bc1.image_bytes(1, 1, 1), 8);
    // 没压缩的：最后一行不要补位
    let rgb = from_gl(0, 0x1907, 0x1401).unwrap();
    assert_eq!(rgb.image_bytes(5, 3, 4), 16 * 2 + 15);
    assert_eq!(rgb.image_bytes(5, 3, 1), 5 * 3 * 3);
    assert_eq!(rgb.image_bytes(4, 3, 4), 4 * 3 * 3);
    let half = from_vk(97).unwrap();
    assert_eq!(half.image_bytes(3, 2, 1), 3 * 2 * 8);
}

// ───────────────────────────── 拒绝 ─────────────────────────────

#[test]
fn files_that_claim_to_be_basis_universal_but_are_not_are_refused_and_the_reason_is_given() {
    // 描述符写着 Basis 的颜色模型，数据却是几个随机字节：交给 Basis 的转码器，由它拒绝（真的 Basis 文件见 `basis`）
    for model in [163, 166] {
        let mut fake = Ktx2::new(0, 8, 8);
        fake.model = model;
        let why = refused(&fake.build(&noise(64, 1)));
        assert!(why.starts_with("KTX: Basis Universal："), "{model}：{why}");
    }
    // 超压缩方式是 BasisLZ（1），描述符里又没有颜色模型
    let blz = patched(
        Ktx2::new(0, 8, 8).build(&noise(64, 1)),
        44,
        &1u32.to_le_bytes(),
    );
    assert!(refused(&blz).contains("BasisLZ"));
    // 什么也没说
    let nothing = Ktx2::new(0, 8, 8).build(&noise(64, 1));
    assert!(refused(&nothing).contains("vkFormat 为 0"));
    // 有格式、又说是 BasisLZ：自相矛盾
    let odd = patched(
        Ktx2::new(37, 4, 4).build(&noise(64, 1)),
        44,
        &1u32.to_le_bytes(),
    );
    assert!(refused(&odd).contains("自相矛盾"));
    let unknown = patched(
        Ktx2::new(37, 4, 4).build(&noise(64, 1)),
        44,
        &9u32.to_le_bytes(),
    );
    assert!(refused(&unknown).contains("超压缩方式 9"));
}

#[test]
fn unsupported_formats_are_refused_with_the_name_of_the_container() {
    let cases = [
        Ktx1::compressed(0x9137, 8, 8).build(&noise(64, 1)),
        Ktx1::compressed(0x93C0, 8, 8).build(&noise(64, 1)),
        Ktx2::new(38, 4, 4).build(&noise(64, 1)),
        Ktx2::new(1_000_066_001, 4, 4).build(&noise(64, 1)),
    ];
    for file in cases {
        let why = refused(&file);
        assert!(
            why.starts_with("KTX: ") && why.ends_with("暂不支持"),
            "{why}"
        );
    }
}

#[test]
fn damaged_headers_are_refused_instead_of_trusted() {
    let one = Ktx1::rgba8(2, 2).build(&noise(16, 1));
    let two = Ktx2::new(37, 2, 2).build(&noise(16, 1));
    // 不是这种文件
    assert!(matches!(decode(b"hello"), Err(Error::Unrecognized)));
    assert!(matches!(decode(&[]), Err(Error::Unrecognized)));
    // 只有魔数
    for file in [&one, &two] {
        assert!(refused(&file[..12]).contains("截断"));
        assert!(refused(&file[..40]).contains("截断"));
    }
    // 字节序标记不对
    assert!(refused(&patched(one.clone(), 12, &[0; 4])).contains("字节序"));
    // 宽度为 0；大得离谱（单边、总像素）
    assert!(refused(&Ktx1::rgba8(0, 4).build(&noise(16, 1))).contains("尺寸"));
    assert!(refused(&Ktx2::new(37, 0, 4).build(&noise(16, 1))).contains("尺寸"));
    assert!(refused(&Ktx2::new(37, 1 << 20, 1).build(&noise(16, 1))).contains("尺寸"));
    assert!(!refused(&Ktx2::new(37, 20_000, 20_000).build(&noise(16, 1))).is_empty());
    assert!(!refused(&Ktx1::compressed(0x93B0, 30_000, 30_000).build(&noise(16, 1))).is_empty());
    // 键值对的长度、级别的偏移与长度，都指到文件外面去
    assert!(refused(&patched(one.clone(), 60, &0xFFFF_FFFFu32.to_le_bytes())).contains("截断"));
    for at in [80, 88] {
        let wild = patched(two.clone(), at, &u64::MAX.to_le_bytes());
        assert!(refused(&wild).contains("截断"), "@{at}");
        let far = patched(two.clone(), at, &(u64::MAX / 2).to_le_bytes());
        assert!(refused(&far).contains("截断"), "@{at}");
    }
}

#[test]
fn no_cut_of_a_sample_file_panics_and_the_header_cannot_be_cut() {
    for (name, file) in samples::files().into_iter().chain(samples::rejected()) {
        for len in 0..file.len() {
            let result = decode(&file[..len]);
            if len < HEADER1 {
                assert!(result.is_err(), "{name} 截到 {len} 字节");
            }
        }
    }
    // 没压缩的、没有补位的两个：少一个字节，就是少了像素
    for (name, file) in samples::files() {
        if name == "rgba8.ktx" || name == "rgba8.ktx2" {
            assert!(decode(&file[..file.len() - 1]).is_err(), "{name}");
        }
    }
}

#[test]
fn the_extensions_and_magic_numbers_are_recognized() {
    let one = Ktx1::rgba8(2, 2).build(&noise(16, 1));
    let two = Ktx2::new(37, 2, 2).build(&noise(16, 1));
    for file in [&one, &two] {
        for ext in [None, Some("ktx"), Some("ktx2"), Some("png")] {
            assert_eq!(codec::sniff(file, ext), Some(Kind::Ktx), "{ext:?}");
        }
    }
    assert!(codec::is_image_ext("ktx") && codec::is_image_ext("KTX2"));
    assert!(codec::is_image_ext("astc") && codec::is_image_ext("PKM"));
    assert!(is_ktx(&one) && is_ktx(&two) && !is_ktx(b"\xABKTX 30\xBB\r\n\x1A\n"));
    // 走总入口一样打得开
    let decoded = codec::load_bytes(&two, "texture.ktx2").unwrap();
    assert_eq!(decoded.format, "KTX2");
}

// ───────────────────────────── 单个文件的 ASTC 与 PKM ─────────────────────────────

#[test]
fn an_astc_file_shows_what_the_same_blocks_show_in_a_container() {
    // 6×5 的块，13×11 的图：横着 3 块、竖着 3 块，边上的块只有一部分在图里。块用随机字节：
    // 有合法的也有非法的（非法的画成洋红），哪种都得与装进 KTX2 时一模一样
    let blocks = noise(3 * 3 * 16, 31);
    let file = samples::astc_file((6, 5, 1), (13, 11, 1), &blocks);
    let loose = opened(&file);
    assert_eq!(loose.format, "ASTC");
    assert_eq!(loose.note, None);
    // 6×5 是第四种块大小（线性的 Vulkan 枚举 157 起，每种占线性与 sRGB 两个）
    let boxed = opened(&Ktx2::new(157 + 2 * 3, 13, 11).build(&blocks));
    assert_eq!(pixels(&loose), pixels(&boxed));
    assert_eq!(codec::sniff(&file, None), Some(Kind::Ktx));
    assert_eq!(codec::load_bytes(&file, "x.astc").unwrap().format, "ASTC");
}

#[test]
fn an_astc_header_is_checked_before_anything_is_decoded() {
    let blocks = noise(64, 32);
    let one = samples::astc_file((4, 4, 1), (4, 4, 1), &blocks[..16]);
    assert_eq!(opened(&one).frames[0].bmp.w, 4);

    // 三维的（块有深度，或图有深度）
    for bad in [
        samples::astc_file((4, 4, 4), (8, 8, 8), &blocks),
        samples::astc_file((4, 4, 1), (4, 4, 2), &blocks),
    ] {
        let why = refused(&bad);
        assert!(why.starts_with("ASTC") && why.contains("三维"), "{why}");
    }
    // 不存在的块大小
    for block in [(7, 7), (4, 5), (0, 4), (13, 13), (3, 3)] {
        let why = refused(&samples::astc_file(
            (block.0, block.1, 1),
            (8, 8, 1),
            &blocks,
        ));
        assert!(why.contains("块大小"), "{block:?}：{why}");
    }
    // 图的尺寸：零、超过边长的上限
    for size in [
        (0, 4),
        (4, 0),
        (0, 0),
        (40_000, 4),
        (4, 40_000),
        (0xFF_FFFF, 0xFF_FFFF),
    ] {
        let why = refused(&samples::astc_file((4, 4, 1), (size.0, size.1, 1), &blocks));
        assert!(why.contains("尺寸"), "{size:?}：{why}");
    }
    // 数据不够：少一块，以及连头都不完整
    let why = refused(&samples::astc_file((4, 4, 1), (8, 8, 1), &blocks[..48]));
    assert!(why.contains("截断"), "{why}");
    for len in 0..16 {
        assert!(refused(&one[..len]).contains("截断") || len < 4, "{len}");
    }
    // 数据多出来一些不碍事（有的写入器会补尾巴）
    let mut padded = one.clone();
    padded.extend([0xEE; 5]);
    assert_eq!(pixels(&opened(&padded)), pixels(&opened(&one)));
}

#[test]
fn a_pkm_file_needs_a_version_of_10_or_20_after_the_magic() {
    let blocks = noise(8, 33);
    for version in [b"10", b"20"] {
        let file = samples::pkm_file(version, 0, (4, 4), (4, 4), &blocks);
        assert!(is_ktx(&file));
        assert_eq!(codec::sniff(&file, Some("pkm")), Some(Kind::Ktx));
        assert_eq!(opened(&file).format, "PKM");
    }
    for version in [b"30", b"00", b"1 ", b"PK"] {
        let file = samples::pkm_file(version, 0, (4, 4), (4, 4), &blocks);
        assert!(!is_ktx(&file), "{version:?}");
        assert_eq!(codec::sniff(&file, Some("pkm")), None, "{version:?}");
    }
}

#[test]
fn a_pkm_header_is_checked_before_anything_is_decoded() {
    let blocks = noise(64, 34);
    let ok = |kind, padded, shown| samples::pkm_file(b"20", kind, padded, shown, &blocks);

    // 格式编号：0 到 11 里 2 是早期版本（说明），12 起不认识
    for kind in [0, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11] {
        let decoded = opened(&ok(kind, (4, 4), (4, 4)));
        assert_eq!(
            (decoded.frames[0].bmp.w, decoded.frames[0].bmp.h),
            (4, 4),
            "{kind}"
        );
    }
    let why = refused(&ok(2, (4, 4), (4, 4)));
    assert!(why.contains("早期") && why.contains("暂不支持"), "{why}");
    for kind in [12, 13, 255, 0xFFFF] {
        let why = refused(&ok(kind, (4, 4), (4, 4)));
        assert!(
            why.contains("不认识") && why.contains(&kind.to_string()),
            "{why}"
        );
    }
    // 补齐后的宽高必须是真实宽高补到 4 的倍数：块是按补齐后的排的，对不上就会错位
    for (padded, shown) in [
        ((8, 4), (4, 4)),
        ((4, 4), (5, 4)),
        ((12, 8), (9, 4)),
        ((4, 8), (4, 4)),
        ((5, 4), (5, 4)),
        ((4, 4), (0, 4)),
        ((4, 4), (4, 0)),
    ] {
        let why = refused(&ok(0, padded, shown));
        assert!(
            why.starts_with("PKM") && why.contains("对不上"),
            "{padded:?} {shown:?}：{why}"
        );
    }
    // 真实的宽高两个都是 0：写入器没填，按补齐后的算
    let unset = opened(&ok(0, (8, 4), (0, 0)));
    assert_eq!((unset.frames[0].bmp.w, unset.frames[0].bmp.h), (8, 4));
    // 补齐前的尺寸不必是 4 的倍数，只要补到 4 的倍数之后与头里的补齐尺寸一致
    let odd = opened(&ok(0, (12, 8), (9, 5)));
    assert_eq!((odd.frames[0].bmp.w, odd.frames[0].bmp.h), (9, 5));
    // 太大的边长（补齐后 65532 没有错，但超过了边长上限），数据不够的，头不全的
    let why = refused(&ok(0, (65_532, 4), (65_532, 4)));
    assert!(why.contains("尺寸"), "{why}");
    let why = refused(&samples::pkm_file(b"20", 0, (64, 64), (64, 64), &blocks));
    assert!(why.contains("截断"), "{why}");
    let file = ok(0, (4, 4), (4, 4));
    for len in 6..16 {
        assert!(refused(&file[..len]).contains("截断"), "{len}");
    }
}
