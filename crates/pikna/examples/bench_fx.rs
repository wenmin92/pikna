//! 滤镜基准：各种效果处理 2 / 8 / 24 MP 图像的耗时（预览与“应用”的预算依据）。
//!
//! 运行：`cargo run --release --example bench_fx -p pikna`
//! 沿用工作区的发布配置，测得的就是成品里真实编译选项下的耗时。

use std::time::Instant;

use pikna_raster::{Adjust, Bitmap, Fx};

fn picture(w: usize, h: usize) -> Bitmap {
    let px: Vec<u32> = (0..w * h)
        .map(|i| 0xFF00_0000 | ((i as u32).wrapping_mul(2_654_435_761) >> 8))
        .collect();
    Bitmap::from_argb(w, h, px, true)
}

fn main() {
    let effects: [(&str, Fx); 10] = [
        (
            "色彩校正", // i18n: keep
            Fx::Adjust(Adjust {
                brightness: 10,
                contrast: 20,
                gamma: 120,
                saturation: 30,
                hue: 15,
            }),
        ),
        ("模糊 σ=2", Fx::Blur { radius: 20 }),   // i18n: keep
        ("模糊 σ=20", Fx::Blur { radius: 200 }), // i18n: keep
        (
            "锐化", // i18n: keep
            Fx::Sharpen {
                amount: 100,
                radius: 10,
                threshold: 0,
            },
        ),
        ("黑白", Fx::Grayscale),                     // i18n: keep
        ("棕褐色", Fx::Sepia),                       // i18n: keep
        ("反色", Fx::Invert),                        // i18n: keep
        ("浮雕", Fx::Emboss),                        // i18n: keep
        ("马赛克 8", Fx::Pixelate { block: 8 }),     // i18n: keep
        ("色调分离 4", Fx::Posterize { levels: 4 }), // i18n: keep
    ];
    let mut sink = 0u32;
    for (w, h) in [(1920usize, 1080usize), (3840, 2160), (6000, 4000)] {
        let src = picture(w, h);
        println!("== {w}×{h}（{:.1} MP）", (w * h) as f64 / 1e6); // i18n: keep
        for (name, fx) in effects {
            let _ = fx.apply(&src, 1.0); // 预热
            let n = if w * h > 10_000_000 { 3 } else { 6 };
            let t = Instant::now();
            for _ in 0..n {
                sink = sink.wrapping_add(fx.apply(&src, 1.0).px[w * h / 2]);
            }
            println!(
                "  {name:<10} {:7.1} ms",
                t.elapsed().as_secs_f64() * 1000.0 / n as f64
            );
        }
    }
    // 防止编译器把结果优化掉
    println!("checksum {sink:08x}");
}
