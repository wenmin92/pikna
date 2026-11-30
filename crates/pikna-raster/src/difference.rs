//! 两幅画面的差异：对比两张图时，一眼看出哪里不一样。
//!
//! 比的是眼睛看到的样子（已经画好、透明处垫过底色的屏幕像素），不是两张图各自的像素：
//! 两张图大小不同、摆放的缩放不同，只有画到同一块屏幕上才谈得上“同一个位置”。

use crate::par;

/// 把 `base` 逐点换成它与 `other` 的差：红、绿、蓝各取差的绝对值，乘 `gain` 放大（最大 255）。
/// 一样的地方是黑的，差得越多越亮，哪一路不一样就偏哪一种颜色。结果不透明。
///
/// 两块缓冲一行都是 `width` 个像素，大小应当相同；`other` 比 `base` 短时，多出来的行原样不动。
pub fn difference(base: &mut [u32], width: usize, other: &[u32], gain: u32) {
    if width == 0 {
        return;
    }
    par::rows(base, width, |y, line| {
        let Some(from) = other.get(y * width..(y + 1) * width) else {
            return;
        };
        for (o, &q) in line.iter_mut().zip(from) {
            let p = *o;
            let level = |shift: u32| {
                let (a, b) = ((p >> shift) & 0xFF, (q >> shift) & 0xFF);
                (a.abs_diff(b).saturating_mul(gain)).min(255)
            };
            *o = 0xFF00_0000 | level(16) << 16 | level(8) << 8 | level(0);
        }
    });
}

#[cfg(test)]
mod tests;
