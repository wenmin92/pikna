//! 画廊在应用里的落脚处：开关、版面、画什么、键盘与指针。
//!
//! 画廊把整个窗口排成一面缩略图墙（版面与绘制见 [`crate::ui::gallery`]），盖在画面上面：
//! 开着时画面、工具栏、缩略图条都不画，选中的那一格（键盘的游标）与滚动的位置是它自己的状态，
//! 不动当前打开的那一张。方向键、翻页键、Home 与 End 挪选中的格子，回车或点一下打开它，
//! Esc 回到看图。窗口小了会先撑大到工作区的八成（见 [`target_size`]），关掉时缩回原样，
//! 窗口里的画面也回到原来的位置。
//! 缩略图与缩略图条用同一套后台生成和缓存（见 [`super::thumbhub`]），只是边长不同。

use std::time::Instant;

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::window::CursorIcon;

use super::strip::{face_of, side_px};
use super::tools::room::{self, Grown, Placement};
use super::{App, Drag};
use crate::config::{DEFAULT_GALLERY_NAMES, DEFAULT_GALLERY_SIZE};
use crate::keymap::{Button, DragRole};
use crate::platform;
use crate::source::Source;
use crate::ui::gallery::{step, Cell, Footer, Grid, Lay, Move};
use crate::view::{Rect, View};

/// 画廊想要的窗口大小占工作区的比例（宽与高各自）。
const WANT: f64 = 0.8;

/// 画廊的设置（`ui.gallery_size`、`ui.gallery_names`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Prefs {
    /// 缩略图的最长边（100% 缩放下的像素数）。
    pub size: u32,
    /// 每张缩略图下面写不写名字。
    pub names: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            size: DEFAULT_GALLERY_SIZE,
            names: DEFAULT_GALLERY_NAMES,
        }
    }
}

/// 下次重绘时，选中的那一格要滚到哪儿。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follow {
    /// 不动：滚轮滚到哪儿就停在哪儿，不被选中的那一格拉回去。
    Stay,
    /// 刚好露在窗口里（键盘挪了游标、窗口大小变了、设置改了）。
    Reveal,
    /// 摆在窗口正中（刚打开：当前这张在哪都找得到）。
    Center,
}

/// 画廊开着时的状态。
pub(super) struct Gallery {
    /// 选中的那一格（`list.sources()` 里的位置），以及它是哪个文件：
    /// 列表重排、增减之后凭文件把游标找回来。
    sel: usize,
    sel_src: Option<Source>,
    /// 滚动量（内容里比窗口最上面高出多少像素）。
    top: i64,
    follow: Follow,
    /// 指针停在哪一格上（上一次算的）。
    hover: Option<usize>,
    /// 左键刚按在哪一格上：松开时指针还在那一格上才算点击。
    held: Option<usize>,
    /// 为放下画廊撑大过窗口：关掉时缩回。
    grown: Option<Grown>,
    /// 打开时画面的位置：窗口撑大又缩回之后，画面不该跟着挪。
    view: View,
}

impl Gallery {
    fn new(sel: usize, src: Option<Source>, grown: Option<Grown>, view: View) -> Self {
        Self {
            sel,
            sel_src: src,
            top: 0,
            follow: Follow::Center,
            hover: None,
            held: None,
            grown,
            view,
        }
    }

    /// 选中第 `i` 张（`src` 是它的文件）：下次重绘时滚到看得见。
    fn select(&mut self, i: usize, src: Option<Source>) {
        self.sel = i;
        self.sel_src = src;
        self.follow = Follow::Reveal;
    }

    /// 滚到 `top`（滚轮滚的）：选中的那一格不再把它拉回去。
    fn scroll_to(&mut self, top: i64) {
        self.top = top;
        self.follow = Follow::Stay;
    }
}

/// 重绘前备好的东西：借了画布之后就只管画。
pub(super) struct Paint {
    pub lay: Lay,
    pub cells: Vec<Cell>,
    pub footer: Footer,
}

/// 画廊想要的窗口大小：工作区的 [`WANT`]。
pub(super) fn target_size(wa: Rect) -> (u32, u32) {
    (
        (wa.w * WANT).max(0.0).round() as u32,
        (wa.h * WANT).max(0.0).round() as u32,
    )
}

/// 画廊开在 `now` 这样的窗口里：不够大就撑到工作区 `wa` 的八成，够大就不动；
/// 窗口围着自己的中心长大，不伸出工作区。
fn grown_for(now: Placement, wa: Rect) -> Placement {
    let (w, h) = target_size(wa);
    room::room_for(now, (1, h), w, wa)
}

/// 滚轮滚 `steps` 格（往上滚为正）要让滚动量变多少像素：一格是半行；往上滚是往回看。
fn wheel_px(steps: f64, row_pitch: i32) -> i64 {
    (-steps * f64::from(row_pitch.max(1)) / 2.0).round() as i64
}

/// 哪个键是挪选中的格子。
fn move_of(key: &Key) -> Option<Move> {
    match key {
        Key::Named(NamedKey::ArrowLeft) => Some(Move::Left),
        Key::Named(NamedKey::ArrowRight) => Some(Move::Right),
        Key::Named(NamedKey::ArrowUp) => Some(Move::Up),
        Key::Named(NamedKey::ArrowDown) => Some(Move::Down),
        Key::Named(NamedKey::PageUp) => Some(Move::PageUp),
        Key::Named(NamedKey::PageDown) => Some(Move::PageDown),
        Key::Named(NamedKey::Home) => Some(Move::Home),
        Key::Named(NamedKey::End) => Some(Move::End),
        _ => None,
    }
}

/// 列表变了之后游标该落在哪：原来的文件还在（`found` 是它现在的位置）就跟着它走；
/// 没了（被删、被改名）就落在原来那个位置上（现在顶替它的那一张），不越过末尾。`count` 至少是 1。
fn resynced(found: Option<usize>, old: usize, count: usize) -> usize {
    found.unwrap_or_else(|| old.min(count.saturating_sub(1)))
}

/// 底栏上的字：左边是选中那张的名字，右边是第几张与操作提示。
fn footer(name: String, sel: usize, count: usize) -> Footer {
    Footer {
        left: name,
        right: format!("{} / {}   Enter 打开   Esc 返回", sel + 1, count),
    }
}

/// 画廊里拖动按下的键做什么：挪窗口；全屏时窗口动不了，也没有画面可滚，什么也不做。
pub(super) fn drag_role(fullscreen: bool) -> DragRole {
    if fullscreen {
        DragRole::Nothing
    } else {
        DragRole::MoveWindow
    }
}

impl App {
    /// 画廊这会儿听键盘与指针的：面板或提问开着时它只是摆着。
    fn gallery_live(&self) -> bool {
        self.tool.is_none() && self.modal.is_none()
    }

    /// 画廊的版面尺寸：缩略图边长按缩放比放大，字号与行高跟着界面字体走。
    fn gallery_lay(&mut self) -> Lay {
        let em = self.em();
        let line = self.text.line_height(em);
        let prefs = self.gallery_prefs;
        Lay::new(side_px(prefs.size, self.scale), em, line, prefs.names)
    }

    /// 滚动量为 `top` 时整面墙的排法（窗口多大、一共几张都按现在的）。
    fn gallery_grid_at(&mut self, top: i64) -> Grid {
        let lay = self.gallery_lay();
        let (w, h) = self.inner_size_f64();
        Grid::new(
            lay,
            self.list.len(),
            (w.round() as i32, h.round() as i32),
            top,
        )
    }

    /// 现在的排法（滚动量取画廊记着的）；没开是 `None`。
    fn gallery_grid(&mut self) -> Option<Grid> {
        let top = self.gallery.as_ref()?.top;
        Some(self.gallery_grid_at(top))
    }

    /// 窗口里这一点在哪一格上。
    fn gallery_cell_at(&mut self, p: (f64, f64)) -> Option<usize> {
        if self.gallery.is_none() || !self.gallery_live() {
            return None;
        }
        self.gallery_grid()?
            .hit((p.0.floor() as i32, p.1.floor() as i32))
    }

    /// 画廊开或关。
    pub(super) fn toggle_gallery(&mut self) {
        if self.gallery.is_some() {
            self.close_gallery();
        } else {
            self.open_gallery();
        }
    }

    /// 打开画廊：游标落在当前这张上，窗口不够大就先撑大。
    fn open_gallery(&mut self) {
        if self.list.len() == 0 || self.gallery.is_some() {
            return;
        }
        let grown = self.grow_for_gallery();
        let sel = self.list.position();
        let src = self.list.current().cloned();
        self.gallery = Some(Gallery::new(sel, src, grown, self.view));
        // 工具栏盖不到画廊上：要是正弹着，让它照常收起
        self.chrome.on_leave(Instant::now());
        self.request_redraw();
    }

    /// 关掉画廊：窗口撑大过就缩回去，画面回到原来的位置。真关了一个返回 `true`。
    pub(super) fn close_gallery(&mut self) -> bool {
        let Some(gallery) = self.gallery.take() else {
            return false;
        };
        // 缩略图条（要是开着）接着自己的名单去做
        self.thumbs.stop();
        if let (Some(grown), Some(win), false) = (gallery.grown, &self.window, self.fullscreen) {
            room::shrink_back(win, grown);
            // 画面是按原来的窗口摆的：窗口缩回之后原样放回去，不让撑大时的重新居中把它带偏
            self.view = gallery.view;
        }
        self.drag = Drag::Idle;
        if self.cursor_icon == CursorIcon::Pointer {
            self.set_cursor_icon(CursorIcon::Default);
        }
        self.request_redraw();
        true
    }

    /// 为放下画廊撑大窗口：不够大就撑到工作区的八成，返回撑大前后的样子（好缩回去）；
    /// 全屏、最大化、或者本来就够大就不动。
    fn grow_for_gallery(&mut self) -> Option<Grown> {
        if self.fullscreen {
            return None;
        }
        let win = self.window.clone()?;
        if win.is_maximized() {
            return None;
        }
        let size = win.inner_size();
        let at = win.outer_position().ok()?;
        let now = ((size.width, size.height), (at.x, at.y));
        let to = grown_for(now, platform::work_area(win.current_monitor()));
        if to == now {
            return None;
        }
        let _ = win.request_inner_size(PhysicalSize::new(to.0 .0, to.0 .1));
        win.set_outer_position(PhysicalPosition::new(to.1 .0, to.1 .1));
        Some(Grown { from: now, to })
    }

    /// 打开第 `i` 张：关掉画廊（窗口先缩回去），再转到那一张（有没存的修改会先问）。
    fn open_from_gallery(&mut self, el: &ActiveEventLoop, i: usize) {
        self.close_gallery();
        self.goto_file(el, i);
    }

    /// 选中第 `i` 张。
    fn gallery_select(&mut self, i: usize) {
        let src = self.list.sources().get(i).cloned();
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.select(i, src);
        }
        self.request_redraw();
    }

    /// 重绘前：让选中的那一格滚到该在的地方，把要的缩略图报给后台，备好要画的格子与底栏。
    /// 画廊没开是 `None`。
    pub(super) fn gallery_prepare(&mut self) -> Option<Paint> {
        let (sel, follow, top) = {
            let gallery = self.gallery.as_ref()?;
            (gallery.sel, gallery.follow, gallery.top)
        };
        let mut grid = self.gallery_grid_at(top);
        let aim = match follow {
            Follow::Stay => top,
            Follow::Reveal => grid.reveal(sel),
            Follow::Center => grid.centered(sel),
        };
        if aim != top {
            grid = self.gallery_grid_at(aim);
        }
        // 窗口变大了，原来的滚动量可能已经滚过头：夹进去之后的才是真的
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.top = grid.top;
            gallery.follow = Follow::Stay;
        }
        let side = side_px(self.gallery_prefs.size, self.scale);
        // 眼前看得见的与上下备着的，按先后交给后台
        let wanted: Vec<Source> = {
            let sources = self.list.sources();
            grid.wanted()
                .into_iter()
                .filter_map(|i| sources.get(i).cloned())
                .collect()
        };
        self.thumbs.ask(wanted, side);
        // 指针在窗口外时不该有哪一格亮着（最后一个位置还停在墙上）
        let cursor = (self.cursor.0.floor() as i32, self.cursor.1.floor() as i32);
        let hover = if self.inside && self.gallery_live() {
            grid.hit(cursor)
        } else {
            None
        };
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.hover = hover;
        }
        let names = self.gallery_prefs.names;
        let sources = self.list.sources();
        let cells = grid
            .visible()
            .map(|i| {
                let src = &sources[i];
                Cell {
                    at: grid.pos(i),
                    face: face_of(self.thumbs.peek(src, side)),
                    name: names.then(|| src.base_name()),
                    selected: i == sel,
                    hover: hover == Some(i),
                }
            })
            .collect();
        let name = sources.get(sel).map(Source::label).unwrap_or_default();
        Some(Paint {
            lay: grid.lay,
            cells,
            footer: footer(name, sel, grid.count),
        })
    }

    /// 眼前露在墙上的那几张：缓存满了也不能淘汰它们。
    pub(super) fn gallery_pinned(&mut self) -> Vec<Source> {
        let Some(grid) = self.gallery_grid() else {
            return Vec::new();
        };
        self.list
            .sources()
            .get(grid.visible())
            .map(<[Source]>::to_vec)
            .unwrap_or_default()
    }

    /// 键盘：方向键、翻页键、Home 与 End 挪游标，回车打开选中的那一张。返回真表示这一下归画廊了。
    /// 带着 Ctrl、Alt 或系统键的组合不归它（照常走快捷键）。
    pub(super) fn gallery_key(&mut self, el: &ActiveEventLoop, key: &Key) -> bool {
        let Some(sel) = self.gallery.as_ref().map(|g| g.sel) else {
            return false;
        };
        if self.mods.control_key() || self.mods.alt_key() || self.mods.super_key() {
            return false;
        }
        if matches!(key, Key::Named(NamedKey::Enter)) {
            self.open_from_gallery(el, sel);
            return true;
        }
        let Some(mv) = move_of(key) else {
            return false;
        };
        if let Some(grid) = self.gallery_grid() {
            let to = step(grid.count, grid.cols, grid.page_rows(), sel, mv);
            self.gallery_select(to);
        }
        true
    }

    /// 滚轮：把整面墙往上或往下滚。返回真表示这一下归画廊了（开着时画面是看不见的，不该缩放它）。
    pub(super) fn gallery_wheel(&mut self, steps: f64) -> bool {
        if self.gallery.is_none() {
            return false;
        }
        if let Some(grid) = self.gallery_grid() {
            let top = grid.scrolled(wheel_px(steps, grid.lay.row_pitch()));
            if let Some(gallery) = self.gallery.as_mut() {
                gallery.scroll_to(top);
            }
            self.request_redraw();
        }
        true
    }

    /// 指针移动：停在哪一格上；停在格子上换成手形光标，移开换回来。
    pub(super) fn gallery_moved(&mut self) {
        if self.gallery.is_none() {
            return;
        }
        let cell = self.gallery_cell_at(self.cursor);
        if let Some(gallery) = self.gallery.as_mut() {
            if gallery.hover != cell {
                gallery.hover = cell;
                self.request_redraw();
            }
        }
        if cell.is_some() && matches!(self.drag, Drag::Idle) {
            self.set_cursor_icon(CursorIcon::Pointer);
        } else if self.cursor_icon == CursorIcon::Pointer {
            self.set_cursor_icon(CursorIcon::Default);
        }
    }

    /// 左键按下：按在哪一格上就选中哪一格，松开时还在那一格上才算点击；
    /// 按着拖出去就是挪窗口（见 [`drag_role`]）。
    pub(super) fn gallery_pressed(&mut self) {
        let cell = self.gallery_cell_at(self.cursor);
        if let Some(i) = cell {
            self.gallery_select(i);
        }
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.held = cell;
        }
        self.drag = Drag::Pending {
            button: Button::Left,
            start: self.cursor,
        };
    }

    /// 按着的键拖出了阈值：这一下不是点击了。
    pub(super) fn gallery_dragged(&mut self) {
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.held = None;
        }
    }

    /// 左键松开（没拖起来）：指针还在按下的那一格上，就打开它。
    pub(super) fn gallery_clicked(&mut self, el: &ActiveEventLoop) {
        let Some(held) = self.gallery.as_mut().and_then(|g| g.held.take()) else {
            return;
        };
        if self.gallery_cell_at(self.cursor) == Some(held) {
            self.open_from_gallery(el, held);
        }
    }

    /// 窗口大小变了：选中的那一格要还露在窗口里。
    pub(super) fn gallery_resized(&mut self) {
        if let Some(gallery) = self.gallery.as_mut() {
            gallery.follow = Follow::Reveal;
        }
    }

    /// 列表变了（重排、磁盘上多了或少了文件）：游标凭文件找回来；列表空了就收起画廊。
    pub(super) fn gallery_resync(&mut self) {
        let Some(gallery) = self.gallery.as_ref() else {
            return;
        };
        let count = self.list.len();
        if count == 0 {
            self.close_gallery();
            return;
        }
        let sources = self.list.sources();
        let found = gallery
            .sel_src
            .as_ref()
            .and_then(|src| sources.iter().position(|s| s == src));
        let sel = resynced(found, gallery.sel, count);
        self.gallery_select(sel);
    }

    /// 设置里的画廊选项变了：版面按新的重排。
    pub(super) fn set_gallery_prefs(&mut self, prefs: Prefs) {
        if prefs == self.gallery_prefs {
            return;
        }
        self.gallery_prefs = prefs;
        self.gallery_resized();
        self.request_redraw();
    }
}

#[cfg(test)]
mod tests;
