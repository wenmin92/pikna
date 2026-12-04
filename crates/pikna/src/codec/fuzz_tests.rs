//! 解码器的模糊测试：把样本截断、改字节、拼接之后交给解码器，
//! 要求它们遇到坏数据只返回错误——不 panic、不跑上很久、不吃掉不成比例的内存，
//! 解出来的图尺寸与像素数对得上，随图带出的元数据也能排进“详细信息”面板。
//!
//! 变异、分线程跑、报告与环境变量（挖得更深、留下元凶）都在 `crate::fuzz`，别处的模糊测试
//! （压缩包、无损 JPEG、元数据解析器）用的是同一套。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pikna_raster::Bitmap;

#[cfg(feature = "tiff")]
use super::exif::tiff_file::tests::photo;
use super::{decode_hint, jpeg_with_orientation, Decoded, Error, MAX_PIXELS};
use crate::encode::{self, Format, Frame, Options};
use crate::fuzz::{self, Plan, Sample};
use crate::i18n::tests::has_cjk;
use crate::i18n::{reason, with_lang, Lang};
use crate::meta::testkit::{icc_profile, iptc_streams, photoshop_resources, xmp_packets};
use crate::meta::Metadata;
use crate::sheet::fuzz_tests::panel;

// ───────────────────────────── 样本 ─────────────────────────────

fn manifest(path: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// `tests/fixtures/` 里的全部样本：新放进去的文件自动加入（子目录里的是配置文件，不是图，不算）。
/// 图元文件除外：它们最终交给系统的绘图代码，不在本进程里做，另有一套（见 `metafile_fuzz`）。
fn fixtures() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures"), |name| !is_metafile(name))
}

#[cfg(feature = "metafile")]
fn is_metafile(name: &str) -> bool {
    super::metafile::samples::is_metafile_name(name)
}

#[cfg(not(feature = "metafile"))]
fn is_metafile(_: &str) -> bool {
    false
}

/// 每个像素颜色都不同的不透明图。
fn distinct(w: usize, h: usize) -> Bitmap {
    let px = (0..w * h)
        .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(0x0001_0203) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

/// 小端 EXIF：方向 = 6，后面还有厂商字符串与一个子 IFD（里面是 EXIF 版本号）。
fn exif_blob() -> Vec<u8> {
    let mut t = vec![b'I', b'I', 42, 0, 8, 0, 0, 0];
    t.extend([3, 0]); // IFD0 有 3 个条目，从偏移 10 起
    t.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]); // 方向 = 6
    t.extend([0x0F, 0x01, 2, 0, 6, 0, 0, 0, 50, 0, 0, 0]); // 厂商：6 字节 ASCII，数据在偏移 50
    t.extend([0x69, 0x87, 4, 0, 1, 0, 0, 0, 60, 0, 0, 0]); // EXIF 子 IFD 在偏移 60
    t.extend([0, 0, 0, 0]); // 没有下一个 IFD
    t.extend(b"pikna\0"); // 偏移 50
    t.extend([0; 4]); // 补到偏移 60
    t.extend([
        1, 0, 0x00, 0x90, 7, 0, 4, 0, 0, 0, b'0', b'2', b'3', b'0', 0, 0, 0, 0,
    ]);
    t
}

fn bytes_of(bmp: &Bitmap, format: Format, meta: Option<Metadata>) -> Vec<u8> {
    let frame = [Frame {
        bmp,
        delay: Duration::ZERO,
    }];
    let opts = Options {
        meta: meta.map(Arc::new),
        ..Options::default()
    };
    encode::encode(&frame, format, &opts).expect("样本编码失败")
}

fn png_of(
    color: ::png::ColorType,
    depth: ::png::BitDepth,
    (w, h): (u32, u32),
    data: &[u8],
    palette: Option<(&[u8], &[u8])>,
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = ::png::Encoder::new(&mut out, w, h);
    enc.set_color(color);
    enc.set_depth(depth);
    if let Some((colors, alpha)) = palette {
        enc.set_palette(colors.to_vec());
        enc.set_trns(alpha.to_vec());
    }
    enc.write_header()
        .and_then(|mut writer| writer.write_image_data(data))
        .expect("PNG 样本编码失败");
    out
}

/// 三帧的 APNG：整幅底图；一块半透明的子矩形（处置方式“恢复到上一帧”）；
/// 最后一帧盖在左上角（Over 混合，处置方式“清成背景”）。
fn apng() -> Vec<u8> {
    let (w, h) = (16u32, 8u32);
    let mut out = Vec::new();
    let mut enc = ::png::Encoder::new(&mut out, w, h);
    enc.set_color(::png::ColorType::Rgba);
    enc.set_depth(::png::BitDepth::Eight);
    enc.set_animated(3, 0).expect("APNG 样本");
    let mut writer = enc.write_header().expect("APNG 样本");
    let mut frame =
        |delay: u16, size: (u32, u32), at: (u32, u32), dispose, blend, rgba: [u8; 4]| {
            writer.set_frame_delay(1, delay).unwrap();
            // 位置与尺寸各自检查“是否出了画布”：先缩到 1×1，改位置不会撞上旧尺寸
            writer.set_frame_dimension(1, 1).unwrap();
            writer.set_frame_position(at.0, at.1).unwrap();
            writer.set_frame_dimension(size.0, size.1).unwrap();
            writer.set_dispose_op(dispose).unwrap();
            writer.set_blend_op(blend).unwrap();
            let pixels = (size.0 * size.1) as usize;
            writer.write_image_data(&rgba.repeat(pixels)).unwrap();
        };
    frame(
        10,
        (16, 8),
        (0, 0),
        ::png::DisposeOp::None,
        ::png::BlendOp::Source,
        [200, 30, 30, 255],
    );
    frame(
        20,
        (8, 4),
        (4, 2),
        ::png::DisposeOp::Previous,
        ::png::BlendOp::Source,
        [30, 200, 30, 128],
    );
    frame(
        30,
        (16, 2),
        (0, 0),
        ::png::DisposeOp::Background,
        ::png::BlendOp::Over,
        [30, 30, 200, 100],
    );
    writer.finish().expect("APNG 样本");
    out
}

/// 带各种文字块的 PNG：iTXt 装的 XMP 与中文，tEXt，压缩过的 zTXt。
fn png_with_texts() -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = ::png::Encoder::new(&mut out, 16, 8);
    enc.set_color(::png::ColorType::Rgb);
    enc.set_depth(::png::BitDepth::Eight);
    let (_, xmp) = xmp_packets().swap_remove(0);
    let texts: [(&str, String, u8); 5] = [
        (
            "XML:com.adobe.xmp",
            String::from_utf8_lossy(&xmp).into_owned(),
            2,
        ),
        ("Title", "栈桥落日".into(), 2),
        ("Comment", "plain ascii comment".into(), 0),
        ("Description", "compressed description ".repeat(20), 1),
        ("Author", "张三".into(), 2),
    ];
    for (keyword, text, kind) in texts {
        let added = match kind {
            0 => enc.add_text_chunk(keyword.into(), text),
            1 => enc.add_ztxt_chunk(keyword.into(), text),
            _ => enc.add_itxt_chunk(keyword.into(), text),
        };
        added.expect("PNG 文字块");
    }
    let mut writer = enc.write_header().expect("PNG 样本");
    let pixels: Vec<u8> = (0..16 * 8 * 3).map(|i| (i * 7) as u8).collect();
    writer.write_image_data(&pixels).expect("PNG 样本");
    writer.finish().expect("PNG 样本");
    out
}

/// 在 JPEG 的开头（SOI 之后）插入几段 APPn：（标记，载荷）。
fn with_segments(jpeg: &[u8], segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    for (marker, payload) in segments {
        out.extend([0xFF, *marker]);
        out.extend((payload.len() as u16 + 2).to_be_bytes());
        out.extend(payload);
    }
    out.extend(&jpeg[2..]);
    out
}

/// 自己造的样本：覆盖 `tests/fixtures/` 里没有的路径——带 EXIF / ICC / XMP / IPTC 的各种容器、
/// APNG、调色板与 16 位 PNG、真实的配置文件。
fn generated() -> Vec<Sample> {
    let bmp = distinct(24, 16);
    let meta = || Metadata {
        exif: Some(exif_blob()),
        icc: Some(icc_profile(b"RGB ", 600, 0x5A)),
        ..Metadata::default()
    };
    let profile = |name: &str| {
        std::fs::read(manifest("tests/fixtures/icc").join(name)).expect("配置文件样本读不了")
    };
    let with_profile = |name: &str| Metadata {
        icc: Some(profile(name)),
        ..Metadata::default()
    };
    let plain_jpeg = bytes_of(&bmp, Format::Jpeg, None);
    let (_, iptc) = iptc_streams().swap_remove(0);
    let (_, xmp) = xmp_packets().swap_remove(0);
    let mut xmp_segment = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    xmp_segment.extend(xmp);
    let mut photoshop_segment = b"Photoshop 3.0\0".to_vec();
    photoshop_segment.extend(photoshop_resources(&iptc));
    let mut samples = vec![
        ("meta.png", bytes_of(&bmp, Format::Png, Some(meta()))),
        ("meta.jpg", bytes_of(&bmp, Format::Jpeg, Some(meta()))),
        // 7 万字节的配置文件：APP2 装不下，拆成两段，段号与段数都能被改坏
        (
            "icc-two-segments.jpg",
            bytes_of(
                &bmp,
                Format::Jpeg,
                Some(Metadata {
                    exif: None,
                    icc: Some(icc_profile(b"RGB ", 70_000, 0x33)),
                    ..Metadata::default()
                }),
            ),
        ),
        // 真实的矩阵 + 曲线型配置文件：载入时要换算成 sRGB
        (
            "icc-adobe.png",
            bytes_of(&bmp, Format::Png, Some(with_profile("AdobeCompat-v2.icc"))),
        ),
        (
            "icc-p3.jpg",
            bytes_of(&bmp, Format::Jpeg, Some(with_profile("DisplayP3-v4.icc"))),
        ),
        ("apng.png", apng()),
        ("texts.png", png_with_texts()),
        (
            "xmp-iptc.jpg",
            with_segments(
                &plain_jpeg,
                &[(0xE1, xmp_segment), (0xED, photoshop_segment)],
            ),
        ),
        (
            "orientation-6.jpg",
            jpeg_with_orientation(include_bytes!("../../tests/fixtures/gradient.jpg"), 6),
        ),
    ];
    #[cfg(feature = "webp")]
    samples.push(("meta.webp", bytes_of(&bmp, Format::Webp, Some(meta()))));
    #[cfg(feature = "tiff")]
    samples.extend([
        ("photo-le.tif", photo(true, 6)),
        ("photo-be.tif", photo(false, 1)),
    ]);
    let pattern = |n: usize| (0..n).map(|i| (i * 7) as u8).collect::<Vec<u8>>();
    // 4 位索引最多 16 种颜色
    let palette: Vec<u8> = (0..16u8)
        .flat_map(|i| [i * 16, 255 - i * 16, i * 8])
        .collect();
    samples.push((
        "indexed-4bit.png",
        png_of(
            ::png::ColorType::Indexed,
            ::png::BitDepth::Four,
            (16, 8),
            &pattern(64),
            Some((&palette, &[255, 128, 0])),
        ),
    ));
    samples.push((
        "gray-alpha-16bit.png",
        png_of(
            ::png::ColorType::GrayscaleAlpha,
            ::png::BitDepth::Sixteen,
            (16, 8),
            &pattern(16 * 8 * 4),
            None,
        ),
    ));
    samples.push((
        "rgb-16bit.png",
        png_of(
            ::png::ColorType::Rgb,
            ::png::BitDepth::Sixteen,
            (16, 8),
            &pattern(16 * 8 * 6),
            None,
        ),
    ));
    // 手工拼的各类 PDF：渐变与函数、透明度、文字、色彩空间与图像、批注、页面树、对象流、压缩的流、循环引用
    #[cfg(feature = "pdf")]
    samples.extend(super::pdf::samples::documents());
    // 用 EXR 写入器造的各种布局：分块、多部分、多通道、有损压缩、带色度坐标、亮度远超 1
    #[cfg(feature = "exr")]
    samples.extend(super::exr::samples::files());
    // 设计软件的工程文件：各种 ZIP 型、Affinity、Paint.NET、InDesign、老式 CorelDRAW 与老式 Figma
    #[cfg(feature = "projects")]
    samples.extend(super::project::samples::files());
    // GIMP 的 XCF：各个版本、精度与压缩，灰度与索引色，图层组、蒙版、浮动选区、滤镜效果、配置文件，以及 gzip 包着的
    #[cfg(feature = "xcf")]
    samples.extend(super::xcf::samples::files());
    // Aseprite：各色深与混合模式、旧式与新式调色板、图层组、链接的图元、图块图层（三种位宽）、配置文件
    #[cfg(feature = "aseprite")]
    samples.extend(super::aseprite::samples::files());
    // Blender：三种块头、gzip 与 zstd（好几帧的、带索引帧的）
    #[cfg(feature = "blend")]
    samples.extend(super::blend::samples::files());
    // KTX 与 KTX2：两种字节序，没压缩的、Zstandard 与 zlib 的，BC、ETC2、EAC、ASTC、整数与浮点的各种像素格式，立方体、数组与三维
    #[cfg(feature = "ktx")]
    samples.extend(super::ktx::samples::files());
    // DPX 与 Cineon：各种位数、排列、字节序与像素类型，对数与线性的，三通道与单通道的 Cineon
    #[cfg(feature = "film")]
    samples.extend(super::film::samples::files());
    samples
        .into_iter()
        .map(|(name, data)| Sample::new(name, data))
        .collect()
}

/// GIMP 自己存的 XCF（`tests/fixtures/xcf/`，在子目录里，不在 `fixtures()` 的范围内）。
#[cfg(feature = "xcf")]
fn gimp_files() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures/xcf"), |name| {
        name.ends_with(".xcf") || name.ends_with(".xcfgz")
    })
}

/// GIMP 自带的笔刷与图案（`tests/fixtures/gimp-data/`，同样在子目录里）。
#[cfg(feature = "xcf")]
fn gimp_data_files() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures/gimp-data"), |name| {
        name.ends_with(".gbr") || name.ends_with(".pat")
    })
}

/// Valve 的 VTF：srctools 自带的每种像素格式一份的样本，加上它写出来的多帧、立方体贴图与各版本资源表的合成文件
/// （`tests/fixtures/vtf/`，在子目录里）。
#[cfg(feature = "dds")]
fn vtf_files() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures/vtf"), |name| {
        name.ends_with(".vtf")
    })
}

/// Blizzard 的 BLP：Pillow、War3Net、warcraft-rs 的样本（含 Pillow 为“读取器被拖得停不下来”留的损坏文件），
/// 各种内容类型都有（`tests/fixtures/blp/`，在子目录里）。
#[cfg(feature = "dds")]
fn blp_files() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures/blp"), |name| {
        name.ends_with(".blp")
    })
}

/// Aseprite 做的样本（`tests/fixtures/aseprite/`，取自 asefile 的测试数据，同样在子目录里）。
#[cfg(feature = "aseprite")]
fn ase_files() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures/aseprite"), |name| {
        name.ends_with(".aseprite")
    })
}

/// Blender 存的 .blend（`tests/fixtures/blend/`，开头一段，同样在子目录里），
/// 外加本来就该被拒绝的几份（没有缩略图的、大端的）：它们不在 `generated()` 里，那边要求样本都读得出来。
#[cfg(feature = "blend")]
fn blend_files() -> Vec<Sample> {
    let mut samples = fuzz::files_in(&manifest("tests/fixtures/blend"), |name| {
        name.ends_with(".blend")
    });
    samples.extend(
        super::blend::samples::rejected()
            .into_iter()
            .map(|(name, data)| Sample::new(name, data)),
    );
    samples
}

/// 贴图文件的名字：KTX、KTX2，单个文件的 ASTC 与 PKM，PVR 与它的 CCZ 压缩，以及 Basis Universal 的 `.basis`。
#[cfg(feature = "ktx")]
fn is_texture_name(name: &str) -> bool {
    [".ktx", ".ktx2", ".astc", ".pkm", ".pvr", ".ccz", ".basis"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// Khronos 的真实 KTX 与 KTX2（`tests/fixtures/ktx/`）、ARM 的参考编码器写的 `.astc`（它下面的 `astc/`）、
/// cocos2d-x 与 PowerVR SDK 的真实 PVR（`pvr/`）、Basis Universal 官方编码器编的 KTX2 与 `.basis`
/// （`tests/fixtures/basis/`，外加把其中一个改成 Zstandard 与 zlib 超压缩的两种写法），
/// 外加本来就该被拒绝的几份（描述符写着 Basis 却没有像样的数据、PVRTC2、不认识的格式、三维的 ASTC、
/// 早期的 ETC2 RGBA、大端的 PVR、加密的 CCZ）：它们不在 `generated()` 里，那边要求样本都读得出来。
#[cfg(feature = "ktx")]
fn ktx_files() -> Vec<Sample> {
    let mut samples = fuzz::files_in(&manifest("tests/fixtures/ktx"), is_texture_name);
    for dir in ["astc", "pvr"] {
        samples.extend(fuzz::files_in(
            &manifest(&format!("tests/fixtures/ktx/{dir}")),
            is_texture_name,
        ));
    }
    samples.extend(fuzz::files_in(
        &manifest("tests/fixtures/basis"),
        is_texture_name,
    ));
    samples.extend(
        super::ktx::samples::basis_rewrapped()
            .into_iter()
            .chain(super::ktx::samples::rejected())
            .map(|(name, data)| Sample::new(name, data)),
    );
    samples
}

/// Nuke 写的 DPX 与 Cineon（裁出的一角）、ImageMagick 写的各种位数与字节序的渐变
/// （`tests/fixtures/film/`，在子目录里，不在 `fixtures()` 的范围内）。
#[cfg(feature = "film")]
fn film_files() -> Vec<Sample> {
    fuzz::files_in(&manifest("tests/fixtures/film"), |name| {
        name.ends_with(".dpx") || name.ends_with(".cin")
    })
}

/// 环境变量 `PIKNA_FUZZ_CORPUS` 指着的目录里的真实图片（认得的扩展名）。
fn real_pictures() -> Vec<Sample> {
    fuzz::corpus(|name| fuzz::extension(name).is_some_and(|ext| super::is_image_ext(&ext)))
}

// ───────────────────────────── 检查 ─────────────────────────────

/// 解出来的图至少要自洽：有帧，尺寸合理，像素数与尺寸对得上。
fn sane(d: &Decoded) -> Result<(), String> {
    if d.frames.is_empty() {
        return Err("解码成功却一帧都没有".into());
    }
    for (i, f) in d.frames.iter().enumerate() {
        let b = &f.bmp;
        let area = b.w.checked_mul(b.h);
        if b.w == 0 || b.h == 0 || area.is_none_or(|n| n > MAX_PIXELS) {
            return Err(format!("第 {i} 帧的尺寸 {}×{} 不合理", b.w, b.h));
        }
        if Some(b.px.len()) != area {
            return Err(format!(
                "第 {i} 帧尺寸 {}×{} 与像素数 {} 对不上",
                b.w,
                b.h,
                b.px.len()
            ));
        }
    }
    Ok(())
}

/// 把数据交给内置解码器（与 RAW 预览提取器）：错误随便，其余要自洽。
fn exercise(data: &[u8], ext: Option<&str>) -> Result<(), String> {
    if let Ok(decoded) = decode_hint(data, ext) {
        sane(&decoded)?;
        // 随图带出的元数据（连同被改坏的）排进“详细信息”面板，也不能出岔子
        panel(&decoded.meta)?;
        // 带着配置文件的图（连同被改坏的配置文件），换算色彩这一步也不能出岔子
        sane(&super::into_srgb(decoded))?;
    }
    #[cfg(feature = "raw")]
    if let Ok(decoded) = super::raw::decode_bytes(data) {
        sane(&decoded)?;
    }
    // WAL 的像素要有调色板才解得出来，按字节解码的通路没处找，到不了那一步：这里直接配一份调色板去解
    #[cfg(feature = "retro")]
    if ext == Some("wal") {
        let palette: super::retro::Palette = std::array::from_fn(|i| i as u8);
        if let Ok(decoded) = super::retro::decode_wal(data, &palette) {
            sane(&decoded)?;
        }
    }
    // 多页的 DCX 还要数页、逐页解：页偏移表是文件里最不可信的部分（页的位置、重叠、顺序都可能是坏的）
    #[cfg(feature = "retro")]
    if ext == Some("dcx") {
        if let Ok(count) = super::retro::page_count(data) {
            for page in [0, count / 2, count.saturating_sub(1), count] {
                if let Ok(decoded) = super::retro::decode_page(data, page) {
                    sane(&decoded)?;
                }
            }
        }
    }
    Ok(())
}

fn check(sample: &Sample, data: &[u8]) -> Result<(), String> {
    exercise(data, fuzz::extension(&sample.name).as_deref())
}

// ───────────────────────────── 测试 ─────────────────────────────

/// 随仓库带的全部样本，加上 `PIKNA_FUZZ_CORPUS` 里的真实图片。
fn bundled_samples() -> Vec<Sample> {
    let mut samples = fixtures();
    assert!(samples.len() >= 30, "样本少得不对劲：{}", samples.len());
    #[cfg(feature = "xcf")]
    samples.extend(gimp_files());
    #[cfg(feature = "xcf")]
    samples.extend(gimp_data_files());
    #[cfg(feature = "dds")]
    samples.extend(vtf_files());
    #[cfg(feature = "dds")]
    samples.extend(blp_files());
    #[cfg(feature = "aseprite")]
    samples.extend(ase_files());
    #[cfg(feature = "blend")]
    samples.extend(blend_files());
    #[cfg(feature = "ktx")]
    samples.extend(ktx_files());
    #[cfg(feature = "film")]
    samples.extend(film_files());
    samples.extend(real_pictures());
    samples
}

#[test]
fn bundled_samples_survive_mutation() {
    fuzz::campaign(&bundled_samples(), &check);
}

#[test]
fn generated_samples_survive_mutation() {
    fuzz::campaign(&generated(), &check);
}

/// 英文界面下，解码器说出的话（打不开的原因、随图带出的说明）里不许有汉字与中文标点。
/// 在隔离的帮手进程里画的（SVG、PDF），拉起它时语言也交过去了，一并查。
fn english_only(sample: &Sample, data: &[u8]) -> Result<(), String> {
    let ext = fuzz::extension(&sample.name);
    let said = with_lang(Lang::En, || match decode_hint(data, ext.as_deref()) {
        Ok(decoded) => decoded.note,
        Err(Error::Failed(why)) => Some(why),
        Err(Error::Unrecognized) => None,
    });
    match said {
        Some(text) if has_cjk(&text) => Err(format!("英文界面里出现了汉字：{text}")),
        _ => Ok(()),
    }
}

/// 稀疏地变异一遍（约二十五分之一）：各个解码器的各条失败路径都会走到一些，不必像上面那样挖得深。
#[test]
fn what_the_decoders_say_in_english_has_no_chinese_in_it() {
    let mut samples = bundled_samples();
    samples.extend(generated());
    fuzz::campaign_thinned(&samples, 25, &english_only);
}

/// 中文界面下，解码器说出的话里不许留着没换成人话的英文：认得的第三方原话（见 `i18n::reason`）不许再出现，
/// 整句话也不许一个汉字都没有（认不出的原话前面总有一句中文的总说法）。
fn chinese_with_no_english_left(sample: &Sample, data: &[u8]) -> Result<(), String> {
    let ext = fuzz::extension(&sample.name);
    let said = with_lang(Lang::Zh, || match decode_hint(data, ext.as_deref()) {
        Ok(decoded) => decoded.note,
        Err(Error::Failed(why)) => Some(why),
        Err(Error::Unrecognized) => None,
    });
    let Some(text) = said else {
        return Ok(());
    };
    if let Some(phrase) = reason::known_phrase_in(&text) {
        return Err(format!("中文界面里还留着第三方的原话“{phrase}”：{text}"));
    }
    if !reason::has_han(&text) {
        return Err(format!("中文界面里整句话都是英文：{text}"));
    }
    Ok(())
}

/// 同上，稀疏地变异一遍；与英文那条互为对照：一条查英文界面里没有汉字，一条查中文界面里没有漏网的英文。
#[test]
fn what_the_decoders_say_in_chinese_has_no_english_left_in_it() {
    let mut samples = bundled_samples();
    samples.extend(generated());
    fuzz::campaign_thinned(&samples, 25, &chinese_with_no_english_left);
}

/// SVG 的词汇：XML 的记号、元素与属性、长度单位，还有容易让渲染库吃力的东西
/// （滤镜参数、一环扣一环的引用、巨大与极小的数、变换、路径指令）。
#[cfg(feature = "svg")]
const SVG_WORDS: &[&[u8]] = &[
    b"<",
    b">",
    b"</",
    b"/>",
    b"<?",
    b"?>",
    b"<!--",
    b"-->",
    b"<![CDATA[",
    b"]]>",
    b"<!DOCTYPE",
    b"<!ENTITY",
    b"&amp;",
    b"&#x",
    b"&bogus;",
    b"xmlns=\"http://www.w3.org/2000/svg\"",
    b"xmlns:xlink=\"http://www.w3.org/1999/xlink\"",
    b"<svg",
    b"<g",
    b"<defs",
    b"<use",
    b"<symbol",
    b"<rect",
    b"<circle",
    b"<ellipse",
    b"<path",
    b"<polygon",
    b"<line",
    b"<text",
    b"<tspan",
    b"<textPath",
    b"<image",
    b"<style",
    b"<switch",
    b"<foreignObject",
    b"<marker",
    b"<pattern",
    b"<clipPath",
    b"<mask",
    b"<filter",
    b"<linearGradient",
    b"<radialGradient",
    b"<stop",
    b" width=\"",
    b" height=\"",
    b" viewBox=\"",
    b" preserveAspectRatio=\"",
    b" transform=\"",
    b"matrix(",
    b"rotate(",
    b"scale(",
    b"skewX(",
    b"translate(",
    b" fill=\"",
    b" stroke=\"",
    b" stroke-width=\"",
    b" stroke-dasharray=\"",
    b" opacity=\"",
    b" clip-path=\"url(#",
    b" mask=\"url(#",
    b" filter=\"url(#",
    b" xlink:href=\"",
    b" href=\"#",
    b" href=\"data:image/png;base64,",
    b"data:image/svg+xml;base64,",
    b"url(#",
    b" id=\"",
    b" style=\"",
    b"@import",
    b"font-family=\"",
    b"font-size=\"",
    b"feGaussianBlur",
    b"feConvolveMatrix",
    b"feMorphology",
    b"feTurbulence",
    b"feImage",
    b"feComposite",
    b"feBlend",
    b"feOffset",
    b"feFlood",
    b"feColorMatrix",
    b"feDisplacementMap",
    b"feTile",
    b"feMerge",
    b"feDiffuseLighting",
    b"feDropShadow",
    b"stdDeviation=\"",
    b"numOctaves=\"",
    b"radius=\"",
    b"order=\"",
    b"kernelMatrix=\"",
    b"1e38",
    b"1e-38",
    b"99999999",
    b"0.0000001",
    b"-1",
    b"0",
    b"NaN",
    b"%",
    b"em",
    b"in",
    b"pt",
    b"M0 0 L1e9 1e9 ",
    b"A1e9 1e9 0 1 1 ",
    b"\"",
    b"'",
    b"=",
    b" ",
    b"\0",
    "中".as_bytes(),
    b"\xEF\xBB\xBF",
    b"\xFF\xFE",
];

#[cfg(feature = "svg")]
#[test]
fn svg_survives_dictionary_mutation() {
    let samples: Vec<Sample> = fixtures()
        .into_iter()
        .filter(|sample| sample.name.ends_with(".svg"))
        .collect();
    assert!(samples.len() >= 5, "SVG 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, SVG_WORDS, &check);
}

/// PDF 的词汇：文件结构的关键字、页面与资源字典的键、滤镜与色彩空间的名字、内容流的操作符，
/// 还有容易让渲染库吃力的东西（巨大与极小的数、对不上的引用、一环扣一环的对象）。
#[cfg(feature = "pdf")]
const PDF_WORDS: &[&[u8]] = &[
    b"%PDF-1.7\n",
    b"obj",
    b"endobj",
    b"stream\n",
    b"\nendstream",
    b"xref\n0 1\n",
    b"trailer",
    b"startxref",
    b"%%EOF",
    b"<<",
    b">>",
    b"[",
    b"]",
    b"(",
    b")",
    b"<",
    b">",
    b"\\",
    b"/",
    b"%",
    b"#00",
    b"#2F",
    b"1 0 R",
    b"2 0 R",
    b"3 0 R",
    b"999999 0 R",
    b"0 0 R",
    b"-1 0 R",
    b"/Type",
    b"/Catalog",
    b"/Pages",
    b"/Page",
    b"/Kids",
    b"/Count",
    b"/Parent",
    b"/MediaBox",
    b"/CropBox",
    b"/Rotate",
    b"/UserUnit",
    b"/Resources",
    b"/Contents",
    b"/Annots",
    b"/AP",
    b"/XObject",
    b"/Font",
    b"/ExtGState",
    b"/ColorSpace",
    b"/Pattern",
    b"/Shading",
    b"/Properties",
    b"/Subtype",
    b"/Form",
    b"/Image",
    b"/Group",
    b"/BBox",
    b"/Matrix",
    b"/Filter",
    b"/DecodeParms",
    b"/FlateDecode",
    b"/LZWDecode",
    b"/ASCII85Decode",
    b"/ASCIIHexDecode",
    b"/RunLengthDecode",
    b"/CCITTFaxDecode",
    b"/DCTDecode",
    b"/JBIG2Decode",
    b"/JPXDecode",
    b"/Crypt",
    b"/Predictor",
    b"/Columns",
    b"/Colors",
    b"/EarlyChange",
    b"/BitsPerComponent",
    b"/Length",
    b"/Length1",
    b"/Width",
    b"/Height",
    b"/SMask",
    b"/Mask",
    b"/Matte",
    b"/Decode",
    b"/ImageMask",
    b"/Interpolate",
    b"/Indexed",
    b"/ICCBased",
    b"/Separation",
    b"/DeviceN",
    b"/DeviceCMYK",
    b"/DeviceGray",
    b"/DeviceRGB",
    b"/Lab",
    b"/CalRGB",
    b"/CalGray",
    b"/Alternate",
    b"/FunctionType",
    b"/Domain",
    b"/Range",
    b"/Size",
    b"/Encode",
    b"/Bounds",
    b"/Functions",
    b"/C0",
    b"/C1",
    b"/N",
    b"/ShadingType",
    b"/PatternType",
    b"/PaintType",
    b"/TilingType",
    b"/XStep",
    b"/YStep",
    b"/Coords",
    b"/Extend",
    b"/BM",
    b"/CA",
    b"/ca",
    b"/Type0",
    b"/Type1",
    b"/Type3",
    b"/TrueType",
    b"/CIDFontType0",
    b"/CIDFontType2",
    b"/Encoding",
    b"/Differences",
    b"/ToUnicode",
    b"/FontDescriptor",
    b"/FontFile",
    b"/FontFile2",
    b"/FontFile3",
    b"/DescendantFonts",
    b"/CIDToGIDMap",
    b"/Identity-H",
    b"/UniGB-UCS2-H",
    b"/CIDSystemInfo",
    b"/Widths",
    b"/FirstChar",
    b"/LastChar",
    b"/CharProcs",
    b"/FontMatrix",
    b"/Encrypt",
    b"/Prev",
    b"/Root",
    b"/ObjStm",
    b"/XRef",
    b"/Index",
    b"/First",
    b"/W [1 2 1]",
    b"q ",
    b" Q",
    b" cm ",
    b" re ",
    b" m ",
    b" l ",
    b" c ",
    b" h ",
    b" f ",
    b" f* ",
    b" B ",
    b" S ",
    b" W n ",
    b" gs ",
    b" Do ",
    b" sh ",
    b" BT ",
    b" ET ",
    b" Tf ",
    b" Td ",
    b" Tj ",
    b" TJ ",
    b" Tr ",
    b" BI ",
    b" ID ",
    b" EI ",
    b" d0 ",
    b" d1 ",
    b" cs ",
    b" scn ",
    b" sc ",
    b" k ",
    b" rg ",
    b" g ",
    b"{ dup mul }",
    b"1e38",
    b"-1e38",
    b"0.0000001",
    b"99999999999",
    b"-99999999999",
    b"2147483648",
    b"4294967296",
    b"NaN",
    b"true",
    b"false",
    b"null",
    b"\r",
    b"\0",
];

#[cfg(feature = "pdf")]
#[test]
fn pdf_survives_dictionary_mutation() {
    let samples: Vec<Sample> = fixtures()
        .into_iter()
        .chain(generated())
        .filter(|sample| sample.name.ends_with(".pdf"))
        .collect();
    assert!(samples.len() >= 14, "PDF 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, PDF_WORDS, &check);
}

/// OpenEXR 的词汇：魔数与版本标志、头部属性的名字与类型名、压缩方式与像素类型的编号、通道名，
/// 还有容易让读取库吃力的数（巨大与负的窗口、对不上的块长度与块数）。
#[cfg(feature = "exr")]
const EXR_WORDS: &[&[u8]] = &[
    b"v/1\x01",
    b"\x02\x00\x00\x00",
    b"\x02\x02\x00\x00",
    b"\x02\x04\x00\x00",
    b"\x02\x08\x00\x00",
    b"\x02\x10\x00\x00",
    b"channels\0chlist\0",
    b"compression\0compression\0",
    b"dataWindow\0box2i\0",
    b"displayWindow\0box2i\0",
    b"lineOrder\0lineOrder\0",
    b"pixelAspectRatio\0float\0",
    b"screenWindowCenter\0v2f\0",
    b"screenWindowWidth\0float\0",
    b"tiles\0tiledesc\0",
    b"name\0string\0",
    b"type\0string\0",
    b"version\0int\0",
    b"chunkCount\0int\0",
    b"chromaticities\0chromaticities\0",
    b"view\0string\0",
    b"preview\0preview\0",
    b"multiView\0stringvector\0",
    b"scanlineimage\0",
    b"tiledimage\0",
    b"deepscanline\0",
    b"deeptile\0",
    b"R\0",
    b"G\0",
    b"B\0",
    b"A\0",
    b"Y\0",
    b"RY\0",
    b"BY\0",
    b"Z\0",
    b"ViewLayer.Combined.R\0",
    b"a.b.c.d.R\0",
    b".\0",
    b"\0\0\0\0",
    b"\x01\0\0\0",
    b"\x02\0\0\0",
    b"\x03\0\0\0",
    b"\x04\0\0\0",
    b"\x09\0\0\0",
    b"\x0A\0\0\0",
    b"\x02\0\0\0\x02\0\0\0",
    b"\xFF\xFF\xFF\x7F",
    b"\xFF\xFF\xFF\xFF",
    b"\0\0\0\x80",
    b"\0\0\0\x40",
    b"\0\0\x80\x7F",
    b"\0\0\xC0\x7F",
    b"\0\0\x80\xFF",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\0\0\0\0\0\0\0\x80",
];

#[cfg(feature = "exr")]
#[test]
fn exr_survives_dictionary_mutation() {
    let samples: Vec<Sample> = fixtures()
        .into_iter()
        .chain(generated())
        .filter(|sample| sample.name.ends_with(".exr"))
        .collect();
    assert!(samples.len() >= 20, "EXR 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, EXR_WORDS, &check);
}

/// EPS 的词汇：DOS 头的魔数与边界值整数、PostScript 的结构注释、EPSI 预览的头与数据行（宽高位深的各种怪值）、
/// XMP 缩略图的标签与字符实体、TIFF 的字节序标记。
#[cfg(feature = "eps")]
const EPS_WORDS: &[&[u8]] = &[
    b"\xC5\xD0\xD3\xC6",
    b"%!PS-Adobe-3.0 EPSF-3.0\n",
    b"%!PS-Adobe-2.0 EPSF-1.2\r\n",
    b"%!PS",
    b"%%BoundingBox: 0 0 16 8\n",
    b"%%BeginPreview:",
    b"%%BeginPreview: 16 8 8 8\n",
    b"%%BeginPreview: 16 8 1 16\n",
    b"%%BeginPreview: 4 4 2 4\n",
    b"%%BeginPreview: 3 3 4 3\n",
    b"%%BeginPreview: 99999 99999 8 1\n",
    b"%%BeginPreview: 0 0 0 0\n",
    b"%%BeginPreview: 1 1 1 1\n",
    b"%%EndPreview\n",
    b"%%EndImage\n",
    b"%%EndComments\n",
    b"% ",
    b"%",
    b"%%",
    b"ff",
    b"FF",
    b"00",
    b"0",
    b"f",
    b"ffffffff",
    b"deadbeef",
    b"\n",
    b"\r",
    b"\r\n",
    b" ",
    b"\t",
    b"16",
    b"8",
    b"1",
    b"2",
    b"4",
    b"-1",
    b"4294967295",
    b"99999999999",
    b"<xmpGImg:image>",
    b"</xmpGImg:image>",
    b"&#xA;",
    b"&#10;",
    b"&amp;",
    b"&",
    b";",
    b"/9j/4AAQSkZJRgABAQAA",
    b"=",
    b"==",
    b"\0\0\0\0",
    b"\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\x7F",
    b"\x1E\0\0\0",
    b"\x01\0\0\0",
    b"II*\0",
    b"MM\0*",
];

/// 设计软件工程文件的词汇：ZIP 的记号、预览条目的名字、PNG 的块名、Paint.NET 的 XML 与魔数、
/// Clip Studio 的块名、SQLite 的魔数与页类型（连同页大小与编码的怪值）、RIFF 的块名、DIB 头的大小、InDesign 的魔数。
#[cfg(feature = "projects")]
const PROJECT_WORDS: &[&[u8]] = &[
    b"PK\x03\x04",
    b"PK\x01\x02",
    b"PK\x05\x06",
    b"PK\x06\x06",
    b"PK\x06\x07",
    b"mimetype",
    b"mergedimage.png",
    b"Thumbnails/thumbnail.png",
    b"preview.png",
    b"thumbnail.png",
    b"QuickLook/Thumbnail.png",
    b"previews/preview.png",
    b"metadata/thumbnails/thumbnail.bmp",
    b"\x89PNG\r\n\x1a\n",
    b"IHDR",
    b"IDAT",
    b"IEND",
    b"\0\0\0\x0DIHDR",
    b"\0\0\0\0IEND",
    b"\x00\xFF\x4B\x41",
    b"PDN3",
    b"<pdnImage",
    b"<thumb png=\"",
    b"<thumb png='",
    b"\"/>",
    b"width=\"",
    b"height=\"",
    b"\xFF\xFF\xFF",
    b"\x00\x00\x00",
    b"CSFCHUNK",
    b"CHNKHead",
    b"CHNKExta",
    b"CHNKSQLi",
    b"CHNKFoot",
    b"CHNK",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\0\0\0\0\0\0\0\x18",
    b"SQLite format 3\0",
    b"CanvasPreview",
    b"sqlite_master",
    b"\x0D",
    b"\x05",
    b"\x0A",
    b"\x02",
    b"\x00\x01",
    b"\x02\x00",
    b"\x10\x00",
    b"\x00\x00\x00\x01",
    b"\x00\x00\x00\x02",
    b"\x00\x00\x00\x03",
    b"\x00\x00\x00\x00",
    b"\xFF\xFF\xFF\xFF",
    b"\x7F\xFF\xFF\xFF",
    b"RIFF",
    b"CDR6",
    b"cdrF",
    b"LIST",
    b"DISP",
    b"vrsn",
    b"\x08\x00\x00\x00",
    b"\x28\x00\x00\x00",
    b"\x0C\x00\x00\x00",
    b"\x6C\x00\x00\x00",
    b"\x06\x06\xED\xF5\xD8\x1D\x46\xE5\xBD\x31\xEF\xE7\xFE\x74\xB7\x1D",
    b"DOCUMENT",
    b"<xmpGImg:image>",
    b"</xmpGImg:image>",
    b"&#xA;",
    b"fig-kiwi",
    b"fig-makr",
];

#[cfg(feature = "projects")]
#[test]
fn projects_survive_dictionary_mutation() {
    let samples: Vec<Sample> = fixtures()
        .into_iter()
        .chain(generated())
        .filter(|sample| {
            super::project::samples::files()
                .iter()
                .any(|(name, _)| *name == sample.name)
                || sample.name.ends_with(".clip")
                || sample.name.ends_with(".ora")
        })
        .collect();
    assert!(samples.len() >= 15, "工程文件样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, PROJECT_WORDS, &check);
}

#[cfg(feature = "eps")]
#[test]
fn eps_survives_dictionary_mutation() {
    let samples: Vec<Sample> = fixtures()
        .into_iter()
        .chain(generated())
        .filter(|sample| sample.name.ends_with(".eps"))
        .collect();
    assert!(samples.len() >= 5, "EPS 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, EPS_WORDS, &check);
}

/// XCF 的词汇（数都是大端的）：文件头与各个版本、gzip 与 zlib 的头、属性编号连同它们的长度、
/// 精度与图像类型的编号、压缩方式、图层模式与各种空间的编号（含越界的与负的）、边界值整数与指针、
/// 浮点的特殊值、RLE 的操作码、寄生数据的名字。
#[cfg(feature = "xcf")]
const XCF_WORDS: &[&[u8]] = &[
    b"gimp xcf ",
    b"file\0",
    b"v001\0",
    b"v003\0",
    b"v004\0",
    b"v010\0",
    b"v011\0",
    b"v012\0",
    b"v014\0",
    b"v020\0",
    b"v022\0",
    b"v999\0",
    b"\x1F\x8B\x08\0",
    b"\x78\x9C",
    b"\x78\x01",
    b"\x78\xDA",
    b"\0\0\0\0\0\0\0\0",
    b"\0\0\0\x01\0\0\0\x04",
    b"\0\0\0\x05\0\0\0\x04",
    b"\0\0\0\x05\0\0\0\x08",
    b"\0\0\0\x06\0\0\0\x04",
    b"\0\0\0\x07\0\0\0\x04",
    b"\0\0\0\x08\0\0\0\x04",
    b"\0\0\0\x0B\0\0\0\x04",
    b"\0\0\0\x0F\0\0\0\x08",
    b"\0\0\0\x11\0\0\0\x01",
    b"\0\0\0\x15\0\0\0\x20",
    b"\0\0\0\x1D\0\0\0\0",
    b"\0\0\0\x1E\0\0\0\x08",
    b"\0\0\0\x21\0\0\0\x04",
    b"\0\0\0\x23\0\0\0\x04",
    b"\0\0\0\x24\0\0\0\x04",
    b"\0\0\0\x25\0\0\0\x04",
    b"\0\0\0\0",
    b"\0\0\0\x01",
    b"\0\0\0\x02",
    b"\0\0\0\x03",
    b"\0\0\0\x04",
    b"\0\0\0\x05",
    b"\0\0\0\x40",
    b"\0\0\x01\0",
    b"\0\0\x40\0",
    b"\0\x08\0\0",
    b"\0\x08\0\x01",
    b"\x7F\xFF\xFF\xFF",
    b"\x80\0\0\0",
    b"\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\xFE",
    b"\x7F\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\0\0\0\x01\0\0\0\0",
    b"\0\0\0\x64",
    b"\0\0\0\x96",
    b"\0\0\0\xAF",
    b"\0\0\0\xC8",
    b"\0\0\0\xFA",
    b"\0\0\x01\x2C",
    b"\0\0\x01\x5E",
    b"\0\0\x01\xF4",
    b"\0\0\x02\x26",
    b"\0\0\x02\x58",
    b"\0\0\x02\x8A",
    b"\0\0\x02\xBC",
    b"\0\0\0\x1C",
    b"\0\0\0\x3D",
    b"\0\0\0\x41",
    b"icc-profile\0",
    b"gimp-comment\0",
    b"gimp-text-layer\0",
    b"mask\0",
    b"\x3F\x80\0\0",
    b"\xBF\x80\0\0",
    b"\x7F\xC0\0\0",
    b"\x7F\x80\0\0",
    b"\xFF\x80\0\0",
    b"\x7F\x7F\xFF\xFF",
    b"\x7F\xFF",
    b"\xFC\0",
    b"\x7F",
    b"\x80",
    b"\xFF",
    b"\x7E\0\0",
    b"\x7F\xFF\xFF",
    b"\x80\xFF\xFF",
];

#[cfg(feature = "xcf")]
#[test]
fn xcf_survives_dictionary_mutation() {
    let mut samples: Vec<Sample> = generated()
        .into_iter()
        .filter(|sample| sample.name.ends_with(".xcf") || sample.name.ends_with(".xcfgz"))
        .collect();
    samples.extend(gimp_files());
    assert!(samples.len() >= 25, "XCF 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, XCF_WORDS, &check);
}

/// GIMP 笔刷与图案的词汇（数都是大端的）：两个魔数、版本、每像素字节数（含 CinePaint 的 18）、
/// 头长度与尺寸里的边界值。
#[cfg(feature = "xcf")]
const GIMP_DATA_WORDS: &[&[u8]] = &[
    b"GIMP",
    b"GPAT",
    // 版本 1、2、3 与 0
    b"\0\0\0\x01",
    b"\0\0\0\x02",
    b"\0\0\0\x03",
    b"\0\0\0\0",
    // 每像素字节数：2、3、4、18（半精度浮点）、5
    b"\0\0\0\x03",
    b"\0\0\0\x04",
    b"\0\0\0\x12",
    b"\0\0\0\x05",
    // 头长度：20、24、28、32 附近，以及很大的与负的
    b"\0\0\0\x14",
    b"\0\0\0\x18",
    b"\0\0\0\x1C",
    b"\0\0\0\x20",
    b"\0\0\x01\0",
    b"\x7F\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\xFF",
    b"\x80\0\0\0",
    // 尺寸：1、65535、65536、很大的
    b"\0\0\xFF\xFF",
    b"\0\x01\0\0",
    b"\0\0\x40\0",
    b"\x01\0\0\0",
];

#[cfg(feature = "xcf")]
#[test]
fn gimp_data_survives_dictionary_mutation() {
    let mut samples: Vec<Sample> = fixtures()
        .into_iter()
        .filter(|sample| sample.name.ends_with(".gbr") || sample.name.ends_with(".pat"))
        .collect();
    samples.extend(gimp_data_files());
    assert!(
        samples.len() >= 12,
        "GIMP 笔刷与图案样本太少：{}",
        samples.len()
    );
    fuzz::campaign_with_words(&samples, 1, GIMP_DATA_WORDS, &check);
}

/// VTF 的词汇（数都是小端的）：魔数、主次版本号（含不认的）、头长度、尺寸、标志位（含立方体贴图）、帧数与起始帧
/// （0xFFFF 表示没有球面贴图）、像素格式的编号（含没有的 -1、不支持的与不认识的）、mipmap 级数、层数、
/// 资源表的项数、标记与位置，边界值都有。
#[cfg(feature = "dds")]
const VTF_WORDS: &[&[u8]] = &[
    b"VTF\0",
    // 主版本 7 与 6，次版本 0 到 6
    b"\x07\0\0\0",
    b"\x06\0\0\0",
    b"\0\0\0\0",
    b"\x01\0\0\0",
    b"\x02\0\0\0",
    b"\x03\0\0\0",
    b"\x04\0\0\0",
    b"\x05\0\0\0",
    b"\x06\0\0\0",
    // 头长度：各版本的、特大的
    b"\x40\0\0\0",
    b"\x50\0\0\0",
    b"\x60\0\0\0",
    b"\x68\0\0\0",
    b"\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\x7F",
    // 尺寸、帧数、起始帧、层数
    b"\0\0",
    b"\x01\0",
    b"\x04\0",
    b"\0\x40",
    b"\0\x10",
    b"\xFF\xFF",
    // 标志位：立方体贴图，以及几个别的
    b"\0\x40\0\0",
    b"\x00\x41\0\0",
    b"\x01\0\0\0",
    // 像素格式的编号：没有、RGBA8888、DXT1、DXT5、半精度浮点、P8、ATI2N 的两种编号、深度缓冲、不认识的
    b"\xFF\xFF\xFF\xFF",
    b"\x0D\0\0\0",
    b"\x0F\0\0\0",
    b"\x18\0\0\0",
    b"\x07\0\0\0",
    b"\x22\0\0\0",
    b"\x25\0\0\0",
    b"\x24\0\0\0",
    b"\x63\0\0\0",
    // mipmap 级数
    b"\0",
    b"\x01",
    b"\x0D",
    b"\xFF",
    // 资源表：项数的边界（上限是 32）、缩略图与大图的标记、CRC 与别的资源的标记、位置的边界值
    b"\x20\0\0\0",
    b"\x21\0\0\0",
    b"\x01\0\0\0",
    b"\x30\0\0\0",
    b"CRC\x02",
    b"\x10\0\0\0",
    b"\xF0\xFF\xFF\xFF",
];

#[cfg(feature = "dds")]
#[test]
fn vtf_survives_dictionary_mutation() {
    let samples = vtf_files();
    assert!(samples.len() >= 30, "VTF 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, VTF_WORDS, &check);
}

/// BLP 的词汇（数都是小端的）：各版本的魔数、内容类型与编码（含不认识的）、透明度位数（0、1、4、8，含奇怪的 9）、
/// DXT 变体（0、1、7，含不认识的）、尺寸（含 0 与特大的）、位置表与长度表里的边界值（头的结尾、调色板之后、特大的）、
/// JPEG 共用头的长度、JPEG 的标记与别的常见字节。
#[cfg(feature = "dds")]
const BLP_WORDS: &[&[u8]] = &[
    b"BLP0",
    b"BLP1",
    b"BLP2",
    b"BLP3",
    // 内容类型、编码、透明度位数、DXT 变体、有无 mipmap
    b"\0\0\0\0",
    b"\x01\0\0\0",
    b"\x02\0\0\0",
    b"\x03\0\0\0",
    b"\x07\0\0\0",
    b"\x08\0\0\0",
    b"\x09\0\0\0",
    b"\x04\0\0\0",
    b"\0",
    b"\x01",
    b"\x02",
    b"\x03",
    b"\x04",
    b"\x07",
    b"\x08",
    b"\x09",
    b"\xFF",
    // 尺寸：0、小的、2 的幂、特大的
    b"\x01\0\0\0",
    b"\x10\0\0\0",
    b"\0\x01\0\0",
    b"\0\x40\0\0",
    b"\xFF\xFF\0\0",
    b"\0\0\0\x80",
    b"\xFF\xFF\xFF\xFF",
    // 位置与长度：BLP1 的调色板之后、BLP2 的调色板之后、JPEG 共用头之后、边界值
    b"\x9C\0\0\0",
    b"\xA0\0\0\0",
    b"\x94\x04\0\0",
    b"\x9C\x04\0\0",
    b"\x10\x03\0\0",
    b"\x70\x02\0\0",
    b"\xFF\xFF\xFF\xFF",
    b"\xF0\xFF\xFF\xFF",
    // JPEG 的标记：SOI、SOF0、DHT、DQT、SOS、EOI
    b"\xFF\xD8",
    b"\xFF\xC0",
    b"\xFF\xC4",
    b"\xFF\xDB",
    b"\xFF\xDA",
    b"\xFF\xD9",
];

#[cfg(feature = "dds")]
#[test]
fn blp_survives_dictionary_mutation() {
    let samples = blp_files();
    assert!(samples.len() >= 20, "BLP 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, BLP_WORDS, &check);
}

/// Aseprite 的词汇（数都是小端的）：文件与帧的魔数、各种块的类型、色深与位宽、标志位、图层与图元的类型、
/// 混合模式（含越界的）、图块的各个掩码、zlib 的头、边界值整数与画布尺寸。
#[cfg(feature = "aseprite")]
const ASE_WORDS: &[&[u8]] = &[
    b"\xE0\xA5",
    b"\xFA\xF1",
    b"\x04\x00",
    b"\x11\x00",
    b"\x04\x20",
    b"\x05\x20",
    b"\x06\x20",
    b"\x07\x20",
    b"\x08\x20",
    b"\x18\x20",
    b"\x19\x20",
    b"\x20\x20",
    b"\x22\x20",
    b"\x23\x20",
    b"\x08\x00",
    b"\x10\x00",
    b"\x20\x00",
    b"\x18\x00",
    b"\x01\x00\x00\x00",
    b"\x02\x00\x00\x00",
    b"\x03\x00\x00\x00",
    b"\x04\x00\x00\x00",
    b"\x07\x00\x00\x00",
    b"\x00\x00",
    b"\x01\x00",
    b"\x02\x00",
    b"\x03\x00",
    b"\x04\x00",
    b"\x12\x00",
    b"\x13\x00",
    b"\x63\x00",
    b"\xFF\xFF",
    b"\xFF\x7F",
    b"\x00\x80",
    b"\x00\x01",
    b"\x00",
    b"\x7F",
    b"\xFF",
    b"\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\x7F",
    b"\x00\x00\x00\x80",
    b"\x00\x00\x01\x00",
    b"\x00\x00\x00\x01",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\x1F",
    b"\x00\x00\x00\x20",
    b"\x00\x00\x00\x40",
    b"\x00\x00\x00\x80",
    b"\x78\x9C",
    b"\x78\x01",
    b"\x78\xDA",
    b"\x01\x00\x00\xFF\xFF",
    b"\x01\x00\x01\x00\x01\x00",
    b"\x00\x00\x00\x00\x00\x00",
];

#[cfg(feature = "aseprite")]
#[test]
fn aseprite_survives_dictionary_mutation() {
    let mut samples: Vec<Sample> = generated()
        .into_iter()
        .filter(|sample| sample.name.ends_with(".aseprite"))
        .collect();
    samples.extend(ase_files());
    assert!(samples.len() >= 25, "Aseprite 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, ASE_WORDS, &check);
}

/// Blender 的词汇：文件头的各个部分、块的类型、gzip 与 zstd 的魔数（含 zstd 的“跳过帧”）、
/// 块头里的长度与缩略图尺寸的边界值（小端）、版本号。
#[cfg(feature = "blend")]
const BLEND_WORDS: &[&[u8]] = &[
    b"BLENDER",
    b"BLENDER_v",
    b"BLENDER-v",
    b"BLENDER17-01v",
    b"_v",
    b"-v",
    b"V",
    b"v",
    b"17-01",
    b"17-02",
    b"REND",
    b"TEST",
    b"GLOB",
    b"DNA1",
    b"DATA",
    b"ENDB",
    b"249",
    b"250",
    b"293",
    b"0500",
    b"\x1F\x8B\x08",
    b"\x28\xB5\x2F\xFD",
    b"\x5E\x2A\x4D\x18",
    b"\x50\x2A\x4D\x18",
    b"\x00\x00\x00\x00",
    b"\x01\x00\x00\x00",
    b"\x08\x00\x00\x00",
    b"\x48\x00\x00\x00",
    b"\x80\x00\x00\x00",
    b"\x00\x10\x00\x00",
    b"\x01\x10\x00\x00",
    b"\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\x7F",
    b"\x00\x00\x00\x80",
    b"\x08\x00\x00\x04",
    b"\x08\x00\x00\x40",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\x00\x00\x00\x00\x00\x00\x00\x80",
];

#[cfg(feature = "blend")]
#[test]
fn blend_survives_dictionary_mutation() {
    let mut samples: Vec<Sample> = generated()
        .into_iter()
        .filter(|sample| sample.name.ends_with(".blend"))
        .collect();
    samples.extend(blend_files());
    assert!(samples.len() >= 12, "Blender 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, BLEND_WORDS, &check);
}

/// KTX 的词汇：两个魔数与字节序标记（两种写法）、键值对里的键与方向的写法、
/// OpenGL 与 Vulkan 的格式码（小端）、各种长度与偏移的边界值（32 位与 64 位）、超压缩方式与压缩流的魔数、描述符里的颜色模型；
/// 以及单个文件的 ASTC 与 PKM 的魔数、版本和块大小、格式编号（PKM 的字段是大端的）。
#[cfg(feature = "ktx")]
const KTX_WORDS: &[&[u8]] = &[
    b"\xABKTX 11\xBB\r\n\x1A\n",
    b"\xABKTX 20\xBB\r\n\x1A\n",
    b"\xABKTX ",
    b"\x13\xAB\xA1\x5C",
    b"\x13\xAB\xA1\x5C\x04\x04\x01",
    b"\x13\xAB\xA1\x5C\x0C\x0C\x01",
    b"\x13\xAB\xA1\x5C\x04\x04\x04",
    b"PKM 10",
    b"PKM 20",
    b"PKM 20\x00\x03",
    b"PKM 20\x00\x08",
    b"PKM 20\x00\x0B",
    b"PKM 20\x00\x0C",
    b"\x01\x02\x03\x04",
    b"\x04\x03\x02\x01",
    b"KTXorientation",
    b"KTXwriter",
    b"S=r,T=d",
    b"S=l,T=u",
    b"S=r,T=u,R=i",
    b"rd",
    b"ru",
    b"ld",
    b"lu",
    b"rdi",
    // OpenGL：UNSIGNED_BYTE、UNSIGNED_SHORT、FLOAT、HALF_FLOAT；RGB、RGBA；压缩的内部格式
    b"\x01\x14\x00\x00",
    b"\x03\x14\x00\x00",
    b"\x06\x14\x00\x00",
    b"\x0B\x14\x00\x00",
    b"\x07\x19\x00\x00",
    b"\x08\x19\x00\x00",
    b"\x78\x92\x00\x00",
    b"\x72\x92\x00\x00",
    b"\x8C\x8E\x00\x00",
    b"\x8E\x8E\x00\x00",
    b"\xB0\x93\x00\x00",
    b"\xBD\x93\x00\x00",
    b"\xC0\x93\x00\x00",
    b"\x00\x8C\x00\x00",
    // Vulkan：RGBA8、sRGB、半精度、E5B9G9R9、BC1、BC7、ETC2、EAC、ASTC 的头尾、HDR 的 ASTC
    b"\x25\x00\x00\x00",
    b"\x2B\x00\x00\x00",
    b"\x61\x00\x00\x00",
    b"\x7B\x00\x00\x00",
    b"\x83\x00\x00\x00",
    b"\x91\x00\x00\x00",
    b"\x97\x00\x00\x00",
    b"\x9B\x00\x00\x00",
    b"\x9D\x00\x00\x00",
    b"\xB8\x00\x00\x00",
    b"\xD0\xCB\x9B\x3B",
    b"\xF0\x9C\x9B\x3B",
    // 边界值：0、1、各种上限（单边 32768）、32 位与 64 位的最大值
    b"\x00\x00\x00\x00",
    b"\x01\x00\x00\x00",
    b"\x02\x00\x00\x00",
    b"\x03\x00\x00\x00",
    b"\x06\x00\x00\x00",
    b"\x00\x80\x00\x00",
    b"\x01\x80\x00\x00",
    b"\x00\x00\x01\x00",
    b"\xFF\xFF\xFF\x7F",
    b"\xFF\xFF\xFF\xFF",
    b"\x00\x00\x00\x80",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\x7F",
    b"\x00\x00\x00\x00\x00\x00\x00\x80",
    // 描述符：总长 28，以及 Basis 要的 44 与 60；Basis 的颜色模型（ETC1S、UASTC LDR、两种 HDR、XUASTC 的头尾）
    b"\x1C\x00\x00\x00",
    b"\x2C\x00\x00\x00",
    b"\x3C\x00\x00\x00",
    b"\xA3\x01\x02\x00",
    b"\xA6\x01\x02\x01",
    b"\xA7\x01\x02\x00",
    b"\xA8\x01\x02\x00",
    b"\xA9\x01\x02\x00",
    b"\xB6\x01\x02\x00",
    // .basis 的签名、版本与头长度（77），再加上头里的几个标志与类型：全局码本（8）、ETC1S（1）、视频（3）
    b"\x73\x42\x13\x00\x4D\x00",
    b"\x73\x42",
    b"\x13\x00\x4D\x00",
    b"\x08\x00",
    b"\x01\x00",
    b"\x03\x00\x00",
    // 压缩流：Zstandard 的魔数、zlib 的头
    b"\x28\xB5\x2F\xFD",
    b"\x78\x9C",
    b"\x78\x01",
    b"\x78\xDA",
];

#[cfg(feature = "ktx")]
#[test]
fn ktx_survives_dictionary_mutation() {
    let mut samples: Vec<Sample> = generated()
        .into_iter()
        .filter(|sample| is_texture_name(&sample.name))
        .collect();
    samples.extend(ktx_files());
    assert!(samples.len() >= 40, "KTX 样本太少：{}", samples.len());
    fuzz::campaign_with_words(&samples, 1, KTX_WORDS, &check);
}

/// DPX 与 Cineon 的词汇：两种字节序的魔数、Cineon 的魔数与版本串；
/// 各字段的值：像素类型（亮度、RGB、RGBA、ABGR，分平面的与 YCbCr 的）、位数（含不支持的）、传递特性、
/// 排列方式（两个字节，两种字节序）、压缩方式、通道数与交错方式；偏移、尺寸与行尾填充的边界值（四个字节，两种字节序）。
#[cfg(feature = "film")]
const FILM_WORDS: &[&[u8]] = &[
    b"SDPX",
    b"XPDS",
    b"\x80\x2A\x5F\xD7",
    b"V1.0",
    b"V2.0",
    b"V4.5",
    // 像素类型：亮度、RGB、RGBA、ABGR；分平面的红、YCbCr
    b"\x06",
    b"\x32",
    b"\x33",
    b"\x34",
    b"\x01",
    b"\x66",
    // 位数：8、10、12、16，以及不支持的 9、32、64（1 在上面）；也是 Cineon 的通道数 8
    b"\x08",
    b"\x0A",
    b"\x0C",
    b"\x10",
    b"\x09",
    b"\x20",
    b"\x40",
    // 传递特性：线性、对数（也是 Cineon 的通道数 3、16 位的左端对齐）
    b"\x02",
    b"\x03",
    // Cineon 的排列方式：16 位的右端对齐（4）、32 位字的左端、右端对齐（5、6）
    b"\x04",
    b"\x05",
    // 排列方式与压缩方式（两个字节）：紧密、填充 A、填充 B，RLE
    b"\x00\x00",
    b"\x00\x01",
    b"\x00\x02",
    b"\x01\x00",
    b"\x02\x00",
    b"\x00\x03",
    // 偏移与尺寸：2048、8192、1、65536，0，最大的有符号数与无符号数
    b"\x00\x00\x08\x00",
    b"\x00\x08\x00\x00",
    b"\x00\x00\x20\x00",
    b"\x00\x20\x00\x00",
    b"\x00\x00\x00\x01",
    b"\x01\x00\x00\x00",
    b"\x00\x01\x00\x00",
    b"\x00\x00\x01\x00",
    b"\x00\x00\x00\x00",
    b"\x7F\xFF\xFF\xFF",
    b"\xFF\xFF\xFF\x7F",
    b"\xFF\xFF\xFF\xFF",
    b"\x80\x00\x00\x00",
    b"\x00\x00\x00\x80",
];

#[cfg(feature = "film")]
#[test]
fn film_survives_dictionary_mutation() {
    let mut samples: Vec<Sample> = generated()
        .into_iter()
        .filter(|sample| sample.name.ends_with(".dpx") || sample.name.ends_with(".cin"))
        .collect();
    samples.extend(film_files());
    assert!(
        samples.len() >= 19,
        "DPX 与 Cineon 样本太少：{}",
        samples.len()
    );
    fuzz::campaign_with_words(&samples, 1, FILM_WORDS, &check);
}

/// 图元文件的模糊测试分两段：
/// - 交给系统之前的那一步（解压、认格式、筛）是纯数据处理，样本全量地跑，在本进程里做；
/// - 系统自己画的那一步（GDI+）放进子进程：系统的解析器遇到坏数据可能直接崩，崩在本进程里整个测试就没了。
///   每次要起一个进程，所以抽样地跑；要挖得深就设 `PIKNA_FUZZ_THIN=1`。
#[cfg(feature = "metafile")]
mod metafile_fuzz {
    use super::{fuzz, Sample};
    use crate::codec::metafile::samples;
    #[cfg(windows)]
    use crate::codec::{
        isolated::{self, Failure, Limits},
        metafile::JOB,
    };
    #[cfg(windows)]
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[cfg(windows)]
    use std::time::Duration;

    /// EMF、EMF+、WMF 与 gzip 的词汇：记录类型、标志与边界数、EMF+ 的记录与嵌着图元文件的图像头。
    const WORDS: &[&[u8]] = &[
        b" EMF",
        b"EMF+",
        b"GDIC",
        b"\x01\0\0\0",
        b"\x0E\0\0\0\x14\0\0\0",
        b"\x25\0\0\0",
        b"\x46\0\0\0",
        b"\x62\0\0\0",
        b"\x63\0\0\0",
        b"\x6A\0\0\0",
        b"\x70\0\0\0",
        b"\x08\x40",
        b"\x03\x40",
        b"\x04\x40",
        b"\x01\x40",
        b"\x1A\x40",
        b"\x02\x10\xC0\xDB\x02\0\0\0",
        b"\x01\x10\xC0\xDB\x02\0\0\0",
        b"\x02\x10\xC0\xDB",
        b"\x02\0\0\0",
        b"\0\0\0\0",
        b"\xFF\xFF\xFF\xFF",
        b"\xFF\xFF\xFF\x7F",
        b"\0\0\0\x80",
        b"\x08\0\0\0",
        b"\x0C\0\0\0",
        b"\xD7\xCD\xC6\x9A",
        b"\x01\0\x09\0\0\x03",
        b"\x0C\x02",
        b"\x0B\x02",
        b"\x26\x06",
        b"\x03\0\0\0\0\0",
        b"\x1F\x8B\x08\0",
    ];

    #[test]
    fn metafile_front_end_survives_dictionary_mutation() {
        let samples = samples::files();
        assert!(samples.len() >= 10, "图元文件样本太少：{}", samples.len());
        let check = |_: &Sample, data: &[u8]| samples::check_front_end(data);
        fuzz::campaign_with_words(&samples, 1, WORDS, &check);
    }

    /// 子进程崩了（系统的解析器出了岔子）不算测试失败：那正是把它放在子进程里的缘故，用户看到的只是一条错误。
    /// 但要让人知道，并把触发的数据留下，好回头看筛子还能怎么收紧。
    #[cfg(windows)]
    static CRASHES: AtomicUsize = AtomicUsize::new(0);

    #[cfg(windows)]
    fn check_in_child(sample: &Sample, data: &[u8]) -> Result<(), String> {
        // 前面的筛不过的，不用起进程
        samples::check_front_end(data)?;
        let limits = Limits {
            memory: 1 << 30,
            timeout: Duration::from_secs(10),
        };
        match isolated::run_with(JOB, 0, data, &limits) {
            Ok(rendered) => {
                let (w, h) = (rendered.width, rendered.height);
                if w == 0 || h == 0 || w.max(h) > 4096 || rendered.rgba.len() != w * h * 4 {
                    return Err(format!(
                        "画出来的尺寸 {w}×{h} 与像素数 {} 对不上",
                        rendered.rgba.len()
                    ));
                }
                if rendered.rgba.chunks_exact(4).any(|p| p[3] != 255) {
                    return Err("画出来的图有透明的像素".into());
                }
                Ok(())
            }
            Err(Failure::Failed(why)) => {
                if why.contains("意外结束") && CRASHES.fetch_add(1, Ordering::Relaxed) < 20 {
                    let path = std::env::temp_dir().join(format!(
                        "pikna-metafile-crash-{}.bin",
                        CRASHES.load(Ordering::Relaxed)
                    ));
                    let saved = std::fs::write(&path, data).is_ok();
                    eprintln!(
                        "图元文件：{}：渲染进程{why}{}",
                        sample.name,
                        if saved {
                            format!("；数据存在 {}", path.display())
                        } else {
                            String::new()
                        }
                    );
                }
                Ok(())
            }
            Err(Failure::NoHelper(why)) => Err(format!("没能拉起渲染进程：{why}")),
        }
    }

    #[cfg(windows)]
    #[test]
    fn metafile_drawing_in_a_child_process_survives_mutation() {
        let samples = samples::files();
        fuzz::campaign_with_words(&samples, 40, WORDS, &check_in_child);
        let crashes = CRASHES.load(Ordering::Relaxed);
        if crashes > 0 {
            eprintln!("图元文件：共有 {crashes} 份数据让渲染进程崩了（都被隔离住了）");
        }
    }
}
#[test]
fn generated_samples_are_valid_to_begin_with() {
    for sample in generated() {
        let decoded = decode_hint(&sample.data, fuzz::extension(&sample.name).as_deref());
        if sample.name.contains("fig-kiwi") {
            // 原始的 Figma 文件里没有预览图：样本是故意放进来的，要被好好拒绝
            assert!(decoded.is_err(), "{}：本该被拒绝", sample.name);
            continue;
        }
        let d = decoded.unwrap_or_else(|e| panic!("{}：{e:?}", sample.name));
        sane(&d).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        panel(&d.meta).unwrap_or_else(|why| panic!("{}：{why}", sample.name));
        match sample.name.as_str() {
            "apng.png" => assert_eq!(d.frames.len(), 3, "{}", sample.name),
            "icc-two-segments.jpg" => {
                assert_eq!(d.meta.icc.as_ref().map(Vec::len), Some(70_000));
            }
            "orientation-6.jpg" => assert!((d.frames[0].bmp.w, d.frames[0].bmp.h) != (0, 0)),
            "texts.png" => {
                assert!(d.meta.xmp.is_some(), "XMP");
                assert!(d.meta.notes.len() >= 3, "{:?}", d.meta.notes);
            }
            "xmp-iptc.jpg" => {
                assert!(d.meta.xmp.is_some(), "XMP");
                assert!(d.meta.iptc.is_some(), "IPTC");
            }
            name if name.starts_with("photo-") => {
                assert!(d.meta.exif.is_some(), "{name}: EXIF");
                assert!(d.meta.xmp.is_some(), "{name}: XMP");
                assert!(d.meta.iptc.is_some(), "{name}: IPTC");
            }
            name if name.starts_with("icc-") && name != "icc-two-segments.jpg" => {
                assert!(d.meta.icc.is_some(), "{name}: ICC");
                // 载入时要换成 sRGB：配置文件换算过，原来叫什么记着
                let loaded = super::into_srgb(d);
                assert!(loaded.meta.converted_from.is_some(), "{name}：没有换算");
            }
            name if name.starts_with("meta.") => {
                assert!(d.meta.exif.is_some(), "{name}: EXIF");
                assert!(d.meta.icc.is_some(), "{name}: ICC");
            }
            _ => {}
        }
    }
}

#[test]
fn the_checker_shrugs_off_garbage_but_rejects_inconsistent_pictures() {
    let garbage: [&[u8]; 4] = [&[], b"not an image at all", &[0xFF; 64], &[0; 64]];
    let plan = Plan::from_env();
    for data in garbage {
        for ext in ["bin", "png", "tga", "jpg", "tif"] {
            let sample = Sample::new(&format!("x.{ext}"), Vec::new());
            let outcome = fuzz::probe(&sample, data, &plan, &check).0;
            assert!(outcome.is_ok(), "{ext}: {outcome:?}");
        }
    }
    let frame = |bmp| super::Frame {
        bmp,
        delay: Duration::ZERO,
    };
    let picture = |bmp| Decoded::of(vec![frame(bmp)], "x", None);
    let good = Bitmap::from_argb(2, 2, vec![0; 4], true);
    assert!(sane(&picture(good)).is_ok());
    assert!(sane(&Decoded::of(Vec::new(), "x", None)).is_err());
    let short = Bitmap {
        w: 4,
        h: 4,
        px: vec![0; 3],
        opaque: true,
    };
    assert!(sane(&picture(short)).is_err());
    let empty = Bitmap {
        w: 0,
        h: 5,
        px: Vec::new(),
        opaque: true,
    };
    assert!(sane(&picture(empty)).is_err());
}

#[test]
#[ignore = "重现一份存下来的数据：用法见 fuzz.rs"]
fn replay() {
    fuzz::replay(&check);
}
