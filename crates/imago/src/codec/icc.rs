//! ICC 配置文件：读出“矩阵 + 曲线”型的 RGB 与灰度配置文件，给出把它的像素换算成 sRGB 的办法。
//!
//! 手机、相机、显示器随图带的配置文件（Display P3、Adobe RGB、ProPhoto、sRGB 的各种变体……）
//! 都是这一型：三个原色的 XYZ 坐标，加每个通道一条传递曲线。查找表型的（印刷用的 CMYK 等）
//! 不认，也就不换算——像素保持原样，配置文件照旧跟着图走。
//!
//! 配置文件来自外部，要容忍任何畸形：越界、乱编的数值一律当作“不认识”，不能 panic。

use imago_raster::{Curve, ToSrgb};

/// 解码器取配置文件时的大小上限。实际的几百字节到几百 KB，上 MB 的是 CMYK 的印刷配置文件。
#[cfg(any(feature = "tiff", windows))]
pub(super) const MAX_PROFILE: usize = 16 << 20;

/// 文件头的长度；标签表紧随其后。
const HEADER: usize = 128;
/// 标签数量上限。常见的配置文件十几个，别把畸形的计数当真。
const MAX_TAGS: usize = 512;
/// 采样表型曲线的点数上限（规范里是 u32，实际最多几千）。
const MAX_CURVE_POINTS: usize = 1 << 16;

/// 把配置文件描述的颜色换算成 sRGB 的办法。
/// 认不出，或者本来就是 sRGB（换了也没变化）则为 `None`。
pub fn to_srgb(profile: &[u8]) -> Option<ToSrgb> {
    let p = Profile::parse(profile)?;
    let conv = match &p.space {
        b"RGB " => {
            let curves = [p.curve(b"rTRC")?, p.curve(b"gTRC")?, p.curve(b"bTRC")?];
            let primaries = [p.xyz(b"rXYZ")?, p.xyz(b"gXYZ")?, p.xyz(b"bXYZ")?];
            plausible(&primaries).then_some(())?;
            // 矩阵的三列各是一个原色的坐标
            let to_xyz = std::array::from_fn(|row| std::array::from_fn(|col| primaries[col][row]));
            ToSrgb::rgb(curves, to_xyz)
        }
        b"GRAY" => ToSrgb::gray(p.curve(b"kTRC")?),
        _ => return None,
    };
    (!conv.is_identity()).then_some(conv)
}

/// 配置文件的名字（`desc` 标签：v2 的 `desc` 型或 v4 的 `mluc` 型，后者取第一种语言）；
/// 没有或读不懂是 `None`。任何设备类型的配置文件都行，不要求能换算。
pub fn description(profile: &[u8]) -> Option<String> {
    if profile.len() < HEADER + 4 || &profile[36..40] != b"acsp" {
        return None;
    }
    let tag = Profile {
        data: profile,
        space: [0; 4],
    }
    .tag(b"desc")?;
    let name = match tag.get(..4)? {
        // 类型、4 字节保留、ASCII 的字节数（含结尾的 NUL）、文字
        b"desc" => {
            let n = be32(tag, 8)? as usize;
            String::from_utf8_lossy(tag.get(12..12usize.checked_add(n)?)?).into_owned()
        }
        // 类型、4 字节保留、记录数、记录大小；每条记录：语言 2、地区 2、字节数 4、偏移 4（从标签头算起）；
        // 文字是 UTF-16BE
        b"mluc" => {
            let (len, at) = (be32(tag, 20)? as usize, be32(tag, 24)? as usize);
            let units: Vec<u16> = tag
                .get(at..at.checked_add(len)?)?
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };
    let name = name.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    // 名字是给人看一眼的：再长也只取前面一段
    (!name.is_empty()).then(|| name.chars().take(80).collect())
}

/// 三个原色加起来应当是连接空间的白点 D50（X 0.9642、Y 1、Z 0.8249）。
/// 差得远（全是 0、乱编的数）说明不是个正常的矩阵型配置文件。
fn plausible(primaries: &[[f64; 3]; 3]) -> bool {
    const D50: [f64; 3] = [0.9642, 1.0, 0.8249];
    (0..3).all(|i| {
        let sum: f64 = primaries.iter().map(|p| p[i]).sum();
        (sum - D50[i]).abs() < 0.05
    })
}

struct Profile<'a> {
    data: &'a [u8],
    /// 设备颜色空间的签名（文件头 16..20）。
    space: [u8; 4],
}

impl<'a> Profile<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        // 主版本号 2、3、4 的结构相同；5（iccMAX）是另一套东西
        let sane = data.len() >= HEADER + 4
            && &data[36..40] == b"acsp"
            && (2..=4).contains(&data[8])
            // 连接空间必须是 XYZ：Lab 的灰度配置文件（如 Dot Gain）曲线含义不同，不在此列
            && &data[20..24] == b"XYZ ";
        sane.then(|| Self {
            data,
            space: [data[16], data[17], data[18], data[19]],
        })
    }

    /// 标签的内容。标签表：个数（u32），然后每项 签名、偏移、长度 各 4 字节。
    fn tag(&self, sig: &[u8; 4]) -> Option<&'a [u8]> {
        let count = (be32(self.data, HEADER)? as usize).min(MAX_TAGS);
        (0..count).find_map(|i| {
            let entry = HEADER + 4 + i * 12;
            if self.data.get(entry..entry + 4)? != sig {
                return None;
            }
            let offset = be32(self.data, entry + 4)? as usize;
            let len = be32(self.data, entry + 8)? as usize;
            self.data.get(offset..offset.checked_add(len)?)
        })
    }

    /// `XYZType`：签名、4 字节保留、三个 s15Fixed16。
    fn xyz(&self, sig: &[u8; 4]) -> Option<[f64; 3]> {
        let t = self.tag(sig)?;
        (t.get(..4)? == b"XYZ ").then_some(())?;
        Some([fixed(t, 8)?, fixed(t, 12)?, fixed(t, 16)?])
    }

    fn curve(&self, sig: &[u8; 4]) -> Option<Curve> {
        let trc = Trc::parse(self.tag(sig)?)?;
        let mut table = [0.0f32; 256];
        for (i, out) in table.iter_mut().enumerate() {
            let v = trc.eval(i as f64 / 255.0);
            // 公式算出非数（负数开方之类）说明这条曲线靠不住
            v.is_finite().then_some(())?;
            *out = v.clamp(0.0, 1.0) as f32;
        }
        Some(table)
    }
}

/// 传递曲线：设备值（0..=1）→ 线性光强。
enum Trc {
    /// `curv` 零个点：恒等。
    Identity,
    /// `curv` 一个点：γ，u8Fixed8。
    Gamma(f64),
    /// `curv` 多个点：等距采样，线性插值。
    Table(Vec<f64>),
    /// `para`：函数类型 0..=4 与参数 g、a、b、c、d、e、f（用不到的补 0）。
    Parametric(u16, [f64; 7]),
}

impl Trc {
    fn parse(t: &[u8]) -> Option<Self> {
        match t.get(..4)? {
            b"curv" => {
                let n = be32(t, 8)? as usize;
                match n {
                    0 => Some(Self::Identity),
                    1 => Some(Self::Gamma(f64::from(be16(t, 12)?) / 256.0)),
                    2..=MAX_CURVE_POINTS => {
                        let points = t.get(12..12 + n * 2)?;
                        Some(Self::Table(
                            points
                                .chunks_exact(2)
                                .map(|c| f64::from(u16::from_be_bytes([c[0], c[1]])) / 65535.0)
                                .collect(),
                        ))
                    }
                    _ => None,
                }
            }
            b"para" => {
                let kind = be16(t, 8)?;
                let count = *[1, 3, 4, 5, 7].get(kind as usize)?;
                let mut p = [0.0; 7];
                for (i, slot) in p.iter_mut().enumerate().take(count) {
                    *slot = fixed(t, 12 + i * 4)?;
                }
                Some(Self::Parametric(kind, p))
            }
            _ => None,
        }
    }

    fn eval(&self, x: f64) -> f64 {
        match self {
            Self::Identity => x,
            Self::Gamma(g) => x.powf(*g),
            Self::Table(points) => {
                let pos = x.clamp(0.0, 1.0) * (points.len() - 1) as f64;
                let i = (pos as usize).min(points.len() - 2);
                let frac = pos - i as f64;
                points[i] + (points[i + 1] - points[i]) * frac
            }
            Self::Parametric(kind, [g, a, b, c, d, e, f]) => {
                // 底数为负时 powf 得到非数；曲线在那一段按 0 处理
                let power = |base: f64| base.max(0.0).powf(*g);
                match kind {
                    0 => power(x),
                    // 1、2 型的拐点是 −b/a，a 为 0 就没有意义：返回非数，让整条曲线被拒绝
                    1 | 2 if *a == 0.0 => f64::NAN,
                    // 以下各型在 x 小于拐点时：1 型取 0，2 型取 c，3 型是直线 c·x，4 型是直线 c·x + f
                    1 if x >= -b / a => power(a * x + b),
                    1 => 0.0,
                    2 if x >= -b / a => power(a * x + b) + c,
                    2 => *c,
                    3 if x >= *d => power(a * x + b),
                    3 => c * x,
                    _ if x >= *d => power(a * x + b) + e,
                    _ => c * x + f,
                }
            }
        }
    }
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// s15Fixed16：有符号，小数 16 位。
fn fixed(data: &[u8], at: usize) -> Option<f64> {
    Some(f64::from(be32(data, at)? as i32) / 65536.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use imago_raster::Bitmap;

    macro_rules! profile {
        ($name:literal) => {
            include_bytes!(concat!("../../tests/fixtures/icc/", $name, ".icc")) as &[u8]
        };
    }

    // ---------- 拼装测试用的配置文件 ----------

    fn s15(v: f64) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }

    fn xyz_tag(x: f64, y: f64, z: f64) -> Vec<u8> {
        let mut t = b"XYZ \0\0\0\0".to_vec();
        for v in [x, y, z] {
            t.extend(s15(v));
        }
        t
    }

    fn gamma_tag(g: f64) -> Vec<u8> {
        let mut t = b"curv\0\0\0\0".to_vec();
        t.extend(1u32.to_be_bytes());
        t.extend(((g * 256.0).round() as u16).to_be_bytes());
        t
    }

    fn curv_table(points: &[u16]) -> Vec<u8> {
        let mut t = b"curv\0\0\0\0".to_vec();
        t.extend((points.len() as u32).to_be_bytes());
        for p in points {
            t.extend(p.to_be_bytes());
        }
        t
    }

    fn para_tag(kind: u16, params: &[f64]) -> Vec<u8> {
        let mut t = b"para\0\0\0\0".to_vec();
        t.extend(kind.to_be_bytes());
        t.extend([0, 0]);
        for &p in params {
            t.extend(s15(p));
        }
        t
    }

    /// 拼一个 v2.4 的配置文件：文件头 + 标签表 + 各标签内容（4 字节对齐）。
    fn build(space: &[u8; 4], pcs: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0u8; HEADER];
        out[8..12].copy_from_slice(&[2, 0x40, 0, 0]);
        out[12..16].copy_from_slice(b"mntr");
        out[16..20].copy_from_slice(space);
        out[20..24].copy_from_slice(pcs);
        out[36..40].copy_from_slice(b"acsp");
        let table_end = HEADER + 4 + tags.len() * 12;
        let mut table = (tags.len() as u32).to_be_bytes().to_vec();
        let mut body = Vec::new();
        for (sig, content) in tags {
            table.extend(*sig);
            table.extend(((table_end + body.len()) as u32).to_be_bytes());
            table.extend((content.len() as u32).to_be_bytes());
            body.extend(content);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        out.extend(table);
        out.extend(body);
        let len = out.len() as u32;
        out[..4].copy_from_slice(&len.to_be_bytes());
        out
    }

    /// 原色与 sRGB 相同（D50 适配后）的 RGB 配置文件，三条曲线由 `trc` 给出。
    fn srgb_primaries(trc: &[u8]) -> Vec<u8> {
        build(
            b"RGB ",
            b"XYZ ",
            &[
                (b"rXYZ", xyz_tag(0.4360747, 0.2225045, 0.0139322)),
                (b"gXYZ", xyz_tag(0.3850649, 0.7168786, 0.0971045)),
                (b"bXYZ", xyz_tag(0.1430804, 0.0606169, 0.7141733)),
                (b"rTRC", trc.to_vec()),
                (b"gTRC", trc.to_vec()),
                (b"bTRC", trc.to_vec()),
            ],
        )
    }

    fn gray_profile(trc: &[u8]) -> Vec<u8> {
        build(b"GRAY", b"XYZ ", &[(b"kTRC", trc.to_vec())])
    }

    // ---------- 测试用的换算与对照 ----------

    /// 灰度 v 经 `to_srgb` 之后的值。
    fn gray_through(conv: &ToSrgb, v: u8) -> [u8; 3] {
        let mut b = Bitmap::from_rgb8(1, 1, &[v, v, v]);
        conv.apply(&mut b);
        [(b.px[0] >> 16) as u8, (b.px[0] >> 8) as u8, b.px[0] as u8]
    }

    /// 线性光强 → sRGB 8 位值（独立于被测代码的参照实现）。
    fn srgb_encode(lin: f64) -> u8 {
        let v = if lin <= 0.003_130_8 {
            12.92 * lin
        } else {
            1.055 * lin.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0 + 0.5) as u8
    }

    #[track_caller]
    fn assert_gray_matches(conv: &ToSrgb, curve: impl Fn(f64) -> f64) {
        for v in 0..=255u8 {
            let want = srgb_encode(curve(f64::from(v) / 255.0));
            let [r, g, b] = gray_through(conv, v);
            assert!(r == g && g == b, "灰 {v} 不再是灰色");
            assert!(r.abs_diff(want) <= 1, "灰 {v}：得到 {r}，期望 {want}");
        }
    }

    // ---------- 真实的配置文件，对照 LittleCMS ----------

    /// LittleCMS（相对色度、无黑点补偿）换算 → sRGB 的结果。样本见 `SAMPLES`。
    const SAMPLES: [[u8; 3]; 15] = [
        [0, 0, 0],
        [255, 255, 255],
        [128, 128, 128],
        [64, 64, 64],
        [200, 200, 200],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [200, 100, 50],
        [30, 120, 220],
        [90, 160, 90],
        [220, 190, 160],
        [10, 10, 40],
        [250, 240, 20],
        [120, 60, 180],
    ];

    const DISPLAY_P3: [[u8; 3]; 15] = [
        [0, 0, 0],
        [255, 255, 255],
        [128, 128, 128],
        [64, 64, 64],
        [200, 200, 200],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [215, 93, 31],
        [0, 122, 227],
        [61, 162, 81],
        [226, 189, 156],
        [10, 10, 42],
        [252, 240, 0],
        [129, 56, 187],
    ];

    const ADOBE_RGB: [[u8; 3]; 15] = [
        [0, 0, 0],
        [255, 255, 255],
        [129, 129, 129],
        [62, 62, 62],
        [201, 201, 201],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [227, 100, 42],
        [0, 121, 224],
        [0, 161, 85],
        [231, 191, 160],
        [3, 3, 36],
        [254, 240, 0],
        [137, 57, 185],
    ];

    const PRO_PHOTO: [[u8; 3]; 15] = [
        [0, 0, 0],
        [255, 255, 255],
        [146, 146, 146],
        [81, 81, 81],
        [210, 210, 210],
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 80, 47],
        [0, 151, 238],
        [0, 187, 94],
        [255, 195, 171],
        [0, 9, 57],
        [255, 241, 0],
        [150, 49, 205],
    ];

    #[track_caller]
    fn assert_matches_littlecms(profile: &[u8], golden: &[[u8; 3]; 15], tolerance: u8) {
        let conv = to_srgb(profile).expect("应当认得这个配置文件");
        let rgb: Vec<u8> = SAMPLES.iter().flatten().copied().collect();
        let mut b = Bitmap::from_rgb8(SAMPLES.len(), 1, &rgb);
        conv.apply(&mut b);
        for ((input, want), &px) in SAMPLES.iter().zip(golden).zip(&b.px) {
            let got = [(px >> 16) as u8, (px >> 8) as u8, px as u8];
            assert!(
                got.iter()
                    .zip(want)
                    .all(|(g, w)| g.abs_diff(*w) <= tolerance),
                "{input:?}：得到 {got:?}，LittleCMS 给出 {want:?}"
            );
        }
    }

    #[test]
    fn display_p3_matches_littlecms() {
        assert_matches_littlecms(profile!("DisplayP3-v4"), &DISPLAY_P3, 1);
        assert_matches_littlecms(profile!("DisplayP3-v2-micro"), &DISPLAY_P3, 1);
    }

    #[test]
    fn adobe_rgb_matches_littlecms() {
        assert_matches_littlecms(profile!("AdobeCompat-v2"), &ADOBE_RGB, 1);
        assert_matches_littlecms(profile!("AdobeCompat-v4"), &ADOBE_RGB, 1);
    }

    #[test]
    fn prophoto_matches_littlecms() {
        assert_matches_littlecms(profile!("ProPhoto-v4"), &PRO_PHOTO, 1);
    }

    #[test]
    fn srgb_profiles_need_no_conversion() {
        for p in [
            profile!("sRGB-v4"),
            profile!("sRGB-v2-micro"),
            profile!("sRGB-v2-nano"),
            profile!("sGrey-v4"),
            profile!("sGrey-v2-nano"),
        ] {
            assert!(to_srgb(p).is_none());
        }
    }

    // ---------- 曲线的各种写法 ----------

    #[test]
    fn gamma_curves_follow_their_exponent() {
        // γ 以 u8Fixed8 存储：2.2 存成 563/256 = 2.19922
        for g in [1.0, 1.8, 2.2, 2.6] {
            let conv = to_srgb(&srgb_primaries(&gamma_tag(g))).expect("γ 与 sRGB 不同");
            let g = (g * 256.0f64).round() / 256.0;
            assert_gray_matches(&conv, |x| x.powf(g));
        }
    }

    #[test]
    fn zero_point_curve_is_linear() {
        let conv = to_srgb(&srgb_primaries(&curv_table(&[]))).unwrap();
        assert_gray_matches(&conv, |x| x);
    }

    #[test]
    fn sampled_curves_are_interpolated() {
        // 两个点：线性
        let conv = to_srgb(&srgb_primaries(&curv_table(&[0, 65535]))).unwrap();
        assert_gray_matches(&conv, |x| x);
        // 256 个点的 γ2.0 采样表
        let points: Vec<u16> = (0..256)
            .map(|i| ((f64::from(i) / 255.0).powi(2) * 65535.0).round() as u16)
            .collect();
        let conv = to_srgb(&srgb_primaries(&curv_table(&points))).unwrap();
        assert_gray_matches(&conv, |x| x * x);
        // 三个点：中间折一下
        let conv = to_srgb(&srgb_primaries(&curv_table(&[0, 16384, 65535]))).unwrap();
        assert_gray_matches(&conv, |x| {
            if x <= 0.5 {
                x * 2.0 * 0.25
            } else {
                0.25 + (x - 0.5) * 2.0 * 0.75
            }
        });
    }

    #[test]
    fn parametric_curves_follow_their_formulas() {
        let (g, a, b, c, d, e, f) = (2.2, 0.9, 0.1, 0.25, 0.3, 0.02, 0.01);
        // 1 型：x ≥ −b/a 时 (a·x+b)^g，否则 0；再把 b 取成 0 以免拐点落在 0 以下
        let conv = to_srgb(&srgb_primaries(&para_tag(0, &[g]))).unwrap();
        assert_gray_matches(&conv, |x| x.powf(g));
        let conv = to_srgb(&srgb_primaries(&para_tag(1, &[g, a, b]))).unwrap();
        assert_gray_matches(&conv, |x| {
            if x >= -b / a {
                (a * x + b).powf(g)
            } else {
                0.0
            }
        });
        let conv = to_srgb(&srgb_primaries(&para_tag(2, &[g, a, b, c]))).unwrap();
        assert_gray_matches(&conv, |x| {
            if x >= -b / a {
                (a * x + b).powf(g) + c
            } else {
                c
            }
        });
        let conv = to_srgb(&srgb_primaries(&para_tag(3, &[g, a, b, c, d]))).unwrap();
        assert_gray_matches(&conv, |x| if x >= d { (a * x + b).powf(g) } else { c * x });
        let conv = to_srgb(&srgb_primaries(&para_tag(4, &[g, a, b, c, d, e, f]))).unwrap();
        assert_gray_matches(&conv, |x| {
            if x >= d {
                (a * x + b).powf(g) + e
            } else {
                c * x + f
            }
        });
    }

    #[test]
    fn the_srgb_parametric_curve_is_recognised_as_srgb() {
        // ICC v4 里描述 sRGB 的写法：3 型，γ2.4
        let trc = para_tag(3, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045]);
        assert!(to_srgb(&srgb_primaries(&trc)).is_none());
    }

    #[test]
    fn gray_profiles_use_their_curve() {
        let conv = to_srgb(&gray_profile(&gamma_tag(2.2))).expect("γ2.2 的灰度空间不是 sRGB");
        let g = (2.2f64 * 256.0).round() / 256.0;
        assert_gray_matches(&conv, |x| x.powf(g));
        let conv = to_srgb(&gray_profile(&gamma_tag(1.0))).unwrap();
        assert_gray_matches(&conv, |x| x);
    }

    #[test]
    fn colour_primaries_come_from_the_colorant_tags() {
        // sRGB 的曲线，红、绿原色互换：输入的红通道其实是绿，绿通道其实是红，换算后两个通道对调
        let curve = para_tag(3, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045]);
        let swapped = build(
            b"RGB ",
            b"XYZ ",
            &[
                (b"rXYZ", xyz_tag(0.3850649, 0.7168786, 0.0971045)),
                (b"gXYZ", xyz_tag(0.4360747, 0.2225045, 0.0139322)),
                (b"bXYZ", xyz_tag(0.1430804, 0.0606169, 0.7141733)),
                (b"rTRC", curve.clone()),
                (b"gTRC", curve.clone()),
                (b"bTRC", curve),
            ],
        );
        let conv = to_srgb(&swapped).expect("原色对调了，不是 sRGB");
        let mut b = Bitmap::from_rgb8(1, 1, &[200, 100, 50]);
        conv.apply(&mut b);
        let got = [(b.px[0] >> 16) as u8, (b.px[0] >> 8) as u8, b.px[0] as u8];
        let want = [100u8, 200, 50];
        assert!(
            got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1),
            "得到 {got:?}，期望 {want:?}"
        );
    }

    #[test]
    fn implausible_colorants_are_not_trusted() {
        let curve = gamma_tag(2.2);
        let with_primaries = |r: [f64; 3], g: [f64; 3], b: [f64; 3]| {
            build(
                b"RGB ",
                b"XYZ ",
                &[
                    (b"rXYZ", xyz_tag(r[0], r[1], r[2])),
                    (b"gXYZ", xyz_tag(g[0], g[1], g[2])),
                    (b"bXYZ", xyz_tag(b[0], b[1], b[2])),
                    (b"rTRC", curve.clone()),
                    (b"gTRC", curve.clone()),
                    (b"bTRC", curve.clone()),
                ],
            )
        };
        // 全是 0：换算会把所有颜色变成黑色
        assert!(to_srgb(&with_primaries([0.0; 3], [0.0; 3], [0.0; 3])).is_none());
        // 加起来不是 D50 的白
        let p = ([0.4, 0.2, 0.01], [0.3, 0.7, 0.1], [0.14, 0.06, 0.71]);
        assert!(to_srgb(&with_primaries(p.0, p.1, p.2)).is_none());
        // 正常的则认
        let srgb = (
            [0.4360747, 0.2225045, 0.0139322],
            [0.3850649, 0.7168786, 0.0971045],
            [0.1430804, 0.0606169, 0.7141733],
        );
        assert!(to_srgb(&with_primaries(srgb.0, srgb.1, srgb.2)).is_some());
    }

    #[test]
    fn neutral_stays_neutral_for_every_gray() {
        // 黑白照片的配置文件（γ 与 sRGB 不同）：换算之后不应让灰色带上色偏
        for profile in [
            srgb_primaries(&gamma_tag(1.8)),
            srgb_primaries(&gamma_tag(2.2)),
            profile!("AdobeCompat-v2").to_vec(),
            profile!("DisplayP3-v4").to_vec(),
            profile!("ProPhoto-v4").to_vec(),
        ] {
            let conv = to_srgb(&profile).unwrap();
            for v in 0..=255u8 {
                let [r, g, b] = gray_through(&conv, v);
                assert!(r == g && g == b, "灰 {v} 变成了 {r},{g},{b}");
            }
        }
    }

    // ---------- 不认识的配置文件 ----------

    #[test]
    fn profiles_that_are_not_matrix_shaper_are_left_alone() {
        let curve = gamma_tag(2.2);
        let good = srgb_primaries(&curve);
        assert!(to_srgb(&good).is_some());

        // CMYK
        let mut cmyk = good.clone();
        cmyk[16..20].copy_from_slice(b"CMYK");
        assert!(to_srgb(&cmyk).is_none());
        // Lab 连接空间
        let mut lab = good.clone();
        lab[20..24].copy_from_slice(b"Lab ");
        assert!(to_srgb(&lab).is_none());
        // iccMAX（v5）
        let mut v5 = good.clone();
        v5[8] = 5;
        assert!(to_srgb(&v5).is_none());
        // 缺原色
        let no_primaries = build(
            b"RGB ",
            b"XYZ ",
            &[
                (b"rTRC", curve.clone()),
                (b"gTRC", curve.clone()),
                (b"bTRC", curve.clone()),
            ],
        );
        assert!(to_srgb(&no_primaries).is_none());
        // 缺一条曲线
        let no_blue_curve = build(
            b"RGB ",
            b"XYZ ",
            &[
                (b"rXYZ", xyz_tag(0.4360747, 0.2225045, 0.0139322)),
                (b"gXYZ", xyz_tag(0.3850649, 0.7168786, 0.0971045)),
                (b"bXYZ", xyz_tag(0.1430804, 0.0606169, 0.7141733)),
                (b"rTRC", curve.clone()),
                (b"gTRC", curve),
            ],
        );
        assert!(to_srgb(&no_blue_curve).is_none());
        // 签名对不上
        let mut no_magic = good.clone();
        no_magic[36] = b'x';
        assert!(to_srgb(&no_magic).is_none());
        // 空的与乱码
        assert!(to_srgb(&[]).is_none());
        assert!(to_srgb(&[0; 300]).is_none());
        assert!(to_srgb(&[0xFF; 300]).is_none());
    }

    #[test]
    fn curves_that_cannot_be_evaluated_are_refused() {
        // 参数型 1、2：a = 0 时拐点 −b/a 没有意义
        for kind in [1, 2] {
            assert!(to_srgb(&srgb_primaries(&para_tag(kind, &[2.2, 0.0, 0.0, 0.0]))).is_none());
        }
        // 未知的参数型号与点数过多的表
        assert!(to_srgb(&srgb_primaries(&para_tag(9, &[2.2]))).is_none());
        let mut huge = b"curv\0\0\0\0".to_vec();
        huge.extend(u32::MAX.to_be_bytes());
        assert!(to_srgb(&srgb_primaries(&huge)).is_none());
        // 声称有 1000 个点，实际没给
        let mut short = b"curv\0\0\0\0".to_vec();
        short.extend(1000u32.to_be_bytes());
        assert!(to_srgb(&srgb_primaries(&short)).is_none());
    }

    /// 配置文件被截断或改坏，只会认不出，不会 panic。
    #[test]
    fn damaged_profiles_never_panic() {
        for original in [
            profile!("DisplayP3-v4"),
            profile!("AdobeCompat-v2"),
            profile!("sGrey-v4"),
        ] {
            for len in 0..original.len() {
                let _ = to_srgb(&original[..len]);
            }
            for i in 0..original.len() {
                for patch in [0x00, 0xFF, 0x80, 0x01] {
                    let mut damaged = original.to_vec();
                    damaged[i] = patch;
                    if let Some(conv) = to_srgb(&damaged) {
                        let _ = gray_through(&conv, 100);
                    }
                }
            }
        }
    }

    /// 标签表里的偏移与长度被改成极端值：不溢出、不越界。
    #[test]
    fn absurd_tag_table_entries_are_survived() {
        let original = profile!("DisplayP3-v4");
        let count = be32(original, HEADER).unwrap() as usize;
        for entry in 0..count {
            let at = HEADER + 4 + entry * 12;
            for field in [4, 8] {
                for value in [u32::MAX, u32::MAX - 3, 0x8000_0000, 0] {
                    let mut damaged = original.to_vec();
                    damaged[at + field..at + field + 4].copy_from_slice(&value.to_be_bytes());
                    let _ = to_srgb(&damaged);
                }
            }
        }
        // 标签个数也可能是个天文数字
        let mut many = original.to_vec();
        many[HEADER..HEADER + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        let _ = to_srgb(&many);
    }

    /// v2 的 `desc` 型与 v4 的 `mluc` 型，都读得出名字。
    #[test]
    fn profiles_tell_their_names() {
        assert_eq!(
            description(profile!("AdobeCompat-v2")).as_deref(),
            Some("A98C")
        );
        assert_eq!(
            description(profile!("DisplayP3-v2-micro")).as_deref(),
            Some("uP3")
        );
        assert_eq!(
            description(profile!("AdobeCompat-v4")).as_deref(),
            Some("A98C")
        );
        assert_eq!(
            description(profile!("ProPhoto-v4")).as_deref(),
            Some("ROMM")
        );
        // 灰度与不能换算的配置文件也有名字
        assert_eq!(description(profile!("sGrey-v4")).as_deref(), Some("sGry"));
    }

    #[test]
    fn a_name_is_trimmed_and_capped() {
        let ascii = |text: &str| {
            let mut t = b"desc\0\0\0\0".to_vec();
            t.extend(((text.len() + 1) as u32).to_be_bytes());
            t.extend(text.as_bytes());
            t.push(0);
            t
        };
        let named = |tag: Vec<u8>| build(b"RGB ", b"XYZ ", &[(b"desc", tag)]);
        assert_eq!(
            description(&named(ascii("  Display P3 \n"))).as_deref(),
            Some("Display P3")
        );
        assert_eq!(description(&named(ascii("   "))), None);
        let long = "x".repeat(500);
        assert_eq!(description(&named(ascii(&long))).map(|n| n.len()), Some(80));
        // 不是文字型的标签（比如有人把它写成了曲线）
        assert_eq!(description(&named(gamma_tag(2.2))), None);
        // 没有 desc 标签
        assert_eq!(description(&build(b"RGB ", b"XYZ ", &[])), None);
    }

    #[test]
    fn names_survive_damage() {
        for original in [profile!("DisplayP3-v4"), profile!("AdobeCompat-v2")] {
            for len in 0..original.len() {
                let _ = description(&original[..len]);
            }
            for i in 0..original.len() {
                for patch in [0x00, 0xFF, 0x80, 0x01] {
                    let mut damaged = original.to_vec();
                    damaged[i] = patch;
                    let _ = description(&damaged);
                }
            }
        }
        // 文字的长度与偏移被改成极端值
        let mut huge = b"desc\0\0\0\0".to_vec();
        huge.extend(u32::MAX.to_be_bytes());
        assert_eq!(
            description(&build(b"RGB ", b"XYZ ", &[(b"desc", huge)])),
            None
        );
        let mut far = b"mluc\0\0\0\0".to_vec();
        far.extend([0, 0, 0, 1, 0, 0, 0, 12, b'e', b'n', b'U', b'S']);
        far.extend(u32::MAX.to_be_bytes());
        far.extend(u32::MAX.to_be_bytes());
        assert_eq!(
            description(&build(b"RGB ", b"XYZ ", &[(b"desc", far)])),
            None
        );
    }
}
