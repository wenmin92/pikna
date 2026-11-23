//! 滤镜：色彩校正、模糊、锐化、换色、降噪与几种效果。
//!
//! 参数全是整数：[`Fx`] 可以复制、比较，直接当作一步编辑存进历史。以像素计的参数
//! （模糊半径、马赛克方块、降噪半径……）都是按原图算的；滤镜作用在缩小的预览代理上时，由 `scale`
//! （代理像素 / 原图像素）换算，预览与最终结果看上去就是同一回事。
//!
//! 位图是预乘 alpha 的。逐像素改色的滤镜先还原成非预乘颜色再改、改完重新预乘，alpha 不动；
//! 邻域滤镜（模糊、锐化、浮雕……）直接在预乘分量上做——线性运算对预乘数据本来就对，
//! 做完把颜色压到不超过 alpha，保住预乘不变量。

mod blur;
mod conv;
mod pointwise;
mod recolor;
mod window;

#[cfg(test)]
mod tests;

pub use recolor::hue_of;

use crate::Bitmap;

/// 预乘 ARGB 里四个通道（A、R、G、B）的移位。
const SHIFTS: [u32; 4] = [24, 16, 8, 0];

/// 色彩校正的各项。取各自的中性值（伽马为 100）时什么也不改。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Adjust {
    /// 亮度，−100..=100。
    pub brightness: i32,
    /// 对比度，−100..=100。
    pub contrast: i32,
    /// 伽马的 100 倍，10..=300（100 即 1.0）：大于 1 提亮中间调，小于 1 压暗。
    pub gamma: u32,
    /// 饱和度，−100..=100：−100 是黑白，+100 是两倍。
    pub saturation: i32,
    /// 色相旋转的度数，−180..=180。
    pub hue: i32,
}

impl Adjust {
    pub const NEUTRAL: Adjust = Adjust {
        brightness: 0,
        contrast: 0,
        gamma: 100,
        saturation: 0,
        hue: 0,
    };
}

/// 一个滤镜及其参数。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fx {
    Adjust(Adjust),
    /// 高斯模糊：`radius` 是标准差，单位十分之一像素。
    Blur {
        radius: u32,
    },
    /// 反锐化掩模：`amount` 是增强的百分比，`radius` 同模糊（十分之一像素），
    /// `threshold`（0..=255）以下的差别不增强。
    Sharpen {
        amount: u32,
        radius: u32,
        threshold: u32,
    },
    /// 黑白。
    Grayscale,
    /// 棕褐色（旧照片）。
    Sepia,
    /// 反色（底片）。
    Invert,
    Emboss,
    /// 提取边缘。
    Edges,
    /// 马赛克：方块边长（像素）。
    Pixelate {
        block: u32,
    },
    /// 色调分离：每个通道保留的色阶数。
    Posterize {
        levels: u32,
    },
    /// 均衡化：把明度的分布拉匀，暗处与亮处的细节都浮出来。
    Equalize,
    /// 降噪（中值滤波）：`radius` 是窗口半径（像素），`amount` 是中值占的百分比。
    Denoise {
        radius: u32,
        amount: u32,
    },
    /// 柔焦：`radius` 同模糊（十分之一像素），`amount` 是光晕的百分比。
    SoftFocus {
        radius: u32,
        amount: u32,
    },
    /// 扩散：每个像素换成 `distance` 像素以内随机的一个。
    Diffuse {
        distance: u32,
    },
    /// 油画：`radius` 是笔触大小（像素），亮度分成 `levels` 档。
    OilPaint {
        radius: u32,
        levels: u32,
    },
    /// 颜色滤镜：蒙上一层色相为 `hue`（度）的色调、明暗不变，`density` 是浓度的百分比。
    Tint {
        hue: u32,
        density: u32,
    },
    /// 替换颜色：色相在 `hue`（度）两侧各 `range` 度以内的颜色，色相转 `shift` 度、
    /// 饱和度与明度各调 `saturation`、`lightness`（都是 −100..=100）。
    Recolor {
        hue: u32,
        range: u32,
        shift: i32,
        saturation: i32,
        lightness: i32,
    },
}

impl Fx {
    /// 这组参数不会改动任何像素（界面据此停用“应用”）。
    pub fn is_noop(&self) -> bool {
        match *self {
            Fx::Adjust(a) => a == Adjust::NEUTRAL,
            Fx::Blur { radius } => radius == 0,
            Fx::Sharpen { amount, radius, .. }
            | Fx::Denoise { radius, amount }
            | Fx::SoftFocus { radius, amount } => amount == 0 || radius == 0,
            Fx::Pixelate { block } => block <= 1,
            Fx::Posterize { levels } => levels >= 256,
            Fx::Diffuse { distance } => distance == 0,
            Fx::OilPaint { radius, .. } => radius == 0,
            Fx::Tint { density, .. } => density == 0,
            Fx::Recolor {
                shift,
                saturation,
                lightness,
                ..
            } => shift.clamp(-180, 180) == 0 && saturation == 0 && lightness == 0,
            Fx::Grayscale | Fx::Sepia | Fx::Invert | Fx::Emboss | Fx::Edges | Fx::Equalize => false,
        }
    }

    /// 对 `bmp` 施加这个滤镜，得到新位图。`scale` 是 `bmp` 相对原图的缩放比
    /// （原图本身就是 1；预览用的缩小代理小于 1），以像素计的参数按它换算。
    pub fn apply(&self, bmp: &Bitmap, scale: f64) -> Bitmap {
        if self.is_noop() || bmp.w == 0 || bmp.h == 0 {
            return bmp.clone();
        }
        let scale = sane(scale);
        match *self {
            Fx::Adjust(a) => pointwise::adjust(bmp, a),
            Fx::Blur { radius } => blur::gaussian(bmp, sigma(radius, scale)),
            Fx::Sharpen {
                amount,
                radius,
                threshold,
            } => blur::unsharp(bmp, sigma(radius, scale), amount, threshold),
            Fx::Grayscale => pointwise::grayscale(bmp),
            Fx::Sepia => pointwise::sepia(bmp),
            Fx::Invert => pointwise::invert(bmp),
            Fx::Posterize { levels } => pointwise::posterize(bmp, levels),
            Fx::Emboss => conv::emboss(bmp),
            Fx::Edges => conv::edges(bmp),
            Fx::Pixelate { block } => conv::pixelate(bmp, block_side(block, scale)),
            Fx::Equalize => pointwise::equalize(bmp),
            Fx::Denoise { radius, amount } => {
                window::median(bmp, scaled(radius, scale, window::MAX_RADIUS), amount)
            }
            Fx::SoftFocus { radius, amount } => blur::soft_focus(bmp, sigma(radius, scale), amount),
            Fx::Diffuse { distance } => {
                conv::diffuse(bmp, scaled(distance, scale, conv::MAX_DIFFUSE))
            }
            Fx::OilPaint { radius, levels } => {
                window::oil(bmp, scaled(radius, scale, window::MAX_RADIUS), levels)
            }
            Fx::Tint { hue, density } => recolor::tint(bmp, hue, density),
            Fx::Recolor {
                hue,
                range,
                shift,
                saturation,
                lightness,
            } => recolor::recolor(bmp, hue, range, shift, saturation, lightness),
        }
    }

    /// 只对位图的一块施加滤镜时，这块四周要多带的像素数：带够了，块里面的结果就和在整幅图上
    /// 算的逐像素一致（块的哪一侧贴着图边，那一侧就不用带）。`scale` 同 [`Fx::apply`]。
    pub fn margin(&self, scale: f64) -> usize {
        let scale = sane(scale);
        match *self {
            Fx::Blur { radius } | Fx::Sharpen { radius, .. } | Fx::SoftFocus { radius, .. } => {
                blur::reach(sigma(radius, scale))
            }
            Fx::Emboss | Fx::Edges => 1,
            Fx::Denoise { radius, .. } | Fx::OilPaint { radius, .. } => {
                scaled(radius, scale, window::MAX_RADIUS)
            }
            // 扩散的随机数只看块内的坐标：块里的结果与整幅图上的不是同一批，但分布一样，预览够用
            Fx::Diffuse { distance } => scaled(distance, scale, conv::MAX_DIFFUSE),
            Fx::Adjust(_)
            | Fx::Grayscale
            | Fx::Sepia
            | Fx::Invert
            | Fx::Pixelate { .. }
            | Fx::Posterize { .. }
            | Fx::Equalize
            | Fx::Tint { .. }
            | Fx::Recolor { .. } => 0,
        }
    }

    /// 滤镜把图像按固定的格子切开各算各的（马赛克）时的格子边长，其余滤镜是 1。取一块来算时，
    /// 块的边界要对齐到格子（到图边为止），块里的格子才和整幅图上的是同一批。`scale` 同 [`Fx::apply`]。
    pub fn grid(&self, scale: f64) -> usize {
        match *self {
            Fx::Pixelate { block } => block_side(block, sane(scale)),
            Fx::Adjust(_)
            | Fx::Blur { .. }
            | Fx::Sharpen { .. }
            | Fx::Grayscale
            | Fx::Sepia
            | Fx::Invert
            | Fx::Emboss
            | Fx::Edges
            | Fx::Posterize { .. }
            | Fx::Equalize
            | Fx::Denoise { .. }
            | Fx::SoftFocus { .. }
            | Fx::Diffuse { .. }
            | Fx::OilPaint { .. }
            | Fx::Tint { .. }
            | Fx::Recolor { .. } => 1,
        }
    }
}

/// 缩放比必须是正的有限数，否则当作 1。
fn sane(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// 十分之一像素（原图上）→ 缩放比 `scale` 下的像素。
fn sigma(tenths: u32, scale: f64) -> f64 {
    f64::from(tenths) / 10.0 * scale
}

/// 马赛克方块在缩放比 `scale` 下的边长（像素，至少 1）。
fn block_side(block: u32, scale: f64) -> usize {
    (f64::from(block) * scale).round().max(1.0) as usize
}

/// 以像素计的半径、距离在缩放比 `scale` 下的数值，最多 `cap`。缩得很小的预览上，一两个像素的
/// 半径四舍五入成 0，这时那一步就是空操作——和把原图缩小了看一样：降噪、扩散这类细粒度的效果本来就看不出来。
fn scaled(value: u32, scale: f64, cap: usize) -> usize {
    ((f64::from(value) * scale).round() as usize).min(cap)
}

impl Bitmap {
    /// 施加滤镜 `fx`，见 [`Fx::apply`]。
    pub fn filtered(&self, fx: Fx, scale: f64) -> Bitmap {
        fx.apply(self, scale)
    }
}
