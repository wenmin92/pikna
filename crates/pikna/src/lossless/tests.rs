//! 无损 JPEG 的整体测试：拿各种写法的真实 JPEG（`tests/lossless/`，Pillow/libjpeg 生成）
//! 把读、写、变换整条路径走一遍，再跟“先解码成像素、再在像素上变换”的结果对照。

use pikna_raster::Bitmap;

use super::write::{self, Layout};
use super::{needs_normalizing, normalize, parse, transform, xform, Jpeg, Orient, Trim};
use crate::codec::jpeg::decode_unrotated;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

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

/// 不真做变换，只事先算好会得到什么样的尺寸、切掉多少边：拿它和真做出来的结果对账。
struct Plan {
    width: usize,
    height: usize,
    trimmed: Trim,
}

fn plan(data: &[u8], orient: Orient) -> super::Result<Plan> {
    let jpeg = parse::read(data)?;
    let (width, height, trimmed) = xform::plan(jpeg.width, jpeg.height, &jpeg.components, orient)?;
    let (width, height) = if orient.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    };
    Ok(Plan {
        width,
        height,
        trimmed,
    })
}

/// 变换会切掉的边（按变换之前的方向）。
fn trimmed_by(data: &[u8], orient: Orient) -> Trim {
    plan(data, orient).expect("算得出").trimmed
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
                (out.width, out.height),
                (p.width, p.height),
                "{name} {t:?}: 事先算的尺寸要与结果一致"
            );
            // 切边之前的尺寸，就是原图按这个变换转过去之后在画面上的尺寸
            let source = parse::read(data).unwrap();
            let full = if t.swaps_axes() {
                (source.height, source.width)
            } else {
                (source.width, source.height)
            };
            assert_eq!((out.full_width, out.full_height), full, "{name} {t:?}");
            let got = pixels(&out.data);
            assert_eq!((got.w, got.h), (out.width, out.height), "{name} {t:?}");
            // 期望：把结果变回来（得到切好边的原图），在像素上做一遍同样的变换。
            // 不直接拿原图比：色度子采样的图在切口处的上采样结果本来就和原图不同。
            let upright = transform(&out.data, t.inverse()).unwrap();
            assert!(trimmed_by(&out.data, t.inverse()).is_none(), "{name} {t:?}");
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
            let trim = trimmed_by(data, t);
            let kept = original
                .cropped(0, 0, original.w - trim.right, original.h - trim.bottom)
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
            assert!(
                trimmed_by(&once.data, t.inverse()).is_none(),
                "{name} {t:?}"
            );
            let got = parse::read(&back.data).unwrap();
            let first_trim = trimmed_by(data, t);
            let want_size = (
                original.width - first_trim.right,
                original.height - first_trim.bottom,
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
        let (w, h) = if t.swaps_axes() { (32, 48) } else { (48, 32) };
        assert_eq!((out.width, out.height), (w, h), "{t:?}");
        assert_eq!((out.full_width, out.full_height), (w, h), "{t:?}: 一点没切");
        assert_eq!(trimmed_by(data, t), Trim::default(), "{t:?}");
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
        assert_eq!(trimmed_by(data, t), trim, "方向 {exif}");
        // 切边之前总是原图的整个画面
        let full = if t.swaps_axes() { (45, 61) } else { (61, 45) };
        assert_eq!((out.full_width, out.full_height), full, "方向 {exif}");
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
        assert_eq!(
            (out.width, out.height),
            (out.full_width, out.full_height),
            "{name}"
        );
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
    assert!(exif_bytes.windows(10).any(|w| w == b"pikna-test"));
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

/// 在 SOI 之后插入注释（COM）段。
fn with_comments(original: &[u8], comments: &[&[u8]]) -> Vec<u8> {
    let mut data = original[..2].to_vec();
    for text in comments {
        data.extend([0xFF, 0xFE]);
        data.extend((text.len() as u16 + 2).to_be_bytes());
        data.extend(*text);
    }
    data.extend(&original[2..]);
    data
}

#[test]
fn comment_segments_are_listed_in_order() {
    let original = fixture_named(TINY);
    assert!(super::comments(original).is_empty());
    let data = with_comments(original, &[b"first", b"second", b""]);
    assert_eq!(
        super::comments(&data),
        [&b"first"[..], &b"second"[..], &b""[..]]
    );
    // 图像数据与 EOI 之后的不算
    let mut late = data.clone();
    late.extend([0xFF, 0xFE, 0x00, 0x05, b'x', b'y', b'z']);
    assert_eq!(super::comments(&late).len(), 3);
    // 文件被截断：读到哪算哪，不 panic
    let cut = data[..2 + 4 + 5 + 4 + 3].to_vec();
    assert_eq!(super::comments(&cut), [&b"first"[..]]);
    for len in 0..data.len() {
        let _ = super::comments(&data[..len]);
    }
    assert!(super::comments(b"not a jpeg").is_empty());
    assert!(super::comments(&[]).is_empty());
}

#[test]
fn the_decoder_hands_comments_over_as_text() {
    let original = fixture_named(TINY);
    let data = with_comments(original, &["拍于海边".as_bytes(), b"a\0b", b"   "]);
    let notes = decode_unrotated(&data)
        .expect("带注释的文件照常解")
        .meta
        .notes;
    // 空白的注释不要，NUL 去掉
    assert_eq!(
        notes,
        [
            ("注释".to_string(), "拍于海边".to_string()),
            ("注释".to_string(), "ab".to_string())
        ]
    );
    // 不是合法 UTF-8 的把坏字节换成 �，不丢整条
    let latin1 = with_comments(original, &[b"caf\xE9"]);
    let notes = decode_unrotated(&latin1).expect("解得出").meta.notes;
    assert_eq!(notes, [("注释".to_string(), "caf\u{FFFD}".to_string())]);
    // 没有注释的文件没有文字
    assert!(decode_unrotated(original).unwrap().meta.notes.is_empty());
}

#[test]
fn the_whole_comment_is_kept_for_writing_back_even_when_the_note_is_cut() {
    let original = fixture_named(TINY);
    // 几段连成一段，空白的不要
    let data = with_comments(original, &["拍于海边".as_bytes(), b"   ", b"a\0b"]);
    let meta = decode_unrotated(&data).unwrap().meta;
    assert_eq!(meta.comment.as_deref(), Some("拍于海边\nab"));
    assert_eq!(decode_unrotated(original).unwrap().meta.comment, None);
    // 给人看的那份截断，写回用的这份不截断
    let long = "字".repeat(5000);
    let data = with_comments(original, &[long.as_bytes()]);
    let meta = decode_unrotated(&data).unwrap().meta;
    assert_eq!(meta.comment.as_deref(), Some(long.as_str()));
    assert!(meta.notes[0].1.ends_with('…'));
    // 成堆的注释段不会无限地收
    let chunk = [b'x'; 60_000];
    let many: Vec<&[u8]> = vec![&chunk[..]; 40];
    let data = with_comments(original, &many);
    let kept = decode_unrotated(&data).unwrap().meta.comment.unwrap();
    assert!(kept.len() < 3 * 60_000, "收了 {} 字节", kept.len());
}

/// 图像数据之前各段的标记，按出现的顺序（到扫描开始为止，含它）。
fn markers_before_scan(data: &[u8]) -> Vec<u8> {
    let mut found = Vec::new();
    let mut at = 2;
    while data[at] == 0xFF {
        let marker = data[at + 1];
        found.push(marker);
        if marker == 0xDA {
            break;
        }
        at += 2 + usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
    }
    found
}

/// 在第一个 DQT 段之后插入一个注释段（有的编码器就把注释写在这儿）。
fn with_comment_after_tables(original: &[u8], text: &[u8]) -> Vec<u8> {
    let mut at = 2;
    loop {
        let len = usize::from(u16::from_be_bytes([original[at + 2], original[at + 3]]));
        let end = at + 2 + len;
        if original[at + 1] == 0xDB {
            let mut data = original[..end].to_vec();
            data.extend([0xFF, 0xFE]);
            data.extend((text.len() as u16 + 2).to_be_bytes());
            data.extend(text);
            data.extend(&original[end..]);
            return data;
        }
        at = end;
    }
}

#[test]
fn a_comment_is_added_without_touching_anything_else() {
    const TEXT: &str = "拍于海边";
    for (name, data) in FIXTURES {
        let out = super::with_comment(data, TEXT).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(super::comments(&out), [TEXT.as_bytes()], "{name}");
        // 只多了一个段：四个字节的头加上文字
        assert_eq!(out.len(), data.len() + 4 + TEXT.len(), "{name}");
        // 画面与别的段一点没动：系数一样，把注释去掉就和原文件一字不差
        let (before, after) = (parse::read(data).unwrap(), parse::read(&out).unwrap());
        assert_same_picture(name, &before, &after);
        assert_eq!(super::with_comment(&out, "").unwrap(), *data, "{name}");
    }
    for (name, data) in decodable() {
        let out = super::with_comment(data, TEXT).unwrap();
        assert_eq!(pixels(&out).px, pixels(data).px, "{name}");
        // 看图软件读回来的，正是写进去的
        let notes = decode_unrotated(&out).unwrap().meta.notes;
        assert_eq!(notes, [("注释".to_string(), TEXT.to_string())], "{name}");
    }
}

#[test]
fn the_new_comment_sits_after_the_app_segments_and_before_the_rest() {
    for name in ["exif6-61x45", "b444-61x45", "p420-61x45", "g-61x45"] {
        let out = super::with_comment(fixture_named(name), "x").unwrap();
        let markers = markers_before_scan(&out);
        assert_eq!(markers.iter().filter(|&&m| m == 0xFE).count(), 1, "{name}");
        let at = markers.iter().position(|&m| m == 0xFE).unwrap();
        let app = |m: &u8| (0xE0..=0xEF).contains(m);
        assert!(markers[..at].iter().all(app), "{name}: {markers:02X?}");
        assert!(!app(&markers[at + 1]), "{name}: {markers:02X?}");
    }
}

#[test]
fn every_old_comment_goes_wherever_it_was() {
    let original = fixture_named(TINY);
    // 开头两条，量化表之后又有一条
    let data = with_comment_after_tables(&with_comments(original, &[b"one", b"two"]), b"three");
    assert_eq!(super::comments(&data).len(), 3);
    let out = super::with_comment(&data, "new").unwrap();
    assert_eq!(super::comments(&out), [&b"new"[..]]);
    // 空串是“不要注释”：回到没写过的样子
    assert_eq!(super::with_comment(&data, "").unwrap(), original);
}

#[test]
fn a_comment_too_long_for_one_segment_is_cut_on_a_character() {
    // 九万字节：一个段最多装 65533 字节，也就是 21844 个汉字（65532 字节）
    let long = "字".repeat(30_000);
    let out = super::with_comment(fixture_named(TINY), &long).unwrap();
    let found = super::comments(&out);
    assert_eq!(found.len(), 1);
    let text = std::str::from_utf8(found[0]).expect("没有切在字的中间");
    assert_eq!(text.chars().count(), 21_844);
    assert!(parse::read(&out).is_ok());
    // 刚好装得下的不动
    let exact = "a".repeat(65_533);
    let out = super::with_comment(fixture_named(TINY), &exact).unwrap();
    assert_eq!(super::comments(&out), [exact.as_bytes()]);
}

#[test]
fn files_that_are_not_jpeg_are_refused_and_damaged_ones_never_panic() {
    use super::Error;
    assert!(matches!(
        super::with_comment(b"GIF89a....", "x"),
        Err(Error::Corrupt(_))
    ));
    assert!(matches!(
        super::with_comment(&[], "x"),
        Err(Error::Corrupt(_))
    ));
    let data = fixture_named("exif6-61x45");
    // 文件头被截断：报错；扫描被截断：头读通了，后面原样接上，不归这里管
    assert!(super::with_comment(&data[..30], "x").is_err());
    for cut in 0..data.len() {
        let _ = super::with_comment(&data[..cut], "x");
    }
}

#[test]
fn the_reasons_are_given_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        let why = |data: &[u8]| parse::read(data).expect_err("读不了").to_string();
        // 手工拼的坏头：SOI 之后接一个段
        let with_segment = |marker: u8, body: &[u8]| {
            let mut data = vec![0xFF, 0xD8, 0xFF, marker];
            data.extend(((body.len() + 2) as u16).to_be_bytes());
            data.extend(body);
            data
        };
        assert_eq!(why(b"GIF89a"), "not a JPEG file");
        assert_eq!(why(&[0xFF, 0xD8]), "the file ended before the EOI marker");
        assert_eq!(why(&[0xFF, 0xD8, 0xFF, 0xD9]), "there is no frame header");
        assert_eq!(
            why(&[0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x01]),
            "a segment has the wrong length"
        );
        assert_eq!(
            why(&[0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x09, 1]),
            "a segment is truncated"
        );
        assert_eq!(
            why(&[0xFF, 0xD8, 0xFF, 0xD8]),
            "an SOI marker appears in the middle of the file"
        );
        assert_eq!(
            why(&[0xFF, 0xD8, 0xFF, 0xDC]),
            "JPEG files whose size is given by a DNL marker"
        );
        assert_eq!(
            why(&with_segment(0xC0, &[8, 0])),
            "the frame header is too short"
        );
        assert_eq!(
            why(&with_segment(0xC9, &[8, 0, 16, 0, 16, 1, 1, 0x11, 0])),
            "arithmetic-coded, lossless or hierarchical JPEG files"
        );
        assert_eq!(
            why(&with_segment(0xC0, &[12, 0, 16, 0, 16, 1, 1, 0x11, 0])),
            "12-bit JPEG files"
        );
        // 小到做不了的
        assert_eq!(
            plan(fixture_named(TINY), Orient::FLIP_V)
                .err()
                .expect("太小")
                .to_string(),
            "the image is smaller than one MCU, so it can’t be transformed losslessly"
        );
        // 真文件在哪里被截断，说出来的话里都没有汉字
        let data = fixture_named("b444-61x45");
        for cut in (0..data.len()).step_by(7) {
            if let Err(e) = parse::read(&data[..cut]) {
                assert!(!has_cjk(&e.to_string()), "{cut}：{e}");
            }
        }
    });
}
