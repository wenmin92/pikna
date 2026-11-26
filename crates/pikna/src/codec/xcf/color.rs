//! 色彩换算：sRGB 的传输曲线（编码值 ↔ 线性光）、CIE Lab，以及混合模式用的亮度系数。

use std::sync::OnceLock;

/// 通道值的编码：合成时用线性光（GIMP 的默认），或者 sRGB 曲线编码后的值（“感知”空间）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Trc {
    Linear,
    Perceptual,
}

/// 线性 sRGB（D50 适配）里各通道对亮度 Y 的贡献。
pub(super) const LUMA: [f32; 3] = [0.222_504_5, 0.716_878_6, 0.060_616_9];

/// 编码表的步数（0..1 均分）。
const ENCODE_STEPS: usize = 8192;
/// 解码表的步数。
const DECODE_STEPS: usize = 4096;

/// 查表加线性插值：误差比 8 位的一级小两个数量级，比逐点算 `powf` 快得多。
pub(super) struct Tables {
    encode: Vec<f32>,
    decode: Vec<f32>,
    /// 8 位的 sRGB 编码值 → 线性光。
    pub decode8: [f32; 256],
    /// 8 位的线性值 → sRGB 编码值。
    pub encode8: [f32; 256],
    /// 8 位 → 0..1，不换曲线。
    pub unit8: [f32; 256],
}

pub(super) fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let table = |steps: usize, f: fn(f32) -> f32| -> Vec<f32> {
            (0..=steps).map(|i| f(i as f32 / steps as f32)).collect()
        };
        let each = |f: fn(f32) -> f32| -> [f32; 256] {
            let mut out = [0.0; 256];
            for (i, slot) in out.iter_mut().enumerate() {
                *slot = f(i as f32 / 255.0);
            }
            out
        };
        Tables {
            encode: table(ENCODE_STEPS, encode_exact),
            decode: table(DECODE_STEPS, decode_exact),
            decode8: each(decode_exact),
            encode8: each(encode_exact),
            unit8: each(|v| v),
        }
    })
}

/// 线性光 → sRGB 编码值（精确，慢）。负数沿着线性段延伸。
/// 用双精度算再收成单精度：0 与 1 必须原样回来（“硬混合”之类的模式拿 1.0 当分界，
/// 单精度算 1.055 - 0.055 会得到 0.99999994）。
fn encode_exact(v: f32) -> f32 {
    let v = f64::from(v);
    let encoded = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    encoded as f32
}

/// sRGB 编码值 → 线性光（精确，慢）。
fn decode_exact(v: f32) -> f32 {
    let v = f64::from(v);
    let linear = if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    };
    linear as f32
}

impl Tables {
    fn lookup(table: &[f32], steps: usize, v: f32) -> f32 {
        let x = v * steps as f32;
        let i = (x as usize).min(steps - 1);
        let f = x - i as f32;
        table[i] + (table[i + 1] - table[i]) * f
    }

    /// 线性光 → sRGB 编码值。
    pub fn encode(&self, v: f32) -> f32 {
        if (0.0..=1.0).contains(&v) {
            Self::lookup(&self.encode, ENCODE_STEPS, v)
        } else {
            encode_exact(v)
        }
    }

    /// sRGB 编码值 → 线性光。
    pub fn decode(&self, v: f32) -> f32 {
        if (0.0..=1.0).contains(&v) {
            Self::lookup(&self.decode, DECODE_STEPS, v)
        } else {
            decode_exact(v)
        }
    }

    /// 把一个已经按 `from` 编码的通道值换成 `to` 的编码。
    pub fn convert(&self, v: f32, from: Trc, to: Trc) -> f32 {
        match (from, to) {
            (Trc::Linear, Trc::Perceptual) => self.encode(v),
            (Trc::Perceptual, Trc::Linear) => self.decode(v),
            _ => v,
        }
    }
}

/// D50 白点。
const WHITE: [f32; 3] = [0.964_22, 1.0, 0.825_21];
/// CIE Lab 的分段点与斜率。
const EPSILON: f32 = 216.0 / 24389.0;
const KAPPA: f32 = 24389.0 / 27.0;

fn lab_f(t: f32) -> f32 {
    if t > EPSILON {
        t.cbrt()
    } else {
        (KAPPA * t + 16.0) / 116.0
    }
}

fn lab_f_inverse(t: f32) -> f32 {
    let cube = t * t * t;
    if cube > EPSILON {
        cube
    } else {
        (116.0 * t - 16.0) / KAPPA
    }
}

/// 线性 sRGB → CIE Lab（D50，L 在 0..100）。
pub(super) fn to_lab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let x = 0.436_074_7 * r + 0.385_064_9 * g + 0.143_080_4 * b;
    let y = LUMA[0] * r + LUMA[1] * g + LUMA[2] * b;
    let z = 0.013_932_2 * r + 0.097_104_5 * g + 0.714_173_3 * b;
    let fx = lab_f(x / WHITE[0]);
    let fy = lab_f(y / WHITE[1]);
    let fz = lab_f(z / WHITE[2]);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIE Lab → 线性 sRGB。
pub(super) fn from_lab(lab: [f32; 3]) -> [f32; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let fx = fy + lab[1] / 500.0;
    let fz = fy - lab[2] / 200.0;
    let x = lab_f_inverse(fx) * WHITE[0];
    let y = lab_f_inverse(fy) * WHITE[1];
    let z = lab_f_inverse(fz) * WHITE[2];
    [
        3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z,
        -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454_0 * z,
        0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_srgb_curves_invert_each_other_and_the_tables_are_tight() {
        let t = tables();
        for i in 0..=1000 {
            let v = i as f32 / 1000.0;
            assert!((t.decode(t.encode(v)) - v).abs() < 2e-4, "{v}");
            assert!((t.encode(v) - encode_exact(v)).abs() < 1e-4, "{v}");
            assert!((t.decode(v) - decode_exact(v)).abs() < 1e-4, "{v}");
        }
        // 端点原样回来（有的模式拿 1.0 当分界）
        assert_eq!((t.encode(0.0), t.encode(1.0)), (0.0, 1.0));
        assert_eq!((t.decode(0.0), t.decode(1.0)), (0.0, 1.0));
        assert_eq!(t.encode8[255], 1.0);
        // 8 位的整表是精确值
        assert_eq!(t.decode8[255], 1.0);
        assert!((t.decode8[128] - 0.2158605).abs() < 1e-5);
        assert!((t.encode8[128] - 0.7366).abs() < 1e-3);
        // 范围外沿着公式（线性段、幂函数段）延伸，不会翻车
        assert!(t.encode(-0.5) < 0.0 && t.decode(-0.5) < 0.0);
        assert!(t.encode(2.0) > 1.0 && t.decode(2.0) > 1.0);
        assert_eq!(t.convert(0.25, Trc::Linear, Trc::Linear), 0.25);
    }

    #[test]
    fn lab_round_trips_and_white_is_one_hundred() {
        let lab = to_lab([1.0, 1.0, 1.0]);
        assert!((lab[0] - 100.0).abs() < 0.05, "{lab:?}");
        assert!(lab[1].abs() < 0.2 && lab[2].abs() < 0.2, "{lab:?}");
        for rgb in [
            [0.2, 0.5, 0.8],
            [0.9, 0.1, 0.1],
            [0.0, 0.0, 0.0],
            [0.02, 0.01, 0.4],
        ] {
            let back = from_lab(to_lab(rgb));
            for c in 0..3 {
                assert!((back[c] - rgb[c]).abs() < 2e-3, "{rgb:?} -> {back:?}");
            }
        }
    }
}
