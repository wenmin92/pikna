use super::blur::{self, box_radius, BoxPass};
use super::{Adjust, Channel, Fx, SHIFTS};
use crate::Bitmap;

// ---------- 测试用的图与断言 ----------

/// 确定性的伪随机数（xorshift64），测试里不引入 rand。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

/// 杂色图。`translucent` 时夹杂全透明、全不透明与各种半透明像素。
pub(super) fn noise(w: usize, h: usize, seed: u64, translucent: bool) -> Bitmap {
    let mut rng = Rng(seed);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for _ in 0..w * h {
        let v = rng.next();
        let a = if translucent {
            match v >> 30 {
                0 => 0,
                1 => 255,
                _ => (v >> 22) as u8,
            }
        } else {
            255
        };
        rgba.extend_from_slice(&[v as u8, (v >> 8) as u8, (v >> 16) as u8, a]);
    }
    Bitmap::from_rgba8(w, h, &rgba)
}

pub(super) fn solid(w: usize, h: usize, argb: u32) -> Bitmap {
    Bitmap::from_argb(w, h, vec![argb; w * h], argb >> 24 == 255)
}

fn gray_image(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Bitmap {
    let gray: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| f(x, y))
        .collect();
    Bitmap::from_gray8(w, h, &gray)
}

pub(super) fn rgb_at(b: &Bitmap, x: usize, y: usize) -> (u32, u32, u32) {
    let p = b.px[y * b.w + x];
    ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF)
}

/// 蓝色通道（灰度图三个通道相同，拿一个就够）。
fn blue(b: &Bitmap) -> Vec<u32> {
    b.px.iter().map(|p| p & 0xFF).collect()
}

pub(super) fn assert_premultiplied(b: &Bitmap) {
    for (i, &p) in b.px.iter().enumerate() {
        let a = p >> 24;
        assert!(
            SHIFTS[1..].iter().all(|&s| (p >> s) & 0xFF <= a),
            "像素 {i}：{p:#010x} 的颜色超过了 alpha"
        );
    }
}

fn assert_alpha_kept(before: &Bitmap, after: &Bitmap) {
    assert_eq!((before.w, before.h), (after.w, after.h));
    for (i, (a, b)) in before.px.iter().zip(&after.px).enumerate() {
        assert_eq!(a >> 24, b >> 24, "像素 {i} 的 alpha 变了");
    }
}

fn every_effect() -> Vec<Fx> {
    vec![
        Fx::Adjust(Adjust {
            brightness: 20,
            contrast: 30,
            gamma: 150,
            saturation: 40,
            hue: 25,
        }),
        Fx::Blur { radius: 25 },
        Fx::Sharpen {
            amount: 150,
            radius: 15,
            threshold: 3,
        },
        Fx::Grayscale,
        Fx::Sepia,
        Fx::Invert,
        Fx::Emboss,
        Fx::Edges,
        Fx::Pixelate { block: 4 },
        Fx::Posterize { levels: 5 },
        Fx::Equalize,
        Fx::Denoise {
            radius: 2,
            amount: 80,
        },
        Fx::SoftFocus {
            radius: 30,
            amount: 60,
        },
        Fx::Diffuse { distance: 3 },
        Fx::OilPaint {
            radius: 2,
            levels: 12,
        },
        Fx::Tint {
            hue: 35,
            density: 40,
        },
        Fx::Recolor {
            hue: 0,
            range: 90,
            shift: 80,
            saturation: 20,
            lightness: -10,
        },
        Fx::Levels {
            channel: Channel::Green,
            black: 30,
            white: 220,
            gamma: 140,
        },
        Fx::AutoLevels,
        Fx::Tone {
            shadows: 40,
            highlights: -30,
        },
        Fx::Balance {
            red: 30,
            green: -20,
            blue: 50,
        },
    ]
}

/// 取一块来算、结果与整幅图上不一致的滤镜：扩散的随机数只看块内坐标，均衡化与自动色阶要看全图的直方图。
/// 它们不走实时预览（没有参数，扩散的预览只求分布一样），逐像素比较没有意义。
fn is_not_tileable(fx: Fx) -> bool {
    matches!(fx, Fx::Diffuse { .. } | Fx::Equalize | Fx::AutoLevels)
}

/// 会改 alpha 的滤镜：模糊与马赛克把邻居的 alpha 混了进来，扩散与油画把像素整个挪走。
fn moves_alpha(fx: Fx) -> bool {
    matches!(
        fx,
        Fx::Blur { .. } | Fx::Pixelate { .. } | Fx::Diffuse { .. } | Fx::OilPaint { .. }
    )
}

// ---------- 通用性质 ----------

#[test]
fn neutral_parameters_change_nothing() {
    let img = noise(9, 7, 1, true);
    for fx in [
        Fx::Adjust(Adjust::NEUTRAL),
        Fx::Blur { radius: 0 },
        Fx::Sharpen {
            amount: 0,
            radius: 20,
            threshold: 0,
        },
        Fx::Sharpen {
            amount: 100,
            radius: 0,
            threshold: 0,
        },
        Fx::Pixelate { block: 1 },
        Fx::Pixelate { block: 0 },
        Fx::Posterize { levels: 256 },
        Fx::Denoise {
            radius: 0,
            amount: 100,
        },
        Fx::Denoise {
            radius: 3,
            amount: 0,
        },
        Fx::SoftFocus {
            radius: 0,
            amount: 50,
        },
        Fx::SoftFocus {
            radius: 40,
            amount: 0,
        },
        Fx::Diffuse { distance: 0 },
        Fx::OilPaint {
            radius: 0,
            levels: 20,
        },
        Fx::Tint {
            hue: 100,
            density: 0,
        },
        Fx::Recolor {
            hue: 0,
            range: 60,
            shift: 0,
            saturation: 0,
            lightness: 0,
        },
        Fx::Levels {
            channel: Channel::All,
            black: 0,
            white: 255,
            gamma: 100,
        },
        // 白点超出 255 照 255 算，也就是没有改动
        Fx::Levels {
            channel: Channel::Blue,
            black: 0,
            white: 4000,
            gamma: 100,
        },
        Fx::Tone {
            shadows: 0,
            highlights: 0,
        },
        Fx::Balance {
            red: 0,
            green: 0,
            blue: 0,
        },
    ] {
        assert!(fx.is_noop(), "{fx:?}");
        assert_eq!(fx.apply(&img, 1.0).px, img.px, "{fx:?}");
    }
    for fx in every_effect() {
        assert!(!fx.is_noop(), "{fx:?}");
    }
}

#[test]
fn every_effect_keeps_size_flags_and_the_premultiplied_invariant() {
    for translucent in [false, true] {
        let img = noise(37, 23, 7, translucent);
        assert_eq!(img.opaque, !translucent);
        for fx in every_effect() {
            let out = fx.apply(&img, 1.0);
            assert_eq!((out.w, out.h), (img.w, img.h), "{fx:?}");
            assert_eq!(out.px.len(), img.px.len(), "{fx:?}");
            assert_premultiplied(&out);
            if !translucent {
                assert!(out.opaque, "{fx:?}");
                assert!(out.px.iter().all(|p| p >> 24 == 255), "{fx:?}");
            }
        }
    }
}

#[test]
fn effects_that_do_not_mix_or_move_pixels_keep_alpha() {
    let img = noise(37, 23, 8, true);
    for fx in every_effect() {
        if moves_alpha(fx) {
            continue;
        }
        assert_alpha_kept(&img, &fx.apply(&img, 1.0));
    }
}

#[test]
fn tiny_and_thin_images_do_not_panic() {
    for (w, h) in [(1, 1), (1, 9), (9, 1), (2, 2), (3, 2)] {
        let img = noise(w, h, 2, true);
        for fx in every_effect() {
            let out = fx.apply(&img, 1.0);
            assert_eq!((out.w, out.h), (w, h), "{fx:?}");
            assert_premultiplied(&out);
        }
        // 半径远大于图像
        let out = Fx::Blur { radius: 2000 }.apply(&img, 1.0);
        assert_eq!((out.w, out.h), (w, h));
        assert_premultiplied(&out);
    }
    let empty = Bitmap::from_argb(0, 0, vec![], true);
    for fx in every_effect() {
        assert!(fx.apply(&empty, 1.0).px.is_empty(), "{fx:?}");
    }
}

#[test]
fn pixel_parameters_are_in_original_pixels_and_follow_the_scale() {
    let img = noise(40, 30, 5, true);
    // 缩小到一半的代理上，半径、方块也减半
    assert_eq!(
        Fx::Blur { radius: 20 }.apply(&img, 0.5).px,
        Fx::Blur { radius: 10 }.apply(&img, 1.0).px
    );
    assert_eq!(
        Fx::Pixelate { block: 8 }.apply(&img, 0.5).px,
        Fx::Pixelate { block: 4 }.apply(&img, 1.0).px
    );
    // 不合法的比例当作 1
    let full = Fx::Blur { radius: 20 }.apply(&img, 1.0).px;
    for scale in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            Fx::Blur { radius: 20 }.apply(&img, scale).px,
            full,
            "{scale}"
        );
    }
}

// ---------- 逐像素的滤镜 ----------

#[test]
fn grayscale_uses_the_601_luma_weights() {
    let img = Bitmap::from_rgb8(4, 1, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    let out = img.filtered(Fx::Grayscale, 1.0);
    let got: Vec<_> = (0..4).map(|x| rgb_at(&out, x, 0)).collect();
    assert_eq!(
        got,
        [(76, 76, 76), (150, 150, 150), (29, 29, 29), (255, 255, 255)]
    );
}

#[test]
fn sepia_tints_grays_warm() {
    let img = Bitmap::from_rgb8(3, 1, &[0, 0, 0, 100, 100, 100, 255, 255, 255]);
    let out = Fx::Sepia.apply(&img, 1.0);
    assert_eq!(rgb_at(&out, 0, 0), (0, 0, 0));
    assert_eq!(rgb_at(&out, 1, 0), (135, 120, 94));
    assert_eq!(rgb_at(&out, 2, 0), (255, 255, 239));
}

#[test]
fn invert_flips_colors_and_is_its_own_inverse() {
    let one = Bitmap::from_rgb8(1, 1, &[10, 20, 30]);
    assert_eq!(rgb_at(&Fx::Invert.apply(&one, 1.0), 0, 0), (245, 235, 225));
    let img = noise(31, 17, 3, false);
    let twice = Fx::Invert.apply(&Fx::Invert.apply(&img, 1.0), 1.0);
    assert_eq!(twice.px, img.px);
}

#[test]
fn translucent_pixels_are_inverted_in_straight_color() {
    // 非预乘 (255,0,0,128) → 反色 (0,255,255,128) → 预乘 (0,128,128)；全透明仍是 0
    let img = Bitmap::from_rgba8(2, 1, &[255, 0, 0, 128, 255, 0, 0, 0]);
    let out = Fx::Invert.apply(&img, 1.0);
    assert_eq!(out.px[0], 0x8000_8080);
    assert_eq!(out.px[1], 0);
}

#[test]
fn posterize_keeps_evenly_spaced_levels() {
    let ramp = gray_image(256, 1, |x, _| x as u8);
    let two = blue(&Fx::Posterize { levels: 2 }.apply(&ramp, 1.0));
    assert!(two.iter().all(|&v| v == 0 || v == 255));
    let four = blue(&Fx::Posterize { levels: 4 }.apply(&ramp, 1.0));
    assert!(four.iter().all(|v| [0, 85, 170, 255].contains(v)));
    assert!(four.windows(2).all(|w| w[0] <= w[1]), "应单调不减");
    // 分界在 42.5 与 127.5
    let at = |i: usize| four[i];
    assert_eq!(
        [at(0), at(42), at(43), at(127), at(128), at(255)],
        [0, 0, 85, 85, 170, 255]
    );
}

// ---------- 色彩校正 ----------

/// 灰度渐变 0..=255 过一遍色彩校正，返回每个色阶的结果。
fn ramp_through(a: Adjust) -> Vec<u32> {
    let ramp = gray_image(256, 1, |x, _| x as u8);
    blue(&Fx::Adjust(a).apply(&ramp, 1.0))
}

#[test]
fn brightness_shifts_levels() {
    let up = ramp_through(Adjust {
        brightness: 50,
        ..Adjust::NEUTRAL
    });
    let down = ramp_through(Adjust {
        brightness: -50,
        ..Adjust::NEUTRAL
    });
    // ±50 对应 ±63.75 个色阶
    assert_eq!((up[100], down[100]), (164, 36));
    assert_eq!((up[255], down[0]), (255, 0));
}

#[test]
fn contrast_stretches_around_mid_gray() {
    let more = ramp_through(Adjust {
        contrast: 50,
        ..Adjust::NEUTRAL
    });
    let less = ramp_through(Adjust {
        contrast: -50,
        ..Adjust::NEUTRAL
    });
    assert_eq!((more[128], less[128]), (128, 128));
    assert_eq!((more[140], more[116]), (155, 101));
    assert_eq!((less[200], less[60]), (160, 98));
}

#[test]
fn gamma_bends_the_midtones_but_not_the_ends() {
    let bright = ramp_through(Adjust {
        gamma: 200,
        ..Adjust::NEUTRAL
    });
    let dark = ramp_through(Adjust {
        gamma: 50,
        ..Adjust::NEUTRAL
    });
    assert_eq!((bright[0], bright[64], bright[255]), (0, 128, 255));
    assert_eq!((dark[0], dark[128], dark[255]), (0, 64, 255));
}

#[test]
fn tone_curve_never_reverses_the_order_of_levels() {
    for (brightness, contrast, gamma) in [
        (100, 100, 300),
        (-100, 100, 10),
        (60, -100, 100),
        (-30, 80, 250),
        (0, 100, 100),
        (0, -100, 30),
    ] {
        let out = ramp_through(Adjust {
            brightness,
            contrast,
            gamma,
            ..Adjust::NEUTRAL
        });
        assert!(
            out.windows(2).all(|w| w[0] <= w[1]),
            "{brightness} {contrast} {gamma}: {out:?}"
        );
    }
}

#[test]
fn out_of_range_parameters_are_clamped_not_trusted() {
    let wild = Adjust {
        brightness: 10_000,
        contrast: -10_000,
        gamma: 0,
        saturation: 10_000,
        hue: 100_000,
    };
    let tame = Adjust {
        brightness: 100,
        contrast: -100,
        gamma: 10,
        saturation: 100,
        hue: 180,
    };
    let img = noise(20, 20, 6, false);
    assert_eq!(
        Fx::Adjust(wild).apply(&img, 1.0).px,
        Fx::Adjust(tame).apply(&img, 1.0).px
    );
}

#[test]
fn zero_saturation_is_gray_and_grays_survive_any_hue_or_saturation() {
    let img = Bitmap::from_rgb8(1, 1, &[200, 100, 50]);
    let out = Fx::Adjust(Adjust {
        saturation: -100,
        ..Adjust::NEUTRAL
    })
    .apply(&img, 1.0);
    let (r, g, b) = rgb_at(&out, 0, 0);
    assert!(r == g && g == b, "{r} {g} {b}");
    // 0.213·200 + 0.715·100 + 0.072·50 = 117.7
    assert_eq!(r, 118);

    let grays = gray_image(256, 1, |x, _| x as u8);
    for adjust in [
        Adjust {
            saturation: 100,
            ..Adjust::NEUTRAL
        },
        Adjust {
            hue: 120,
            ..Adjust::NEUTRAL
        },
        Adjust {
            saturation: -40,
            hue: -70,
            ..Adjust::NEUTRAL
        },
    ] {
        let out = Fx::Adjust(adjust).apply(&grays, 1.0);
        for x in 0..256 {
            let (r, g, b) = rgb_at(&out, x, 0);
            assert!(
                [r, g, b].iter().all(|&c| c.abs_diff(x as u32) <= 1),
                "{adjust:?}: 灰 {x} → {r} {g} {b}"
            );
        }
    }
}

#[test]
fn half_turn_of_hue_sends_red_to_cyan() {
    let img = Bitmap::from_rgb8(1, 1, &[255, 0, 0]);
    let out = Fx::Adjust(Adjust {
        hue: 180,
        ..Adjust::NEUTRAL
    })
    .apply(&img, 1.0);
    let (r, g, b) = rgb_at(&out, 0, 0);
    assert_eq!(r, 0);
    assert!(g.abs_diff(109) <= 1 && b.abs_diff(109) <= 1, "{g} {b}");
}

#[test]
fn opposite_hue_rotations_cancel_out_for_muted_colors() {
    let img = Bitmap::from_rgb8(1, 1, &[120, 100, 80]);
    let rotate = |bmp: &Bitmap, hue| {
        Fx::Adjust(Adjust {
            hue,
            ..Adjust::NEUTRAL
        })
        .apply(bmp, 1.0)
    };
    let (r, g, b) = rgb_at(&rotate(&rotate(&img, 60), -60), 0, 0);
    assert!(
        r.abs_diff(120) <= 3 && g.abs_diff(100) <= 3 && b.abs_diff(80) <= 3,
        "{r} {g} {b}"
    );
}

// ---------- 模糊 ----------

/// 一趟盒式模糊（逐像素直接求和，对照用）：窗口外取最近的像素。
fn naive_pass(src: &Bitmap, horizontal: bool, pass: BoxPass) -> Bitmap {
    let (w, h) = (src.w as isize, src.h as isize);
    let rad = pass.radius as isize;
    let mut px = Vec::with_capacity(src.px.len());
    for y in 0..h {
        for x in 0..w {
            let at = |d: isize| {
                let (sx, sy) = if horizontal {
                    ((x + d).clamp(0, w - 1), y)
                } else {
                    (x, (y + d).clamp(0, h - 1))
                };
                src.px[(sy * w + sx) as usize]
            };
            let mut out = 0u32;
            for s in SHIFTS {
                let ch = |p: u32| u64::from((p >> s) & 0xFF);
                let mut sum: u64 = (-rad..=rad).map(|d| ch(at(d)) * pass.ww).sum();
                sum += (ch(at(-rad - 1)) + ch(at(rad + 1))) * pass.fw;
                out |= (((sum + (1 << 23)) >> 24).min(255) as u32) << s;
            }
            px.push(out);
        }
    }
    Bitmap {
        w: src.w,
        h: src.h,
        px,
        opaque: src.opaque,
    }
}

/// 浮点的可分离高斯模糊（边缘取最近像素），对照用；`src` 是单通道。
fn float_gaussian(src: &[f64], w: usize, h: usize, sigma: f64) -> Vec<f64> {
    let r = (sigma * 4.0).ceil() as isize;
    let kernel: Vec<f64> = (-r..=r)
        .map(|k| {
            let k = k as f64;
            (-(k * k) / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let total: f64 = kernel.iter().sum();
    let pass = |buf: &[f64], dx: isize, dy: isize| -> Vec<f64> {
        let at = |x: isize, y: isize| {
            buf[y.clamp(0, h as isize - 1) as usize * w + x.clamp(0, w as isize - 1) as usize]
        };
        let mut out = Vec::with_capacity(buf.len());
        for y in 0..h as isize {
            for x in 0..w as isize {
                let sum: f64 = kernel
                    .iter()
                    .zip(-r..=r)
                    .map(|(k, d)| k * at(x + d * dx, y + d * dy))
                    .sum();
                out.push(sum / total);
            }
        }
        out
    };
    pass(&pass(src, 1, 0), 0, 1)
}

#[test]
fn box_weights_add_up_and_three_passes_have_the_requested_variance() {
    for sigma in [0.5, 1.0, 2.5, 7.3, 20.0, 150.0] {
        let pass = BoxPass::new(box_radius(sigma, 3));
        let r = pass.radius as i64;
        let total = (2 * r + 1) as u64 * pass.ww + 2 * pass.fw;
        // 整除会丢掉最多 1，无伤大雅
        assert!(total.abs_diff(1 << 24) <= 1, "σ={sigma}: {total}");
        let inner: f64 = (-r..=r).map(|k| (k * k) as f64).sum::<f64>() * pass.ww as f64;
        let edge = 2.0 * ((r + 1) * (r + 1)) as f64 * pass.fw as f64;
        let variance = 3.0 * (inner + edge) / f64::from(1u32 << 24);
        assert!(
            (variance / (sigma * sigma) - 1.0).abs() < 1e-3,
            "σ={sigma}: 方差 {variance}"
        );
    }
}

#[test]
fn gaussian_matches_a_direct_implementation_even_with_threads() {
    // 小图单线程；420×330 超过并行阈值，分行带多线程
    for (w, h, sigma, translucent) in [
        (23, 17, 1.7, true),
        (11, 40, 6.0, false),
        (420, 330, 3.0, true),
    ] {
        let img = noise(w, h, 11, translucent);
        let pass = BoxPass::new(box_radius(sigma, 3));
        let mut want = img.clone();
        for horizontal in [true, true, true, false, false, false] {
            want = naive_pass(&want, horizontal, pass);
        }
        let got = blur::gaussian(&img, sigma);
        assert_eq!(got.opaque, img.opaque);
        assert!(got.px == want.px, "{w}×{h} σ={sigma}");
    }
}

#[test]
fn gaussian_stays_close_to_the_true_gaussian() {
    let (w, h) = (64, 64);
    let img = gray_image(w, h, |x, y| {
        if (20..44).contains(&x) && (20..44).contains(&y) {
            200
        } else {
            0
        }
    });
    let src: Vec<f64> = blue(&img).iter().map(|&v| f64::from(v)).collect();
    for sigma in [1.5, 3.0, 5.0] {
        let got = blue(&blur::gaussian(&img, sigma));
        let want = float_gaussian(&src, w, h, sigma);
        let worst = got
            .iter()
            .zip(&want)
            .map(|(&g, &x)| (f64::from(g) - x).abs())
            .fold(0.0, f64::max);
        assert!(worst <= 4.0, "σ={sigma}：最大偏差 {worst}");
    }
}

#[test]
fn gaussian_rounds_exact_halves_like_pillow() {
    // σ=1 时三趟盒式模糊的权重恰是 2/3、1/6，大量像素正好落在“差半格”上，
    // 往哪边进位取决于权重末位的取整方式。期望值取自 Pillow 的 `GaussianBlur(1.0)`。
    let row = [
        0u8, 255, 0, 100, 37, 200, 9, 9, 250, 1, 128, 64, 191, 3, 77, 77,
    ];
    let want = [
        74u32, 110, 87, 75, 88, 99, 69, 76, 113, 95, 92, 103, 105, 73, 66, 73,
    ];
    let img = gray_image(row.len(), 5, |x, _| row[x]);
    let out = blue(&blur::gaussian(&img, 1.0));
    assert_eq!(&out[2 * row.len()..3 * row.len()], &want);
}

#[test]
fn blur_leaves_flat_areas_alone_and_spreads_an_impulse_symmetrically() {
    for argb in [0xFF40_8020u32, 0x8040_2010, 0] {
        let flat = solid(19, 13, argb);
        assert_eq!(
            Fx::Blur { radius: 35 }.apply(&flat, 1.0).px,
            flat.px,
            "{argb:#x}"
        );
    }
    // 小于 0.05 像素的模糊等于没模糊
    let img = noise(8, 8, 12, true);
    assert_eq!(blur::gaussian(&img, 0.01).px, img.px);

    let n = 31;
    let impulse = gray_image(n, n, |x, y| if (x, y) == (15, 15) { 255 } else { 0 });
    let out = blue(&blur::gaussian(&impulse, 2.0));
    let v = |x: usize, y: usize| out[y * n + x];
    for d in 0..8 {
        for e in 0..8 {
            let four = [
                v(15 + d, 15 + e),
                v(15 - d, 15 + e),
                v(15 + d, 15 - e),
                v(15 - d, 15 - e),
            ];
            assert!(four.iter().all(|&x| x == four[0]), "({d},{e}): {four:?}");
        }
    }
    assert!(v(15, 15) > v(16, 15) && v(16, 15) > v(18, 15) && v(18, 15) > 0);
    // 能量基本守恒（每趟取整会有点出入）
    let total: u32 = out.iter().sum();
    assert!((200..=300).contains(&total), "{total}");
}

// ---------- 锐化 ----------

#[test]
fn sharpen_exaggerates_edges_but_leaves_flat_areas() {
    let step = gray_image(40, 8, |x, _| if x < 20 { 80 } else { 160 });
    let out = Fx::Sharpen {
        amount: 200,
        radius: 20,
        threshold: 0,
    }
    .apply(&step, 1.0);
    let row = &blue(&out)[..40];
    assert_eq!((row[0], row[39]), (80, 160));
    assert!(row[19] < 80, "暗侧应该下冲：{}", row[19]);
    assert!(row[20] > 160, "亮侧应该上冲：{}", row[20]);
}

#[test]
fn sharpen_adds_the_scaled_difference_to_the_pixel() {
    let img = noise(30, 20, 4, false);
    let blurred = blur::gaussian(&img, 1.5);
    let out = Fx::Sharpen {
        amount: 150,
        radius: 15,
        threshold: 4,
    }
    .apply(&img, 1.0);
    for ((&p, &q), &o) in img.px.iter().zip(&blurred.px).zip(&out.px) {
        for s in [16, 8, 0] {
            let c = ((p >> s) & 0xFF) as i32;
            let diff = c - ((q >> s) & 0xFF) as i32;
            let want = if diff.abs() > 4 {
                (c + diff * 150 / 100).clamp(0, 255)
            } else {
                c
            };
            assert_eq!(((o >> s) & 0xFF) as i32, want);
        }
    }
}

#[test]
fn sharpen_threshold_can_rule_everything_out() {
    let img = noise(24, 24, 9, false);
    let out = Fx::Sharpen {
        amount: 300,
        radius: 20,
        threshold: 255,
    }
    .apply(&img, 1.0);
    assert_eq!(out.px, img.px);
}

// ---------- 浮雕、边缘、马赛克 ----------

#[test]
fn emboss_and_edges_on_flat_areas() {
    let flat = solid(9, 6, 0xFF64_6464);
    assert!(Fx::Emboss
        .apply(&flat, 1.0)
        .px
        .iter()
        .all(|&p| p == 0xFF80_8080));
    assert!(Fx::Edges
        .apply(&flat, 1.0)
        .px
        .iter()
        .all(|&p| p == 0xFF00_0000));
}

#[test]
fn emboss_is_the_difference_to_the_upper_left_neighbour() {
    // 水平渐变：每列比左邻高 10，浮雕 = 中心 − 左上 + 128
    let ramp = gray_image(10, 6, |x, _| (x * 10) as u8);
    let v = blue(&Fx::Emboss.apply(&ramp, 1.0));
    for y in 0..6 {
        // 最左一列没有左邻，取自己
        assert_eq!(v[y * 10], 128, "(0,{y})");
        for x in 1..10 {
            assert_eq!(v[y * 10 + x], 138, "({x},{y})");
        }
    }
}

#[test]
fn edges_light_up_only_on_the_bright_side_of_a_step() {
    let step = gray_image(10, 5, |x, _| if x < 5 { 0 } else { 200 });
    let v = blue(&Fx::Edges.apply(&step, 1.0));
    for y in 0..5 {
        let row = &v[y * 10..(y + 1) * 10];
        assert_eq!(row[5], 255, "第 {y} 行");
        assert_eq!(
            row.iter().filter(|&&p| p != 0).count(),
            1,
            "第 {y} 行：{row:?}"
        );
    }
}

#[test]
fn pixelate_averages_each_block_including_partial_ones() {
    // 5×3，值 = 10·x + y，方块 2：右列与下行的方块只有一半大
    let img = gray_image(5, 3, |x, y| (10 * x + y) as u8);
    let v = blue(&Fx::Pixelate { block: 2 }.apply(&img, 1.0));
    assert_eq!(v, [6, 6, 26, 26, 41, 6, 6, 26, 26, 41, 7, 7, 27, 27, 42]);
}

#[test]
fn a_block_larger_than_the_image_gives_one_average() {
    let img = gray_image(4, 2, |x, _| (x * 60) as u8);
    let out = Fx::Pixelate { block: 50 }.apply(&img, 1.0);
    assert!(blue(&out).iter().all(|&v| v == 90));
}

// ---------- 只算一块：预览用 ----------

/// 取 `rect`（x, y, w, h）这一块，按滤镜的要求向外带上余量、边界对齐到格子，只对这块施加滤镜；
/// 返回结果与这块左上角在整幅图里的坐标。
fn filtered_tile(
    img: &Bitmap,
    fx: Fx,
    scale: f64,
    rect: (usize, usize, usize, usize),
) -> (Bitmap, usize, usize) {
    let (m, g) = (fx.margin(scale), fx.grid(scale));
    let (x, y, w, h) = rect;
    let (x0, y0) = (x.saturating_sub(m) / g * g, y.saturating_sub(m) / g * g);
    let x1 = ((x + w + m).div_ceil(g) * g).min(img.w);
    let y1 = ((y + h + m).div_ceil(g) * g).min(img.h);
    let tile = img.cropped(x0, y0, x1 - x0, y1 - y0).expect("块在图内");
    (fx.apply(&tile, scale), x0, y0)
}

#[test]
fn a_tile_with_its_margin_matches_the_whole_picture() {
    let img = noise(97, 71, 31, true);
    let mut effects = every_effect();
    effects.extend([
        Fx::Blur { radius: 8 },
        Fx::Blur { radius: 120 },
        Fx::Sharpen {
            amount: 200,
            radius: 40,
            threshold: 0,
        },
        Fx::Pixelate { block: 7 },
        Fx::Denoise {
            radius: 4,
            amount: 100,
        },
        Fx::OilPaint {
            radius: 6,
            levels: 30,
        },
        Fx::SoftFocus {
            radius: 150,
            amount: 100,
        },
    ]);
    for scale in [1.0, 0.5, 0.25] {
        for &fx in effects.iter().filter(|fx| !is_not_tileable(**fx)) {
            let whole = fx.apply(&img, scale);
            // 中间的一块、贴着左上角的、贴着右下角的、整整一行
            let rects = [
                (30, 20, 25, 22),
                (0, 0, 20, 15),
                (img.w - 18, img.h - 13, 18, 13),
                (0, 30, img.w, 5),
            ];
            for rect in rects {
                let (tile, ox, oy) = filtered_tile(&img, fx, scale, rect);
                for y in rect.1..rect.1 + rect.3 {
                    for x in rect.0..rect.0 + rect.2 {
                        assert_eq!(
                            tile.px[(y - oy) * tile.w + (x - ox)],
                            whole.px[y * img.w + x],
                            "{fx:?} 缩放 {scale} 块 {rect:?} 的 ({x},{y})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn margins_follow_the_effect_and_the_scale() {
    for fx in [
        Fx::Adjust(Adjust::NEUTRAL),
        Fx::Grayscale,
        Fx::Sepia,
        Fx::Invert,
        Fx::Posterize { levels: 4 },
        Fx::Pixelate { block: 8 },
        Fx::Equalize,
        Fx::AutoLevels,
        Fx::Levels {
            channel: Channel::Red,
            black: 10,
            white: 240,
            gamma: 120,
        },
        Fx::Tone {
            shadows: 50,
            highlights: -50,
        },
        Fx::Balance {
            red: 10,
            green: 20,
            blue: 30,
        },
        Fx::Tint {
            hue: 20,
            density: 50,
        },
        Fx::Recolor {
            hue: 0,
            range: 60,
            shift: 30,
            saturation: 0,
            lightness: 0,
        },
    ] {
        assert_eq!(fx.margin(1.0), 0, "{fx:?}");
    }
    assert_eq!(Fx::Emboss.margin(1.0), 1);
    assert_eq!(Fx::Edges.margin(0.1), 1);
    let blur = |radius| Fx::Blur { radius };
    assert_eq!(blur(0).margin(1.0), 0);
    assert_eq!(blur(1).margin(0.1), 0, "σ=0.01 等于没模糊");
    assert!(blur(20).margin(1.0) > blur(10).margin(1.0) && blur(10).margin(1.0) > 0);
    // 缩小代理上半径按比例缩小：原图上 σ=2 的模糊，在 50% 的代理上与 σ=1 的一样
    assert_eq!(blur(20).margin(0.5), blur(10).margin(1.0));
    // 锐化的余量就是它那一次模糊的余量
    let sharpen = Fx::Sharpen {
        amount: 100,
        radius: 20,
        threshold: 0,
    };
    assert_eq!(sharpen.margin(1.0), blur(20).margin(1.0));
    // 柔焦也是
    let soft = Fx::SoftFocus {
        radius: 20,
        amount: 50,
    };
    assert_eq!(soft.margin(1.0), blur(20).margin(1.0));
    // 没有意义的缩放比当作 1
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(blur(20).margin(bad), blur(20).margin(1.0));
    }
}

#[test]
fn window_and_scatter_margins_are_the_scaled_radius_and_capped() {
    let denoise = |radius| Fx::Denoise {
        radius,
        amount: 100,
    };
    let oil = |radius| Fx::OilPaint { radius, levels: 20 };
    for make in [denoise, oil] {
        assert_eq!(make(3).margin(1.0), 3);
        assert_eq!(make(4).margin(0.5), 2, "代理缩到一半，半径也减半");
        assert_eq!(make(1).margin(0.2), 0, "缩得太小就四舍五入成 0，等于没有");
        assert_eq!(make(1000).margin(1.0), super::window::MAX_RADIUS);
    }
    let diffuse = |distance| Fx::Diffuse { distance };
    assert_eq!(diffuse(7).margin(1.0), 7);
    assert_eq!(diffuse(8).margin(0.25), 2);
    assert_eq!(diffuse(100_000).margin(1.0), super::conv::MAX_DIFFUSE);
}

#[test]
fn radii_too_small_for_the_preview_scale_do_nothing() {
    // 预览代理缩得很小时，1 像素的半径成了 0：这一步什么也不改，而不是按 1 像素算（那会比最终结果重得多）
    let img = noise(30, 20, 15, true);
    for fx in [
        Fx::Denoise {
            radius: 1,
            amount: 100,
        },
        Fx::OilPaint {
            radius: 1,
            levels: 20,
        },
        Fx::Diffuse { distance: 1 },
    ] {
        assert_eq!(fx.apply(&img, 0.2).px, img.px, "{fx:?}");
        assert_ne!(fx.apply(&img, 1.0).px, img.px, "{fx:?}");
    }
}

#[test]
fn the_grid_is_the_scaled_block_side_and_only_mosaic_has_one() {
    let mosaic = Fx::Pixelate { block: 10 };
    assert_eq!(mosaic.grid(1.0), 10);
    assert_eq!(mosaic.grid(0.5), 5);
    assert_eq!(mosaic.grid(0.01), 1, "再小也是 1，不会是 0");
    assert_eq!(mosaic.grid(f64::NAN), 10);
    for fx in every_effect()
        .into_iter()
        .filter(|f| *f != Fx::Pixelate { block: 4 })
    {
        assert_eq!(fx.grid(0.5), 1, "{fx:?}");
    }
}
