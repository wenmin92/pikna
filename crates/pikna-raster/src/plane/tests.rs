use super::*;

/// 一个像素的位图。
fn one(argb: u32) -> Bitmap {
    Bitmap::from_argb(1, 1, vec![argb], argb >> 24 == 255)
}

fn grey(v: u32) -> u32 {
    0xFF00_0000 | (v * 0x0001_0101)
}

#[test]
fn each_channel_of_an_opaque_pixel_becomes_a_grey() {
    let bmp = one(0xFF20_4080);
    assert_eq!(bmp.plane(Plane::Red, false).px, [grey(0x20)]);
    assert_eq!(bmp.plane(Plane::Green, false).px, [grey(0x40)]);
    assert_eq!(bmp.plane(Plane::Blue, false).px, [grey(0x80)]);
    assert_eq!(bmp.plane(Plane::Alpha, false).px, [grey(0xFF)]);
}

#[test]
fn the_result_is_always_opaque_and_the_same_size() {
    let bmp = Bitmap::from_argb(3, 2, vec![0x4010_2030; 6], false);
    for plane in Plane::ALL {
        for tinted in [false, true] {
            let out = bmp.plane(plane, tinted);
            assert_eq!((out.w, out.h), (3, 2));
            assert!(out.opaque, "{plane:?}");
            assert!(out.px.iter().all(|p| p >> 24 == 255), "{plane:?}");
        }
    }
}

#[test]
fn a_translucent_pixel_shows_its_real_value_not_the_premultiplied_one() {
    // 预乘的 (a=0x80, r=0x40, g=0x20, b=0x10)：还原后红 0x80、绿 0x40、蓝 0x20
    let bmp = one(0x8040_2010);
    assert_eq!(bmp.plane(Plane::Red, false).px, [grey(0x80)]);
    assert_eq!(bmp.plane(Plane::Green, false).px, [grey(0x40)]);
    assert_eq!(bmp.plane(Plane::Blue, false).px, [grey(0x20)]);
    assert_eq!(bmp.plane(Plane::Alpha, false).px, [grey(0x80)]);
}

#[test]
fn a_fully_transparent_pixel_has_no_colour_and_no_opacity() {
    let bmp = one(0x0000_0000);
    for plane in Plane::ALL {
        assert_eq!(bmp.plane(plane, false).px, [grey(0)], "{plane:?}");
    }
}

#[test]
fn an_opaque_picture_has_a_white_alpha_channel() {
    let bmp = Bitmap::from_argb(2, 2, vec![0xFF12_3456; 4], true);
    assert!(bmp
        .plane(Plane::Alpha, false)
        .px
        .iter()
        .all(|&p| p == grey(255)));
}

#[test]
fn tinted_keeps_only_that_colour_and_leaves_alpha_grey() {
    let bmp = one(0xFF20_4080);
    assert_eq!(bmp.plane(Plane::Red, true).px, [0xFF20_0000]);
    assert_eq!(bmp.plane(Plane::Green, true).px, [0xFF00_4000]);
    assert_eq!(bmp.plane(Plane::Blue, true).px, [0xFF00_0080]);
    // 透明度没有颜色：开着“本色”也是灰度
    let half = one(0x8040_2010);
    assert_eq!(half.plane(Plane::Alpha, true).px, [grey(0x80)]);
}

#[test]
fn the_original_bitmap_is_left_alone() {
    let bmp = Bitmap::from_argb(2, 1, vec![0xFF01_0203, 0x8001_0203], false);
    let before = bmp.px.clone();
    let _ = bmp.plane(Plane::Green, true);
    assert_eq!(bmp.px, before);
    assert!(!bmp.opaque);
}

#[test]
fn an_empty_bitmap_comes_back_empty() {
    let bmp = Bitmap::from_argb(0, 0, Vec::new(), true);
    let out = bmp.plane(Plane::Red, false);
    assert_eq!((out.w, out.h, out.px.len()), (0, 0, 0));
}

#[test]
fn rows_are_each_worked_out_on_their_own() {
    // 够多的行，让并行分段真的分开；每个像素都不一样
    let (w, h) = (37, 211);
    let px: Vec<u32> = (0..w * h)
        .map(|i| {
            let a = (i % 256) as u32;
            let c = |k: u32| (i as u32).wrapping_mul(k) % (a + 1);
            a << 24 | c(7) << 16 | c(13) << 8 | c(29)
        })
        .collect();
    let bmp = Bitmap::from_argb(w, h, px.clone(), false);
    for plane in Plane::ALL {
        let out = bmp.plane(plane, false);
        for (i, (&p, &o)) in px.iter().zip(&out.px).enumerate() {
            let a = p >> 24;
            let level = match plane {
                Plane::Alpha => a,
                other => unpremultiply((p >> other.shift()) & 0xFF, a),
            };
            assert_eq!(o, grey(level), "{plane:?} 第 {i} 个像素");
        }
    }
}
