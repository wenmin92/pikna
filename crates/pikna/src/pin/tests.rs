use super::*;
use crate::i18n::{with_lang, Lang};

#[test]
fn a_new_pin_is_actual_size_in_the_middle_of_the_screen() {
    let pin = Pin::new(Bitmap::from_argb(2, 1, vec![0xFF00_0000; 2], true), "贴");
    assert_eq!(pin.title, "贴");
    assert_eq!((pin.at, pin.zoom, pin.opacity), (None, None, None));
    assert!(pin.check().is_ok());
}

#[test]
fn the_default_pin_is_opaque_bordered_and_on_top() {
    assert_eq!(
        Options::default(),
        Options {
            opacity: 100,
            border: true,
            on_top: true
        }
    );
}

#[test]
fn the_size_limit_is_stated_in_ten_thousands_of_pixels() {
    let big = Pin::new(
        Bitmap {
            w: 20_000,
            h: 20_000,
            px: Vec::new(),
            opaque: true,
        },
        "大",
    );
    let why = big.check().unwrap_err();
    assert!(
        why.contains("20000×20000") && why.contains("6710 万"),
        "{why}"
    );
}

#[test]
fn the_size_limit_is_stated_in_megapixels_in_english() {
    let bitmap = |w, h| Bitmap {
        w,
        h,
        px: Vec::new(),
        opaque: true,
    };
    with_lang(Lang::En, || {
        // 同一个上限，中文数“万”，英文数百万像素：数连同单位一起按语言取
        let why = Pin::new(bitmap(20_000, 20_000), "big").check().unwrap_err();
        assert_eq!(
            why,
            "The image is too large (20000×20000 pixels); a pinned image can have at most 67 megapixels"
        );
        let empty = Pin::new(bitmap(0, 5), "empty").check().unwrap_err();
        assert_eq!(empty, "The image is empty");
    });
}
