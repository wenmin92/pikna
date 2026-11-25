//! 造 EXR 文件的工具：单元测试按需要的布局现造，模糊测试拿 [`files`] 里的一批当种子。
//! （`tests/fixtures/` 里另有 ImageMagick，即 OpenEXR 的 C++ 实现写的样本，这里的是 `exr` 库自己的写入器造的，
//! 两边互为印证。）

use std::io::Cursor;

use exr::prelude::attribute::Chromaticities;
use exr::prelude::{
    AnyChannel, AnyChannels, Blocks, Compression, Encoding, FlatSamples, Image, ImageAttributes,
    IntegerBounds, Layer, LayerAttributes, LineOrder, SmallVec, SpecificChannels, Vec2,
    WritableImage,
};

pub(super) const SCANLINES: Encoding = Encoding {
    compression: Compression::ZIP16,
    blocks: Blocks::ScanLines,
    line_order: LineOrder::Increasing,
};

pub(super) fn encoding(compression: Compression) -> Encoding {
    Encoding {
        compression,
        ..SCANLINES
    }
}

/// 红绿蓝加透明度，四个都是 f32。
pub(super) fn rgba_file(
    size: (usize, usize),
    encoding: Encoding,
    pixel: impl Fn(Vec2<usize>) -> (f32, f32, f32, f32) + Sync + Send,
) -> Vec<u8> {
    let layer = Layer::new(
        size,
        LayerAttributes::default(),
        encoding,
        SpecificChannels::rgba(pixel),
    );
    let mut out = Cursor::new(Vec::new());
    Image::from_layer(layer)
        .write()
        .to_buffered(&mut out)
        .expect("EXR 写得出来");
    out.into_inner()
}

/// 只有红绿蓝，没有透明度通道。
pub(super) fn rgb_file(
    size: (usize, usize),
    pixel: impl Fn(Vec2<usize>) -> (f32, f32, f32) + Sync + Send,
) -> Vec<u8> {
    let layer = Layer::new(
        size,
        LayerAttributes::default(),
        SCANLINES,
        SpecificChannels::rgb(pixel),
    );
    let mut out = Cursor::new(Vec::new());
    Image::from_layer(layer)
        .write()
        .to_buffered(&mut out)
        .expect("EXR 写得出来");
    out.into_inner()
}

/// 一层里任意名字的通道，每个通道每个像素同一个值。
fn channels_of(size: (usize, usize), channels: &[(&str, f32)]) -> AnyChannels<FlatSamples> {
    let list: SmallVec<[AnyChannel<FlatSamples>; 4]> = channels
        .iter()
        .map(|&(name, value)| AnyChannel::new(name, FlatSamples::F32(vec![value; size.0 * size.1])))
        .collect();
    AnyChannels::sort(list)
}

/// 任意名字的通道，每个通道每个像素同一个值。
pub(super) fn channels_file(
    size: (usize, usize),
    channels: &[(&str, f32)],
    chromaticities: Option<Chromaticities>,
) -> Vec<u8> {
    let layer = Layer::new(
        size,
        LayerAttributes::default(),
        SCANLINES,
        channels_of(size, channels),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = chromaticities;
    let mut out = Cursor::new(Vec::new());
    image.write().to_buffered(&mut out).expect("EXR 写得出来");
    out.into_inner()
}

/// 多部分（每部分一层）的文件：每部分有名字，里面的通道各自是常数。
pub(super) fn layers_file(size: (usize, usize), layers: &[(&str, &[(&str, f32)])]) -> Vec<u8> {
    let layers: Vec<Layer<AnyChannels<FlatSamples>>> = layers
        .iter()
        .map(|&(name, channels)| {
            Layer::new(
                size,
                LayerAttributes::named(name),
                SCANLINES,
                channels_of(size, channels),
            )
        })
        .collect();
    let bounds = IntegerBounds::from_dimensions(size);
    let image = Image::from_layers(ImageAttributes::new(bounds), layers);
    let mut out = Cursor::new(Vec::new());
    image.write().to_buffered(&mut out).expect("EXR 写得出来");
    out.into_inner()
}

pub(super) fn rec709() -> Chromaticities {
    Chromaticities {
        red: Vec2(0.64, 0.33),
        green: Vec2(0.30, 0.60),
        blue: Vec2(0.15, 0.06),
        white: Vec2(0.3127, 0.3290),
    }
}

pub(super) fn aces_cg() -> Chromaticities {
    Chromaticities {
        red: Vec2(0.713, 0.293),
        green: Vec2(0.165, 0.830),
        blue: Vec2(0.128, 0.044),
        white: Vec2(0.32168, 0.33767),
    }
}

pub(super) fn rec2020() -> Chromaticities {
    Chromaticities {
        red: Vec2(0.708, 0.292),
        green: Vec2(0.170, 0.797),
        blue: Vec2(0.131, 0.046),
        white: Vec2(0.3127, 0.3290),
    }
}

/// 模糊测试的种子：覆盖读取器的各条路径——单精度与半精度以外的布局（分块、多层、多通道、亮度）、
/// 有损压缩、带色度坐标的、亮度远超 1 的。
pub(in crate::codec) fn files() -> Vec<(&'static str, Vec<u8>)> {
    let gradient = |p: Vec2<usize>| {
        (
            p.x() as f32 / 32.0,
            p.y() as f32 / 16.0,
            0.25 + (p.x() + p.y()) as f32 / 64.0,
            0.5 + p.x() as f32 / 64.0,
        )
    };
    let tiles = Encoding {
        blocks: Blocks::Tiles(Vec2(16, 16)),
        compression: Compression::PIZ,
        line_order: LineOrder::Increasing,
    };
    // 亮度从 1 一路涨到上千，夹着非数、无穷与负值
    let bright = |p: Vec2<usize>| {
        let blue = match (p.x(), p.y()) {
            (5, 5) => f32::NAN,
            (6, 6) => f32::INFINITY,
            (7, 7) => -3.0,
            _ => p.y() as f32,
        };
        (2.0_f32.powf(p.x() as f32 / 3.0), 1.5, blue, 1.0)
    };
    vec![
        ("float-rgba.exr", rgba_file((33, 17), SCANLINES, gradient)),
        ("tiled-piz.exr", rgba_file((41, 29), tiles, gradient)),
        (
            "dwa.exr",
            rgba_file((33, 17), encoding(Compression::DWAA(None)), gradient),
        ),
        (
            "b44.exr",
            rgba_file((33, 17), encoding(Compression::B44A), gradient),
        ),
        (
            "rle.exr",
            rgba_file((33, 17), encoding(Compression::RLE), gradient),
        ),
        (
            "bright.exr",
            rgba_file((33, 17), encoding(Compression::PXR24), bright),
        ),
        (
            "rgb-aces.exr",
            channels_file(
                (8, 8),
                &[("R", 0.8), ("G", 0.4), ("B", 0.1)],
                Some(aces_cg()),
            ),
        ),
        (
            "luma-alpha.exr",
            channels_file((8, 8), &[("Y", 0.5), ("A", 0.75)], None),
        ),
        (
            "multipass.exr",
            channels_file(
                (8, 8),
                &[
                    ("ViewLayer.Combined.R", 1.0),
                    ("ViewLayer.Combined.G", 0.5),
                    ("ViewLayer.Combined.B", 0.25),
                    ("ViewLayer.Combined.A", 1.0),
                    ("ViewLayer.DiffCol.R", 0.0),
                    ("ViewLayer.DiffCol.G", 1.0),
                    ("ViewLayer.DiffCol.B", 0.0),
                    ("ViewLayer.Depth.V", 7.0),
                ],
                None,
            ),
        ),
        (
            "two-parts.exr",
            layers_file(
                (8, 8),
                &[
                    ("depth", &[("Z", 3.0)]),
                    ("beauty", &[("R", 0.9), ("G", 0.2), ("B", 0.1), ("A", 1.0)]),
                ],
            ),
        ),
    ]
}
