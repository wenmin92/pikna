//! 活动图案的命中测试与调形几何:手柄在哪、点中了什么、拖手柄怎么改矢量参数。
//! 纯几何,图像坐标;容差(手柄半径)由宿主按缩放折算成图像像素传进来。

use super::{Ink, Pending};

/// 命中结果:点中了活动图案的哪里。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    /// 按住某个手柄(序号因形状而异:直线/箭头是两个端点,矩形/椭圆是四角四边共八个)。
    Handle(usize),
    /// 按住图案本体:拖动是整体移位。
    Body,
    /// 什么也没点中(这一按该开始新的一笔)。
    Miss,
}

/// 手柄的位置(图像坐标),序号与 [`Hit::Handle`] 对应。宿主画小方块用。
/// 直线/箭头:0 是起点,1 是终点。矩形/椭圆:0–3 是左上、右上、右下、左下,4–7 是上、右、下、左的中点。
/// 文字与笔画类没有手柄(空表)。
pub fn handles(ink: &Ink) -> Vec<(f64, f64)> {
    match ink {
        Ink::Line { from, to, .. } | Ink::Arrow { from, to, .. } => vec![*from, *to],
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            let (x0, y0, x1, y1) = (*x, *y, x + w, y + h);
            let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            vec![
                (x0, y0),
                (x1, y0),
                (x1, y1),
                (x0, y1),
                (mx, y0),
                (x1, my),
                (mx, y1),
                (x0, my),
            ]
        }
        Ink::Stroke { .. } | Ink::Text { .. } => Vec::new(),
    }
}

/// 点(图像坐标)落在活动图案的哪里。`tol` 是命中容差(图像像素):手柄方块半宽,
/// 也是线/箭头这类细东西本体命中的一半宽度。
pub fn hit(pending: &Pending, at: (f64, f64), tol: f64) -> Hit {
    let ink = match pending {
        Pending::Shape { ink, .. } | Pending::Text { ink, .. } => ink,
    };
    for (i, h) in handles(ink).iter().enumerate() {
        if (at.0 - h.0).abs() <= tol && (at.1 - h.1).abs() <= tol {
            return Hit::Handle(i);
        }
    }
    if hit_body(ink, at, tol) {
        Hit::Body
    } else {
        Hit::Miss
    }
}

/// 本体命中:矩形/椭圆/文字在外接矩形内,直线/箭头在线段容差内,笔画类不可调(不中)。
fn hit_body(ink: &Ink, at: (f64, f64), tol: f64) -> bool {
    match ink {
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            let (x0, x1) = (x.min(x + w) - tol, x.max(x + w) + tol);
            let (y0, y1) = (y.min(y + h) - tol, y.max(y + h) + tol);
            at.0 >= x0 && at.0 <= x1 && at.1 >= y0 && at.1 <= y1
        }
        Ink::Text { x, y, w, h, .. } => {
            let (x0, y0) = (*x as f64 - tol, *y as f64 - tol);
            let (x1, y1) = (x0 + *w as f64 + tol * 2.0, y0 + *h as f64 + tol * 2.0);
            at.0 >= x0 && at.0 <= x1 && at.1 >= y0 && at.1 <= y1
        }
        Ink::Line { from, to, .. } | Ink::Arrow { from, to, .. } => {
            point_near_segment(at, *from, *to, tol)
        }
        Ink::Stroke { .. } => false,
    }
}

/// 点到线段的距离不超过 `tol`。
fn point_near_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64), tol: f64) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let dist = if len2 == 0.0 {
        (p.0 - a.0).hypot(p.1 - a.1)
    } else {
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
        (p.0 - (a.0 + dx * t)).hypot(p.1 - (a.1 + dy * t))
    };
    dist <= tol
}

/// 拖住 `handle` 号手柄到 `at`(图像坐标):改变矢量参数。直线/箭头挪对应端点;
/// 矩形/椭圆按对角或对边固定的常识调外接矩形(拖过头会翻转,归一成正值宽高)。
pub fn resize(ink: &mut Ink, handle: usize, at: (f64, f64)) {
    match ink {
        Ink::Line { from, to, .. } | Ink::Arrow { from, to, .. } => {
            if handle == 0 {
                *from = at;
            } else {
                *to = at;
            }
        }
        Ink::Rect { x, y, w, h, .. } | Ink::Ellipse { x, y, w, h, .. } => {
            let (mut x0, mut y0) = (*x, *y);
            let (mut x1, mut y1) = (*x + *w, *y + *h);
            match handle {
                // 角:动两根邻边
                0 => {
                    x0 = at.0;
                    y0 = at.1;
                }
                1 => {
                    x1 = at.0;
                    y0 = at.1;
                }
                2 => {
                    x1 = at.0;
                    y1 = at.1;
                }
                3 => {
                    x0 = at.0;
                    y1 = at.1;
                }
                // 边中点:动一根边
                4 => y0 = at.1,
                5 => x1 = at.0,
                6 => y1 = at.1,
                7 => x0 = at.0,
                _ => {}
            }
            // 拖过头(左翻过右、上翻过下)归一成正值宽高,图案翻过对称轴——常识手感
            *x = x0.min(x1);
            *y = y0.min(y1);
            *w = (x1 - x0).abs();
            *h = (y1 - y0).abs();
        }
        // 文字与笔画类没有手柄,不会走到这里
        Ink::Stroke { .. } | Ink::Text { .. } => {}
    }
}
