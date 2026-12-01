//! 与 Aseprite 对照：Aseprite 自己把文件里的画面导出成 PNG，我们的合成要与它逐像素吻合
//! （一个差别都不许有；完全透明的像素，颜色不算）。
//!
//! 参考数据来自 asefile 项目的测试数据（MIT，许可证在 `tests/fixtures/aseprite/LICENSE-asefile.txt`）：
//! 它的作者用真正的 Aseprite 做了这些文件，并导出了 Aseprite 眼里的画面。我们不需要 Aseprite 在场，
//! 随仓库提交的是其中有代表性的一部分。
//!
//! 参考有两类：
//! - `tests/fixtures/aseprite/` 里的 `.aseprite` 与 `<名字>.f<帧号>.png`（Aseprite 导出的那一帧）：
//!   各种色深、调色板、图层与标签、链接的图元、透明度、图块图层；
//! - `blend.refs`：十九种混合模式盖在两层随机噪点上的结果（挑出几百个有代表性的像素）。
//!
//! 添加新的参考：设 `PIKNA_ASE_COMPARE` 为 asefile 的 `tests/data` 目录，运行被忽略的 `compare_directory`
//! 看每张 PNG 对得上哪一帧；把文件与 PNG 拷进 `tests/fixtures/aseprite/`、PNG 改名成 `<名字>.f<帧号>.png`。
//! 重新生成混合参考包：再设 `PIKNA_ASE_PACK` 为输出文件，运行 `pack_blend_references`。

use std::io::Cursor;
use std::path::{Path, PathBuf};

use pikna_raster::Bitmap;

use super::blend::{Mode, Rgba};
use super::file::{self, Content};
use super::render::Renderer;
use super::samples::{Ase, Chunk};
use crate::codec::fixture_tests::still;
use crate::codec::{decode_hint, png};
use crate::i18n::{tr, tr_fmt};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/aseprite")
}

/// 一个像素拆成预乘后的 [r, g, b, a]。
fn channels(p: u32) -> [u8; 4] {
    [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]
}

/// 两张图差几个像素（预乘后逐位比），以及第一个不同的位置；尺寸不同就是错误。
fn differences(ours: &Bitmap, theirs: &Bitmap) -> Result<(usize, (usize, usize)), String> {
    if (ours.w, ours.h) != (theirs.w, theirs.h) {
        return Err(tr_fmt!(
            "尺寸 {}×{} 与 Aseprite 的 {}×{} 不同",
            ours.w,
            ours.h,
            theirs.w,
            theirs.h
        ));
    }
    let (mut count, mut first) = (0, None);
    for (i, (a, b)) in ours.px.iter().zip(&theirs.px).enumerate() {
        if a != b {
            count += 1;
            first.get_or_insert((i % ours.w, i / ours.w));
        }
    }
    Ok((count, first.unwrap_or((0, 0))))
}

fn at(bmp: &Bitmap, (x, y): (usize, usize)) -> [u8; 4] {
    channels(bmp.px[y * bmp.w + x])
}

// ───────────────────────────── 真实文件 ─────────────────────────────

/// 一份文件与 Aseprite 导出的几帧：（帧号，PNG）。
struct Real {
    name: String,
    data: Vec<u8>,
    frames: Vec<(usize, Vec<u8>)>,
}

/// `tests/fixtures/aseprite/` 里每个 `.aseprite`，连同它的 `<名字>.f<帧号>.png`，按名字排好。
fn committed() -> Vec<Real> {
    let dir = fixtures_dir();
    let paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("缺 tests/fixtures/aseprite")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    let mut out = Vec::new();
    for path in paths
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "aseprite"))
    {
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let mut frames = Vec::new();
        for other in &paths {
            let name = other.file_name().unwrap().to_string_lossy();
            let frame = name
                .strip_prefix(&format!("{stem}.f"))
                .and_then(|rest| rest.strip_suffix(".png"))
                .and_then(|number| number.parse::<usize>().ok());
            if let Some(frame) = frame {
                frames.push((frame, std::fs::read(other).unwrap()));
            }
        }
        frames.sort();
        out.push(Real {
            name: stem,
            data: std::fs::read(path).unwrap(),
            frames,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[test]
fn matches_aseprite_on_real_files() {
    let files = committed();
    let compared: usize = files.iter().map(|f| f.frames.len()).sum();
    assert!(compared >= 20, "参考图少得不对劲：{compared}");
    let mut failures = Vec::new();
    for Real { name, data, frames } in &files {
        let decoded =
            decode_hint(data, Some("aseprite")).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        for (frame, reference) in frames {
            let theirs = still(png::decode(reference).expect("参考图读不出来"));
            let Some(ours) = decoded.frames.get(*frame) else {
                failures.push(format!("{name}：只有 {} 帧", decoded.frames.len()));
                continue;
            };
            match differences(&ours.bmp, &theirs) {
                Ok((0, _)) => {}
                Ok((count, first)) => failures.push(format!(
                    "{name} 第 {frame} 帧：{count} 个像素不同，第一个在 {first:?}：我们 {:?}，Aseprite {:?}",
                    at(&ours.bmp, first),
                    at(&theirs, first),
                )),
                Err(why) => failures.push(format!("{name} 第 {frame} 帧：{why}")),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 同一份文件的其余帧、没有参考图的文件，至少都要读得出来，并且帧数与 Aseprite 的一致。
#[test]
fn the_other_real_files_decode_too() {
    let files = committed();
    assert!(files.len() >= 20, "文件少得不对劲：{}", files.len());
    for Real { name, data, frames } in &files {
        let decoded =
            decode_hint(data, Some("aseprite")).unwrap_or_else(|e| panic!("{name}：{e:?}"));
        assert_eq!(decoded.format, "Aseprite", "{name}");
        let wanted = frames.iter().map(|(frame, _)| frame + 1).max().unwrap_or(1);
        assert!(decoded.frames.len() >= wanted, "{name}");
        assert_eq!(decoded.note, None, "{name}");
    }
}

/// `<名字>.png` 与 `<名字>_<数字>.png`：asefile 给每个文件导出的参考图是这么起名的。
fn exports_of(dir: &Path, stem: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.strip_suffix(".png").is_some_and(|base| {
                base == stem
                    || base.strip_prefix(&format!("{stem}_")).is_some_and(|tail| {
                        !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())
                    })
            })
        })
        .collect();
    out.sort();
    out
}

#[test]
#[ignore = "调试用：对照一个目录里的 .aseprite 与 Aseprite 导出的 .png（PIKNA_ASE_COMPARE）"]
fn compare_directory() {
    let dir =
        PathBuf::from(std::env::var_os("PIKNA_ASE_COMPARE").expect("要设置 PIKNA_ASE_COMPARE"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|e| e == "aseprite" || e == "ase"))
        .collect();
    files.sort();
    let mut mismatches = 0;
    for path in &files {
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let decoded = match decode_hint(&std::fs::read(path).unwrap(), Some("aseprite")) {
            Ok(decoded) => decoded,
            Err(e) => {
                eprintln!("{stem:44} 解码失败 {e:?}");
                mismatches += 1;
                continue;
            }
        };
        let exports = exports_of(&dir, &stem);
        if exports.is_empty() {
            eprintln!("{stem:44} {} 帧，没有参考图", decoded.frames.len());
        }
        for export in exports {
            let name = export.file_name().unwrap().to_string_lossy().to_string();
            let theirs = still(png::decode(&std::fs::read(&export).unwrap()).unwrap());
            // 完全一样的第几帧；没有的话，差得最少的那帧
            let mut best: Option<(usize, usize)> = None;
            for (frame, ours) in decoded.frames.iter().enumerate() {
                if let Ok((count, _)) = differences(&ours.bmp, &theirs) {
                    if best.is_none_or(|(least, _)| count < least) {
                        best = Some((count, frame));
                    }
                }
            }
            let line = match best {
                Some((0, frame)) => format!("一致，第 {frame} 帧"),
                Some((count, frame)) => {
                    mismatches += 1;
                    format!("不一致：最接近第 {frame} 帧，仍有 {count} 个像素不同")
                }
                None => {
                    mismatches += 1;
                    "尺寸与所有帧都不同".to_string()
                }
            };
            eprintln!("{name:44} {line}（共 {} 帧）", decoded.frames.len());
        }
    }
    eprintln!("{} 个文件，{mismatches} 处不符", files.len());
}

// ───────────────────────────── 十九种混合模式 ─────────────────────────────

/// 混合模式的名字，次序同文件里的编号（0 到 18）；asefile 的文件叫 `blend_<名字>.aseprite`。
const BLEND_NAMES: [&str; 19] = [
    "normal",
    "multiply",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "colordodge",
    "colorburn",
    "hardlight",
    "softlight",
    "difference",
    "exclusion",
    "hue",
    "saturation",
    "color",
    "luminosity",
    "addition",
    "subtract",
    "divide",
];

/// 混合参考包：魔数 `PBR1`、像素数（u16，小端）、模式数（u8），然后是每个像素的
/// 底层与上层的颜色（不预乘的 RGBA，各四字节），最后是各模式的结果，每个模式一串，次序同编号。
const BLEND_REFERENCES: &str = "tests/fixtures/aseprite/blend.refs";
const BLEND_MAGIC: &[u8; 4] = b"PBR1";

struct BlendReferences {
    backdrop: Vec<Rgba>,
    source: Vec<Rgba>,
    /// `results[模式编号][像素]`；完全透明的像素记成全零，颜色不算。
    results: Vec<Vec<Rgba>>,
}

fn pack_blend(refs: &BlendReferences) -> Vec<u8> {
    let mut out = BLEND_MAGIC.to_vec();
    out.extend(
        u16::try_from(refs.backdrop.len())
            .expect("像素太多")
            .to_le_bytes(),
    );
    out.push(u8::try_from(refs.results.len()).expect("模式太多"));
    for pixel in refs.backdrop.iter().zip(&refs.source) {
        out.extend(pixel.0);
        out.extend(pixel.1);
    }
    for mode in &refs.results {
        out.extend(mode.iter().flatten());
    }
    out
}

fn unpack_blend(data: &[u8]) -> Result<BlendReferences, String> {
    if data.len() < 7 || &data[..4] != BLEND_MAGIC {
        return Err(tr("魔数不对").into());
    }
    let count = usize::from(u16::from_le_bytes([data[4], data[5]]));
    let modes = usize::from(data[6]);
    let pixels = |from: usize, n: usize| -> Result<Vec<Rgba>, String> {
        let bytes = data.get(from..from + n * 4).ok_or(tr("参考包被截断了"))?;
        Ok(bytes.as_chunks::<4>().0.to_vec())
    };
    let inputs = data.get(7..7 + count * 8).ok_or(tr("参考包被截断了"))?;
    let (mut backdrop, mut source) = (Vec::new(), Vec::new());
    for pair in inputs.chunks_exact(8) {
        backdrop.push([pair[0], pair[1], pair[2], pair[3]]);
        source.push([pair[4], pair[5], pair[6], pair[7]]);
    }
    let mut results = Vec::new();
    for mode in 0..modes {
        results.push(pixels(7 + count * 8 + mode * count * 4, count)?);
    }
    Ok(BlendReferences {
        backdrop,
        source,
        results,
    })
}

/// 一排像素：底层与上层各一块图元，上层用编号为 `mode` 的混合模式，按我们的解码流程合成。
fn blend_row(mode: u16, backdrop: &[Rgba], source: &[Rgba]) -> Vec<Rgba> {
    let width = u16::try_from(backdrop.len()).expect("像素太多");
    let bytes = |pixels: &[Rgba]| pixels.iter().flatten().copied().collect::<Vec<u8>>();
    let file = Ase::new(width, 1, 32)
        .frame(
            100,
            vec![
                Chunk::layer(3, 0, 0, 0, 255, tr("底"), None),
                Chunk::layer(3, 0, 0, mode, 255, tr("上"), None),
                Chunk::cel(0, 0, 0, 255, 0, (width, 1), &bytes(backdrop), true),
                Chunk::cel(1, 0, 0, 255, 0, (width, 1), &bytes(source), true),
            ],
        )
        .write();
    let sprite = file::parse(&file).expect("样本读不出来");
    Renderer::new(&sprite).frame(0).expect("样本合成不出来")
}

/// 完全透明的像素颜色不算：都记成全零再比。
fn visible(pixel: Rgba) -> Rgba {
    if pixel[3] == 0 {
        [0; 4]
    } else {
        pixel
    }
}

#[test]
fn matches_aseprite_on_every_blend_mode() {
    let data = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(BLEND_REFERENCES))
        .expect("缺 Aseprite 的混合参考包");
    let refs = unpack_blend(&data).expect("混合参考包读不出来");
    assert_eq!(refs.results.len(), BLEND_NAMES.len());
    assert!(refs.backdrop.len() >= 500, "像素少得不对劲");
    let mut failures = Vec::new();
    for (id, (name, theirs)) in BLEND_NAMES.iter().zip(&refs.results).enumerate() {
        let ours = blend_row(id as u16, &refs.backdrop, &refs.source);
        let wrong: Vec<usize> = (0..theirs.len())
            .filter(|&i| visible(ours[i]) != visible(theirs[i]))
            .collect();
        if let Some(&i) = wrong.first() {
            failures.push(format!(
                "{name}：{} 个像素不同，第一个：底 {:?} 上 {:?}，我们 {:?}，Aseprite {:?}",
                wrong.len(),
                refs.backdrop[i],
                refs.source[i],
                ours[i],
                theirs[i],
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 参考包里的模式编号与名字、`Mode` 的对应没有错位。
#[test]
fn the_blend_names_follow_the_file_ids() {
    for id in 0..BLEND_NAMES.len() {
        assert!(Mode::from_id(id as u16).is_some(), "{id}");
    }
    assert!(Mode::from_id(BLEND_NAMES.len() as u16).is_none());
}

/// 读 asefile 的 PNG：不预乘的 RGBA，8 位。
fn straight_rgba(data: &[u8]) -> (usize, usize, Vec<Rgba>) {
    let mut decoder = ::png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(::png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("参考图读不出来");
    let mut buf = vec![0; reader.output_buffer_size().expect("参考图太大")];
    let info = reader.next_frame(&mut buf).expect("参考图读不出来");
    assert_eq!(info.color_type, ::png::ColorType::Rgba);
    assert_eq!(info.bit_depth, ::png::BitDepth::Eight);
    let pixels = buf[..info.buffer_size()].as_chunks::<4>().0.to_vec();
    (info.width as usize, info.height as usize, pixels)
}

/// 一个文件里第 `layer` 个图元的像素（不预乘的 RGBA）。
fn layer_pixels(sprite: &file::Sprite, layer: usize) -> Vec<Rgba> {
    match &sprite.frames[0].cels[layer].content {
        Content::Image(image) => image.data.as_chunks::<4>().0.to_vec(),
        _ => panic!("不是位图图元"),
    }
}

/// 取哪些像素：各种端点（任一层完全透明或完全不透明）、颜色里有两个分量相等的（色相与饱和度挑最小、
/// 最大分量的写法在这种像素上最容易露馅），再每隔一段取一个。
fn sample_indices(backdrop: &[Rgba], source: &[Rgba]) -> Vec<usize> {
    let tie = |p: &Rgba| p[0] == p[1] || p[1] == p[2] || p[0] == p[2];
    // 每一类最多取几个
    let mut left = [24usize, 24, 24, 24, 48, 48];
    let mut chosen = Vec::new();
    for (i, (back, src)) in backdrop.iter().zip(source).enumerate() {
        let kinds = [
            back[3] == 0,
            back[3] == 255,
            src[3] == 0,
            src[3] == 255,
            tie(back),
            tie(src),
        ];
        let mut picked = i % 128 == 0;
        for (kind, quota) in kinds.iter().zip(left.iter_mut()) {
            if *kind && *quota > 0 {
                *quota -= 1;
                picked = true;
            }
        }
        if picked {
            chosen.push(i);
        }
    }
    chosen
}

#[test]
#[ignore = "只在重新生成混合参考包时运行：PIKNA_ASE_COMPARE 是 asefile 的 tests/data 目录，PIKNA_ASE_PACK 是输出的文件"]
fn pack_blend_references() {
    let dir =
        PathBuf::from(std::env::var_os("PIKNA_ASE_COMPARE").expect("要设置 PIKNA_ASE_COMPARE"));
    let out = PathBuf::from(std::env::var_os("PIKNA_ASE_PACK").expect("要设置 PIKNA_ASE_PACK"));
    let (mut backdrop, mut source, mut exported) = (Vec::new(), Vec::new(), Vec::new());
    for (id, name) in BLEND_NAMES.iter().enumerate() {
        let data = std::fs::read(dir.join(format!("blend_{name}.aseprite")))
            .unwrap_or_else(|_| panic!("缺 blend_{name}.aseprite"));
        let sprite = file::parse(&data).unwrap();
        assert_eq!(
            sprite.layers[1].mode,
            Mode::from_id(id as u16).unwrap(),
            "{name}"
        );
        // 十九个文件里两层噪点是同一份，只有上层的混合模式不同
        let (low, high) = (layer_pixels(&sprite, 0), layer_pixels(&sprite, 1));
        if id == 0 {
            (backdrop, source) = (low, high);
        } else {
            assert!(low == backdrop && high == source, "{name} 的噪点不一样");
        }
        let png = std::fs::read(dir.join(format!("blend_{name}.png"))).unwrap();
        let (w, h, pixels) = straight_rgba(&png);
        assert_eq!((w, h), (sprite.w, sprite.h), "{name}");
        // 先让我们自己的合成与整张图对一遍，再打包：包里只有其中一部分
        let ours = Renderer::new(&sprite).frame(0).unwrap();
        let wrong = (0..pixels.len()).filter(|&i| visible(ours[i]) != visible(pixels[i]));
        assert_eq!(wrong.count(), 0, "{name}");
        exported.push(pixels);
    }
    let picked = sample_indices(&backdrop, &source);
    let refs = BlendReferences {
        backdrop: picked.iter().map(|&i| backdrop[i]).collect(),
        source: picked.iter().map(|&i| source[i]).collect(),
        results: exported
            .iter()
            .map(|pixels| picked.iter().map(|&i| visible(pixels[i])).collect())
            .collect(),
    };
    let data = pack_blend(&refs);
    std::fs::write(&out, &data).unwrap();
    eprintln!(
        "{} 个像素，{} 种模式，{} 字节，写到 {}",
        refs.backdrop.len(),
        refs.results.len(),
        data.len(),
        out.display()
    );
}
