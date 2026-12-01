//! Basis Universal 的测试。
//!
//! `tests/fixtures/basis/` 里的文件是官方编码器（Basis Universal 2.10）从合成的图编出来的，
//! `reference-*.png` 是同一个版本的官方命令行工具 `-unpack` 转码出来的画面：这里转出的像素要与它们逐字节一致。
//! 另外把文件改坏、改头、换超压缩方式，看各种不合规或不支持的情形都有交代。
//! Khronos 自己的 BasisLZ 样本在 `real.rs`；编码器与各引擎做的更多真实文件在 `real_files`，要本地有，默认不跑。

use std::path::{Path, PathBuf};

use basisu::Codec;

use super::super::samples::{pairs_bytes, supercompressed};
use super::super::tests::{opened, patched, pixels, refused};
use super::super::{decode, is_ktx};
use super::*;
use crate::codec::fixture_tests::still;
use crate::codec::{self, png, Kind};
use crate::i18n::{with_lang, Lang};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/basis")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join(name)).unwrap_or_else(|e| panic!("读不了 {name}：{e}"))
}

fn reference(name: &str) -> Bitmap {
    let data = read(&format!("reference-{name}.png"));
    still(png::decode(&data).unwrap_or_else(|e| panic!("参考图 {name} 读不出来：{e:?}")))
}

fn u32_at(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn u64_at(data: &[u8], at: usize) -> usize {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize
}

/// 全部样本：（文件，参考图，格式名，应有的说明）。
const SAMPLES: [(&str, &str, &str, Option<&str>); 9] = [
    ("etc1s_rgb.ktx2", "etc1s_rgb", "KTX2", None),
    ("etc1s_rgba_mip.ktx2", "etc1s_rgba_mip", "KTX2", None),
    ("uastc_rgb_zstd.ktx2", "uastc_rgb_zstd", "KTX2", None),
    ("uastc_rgba_raw.ktx2", "uastc_rgba_raw", "KTX2", None),
    ("uastc_la.ktx2", "uastc_la", "KTX2", None),
    (
        "etc1s_cube.ktx2",
        "etc1s_cube",
        "KTX2",
        Some("立方体贴图，只显示第一个面"),
    ),
    (
        "uastc_array.ktx2",
        "uastc_array",
        "KTX2",
        Some("纹理数组，只显示第一张"),
    ),
    ("etc1s_alpha.basis", "etc1s_alpha", "Basis", None),
    ("uastc.basis", "uastc", "Basis", None),
];

/// 转码器只在 UASTC 的某一级超压缩时才会来要解压；读头用不着它。
fn no_inflate(_: Compression, _: &[u8], _: usize) -> Result<Vec<u8>, String> {
    Err("读头不该解压".into())
}

/// 在文件末尾接上一段键值对，并让头指过去（原来的那段留着不管）。
fn with_pairs(file: &[u8], pairs: &[(&str, &str)]) -> Vec<u8> {
    let block = pairs_bytes(pairs, false);
    let mut out = file.to_vec();
    let at = out.len() as u32;
    out[56..60].copy_from_slice(&at.to_le_bytes());
    out[60..64].copy_from_slice(&(block.len() as u32).to_le_bytes());
    out.extend(block);
    out
}

/// 一张图（`w` 宽，一行行排）翻过来的样子：`across` 左右，`down` 上下。
fn turned(px: &[u32], w: usize, across: bool, down: bool) -> Vec<u32> {
    let mut rows: Vec<Vec<u32>> = px.chunks(w).map(<[u32]>::to_vec).collect();
    if across {
        rows.iter_mut().for_each(|row| row.reverse());
    }
    if down {
        rows.reverse();
    }
    rows.concat()
}

// ───────────────────────────── 与官方转码器逐字节一致 ─────────────────────────────

#[test]
fn every_sample_comes_out_exactly_as_the_reference_transcoder_makes_it() {
    for (file, name, format, note) in SAMPLES {
        let decoded = opened(&read(file));
        assert_eq!(decoded.format, format, "{file}");
        assert_eq!(decoded.note.as_deref(), note, "{file}");
        let want = reference(name);
        let got = still(decoded);
        assert_eq!((got.w, got.h), (want.w, want.h), "{file}");
        assert_eq!(got.px, want.px, "{file}");
    }
}

#[test]
fn the_samples_cover_both_codecs_with_and_without_alpha() {
    // 防止样本被换成了别的：两种编码、有无透明度的四种组合都得有
    let mut seen = Vec::new();
    for (file, ..) in SAMPLES {
        let data = read(file);
        let texture = if file.ends_with(".basis") {
            Texture::from_basis(&data)
        } else {
            Texture::from_ktx2(&data, no_inflate)
        }
        .unwrap_or_else(|e| panic!("{file}：{e}"));
        seen.push((texture.codec(), texture.has_alpha()));
    }
    for want in [
        (Codec::Etc1s, false),
        (Codec::Etc1s, true),
        (Codec::Uastc, false),
        (Codec::Uastc, true),
    ] {
        assert!(seen.contains(&want), "{want:?}");
    }
}

#[test]
fn only_the_largest_level_is_shown() {
    // 带 mipmap 的样本（六级）：画面是第一级的大小
    let bmp = still(opened(&read("etc1s_rgba_mip.ktx2")));
    assert_eq!((bmp.w, bmp.h), (61, 37));
}

#[test]
fn zstandard_and_zlib_supercompression_give_the_same_picture_as_raw_uastc() {
    let raw = read("uastc_rgba_raw.ktx2");
    let want = pixels(&opened(&raw)).to_vec();
    assert_eq!(want, reference("uastc_rgba_raw").px);
    for (scheme, name) in [(2, "Zstandard"), (3, "zlib")] {
        let decoded = opened(&supercompressed(&raw, scheme));
        assert_eq!(decoded.format, "KTX2", "{name}");
        assert_eq!(decoded.note, None, "{name}");
        assert_eq!(pixels(&decoded), want, "{name}");
    }
}

#[test]
fn a_supercompressed_level_that_lies_about_its_length_is_refused() {
    let raw = read("uastc_rgba_raw.ktx2");
    for scheme in [2, 3] {
        let file = supercompressed(&raw, scheme);
        // 声明的解压后长度比这张图需要的（2560 字节）短
        let shorter = patched(file.clone(), 96, &2544u64.to_le_bytes());
        assert!(refused(&shorter).contains("短"), "{scheme}");
        // 没写解压后的长度
        let zero = patched(file.clone(), 96, &0u64.to_le_bytes());
        assert!(refused(&zero).contains("长度"), "{scheme}");
        // 压缩流只剩半截：解不出需要的字节
        let (at, half) = (u64_at(&file, 80), u64_at(&file, 88) / 2);
        let cut = patched(file[..at + half].to_vec(), 88, &(half as u64).to_le_bytes());
        assert!(!refused(&cut).is_empty(), "{scheme}");
        // 压缩的内容被改坏
        let mut garbled = file.clone();
        garbled[at..].fill(0xA5);
        assert!(!refused(&garbled).is_empty(), "{scheme}");
    }
}

// ───────────────────────────── KTX2 的标志与键值对 ─────────────────────────────

#[test]
fn the_premultiplied_flag_means_the_colors_already_include_the_alpha() {
    let file = read("uastc_rgba_raw.ktx2");
    let straight = Texture::from_ktx2(&file, no_inflate)
        .unwrap()
        .rgba(0, 0, 0)
        .unwrap();
    let (w, h) = (61, 37);
    // 描述符的基本块：块头占 8 字节，后面是颜色模型、色域、传递函数、标志，标志的最低位就是“已乘透明度”
    let flags_at = u32_at(&file, 48) + 15;
    assert_eq!(file[flags_at] & 1, 0);

    let plain = still(opened(&file));
    assert_eq!(plain.px, Bitmap::from_rgba8(w, h, &straight).px);
    let marked = patched(file.clone(), flags_at, &[file[flags_at] | 1]);
    let premul = still(opened(&marked));
    assert_eq!(premul.px, Bitmap::from_premul_rgba8(w, h, &straight).px);
    assert_ne!(premul.px, plain.px, "样本里要有半透明的像素");
}

#[test]
fn the_orientation_key_turns_the_picture_the_right_way_up() {
    let file = read("uastc_rgba_raw.ktx2");
    let level = still(opened(&file));
    // `rd`（右、下）是默认：数据的第一行就是画面最上面一行
    for (value, across, down) in [
        ("rd", false, false),
        ("ru", false, true),
        ("ld", true, false),
        ("lu", true, true),
    ] {
        let turned_file = with_pairs(&file, &[("KTXorientation", value)]);
        let got = still(opened(&turned_file));
        assert_eq!(got.px, turned(&level.px, level.w, across, down), "{value}");
    }
    // 没写朝向的，按“第一行在上面”
    let plain = with_pairs(&file, &[("KTXwriter", "x")]);
    assert_eq!(still(opened(&plain)).px, level.px);
}

// ───────────────────────────── 不支持的，要说出名字 ─────────────────────────────

#[test]
fn the_newer_variants_of_basis_universal_are_refused_by_name() {
    let file = read("uastc_rgb_zstd.ktx2");
    let model_at = u32_at(&file, 48) + 12;
    for (model, name) in [
        (167u8, "UASTC HDR 4x4"),
        (168, "UASTC HDR 6x6"),
        (169, "XUASTC"),
        (175, "XUASTC"),
        (182, "XUASTC"),
    ] {
        let why = refused(&patched(file.clone(), model_at, &[model]));
        assert!(
            why.starts_with("KTX: Basis Universal：") && why.contains(name),
            "{model}：{why}"
        );
        assert!(why.ends_with("暂不支持"), "{model}：{why}");
    }
    // 新版编码器给 XUASTC 与 UASTC HDR 6x6 用的超压缩方式（4 到 6）
    for scheme in 4u32..=6 {
        let why = refused(&patched(file.clone(), 44, &scheme.to_le_bytes()));
        assert!(
            why.contains("XUASTC") && why.ends_with("暂不支持"),
            "{scheme}：{why}"
        );
    }
    // 不认识的颜色模型：和别的“没说像素格式”的文件一样；不认识的超压缩方式；超压缩方式与压缩格式对不上
    let why = refused(&patched(file.clone(), model_at, &[100]));
    assert!(why.contains("vkFormat 为 0"), "{why}");
    let why = refused(&patched(file.clone(), 44, &9u32.to_le_bytes()));
    assert!(why.starts_with("KTX: ") && why.contains("超压缩"), "{why}");
    let why = refused(&patched(file, 44, &1u32.to_le_bytes()));
    assert!(why.contains("对不上"), "{why}");
}

#[test]
fn a_basis_file_that_needs_something_we_do_not_have_says_so() {
    let file = read("etc1s_alpha.basis");
    // 像素格式 2 起是 HDR、XUASTC 与 ASTC：不支持；不认识的格式：说不认识
    for format in [2u8, 3, 4] {
        let why = refused(&patched(file.clone(), 20, &[format]));
        assert!(
            why.starts_with("Basis: ") && why.ends_with("暂不支持"),
            "{format}：{why}"
        );
    }
    assert!(refused(&patched(file.clone(), 20, &[200])).contains("不认识"));
    // 标志位 8：引用全局码本（码本在别的文件里）
    let why = refused(&patched(file.clone(), 21, &[file[21] | 8]));
    assert!(
        why.contains("全局码本") && why.ends_with("暂不支持"),
        "{why}"
    );
}

#[test]
fn only_the_key_frames_of_a_basis_video_can_be_shown() {
    // `.basis` 头里的类型 3 是视频；每一片的标志里，位 1 说明这是关键帧（自己能画），没有的要靠上一帧
    let file = read("uastc.basis");
    let flags_at = u32_at(&file, 65) + 4;
    let video = patched(file.clone(), 23, &[3]);
    let key = patched(video.clone(), flags_at, &[file[flags_at] | 2]);
    assert_eq!(pixels(&opened(&key)), reference("uastc").px);
    let predicted = patched(video, flags_at, &[file[flags_at] & !2]);
    let why = refused(&predicted);
    assert!(
        why.starts_with("Basis: ") && why.contains("预测帧"),
        "{why}"
    );
    // 不说是视频的，这一位不看
    let still_image = patched(file.clone(), flags_at, &[file[flags_at] & !2]);
    assert_eq!(pixels(&opened(&still_image)), reference("uastc").px);
}

/// 转码器的话是汉字原文，由这一侧按界面语言查译文（见 `say`）。
#[test]
fn the_transcoders_reasons_are_given_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let file = read("uastc_rgb_zstd.ktx2");
        let model_at = u32_at(&file, 48) + 12;
        for (model, name) in [
            (167u8, "UASTC HDR 4x4 textures"),
            (168, "UASTC HDR 6x6 textures"),
            (169, "XUASTC textures"),
        ] {
            let why = refused(&patched(file.clone(), model_at, &[model]));
            assert_eq!(
                why,
                format!("KTX: Basis Universal: {name} (not supported yet)"),
                "{model}"
            );
        }
        let basis = read("etc1s_alpha.basis");
        assert_eq!(
            refused(&patched(basis.clone(), 20, &[2])),
            "Basis: .basis files with HDR, XUASTC or ASTC (not supported yet)"
        );
        assert_eq!(
            refused(&patched(basis.clone(), 20, &[200])),
            "Basis: unrecognized .basis pixel format"
        );
        assert_eq!(
            refused(&patched(basis.clone(), 21, &[basis[21] | 8])),
            "Basis: .basis files that use a global codebook (not supported yet)"
        );
        let video = read("uastc.basis");
        let flags_at = u32_at(&video, 65) + 4;
        let predicted = patched(
            patched(video.clone(), 23, &[3]),
            flags_at,
            &[video[flags_at] & !2],
        );
        assert_eq!(
            refused(&predicted),
            "Basis: predicted frames of video (not supported yet)"
        );
    });
}

// ───────────────────────────── 坏文件 ─────────────────────────────

#[test]
fn cutting_a_file_short_is_refused_not_drawn_wrong() {
    for (file, ..) in SAMPLES {
        // 立方体贴图与数组只显示第一张，后面的被截掉了也不碍事
        if file.contains("cube") || file.contains("array") {
            continue;
        }
        let data = read(file);
        for len in [0, 1, 11, 12, 40, 64, 77, 80, 100, 200] {
            assert!(decode(&data[..len]).is_err(), "{file} {len}");
        }
        for cut in [1, 2, 7, 100] {
            assert!(decode(&data[..data.len() - cut]).is_err(), "{file} -{cut}");
        }
    }
}

#[test]
fn a_damaged_etc1s_stream_is_refused() {
    let file = read("etc1s_rgb.ktx2");
    // 图像描述在全局数据里（20 字节的头之后）：颜色片的偏移与长度
    let sgd = u64_at(&file, 64);
    let desc = sgd + 20;
    // 长度只剩两个字节：码流不够画 192 块
    let short = patched(file.clone(), desc + 8, &2u32.to_le_bytes());
    assert!(!refused(&short).is_empty());
    // 偏移指到文件外面去
    let wild = patched(file.clone(), desc + 4, &u32::MAX.to_le_bytes());
    assert!(!refused(&wild).is_empty());
    // 端点数与选择子数都是 0：码本是空的
    let empty = patched(file.clone(), sgd, &0u32.to_le_bytes());
    assert!(!refused(&empty).is_empty());
    // 全局数据里各段的长度大得离谱
    for at in [sgd + 4, sgd + 8, sgd + 12] {
        let huge = patched(file.clone(), at, &u32::MAX.to_le_bytes());
        assert!(!refused(&huge).is_empty(), "@{at}");
    }
    // 全局数据的位置与长度指到文件外面去
    for at in [64, 72] {
        let wild = patched(file.clone(), at, &u64::MAX.to_le_bytes());
        assert!(!refused(&wild).is_empty(), "@{at}");
    }
}

#[test]
fn a_damaged_uastc_stream_is_refused() {
    let file = read("uastc_rgba_raw.ktx2");
    let level = u64_at(&file, 80);
    // 块开头几位是模式号，不是每个值都对应一种模式（0x45 就不是），这样的块画不出来
    let mut bad = file.clone();
    bad[level..level + 16].fill(0);
    bad[level] = 0x45;
    let why = refused(&bad);
    assert!(why.contains("损坏"), "{why}");
    // 级别的位置与长度改坏
    for at in [80, 88] {
        let wild = patched(file.clone(), at, &u64::MAX.to_le_bytes());
        assert!(!refused(&wild).is_empty(), "@{at}");
    }
}

#[test]
fn a_header_that_contradicts_itself_is_refused() {
    let file = read("etc1s_rgb.ktx2");
    for (at, value, why) in [
        (16usize, 4u32, "typeSize"),
        (28, 4, "二维"),
        (36, 3, "面"),
        (40, 0, "级数"),
        (40, 40, "级数"),
    ] {
        let got = refused(&patched(file.clone(), at, &value.to_le_bytes()));
        assert!(got.contains(why), "@{at}：{got}");
    }
    // 立方体的面不是正方形
    let cube = patched(read("etc1s_cube.ktx2"), 24, &8u32.to_le_bytes());
    let got = refused(&cube);
    assert!(got.contains("正方形"), "{got}");
    // 描述符的位置与长度对不上
    for (at, value) in [(52usize, 12u32), (48, u32::MAX)] {
        assert!(!refused(&patched(file.clone(), at, &value.to_le_bytes())).is_empty());
    }
    // 传递函数既不是线性也不是 sRGB
    let transfer = u32_at(&file, 48) + 14;
    let got = refused(&patched(file, transfer, &[200]));
    assert!(got.contains("传递函数"), "{got}");
}

#[test]
fn absurd_sizes_are_refused_before_anything_is_allocated() {
    let file = read("uastc_rgba_raw.ktx2");
    for (w, h) in [(0u32, 4u32), (1 << 20, 4), (4, 1 << 20), (30_000, 30_000)] {
        let wide = patched(file.clone(), 20, &w.to_le_bytes());
        let wide = patched(wide, 24, &h.to_le_bytes());
        assert!(!refused(&wide).is_empty(), "{w}×{h}");
    }
    let basis = read("uastc.basis");
    assert!(!refused(&patched(basis, 8, &u32::MAX.to_le_bytes())).is_empty());
}

// ───────────────────────────── 认出来 ─────────────────────────────

#[test]
fn basis_files_are_recognized_by_content_and_opened_through_the_front_door() {
    for (file, name, format, _) in SAMPLES {
        let data = read(file);
        assert!(is_ktx(&data), "{file}");
        let ext = file.rsplit('.').next();
        for ext in [None, ext, Some("png")] {
            assert_eq!(codec::sniff(&data, ext), Some(Kind::Ktx), "{file} {ext:?}");
        }
        let decoded = codec::load_bytes(&data, file).unwrap();
        assert_eq!(decoded.format, format, "{file}");
        assert_eq!(still(decoded).px, reference(name).px, "{file}");
    }
    assert!(codec::is_image_ext("basis") && codec::is_image_ext("BASIS"));
    // 同名的别的文件（量子化学的基组文件是文本）认不出来，也不会被当成别的
    let text = b"BASIS \"ao basis\" PRINT\n#BASIS SET: (4s,1p) -> [2s,1p]\nH    S\n";
    assert!(!is_ktx(text));
    assert_eq!(codec::sniff(text, Some("basis")), None);
    assert!(codec::load_bytes(text, "h2.basis").is_err());
    // 签名对、版本或头长度不对：不是 .basis
    let file = read("uastc.basis");
    assert!(!is_ktx(&patched(file.clone(), 2, &[0x14, 0])));
    assert!(!is_ktx(&patched(file, 4, &[76, 0])));
}

// ───────────────────────────── 真实文件（要本地有） ─────────────────────────────

/// 环境变量 `PIKNA_BASIS_DIR` 指向一个目录，里面是编码器或别的工具做的 `.basis` 与 `.ktx2` 文件时才跑：
/// 每个文件要么打开、要么说清楚为什么打不开，不能崩，也不能给出尺寸不对的图。
#[test]
#[ignore = "要本地有真实的 Basis 文件，用 PIKNA_BASIS_DIR 指过去"]
fn real_files() {
    let Some(dir) = std::env::var_os("PIKNA_BASIS_DIR") else {
        panic!("先设置环境变量 PIKNA_BASIS_DIR");
    };
    let (mut opened_count, mut refused_count) = (0, 0);
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(ext, "basis" | "ktx2") {
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        match decode(&data) {
            Ok(decoded) => {
                opened_count += 1;
                let bmp = &decoded.frames[0].bmp;
                assert_eq!(bmp.px.len(), bmp.w * bmp.h, "{}", path.display());
            }
            Err(Error::Failed(why)) => {
                refused_count += 1;
                println!("{}：{why}", path.display());
            }
            Err(Error::Unrecognized) => panic!("{} 没认出来", path.display()),
        }
    }
    println!("打开 {opened_count} 个，拒绝 {refused_count} 个");
    assert!(opened_count > 0);
}
