use super::*;
use crate::encode::{self, Format, Options, Sampling};

fn one(d: Decoded) -> Bitmap {
    assert_eq!(d.frames.len(), 1);
    d.frames.into_iter().next().unwrap().bmp
}

#[test]
fn jpeg_decodes_gradient() {
    let b = one(decode(include_bytes!("../../tests/fixtures/gradient.jpg")).unwrap());
    assert_eq!((b.w, b.h), (16, 8));
    assert!(b.opaque);
}

#[test]
fn jpeg_exif_orientation_rotates_dimensions() {
    let plain = include_bytes!("../../tests/fixtures/gradient.jpg");
    // 16x8 的图像带 EXIF 方向 6（顺时针 90°），显示尺寸应为 8x16
    let b = one(decode(&jpeg_with_orientation(plain, 6)).unwrap());
    assert_eq!((b.w, b.h), (8, 16));
    // 方向 1 保持原样
    let b = one(decode(&jpeg_with_orientation(plain, 1)).unwrap());
    assert_eq!((b.w, b.h), (16, 8));
}

#[test]
fn a_decoded_jpeg_says_which_orientation_it_was_turned_upright_by() {
    let plain = include_bytes!("../../tests/fixtures/gradient.jpg");
    let orientation = |data: &[u8]| decode(data).unwrap().jpeg_orientation;
    // 没有方向标签就是 1；有就是标签上写的
    assert_eq!(orientation(plain), Some(1));
    assert_eq!(orientation(&jpeg_with_orientation(plain, 6)), Some(6));
    assert_eq!(orientation(&jpeg_with_orientation(plain, 3)), Some(3));
    // 渐进式的也一样
    let progressive = include_bytes!("../../tests/fixtures/gradient-prog.jpg");
    assert_eq!(orientation(progressive), Some(1));
    // 非法的方向值当作没写：画面没转，来源认的也是“不变”（两边得一致，不然无损保存会转错）
    let odd = jpeg_with_orientation(plain, 9);
    assert_eq!(orientation(&odd), Some(1));
    assert_eq!(one(decode(&odd).unwrap()).w, 16);
    // 别的格式没有这回事；TIFF 里夹的 JPEG 也不算（文件本身不是 JPEG）
    for other in [
        &include_bytes!("../../tests/fixtures/quad.png")[..],
        include_bytes!("../../tests/fixtures/jpeg.tif"),
    ] {
        assert_eq!(decode(other).unwrap().jpeg_orientation, None);
    }
}

#[test]
fn a_size_is_checked_against_the_limit_and_against_the_memory_left() {
    let message = |outcome: Result<(), Error>| match outcome {
        Err(Error::Failed(why)) => why,
        other => panic!("应当失败：{other:?}"),
    };
    let gib = 1u64 << 30;
    // 尺寸本身：0、超过像素上限、乘法溢出，不管内存多得很
    assert!(message(check_size_within(0, 5, None)).contains("为 0"));
    assert!(message(check_size_within(20_000, 20_000, Some(99 * gib))).contains("过大"));
    assert!(message(check_size_within(usize::MAX, 2, None)).contains("过大"));
    // 最大的合法尺寸（1<<28 像素）按每像素 8 字节要 2 GiB：可用内存 1 GiB 就拒绝，并说清楚
    let why = message(check_size_within(16384, 16384, Some(gib)));
    assert!(memory::is_shortage(&why), "{why}");
    assert!(
        why.contains("16384×16384") && why.contains("2048 MiB"),
        "{why}"
    );
    // 内存够，或者读不到可用内存，照常放行；小图在内存紧张时也不受影响
    assert!(check_size_within(16384, 16384, Some(3 * gib)).is_ok());
    assert!(check_size_within(16384, 16384, None).is_ok());
    assert!(check_size_within(640, 480, Some(64 << 20)).is_ok());
}

#[test]
fn a_file_too_big_for_the_memory_left_is_not_read() {
    let path = std::env::temp_dir().join(format!("pikna-read-file-{}.bin", std::process::id()));
    std::fs::write(&path, vec![7u8; 3 << 20]).unwrap();
    let tight = read_file_within(&path, Some(1 << 20));
    let roomy = read_file_within(&path, Some(64 << 20));
    let unknown = read_file_within(&path, None);
    std::fs::remove_file(&path).unwrap();
    let why = tight.unwrap_err();
    assert!(memory::is_shortage(&why) && why.contains("3 MiB"), "{why}");
    assert_eq!(roomy.unwrap().len(), 3 << 20);
    assert_eq!(unknown.unwrap().len(), 3 << 20);
    // 文件不在：说的是读不了，不是内存
    let gone = read_file_within(&path, Some(1 << 20)).unwrap_err();
    assert!(
        gone.starts_with("读取失败") && !memory::is_shortage(&gone),
        "{gone}"
    );
}

/// 把 JPEG 里 SOF 段声称的宽高改掉（逐段走，不会撞上别的段里碰巧出现的 FF Cx）。
fn with_declared_size(jpeg: &[u8], w: u16, h: u16) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    let mut at = 2;
    while at + 4 <= out.len() {
        let marker = out[at + 1];
        if matches!(marker, 0xC0..=0xC2) {
            out[at + 5..at + 7].copy_from_slice(&h.to_be_bytes());
            out[at + 7..at + 9].copy_from_slice(&w.to_be_bytes());
            return out;
        }
        at += 2 + usize::from(u16::from_be_bytes([out[at + 2], out[at + 3]]));
    }
    panic!("没找到 SOF 段");
}

#[test]
fn a_jpeg_claiming_far_more_pixels_than_its_data_could_hold_is_refused_cheaply() {
    for name in ["gradient.jpg", "gradient-prog.jpg"] {
        let plain: &[u8] = match name {
            "gradient.jpg" => include_bytes!("../../tests/fixtures/gradient.jpg"),
            _ => include_bytes!("../../tests/fixtures/gradient-prog.jpg"),
        };
        // 几百字节的文件声称有 2.56 亿像素（尺寸本身在上限之内）：还没分配就该拒绝
        let patched = with_declared_size(plain, 16_000, 16_000);
        let (outcome, peak) = crate::fuzz::measure(|| decode(&patched));
        assert!(
            matches!(&outcome, Err(Error::Failed(why)) if why.contains("损坏")),
            "{name}：{:?}",
            outcome.map(|d| d.frames.len())
        );
        assert!(
            peak < 32 << 20,
            "{name}：拒绝它不该分配大块内存，实际 {peak}"
        );
    }
}

#[test]
fn jpegs_that_compress_extremely_well_are_not_mistaken_for_corrupt_ones() {
    // 纯色图是 JPEG 能压到的极限（每个块只剩直流系数与块尾标记）；比这更小的真文件不存在
    let flat = |w: usize, h: usize| Bitmap::from_argb(w, h, vec![0xFFFF_FFFF; w * h], true);
    for (w, h) in [(2048, 2048), (4096, 64), (64, 4096), (8, 8)] {
        for (sampling, progressive) in [
            (Sampling::Quarter, false),
            (Sampling::Quarter, true),
            (Sampling::Full, false),
        ] {
            let bmp = flat(w, h);
            let bytes = encode::encode(
                &[encode::Frame {
                    bmp: &bmp,
                    delay: std::time::Duration::ZERO,
                }],
                Format::Jpeg,
                &Options {
                    jpeg_quality: 50,
                    jpeg_sampling: sampling,
                    jpeg_progressive: progressive,
                    ..Options::default()
                },
            )
            .unwrap();
            assert!(
                w * h / bytes.len() < jpeg::MAX_PIXELS_PER_BYTE / 2,
                "{w}×{h} {sampling:?}：{} 字节，已经压到比预想还小",
                bytes.len()
            );
            let b = one(decode(&bytes).unwrap_or_else(|e| {
                panic!("{w}×{h} {sampling:?} progressive={progressive}：{e:?}")
            }));
            assert_eq!((b.w, b.h), (w, h));
        }
    }
}
#[test]
fn rejects_unknown_and_truncated() {
    assert!(matches!(decode(b"not an image"), Err(Error::Unrecognized)));
    assert!(matches!(decode(&PNG_MAGIC[..4]), Err(Error::Unrecognized)));
    assert!(matches!(decode(PNG_MAGIC), Err(Error::Failed(_))));
    assert!(matches!(
        decode(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Err(Error::Failed(_))
    ));
    assert!(matches!(decode(&[]), Err(Error::Unrecognized)));
}

#[test]
fn heif_family_is_routed_to_system_decoder() {
    let mut heic = vec![0, 0, 0, 0x18];
    heic.extend_from_slice(b"ftypheic");
    assert_eq!(sniff(&heic, None), Some(Kind::System));
    let mut avif = vec![0, 0, 0, 0x1C];
    avif.extend_from_slice(b"ftypavif");
    assert_eq!(sniff(&avif, None), Some(Kind::System));
    // 内置解码器明确放弃，交给系统
    assert!(matches!(decode(&heic), Err(Error::Unrecognized)));
    // 其他 ftyp 品牌（如 MP4）不是图像
    let mut mp4 = vec![0, 0, 0, 0x18];
    mp4.extend_from_slice(b"ftypisom");
    assert_eq!(sniff(&mp4, None), None);
}

/// 一个只有 `ftyp` 盒子的文件头：主品牌与兼容品牌。
fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
    let mut b = ((16 + 4 * compatible.len()) as u32).to_be_bytes().to_vec();
    b.extend_from_slice(b"ftyp");
    b.extend_from_slice(major);
    b.extend_from_slice(&[0; 4]);
    for brand in compatible {
        b.extend_from_slice(*brand);
    }
    b
}

#[test]
fn heif_codec_comes_from_the_brands() {
    let hevc = Some(HeifCodec::Hevc);
    let av1 = Some(HeifCodec::Av1);
    assert_eq!(heif_codec(&ftyp(b"heic", &[b"mif1", b"heic"])), hevc);
    assert_eq!(heif_codec(&ftyp(b"avif", &[b"mif1", b"miaf"])), av1);
    // 主品牌是通用的 mif1 / msf1：编码要看兼容品牌
    assert_eq!(heif_codec(&ftyp(b"mif1", &[b"miaf", b"avif"])), av1);
    assert_eq!(heif_codec(&ftyp(b"msf1", &[b"hevc"])), hevc);
    // 看不出编码
    assert_eq!(
        heif_codec(&ftyp(b"mif1", &[b"miaf"])),
        Some(HeifCodec::Other)
    );
    assert_eq!(heif_codec(&ftyp(b"msf1", &[])), Some(HeifCodec::Other));
    // 主品牌不属于图像家族（MP4、QuickTime……）：兼容品牌再像也不算
    assert_eq!(heif_codec(&ftyp(b"isom", &[b"avif"])), None);
    assert_eq!(heif_codec(&ftyp(b"qt  ", &[])), None);
}

#[test]
fn heif_codec_survives_malformed_headers() {
    assert_eq!(heif_codec(b""), None);
    assert_eq!(heif_codec(b"\0\0\0\x10ftyp"), None);
    let intact = ftyp(b"heic", &[b"mif1"]);
    // 盒子大小比数据长、比头还短、或是 0 / 1（“延伸到文件末尾”“64 位大小”的写法）：
    // 只认主品牌与实际存在的兼容品牌，不越界
    for size in [u32::MAX, 0xFFFF, 2, 0, 1] {
        let mut data = intact.clone();
        data[..4].copy_from_slice(&size.to_be_bytes());
        assert_eq!(heif_codec(&data), Some(HeifCodec::Hevc), "大小 {size}");
    }
    // 兼容品牌区末尾不足 4 字节的零头直接丢掉
    let mut ragged = ftyp(b"mif1", &[b"avif"]);
    ragged.push(b'x');
    ragged[..4].copy_from_slice(&21u32.to_be_bytes());
    assert_eq!(heif_codec(&ragged), Some(HeifCodec::Av1));
}

fn blank(w: usize, h: usize, format: &'static str) -> Decoded {
    Decoded::still(
        format,
        Bitmap::from_argb(w, h, vec![0xFF00_0000; w * h], true),
    )
}

#[test]
fn raw_policy_prefers_usable_preview_then_system_then_small_preview() {
    // 够大的预览：根本不碰系统解码器
    let d = pick_raw(Ok(blank(1620, 1080, "预览")), || {
        panic!("不该调用系统解码器")
    })
    .unwrap();
    assert_eq!(d.format, "预览");
    // 太小：系统解码器能解就用系统的完整图像
    let d = pick_raw(Ok(blank(160, 120, "预览")), || Ok(blank(60, 40, "系统"))).unwrap();
    assert_eq!(d.format, "系统");
    // 太小且系统解码器也不行：退回小预览
    let d = pick_raw(Ok(blank(160, 120, "预览")), || Err("没有解码器".into())).unwrap();
    assert_eq!(d.format, "预览");
    // 没有预览：用系统解码器的结果或错误
    let d = pick_raw(Err(Error::Unrecognized), || Ok(blank(60, 40, "系统"))).unwrap();
    assert_eq!(d.format, "系统");
    let e = pick_raw(Err(Error::Unrecognized), || Err("系统说不行".into()));
    assert_eq!(e.err().unwrap(), "系统说不行");
    // 预览存在但损坏：报预览的具体原因
    let e = pick_raw(Err(Error::Failed("预览坏了".into())), || {
        Err("系统说不行".into())
    });
    assert_eq!(e.err().unwrap(), "预览坏了");
}

#[test]
fn extension_lists_cover_raw_and_system_formats() {
    for e in ["png", "JPG", "jpeg", "apng"] {
        assert!(is_image_ext(e), "{e}");
    }
    assert!(!is_image_ext("txt"));
    assert!(!is_image_ext(""));
    // 相机原片靠内嵌预览（raw 特性）或系统解码器；HEIF 家族各平台都有系统解码器，
    // JPEG XR 只有 Windows 有
    assert_eq!(is_image_ext("dng"), cfg!(windows) || cfg!(feature = "raw"));
    for e in ["HEIC", "heif", "avif", "avifs"] {
        assert!(is_image_ext(e), "{e}");
    }
    assert_eq!(is_image_ext("jxr"), cfg!(windows));
    assert!(is_system_ext("cr2") && is_system_ext("avif") && !is_system_ext("jpg"));
    assert!(is_system_ext("jxr") && is_system_ext("hif"));
}

#[test]
fn image_exts_are_lowercase_unique_and_agree_with_the_predicate() {
    let all: Vec<&str> = image_exts().collect();
    assert!(all.contains(&"png") && all.contains(&"jpg"));
    let mut sorted = all.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), all.len(), "扩展名清单里有重复项");
    for e in &all {
        assert_eq!(*e, e.to_ascii_lowercase());
        assert!(is_image_ext(e) && is_image_ext(&e.to_ascii_uppercase()));
    }
}
