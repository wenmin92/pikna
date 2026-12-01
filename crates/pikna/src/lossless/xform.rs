//! 在量化后的 DCT 系数上做旋转与翻转。
//!
//! 道理：8×8 的 DCT 里，把块里的像素左右镜像，等于把横向频率为奇数的那些系数取负；
//! 上下镜像同理；沿对角线转置，等于把系数矩阵转置。块与块之间的位置另外挪就行。
//! 所以八种变换都只是“换块的位置 + 给一部分系数换号或换位”，系数的值一点不变。

use super::dihedral::Orient;
use super::{mcu_grid, mcu_size, Component, Error, Jpeg, Plane, Result, Trim};
use crate::i18n::tr;

/// 变换之前要先切掉多少边才能无损：返回切后的宽、高（仍按变换之前的方向）与切掉的边。
///
/// 被镜像的那条边若不是 MCU 的整数倍，不满一个 MCU 的部分在变换后会跑到对面，
/// 夹在图像中间，所以得先切掉。没被镜像的边，多出来的部分留在原来的角上，不影响。
pub fn plan(
    width: usize,
    height: usize,
    components: &[Component],
    orient: Orient,
) -> Result<(usize, usize, Trim)> {
    let (mcu_w, mcu_h) = mcu_size(components);
    let right = if orient.mirrors_source_x() {
        width % mcu_w
    } else {
        0
    };
    let bottom = if orient.mirrors_source_y() {
        height % mcu_h
    } else {
        0
    };
    if right >= width || bottom >= height {
        return Err(Error::unsupported(tr("图像比一个 MCU 还小，没法无损变换")));
    }
    Ok((width - right, height - bottom, Trim { right, bottom }))
}

/// 只保留左上角 `cols × rows` 块。
fn crop_plane(plane: &Plane, cols: usize, rows: usize) -> Plane {
    let mut out = Plane::new(cols, rows);
    for row in 0..rows {
        let from = row * plane.cols * 64;
        let to = row * cols * 64;
        out.coefs[to..to + cols * 64].copy_from_slice(&plane.coefs[from..from + cols * 64]);
    }
    out
}

/// 转置：块的位置（行列对调）与块里的系数（行列对调）都换。
fn transpose_plane(plane: &Plane) -> Plane {
    let mut out = Plane::new(plane.rows, plane.cols);
    for row in 0..plane.rows {
        for col in 0..plane.cols {
            let from = (row * plane.cols + col) * 64;
            let to = (col * out.cols + row) * 64;
            for v in 0..8 {
                for u in 0..8 {
                    out.coefs[to + u * 8 + v] = plane.coefs[from + v * 8 + u];
                }
            }
        }
    }
    out
}

/// 左右镜像：每行块的顺序倒过来，横向频率为奇数的系数取负。
fn mirror_x(plane: &mut Plane) {
    let line = plane.cols * 64;
    for row in plane.coefs.chunks_exact_mut(line) {
        for i in 0..plane.cols / 2 {
            let j = plane.cols - 1 - i;
            let (head, tail) = row.split_at_mut(j * 64);
            head[i * 64..(i + 1) * 64].swap_with_slice(&mut tail[..64]);
        }
        for block in row.chunks_exact_mut(64) {
            for c in block.iter_mut().skip(1).step_by(2) {
                *c = c.saturating_neg();
            }
        }
    }
}

/// 上下镜像：块行的顺序倒过来，纵向频率为奇数的系数取负。
fn mirror_y(plane: &mut Plane) {
    let line = plane.cols * 64;
    for i in 0..plane.rows / 2 {
        let j = plane.rows - 1 - i;
        let (head, tail) = plane.coefs.split_at_mut(j * line);
        head[i * line..(i + 1) * line].swap_with_slice(&mut tail[..line]);
    }
    for block in plane.coefs.chunks_exact_mut(64) {
        for (i, c) in block.iter_mut().enumerate() {
            if i / 8 % 2 == 1 {
                *c = c.saturating_neg();
            }
        }
    }
}

/// 对整张图做一次变换，返回为此切掉的边。
pub fn apply(jpeg: &mut Jpeg, orient: Orient) -> Result<Trim> {
    let (width, height, trimmed) = plan(jpeg.width, jpeg.height, &jpeg.components, orient)?;
    if !trimmed.is_none() {
        let (mx, my) = mcu_grid(width, height, &jpeg.components);
        for (plane, c) in jpeg.planes.iter_mut().zip(&jpeg.components) {
            *plane = crop_plane(plane, mx * c.h, my * c.v);
        }
        jpeg.width = width;
        jpeg.height = height;
    }
    let (transpose, flip_x, flip_y) = orient.parts();
    if transpose {
        for plane in &mut jpeg.planes {
            *plane = transpose_plane(plane);
        }
        for c in &mut jpeg.components {
            std::mem::swap(&mut c.h, &mut c.v);
        }
        std::mem::swap(&mut jpeg.width, &mut jpeg.height);
        // 系数转置了，量化表也得跟着转置，反量化出来的值才还是对的
        for table in jpeg.quant.iter_mut().flatten() {
            let old = *table;
            for v in 0..8 {
                for u in 0..8 {
                    table[u * 8 + v] = old[v * 8 + u];
                }
            }
        }
    }
    if flip_x {
        for plane in &mut jpeg.planes {
            mirror_x(plane);
        }
    }
    if flip_y {
        for plane in &mut jpeg.planes {
            mirror_y(plane);
        }
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个系数都不同的小平面。
    fn plane(cols: usize, rows: usize) -> Plane {
        let mut p = Plane::new(cols, rows);
        for (i, c) in p.coefs.iter_mut().enumerate() {
            *c = (i as i16 % 997) - 400;
        }
        p
    }

    fn jpeg(width: usize, height: usize, sampling: &[(usize, usize)]) -> Jpeg {
        let components: Vec<Component> = sampling
            .iter()
            .enumerate()
            .map(|(i, &(h, v))| Component {
                id: i as u8 + 1,
                h,
                v,
                quant: usize::from(i > 0),
            })
            .collect();
        let (mx, my) = mcu_grid(width, height, &components);
        let planes = components
            .iter()
            .map(|c| plane(mx * c.h, my * c.v))
            .collect();
        let mut q0 = [0u16; 64];
        let mut q1 = [0u16; 64];
        for i in 0..64 {
            q0[i] = i as u16 + 1;
            q1[i] = 200 + i as u16;
        }
        Jpeg {
            width,
            height,
            components,
            planes,
            quant: [Some(q0), Some(q1), None, None],
            segments: Vec::new(),
        }
    }

    fn all() -> impl Iterator<Item = Orient> {
        (1..=8).map(Orient::from_exif)
    }

    #[test]
    fn mirroring_twice_and_transposing_twice_change_nothing() {
        let original = plane(3, 2);
        let mut p = original.clone();
        mirror_x(&mut p);
        assert_ne!(p, original);
        mirror_x(&mut p);
        assert_eq!(p, original);
        mirror_y(&mut p);
        assert_ne!(p, original);
        mirror_y(&mut p);
        assert_eq!(p, original);
        assert_ne!(transpose_plane(&original), original);
        assert_eq!(transpose_plane(&transpose_plane(&original)), original);
    }

    #[test]
    fn a_mirror_negates_exactly_the_odd_frequencies() {
        let mut p = Plane::new(1, 1);
        p.coefs.fill(5);
        mirror_x(&mut p);
        for (i, &c) in p.coefs.iter().enumerate() {
            assert_eq!(c, if i % 2 == 1 { -5 } else { 5 }, "横向 {i}");
        }
        p.coefs.fill(5);
        mirror_y(&mut p);
        for (i, &c) in p.coefs.iter().enumerate() {
            assert_eq!(c, if (i / 8) % 2 == 1 { -5 } else { 5 }, "纵向 {i}");
        }
    }

    #[test]
    fn transposing_swaps_row_and_column_of_every_coefficient() {
        let mut p = Plane::new(2, 1);
        for (i, c) in p.coefs.iter_mut().enumerate() {
            *c = i as i16;
        }
        let t = transpose_plane(&p);
        assert_eq!((t.cols, t.rows), (1, 2));
        // 第 0 块的 (行 1, 列 2) 去了新平面第 0 行第 0 列那块的 (行 2, 列 1)
        assert_eq!(t.block(0, 0)[2 * 8 + 1], p.block(0, 0)[8 + 2]);
        // 第 1 块（右边那块）去了下面一行
        assert_eq!(t.block(0, 1)[3 * 8 + 5], p.block(1, 0)[5 * 8 + 3]);
    }

    #[test]
    fn a_transform_followed_by_its_inverse_restores_everything() {
        for t in all() {
            // 尺寸是 MCU 的整数倍，谁也不用切边
            let original = jpeg(64, 48, &[(2, 2), (1, 1), (1, 1)]);
            let mut j = original.clone();
            let trim = apply(&mut j, t).unwrap();
            assert!(trim.is_none(), "{t:?}");
            apply(&mut j, t.inverse()).unwrap();
            assert_eq!(j.planes, original.planes, "{t:?}");
            assert_eq!((j.width, j.height), (64, 48));
            assert_eq!(j.components, original.components);
            assert_eq!(j.quant, original.quant);
        }
    }

    #[test]
    fn transposing_swaps_sizes_sampling_factors_and_quantizer_layout() {
        let mut j = jpeg(64, 48, &[(2, 1), (1, 1), (1, 1)]);
        apply(&mut j, Orient::from_exif(5)).unwrap();
        assert_eq!((j.width, j.height), (48, 64));
        assert_eq!((j.components[0].h, j.components[0].v), (1, 2));
        let q = j.quant[0].unwrap();
        assert_eq!(q[1], 9, "第 0 行第 1 列 ← 原来的第 1 行第 0 列");
        assert_eq!(q[8], 2);
        let (mx, my) = mcu_grid(48, 64, &j.components);
        assert_eq!((j.planes[0].cols, j.planes[0].rows), (mx, my * 2));
    }

    #[test]
    fn flips_and_rotations_do_not_touch_the_quantizer() {
        let original = jpeg(32, 32, &[(1, 1), (1, 1), (1, 1)]);
        for t in [Orient::FLIP_H, Orient::FLIP_V, Orient::from_exif(3)] {
            let mut j = original.clone();
            apply(&mut j, t).unwrap();
            assert_eq!(j.quant, original.quant);
        }
    }

    #[test]
    fn edges_that_would_be_mirrored_into_the_middle_are_trimmed() {
        let comps = jpeg(61, 45, &[(2, 2), (1, 1), (1, 1)]).components;
        let t = |n| Orient::from_exif(n);
        // 不镜像、只转置：什么都不用切
        let (w, h, trim) = plan(61, 45, &comps, t(5)).unwrap();
        assert_eq!((w, h, trim), (61, 45, Trim::default()));
        // 左右翻转：宽 61 → 48（16 的倍数）
        let (w, h, trim) = plan(61, 45, &comps, t(2)).unwrap();
        assert_eq!(
            (w, h, trim),
            (
                48,
                45,
                Trim {
                    right: 13,
                    bottom: 0
                }
            )
        );
        // 上下翻转：高 45 → 32
        let (w, h, trim) = plan(61, 45, &comps, t(4)).unwrap();
        assert_eq!(
            (w, h, trim),
            (
                61,
                32,
                Trim {
                    right: 0,
                    bottom: 13
                }
            )
        );
        // 顺时针转 90°：被镜像的是源图的纵向
        let (w, h, trim) = plan(61, 45, &comps, t(6)).unwrap();
        assert_eq!(
            (w, h, trim),
            (
                61,
                32,
                Trim {
                    right: 0,
                    bottom: 13
                }
            )
        );
        // 逆时针转 90°：被镜像的是源图的横向
        let (w, h, trim) = plan(61, 45, &comps, t(8)).unwrap();
        assert_eq!(
            (w, h, trim),
            (
                48,
                45,
                Trim {
                    right: 13,
                    bottom: 0
                }
            )
        );
        // 转 180° 与反转置：两个方向都切
        for n in [3, 7] {
            let (w, h, trim) = plan(61, 45, &comps, t(n)).unwrap();
            assert_eq!(
                (w, h, trim),
                (
                    48,
                    32,
                    Trim {
                        right: 13,
                        bottom: 13
                    }
                )
            );
        }
    }

    #[test]
    fn aligned_pictures_are_never_trimmed_and_tiny_ones_are_refused() {
        let comps = jpeg(64, 48, &[(2, 2), (1, 1), (1, 1)]).components;
        for t in all() {
            let (w, h, trim) = plan(64, 48, &comps, t).unwrap();
            assert_eq!((w, h, trim), (64, 48, Trim::default()));
        }
        // 比一个 MCU 还小的图，被镜像的那一边会被切光
        assert!(plan(10, 10, &comps, Orient::FLIP_H).is_err());
        assert!(plan(10, 10, &comps, Orient::from_exif(5)).is_ok());
    }

    #[test]
    fn trimming_crops_the_planes_to_the_new_block_grid() {
        let mut j = jpeg(61, 45, &[(2, 2), (1, 1), (1, 1)]);
        let before = j.planes.clone();
        let trim = apply(&mut j, Orient::from_exif(3)).unwrap();
        assert_eq!(
            trim,
            Trim {
                right: 13,
                bottom: 13
            }
        );
        assert_eq!((j.width, j.height), (48, 32));
        assert_eq!((j.planes[0].cols, j.planes[0].rows), (6, 4));
        assert_eq!((j.planes[1].cols, j.planes[1].rows), (3, 2));
        // 转 180° 之后再转回来，得到的是切掉边的那一份
        apply(&mut j, Orient::from_exif(3)).unwrap();
        for (now, old) in j.planes.iter().zip(&before) {
            for row in 0..now.rows {
                for col in 0..now.cols {
                    assert_eq!(now.block(col, row), old.block(col, row));
                }
            }
        }
    }
}
