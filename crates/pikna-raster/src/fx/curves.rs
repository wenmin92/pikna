//! 色阶、自动色阶、明暗域与色彩平衡：都是改“输入—输出”曲线的逐像素滤镜。
//!
//! 同样在非预乘颜色上做（见 [`super::pointwise::map_rgb`]）。色阶与色彩平衡给每个通道一张 256 项的
//! 查找表；明暗域按明度（三个分量里最大的）定一个缩放比，三个分量一起乘，色相与饱和度不变，
//! 也不会越界。

use super::pointwise::map_rgb;
use super::Channel;
use crate::straight::unpremultiply;
use crate::Bitmap;

/// 自动色阶每一头舍掉的像素比例，万分之几：0.5%。孤零零的几个死黑点、亮斑不该把整幅图的范围撑开。
pub(super) const AUTO_CLIP: u64 = 50;

/// 色彩平衡在中间调的最大偏移（色阶数）：滑块拉满（±100）时，中间调的那个通道多或少这么多。
const BALANCE_REACH: f64 = 64.0;

type Lut = [u8; 256];

fn identity() -> Lut {
    std::array::from_fn(|v| v as u8)
}

fn paint(bmp: &Bitmap, luts: &[Lut; 3]) -> Bitmap {
    map_rgb(bmp, |r, g, b| {
        (
            u32::from(luts[0][r as usize]),
            u32::from(luts[1][g as usize]),
            u32::from(luts[2][b as usize]),
        )
    })
}

// ---------- 色阶 ----------

/// 色阶的查找表：`black` 及以下压成 0，`white` 及以上拉成 255，中间按伽马 `gamma`（100 倍，
/// 大于 100 提亮中间调）分配。黑点与白点不合理（白点不比黑点大）时把白点推到黑点之上。
fn levels_lut(black: u32, white: u32, gamma: u32) -> Lut {
    let black = black.min(254);
    let white = white.clamp(black + 1, 255);
    let inv_gamma = 100.0 / f64::from(gamma.clamp(10, 300));
    let span = f64::from(white - black);
    std::array::from_fn(|v| {
        let t = ((v as f64 - f64::from(black)) / span).clamp(0.0, 1.0);
        (255.0 * t.powf(inv_gamma)).round() as u8
    })
}

/// 色阶：`channel` 通道里 `black` 以下的压成黑、`white` 以上的拉成白，中间按 `gamma` 分配。
pub(super) fn levels(bmp: &Bitmap, channel: Channel, black: u32, white: u32, gamma: u32) -> Bitmap {
    let lut = levels_lut(black, white, gamma);
    let id = identity();
    let luts = match channel {
        Channel::All => [lut, lut, lut],
        Channel::Red => [lut, id, id],
        Channel::Green => [id, lut, id],
        Channel::Blue => [id, id, lut],
    };
    paint(bmp, &luts)
}

// ---------- 自动色阶 ----------

/// 红、绿、蓝三个通道各自的直方图（非预乘的值）。全透明的像素没有颜色，不进统计。
fn histograms(bmp: &Bitmap) -> [[u64; 256]; 3] {
    let mut hist = [[0u64; 256]; 3];
    for &p in &bmp.px {
        let a = p >> 24;
        if a == 0 {
            continue;
        }
        for (h, shift) in hist.iter_mut().zip([16, 8, 0]) {
            h[unpremultiply((p >> shift) & 0xFF, a) as usize] += 1;
        }
    }
    hist
}

/// 从 `counts`（各档的像素数，从哪头排起由调用的人定）的开头数起，累计的像素数头一次超过 `cut` 的那一档。
fn first_beyond<'a>(mut counts: impl Iterator<Item = (usize, &'a u64)>, cut: u64) -> Option<u32> {
    let mut seen = 0;
    counts.find_map(|(v, &n)| {
        seen += n;
        (seen > cut).then_some(v as u32)
    })
}

/// 直方图两头各舍掉 [`AUTO_CLIP`] 之后剩下的范围：（黑点，白点）。没有像素、或者只剩一种值
/// （没有范围可拉）时是 `None`。
fn ends(hist: &[u64; 256]) -> Option<(u32, u32)> {
    let total: u64 = hist.iter().sum();
    let cut = total * AUTO_CLIP / 10_000;
    let black = first_beyond(hist.iter().enumerate(), cut)?;
    let white = first_beyond(hist.iter().enumerate().rev(), cut)?;
    (white > black).then_some((black, white))
}

/// 自动色阶给的黑点与白点。`Channel::All` 看三个通道的直方图加在一起（三个通道用同一对，
/// 颜色不会偏）；单个通道只看它自己。没有范围可拉就是 `None`。色阶面板的“自动”按钮就是用它。
pub(super) fn auto_range(bmp: &Bitmap, channel: Channel) -> Option<(u32, u32)> {
    let hist = histograms(bmp);
    match channel {
        Channel::All => {
            let mut sum = [0u64; 256];
            for h in &hist {
                for (s, n) in sum.iter_mut().zip(h) {
                    *s += n;
                }
            }
            ends(&sum)
        }
        Channel::Red => ends(&hist[0]),
        Channel::Green => ends(&hist[1]),
        Channel::Blue => ends(&hist[2]),
    }
}

/// 自动色阶：红、绿、蓝各自把舍掉两头之后的范围线性拉满 0..=255。三个通道分开算，
/// 所以偏色（整张图泛黄、泛蓝）也会一起纠正；某个通道里只有一种值时它不动。
pub(super) fn auto_levels(bmp: &Bitmap) -> Bitmap {
    let luts = histograms(bmp).map(|h| match ends(&h) {
        Some((black, white)) => levels_lut(black, white, 100),
        None => identity(),
    });
    paint(bmp, &luts)
}

// ---------- 明暗域 ----------

/// 明暗域的查找表：以明度 `v` 为输入、新明度为输出。暗部的权重是 `(1−x)²`、亮部是 `x²`
/// （`x = v/255`），两头最强、中间最弱；各按 `2^(滑块/100)` 的伽马调，再按权重做指数上的混合，
/// 所以曲线连续，也从不倒退。
fn tone_lut(shadows: i32, highlights: i32) -> Lut {
    let shadow_gamma = (f64::from(shadows) / 100.0).exp2();
    let highlight_gamma = (f64::from(highlights) / 100.0).exp2();
    std::array::from_fn(|v| {
        let x = v as f64 / 255.0;
        let gamma = shadow_gamma.powf((1.0 - x).powi(2)) * highlight_gamma.powf(x * x);
        (255.0 * x.powf(1.0 / gamma)).round() as u8
    })
}

/// 明暗域：`shadows` 调暗部、`highlights` 调亮部（都是 −100..=100，正数提亮、负数压暗）。
/// 明度取三个分量里最大的那个；三个分量按同一比例缩放，色相与饱和度不变。
pub(super) fn tone(bmp: &Bitmap, shadows: i32, highlights: i32) -> Bitmap {
    let lut = tone_lut(shadows.clamp(-100, 100), highlights.clamp(-100, 100));
    map_rgb(bmp, |r, g, b| {
        let v = r.max(g).max(b);
        if v == 0 {
            return (0, 0, 0);
        }
        let t = u32::from(lut[v as usize]);
        (
            (r * t + v / 2) / v,
            (g * t + v / 2) / v,
            (b * t + v / 2) / v,
        )
    })
}

// ---------- 色彩平衡 ----------

/// 一个通道的色彩平衡查找表：偏移量是 `4x(1−x)` 的形状（x = 值/255），中间调最大，
/// 纯黑与纯白不动——黑的还是黑的，白的还是白的，只是中间的颜色偏过去。
fn balance_lut(slider: i32) -> Lut {
    let reach = f64::from(slider.clamp(-100, 100)) / 100.0 * BALANCE_REACH;
    std::array::from_fn(|v| {
        let x = v as f64 / 255.0;
        (v as f64 + reach * 4.0 * x * (1.0 - x))
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

/// 色彩平衡：`red`、`green`、`blue`（−100..=100）依次让红、绿、蓝通道多（正数）或少（负数）一些；
/// 少红就是多青，少绿是多洋红，少蓝是多黄。
pub(super) fn balance(bmp: &Bitmap, red: i32, green: i32, blue: i32) -> Bitmap {
    paint(
        bmp,
        &[balance_lut(red), balance_lut(green), balance_lut(blue)],
    )
}

#[cfg(test)]
mod tests;
