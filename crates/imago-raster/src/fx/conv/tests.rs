use super::{diffuse, scatter, MAX_DIFFUSE};
use crate::fx::tests::{noise, solid};
use crate::Bitmap;

/// 每个像素颜色都不同的图（编号写在低 24 位里），能从结果反推每个像素取自哪里。
fn numbered(w: usize, h: usize) -> Bitmap {
    Bitmap::from_argb(
        w,
        h,
        (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect(),
        true,
    )
}

#[test]
fn diffuse_takes_every_pixel_from_inside_the_circle() {
    let (w, h) = (50, 40);
    let img = numbered(w, h);
    for d in [1usize, 2, 5, 12] {
        let out = diffuse(&img, d);
        for y in 0..h {
            for x in 0..w {
                let from = (out.px[y * w + x] & 0x00FF_FFFF) as usize;
                let (sx, sy) = (from % w, from / w);
                let (dx, dy) = (sx.abs_diff(x), sy.abs_diff(y));
                assert!(
                    dx * dx + dy * dy <= d * d,
                    "距离 {d}：({x},{y}) 取自 ({sx},{sy})"
                );
            }
        }
    }
}

#[test]
fn diffuse_is_unbiased_and_really_moves_things() {
    let (w, h) = (120, 100);
    let img = numbered(w, h);
    let out = diffuse(&img, 6);
    let (mut moved, mut sum_x, mut sum_y, mut n) = (0usize, 0i64, 0i64, 0i64);
    // 只看离边缘够远的像素：靠边的会被夹住，天然偏向图内
    for y in 10..h - 10 {
        for x in 10..w - 10 {
            let from = (out.px[y * w + x] & 0x00FF_FFFF) as usize;
            let (sx, sy) = ((from % w) as i64 - x as i64, (from / w) as i64 - y as i64);
            moved += usize::from((sx, sy) != (0, 0));
            sum_x += sx;
            sum_y += sy;
            n += 1;
        }
    }
    assert!(moved as f64 > n as f64 * 0.9, "{moved}/{n} 个像素动了");
    assert!(
        (sum_x as f64 / n as f64).abs() < 0.1,
        "横向偏向 {}",
        sum_x as f64 / n as f64
    );
    assert!(
        (sum_y as f64 / n as f64).abs() < 0.1,
        "纵向偏向 {}",
        sum_y as f64 / n as f64
    );
}

#[test]
fn diffuse_is_deterministic_and_does_not_depend_on_threads() {
    // 够大，会按行带切给多个线程；结果必须和逐像素按定义算出来的一样
    let img = noise(420, 330, 7, true);
    let d = 4;
    let out = diffuse(&img, d);
    assert_eq!(out.px, diffuse(&img, d).px);
    for y in (0..img.h).step_by(7) {
        for x in 0..img.w {
            let (dx, dy) = scatter(x, y, d as i64);
            let sx = (x as i64 + dx).clamp(0, img.w as i64 - 1) as usize;
            let sy = (y as i64 + dy).clamp(0, img.h as i64 - 1) as usize;
            assert_eq!(out.px[y * img.w + x], img.px[sy * img.w + sx], "({x},{y})");
        }
    }
}

#[test]
fn diffuse_leaves_flat_areas_alone_and_caps_the_distance() {
    let flat = solid(30, 20, 0xFF123456);
    assert_eq!(diffuse(&flat, 9).px, flat.px);
    let img = noise(40, 30, 8, false);
    assert_eq!(diffuse(&img, 0).px, img.px);
    assert_eq!(diffuse(&img, 100_000).px, diffuse(&img, MAX_DIFFUSE).px);
    // 小到不能再小的图也不出错
    for (w, h) in [(1, 1), (1, 7), (7, 1)] {
        let tiny = noise(w, h, 9, true);
        assert_eq!(diffuse(&tiny, 5).px.len(), w * h);
    }
}
