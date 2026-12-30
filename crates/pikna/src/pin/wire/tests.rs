use super::*;
use crate::i18n::tests::has_cjk;
use crate::i18n::{with_lang, Lang};

fn bitmap(w: usize, h: usize, seed: u32, opaque: bool) -> Bitmap {
    let alpha = if opaque { 0xFF00_0000 } else { 0x8000_0000 };
    let px = (0..w * h)
        .map(|i| alpha | (i as u32).wrapping_mul(2_654_435_761).wrapping_add(seed) & 0x00FF_FFFF)
        .collect();
    Bitmap::from_argb(w, h, px, opaque)
}

fn bytes(pins: &[Pin], options: Options) -> Vec<u8> {
    let mut out = Vec::new();
    write(&mut out, pins, options).unwrap();
    out
}

fn same(a: &Pin, b: &Pin) -> bool {
    a.bitmap.w == b.bitmap.w
        && a.bitmap.h == b.bitmap.h
        && a.bitmap.opaque == b.bitmap.opaque
        && a.bitmap.px == b.bitmap.px
        && a.title == b.title
        && a.at == b.at
        && a.opacity == b.opacity
        && match (a.zoom, b.zoom) {
            (Some(x), Some(y)) => (x - y).abs() < 0.0006,
            (None, None) => true,
            _ => false,
        }
}

fn one() -> Pin {
    Pin::new(bitmap(3, 2, 7, true), "三×二")
}

#[test]
fn a_batch_comes_out_the_way_it_went_in() {
    let mut second = Pin::new(bitmap(200, 100, 99, false), "截图 2026-05-01.png");
    second.at = Some((-1920, 40));
    second.zoom = Some(0.4375);
    second.opacity = Some(70);
    let pins = [one(), second];
    let options = Options {
        opacity: 85,
        border: false,
        on_top: true,
    };
    let (got, back) = read(&mut bytes(&pins, options).as_slice()).unwrap();
    assert_eq!(back, options);
    assert_eq!(got.len(), 2);
    assert!(same(&got[0], &pins[0]));
    assert!(same(&got[1], &pins[1]));
    // 200×100 比一次读写的块（16384 个像素）大：块与块的接缝处也没有错位
    assert_eq!(got[1].bitmap.px.len(), 20_000);
}

#[test]
fn the_settings_for_the_whole_batch_survive_every_combination() {
    for border in [false, true] {
        for on_top in [false, true] {
            let options = Options {
                opacity: 40,
                border,
                on_top,
            };
            let (_, back) = read(&mut bytes(&[one()], options).as_slice()).unwrap();
            assert_eq!(back, options);
        }
    }
}

#[test]
fn nothing_to_pin_or_too_many_is_refused_before_anything_is_written() {
    let mut out = Vec::new();
    let empty = write(&mut out, &[], Options::default()).unwrap_err();
    assert_eq!(empty.kind(), io::ErrorKind::InvalidInput);
    let many: Vec<Pin> = (0..=MAX_PINS).map(|_| one()).collect();
    let err = write(&mut out, &many, Options::default()).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    assert!(out.is_empty(), "不该写出半截");
    // 刚好上限是可以的
    write(&mut out, &many[..MAX_PINS], Options::default()).unwrap();
}

#[test]
fn a_picture_that_cannot_be_pinned_is_refused_with_the_reason() {
    let mut out = Vec::new();
    let nothing = Pin::new(Bitmap::from_argb(0, 0, Vec::new(), true), "空");
    let err = write(&mut out, &[nothing], Options::default()).unwrap_err();
    assert!(err.to_string().contains("没有画面"), "{err}");
    // 只看宽高，用不着真的分配几百兆
    let huge = Pin::new(
        Bitmap {
            w: 9000,
            h: 9000,
            px: Vec::new(),
            opaque: true,
        },
        "大",
    );
    let err = write(&mut out, &[huge], Options::default()).unwrap_err();
    assert!(err.to_string().contains("9000×9000"), "{err}");
    assert!(out.is_empty());
}

#[test]
fn the_pixels_of_a_whole_batch_may_not_add_up_to_too_much() {
    // 每张都在单张上限以内，加起来超过总上限（只看宽高，所以不必真的分配）
    let each = || {
        Pin::new(
            Bitmap {
                w: 8000,
                h: 8000,
                px: Vec::new(),
                opaque: true,
            },
            "大",
        )
    };
    let err = write(
        &mut Vec::new(),
        &[each(), each(), each()],
        Options::default(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("加起来"), "{err}");
}

#[test]
fn a_stream_that_is_not_ours_or_from_another_version_is_said_so() {
    let err = read(&mut b"GIF89a, and then some more bytes".as_slice()).unwrap_err();
    assert!(err.contains("不是要贴的图"), "{err}");
    let mut stream = bytes(&[one()], Options::default());
    stream[8] = VERSION + 1;
    let err = read(&mut stream.as_slice()).unwrap_err();
    assert!(err.contains("版本"), "{err}");
    let err = read(&mut [].as_slice()).unwrap_err();
    assert!(err.contains("提前结束"), "{err}");
}

#[test]
fn a_cut_off_stream_is_an_error_wherever_it_is_cut() {
    let stream = bytes(&[one(), one()], Options::default());
    for len in 0..stream.len() {
        assert!(
            read(&mut &stream[..len]).is_err(),
            "{len}/{} 字节也读成功了",
            stream.len()
        );
    }
    assert!(read(&mut stream.as_slice()).is_ok());
}

#[test]
fn the_number_of_pictures_is_checked_before_reading_them() {
    for count in [0u32, MAX_PINS as u32 + 1, u32::MAX] {
        let mut stream = bytes(&[one()], Options::default());
        stream[12..16].copy_from_slice(&count.to_le_bytes());
        let err = read(&mut stream.as_slice()).unwrap_err();
        assert!(err.contains("一次只能贴"), "{count}: {err}");
    }
}

#[test]
fn a_lying_size_is_refused_without_allocating_what_it_claims() {
    // 宽高写成 8192×8192（刚好在上限里），数据却只有几个字节：读到一半报错，不会先要 256 MB
    let mut stream = bytes(&[one()], Options::default());
    stream[16..20].copy_from_slice(&8192u32.to_le_bytes());
    stream[20..24].copy_from_slice(&8192u32.to_le_bytes());
    let err = read(&mut stream.as_slice()).unwrap_err();
    assert!(err.contains("第 1 张") && err.contains("像素不全"), "{err}");
    // 超出上限的大小当场拒绝
    for (w, h) in [(8193u32, 8192u32), (0, 5), (5, 0), (u32::MAX, u32::MAX)] {
        let mut stream = bytes(&[one()], Options::default());
        stream[16..20].copy_from_slice(&w.to_le_bytes());
        stream[20..24].copy_from_slice(&h.to_le_bytes());
        let err = read(&mut stream.as_slice()).unwrap_err();
        assert!(err.contains("图的大小不对"), "{w}×{h}: {err}");
    }
}

#[test]
fn a_title_longer_than_the_limit_is_refused() {
    let mut stream = bytes(&[one()], Options::default());
    // 每张图的头从 16 开始，标题长度在头里的第 24 字节
    stream[40..44].copy_from_slice(&(MAX_TITLE as u32 + 1).to_le_bytes());
    let err = read(&mut stream.as_slice()).unwrap_err();
    assert!(err.contains("标题太长"), "{err}");
}

#[test]
fn odd_values_are_tamed_on_the_way_in() {
    let mut pin = one();
    pin.opacity = Some(3);
    pin.zoom = Some(250.0);
    let (got, _) = read(&mut bytes(&[pin], Options::default()).as_slice()).unwrap();
    assert_eq!(got[0].opacity, Some(crate::pin::geom::MIN_OPACITY));
    assert_eq!(got[0].zoom, Some(f64::from(MAX_MILLI) / 1000.0));
    // 不是数的倍率与零、负数的倍率当作没写
    for zoom in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        let mut pin = one();
        pin.zoom = Some(zoom);
        let (got, _) = read(&mut bytes(&[pin], Options::default()).as_slice()).unwrap();
        assert_eq!(got[0].zoom, None, "{zoom}");
    }
    // 大于 100 的不透明度压到 100，0 是没写
    let mut stream = bytes(&[one()], Options::default());
    stream[25] = 200;
    assert_eq!(
        read(&mut stream.as_slice()).unwrap().0[0].opacity,
        Some(100)
    );
    stream[25] = 0;
    assert_eq!(read(&mut stream.as_slice()).unwrap().0[0].opacity, None);
}

#[test]
fn a_long_title_is_cut_at_a_character_boundary() {
    let long: String = "贴".repeat(MAX_TITLE);
    let mut pin = one();
    pin.title = long.clone();
    let (got, _) = read(&mut bytes(&[pin], Options::default()).as_slice()).unwrap();
    assert!(got[0].title.len() <= MAX_TITLE);
    assert!(long.starts_with(&got[0].title));
    assert!(got[0].title.len() > MAX_TITLE - 4, "不该切掉太多");
}

#[test]
fn what_is_wrong_with_the_data_is_told_in_english_when_asked_to() {
    with_lang(Lang::En, || {
        // 说出来的话里不该有汉字与中文标点
        let said = |text: String| {
            assert!(!has_cjk(&text), "{text}");
            text
        };

        // 写的一头：张数与总大小
        let limit = format!("Only 1 to {MAX_PINS} images can be pinned at a time");
        let empty = write(&mut Vec::new(), &[], Options::default()).unwrap_err();
        assert_eq!(said(empty.to_string()), limit);
        let many: Vec<Pin> = (0..=MAX_PINS).map(|_| one()).collect();
        let err = write(&mut Vec::new(), &many, Options::default()).unwrap_err();
        assert_eq!(said(err.to_string()), limit);
        let each = || {
            Pin::new(
                Bitmap {
                    w: 8000,
                    h: 8000,
                    px: Vec::new(),
                    opaque: true,
                },
                "big",
            )
        };
        let err = write(
            &mut Vec::new(),
            &[each(), each(), each()],
            Options::default(),
        )
        .unwrap_err();
        assert_eq!(
            said(err.to_string()),
            "The images to pin are too large in total"
        );

        // 读的一头：不是我们的数据、版本不对、被截断
        let err = read(&mut [].as_slice()).unwrap_err();
        assert_eq!(
            said(err),
            "Cannot read the images to pin: unexpected end of data"
        );
        let err = read(&mut b"GIF89a, and then some more bytes".as_slice()).unwrap_err();
        assert_eq!(said(err), "The data handed over is not images to pin");
        let mut stream = bytes(&[one()], Options::default());
        stream[8] = VERSION + 1;
        let err = read(&mut stream.as_slice()).unwrap_err();
        assert_eq!(
            said(err),
            format!(
                "The program that handed over the images and the pin program are different \
                 versions ({} vs {VERSION})",
                VERSION + 1
            )
        );

        // 张数不对
        let mut stream = bytes(&[one()], Options::default());
        let count = MAX_PINS as u32 + 1;
        stream[12..16].copy_from_slice(&count.to_le_bytes());
        let err = read(&mut stream.as_slice()).unwrap_err();
        assert_eq!(
            said(err),
            format!("{count} images to pin, but only 1 to {MAX_PINS} can be pinned at a time")
        );

        // 头一张图就有毛病：数据被截断在图的头里、大小不对、数据比声称的短、标题太长
        let stream = bytes(&[one()], Options::default());
        let err = read(&mut &stream[..20]).unwrap_err();
        assert_eq!(
            said(err),
            "Image 1: Data is incomplete: unexpected end of data"
        );
        let mut bad_size = stream.clone();
        bad_size[16..20].copy_from_slice(&0u32.to_le_bytes());
        bad_size[20..24].copy_from_slice(&5u32.to_le_bytes());
        let err = read(&mut bad_size.as_slice()).unwrap_err();
        assert_eq!(said(err), "Image 1: The image size is wrong (0×5)");
        let mut lying = stream.clone();
        lying[16..20].copy_from_slice(&8192u32.to_le_bytes());
        lying[20..24].copy_from_slice(&8192u32.to_le_bytes());
        let err = read(&mut lying.as_slice()).unwrap_err();
        assert_eq!(
            said(err),
            "Image 1: Pixel data is incomplete: unexpected end of data"
        );
        let mut long_title = stream.clone();
        long_title[40..44].copy_from_slice(&(MAX_TITLE as u32 + 1).to_le_bytes());
        let err = read(&mut long_title.as_slice()).unwrap_err();
        assert_eq!(said(err), "Image 1: The title is too long");
    });
}

#[test]
fn damaged_streams_never_panic() {
    let mut pin = Pin::new(bitmap(4, 3, 1, false), "损坏");
    pin.at = Some((5, 6));
    pin.zoom = Some(1.5);
    pin.opacity = Some(60);
    let good = bytes(&[pin, one()], Options::default());
    for at in 0..good.len() {
        for mutated in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
            let mut stream = good.clone();
            stream[at] = mutated;
            // 读成功读失败都行，但不能 panic，读出来的东西也得守上限
            if let Ok((pins, _)) = read(&mut stream.as_slice()) {
                assert!(pins.len() <= MAX_PINS);
                for pin in &pins {
                    assert!(pin.check().is_ok(), "第 {at} 字节改成 {mutated:#x}");
                    assert_eq!(pin.bitmap.px.len(), pin.bitmap.w * pin.bitmap.h);
                }
            }
        }
    }
}

#[test]
fn pin_with_annotation_scene_roundtrips_wire_and_closed_history() {
    use crate::annotate::{BrushArea, GestureMods, Session, Tool};
    use crate::ui::text::Text;

    let base = bitmap(80, 60, 42, true);
    let mut s = Session::new((80, 60));
    let mut r = Text::new_gray();
    s.set_tool_with_base(Tool::Mosaic, &base);
    s.set_mosaic_area(BrushArea::Freehand);
    assert!(s.press_with_mods_and_base(
        (10.0, 20.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&base)
    ));
    s.drag_to_with_mods((50.0, 24.0), 40.0, GestureMods::default(), &mut r);
    s.release(&base);
    s.set_tool_with_base(Tool::Line, &base);
    assert!(s.press_with_mods_and_base(
        (12.0, 40.0),
        6.0,
        GestureMods::default(),
        1,
        &mut r,
        Some(&base)
    ));
    s.drag_to_with_mods((62.0, 46.0), 50.0, GestureMods::default(), &mut r);
    s.release(&base);
    s.finalize_with_base(&base);

    let scene = s.snapshot_scene_with_shadow(Some(&base), false);
    assert!(!scene.is_empty());

    let plain = Pin::new(base.clone(), "plain");
    let mut annotated = Pin::new(base.clone(), "annotated");
    annotated.scene = Some(scene.clone());

    let (got, _) = read(&mut bytes(&[plain, annotated.clone()], Options::default()).as_slice())
        .expect("wire read with scene");
    assert_eq!(got.len(), 2);
    assert!(got[0].scene.is_none());
    let decoded_scene = got[1].scene.as_ref().expect("scene must survive wire");
    assert_eq!(decoded_scene.ops.len(), scene.ops.len());

    let tmp = std::env::temp_dir().join(format!(
        "pikna-pin-history-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&tmp);
    let restored = crate::pin::history::roundtrip_in_dir(&tmp, vec![annotated]);
    let _ = std::fs::remove_dir_all(&tmp);
    assert_eq!(restored.len(), 1);
    assert!(restored[0].scene.is_some());
    assert_eq!(
        restored[0].scene.as_ref().unwrap().ops.len(),
        scene.ops.len()
    );
}
