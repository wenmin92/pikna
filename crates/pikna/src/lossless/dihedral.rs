//! 八种只挪动像素、不改变像素值的变换：旋转 90° 的倍数，加上翻转。

use crate::edit::EditOp;

/// 一个变换，内部就是 EXIF 方向标签的编号（1..=8）：
/// 1 不变，2 左右翻转，3 转 180°，4 上下翻转，5 转置（沿左上—右下的对角线翻），
/// 6 顺时针转 90°，7 反转置（沿另一条对角线翻），8 逆时针转 90°。
/// 与 `Bitmap::transformed` 的含义逐一对应（测试里对着真实像素核对过）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Orient(u8);

/// 每种变换对坐标轴的作用，写成 2×2 的 ±1 置换矩阵 `[a, b, c, d]`：
/// 输出的 x = a·x + b·y，y = c·x + d·y（平移不计）。
const MATRIX: [[i8; 4]; 8] = [
    [1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, -1],
    [1, 0, 0, -1],
    [0, 1, 1, 0],
    [0, -1, 1, 0],
    [0, -1, -1, 0],
    [0, 1, -1, 0],
];

/// 把每种变换拆成“先转置（对调横竖），再左右翻、再上下翻”（翻的都是转置之后的坐标轴）。
const PARTS: [(bool, bool, bool); 8] = [
    (false, false, false),
    (false, true, false),
    (false, true, true),
    (false, false, true),
    (true, false, false),
    (true, true, false),
    (true, true, true),
    (true, false, true),
];

impl Orient {
    pub const NONE: Orient = Orient(1);
    pub const FLIP_H: Orient = Orient(2);
    pub const FLIP_V: Orient = Orient(4);
    pub const ROTATE_CW: Orient = Orient(6);
    pub const ROTATE_CCW: Orient = Orient(8);

    /// 按 EXIF 方向标签取（不在 1..=8 里的当作不变）。
    pub fn from_exif(value: u8) -> Orient {
        if (1..=8).contains(&value) {
            Orient(value)
        } else {
            Orient::NONE
        }
    }

    /// 对应的 EXIF 方向标签值（测试里拿它去对照 `Bitmap::transformed`）。
    #[cfg(test)]
    pub fn exif(self) -> u8 {
        self.0
    }

    /// 一步编辑对应的变换；缩放、裁剪、扩展画布、任意角度旋转（哪怕恰好是 90° 的倍数，
    /// 它也会重新取样）、滤镜不是这一类，返回 `None`。
    pub fn of_edit(op: EditOp) -> Option<Orient> {
        match op {
            EditOp::RotateLeft => Some(Orient::ROTATE_CCW),
            EditOp::RotateRight => Some(Orient::ROTATE_CW),
            EditOp::FlipH => Some(Orient::FLIP_H),
            EditOp::FlipV => Some(Orient::FLIP_V),
            EditOp::Resize { .. }
            | EditOp::Crop { .. }
            | EditOp::Expand { .. }
            | EditOp::Rotate { .. }
            | EditOp::Effect(_) => None,
        }
    }

    pub fn is_none(self) -> bool {
        self.0 == 1
    }

    fn matrix(self) -> [i8; 4] {
        MATRIX[usize::from(self.0 - 1)]
    }

    /// 先做 `self`，再做 `next`。
    pub fn then(self, next: Orient) -> Orient {
        let [a, b, c, d] = self.matrix();
        let [p, q, r, s] = next.matrix();
        let product = [p * a + q * c, p * b + q * d, r * a + s * c, r * b + s * d];
        let at = MATRIX
            .iter()
            .position(|m| *m == product)
            .expect("两个变换的乘积还是八种变换之一");
        Orient(at as u8 + 1)
    }

    /// 与它相消的变换。
    pub fn inverse(self) -> Orient {
        (1..=8)
            .map(Orient)
            .find(|candidate| self.then(*candidate).is_none())
            .expect("每个变换都有逆")
    }

    /// 横竖对调（宽变高、高变宽）。
    pub fn swaps_axes(self) -> bool {
        PARTS[usize::from(self.0 - 1)].0
    }

    /// 拆成（转置，左右翻，上下翻），翻的是转置之后的坐标轴。
    pub(super) fn parts(self) -> (bool, bool, bool) {
        PARTS[usize::from(self.0 - 1)]
    }

    /// 源图的横向（x）被镜像了吗：被镜像的那一边若不是整块（MCU）的倍数，不满一块的边缘就会翻到对面。
    pub fn mirrors_source_x(self) -> bool {
        let (transpose, flip_x, flip_y) = self.parts();
        if transpose {
            flip_y
        } else {
            flip_x
        }
    }

    /// 源图的纵向（y）被镜像了吗。
    pub fn mirrors_source_y(self) -> bool {
        let (transpose, flip_x, flip_y) = self.parts();
        if transpose {
            flip_x
        } else {
            flip_y
        }
    }
}

#[cfg(test)]
mod tests {
    use pikna_raster::Bitmap;

    use super::*;

    /// 每个像素都不同的非对称小图（3×2），翻转旋转后一定看得出差别。
    fn sample() -> Bitmap {
        Bitmap::from_argb(3, 2, (0..6).map(|i| 0xFF00_0000 | (i * 40)).collect(), true)
    }

    fn all() -> impl Iterator<Item = Orient> {
        (1..=8).map(Orient)
    }

    #[test]
    fn the_numbers_mean_what_the_bitmap_transforms_mean() {
        let b = sample();
        assert_eq!(b.transformed(6).px, b.rotated_cw().px);
        assert_eq!(Orient::ROTATE_CW.exif(), 6);
        assert_eq!(b.transformed(8).px, b.rotated_ccw().px);
        assert_eq!(b.transformed(2).px, b.flipped_h().px);
        assert_eq!(b.transformed(4).px, b.flipped_v().px);
    }

    #[test]
    fn composing_two_transforms_equals_doing_them_one_after_the_other() {
        let b = sample();
        for first in all() {
            for second in all() {
                let step = b.transformed(first.exif()).transformed(second.exif());
                let both = b.transformed(first.then(second).exif());
                assert_eq!(
                    (step.w, step.h, &step.px),
                    (both.w, both.h, &both.px),
                    "{first:?} 再 {second:?}"
                );
            }
        }
    }

    #[test]
    fn every_transform_has_an_inverse_and_none_is_neutral() {
        for t in all() {
            assert_eq!(t.then(t.inverse()), Orient::NONE, "{t:?}");
            assert_eq!(t.inverse().then(t), Orient::NONE, "{t:?}");
            assert_eq!(Orient::NONE.then(t), t);
            assert_eq!(t.then(Orient::NONE), t);
        }
        assert_eq!(Orient::ROTATE_CW.inverse(), Orient::ROTATE_CCW);
        assert_eq!(Orient::FLIP_H.inverse(), Orient::FLIP_H);
        assert_eq!(
            Orient::ROTATE_CW.then(Orient::ROTATE_CW),
            Orient::from_exif(3)
        );
    }

    #[test]
    fn the_split_into_transpose_and_flips_reproduces_each_transform() {
        let b = sample();
        for t in all() {
            let (transpose, flip_x, flip_y) = t.parts();
            let mut steps = b.clone();
            if transpose {
                steps = steps.transformed(5);
            }
            if flip_x {
                steps = steps.flipped_h();
            }
            if flip_y {
                steps = steps.flipped_v();
            }
            let direct = b.transformed(t.exif());
            assert_eq!(
                (steps.w, steps.h, &steps.px),
                (direct.w, direct.h, &direct.px),
                "{t:?}"
            );
            assert_eq!(t.swaps_axes(), transpose);
        }
    }

    #[test]
    fn mirroring_of_the_source_axes_matches_where_the_pixels_end_up() {
        // 源图最右一列：只要横向被镜像，它就会跑到输出的最左（或最上）一边
        let b = Bitmap::from_argb(
            4,
            3,
            (0..12)
                .map(|i| if i % 4 == 3 { 0xFFFF_FFFF } else { 0xFF00_0000 })
                .collect(),
            true,
        );
        for t in all() {
            let out = b.transformed(t.exif());
            let first_row_or_col_is_white = if t.swaps_axes() {
                // 源的“列”变成了输出的“行”
                (0..out.w).all(|x| out.px[x] == 0xFFFF_FFFF)
            } else {
                (0..out.h).all(|y| out.px[y * out.w] == 0xFFFF_FFFF)
            };
            assert_eq!(first_row_or_col_is_white, t.mirrors_source_x(), "{t:?}");
        }
    }

    #[test]
    fn edits_map_to_their_transforms() {
        assert_eq!(
            Orient::of_edit(EditOp::RotateLeft),
            Some(Orient::ROTATE_CCW)
        );
        assert_eq!(
            Orient::of_edit(EditOp::RotateRight),
            Some(Orient::ROTATE_CW)
        );
        assert_eq!(Orient::of_edit(EditOp::FlipH), Some(Orient::FLIP_H));
        assert_eq!(Orient::of_edit(EditOp::FlipV), Some(Orient::FLIP_V));
        assert_eq!(
            Orient::of_edit(EditOp::Crop {
                x: 0,
                y: 0,
                w: 1,
                h: 1
            }),
            None
        );
    }

    #[test]
    fn unknown_exif_values_mean_no_transform() {
        assert_eq!(Orient::from_exif(0), Orient::NONE);
        assert_eq!(Orient::from_exif(9), Orient::NONE);
        assert_eq!(Orient::from_exif(255), Orient::NONE);
        assert!(Orient::from_exif(1).is_none());
    }
}
