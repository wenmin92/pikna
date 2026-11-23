//! 缩放绘制基准：模拟 24 MP 图像在 1920x1040 窗口中的各种缩放，打印每帧耗时。
//!
//! 运行：`cargo run --release --example bench_draw -p pikna`
//! 该示例沿用工作区的发布配置（体积优先 `opt-level = "z"` + fat LTO），
//! 因此测得的就是成品里真实的编译选项下的帧耗时。

use std::time::Instant;

use pikna_raster::{draw, Bitmap, Placement, Pyramid, Quality};

fn main() {
    let (w, h) = (6000usize, 4000usize);
    let px: Vec<u32> = (0..w * h)
        .map(|i| 0xFF00_0000 | ((i as u32).wrapping_mul(2_654_435_761) >> 8))
        .collect();

    let t = Instant::now();
    let pyr = Pyramid::new(Bitmap::from_argb(w, h, px, true));
    println!("pyramid build ({} levels): {:?}", pyr.levels(), t.elapsed());

    let (dw, dh) = (1920usize, 1040usize);
    let mut buf = vec![0u32; dw * dh];
    let cases = [
        ("zoom 0.26 Good ", 0.26, Quality::Good),
        ("zoom 0.26 Fast ", 0.26, Quality::Fast),
        ("zoom 1.00 Good ", 1.0, Quality::Good),
        ("zoom 1.00 Fast ", 1.0, Quality::Fast),
        ("zoom 2.50 Good ", 2.5, Quality::Good),
        ("zoom 8.00 Fast ", 8.0, Quality::Fast),
    ];
    for (name, zoom, q) in cases {
        let place = Placement {
            ox: -100.0,
            oy: -50.0,
            zoom,
        };
        draw(&mut buf, dw, dh, &pyr, place, q); // 预热
        let n = 20;
        let t = Instant::now();
        for _ in 0..n {
            draw(&mut buf, dw, dh, &pyr, place, q);
        }
        println!(
            "{name}: {:6.2} ms/frame",
            t.elapsed().as_secs_f64() * 1000.0 / n as f64
        );
    }
    // 防止编译器把结果优化掉
    println!(
        "checksum {:08x}",
        buf.iter().fold(0u32, |a, &p| a.wrapping_add(p))
    );
}
