//! 色彩空间换算：把“三条传递曲线 + 一个矩阵”描述的 RGB 空间（Display P3、Adobe RGB、ProPhoto……）
//! 的像素换成 sRGB。曲线与矩阵怎么从 ICC 配置文件里读出来，是应用那一侧的事。
//!
//! 在非预乘颜色上做：不透明像素直接换，半透明像素先还原、换完再预乘回去，alpha 不动。
//! 超出 sRGB 色域的颜色截断到色域边界；渲染意图一律按相对色度处理，没有黑点补偿。

use std::sync::OnceLock;

use crate::straight::{premultiply, unpremultiply};
use crate::{par, Bitmap};

/// XYZ（D50）→ 线性 sRGB：sRGB 的三原色经 Bradford 适配到 D50 之后排成的矩阵
/// （ICC 里 sRGB 配置文件的 rXYZ、gXYZ、bXYZ）的逆。
const XYZ_D50_TO_SRGB: [[f64; 3]; 3] = [
    [3.1338561, -1.6168667, -0.4906146],
    [-0.9787684, 1.9161415, 0.0334540],
    [0.0719453, -0.2289914, 1.4052427],
];

/// 编码表的分档数：线性值量化到 14 位。sRGB 暗部是一段斜率 12.92 的直线，
/// 分得太粗会让相邻的暗色阶并成一档。
const ENCODE_STEPS: usize = 1 << 14;

/// 8 位通道值 → 线性光强（0..=1）的对照表。
pub type Curve = [f32; 256];

/// 把某个 RGB 空间的 8 位像素换算成 sRGB 的办法。
pub struct ToSrgb {
    decode: [Curve; 3],
    /// 线性的源空间 → 线性的 sRGB。
    matrix: [[f32; 3]; 3],
    /// 线性的 sRGB（量化到 [`ENCODE_STEPS`] 档）→ 8 位编码值。所有换算共用同一张。
    encode: &'static [u8],
}

fn encode_table() -> &'static [u8] {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=ENCODE_STEPS)
            .map(|i| {
                let lin = i as f64 / ENCODE_STEPS as f64;
                let v = if lin <= 0.003_130_8 {
                    12.92 * lin
                } else {
                    1.055 * lin.powf(1.0 / 2.4) - 0.055
                };
                (v * 255.0 + 0.5) as u8
            })
            .collect()
    })
}

impl ToSrgb {
    /// 三原色型的 RGB 空间：`curves` 是三个通道的传递曲线，`to_xyz` 的三列是三个原色在 XYZ（D50）里的坐标。
    pub fn rgb(curves: [Curve; 3], to_xyz: [[f64; 3]; 3]) -> Self {
        let mut matrix = [[0.0f32; 3]; 3];
        for (row, out) in XYZ_D50_TO_SRGB.iter().zip(&mut matrix) {
            let m: [f64; 3] =
                std::array::from_fn(|col| (0..3).map(|k| row[k] * to_xyz[k][col]).sum());
            // 白点原样映射：每一行之和取 1。配置文件里的数值只有五六位小数，不这么做，
            // 灰色换算之后各通道会因舍入差出一个色阶，黑白照片就带上了看不见却存在的色偏
            let white: f64 = m.iter().sum();
            *out = m.map(|v| (v / white) as f32);
        }
        Self::with_matrix(curves, matrix)
    }

    /// 灰度空间：一条传递曲线；灰色在 sRGB 里仍是灰色（白点相同）。
    pub fn gray(curve: Curve) -> Self {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        Self::with_matrix([curve; 3], identity)
    }

    fn with_matrix(decode: [Curve; 3], matrix: [[f32; 3]; 3]) -> Self {
        Self {
            decode,
            matrix,
            encode: encode_table(),
        }
    }

    /// 一个不透明像素的三个通道。
    fn convert(&self, r: u8, g: u8, b: u8) -> [u8; 3] {
        let lin = [
            self.decode[0][r as usize],
            self.decode[1][g as usize],
            self.decode[2][b as usize],
        ];
        self.matrix.map(|row| {
            let v = row[0] * lin[0] + row[1] * lin[1] + row[2] * lin[2];
            // `as usize` 对 NaN 取 0，所以数值再怪也不会越界
            self.encode[(v.clamp(0.0, 1.0) * ENCODE_STEPS as f32 + 0.5) as usize]
        })
    }

    /// 换算之后什么都没变（至多差一个色阶）：配置文件虽然写着别的名字，其实就是 sRGB，不必动像素。
    /// 在各通道取 0、51、…、255 的 6×6×6 个格点上检查。
    pub fn is_identity(&self) -> bool {
        let steps = [0u8, 51, 102, 153, 204, 255];
        steps.iter().all(|&r| {
            steps.iter().all(|&g| {
                steps.iter().all(|&b| {
                    let out = self.convert(r, g, b);
                    [r, g, b]
                        .iter()
                        .zip(out)
                        .all(|(&input, output)| input.abs_diff(output) <= 1)
                })
            })
        })
    }

    /// 把整幅图原地换成 sRGB。
    pub fn apply(&self, bmp: &mut Bitmap) {
        let w = bmp.w;
        par::rows(&mut bmp.px, w, |_, line| {
            for p in line {
                *p = self.pixel(*p);
            }
        });
    }

    fn pixel(&self, p: u32) -> u32 {
        let a = p >> 24;
        // 全透明的像素没有颜色可言
        if a == 0 {
            return p;
        }
        let straight = |shift: u32| unpremultiply((p >> shift) & 0xFF, a) as u8;
        let [r, g, b] = self.convert(straight(16), straight(8), straight(0));
        a << 24
            | premultiply(u32::from(r), a) << 16
            | premultiply(u32::from(g), a) << 8
            | premultiply(u32::from(b), a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// sRGB 的传递曲线（8 位值 → 线性）。
    fn srgb_curve() -> Curve {
        std::array::from_fn(|i| {
            let v = i as f64 / 255.0;
            (if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }) as f32
        })
    }

    fn gamma_curve(gamma: f64) -> Curve {
        std::array::from_fn(|i| (i as f64 / 255.0).powf(gamma) as f32)
    }

    /// sRGB 的原色在 XYZ（D50）里的坐标，三列依次是红、绿、蓝。
    const SRGB_TO_XYZ: [[f64; 3]; 3] = [
        [0.4360747, 0.3850649, 0.1430804],
        [0.2225045, 0.7168786, 0.0606169],
        [0.0139322, 0.0971045, 0.7141733],
    ];

    /// Display P3 的原色（取自 Display P3 配置文件的 rXYZ、gXYZ、bXYZ），传递曲线与 sRGB 相同。
    const P3_TO_XYZ: [[f64; 3]; 3] = [
        [0.51512, 0.29198, 0.15710],
        [0.24120, 0.69225, 0.06656],
        [-0.00105, 0.04189, 0.78407],
    ];

    fn srgb() -> ToSrgb {
        ToSrgb::rgb([srgb_curve(); 3], SRGB_TO_XYZ)
    }

    fn p3() -> ToSrgb {
        ToSrgb::rgb([srgb_curve(); 3], P3_TO_XYZ)
    }

    #[test]
    fn srgb_to_srgb_changes_nothing() {
        let t = srgb();
        assert!(t.is_identity());
        for v in 0..=255u8 {
            assert_eq!(t.convert(v, v, v), [v; 3], "灰 {v}");
        }
        for r in (0..=255u8).step_by(15) {
            for g in (0..=255u8).step_by(15) {
                for b in (0..=255u8).step_by(15) {
                    assert_eq!(t.convert(r, g, b), [r, g, b]);
                }
            }
        }
    }

    #[test]
    fn a_wider_gamut_is_not_taken_for_srgb() {
        assert!(!p3().is_identity());
        // 只是曲线不同也不是
        assert!(!ToSrgb::rgb([gamma_curve(1.8); 3], SRGB_TO_XYZ).is_identity());
    }

    #[test]
    fn p3_colors_land_where_littlecms_puts_them() {
        // 黄金值来自 LittleCMS（相对色度、无黑点补偿）：Display P3 → sRGB
        let t = p3();
        let golden: [([u8; 3], [u8; 3]); 6] = [
            ([200, 100, 50], [215, 93, 31]),
            ([30, 120, 220], [0, 122, 227]),
            ([90, 160, 90], [61, 162, 81]),
            ([220, 190, 160], [226, 189, 156]),
            ([128, 128, 128], [128, 128, 128]),
            ([10, 10, 40], [10, 10, 42]),
        ];
        for (input, want) in golden {
            let got = t.convert(input[0], input[1], input[2]);
            assert!(
                got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1),
                "{input:?}: 得到 {got:?}，期望 {want:?}"
            );
        }
    }

    #[test]
    fn colors_outside_srgb_are_clamped_to_its_edge() {
        // P3 的纯红、纯绿、纯蓝都在 sRGB 色域之外，截断后仍是纯色
        let t = p3();
        assert_eq!(t.convert(255, 0, 0), [255, 0, 0]);
        assert_eq!(t.convert(0, 255, 0), [0, 255, 0]);
        assert_eq!(t.convert(0, 0, 255), [0, 0, 255]);
        assert_eq!(t.convert(0, 0, 0), [0; 3]);
        assert_eq!(t.convert(255, 255, 255), [255; 3]);
    }

    #[test]
    fn a_gamma_space_is_brightened_by_the_expected_amount() {
        // 灰度 128 在 γ1.8 空间里的亮度 0.288，用 sRGB 曲线编码是 146（LittleCMS 对 ProPhoto 的结果同）
        let t = ToSrgb::rgb([gamma_curve(1.8); 3], SRGB_TO_XYZ);
        let got = t.convert(128, 128, 128);
        assert!(got.iter().all(|&v| v.abs_diff(146) <= 1), "{got:?}");
        // 灰色仍是灰色
        assert_eq!(got[0], got[1]);
        assert_eq!(got[1], got[2]);
    }

    #[test]
    fn gray_spaces_stay_gray() {
        let t = ToSrgb::gray(gamma_curve(2.2));
        for v in [0u8, 1, 20, 128, 200, 255] {
            let [r, g, b] = t.convert(v, v, v);
            assert_eq!(r, g);
            assert_eq!(g, b);
        }
        // γ2.2 与 sRGB 的曲线很接近，亮部几乎不变，暗部略有差别
        assert_eq!(t.convert(255, 255, 255), [255; 3]);
        assert!(t.convert(128, 128, 128)[0].abs_diff(128) <= 2);
    }

    #[test]
    fn opaque_pixels_are_converted_in_place() {
        let t = p3();
        let mut b = Bitmap::from_rgb8(2, 1, &[200, 100, 50, 128, 128, 128]);
        t.apply(&mut b);
        assert!(b.opaque);
        assert!(near(b.px[0], 0xFF_D7_5D_1F, 1), "{:#010X}", b.px[0]);
        assert!(near(b.px[1], 0xFF_80_80_80, 1), "{:#010X}", b.px[1]);
    }

    #[test]
    fn translucent_pixels_keep_alpha_and_are_converted_unpremultiplied() {
        let t = p3();
        let mut half = Bitmap::from_rgba8(1, 1, &[200, 100, 50, 128]);
        let mut full = Bitmap::from_rgba8(1, 1, &[200, 100, 50, 255]);
        t.apply(&mut half);
        t.apply(&mut full);
        assert_eq!(half.px[0] >> 24, 128, "alpha 不动");
        // 同一个颜色，半透明的结果就是不透明结果乘上 alpha
        let want = full.px[0];
        for shift in [16, 8, 0] {
            let expect = (((want >> shift) & 0xFF) * 128 + 127) / 255;
            let got = (half.px[0] >> shift) & 0xFF;
            assert!(got.abs_diff(expect) <= 1, "通道 {shift}: {got} vs {expect}");
            assert!(got <= 128, "预乘之后颜色不能超过 alpha");
        }
    }

    #[test]
    fn fully_transparent_pixels_are_left_alone() {
        let mut b = Bitmap::from_argb(2, 1, vec![0, 0xFF_FF_00_00], false);
        p3().apply(&mut b);
        assert_eq!(b.px[0], 0);
    }

    #[test]
    fn premultiplied_colors_never_exceed_alpha_after_conversion() {
        let t = p3();
        for a in [1u32, 2, 50, 127, 128, 254] {
            let mut px = Vec::new();
            for c in (0..=a).step_by(((a / 7).max(1)) as usize) {
                px.push(a << 24 | c << 16 | (a - c) << 8 | (c / 2));
            }
            let w = px.len();
            let mut b = Bitmap::from_argb(w, 1, px, false);
            t.apply(&mut b);
            for &p in &b.px {
                let alpha = p >> 24;
                assert_eq!(alpha, a);
                for shift in [16, 8, 0] {
                    assert!((p >> shift) & 0xFF <= alpha, "alpha {a}: {p:#010X}");
                }
            }
        }
    }

    #[test]
    fn big_images_give_the_same_result_whatever_the_thread_split() {
        // 够大，会分给多个线程；每个像素的结果应当与单个像素算出来的一致
        let (w, h) = (700, 300);
        let px: Vec<u32> = (0..w * h)
            .map(|i| 0xFF00_0000 | (i as u32).wrapping_mul(2_654_435_761) >> 8)
            .collect();
        let t = p3();
        let mut b = Bitmap::from_argb(w, h, px.clone(), true);
        t.apply(&mut b);
        for (i, (&before, &after)) in px.iter().zip(&b.px).enumerate() {
            assert_eq!(after, t.pixel(before), "像素 {i}");
        }
    }

    fn near(a: u32, b: u32, tol: u32) -> bool {
        (0..4).all(|i| ((a >> (i * 8)) & 0xFF).abs_diff((b >> (i * 8)) & 0xFF) <= tol)
    }
}
