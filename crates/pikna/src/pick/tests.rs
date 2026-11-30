use super::*;

fn px(r: u8, g: u8, b: u8, a: u8) -> Pixel {
    Pixel { r, g, b, a }
}

#[test]
fn an_opaque_pixel_reads_back_as_itself() {
    assert_eq!(
        Pixel::from_premultiplied(0xFF3A_7BD5),
        px(0x3A, 0x7B, 0xD5, 255)
    );
}

#[test]
fn a_translucent_pixel_is_divided_by_its_opacity() {
    // 一半不透明的 (255, 0, 128)：预乘之后红是 128、绿是 0、蓝是 64
    let p = Pixel::from_premultiplied(0x8080_0040);
    assert_eq!(p, px(255, 0, 128, 128));
    // 任何合法的预乘值（颜色不超过不透明度）除回去再乘回来，最多差 1（预乘取整留下的误差），不会溢出
    for a in 1..255_u32 {
        for c in 0..=a {
            let p = Pixel::from_premultiplied((a << 24) | (c << 16) | (c << 8) | c);
            assert_eq!(u32::from(p.a), a);
            assert_eq!((p.r, p.g), (p.b, p.b), "三个通道一样");
            let again = (u32::from(p.r) * a + 127) / 255;
            assert!(again.abs_diff(c) <= 1, "a={a} c={c} → {} → {again}", p.r);
        }
    }
}

#[test]
fn a_clear_pixel_has_no_colour() {
    let p = Pixel::from_premultiplied(0);
    assert_eq!(p, px(0, 0, 0, 0));
    assert!(p.is_clear());
    assert!(!px(0, 0, 0, 1).is_clear());
}

#[test]
fn the_three_writings_of_an_opaque_colour() {
    let p = px(58, 123, 213, 255);
    assert_eq!(p.hex(), "#3a7bd5");
    assert_eq!(p.rgb(), "rgb(58, 123, 213)");
    assert_eq!(p.hsl(), "hsl(215, 65%, 53%)");
    assert_eq!(p.text(Format::Hex), p.hex());
    assert_eq!(p.text(Format::Rgb), p.rgb());
    assert_eq!(p.text(Format::Hsl), p.hsl());
    // 黑白两端补足位数
    assert_eq!(px(0, 0, 0, 255).hex(), "#000000");
    assert_eq!(px(255, 255, 255, 255).hex(), "#ffffff");
}

#[test]
fn the_primary_colours_land_on_the_textbook_hsl() {
    for (c, want) in [
        ((255, 0, 0), (0, 100, 50)),
        ((255, 255, 0), (60, 100, 50)),
        ((0, 255, 0), (120, 100, 50)),
        ((0, 255, 255), (180, 100, 50)),
        ((0, 0, 255), (240, 100, 50)),
        ((255, 0, 255), (300, 100, 50)),
        ((255, 165, 0), (39, 100, 50)),
        // 灰色没有色相与饱和度
        ((0, 0, 0), (0, 0, 0)),
        ((255, 255, 255), (0, 0, 100)),
        ((128, 128, 128), (0, 0, 50)),
    ] {
        assert_eq!(px(c.0, c.1, c.2, 255).hsl_parts(), want, "{c:?}");
    }
    // 差一点点就转满一圈的红：四舍五入成 360 度，就是 0 度
    assert_eq!(px(255, 0, 1, 255).hsl_parts().0, 0);
    // 每个色相都落在 0～359
    for r in (0..=255).step_by(15) {
        for g in (0..=255).step_by(15) {
            for b in (0..=255).step_by(15) {
                let (h, s, l) = px(r, g, b, 255).hsl_parts();
                assert!(h < 360 && s <= 100 && l <= 100, "{r},{g},{b}");
            }
        }
    }
}

#[test]
fn a_translucent_colour_carries_its_opacity_in_every_writing() {
    let p = px(255, 0, 128, 128);
    assert_eq!(p.hex(), "#ff008080");
    assert_eq!(p.rgb(), "rgba(255, 0, 128, 0.5)");
    let hsl = p.hsl();
    assert!(hsl.starts_with("hsla(") && hsl.ends_with(", 0.5)"), "{hsl}");
    // 不透明度最多两位小数，不带多余的零
    assert_eq!(px(1, 2, 3, 64).rgb(), "rgba(1, 2, 3, 0.25)");
    assert_eq!(px(1, 2, 3, 1).rgb(), "rgba(1, 2, 3, 0)");
    assert_eq!(px(1, 2, 3, 254).rgb(), "rgba(1, 2, 3, 1)");
}

#[test]
fn the_format_is_a_lowercase_word_read_back_loosely() {
    for format in Format::ALL {
        assert_eq!(Format::from_key(format.key()), Some(format));
    }
    assert_eq!(Format::from_key("  HSL "), Some(Format::Hsl));
    assert_eq!(Format::from_key("Hex"), Some(Format::Hex));
    assert_eq!(Format::from_key("css"), None);
    assert_eq!(Format::from_key(""), None);
    assert_eq!(Format::default(), Format::Hex);
}

#[test]
fn the_readout_names_the_position_and_all_three_writings() {
    let p = px(58, 123, 213, 255);
    assert_eq!(
        p.readout(12, 345),
        "12, 345 · #3a7bd5 · rgb(58, 123, 213) · hsl(215, 65%, 53%)"
    );
    // 半透明的写法各自带上不透明度
    let glass = px(255, 0, 128, 128).readout(0, 0);
    assert!(
        glass.starts_with("0, 0 · #ff008080 · rgba(255, 0, 128, 0.5) · hsla("),
        "{glass}"
    );
    // 全透明的没有颜色可说，也不能让人以为是黑色
    let clear = px(0, 0, 0, 0).readout(7, 8);
    assert!(clear.starts_with("7, 8 · 透明"), "{clear}");
    assert!(!clear.contains('#') && !clear.contains("rgb"), "{clear}");
}

#[test]
fn the_solid_colour_leaves_the_opacity_out() {
    assert_eq!(px(58, 123, 213, 255).solid(), 0xFF3A_7BD5);
    assert_eq!(px(58, 123, 213, 10).solid(), 0xFF3A_7BD5);
    assert_eq!(px(0, 0, 0, 255).solid(), 0xFF00_0000);
}

#[test]
fn the_swatch_sits_below_and_right_of_the_pointer_when_there_is_room() {
    let (side, gap, win) = (30, 15, (800, 600));
    assert_eq!(swatch_origin((100.0, 200.0), side, gap, win), (115, 215));
    // 指针坐标是小数：四舍五入
    assert_eq!(swatch_origin((100.4, 200.6), side, gap, win), (115, 216));
    // 刚好贴着右边、下边放得下
    assert_eq!(swatch_origin((755.0, 555.0), side, gap, win), (770, 570));
}

#[test]
fn the_swatch_flips_to_the_other_side_when_the_edge_is_in_the_way() {
    let (side, gap, win) = (30, 15, (800, 600));
    // 右边多一个像素就放不下：翻到指针左边
    assert_eq!(swatch_origin((756.0, 200.0), side, gap, win), (711, 215));
    // 下边同理：翻到指针上边
    assert_eq!(swatch_origin((100.0, 556.0), side, gap, win), (115, 511));
    // 右下角：两边都翻
    assert_eq!(swatch_origin((790.0, 590.0), side, gap, win), (745, 545));
    // 翻过去也不会跑出窗口的左上
    assert_eq!(swatch_origin((20.0, 10.0), side, gap, (40, 30)), (0, 0));
}

#[test]
fn the_swatch_never_starts_outside_the_window() {
    let (side, gap) = (30, 15);
    for win in [(20, 20), (60, 60), (800, 600)] {
        for x in (0..win.0).step_by(7) {
            for y in (0..win.1).step_by(7) {
                let (ox, oy) = swatch_origin((f64::from(x), f64::from(y)), side, gap, win);
                assert!(ox >= 0 && oy >= 0, "{win:?} {x},{y} → {ox},{oy}");
                // 窗口放得下色卡时，色卡整块在窗口里
                if win.0 >= side && win.1 >= side {
                    assert!(
                        ox + side <= win.0 && oy + side <= win.1,
                        "{win:?} {x},{y} → {ox},{oy}"
                    );
                }
            }
        }
    }
}

/// 2×2 的图：左上红、右上绿、左下蓝、右下半透明白。
fn four_pixels() -> Bitmap {
    Bitmap::from_argb(
        2,
        2,
        vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0x8080_8080],
        false,
    )
}

#[test]
fn a_sample_reads_the_source_pixel_under_the_pointer_at_any_zoom() {
    let bmp = four_pixels();
    // 放大 10 倍、图左上角在窗口 (30, 20)：每个像素是 10×10 的一块
    let view = View {
        zoom: 10.0,
        ox: 30.0,
        oy: 20.0,
    };
    let (at, p) = sample(&bmp, view, (30.0, 20.0)).unwrap();
    assert_eq!((at, p), ((0, 0), px(255, 0, 0, 255)));
    assert_eq!(sample(&bmp, view, (39.9, 29.9)).unwrap().0, (0, 0));
    assert_eq!(sample(&bmp, view, (40.0, 20.0)).unwrap().0, (1, 0));
    assert_eq!(
        sample(&bmp, view, (31.0, 35.0)).unwrap().1,
        px(0, 0, 255, 255)
    );
    // 半透明的白：预乘的 0x80 除回不透明度 0x80，是 255
    let (at, p) = sample(&bmp, view, (45.0, 35.0)).unwrap();
    assert_eq!((at, p), ((1, 1), px(255, 255, 255, 128)));
}

#[test]
fn zoomed_out_one_window_pixel_covers_several_and_the_one_under_the_pointer_wins() {
    // 4×4，每个像素的蓝色分量就是它的序号
    let bmp = Bitmap::from_argb(4, 4, (0..16).map(|i| 0xFF00_0000 | i).collect(), true);
    let small = View {
        zoom: 0.5,
        ox: 0.0,
        oy: 0.0,
    };
    let (at, p) = sample(&bmp, small, (1.5, 0.5)).unwrap();
    assert_eq!((at, p.b), ((3, 1), 7));
    assert_eq!(sample(&bmp, small, (0.0, 0.0)).unwrap().0, (0, 0));
    assert_eq!(sample(&bmp, small, (1.99, 1.99)).unwrap().0, (3, 3));
    assert_eq!(sample(&bmp, small, (2.0, 1.0)), None);
}

#[test]
fn a_sample_outside_the_picture_is_nothing() {
    let bmp = four_pixels();
    let view = View {
        zoom: 10.0,
        ox: 30.0,
        oy: 20.0,
    };
    for p in [
        (29.9, 25.0),
        (25.0, 20.0),
        (30.0, 19.9),
        (50.0, 25.0),
        (35.0, 40.0),
        (-5.0, -5.0),
        (f64::NAN, 25.0),
    ] {
        assert_eq!(sample(&bmp, view, p), None, "{p:?}");
    }
    // 最后一个像素的右下角还在图里，再过去一点就出去了
    assert!(sample(&bmp, view, (49.99, 39.99)).is_some());
}
