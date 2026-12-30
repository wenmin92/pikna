//! 标注：把简单的矢量形状直接画进位图。
//!
//! 坐标是图像像素坐标，整数落在像素中心；颜色是非预乘的 `0xAARRGGBB`。
//! 形状保存时已经合成进图，没有单独的图层。

use crate::{Bitmap, Fx};

mod styled;
pub use styled::{
    apply_output_frame, erase_ellipse, erase_ellipse_rotated, erase_rect, erase_rect_rotated,
    magnifier_patch, masked_patch, masked_patch_box, smooth_freehand, CapStyle, CounterStyle,
    LineStyle, OutputFrame, PatchEffect, PatchMask,
};

/// 一笔标注。
#[derive(Clone, Debug, PartialEq)]
pub enum Annotation {
    Line {
        from: (f64, f64),
        to: (f64, f64),
        width: usize,
        color: u32,
    },
    Arrow {
        from: (f64, f64),
        to: (f64, f64),
        width: usize,
        color: u32,
    },
    Rectangle {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
    },
    Ellipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
    },
    Pen {
        points: Vec<(f64, f64)>,
        width: usize,
        color: u32,
    },
    /// 把 `(x, y)` 起 `w`×`h` 一块打成 `block` 像素见方的马赛克（图像像素）。
    Mosaic {
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        block: usize,
    },
    /// 预先生成的单色蒙版（文字标注）：每像素一个 0..=255 的覆盖率，按 `color` 涂进图里。
    /// 坐标可以是负数，落在图外的部分裁掉。
    Mask {
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        coverage: Vec<u8>,
        color: u32,
        /// 描边 `(颜色, 半径)`：先把蒙版按半径膨胀（取邻域最大覆盖率）按这个颜色涂一遍，
        /// 再涂正文——浅色图上的浅字、深色图上的深字靠这一圈才立得住。`None` 不描。
        outline: Option<(u32, usize)>,
    },
    /// Styled line / arrow / polyline / pen / marker stroke with dash pattern and start/end caps.
    StyledPath {
        points: Vec<(f64, f64)>,
        width: usize,
        color: u32,
        style: LineStyle,
        start_cap: CapStyle,
        end_cap: CapStyle,
        square_tip: bool,
    },
    /// Rectangle or rounded rectangle (stroked with any line style or solid-filled, optionally rotated).
    StyledRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
        radius: f64,
        filled: bool,
        style: LineStyle,
        angle: f64,
    },
    /// Ellipse (stroked with any line style or solid-filled, optionally rotated).
    StyledEllipse {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        width: usize,
        color: u32,
        filled: bool,
        style: LineStyle,
        angle: f64,
    },
    /// Styled text mask with bold, italic, outline, optional filled background box, and rotation.
    TextBox {
        x: i32,
        y: i32,
        w: usize,
        h: usize,
        coverage: Vec<u8>,
        color: u32,
        outline: Option<(u32, usize)>,
        bg_box: Option<(u32, usize)>,
        bold: bool,
        italic: bool,
        angle: f64,
    },
    /// Numbered counter badge (`①`, `②`, ...) with optional callout pointer tail.
    Counter {
        cx: f64,
        cy: f64,
        radius: f64,
        color: u32,
        style: CounterStyle,
        label_cov: Vec<u8>,
        label_w: usize,
        label_h: usize,
        tail: Option<(f64, f64)>,
    },
}

/// 描边半径随字号走：32 像素的字配 2 像素的边，小字至少 1。
/// 标注面板与贴图的文字都用这一架，两处描边观感一致。
pub fn outline_radius(font_size: u32) -> usize {
    (font_size as usize / 16).max(1)
}

/// 「自动」描边色：字亮描黑、字暗描白——按感知亮度站对立面，什么底都立得住。
/// 贴图没有配置描边的界面，文字就固定按这个来；面板里「自动」选的也是它。
pub fn auto_outline(color: u32) -> u32 {
    let r = (color >> 16) & 255;
    let g = (color >> 8) & 255;
    let b = color & 255;
    if (r * 299 + g * 587 + b * 114) / 1000 > 128 {
        0xFF00_0000
    } else {
        0xFFFF_FFFF
    }
}

/// 覆盖率蒙版按 `radius` 膨胀（切比雪夫邻域取最大）：字形向外扩出的一圈就是描边的蒙版。
/// 水平、垂直两遍可分滤波，成本是 `w*h*radius` 级而不是平方级。`radius` 为 0 原样奉还。
pub fn dilated(coverage: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    if coverage.len() < w.saturating_mul(h) {
        return Vec::new();
    }
    if radius == 0 {
        return coverage[..w * h].to_vec();
    }
    let r = radius as isize;
    // 水平一遍：每行取左右各 radius 的最大值
    let mut horiz = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut best = 0u8;
            for dx in -r..=r {
                let nx = x as isize + dx;
                if nx >= 0 && (nx as usize) < w {
                    best = best.max(coverage[y * w + nx as usize]);
                }
            }
            horiz[y * w + x] = best;
        }
    }
    // 垂直一遍：在水平结果上取上下各 radius 的最大值
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut best = 0u8;
            for dy in -r..=r {
                let ny = y as isize + dy;
                if ny >= 0 && (ny as usize) < h {
                    best = best.max(horiz[ny as usize * w + x]);
                }
            }
            out[y * w + x] = best;
        }
    }
    out
}

/// 两个端点换成 `(左, 上, 宽, 高)`；宽与高包含两个端点所在的像素。
pub fn rect_between(a: (f64, f64), b: (f64, f64)) -> (f64, f64, f64, f64) {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    (x0, y0, x1 - x0 + 1.0, y1 - y0 + 1.0)
}

/// 拖拽两端点圈出的马赛克选区（图像像素，`x, y, w, h`）：完全落在图外时是 `None`，
/// 越界的部分裁进图里。
pub fn mosaic_region(
    a: (f64, f64),
    b: (f64, f64),
    img: (usize, usize),
) -> Option<(usize, usize, usize, usize)> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    if x1 < 0.0 || y1 < 0.0 || x0 >= img.0 as f64 || y0 >= img.1 as f64 {
        return None;
    }
    let left = x0.floor().max(0.0) as usize;
    let top = y0.floor().max(0.0) as usize;
    let right = x1.ceil().min(img.0.saturating_sub(1) as f64) as usize;
    let bottom = y1.ceil().min(img.1.saturating_sub(1) as f64) as usize;
    (left <= right && top <= bottom).then_some((left, top, right - left + 1, bottom - top + 1))
}

impl Bitmap {
    /// 画上 `annotation` 后的新位图；原图不变。
    pub fn annotated(&self, annotation: &Annotation) -> Bitmap {
        let mut out = self.clone();
        out.draw_annotation(annotation);
        out.opaque = out.px.iter().all(|p| p >> 24 == 0xFF);
        out
    }

    /// 把 `annotation` 直接画进这张位图（原位）。标注会话往透明覆盖层上增量落墨走这条路：
    /// 覆盖层一张图从头到尾只有一份，每笔都克隆一遍吃不消。
    pub fn draw_annotation(&mut self, annotation: &Annotation) {
        let out = self;
        match annotation {
            Annotation::Line {
                from,
                to,
                width,
                color,
            } => line(out, *from, *to, *width, *color),
            Annotation::Arrow {
                from,
                to,
                width,
                color,
            } => arrow(out, *from, *to, *width, *color),
            Annotation::Rectangle {
                x,
                y,
                w,
                h,
                width,
                color,
            } => {
                let (x0, y0) = (*x, *y);
                let (x1, y1) = (*x + (*w - 1.0).max(0.0), *y + (*h - 1.0).max(0.0));
                line(out, (x0, y0), (x1, y0), *width, *color);
                line(out, (x1, y0), (x1, y1), *width, *color);
                line(out, (x1, y1), (x0, y1), *width, *color);
                line(out, (x0, y1), (x0, y0), *width, *color);
            }
            Annotation::Ellipse {
                x,
                y,
                w,
                h,
                width,
                color,
            } => {
                if *w > 0.0 && *h > 0.0 {
                    let (cx, cy) = (*x + *w / 2.0, *y + *h / 2.0);
                    let n = ((*w + *h).ceil() as usize).clamp(48, 512);
                    let mut prev = None;
                    for i in 0..=n {
                        let a = i as f64 / n as f64 * std::f64::consts::TAU;
                        let p = (cx + a.cos() * *w / 2.0, cy + a.sin() * *h / 2.0);
                        if let Some(q) = prev {
                            line(out, q, p, *width, *color);
                        }
                        prev = Some(p);
                    }
                }
            }
            Annotation::Pen {
                points,
                width,
                color,
            } => {
                if color >> 24 < 0xFF && points.len() > 1 {
                    // 半透明墨(记号笔):段与段在接头重叠,逐段 alpha 合成会越叠越深、
                    // 一笔里深浅不一。先在外接框里按「覆盖率取最大」铺一遍,再一次性上墨,
                    // 接头与笔腹一个浓度——这才是一笔。
                    translucent_pen(out, points, *width, *color);
                } else {
                    if points.len() == 1 {
                        line(out, points[0], points[0], *width, *color);
                    }
                    for pair in points.windows(2) {
                        line(out, pair[0], pair[1], *width, *color);
                    }
                }
            }
            Annotation::Mosaic { x, y, w, h, block } => mosaic(out, *x, *y, *w, *h, *block),
            Annotation::Mask {
                x,
                y,
                w,
                h,
                coverage,
                color,
                outline,
            } => {
                if let Some((edge_color, radius)) = outline {
                    let spread = dilated(coverage, *w, *h, *radius);
                    mask(out, *x, *y, *w, *h, &spread, *edge_color);
                }
                mask(out, *x, *y, *w, *h, coverage, *color);
            }
            Annotation::StyledPath {
                points,
                width,
                color,
                style,
                start_cap,
                end_cap,
                square_tip,
            } => styled::draw_styled_path(
                out,
                points,
                *width,
                *color,
                *style,
                *start_cap,
                *end_cap,
                *square_tip,
            ),
            Annotation::StyledRect {
                x,
                y,
                w,
                h,
                width,
                color,
                radius,
                filled,
                style,
                angle,
            } => styled::draw_styled_rect(
                out, *x, *y, *w, *h, *width, *color, *radius, *filled, *style, *angle,
            ),
            Annotation::StyledEllipse {
                x,
                y,
                w,
                h,
                width,
                color,
                filled,
                style,
                angle,
            } => styled::draw_styled_ellipse(
                out, *x, *y, *w, *h, *width, *color, *filled, *style, *angle,
            ),
            Annotation::TextBox {
                x,
                y,
                w,
                h,
                coverage,
                color,
                outline,
                bg_box,
                bold,
                italic,
                angle,
            } => styled::draw_text_box(
                out, *x, *y, *w, *h, coverage, *color, *outline, *bg_box, *bold, *italic, *angle,
            ),
            Annotation::Counter {
                cx,
                cy,
                radius,
                color,
                style,
                label_cov,
                label_w,
                label_h,
                tail,
            } => styled::draw_counter(
                out, *cx, *cy, *radius, *color, *style, label_cov, *label_w, *label_h, *tail,
            ),
        }
    }
}

/// 半透明点串笔画:外接框里先铺覆盖率(每段圆头线的覆盖率按像素取最大,接头不叠加),
/// 再按覆盖率一次上墨。`width` 以下的笔腹覆盖率是满的,边缘半个像素抗锯齿。
fn translucent_pen(bmp: &mut Bitmap, points: &[(f64, f64)], width: usize, color: u32) {
    let radius = width.max(1) as f64 / 2.0;
    let pad = radius + 1.0;
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in points {
        x0 = x0.min(p.0 - pad);
        y0 = y0.min(p.1 - pad);
        x1 = x1.max(p.0 + pad);
        y1 = y1.max(p.1 + pad);
    }
    let (ox, oy) = (x0.floor() as i32, y0.floor() as i32);
    let (w, h) = (
        (x1.ceil() as i32 - ox).max(1) as usize,
        (y1.ceil() as i32 - oy).max(1) as usize,
    );
    if w.saturating_mul(h) > 256_000_000 {
        return;
    }
    let mut cov = vec![0u8; w * h];
    // 每段的距离场往覆盖率里取最大;像素中心相对段起终点平移进 scratch 坐标
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let (min_x, max_x) = (a.0.min(b.0) - pad, a.0.max(b.0) + pad);
        let (min_y, max_y) = (a.1.min(b.1) - pad, a.1.max(b.1) + pad);
        let (xa, xb) = (
            (min_x.floor() as i32 - ox).max(0),
            (max_x.ceil() as i32 - ox).min(w as i32 - 1),
        );
        let (ya, yb) = (
            (min_y.floor() as i32 - oy).max(0),
            (max_y.ceil() as i32 - oy).min(h as i32 - 1),
        );
        for y in ya..=yb {
            for x in xa..=xb {
                let (px, py) = ((x + ox) as f64, (y + oy) as f64);
                let dist = if len2 == 0.0 {
                    (px - a.0).hypot(py - a.1)
                } else {
                    let t = (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0);
                    (px - (a.0 + dx * t)).hypot(py - (a.1 + dy * t))
                };
                let c = ((radius + 0.5 - dist) * 255.0).round().clamp(0.0, 255.0) as u8;
                let i = y as usize * w + x as usize;
                if c > cov[i] {
                    cov[i] = c;
                }
            }
        }
    }
    mask(bmp, ox, oy, w, h, &cov, color);
}

fn blend(dst: u32, color: u32, coverage: u32) -> u32 {
    if coverage == 0 || color >> 24 == 0 {
        return dst;
    }
    let sa = ((color >> 24) * coverage + 127) / 255;
    if sa == 0 {
        return dst;
    }
    let sr = (((color >> 16) & 255) * (color >> 24) / 255 * coverage + 127) / 255;
    let sg = (((color >> 8) & 255) * (color >> 24) / 255 * coverage + 127) / 255;
    let sb = (((color) & 255) * (color >> 24) / 255 * coverage + 127) / 255;
    let da = dst >> 24;
    let inv = 255 - sa;
    let a = sa + (da * inv + 127) / 255;
    let r = sr + (((dst >> 16) & 255) * inv + 127) / 255;
    let g = sg + (((dst >> 8) & 255) * inv + 127) / 255;
    let b = sb + (((dst) & 255) * inv + 127) / 255;
    (a.min(255) << 24) | (r.min(a) << 16) | (g.min(a) << 8) | b.min(a)
}

fn plot(bmp: &mut Bitmap, x: isize, y: isize, color: u32, coverage: u32) {
    if x >= 0 && y >= 0 && (x as usize) < bmp.w && (y as usize) < bmp.h {
        let i = y as usize * bmp.w + x as usize;
        bmp.px[i] = blend(bmp.px[i], color, coverage);
    }
}

/// 画一条圆头粗线。距离边缘半个像素内做抗锯齿；坐标故意按像素中心解释，
/// 这样 1 像素宽的水平/垂直线在整数坐标上正好落在整像素上。
fn line(bmp: &mut Bitmap, from: (f64, f64), to: (f64, f64), width: usize, color: u32) {
    // 正水平/垂直的细线最常见：直接盖住整像素，避免浮点误差让边缘断掉。
    if width == 1 && (from.1 - to.1).abs() < f64::EPSILON {
        let y = from.1.round() as isize;
        for x in (from.0.min(to.0).round() as isize)..=(from.0.max(to.0).round() as isize) {
            plot(bmp, x, y, color, 255);
        }
        return;
    }
    if width == 1 && (from.0 - to.0).abs() < f64::EPSILON {
        let x = from.0.round() as isize;
        for y in (from.1.min(to.1).round() as isize)..=(from.1.max(to.1).round() as isize) {
            plot(bmp, x, y, color, 255);
        }
        return;
    }
    let radius = width.max(1) as f64 / 2.0;
    let pad = radius + 1.0;
    let (min_x, max_x) = (from.0.min(to.0) - pad, from.0.max(to.0) + pad);
    let (min_y, max_y) = (from.1.min(to.1) - pad, from.1.max(to.1) + pad);
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len2 = dx * dx + dy * dy;
    for y in min_y.floor() as isize..=max_y.ceil() as isize {
        for x in min_x.floor() as isize..=max_x.ceil() as isize {
            let (px, py) = (x as f64, y as f64);
            let dist = if len2 == 0.0 {
                (px - from.0).hypot(py - from.1)
            } else {
                let t = (((px - from.0) * dx + (py - from.1) * dy) / len2).clamp(0.0, 1.0);
                (px - (from.0 + dx * t)).hypot(py - (from.1 + dy * t))
            };
            let cov = ((radius + 0.5 - dist) * 255.0).round().clamp(0.0, 255.0) as u32;
            plot(bmp, x, y, color, cov);
        }
    }
}

fn arrow(bmp: &mut Bitmap, from: (f64, f64), to: (f64, f64), width: usize, color: u32) {
    line(bmp, from, to, width, color);
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = dx.hypot(dy);
    if len < 2.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let head = (width.max(1) as f64 * 2.5 + 4.0).min(len.max(4.0));
    let half = head * 0.55;
    let bx = to.0 - ux * head;
    let by = to.1 - uy * head;
    triangle(
        bmp,
        to,
        (bx - uy * half, by + ux * half),
        (bx + uy * half, by - ux * half),
        color,
    );
}

fn edge(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> f64 {
    (p.0 - a.0) * (b.1 - a.1) - (p.1 - a.1) * (b.0 - a.0)
}

/// 简单三角形填充，4 个亚像素样本做一点边缘抗锯齿。箭头小，逐像素成本低。
fn triangle(bmp: &mut Bitmap, a: (f64, f64), b: (f64, f64), c: (f64, f64), color: u32) {
    let min_x = a.0.min(b.0).min(c.0).floor() as isize;
    let max_x = a.0.max(b.0).max(c.0).ceil() as isize;
    let min_y = a.1.min(b.1).min(c.1).floor() as isize;
    let max_y = a.1.max(b.1).max(c.1).ceil() as isize;
    let ab = edge(a, b, c);
    if ab == 0.0 {
        return;
    }
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let mut hit = 0;
            for (ox, oy) in [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)] {
                let p = (x as f64 + ox, y as f64 + oy);
                let s1 = edge(a, b, p) * ab >= 0.0;
                let s2 = edge(b, c, p) * ab >= 0.0;
                let s3 = edge(c, a, p) * ab >= 0.0;
                hit += usize::from(s1 && s2 && s3);
            }
            plot(bmp, x, y, color, (hit * 255 / 4) as u32);
        }
    }
}

/// 按覆盖率蒙版涂色。`coverage` 不够 `w * h` 长时什么也不敢画：宁可不动，也不能越界读。
pub(crate) fn mask(
    bmp: &mut Bitmap,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    coverage: &[u8],
    color: u32,
) {
    if w == 0 || h == 0 || coverage.len() < w.saturating_mul(h) {
        return;
    }
    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    let x1 = (x as i64 + w as i64).min(bmp.w as i64).max(0) as usize;
    let y1 = (y as i64 + h as i64).min(bmp.h as i64).max(0) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for py in y0..y1 {
        let my = (py as i64 - y as i64) as usize;
        for px in x0..x1 {
            let mx = (px as i64 - x as i64) as usize;
            let cov = coverage[my * w + mx] as u32;
            if cov != 0 {
                let i = py * bmp.w + px;
                bmp.px[i] = blend(bmp.px[i], color, cov);
            }
        }
    }
}

fn mosaic(bmp: &mut Bitmap, x: usize, y: usize, w: usize, h: usize, block: usize) {
    if w == 0 || h == 0 || x >= bmp.w || y >= bmp.h {
        return;
    }
    let (w, h) = (w.min(bmp.w - x), h.min(bmp.h - y));
    let Some(part) = bmp.cropped(x, y, w, h) else {
        return;
    };
    let filtered = part.filtered(
        Fx::Pixelate {
            block: block.max(1) as u32,
        },
        1.0,
    );
    for row in 0..h {
        let dst = (y + row) * bmp.w + x;
        bmp.px[dst..dst + w].copy_from_slice(&filtered.px[row * w..(row + 1) * w]);
    }
}

impl Bitmap {
    /// 一张 `w`×`h` 的全透明位图：标注会话的墨水覆盖层从这里开始。
    pub fn transparent(w: usize, h: usize) -> Bitmap {
        Bitmap {
            w,
            h,
            px: vec![0; w.saturating_mul(h)],
            opaque: false,
        }
    }

    /// 把同尺寸的覆盖层 `overlay` 按 alpha 合成进这张位图（原位，覆盖层不变）。
    /// 两边都是预乘像素，source-over 逐像素合成；尺寸不符时什么也不敢做。
    pub fn alpha_over(&mut self, overlay: &Bitmap) {
        if overlay.w != self.w || overlay.h != self.h {
            return;
        }
        for (dst, &src) in self.px.iter_mut().zip(overlay.px.iter()) {
            *dst = over(*dst, src);
        }
        self.opaque = self.px.iter().all(|p| p >> 24 == 0xFF);
    }
}

/// 预乘像素的 source-over：`src` 盖在 `dst` 上。`src` 全透明是 `dst`，不透明就是 `src`。
fn over(dst: u32, src: u32) -> u32 {
    let sa = src >> 24;
    if sa == 0 {
        return dst;
    }
    if sa == 0xFF {
        return src;
    }
    let da = dst >> 24;
    let inv = 255 - sa;
    let a = sa + (da * inv + 127) / 255;
    let r = ((src >> 16) & 255) + ((((dst >> 16) & 255) * inv + 127) / 255);
    let g = ((src >> 8) & 255) + ((((dst >> 8) & 255) * inv + 127) / 255);
    let b = (src & 255) + (((dst & 255) * inv + 127) / 255);
    (a.min(255) << 24) | (r.min(a) << 16) | (g.min(a) << 8) | b.min(a)
}

/// 沿 `from`→`to` 用圆头刷在位图上擦出透明洞：像素的 alpha 按刷子的覆盖率往下乘。
/// 预乘像素四个通道一起乘同一个因子，预乘不变量天然保持；全覆盖处恰好归零。
/// 覆盖层（墨水）上擦除走这条路——底下的图不在一张位图里，擦不到它。
pub fn erase_line(bmp: &mut Bitmap, from: (f64, f64), to: (f64, f64), width: usize) {
    let radius = width.max(1) as f64 / 2.0;
    let pad = radius + 1.0;
    let (min_x, max_x) = (from.0.min(to.0) - pad, from.0.max(to.0) + pad);
    let (min_y, max_y) = (from.1.min(to.1) - pad, from.1.max(to.1) + pad);
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len2 = dx * dx + dy * dy;
    let (x0, x1) = (
        (min_x.floor() as isize).max(0),
        (max_x.ceil() as isize).min(bmp.w as isize - 1),
    );
    let (y0, y1) = (
        (min_y.floor() as isize).max(0),
        (max_y.ceil() as isize).min(bmp.h as isize - 1),
    );
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (px, py) = (x as f64, y as f64);
            let dist = if len2 == 0.0 {
                (px - from.0).hypot(py - from.1)
            } else {
                let t = (((px - from.0) * dx + (py - from.1) * dy) / len2).clamp(0.0, 1.0);
                (px - (from.0 + dx * t)).hypot(py - (from.1 + dy * t))
            };
            let cov = ((radius + 0.5 - dist) * 255.0).round().clamp(0.0, 255.0) as u32;
            if cov == 0 {
                continue;
            }
            let i = y as usize * bmp.w + x as usize;
            let keep = 255 - cov;
            let p = bmp.px[i];
            let chan = |shift: u32| (((p >> shift) & 255) * keep + 127) / 255;
            bmp.px[i] = (chan(24) << 24) | (chan(16) << 16) | (chan(8) << 8) | chan(0);
        }
    }
    bmp.opaque = false;
}

#[cfg(test)]
#[path = "annotate/tests.rs"]
mod tests;

/// 标注会话铺平后的一步应用：先把马赛克补丁(烤好的像素)原位盖回去,
/// 再把裁过空白边的墨水覆盖层按 alpha 合成上。产出一张新图(编辑链的图不可变)。
///
/// 补丁是打码那一刻从当时的图上取下的像素——盖回去是直接的拷贝,不是合成;
/// 墨水层是预乘的透明覆盖层,source-over。坐标的负数与出界都按裁剪处理。
pub fn annotate_sheet(
    base: &Bitmap,
    patches: &[(usize, usize, Bitmap)],
    ink: Option<(i32, i32, &Bitmap)>,
) -> Bitmap {
    annotate_sheet_framed(base, patches, ink, OutputFrame::default())
}

/// Apply flattened annotation patches, ink overlay, and optional output border/shadow frame.
pub fn annotate_sheet_framed(
    base: &Bitmap,
    patches: &[(usize, usize, Bitmap)],
    ink: Option<(i32, i32, &Bitmap)>,
    frame: OutputFrame,
) -> Bitmap {
    let mut out = base.clone();
    for &(x, y, ref patch) in patches {
        if patch.opaque {
            blit_copy(&mut out, x as i32, y as i32, patch);
        } else {
            blit_over(&mut out, x as i32, y as i32, patch);
        }
    }
    if let Some((ox, oy, layer)) = ink {
        blit_over(&mut out, ox, oy, layer);
    }
    if !frame.is_empty() {
        out = apply_output_frame(&out, frame);
    }
    out
}

/// 原位拷贝(不透明替换):`src` 的像素盖掉 `dst` 同位置的,出界的裁掉。
fn blit_copy(dst: &mut Bitmap, ox: i32, oy: i32, src: &Bitmap) {
    let (x0, y0) = (ox.max(0), oy.max(0));
    let (x1, y1) = (
        (ox + src.w as i32).min(dst.w as i32),
        (oy + src.h as i32).min(dst.h as i32),
    );
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0..y1 {
        let sy = (y - oy) as usize;
        let sx = (x0 - ox) as usize;
        let n = (x1 - x0) as usize;
        let di = y as usize * dst.w + x0 as usize;
        let si = sy * src.w + sx;
        dst.px[di..di + n].copy_from_slice(&src.px[si..si + n]);
    }
}

/// 带位置的 source-over:覆盖层裁到界内逐像素合成。
fn blit_over(dst: &mut Bitmap, ox: i32, oy: i32, src: &Bitmap) {
    let (x0, y0) = (ox.max(0), oy.max(0));
    let (x1, y1) = (
        (ox + src.w as i32).min(dst.w as i32),
        (oy + src.h as i32).min(dst.h as i32),
    );
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for y in y0..y1 {
        let sy = (y - oy) as usize;
        for x in x0..x1 {
            let sx = (x - ox) as usize;
            let di = y as usize * dst.w + x as usize;
            dst.px[di] = over(dst.px[di], src.px[sy * src.w + sx]);
        }
    }
}
