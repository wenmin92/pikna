//! 缩略图条在应用里的落脚处：开关、版面、画什么、点击与滚轮。
//!
//! 条画在窗口底部（编辑视图里在状态栏上面），窗口是图加上它（见 [`super::frame`]）：
//! 开关条时窗口随之长高或缩回，图在屏幕上不动。条上一格一张图，当前这张带框，
//! 点哪张就转到哪张（和翻页走同一条路，有没存的修改会先问），滚轮在条上滚是翻页。
//! 缩略图由后台线程做、缓存在内存里（见 [`super::thumbhub`]），没做好的格先空着。
//!
//! 条滚到哪里是记着的（见 [`crate::ui::strip::Lay::settle`]）：翻页时当前这张快到边了才滚，
//! 点中的那一格一动不动，免得第二下点击落到别的格上。

use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

use super::{App, Drag};
use crate::source::Source;
use crate::thumbs::{self, Slot};
use crate::ui::status;
use crate::ui::strip::{Cell, Face, Lay};
use crate::ui::toolbar::Action;

/// 缩略图条的状态。
pub(super) struct Strip {
    /// 现在开着没有（命令 `strip` 随时可切，不改配置）。
    pub on: bool,
    /// 配置里（`ui.strip`）上次是什么：只在配置里的值变了才去动 `on`，
    /// 命令临时切换的结果不该被无关的设置改动冲掉。
    pub config: bool,
    /// 缩略图的最长边（`ui.strip_size`，100% 缩放下的像素数）。
    pub size: u32,
    /// 第 0 格左边沿在条里的位置，以及当时相邻两格的间距（间距变了就不作数）；还没摆过是 `None`。
    scroll: Option<(i32, i32)>,
    /// 刚点中的一格：当前仍是它的话条不动。
    held: Option<usize>,
    /// 指针停在哪一格上（上一次画的时候）。
    hover: Option<usize>,
}

impl Strip {
    pub fn new(size: u32) -> Self {
        Self {
            on: false,
            config: false,
            size,
            scroll: None,
            held: None,
            hover: None,
        }
    }

    /// 条从头来：下一次画的时候把当前这格摆在正中。
    pub fn restart(&mut self) {
        self.scroll = None;
        self.held = None;
        self.hover = None;
    }
}

/// 画一遍条要用的东西：重绘前备好，借了画布之后就只管画。
pub(super) struct Paint {
    pub lay: Lay,
    /// 条下面还垫着多高（编辑视图的状态栏）。
    pub below: i32,
    pub cells: Vec<Cell>,
}

/// 缩略图的最长边（物理像素）：设置里的像素数（100% 缩放下）按缩放比放大，
/// 再夹在引擎能做的范围里。画廊的缩略图也按这个算。
pub(super) fn side_px(size: u32, scale: f64) -> usize {
    let px = (f64::from(size) * scale).round();
    (px as usize).clamp(thumbs::MIN_SIDE, thumbs::MAX_SIDE)
}

/// 缓存里的一格该画什么：做好了画缩略图，做不出来画“无法预览”，还没做先空着。条与画廊共用。
pub(super) fn face_of(slot: Option<&Slot>) -> Face {
    match slot {
        Some(Slot::Ready(bmp)) => Face::Ready(bmp.clone()),
        Some(Slot::Failed(_)) => Face::Failed,
        None => Face::Pending,
    }
}

/// 这一格的角标上的字（动画的格式与帧数、文档的页数）；静态图与还没做好的是 `None`。条与画廊共用。
pub(super) fn badge_text(hub: &super::thumbhub::Hub, src: &Source) -> Option<String> {
    hub.about(src)?.badge.map(|b| b.text())
}

/// 条在窗口里占的纵向范围（上沿，下沿）：窗口高 `window`，条自己高 `bar`，下面还垫着 `below`。
fn rows_in(window: f64, below: i32, bar: i32) -> (f64, f64) {
    let bottom = window - f64::from(below);
    (bottom - f64::from(bar), bottom)
}

/// 窗口（`win` 宽高）里的点 `p` 落在纵向范围 `rows` 的条上（上沿含、下沿不含）。
fn inside(rows: (f64, f64), win: (f64, f64), p: (f64, f64)) -> bool {
    p.1 >= rows.0 && p.1 < rows.1 && p.0 >= 0.0 && p.0 < win.0
}

impl App {
    /// 缩略图的最长边（物理像素）。
    fn thumb_side(&self) -> usize {
        side_px(self.strip.size, self.scale)
    }

    fn strip_lay(&self) -> Lay {
        Lay::new(self.thumb_side(), self.em())
    }

    /// 条这会儿在窗口里：开着，而且有东西可列（欢迎页上空空的一条没有意义）。
    fn strip_shown(&self) -> bool {
        self.strip.on && self.list.len() > 0
    }

    /// 条的高度（物理像素）；没在窗口里是 0。
    pub(super) fn strip_height(&self) -> i32 {
        if self.strip_shown() {
            self.strip_lay().height
        } else {
            0
        }
    }

    /// 窗口里有没有留边：编辑视图，或者条在窗口里。
    pub(super) fn framed(&self) -> bool {
        self.edit_view || self.strip_shown()
    }

    /// 条下面还垫着多高：编辑视图的状态栏在最底下，条在它上面。
    fn strip_below(&self) -> i32 {
        if self.edit_view && self.edit_status {
            status::height(self.em())
        } else {
            0
        }
    }

    /// 条在窗口里占的纵向范围（上沿，下沿）；没开是 `None`。
    fn strip_rows(&self) -> Option<(f64, f64)> {
        if !self.strip_shown() {
            return None;
        }
        Some(rows_in(
            self.inner_size_f64().1,
            self.strip_below(),
            self.strip_lay().height,
        ))
    }

    /// 窗口里这一点在条上。
    pub(super) fn over_strip(&self, p: (f64, f64)) -> bool {
        self.strip_rows()
            .is_some_and(|rows| inside(rows, self.inner_size_f64(), p))
    }

    /// 条这会儿听指针的：面板或提问开着时它只是摆着（键盘上翻页也是这样不理的）；画廊盖着它时更是。
    fn strip_live(&self) -> bool {
        self.tool.is_none() && self.modal.is_none() && self.gallery.is_none()
    }

    /// 窗口里这一点在条上的哪一格。
    fn strip_cell_at(&self, p: (f64, f64)) -> Option<usize> {
        if !self.strip_live() || !self.over_strip(p) {
            return None;
        }
        let (origin, _) = self.strip.scroll?;
        self.strip_lay()
            .hit(self.list.len(), origin, p.0.floor() as i32)
    }

    /// 让条滚到该在的地方，返回第 0 格左边沿的位置。
    fn strip_settle(&mut self, lay: &Lay, count: usize, current: usize, width: i32) -> i32 {
        let pitch = lay.pitch();
        let prev = self
            .strip
            .scroll
            .filter(|&(_, was)| was == pitch)
            .map(|(origin, _)| origin);
        let hold = self.strip.held == Some(current);
        if !hold {
            self.strip.held = None;
        }
        let origin = lay.settle(count, current, width, prev, hold);
        self.strip.scroll = Some((origin, pitch));
        origin
    }

    /// 第 `i` 格画什么。
    fn strip_face(&self, i: usize, side: usize) -> Face {
        face_of(
            self.list
                .sources()
                .get(i)
                .and_then(|src| self.thumbs.peek(src, side)),
        )
    }

    /// 重绘前：让条滚到该在的地方，把要的缩略图报给后台，备好要画的格。没开条是 `None`。
    pub(super) fn strip_prepare(&mut self) -> Option<Paint> {
        if !self.strip_shown() {
            return None;
        }
        let lay = self.strip_lay();
        let side = self.thumb_side();
        let width = self.inner_size_f64().0.round() as i32;
        let (count, current) = (self.list.len(), self.list.position());
        let origin = self.strip_settle(&lay, count, current, width);
        // 眼前看得见的与两侧备着的，离当前最近的先做
        let wanted: Vec<Source> = {
            let sources = self.list.sources();
            lay.wanted(count, current, origin, width)
                .into_iter()
                .filter_map(|i| sources.get(i).cloned())
                .collect()
        };
        self.thumbs.ask(wanted, side);
        // 指针在窗口外时不该有哪一格亮着（最后一个位置还停在条上）
        let hover = self.strip_cell_at(self.cursor).filter(|_| self.inside);
        self.strip.hover = hover;
        let cells = lay
            .visible(count, origin, width)
            .map(|i| Cell {
                x: lay.left_of(i, origin),
                face: self.strip_face(i, side),
                current: i == current,
                hover: hover == Some(i),
                badge: self
                    .list
                    .sources()
                    .get(i)
                    .and_then(|src| badge_text(&self.thumbs, src)),
            })
            .collect();
        Some(Paint {
            lay,
            below: self.strip_below(),
            cells,
        })
    }

    /// 眼前露在条上的那几张：缓存满了也不能淘汰它们。
    pub(super) fn strip_pinned(&self) -> Vec<Source> {
        let Some((origin, _)) = self.strip.scroll.filter(|_| self.strip_shown()) else {
            return Vec::new();
        };
        let width = self.inner_size_f64().0.round() as i32;
        let seen = self.strip_lay().visible(self.list.len(), origin, width);
        self.list
            .sources()
            .get(seen)
            .map(<[Source]>::to_vec)
            .unwrap_or_default()
    }

    /// 后台做好了几张缩略图：收进缓存，条上与画廊里露着的格子换成真的。
    pub(super) fn drain_thumbs(&mut self) {
        let mut pinned = self.strip_pinned();
        pinned.extend(self.gallery_pinned());
        let pinned: Vec<&Source> = pinned.iter().collect();
        if self.thumbs.drain(&pinned) && (self.strip_shown() || self.gallery.is_some()) {
            self.request_redraw();
        }
    }

    /// 窗口回到前台：文件可能在别处改过，缩略图下次要用时重新核对一遍。
    pub(super) fn strip_refocused(&mut self) {
        self.thumbs.touch();
        if self.strip_shown() || self.gallery.is_some() {
            self.request_redraw();
        }
    }

    /// 缩略图条开或关：窗口随之长高或缩回，图在屏幕上不动。
    pub(super) fn toggle_strip(&mut self) {
        self.set_strip(!self.strip.on);
    }

    /// 把缩略图条开成（或关成）`on`。
    pub(super) fn set_strip(&mut self, on: bool) {
        if self.strip.on == on {
            return;
        }
        self.strip.on = on;
        self.strip.restart();
        if !on {
            self.thumbs.stop();
            if self.cursor_icon == CursorIcon::Pointer {
                self.set_cursor_icon(CursorIcon::Default);
            }
        }
        self.sync_frame();
        self.request_redraw();
    }

    /// 指针移动：停在哪一格上；停在格子上换成手形光标，移开换回来。
    pub(super) fn strip_moved(&mut self) {
        if !self.strip_shown() {
            return;
        }
        let cell = self.strip_cell_at(self.cursor);
        if cell != self.strip.hover {
            self.strip.hover = cell;
            self.request_redraw();
        }
        if cell.is_some() && matches!(self.drag, Drag::Idle) {
            self.set_cursor_icon(CursorIcon::Pointer);
        } else if self.cursor_icon == CursorIcon::Pointer {
            self.set_cursor_icon(CursorIcon::Default);
        }
    }

    /// 左键按在条上：按在某一格上就转到那一张（有没存的修改会先问）。
    /// 返回真表示这一下归条了：不再拖窗口、不算双击。
    pub(super) fn strip_pressed(&mut self, el: &ActiveEventLoop) -> bool {
        if !self.over_strip(self.cursor) {
            return false;
        }
        if let Some(i) = self.strip_cell_at(self.cursor) {
            self.strip.held = Some(i);
            self.goto_file(el, i);
        }
        true
    }

    /// 滚轮滚在条上：上滚往前翻、下滚往后翻。返回真表示这一下归条了。
    pub(super) fn strip_wheel(&mut self, el: &ActiveEventLoop, steps: f64) -> bool {
        if !self.over_strip(self.cursor) {
            return false;
        }
        if self.strip_live() {
            let action = if steps > 0.0 {
                Action::Prev
            } else {
                Action::Next
            };
            self.wheel_notches(el, action, steps);
        }
        true
    }
}

impl App {
    /// What the accessibility tree says about the thumbnail strip: the same
    /// visible window the paint loop fills, so the tree never claims a cell
    /// that is not on screen. `None` whenever the strip itself is not on
    /// screen — off, nothing to list, or covered by the gallery or the
    /// side-by-side comparison (the paint path's own rule). Pure reading:
    /// the scroll position is what the last paint settled, the tree follows
    /// the frame just drawn.
    pub(super) fn strip_a11y_snap(&self) -> Option<crate::a11y::StripSnap> {
        if !self.strip_shown() || self.gallery.is_some() || self.sideby.is_some() {
            return None;
        }
        let (origin, _) = self.strip.scroll?;
        let lay = self.strip_lay();
        let width = self.inner_size_f64().0.round() as i32;
        let (count, current) = (self.list.len(), self.list.position());
        let sources = self.list.sources();
        let rows = self.strip_rows()?;
        let top = rows.0.round() as i32;
        let cells = lay
            .visible(count, origin, width)
            .filter_map(|i| {
                let src = sources.get(i)?;
                let mut name = src.base_name();
                // The badge is information a screen reader cannot see — fold
                // it into the name, the way the menu folds shortcut hints in.
                if let Some(badge) = badge_text(&self.thumbs, src) {
                    if !badge.is_empty() {
                        name.push(' ');
                        name.push_str(&badge);
                    }
                }
                Some(crate::a11y::StripCellSnap {
                    index: i,
                    name,
                    rect: (lay.left_of(i, origin), top, lay.cell, lay.height),
                    current: i == current,
                })
            })
            .collect();
        Some(crate::a11y::StripSnap {
            title: crate::i18n::tr("缩略图条").to_string(),
            count,
            cells,
            rect: (0, top, width, rows.1.round() as i32 - top),
        })
    }
}

#[cfg(test)]
mod tests;
