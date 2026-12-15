//! 缩略图条：窗口底部的一排缩略图，当前这张带框，点哪张就翻到哪张。
//!
//! 本模块只管版面（哪一格在哪、点到了哪一格、该先做哪几张）与绘制；缩略图从哪来、点了怎么翻页
//! 由 [`crate::app`] 里的 `strip` 管。排法：当前这张尽量在条的正中；整排比条宽时跟着当前这张滚，
//! 两头靠到边就停；整排比条还窄就居中摆一排。

use std::ops::Range;
use std::sync::Arc;

use pikna_raster::Bitmap;

use super::canvas::Canvas;
use super::text::Text;
use crate::i18n::tr;

/// 条上“正在做”的格子留白之外，往两侧多备几格的数量下限：翻页时前后的缩略图已经好了。
const MIN_AHEAD: usize = 4;

/// 缩略图条的尺寸（物理像素）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lay {
    /// 缩略图的最长边。
    pub side: i32,
    /// 一格的边长：缩略图加上四周的框与一点空隙。
    pub cell: i32,
    /// 相邻两格之间的空隙。
    pub gap: i32,
    /// 条两头与上下的留白。
    pub pad: i32,
    /// 框的粗细。
    pub frame: i32,
    /// 整条的高：上沿的细线、上下的留白与一格。
    pub height: i32,
}

impl Lay {
    /// 缩略图最长边 `side` 像素、界面字号 `em` 像素时的尺寸；其余的跟着字号走。
    pub fn new(side: usize, em: u32) -> Self {
        let em = em as f32;
        let side = side.min(i32::MAX as usize / 4) as i32;
        let frame = ((em / 7.0).round() as i32).max(2);
        let gap = ((em * 0.28).round() as i32).max(3);
        let pad = ((em * 0.35).round() as i32).max(4);
        // 框里再留 1 像素的空，缩略图不贴着框
        let cell = side + 2 * (frame + 1);
        Self {
            side,
            cell,
            gap,
            pad,
            frame,
            height: 1 + 2 * pad + cell,
        }
    }

    /// 相邻两格左边沿之间的距离。
    pub fn pitch(&self) -> i32 {
        self.cell + self.gap
    }

    /// 整排的长度：`count` 格加上格间的空隙（不含两头的留白）。
    fn total(&self, count: usize) -> i64 {
        (count as i64 * i64::from(self.pitch()) - i64::from(self.gap)).max(0)
    }

    /// 条（宽 `width`）里放得下整排：这时居中摆，不滚。
    fn fits(&self, count: usize, width: i32) -> bool {
        self.total(count) + 2 * i64::from(self.pad) <= i64::from(width)
    }

    /// 第 0 格左边沿在条里的横坐标，能往哪边挪：整排在条里放不下时，两头靠到边为止。
    fn range(&self, count: usize, width: i32) -> (i64, i64) {
        let (pad, width) = (i64::from(self.pad), i64::from(width));
        (width - pad - self.total(count), pad)
    }

    /// 把当前这格摆在条正中的位置（两头靠到边为止；整排放得下就居中）。
    pub fn centered(&self, count: usize, current: usize, width: i32) -> i32 {
        if count == 0 {
            return self.pad;
        }
        let origin = if self.fits(count, width) {
            (i64::from(width) - self.total(count)) / 2
        } else {
            let at =
                current.min(count - 1) as i64 * i64::from(self.pitch()) + i64::from(self.cell) / 2;
            let (lo, hi) = self.range(count, width);
            (i64::from(width) / 2 - at).clamp(lo, hi)
        };
        clamp_px(origin)
    }

    /// 眼前这一格该让条滚到哪儿：`prev` 是上次的位置（没有就是头一次摆，把当前这格摆在正中）。
    /// 当前这格还在条里、离两头至少隔一格就不动，条不会乱跑（点一格之后那一格不会从指针下溜走）；
    /// 靠近头尾了，滚一点让它回到离边一格的地方，往一个方向连着翻页时条是一格一格匀速滚；
    /// 整个出了条（跳了很远）就直接把它摆回正中。`hold` 为真是刚点中的这一格：在条里就一动不动。
    pub fn settle(
        &self,
        count: usize,
        current: usize,
        width: i32,
        prev: Option<i32>,
        hold: bool,
    ) -> i32 {
        if count == 0 || self.fits(count, width) {
            return self.centered(count, current, width);
        }
        let Some(prev) = prev else {
            return self.centered(count, current, width);
        };
        let (lo, hi) = self.range(count, width);
        let origin = i64::from(prev).clamp(lo, hi);
        let current = current.min(count - 1) as i64;
        let (pitch, cell, width) = (
            i64::from(self.pitch()),
            i64::from(self.cell),
            i64::from(width),
        );
        let left = origin + current * pitch;
        let right = left + cell;
        if right <= 0 || left >= width {
            return self.centered(count, current as usize, width as i32);
        }
        if hold {
            return clamp_px(origin);
        }
        // 离两头各留一格：翻页时前后的那张总是看得见
        let (near, far) = (
            i64::from(self.pad) + pitch,
            width - i64::from(self.pad) - pitch,
        );
        if far - near < cell {
            // 条窄得留不下余地：只管当前这格居中
            return self.centered(count, current as usize, width as i32);
        }
        let shift = if left < near {
            near - left
        } else if right > far {
            far - right
        } else {
            0
        };
        clamp_px((origin + shift).clamp(lo, hi))
    }

    /// 第 `i` 格左边沿的横坐标（条里的坐标），`origin` 是第 0 格左边沿的位置。
    pub fn left_of(&self, i: usize, origin: i32) -> i32 {
        clamp_px(i64::from(origin) + i as i64 * i64::from(self.pitch()))
    }

    /// 与条（宽 `width`）有交集的那些格，按下标；`origin` 是第 0 格左边沿的位置。
    pub fn visible(&self, count: usize, origin: i32, width: i32) -> Range<usize> {
        if count == 0 || width <= 0 {
            return 0..0;
        }
        let origin = i64::from(origin);
        let (pitch, cell, width) = (
            i64::from(self.pitch()),
            i64::from(self.cell),
            i64::from(width),
        );
        // 第 i 格占 [origin + i·pitch, origin + i·pitch + cell)：右沿过了 0，左沿没到 width
        let first = (-origin - cell).div_euclid(pitch) + 1;
        let end = (width - origin + pitch - 1).div_euclid(pitch);
        let first = first.clamp(0, count as i64) as usize;
        let end = end.clamp(first as i64, count as i64) as usize;
        first..end
    }

    /// 条里横坐标 `x` 落在哪一格上；格与格之间的空隙算给较近的那一格，两头的留白与条外不算。
    pub fn hit(&self, count: usize, origin: i32, x: i32) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let pitch = i64::from(self.pitch());
        // 把每一格的“地盘”向两侧各扩半个空隙，格与格就头尾相接了
        let rel = i64::from(x) - i64::from(origin) + i64::from(self.gap) / 2;
        if rel < 0 {
            return None;
        }
        let i = (rel / pitch) as usize;
        (i < count).then_some(i)
    }

    /// 要备哪几张缩略图，按先后（离当前最近的在前，同样近的先往后）：眼前看得见的，
    /// 再往两侧各多备一些，翻页时已经好了。
    pub fn wanted(&self, count: usize, current: usize, origin: i32, width: i32) -> Vec<usize> {
        let seen = self.visible(count, origin, width);
        let ahead = (seen.len() / 2).max(MIN_AHEAD);
        let first = seen.start.saturating_sub(ahead);
        let end = (seen.end + ahead).min(count);
        let current = current.min(count.saturating_sub(1));
        let mut list: Vec<usize> = (first..end).collect();
        // 与当前的距离相同时先往后（翻页最常往后翻）
        list.sort_by_key(|&i| (i.abs_diff(current), i < current));
        list
    }
}

/// 把版面算出的 64 位坐标收回 `i32` 能放心做加减的范围里。
fn clamp_px(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN / 2), i64::from(i32::MAX / 2)) as i32
}

/// 一格里画什么。
#[derive(Clone)]
pub enum Face {
    /// 还在做。
    Pending,
    /// 做不出来（文件坏了、格式没法解码）。
    Failed,
    /// 做好了：已经缩到格子里放得下的大小，画的时候居中、不再缩放。
    Ready(Arc<Bitmap>),
}

/// 画一格要用的东西。
#[derive(Clone)]
pub struct Cell {
    /// 这一格左边沿在条里的横坐标。
    pub x: i32,
    pub face: Face,
    /// 眼前这一张：画醒目的框。
    pub current: bool,
    /// 指针停在这一格上：画淡一点的框。
    pub hover: bool,
    /// 角标上的字（动画的格式与帧数、文档的页数）；静态图是 `None`。
    pub badge: Option<String>,
}

/// 预乘的 `src` 叠到不透明的 `bg` 上。
fn over(src: u32, bg: u32) -> u32 {
    let a = src >> 24;
    if a == 255 {
        return src;
    }
    let keep = 255 - a;
    let ch = |sh: u32| {
        let (s, b) = ((src >> sh) & 0xFF, (bg >> sh) & 0xFF);
        (s + (b * keep + 127) / 255).min(255)
    };
    0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// 把缩略图放在 `(x, y)`（左上角），透明的部分垫着 `bg`；超出画布的部分裁掉。
pub(super) fn blit(c: &mut Canvas, x: i32, y: i32, bmp: &Bitmap, bg: u32) {
    for row in 0..bmp.h {
        let py = i64::from(y) + row as i64;
        if py < 0 || py >= c.h as i64 {
            continue;
        }
        let src = &bmp.px[row * bmp.w..(row + 1) * bmp.w];
        for (col, &s) in src.iter().enumerate() {
            let px = i64::from(x) + col as i64;
            if px < 0 || px >= c.w as i64 {
                continue;
            }
            c.buf[py as usize * c.w + px as usize] = if bmp.opaque { s } else { over(s, bg) };
        }
    }
}

/// 角标的字号：比正文小一号，再小就认不出了。
pub(super) fn badge_em(em: u32) -> u32 {
    (em * 3 / 4).max(9)
}

/// 在缩略图方块（`(tx, ty)`，边长 `side`）的右下角画角标：半透明衬底上一行小字。
/// 字比方块还宽（格子太小）就不画，免得糊住整格。条与画廊共用。
pub(super) fn badge(
    c: &mut Canvas,
    text: &mut Text,
    (tx, ty): (i32, i32),
    side: i32,
    label: &str,
    em: u32,
) {
    if label.is_empty() || !text.available() {
        return;
    }
    let theme = c.theme;
    let em = badge_em(em);
    let hpad = (em / 4).max(2) as i32;
    let vpad = (em / 8).max(1) as i32;
    let (tw, th) = (text.width(label, em), text.line_height(em));
    let (w, h) = (tw + 2 * hpad, th + 2 * vpad);
    if w > side || h > side {
        return;
    }
    let (x0, y0) = (tx + side - w, ty + side - h);
    c.fill_rect(
        x0,
        y0,
        w.max(0) as usize,
        h.max(0) as usize,
        theme.thumbs.badge_bg,
    );
    text.draw(c, x0 + hpad, y0 + vpad, label, em, theme.thumbs.badge_fg);
}

/// 在条的上沿 `y`、宽 `width` 的地方画整条（高度见 [`Lay::height`]）。
pub fn draw(
    c: &mut Canvas,
    text: &mut Text,
    em: u32,
    lay: &Lay,
    (y, width): (i32, i32),
    cells: &[Cell],
) {
    let theme = c.theme;
    c.fill_rect(
        0,
        y,
        width.max(0) as usize,
        lay.height.max(0) as usize,
        theme.chrome_bg,
    );
    c.fill_rect(0, y, width.max(0) as usize, 1, theme.chrome_rule);
    let top = y + 1 + lay.pad;
    let cell = lay.cell.max(0) as usize;
    for item in cells {
        let x = item.x;
        c.fill_rect(x, top, cell, cell, theme.thumbs.cell_bg);
        match &item.face {
            Face::Pending => {}
            Face::Failed => {
                if text.available() {
                    let label = text.ellipsize(tr("无法预览"), em, lay.cell);
                    let (w, h) = (text.width(&label, em), text.line_height(em));
                    text.draw(
                        c,
                        x + (lay.cell - w) / 2,
                        top + (lay.cell - h) / 2,
                        &label,
                        em,
                        theme.thumbs.dim,
                    );
                }
            }
            Face::Ready(bmp) => {
                let (w, h) = (bmp.w as i32, bmp.h as i32);
                blit(
                    c,
                    x + (lay.cell - w) / 2,
                    top + (lay.cell - h) / 2,
                    bmp,
                    theme.thumbs.cell_bg,
                );
                if let Some(label) = item.badge.as_deref() {
                    // 缩略图在格里居中，角标贴在缩略图方块的角上（格的内沿）
                    let inset = lay.frame + 1;
                    badge(c, text, (x + inset, top + inset), lay.side, label, em);
                }
            }
        }
        let (color, thick) = if item.current {
            (theme.accent, lay.frame)
        } else if item.hover {
            (theme.thumbs.hover, 1)
        } else {
            continue;
        };
        frame(
            c,
            (x, top, lay.cell, lay.cell),
            thick.max(1) as usize,
            color,
        );
    }
}

/// 沿矩形 `(x, y, w, h)` 的内沿描一圈。
fn frame(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), thick: usize, color: u32) {
    let t = thick as i32;
    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
    c.fill_rect(x, y, w, thick, color);
    c.fill_rect(x, y + h as i32 - t, w, thick, color);
    c.fill_rect(x, y + t, thick, h.saturating_sub(2 * thick), color);
    c.fill_rect(
        x + w as i32 - t,
        y + t,
        thick,
        h.saturating_sub(2 * thick),
        color,
    );
}

#[cfg(test)]
mod tests;
