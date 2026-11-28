use super::*;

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
