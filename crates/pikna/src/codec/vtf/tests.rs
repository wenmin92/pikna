//! VTF 的测试：各种像素格式的位排布、mipmap 与帧、面、层的排布（手工拼的文件，每张图一种颜色，
//! 找错了位置颜色就不对）、各种坏文件，以及 `tests/fixtures/vtf/` 里的样本。

use pikna_raster::Bitmap;

use super::*;
use crate::codec::fixture_tests::{still, OPAQUE};
use crate::codec::{decode as decode_any, sniff, Kind};

/// 把 `tests/fixtures/vtf/` 里一个名字对应的 VTF 与参考 PNG 一起嵌进来。
macro_rules! pairs {
    ($($name:literal),+ $(,)?) => {
        [$((
            $name,
            include_bytes!(concat!("../../../tests/fixtures/vtf/", $name, ".vtf")) as &[u8],
            include_bytes!(concat!("../../../tests/fixtures/vtf/", $name, ".png")) as &[u8],
        )),+]
    };
}

/// 像素格式的编号（与 Valve 的枚举一致）。
const RGBA8888: i32 = 0;
const BGRA8888: i32 = 12;
const DXT1: i32 = 13;
const DXT3: i32 = 14;
const DXT5: i32 = 15;
const DXT1_ONEBITALPHA: i32 = 20;
const RGBA16161616F: i32 = 24;
const ENVMAP: u32 = 0x4000;

/// 最大那张图里要找的颜色。
const TARGET: [u8; 4] = [200, 100, 50, 255];

fn put(v: &mut [u8], at: usize, bytes: &[u8]) {
    v[at..at + bytes.len()].copy_from_slice(bytes);
}

/// 头里要紧的字段；缩略图固定是 16×16 的 DXT1（全黑）。
#[derive(Clone)]
struct Spec {
    minor: u32,
    w: u16,
    h: u16,
    flags: u32,
    frames: u16,
    start: u16,
    format: i32,
    mips: u8,
    depth: u16,
}

impl Spec {
    fn new(minor: u32, w: u16, h: u16, format: i32) -> Spec {
        Spec {
            minor,
            w,
            h,
            flags: 0,
            frames: 1,
            start: 0,
            format,
            mips: 1,
            depth: 1,
        }
    }

    /// 头（7.3 起带只有缩略图与大图两项的资源表）、缩略图，再接上 `image`。
    fn build(&self, image: &[u8]) -> Vec<u8> {
        let size = match self.minor {
            0 | 1 => 64,
            2 => 80,
            _ => 96,
        };
        let mut v = vec![0; size];
        put(&mut v, 0, b"VTF\0");
        put(&mut v, 4, &7u32.to_le_bytes());
        put(&mut v, 8, &self.minor.to_le_bytes());
        put(&mut v, 12, &(size as u32).to_le_bytes());
        put(&mut v, 16, &self.w.to_le_bytes());
        put(&mut v, 18, &self.h.to_le_bytes());
        put(&mut v, 20, &self.flags.to_le_bytes());
        put(&mut v, 24, &self.frames.to_le_bytes());
        put(&mut v, 26, &self.start.to_le_bytes());
        put(&mut v, 52, &self.format.to_le_bytes());
        v[56] = self.mips;
        put(&mut v, 57, &DXT1.to_le_bytes());
        v[61] = 16;
        v[62] = 16;
        if self.minor >= 2 {
            put(&mut v, 63, &self.depth.to_le_bytes());
        }
        if self.minor >= 3 {
            put(&mut v, 68, &2u32.to_le_bytes());
            // 缩略图（标记 0x01）与大图（标记 0x30）
            put(&mut v, 80, &[1, 0, 0]);
            put(&mut v, 84, &(size as u32).to_le_bytes());
            put(&mut v, 88, &[0x30, 0, 0]);
            put(&mut v, 92, &(size as u32 + 128).to_le_bytes());
        }
        v.extend([0; 128]);
        v.extend(image);
        v
    }

    /// 每级 mipmap 里有几个面。
    fn faces(&self) -> usize {
        if self.flags & ENVMAP == 0 {
            1
        } else if self.start != 0xFFFF && self.minor < 5 {
            7
        } else {
            6
        }
    }

    /// 每张图填成单一颜色（BGRA8888），按文件里的次序摆：mipmap 从小到大，每级里先帧、再面、再层。
    /// 最大那级的第一帧、第一面、第一层是 [`TARGET`]，别的都不是，所以找错了位置颜色就不对。
    fn layered(&self) -> Vec<u8> {
        let mut image = Vec::new();
        for level in (0..usize::from(self.mips)).rev() {
            let w = (usize::from(self.w) >> level).max(1);
            let h = (usize::from(self.h) >> level).max(1);
            let depth = (usize::from(self.depth) >> level).max(1);
            for frame in 0..usize::from(self.frames) {
                for face in 0..self.faces() {
                    for slice in 0..depth {
                        let [r, g, b, a] = if (level, frame, face, slice) == (0, 0, 0, 0) {
                            TARGET
                        } else {
                            [
                                (10 + 40 * level) as u8,
                                (10 + 40 * frame) as u8,
                                (1 + 30 * face + 7 * slice) as u8,
                                255,
                            ]
                        };
                        for _ in 0..w * h {
                            image.extend([b, g, r, a]);
                        }
                    }
                }
            }
        }
        image
    }
}

fn reason(result: Result<Decoded, Error>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        Err(Error::Unrecognized) => "没认出来".into(),
        Ok(_) => panic!("本该失败"),
    }
}

fn pixels(d: &Decoded) -> &[u32] {
    &d.frames[0].bmp.px
}

/// 整张图都是 `rgba`。
fn assert_uniform(d: &Decoded, rgba: [u8; 4]) {
    let want = Bitmap::from_rgba8(1, 1, &rgba).px[0];
    assert!(
        pixels(d).iter().all(|&p| p == want),
        "应该整张都是 {rgba:?}（预乘后 {want:#010X}），得到 {:#010X}…",
        pixels(d)[0]
    );
}

/// 四个象限中心点的像素：左上、右上、左下、右下（合成样本的尺寸各不相同，所以不用 `assert_quads`）。
fn quadrants(b: &Bitmap) -> [u32; 4] {
    let at = |x: usize, y: usize| b.px[y * b.w + x];
    let (left, right, top, bottom) = (b.w / 4, b.w * 3 / 4, b.h / 4, b.h * 3 / 4);
    [
        at(left, top),
        at(right, top),
        at(left, bottom),
        at(right, bottom),
    ]
}

/// 单个像素的值与 `Bitmap::from_rgba8` 给同样 RGBA 的结果一样。
fn assert_pixel(d: &Decoded, index: usize, rgba: [u8; 4]) {
    let want = Bitmap::from_rgba8(1, 1, &rgba).px[0];
    assert_eq!(pixels(d)[index], want, "第 {index} 个像素应是 {rgba:?}");
}

#[test]
fn integer_layouts_read_their_channels() {
    // （格式编号，一个像素的字节，期望的 RGBA）。像素的字节按内存里的次序写
    let cases: [(i32, &[u8], [u8; 4]); 24] = [
        (RGBA8888, &[1, 2, 3, 4], [1, 2, 3, 4]),
        (1, &[4, 3, 2, 1], [1, 2, 3, 4]),
        (2, &[1, 2, 3], [1, 2, 3, 255]),
        (3, &[3, 2, 1], [1, 2, 3, 255]),
        (5, &[100], [100, 100, 100, 255]),
        (6, &[100, 50], [100, 100, 100, 50]),
        (8, &[77], [0, 0, 0, 77]),
        // ARGB8888 在内存里其实是 G、B、A、R
        (11, &[2, 3, 4, 1], [1, 2, 3, 4]),
        (BGRA8888, &[3, 2, 1, 4], [1, 2, 3, 4]),
        (16, &[3, 2, 1, 99], [1, 2, 3, 255]),
        // 5 与 6 位的通道：红在 RGB565 的最低位，蓝在 BGR565 的最低位
        (4, &[0x1F, 0x00], [255, 0, 0, 255]),
        (4, &[0xE0, 0x07], [0, 255, 0, 255]),
        (4, &[0x00, 0xF8], [0, 0, 255, 255]),
        (17, &[0x1F, 0x00], [0, 0, 255, 255]),
        (17, &[0x00, 0xF8], [255, 0, 0, 255]),
        // 放大成 8 位按“重复高位”：5 位的 3 是 24（不是 25），6 位的 1 是 4
        (4, &[0x03, 0x00], [24, 0, 0, 255]),
        (4, &[0x20, 0x00], [0, 4, 0, 255]),
        // 4 位的透明度 8 是 136
        (19, &[0x00, 0x8F], [255, 0, 0, 136]),
        (21, &[0x00, 0xFC], [255, 0, 0, 255]),
        (21, &[0x00, 0x7C], [255, 0, 0, 0]),
        // BGRX5551 的最高位不是透明度
        (18, &[0x00, 0x7C], [255, 0, 0, 255]),
        // 凹凸格式：第四个通道不是透明度，不透明地显示
        (22, &[10, 20], [10, 20, 0, 255]),
        (23, &[10, 20, 30, 40], [10, 20, 30, 255]),
        (26, &[10, 20, 30, 40], [10, 20, 30, 255]),
    ];
    for (format, bytes, rgba) in cases {
        let data = Spec::new(2, 1, 1, format).build(bytes);
        let d = decode(&data).unwrap_or_else(|e| panic!("格式 {format}: {e:?}"));
        assert_pixel(&d, 0, rgba);
    }
}

#[test]
fn expand_repeats_the_high_bits() {
    // 满值恰好是 255，0 还是 0
    for bits in 1..=8 {
        assert_eq!(expand((1 << bits) - 1, bits), 255, "{bits} 位的满值");
        assert_eq!(expand(0, bits), 0, "{bits} 位的 0");
    }
    // 与 `v << 3 | v >> 2`（5 位）、`v << 2 | v >> 4`（6 位）逐值一致
    for v in 0..32u32 {
        assert_eq!(u32::from(expand(v, 5)), v << 3 | v >> 2);
    }
    for v in 0..64u32 {
        assert_eq!(u32::from(expand(v, 6)), v << 2 | v >> 4);
    }
    // 4 位是重复一遍，8 位原样
    assert_eq!(expand(0xA, 4), 0xAA);
    assert_eq!(expand(0x5C, 8), 0x5C);
}

#[test]
fn bluescreen_marks_the_transparent_pixels() {
    // RGB888_BLUESCREEN：纯蓝（0, 0, 255）是透明
    let d = decode(&Spec::new(2, 2, 1, 9).build(&[0, 0, 255, 1, 2, 3])).unwrap();
    assert_pixel(&d, 0, [0, 0, 0, 0]);
    assert_pixel(&d, 1, [1, 2, 3, 255]);
    // BGR888_BLUESCREEN：内存里是 B、G、R
    let d = decode(&Spec::new(2, 2, 1, 10).build(&[255, 0, 0, 3, 2, 1])).unwrap();
    assert_pixel(&d, 0, [0, 0, 0, 0]);
    assert_pixel(&d, 1, [1, 2, 3, 255]);
    // 差一点就不是纯蓝
    let d = decode(&Spec::new(2, 1, 1, 9).build(&[0, 1, 255])).unwrap();
    assert_pixel(&d, 0, [0, 1, 255, 255]);
}

/// 一个 DXT 的颜色块：两个 565 端点，16 个像素的下标都是 `index`。
fn color_block(c0: u16, c1: u16, index: u8) -> [u8; 8] {
    let [a, b] = c0.to_le_bytes();
    let [c, d] = c1.to_le_bytes();
    let all = index * 0x55;
    [a, b, c, d, all, all, all, all]
}

#[test]
fn block_compressed_layouts_read_like_dds() {
    let red = 0xF800;
    // DXT1：c0 > c1 时是四色，下标 0 是 c0
    let d = decode(&Spec::new(2, 4, 4, DXT1).build(&color_block(red, 0, 0))).unwrap();
    assert_uniform(&d, [255, 0, 0, 255]);
    // c0 <= c1 时下标 3 是“透明的黑色”：DXT1 当不透明的黑色，DXT1_ONEBITALPHA 才透明
    let punch = color_block(0, red, 3);
    let d = decode(&Spec::new(2, 4, 4, DXT1).build(&punch)).unwrap();
    assert_uniform(&d, [0, 0, 0, 255]);
    let d = decode(&Spec::new(2, 4, 4, DXT1_ONEBITALPHA).build(&punch)).unwrap();
    assert_uniform(&d, [0, 0, 0, 0]);
    // DXT3：前 8 字节是每像素 4 位的透明度
    let mut dxt3 = vec![0x88; 8];
    dxt3.extend(color_block(red, 0, 0));
    let d = decode(&Spec::new(2, 4, 4, DXT3).build(&dxt3)).unwrap();
    assert_uniform(&d, [255, 0, 0, 136]);
    // DXT5：前 8 字节是插值的透明度，端点 200 与 0，下标都是 0
    let mut dxt5 = vec![200, 0, 0, 0, 0, 0, 0, 0];
    dxt5.extend(color_block(red, 0, 0));
    let d = decode(&Spec::new(2, 4, 4, DXT5).build(&dxt5)).unwrap();
    assert_uniform(&d, [255, 0, 0, 200]);
}

#[test]
fn ati_formats_are_accepted_under_both_numberings() {
    // 双通道（ATI2N，BC5）：X 与 Y 各一个 8 字节的块（端点相同，下标都是 0）
    let two: Vec<u8> = [[200, 200, 0, 0, 0, 0, 0, 0], [100, 100, 0, 0, 0, 0, 0, 0]].concat();
    // 单通道（ATI1N，BC4）
    let one = [90, 90, 0, 0, 0, 0, 0, 0];
    // 2013 年的 SDK 里是 37 与 38，后来的引擎里是 34 与 35
    for format in [37, 34] {
        let d = decode(&Spec::new(2, 4, 4, format).build(&two)).unwrap();
        let px = pixels(&d)[0];
        assert_eq!(
            (px >> 16 & 0xFF, px >> 8 & 0xFF),
            (200, 100),
            "格式 {format}"
        );
    }
    for format in [38, 35] {
        let d = decode(&Spec::new(2, 4, 4, format).build(&one)).unwrap();
        assert_uniform(&d, [90, 90, 90, 255]);
    }
}

#[test]
fn small_mipmaps_of_block_formats_still_take_a_whole_block() {
    // 4×4 的 DXT1 有三级（4×4、2×2、1×1），每级都占一个 8 字节的块，最小的在最前面
    let mut spec = Spec::new(2, 4, 4, DXT1);
    spec.mips = 3;
    let mut image = Vec::new();
    image.extend(color_block(0x001F, 0, 0)); // 1×1：蓝
    image.extend(color_block(0x07E0, 0, 0)); // 2×2：绿
    image.extend(color_block(0xF800, 0, 0)); // 4×4：红
    let d = decode(&spec.build(&image)).unwrap();
    assert_uniform(&d, [255, 0, 0, 255]);
}

#[test]
fn half_float_layout_is_shown_like_other_hdr_files() {
    // RGBA16161616F：R、G、B、A 各一个半精度浮点；1.0 是 0x3C00。透明度不用（光照图里它不是透明度）
    let white = [0x00, 0x3C, 0x00, 0x3C, 0x00, 0x3C, 0x00, 0x00];
    let d = decode(&Spec::new(2, 2, 1, RGBA16161616F).build(&[white, white].concat())).unwrap();
    assert_uniform(&d, [255, 255, 255, 255]);
    assert!(d.frames[0].bmp.opaque);
    assert!(d.note.is_none());
    // 16.0（0x4C00）超出普通范围，压缩后显示并说明
    let bright = [0x00, 0x4C, 0x00, 0x4C, 0x00, 0x4C, 0x00, 0x3C];
    let d = decode(&Spec::new(2, 1, 1, RGBA16161616F).build(&bright)).unwrap();
    assert_eq!(d.note.as_deref(), Some(tonemap::COMPRESSED_NOTE.tr()));
}

#[test]
fn the_biggest_picture_is_found_among_frames_faces_and_slices() {
    // （次版本号，标志，帧数，起始帧，层数，mipmap 级数）
    let cases = [
        (0, 0, 1, 0, 1, 4),
        (1, 0, 1, 0, 1, 3),
        // 动画：每一级里先摆各帧
        (2, 0, 3, 0, 1, 3),
        (5, 0, 5, 0, 1, 4),
        // 立方体贴图：7.5 是六个面，更早的有第七个（球面贴图）
        (5, ENVMAP, 1, 0, 1, 3),
        (4, ENVMAP, 1, 0, 1, 3),
        (2, ENVMAP, 1, 0, 1, 3),
        (1, ENVMAP, 1, 0, 1, 3),
        // 起始帧写成 0xFFFF 的没有球面贴图
        (4, ENVMAP, 1, 0xFFFF, 1, 3),
        (3, ENVMAP, 2, 0xFFFF, 1, 3),
        // 动画加立方体
        (5, ENVMAP, 2, 0, 1, 3),
        (3, ENVMAP, 3, 0, 1, 3),
        // 体积纹理：每一级的层数减半（最少 1）
        (2, 0, 1, 0, 4, 3),
        (3, 0, 2, 0, 4, 3),
        (5, 0, 2, 0, 3, 3),
        (5, ENVMAP, 2, 0, 2, 3),
        // 级数比边长能减半的次数多：多出来的级都是 1×1
        (2, 0, 1, 0, 1, 6),
    ];
    for (minor, flags, frames, start, depth, mips) in cases {
        let mut spec = Spec::new(minor, 4, 4, BGRA8888);
        spec.flags = flags;
        spec.frames = frames;
        spec.start = start;
        spec.depth = depth;
        spec.mips = mips;
        let data = spec.build(&spec.layered());
        let label =
            format!("7.{minor} 标志 {flags:#X} 帧 {frames} 起始帧 {start:#X} 层 {depth} 级 {mips}");
        let d = decode(&data).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert_uniform(&d, TARGET);
    }
}

#[test]
fn non_square_pictures_keep_their_shape_through_the_mipmap_chain() {
    // 8×2 的图：级尺寸 8×2、4×1、2×1、1×1
    let mut spec = Spec::new(2, 8, 2, BGRA8888);
    spec.mips = 4;
    let d = decode(&spec.build(&spec.layered())).unwrap();
    assert_eq!((d.frames[0].bmp.w, d.frames[0].bmp.h), (8, 2));
    assert_uniform(&d, TARGET);
}

#[test]
fn notes_say_what_is_not_shown() {
    let note = |spec: &Spec| decode(&spec.build(&spec.layered())).unwrap().note;
    let mut spec = Spec::new(5, 2, 2, BGRA8888);
    assert_eq!(note(&spec), None);
    spec.frames = 3;
    assert_eq!(note(&spec).as_deref(), Some("共 3 帧，只显示第一帧"));
    spec.flags = ENVMAP;
    assert_eq!(
        note(&spec).as_deref(),
        Some("立方体贴图，只显示第一个面；共 3 帧，只显示第一帧")
    );
    spec.flags = 0;
    spec.frames = 1;
    spec.depth = 4;
    assert_eq!(note(&spec).as_deref(), Some("体积纹理，只显示第一层"));
}

#[test]
fn old_headers_have_no_depth_field() {
    // 7.0 与 7.1 的头里 63 字节处是别的内容（补齐的字节），不当层数
    let spec = Spec::new(1, 2, 2, BGRA8888);
    let mut data = spec.build(&spec.layered());
    put(&mut data, 63, &[9, 0]);
    let d = decode(&data).unwrap();
    assert!(d.note.is_none());
}

#[test]
fn the_resource_table_points_at_the_picture() {
    let spec = Spec::new(3, 2, 2, BGRA8888);
    let data = spec.build(&spec.layered());
    assert_uniform(&decode(&data).unwrap(), TARGET);

    // 表里的次序无关紧要
    let mut swapped = data.clone();
    let (first, second) = (data[80..88].to_vec(), data[88..96].to_vec());
    put(&mut swapped, 80, &second);
    put(&mut swapped, 88, &first);
    assert_uniform(&decode(&swapped).unwrap(), TARGET);

    // 没有大图那一项
    let mut none = data.clone();
    none[88] = 0x31;
    assert!(reason(decode(&none)).contains("资源表里没有图像数据"));
    let mut empty = data.clone();
    put(&mut empty, 68, &0u32.to_le_bytes());
    assert!(reason(decode(&empty)).contains("资源表里没有图像数据"));

    // 项数太多、位置在文件之外
    let mut many = data.clone();
    put(&mut many, 68, &33u32.to_le_bytes());
    assert!(reason(decode(&many)).contains("太多"));
    let mut far = data.clone();
    put(&mut far, 92, &0xFFFF_FFF0u32.to_le_bytes());
    assert!(reason(decode(&far)).contains("截断"));
    // 表伸到了文件之外
    let mut cut = data.clone();
    put(&mut cut, 68, &32u32.to_le_bytes());
    assert!(reason(decode(&cut)).contains("截断"));
}

#[test]
fn a_missing_thumbnail_is_fine() {
    // 7.2 及更早：缩略图格式是 -1（没有），大图紧跟在头后面
    let spec = Spec::new(2, 2, 2, BGRA8888);
    let with_thumbnail = spec.build(&spec.layered());
    let mut data = with_thumbnail[..80].to_vec();
    data.extend(&with_thumbnail[80 + 128..]);
    put(&mut data, 57, &(-1i32).to_le_bytes());
    assert_uniform(&decode(&data).unwrap(), TARGET);
    // 缩略图的格式不认识
    let mut odd = with_thumbnail;
    put(&mut odd, 57, &99i32.to_le_bytes());
    assert!(reason(decode(&odd)).contains("缩略图的像素格式 99"));
}

#[test]
fn bad_headers_are_explained() {
    let spec = Spec::new(5, 2, 2, BGRA8888);
    let good = spec.build(&spec.layered());
    let bad = |at: usize, bytes: &[u8]| {
        let mut data = good.clone();
        put(&mut data, at, bytes);
        reason(decode(&data))
    };
    // 版本
    assert!(bad(4, &6u32.to_le_bytes()).contains("版本 6.5"));
    assert!(bad(8, &6u32.to_le_bytes()).contains("版本 7.6"));
    // 头的长度：比这个版本的头还小、超出文件
    assert!(bad(12, &10u32.to_le_bytes()).contains("头的长度"));
    assert!(bad(12, &1_000_000u32.to_le_bytes()).contains("截断"));
    // 尺寸、帧数、级数
    assert!(bad(16, &0u16.to_le_bytes()).contains("尺寸为 0"));
    assert!(bad(18, &0u16.to_le_bytes()).contains("尺寸为 0"));
    assert!(bad(24, &0u16.to_le_bytes()).contains("帧数是 0"));
    assert!(bad(56, &[0]).contains("没有 mipmap"));
    // 像素格式：没有、不认识、不支持（带名字）
    assert!(bad(52, &(-1i32).to_le_bytes()).contains("没有写像素格式"));
    assert!(bad(52, &99i32.to_le_bytes()).contains("不认识的像素格式 99"));
    assert!(bad(52, &7i32.to_le_bytes()).contains("P8"));
    assert!(bad(52, &25i32.to_le_bytes()).contains("RGBA16161616"));
    for code in [27i32, 28, 29, 30, 31, 32, 33, 36] {
        assert!(bad(52, &code.to_le_bytes()).contains("不支持的像素格式"));
    }
    // 魔数
    assert!(matches!(decode(b"VTX\0"), Err(Error::Unrecognized)));
    assert!(matches!(decode(&good[1..]), Err(Error::Unrecognized)));
}

#[test]
fn absurd_sizes_fail_without_allocating() {
    let mut huge = Spec::new(2, 65535, 65535, BGRA8888);
    assert!(reason(decode(&huge.build(&[]))).contains("尺寸过大"));
    // 尺寸还能收，但数据不够
    huge.w = 4096;
    huge.h = 1;
    assert!(reason(decode(&huge.build(&[]))).contains("截断"));
    // 级数、帧数、面数、层数乘起来远远超出文件：要么说截断，要么（32 位）说头里的数太大
    let mut deep = Spec::new(2, 65535, 1, BGRA8888);
    deep.flags = ENVMAP;
    deep.frames = 65535;
    deep.depth = 65535;
    deep.mips = 255;
    let why = reason(decode(&deep.build(&[0; 16])));
    assert!(why.contains("截断") || why.contains("太大"), "{why}");
}

#[test]
fn every_truncation_of_a_real_layout_fails() {
    // 最大那一级排在文件的最后，所以少任何一个字节都解不出来
    let mut spec = Spec::new(5, 4, 4, DXT5);
    spec.mips = 3;
    let data = spec.build(&[0x5A; 16 * 3]);
    assert!(decode(&data).is_ok());
    for len in 0..data.len() {
        assert!(decode(&data[..len]).is_err(), "{len} 字节不该解得出来");
    }
}

#[test]
fn sniffing_goes_by_the_magic() {
    let spec = Spec::new(2, 1, 1, BGRA8888);
    let data = spec.build(&[1, 2, 3, 4]);
    assert_eq!(sniff(&data, None), Some(Kind::Vtf));
    // 扩展名不管事
    assert_eq!(sniff(&data, Some("png")), Some(Kind::Vtf));
    assert_eq!(sniff(&data[..3], Some("vtf")), None);
    // 内容比扩展名可靠
    assert_eq!(sniff(b"DDS |", Some("vtf")), Some(Kind::Dds));
    assert!(crate::codec::is_image_ext("vtf"));
}

/// srctools（MIT）自带的样本：每种像素格式一份（64×64，带 mipmap），参考图是它测试里存的 PNG。
#[test]
fn srctools_samples_match_their_references() {
    let samples = pairs![
        "sample_a8",
        "sample_abgr8888",
        "sample_argb8888",
        "sample_bgr565",
        "sample_bgr888",
        "sample_bgr888_bluescreen",
        "sample_bgra4444",
        "sample_bgra5551",
        "sample_bgra8888",
        "sample_bgrx5551",
        "sample_bgrx8888",
        "sample_dxt1",
        "sample_dxt1_onebitalpha",
        "sample_dxt3",
        "sample_dxt5",
        "sample_i8",
        "sample_ia88",
        "sample_rgb565",
        "sample_rgb888",
        "sample_rgb888_bluescreen",
        "sample_rgba8888",
        "sample_uv88",
        "sample_uvlx8888",
        "sample_uvwq8888",
    ];
    for (name, vtf, reference) in samples {
        let d = decode_any(vtf).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(d.format, "VTF", "{name}");
        assert!(d.note.is_none(), "{name}: {:?}", d.note);
        let got = still(d);
        let want = still(decode_any(reference).unwrap());
        assert_eq!((got.w, got.h), (want.w, want.h), "{name}");
        assert!(got.px == want.px, "{name}: 像素与参考不同");
    }
}

/// 用 srctools 写出来的合成文件（四象限图，每一帧、每个面的颜色不同），参考图是 srctools 读出来的第一张。
#[test]
fn srctools_layouts_match_their_references() {
    let layouts = pairs![
        "anim3",
        "cube6",
        "cube7",
        "cube6-anim2",
        "v73-dxt5",
        "v74-bgr888",
        "v75-dxt1",
        "wide",
        "tiny-2x2",
    ];
    for (name, vtf, reference) in layouts {
        let got = still(decode_any(vtf).unwrap_or_else(|e| panic!("{name}: {e:?}")));
        let want = still(decode_any(reference).unwrap());
        assert_eq!((got.w, got.h), (want.w, want.h), "{name}");
        assert!(got.px == want.px, "{name}: 像素与参考不同");
        // 第一帧、第一面都是红、蓝、绿、白四个象限
        assert_eq!(quadrants(&got), OPAQUE, "{name}");
    }
}

#[test]
fn notes_on_the_real_layouts() {
    let note = |data: &[u8]| decode_any(data).unwrap().note;
    let cube = include_bytes!("../../../tests/fixtures/vtf/cube6.vtf") as &[u8];
    let seven = include_bytes!("../../../tests/fixtures/vtf/cube7.vtf") as &[u8];
    let anim = include_bytes!("../../../tests/fixtures/vtf/anim3.vtf") as &[u8];
    let both = include_bytes!("../../../tests/fixtures/vtf/cube6-anim2.vtf") as &[u8];
    assert_eq!(note(cube).as_deref(), Some("立方体贴图，只显示第一个面"));
    assert_eq!(note(seven).as_deref(), Some("立方体贴图，只显示第一个面"));
    assert_eq!(note(anim).as_deref(), Some("共 3 帧，只显示第一帧"));
    assert_eq!(
        note(both).as_deref(),
        Some("立方体贴图，只显示第一个面；共 2 帧，只显示第一帧")
    );
}
