//! 与 GIMP 对照：造一批小文件，请 GIMP 加载并导出它眼里的合成图（“复制可见部分”得到的投影，
//! 也就是用户在 GIMP 里看到的样子），我们的解码结果要与之吻合。GIMP 的源码是 GPL，这里只拿它的
//! 输出当裁判；公式都是照数学定义与观察到的行为自己写的。
//!
//! 样本有两类：`samples` 里的写入器造的合成样本（一千一百个上下：每种图层模式，混合空间、合成空间与
//! 合成方式的各种组合，各种精度，蒙版，图层组，浮动选区……），以及 GIMP 3.2.8 自己存的真实文件
//! （`tests/fixtures/xcf/`）。随仓库提交的是有代表性的一部分与 GIMP 的合成结果，跑测试不需要 GIMP。
//!
//! 重新生成：设 `PIKNA_XCF_DUMP` 为一个空目录，运行被忽略的 `dump_cases`；让 GIMP 逐个加载这些文件，
//! 把“复制可见部分”存成同名的 `.png`；设 `PIKNA_XCF_COMPARE` 指向这个目录，运行被忽略的
//! `compare_directory` 看哪些不符（`PIKNA_XCF_SHOW=名字,名字` 列出差得最多的像素，`PIKNA_XCF_TOL` 改容差）；
//! 最后再设 `PIKNA_XCF_PACK` 为输出文件，运行 `pack_references` 打出参考包。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::write::GzEncoder;
use flate2::Compression;
use pikna_raster::Bitmap;

use super::samples::{be16, be_f32, be_half, Image, Layer};
use crate::codec::fixture_tests::still;
use crate::codec::{decode_hint, gzip, png};
use crate::i18n::{tr, tr_fmt};

/// 一串确定的“随机”数。
fn lcg(seed: u32) -> impl FnMut() -> u8 {
    let mut state = seed;
    move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as u8
    }
}

const W: u32 = 16;
const H: u32 = 8;

/// 16×8 的 RGBA 图层：颜色是伪随机的（头几个像素是黑、白与各原色，边界值也要有），
/// alpha 由 `alpha(x, y)` 决定。
fn noise_layer(name: &str, seed: u32, alpha: impl Fn(u32, u32) -> u8) -> Layer {
    let mut next = lcg(seed);
    let special: [[u8; 3]; 8] = [
        [0, 0, 0],
        [255, 255, 255],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [0, 255, 255],
        [255, 0, 255],
    ];
    let mut pixels = Vec::new();
    for y in 0..H {
        for x in 0..W {
            let i = (y * W + x) as usize;
            let rgb = if i % 16 < 8 && (i / 16).is_multiple_of(4) {
                special[(i + seed as usize) % 8]
            } else {
                [next(), next(), next()]
            };
            pixels.extend(rgb);
            pixels.push(alpha(x, y));
        }
    }
    Layer::new(name, (W, H), 1, pixels)
}

/// 底层：alpha 随横坐标从 0 到 255。
fn backdrop() -> Layer {
    noise_layer("backdrop", 1, |x, _| (x * 17) as u8)
}

/// 上层：alpha 随纵坐标从 255 降到 31。
fn top(seed: u32) -> Layer {
    noise_layer("top", seed, |_, y| (255 - y * 32) as u8)
}

fn opaque_backdrop() -> Layer {
    noise_layer("backdrop", 1, |_, _| 255)
}

/// 蒙版：横向渐变。
fn ramp_mask() -> Vec<u8> {
    (0..H * W).map(|i| ((i % W) * 17) as u8).collect()
}

fn image(layers: Vec<Layer>) -> Image {
    Image::rgb8(W, H, layers)
}

/// 全部样本：名字、文件。
pub(super) fn cases() -> Vec<(String, Image)> {
    let mut out: Vec<(String, Image)> = Vec::new();
    let mut add = |name: String, image: Image| out.push((name, image));

    // 每种图层模式，用默认的混合与合成空间，压在一个半透明的底层上；再压在不透明的底层上
    for mode in (0..=61).chain([62, 63, 64, 65, 100]) {
        add(
            format!("mode{mode:02}"),
            image(vec![top(2).mode(mode), backdrop()]),
        );
        add(
            format!("mode{mode:02}-opaque"),
            image(vec![top(2).mode(mode), opaque_backdrop()]),
        );
    }

    // 混合空间与合成空间、合成方式的组合（有的模式某一项是定死的，设了也不起作用）
    for mode in [28, 30, 23, 35, 37, 24, 44, 52, 41, 56, 57, 58, 59, 60] {
        for blend in [None, Some(1), Some(2), Some(3)] {
            for space in [None, Some(1), Some(2)] {
                for composite in [None, Some(1), Some(2), Some(3), Some(4)] {
                    if blend.is_none() && space.is_none() && composite.is_none() {
                        continue;
                    }
                    // 除法在 Lab 里碰到除数是 0，结果取决于 GIMP 内部的数值细节，不比
                    if mode == 41 && blend == Some(3) {
                        continue;
                    }
                    // LCH 色相：纯白的图层压在有彩色的背景上，白色的 a、b 只是浮点噪声，GIMP 的结果取决于噪声；
                    // 换一份样本，让白色落在黑色的背景上
                    let mut layer = top(if mode == 24 { 2 } else { 3 }).mode(mode);
                    layer.blend_space = blend;
                    layer.composite_space = space;
                    layer.composite_mode = composite;
                    let tag = |v: Option<i32>| v.map_or("a".to_string(), |v| v.to_string());
                    let name = format!(
                        "m{mode:02}-b{}s{}c{}",
                        tag(blend),
                        tag(space),
                        tag(composite)
                    );
                    add(name, image(vec![layer, backdrop()]));
                }
            }
        }
    }

    // 不透明度、蒙版
    for opacity in [0, 1, 64, 128, 200, 254] {
        add(
            format!("opacity{opacity}"),
            image(vec![top(4).mode(28).opacity(opacity), backdrop()]),
        );
    }
    let mut float = top(4).mode(28);
    float.float_opacity = Some(0.3);
    add("float-opacity".into(), image(vec![float, backdrop()]));
    add(
        "mask".into(),
        image(vec![top(4).mode(28).mask(ramp_mask()), backdrop()]),
    );
    add(
        "mask-opacity".into(),
        image(vec![
            top(4).mode(30).opacity(150).mask(ramp_mask()),
            backdrop(),
        ]),
    );
    let mut off = top(4).mode(28).mask(ramp_mask());
    off.apply_mask = Some(false);
    add("mask-off".into(), image(vec![off, backdrop()]));

    // 缺省的属性：没有模式属性的图层（GIMP 当它是哪一种？）
    add("no-mode-prop".into(), image(vec![top(5), backdrop()]));

    // 最底下的层：半透明、非普通模式
    add(
        "bottom-opacity".into(),
        image(vec![backdrop().opacity(128)]),
    );
    add("bottom-multiply".into(), image(vec![backdrop().mode(30)]));
    add(
        "bottom-multiply-over-nothing".into(),
        image(vec![top(2).mode(30), backdrop().mode(30)]),
    );
    add("only-top".into(), image(vec![top(2).mode(30)]));
    for mode in [57, 58, 59, 60] {
        add(
            format!("bottom-mode{mode}"),
            image(vec![backdrop().mode(mode)]),
        );
        add(
            format!("bottom-mode{mode}-over-nothing"),
            image(vec![top(2).mode(mode), backdrop().mode(mode)]),
        );
    }

    // 擦除一族：每种合成方式，带不透明度与蒙版；夹在三层中间；擦掉背景色
    for mode in [57, 58, 59, 60] {
        for composite in [None, Some(1), Some(2), Some(3), Some(4)] {
            let tag = composite.map_or("a".to_string(), |c| c.to_string());
            let mut layer = top(2).mode(mode).opacity(160).mask(ramp_mask());
            layer.composite_mode = composite;
            add(
                format!("sub{mode}-c{tag}-fade"),
                image(vec![layer, backdrop()]),
            );
            let mut layer = top(2).mode(mode);
            layer.composite_mode = composite;
            add(
                format!("sub{mode}-c{tag}-opaque"),
                image(vec![layer, opaque_backdrop()]),
            );
        }
        add(
            format!("sub{mode}-middle"),
            image(vec![
                top(7).mode(28),
                noise_layer("mid", 8, |x, y| ((x + y) * 16) as u8).mode(mode),
                backdrop(),
            ]),
        );
    }
    // 颜色擦除的常见用法：把背景里的白色（或黑色、同色）擦掉
    for (name, color) in [
        ("white", [255, 255, 255, 255]),
        ("black", [0, 0, 0, 255]),
        ("red", [255, 0, 0, 200]),
    ] {
        let solid = Layer::solid("key", (W, H), color).mode(57);
        add(
            format!("colorerase-{name}"),
            image(vec![solid.clone(), opaque_backdrop()]),
        );
        add(
            format!("colorerase-{name}-translucent"),
            image(vec![solid, backdrop()]),
        );
    }

    // 位置与范围：层伸出画布，层只盖住一部分
    let small = |seed| noise_layer("small", seed, |_, _| 200);
    let mut part = small(6).mode(28);
    part.w = 10;
    part.h = 5;
    part.pixels = part
        .pixels
        .chunks(4 * 16)
        .take(5)
        .flat_map(|row| row[..40].to_vec())
        .collect();
    for (x, y) in [(3, 2), (-4, -2), (10, 5), (-20, 0)] {
        add(
            format!("offset{x}_{y}"),
            image(vec![part.clone().at(x, y), backdrop()]),
        );
    }
    let mut part_mul = part.clone().mode(30);
    part_mul.composite_mode = Some(3);
    add(
        "clip-to-layer-partial".into(),
        image(vec![part_mul.at(3, 2), backdrop()]),
    );

    // 三层叠加
    add(
        "three".into(),
        image(vec![
            top(7).mode(30),
            noise_layer("mid", 8, |x, y| ((x + y) * 16) as u8).mode(37),
            backdrop(),
        ]),
    );

    // 图层组
    let group_at = |x: i32, y: i32, w: u32, h: u32| Layer::group("group", (x, y), (w, h));
    let child = |name: &str, seed: u32, mode: u32| {
        noise_layer(name, seed, |x, y| (60 + x * 9 + y * 4).min(255) as u8).mode(mode)
    };
    // 孤立的组（普通模式）：先在组里合成，再盖到底层上
    add(
        "group-isolated".into(),
        image(vec![
            group_at(0, 0, W, H).mode(28),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 28).path(&[0, 1]),
            backdrop(),
        ]),
    );
    add(
        "group-opacity".into(),
        image(vec![
            group_at(0, 0, W, H).mode(28).opacity(128),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 28).path(&[0, 1]),
            backdrop(),
        ]),
    );
    add(
        "group-multiply".into(),
        image(vec![
            group_at(0, 0, W, H).mode(30),
            child("c1", 9, 28).path(&[0, 0]),
            child("c2", 10, 28).path(&[0, 1]),
            opaque_backdrop(),
        ]),
    );
    // 穿透组：孩子直接叠在组下面的内容上
    add(
        "group-passthrough".into(),
        image(vec![
            group_at(0, 0, W, H).mode(61),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 37).path(&[0, 1]),
            opaque_backdrop(),
        ]),
    );
    add(
        "group-passthrough-opacity".into(),
        image(vec![
            group_at(0, 0, W, H).mode(61).opacity(128),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 37).path(&[0, 1]),
            opaque_backdrop(),
        ]),
    );
    add(
        "group-passthrough-translucent-backdrop".into(),
        image(vec![
            group_at(0, 0, W, H).mode(61),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 24).path(&[0, 1]),
            backdrop(),
        ]),
    );
    add(
        "group-masked".into(),
        image(vec![
            group_at(0, 0, W, H).mode(28).mask(ramp_mask()),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 28).path(&[0, 1]),
            opaque_backdrop(),
        ]),
    );
    add(
        "group-passthrough-masked".into(),
        image(vec![
            group_at(0, 0, W, H).mode(61).mask(ramp_mask()),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 28).path(&[0, 1]),
            opaque_backdrop(),
        ]),
    );
    // 嵌套三层
    add(
        "group-nested".into(),
        image(vec![
            group_at(0, 0, W, H).mode(28).opacity(200),
            group_at(0, 0, W, H).mode(30).path(&[0, 0]),
            child("c1", 9, 28).path(&[0, 0, 0]),
            child("c2", 10, 37).path(&[0, 0, 1]),
            child("c3", 11, 28).path(&[0, 1]),
            backdrop(),
        ]),
    );
    // 组的范围小于画布，孩子伸出组的范围之外也算进范围
    let inner = |seed| noise_layer("inner", seed, |_, _| 220);
    let mut c1 = inner(12).mode(28);
    c1.w = 8;
    c1.h = 4;
    c1.pixels = c1
        .pixels
        .chunks(4 * 16)
        .take(4)
        .flat_map(|row| row[..32].to_vec())
        .collect();
    add(
        "group-bounds".into(),
        image(vec![
            group_at(4, 2, 8, 4).mode(28),
            c1.clone().at(4, 2).path(&[0, 0]),
            opaque_backdrop(),
        ]),
    );
    // 隐藏的组与隐藏的孩子
    let mut hidden = group_at(0, 0, W, H).mode(28);
    hidden.visible = false;
    add(
        "group-hidden".into(),
        image(vec![
            hidden,
            child("c1", 9, 28).path(&[0, 0]),
            opaque_backdrop(),
        ]),
    );
    let mut hidden_child = child("c1", 9, 28).path(&[0, 0]);
    hidden_child.visible = false;
    add(
        "group-hidden-child".into(),
        image(vec![
            group_at(0, 0, W, H).mode(28),
            hidden_child,
            child("c2", 10, 28).path(&[0, 1]),
            opaque_backdrop(),
        ]),
    );
    // 组是最底下的一层
    add(
        "group-bottom".into(),
        image(vec![
            group_at(0, 0, W, H).mode(28),
            child("c1", 9, 30).path(&[0, 0]),
            child("c2", 10, 28).path(&[0, 1]),
        ]),
    );
    add(
        "group-bottom-multiply".into(),
        image(vec![
            top(2).mode(28),
            group_at(0, 0, W, H).mode(30),
            child("c1", 9, 30).path(&[1, 0]),
            child("c2", 10, 28).path(&[1, 1]),
        ]),
    );
    // 空组
    add(
        "group-empty".into(),
        image(vec![group_at(0, 0, 0, 0).mode(28), opaque_backdrop()]),
    );
    // 组用擦除一族（也有被拒收的“行为在后面”）
    for mode in [29, 57, 58, 59, 60] {
        add(
            format!("group-mode{mode}"),
            image(vec![
                group_at(0, 0, W, H).mode(mode),
                child("c1", 9, 30).path(&[0, 0]),
                child("c2", 10, 28).path(&[0, 1]),
                backdrop(),
            ]),
        );
    }

    // 别的颜色模式与精度
    precision_cases(&mut add);
    out
}

/// 把八位的值编成别的精度。`little`：小端（版本 12 以前的文件里就是这么存的）。
/// 整数的低位故意与高位不同，字节序弄反了才看得出来。
fn encode(bytes: &[u8], bits: Encoding, little: bool) -> Vec<u8> {
    bytes
        .iter()
        .flat_map(|&b| {
            let v = f32::from(b) / 255.0;
            let wobble = u32::from(b) % 7;
            let mut sample = match bits {
                Encoding::U16 => be16(&[(u32::from(b) * 257 + wobble).min(65535) as u16]),
                Encoding::U32 => {
                    let value = (u64::from(b) * 0x0101_0101 + u64::from(wobble) * 0x0001_0203)
                        .min(u64::from(u32::MAX));
                    (value as u32).to_be_bytes().to_vec()
                }
                Encoding::Half => be_half(&[v]),
                Encoding::Float => be_f32(&[v]),
                Encoding::Double => (f64::from(b) / 255.0).to_be_bytes().to_vec(),
            };
            if little {
                sample.reverse();
            }
            sample
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Encoding {
    U16,
    U32,
    Half,
    Float,
    Double,
}

fn recode(layer: Layer, bits: Encoding, little: bool) -> Layer {
    Layer {
        pixels: encode(&layer.pixels, bits, little),
        ..layer
    }
}

fn precision_cases(add: &mut impl FnMut(String, Image)) {
    let pair = |bits: Encoding, mode: u32, little: bool| {
        vec![
            recode(top(13).mode(mode), bits, little),
            recode(backdrop(), bits, little),
        ]
    };
    // 版本 12 起采样值是大端的，更早的版本是小端的
    for (name, bits, version, precision, bytes) in [
        ("u16-gamma", Encoding::U16, 10, 250, 2),
        ("u16-linear", Encoding::U16, 10, 200, 2),
        ("u16-perceptual", Encoding::U16, 14, 275, 2),
        ("u16-gamma-v12", Encoding::U16, 12, 250, 2),
        ("u32-gamma", Encoding::U32, 10, 350, 4),
        ("u32-linear-v14", Encoding::U32, 14, 300, 4),
        ("half-linear", Encoding::Half, 10, 500, 2),
        ("half-gamma", Encoding::Half, 10, 550, 2),
        ("half-gamma-v14", Encoding::Half, 14, 550, 2),
        ("float-linear", Encoding::Float, 10, 600, 4),
        ("float-gamma", Encoding::Float, 10, 650, 4),
        ("float-perceptual", Encoding::Float, 14, 675, 4),
        ("double-linear-v14", Encoding::Double, 14, 700, 8),
    ] {
        for mode in [28, 30, 23, 37] {
            let img = image(pair(bits, mode, version < 12))
                .version(version)
                .precision(precision, bytes);
            add(format!("{name}-m{mode}"), img);
        }
    }
    // 八位线性与八位感知
    for (name, version, precision) in [("u8-linear", 10, 100), ("u8-perceptual", 14, 175)] {
        for mode in [28, 30] {
            let img = image(vec![top(13).mode(mode), backdrop()])
                .version(version)
                .precision(precision, 1);
            add(format!("{name}-m{mode}"), img);
        }
    }

    // 灰度
    let gray = |seed: u32, alpha: fn(u32, u32) -> u8| {
        let mut next = lcg(seed);
        let pixels: Vec<u8> = (0..H * W)
            .flat_map(|i| [next(), alpha(i % W, i / W)])
            .collect();
        Layer::new("gray", (W, H), 3, pixels)
    };
    for mode in [28, 30, 23, 37] {
        let mut img = image(vec![
            gray(14, |_, y| (255 - y * 32) as u8).mode(mode),
            gray(15, |x, _| (x * 17) as u8),
        ]);
        img.base = 1;
        add(format!("gray-m{mode}"), img);
    }
    let mut img = image(vec![
        gray(14, |_, y| (255 - y * 32) as u8).mode(28),
        gray(15, |_, _| 255),
    ])
    .version(14)
    .precision(650, 4);
    img.layers = img
        .layers
        .into_iter()
        .map(|l| recode(l, Encoding::Float, false))
        .collect();
    img.base = 1;
    add("gray-float-gamma".into(), img);

    // 索引色：调色板 4 色，alpha 取各种值
    let palette = vec![[255, 0, 0], [0, 0, 255], [0, 255, 0], [255, 255, 255]];
    let mut indexed = |name: &str, alpha: fn(u32, u32) -> u8| {
        let mut next = lcg(16);
        let pixels: Vec<u8> = (0..H * W)
            .flat_map(|i| [next() % 4, alpha(i % W, i / W)])
            .collect();
        let mut img = image(vec![Layer::new("idx", (W, H), 5, pixels)]);
        img.base = 2;
        img.palette = palette.clone();
        add(name.to_string(), img);
    };
    indexed("indexed-alpha", |x, _| (x * 17) as u8);
    indexed("indexed-alpha-edges", |x, _| {
        [0, 1, 126, 127, 128, 129, 254, 255][(x % 8) as usize]
    });
    let mut opaque = image(vec![Layer::new(
        "idx",
        (W, H),
        4,
        (0..H * W).map(|i| (i % 4) as u8).collect(),
    )]);
    opaque.base = 2;
    opaque.palette = palette;
    add("indexed-opaque".into(), opaque);
}

// ───────────────────────────── 对照 ─────────────────────────────

/// `PIKNA_XCF_DUMP` 指向的目录。
fn dump_dir() -> Option<PathBuf> {
    std::env::var_os("PIKNA_XCF_DUMP").map(PathBuf::from)
}

#[test]
#[ignore = "只在重新生成对照样本时运行：设置 PIKNA_XCF_DUMP"]
fn dump_cases() {
    let dir = dump_dir().expect("要设置 PIKNA_XCF_DUMP");
    std::fs::create_dir_all(&dir).unwrap();
    let cases = cases();
    for (name, image) in &cases {
        std::fs::write(dir.join(format!("{name}.xcf")), image.write()).unwrap();
    }
    eprintln!("写了 {} 个文件到 {}", cases.len(), dir.display());
}

/// 一个像素拆成预乘后的 [r, g, b, a]。
fn channels(p: u32) -> [u8; 4] {
    [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]
}

/// 逐像素比两张图，返回（最大差，超出容差的像素数，最大差的位置）。
fn diff(ours: &Bitmap, theirs: &Bitmap, tol: u8) -> Result<(u8, usize, (usize, usize)), String> {
    if (ours.w, ours.h) != (theirs.w, theirs.h) {
        return Err(tr_fmt!(
            "尺寸 {}×{} 与参考的 {}×{} 不同",
            ours.w,
            ours.h,
            theirs.w,
            theirs.h
        ));
    }
    let (mut worst, mut bad, mut at) = (0u8, 0usize, (0, 0));
    for (i, (a, b)) in ours.px.iter().zip(&theirs.px).enumerate() {
        let (a, b) = (channels(*a), channels(*b));
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(y))
            .max()
            .unwrap_or(0);
        if d > tol {
            bad += 1;
        }
        if d > worst {
            (worst, at) = (d, (i % ours.w, i / ours.w));
        }
    }
    Ok((worst, bad, at))
}

/// 我们的合成与另一份参考图（PNG）逐像素比。
fn compare(
    xcf: &[u8],
    ext: &str,
    reference: &[u8],
    tol: u8,
) -> Result<(u8, usize, (usize, usize)), String> {
    let ours = decode_hint(xcf, Some(ext)).map_err(|e| format!("{e:?}"))?;
    let theirs =
        png::decode(reference).map_err(|e| tr_fmt!("参考图 {e}", e = format!("{:?}", e)))?;
    diff(&still(ours), &still(theirs), tol)
}

/// 逐通道允许差多少（0 到 255）：GIMP 内部用浮点、导出时取整，差 1 到 2 是取整的缘故；
/// 8 位线性的图连合成结果也存成 8 位线性，暗部的台阶比 sRGB 里粗得多，放宽些。
fn tolerance(name: &str) -> u8 {
    if name == "real-u8-linear" {
        6
    } else if name.starts_with("u8-linear") {
        4
    } else {
        2
    }
}

/// 调试：列出一个样本里差得最多的像素，连同输入的像素值（图层与底层）。
fn show(dir: &Path, name: &str) {
    let xcf = std::fs::read(dir.join(format!("{name}.xcf"))).unwrap();
    let reference = std::fs::read(dir.join(format!("{name}.png"))).unwrap();
    let ours = still(decode_hint(&xcf, Some("xcf")).unwrap());
    let theirs = still(png::decode(&reference).unwrap());
    let case = cases()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, image)| image);
    let mut rows: Vec<(u8, usize)> = ours
        .px
        .iter()
        .zip(&theirs.px)
        .enumerate()
        .map(|(i, (a, b))| {
            let d = channels(*a)
                .iter()
                .zip(channels(*b))
                .map(|(x, y)| x.abs_diff(y))
                .max()
                .unwrap_or(0);
            (d, i)
        })
        .collect();
    rows.sort_by(|a, b| b.cmp(a));
    let input = |layer: usize, i: usize| {
        case.as_ref()
            .and_then(|image| image.layers.get(layer))
            .and_then(|l| l.pixels.get(i * 4..i * 4 + 4))
            .map_or("-".to_string(), |p| format!("{p:?}"))
    };
    let layers = case.as_ref().map_or(0, |image| image.layers.len());
    eprintln!(
        "{}",
        tr_fmt!(
            "{name}：{layers} 层；（预乘后的 rgba）",
            name = name,
            layers = layers
        )
    );
    for (d, i) in rows.into_iter().take(14).filter(|r| r.0 > 0) {
        eprintln!(
            "  ({:2},{}) 差 {d:3}  我们 {:?}  GIMP {:?}  上层 {}  下层 {}",
            i % ours.w,
            i / ours.w,
            channels(ours.px[i]),
            channels(theirs.px[i]),
            input(0, i),
            input(layers.saturating_sub(1), i),
        );
    }
}

/// GIMP 自己也没有确定结果的样本，逐像素比没有意义。
fn not_comparable(name: &str) -> Option<&'static str> {
    if name.starts_with("mode01") {
        // 溶解的点阵是随机的，GIMP 用它自己的随机表
        Some(tr("溶解是随机的"))
    } else if name == "mode25-opaque" {
        // LCH 彩度压在纯白的背景上：白色的 a、b 只是浮点噪声，GIMP 把图层的彩度加在噪声的方向上
        Some(tr("纯白背景的色相方向是浮点噪声"))
    } else if name == "real-effects" {
        Some(tr("带着 GIMP 3 的非破坏性滤镜，我们不画"))
    } else {
        None
    }
}

#[test]
#[ignore = "调试用：对照一个目录里的 xcf 与同名的 png（PIKNA_XCF_COMPARE）"]
fn compare_directory() {
    if let (Some(dir), Ok(names)) = (
        std::env::var_os("PIKNA_XCF_COMPARE"),
        std::env::var("PIKNA_XCF_SHOW"),
    ) {
        for name in names.split(',') {
            show(Path::new(&dir), name);
        }
        return;
    }
    let dir =
        PathBuf::from(std::env::var_os("PIKNA_XCF_COMPARE").expect("要设置 PIKNA_XCF_COMPARE"));
    let forced: Option<u8> = std::env::var("PIKNA_XCF_TOL")
        .ok()
        .and_then(|v| v.parse().ok());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "xcf" || e == "xcfgz"))
        .collect();
    files.sort();
    let (mut report, mut failures) = (String::new(), 0);
    for path in &files {
        let reference = path.with_extension("png");
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        if let Some(why) = not_comparable(&name) {
            report.push_str(&format!("{name:44} {why}，不比\n"));
            continue;
        }
        let tol = forced.unwrap_or_else(|| tolerance(&name));
        let line = match std::fs::read(&reference) {
            Err(_) => format!("{name:44} 没有参考图"),
            Ok(png) => match compare(
                &std::fs::read(path).unwrap(),
                &path.extension().unwrap().to_string_lossy(),
                &png,
                tol,
            ) {
                Ok((worst, 0, (x, y))) => format!("{name:44} ok   最大差 {worst} @({x},{y})"),
                Ok((worst, bad, (x, y))) => {
                    failures += 1;
                    format!("{name:44} 不符 最大差 {worst} @({x},{y})，{bad} 个像素超过容差 {tol}")
                }
                Err(e) => {
                    failures += 1;
                    format!("{name:44} 出错 {e}")
                }
            },
        };
        report.push_str(&line);
        report.push('\n');
    }
    let out = dir.join("compare.txt");
    std::fs::write(&out, &report).unwrap();
    eprintln!(
        "{} 个文件，{failures} 个不符，报告在 {}",
        files.len(),
        out.display()
    );
}

// ───────────────────────────── 随仓库提交的参考 ─────────────────────────────
//
// 两类：GIMP 自己存的 `.xcf`（连同它加载后导出的 `.png`），放在 `tests/fixtures/xcf/`；
// 以及 `cases()` 里一部分样本的 GIMP 合成结果，打成一个 gzip 包。样本本身由 `cases()` 现造，包里只留参考图。

/// 参考图的包：gzip 过的记录流，每条记录是 一个字节的名字长度、名字、W×H 个像素
/// （预乘后的 ARGB，每个像素四个小端字节，与 `Bitmap::px` 一样）。
const REFERENCES: &str = "tests/fixtures/xcf/synthetic.refs.gz";

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/xcf")
}

/// 哪些样本放进参考包：除了不能比的，小类全收；“模式 × 混合空间 × 合成空间 × 合成方式”的组合有八百多个，
/// 每个模式只取几个有代表性的（每个取值至少出现两次）；擦除一族的合成方式取 1、3 与缺省。
fn selected(name: &str) -> bool {
    if not_comparable(name).is_some() {
        return false;
    }
    let combo = name
        .strip_prefix('m')
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .and_then(|rest| rest.split_once('-'));
    if let Some((_, tail)) = combo {
        return ["b1s1c1", "b1s2c2", "b2sac3", "b3s1c4", "bas2ca"].contains(&tail);
    }
    if let Some(rest) = name.strip_prefix("sub") {
        let parts: Vec<&str> = rest.split('-').collect();
        return parts.len() != 3 || ["c1", "c3", "ca"].contains(&parts[1]);
    }
    true
}

fn pack(references: &[(String, Bitmap)]) -> Vec<u8> {
    let mut raw = Vec::new();
    for (name, bmp) in references {
        raw.push(u8::try_from(name.len()).expect("名字太长"));
        raw.extend(name.as_bytes());
        raw.extend(bmp.px.iter().flat_map(|p| p.to_le_bytes()));
    }
    let mut z = GzEncoder::new(Vec::new(), Compression::best());
    z.write_all(&raw).expect("gzip");
    z.finish().expect("gzip")
}

fn unpack(data: &[u8]) -> Result<Vec<(String, Bitmap)>, String> {
    let raw = gzip::gunzip(data, 64 << 20)?;
    let (w, h) = (W as usize, H as usize);
    let (mut at, mut out) = (0, Vec::new());
    while at < raw.len() {
        let n = usize::from(raw[at]);
        let name = raw.get(at + 1..at + 1 + n).ok_or(tr("记录被截断"))?;
        let name = String::from_utf8(name.to_vec()).map_err(|e| e.to_string())?;
        at += 1 + n;
        let body = raw.get(at..at + w * h * 4).ok_or(tr("记录被截断"))?;
        at += w * h * 4;
        let px = body
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        out.push((name, Bitmap::from_argb(w, h, px, false)));
    }
    Ok(out)
}

#[test]
#[ignore = "只在重新生成参考包时运行：PIKNA_XCF_COMPARE 是放着 GIMP 导出的 png 的目录，PIKNA_XCF_PACK 是输出的文件"]
fn pack_references() {
    let dir =
        PathBuf::from(std::env::var_os("PIKNA_XCF_COMPARE").expect("要设置 PIKNA_XCF_COMPARE"));
    let out = PathBuf::from(std::env::var_os("PIKNA_XCF_PACK").expect("要设置 PIKNA_XCF_PACK"));
    let mut references = Vec::new();
    for (name, _) in cases() {
        if selected(&name) {
            let png = std::fs::read(dir.join(format!("{name}.png")))
                .unwrap_or_else(|_| panic!("缺 {name}.png"));
            references.push((name, still(png::decode(&png).expect("参考图读不出来"))));
        }
    }
    let data = pack(&references);
    std::fs::write(&out, &data).unwrap();
    eprintln!(
        "{} 份参考图，{} 字节，写到 {}",
        references.len(),
        data.len(),
        out.display()
    );
}

/// GIMP 自己存的样本：`tests/fixtures/xcf/` 里每个 `.xcf`（或 `.xcfgz`）与同名 `.png`；
/// 返回（文件名，文件，参考图），按名字排好。
pub(super) fn committed() -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(fixtures_dir()) else {
        return out;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_some_and(|e| e == "xcf" || e == "xcfgz") {
            if let (Ok(xcf), Ok(png)) = (
                std::fs::read(&path),
                std::fs::read(path.with_extension("png")),
            ) {
                out.push((
                    path.file_name().unwrap().to_string_lossy().to_string(),
                    xcf,
                    png,
                ));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn matches_gimp_on_the_synthetic_cases() {
    let data = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(REFERENCES))
        .expect("缺 GIMP 的参考包");
    let references = unpack(&data).expect("参考包读不出来");
    assert!(
        references.len() >= 300,
        "参考图少得不对劲：{}",
        references.len()
    );
    let cases: HashMap<String, Image> = cases().into_iter().collect();
    let mut failures = Vec::new();
    for (name, theirs) in &references {
        let image = cases
            .get(name)
            .unwrap_or_else(|| panic!("参考包里的样本 {name} 在 cases() 里没有了"));
        let ours =
            decode_hint(&image.write(), Some("xcf")).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        let tol = tolerance(name);
        match diff(&still(ours), theirs, tol) {
            Ok((_, 0, _)) => {}
            Ok((worst, bad, (x, y))) => {
                failures.push(format!(
                    "{name}：最大差 {worst} @({x},{y})，{bad} 个像素超过容差 {tol}"
                ));
            }
            Err(e) => failures.push(format!("{name}：{e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "与 GIMP 3.2.8 不符的样本：\n{}",
        failures.join("\n")
    );
}

#[test]
fn matches_gimp_on_files_saved_by_gimp() {
    let files = committed();
    assert!(
        files.len() >= 10,
        "GIMP 存的样本少得不对劲：{}",
        files.len()
    );
    for (name, xcf, reference) in &files {
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "xcf"));
        if not_comparable(stem).is_some() {
            // 带着滤镜的：读得出来，并且要说明有东西没画
            let decoded = decode_hint(xcf, Some(ext)).unwrap_or_else(|e| panic!("{name}：{e:?}"));
            assert!(
                decoded
                    .note
                    .as_deref()
                    .is_some_and(|n| n.contains("滤镜效果")),
                "{name}：没说明滤镜没画出来"
            );
            continue;
        }
        let tol = tolerance(stem);
        let (worst, bad, (x, y)) =
            compare(xcf, ext, reference, tol).unwrap_or_else(|e| panic!("{name}：{e}"));
        assert_eq!(
            bad, 0,
            "{name}：最大差 {worst} @({x},{y})，{bad} 个像素超过容差 {tol}"
        );
    }
}
