use super::*;
use crate::codec::exif;

/// PackBits 编码：两个以上相同的字节压成一段重复，其余当原样段（每段至多 128 字节）。
fn pack(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < row.len() {
        let run = row[i..]
            .iter()
            .take(128)
            .take_while(|&&b| b == row[i])
            .count();
        if run >= 2 {
            out.push((1 - run as i32) as i8 as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        let start = i;
        i += 1;
        while i < row.len() && i - start < 128 && row.get(i + 1) != Some(&row[i]) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend(&row[start..i]);
    }
    out
}

/// 一个图像资源块：8BIM、编号、空名字、长度、数据（补成偶数）。
fn resource(id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = b"8BIM".to_vec();
    out.extend(id.to_be_bytes());
    out.extend([0, 0]);
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// 测试用的 PSD 拼装。
struct Spec {
    wide: bool,
    w: usize,
    h: usize,
    channels: usize,
    depth: u16,
    mode: u16,
    mode_data: Vec<u8>,
    resources: Vec<u8>,
    /// 图层信息开头的图层数（负数：合成图带透明度）；`None` 是连图层信息都没有。
    layers: Option<i16>,
    compression: u16,
    /// 每个通道一整张平面（逐行，每行 `(w × 位数 + 7) / 8` 字节）。
    planes: Vec<Vec<u8>>,
}

impl Spec {
    /// 8 位、没有任何附属数据、不压缩的图。
    fn new(mode: u16, w: usize, h: usize, planes: Vec<Vec<u8>>) -> Spec {
        Spec {
            wide: false,
            w,
            h,
            channels: planes.len(),
            depth: 8,
            mode,
            mode_data: Vec::new(),
            resources: Vec::new(),
            layers: Some(1),
            compression: 0,
            planes,
        }
    }

    fn build(&self) -> Vec<u8> {
        let mut out = b"8BPS".to_vec();
        out.extend(if self.wide { 2u16 } else { 1 }.to_be_bytes());
        out.extend([0; 6]);
        out.extend((self.channels as u16).to_be_bytes());
        out.extend((self.h as u32).to_be_bytes());
        out.extend((self.w as u32).to_be_bytes());
        out.extend(self.depth.to_be_bytes());
        out.extend(self.mode.to_be_bytes());
        out.extend((self.mode_data.len() as u32).to_be_bytes());
        out.extend(&self.mode_data);
        out.extend((self.resources.len() as u32).to_be_bytes());
        out.extend(&self.resources);
        // 图层与蒙版信息：只放“图层信息的长度、图层数”，后面不真的跟图层
        let mut layers = Vec::new();
        if let Some(count) = self.layers {
            if self.wide {
                layers.extend(2u64.to_be_bytes());
            } else {
                layers.extend(2u32.to_be_bytes());
            }
            layers.extend(count.to_be_bytes());
        }
        if self.wide {
            out.extend((layers.len() as u64).to_be_bytes());
        } else {
            out.extend((layers.len() as u32).to_be_bytes());
        }
        out.extend(layers);
        out.extend(self.compression.to_be_bytes());
        let row_bytes = (self.w * usize::from(self.depth)).div_ceil(8);
        if self.compression == 1 {
            let rows: Vec<Vec<u8>> = self
                .planes
                .iter()
                .flat_map(|plane| plane.chunks(row_bytes).map(pack))
                .collect();
            for row in &rows {
                if self.wide {
                    out.extend((row.len() as u32).to_be_bytes());
                } else {
                    out.extend((row.len() as u16).to_be_bytes());
                }
            }
            out.extend(rows.concat());
        } else {
            out.extend(self.planes.concat());
        }
        out
    }

    fn decode(&self) -> Decoded {
        decode(&self.build()).unwrap_or_else(|e| panic!("解码失败: {e:?}"))
    }

    fn bitmap(&self) -> Bitmap {
        self.decode().frames.into_iter().next().unwrap().bmp
    }
}

/// 逐像素的 N 个分量 → N 张平面。
fn planes<const N: usize>(pixels: &[[u8; N]]) -> Vec<Vec<u8>> {
    (0..N)
        .map(|c| pixels.iter().map(|p| p[c]).collect())
        .collect()
}

fn argb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

fn near(a: u32, b: u32, tol: u32) -> bool {
    (0..4).all(|i| ((a >> (8 * i)) & 0xFF).abs_diff((b >> (8 * i)) & 0xFF) <= tol)
}

/// 5×3：第一行一整段重复，第二行互不相同（原样段），第三行两种都有。
fn rgb_5x3() -> (Vec<[u8; 3]>, Vec<u32>) {
    let pixels = vec![
        [255, 0, 0],
        [255, 0, 0],
        [255, 0, 0],
        [255, 0, 0],
        [255, 0, 0],
        [1, 2, 3],
        [4, 5, 6],
        [7, 8, 9],
        [10, 11, 12],
        [13, 14, 15],
        [9, 9, 9],
        [9, 9, 9],
        [0, 0, 255],
        [0, 255, 0],
        [0, 255, 0],
    ];
    let expect = pixels.iter().map(|&[r, g, b]| argb(r, g, b)).collect();
    (pixels, expect)
}

#[test]
fn rgb_raw_and_packbits_agree() {
    let (pixels, expect) = rgb_5x3();
    for compression in [0, 1] {
        let mut spec = Spec::new(3, 5, 3, planes(&pixels));
        spec.compression = compression;
        let d = spec.decode();
        assert_eq!(d.format, "PSD");
        let b = d.frames.into_iter().next().unwrap().bmp;
        assert_eq!((b.w, b.h, b.opaque), (5, 3, true));
        assert_eq!(b.px, expect, "压缩方式 {compression}");
    }
}

#[test]
fn large_documents_use_wide_fields() {
    let (pixels, expect) = rgb_5x3();
    for compression in [0, 1] {
        let mut spec = Spec::new(3, 5, 3, planes(&pixels));
        spec.wide = true;
        spec.compression = compression;
        let d = spec.decode();
        assert_eq!(d.format, "PSB");
        assert_eq!(d.frames[0].bmp.px, expect);
    }
}

#[test]
fn packbits_cases() {
    // 空操作、重复三次、原样三个字节
    let mut out = [0u8; 6];
    unpack(&[0x80, 0xFE, 7, 2, 1, 2, 3], &mut out).unwrap();
    assert_eq!(out, [7, 7, 7, 1, 2, 3]);
    // 超出这一行的部分丢掉
    let mut out = [0u8; 2];
    unpack(&[0xFD, 9], &mut out).unwrap();
    assert_eq!(out, [9, 9]);
    let mut out = [0u8; 2];
    unpack(&[3, 1, 2, 3, 4], &mut out).unwrap();
    assert_eq!(out, [1, 2]);
    // 数据不够：原样段缺字节、重复段缺字节、什么都没有
    for short in [&[3u8, 1, 2][..], &[0xFE][..], &[][..]] {
        assert!(unpack(short, &mut [0u8; 4]).is_err());
    }
    // 只有空操作永远填不满
    assert!(unpack(&[0x80; 10], &mut [0u8; 1]).is_err());
}

#[test]
fn extra_channels_are_alpha_only_when_the_layer_count_is_negative() {
    let pixels = [[10, 20, 30, 128], [40, 50, 60, 255], [70, 80, 90, 0]];
    let mut spec = Spec::new(3, 3, 1, planes(&pixels));
    // 负的图层数：第四个通道是透明度
    spec.layers = Some(-2);
    let b = spec.bitmap();
    assert!(!b.opaque);
    let half = |c: u32| (c * 128 + 127) / 255;
    assert_eq!(
        b.px,
        [
            128 << 24 | half(10) << 16 | half(20) << 8 | half(30),
            argb(40, 50, 60),
            0
        ]
    );
    // 正的图层数、没有图层信息：多出来的通道是选区、专色之类，画面不透明
    for layers in [Some(2), Some(0), None] {
        spec.layers = layers;
        let b = spec.bitmap();
        assert!(b.opaque, "{layers:?}");
        assert_eq!(b.px[0], argb(10, 20, 30));
    }
    // 负的图层数但根本没有多出来的通道：同样不透明
    let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
    spec.layers = Some(-1);
    assert!(spec.bitmap().opaque);
}

#[test]
fn gray_16_bit_and_gray_with_alpha() {
    let mut spec = Spec::new(1, 3, 1, vec![vec![0x00, 0x00, 0x80, 0x00, 0xFF, 0xFF]]);
    spec.depth = 16;
    assert_eq!(
        spec.bitmap().px,
        [argb(0, 0, 0), argb(128, 128, 128), argb(255, 255, 255)]
    );
    let mut spec = Spec::new(1, 2, 1, planes(&[[200, 100], [255, 255]]));
    spec.layers = Some(-1);
    let b = spec.bitmap();
    assert!(!b.opaque);
    assert_eq!(b.px[0], (100 << 24) | (78 * 0x0001_0101));
    assert_eq!(b.px[1], argb(255, 255, 255));
}

#[test]
fn indexed_palette_and_transparent_index() {
    let mut table = vec![0u8; 768];
    for (i, color) in [[255, 0, 0], [0, 255, 0], [0, 0, 255]].iter().enumerate() {
        for (c, &v) in color.iter().enumerate() {
            table[c * 256 + i] = v;
        }
    }
    let mut spec = Spec::new(2, 4, 1, vec![vec![0, 1, 2, 1]]);
    spec.mode_data = table;
    assert_eq!(
        spec.bitmap().px,
        [
            argb(255, 0, 0),
            argb(0, 255, 0),
            argb(0, 0, 255),
            argb(0, 255, 0)
        ]
    );
    // 指定了透明的序号：那些像素全透明
    spec.resources = resource(RES_TRANSPARENCY_INDEX, &[0, 1]);
    let b = spec.bitmap();
    assert!(!b.opaque);
    assert_eq!(b.px, [argb(255, 0, 0), 0, argb(0, 0, 255), 0]);
    // 调色板缺了：缺的颜色是黑色，不 panic
    spec.mode_data = Vec::new();
    assert!(spec
        .bitmap()
        .px
        .iter()
        .all(|&p| p == 0 || p == argb(0, 0, 0)));
}

#[test]
fn cmyk_is_stored_inverted() {
    // 通道存的是“余量”：255 是没有油墨
    let pixels = [
        [255, 255, 255, 255], // 白纸
        [0, 255, 255, 255],   // 满版的青
        [255, 255, 255, 0],   // 满版的黑
        [128, 128, 128, 128],
    ];
    let b = Spec::new(4, 4, 1, planes(&pixels)).bitmap();
    let mid = (128 * 128 + 127) / 255;
    assert_eq!(
        b.px,
        [
            argb(255, 255, 255),
            argb(0, 255, 255),
            argb(0, 0, 0),
            argb(mid as u8, mid as u8, mid as u8)
        ]
    );
}

#[test]
fn lab_white_black_and_middle_gray() {
    let pixels = [
        [255, 128, 128],
        [0, 128, 128],
        [128, 128, 128],
        [200, 190, 60],
    ];
    let b = Spec::new(9, 4, 1, planes(&pixels)).bitmap();
    assert!(near(b.px[0], argb(255, 255, 255), 1), "{:08X}", b.px[0]);
    assert!(near(b.px[1], argb(0, 0, 0), 0), "{:08X}", b.px[1]);
    // L* = 50 的中性灰约为 sRGB 119
    assert!(near(b.px[2], argb(119, 119, 119), 2), "{:08X}", b.px[2]);
    // a* > 0、b* < 0：偏洋红，红多于绿
    let p = b.px[3];
    assert!((p >> 16 & 0xFF) > (p >> 8 & 0xFF) + 40, "{p:08X}");
}

#[test]
fn one_bit_bitmap_is_black_where_set() {
    // 宽 10：每行 2 字节，最后 6 位是填充
    let mut spec = Spec::new(0, 10, 2, vec![vec![0b1010_1010, 0b1000_0000, 0, 0]]);
    spec.depth = 1;
    let b = spec.bitmap();
    let (black, white) = (argb(0, 0, 0), argb(255, 255, 255));
    for x in 0..10 {
        assert_eq!(b.px[x], if x % 2 == 0 { black } else { white }, "x = {x}");
        assert_eq!(b.px[10 + x], white);
    }
}

#[test]
fn float_channels_are_srgb_encoded() {
    let f = |v: f32| v.to_be_bytes().to_vec();
    let mut spec = Spec::new(
        3,
        2,
        1,
        vec![
            [f(0.0), f(2.0)].concat(),
            [f(0.5), f(f32::NAN)].concat(),
            [f(1.0), f(-1.0)].concat(),
        ],
    );
    spec.depth = 32;
    let b = spec.bitmap();
    let (r, g, bl) = (b.px[0] >> 16 & 0xFF, b.px[0] >> 8 & 0xFF, b.px[0] & 0xFF);
    assert_eq!((r, bl), (0, 255));
    assert!(g.abs_diff(188) <= 1, "{g}");
    // 超出范围的截断，NaN 当 0
    assert_eq!(b.px[1], argb(255, 0, 0));
    // 透明度不做编码
    let mut spec = Spec::new(1, 1, 1, vec![f(1.0), f(0.5)]);
    spec.depth = 32;
    spec.layers = Some(-1);
    assert_eq!(spec.bitmap().px[0] >> 24, 128);
}

#[test]
fn duotone_and_multichannel_say_what_they_show() {
    for (mode, channels, note) in [(8, 1, "双色调"), (7, 2, "多通道")] {
        let spec = Spec::new(mode, 2, 1, vec![vec![50, 200]; channels]);
        let d = spec.decode();
        assert!(d.note.unwrap().contains(note));
        assert_eq!(d.frames[0].bmp.px, [argb(50, 50, 50), argb(200, 200, 200)]);
    }
}

#[test]
fn missing_composite_is_explained() {
    let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
    // 版本信息：版本 1，hasRealMergedData = 0，两个空的 Unicode 字符串，文件版本 1
    let info = [&1u32.to_be_bytes()[..], &[0], &[0; 8], &1u32.to_be_bytes()].concat();
    spec.resources = resource(RES_VERSION_INFO, &info);
    let Err(Error::Failed(why)) = decode(&spec.build()) else {
        panic!("应当报错");
    };
    assert!(why.contains("最大兼容"), "{why}");
    // 有合成图的标记：照常解码
    let mut info = info;
    info[4] = 1;
    spec.resources = resource(RES_VERSION_INFO, &info);
    assert_eq!(spec.bitmap().px[0], argb(1, 2, 3));
}

/// 8×4 的 JPEG，当缩略图用。
const THUMB: &[u8] = include_bytes!("../../../tests/fixtures/thumb.jpg");

/// 版本信息资源：版本 1，是否有真的合成图（`real`），两个空的 Unicode 字符串，文件版本 1。
fn version_info(real: bool) -> Vec<u8> {
    let info = [
        &1u32.to_be_bytes()[..],
        &[u8::from(real)],
        &[0; 8],
        &1u32.to_be_bytes(),
    ]
    .concat();
    resource(RES_VERSION_INFO, &info)
}

/// 缩略图资源：28 字节的头（格式、宽、高、每行字节数、总字节数、压缩后字节数、位深、平面数）加数据。
fn thumbnail_resource(format: u32, jpeg_bytes: &[u8]) -> Vec<u8> {
    let mut data = format.to_be_bytes().to_vec();
    data.extend([0, 0, 0, 8, 0, 0, 0, 4, 0, 0, 0, 24, 0, 0, 0, 96]);
    data.extend((jpeg_bytes.len() as u32).to_be_bytes());
    data.extend(24u16.to_be_bytes());
    data.extend(1u16.to_be_bytes());
    data.extend(jpeg_bytes);
    assert_eq!(data.len(), THUMBNAIL_HEADER + jpeg_bytes.len());
    resource(RES_THUMBNAIL, &data)
}

#[test]
fn without_a_composite_the_thumbnail_is_shown_and_says_so() {
    for wide in [false, true] {
        let mut spec = Spec::new(3, 5, 3, planes(&[[1, 2, 3]; 15]));
        spec.wide = wide;
        spec.resources = [
            version_info(false),
            thumbnail_resource(1, THUMB),
            resource(RES_ICC, b"profile"),
            resource(RES_XMP, b"<x:xmpmeta/>"),
        ]
        .concat();
        let d = spec.decode();
        assert_eq!(d.format, if wide { "PSB" } else { "PSD" });
        let b = &d.frames[0].bmp;
        assert_eq!((b.w, b.h), (8, 4), "显示的是缩略图，不是 5×3 的填充");
        let note = d.note.as_deref().expect("要说明这是缩略图");
        assert!(note.contains("缩略图") && note.contains("5×3"), "{note}");
        // 文档自己的元数据照给；配置文件不给（缩略图不一定按它算的）；也不是能无损存回去的 JPEG
        assert_eq!(d.meta.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
        assert!(d.meta.icc.is_none());
        assert!(d.jpeg_orientation.is_none());
        // 有真的合成图就用合成图，缩略图不碍事
        spec.resources = [version_info(true), thumbnail_resource(1, THUMB)].concat();
        let b = spec.bitmap();
        assert_eq!((b.w, b.h), (5, 3));
    }
}

#[test]
fn a_thumbnail_that_cannot_be_used_leaves_the_reason() {
    let cases = [
        ("没有缩略图", Vec::new()),
        ("原始 RGB 格式的缩略图", thumbnail_resource(0, THUMB)),
        ("数据不是 JPEG", thumbnail_resource(1, b"not a jpeg at all")),
        (
            "JPEG 被截断",
            thumbnail_resource(1, &THUMB[..THUMB.len() / 2]),
        ),
        ("头不完整", resource(RES_THUMBNAIL, &[0, 0, 0, 1, 0, 0])),
        ("没有数据", resource(RES_THUMBNAIL, &[0, 0, 0, 1])),
    ];
    for (what, thumbnail) in cases {
        let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
        spec.resources = [version_info(false), thumbnail].concat();
        let Err(Error::Failed(why)) = decode(&spec.build()) else {
            panic!("{what}：应当报错");
        };
        assert!(why.contains("最大兼容"), "{what}：{why}");
    }
}

#[test]
fn resources_fill_the_metadata() {
    // 方向是 6 的最小 EXIF：像素没有转，带出去的方向标签要改成 1
    let mut exif_data = b"II*\0\x08\0\0\0\x01\0".to_vec();
    exif_data.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    let iptc = [0x1C, 2, 5, 0, 2, b'h', b'i'];
    let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
    spec.resources = [
        resource(RES_ICC, b"profile"),
        resource(iptc::PHOTOSHOP_IPTC, &iptc),
        resource(RES_EXIF, &exif_data),
        resource(RES_XMP, b"<x:xmpmeta/>"),
        // 不认识的资源与未对齐的长度都不碍事
        resource(0x03ED, &[1, 2, 3]),
    ]
    .concat();
    let meta = spec.decode().meta;
    assert_eq!(meta.icc.as_deref(), Some(&b"profile"[..]));
    assert_eq!(meta.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
    assert_eq!(meta.iptc.as_deref(), Some(&iptc[..]));
    let exif_out = meta.exif.expect("EXIF");
    assert_eq!(exif::orientation(&exif_out), Some(1));
    // Lab 不带配置文件
    let mut lab = Spec::new(9, 1, 1, planes(&[[128, 128, 128]]));
    lab.resources = resource(RES_ICC, b"profile");
    assert!(lab.decode().meta.icc.is_none());
    // 资源块坏了：已经读到的照用，不 panic
    spec.resources.truncate(spec.resources.len() - 5);
    assert_eq!(spec.bitmap().px[0], argb(1, 2, 3));
}

#[test]
fn every_truncation_is_an_error() {
    let (pixels, _) = rgb_5x3();
    for compression in [0, 1] {
        let mut spec = Spec::new(3, 5, 3, planes(&pixels));
        spec.compression = compression;
        spec.resources = resource(RES_XMP, b"<x/>");
        let full = spec.build();
        for len in 0..full.len() {
            assert!(decode(&full[..len]).is_err(), "截到 {len} 字节仍然解出来了");
        }
        assert!(decode(&full).is_ok());
    }
}

#[test]
fn nonsense_headers_are_errors() {
    let ok = Spec::new(3, 2, 2, planes(&[[1, 2, 3]; 4]));
    assert!(decode(&ok.build()).is_ok());
    type Case = (&'static str, fn(&mut Spec));
    let cases: [Case; 9] = [
        ("宽为 0", |s| s.w = 0),
        ("高为 0", |s| s.h = 0),
        ("宽过大", |s| s.w = MAX_EDGE + 1),
        ("像素太多", |s| (s.w, s.h) = (MAX_EDGE, MAX_EDGE)),
        ("颜色通道不够", |s| s.channels = 2),
        ("通道太多", |s| s.channels = MAX_CHANNELS + 1),
        ("索引色 16 位", |s| (s.mode, s.depth) = (2, 16)),
        ("RGB 1 位", |s| s.depth = 1),
        ("未知的颜色模式", |s| s.mode = 5),
    ];
    for (what, change) in cases {
        let mut spec = Spec::new(3, 2, 2, planes(&[[1, 2, 3]; 4]));
        change(&mut spec);
        assert!(
            matches!(decode(&spec.build()), Err(Error::Failed(_))),
            "{what}"
        );
    }
    // 版本号不对
    let mut bytes = ok.build();
    bytes[5] = 3;
    assert!(matches!(decode(&bytes), Err(Error::Failed(_))));
    // 不是 PSD
    assert!(matches!(decode(b"8BPX"), Err(Error::Unrecognized)));
}

#[test]
fn unsupported_compression_is_refused_by_name() {
    for compression in [2, 3, 9] {
        let mut spec = Spec::new(3, 1, 1, planes(&[[1, 2, 3]]));
        spec.compression = compression;
        let Err(Error::Failed(why)) = decode(&spec.build()) else {
            panic!("应当报错");
        };
        assert!(
            why.contains("ZIP") || why.contains("压缩方式"),
            "{compression}: {why}"
        );
    }
}

#[test]
fn lying_row_counts_are_errors() {
    let (pixels, _) = rgb_5x3();
    let mut spec = Spec::new(3, 5, 3, planes(&pixels));
    spec.compression = 1;
    let mut bytes = spec.build();
    // 第一行的字节数改成远大于文件
    let counts = bytes.len() - spec.build().len();
    assert_eq!(counts, 0);
    let table = bytes.len()
        - (2 + 9 * 2)
        - spec
            .planes
            .iter()
            .flat_map(|p| p.chunks(5).map(|r| pack(r).len()))
            .sum::<usize>();
    bytes[table..table + 2].copy_from_slice(&u16::MAX.to_be_bytes());
    assert!(decode(&bytes).is_err());
}
