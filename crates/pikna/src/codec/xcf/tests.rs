//! XCF 解码测试。
//!
//! 两路对照：一路是自写的写入器（`samples`）造出的文件，期望值按公式算（不借用被测的代码）；
//! 另一路是 GIMP 自己存的文件与它导出的合成图（`tests/fixtures/`，由 GIMP 3.2 生成）。

use std::io::Write;

use flate2::write::GzEncoder;
use flate2::Compression;
use pikna_raster::Bitmap;

use super::samples::{be16, be_f32, be_half, quad8, Image, Layer, Pack};
use crate::codec::fixture_tests::{assert_quads, near, still, OPAQUE, WITH_ALPHA};
use crate::codec::{decode, decode_hint, sniff, Decoded, Error, Kind};
use crate::meta::testkit::icc_profile;

fn render(image: &Image) -> Decoded {
    decode(&image.write()).unwrap_or_else(|e| panic!("解码失败: {e:?}"))
}

fn bitmap(image: &Image) -> Bitmap {
    still(render(image))
}

/// 一个像素拆成预乘后的 [r, g, b, a]。
fn channels(p: u32) -> [u8; 4] {
    [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]
}

fn pixel(b: &Bitmap, x: usize, y: usize) -> [u8; 4] {
    channels(b.px[y * b.w + x])
}

fn assert_pixel(b: &Bitmap, (x, y): (usize, usize), expect: [u8; 4], tol: u8) {
    let got = pixel(b, x, y);
    let ok = got.iter().zip(expect).all(|(g, e)| g.abs_diff(e) <= tol);
    assert!(ok, "({x},{y}): 得到 {got:?}，期望 {expect:?}（容差 {tol}）");
}

fn quad_layer(alpha: bool) -> Layer {
    let kind = if alpha { 1 } else { 0 };
    Layer::new("quad", (16, 8), kind, quad8(alpha))
}

// ───────────────────────────── 图层与文件结构 ─────────────────────────────

#[test]
fn one_layer_in_every_compression_and_every_pointer_size() {
    // 版本 0 的头是 “file”，没有精度字段；版本 11 起指针是八个字节；版本 20 起每层末尾多一串效果指针
    for version in [0, 1, 3, 4, 7, 10, 11, 14, 20] {
        for pack in [Pack::None, Pack::Rle, Pack::Zlib] {
            // 版本 4 里 8 位伽马编码是 0，往后是 150
            let precision = if version == 4 { 0 } else { 150 };
            let image = Image::rgb8(16, 8, vec![quad_layer(false)])
                .version(version)
                .pack(pack)
                .precision(precision, 1);
            let d = render(&image);
            assert_eq!(d.format, "XCF");
            assert!(d.note.is_none(), "版本 {version} {pack:?}：{:?}", d.note);
            let b = still(d);
            assert!(b.opaque);
            assert_quads(&b, OPAQUE, 0);
        }
    }
}

#[test]
fn without_a_compression_property_tiles_are_rle() {
    let mut image = Image::rgb8(16, 8, vec![quad_layer(false)]);
    image.omit_pack_prop = true;
    assert_quads(&bitmap(&image), OPAQUE, 0);
}

#[test]
fn alpha_is_kept() {
    let b = bitmap(&Image::rgb8(16, 8, vec![quad_layer(true)]));
    assert!(!b.opaque);
    assert_quads(&b, WITH_ALPHA, 1);
}

#[test]
fn a_canvas_larger_than_one_tile_is_assembled_from_tiles() {
    // 150×70：3×2 个图块，边上的不满 64；每个像素的颜色由位置决定
    let (w, h) = (150u32, 70u32);
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            pixels.extend([
                (x * 5 % 256) as u8,
                (y * 7 % 256) as u8,
                ((x + y) % 256) as u8,
                255,
            ]);
        }
    }
    for pack in [Pack::None, Pack::Rle, Pack::Zlib] {
        let layer = Layer::new("tiles", (w, h), 1, pixels.clone());
        let b = bitmap(&Image::rgb8(w, h, vec![layer]).pack(pack));
        assert_eq!((b.w, b.h), (150, 70));
        for (x, y) in [
            (0, 0),
            (63, 0),
            (64, 0),
            (127, 63),
            (128, 64),
            (149, 69),
            (70, 40),
        ] {
            let expect = [
                (x * 5 % 256) as u8,
                (y * 7 % 256) as u8,
                ((x + y) % 256) as u8,
                255,
            ];
            assert_pixel(&b, (x as usize, y as usize), expect, 0);
        }
    }
}

#[test]
fn rle_long_runs_and_long_literals_round_trip() {
    // 整图同色（长重复），再换成每个字节都不同的噪声（长原样）
    let (w, h) = (64u32, 64u32);
    let flat = Layer::solid("flat", (w, h), [10, 200, 30, 255]);
    let b = bitmap(&Image::rgb8(w, h, vec![flat]));
    assert_pixel(&b, (63, 63), [10, 200, 30, 255], 0);

    let noise: Vec<u8> = (0..w * h * 4)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .enumerate()
        .map(|(i, v)| if i % 4 == 3 { 255 } else { v })
        .collect();
    let layer = Layer::new("noise", (w, h), 1, noise.clone());
    let b = bitmap(&Image::rgb8(w, h, vec![layer]));
    for (i, p) in noise.chunks_exact(4).enumerate() {
        assert_eq!(
            pixel(&b, i % 64, i / 64),
            [p[0], p[1], p[2], 255],
            "像素 {i}"
        );
    }
}

#[test]
fn layers_are_clipped_to_the_canvas_and_stacked_bottom_up() {
    let base = Layer::solid("base", (16, 8), [255, 255, 255, 255]);
    // 红色的层有一部分在画布外面：覆盖 x∈[-4,4)、y∈[-2,2)
    let red = Layer::solid("red", (8, 4), [255, 0, 0, 255]).at(-4, -2);
    // 蓝色的层压在最上面，也伸出了右下角
    let blue = Layer::solid("blue", (8, 8), [0, 0, 255, 255]).at(12, 4);
    let b = bitmap(&Image::rgb8(16, 8, vec![blue, red, base]));
    assert_pixel(&b, (0, 0), [255, 0, 0, 255], 0);
    assert_pixel(&b, (3, 1), [255, 0, 0, 255], 0);
    assert_pixel(&b, (4, 1), [255, 255, 255, 255], 0);
    assert_pixel(&b, (3, 2), [255, 255, 255, 255], 0);
    assert_pixel(&b, (12, 4), [0, 0, 255, 255], 0);
    assert_pixel(&b, (15, 7), [0, 0, 255, 255], 0);
    assert_pixel(&b, (11, 4), [255, 255, 255, 255], 0);
}

#[test]
fn hidden_layers_are_not_drawn() {
    let base = Layer::solid("base", (16, 8), [0, 255, 0, 255]);
    let mut hidden = Layer::solid("hidden", (16, 8), [255, 0, 0, 255]);
    hidden.visible = false;
    let b = bitmap(&Image::rgb8(16, 8, vec![hidden, base]));
    assert_pixel(&b, (5, 5), [0, 255, 0, 255], 0);
}

#[test]
fn a_lone_translucent_layer_keeps_its_own_colour_and_alpha() {
    // 最底下的层下面没有东西可混：颜色不变，只有不透明度
    let layer = Layer::solid("only", (16, 8), [255, 0, 0, 255]).opacity(128);
    let b = bitmap(&Image::rgb8(16, 8, vec![layer]));
    assert!(!b.opaque);
    assert_pixel(&b, (3, 3), [128, 0, 0, 128], 1);
}

#[test]
fn float_opacity_overrides_the_integer_one() {
    let layer = Layer::solid("only", (16, 8), [0, 0, 255, 255]).opacity(255);
    let mut layer = layer;
    layer.float_opacity = Some(0.25);
    let b = bitmap(&Image::rgb8(16, 8, vec![layer]));
    assert_pixel(&b, (3, 3), [0, 0, 64, 64], 1);
}

#[test]
fn the_canvas_is_clear_where_no_layer_reaches() {
    let layer = Layer::solid("small", (4, 4), [255, 0, 0, 255]).at(2, 2);
    let b = bitmap(&Image::rgb8(16, 8, vec![layer]));
    assert!(!b.opaque);
    assert_pixel(&b, (0, 0), [0, 0, 0, 0], 0);
    assert_pixel(&b, (2, 2), [255, 0, 0, 255], 0);
    assert_pixel(&b, (6, 2), [0, 0, 0, 0], 0);
}

// ───────────────────────────── 别的颜色模式与精度 ─────────────────────────────

#[test]
fn grayscale_and_indexed_images() {
    // 灰度：每个象限一个亮度；灰度加 alpha
    let mut gray = Vec::new();
    for y in 0..8 {
        for x in 0..16 {
            gray.push(match (x < 8, y < 4) {
                (true, true) => 0,
                (false, true) => 85,
                (true, false) => 170,
                (false, false) => 255,
            });
        }
    }
    let mut image = Image::rgb8(16, 8, vec![Layer::new("g", (16, 8), 2, gray)]);
    image.base = 1;
    let b = bitmap(&image);
    assert_pixel(&b, (2, 1), [0, 0, 0, 255], 0);
    assert_pixel(&b, (13, 1), [85, 85, 85, 255], 0);
    assert_pixel(&b, (2, 6), [170, 170, 170, 255], 0);
    assert_pixel(&b, (13, 6), [255, 255, 255, 255], 0);

    let with_alpha: Vec<u8> = (0..16 * 8)
        .flat_map(|i| [200, if i % 16 < 8 { 255 } else { 128 }])
        .collect();
    let mut image = Image::rgb8(16, 8, vec![Layer::new("ga", (16, 8), 3, with_alpha)]);
    image.base = 1;
    let b = bitmap(&image);
    assert!(!b.opaque);
    assert_pixel(&b, (2, 2), [200, 200, 200, 255], 0);
    assert_pixel(&b, (13, 2), [100, 100, 100, 128], 1);

    // 索引色：调色板里四种颜色
    let palette = [[255, 0, 0], [0, 0, 255], [0, 255, 0], [255, 255, 255]];
    let mut indices = Vec::new();
    for y in 0..8 {
        for x in 0..16 {
            indices.push(match (x < 8, y < 4) {
                (true, true) => 0,
                (false, true) => 1,
                (true, false) => 2,
                (false, false) => 3,
            });
        }
    }
    let mut image = Image::rgb8(16, 8, vec![Layer::new("i", (16, 8), 4, indices)]);
    image.base = 2;
    image.palette = palette.to_vec();
    assert_quads(&bitmap(&image), OPAQUE, 0);
}

#[test]
fn indexed_alpha_is_smooth() {
    // GIMP 3 里索引色的 alpha 是平滑的，不是老版本那样在 128 上一刀切（对着 GIMP 3.2.8 核对过）
    let palette = [[255, 0, 0], [0, 0, 255]];
    let mut pixels = Vec::new();
    for i in 0..16 * 8 {
        pixels.extend(match i % 16 {
            0..=3 => [0, 255],
            4..=7 => [1, 128],
            8..=11 => [0, 127],
            _ => [1, 0],
        });
    }
    let mut image = Image::rgb8(16, 8, vec![Layer::new("ia", (16, 8), 5, pixels)]);
    image.base = 2;
    image.palette = palette.to_vec();
    let b = bitmap(&image);
    assert_pixel(&b, (1, 0), [255, 0, 0, 255], 0);
    assert_pixel(&b, (5, 0), [0, 0, 128, 128], 1);
    assert_pixel(&b, (9, 0), [127, 0, 0, 127], 1);
    assert_pixel(&b, (13, 0), [0, 0, 0, 0], 0);
}

/// 把 [`quad8`] 的八位值换成别的精度。`version`：文件的版本，多字节的采样值版本 12 起是大端，
/// 更早的版本原样存内存里的小端值。
fn quad_samples(alpha: bool, version: u32, encode: impl Fn(f32) -> Vec<u8>) -> Vec<u8> {
    quad8(alpha)
        .into_iter()
        .flat_map(|v| {
            let mut sample = encode(f32::from(v) / 255.0);
            if version < 12 {
                sample.reverse();
            }
            sample
        })
        .collect()
}

#[test]
fn sixteen_bit_integers_in_gamma_and_linear_encodings() {
    // 低位与高位不同，字节序弄反了就会错
    let u16s = |v: f32| be16(&[(v * 65535.0).round() as u16 | 0x0f]);
    // 精度编号在版本 4（0、1、2……）、5 与 6（100、150……，半精度 400）、7 起（半精度 500）里各有各的编法
    for (version, precision) in [
        (4, 1),
        (5, 250),
        (6, 250),
        (7, 250),
        (10, 250),
        (11, 250),
        (12, 250),
        (14, 250),
    ] {
        let layer = Layer::new("q16", (16, 8), 1, quad_samples(true, version, u16s));
        let image = Image::rgb8(16, 8, vec![layer])
            .version(version)
            .precision(precision, 2);
        assert_quads(&bitmap(&image), WITH_ALPHA, 1);
    }
    // 线性光精度：0 与 1 在两端不变，所以象限的颜色一样
    for (version, precision) in [(5, 200), (10, 200), (14, 200)] {
        let layer = Layer::new("q16", (16, 8), 1, quad_samples(true, version, u16s));
        let image = Image::rgb8(16, 8, vec![layer])
            .version(version)
            .precision(precision, 2);
        assert_quads(&bitmap(&image), WITH_ALPHA, 1);
    }
}

#[test]
fn floating_point_precisions() {
    #[derive(Clone, Copy)]
    enum Width {
        Single,
        Half,
        Double,
    }
    for (name, version, precision, bytes, width) in [
        ("线性 float", 10, 600, 4, Width::Single),
        ("伽马 float", 10, 650, 4, Width::Single),
        ("感知 float", 14, 675, 4, Width::Single),
        ("线性 half", 10, 500, 2, Width::Half),
        ("伽马 half", 10, 550, 2, Width::Half),
        ("版本 4 的 float", 4, 4, 4, Width::Single),
        ("版本 4 的 half", 4, 3, 2, Width::Half),
        ("版本 5 的 float", 5, 500, 4, Width::Single),
        ("版本 5 的 half", 5, 400, 2, Width::Half),
        ("双精度", 14, 700, 8, Width::Double),
        ("线性 float（版本 12，大端）", 12, 600, 4, Width::Single),
        ("线性 float（版本 14）", 14, 600, 4, Width::Single),
        ("线性 half（版本 14）", 14, 500, 2, Width::Half),
    ] {
        let data = quad_samples(true, version, |v| match width {
            Width::Single => be_f32(&[v]),
            Width::Half => be_half(&[v]),
            Width::Double => f64::from(v).to_be_bytes().to_vec(),
        });
        let layer = Layer::new("f", (16, 8), 1, data);
        let image = Image::rgb8(16, 8, vec![layer])
            .version(version)
            .precision(precision, bytes);
        let d = decode(&image.write()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let b = still(d);
        assert_quads(&b, WITH_ALPHA, 1);
    }
}

#[test]
fn linear_light_values_are_encoded_for_display() {
    // 线性 0.5 显示出来是 sRGB 的 188；伽马编码的 0.5 显示出来就是 128（版本 10：小端）
    let samples = |v: f32| {
        (0..16 * 8)
            .flat_map(|_| [v, v, v, 1.0])
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<u8>>()
    };
    let linear =
        Image::rgb8(16, 8, vec![Layer::new("l", (16, 8), 1, samples(0.5))]).precision(600, 4);
    assert_pixel(&bitmap(&linear), (3, 3), [188, 188, 188, 255], 1);
    let gamma =
        Image::rgb8(16, 8, vec![Layer::new("g", (16, 8), 1, samples(0.5))]).precision(650, 4);
    assert_pixel(&bitmap(&gamma), (3, 3), [128, 128, 128, 255], 1);
}

// ───────────────────────────── 蒙版 ─────────────────────────────

#[test]
fn a_layer_mask_scales_the_layers_alpha() {
    let mask: Vec<u8> = (0..16 * 8)
        .map(|i| if i % 16 < 8 { 255 } else { 128 })
        .collect();
    let layer = Layer::solid("m", (16, 8), [255, 0, 0, 255]).mask(mask);
    let b = bitmap(&Image::rgb8(16, 8, vec![layer]));
    assert_pixel(&b, (2, 2), [255, 0, 0, 255], 0);
    assert_pixel(&b, (13, 2), [128, 0, 0, 128], 1);

    // 蒙版跟着图层走，不跟着画布
    let mask = vec![255; 8 * 4];
    let layer = Layer::solid("m", (8, 4), [0, 0, 255, 255])
        .at(4, 2)
        .mask(mask);
    let b = bitmap(&Image::rgb8(16, 8, vec![layer]));
    assert_pixel(&b, (5, 3), [0, 0, 255, 255], 0);
    assert_pixel(&b, (3, 3), [0, 0, 0, 0], 0);
}

#[test]
fn a_disabled_mask_is_ignored() {
    let mut layer = Layer::solid("m", (16, 8), [255, 0, 0, 255]).mask(vec![0; 16 * 8]);
    layer.apply_mask = Some(false);
    let b = bitmap(&Image::rgb8(16, 8, vec![layer]));
    assert_pixel(&b, (2, 2), [255, 0, 0, 255], 0);
}

// ───────────────────────────── 图层模式与合成 ─────────────────────────────
//
// 期望值按公式用双精度算（sRGB 曲线 ↔ 线性光），不借用被测的代码；与 GIMP 本身的逐像素对照在
// `oracle` 与 `tests/fixtures/xcf/` 里。

/// sRGB 编码的 0..=255 → 线性光。
fn linear(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// 线性光 → sRGB 编码的 0..=255。
fn srgb(l: f64) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

fn solid(rgba: [u8; 4]) -> Layer {
    Layer::solid("l", (16, 8), rgba)
}

fn group() -> Layer {
    Layer::group("g", (0, 0), (16, 8))
}

#[test]
fn translucent_layers_mix_in_linear_light() {
    // 50% 的红盖在白上：绿、蓝通道是线性光里的一半，不是编码值的一半
    let top = solid([255, 0, 0, 255]).opacity(128);
    let b = bitmap(&Image::rgb8(16, 8, vec![top, solid([255, 255, 255, 255])]));
    let half = srgb(1.0 - f64::from(128u8) / 255.0);
    assert_pixel(&b, (3, 3), [255, half, half, 255], 1);
    assert!((180..=195).contains(&half), "{half}");
}

#[test]
fn multiply_works_in_linear_light_and_screen_in_perceptual_space() {
    let grey = [128, 128, 128, 255];
    let product = srgb(linear(128) * linear(128));
    let b = bitmap(&Image::rgb8(16, 8, vec![solid(grey).mode(30), solid(grey)]));
    assert_pixel(&b, (3, 3), [product, product, product, 255], 1);
    // 滤色在感知（编码值）空间里混：1 - (1 - 0.502)²
    let c = f64::from(128u8) / 255.0;
    let screen = ((1.0 - (1.0 - c) * (1.0 - c)) * 255.0).round() as u8;
    let b = bitmap(&Image::rgb8(16, 8, vec![solid(grey).mode(31), solid(grey)]));
    assert_pixel(&b, (3, 3), [screen, screen, screen, 255], 1);
}

#[test]
fn legacy_modes_work_on_the_encoded_values() {
    let grey = [128, 128, 128, 255];
    let c = f64::from(128u8) / 255.0;
    let product = (c * c * 255.0).round() as u8;
    let b = bitmap(&Image::rgb8(16, 8, vec![solid(grey).mode(3), solid(grey)]));
    assert_pixel(&b, (3, 3), [product, product, product, 255], 1);
}

#[test]
fn the_bottom_layer_ignores_its_mode_and_missing_modes_are_normal() {
    let b = bitmap(&Image::rgb8(
        16,
        8,
        vec![solid([10, 200, 30, 255]).mode(30)],
    ));
    assert_pixel(&b, (3, 3), [10, 200, 30, 255], 0);
    // 没有模式属性：普通模式，盖得严严实实
    let mut top = solid([255, 0, 0, 255]);
    top.mode = None;
    let b = bitmap(&Image::rgb8(16, 8, vec![top, solid([0, 255, 0, 255])]));
    assert_pixel(&b, (3, 3), [255, 0, 0, 255], 0);
}

#[test]
fn modes_that_layers_cannot_take_are_drawn_as_normal() {
    // GIMP 把“行为在后面”（2、29）、老的颜色擦除（22）、替换与覆盖、反擦除（62–64）拒之门外
    for mode in [2, 22, 29, 61, 62, 63, 64] {
        let d = render(&Image::rgb8(
            16,
            8,
            vec![solid([255, 0, 0, 255]).mode(mode), solid([0, 255, 0, 255])],
        ));
        assert!(d.note.is_none(), "模式 {mode}：{:?}", d.note);
        assert_pixel(&still(d), (3, 3), [255, 0, 0, 255], 0);
    }
    // 编号超出了 GIMP 3.2 的范围：同样画成普通模式，并且说一声
    let d = render(&Image::rgb8(
        16,
        8,
        vec![solid([255, 0, 0, 255]).mode(200), solid([0, 255, 0, 255])],
    ));
    let note = d.note.clone().expect("要说明用了不认识的模式");
    assert!(note.contains("模式"), "{note}");
    assert_pixel(&still(d), (3, 3), [255, 0, 0, 255], 0);
}

#[test]
fn erase_removes_the_backdrop_where_the_layer_is_opaque() {
    let green = solid([0, 255, 0, 255]);
    // 不透明的图层：背景擦光
    let b = bitmap(&Image::rgb8(
        16,
        8,
        vec![solid([255, 0, 0, 255]).mode(58), green.clone()],
    ));
    assert_pixel(&b, (3, 3), [0, 0, 0, 0], 0);
    // 一半不透明：背景剩下一半，颜色不变
    let b = bitmap(&Image::rgb8(
        16,
        8,
        vec![solid([255, 0, 0, 255]).mode(58).opacity(128), green],
    ));
    assert_pixel(&b, (3, 3), [0, 127, 0, 127], 1);
}

#[test]
fn merge_replaces_the_backdrop_without_stacking_alpha() {
    // 蓝色、不透明度一半，合并到不透明的红上：结果仍不透明，颜色在线性光里按一半掺
    let blue = solid([0, 0, 255, 255]).mode(59).opacity(128);
    let b = bitmap(&Image::rgb8(16, 8, vec![blue, solid([255, 0, 0, 255])]));
    let w = f64::from(128u8) / 255.0;
    assert_pixel(&b, (3, 3), [srgb(1.0 - w), 0, srgb(w), 255], 1);
}

#[test]
fn split_subtracts_alpha_and_keeps_the_colour_of_the_stronger_one() {
    // 背景 alpha 128、图层 alpha 64：剩 64，颜色是背景的
    let top = solid([0, 0, 255, 64]).mode(60);
    let b = bitmap(&Image::rgb8(16, 8, vec![top, solid([255, 0, 0, 128])]));
    assert_pixel(&b, (3, 3), [64, 0, 0, 64], 1);
    // 图层比背景还不透明：背景擦光（默认的“只在有背景处起作用”）
    let top = solid([0, 0, 255, 255]).mode(60);
    let b = bitmap(&Image::rgb8(16, 8, vec![top, solid([255, 0, 0, 128])]));
    assert_pixel(&b, (3, 3), [0, 0, 0, 0], 0);
}

#[test]
fn colour_erase_removes_the_key_colour_and_leaves_the_rest() {
    // 背景左半是白、右半是红；用白色去擦
    let mut backdrop = Vec::new();
    for _ in 0..8 {
        for x in 0..16 {
            backdrop.extend(if x < 8 {
                [255, 255, 255, 255]
            } else {
                [255, 0, 0, 255]
            });
        }
    }
    let backdrop = Layer::new("b", (16, 8), 1, backdrop);
    let b = bitmap(&Image::rgb8(
        16,
        8,
        vec![solid([255, 255, 255, 255]).mode(57), backdrop.clone()],
    ));
    assert_pixel(&b, (3, 3), [0, 0, 0, 0], 0);
    assert_pixel(&b, (12, 3), [255, 0, 0, 255], 0);
    // 浅粉色（255, 128, 128）只擦掉一部分：留下纯红，不透明度是 1 - 线性光里的 0.216 ≈ 0.784
    // （像素是预乘的，红色通道也跟着是这个值）
    let pink = Layer::solid("pink", (16, 8), [255, 128, 128, 255]);
    let b = bitmap(&Image::rgb8(
        16,
        8,
        vec![solid([255, 255, 255, 255]).mode(57), pink],
    ));
    let kept = ((1.0 - linear(128)) * 255.0).round() as u8;
    assert_pixel(&b, (3, 3), [kept, 0, 0, kept], 2);
}

#[test]
fn an_isolated_group_is_composited_on_its_own_and_a_pass_through_group_is_not() {
    let grey = [128, 128, 128, 255];
    // 组里是一个正片叠底的图层：孤立的组里它是最底下一层，强制当普通模式，所以就是灰色本身
    let isolated = Image::rgb8(
        16,
        8,
        vec![
            group().mode(28),
            solid(grey).mode(30).path(&[0, 0]),
            solid(grey),
        ],
    );
    assert_pixel(&bitmap(&isolated), (3, 3), grey, 1);
    // 穿透组里它直接叠在下面的灰色上，真的相乘
    let product = srgb(linear(128) * linear(128));
    let through = Image::rgb8(
        16,
        8,
        vec![
            group().mode(61),
            solid(grey).mode(30).path(&[0, 0]),
            solid(grey),
        ],
    );
    assert_pixel(
        &bitmap(&through),
        (3, 3),
        [product, product, product, 255],
        1,
    );
}

#[test]
fn group_opacity_and_masks_apply_to_the_whole_group() {
    let red = solid([255, 0, 0, 255]);
    let white = solid([255, 255, 255, 255]);
    let half = srgb(1.0 - f64::from(128u8) / 255.0);
    let faded = Image::rgb8(
        16,
        8,
        vec![
            group().mode(28).opacity(128),
            red.clone().path(&[0, 0]),
            white.clone(),
        ],
    );
    assert_pixel(&bitmap(&faded), (3, 3), [255, half, half, 255], 1);
    // 穿透组的不透明度：“叠过之后”与叠之前按比例取
    let through = Image::rgb8(
        16,
        8,
        vec![
            group().mode(61).opacity(128),
            red.clone().path(&[0, 0]),
            white.clone(),
        ],
    );
    assert_pixel(&bitmap(&through), (3, 3), [255, half, half, 255], 1);
    // 组的蒙版：左半 255，右半 0
    let mask: Vec<u8> = (0..16 * 8)
        .map(|i| if i % 16 < 8 { 255 } else { 0 })
        .collect();
    let masked = Image::rgb8(
        16,
        8,
        vec![group().mode(28).mask(mask), red.path(&[0, 0]), white],
    );
    let b = bitmap(&masked);
    assert_pixel(&b, (3, 3), [255, 0, 0, 255], 0);
    assert_pixel(&b, (12, 3), [255, 255, 255, 255], 0);
}

#[test]
fn nested_groups_and_hidden_items() {
    // 组里套组：路径是各级祖先的序号加上自己的序号
    let nested = Image::rgb8(
        16,
        8,
        vec![
            group().mode(28),
            group().mode(28).path(&[0, 0]),
            solid([255, 0, 0, 255]).path(&[0, 0, 0]),
            solid([0, 0, 255, 255]).path(&[0, 1]),
            solid([255, 255, 255, 255]),
        ],
    );
    // 内层组在外层组里排第一（压在蓝色上），内层组里是红色
    assert_pixel(&bitmap(&nested), (3, 3), [255, 0, 0, 255], 0);
    // 隐藏的组连同里面的一起不画
    let mut hidden = group().mode(28);
    hidden.visible = false;
    let image = Image::rgb8(
        16,
        8,
        vec![
            hidden,
            solid([255, 0, 0, 255]).path(&[0, 0]),
            solid([0, 255, 0, 255]),
        ],
    );
    assert_pixel(&bitmap(&image), (3, 3), [0, 255, 0, 255], 0);
    // 组里隐藏的孩子不画
    let mut hidden_child = solid([255, 0, 0, 255]).path(&[0, 0]);
    hidden_child.visible = false;
    let image = Image::rgb8(
        16,
        8,
        vec![
            group().mode(28),
            hidden_child,
            solid([0, 0, 255, 255]).path(&[0, 1]),
            solid([0, 255, 0, 255]),
        ],
    );
    assert_pixel(&bitmap(&image), (3, 3), [0, 0, 255, 255], 0);
}

#[test]
fn dissolve_makes_pixels_either_fully_covered_or_untouched() {
    let top = solid([255, 0, 0, 255]).mode(1).opacity(128);
    let d = render(&Image::rgb8(16, 8, vec![top, solid([0, 255, 0, 255])]));
    assert!(
        d.note.as_deref().is_some_and(|n| n.contains("溶解")),
        "{:?}",
        d.note
    );
    let b = still(d);
    let (mut red, mut green) = (0, 0);
    for i in 0..16 * 8 {
        match pixel(&b, i % 16, i / 16) {
            [255, 0, 0, 255] => red += 1,
            [0, 255, 0, 255] => green += 1,
            other => panic!("溶解只会留下两种颜色，却出现 {other:?}"),
        }
    }
    // 不透明度约一半：128 个像素里各占一二成之内的误差太严，放宽到各占两成以上
    assert!(red > 25 && green > 25, "红 {red}，绿 {green}");
}

#[test]
fn a_floating_selection_is_drawn_on_top_of_the_layer_it_floats_over() {
    // 文件里最前面的是浮动选区，它贴在第二个图层上
    let mut floating = Layer::solid("float", (4, 4), [255, 0, 0, 255]).at(2, 2);
    floating.floating_on = Some(1);
    let image = Image::rgb8(16, 8, vec![floating, solid([0, 255, 0, 255])]);
    let b = bitmap(&image);
    assert_pixel(&b, (3, 3), [255, 0, 0, 255], 0);
    assert_pixel(&b, (8, 3), [0, 255, 0, 255], 0);
}

#[test]
fn layer_effects_of_gimp_three_are_reported_not_drawn() {
    let mut layer = solid([255, 0, 0, 255]);
    layer.effects = 2;
    let d = render(&Image::rgb8(16, 8, vec![layer]).version(20));
    let note = d.note.clone().expect("要说明滤镜效果没有画出来");
    assert!(note.contains("滤镜"), "{note}");
    assert_pixel(&still(d), (3, 3), [255, 0, 0, 255], 0);
}

#[test]
fn every_mode_number_composes_without_trouble() {
    // 全部编号（含不存在的）、各种合成方式都能出图，尺寸对，不 panic
    for mode in 0..=70 {
        for composite in [None, Some(1), Some(2), Some(3), Some(4)] {
            let mut top = solid([200, 100, 50, 200]).mode(mode);
            top.composite_mode = composite;
            let mut mid = solid([20, 220, 120, 128]).mode(mode);
            mid.composite_mode = composite;
            let image = Image::rgb8(16, 8, vec![top, mid, solid([90, 90, 250, 90])]);
            let b = bitmap(&image);
            assert_eq!((b.w, b.h), (16, 8), "模式 {mode}");
        }
    }
}

// ───────────────────────────── 配置文件、注释 ─────────────────────────────

#[test]
fn comment_and_profile_parasites_come_along() {
    let profile = icc_profile(b"RGB ", 4096, 0);
    let image = Image::rgb8(16, 8, vec![quad_layer(false)])
        .parasite("gimp-comment", b"hello\0")
        .parasite("icc-profile", &profile);
    let d = render(&image);
    assert_eq!(d.meta.comment.as_deref(), Some("hello"));
    assert_eq!(d.meta.icc.as_deref(), Some(&profile[..]));
}

#[test]
fn a_gray_profile_is_not_applied_to_colour_output() {
    let profile = icc_profile(b"GRAY", 1024, 0);
    let image = Image::rgb8(16, 8, vec![quad_layer(false)]).parasite("icc-profile", &profile);
    assert!(render(&image).meta.icc.is_none());
}

#[test]
fn linear_precision_images_do_not_carry_their_profile() {
    // 线性精度的像素已经按线性光换成了 sRGB 显示值，再套配置文件会换两次
    let profile = icc_profile(b"RGB ", 4096, 0);
    let layer = Layer::new("f", (16, 8), 1, quad_samples(true, 10, |v| be_f32(&[v])));
    let image = Image::rgb8(16, 8, vec![layer])
        .precision(600, 4)
        .parasite("icc-profile", &profile);
    assert!(render(&image).meta.icc.is_none());
}

// ───────────────────────────── 压缩的 .xcfgz ─────────────────────────────

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut z = GzEncoder::new(Vec::new(), Compression::default());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

#[test]
fn xcfgz_is_recognised_by_its_extension() {
    let plain = Image::rgb8(16, 8, vec![quad_layer(false)]).write();
    let packed = gzip(&plain);
    assert_eq!(sniff(&packed, Some("xcfgz")), Some(Kind::Xcf));
    assert_eq!(sniff(&packed, Some("png")), None);
    let d = decode_hint(&packed, Some("xcfgz")).unwrap();
    assert_eq!(d.format, "XCF");
    assert_quads(&still(d), OPAQUE, 0);
}

#[test]
fn the_header_alone_identifies_a_plain_xcf() {
    let plain = Image::rgb8(16, 8, vec![quad_layer(false)]).write();
    assert_eq!(sniff(&plain, None), Some(Kind::Xcf));
    assert_eq!(sniff(&plain, Some("png")), Some(Kind::Xcf));
    assert_eq!(sniff(&plain[..13], None), None);
    // CinePaint 的 XCF（版本 100 起）格式不同，不认
    let mut other = plain.clone();
    other[9..13].copy_from_slice(b"v100");
    assert_eq!(sniff(&other, None), None);
    assert!(crate::codec::is_image_ext("xcf") && crate::codec::is_image_ext("xcfgz"));
}

// ───────────────────────────── 坏文件 ─────────────────────────────

#[test]
fn damaged_files_fail_cleanly_or_show_what_is_left() {
    let image = Image::rgb8(16, 8, vec![Layer::solid("a", (16, 8), [255, 0, 0, 255])]);
    let bytes = image.write();
    // 每一个截断位置都不能 panic；读得出来的也要尺寸对
    for cut in 0..bytes.len() {
        match decode_hint(&bytes[..cut], Some("xcf")) {
            Ok(d) => {
                let b = still(d);
                assert_eq!((b.w, b.h), (16, 8));
            }
            Err(Error::Failed(_) | Error::Unrecognized) => {}
        }
    }
}

#[test]
fn truncated_tile_data_leaves_that_part_clear_and_says_so() {
    // 画布 128×64：两个图块；第二块的数据被截掉
    let layer = Layer::solid("a", (128, 64), [255, 0, 0, 255]);
    let bytes = Image::rgb8(128, 64, vec![layer]).pack(Pack::None).write();
    let cut = bytes.len() - 100;
    let d = decode_hint(&bytes[..cut], Some("xcf")).unwrap();
    let note = d.note.clone().expect("要说明有图块坏了");
    assert!(note.contains("图块"), "{note}");
    let b = still(d);
    assert_pixel(&b, (10, 10), [255, 0, 0, 255], 0);
    assert_pixel(&b, (100, 10), [0, 0, 0, 0], 0);
}

#[test]
fn absurd_canvas_sizes_are_refused() {
    let mut bytes = Image::rgb8(16, 8, vec![quad_layer(false)]).write();
    bytes[14..18].copy_from_slice(&0x7FFF_FFFFu32.to_be_bytes());
    assert!(decode_hint(&bytes, Some("xcf")).is_err());
    bytes[14..18].copy_from_slice(&0u32.to_be_bytes());
    assert!(decode_hint(&bytes, Some("xcf")).is_err());
    // 单边没超，面积超了
    let mut bytes = Image::rgb8(16, 8, vec![quad_layer(false)]).write();
    bytes[14..18].copy_from_slice(&500_000u32.to_be_bytes());
    bytes[18..22].copy_from_slice(&500_000u32.to_be_bytes());
    assert!(decode_hint(&bytes, Some("xcf")).is_err());
}

#[test]
fn a_broken_layer_is_skipped_and_reported() {
    let good = Layer::solid("good", (16, 8), [0, 255, 0, 255]);
    let mut bad = Layer::solid("bad", (16, 8), [255, 0, 0, 255]);
    bad.kind = 9;
    let d = render(&Image::rgb8(16, 8, vec![bad, good]));
    let note = d.note.clone().expect("要说明有图层坏了");
    assert!(note.contains("图层"), "{note}");
    assert_pixel(&still(d), (3, 3), [0, 255, 0, 255], 0);
}

#[test]
fn near_helper_is_sane() {
    assert!(near(0xFF102030, 0xFF112131, 1));
    assert!(!near(0xFF102030, 0xFF132030, 2));
}
