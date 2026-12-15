//! 画廊：整个窗口排成一面缩略图墙，方向键挪选中的那一张，回车或点一下打开它。
//!
//! 本模块只管版面（几列、哪一格在哪、点到了哪一格、该先做哪几张）、键盘怎么挪与绘制；
//! 缩略图从哪来、打开了怎么翻页由 [`crate::app`] 里的 `gallery` 管。
//! 排法：一格是方形的缩略图框，开着“显示名字”时下面再带一行名字；每行放得下几格就放几格，
//! 整排在窗口里居中；窗口底部留一条底栏（名字与详情、第几张、操作提示）；
//! 内容比窗口高时竖向滚动，滚动量是内容坐标里的像素数（0 是最顶上）。

use std::ops::Range;

use super::canvas::Canvas;
use super::strip::{blit, Face};
use super::text::Text;
use crate::i18n::tr;

/// 看得见的行之外，上下各多备几行缩略图的行数下限：滚过去时那几行已经好了。
const MIN_AHEAD_ROWS: usize = 2;

/// 底栏上名字至少留这么多个字宽，才值得把详情挤到它后面（见 `draw_footer`）。
const NAME_KEEP_EM: i32 = 12;

/// 画廊的尺寸（物理像素）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lay {
    /// 缩略图的最长边。
    pub side: i32,
    /// 缩略图框的边长（方的）：缩略图加上四周的框与一点空隙。
    pub cell: i32,
    /// 相邻两格之间的空隙（横竖都是）。
    pub gap: i32,
    /// 整面墙四周的留白。
    pub pad: i32,
    /// 选中时框的粗细。
    pub frame: i32,
    /// 缩略图框下面名字那一段的高（含与框之间的空隙）；不显示名字是 0。
    pub label: i32,
    /// 底栏的高（含上沿的细线）。
    pub footer: i32,
    /// 格子的圆角半径。
    pub radius: i32,
}

impl Lay {
    /// 缩略图最长边 `side` 像素、界面字号 `em` 像素、一行字高 `line` 像素时的尺寸；其余的跟着字号走。
    /// `names` 为真时每格下面带一行名字。
    pub fn new(side: usize, em: u32, line: i32, names: bool) -> Self {
        let em = em as f32;
        let side = side.min(i32::MAX as usize / 4) as i32;
        let line = line.clamp(1, 1 << 16);
        let frame = ((em / 7.0).round() as i32).max(2);
        let label = if names {
            line + ((em * 0.3).round() as i32).max(3)
        } else {
            0
        };
        let vpad = ((em * 0.5).round() as i32).max(5);
        Self {
            side,
            // 框里再留 1 像素的空，缩略图不贴着框
            cell: side + 2 * (frame + 1),
            gap: ((em * 0.7).round() as i32).max(6),
            pad: (em.round() as i32).max(8),
            frame,
            label,
            footer: 1 + line + 2 * vpad,
            radius: ((em * 0.3).round() as i32).max(3),
        }
    }

    /// 一格（缩略图框加名字）的高。
    pub fn row(&self) -> i32 {
        self.cell + self.label
    }

    /// 相邻两行上沿之间的距离。
    pub fn row_pitch(&self) -> i32 {
        self.row() + self.gap
    }

    /// 相邻两列左边沿之间的距离。
    pub fn col_pitch(&self) -> i32 {
        self.cell + self.gap
    }

    /// 窗口高 `window` 时，排缩略图的那一块（去掉底栏）的高。
    pub fn view_h(&self, window: i32) -> i32 {
        (window - self.footer).max(0)
    }

    /// 宽 `width` 的窗口里一行放几格（至少一格）。
    pub fn cols(&self, width: i32) -> usize {
        let room = i64::from(width) - 2 * i64::from(self.pad) + i64::from(self.gap);
        (room / i64::from(self.col_pitch())).max(1) as usize
    }

    /// 窗口宽 `width`、每行 `cols` 格时，第 0 列左边沿的横坐标：这一排格子在窗口里居中。
    pub fn x0(&self, cols: usize, width: i32) -> i32 {
        let whole = cols as i64 * i64::from(self.col_pitch()) - i64::from(self.gap);
        clamp_px((i64::from(width) - whole) / 2)
    }

    /// 一共 `count` 张、每行 `cols` 格时的内容总高（含上下的留白）；一张也没有是 0。
    pub fn content(&self, count: usize, cols: usize) -> i64 {
        if count == 0 {
            return 0;
        }
        let rows = count.div_ceil(cols.max(1)) as i64;
        2 * i64::from(self.pad) + rows * i64::from(self.row_pitch()) - i64::from(self.gap)
    }
}

/// 把版面算出的 64 位坐标收回 `i32` 能放心做加减的范围里。
fn clamp_px(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN / 2), i64::from(i32::MAX / 2)) as i32
}

/// 某一刻整面墙的排法：窗口多大、一共几张、滚到了哪儿，都定了，格子在哪也就定了。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub lay: Lay,
    /// 一共几张。
    pub count: usize,
    /// 一行几格。
    pub cols: usize,
    /// 第 0 列左边沿的横坐标。
    pub x0: i32,
    /// 滚动量：内容最上面比窗口最上面高出多少像素（0 是没滚）。
    pub top: i64,
    /// 排缩略图那一块（去掉底栏）的高。
    pub view_h: i32,
}

impl Grid {
    /// 窗口大小 `(width, height)`、一共 `count` 张、滚动量 `top`（夹进能滚的范围）时的排法。
    pub fn new(lay: Lay, count: usize, (width, height): (i32, i32), top: i64) -> Self {
        let cols = lay.cols(width);
        let view_h = lay.view_h(height);
        let max = (lay.content(count, cols) - i64::from(view_h)).max(0);
        Self {
            lay,
            count,
            cols,
            x0: lay.x0(cols, width),
            top: top.clamp(0, max),
            view_h,
        }
    }

    /// 能滚到的最大滚动量：最后一行下面的留白正好贴着排缩略图那一块的下沿。
    pub fn max_top(&self) -> i64 {
        (self.lay.content(self.count, self.cols) - i64::from(self.view_h)).max(0)
    }

    /// 滚动量再加 `by` 像素（夹进能滚的范围）。
    pub fn scrolled(&self, by: i64) -> i64 {
        self.top.saturating_add(by).clamp(0, self.max_top())
    }

    /// 第 `i` 张左上角在窗口里的位置。
    pub fn pos(&self, i: usize) -> (i32, i32) {
        let lay = &self.lay;
        let cols = self.cols.max(1);
        let (col, row) = ((i % cols) as i64, (i / cols) as i64);
        (
            clamp_px(i64::from(self.x0) + col * i64::from(lay.col_pitch())),
            clamp_px(i64::from(lay.pad) + row * i64::from(lay.row_pitch()) - self.top),
        )
    }

    /// 与排缩略图那一块有交集的那些行。
    pub fn visible_rows(&self) -> Range<usize> {
        let rows = self.count.div_ceil(self.cols.max(1));
        if rows == 0 || self.view_h <= 0 {
            return 0..0;
        }
        let lay = &self.lay;
        let (pad, row, pitch) = (
            i64::from(lay.pad),
            i64::from(lay.row()),
            i64::from(lay.row_pitch()),
        );
        // 第 r 行占 [pad + r·pitch - top, 再加一行高)：下沿过了 0，上沿没到 view_h
        let first = (self.top - pad - row).div_euclid(pitch) + 1;
        let end = (self.top + i64::from(self.view_h) - pad + pitch - 1).div_euclid(pitch);
        let first = first.clamp(0, rows as i64) as usize;
        let end = end.clamp(first as i64, rows as i64) as usize;
        first..end
    }

    /// 与排缩略图那一块有交集的那些张，按序号。
    pub fn visible(&self) -> Range<usize> {
        self.of_rows(self.visible_rows())
    }

    /// 这几行里的张，按序号。
    fn of_rows(&self, rows: Range<usize>) -> Range<usize> {
        let cols = self.cols.max(1);
        (rows.start * cols).min(self.count)..(rows.end * cols).min(self.count)
    }

    /// 窗口里这一点落在哪一张上：格与格之间的空隙算给较近的那一张，
    /// 整面墙四周的留白、底栏与窗口外都不算。
    pub fn hit(&self, (x, y): (i32, i32)) -> Option<usize> {
        if self.count == 0 || y < 0 || y >= self.view_h {
            return None;
        }
        let lay = &self.lay;
        // 把每一格的“地盘”向四周各扩半个空隙，格与格就头尾相接了
        let half = i64::from(lay.gap) / 2;
        let rx = i64::from(x) - i64::from(self.x0) + half;
        let ry = i64::from(y) + self.top - i64::from(lay.pad) + half;
        if rx < 0 || ry < 0 {
            return None;
        }
        let col = rx / i64::from(lay.col_pitch());
        let row = ry / i64::from(lay.row_pitch());
        if col >= self.cols as i64 {
            return None;
        }
        let i = row * self.cols as i64 + col;
        (i < self.count as i64).then_some(i as usize)
    }

    /// 要让第 `i` 张整行（连上下的留白）露在窗口里，滚动量该是多少：已经在里面就不动，
    /// 在上面或下面就刚好滚到贴着边；窗口矮得放不下一整行时，行的上沿优先。
    pub fn reveal(&self, i: usize) -> i64 {
        let (y0, y1) = self.row_span(i);
        let (pad, view) = (i64::from(self.lay.pad), i64::from(self.view_h));
        let mut top = self.top;
        if y1 + pad > top + view {
            top = y1 + pad - view;
        }
        if y0 - pad < top {
            top = y0 - pad;
        }
        top.clamp(0, self.max_top())
    }

    /// 把第 `i` 张所在的行摆在窗口正中，滚动量该是多少（两头靠到边为止）。
    pub fn centered(&self, i: usize) -> i64 {
        let (y0, y1) = self.row_span(i);
        ((y0 + y1) / 2 - i64::from(self.view_h) / 2).clamp(0, self.max_top())
    }

    /// 让第 `i` 张所在行的上沿落在窗口里 `y` 处，滚动量该是多少（夹进能滚的范围）：
    /// 换了缩略图的大小之后，让指针下的那一张尽量留在原处，不被整面墙带跑。
    pub fn anchored(&self, i: usize, y: i32) -> i64 {
        let (y0, _) = self.row_span(i);
        (y0 - i64::from(y)).clamp(0, self.max_top())
    }

    /// 第 `i` 张所在的行在内容坐标里的上沿与下沿。
    fn row_span(&self, i: usize) -> (i64, i64) {
        let row = (i.min(self.count.saturating_sub(1)) / self.cols.max(1)) as i64;
        let y0 = i64::from(self.lay.pad) + row * i64::from(self.lay.row_pitch());
        (y0, y0 + i64::from(self.lay.row()))
    }

    /// 框选的框（内容坐标：竖直方向含滚动量，两个角不分先后）碰到哪些格子：
    /// 相交即算（蹭到一角也算），只蹭到格子之间的空隙不算；没有面积的框谁也不沾。
    /// 格子的地盘就是它实实在在占的那一块（框连名字），不像 [`Grid::hit`] 向四周扩半个空隙。
    pub fn cells_in(&self, (x0, y0, x1, y1): (i64, i64, i64, i64)) -> Vec<usize> {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        if x0 == x1 || y0 == y1 {
            return Vec::new();
        }
        let lay = &self.lay;
        let (pitch_x, pitch_y) = (i64::from(lay.col_pitch()), i64::from(lay.row_pitch()));
        let (cell_w, cell_h) = (i64::from(lay.cell), i64::from(lay.row()));
        let mut out = Vec::new();
        for i in 0..self.count {
            let (col, row) = ((i % self.cols.max(1)) as i64, (i / self.cols.max(1)) as i64);
            let cx = i64::from(self.x0) + col * pitch_x;
            let cy = i64::from(lay.pad) + row * pitch_y;
            if cx < x1 && cx + cell_w > x0 && cy < y1 && cy + cell_h > y0 {
                out.push(i);
            }
        }
        out
    }

    /// 翻一页是几行：排缩略图那一块里放得下几整行（至少一行）。
    pub fn page_rows(&self) -> usize {
        let lay = &self.lay;
        let room = i64::from(self.view_h) - 2 * i64::from(lay.pad) + i64::from(lay.gap);
        (room / i64::from(lay.row_pitch())).max(1) as usize
    }

    /// 要备哪几张缩略图，按先后：眼前看得见的（按阅读顺序）、再往下备几行、最后往上备几行（离得近的先）。
    pub fn wanted(&self) -> Vec<usize> {
        let seen = self.visible_rows();
        let total = self.count.div_ceil(self.cols.max(1));
        let ahead = (seen.len() / 2).max(MIN_AHEAD_ROWS);
        let below = seen.end..(seen.end + ahead).min(total);
        let above = seen.start.saturating_sub(ahead)..seen.start;
        let mut list: Vec<usize> = self.of_rows(seen).chain(self.of_rows(below)).collect();
        list.extend(self.of_rows(above).rev());
        list
    }
}

/// 框选拖着时指针在窗口坐标 `y`（排缩略图那一块高 `view_h`），这一拍墙该滚多少像素：
/// 上沿 `zone` 像素内往上滚（负）、下沿 `zone` 像素内往下滚（正），越深越快；
/// 指针出了这一块（在底栏、在窗口外）按整整一个区深算，不再更快。
pub fn edge_scroll(y: i64, view_h: i64, zone: i64) -> i64 {
    let zone = zone.max(1);
    if y < zone {
        return -(zone - y).min(zone);
    }
    let bottom = view_h - zone;
    if y > bottom && view_h > zone {
        return (y - bottom).min(zone);
    }
    0
}

/// 键盘挪选中的那一张的方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// 一共 `count` 张、每行 `cols` 格、一页 `page` 行时，从第 `from` 张按 `mv` 挪到哪一张：
/// 到头了就停在头上；上下翻页保持在同一列；往下挪时最后一行不满，
/// 那一列没有格子，就落到最后一张（和文件管理器一样）。
pub fn step(count: usize, cols: usize, page: usize, from: usize, mv: Move) -> usize {
    if count == 0 {
        return 0;
    }
    let last = count - 1;
    let from = from.min(last);
    let cols = cols.max(1);
    let (row, col) = (from / cols, from % cols);
    match mv {
        Move::Left => from.saturating_sub(1),
        Move::Right => (from + 1).min(last),
        Move::Up => {
            if row == 0 {
                from
            } else {
                from - cols
            }
        }
        Move::Down => {
            if from + cols <= last {
                from + cols
            } else if row < last / cols {
                last
            } else {
                from
            }
        }
        Move::PageUp => row.saturating_sub(page.max(1)) * cols + col,
        Move::PageDown => {
            let to = (row + page.max(1)).min(last / cols);
            (to * cols + col).min(last)
        }
        Move::Home => 0,
        Move::End => last,
    }
}

/// 一格画什么。
#[derive(Clone)]
pub struct Cell {
    /// 这一格左上角在窗口里的位置。
    pub at: (i32, i32),
    pub face: Face,
    /// 名字（不显示名字时是 `None`）。
    pub name: Option<String>,
    /// 在选区里：画选中的底色，名字用选中色。
    pub marked: bool,
    /// 键盘的游标在这一格：再描一道醒目的框（游标不一定在选区里）。
    pub cursor: bool,
    /// 指针停在这一格上：画淡一点的底色。
    pub hover: bool,
    /// 角标上的字（动画的格式与帧数、文档的页数）；静态图是 `None`。
    pub badge: Option<String>,
}

/// 底栏上的字。
pub struct Footer {
    /// 左边：名字。
    pub left: String,
    /// 名字后面淡淡的一段：尺寸、文件大小、修改时间之类；没有就是空串。
    pub detail: String,
    /// 右边：第几张、操作提示。
    pub right: String,
}

/// 画整面墙：先铺底，再画各格，最后在窗口底部画底栏（压在滚出去的格子上）。
/// 画布就是整个窗口。
pub fn draw(c: &mut Canvas, text: &mut Text, em: u32, lay: &Lay, cells: &[Cell], footer: &Footer) {
    let theme = c.theme;
    c.fill_rect(0, 0, c.w, c.h, theme.chrome_bg);
    let (cell, row) = (lay.cell.max(0) as usize, lay.row().max(0) as usize);
    let (radius, side) = (lay.radius.max(0) as usize, lay.side.max(0) as usize);
    // 框里留的空：缩略图离框的距离
    let inset = lay.frame + 1;
    for item in cells {
        let (x, y) = item.at;
        if item.marked {
            c.fill_round_rect(x, y, cell, row, radius, theme.gallery.select_bg);
        } else if item.hover {
            c.fill_round_rect(x, y, cell, row, radius, theme.gallery.hover_bg);
        }
        let (tx, ty) = (x + inset, y + inset);
        c.fill_rect(tx, ty, side, side, theme.thumbs.cell_bg);
        match &item.face {
            Face::Pending => {}
            Face::Failed => {
                if text.available() {
                    let label = text.ellipsize(tr("无法预览"), em, lay.side);
                    let (w, h) = (text.width(&label, em), text.line_height(em));
                    text.draw(
                        c,
                        tx + (lay.side - w) / 2,
                        ty + (lay.side - h) / 2,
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
                    tx + (lay.side - w) / 2,
                    ty + (lay.side - h) / 2,
                    bmp,
                    theme.thumbs.cell_bg,
                );
                if let Some(label) = item.badge.as_deref() {
                    super::strip::badge(c, text, (tx, ty), lay.side, label, em);
                }
            }
        }
        if item.cursor {
            c.stroke_round_rect(
                x,
                y,
                cell,
                row,
                radius,
                lay.frame.max(1) as usize,
                theme.accent,
            );
        }
        if let Some(name) = item.name.as_deref().filter(|_| lay.label > 0) {
            if text.available() {
                let name = text.ellipsize(name, em, lay.cell - 2 * lay.frame);
                let (w, h) = (text.width(&name, em), text.line_height(em));
                let color = if item.marked {
                    theme.gallery.name_on
                } else {
                    theme.gallery.name
                };
                text.draw(
                    c,
                    x + (lay.cell - w) / 2,
                    y + lay.cell + (lay.label - h) / 2,
                    &name,
                    em,
                    color,
                );
            }
        }
    }
    draw_footer(c, text, em, lay, footer);
}

/// 窗口底部的底栏：左边名字，名字后面淡淡地跟着详情，右边第几张与操作提示。
/// 窗口窄了先让详情：把名字挤到只剩 [`NAME_KEEP_EM`] 个字宽（名字本来就短的，是它自己的宽度）
/// 还是放不下详情，就不写详情，名字照旧占满。
fn draw_footer(c: &mut Canvas, text: &mut Text, em: u32, lay: &Lay, footer: &Footer) {
    let theme = c.theme;
    let (w, h) = (c.w as i32, c.h as i32);
    let y = h - lay.footer;
    c.fill_rect(0, y, c.w, lay.footer.max(0) as usize, theme.chrome_bg);
    c.fill_rect(0, y, c.w, 1, theme.chrome_rule);
    if !text.available() {
        return;
    }
    let ty = y + 1 + (lay.footer - 1 - text.line_height(em)) / 2;
    let right = text.width(&footer.right, em);
    text.draw(
        c,
        w - lay.pad - right,
        ty,
        &footer.right,
        em,
        theme.thumbs.dim,
    );
    let room = (w - 3 * lay.pad - right).max(0);
    if !footer.detail.is_empty() {
        let gap = em as i32 * 2;
        let name_room = room - gap - text.width(&footer.detail, em);
        let need = text.width(&footer.left, em).min(NAME_KEEP_EM * em as i32);
        if name_room >= need {
            let left = text.ellipsize(&footer.left, em, name_room);
            let shown = text.draw(c, lay.pad, ty, &left, em, theme.gallery.name_on);
            text.draw(
                c,
                lay.pad + shown + gap,
                ty,
                &footer.detail,
                em,
                theme.thumbs.dim,
            );
            return;
        }
    }
    let left = text.ellipsize(&footer.left, em, room);
    text.draw(c, lay.pad, ty, &left, em, theme.gallery.name_on);
}

#[cfg(test)]
mod tests;
