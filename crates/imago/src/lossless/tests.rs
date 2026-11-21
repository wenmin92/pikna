//! 无损 JPEG 的整体测试：拿各种写法的真实 JPEG（`tests/lossless/`，Pillow/libjpeg 生成）
//! 把读、写、变换整条路径走一遍，再跟“先解码成像素、再在像素上变换”的结果对照。

use imago_raster::Bitmap;

use super::write::{self, Layout};
use super::{needs_normalizing, normalize, parse, plan, transform, Jpeg, Orient, Trim};
use crate::codec::jpeg::decode_unrotated;

macro_rules! fixture {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../../tests/lossless/", $name, ".jpg")),
        )
    };
}

/// 各种写法的 JPEG：基线与渐进式，4:4:4、4:2:2、4:2:0，灰度，重启标记，CMYK。
const FIXTURES: &[(&str, &[u8])] = &[
    fixture!("b444-61x45"),
    fixture!("b420-61x45"),
    fixture!("b422-61x45"),
    fixture!("b411-61x45"),
    fixture!("b420-48x32"),
    fixture!("b420-17x9"),
    fixture!("p420-61x45"),
    fixture!("p444-61x45"),
    fixture!("g-61x45"),
    fixture!("gp-61x45"),
    fixture!("r420-61x45"),
    fixture!("rp420-61x45"),
    fixture!("c-61x45"),
    fixture!("exif6-61x45"),
];

/// 能用 zune-jpeg 解成像素的（CMYK 不行，只能比系数）。
fn decodable() -> impl Iterator<Item = &'static (&'static str, &'static [u8])> {
    FIXTURES.iter().filter(|(name, _)| !name.starts_with("c-"))
}

fn fixture_named(name: &str) -> &'static [u8] {
    FIXTURES.iter().find(|(n, _)| *n == name).expect(name).1
}

fn pixels(data: &[u8]) -> Bitmap {
    decode_unrotated(data).expect("zune 能解").bmp
}

fn all() -> impl Iterator<Item = Orient> {
    (1..=8).map(Orient::from_exif)
}

/// 两张图每个通道差多少：（最大差，平均差）。
fn difference(a: &Bitmap, b: &Bitmap) -> (u32, f64) {
    assert_eq!((a.w, a.h), (b.w, b.h), "尺寸不同");
    let mut max = 0;
    let mut sum = 0u64;
    for (x, y) in a.px.iter().zip(&b.px) {
        for shift in [0, 8, 16, 24] {
            let d = ((x >> shift) & 255).abs_diff((y >> shift) & 255);
            max = max.max(d);
            sum += u64::from(d);
        }
    }
    (max, sum as f64 / (a.px.len() * 4) as f64)
}

/// 两份系数级内容是不是同一张图（量化表按分量比，因为编号可能变）。
fn assert_same_picture(what: &str, a: &Jpeg, b: &Jpeg) {
    assert_eq!((a.width, a.height), (b.width, b.height), "{what}: 尺寸");
    assert_eq!(a.components.len(), b.components.len(), "{what}: 分量数");
    for (i, (x, y)) in a.components.iter().zip(&b.components).enumerate() {
        assert_eq!((x.id, x.h, x.v), (y.id, y.h, y.v), "{what}: 分量 {i}");
        assert_eq!(
            a.quant[x.quant], b.quant[y.quant],
            "{what}: 分量 {i} 的量化表"
        );
    }
    assert_eq!(a.planes, b.planes, "{what}: 系数");
}

#[test]
fn every_fixture_is_read_and_written_back_with_identical_coefficients() {
    for (name, data) in FIXTURES {
        let a = parse::read(data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let out = write::write(&a, Layout::Interleaved).unwrap();
        let b = parse::read(&out).unwrap_or_else(|e| panic!("{name} 写出的文件读不回来: {e}"));
        assert_same_picture(name, &a, &b);
        // 输出是确定的：再写一遍字节都一样
        assert_eq!(
            write::write(&b, Layout::Interleaved).unwrap(),
            out,
            "{name}"
        );
    }
}

#[test]
fn rewriting_does_not_change_a_single_decoded_pixel() {
    for (name, data) in decodable() {
        let out = normalize(data).unwrap();
        let (before, after) = (pixels(data), pixels(&out));
        assert_eq!(before.px, after.px, "{name}");
    }
}

#[test]
fn optimized_tables_never_make_a_file_much_bigger() {
    for (name, data) in FIXTURES {
        let out = normalize(data).unwrap();
        // 小文件里表本身占的比重大，放宽一点；真实照片上是稳定变小的
        assert!(
            out.len() <= data.len() + data.len() / 5 + 64,
            "{name}: {} → {}",
            data.len(),
            out.len()
        );
    }
}

#[test]
fn files_come_out_as_baseline_with_one_interleaved_scan() {
    for (name, data) in FIXTURES {
        let out = normalize(data).unwrap();
        let header = parse::header(&out).unwrap();
        assert!(!header.progressive, "{name}");
        assert_eq!(header.first_scan, Some(header.components.len()), "{name}");
        assert!(!needs_normalizing(&out), "{name}");
    }
}

#[test]
fn non_interleaved_files_are_read_correctly_and_repaired() {
    for name in [
        "b420-61x45",
        "b422-61x45",
        "b444-61x45",
        "g-61x45",
        "p420-61x45",
    ] {
        let original = parse::read(fixture_named(name)).unwrap();
        let split = write::write(&original, Layout::PerComponent).unwrap();
        let again = parse::read(&split).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_same_picture(name, &original, &again);
        let subsampled = original.components.iter().any(|c| c.h > 1 || c.v > 1);
        assert_eq!(needs_normalizing(&split), subsampled, "{name}");
        // 整理之后，解出来的像素和原来的一样
        let fixed = normalize(&split).unwrap();
        assert_eq!(pixels(&fixed).px, pixels(fixture_named(name)).px, "{name}");
    }
    assert!(!needs_normalizing(fixture_named("b420-61x45")));
    assert!(!needs_normalizing(fixture_named("p420-61x45")));
    assert!(!needs_normalizing(b"not a jpeg"));
}

#[test]
fn the_ordinary_decoder_copes_with_non_interleaved_subsampled_files() {
    // 每个分量一个扫描的 4:2:0 基线文件（有的编码器就这样写）：解出来要和标准写法的一样
    for name in ["b420-61x45", "b422-61x45"] {
        let original = fixture_named(name);
        let split = write::write(&parse::read(original).unwrap(), Layout::PerComponent).unwrap();
        assert!(needs_normalizing(&split), "{name}");
        assert_eq!(pixels(&split).px, pixels(original).px, "{name}");
    }
}
/// 只有这张图小到做不了某些变换（比一个 MCU 还小）。
const TINY: &str = "b420-17x9";

#[test]
fn every_transform_matches_what_the_pixels_say() {
    for (name, data) in decodable() {
        for t in all() {
            let Ok(out) = transform(data, t) else {
                assert_eq!(*name, TINY, "{t:?}");
                continue;
            };
            let p = plan(data, t).unwrap();
            assert_eq!(
                (out.width, out.height, out.trimmed),
                (p.width, p.height, p.trimmed),
                "{name} {t:?}: 事先算的尺寸要与结果一致"
            );
            let got = pixels(&out.data);
            assert_eq!((got.w, got.h), (out.width, out.height), "{name} {t:?}");
            // 期望：把结果变回来（得到切好边的原图），在像素上做一遍同样的变换。
            // 不直接拿原图比：色度子采样的图在切口处的上采样结果本来就和原图不同。
            let upright = transform(&out.data, t.inverse()).unwrap();
            assert!(upright.trimmed.is_none(), "{name} {t:?}");
            let want = pixels(&upright.data).transformed(t.exif());
            let (max, mean) = difference(&got, &want);
            // 只有 IDCT 取整与色度上采样的细微差别；真有错的话差距是几十上百
            let subsampled = parse::header(data)
                .unwrap()
                .components
                .iter()
                .any(|c| c.h > 1 || c.v > 1);
            let (max_ok, mean_ok) = if subsampled { (4, 0.3) } else { (2, 0.05) };
            assert!(
                max <= max_ok && mean <= mean_ok,
                "{name} {t:?}: 最大差 {max}，平均差 {mean:.3}"
            );
        }
    }
}

#[test]
fn pictures_without_chroma_subsampling_match_the_original_pixels_even_when_trimmed() {
    // 4:4:4 与灰度没有上采样，切口处也该和原图（切掉边之后）一致
    for name in ["b444-61x45", "p444-61x45", "g-61x45", "gp-61x45"] {
        let data = fixture_named(name);
        let original = pixels(data);
        for t in all() {
            let out = transform(data, t).unwrap();
            let kept = original
                .cropped(
                    0,
                    0,
                    original.w - out.trimmed.right,
                    original.h - out.trimmed.bottom,
                )
                .unwrap();
            let (max, mean) = difference(&pixels(&out.data), &kept.transformed(t.exif()));
            // 翻转只有个别像素差 1（IDCT 取整恰好落在一半上），转置多一点
            assert!(
                max <= if t.swaps_axes() { 2 } else { 1 } && mean <= 0.05,
                "{name} {t:?}: 最大差 {max}，平均差 {mean:.3}"
            );
        }
    }
}

#[test]
fn a_transform_and_its_inverse_give_back_the_picture() {
    for (name, data) in FIXTURES {
        let original = parse::read(data).unwrap();
        for t in all() {
            let Ok(once) = transform(data, t) else {
                assert_eq!(*name, TINY, "{t:?}");
                continue;
            };
            let back = transform(&once.data, t.inverse()).unwrap();
            // 第一步可能切了边；第二步（逆变换）时那些边已经不在了，也就不会再切
            assert!(back.trimmed.is_none(), "{name} {t:?}");
            let got = parse::read(&back.data).unwrap();
            let want_size = (
                original.width - once.trimmed.right,
                original.height - once.trimmed.bottom,
            );
            assert_eq!((got.width, got.height), want_size, "{name} {t:?}");
            // 与“切好边的原图”逐块相同
            for (i, plane) in got.planes.iter().enumerate() {
                let old = &original.planes[i];
                for row in 0..plane.rows {
                    for col in 0..plane.cols {
                        assert_eq!(
                            plane.block(col, row),
                            old.block(col, row),
                            "{name} {t:?} 分量 {i} 块 ({col},{row})"
                        );
                    }
                }
            }
        }
    }
}
#[test]
fn aligned_pictures_lose_nothing_under_any_of_the_eight_transforms() {
    let data = fixture_named("b420-48x32");
    for t in all() {
        let out = transform(data, t).unwrap();
        assert_eq!(out.trimmed, Trim::default(), "{t:?}");
        let (w, h) = if t.swaps_axes() { (32, 48) } else { (48, 32) };
        assert_eq!((out.width, out.height), (w, h), "{t:?}");
    }
}

#[test]
fn awkward_sizes_are_trimmed_by_less_than_one_mcu() {
    // 61×45，4:2:0 → MCU 16×16
    let data = fixture_named("b420-61x45");
    let cases: [(u8, (usize, usize), Trim); 8] = [
        (
            1,
            (61, 45),
            Trim {
                right: 0,
                bottom: 0,
            },
        ),
        (
            2,
            (48, 45),
            Trim {
                right: 13,
                bottom: 0,
            },
        ),
        (
            3,
            (48, 32),
            Trim {
                right: 13,
                bottom: 13,
            },
        ),
        (
            4,
            (61, 32),
            Trim {
                right: 0,
                bottom: 13,
            },
        ),
        (
            5,
            (45, 61),
            Trim {
                right: 0,
                bottom: 0,
            },
        ),
        (
            6,
            (32, 61),
            Trim {
                right: 0,
                bottom: 13,
            },
        ),
        (
            7,
            (32, 48),
            Trim {
                right: 13,
                bottom: 13,
            },
        ),
        (
            8,
            (45, 48),
            Trim {
                right: 13,
                bottom: 0,
            },
        ),
    ];
    for (exif, size, trim) in cases {
        let t = Orient::from_exif(exif);
        let out = transform(data, t).unwrap();
        assert_eq!((out.width, out.height), size, "方向 {exif}");
        assert_eq!(out.trimmed, trim, "方向 {exif}");
    }
    // 灰度图的 MCU 只有 8×8：61×45 → 切掉 5 列、5 行
    let gray = plan(fixture_named("g-61x45"), Orient::from_exif(3)).unwrap();
    assert_eq!((gray.width, gray.height), (56, 40));
    assert_eq!(
        gray.trimmed,
        Trim {
            right: 5,
            bottom: 5
        }
    );
    // 4:4:4 也是 8×8
    let full = plan(fixture_named("b444-61x45"), Orient::FLIP_H).unwrap();
    assert_eq!((full.width, full.height), (56, 45));
}

#[test]
fn identity_keeps_the_whole_picture() {
    for (name, data) in FIXTURES {
        let out = transform(data, Orient::NONE).unwrap();
        assert!(out.trimmed.is_none(), "{name}");
        let (a, b) = (parse::read(data).unwrap(), parse::read(&out.data).unwrap());
        assert_same_picture(name, &a, &b);
    }
}

#[test]
fn exif_follows_the_pixels() {
    use crate::codec::exif;
    let data = fixture_named("exif6-61x45");
    let original_exif = decode_unrotated(data).unwrap();
    assert_eq!(original_exif.orientation, Some(6));
    // 按文件里写的方向（6）摆正：这就是看图软件显示出来的样子
    let out = transform(data, Orient::from_exif(6)).unwrap();
    let decoded = decode_unrotated(&out.data).unwrap();
    assert!(
        matches!(decoded.orientation, None | Some(1)),
        "方向标签已经改成了 1"
    );
    let shown = original_exif.bmp.cropped(0, 0, 61, 32).unwrap().oriented(6);
    let (max, mean) = difference(&decoded.bmp, &shown);
    assert!(
        mean < 1.0,
        "最大差 {max}，平均差 {mean:.3}：方向对不上的话会大得多"
    );
    // 别的元数据还在（厂商字符串）
    let exif_bytes = decoded.meta.exif.expect("Exif 被带走了");
    assert!(exif_bytes.windows(10).any(|w| w == b"imago-test"));
    assert_eq!(exif::orientation(&exif_bytes), Some(1));
}

#[test]
fn damaged_files_never_panic() {
    // 每个文件：在各处截断、再随机改几个字节；结果可以是错，但不能 panic、不能卡死
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (name, data) in FIXTURES {
        for cut in (0..data.len()).step_by(7) {
            let _ = parse::read(&data[..cut]);
            let _ = plan(&data[..cut], Orient::ROTATE_CW);
        }
        for round in 0..150 {
            let mut broken = data.to_vec();
            for _ in 0..1 + round % 4 {
                let at = next() as usize % broken.len();
                broken[at] = next() as u8;
            }
            let t = Orient::from_exif(1 + (round % 8) as u8);
            if let Ok(out) = transform(&broken, t) {
                // 读得出来的，写出来的也该读得回去
                assert!(parse::read(&out.data).is_ok(), "{name} 第 {round} 轮");
            }
            let _ = needs_normalizing(&broken);
        }
    }
}

#[test]
fn what_cannot_be_done_losslessly_is_said_so() {
    use super::Error;
    let data = fixture_named("b444-61x45").to_vec();
    let sof = {
        let mut p = 2;
        loop {
            assert_eq!(data[p], 0xFF);
            if data[p + 1] == 0xC0 {
                break p + 1;
            }
            p += 2 + usize::from(u16::from_be_bytes([data[p + 2], data[p + 3]]));
        }
    };
    // 算术编码
    let mut arithmetic = data.clone();
    arithmetic[sof] = 0xC9;
    assert!(matches!(
        transform(&arithmetic, Orient::NONE),
        Err(Error::Unsupported(_))
    ));
    // 12 位
    let mut deep = data.clone();
    deep[sof + 3] = 12;
    assert!(matches!(
        transform(&deep, Orient::NONE),
        Err(Error::Unsupported(_))
    ));
    // 不是 JPEG
    assert!(matches!(
        transform(b"GIF89a....", Orient::NONE),
        Err(Error::Corrupt(_))
    ));
    assert!(matches!(
        transform(&[], Orient::NONE),
        Err(Error::Corrupt(_))
    ));
    // 缺了后半截
    assert!(matches!(
        transform(&data[..data.len() / 2], Orient::NONE),
        Err(Error::Corrupt(_))
    ));
    // 太小：比一个 MCU 还小的 4:2:0 图，被镜像的边会被切光
    let tiny = fixture_named("b420-17x9");
    assert!(plan(tiny, Orient::FLIP_V).is_err());
    assert!(plan(tiny, Orient::from_exif(5)).is_ok());
}
